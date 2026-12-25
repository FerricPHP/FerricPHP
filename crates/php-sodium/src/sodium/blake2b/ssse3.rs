// Derived from libsodium 1.0.18 src/libsodium/crypto_generichash/blake2b/ref/blake2b-compress-ssse3.c,
//   blake2b-compress-ssse3.h and blake2b-load-sse2.h
//   BLAKE2 reference source code package - optimized C implementations
//   Written in 2012 by Samuel Neves <sneves@dei.uc.pt> (CC0-1.0)
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC AND CC0-1.0
//! `blake2b_compress_ssse3()`: the `BLAKE2b` compression function with each
//! row of the state in two 128-bit registers, for CPUs with SSSE3 but not
//! AVX2.  The message words are paired in `SIGMA` order, as
//! `blake2b-load-sse2.h` spells out round by round.

use core::arch::x86_64::{
    __m128i, _mm_add_epi64, _mm_alignr_epi8, _mm_loadu_si128, _mm_set_epi64x, _mm_setr_epi8,
    _mm_shuffle_epi32, _mm_shuffle_epi8, _mm_srli_epi64, _mm_storeu_si128, _mm_xor_si128,
};

use super::{BLOCKBYTES, IV, SIGMA};

/// `_MM_SHUFFLE(z, y, x, w)`: the immediate that picks element `w` for
/// lane 0, `x` for lane 1, `y` for lane 2 and `z` for lane 3.
const fn mm_shuffle(z: i32, y: i32, x: i32, w: i32) -> i32 {
    (z << 6) | (y << 4) | (x << 2) | w
}

/// Whether this CPU runs [`compress_ssse3`] (`sodium_runtime_has_ssse3()`).
pub(super) fn available() -> bool {
    std::arch::is_x86_feature_detected!("ssse3")
}

/// [`compress_ssse3`] when the CPU has SSSE3; false, with `h` untouched,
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
    // SAFETY: the CPU has SSSE3, detected at run time just above.
    unsafe { compress_ssse3(h, t, f, block) };
    true
}

/// `LOADU()`: two words, unaligned.
// The pointer cast feeds `loadu`, which takes any alignment.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "ssse3")]
fn loadu(w: &[u64; 2]) -> __m128i {
    // SAFETY: `w` is 16 readable bytes; `movdqu` needs no alignment.
    unsafe { _mm_loadu_si128(w.as_ptr().cast::<__m128i>()) }
}

/// `STOREU()`: two words, unaligned.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "ssse3")]
fn storeu(w: &mut [u64; 2], v: __m128i) {
    // SAFETY: `w` is 16 writable bytes; `movdqu` needs no alignment.
    unsafe {
        _mm_storeu_si128(w.as_mut_ptr().cast::<__m128i>(), v);
    }
}

/// The state rows `row1l, row1h, .., row4l, row4h`.
type Rows = [__m128i; 8];

/// `G1()` (`rot` 32 then 24) or `G2()` (16 then 63) on both halves.
#[inline]
#[target_feature(enable = "ssse3")]
fn g(v: &mut Rows, b0: __m128i, b1: __m128i, second: bool) {
    let r16 = _mm_setr_epi8(2, 3, 4, 5, 6, 7, 0, 1, 10, 11, 12, 13, 14, 15, 8, 9);
    let r24 = _mm_setr_epi8(3, 4, 5, 6, 7, 0, 1, 2, 11, 12, 13, 14, 15, 8, 9, 10);
    for (half, m) in [(0, b0), (1, b1)] {
        let [a, b, c, d] = [half, 2 + half, 4 + half, 6 + half];
        v[a] = _mm_add_epi64(_mm_add_epi64(v[a], m), v[b]);
        let x = _mm_xor_si128(v[d], v[a]);
        v[d] = if second {
            _mm_shuffle_epi8(x, r16)
        } else {
            _mm_shuffle_epi32::<{ mm_shuffle(2, 3, 0, 1) }>(x)
        };
        v[c] = _mm_add_epi64(v[c], v[d]);
        let x = _mm_xor_si128(v[b], v[c]);
        v[b] = if second {
            _mm_xor_si128(_mm_srli_epi64::<63>(x), _mm_add_epi64(x, x))
        } else {
            _mm_shuffle_epi8(x, r24)
        };
    }
}

/// `DIAGONALIZE()`.
#[inline]
#[target_feature(enable = "ssse3")]
fn diagonalize(v: &mut Rows) {
    let [_, _, r2l, r2h, r3l, r3h, r4l, r4h] = *v;
    v[2] = _mm_alignr_epi8::<8>(r2h, r2l);
    v[3] = _mm_alignr_epi8::<8>(r2l, r2h);
    v[4] = r3h;
    v[5] = r3l;
    v[6] = _mm_alignr_epi8::<8>(r4l, r4h);
    v[7] = _mm_alignr_epi8::<8>(r4h, r4l);
}

/// `UNDIAGONALIZE()`.
#[inline]
#[target_feature(enable = "ssse3")]
fn undiagonalize(v: &mut Rows) {
    let [_, _, r2l, r2h, r3l, r3h, r4l, r4h] = *v;
    v[2] = _mm_alignr_epi8::<8>(r2l, r2h);
    v[3] = _mm_alignr_epi8::<8>(r2h, r2l);
    v[4] = r3h;
    v[5] = r3l;
    v[6] = _mm_alignr_epi8::<8>(r4h, r4l);
    v[7] = _mm_alignr_epi8::<8>(r4l, r4h);
}

/// `blake2b_compress_ssse3()`.
#[target_feature(enable = "ssse3")]
fn compress_ssse3(h: &mut [u64; 8], t: &[u64; 2], f: &[u64; 2], block: &[u8; BLOCKBYTES]) {
    let (words, _) = block.as_chunks::<8>();
    let mut m = [0u64; 16];
    for (m, w) in m.iter_mut().zip(words) {
        *m = u64::from_le_bytes(*w);
    }
    let (hw, _) = h.as_chunks_mut::<2>();
    let mut v: Rows = [
        loadu(&hw[0]),
        loadu(&hw[1]),
        loadu(&hw[2]),
        loadu(&hw[3]),
        loadu(&[IV[0], IV[1]]),
        loadu(&[IV[2], IV[3]]),
        _mm_xor_si128(loadu(&[IV[4], IV[5]]), loadu(t)),
        _mm_xor_si128(loadu(&[IV[6], IV[7]]), loadu(f)),
    ];
    for s in &SIGMA {
        // LOAD_MSG_r_k(): b0 and b1 pair the words of G 2k-2 and 2k.
        let pair = |lo: usize, hi: usize| _mm_set_epi64x(m[s[hi]] as i64, m[s[lo]] as i64);
        g(&mut v, pair(0, 2), pair(4, 6), false);
        g(&mut v, pair(1, 3), pair(5, 7), true);
        diagonalize(&mut v);
        g(&mut v, pair(8, 10), pair(12, 14), false);
        g(&mut v, pair(9, 11), pair(13, 15), true);
        undiagonalize(&mut v);
    }
    for (i, w) in hw.iter_mut().enumerate() {
        let x = _mm_xor_si128(_mm_xor_si128(loadu(w), v[i]), v[i + 4]);
        storeu(w, x);
    }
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
        for (h, t, f, block) in random_compress_inputs(0x55_e3, 4000) {
            let block: &[u8; BLOCKBYTES] = &block;
            let mut want = h;
            compress_ref(&mut want, &t, &f, block);
            let mut got = h;
            assert!(super::compress(&mut got, &t, &f, block));
            assert_eq!(got, want);
        }
    }
}
