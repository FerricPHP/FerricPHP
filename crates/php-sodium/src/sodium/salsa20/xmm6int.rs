// Derived from libsodium 1.0.18 src/libsodium/crypto_stream/salsa20/xmm6int/salsa20_xmm6int-sse2.c,
//   salsa20_xmm6int-avx2.c, u0.h, u1.h, u4.h and u8.h, and the implementation
//   picker of crypto_stream/salsa20/stream_salsa20.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
//   (Romain Dolbeau's intrinsics translation of D. J. Bernstein's
//   public-domain amd64-xmm6 Salsa20, as libsodium's AUTHORS credits it)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! The `xmm6int` Salsa20 kernels, picked as
//! `_crypto_stream_salsa20_pick_best_implementation()` picks them: AVX2
//! when the CPU has it, else SSE2 (part of the x86-64 baseline).
//!
//! `salsa20_encrypt_bytes()` takes eight blocks at a time with AVX2
//! (`u8.h`), then four with SSE2 (`u4.h`), then one (`u1.h`), then the
//! partial last block (`u0.h`). The state here is in the standard word
//! order, its 64-bit block counter in words 8 (low) and 9 (high); C keeps
//! it in its `TR[]` diagonal order, which the one-block code builds.

use core::arch::x86_64::{
    __m128i, __m256i, _mm256_add_epi32, _mm256_loadu_si256, _mm256_permute2x128_si256,
    _mm256_set1_epi32, _mm256_set_epi32, _mm256_slli_epi32, _mm256_srli_epi32, _mm256_storeu_si256,
    _mm256_unpackhi_epi32, _mm256_unpackhi_epi64, _mm256_unpacklo_epi32, _mm256_unpacklo_epi64,
    _mm256_xor_si256, _mm_add_epi32, _mm_loadu_si128, _mm_set1_epi32, _mm_set_epi32,
    _mm_shuffle_epi32, _mm_slli_epi32, _mm_srli_epi32, _mm_storeu_si128, _mm_unpackhi_epi32,
    _mm_unpackhi_epi64, _mm_unpacklo_epi32, _mm_unpacklo_epi64, _mm_xor_si128,
};

/// The two kernels, for the dispatcher and the tests.
#[derive(Clone, Copy, Debug)]
pub(super) enum Kernel {
    Avx2,
    Sse2,
}

/// `salsa20_encrypt_bytes()` in place with `kernel`, when the CPU has it:
/// `j` is the input block, advanced past every whole block of `data`.
/// Returns `false`, having done nothing, when the CPU lacks it.
pub(super) fn encrypt_with(kernel: Kernel, j: &mut [u32; 16], data: &mut [u8]) -> bool {
    run::<false>(kernel, j, &[], data)
}

/// `salsa20_encrypt_bytes()` from `m` into `c`, as long as `m`, as C calls
/// it with separate buffers; otherwise as `encrypt_with`.
pub(super) fn xor_with(kernel: Kernel, j: &mut [u32; 16], m: &[u8], c: &mut [u8]) -> bool {
    assert_eq!(m.len(), c.len(), "the output is as long as the message");
    run::<true>(kernel, j, m, c)
}

/// The dispatcher of both: the message is `m` when the kernel copies
/// (`COPY`), else `c` itself, and `m` is empty.
fn run<const COPY: bool>(kernel: Kernel, j: &mut [u32; 16], m: &[u8], c: &mut [u8]) -> bool {
    match kernel {
        Kernel::Avx2 if is_x86_feature_detected!("avx2") => {
            // SAFETY: the CPU has AVX2, as was just checked.
            unsafe { encrypt_avx2::<COPY>(j, m, c) };
            true
        }
        Kernel::Sse2 if is_x86_feature_detected!("sse2") => {
            // SAFETY: the CPU has SSE2, as was just checked (it is part of
            // the x86-64 baseline this module's `cfg` requires).
            unsafe { encrypt_sse2::<COPY>(j, m, c) };
            true
        }
        _ => false,
    }
}

/// `salsa20_encrypt_bytes()` in place on the best kernel the CPU has.
pub(super) fn encrypt_bytes(j: &mut [u32; 16], data: &mut [u8]) -> bool {
    encrypt_with(Kernel::Avx2, j, data) || encrypt_with(Kernel::Sse2, j, data)
}

/// `encrypt_bytes` from `m` into `c`.
pub(super) fn xor_bytes(j: &mut [u32; 16], m: &[u8], c: &mut [u8]) -> bool {
    xor_with(Kernel::Avx2, j, m, c) || xor_with(Kernel::Sse2, j, m, c)
}

/// `m` in `N`-byte chunks and the rest, as the output is split, when the
/// kernel reads the message from it (`COPY`); nothing when it works in
/// place.
fn split<const COPY: bool, const N: usize>(m: &[u8]) -> (&[[u8; N]], &[u8]) {
    if COPY {
        m.as_chunks::<N>()
    } else {
        (&[], &[])
    }
}

/// `c[i] ^= k`, or `c[i] = m[i] ^ k` when the kernel copies.
#[target_feature(enable = "sse2")]
#[inline]
fn xor16<const COPY: bool>(m: &[[u8; 16]], c: &mut [[u8; 16]], i: usize, k: __m128i) {
    let v = load(if COPY { &m[i] } else { &c[i] });
    store(&mut c[i], _mm_xor_si128(v, k));
}

/// `xor16` for 32-byte pieces.
#[target_feature(enable = "avx2")]
#[inline]
fn xor32<const COPY: bool>(m: &[[u8; 32]], c: &mut [[u8; 32]], i: usize, k: __m256i) {
    let v = load256(if COPY { &m[i] } else { &c[i] });
    store256(&mut c[i], _mm256_xor_si256(v, k));
}

/// `c ^= k`, or `c = m ^ k` when the kernel copies, byte by byte.
fn xor_tail<const COPY: bool>(m: &[u8], c: &mut [u8], k: &[u8]) {
    if COPY {
        for ((d, s), k) in c.iter_mut().zip(m).zip(k) {
            *d = s ^ k;
        }
    } else {
        for (d, k) in c.iter_mut().zip(k) {
            *d ^= k;
        }
    }
}

/// `_mm_loadu_si128()` of 16 bytes.
#[inline]
fn load(b: &[u8; 16]) -> __m128i {
    // SAFETY: `b` is 16 readable bytes and the load has no alignment
    // requirement; SSE2 is part of this module's `cfg`.
    unsafe { _mm_loadu_si128(b.as_ptr().cast()) }
}

/// `_mm_storeu_si128()` of 16 bytes.
#[inline]
fn store(b: &mut [u8; 16], v: __m128i) {
    // SAFETY: `b` is 16 writable bytes and the store has no alignment
    // requirement; SSE2 is part of this module's `cfg`.
    unsafe { _mm_storeu_si128(b.as_mut_ptr().cast(), v) }
}

/// `_mm256_loadu_si256()` of 32 bytes.
#[target_feature(enable = "avx2")]
#[inline]
fn load256(b: &[u8; 32]) -> __m256i {
    // SAFETY: `b` is 32 readable bytes and the load has no alignment
    // requirement; the function's target features include AVX.
    unsafe { _mm256_loadu_si256(b.as_ptr().cast()) }
}

/// `_mm256_storeu_si256()` of 32 bytes.
#[target_feature(enable = "avx2")]
#[inline]
fn store256(b: &mut [u8; 32], v: __m256i) {
    // SAFETY: `b` is 32 writable bytes and the store has no alignment
    // requirement; the function's target features include AVX.
    unsafe { _mm256_storeu_si256(b.as_mut_ptr().cast(), v) }
}

/// One step of the amd64-xmm6 inner loop on word-sliced blocks:
/// `z[t] ^= (z[a] + z[b]) <<< r`, the rotation as two shifts (`r + rr` is
/// 32) XOR-ed in one after the other.
macro_rules! step {
    ($z:ident, $add:ident, $xor:ident, $sl:ident, $sr:ident,
     $t:literal, $a:literal, $b:literal, $r:literal, $rr:literal) => {
        let y = $add($z[$a], $z[$b]);
        $z[$t] = $xor($xor($z[$t], $sl::<$r>(y)), $sr::<$rr>(y));
    };
}

/// One double round in the amd64-xmm6 order of steps.
macro_rules! double_round {
    ($z:ident, $add:ident, $xor:ident, $sl:ident, $sr:ident) => {{
        step!($z, $add, $xor, $sl, $sr, 4, 12, 0, 7, 25);
        step!($z, $add, $xor, $sl, $sr, 9, 1, 5, 7, 25);
        step!($z, $add, $xor, $sl, $sr, 8, 0, 4, 9, 23);
        step!($z, $add, $xor, $sl, $sr, 13, 5, 9, 9, 23);
        step!($z, $add, $xor, $sl, $sr, 12, 4, 8, 13, 19);
        step!($z, $add, $xor, $sl, $sr, 1, 9, 13, 13, 19);
        step!($z, $add, $xor, $sl, $sr, 0, 8, 12, 18, 14);
        step!($z, $add, $xor, $sl, $sr, 5, 13, 1, 18, 14);
        step!($z, $add, $xor, $sl, $sr, 14, 6, 10, 7, 25);
        step!($z, $add, $xor, $sl, $sr, 3, 11, 15, 7, 25);
        step!($z, $add, $xor, $sl, $sr, 2, 10, 14, 9, 23);
        step!($z, $add, $xor, $sl, $sr, 7, 15, 3, 9, 23);
        step!($z, $add, $xor, $sl, $sr, 6, 14, 2, 13, 19);
        step!($z, $add, $xor, $sl, $sr, 11, 3, 7, 13, 19);
        step!($z, $add, $xor, $sl, $sr, 10, 2, 6, 18, 14);
        step!($z, $add, $xor, $sl, $sr, 1, 3, 0, 7, 25);
        step!($z, $add, $xor, $sl, $sr, 15, 7, 11, 18, 14);
        step!($z, $add, $xor, $sl, $sr, 6, 4, 5, 7, 25);
        step!($z, $add, $xor, $sl, $sr, 2, 0, 1, 9, 23);
        step!($z, $add, $xor, $sl, $sr, 7, 5, 6, 9, 23);
        step!($z, $add, $xor, $sl, $sr, 3, 1, 2, 13, 19);
        step!($z, $add, $xor, $sl, $sr, 4, 6, 7, 13, 19);
        step!($z, $add, $xor, $sl, $sr, 0, 2, 3, 18, 14);
        step!($z, $add, $xor, $sl, $sr, 5, 7, 4, 18, 14);
        step!($z, $add, $xor, $sl, $sr, 11, 9, 10, 7, 25);
        step!($z, $add, $xor, $sl, $sr, 12, 14, 15, 7, 25);
        step!($z, $add, $xor, $sl, $sr, 8, 10, 11, 9, 23);
        step!($z, $add, $xor, $sl, $sr, 13, 15, 12, 9, 23);
        step!($z, $add, $xor, $sl, $sr, 9, 11, 8, 13, 19);
        step!($z, $add, $xor, $sl, $sr, 14, 12, 13, 13, 19);
        step!($z, $add, $xor, $sl, $sr, 10, 8, 9, 18, 14);
        step!($z, $add, $xor, $sl, $sr, 15, 13, 14, 18, 14);
    }};
}

/// Ten double rounds, two to a pass of the loop: the 16 vectors and the
/// temporaries outnumber the registers, and each pass ends with moves
/// that put them back where it started.
macro_rules! rounds {
    ($z:ident, $add:ident, $xor:ident, $sl:ident, $sr:ident) => {
        for _ in 0..5 {
            double_round!($z, $add, $xor, $sl, $sr);
            double_round!($z, $add, $xor, $sl, $sr);
        }
    };
}

/// The 64-bit block counter of words 8 and 9.
fn counter(j: &[u32; 16]) -> u64 {
    u64::from(j[8]) | (u64::from(j[9]) << 32)
}

fn set_counter(j: &mut [u32; 16], c: u64) {
    j[8] = c as u32;
    j[9] = (c >> 32) as u32;
}

/// The AVX2 kernel: `u8.h`, then the SSE2 kernel for the rest.
#[target_feature(enable = "avx2")]
fn encrypt_avx2<const COPY: bool>(j: &mut [u32; 16], m: &[u8], c: &mut [u8]) {
    let (blocks, rest) = c.as_chunks_mut::<512>();
    let (mblocks, mrest) = split::<COPY, 512>(m);
    if !blocks.is_empty() {
        u8_blocks::<COPY>(j, mblocks, blocks);
    }
    encrypt_sse2_avx2::<COPY>(j, mrest, rest);
}

/// `z ^= (a + b) <<< l` on one block's rows (`u1.h`), `l + r` being 32.
macro_rules! rot {
    ($z:ident, $a:ident, $b:ident, $l:literal, $r:literal) => {
        let y = _mm_add_epi32($a, $b);
        $z = _mm_xor_si128(
            _mm_xor_si128($z, _mm_slli_epi32::<$l>(y)),
            _mm_srli_epi32::<$r>(y),
        );
    };
}

/// The SSE part of the kernels (`u4.h`, `u1.h`, `u0.h`), compiled twice
/// as C compiles those headers twice: for the SSE2 kernel, and with
/// AVX2 for the end of the AVX2 kernel, where the three-operand AVX
/// encoding spares the register copies of two-operand SSE.
macro_rules! sse_kernel {
    ($feature:literal, $encrypt:ident, $block1:ident, $u4:ident) => {
        /// The SSE2 kernel: `u4.h`, `u1.h` and `u0.h`.
        ///
        /// Out of line: inlined into the AVX2 kernel, it changes how the
        /// registers of the eight-block loop there are allocated.
        #[target_feature(enable = $feature)]
        #[inline(never)]
        fn $encrypt<const COPY: bool>(j: &mut [u32; 16], m: &[u8], c: &mut [u8]) {
            let (blocks4, rest) = c.as_chunks_mut::<256>();
            let (m4, mrest) = split::<COPY, 256>(m);
            if !blocks4.is_empty() {
                $u4::<COPY>(j, m4, blocks4);
            }
            let (blocks1, tail) = rest.as_chunks_mut::<64>();
            let (m1, mtail) = split::<COPY, 64>(mrest);
            for (i, b) in blocks1.iter_mut().enumerate() {
                let mb: &[u8] = if COPY { &m1[i] } else { &[] };
                xor_tail::<COPY>(mb, b, &$block1(j));
                set_counter(j, counter(j).wrapping_add(1));
            }
            if !tail.is_empty() {
                xor_tail::<COPY>(mtail, tail, &$block1(j));
            }
        }

        /// `u1.h`: the keystream block of `j`, its rows the four diagonals.
        #[target_feature(enable = $feature)]
        fn $block1(j: &[u32; 16]) -> [u8; 64] {
            let diag = |a: usize, b: usize, c: usize, d: usize| {
                _mm_set_epi32(j[d] as i32, j[c] as i32, j[b] as i32, j[a] as i32)
            };
            let input = [
                diag(0, 5, 10, 15),
                diag(12, 1, 6, 11),
                diag(8, 13, 2, 7),
                diag(4, 9, 14, 3),
            ];
            let [mut d0, mut d1, mut d2, mut d3] = input;
            for _ in 0..10 {
                // Columns, then the diagonals turned to rows ...
                rot!(d3, d1, d0, 7, 25);
                rot!(d2, d0, d3, 9, 23);
                rot!(d1, d3, d2, 13, 19);
                rot!(d0, d2, d1, 18, 14);
                d3 = _mm_shuffle_epi32::<0x93>(d3);
                d2 = _mm_shuffle_epi32::<0x4e>(d2);
                d1 = _mm_shuffle_epi32::<0x39>(d1);
                // ... and the rows, then back.
                rot!(d1, d3, d0, 7, 25);
                rot!(d2, d0, d1, 9, 23);
                rot!(d3, d1, d2, 13, 19);
                rot!(d0, d2, d3, 18, 14);
                d1 = _mm_shuffle_epi32::<0x93>(d1);
                d2 = _mm_shuffle_epi32::<0x4e>(d2);
                d3 = _mm_shuffle_epi32::<0x39>(d3);
            }
            let mut diags = [[0u8; 16]; 4];
            for ((out, d), i) in diags.iter_mut().zip([d0, d1, d2, d3]).zip(input) {
                store(out, _mm_add_epi32(d, i));
            }
            let lanes = diags.as_flattened();
            let mut ks = [0u8; 64];
            for (w, &t) in ks.as_chunks_mut::<4>().0.iter_mut().zip(TR.iter()) {
                w.copy_from_slice(&lanes[4 * t..4 * t + 4]);
            }
            ks
        }

        /// `u4.h`: four blocks at a time, word-sliced, then transposed back
        /// (`ONEQUAD_TRANSPOSE()`) and XOR-ed into `chunks` (from `m`, when the
        /// kernel copies).
        #[target_feature(enable = $feature)]
        fn $u4<const COPY: bool>(j: &mut [u32; 16], m: &[[u8; 256]], chunks: &mut [[u8; 256]]) {
            let mut orig = [_mm_set1_epi32(0); 16];
            for (o, &w) in orig.iter_mut().zip(j.iter()) {
                *o = _mm_set1_epi32(w as i32);
            }
            // The message chunks beside the output ones when the kernel copies.
            let mut mchunks = m.iter();
            for chunk in chunks.iter_mut() {
                let c = counter(j);
                let ctr: [u64; 4] = [0, 1, 2, 3].map(|i| c.wrapping_add(i));
                orig[8] = _mm_set_epi32(ctr[3] as i32, ctr[2] as i32, ctr[1] as i32, ctr[0] as i32);
                orig[9] = _mm_set_epi32(
                    (ctr[3] >> 32) as i32,
                    (ctr[2] >> 32) as i32,
                    (ctr[1] >> 32) as i32,
                    (ctr[0] >> 32) as i32,
                );
                set_counter(j, c.wrapping_add(4));

                let mut z = orig;
                rounds!(
                    z,
                    _mm_add_epi32,
                    _mm_xor_si128,
                    _mm_slli_epi32,
                    _mm_srli_epi32
                );

                let mp: &[[u8; 16]] = match mchunks.next() {
                    Some(mc) if COPY => mc.as_chunks::<16>().0,
                    _ => &[],
                };
                let (p, _) = chunk.as_chunks_mut::<16>();
                for g in 0..4 {
                    let a = _mm_add_epi32(z[4 * g], orig[4 * g]);
                    let b = _mm_add_epi32(z[4 * g + 1], orig[4 * g + 1]);
                    let c = _mm_add_epi32(z[4 * g + 2], orig[4 * g + 2]);
                    let d = _mm_add_epi32(z[4 * g + 3], orig[4 * g + 3]);
                    let t0 = _mm_unpacklo_epi32(a, b);
                    let t1 = _mm_unpacklo_epi32(c, d);
                    let t2 = _mm_unpackhi_epi32(a, b);
                    let t3 = _mm_unpackhi_epi32(c, d);
                    let out = [
                        _mm_unpacklo_epi64(t0, t1),
                        _mm_unpackhi_epi64(t0, t1),
                        _mm_unpacklo_epi64(t2, t3),
                        _mm_unpackhi_epi64(t2, t3),
                    ];
                    // Block `i`'s words 4g..4g+4 are bytes 64i + 16g.
                    for (i, o) in out.into_iter().enumerate() {
                        xor16::<COPY>(mp, p, 4 * i + g, o);
                    }
                }
            }
        }
    };
}

sse_kernel!("sse2", encrypt_sse2, block1, u4_blocks);
sse_kernel!("avx2", encrypt_sse2_avx2, block1_avx2, u4_blocks_avx2);

/// `TR[]`: where word `i` of the block sits in C's diagonal layout (vector
/// `TR[i] / 4`, lane `TR[i] % 4`).
const TR: [usize; 16] = [0, 5, 10, 15, 12, 1, 6, 11, 8, 13, 2, 7, 4, 9, 14, 3];

/// `u8.h`: eight blocks at a time, transposed back with `ONEOCTO()`.
#[target_feature(enable = "avx2")]
fn u8_blocks<const COPY: bool>(j: &mut [u32; 16], m: &[[u8; 512]], chunks: &mut [[u8; 512]]) {
    let mut orig = [_mm256_set1_epi32(0); 16];
    for (o, &w) in orig.iter_mut().zip(j.iter()) {
        *o = _mm256_set1_epi32(w as i32);
    }
    // The message chunks beside the output ones when the kernel copies.
    let mut mchunks = m.iter();
    for chunk in chunks.iter_mut() {
        let c = counter(j);
        let ctr: [u64; 8] = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| c.wrapping_add(i));
        let lo = ctr.map(|c| c as i32);
        let hi = ctr.map(|c| (c >> 32) as i32);
        orig[8] = _mm256_set_epi32(lo[7], lo[6], lo[5], lo[4], lo[3], lo[2], lo[1], lo[0]);
        orig[9] = _mm256_set_epi32(hi[7], hi[6], hi[5], hi[4], hi[3], hi[2], hi[1], hi[0]);
        set_counter(j, c.wrapping_add(8));

        let mut z = orig;
        rounds!(
            z,
            _mm256_add_epi32,
            _mm256_xor_si256,
            _mm256_slli_epi32,
            _mm256_srli_epi32
        );
        for (w, o) in z.iter_mut().zip(orig) {
            *w = _mm256_add_epi32(*w, o);
        }

        let mp: &[[u8; 32]] = match mchunks.next() {
            Some(mc) if COPY => mc.as_chunks::<32>().0,
            _ => &[],
        };
        let (p, _) = chunk.as_chunks_mut::<32>();
        // `ONEOCTO(0..7)` then `ONEOCTO(8..15)`: block `i`'s words
        // 8h..8h+8 are bytes 64i + 32h.
        for h in 0..2 {
            let q = unpck(&z, 8 * h);
            let r = unpck(&z, 8 * h + 4);
            for i in 0..4 {
                let lo = _mm256_permute2x128_si256::<0x20>(q[i], r[i]);
                let hi = _mm256_permute2x128_si256::<0x31>(q[i], r[i]);
                xor32::<COPY>(mp, p, 2 * i + h, lo);
                xor32::<COPY>(mp, p, 2 * (i + 4) + h, hi);
            }
        }
    }
}

/// `ONEQUAD_UNPCK()` of words `w..w + 4`: in each 128-bit half, row `i`
/// holds those four words of block `i` (low half) and `i + 4` (high).
#[target_feature(enable = "avx2")]
#[inline]
fn unpck(z: &[__m256i; 16], w: usize) -> [__m256i; 4] {
    let t0 = _mm256_unpacklo_epi32(z[w], z[w + 1]);
    let t1 = _mm256_unpacklo_epi32(z[w + 2], z[w + 3]);
    let t2 = _mm256_unpackhi_epi32(z[w], z[w + 1]);
    let t3 = _mm256_unpackhi_epi32(z[w + 2], z[w + 3]);
    [
        _mm256_unpacklo_epi64(t0, t1),
        _mm256_unpackhi_epi64(t0, t1),
        _mm256_unpacklo_epi64(t2, t3),
        _mm256_unpackhi_epi64(t2, t3),
    ]
}
