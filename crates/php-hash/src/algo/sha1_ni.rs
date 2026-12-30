// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The SHA-1 compression function on the x86 SHA extensions (`SHA1RNDS4`,
//! `SHA1NEXTE`, `SHA1MSG1`, `SHA1MSG2`).
//!
//! Written directly from the Intel SDM instruction definitions:
//! * `abcd` holds `[A, B, C, D]` in lanes `[3, 2, 1, 0]` (`_mm_shuffle_epi32`
//!   with `0x1B` reverses memory order `[A, B, C, D]`).
//! * `e0` holds `[E, 0, 0, 0]` in lanes `[3, 2, 1, 0]`.
//! * Each 16-byte chunk of the 64-byte big-endian block is byte-reversed with
//!   SSSE3 `pshufb` into `[W_i, W_{i+1}, W_{i+2}, W_{i+3}]` (lane 3 down to 0).
//! * `sha1rnds4` executes four SHA-1 rounds; `sha1nexte` computes
//!   `ROL32(prev_A, 30) + next_W[0]` for the next four rounds (and folds
//!   `E_80` into saved `E_0` at the end of each block).
//! * `sha1msg1` + `pxor` + `sha1msg2` compute four message-schedule words at a
//!   time across the 16-word sliding window.
//!
//! The portable scalar loop in `sha1.rs` stays the fallback (and the reference
//! our unit tests compare against).

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_extract_epi32, _mm_loadu_si128, _mm_set_epi32, _mm_set_epi64x,
    _mm_sha1msg1_epu32, _mm_sha1msg2_epu32, _mm_sha1nexte_epu32, _mm_sha1rnds4_epu32,
    _mm_shuffle_epi32, _mm_shuffle_epi8, _mm_storeu_si128, _mm_xor_si128,
};
use std::sync::atomic::{AtomicU8, Ordering};

/// Cached runtime CPU feature state: `0` = unknown, `1` = absent, `2` = present.
static AVAILABLE: AtomicU8 = AtomicU8::new(0);

/// Whether this CPU supports the x86 SHA-1, SSSE3, and SSE4.1 extensions
/// required by [`transform`] and [`transform_blocks`].
#[inline]
pub(crate) fn available() -> bool {
    match AVAILABLE.load(Ordering::Relaxed) {
        2 => true,
        1 => false,
        _ => detect(),
    }
}

#[cold]
#[inline(never)]
fn detect() -> bool {
    let ok = std::arch::is_x86_feature_detected!("sha")
        && std::arch::is_x86_feature_detected!("ssse3")
        && std::arch::is_x86_feature_detected!("sse4.1");
    AVAILABLE.store(if ok { 2 } else { 1 }, Ordering::Relaxed);
    ok
}

/// Compresses one 64-byte block into `state` using x86 SHA-1 NI instructions.
///
/// # Safety
/// The caller must ensure [`available()`] returned `true` on the current CPU.
#[inline]
#[target_feature(enable = "sha,sse2,ssse3,sse4.1")]
pub(crate) unsafe fn transform(state: &mut [u32; 5], block: &[u8]) {
    assert_eq!(block.len(), 64);
    // SAFETY: Caller verified SHA-NI, SSSE3, and SSE4.1 support, and `block`
    // is asserted to be one complete 64-byte block.
    unsafe {
        transform_blocks(state, block);
    }
}

/// Compresses every complete 64-byte block in `data` into `state`, keeping the
/// working state registers and byte-swap mask live across blocks.
///
/// # Safety
/// The caller must ensure [`available()`] returned `true` on the current CPU.
// The pointer casts feed `loadu`/`storeu`, which accept any alignment.
#[allow(clippy::cast_ptr_alignment)]
#[target_feature(enable = "sha,sse2,ssse3,sse4.1")]
pub(crate) unsafe fn transform_blocks(state: &mut [u32; 5], data: &[u8]) {
    macro_rules! quad {
        ($prev:ident, $abcd:ident, $func:literal, $w:expr) => {{
            let e_plus_w = _mm_sha1nexte_epu32($prev, $w);
            $prev = $abcd;
            $abcd = _mm_sha1rnds4_epu32::<$func>($abcd, e_plus_w);
        }};
    }

    macro_rules! next_msg {
        ($m:ident) => {{
            let w = _mm_sha1msg2_epu32(
                _mm_xor_si128(_mm_sha1msg1_epu32($m[0], $m[1]), $m[2]),
                $m[3],
            );
            #[allow(unused_assignments)]
            {
                $m = [$m[1], $m[2], $m[3], w];
            }
            w
        }};
    }

    if data.len() < 64 {
        return;
    }

    // SAFETY: Caller verified SHA-NI, SSSE3, and SSE4.1 (plus baseline x86-64
    // SSE2). `state` holds 20 bytes (`[u32; 5]`), so unaligned 16-byte loads
    // and stores at `state.as_ptr()` / `state.as_mut_ptr()` access `state[0..4]`
    // in bounds. Each `block` yielded by `chunks_exact(64)` has length 64, so
    // unaligned 16-byte loads at offsets 0, 16, 32, and 48 are all in bounds.
    unsafe {
        // Reverses 16 bytes so four big-endian u32 words land in lanes [3, 2, 1, 0].
        let shuf = _mm_set_epi64x(0x0001_0203_0405_0607, 0x0809_0a0b_0c0d_0e0f);
        let mut abcd = _mm_shuffle_epi32::<0x1B>(_mm_loadu_si128(state.as_ptr().cast::<__m128i>()));
        let mut e0 = _mm_set_epi32(state[4].cast_signed(), 0, 0, 0);

        for block in data.chunks_exact(64) {
            let abcd_save = abcd;
            let e0_save = e0;
            let p = block.as_ptr();
            let mut m = [
                _mm_shuffle_epi8(_mm_loadu_si128(p.cast::<__m128i>()), shuf),
                _mm_shuffle_epi8(_mm_loadu_si128(p.add(16).cast::<__m128i>()), shuf),
                _mm_shuffle_epi8(_mm_loadu_si128(p.add(32).cast::<__m128i>()), shuf),
                _mm_shuffle_epi8(_mm_loadu_si128(p.add(48).cast::<__m128i>()), shuf),
            ];

            // Rounds 0..3: add initial E_0 into lane 3 of W[0..3].
            let mut prev = abcd;
            abcd = _mm_sha1rnds4_epu32::<0>(abcd, _mm_add_epi32(e0, m[0]));

            // Rounds 4..19 (Ch, K = 0x5A827999).
            quad!(prev, abcd, 0, m[1]);
            quad!(prev, abcd, 0, m[2]);
            quad!(prev, abcd, 0, m[3]);
            quad!(prev, abcd, 0, next_msg!(m));

            // Rounds 20..39 (Parity, K = 0x6ED9EBA1).
            quad!(prev, abcd, 1, next_msg!(m));
            quad!(prev, abcd, 1, next_msg!(m));
            quad!(prev, abcd, 1, next_msg!(m));
            quad!(prev, abcd, 1, next_msg!(m));
            quad!(prev, abcd, 1, next_msg!(m));

            // Rounds 40..59 (Maj, K = 0x8F1BBCDC).
            quad!(prev, abcd, 2, next_msg!(m));
            quad!(prev, abcd, 2, next_msg!(m));
            quad!(prev, abcd, 2, next_msg!(m));
            quad!(prev, abcd, 2, next_msg!(m));
            quad!(prev, abcd, 2, next_msg!(m));

            // Rounds 60..79 (Parity, K = 0xCA62C1D6).
            quad!(prev, abcd, 3, next_msg!(m));
            quad!(prev, abcd, 3, next_msg!(m));
            quad!(prev, abcd, 3, next_msg!(m));
            quad!(prev, abcd, 3, next_msg!(m));
            quad!(prev, abcd, 3, next_msg!(m));

            // Fold working variables into running state; `e0` retains zeros in
            // lanes 0..2 so it feeds directly into the next block.
            e0 = _mm_sha1nexte_epu32(prev, e0_save);
            abcd = _mm_add_epi32(abcd, abcd_save);
        }

        let out_abcd = _mm_shuffle_epi32::<0x1B>(abcd);
        _mm_storeu_si128(state.as_mut_ptr().cast::<__m128i>(), out_abcd);
        state[4] = _mm_extract_epi32::<3>(e0).cast_unsigned();
    }
}
