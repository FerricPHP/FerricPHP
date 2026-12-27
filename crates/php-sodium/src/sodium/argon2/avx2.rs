// Derived from libsodium 1.0.18 src/libsodium/crypto_pwhash/argon2/argon2-fill-block-avx2.c
//   and blamka-round-avx2.h
//   Argon2 source code package, written by Daniel Dinu and Dmitry Khovratovich, 2015 (CC0-1.0)
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC AND CC0-1.0
//! `fill_segment_avx2()`: Argon2's block function with the 1 KiB block in
//! 32 256-bit registers, chosen at run time as libsodium's
//! `argon2_pick_best_implementation()` does.
//!
//! The row rounds work on two rows of the 8x16-word matrix at a time, the
//! column rounds on two columns, which `DIAGONALIZE_2()` reaches by
//! blending the halves of neighbouring registers.

use core::arch::x86_64::{
    __m256i, _mm256_add_epi64, _mm256_blend_epi32, _mm256_loadu_si256, _mm256_mul_epu32,
    _mm256_permute4x64_epi64, _mm256_setr_epi8, _mm256_setzero_si256, _mm256_shuffle_epi8,
    _mm256_srli_epi64, _mm256_storeu_si256, _mm256_xor_si256,
};
use core::hint::black_box;

use super::{Block, Instance, Kernel, Position, QWORDS_IN_BLOCK};

/// `_MM_SHUFFLE(z, y, x, w)`: the immediate that picks element `w` for
/// lane 0, `x` for lane 1, `y` for lane 2 and `z` for lane 3.
const fn mm_shuffle(z: i32, y: i32, x: i32, w: i32) -> i32 {
    (z << 6) | (y << 4) | (x << 2) | w
}

/// `ARGON2_HWORDS_IN_BLOCK`: 256-bit words in a block.
const HWORDS_IN_BLOCK: usize = QWORDS_IN_BLOCK / 4;

/// The previous block, in registers.
type State = [__m256i; HWORDS_IN_BLOCK];

/// The registers one `BLAKE2_ROUND_*()` works on: `A0, A1, B0, B1, C0,
/// C1, D0, D1`.
type Quarter = [__m256i; 8];

/// Whether this CPU runs [`fill_segment_avx2`] (`sodium_runtime_has_avx2()`).
pub(super) fn available() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
}

/// [`fill_segment_avx2`] when the CPU has AVX2; false, with nothing
/// done, when it has not.
pub(super) fn fill_segment(inst: &mut Instance, pos: Position, pseudo_rands: &mut [u64]) -> bool {
    if !available() {
        return false;
    }
    // SAFETY: the CPU has AVX2, detected at run time just above.
    unsafe { fill_segment_avx2(inst, pos, pseudo_rands) };
    true
}

/// `fill_segment_avx2()`.
#[target_feature(enable = "avx2")]
fn fill_segment_avx2(inst: &mut Instance, pos: Position, pseudo_rands: &mut [u64]) {
    let rot = Rot::new();
    Kernel {
        state: [_mm256_setzero_si256(); HWORDS_IN_BLOCK],
        load: |s: &mut State, b: &Block| load_block(s, b),
        fill: |s: &mut State, r: &Block, n: &mut Block, x: bool| fill_block(s, r, n, x, rot),
    }
    .fill_segment(inst, pos, pseudo_rands);
}

/// `_mm256_loadu_si256()` of four words.
// The pointer cast feeds `loadu`, which takes any alignment.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "avx2")]
fn loadu(w: &[u64; 4]) -> __m256i {
    // SAFETY: `w` is 32 readable bytes; `vmovdqu` needs no alignment.
    unsafe { _mm256_loadu_si256(w.as_ptr().cast::<__m256i>()) }
}

/// `_mm256_storeu_si256()` of four words.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "avx2")]
fn storeu(w: &mut [u64; 4], v: __m256i) {
    // SAFETY: `w` is 32 writable bytes; `vmovdqu` needs no alignment.
    unsafe {
        _mm256_storeu_si256(w.as_mut_ptr().cast::<__m256i>(), v);
    }
}

/// The `memcpy()` of a block into the state.
#[inline]
#[target_feature(enable = "avx2")]
fn load_block(state: &mut State, b: &Block) {
    let (w, _) = b.as_chunks::<4>();
    for (s, w) in state.iter_mut().zip(w) {
        *s = loadu(w);
    }
}

/// `fBlaMka()`: x + y + 2 * lo32(x) * lo32(y), in each 64-bit lane.
#[inline]
#[target_feature(enable = "avx2")]
fn fblamka(x: __m256i, y: __m256i) -> __m256i {
    let ml = _mm256_mul_epu32(x, y);
    _mm256_add_epi64(x, _mm256_add_epi64(y, _mm256_add_epi64(ml, ml)))
}

/// The byte shuffles of the 64-bit rotations by 16, 24 and 32 bits
/// (`rotr16()`, `rotr24()` and the `_mm256_shuffle_epi32()` of
/// `G1_AVX2()`).
///
/// They pass through [`black_box`], so that LLVM sees a `vpshufb` by an
/// unknown mask rather than a fixed shuffle.  Knowing the shuffle, it
/// moves the rotation in front of the XOR that feeds it and shuffles both
/// operands: up to four instructions where libsodium has one.
#[derive(Clone, Copy)]
struct Rot {
    r16: __m256i,
    r24: __m256i,
    r32: __m256i,
}

impl Rot {
    #[inline]
    #[target_feature(enable = "avx2")]
    fn new() -> Self {
        black_box(Rot {
            r16: _mm256_setr_epi8(
                2, 3, 4, 5, 6, 7, 0, 1, 10, 11, 12, 13, 14, 15, 8, 9, 2, 3, 4, 5, 6, 7, 0, 1, 10,
                11, 12, 13, 14, 15, 8, 9,
            ),
            r24: _mm256_setr_epi8(
                3, 4, 5, 6, 7, 0, 1, 2, 11, 12, 13, 14, 15, 8, 9, 10, 3, 4, 5, 6, 7, 0, 1, 2, 11,
                12, 13, 14, 15, 8, 9, 10,
            ),
            r32: _mm256_setr_epi8(
                4, 5, 6, 7, 0, 1, 2, 3, 12, 13, 14, 15, 8, 9, 10, 11, 4, 5, 6, 7, 0, 1, 2, 3, 12,
                13, 14, 15, 8, 9, 10, 11,
            ),
        })
    }
}

/// `G1_AVX2()`.
#[inline]
#[target_feature(enable = "avx2")]
fn g1(v: &mut Quarter, rot: Rot) {
    for k in 0..2 {
        let [a, b, c, d] = [k, 2 + k, 4 + k, 6 + k];
        v[a] = fblamka(v[a], v[b]);
        v[d] = _mm256_shuffle_epi8(_mm256_xor_si256(v[d], v[a]), rot.r32);
        v[c] = fblamka(v[c], v[d]);
        v[b] = _mm256_shuffle_epi8(_mm256_xor_si256(v[b], v[c]), rot.r24);
    }
}

/// `G2_AVX2()`.
#[inline]
#[target_feature(enable = "avx2")]
fn g2(v: &mut Quarter, rot: Rot) {
    for k in 0..2 {
        let [a, b, c, d] = [k, 2 + k, 4 + k, 6 + k];
        v[a] = fblamka(v[a], v[b]);
        v[d] = _mm256_shuffle_epi8(_mm256_xor_si256(v[d], v[a]), rot.r16);
        v[c] = fblamka(v[c], v[d]);
        let x = _mm256_xor_si256(v[b], v[c]);
        v[b] = _mm256_xor_si256(_mm256_srli_epi64::<63>(x), _mm256_add_epi64(x, x));
    }
}

/// `DIAGONALIZE_1()`: rotate the words of rows b, c and d.
#[inline]
#[target_feature(enable = "avx2")]
fn diagonalize_1(v: &mut Quarter) {
    for k in 0..2 {
        v[2 + k] = _mm256_permute4x64_epi64::<{ mm_shuffle(0, 3, 2, 1) }>(v[2 + k]);
        v[4 + k] = _mm256_permute4x64_epi64::<{ mm_shuffle(1, 0, 3, 2) }>(v[4 + k]);
        v[6 + k] = _mm256_permute4x64_epi64::<{ mm_shuffle(2, 1, 0, 3) }>(v[6 + k]);
    }
}

/// `UNDIAGONALIZE_1()`.
#[inline]
#[target_feature(enable = "avx2")]
fn undiagonalize_1(v: &mut Quarter) {
    for k in 0..2 {
        v[2 + k] = _mm256_permute4x64_epi64::<{ mm_shuffle(2, 1, 0, 3) }>(v[2 + k]);
        v[4 + k] = _mm256_permute4x64_epi64::<{ mm_shuffle(1, 0, 3, 2) }>(v[4 + k]);
        v[6 + k] = _mm256_permute4x64_epi64::<{ mm_shuffle(0, 3, 2, 1) }>(v[6 + k]);
    }
}

/// `DIAGONALIZE_2()`.
#[inline]
#[target_feature(enable = "avx2")]
fn diagonalize_2(v: &mut Quarter) {
    let [_, _, b0, b1, c0, c1, d0, d1] = *v;
    v[3] =
        _mm256_permute4x64_epi64::<{ mm_shuffle(2, 3, 0, 1) }>(_mm256_blend_epi32::<0xCC>(b0, b1));
    v[2] =
        _mm256_permute4x64_epi64::<{ mm_shuffle(2, 3, 0, 1) }>(_mm256_blend_epi32::<0x33>(b0, b1));
    v[4] = c1;
    v[5] = c0;
    v[6] =
        _mm256_permute4x64_epi64::<{ mm_shuffle(2, 3, 0, 1) }>(_mm256_blend_epi32::<0xCC>(d0, d1));
    v[7] =
        _mm256_permute4x64_epi64::<{ mm_shuffle(2, 3, 0, 1) }>(_mm256_blend_epi32::<0x33>(d0, d1));
}

/// `UNDIAGONALIZE_2()`.
#[inline]
#[target_feature(enable = "avx2")]
fn undiagonalize_2(v: &mut Quarter) {
    let [_, _, b0, b1, c0, c1, d0, d1] = *v;
    v[2] =
        _mm256_permute4x64_epi64::<{ mm_shuffle(2, 3, 0, 1) }>(_mm256_blend_epi32::<0xCC>(b0, b1));
    v[3] =
        _mm256_permute4x64_epi64::<{ mm_shuffle(2, 3, 0, 1) }>(_mm256_blend_epi32::<0x33>(b0, b1));
    v[4] = c1;
    v[5] = c0;
    v[6] =
        _mm256_permute4x64_epi64::<{ mm_shuffle(2, 3, 0, 1) }>(_mm256_blend_epi32::<0x33>(d0, d1));
    v[7] =
        _mm256_permute4x64_epi64::<{ mm_shuffle(2, 3, 0, 1) }>(_mm256_blend_epi32::<0xCC>(d0, d1));
}

/// `BLAKE2_ROUND_1()` (two rows, with `DIAGONALIZE_1()`) or
/// `BLAKE2_ROUND_2()` (two columns, with `DIAGONALIZE_2()`) on the state
/// registers listed in the `A0, A1, .., D1` order: a macro, so that the
/// rounds are expanded in [`fill_block`] at constant indices, as the C
/// macros are.
macro_rules! blake2_round {
    ($state:ident, $rot:ident, [$($i:literal),+], $diagonalize:ident, $undiagonalize:ident) => {{
        let mut v: Quarter = [$($state[$i]),+];
        g1(&mut v, $rot);
        g2(&mut v, $rot);
        $diagonalize(&mut v);
        g1(&mut v, $rot);
        g2(&mut v, $rot);
        $undiagonalize(&mut v);
        for (i, x) in [$($i),+].into_iter().zip(v) {
            $state[i] = x;
        }
    }};
}

/// `fill_block()`, and `fill_block_with_xor()` when `with_xor`.
#[inline]
#[target_feature(enable = "avx2")]
fn fill_block(state: &mut State, reference: &Block, next: &mut Block, with_xor: bool, rot: Rot) {
    let (r, _) = reference.as_chunks::<4>();
    let block_xy: State = if with_xor {
        let (n, _) = next.as_chunks::<4>();
        core::array::from_fn(|i| {
            state[i] = _mm256_xor_si256(state[i], loadu(&r[i]));
            _mm256_xor_si256(state[i], loadu(&n[i]))
        })
    } else {
        core::array::from_fn(|i| {
            state[i] = _mm256_xor_si256(state[i], loadu(&r[i]));
            state[i]
        })
    };
    blake2_round!(
        state,
        rot,
        [0, 4, 1, 5, 2, 6, 3, 7],
        diagonalize_1,
        undiagonalize_1
    );
    blake2_round!(
        state,
        rot,
        [8, 12, 9, 13, 10, 14, 11, 15],
        diagonalize_1,
        undiagonalize_1
    );
    blake2_round!(
        state,
        rot,
        [16, 20, 17, 21, 18, 22, 19, 23],
        diagonalize_1,
        undiagonalize_1
    );
    blake2_round!(
        state,
        rot,
        [24, 28, 25, 29, 26, 30, 27, 31],
        diagonalize_1,
        undiagonalize_1
    );
    blake2_round!(
        state,
        rot,
        [0, 4, 8, 12, 16, 20, 24, 28],
        diagonalize_2,
        undiagonalize_2
    );
    blake2_round!(
        state,
        rot,
        [1, 5, 9, 13, 17, 21, 25, 29],
        diagonalize_2,
        undiagonalize_2
    );
    blake2_round!(
        state,
        rot,
        [2, 6, 10, 14, 18, 22, 26, 30],
        diagonalize_2,
        undiagonalize_2
    );
    blake2_round!(
        state,
        rot,
        [3, 7, 11, 15, 19, 23, 27, 31],
        diagonalize_2,
        undiagonalize_2
    );
    let (n, _) = next.as_chunks_mut::<4>();
    for ((s, xy), n) in state.iter_mut().zip(&block_xy).zip(n) {
        *s = _mm256_xor_si256(*s, *xy);
        storeu(n, *s);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{random_blocks, segments_match_portable};
    use super::super::{fill_block_ref, Block};
    use super::{Rot, State, HWORDS_IN_BLOCK};
    use core::arch::x86_64::_mm256_setzero_si256;

    /// Two chained `fill_block()`s from random blocks, with and without
    /// the xor, against the portable ones.
    #[test]
    fn fill_block_matches_portable_on_random_inputs() {
        if !super::available() {
            return;
        }
        // SAFETY: the CPU has AVX2, checked just above.
        unsafe { check_fill_blocks() };
    }

    #[target_feature(enable = "avx2")]
    fn check_fill_blocks() {
        let blocks = random_blocks(0x00a2_d0c5, 4 * 64);
        for (k, b) in blocks.chunks(4).enumerate() {
            let with_xor = k % 2 == 1;
            let (mut want_state, mut want_next, mut want_next2) = (b[0], b[2], b[3]);
            fill_block_ref(&mut want_state, &b[1], &mut want_next, with_xor);
            fill_block_ref(&mut want_state, &b[0], &mut want_next2, with_xor);
            let mut state: State = [_mm256_setzero_si256(); HWORDS_IN_BLOCK];
            let (mut next, mut next2): (Block, Block) = (b[2], b[3]);
            let rot = Rot::new();
            super::load_block(&mut state, &b[0]);
            super::fill_block(&mut state, &b[1], &mut next, with_xor, rot);
            super::fill_block(&mut state, &b[0], &mut next2, with_xor, rot);
            assert_eq!(next, want_next, "block {k}");
            assert_eq!(next2, want_next2, "block {k}");
        }
    }

    #[test]
    fn whole_hashes_match_portable() {
        if !super::available() {
            return;
        }
        segments_match_portable(|inst, pos, r| assert!(super::fill_segment(inst, pos, r)));
    }
}
