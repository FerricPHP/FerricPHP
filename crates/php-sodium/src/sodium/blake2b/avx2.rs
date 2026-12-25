// Derived from libsodium 1.0.18 src/libsodium/crypto_generichash/blake2b/ref/blake2b-compress-avx2.c,
//   blake2b-compress-avx2.h and blake2b-load-avx2.h
//   BLAKE2 (crypto_generichash/blake2b): Jean-Philippe Aumasson, Christian Winnerlein,
//   Samuel Neves and Zooko Wilcox-O'Hearn (CC0-1.0)
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC AND CC0-1.0
//! `blake2b_compress_avx2()`: the `BLAKE2b` compression function with the
//! state's four rows in four 256-bit registers, chosen at run time as
//! libsodium's `blake2b_pick_best_implementation()` does.
//!
//! The diagonal step rotates rows a, c and d and leaves b in place, so the
//! message words are not loaded in `SIGMA` order: each of the 48 message
//! vectors is assembled from the eight 128-bit halves of the block by the
//! unpack/align/blend recipes of `blake2b-load-avx2.h`.

use core::arch::x86_64::{
    __m128i, __m256i, _mm256_add_epi64, _mm256_alignr_epi8, _mm256_blend_epi32,
    _mm256_broadcastsi128_si256, _mm256_loadu_si256, _mm256_or_si256, _mm256_permute4x64_epi64,
    _mm256_set_epi64x, _mm256_setr_epi8, _mm256_shuffle_epi32, _mm256_shuffle_epi8,
    _mm256_srli_epi64, _mm256_storeu_si256, _mm256_unpackhi_epi64, _mm256_unpacklo_epi64,
    _mm256_xor_si256, _mm_loadu_si128,
};

use super::{BLOCKBYTES, IV};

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
    unsafe { compress_avx2(h, t, f, block) };
    true
}

/// `LOADU()`: four words, unaligned.
// The pointer cast feeds `loadu`, which takes any alignment.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "avx2")]
fn loadu(w: &[u64; 4]) -> __m256i {
    // SAFETY: `w` is 32 readable bytes; `vmovdqu` needs no alignment.
    unsafe { _mm256_loadu_si256(w.as_ptr().cast::<__m256i>()) }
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

/// `_mm256_broadcastsi128_si256(LOADU128())`: two message words in both
/// 128-bit lanes.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "avx2")]
fn broadcast(b: &[u8; 16]) -> __m256i {
    // SAFETY: `b` is 16 readable bytes; `vmovdqu` needs no alignment.
    _mm256_broadcastsi128_si256(unsafe { _mm_loadu_si128(b.as_ptr().cast::<__m128i>()) })
}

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

/// `ROT16()`.
#[inline]
#[target_feature(enable = "avx2")]
fn rot16(x: __m256i) -> __m256i {
    _mm256_shuffle_epi8(
        x,
        _mm256_setr_epi8(
            2, 3, 4, 5, 6, 7, 0, 1, 10, 11, 12, 13, 14, 15, 8, 9, 2, 3, 4, 5, 6, 7, 0, 1, 10, 11,
            12, 13, 14, 15, 8, 9,
        ),
    )
}

/// `BLAKE2B_G1_V1()` on the rows `[a, b, c, d]`.
#[inline]
#[target_feature(enable = "avx2")]
fn g1(v: &mut [__m256i; 4], m: __m256i) {
    let [a, b, c, d] = v;
    *a = _mm256_add_epi64(_mm256_add_epi64(*a, m), *b);
    *d = _mm256_shuffle_epi32::<{ mm_shuffle(2, 3, 0, 1) }>(_mm256_xor_si256(*d, *a));
    *c = _mm256_add_epi64(*c, *d);
    *b = rot24(_mm256_xor_si256(*b, *c));
}

/// `BLAKE2B_G2_V1()` on the rows `[a, b, c, d]`.
#[inline]
#[target_feature(enable = "avx2")]
fn g2(v: &mut [__m256i; 4], m: __m256i) {
    let [a, b, c, d] = v;
    *a = _mm256_add_epi64(_mm256_add_epi64(*a, m), *b);
    *d = rot16(_mm256_xor_si256(*d, *a));
    *c = _mm256_add_epi64(*c, *d);
    let x = _mm256_xor_si256(*b, *c);
    *b = _mm256_or_si256(_mm256_srli_epi64::<63>(x), _mm256_add_epi64(x, x));
}

/// `BLAKE2B_ROUND_V1()`: the column step, `BLAKE2B_DIAG_V1()`, the
/// diagonal step and `BLAKE2B_UNDIAG_V1()`, with the round's four message
/// vectors.
#[inline]
#[target_feature(enable = "avx2")]
fn round(v: &mut [__m256i; 4], m: [__m256i; 4]) {
    g1(v, m[0]);
    g2(v, m[1]);
    v[0] = _mm256_permute4x64_epi64::<{ mm_shuffle(2, 1, 0, 3) }>(v[0]);
    v[3] = _mm256_permute4x64_epi64::<{ mm_shuffle(1, 0, 3, 2) }>(v[3]);
    v[2] = _mm256_permute4x64_epi64::<{ mm_shuffle(0, 3, 2, 1) }>(v[2]);
    g1(v, m[2]);
    g2(v, m[3]);
    v[0] = _mm256_permute4x64_epi64::<{ mm_shuffle(0, 3, 2, 1) }>(v[0]);
    v[3] = _mm256_permute4x64_epi64::<{ mm_shuffle(1, 0, 3, 2) }>(v[3]);
    v[2] = _mm256_permute4x64_epi64::<{ mm_shuffle(2, 1, 0, 3) }>(v[2]);
}

/// One half of a `BLAKE2B_LOAD_MSG_r_k()` recipe: `lo`/`hi` unpack the
/// low/high words of two message vectors, `al` is `alignr(x, y, 8)`, `bl`
/// is `blend_epi32(x, y, 0x33)` and `sh` swaps a vector's two words.
macro_rules! half {
    (lo $x:ident $y:ident) => {
        _mm256_unpacklo_epi64($x, $y)
    };
    (hi $x:ident $y:ident) => {
        _mm256_unpackhi_epi64($x, $y)
    };
    (al $x:ident $y:ident) => {
        _mm256_alignr_epi8::<8>($x, $y)
    };
    (bl $x:ident $y:ident) => {
        _mm256_blend_epi32::<0x33>($x, $y)
    };
    (sh $x:ident) => {
        _mm256_shuffle_epi32::<{ mm_shuffle(1, 0, 3, 2) }>($x)
    };
}

/// The four `BLAKE2B_LOAD_MSG_r_1()`..`_4()` of a round: each message
/// vector takes its low 128 bits from `t0` and its high 128 from `t1`.
macro_rules! msg {
    ($($o0:ident $($x:ident)+, $o1:ident $($y:ident)+);+ $(;)?) => {
        [$(_mm256_blend_epi32::<0xF0>(half!($o0 $($x)+), half!($o1 $($y)+))),+]
    };
}

/// `blake2b_compress_avx2()`.
#[target_feature(enable = "avx2")]
fn compress_avx2(h: &mut [u64; 8], t: &[u64; 2], f: &[u64; 2], block: &[u8; BLOCKBYTES]) {
    let (b, _) = block.as_chunks::<16>();
    let (m0, m1, m2, m3) = (
        broadcast(&b[0]),
        broadcast(&b[1]),
        broadcast(&b[2]),
        broadcast(&b[3]),
    );
    let (m4, m5, m6, m7) = (
        broadcast(&b[4]),
        broadcast(&b[5]),
        broadcast(&b[6]),
        broadcast(&b[7]),
    );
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
    round(
        &mut v,
        msg![lo m0 m1, lo m2 m3; hi m0 m1, hi m2 m3; lo m7 m4, lo m5 m6; hi m7 m4, hi m5 m6],
    );
    round(
        &mut v,
        msg![lo m7 m2, hi m4 m6; lo m5 m4, al m3 m7; hi m2 m0, bl m5 m0; al m6 m1, bl m3 m1],
    );
    round(
        &mut v,
        msg![al m6 m5, hi m2 m7; lo m4 m0, bl m6 m1; al m5 m4, hi m1 m3; lo m2 m7, bl m0 m3],
    );
    round(
        &mut v,
        msg![hi m3 m1, hi m6 m5; hi m4 m0, lo m6 m7; al m1 m7, sh m2; lo m4 m3, lo m5 m0],
    );
    round(
        &mut v,
        msg![hi m4 m2, lo m1 m5; bl m3 m0, bl m7 m2; al m7 m1, al m3 m5; hi m6 m0, lo m6 m4],
    );
    round(
        &mut v,
        msg![lo m1 m3, lo m0 m4; lo m6 m5, hi m5 m1; al m2 m0, hi m3 m7; hi m4 m6, al m7 m2],
    );
    round(
        &mut v,
        msg![bl m0 m6, lo m7 m2; hi m2 m7, al m5 m6; lo m4 m0, bl m4 m3; hi m5 m3, sh m1],
    );
    round(
        &mut v,
        msg![hi m6 m3, bl m1 m6; al m7 m5, hi m0 m4; bl m2 m1, al m4 m7; lo m5 m0, lo m2 m3],
    );
    round(
        &mut v,
        msg![lo m3 m7, al m0 m5; hi m7 m4, al m4 m1; lo m5 m6, hi m6 m0; al m1 m2, al m2 m3],
    );
    round(
        &mut v,
        msg![lo m5 m4, hi m3 m0; lo m1 m2, bl m2 m3; hi m6 m7, hi m4 m1; bl m5 m0, lo m7 m6],
    );
    // Rounds 10 and 11 repeat rounds 0 and 1.
    round(
        &mut v,
        msg![lo m0 m1, lo m2 m3; hi m0 m1, hi m2 m3; lo m7 m4, lo m5 m6; hi m7 m4, hi m5 m6],
    );
    round(
        &mut v,
        msg![lo m7 m2, hi m4 m6; lo m5 m4, al m3 m7; hi m2 m0, bl m5 m0; al m6 m1, bl m3 m1],
    );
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
