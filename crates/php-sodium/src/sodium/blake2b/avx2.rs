// Derived from libsodium 1.0.18 src/libsodium/crypto_generichash/blake2b/ref/blake2b-compress-avx2.c
//   and blake2b-compress-avx2.h
//   BLAKE2 (crypto_generichash/blake2b): Jean-Philippe Aumasson, Christian Winnerlein,
//   Samuel Neves and Zooko Wilcox-O'Hearn (CC0-1.0)
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC AND CC0-1.0
//! `blake2b_compress_avx2()`: the `BLAKE2b` compression function with the
//! state's four rows in four 256-bit registers, chosen at run time as
//! libsodium's `blake2b_pick_best_implementation()` does.
//!
//! The diagonal step rotates rows a, c and d and leaves b in place, as
//! libsodium's does, so each lane of the diagonal step's message vectors
//! follows row b's word: `[σ14, σ8, σ10, σ12]` and `[σ15, σ9, σ11, σ13]`,
//! after the column step's `[σ0, σ2, σ4, σ6]` and `[σ1, σ3, σ5, σ7]`.
//!
//! The message is gathered differently from libsodium's
//! `blake2b-load-avx2.h`, which broadcasts each of the block's eight
//! 128-bit halves to a register of its own: here the block stays in four
//! registers, and each message vector is one in-lane shuffle of two
//! registers that hold the 128-bit halves it draws on (see [`msg`]).
//! Four registers fewer stay live through the rounds, and LLVM spills
//! far less.

use core::arch::x86_64::{
    __m256i, _mm256_add_epi64, _mm256_castpd_si256, _mm256_castsi256_pd, _mm256_loadu_si256,
    _mm256_or_si256, _mm256_permute2x128_si256, _mm256_permute4x64_epi64, _mm256_set_epi64x,
    _mm256_setr_epi8, _mm256_shuffle_epi8, _mm256_shuffle_pd, _mm256_srli_epi64,
    _mm256_storeu_si256, _mm256_xor_si256,
};
use core::hint::black_box;

use super::{BLOCKBYTES, IV, SIGMA};

/// `_MM_SHUFFLE(z, y, x, w)`: the immediate that picks element `w` for
/// lane 0, `x` for lane 1, `y` for lane 2 and `z` for lane 3.
const fn mm_shuffle(z: i32, y: i32, x: i32, w: i32) -> i32 {
    (z << 6) | (y << 4) | (x << 2) | w
}

/// Whether this CPU runs [`compress_avx2`] (`sodium_runtime_has_avx2()`).
pub(super) fn available() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
}

/// [`compress_avx2`] when the CPU has AVX2; false, with `h` untouched,
/// when it has not.
#[inline]
pub(super) fn compress(
    h: &mut [u64; 8],
    t: &[u64; 2],
    f: &[u64; 2],
    block: &[u8; BLOCKBYTES],
) -> bool {
    if !available() {
        return false;
    }
    // SAFETY: the CPU has AVX2, detected at run time just above.
    unsafe { compress_avx2(h, t, f, block, black_box(&ROT_MASKS)) };
    true
}

/// `LOADU()`: four words, unaligned.
// The pointer casts feed `loadu`, which takes any alignment.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "avx2")]
fn loadu(w: &[u64; 4]) -> __m256i {
    // SAFETY: `w` is 32 readable bytes; `vmovdqu` needs no alignment.
    unsafe { _mm256_loadu_si256(w.as_ptr().cast::<__m256i>()) }
}

/// `LOADU()` of 32 message bytes.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "avx2")]
fn loadu_bytes(b: &[u8; 32]) -> __m256i {
    // SAFETY: `b` is 32 readable bytes; `vmovdqu` needs no alignment.
    unsafe { _mm256_loadu_si256(b.as_ptr().cast::<__m256i>()) }
}

/// `STOREU()`: four words, unaligned.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "avx2")]
fn storeu(w: &mut [u64; 4], v: __m256i) {
    // SAFETY: `w` is 32 writable bytes; `vmovdqu` needs no alignment.
    unsafe {
        _mm256_storeu_si256(w.as_mut_ptr().cast::<__m256i>(), v);
    }
}

/// The byte shuffles of the 64-bit rotations by 16 and 32 bits (`ROT16()`
/// and the `_mm256_shuffle_epi32()` of `BLAKE2B_G1_V1()`), loaded from
/// [`ROT_MASKS`] through a reference LLVM cannot see into.
///
/// LLVM must see a `vpshufb` by an unknown mask here rather than a fixed
/// shuffle.  Row d, the operand of both, comes from a diagonal permute or
/// from the other rotation, and knowing both shuffles LLVM moves the
/// rotation in front of the XOR that feeds it, shuffling both of its
/// operands; and a known rotation by 16 it makes two word shuffles.
/// libsodium has one `vpshufb` (or `vpshufd`) for each.  The rotation by
/// 24 works on row b, which is never permuted, so its mask stays a
/// constant.
#[derive(Clone, Copy)]
struct Rot {
    r16: __m256i,
    r32: __m256i,
}

/// The masks of [`Rot`] as little-endian words: bytes `2, 3, .., 0, 1`
/// and `4, 5, .., 2, 3` of each word.
static ROT_MASKS: [[u64; 4]; 2] = [
    [
        0x0100_0706_0504_0302,
        0x0908_0f0e_0d0c_0b0a,
        0x0100_0706_0504_0302,
        0x0908_0f0e_0d0c_0b0a,
    ],
    [
        0x0302_0100_0706_0504,
        0x0b0a_0908_0f0e_0d0c,
        0x0302_0100_0706_0504,
        0x0b0a_0908_0f0e_0d0c,
    ],
];

/// `ROT24()`.
#[inline]
#[target_feature(enable = "avx2")]
fn rot24(x: __m256i) -> __m256i {
    _mm256_shuffle_epi8(
        x,
        _mm256_setr_epi8(
            3, 4, 5, 6, 7, 0, 1, 2, 11, 12, 13, 14, 15, 8, 9, 10, 3, 4, 5, 6, 7, 0, 1, 2, 11, 12,
            13, 14, 15, 8, 9, 10,
        ),
    )
}

/// `BLAKE2B_G1_V1()` on the rows `[a, b, c, d]`.
#[inline]
#[target_feature(enable = "avx2")]
fn g1(v: &mut [__m256i; 4], m: __m256i, rot: Rot) {
    let [a, b, c, d] = v;
    *a = _mm256_add_epi64(_mm256_add_epi64(*a, m), *b);
    *d = _mm256_shuffle_epi8(_mm256_xor_si256(*d, *a), rot.r32);
    *c = _mm256_add_epi64(*c, *d);
    *b = rot24(_mm256_xor_si256(*b, *c));
}

/// `BLAKE2B_G2_V1()` on the rows `[a, b, c, d]`.
#[inline]
#[target_feature(enable = "avx2")]
fn g2(v: &mut [__m256i; 4], m: __m256i, rot: Rot) {
    let [a, b, c, d] = v;
    *a = _mm256_add_epi64(_mm256_add_epi64(*a, m), *b);
    *d = _mm256_shuffle_epi8(_mm256_xor_si256(*d, *a), rot.r16);
    *c = _mm256_add_epi64(*c, *d);
    let x = _mm256_xor_si256(*b, *c);
    *b = _mm256_or_si256(_mm256_srli_epi64::<63>(x), _mm256_add_epi64(x, x));
}

/// `BLAKE2B_ROUND_V1()`: the column step, `BLAKE2B_DIAG_V1()`, the
/// diagonal step and `BLAKE2B_UNDIAG_V1()`, with the round's four message
/// vectors.
#[inline]
#[target_feature(enable = "avx2")]
fn round(rot: Rot, v: &mut [__m256i; 4], m: [__m256i; 4]) {
    g1(v, m[0], rot);
    g2(v, m[1], rot);
    v[0] = _mm256_permute4x64_epi64::<{ mm_shuffle(2, 1, 0, 3) }>(v[0]);
    v[3] = _mm256_permute4x64_epi64::<{ mm_shuffle(1, 0, 3, 2) }>(v[3]);
    v[2] = _mm256_permute4x64_epi64::<{ mm_shuffle(0, 3, 2, 1) }>(v[2]);
    g1(v, m[2], rot);
    g2(v, m[3], rot);
    v[0] = _mm256_permute4x64_epi64::<{ mm_shuffle(0, 3, 2, 1) }>(v[0]);
    v[3] = _mm256_permute4x64_epi64::<{ mm_shuffle(1, 0, 3, 2) }>(v[3]);
    v[2] = _mm256_permute4x64_epi64::<{ mm_shuffle(2, 1, 0, 3) }>(v[2]);
}

/// The `_mm256_permute2x128_si256()` selector that puts the 128-bit half
/// holding message word `x` in the low lane and the half holding `y` in
/// the high lane, from the registers `n[x / 4]` and `n[y / 4]`.
const fn halves(x: usize, y: usize) -> i32 {
    ((x / 2 % 2) | ((2 + y / 2 % 2) << 4)) as i32
}

/// The `_mm256_shuffle_pd()` immediate that takes words `w0` and `w2`
/// from the first operand and `w1` and `w3` from the second, each from
/// its 128-bit half.
const fn words(w0: usize, w1: usize, w2: usize, w3: usize) -> i32 {
    ((w0 % 2) | ((w1 % 2) << 1) | ((w2 % 2) << 2) | ((w3 % 2) << 3)) as i32
}

/// `_mm256_permute2x128_si256()`.
#[inline]
#[target_feature(enable = "avx2")]
fn permute2x128<const SEL: i32>(x: __m256i, y: __m256i) -> __m256i {
    _mm256_permute2x128_si256::<SEL>(x, y)
}

/// `_mm256_shuffle_pd()` on words.
#[inline]
#[target_feature(enable = "avx2")]
fn shuffle_words<const IMM: i32>(x: __m256i, y: __m256i) -> __m256i {
    _mm256_castpd_si256(_mm256_shuffle_pd::<IMM>(
        _mm256_castsi256_pd(x),
        _mm256_castsi256_pd(y),
    ))
}

/// The message vector of words `[w0, w1, w2, w3]` from the block in
/// registers `n` (words `4k..4k + 4` in `n[k]`): words `w0` and `w2` come
/// from a register holding their 128-bit halves in its low and high lane,
/// `w1` and `w3` from another, made by `vperm2i128` unless the halves are
/// already a register.  LLVM may lower the pair of shuffles to others,
/// and it shares the registers rounds have in common.
macro_rules! msg {
    ($n:ident, $w0:expr, $w1:expr, $w2:expr, $w3:expr) => {
        shuffle_words::<{ words($w0, $w1, $w2, $w3) }>(
            permute2x128::<{ halves($w0, $w2) }>($n[$w0 / 4], $n[$w2 / 4]),
            permute2x128::<{ halves($w1, $w3) }>($n[$w1 / 4], $n[$w3 / 4]),
        )
    };
}

/// `BLAKE2B_ROUND_V1()` for round `$r`, with its message vectors.
macro_rules! round {
    ($rot:ident, $v:ident, $n:ident, $r:literal) => {
        round(
            $rot,
            &mut $v,
            [
                msg!($n, SIGMA[$r][0], SIGMA[$r][2], SIGMA[$r][4], SIGMA[$r][6]),
                msg!($n, SIGMA[$r][1], SIGMA[$r][3], SIGMA[$r][5], SIGMA[$r][7]),
                msg!(
                    $n,
                    SIGMA[$r][14],
                    SIGMA[$r][8],
                    SIGMA[$r][10],
                    SIGMA[$r][12]
                ),
                msg!(
                    $n,
                    SIGMA[$r][15],
                    SIGMA[$r][9],
                    SIGMA[$r][11],
                    SIGMA[$r][13]
                ),
            ],
        )
    };
}

/// `blake2b_compress_avx2()`.
#[target_feature(enable = "avx2")]
fn compress_avx2(
    h: &mut [u64; 8],
    t: &[u64; 2],
    f: &[u64; 2],
    block: &[u8; BLOCKBYTES],
    masks: &[[u64; 4]; 2],
) {
    let (b, _) = block.as_chunks::<32>();
    let n = [
        loadu_bytes(&b[0]),
        loadu_bytes(&b[1]),
        loadu_bytes(&b[2]),
        loadu_bytes(&b[3]),
    ];
    let rot = Rot {
        r16: loadu(&masks[0]),
        r32: loadu(&masks[1]),
    };
    let iv0 = loadu(&[h[0], h[1], h[2], h[3]]);
    let iv1 = loadu(&[h[4], h[5], h[6], h[7]]);
    let mut v = [
        iv0,
        iv1,
        loadu(&[IV[0], IV[1], IV[2], IV[3]]),
        _mm256_xor_si256(
            loadu(&[IV[4], IV[5], IV[6], IV[7]]),
            _mm256_set_epi64x(f[1] as i64, f[0] as i64, t[1] as i64, t[0] as i64),
        ),
    ];
    round!(rot, v, n, 0);
    round!(rot, v, n, 1);
    round!(rot, v, n, 2);
    round!(rot, v, n, 3);
    round!(rot, v, n, 4);
    round!(rot, v, n, 5);
    round!(rot, v, n, 6);
    round!(rot, v, n, 7);
    round!(rot, v, n, 8);
    round!(rot, v, n, 9);
    round!(rot, v, n, 10);
    round!(rot, v, n, 11);
    let (hw, _) = h.as_chunks_mut::<4>();
    storeu(
        &mut hw[0],
        _mm256_xor_si256(_mm256_xor_si256(v[0], v[2]), iv0),
    );
    storeu(
        &mut hw[1],
        _mm256_xor_si256(_mm256_xor_si256(v[1], v[3]), iv1),
    );
}

#[cfg(test)]
mod tests {
    use super::super::tests::random_compress_inputs;
    use super::super::{compress_ref, BLOCKBYTES};

    #[test]
    fn matches_portable_on_random_inputs() {
        if !super::available() {
            return;
        }
        for (h, t, f, block) in random_compress_inputs(0xa7_2b, 4000) {
            let block: &[u8; BLOCKBYTES] = &block;
            let mut want = h;
            compress_ref(&mut want, &t, &f, block);
            let mut got = h;
            assert!(super::compress(&mut got, &t, &f, block));
            assert_eq!(got, want);
        }
    }
}
