// Derived from libsodium 1.0.18 src/libsodium/crypto_aead/aes256gcm/aesni/aead_aes256gcm_aesni.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
//   (after Romain Dolbeau's adaptation of Intel's "Carry-Less Multiplication
//   Instruction and its Usage for Computing the GCM Mode" reference code;
//   aggregated reduction by Krzysztof Jankowski and Pierre Laurent, Intel)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! `crypto_aead_aes256gcm_{en,de}crypt()` on AES-NI, PCLMULQDQ and SSSE3,
//! as libsodium's `aead_aes256gcm_aesni.c` computes them.
//!
//! * The key schedule is `aesni_key256_expand()`, and `H = E(0)` and the
//!   tag mask `T = E(J0)` are one block each (`aesni_encrypt1()`).
//! * The message runs through AES in counter mode eight blocks at a time
//!   (`aesni_encrypt8full()`), the counter kept little-endian in the last
//!   word of a register and byte-swapped into each block, as libsodium's
//!   `NVx()` swaps it.
//! * GHASH works on byte-reversed blocks, `H` reversed once per call.
//!   Whole groups of four blocks go through one aggregated reduction with
//!   `H`..`H^4` (`MULREDUCE4()`, Karatsuba for the middle terms); single
//!   blocks through `addmul()`, a schoolbook multiplication with its own
//!   reduction.
//!
//! What differs from libsodium is where the bytes come from and go: the
//! output is written once, straight into the result vector, and a tail of
//! fewer than eight blocks gets one AES block per 16 bytes, where
//! libsodium encrypts eight blocks into a buffer and XORs the bytes it
//! needs one at a time.  `H^2`..`H^4` are only computed when some group of
//! four blocks will use them.  A ciphertext that fails its tag is not
//! decrypted at all; libsodium decrypts nothing either, it zeroes the
//! output buffer, which PHP never shows.

use core::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_aesenc_si128, _mm_aesenclast_si128, _mm_aeskeygenassist_si128,
    _mm_castps_si128, _mm_castsi128_ps, _mm_clmulepi64_si128, _mm_cmpeq_epi8, _mm_loadu_si128,
    _mm_movemask_epi8, _mm_or_si128, _mm_set_epi32, _mm_set_epi8, _mm_setzero_si128,
    _mm_shuffle_epi32, _mm_shuffle_epi8, _mm_shuffle_ps, _mm_slli_epi32, _mm_slli_si128,
    _mm_srli_epi32, _mm_srli_si128, _mm_storeu_si128, _mm_xor_si128,
};
use core::mem::MaybeUninit;

use super::super::aead::ABYTES;

/// Whether this CPU runs the kernel: `sodium_runtime_has_aesni()` and
/// `sodium_runtime_has_pclmul()`, which is libsodium's availability rule
/// (`crypto_aead_aes256gcm_is_available()`), and SSSE3 for the byte
/// shuffles, which every CPU with AES-NI has.
pub(super) fn available() -> bool {
    std::arch::is_x86_feature_detected!("aes")
        && std::arch::is_x86_feature_detected!("pclmulqdq")
        && std::arch::is_x86_feature_detected!("ssse3")
}

/// `crypto_aead_aes256gcm_encrypt()`: ciphertext ‖ tag; `None`, with
/// nothing computed, on a CPU without the kernel.
pub(super) fn encrypt(m: &[u8], ad: &[u8], npub: &[u8; 12], k: &[u8; 32]) -> Option<Vec<u8>> {
    if !available() {
        return None;
    }
    let mut c = Vec::with_capacity(m.len() + ABYTES);
    // SAFETY: the CPU has AES-NI, PCLMULQDQ and SSSE3, detected at run
    // time just above.
    unsafe { encrypt_aesni(&mut c, m, ad, npub, k) };
    Some(c)
}

/// `crypto_aead_aes256gcm_decrypt()`: `Some(None)` when the tag does not
/// verify; `None`, with nothing computed, on a CPU without the kernel.
#[allow(clippy::option_option)]
pub(super) fn decrypt(
    c: &[u8],
    ad: &[u8],
    npub: &[u8; 12],
    k: &[u8; 32],
) -> Option<Option<Vec<u8>>> {
    if !available() {
        return None;
    }
    // SAFETY: as in `encrypt()`.
    Some(unsafe { decrypt_aesni(c, ad, npub, k) })
}

/// `_mm_loadu_si128()` of 16 bytes.
// The pointer cast feeds `loadu`, which takes any alignment.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "sse2")]
fn load(b: &[u8; 16]) -> __m128i {
    // SAFETY: `b` is 16 readable bytes; `movdqu` needs no alignment.
    unsafe { _mm_loadu_si128(b.as_ptr().cast::<__m128i>()) }
}

/// `_mm_storeu_si128()` into 16 bytes of the output vector's spare
/// capacity.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "sse2")]
fn store(out: &mut [MaybeUninit<u8>; 16], v: __m128i) {
    // SAFETY: `out` is 16 writable bytes; `movdqu` needs no alignment.
    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast::<__m128i>(), v) }
}

/// `_mm_storeu_si128()` into a byte array.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "sse2")]
fn to_bytes(v: __m128i) -> [u8; 16] {
    let mut b = [0u8; 16];
    // SAFETY: `b` is 16 writable bytes; `movdqu` needs no alignment.
    unsafe { _mm_storeu_si128(b.as_mut_ptr().cast::<__m128i>(), v) };
    b
}

/// The first `n` (< 16) bytes of `b`, zero-padded to a block.
#[inline]
#[target_feature(enable = "sse2")]
fn load_partial(b: &[u8]) -> __m128i {
    let mut padded = [0u8; 16];
    padded[..b.len()].copy_from_slice(b);
    load(&padded)
}

/// The shuffle that reverses a block's bytes (`rev`).
#[inline]
#[target_feature(enable = "sse2")]
fn rev() -> __m128i {
    _mm_set_epi8(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15)
}

/// The shuffle that turns the little-endian counter in the last word into
/// GCM's big-endian one (`pt`).
#[inline]
#[target_feature(enable = "sse2")]
fn pt() -> __m128i {
    _mm_set_epi8(12, 13, 14, 15, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0)
}

/// The AES-256 round keys.
type RoundKeys = [__m128i; 15];

/// `aesni_key256_expand()`.
#[inline]
#[target_feature(enable = "aes,sse2")]
fn expand_key(key: &[u8; 32]) -> RoundKeys {
    let (halves, _) = key.as_chunks::<16>();
    let mut rk = [_mm_setzero_si128(); 15];
    let mut x0 = load(&halves[0]);
    let mut x2 = load(&halves[1]);
    let mut x3 = _mm_setzero_si128();
    rk[0] = x0;
    rk[1] = x2;
    // EXPAND_KEY_1(S): the even round keys, from the previous odd one.
    macro_rules! expand_key_1 {
        ($i:expr, $s:literal) => {
            let x1 = _mm_shuffle_epi32::<0xff>(_mm_aeskeygenassist_si128::<$s>(x2));
            x3 = _mm_castps_si128(_mm_shuffle_ps::<0x10>(
                _mm_castsi128_ps(x3),
                _mm_castsi128_ps(x0),
            ));
            x0 = _mm_xor_si128(x0, x3);
            x3 = _mm_castps_si128(_mm_shuffle_ps::<0x8c>(
                _mm_castsi128_ps(x3),
                _mm_castsi128_ps(x0),
            ));
            x0 = _mm_xor_si128(_mm_xor_si128(x0, x3), x1);
            rk[$i] = x0;
        };
    }
    // EXPAND_KEY_2(S): the odd ones, from the previous even one.
    macro_rules! expand_key_2 {
        ($i:expr, $s:literal) => {
            let x1 = _mm_shuffle_epi32::<0xaa>(_mm_aeskeygenassist_si128::<$s>(x0));
            x3 = _mm_castps_si128(_mm_shuffle_ps::<0x10>(
                _mm_castsi128_ps(x3),
                _mm_castsi128_ps(x2),
            ));
            x2 = _mm_xor_si128(x2, x3);
            x3 = _mm_castps_si128(_mm_shuffle_ps::<0x8c>(
                _mm_castsi128_ps(x3),
                _mm_castsi128_ps(x2),
            ));
            x2 = _mm_xor_si128(_mm_xor_si128(x2, x3), x1);
            rk[$i] = x2;
        };
    }
    expand_key_1!(2, 0x01);
    expand_key_2!(3, 0x01);
    expand_key_1!(4, 0x02);
    expand_key_2!(5, 0x02);
    expand_key_1!(6, 0x04);
    expand_key_2!(7, 0x04);
    expand_key_1!(8, 0x08);
    expand_key_2!(9, 0x08);
    expand_key_1!(10, 0x10);
    expand_key_2!(11, 0x10);
    expand_key_1!(12, 0x20);
    expand_key_2!(13, 0x20);
    expand_key_1!(14, 0x40);
    rk
}

/// `aesni_encrypt1()`: one block.
#[inline]
#[target_feature(enable = "aes,sse2")]
fn encrypt1(nv: __m128i, rk: &RoundKeys) -> __m128i {
    let mut t = _mm_xor_si128(nv, rk[0]);
    for k in &rk[1..14] {
        t = _mm_aesenc_si128(t, *k);
    }
    _mm_aesenclast_si128(t, rk[14])
}

/// The keystream block of the counter `ctr`, and `ctr` advanced by one
/// (`NVx()`, then `aesni_encrypt1()`).
#[inline]
#[target_feature(enable = "aes,ssse3")]
fn keystream1(ctr: &mut __m128i, rk: &RoundKeys) -> __m128i {
    let nv = _mm_shuffle_epi8(*ctr, pt());
    *ctr = _mm_add_epi32(*ctr, _mm_set_epi32(1, 0, 0, 0));
    encrypt1(nv, rk)
}

/// Eight keystream blocks from `ctr` on, and `ctr` advanced by eight
/// (`aesni_encrypt8()`, the AES half of `aesni_encrypt8full()`): the eight
/// blocks go through each round together, so the `aesenc` latency is
/// hidden.
#[inline]
#[target_feature(enable = "aes,ssse3")]
fn keystream8(ctr: &mut __m128i, rk: &RoundKeys) -> [__m128i; 8] {
    let one = _mm_set_epi32(1, 0, 0, 0);
    let pt = pt();
    let mut t = [_mm_setzero_si128(); 8];
    let mut c = *ctr;
    for ti in &mut t {
        *ti = _mm_xor_si128(_mm_shuffle_epi8(c, pt), rk[0]);
        c = _mm_add_epi32(c, one);
    }
    *ctr = c;
    for k in &rk[1..14] {
        for ti in &mut t {
            *ti = _mm_aesenc_si128(*ti, *k);
        }
    }
    for ti in &mut t {
        *ti = _mm_aesenclast_si128(*ti, rk[14]);
    }
    t
}

/// The product of two byte-reversed field elements, reduced (`mulv()`,
/// and the multiplication of `addmul()`): four carry-less products, the
/// 256-bit result shifted left by one bit (GCM's bit order), then the
/// reduction modulo x^128 + x^7 + x^2 + x + 1.
#[allow(clippy::similar_names)]
#[inline]
#[target_feature(enable = "pclmulqdq,sse2")]
fn mulv(a: __m128i, b: __m128i) -> __m128i {
    let tmp3 = _mm_clmulepi64_si128::<0x00>(a, b);
    let tmp4 = _mm_clmulepi64_si128::<0x10>(a, b);
    let tmp5 = _mm_clmulepi64_si128::<0x01>(a, b);
    let tmp6 = _mm_clmulepi64_si128::<0x11>(a, b);
    let tmp10 = _mm_xor_si128(tmp4, tmp5);
    let tmp13 = _mm_slli_si128::<8>(tmp10);
    let tmp11 = _mm_srli_si128::<8>(tmp10);
    let tmp15 = _mm_xor_si128(tmp3, tmp13);
    let tmp17 = _mm_xor_si128(tmp6, tmp11);
    reduce(tmp15, tmp17)
}

/// The shift by one bit and the reduction of a 256-bit product `hi:lo`,
/// shared by `mulv()`, `addmul()` and `MULREDUCE4()`.  The temporaries
/// keep libsodium's names.
#[allow(clippy::similar_names)]
#[inline]
#[target_feature(enable = "sse2")]
fn reduce(lo: __m128i, hi: __m128i) -> __m128i {
    let tmp7 = _mm_srli_epi32::<31>(lo);
    let tmp8 = _mm_srli_epi32::<31>(hi);
    let tmp16 = _mm_slli_epi32::<1>(lo);
    let tmp18 = _mm_slli_epi32::<1>(hi);
    let tmp9 = _mm_srli_si128::<12>(tmp7);
    let tmp22 = _mm_slli_si128::<4>(tmp8);
    let tmp25 = _mm_slli_si128::<4>(tmp7);
    let tmp29 = _mm_or_si128(tmp16, tmp25);
    let tmp19 = _mm_or_si128(tmp18, tmp22);
    let tmp20 = _mm_or_si128(tmp19, tmp9);
    let tmp26 = _mm_slli_epi32::<31>(tmp29);
    let tmp23 = _mm_slli_epi32::<30>(tmp29);
    let tmp32 = _mm_slli_epi32::<25>(tmp29);
    let tmp27 = _mm_xor_si128(tmp26, tmp23);
    let tmp28 = _mm_xor_si128(tmp27, tmp32);
    let tmp24 = _mm_srli_si128::<4>(tmp28);
    let tmp33 = _mm_slli_si128::<12>(tmp28);
    let tmp30 = _mm_xor_si128(tmp29, tmp33);
    let tmp2 = _mm_srli_epi32::<1>(tmp30);
    let tmp12 = _mm_srli_epi32::<2>(tmp30);
    let tmp14 = _mm_srli_epi32::<7>(tmp30);
    let tmp34 = _mm_xor_si128(tmp2, tmp12);
    let tmp35 = _mm_xor_si128(tmp34, tmp14);
    let tmp36 = _mm_xor_si128(tmp35, tmp24);
    let tmp31 = _mm_xor_si128(tmp30, tmp36);
    _mm_xor_si128(tmp20, tmp31)
}

/// `addmul()`: `acc` = (`acc` ⊕ rev(`x`))·`h`, for one block `x` as it
/// stands in memory (a partial one zero-padded).
#[inline]
#[target_feature(enable = "pclmulqdq,ssse3")]
fn addmul(acc: __m128i, x: __m128i, h: __m128i) -> __m128i {
    mulv(_mm_xor_si128(_mm_shuffle_epi8(x, rev()), acc), h)
}

/// `H` and its powers, byte-reversed.
#[derive(Clone, Copy)]
struct Powers {
    h: __m128i,
    h2: __m128i,
    h3: __m128i,
    h4: __m128i,
}

impl Powers {
    /// `H2v = mulv(Hv, Hv)` and so on.
    #[inline]
    #[target_feature(enable = "pclmulqdq,sse2")]
    fn new(h: __m128i) -> Powers {
        let h2 = mulv(h, h);
        let h3 = mulv(h2, h);
        let h4 = mulv(h3, h);
        Powers { h, h2, h3, h4 }
    }
}

/// `MULREDUCE4()`: `acc` = (`acc` ⊕ x3)·H^4 ⊕ x2·H^3 ⊕ x1·H^2 ⊕ x0·H with a
/// single reduction, for four blocks as they stand in memory, the first
/// of them `x3`.
#[inline]
#[target_feature(enable = "pclmulqdq,ssse3")]
fn mulreduce4(
    p: &Powers,
    x0: __m128i,
    x1: __m128i,
    x2: __m128i,
    x3: __m128i,
    acc: __m128i,
) -> __m128i {
    let rev = rev();
    let h = [p.h, p.h2, p.h3, p.h4];
    // Byte-revert the inputs, and XOR the first one into the accumulator.
    let x = [
        _mm_shuffle_epi8(x0, rev),
        _mm_shuffle_epi8(x1, rev),
        _mm_shuffle_epi8(x2, rev),
        _mm_xor_si128(_mm_shuffle_epi8(x3, rev), acc),
    ];
    // The four low and four high halves' products.
    let mut lo = _mm_clmulepi64_si128::<0x00>(h[0], x[0]);
    let mut hi = _mm_clmulepi64_si128::<0x11>(h[0], x[0]);
    for i in 1..4 {
        lo = _mm_xor_si128(lo, _mm_clmulepi64_si128::<0x00>(h[i], x[i]));
        hi = _mm_xor_si128(hi, _mm_clmulepi64_si128::<0x11>(h[i], x[i]));
    }
    // The middle terms by Karatsuba: (h1+h0)(x1+x0) - h1x1 - h0x0.
    let mut mid = _mm_xor_si128(lo, hi);
    for i in 0..4 {
        let th = _mm_xor_si128(_mm_shuffle_epi32::<0x4e>(h[i]), h[i]);
        let tx = _mm_xor_si128(_mm_shuffle_epi32::<0x4e>(x[i]), x[i]);
        mid = _mm_xor_si128(mid, _mm_clmulepi64_si128::<0x00>(th, tx));
    }
    lo = _mm_xor_si128(_mm_slli_si128::<8>(mid), lo);
    hi = _mm_xor_si128(_mm_srli_si128::<8>(mid), hi);
    reduce(lo, hi)
}

/// GHASH over `data`, zero-padded to whole blocks: groups of four blocks
/// through `MULREDUCE4()` when `p` has the powers, then single blocks
/// through `addmul()` (libsodium's AD loops, and the ciphertext loops of
/// the decryption).
#[inline]
#[target_feature(enable = "pclmulqdq,ssse3")]
fn ghash(mut acc: __m128i, data: &[u8], h: __m128i, p: Option<&Powers>) -> __m128i {
    let (blocks, rest) = data.as_chunks::<16>();
    let mut blocks = blocks;
    if let Some(p) = p {
        let (quads, single) = blocks.as_chunks::<4>();
        for q in quads {
            acc = mulreduce4(p, load(&q[3]), load(&q[2]), load(&q[1]), load(&q[0]), acc);
        }
        blocks = single;
    }
    for b in blocks {
        acc = addmul(acc, load(b), h);
    }
    if !rest.is_empty() {
        acc = addmul(acc, load_partial(rest), h);
    }
    acc
}

/// `J0` with its counter word little-endian (`n2`, before `NVx()`'s swap):
/// the nonce, then `ctr`.
#[inline]
#[target_feature(enable = "sse2")]
fn counter_block(npub: &[u8; 12], ctr: u32) -> __m128i {
    let mut b = [0u8; 16];
    b[..12].copy_from_slice(npub);
    b[12..].copy_from_slice(&ctr.to_le_bytes());
    load(&b)
}

/// The per-call setup of both directions: the round keys, `T = E(J0)`,
/// `H` byte-reversed, and the GHASH accumulator after the AD.
struct Setup {
    rk: RoundKeys,
    t: __m128i,
    h: __m128i,
    powers: Option<Powers>,
    acc: __m128i,
}

impl Setup {
    #[inline]
    #[target_feature(enable = "aes,pclmulqdq,ssse3")]
    fn new(k: &[u8; 32], npub: &[u8; 12], ad: &[u8], mlen: usize) -> Setup {
        let rk = expand_key(k);
        let h = _mm_shuffle_epi8(encrypt1(_mm_setzero_si128(), &rk), rev());
        let t = encrypt1(_mm_shuffle_epi8(counter_block(npub, 1), pt()), &rk);
        let powers = if ad.len() >= 64 || mlen >= 128 {
            Some(Powers::new(h))
        } else {
            None
        };
        let acc = ghash(_mm_setzero_si128(), ad, h, powers.as_ref());
        Setup {
            rk,
            t,
            h,
            powers,
            acc,
        }
    }

    /// The tag: GHASH of the lengths block (`fb`), byte-reversed, ⊕ `T`.
    #[inline]
    #[target_feature(enable = "pclmulqdq,ssse3")]
    fn tag(&self, acc: __m128i, adlen: usize, mlen: usize) -> __m128i {
        let mut fb = [0u8; 16];
        fb[..8].copy_from_slice(&((adlen as u64) * 8).to_be_bytes());
        fb[8..].copy_from_slice(&((mlen as u64) * 8).to_be_bytes());
        let acc = addmul(acc, load(&fb), self.h);
        _mm_xor_si128(self.t, _mm_shuffle_epi8(acc, rev()))
    }
}

/// The counter-mode XOR of `input` into `out` (both `input.len()` bytes),
/// from `J0 + 1` on, with GHASH of the output when `acc` is given (the
/// encryption: `aesni_encrypt8full()`, then the remainder loop).
#[inline]
#[target_feature(enable = "aes,pclmulqdq,ssse3")]
fn ctr_xor(
    s: &Setup,
    out: &mut [MaybeUninit<u8>],
    input: &[u8],
    npub: &[u8; 12],
    mut acc: Option<__m128i>,
) -> Option<__m128i> {
    let mut ctr = counter_block(npub, 2);
    let (ib, irest) = input.as_chunks::<128>();
    let (ob, orest) = out.as_chunks_mut::<128>();
    for (i8, o8) in ib.iter().zip(ob.iter_mut()) {
        let ks = keystream8(&mut ctr, &s.rk);
        let (ii, _) = i8.as_chunks::<16>();
        let (oo, _) = o8.as_chunks_mut::<16>();
        let mut c = [_mm_setzero_si128(); 8];
        for j in 0..8 {
            c[j] = _mm_xor_si128(ks[j], load(&ii[j]));
            store(&mut oo[j], c[j]);
        }
        if let (Some(a), Some(p)) = (acc.as_mut(), s.powers.as_ref()) {
            *a = mulreduce4(p, c[3], c[2], c[1], c[0], *a);
            *a = mulreduce4(p, c[7], c[6], c[5], c[4], *a);
        }
    }
    let (ib, irest) = irest.as_chunks::<16>();
    let (ob, orest) = orest.as_chunks_mut::<16>();
    for (i1, o1) in ib.iter().zip(ob.iter_mut()) {
        let c = _mm_xor_si128(keystream1(&mut ctr, &s.rk), load(i1));
        store(o1, c);
        if let Some(a) = acc.as_mut() {
            *a = addmul(*a, c, s.h);
        }
    }
    if !irest.is_empty() {
        let n = irest.len();
        let mut c = to_bytes(_mm_xor_si128(
            keystream1(&mut ctr, &s.rk),
            load_partial(irest),
        ));
        c[n..].fill(0);
        for (o, b) in orest.iter_mut().zip(&c[..n]) {
            o.write(*b);
        }
        if let Some(a) = acc.as_mut() {
            *a = addmul(*a, load(&c), s.h);
        }
    }
    acc
}

/// `crypto_aead_aes256gcm_encrypt()` into the empty vector `c`, whose
/// capacity is at least `m.len() + ABYTES`.
#[target_feature(enable = "aes,pclmulqdq,ssse3")]
fn encrypt_aesni(c: &mut Vec<u8>, m: &[u8], ad: &[u8], npub: &[u8; 12], k: &[u8; 32]) {
    let s = Setup::new(k, npub, ad, m.len());
    let out = &mut c.spare_capacity_mut()[..m.len() + ABYTES];
    let (body, mac) = out.split_at_mut(m.len());
    let acc = ctr_xor(&s, body, m, npub, Some(s.acc)).unwrap_or(s.acc);
    let tag = to_bytes(s.tag(acc, ad.len(), m.len()));
    for (o, b) in mac.iter_mut().zip(tag) {
        o.write(b);
    }
    // SAFETY: `ctr_xor()` wrote all of the first `m.len()` bytes and the
    // loop above the `ABYTES` after them.
    unsafe { c.set_len(m.len() + ABYTES) };
}

/// `crypto_aead_aes256gcm_decrypt()`: GHASH of the ciphertext and the tag
/// check first, then, only for a genuine ciphertext, the decryption, as
/// libsodium orders them.
#[target_feature(enable = "aes,pclmulqdq,ssse3")]
fn decrypt_aesni(c: &[u8], ad: &[u8], npub: &[u8; 12], k: &[u8; 32]) -> Option<Vec<u8>> {
    let mlen = c.len().checked_sub(ABYTES)?;
    let (ct, mac) = c.split_at(mlen);
    let s = Setup::new(k, npub, ad, mlen);
    let acc = ghash(s.acc, ct, s.h, s.powers.as_ref());
    let tag = s.tag(acc, ad.len(), mlen);
    let (mac, _) = mac.as_chunks::<16>();
    let eq = _mm_cmpeq_epi8(tag, load(&mac[0]));
    if _mm_movemask_epi8(eq) != 0xffff {
        return None;
    }
    let mut m = Vec::with_capacity(mlen);
    ctr_xor(&s, &mut m.spare_capacity_mut()[..mlen], ct, npub, None);
    // SAFETY: `ctr_xor()` wrote all of the first `mlen` bytes.
    unsafe { m.set_len(mlen) };
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sodium::aead::{aes256gcm_decrypt_portable, aes256gcm_encrypt_portable};

    /// A deterministic byte stream (xorshift64*), for random-looking inputs.
    fn bytes(seed: u64, n: usize) -> Vec<u8> {
        let mut x = seed | 1;
        (0..n)
            .map(|_| {
                x ^= x >> 12;
                x ^= x << 25;
                x ^= x >> 27;
                (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8
            })
            .collect()
    }

    #[test]
    fn matches_portable_on_random_inputs() {
        if !available() {
            return;
        }
        let lens = [
            0usize, 1, 15, 16, 17, 31, 32, 63, 64, 65, 127, 128, 129, 191, 255, 256, 257, 300,
            1000, 1024, 4099,
        ];
        let mut seed = 1;
        for &mlen in &lens {
            for &adlen in &[0usize, 1, 15, 16, 48, 63, 64, 65, 100, 128, 200] {
                seed += 1;
                let m = bytes(seed, mlen);
                let ad = bytes(seed * 7, adlen);
                let k: [u8; 32] = bytes(seed * 13, 32).try_into().unwrap();
                let n: [u8; 12] = bytes(seed * 17, 12).try_into().unwrap();
                let want = aes256gcm_encrypt_portable(&m, &ad, &n, &k);
                let got = encrypt(&m, &ad, &n, &k).unwrap();
                assert_eq!(got, want, "mlen {mlen} adlen {adlen}");
                assert_eq!(decrypt(&got, &ad, &n, &k).unwrap().as_deref(), Some(&m[..]));
                assert_eq!(
                    aes256gcm_decrypt_portable(&got, &ad, &n, &k).as_deref(),
                    Some(&m[..])
                );
                let mut bad = got.clone();
                let last = bad.len() - 1;
                bad[last] ^= 1;
                assert_eq!(decrypt(&bad, &ad, &n, &k).unwrap(), None);
                if mlen > 0 {
                    bad[last] ^= 1;
                    bad[0] ^= 0x80;
                    assert_eq!(decrypt(&bad, &ad, &n, &k).unwrap(), None);
                }
            }
        }
        assert_eq!(decrypt(&[0; 15], &[], &[0; 12], &[0; 32]).unwrap(), None);
    }

    #[test]
    fn counter_wraps_like_inc32() {
        // The block counter is GCM's 32-bit inc32(): a nonce whose blocks
        // would carry past 2^32 is impossible to build from J0 = 1, so the
        // check is the counter arithmetic itself against the portable code
        // over a long message.
        if !available() {
            return;
        }
        let m = bytes(99, 70_000);
        let ad = bytes(98, 1000);
        let (k, n) = ([0x42u8; 32], [0xffu8; 12]);
        assert_eq!(
            encrypt(&m, &ad, &n, &k).unwrap(),
            aes256gcm_encrypt_portable(&m, &ad, &n, &k)
        );
    }
}
