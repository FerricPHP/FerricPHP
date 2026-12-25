// Derived from libsodium 1.0.18 src/libsodium/crypto_pwhash/argon2/argon2-fill-block-ssse3.c
//   and blamka-round-ssse3.h
//   Argon2 source code package, written by Daniel Dinu and Dmitry Khovratovich, 2015 (CC0-1.0)
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC AND CC0-1.0
//! `fill_segment_ssse3()`: Argon2's block function with the 1 KiB block
//! in 64 128-bit registers, for CPUs with SSSE3 but not AVX2.  Each
//! `BLAKE2_ROUND()` takes one row (or one column) of the 8x8 matrix of
//! 128-bit words.

use core::arch::x86_64::{
    __m128i, _mm_add_epi64, _mm_alignr_epi8, _mm_loadu_si128, _mm_mul_epu32, _mm_setr_epi8,
    _mm_setzero_si128, _mm_shuffle_epi32, _mm_shuffle_epi8, _mm_srli_epi64, _mm_storeu_si128,
    _mm_xor_si128,
};

use super::{Block, Instance, Kernel, Position, QWORDS_IN_BLOCK};

/// `_MM_SHUFFLE(z, y, x, w)`: the immediate that picks element `w` for
/// lane 0, `x` for lane 1, `y` for lane 2 and `z` for lane 3.
const fn mm_shuffle(z: i32, y: i32, x: i32, w: i32) -> i32 {
    (z << 6) | (y << 4) | (x << 2) | w
}

/// `ARGON2_OWORDS_IN_BLOCK`: 128-bit words in a block.
const OWORDS_IN_BLOCK: usize = QWORDS_IN_BLOCK / 2;

/// The previous block, in registers.
type State = [__m128i; OWORDS_IN_BLOCK];

/// The registers one `BLAKE2_ROUND()` works on: `A0, A1, B0, B1, C0, C1,
/// D0, D1`.
type Quarter = [__m128i; 8];

/// Whether this CPU runs [`fill_segment_ssse3`] (`sodium_runtime_has_ssse3()`).
pub(super) fn available() -> bool {
    std::arch::is_x86_feature_detected!("ssse3")
}

/// [`fill_segment_ssse3`] when the CPU has SSSE3; false, with nothing
/// done, when it has not.
pub(super) fn fill_segment(inst: &mut Instance, pos: Position, pseudo_rands: &mut [u64]) -> bool {
    if !available() {
        return false;
    }
    // SAFETY: the CPU has SSSE3, detected at run time just above.
    unsafe { fill_segment_ssse3(inst, pos, pseudo_rands) };
    true
}

/// `fill_segment_ssse3()`.
#[target_feature(enable = "ssse3")]
fn fill_segment_ssse3(inst: &mut Instance, pos: Position, pseudo_rands: &mut [u64]) {
    Kernel {
        state: [_mm_setzero_si128(); OWORDS_IN_BLOCK],
        load: |s: &mut State, b: &Block| load_block(s, b),
        fill: |s: &mut State, r: &Block, n: &mut Block, x: bool| fill_block(s, r, n, x),
    }
    .fill_segment(inst, pos, pseudo_rands);
}

/// `_mm_loadu_si128()` of two words.
// The pointer cast feeds `loadu`, which takes any alignment.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "ssse3")]
fn loadu(w: &[u64; 2]) -> __m128i {
    // SAFETY: `w` is 16 readable bytes; `movdqu` needs no alignment.
    unsafe { _mm_loadu_si128(w.as_ptr().cast::<__m128i>()) }
}

/// `_mm_storeu_si128()` of two words.
#[allow(clippy::cast_ptr_alignment)]
#[inline]
#[target_feature(enable = "ssse3")]
fn storeu(w: &mut [u64; 2], v: __m128i) {
    // SAFETY: `w` is 16 writable bytes; `movdqu` needs no alignment.
    unsafe {
        _mm_storeu_si128(w.as_mut_ptr().cast::<__m128i>(), v);
    }
}

/// The `memcpy()` of a block into the state.
#[inline]
#[target_feature(enable = "ssse3")]
fn load_block(state: &mut State, b: &Block) {
    let (w, _) = b.as_chunks::<2>();
    for (s, w) in state.iter_mut().zip(w) {
        *s = loadu(w);
    }
}

/// `fBlaMka()`.
#[inline]
#[target_feature(enable = "ssse3")]
fn fblamka(x: __m128i, y: __m128i) -> __m128i {
    let z = _mm_mul_epu32(x, y);
    _mm_add_epi64(_mm_add_epi64(x, y), _mm_add_epi64(z, z))
}

/// `G1()` (`_mm_roti_epi64()` by 32 then 24) or, with `second`, `G2()`
/// (by 16 then 63).
#[inline]
#[target_feature(enable = "ssse3")]
fn g(v: &mut Quarter, second: bool) {
    let r16 = _mm_setr_epi8(2, 3, 4, 5, 6, 7, 0, 1, 10, 11, 12, 13, 14, 15, 8, 9);
    let r24 = _mm_setr_epi8(3, 4, 5, 6, 7, 0, 1, 2, 11, 12, 13, 14, 15, 8, 9, 10);
    for k in 0..2 {
        let [a, b, c, d] = [k, 2 + k, 4 + k, 6 + k];
        v[a] = fblamka(v[a], v[b]);
        let x = _mm_xor_si128(v[d], v[a]);
        v[d] = if second {
            _mm_shuffle_epi8(x, r16)
        } else {
            _mm_shuffle_epi32::<{ mm_shuffle(2, 3, 0, 1) }>(x)
        };
        v[c] = fblamka(v[c], v[d]);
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
fn diagonalize(v: &mut Quarter) {
    let [_, _, b0, b1, c0, c1, d0, d1] = *v;
    v[2] = _mm_alignr_epi8::<8>(b1, b0);
    v[3] = _mm_alignr_epi8::<8>(b0, b1);
    v[4] = c1;
    v[5] = c0;
    v[6] = _mm_alignr_epi8::<8>(d0, d1);
    v[7] = _mm_alignr_epi8::<8>(d1, d0);
}

/// `UNDIAGONALIZE()`.
#[inline]
#[target_feature(enable = "ssse3")]
fn undiagonalize(v: &mut Quarter) {
    let [_, _, b0, b1, c0, c1, d0, d1] = *v;
    v[2] = _mm_alignr_epi8::<8>(b0, b1);
    v[3] = _mm_alignr_epi8::<8>(b1, b0);
    v[4] = c1;
    v[5] = c0;
    v[6] = _mm_alignr_epi8::<8>(d1, d0);
    v[7] = _mm_alignr_epi8::<8>(d0, d1);
}

/// `BLAKE2_ROUND()` on the state registers listed in the `A0, A1, ..,
/// D1` order: a macro, so that the rounds are expanded in [`fill_block`]
/// at constant indices, as the C macros are.
macro_rules! blake2_round {
    ($state:ident, [$($i:expr),+]) => {{
        let mut v: Quarter = [$($state[$i]),+];
        g(&mut v, false);
        g(&mut v, true);
        diagonalize(&mut v);
        g(&mut v, false);
        g(&mut v, true);
        undiagonalize(&mut v);
        for (i, x) in [$($i),+].into_iter().zip(v) {
            $state[i] = x;
        }
    }};
}

/// The eight row rounds (`$r` = 0, 8, .., 56) or column rounds (`$r` =
/// 0..7, stride 8) of a block.
macro_rules! blake2_rounds {
    ($state:ident, rows: $($r:literal)+) => {
        $(blake2_round!($state, [$r, $r + 1, $r + 2, $r + 3, $r + 4, $r + 5, $r + 6, $r + 7]);)+
    };
    ($state:ident, columns: $($c:literal)+) => {
        $(blake2_round!($state, [$c, $c + 8, $c + 16, $c + 24, $c + 32, $c + 40, $c + 48, $c + 56]);)+
    };
}

/// `fill_block()`, and `fill_block_with_xor()` when `with_xor`.
#[inline]
#[target_feature(enable = "ssse3")]
fn fill_block(state: &mut State, reference: &Block, next: &mut Block, with_xor: bool) {
    let (r, _) = reference.as_chunks::<2>();
    let mut block_xy = [_mm_setzero_si128(); OWORDS_IN_BLOCK];
    if with_xor {
        let (n, _) = next.as_chunks::<2>();
        for (((s, xy), r), n) in state.iter_mut().zip(&mut block_xy).zip(r).zip(n) {
            *s = _mm_xor_si128(*s, loadu(r));
            *xy = _mm_xor_si128(*s, loadu(n));
        }
    } else {
        for ((s, xy), r) in state.iter_mut().zip(&mut block_xy).zip(r) {
            *s = _mm_xor_si128(*s, loadu(r));
            *xy = *s;
        }
    }
    blake2_rounds!(state, rows: 0 8 16 24 32 40 48 56);
    blake2_rounds!(state, columns: 0 1 2 3 4 5 6 7);
    let (n, _) = next.as_chunks_mut::<2>();
    for ((s, xy), n) in state.iter_mut().zip(&block_xy).zip(n) {
        *s = _mm_xor_si128(*s, *xy);
        storeu(n, *s);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{random_blocks, segments_match_portable};
    use super::super::{fill_block_ref, Block};
    use super::{State, OWORDS_IN_BLOCK};
    use core::arch::x86_64::_mm_setzero_si128;

    /// Two chained `fill_block()`s from random blocks, with and without
    /// the xor, against the portable ones.
    #[test]
    fn fill_block_matches_portable_on_random_inputs() {
        if !super::available() {
            return;
        }
        // SAFETY: the CPU has SSSE3, checked just above.
        unsafe { check_fill_blocks() };
    }

    #[target_feature(enable = "ssse3")]
    fn check_fill_blocks() {
        let blocks = random_blocks(0x55_3e, 4 * 64);
        for (k, b) in blocks.chunks(4).enumerate() {
            let with_xor = k % 2 == 1;
            let (mut want_state, mut want_next, mut want_next2) = (b[0], b[2], b[3]);
            fill_block_ref(&mut want_state, &b[1], &mut want_next, with_xor);
            fill_block_ref(&mut want_state, &b[0], &mut want_next2, with_xor);
            let mut state: State = [_mm_setzero_si128(); OWORDS_IN_BLOCK];
            let (mut next, mut next2): (Block, Block) = (b[2], b[3]);
            super::load_block(&mut state, &b[0]);
            super::fill_block(&mut state, &b[1], &mut next, with_xor);
            super::fill_block(&mut state, &b[0], &mut next2, with_xor);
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
