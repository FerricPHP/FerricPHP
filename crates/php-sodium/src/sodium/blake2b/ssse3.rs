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
use core::hint::black_box;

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
    unsafe { compress_ssse3(h, t, f, block, black_box(&ROT16)) };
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

/// The byte shuffle of `ROT16()` as little-endian words, which the kernel
/// loads through a reference LLVM cannot see into: knowing the shuffle,
/// LLVM makes it two word shuffles, where libsodium has one `pshufb`.
static ROT16: [u64; 2] = [0x0100_0706_0504_0302, 0x0908_0f0e_0d0c_0b0a];

/// `G1()` (`rot` 32 then 24) or `G2()` (16 then 63) on both halves.
#[inline]
#[target_feature(enable = "ssse3")]
fn g(v: &mut Rows, b0: __m128i, b1: __m128i, second: bool, r16: __m128i) {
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

/// `LOAD_MSG_r_k()`: the message words of G `2k - 2` and G `2k` of round
/// `$r`, in `SIGMA` order, the indices constant as the C macros' are.
macro_rules! pair {
    ($m:ident, $r:literal, $lo:literal, $hi:literal) => {
        _mm_set_epi64x($m[SIGMA[$r][$hi]] as i64, $m[SIGMA[$r][$lo]] as i64)
    };
}

/// `ROUND()` `$r`.
macro_rules! round {
    ($v:ident, $m:ident, $r16:ident, $r:literal) => {
        g(
            &mut $v,
            pair!($m, $r, 0, 2),
            pair!($m, $r, 4, 6),
            false,
            $r16,
        );
        g(
            &mut $v,
            pair!($m, $r, 1, 3),
            pair!($m, $r, 5, 7),
            true,
            $r16,
        );
        diagonalize(&mut $v);
        g(
            &mut $v,
            pair!($m, $r, 8, 10),
            pair!($m, $r, 12, 14),
            false,
            $r16,
        );
        g(
            &mut $v,
            pair!($m, $r, 9, 11),
            pair!($m, $r, 13, 15),
            true,
            $r16,
        );
        undiagonalize(&mut $v);
    };
}

/// `blake2b_compress_ssse3()`.
#[target_feature(enable = "ssse3")]
fn compress_ssse3(
    h: &mut [u64; 8],
    t: &[u64; 2],
    f: &[u64; 2],
    block: &[u8; BLOCKBYTES],
    rot16: &[u64; 2],
) {
    let (words, _) = block.as_chunks::<8>();
    let mut m = [0u64; 16];
    for (m, w) in m.iter_mut().zip(words) {
        *m = u64::from_le_bytes(*w);
    }
    let r16 = loadu(rot16);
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
    round!(v, m, r16, 0);
    round!(v, m, r16, 1);
    round!(v, m, r16, 2);
    round!(v, m, r16, 3);
    round!(v, m, r16, 4);
    round!(v, m, r16, 5);
    round!(v, m, r16, 6);
    round!(v, m, r16, 7);
    round!(v, m, r16, 8);
    round!(v, m, r16, 9);
    round!(v, m, r16, 10);
    round!(v, m, r16, 11);
    for (i, w) in hw.iter_mut().enumerate() {
        let x = _mm_xor_si128(_mm_xor_si128(loadu(w), v[i]), v[i + 4]);
        storeu(w, x);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::random_compress_inputs;
    use super::super::{compress_ref, State, BLOCKBYTES};
    use crate::sodium::utils::bin2hex;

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

    /// The fallback's counterpart of the instruction-count workload
    /// `workload_generichash_16mib`: the same hash, each of its blocks
    /// through this kernel, as `blake2b_update()` and `_final()` take
    /// them.
    #[test]
    #[ignore = "performance workload"]
    fn workload_generichash_16mib_ssse3() {
        if !super::available() {
            return;
        }
        let chunk: Vec<u8> = (0..256u32).map(|i| (i * 31 + 7) as u8).collect();
        let mut msg = vec![0u8; 16 << 20];
        for c in msg.chunks_mut(256) {
            c.copy_from_slice(&chunk);
        }
        let mut h = State::new(64, &[], None, None).h;
        let (blocks, _) = msg.as_chunks::<BLOCKBYTES>();
        let (last, rest) = blocks.split_last().unwrap();
        let mut t = [0u64; 2];
        for block in rest {
            t[0] += BLOCKBYTES as u64;
            assert!(super::compress(&mut h, &t, &[0, 0], block));
        }
        t[0] += BLOCKBYTES as u64;
        assert!(super::compress(&mut h, &t, &[u64::MAX, 0], last));
        let out: Vec<u8> = h.iter().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!(
            bin2hex(&out),
            b"fdaec4fdde599df22ffbe15c878fc7f7ec8ebbb395aebf468eab083fe416cf9e\
              2449e77cd3b3636c32847d11f830b177c862e49e28ec48f118ebc83ced61ca34"
        );
    }
}
