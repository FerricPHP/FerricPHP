// Derived from libsodium 1.0.18 src/libsodium/crypto_onetimeauth/poly1305/sse2/poly1305_sse2.c
//   and the implementation picker of crypto_onetimeauth/poly1305/onetimeauth_poly1305.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
//   (after Andrew Moon's public-domain poly1305-donna SSE2 code, as
//   libsodium's AUTHORS credits it)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! The SSE2 Poly1305 that libsodium picks on x86-64: two 16-byte blocks
//! side by side in 26-bit limbs, 64 bytes per round (`H·r⁴ + M·r² + M'`),
//! the lanes folded together by a last pass with `[r², r]` or `[r, 1]`.
//!
//! Between calls the accumulator is stored as C stores it, the low 32
//! bits of each lane (`H.hh[]`); the `pmuludq` multiplications, its only
//! readers, use no more.

use core::arch::x86_64::{
    __m128i, _mm_add_epi64, _mm_and_si128, _mm_cvtsi128_si32, _mm_mul_epu32, _mm_or_si128,
    _mm_set_epi32, _mm_set_epi64x, _mm_setzero_si128, _mm_shuffle_epi32, _mm_slli_epi64,
    _mm_srli_epi64, _mm_srli_si128, _mm_unpackhi_epi32, _mm_unpacklo_epi32,
};

/// `poly1305_block_size`: the two blocks one pass takes.
const BLOCK: usize = 32;

/// `poly1305_state_flags_t`.
const STARTED: u64 = 1;
const FINAL_SHIFT8: u64 = 4;
const FINAL_SHIFT16: u64 = 8;
/// Use `[r², r]` for the final pass.
const FINAL_R2_R: u64 = 16;
/// Use `[r, 1]` for the final pass.
const FINAL_R_1: u64 = 32;

const MASK44: u64 = 0xfff_ffff_ffff;
const MASK42: u64 = 0x3ff_ffff_ffff;

fn le64(b: &[u8]) -> u64 {
    let mut w = [0u8; 8];
    w.copy_from_slice(&b[..8]);
    u64::from_le_bytes(w)
}

/// `r` in five 26-bit limbs.
fn limbs26(r0: u64, r1: u64, r2: u64) -> [u32; 5] {
    [
        (r0 as u32) & 0x3ff_ffff,
        ((r0 >> 26) | (r1 << 18)) as u32 & 0x3ff_ffff,
        (r1 >> 8) as u32 & 0x3ff_ffff,
        ((r1 >> 34) | (r2 << 10)) as u32 & 0x3ff_ffff,
        (r2 >> 16) as u32,
    ]
}

/// `5·r1`..`5·r4` of 26-bit limbs (the top one a little over: under 2^29).
fn times5(r: &[u32; 5]) -> [u32; 4] {
    [r[1] * 5, r[2] * 5, r[3] * 5, r[4] * 5]
}

/// `poly1305_state_internal_t`.
#[derive(Debug)]
pub(super) struct State {
    /// `H.hh[]`: limb `k` of the two lanes at `2k` and `2k + 1`.
    hh: [u32; 10],
    /// The accumulator after the final pass, in 44/44/42-bit limbs.
    hfinal: [u64; 3],
    r: [u32; 5],
    r2: [u32; 5],
    r4: [u32; 5],
    /// `5·r1`..`5·r4` of `r`, `r2` and `r4`, which C multiplies out on each
    /// call of `poly1305_blocks()`.
    s: [u32; 4],
    s2: [u32; 4],
    s4: [u32; 4],
    pad: [u64; 2],
    flags: u64,
    leftover: usize,
    buffer: [u8; BLOCK],
}

/// Proof that the CPU has SSE2: only [`Sse2::detect`] makes one.
#[derive(Clone, Copy, Debug)]
pub(super) struct Sse2(());

impl Sse2 {
    pub(super) fn detect() -> Option<Self> {
        is_x86_feature_detected!("sse2").then_some(Sse2(()))
    }
}

impl State {
    /// `poly1305_init_ext()`: `bytes` is the message length when known (0
    /// for a stream), which spares the powers of `r` a short message does
    /// not use. (The state comes back whole, not in an `Option`, which
    /// would be copied out of.)
    pub(super) fn new(_: Sse2, key: &[u8; 32], bytes: usize) -> Self {
        let bytes = if bytes == 0 { usize::MAX } else { bytes };
        let mut t0 = le64(&key[0..]);
        let mut t1 = le64(&key[8..]);
        let r0 = t0 & 0xffc_0fff_ffff;
        t0 >>= 44;
        t0 |= t1 << 20;
        let r1 = t0 & 0xfff_ffc0_ffff;
        t1 >>= 24;
        let r2 = t1 & 0x00f_ffff_fc0f;
        let r = limbs26(r0, r1, r2);

        let mut st = State {
            hh: [0; 10],
            hfinal: [0; 3],
            r,
            r2: [0; 5],
            r4: [0; 5],
            s: times5(&r),
            s2: [0; 4],
            s4: [0; 4],
            pad: [le64(&key[16..]), le64(&key[24..])],
            flags: 0,
            leftover: 0,
            buffer: [0; BLOCK],
        };

        // r², then r⁴.
        let (mut rt0, mut rt1, mut rt2) = (r0, r1, r2);
        for i in 0..2 {
            if (i == 0 && bytes <= 16) || (i == 1 && bytes < 96) {
                break;
            }
            let mul = |a: u64, b: u64| u128::from(a) * u128::from(b);
            let st2 = rt2.wrapping_mul(5 << 2);
            let d0 = mul(rt0, rt0) + mul(rt1.wrapping_mul(2), st2);
            let mut d1 = mul(rt2, st2) + mul(rt0.wrapping_mul(2), rt1);
            let mut d2 = mul(rt1, rt1) + mul(rt2.wrapping_mul(2), rt0);

            rt0 = (d0 as u64) & MASK44;
            let mut c = (d0 >> 44) as u64;
            d1 += u128::from(c);
            rt1 = (d1 as u64) & MASK44;
            c = (d1 >> 44) as u64;
            d2 += u128::from(c);
            rt2 = (d2 as u64) & MASK42;
            c = (d2 >> 42) as u64;
            rt0 = rt0.wrapping_add(c.wrapping_mul(5));
            c = rt0 >> 44;
            rt0 &= MASK44;
            rt1 = rt1.wrapping_add(c);
            c = rt1 >> 44;
            rt1 &= MASK44;
            // rt2 may exceed 42 bits here; it still fits the limbs.
            rt2 = rt2.wrapping_add(c);

            if i == 0 {
                st.r2 = limbs26(rt0, rt1, rt2);
                st.s2 = times5(&st.r2);
            } else {
                st.r4 = limbs26(rt0, rt1, rt2);
                st.s4 = times5(&st.r4);
            }
        }
        st
    }

    /// `poly1305_blocks()` over `m`, a non-empty multiple of 32 bytes, or
    /// the final pass (`None`).
    fn blocks(&mut self, m: Option<&[u8]>) {
        // SAFETY: a `State` is only made by `new`, from an `Sse2`, which
        // only `Sse2::detect` makes, after finding that the CPU has SSE2.
        unsafe { blocks_sse2(self, m) }
    }

    /// `poly1305_update()`.
    pub(super) fn update(&mut self, mut m: &[u8]) {
        if self.leftover != 0 {
            let want = (BLOCK - self.leftover).min(m.len());
            self.buffer[self.leftover..self.leftover + want].copy_from_slice(&m[..want]);
            m = &m[want..];
            self.leftover += want;
            if self.leftover < BLOCK {
                return;
            }
            let buf = self.buffer;
            self.blocks(Some(&buf));
            self.leftover = 0;
        }
        if m.len() >= BLOCK {
            let want = m.len() & !(BLOCK - 1);
            self.blocks(Some(&m[..want]));
            m = &m[want..];
        }
        if !m.is_empty() {
            self.buffer[self.leftover..self.leftover + m.len()].copy_from_slice(m);
            self.leftover += m.len();
        }
    }

    /// `poly1305_finish_ext()` over the last `m` (under 32 bytes).
    fn finish_ext(&mut self, m: &[u8]) -> [u8; 16] {
        let leftover = m.len();
        if leftover != 0 {
            let mut last = [0u8; BLOCK];
            last[..leftover].copy_from_slice(m);
            if leftover != 16 {
                last[leftover] = 1;
            }
            self.flags |= if leftover >= 16 {
                FINAL_SHIFT8
            } else {
                FINAL_SHIFT16
            };
            self.blocks(Some(&last));
        }
        if self.flags & STARTED != 0 {
            self.flags |= if leftover == 0 || leftover > 16 {
                FINAL_R2_R
            } else {
                FINAL_R_1
            };
            self.blocks(None);
        }
        let [h0, h1, h2] = self.hfinal;
        let h = u128::from(h0 | (h1 << 44)) | (u128::from((h1 >> 20) | (h2 << 24)) << 64);
        let pad = u128::from(self.pad[0]) | (u128::from(self.pad[1]) << 64);
        h.wrapping_add(pad).to_le_bytes()
    }

    /// `poly1305_finish()`.
    pub(super) fn finish(&mut self) -> [u8; 16] {
        let (buffer, leftover) = (self.buffer, self.leftover);
        self.finish_ext(&buffer[..leftover])
    }
}

/// `crypto_onetimeauth_poly1305_sse2()`, when the CPU has SSE2.
pub(super) fn onetimeauth(m: &[u8], key: &[u8; 32]) -> Option<[u8; 16]> {
    let mut st = State::new(Sse2::detect()?, key, m.len());
    let blocks = m.len() & !(BLOCK - 1);
    if blocks > 0 {
        st.blocks(Some(&m[..blocks]));
    }
    Some(st.finish_ext(&m[blocks..]))
}

/// `[Mx, My]` of 32 message bytes in 26-bit limbs (the first pair of a
/// 64-byte round): limb `k` of block `x` in the low lane, of `y` in the
/// high one.
#[target_feature(enable = "sse2")]
#[inline]
fn split26(b: &[u8], hibit: __m128i) -> [__m128i; 5] {
    let mmask = _mm_set_epi32(0, (1 << 26) - 1, 0, (1 << 26) - 1);
    let t5 = _mm_set_epi64x(le64(&b[16..]) as i64, le64(&b[0..]) as i64);
    let t6 = _mm_set_epi64x(le64(&b[24..]) as i64, le64(&b[8..]) as i64);
    let m0 = _mm_and_si128(mmask, t5);
    let m1 = _mm_and_si128(mmask, _mm_srli_epi64::<26>(t5));
    let t5 = _mm_or_si128(_mm_srli_epi64::<52>(t5), _mm_slli_epi64::<12>(t6));
    let m2 = _mm_and_si128(mmask, t5);
    let m3 = _mm_and_si128(mmask, _mm_srli_epi64::<14>(t6));
    let m4 = _mm_or_si128(_mm_srli_epi64::<40>(t6), hibit);
    [m0, m1, m2, m3, m4]
}

/// `t += [Mx, My]` of 32 message bytes in 32-bit pieces, each at its
/// place in the 26-bit limbs (shifted 0, 6, 12, 18), plus the high bits.
#[target_feature(enable = "sse2")]
#[inline]
fn add32(t: &mut [__m128i; 5], b: &[u8], hibit: __m128i) {
    let w = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let piece = |k: usize| _mm_set_epi32(0, w(16 + 4 * k) as i32, 0, w(4 * k) as i32);
    t[0] = _mm_add_epi64(t[0], piece(0));
    t[1] = _mm_add_epi64(t[1], _mm_slli_epi64::<6>(piece(1)));
    t[2] = _mm_add_epi64(t[2], _mm_slli_epi64::<12>(piece(2)));
    t[3] = _mm_add_epi64(t[3], _mm_slli_epi64::<18>(piece(3)));
    t[4] = _mm_add_epi64(t[4], hibit);
}

/// `a·r`, lane by lane, in 26-bit limbs: `s` holds `5·r1`..`5·r4`.
#[target_feature(enable = "sse2")]
#[inline]
fn mul(a: &[__m128i; 5], r: &[__m128i; 5], s: &[__m128i; 4]) -> [__m128i; 5] {
    // The sum of the five products `x·y` of one limb.
    macro_rules! dot {
        ($($x:ident * $y:ident),+) => {{
            let mut t = _mm_setzero_si128();
            $( t = _mm_add_epi64(t, _mm_mul_epu32($x, $y)); )+
            t
        }};
    }
    let [a0, a1, a2, a3, a4] = *a;
    let [r0, r1, r2, r3, r4] = *r;
    let [s1, s2, s3, s4] = *s;
    [
        dot!(a4 * s1, a3 * s2, a2 * s3, a1 * s4, a0 * r0),
        dot!(a4 * s2, a3 * s3, a2 * s4, a1 * r0, a0 * r1),
        dot!(a4 * s3, a3 * s4, a2 * r0, a1 * r1, a0 * r2),
        dot!(a4 * s4, a3 * r0, a2 * r1, a1 * r2, a0 * r3),
        dot!(a4 * r0, a3 * r1, a2 * r2, a1 * r3, a0 * r4),
    ]
}

/// `t += a·r`, as `mul`.
#[target_feature(enable = "sse2")]
#[inline]
fn mul_add(t: &mut [__m128i; 5], a: &[__m128i; 5], r: &[__m128i; 5], s: &[__m128i; 4]) {
    for (t, p) in t.iter_mut().zip(mul(a, r, s)) {
        *t = _mm_add_epi64(*t, p);
    }
}

/// The partial carry of each lane back to 26-bit limbs.
#[target_feature(enable = "sse2")]
#[inline]
fn reduce(t: &mut [__m128i; 5]) {
    let mmask = _mm_set_epi32(0, (1 << 26) - 1, 0, (1 << 26) - 1);
    let five = _mm_set_epi32(0, 5, 0, 5);
    let [mut t0, mut t1, mut t2, mut t3, mut t4] = *t;
    let mut c1 = _mm_srli_epi64::<26>(t0);
    let mut c2 = _mm_srli_epi64::<26>(t3);
    t0 = _mm_and_si128(t0, mmask);
    t3 = _mm_and_si128(t3, mmask);
    t1 = _mm_add_epi64(t1, c1);
    t4 = _mm_add_epi64(t4, c2);
    c1 = _mm_srli_epi64::<26>(t1);
    c2 = _mm_srli_epi64::<26>(t4);
    t1 = _mm_and_si128(t1, mmask);
    t4 = _mm_and_si128(t4, mmask);
    t2 = _mm_add_epi64(t2, c1);
    t0 = _mm_add_epi64(t0, _mm_mul_epu32(c2, five));
    c1 = _mm_srli_epi64::<26>(t2);
    c2 = _mm_srli_epi64::<26>(t0);
    t2 = _mm_and_si128(t2, mmask);
    t0 = _mm_and_si128(t0, mmask);
    t3 = _mm_add_epi64(t3, c1);
    t1 = _mm_add_epi64(t1, c2);
    c1 = _mm_srli_epi64::<26>(t3);
    t3 = _mm_and_si128(t3, mmask);
    t4 = _mm_add_epi64(t4, c1);
    *t = [t0, t1, t2, t3, t4];
}

/// Limbs 0 to 3 of `x` in the low lanes and of `y` in the high ones,
/// each 32-bit value twice, as C's `unpacklo/hi_epi32` and
/// `shuffle_epi32` lay them out (`pmuludq` reads the low copy).
#[target_feature(enable = "sse2")]
#[inline]
fn lanes4(x: &[u32], y: &[u32]) -> [__m128i; 4] {
    let v = |a: &[u32]| _mm_set_epi32(a[3] as i32, a[2] as i32, a[1] as i32, a[0] as i32);
    let (tx, ty) = (v(x), v(y));
    let lo = _mm_unpacklo_epi32(tx, ty);
    let hi = _mm_unpackhi_epi32(tx, ty);
    [
        _mm_shuffle_epi32::<0x50>(lo),
        _mm_shuffle_epi32::<0xfa>(lo),
        _mm_shuffle_epi32::<0x50>(hi),
        _mm_shuffle_epi32::<0xfa>(hi),
    ]
}

/// `lanes4` of all five limbs. The top limb is doubled like the others,
/// though C leaves zeros above it: with the high halves known to be zero
/// on one side only, LLVM multiplies the lanes out in 64 bits.
#[target_feature(enable = "sse2")]
#[inline]
fn lanes5(x: &[u32; 5], y: &[u32; 5]) -> [__m128i; 5] {
    let [l0, l1, l2, l3] = lanes4(x, y);
    let l4 = _mm_set_epi32(y[4] as i32, y[4] as i32, x[4] as i32, x[4] as i32);
    [l0, l1, l2, l3, l4]
}

/// `poly1305_blocks()`.
#[target_feature(enable = "sse2")]
fn blocks_sse2(st: &mut State, msg: Option<&[u8]>) {
    let mut hibit = _mm_set_epi32(0, 1 << 24, 0, 1 << 24);
    if st.flags & FINAL_SHIFT8 != 0 {
        hibit = _mm_srli_si128::<8>(hibit);
    }
    if st.flags & FINAL_SHIFT16 != 0 {
        hibit = _mm_setzero_si128();
    }
    let mut m = msg.unwrap_or(&[]);
    let mut h = match (st.flags & STARTED, msg) {
        (0, Some(first)) if first.len() >= BLOCK => {
            // H = [Mx, My]
            m = &first[BLOCK..];
            st.flags |= STARTED;
            split26(first, hibit)
        }
        _ => {
            // Limb `k` of the two lanes is at `hh[2k]` and `hh[2k + 1]`.
            let hh = &st.hh;
            let w = |i: usize| {
                _mm_set_epi32(
                    hh[i + 3] as i32,
                    hh[i + 2] as i32,
                    hh[i + 1] as i32,
                    hh[i] as i32,
                )
            };
            let (t0, t1) = (w(0), w(4));
            let t2 = _mm_set_epi32(0, 0, hh[9] as i32, hh[8] as i32);
            [
                _mm_shuffle_epi32::<0x50>(t0),
                _mm_shuffle_epi32::<0xfa>(t0),
                _mm_shuffle_epi32::<0x50>(t1),
                _mm_shuffle_epi32::<0xfa>(t1),
                _mm_shuffle_epi32::<0x50>(t2),
            ]
        }
    };

    let (r2, s2) = if st.flags & FINAL_R2_R != 0 {
        // [r², r]
        (lanes5(&st.r2, &st.r), lanes4(&st.s2, &st.s))
    } else if st.flags & FINAL_R_1 != 0 {
        // [r, 1]
        (lanes5(&st.r, &[1, 0, 0, 0, 0]), lanes4(&st.s, &[0; 4]))
    } else {
        // [r², r²]
        (lanes5(&st.r2, &st.r2), lanes4(&st.s2, &st.s2))
    };

    if m.len() >= 64 {
        let (r4, s4) = (lanes5(&st.r4, &st.r4), lanes4(&st.s4, &st.s4));
        // H = H·[r⁴, r⁴] + [Mx, My]·[r², r²] + [Mx', My'] over 64 bytes.
        let round = |h: &[__m128i; 5], b: &[u8; 64]| {
            let mut t = mul(h, &r4, &s4);
            add32(&mut t, &b[32..], hibit);
            mul_add(&mut t, &split26(&b[..32], hibit), &r2, &s2);
            reduce(&mut t);
            t
        };
        // Two rounds to a pass, the limbs going into the first through
        // `black_box`. LLVM's IR passes prove them below 2^32 and drop the
        // masks of `_mm_mul_epu32`; its instruction selection, which looks
        // at one block at a time, cannot see that bound across the loop's
        // back edge, and multiplies them as 64-bit lanes (two more
        // `pmuludq` and three shifts each). The second round's limbs come
        // from the same block, where it can.
        let (pairs, rest) = m.as_chunks::<128>();
        for b in pairs {
            let (halves, _) = b.as_chunks::<64>();
            h = round(&core::hint::black_box(h), &halves[0]);
            h = round(&h, &halves[1]);
        }
        m = rest;
        if let Some((b, rest)) = m.split_first_chunk::<64>() {
            h = round(&core::hint::black_box(h), b);
            m = rest;
        }
    }

    // As an array, so that the words of `add32` load without bounds checks.
    let last = m.first_chunk::<BLOCK>();
    if msg.is_none() || last.is_some() {
        // H = H·[r², r²] + [Mx, My], or the final H·[r², r] or H·[r, 1]
        let mut t = mul(&h, &r2, &s2);
        if let Some(b) = last {
            add32(&mut t, b, hibit);
        }
        reduce(&mut t);
        h = t;
    }

    if msg.is_some() {
        for (k, v) in h.into_iter().enumerate() {
            st.hh[2 * k] = _mm_cvtsi128_si32(v) as u32;
            st.hh[2 * k + 1] = _mm_cvtsi128_si32(_mm_srli_si128::<8>(v)) as u32;
        }
        return;
    }

    st.hfinal = fold(&h);
}

/// The end of the final pass: `H = H[0] + H[1]`, carried, then fully
/// reduced mod 2^130 - 5, in 44/44/42-bit limbs.
#[target_feature(enable = "sse2")]
fn fold(h: &[__m128i; 5]) -> [u64; 3] {
    let lane = |v: __m128i| _mm_cvtsi128_si32(_mm_add_epi64(v, _mm_srli_si128::<8>(v))) as u32;
    let mut t0 = lane(h[0]);
    let mut b = t0 >> 26;
    t0 &= 0x3ff_ffff;
    let mut t1 = lane(h[1]).wrapping_add(b);
    b = t1 >> 26;
    t1 &= 0x3ff_ffff;
    let mut t2 = lane(h[2]).wrapping_add(b);
    b = t2 >> 26;
    t2 &= 0x3ff_ffff;
    let mut t3 = lane(h[3]).wrapping_add(b);
    b = t3 >> 26;
    t3 &= 0x3ff_ffff;
    let t4 = lane(h[4]).wrapping_add(b);

    let (t0, t1, t2, t3, t4) = (
        u64::from(t0),
        u64::from(t1),
        u64::from(t2),
        u64::from(t3),
        u64::from(t4),
    );
    let mut h0 = (t0 | (t1 << 26)) & MASK44;
    let mut h1 = ((t1 >> 18) | (t2 << 8) | (t3 << 34)) & MASK44;
    let mut h2 = (t3 >> 10) | (t4 << 16);

    let mut c = h2 >> 42;
    h2 &= MASK42;
    h0 = h0.wrapping_add(c.wrapping_mul(5));
    c = h0 >> 44;
    h0 &= MASK44;
    h1 = h1.wrapping_add(c);
    c = h1 >> 44;
    h1 &= MASK44;
    h2 = h2.wrapping_add(c);
    c = h2 >> 42;
    h2 &= MASK42;
    h0 = h0.wrapping_add(c.wrapping_mul(5));
    c = h0 >> 44;
    h0 &= MASK44;
    h1 = h1.wrapping_add(c);

    let mut g0 = h0.wrapping_add(5);
    c = g0 >> 44;
    g0 &= MASK44;
    let mut g1 = h1.wrapping_add(c);
    c = g1 >> 44;
    g1 &= MASK44;
    let g2 = h2.wrapping_add(c).wrapping_sub(1 << 42);

    c = (g2 >> 63).wrapping_sub(1);
    let nc = !c;
    [
        (h0 & nc) | (g0 & c),
        (h1 & nc) | (g1 & c),
        (h2 & nc) | (g2 & c),
    ]
}
