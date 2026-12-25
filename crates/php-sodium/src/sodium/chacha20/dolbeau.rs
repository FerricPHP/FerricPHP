// Derived from libsodium 1.0.18 src/libsodium/crypto_stream/chacha20/dolbeau/chacha20_dolbeau-ssse3.c,
//   chacha20_dolbeau-avx2.c, u0.h, u1.h, u4.h and u8.h, and the implementation
//   picker of crypto_stream/chacha20/stream_chacha20.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
//   (the vectorized ChaCha20 of Romain Dolbeau, after D. J. Bernstein's
//   public-domain chacha-merged.c, as libsodium's AUTHORS credits it)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! Romain Dolbeau's SSSE3 and AVX2 `ChaCha20` kernels, picked at run time
//! as `_crypto_stream_chacha20_pick_best_implementation()` picks them:
//! AVX2 when the CPU has it, else SSSE3, else the portable code.
//!
//! `chacha20_encrypt_bytes()` takes eight blocks at a time with AVX2
//! (`u8.h`), then four with SSSE3 (`u4.h`), then one (`u1.h`), then the
//! partial last block (`u0.h`). The block counter is the 64-bit pair of
//! words 12 and 13 throughout, carrying from 12 into 13 in both the
//! original and the IETF form, as the portable code does.

use core::arch::x86_64::{
    __m128i, __m256i, _mm256_add_epi32, _mm256_broadcastsi128_si256, _mm256_loadu_si256,
    _mm256_or_si256, _mm256_permute2x128_si256, _mm256_set1_epi32, _mm256_set_epi32,
    _mm256_shuffle_epi8, _mm256_slli_epi32, _mm256_srli_epi32, _mm256_storeu_si256,
    _mm256_unpackhi_epi32, _mm256_unpackhi_epi64, _mm256_unpacklo_epi32, _mm256_unpacklo_epi64,
    _mm256_xor_si256, _mm_add_epi32, _mm_loadu_si128, _mm_or_si128, _mm_set1_epi32, _mm_set_epi32,
    _mm_set_epi8, _mm_shuffle_epi32, _mm_shuffle_epi8, _mm_slli_epi32, _mm_srli_epi32,
    _mm_storeu_si128, _mm_unpackhi_epi32, _mm_unpackhi_epi64, _mm_unpacklo_epi32,
    _mm_unpacklo_epi64, _mm_xor_si128,
};

/// The two kernels, for the dispatcher and the tests.
#[derive(Clone, Copy, Debug)]
pub(super) enum Kernel {
    Avx2,
    Ssse3,
}

/// `chacha20_encrypt_bytes()` in place with `kernel`, when the CPU has
/// it: `x` is the `chacha_ctx` input block, advanced past every whole
/// block of `data`. Returns `false`, having done nothing, when the CPU
/// lacks it.
pub(super) fn encrypt_with(kernel: Kernel, x: &mut [u32; 16], data: &mut [u8]) -> bool {
    run::<false>(kernel, x, &[], data)
}

/// `chacha20_encrypt_bytes()` from `m` into `c`, as long as `m`, as C
/// calls it with separate buffers; otherwise as `encrypt_with`.
pub(super) fn xor_with(kernel: Kernel, x: &mut [u32; 16], m: &[u8], c: &mut [u8]) -> bool {
    assert_eq!(m.len(), c.len(), "the output is as long as the message");
    run::<true>(kernel, x, m, c)
}

/// The dispatcher of both: the message is `m` when the kernel copies
/// (`COPY`), else `c` itself, and `m` is empty.
fn run<const COPY: bool>(kernel: Kernel, x: &mut [u32; 16], m: &[u8], c: &mut [u8]) -> bool {
    match kernel {
        Kernel::Avx2 if is_x86_feature_detected!("avx2") => {
            // SAFETY: the CPU has AVX2, as was just checked.
            unsafe { encrypt_avx2::<COPY>(x, m, c) };
            true
        }
        Kernel::Ssse3 if is_x86_feature_detected!("ssse3") => {
            // SAFETY: the CPU has SSSE3, as was just checked.
            unsafe { encrypt_ssse3::<COPY>(x, m, c) };
            true
        }
        _ => false,
    }
}

/// `chacha20_encrypt_bytes()` in place on the best kernel the CPU has;
/// `false` when it has neither, and the portable code must run.
pub(super) fn encrypt_bytes(x: &mut [u32; 16], data: &mut [u8]) -> bool {
    encrypt_with(Kernel::Avx2, x, data) || encrypt_with(Kernel::Ssse3, x, data)
}

/// `encrypt_bytes` from `m` into `c`.
pub(super) fn xor_bytes(x: &mut [u32; 16], m: &[u8], c: &mut [u8]) -> bool {
    xor_with(Kernel::Avx2, x, m, c) || xor_with(Kernel::Ssse3, x, m, c)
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

/// The `P`-byte pieces of chunk `i` of `m`, as `split` gave them.
fn pieces<const COPY: bool, const N: usize, const P: usize>(m: &[[u8; N]], i: usize) -> &[[u8; P]] {
    if COPY {
        m[i].as_chunks::<P>().0
    } else {
        &[]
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

/// The byte shuffles of the 16- and 8-bit rotations (`rot16`, `rot8`).
///
/// They go through `black_box`: with the constants in view LLVM rewrites
/// the 16-bit rotation as `pshuflw` + `pshufhw`, and pushes the 8-bit one
/// through the XOR before it as two `pshufb`, each one instruction more
/// than C's single `pshufb`.
#[target_feature(enable = "ssse3")]
#[inline]
fn masks4() -> (__m128i, __m128i) {
    core::hint::black_box((
        _mm_set_epi8(13, 12, 15, 14, 9, 8, 11, 10, 5, 4, 7, 6, 1, 0, 3, 2),
        _mm_set_epi8(14, 13, 12, 15, 10, 9, 8, 11, 6, 5, 4, 7, 2, 1, 0, 3),
    ))
}

/// `masks4` for the 256-bit vectors.
#[target_feature(enable = "avx2")]
#[inline]
fn masks8() -> (__m256i, __m256i) {
    let (rot16, rot8) = masks4();
    (
        _mm256_broadcastsi128_si256(rot16),
        _mm256_broadcastsi128_si256(rot8),
    )
}

/// `VEC4_ROT()`: each 32-bit lane rotated left by `L` (`R` is `32 - L`).
#[target_feature(enable = "sse2")]
#[inline]
fn rotl4<const L: i32, const R: i32>(a: __m128i) -> __m128i {
    _mm_or_si128(_mm_slli_epi32::<L>(a), _mm_srli_epi32::<R>(a))
}

/// `VEC8_ROT()`.
#[target_feature(enable = "avx2")]
#[inline]
fn rotl8<const L: i32, const R: i32>(a: __m256i) -> __m256i {
    _mm256_or_si256(_mm256_slli_epi32::<L>(a), _mm256_srli_epi32::<R>(a))
}

/// One `VEC8_ROUND_SEQ()`: four quarter rounds over the vectors of `$v`,
/// line by line (`VEC8_LINE1()`..`VEC8_LINE4()`), with the 16- and 8-bit
/// rotations as byte shuffles.
macro_rules! round_seq {
    ($v:ident, $add:ident, $xor:ident, $shuf:ident, $rotl:ident, $r16:ident, $r8:ident,
     $([$a:literal, $b:literal, $c:literal, $d:literal]),+) => {
        $( $v[$a] = $add($v[$a], $v[$b]); $v[$d] = $shuf($xor($v[$d], $v[$a]), $r16); )+
        $( $v[$c] = $add($v[$c], $v[$d]); $v[$b] = $rotl::<12, 20>($xor($v[$b], $v[$c])); )+
        $( $v[$a] = $add($v[$a], $v[$b]); $v[$d] = $shuf($xor($v[$d], $v[$a]), $r8); )+
        $( $v[$c] = $add($v[$c], $v[$d]); $v[$b] = $rotl::<7, 25>($xor($v[$b], $v[$c])); )+
    };
}

/// Ten double rounds over word-sliced blocks (`$v[i]` is word `i` of
/// every block), two to a pass of the loop: the 16 vectors and the
/// temporaries outnumber the registers, and each pass ends with moves
/// that put them back where it started.
macro_rules! rounds {
    ($v:ident, $add:ident, $xor:ident, $shuf:ident, $rotl:ident, $r16:ident, $r8:ident) => {
        for _ in 0..5 {
            double_round!($v, $add, $xor, $shuf, $rotl, $r16, $r8);
            double_round!($v, $add, $xor, $shuf, $rotl, $r16, $r8);
        }
    };
}

/// One double round: the columns, then the diagonals.
macro_rules! double_round {
    ($v:ident, $add:ident, $xor:ident, $shuf:ident, $rotl:ident, $r16:ident, $r8:ident) => {{
        round_seq!(
            $v,
            $add,
            $xor,
            $shuf,
            $rotl,
            $r16,
            $r8,
            [0, 4, 8, 12],
            [1, 5, 9, 13],
            [2, 6, 10, 14],
            [3, 7, 11, 15]
        );
        round_seq!(
            $v,
            $add,
            $xor,
            $shuf,
            $rotl,
            $r16,
            $r8,
            [0, 5, 10, 15],
            [1, 6, 11, 12],
            [2, 7, 8, 13],
            [3, 4, 9, 14]
        );
    }};
}

/// The 64-bit block counter of words 12 and 13.
fn counter(x: &[u32; 16]) -> u64 {
    u64::from(x[12]) | (u64::from(x[13]) << 32)
}

fn set_counter(x: &mut [u32; 16], c: u64) {
    x[12] = c as u32;
    x[13] = (c >> 32) as u32;
}

/// The AVX2 kernel: `u8.h`, then the SSSE3 kernel for the rest.
#[target_feature(enable = "avx2")]
fn encrypt_avx2<const COPY: bool>(x: &mut [u32; 16], m: &[u8], c: &mut [u8]) {
    let (blocks, rest) = c.as_chunks_mut::<512>();
    let (mblocks, mrest) = split::<COPY, 512>(m);
    if !blocks.is_empty() {
        u8_blocks::<COPY>(x, mblocks, blocks);
    }
    encrypt_ssse3_avx2::<COPY>(x, mrest, rest);
}

/// The SSE part of the kernels (`u4.h`, `u1.h`, `u0.h`), compiled twice
/// as C compiles those headers twice: for the SSSE3 kernel, and with
/// AVX2 for the end of the AVX2 kernel, where the three-operand AVX
/// encoding spares the register copies of two-operand SSE.
macro_rules! sse_kernel {
    ($feature:literal, $encrypt:ident, $block1:ident, $u4:ident) => {
        /// The SSSE3 kernel: `u4.h`, `u1.h` and `u0.h`.
        ///
        /// Out of line: inlined into the AVX2 kernel, it changes how the
        /// registers of the eight-block loop there are allocated.
        #[target_feature(enable = $feature)]
        #[inline(never)]
        fn $encrypt<const COPY: bool>(x: &mut [u32; 16], m: &[u8], c: &mut [u8]) {
            let (blocks4, rest) = c.as_chunks_mut::<256>();
            let (m4, mrest) = split::<COPY, 256>(m);
            if !blocks4.is_empty() {
                $u4::<COPY>(x, m4, blocks4);
            }
            let (blocks1, tail) = rest.as_chunks_mut::<64>();
            let (m1, mtail) = split::<COPY, 64>(mrest);
            for (i, b) in blocks1.iter_mut().enumerate() {
                let mp = pieces::<COPY, 64, 16>(m1, i);
                let (p, _) = b.as_chunks_mut::<16>();
                for (r, k) in $block1(x).into_iter().enumerate() {
                    xor16::<COPY>(mp, p, r, k);
                }
                set_counter(x, counter(x).wrapping_add(1));
            }
            if !tail.is_empty() {
                let mut partial = [[0u8; 16]; 4];
                for (p, k) in partial.iter_mut().zip($block1(x)) {
                    store(p, k);
                }
                let ks = partial.as_flattened();
                if COPY {
                    for ((d, s), k) in tail.iter_mut().zip(mtail).zip(ks) {
                        *d = s ^ k;
                    }
                } else {
                    for (d, k) in tail.iter_mut().zip(ks) {
                        *d ^= k;
                    }
                }
            }
        }

        /// `u1.h`: the keystream block of `x` as four rows, the rows rotated
        /// between the column and the diagonal rounds.
        #[target_feature(enable = $feature)]
        fn $block1(x: &[u32; 16]) -> [__m128i; 4] {
            let (rot16, rot8) = masks4();
            let row = |i: usize| {
                _mm_set_epi32(
                    x[i + 3] as i32,
                    x[i + 2] as i32,
                    x[i + 1] as i32,
                    x[i] as i32,
                )
            };
            let input = [row(0), row(4), row(8), row(12)];
            let [mut x0, mut x1, mut x2, mut x3] = input;
            for _ in 0..10 {
                x0 = _mm_add_epi32(x0, x1);
                x3 = _mm_shuffle_epi8(_mm_xor_si128(x3, x0), rot16);
                x2 = _mm_add_epi32(x2, x3);
                x1 = rotl4::<12, 20>(_mm_xor_si128(x1, x2));
                x0 = _mm_add_epi32(x0, x1);
                x3 = _mm_xor_si128(x3, x0);
                x0 = _mm_shuffle_epi32::<0x93>(x0);
                x3 = _mm_shuffle_epi8(x3, rot8);
                x2 = _mm_add_epi32(x2, x3);
                x3 = _mm_shuffle_epi32::<0x4e>(x3);
                x1 = _mm_xor_si128(x1, x2);
                x2 = _mm_shuffle_epi32::<0x39>(x2);
                x1 = rotl4::<7, 25>(x1);

                x0 = _mm_add_epi32(x0, x1);
                x3 = _mm_shuffle_epi8(_mm_xor_si128(x3, x0), rot16);
                x2 = _mm_add_epi32(x2, x3);
                x1 = rotl4::<12, 20>(_mm_xor_si128(x1, x2));
                x0 = _mm_add_epi32(x0, x1);
                x3 = _mm_xor_si128(x3, x0);
                x0 = _mm_shuffle_epi32::<0x39>(x0);
                x3 = _mm_shuffle_epi8(x3, rot8);
                x2 = _mm_add_epi32(x2, x3);
                x3 = _mm_shuffle_epi32::<0x4e>(x3);
                x1 = _mm_xor_si128(x1, x2);
                x2 = _mm_shuffle_epi32::<0x93>(x2);
                x1 = rotl4::<7, 25>(x1);
            }
            [
                _mm_add_epi32(x0, input[0]),
                _mm_add_epi32(x1, input[1]),
                _mm_add_epi32(x2, input[2]),
                _mm_add_epi32(x3, input[3]),
            ]
        }

        /// `u4.h`: four blocks at a time, word-sliced, then transposed back
        /// (`ONEQUAD_TRANSPOSE()`) and XOR-ed into `chunks` (from `m`, when the
        /// kernel copies).
        #[target_feature(enable = $feature)]
        fn $u4<const COPY: bool>(x: &mut [u32; 16], m: &[[u8; 256]], chunks: &mut [[u8; 256]]) {
            let (rot16, rot8) = masks4();
            let mut orig = [_mm_set1_epi32(0); 16];
            for (o, &w) in orig.iter_mut().zip(x.iter()) {
                *o = _mm_set1_epi32(w as i32);
            }
            // The message chunks beside the output ones when the kernel copies.
            let mut mchunks = m.iter();
            for chunk in chunks.iter_mut() {
                let c = counter(x);
                let ctr: [u64; 4] = [0, 1, 2, 3].map(|i| c.wrapping_add(i));
                orig[12] =
                    _mm_set_epi32(ctr[3] as i32, ctr[2] as i32, ctr[1] as i32, ctr[0] as i32);
                orig[13] = _mm_set_epi32(
                    (ctr[3] >> 32) as i32,
                    (ctr[2] >> 32) as i32,
                    (ctr[1] >> 32) as i32,
                    (ctr[0] >> 32) as i32,
                );
                set_counter(x, c.wrapping_add(4));

                let mut v = orig;
                rounds!(
                    v,
                    _mm_add_epi32,
                    _mm_xor_si128,
                    _mm_shuffle_epi8,
                    rotl4,
                    rot16,
                    rot8
                );

                let mp: &[[u8; 16]] = match mchunks.next() {
                    Some(mc) if COPY => mc.as_chunks::<16>().0,
                    _ => &[],
                };
                let (p, _) = chunk.as_chunks_mut::<16>();
                for g in 0..4 {
                    let a = _mm_add_epi32(v[4 * g], orig[4 * g]);
                    let b = _mm_add_epi32(v[4 * g + 1], orig[4 * g + 1]);
                    let c = _mm_add_epi32(v[4 * g + 2], orig[4 * g + 2]);
                    let d = _mm_add_epi32(v[4 * g + 3], orig[4 * g + 3]);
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

sse_kernel!("ssse3", encrypt_ssse3, block1, u4_blocks);
sse_kernel!("avx2", encrypt_ssse3_avx2, block1_avx2, u4_blocks_avx2);

/// `u8.h`: eight blocks at a time, transposed back with `ONEOCTO()`.
#[target_feature(enable = "avx2")]
fn u8_blocks<const COPY: bool>(x: &mut [u32; 16], m: &[[u8; 512]], chunks: &mut [[u8; 512]]) {
    let (rot16, rot8) = masks8();
    let mut orig = [_mm256_set1_epi32(0); 16];
    for (o, &w) in orig.iter_mut().zip(x.iter()) {
        *o = _mm256_set1_epi32(w as i32);
    }
    // The message chunks beside the output ones when the kernel copies.
    let mut mchunks = m.iter();
    for chunk in chunks.iter_mut() {
        let c = counter(x);
        let ctr: [u64; 8] = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| c.wrapping_add(i));
        let lo = ctr.map(|c| c as i32);
        let hi = ctr.map(|c| (c >> 32) as i32);
        orig[12] = _mm256_set_epi32(lo[7], lo[6], lo[5], lo[4], lo[3], lo[2], lo[1], lo[0]);
        orig[13] = _mm256_set_epi32(hi[7], hi[6], hi[5], hi[4], hi[3], hi[2], hi[1], hi[0]);
        set_counter(x, c.wrapping_add(8));

        let mut v = orig;
        rounds!(
            v,
            _mm256_add_epi32,
            _mm256_xor_si256,
            _mm256_shuffle_epi8,
            rotl8,
            rot16,
            rot8
        );
        for (w, o) in v.iter_mut().zip(orig) {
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
            let q = unpck(&v, 8 * h);
            let r = unpck(&v, 8 * h + 4);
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
fn unpck(v: &[__m256i; 16], w: usize) -> [__m256i; 4] {
    let t0 = _mm256_unpacklo_epi32(v[w], v[w + 1]);
    let t1 = _mm256_unpacklo_epi32(v[w + 2], v[w + 3]);
    let t2 = _mm256_unpackhi_epi32(v[w], v[w + 1]);
    let t3 = _mm256_unpackhi_epi32(v[w + 2], v[w + 3]);
    [
        _mm256_unpacklo_epi64(t0, t1),
        _mm256_unpackhi_epi64(t0, t1),
        _mm256_unpacklo_epi64(t2, t3),
        _mm256_unpackhi_epi64(t2, t3),
    ]
}
