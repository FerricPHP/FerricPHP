// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The SHA-256 compression function on the x86 SHA extensions, as php-src
//! has one (`ext/hash/hash_sha_ni.c`, chosen at run time like here). This
//! one is written from the instructions' definition: `sha256rnds2` runs
//! two rounds on the state held as `ABEF`/`CDGH`, `sha256msg1` and
//! `sha256msg2` compute the message schedule four words at a time.
//! About six times the speed of the portable loop in `sha2.rs`, which
//! stays the fallback (and the reference the tests compare against).

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_alignr_epi8, _mm_blend_epi16, _mm_loadu_si128, _mm_set_epi64x,
    _mm_sha256msg1_epu32, _mm_sha256msg2_epu32, _mm_sha256rnds2_epu32, _mm_shuffle_epi32,
    _mm_shuffle_epi8, _mm_storeu_si128,
};
use std::sync::atomic::{AtomicU8, Ordering};

/// Cached runtime CPU feature state: `0` = unknown, `1` = absent, `2` = present.
static AVAILABLE: AtomicU8 = AtomicU8::new(0);

/// Whether this CPU has what [`transform`] needs.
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

/// One block (`block.len() == 64`) into `state`; `k` is the round
/// constant table.
// The pointer casts feed `loadu`/`storeu`, which take any alignment.
#[allow(clippy::cast_ptr_alignment)]
#[target_feature(enable = "sha,sse2,ssse3,sse4.1")]
pub(crate) fn transform(state: &mut [u32; 8], block: &[u8], k: &[u32; 64]) {
    assert_eq!(block.len(), 64);
    // SAFETY: unaligned 16-byte loads from `state` (32 bytes), `block`
    // (64 bytes, asserted) and `k` (256 bytes), all in bounds.
    let load = |p: *const u32| unsafe { _mm_loadu_si128(p.cast::<__m128i>()) };
    // Big-endian words of the block.
    let swap = _mm_set_epi64x(0x0c0d_0e0f_0809_0a0b, 0x0405_0607_0001_0203);
    let mut m = [0usize, 16, 32, 48]
        .map(|at| _mm_shuffle_epi8(load(block[at..at + 16].as_ptr().cast::<u32>()), swap));

    // [a, b, c, d] and [e, f, g, h] to ABEF and CDGH.
    let abcd = _mm_shuffle_epi32(load(state.as_ptr()), 0xB1);
    let efgh = _mm_shuffle_epi32(load(state[4..].as_ptr()), 0x1B);
    let mut abef = _mm_alignr_epi8(abcd, efgh, 8);
    let mut cdgh = _mm_blend_epi16(efgh, abcd, 0xF0);
    let (abef_in, cdgh_in) = (abef, cdgh);

    for quad in 0..16 {
        let w = if quad < 4 {
            m[quad]
        } else {
            // W[t..t+4] from the sixteen words before it.
            let w = _mm_sha256msg2_epu32(
                _mm_add_epi32(
                    _mm_sha256msg1_epu32(m[0], m[1]),
                    _mm_alignr_epi8(m[3], m[2], 4),
                ),
                m[3],
            );
            m = [m[1], m[2], m[3], w];
            w
        };
        let wk = _mm_add_epi32(w, load(k[quad * 4..quad * 4 + 4].as_ptr()));
        cdgh = _mm_sha256rnds2_epu32(cdgh, abef, wk);
        abef = _mm_sha256rnds2_epu32(abef, cdgh, _mm_shuffle_epi32(wk, 0x0E));
    }

    abef = _mm_add_epi32(abef, abef_in);
    cdgh = _mm_add_epi32(cdgh, cdgh_in);
    let feba = _mm_shuffle_epi32(abef, 0x1B);
    let dchg = _mm_shuffle_epi32(cdgh, 0xB1);
    // SAFETY: two unaligned 16-byte stores into the 32 bytes of `state`.
    unsafe {
        _mm_storeu_si128(
            state.as_mut_ptr().cast::<__m128i>(),
            _mm_blend_epi16(feba, dchg, 0xF0),
        );
        _mm_storeu_si128(
            state[4..].as_mut_ptr().cast::<__m128i>(),
            _mm_alignr_epi8(dchg, feba, 8),
        );
    }
}
