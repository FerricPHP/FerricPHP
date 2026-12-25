// Derived from libsodium 1.0.18 src/libsodium/crypto_core/ed25519/ref10/ed25519_ref10.c,
//   include/sodium/private/ed25519_ref10.h, include/sodium/private/ed25519_ref10_fe_51.h,
//   crypto_core/ed25519/ref10/fe_51/fe.h, fe_51/constants.h, crypto_core/ed25519/core_ed25519.c,
//   crypto_core/ed25519/core_ristretto255.c, crypto_scalarmult/curve25519/ref10/x25519_ref10.c,
//   crypto_scalarmult/curve25519/scalarmult_curve25519.c and
//   crypto_scalarmult/ristretto255/ref10/scalarmult_ristretto255_ref10.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
//   (after the public-domain ref10 code of D. J. Bernstein, Niels Duif, Tanja Lange,
//   Peter Schwabe and Bo-Yin Yang)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! The field GF(2^255-19) in 51-bit limbs, the Edwards group (`ge25519`),
//! scalars mod the group order (`sc25519`), Ristretto255, and X25519.
//!
//! The group and field code follows ref10 operation by operation.  The
//! scalar arithmetic (`sc25519_mul`, `sc25519_muladd`, `sc25519_reduce`)
//! computes the same canonical residues mod L with a byte-limb reduction
//! instead of ref10's unrolled 21-bit limbs; its results are fully
//! reduced, as ref10's are.

#![allow(clippy::many_single_char_names, clippy::similar_names)]

use super::ed25519_tables::{BASE, BI};
use super::utils::is_zero;

#[cfg(target_arch = "x86_64")]
mod x25519_avx2;

/// `fe25519` (5 limbs of 51 bits).
pub(crate) type Fe = [u64; 5];

const MASK51: u64 = 0x7_ffff_ffff_ffff;

const D: Fe = [
    929_955_233_495_203,
    466_365_720_129_213,
    1_662_059_464_998_953,
    2_033_849_074_728_123,
    1_442_794_654_840_575,
];
const D2: Fe = [
    1_859_910_466_990_425,
    932_731_440_258_426,
    1_072_319_116_312_658,
    1_815_898_335_770_999,
    633_789_495_995_903,
];
const SQRTM1: Fe = [
    1_718_705_420_411_056,
    234_908_883_556_509,
    2_233_514_472_574_048,
    2_117_202_627_021_982,
    765_476_049_583_133,
];
const SQRTADM1: Fe = [
    2_241_493_124_984_347,
    425_987_919_032_274,
    2_207_028_919_301_688,
    1_220_490_630_685_848,
    974_799_131_293_748,
];
const INVSQRTAMD: Fe = [
    278_908_739_862_762,
    821_645_201_101_625,
    8_113_234_426_968,
    1_777_959_178_193_151,
    2_118_520_810_568_447,
];
const ONEMSQD: Fe = [
    1_136_626_929_484_150,
    1_998_550_399_581_263,
    496_427_632_559_748,
    118_527_312_129_759,
    45_110_755_273_534,
];
const SQDMONE: Fe = [
    1_507_062_230_895_904,
    1_572_317_787_530_805,
    683_053_064_812_840,
    317_374_165_784_489,
    1_572_899_562_415_810,
];

// ---------------------------------------------------------------------------
// Field arithmetic (ed25519_ref10_fe_51.h, fe_51/fe.h)

const FE0: Fe = [0; 5];
const FE1: Fe = [1, 0, 0, 0, 0];

fn load64(b: &[u8]) -> u64 {
    let mut w = [0u8; 8];
    w.copy_from_slice(&b[..8]);
    u64::from_le_bytes(w)
}

/// `fe25519_frombytes()`: ignores the top bit.
pub(crate) fn fe_frombytes(s: &[u8; 32]) -> Fe {
    [
        load64(&s[0..]) & MASK51,
        (load64(&s[6..]) >> 3) & MASK51,
        (load64(&s[12..]) >> 6) & MASK51,
        (load64(&s[19..]) >> 1) & MASK51,
        (load64(&s[24..]) >> 12) & MASK51,
    ]
}

/// `fe25519_reduce()`: the canonical representative.
fn fe_reduce(f: &Fe) -> Fe {
    let mut t: [u128; 5] = [
        u128::from(f[0]),
        u128::from(f[1]),
        u128::from(f[2]),
        u128::from(f[3]),
        u128::from(f[4]),
    ];
    let m = u128::from(MASK51);
    for _ in 0..2 {
        t[1] += t[0] >> 51;
        t[0] &= m;
        t[2] += t[1] >> 51;
        t[1] &= m;
        t[3] += t[2] >> 51;
        t[2] &= m;
        t[4] += t[3] >> 51;
        t[3] &= m;
        t[0] += 19 * (t[4] >> 51);
        t[4] &= m;
    }
    t[0] += 19;
    t[1] += t[0] >> 51;
    t[0] &= m;
    t[2] += t[1] >> 51;
    t[1] &= m;
    t[3] += t[2] >> 51;
    t[2] &= m;
    t[4] += t[3] >> 51;
    t[3] &= m;
    t[0] += 19 * (t[4] >> 51);
    t[4] &= m;

    t[0] += 0x8_0000_0000_0000 - 19;
    t[1] += 0x8_0000_0000_0000 - 1;
    t[2] += 0x8_0000_0000_0000 - 1;
    t[3] += 0x8_0000_0000_0000 - 1;
    t[4] += 0x8_0000_0000_0000 - 1;

    t[1] += t[0] >> 51;
    t[0] &= m;
    t[2] += t[1] >> 51;
    t[1] &= m;
    t[3] += t[2] >> 51;
    t[2] &= m;
    t[4] += t[3] >> 51;
    t[3] &= m;
    t[4] &= m;
    [
        t[0] as u64,
        t[1] as u64,
        t[2] as u64,
        t[3] as u64,
        t[4] as u64,
    ]
}

/// `fe25519_tobytes()`.
pub(crate) fn fe_tobytes(h: &Fe) -> [u8; 32] {
    let t = fe_reduce(h);
    let t0 = t[0] | (t[1] << 51);
    let t1 = (t[1] >> 13) | (t[2] << 38);
    let t2 = (t[2] >> 26) | (t[3] << 25);
    let t3 = (t[3] >> 39) | (t[4] << 12);
    let mut s = [0u8; 32];
    s[0..8].copy_from_slice(&t0.to_le_bytes());
    s[8..16].copy_from_slice(&t1.to_le_bytes());
    s[16..24].copy_from_slice(&t2.to_le_bytes());
    s[24..32].copy_from_slice(&t3.to_le_bytes());
    s
}

fn fe_add(f: &Fe, g: &Fe) -> Fe {
    [
        f[0] + g[0],
        f[1] + g[1],
        f[2] + g[2],
        f[3] + g[3],
        f[4] + g[4],
    ]
}

fn fe_sub(f: &Fe, g: &Fe) -> Fe {
    let mut h = *g;
    h[1] += h[0] >> 51;
    h[0] &= MASK51;
    h[2] += h[1] >> 51;
    h[1] &= MASK51;
    h[3] += h[2] >> 51;
    h[2] &= MASK51;
    h[4] += h[3] >> 51;
    h[3] &= MASK51;
    h[0] += 19 * (h[4] >> 51);
    h[4] &= MASK51;
    [
        (f[0] + 0xf_ffff_ffff_ffda) - h[0],
        (f[1] + 0xf_ffff_ffff_fffe) - h[1],
        (f[2] + 0xf_ffff_ffff_fffe) - h[2],
        (f[3] + 0xf_ffff_ffff_fffe) - h[3],
        (f[4] + 0xf_ffff_ffff_fffe) - h[4],
    ]
}

fn fe_neg(f: &Fe) -> Fe {
    fe_sub(&FE0, f)
}

/// `fe25519_cmov()`: `f = g` when `b` is 1.
fn fe_cmov(f: &mut Fe, g: &Fe, b: u32) {
    let mask = (-i64::from(b)) as u64;
    for i in 0..5 {
        f[i] ^= (f[i] ^ g[i]) & mask;
    }
}

/// `fe25519_cswap()`.
fn fe_cswap(f: &mut Fe, g: &mut Fe, b: u32) {
    let mask = (-i64::from(b)) as u64;
    for i in 0..5 {
        let x = (f[i] ^ g[i]) & mask;
        f[i] ^= x;
        g[i] ^= x;
    }
}

fn fe_isnegative(f: &Fe) -> u32 {
    u32::from(fe_tobytes(f)[0] & 1)
}

fn fe_iszero(f: &Fe) -> u32 {
    is_zero(&fe_tobytes(f)) as u32
}

/// The carry chain shared by `fe25519_mul()`, `_sq()` and `_sq2()`.
fn fe_carry(r: [u128; 5]) -> Fe {
    let [r0, mut r1, mut r2, mut r3, mut r4] = r;
    let mut r00 = (r0 as u64) & MASK51;
    let mut carry = r0 >> 51;
    r1 += carry;
    let mut r01 = (r1 as u64) & MASK51;
    carry = r1 >> 51;
    r2 += carry;
    let mut r02 = (r2 as u64) & MASK51;
    carry = r2 >> 51;
    r3 += carry;
    let r03 = (r3 as u64) & MASK51;
    carry = r3 >> 51;
    r4 += carry;
    let r04 = (r4 as u64) & MASK51;
    carry = r4 >> 51;
    r00 += 19 * (carry as u64);
    let c = r00 >> 51;
    r00 &= MASK51;
    r01 += c;
    let c = r01 >> 51;
    r01 &= MASK51;
    r02 += c;
    [r00, r01, r02, r03, r04]
}

fn m(a: u64, b: u64) -> u128 {
    u128::from(a) * u128::from(b)
}

fn fe_mul(f: &Fe, g: &Fe) -> Fe {
    let [f0, f1, f2, f3, f4] = *f;
    let [g0, g1, g2, g3, g4] = *g;
    let f1_19 = 19 * f1;
    let f2_19 = 19 * f2;
    let f3_19 = 19 * f3;
    let f4_19 = 19 * f4;
    fe_carry([
        m(f0, g0) + m(f1_19, g4) + m(f2_19, g3) + m(f3_19, g2) + m(f4_19, g1),
        m(f0, g1) + m(f1, g0) + m(f2_19, g4) + m(f3_19, g3) + m(f4_19, g2),
        m(f0, g2) + m(f1, g1) + m(f2, g0) + m(f3_19, g4) + m(f4_19, g3),
        m(f0, g3) + m(f1, g2) + m(f2, g1) + m(f3, g0) + m(f4_19, g4),
        m(f0, g4) + m(f1, g3) + m(f2, g2) + m(f3, g1) + m(f4, g0),
    ])
}

fn fe_sq_terms(f: &Fe) -> [u128; 5] {
    let [f0, f1, f2, f3, f4] = *f;
    let f0_2 = f0 << 1;
    let f1_2 = f1 << 1;
    let f1_38 = 38 * f1;
    let f2_38 = 38 * f2;
    let f3_38 = 38 * f3;
    let f3_19 = 19 * f3;
    let f4_19 = 19 * f4;
    [
        m(f0, f0) + m(f1_38, f4) + m(f2_38, f3),
        m(f0_2, f1) + m(f2_38, f4) + m(f3_19, f3),
        m(f0_2, f2) + m(f1, f1) + m(f3_38, f4),
        m(f0_2, f3) + m(f1_2, f2) + m(f4_19, f4),
        m(f0_2, f4) + m(f1_2, f3) + m(f2, f2),
    ]
}

fn fe_sq(f: &Fe) -> Fe {
    fe_carry(fe_sq_terms(f))
}

/// `fe25519_sq2()`: 2·f².
fn fe_sq2(f: &Fe) -> Fe {
    let r = fe_sq_terms(f);
    fe_carry([r[0] << 1, r[1] << 1, r[2] << 1, r[3] << 1, r[4] << 1])
}

/// `fe25519_scalar_product()`.
fn fe_scalar_product(f: &Fe, n: u32) -> Fe {
    let sn = u128::from(n);
    let mut a = u128::from(f[0]) * sn;
    let h0 = (a as u64) & MASK51;
    a = u128::from(f[1]) * sn + u128::from((a >> 51) as u64);
    let h1 = (a as u64) & MASK51;
    a = u128::from(f[2]) * sn + u128::from((a >> 51) as u64);
    let h2 = (a as u64) & MASK51;
    a = u128::from(f[3]) * sn + u128::from((a >> 51) as u64);
    let h3 = (a as u64) & MASK51;
    a = u128::from(f[4]) * sn + u128::from((a >> 51) as u64);
    let h4 = (a as u64) & MASK51;
    [h0 + ((a >> 51) as u64) * 19, h1, h2, h3, h4]
}

fn fe_sqn(f: &Fe, n: usize) -> Fe {
    let mut t = *f;
    for _ in 0..n {
        t = fe_sq(&t);
    }
    t
}

/// `fe25519_invert()`.
pub(crate) fn fe_invert(z: &Fe) -> Fe {
    fe_invert_chain(z, fe_sqn)
}

/// `fe25519_invert()`'s addition chain, `sqn` running its squarings.
/// Inlined, so that a caller compiled for more CPU features than the
/// crate's (the X25519 kernel's, for BMI2) compiles the chain for them.
#[allow(clippy::inline_always)]
#[inline(always)]
fn fe_invert_chain(z: &Fe, sqn: impl Fn(&Fe, usize) -> Fe) -> Fe {
    let t0 = fe_sq(z);
    let mut t1 = sqn(&t0, 2);
    t1 = fe_mul(z, &t1);
    let t0 = fe_mul(&t0, &t1);
    let mut t2 = fe_sq(&t0);
    t1 = fe_mul(&t1, &t2);
    t2 = sqn(&t1, 5);
    t1 = fe_mul(&t2, &t1);
    t2 = sqn(&t1, 10);
    t2 = fe_mul(&t2, &t1);
    let mut t3 = sqn(&t2, 20);
    t2 = fe_mul(&t3, &t2);
    t2 = sqn(&t2, 10);
    t1 = fe_mul(&t2, &t1);
    t2 = sqn(&t1, 50);
    t2 = fe_mul(&t2, &t1);
    t3 = sqn(&t2, 100);
    t2 = fe_mul(&t3, &t2);
    t2 = sqn(&t2, 50);
    t1 = fe_mul(&t2, &t1);
    t1 = sqn(&t1, 5);
    fe_mul(&t1, &t0)
}

/// `fe25519_pow22523()`: z^((p-5)/8).
fn fe_pow22523(z: &Fe) -> Fe {
    let mut t0 = fe_sq(z);
    let mut t1 = fe_sqn(&t0, 2);
    t1 = fe_mul(z, &t1);
    t0 = fe_mul(&t0, &t1);
    t0 = fe_sq(&t0);
    t0 = fe_mul(&t1, &t0);
    t1 = fe_sqn(&t0, 5);
    t0 = fe_mul(&t1, &t0);
    t1 = fe_sqn(&t0, 10);
    t1 = fe_mul(&t1, &t0);
    let mut t2 = fe_sqn(&t1, 20);
    t1 = fe_mul(&t2, &t1);
    t1 = fe_sqn(&t1, 10);
    t0 = fe_mul(&t1, &t0);
    t1 = fe_sqn(&t0, 50);
    t1 = fe_mul(&t1, &t0);
    t2 = fe_sqn(&t1, 100);
    t1 = fe_mul(&t2, &t1);
    t1 = fe_sqn(&t1, 50);
    t0 = fe_mul(&t1, &t0);
    t0 = fe_sqn(&t0, 2);
    fe_mul(&t0, z)
}

fn fe_cneg(f: &Fe, b: u32) -> Fe {
    let negf = fe_neg(f);
    let mut h = *f;
    fe_cmov(&mut h, &negf, b);
    h
}

fn fe_abs(f: &Fe) -> Fe {
    fe_cneg(f, fe_isnegative(f))
}

// ---------------------------------------------------------------------------
// Group elements

#[derive(Clone, Copy)]
pub(crate) struct P2 {
    x: Fe,
    y: Fe,
    z: Fe,
}

#[derive(Clone, Copy)]
pub(crate) struct P3 {
    x: Fe,
    y: Fe,
    z: Fe,
    t: Fe,
}

#[derive(Clone, Copy)]
struct P1p1 {
    x: Fe,
    y: Fe,
    z: Fe,
    t: Fe,
}

#[derive(Clone, Copy)]
struct Precomp {
    yplusx: Fe,
    yminusx: Fe,
    xy2d: Fe,
}

#[derive(Clone, Copy)]
struct Cached {
    yplusx: Fe,
    yminusx: Fe,
    z: Fe,
    t2d: Fe,
}

const P3_0: P3 = P3 {
    x: FE0,
    y: FE1,
    z: FE1,
    t: FE0,
};

const P2_0: P2 = P2 {
    x: FE0,
    y: FE1,
    z: FE1,
};

const PRECOMP_0: Precomp = Precomp {
    yplusx: FE1,
    yminusx: FE1,
    xy2d: FE0,
};

const CACHED_0: Cached = Cached {
    yplusx: FE1,
    yminusx: FE1,
    z: FE1,
    t2d: FE0,
};

fn precomp(t: &[[u64; 5]; 3]) -> Precomp {
    Precomp {
        yplusx: t[0],
        yminusx: t[1],
        xy2d: t[2],
    }
}

/// `ge25519_add()`: p + q.
fn ge_add(p: &P3, q: &Cached) -> P1p1 {
    let x = fe_add(&p.y, &p.x);
    let y = fe_sub(&p.y, &p.x);
    let z = fe_mul(&x, &q.yplusx);
    let y = fe_mul(&y, &q.yminusx);
    let t = fe_mul(&q.t2d, &p.t);
    let x = fe_mul(&p.z, &q.z);
    let t0 = fe_add(&x, &x);
    P1p1 {
        x: fe_sub(&z, &y),
        y: fe_add(&z, &y),
        z: fe_add(&t0, &t),
        t: fe_sub(&t0, &t),
    }
}

/// `ge25519_sub()`: p - q.
fn ge_sub(p: &P3, q: &Cached) -> P1p1 {
    let x = fe_add(&p.y, &p.x);
    let y = fe_sub(&p.y, &p.x);
    let z = fe_mul(&x, &q.yminusx);
    let y = fe_mul(&y, &q.yplusx);
    let t = fe_mul(&q.t2d, &p.t);
    let x = fe_mul(&p.z, &q.z);
    let t0 = fe_add(&x, &x);
    P1p1 {
        x: fe_sub(&z, &y),
        y: fe_add(&z, &y),
        z: fe_sub(&t0, &t),
        t: fe_add(&t0, &t),
    }
}

/// `ge25519_madd()`.
fn ge_madd(p: &P3, q: &Precomp) -> P1p1 {
    let x = fe_add(&p.y, &p.x);
    let y = fe_sub(&p.y, &p.x);
    let z = fe_mul(&x, &q.yplusx);
    let y = fe_mul(&y, &q.yminusx);
    let t = fe_mul(&q.xy2d, &p.t);
    let t0 = fe_add(&p.z, &p.z);
    P1p1 {
        x: fe_sub(&z, &y),
        y: fe_add(&z, &y),
        z: fe_add(&t0, &t),
        t: fe_sub(&t0, &t),
    }
}

/// `ge25519_msub()`.
fn ge_msub(p: &P3, q: &Precomp) -> P1p1 {
    let x = fe_add(&p.y, &p.x);
    let y = fe_sub(&p.y, &p.x);
    let z = fe_mul(&x, &q.yminusx);
    let y = fe_mul(&y, &q.yplusx);
    let t = fe_mul(&q.xy2d, &p.t);
    let t0 = fe_add(&p.z, &p.z);
    P1p1 {
        x: fe_sub(&z, &y),
        y: fe_add(&z, &y),
        z: fe_sub(&t0, &t),
        t: fe_add(&t0, &t),
    }
}

fn p1p1_to_p2(p: &P1p1) -> P2 {
    P2 {
        x: fe_mul(&p.x, &p.t),
        y: fe_mul(&p.y, &p.z),
        z: fe_mul(&p.z, &p.t),
    }
}

fn p1p1_to_p3(p: &P1p1) -> P3 {
    P3 {
        x: fe_mul(&p.x, &p.t),
        y: fe_mul(&p.y, &p.z),
        z: fe_mul(&p.z, &p.t),
        t: fe_mul(&p.x, &p.y),
    }
}

/// `ge25519_p2_dbl()`.
fn p2_dbl(p: &P2) -> P1p1 {
    let x = fe_sq(&p.x);
    let z = fe_sq(&p.y);
    let t = fe_sq2(&p.z);
    let y = fe_add(&p.x, &p.y);
    let t0 = fe_sq(&y);
    let y = fe_add(&z, &x);
    let z = fe_sub(&z, &x);
    P1p1 {
        x: fe_sub(&t0, &y),
        y,
        z,
        t: fe_sub(&t, &z),
    }
}

fn p3_to_p2(p: &P3) -> P2 {
    P2 {
        x: p.x,
        y: p.y,
        z: p.z,
    }
}

fn p3_dbl(p: &P3) -> P1p1 {
    p2_dbl(&p3_to_p2(p))
}

/// `ge25519_p3_to_cached()`.
fn p3_to_cached(p: &P3) -> Cached {
    Cached {
        yplusx: fe_add(&p.y, &p.x),
        yminusx: fe_sub(&p.y, &p.x),
        z: p.z,
        t2d: fe_mul(&p.t, &D2),
    }
}

/// `ge25519_tobytes()`.
fn p2_tobytes(h: &P2) -> [u8; 32] {
    let recip = fe_invert(&h.z);
    let x = fe_mul(&h.x, &recip);
    let y = fe_mul(&h.y, &recip);
    let mut s = fe_tobytes(&y);
    s[31] ^= (fe_isnegative(&x) as u8) << 7;
    s
}

/// `ge25519_p3_tobytes()`.
pub(crate) fn p3_tobytes(h: &P3) -> [u8; 32] {
    p2_tobytes(&p3_to_p2(h))
}

/// The square-root step shared by `ge25519_frombytes()` and its
/// `_negate_vartime` form: (y, u, v, vxx, x) for an encoding.
fn decompress_parts(s: &[u8; 32]) -> (Fe, Fe, Fe, Fe) {
    let y = fe_frombytes(s);
    let u = fe_sq(&y);
    let v = fe_mul(&u, &D);
    let u = fe_sub(&u, &FE1);
    let v = fe_add(&v, &FE1);
    let v3 = fe_mul(&fe_sq(&v), &v);
    let mut x = fe_sq(&v3);
    x = fe_mul(&x, &v);
    x = fe_mul(&x, &u);
    x = fe_pow22523(&x);
    x = fe_mul(&x, &v3);
    x = fe_mul(&x, &u);
    let vxx = fe_mul(&fe_sq(&x), &v);
    (y, u, x, vxx)
}

/// `ge25519_frombytes_negate_vartime()`.
fn ge_frombytes_negate_vartime(s: &[u8; 32]) -> Option<P3> {
    let (y, u, mut x, vxx) = decompress_parts(s);
    if fe_iszero(&fe_sub(&vxx, &u)) == 0 {
        if fe_iszero(&fe_add(&vxx, &u)) == 0 {
            return None;
        }
        x = fe_mul(&x, &SQRTM1);
    }
    if fe_isnegative(&x) == u32::from(s[31] >> 7) {
        x = fe_neg(&x);
    }
    let t = fe_mul(&x, &y);
    Some(P3 { x, y, z: FE1, t })
}

/// `slide_vartime()`.
fn slide_vartime(a: &[u8; 32]) -> [i8; 256] {
    let mut r = [0i8; 256];
    for (i, v) in r.iter_mut().enumerate() {
        *v = (1 & (a[i >> 3] >> (i & 7))) as i8;
    }
    for i in 0..256 {
        if r[i] == 0 {
            continue;
        }
        let mut b = 1;
        while b <= 6 && i + b < 256 {
            if r[i + b] != 0 {
                let ribs = i32::from(r[i + b]) << b;
                let cmp = i32::from(r[i]) + ribs;
                if cmp <= 15 {
                    r[i] = cmp as i8;
                    r[i + b] = 0;
                } else {
                    let cmp = i32::from(r[i]) - ribs;
                    if cmp < -15 {
                        break;
                    }
                    r[i] = cmp as i8;
                    for v in &mut r[i + b..] {
                        if *v == 0 {
                            *v = 1;
                            break;
                        }
                        *v = 0;
                    }
                }
            }
            b += 1;
        }
    }
    r
}

/// The odd multiples A, 3A, ..., 15A of `ge25519_double_scalarmult_vartime()`
/// and `ge25519_mul_l()`.
fn odd_multiples(a: &P3) -> [Cached; 8] {
    let mut ai = [CACHED_0; 8];
    ai[0] = p3_to_cached(a);
    let a2 = p1p1_to_p3(&p3_dbl(a));
    for i in 1..8 {
        let u = p1p1_to_p3(&ge_add(&a2, &ai[i - 1]));
        ai[i] = p3_to_cached(&u);
    }
    ai
}

/// `ge25519_double_scalarmult_vartime()`: a·A + b·B.
fn double_scalarmult_vartime(a: &[u8; 32], big_a: &P3, b: &[u8; 32]) -> P2 {
    let aslide = slide_vartime(a);
    let bslide = slide_vartime(b);
    let ai = odd_multiples(big_a);
    let mut r = P2_0;
    let mut i = 255usize;
    loop {
        if aslide[i] != 0 || bslide[i] != 0 {
            break;
        }
        if i == 0 {
            return r;
        }
        i -= 1;
    }
    loop {
        let mut t = p2_dbl(&r);
        if aslide[i] > 0 {
            let u = p1p1_to_p3(&t);
            t = ge_add(&u, &ai[(aslide[i] / 2) as usize]);
        } else if aslide[i] < 0 {
            let u = p1p1_to_p3(&t);
            t = ge_sub(&u, &ai[((-aslide[i]) / 2) as usize]);
        }
        if bslide[i] > 0 {
            let u = p1p1_to_p3(&t);
            t = ge_madd(&u, &precomp(&BI[(bslide[i] / 2) as usize]));
        } else if bslide[i] < 0 {
            let u = p1p1_to_p3(&t);
            t = ge_msub(&u, &precomp(&BI[((-bslide[i]) / 2) as usize]));
        }
        r = p1p1_to_p2(&t);
        if i == 0 {
            return r;
        }
        i -= 1;
    }
}

/// `equal()`: 1 when b == c.
fn equal(b: i8, c: i8) -> u32 {
    let x = u32::from((b as u8) ^ (c as u8));
    x.wrapping_sub(1) >> 31
}

/// `negative()`: 1 when b < 0.
fn negative(b: i8) -> u32 {
    ((i64::from(b) as u64) >> 63) as u32
}

/// The |b| of `ge25519_cmov8()`.
fn babs(b: i8) -> i8 {
    let bnegative = negative(b) as u8;
    (b as u8).wrapping_sub(((bnegative.wrapping_neg()) & (b as u8)).wrapping_mul(2)) as i8
}

fn cmov_precomp(t: &mut Precomp, u: &Precomp, b: u32) {
    fe_cmov(&mut t.yplusx, &u.yplusx, b);
    fe_cmov(&mut t.yminusx, &u.yminusx, b);
    fe_cmov(&mut t.xy2d, &u.xy2d, b);
}

fn cmov_cached(t: &mut Cached, u: &Cached, b: u32) {
    fe_cmov(&mut t.yplusx, &u.yplusx, b);
    fe_cmov(&mut t.yminusx, &u.yminusx, b);
    fe_cmov(&mut t.z, &u.z, b);
    fe_cmov(&mut t.t2d, &u.t2d, b);
}

/// `ge25519_cmov8_base()`.
fn cmov8_base(pos: usize, b: i8) -> Precomp {
    let babs = babs(b);
    let mut t = PRECOMP_0;
    for (j, entry) in BASE[pos].iter().enumerate() {
        cmov_precomp(&mut t, &precomp(entry), equal(babs, j as i8 + 1));
    }
    let minust = Precomp {
        yplusx: t.yminusx,
        yminusx: t.yplusx,
        xy2d: fe_neg(&t.xy2d),
    };
    cmov_precomp(&mut t, &minust, negative(b));
    t
}

/// `ge25519_cmov8_cached()`.
fn cmov8_cached(cached: &[Cached; 8], b: i8) -> Cached {
    let babs = babs(b);
    let mut t = CACHED_0;
    for (j, entry) in cached.iter().enumerate() {
        cmov_cached(&mut t, entry, equal(babs, j as i8 + 1));
    }
    let minust = Cached {
        yplusx: t.yminusx,
        yminusx: t.yplusx,
        z: t.z,
        t2d: fe_neg(&t.t2d),
    };
    cmov_cached(&mut t, &minust, negative(b));
    t
}

/// The signed radix-16 digits of a scalar whose top bit is clear.
fn radix16(a: &[u8; 32]) -> [i8; 64] {
    let mut e = [0i8; 64];
    for i in 0..32 {
        e[2 * i] = (a[i] & 15) as i8;
        e[2 * i + 1] = ((a[i] >> 4) & 15) as i8;
    }
    let mut carry: i8 = 0;
    for v in &mut e[..63] {
        *v += carry;
        carry = (*v + 8) >> 4;
        *v -= carry * 16;
    }
    e[63] += carry;
    e
}

/// `ge25519_scalarmult()`: a·p, `a[31] <= 127`.
pub(crate) fn scalarmult(a: &[u8; 32], p: &P3) -> P3 {
    let mut pi = [CACHED_0; 8];
    pi[0] = p3_to_cached(p);
    let p2 = p1p1_to_p3(&p3_dbl(p));
    pi[1] = p3_to_cached(&p2);
    let p3 = p1p1_to_p3(&ge_add(p, &pi[1]));
    pi[2] = p3_to_cached(&p3);
    let p4 = p1p1_to_p3(&p3_dbl(&p2));
    pi[3] = p3_to_cached(&p4);
    let p5 = p1p1_to_p3(&ge_add(p, &pi[3]));
    pi[4] = p3_to_cached(&p5);
    let p6 = p1p1_to_p3(&p3_dbl(&p3));
    pi[5] = p3_to_cached(&p6);
    let p7 = p1p1_to_p3(&ge_add(p, &pi[5]));
    pi[6] = p3_to_cached(&p7);
    let p8 = p1p1_to_p3(&p3_dbl(&p4));
    pi[7] = p3_to_cached(&p8);

    let e = radix16(a);
    let mut h = P3_0;
    for i in (1..64).rev() {
        let t = cmov8_cached(&pi, e[i]);
        let mut r = ge_add(&h, &t);
        for _ in 0..4 {
            let s = p1p1_to_p2(&r);
            r = p2_dbl(&s);
        }
        h = p1p1_to_p3(&r);
    }
    let t = cmov8_cached(&pi, e[0]);
    p1p1_to_p3(&ge_add(&h, &t))
}

/// `ge25519_scalarmult_base()`: a·B, `a[31] <= 127`.
pub(crate) fn scalarmult_base(a: &[u8; 32]) -> P3 {
    let e = radix16(a);
    let mut h = P3_0;
    for i in (1..64).step_by(2) {
        let t = cmov8_base(i / 2, e[i]);
        h = p1p1_to_p3(&ge_madd(&h, &t));
    }
    let mut r = p3_dbl(&h);
    for _ in 0..3 {
        let s = p1p1_to_p2(&r);
        r = p2_dbl(&s);
    }
    h = p1p1_to_p3(&r);
    for i in (0..64).step_by(2) {
        let t = cmov8_base(i / 2, e[i]);
        h = p1p1_to_p3(&ge_madd(&h, &t));
    }
    h
}

/// `ge25519_mul_l()`: multiplies by the group order.
fn mul_l(a: &P3) -> P3 {
    const ASLIDE: [i8; 253] = {
        let mut s = [0i8; 253];
        let nz: [(usize, i8); 23] = [
            (0, 13),
            (5, -1),
            (10, -11),
            (17, -5),
            (24, -3),
            (29, -13),
            (34, 7),
            (40, 3),
            (45, -13),
            (50, 5),
            (59, 11),
            (65, 11),
            (70, -13),
            (77, -3),
            (83, -1),
            (88, 3),
            (93, -11),
            (101, 15),
            (107, -1),
            (112, -1),
            (117, 7),
            (122, 5),
            (252, 1),
        ];
        let mut k = 0;
        while k < nz.len() {
            s[nz[k].0] = nz[k].1;
            k += 1;
        }
        s
    };
    let ai = odd_multiples(a);
    let mut r = P3_0;
    for i in (0..253).rev() {
        let mut t = p3_dbl(&r);
        if ASLIDE[i] > 0 {
            let u = p1p1_to_p3(&t);
            t = ge_add(&u, &ai[(ASLIDE[i] / 2) as usize]);
        } else if ASLIDE[i] < 0 {
            let u = p1p1_to_p3(&t);
            t = ge_sub(&u, &ai[((-ASLIDE[i]) / 2) as usize]);
        }
        r = p1p1_to_p3(&t);
    }
    r
}

/// `ge25519_is_on_main_subgroup()`.
fn is_on_main_subgroup(p: &P3) -> bool {
    fe_iszero(&mul_l(p).x) != 0
}

/// `ge25519_is_canonical()`: whether the y coordinate is below p.
fn ge_is_canonical(s: &[u8; 32]) -> bool {
    let mut c = u32::from((s[31] & 0x7f) ^ 0x7f);
    for &b in s[1..31].iter().rev() {
        c |= u32::from(b ^ 0xff);
    }
    c = c.wrapping_sub(1) >> 8;
    let d = (0xed_u32 - 1).wrapping_sub(u32::from(s[0])) >> 8;
    1 - (c & d & 1) != 0
}

/// The encodings of the points of small order, as both
/// `ge25519_has_small_order()` (Edwards y) and X25519's `has_small_order()`
/// (Montgomery u) list them; compared with the top bit cleared.
fn blacklisted(s: &[u8; 32], blacklist: &[[u8; 32]; 7]) -> bool {
    let mut c = [0u32; 7];
    for j in 0..31 {
        for (ci, bl) in c.iter_mut().zip(blacklist) {
            *ci |= u32::from(s[j] ^ bl[j]);
        }
    }
    for (ci, bl) in c.iter_mut().zip(blacklist) {
        *ci |= u32::from((s[31] & 0x7f) ^ bl[31]);
    }
    let mut k: u32 = 0;
    for ci in c {
        k |= ci.wrapping_sub(1);
    }
    (k >> 8) & 1 != 0
}

const fn ff_tail(first: u8) -> [u8; 32] {
    let mut s = [0xffu8; 32];
    s[0] = first;
    s[31] = 0x7f;
    s
}

const fn one_byte(first: u8) -> [u8; 32] {
    let mut s = [0u8; 32];
    s[0] = first;
    s
}

/// `ge25519_has_small_order()`.
pub(crate) fn has_small_order(s: &[u8; 32]) -> bool {
    const BLACKLIST: [[u8; 32]; 7] = [
        one_byte(0),
        one_byte(1),
        [
            0x26, 0xe8, 0x95, 0x8f, 0xc2, 0xb2, 0x27, 0xb0, 0x45, 0xc3, 0xf4, 0x89, 0xf2, 0xef,
            0x98, 0xf0, 0xd5, 0xdf, 0xac, 0x05, 0xd3, 0xc6, 0x33, 0x39, 0xb1, 0x38, 0x02, 0x88,
            0x6d, 0x53, 0xfc, 0x05,
        ],
        [
            0xc7, 0x17, 0x6a, 0x70, 0x3d, 0x4d, 0xd8, 0x4f, 0xba, 0x3c, 0x0b, 0x76, 0x0d, 0x10,
            0x67, 0x0f, 0x2a, 0x20, 0x53, 0xfa, 0x2c, 0x39, 0xcc, 0xc6, 0x4e, 0xc7, 0xfd, 0x77,
            0x92, 0xac, 0x03, 0x7a,
        ],
        ff_tail(0xec),
        ff_tail(0xed),
        ff_tail(0xee),
    ];
    blacklisted(s, &BLACKLIST)
}

/// `has_small_order()` of `x25519_ref10.c`.
fn x25519_has_small_order(s: &[u8; 32]) -> bool {
    const BLACKLIST: [[u8; 32]; 7] = [
        one_byte(0),
        one_byte(1),
        [
            0xe0, 0xeb, 0x7a, 0x7c, 0x3b, 0x41, 0xb8, 0xae, 0x16, 0x56, 0xe3, 0xfa, 0xf1, 0x9f,
            0xc4, 0x6a, 0xda, 0x09, 0x8d, 0xeb, 0x9c, 0x32, 0xb1, 0xfd, 0x86, 0x62, 0x05, 0x16,
            0x5f, 0x49, 0xb8, 0x00,
        ],
        [
            0x5f, 0x9c, 0x95, 0xbc, 0xa3, 0x50, 0x8c, 0x24, 0xb1, 0xd0, 0xb1, 0x55, 0x9c, 0x83,
            0xef, 0x5b, 0x04, 0x44, 0x5c, 0xc4, 0x58, 0x1c, 0x8e, 0x86, 0xd8, 0x22, 0x4e, 0xdd,
            0xd0, 0x9f, 0x11, 0x57,
        ],
        ff_tail(0xec),
        ff_tail(0xed),
        ff_tail(0xee),
    ];
    blacklisted(s, &BLACKLIST)
}

// ---------------------------------------------------------------------------
// Scalars mod L = 2^252 + 27742317777372353535851937790883648493

const L: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
];

/// Reduces a 64-limb little-endian base-256 number (limbs may exceed a
/// byte and be negative) mod L, canonically.
fn mod_l(x: &mut [i64; 64]) -> [u8; 32] {
    for i in (32..64).rev() {
        let mut carry: i64 = 0;
        let mut j = i - 32;
        while j < i - 12 {
            x[j] += carry - 16 * x[i] * i64::from(L[j - (i - 32)]);
            carry = (x[j] + 128) >> 8;
            x[j] -= carry << 8;
            j += 1;
        }
        x[j] += carry;
        x[i] = 0;
    }
    let mut carry: i64 = 0;
    for j in 0..32 {
        x[j] += carry - (x[31] >> 4) * i64::from(L[j]);
        carry = x[j] >> 8;
        x[j] &= 255;
    }
    for j in 0..32 {
        x[j] -= carry * i64::from(L[j]);
    }
    let mut r = [0u8; 32];
    for i in 0..32 {
        x[i + 1] += x[i] >> 8;
        r[i] = (x[i] & 255) as u8;
    }
    r
}

/// `sc25519_reduce()`: a 64-byte number mod L.
pub(crate) fn sc_reduce(s: &[u8; 64]) -> [u8; 32] {
    let mut x = [0i64; 64];
    for (xi, &b) in x.iter_mut().zip(s) {
        *xi = i64::from(b);
    }
    mod_l(&mut x)
}

/// `sc25519_muladd()`: (a·b + c) mod L.
pub(crate) fn sc_muladd(a: &[u8; 32], b: &[u8; 32], c: &[u8; 32]) -> [u8; 32] {
    let mut x = [0i64; 64];
    for (xi, &ci) in x.iter_mut().zip(c) {
        *xi = i64::from(ci);
    }
    for i in 0..32 {
        for j in 0..32 {
            x[i + j] += i64::from(a[i]) * i64::from(b[j]);
        }
    }
    mod_l(&mut x)
}

/// `sc25519_mul()`: (a·b) mod L.
pub(crate) fn sc_mul(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    sc_muladd(a, b, &[0; 32])
}

fn sc_sqmul(s: &[u8; 32], n: usize, a: &[u8; 32]) -> [u8; 32] {
    let mut t = *s;
    for _ in 0..n {
        t = sc_mul(&t, &t);
    }
    sc_mul(&t, a)
}

/// `sc25519_invert()`: s^(L-2) mod L, by ref10's addition chain.
pub(crate) fn sc_invert(s: &[u8; 32]) -> [u8; 32] {
    let t10 = sc_mul(s, s);
    let t100 = sc_mul(&t10, &t10);
    let t11 = sc_mul(&t10, s);
    let t101 = sc_mul(&t10, &t11);
    let t111 = sc_mul(&t10, &t101);
    let t1001 = sc_mul(&t10, &t111);
    let t1011 = sc_mul(&t10, &t1001);
    let t1111 = sc_mul(&t100, &t1011);
    let mut r = sc_mul(&t1111, s);
    for (n, a) in [
        (123 + 3, &t101),
        (2 + 2, &t11),
        (1 + 4, &t1111),
        (1 + 4, &t1111),
        (4, &t1001),
        (2, &t11),
        (1 + 4, &t1111),
        (1 + 3, &t101),
        (3 + 3, &t101),
        (3, &t111),
        (1 + 4, &t1111),
        (2 + 3, &t111),
        (2 + 2, &t11),
        (1 + 4, &t1011),
        (2 + 4, &t1011),
        (6 + 4, &t1001),
        (2 + 2, &t11),
        (3 + 2, &t11),
        (3 + 2, &t11),
        (1 + 4, &t1001),
        (1 + 3, &t111),
        (2 + 4, &t1111),
        (1 + 4, &t1011),
        (3, &t101),
        (2 + 4, &t1111),
        (3, &t101),
        (1 + 2, &t11),
    ] {
        r = sc_sqmul(&r, n, a);
    }
    r
}

/// `sc25519_is_canonical()`: whether s < L.
pub(crate) fn sc_is_canonical(s: &[u8; 32]) -> bool {
    let mut c: u32 = 0;
    let mut n: u32 = 1;
    for i in (0..32).rev() {
        c |= ((u32::from(s[i]).wrapping_sub(u32::from(L[i]))) >> 8) & n;
        n &= (u32::from(s[i] ^ L[i]).wrapping_sub(1)) >> 8;
    }
    c != 0
}

/// `crypto_core_ed25519_scalar_random()` (and the ristretto255 one).
pub fn scalar_random(fill: &mut dyn FnMut(&mut [u8])) -> [u8; 32] {
    loop {
        let mut r = [0u8; 32];
        fill(&mut r);
        r[31] &= 0x1f;
        if sc_is_canonical(&r) && is_zero(&r) == 0 {
            return r;
        }
    }
}

/// `crypto_core_ed25519_scalar_invert()`: -1 for a zero scalar.
pub fn scalar_invert(s: &[u8; 32]) -> ([u8; 32], i32) {
    (sc_invert(s), -is_zero(s))
}

/// `crypto_core_ed25519_scalar_negate()`: (L·2^256 - s) mod L.
pub fn scalar_negate(s: &[u8; 32]) -> [u8; 32] {
    let mut t = [0u8; 64];
    t[32..].copy_from_slice(&L);
    let mut s_ = [0u8; 64];
    s_[..32].copy_from_slice(s);
    super::utils::sub(&mut t, &s_);
    sc_reduce(&t)
}

/// `crypto_core_ed25519_scalar_complement()`: (L·2^256 + 1 - s) mod L.
pub fn scalar_complement(s: &[u8; 32]) -> [u8; 32] {
    let mut t = [0u8; 64];
    t[0] = 1;
    t[32..].copy_from_slice(&L);
    let mut s_ = [0u8; 64];
    s_[..32].copy_from_slice(s);
    super::utils::sub(&mut t, &s_);
    sc_reduce(&t)
}

/// `crypto_core_ed25519_scalar_add()`: the 32-byte sum (its carry out of
/// the last byte dropped, as `sodium_add()` over 32 bytes does) mod L.
pub fn scalar_add(x: &[u8; 32], y: &[u8; 32]) -> [u8; 32] {
    let mut x_ = [0u8; 64];
    x_[..32].copy_from_slice(x);
    super::utils::add(&mut x_[..32], y);
    sc_reduce(&x_)
}

/// `crypto_core_ed25519_scalar_sub()`.
pub fn scalar_sub(x: &[u8; 32], y: &[u8; 32]) -> [u8; 32] {
    scalar_add(x, &scalar_negate(y))
}

// ---------------------------------------------------------------------------
// Ed25519 key conversion (crypto_sign/ed25519/ref10/keypair.c)

/// `crypto_sign_ed25519_pk_to_curve25519()`.
pub fn pk_to_curve25519(ed25519_pk: &[u8; 32]) -> Option<[u8; 32]> {
    if has_small_order(ed25519_pk) {
        return None;
    }
    let a = ge_frombytes_negate_vartime(ed25519_pk)?;
    if !is_on_main_subgroup(&a) {
        return None;
    }
    let one_minus_y = fe_invert(&fe_sub(&FE1, &a.y));
    let x = fe_mul(&fe_add(&FE1, &a.y), &one_minus_y);
    Some(fe_tobytes(&x))
}

/// The verification of `_crypto_sign_ed25519_verify_detached()` after
/// the hash: whether `sig` is a signature with hash scalar `h` under `pk`.
pub(crate) fn verify_with_hash(sig: &[u8; 64], pk: &[u8; 32], h: &[u8; 32]) -> bool {
    let mut r = [0u8; 32];
    r.copy_from_slice(&sig[..32]);
    let mut s = [0u8; 32];
    s.copy_from_slice(&sig[32..]);
    let Some(a) = ge_frombytes_negate_vartime(pk) else {
        return false;
    };
    let rcheck = p2_tobytes(&double_scalarmult_vartime(h, &a, &s));
    super::utils::verify(&rcheck, &r) == 0
}

/// The checks `_crypto_sign_ed25519_verify_detached()` makes before
/// hashing (libsodium without `ED25519_COMPAT`).
pub(crate) fn signature_acceptable(sig: &[u8; 64], pk: &[u8; 32]) -> bool {
    let mut r = [0u8; 32];
    r.copy_from_slice(&sig[..32]);
    let mut s = [0u8; 32];
    s.copy_from_slice(&sig[32..]);
    sc_is_canonical(&s) && !has_small_order(&r) && ge_is_canonical(pk) && !has_small_order(pk)
}

// ---------------------------------------------------------------------------
// X25519 (x25519_ref10.c, scalarmult_curve25519.c)

/// `crypto_scalarmult_curve25519()`: `None` for a small-order point or an
/// all-zero result.
pub fn x25519(n: &[u8; 32], p: &[u8; 32]) -> Option<[u8; 32]> {
    if x25519_has_small_order(p) {
        return None;
    }
    let t = x25519_clamp(n);
    let x1 = fe_frombytes(p);
    #[cfg(target_arch = "x86_64")]
    if let Some(q) = x25519_avx2::x25519(&t, &x1) {
        return (is_zero(&q) == 0).then_some(q);
    }
    let q = x25519_ladder_ref10(&t, &x1);
    (is_zero(&q) == 0).then_some(q)
}

/// The scalar's clamping in `crypto_scalarmult_curve25519_ref10()`.
fn x25519_clamp(n: &[u8; 32]) -> [u8; 32] {
    let mut t = *n;
    t[0] &= 0xf8;
    t[31] &= 0x7f;
    t[31] |= 0x40;
    t
}

/// The Montgomery ladder of `crypto_scalarmult_curve25519_ref10()` on the
/// clamped scalar `t`, and the affine result.
fn x25519_ladder_ref10(t: &[u8; 32], x1: &Fe) -> [u8; 32] {
    let x1 = *x1;
    let mut x2 = FE1;
    let mut z2 = FE0;
    let mut x3 = x1;
    let mut z3 = FE1;
    let mut swap: u32 = 0;
    for pos in (0..=254usize).rev() {
        let b = u32::from((t[pos / 8] >> (pos & 7)) & 1);
        swap ^= b;
        fe_cswap(&mut x2, &mut x3, swap);
        fe_cswap(&mut z2, &mut z3, swap);
        swap = b;
        let mut tmp0 = fe_sub(&x3, &z3);
        let mut tmp1 = fe_sub(&x2, &z2);
        x2 = fe_add(&x2, &z2);
        z2 = fe_add(&x3, &z3);
        z3 = fe_mul(&tmp0, &x2);
        z2 = fe_mul(&z2, &tmp1);
        tmp0 = fe_sq(&tmp1);
        tmp1 = fe_sq(&x2);
        x3 = fe_add(&z3, &z2);
        z2 = fe_sub(&z3, &z2);
        x2 = fe_mul(&tmp1, &tmp0);
        tmp1 = fe_sub(&tmp1, &tmp0);
        z2 = fe_sq(&z2);
        z3 = fe_scalar_product(&tmp1, 121_666);
        x3 = fe_sq(&x3);
        tmp0 = fe_add(&tmp0, &z3);
        z3 = fe_mul(&x1, &z2);
        z2 = fe_mul(&tmp1, &tmp0);
    }
    fe_cswap(&mut x2, &mut x3, swap);
    fe_cswap(&mut z2, &mut z3, swap);
    z2 = fe_invert(&z2);
    x2 = fe_mul(&x2, &z2);
    fe_tobytes(&x2)
}

/// `crypto_scalarmult_curve25519_base()`.
pub fn x25519_base(n: &[u8; 32]) -> [u8; 32] {
    let a = scalarmult_base(&x25519_clamp(n));
    // edwards_to_montgomery(): (Z + Y) / (Z - Y).
    let temp_x = fe_add(&a.z, &a.y);
    let temp_z = fe_invert(&fe_sub(&a.z, &a.y));
    fe_tobytes(&fe_mul(&temp_x, &temp_z))
}

// ---------------------------------------------------------------------------
// Ristretto255

/// `ristretto255_sqrt_ratio_m1()`.
fn sqrt_ratio_m1(u: &Fe, v: &Fe) -> (Fe, u32) {
    let v3 = fe_mul(&fe_sq(v), v);
    let mut x = fe_sq(&v3);
    x = fe_mul(&x, v);
    x = fe_mul(&x, u);
    x = fe_pow22523(&x);
    x = fe_mul(&x, &v3);
    x = fe_mul(&x, u);
    let vxx = fe_mul(&fe_sq(&x), v);
    let m_root_check = fe_sub(&vxx, u);
    let p_root_check = fe_add(&vxx, u);
    let f_root_check = fe_add(&vxx, &fe_mul(u, &SQRTM1));
    let has_m_root = fe_iszero(&m_root_check);
    let has_p_root = fe_iszero(&p_root_check);
    let has_f_root = fe_iszero(&f_root_check);
    let x_sqrtm1 = fe_mul(&x, &SQRTM1);
    fe_cmov(&mut x, &x_sqrtm1, has_p_root | has_f_root);
    (fe_abs(&x), has_m_root | has_p_root)
}

/// `ristretto255_is_canonical()`.
fn ristretto_is_canonical(s: &[u8; 32]) -> bool {
    let mut c = u32::from((s[31] & 0x7f) ^ 0x7f);
    for &b in s[1..31].iter().rev() {
        c |= u32::from(b ^ 0xff);
    }
    c = c.wrapping_sub(1) >> 8;
    let d = (0xed_u32 - 1).wrapping_sub(u32::from(s[0])) >> 8;
    1 - (((c & d) | u32::from(s[0])) & 1) != 0
}

/// `ristretto255_frombytes()`.
pub(crate) fn ristretto_frombytes(s: &[u8; 32]) -> Option<P3> {
    if !ristretto_is_canonical(s) {
        return None;
    }
    let s_ = fe_frombytes(s);
    let ss = fe_sq(&s_);
    let u1 = fe_sub(&FE1, &ss);
    let u1u1 = fe_sq(&u1);
    let u2 = fe_add(&FE1, &ss);
    let u2u2 = fe_sq(&u2);
    let mut v = fe_mul(&D, &u1u1);
    v = fe_neg(&v);
    v = fe_sub(&v, &u2u2);
    let v_u2u2 = fe_mul(&v, &u2u2);
    let (inv_sqrt, was_square) = sqrt_ratio_m1(&FE1, &v_u2u2);
    let mut x = fe_mul(&inv_sqrt, &u2);
    let mut y = fe_mul(&inv_sqrt, &x);
    y = fe_mul(&y, &v);
    x = fe_mul(&x, &s_);
    x = fe_add(&x, &x);
    x = fe_abs(&x);
    y = fe_mul(&u1, &y);
    let t = fe_mul(&x, &y);
    if (1 - was_square) | fe_isnegative(&t) | fe_iszero(&y) != 0 {
        return None;
    }
    Some(P3 { x, y, z: FE1, t })
}

/// `ristretto255_p3_tobytes()`.
pub(crate) fn ristretto_p3_tobytes(h: &P3) -> [u8; 32] {
    let zmy = fe_sub(&h.z, &h.y);
    let u1 = fe_mul(&fe_add(&h.z, &h.y), &zmy);
    let u2 = fe_mul(&h.x, &h.y);
    let u1_u2u2 = fe_mul(&u1, &fe_sq(&u2));
    let (inv_sqrt, _) = sqrt_ratio_m1(&FE1, &u1_u2u2);
    let den1 = fe_mul(&inv_sqrt, &u1);
    let den2 = fe_mul(&inv_sqrt, &u2);
    let mut z_inv = fe_mul(&den1, &den2);
    z_inv = fe_mul(&z_inv, &h.t);
    let ix = fe_mul(&h.x, &SQRTM1);
    let iy = fe_mul(&h.y, &SQRTM1);
    let eden = fe_mul(&den1, &INVSQRTAMD);
    let t_z_inv = fe_mul(&h.t, &z_inv);
    let rotate = fe_isnegative(&t_z_inv);
    let mut x_ = h.x;
    let mut y_ = h.y;
    let mut den_inv = den2;
    fe_cmov(&mut x_, &iy, rotate);
    fe_cmov(&mut y_, &ix, rotate);
    fe_cmov(&mut den_inv, &eden, rotate);
    let x_z_inv = fe_mul(&x_, &z_inv);
    y_ = fe_cneg(&y_, fe_isnegative(&x_z_inv));
    let mut s_ = fe_sub(&h.z, &y_);
    s_ = fe_mul(&den_inv, &s_);
    s_ = fe_abs(&s_);
    fe_tobytes(&s_)
}

/// `ristretto255_elligator()`.
fn ristretto_elligator(t: &Fe) -> P3 {
    let mut r = fe_sq(t);
    r = fe_mul(&SQRTM1, &r);
    let mut u = fe_add(&r, &FE1);
    u = fe_mul(&u, &ONEMSQD);
    let mut c = fe_neg(&FE1);
    let rpd = fe_add(&r, &D);
    let mut v = fe_mul(&r, &D);
    v = fe_sub(&c, &v);
    v = fe_mul(&v, &rpd);
    let (mut s, was_square) = sqrt_ratio_m1(&u, &v);
    let wasnt_square = 1 - was_square;
    let mut s_prime = fe_mul(&s, t);
    s_prime = fe_abs(&s_prime);
    s_prime = fe_neg(&s_prime);
    fe_cmov(&mut s, &s_prime, wasnt_square);
    fe_cmov(&mut c, &r, wasnt_square);
    let mut n = fe_sub(&r, &FE1);
    n = fe_mul(&n, &c);
    n = fe_mul(&n, &SQDMONE);
    n = fe_sub(&n, &v);
    let mut w0 = fe_add(&s, &s);
    w0 = fe_mul(&w0, &v);
    let w1 = fe_mul(&n, &SQRTADM1);
    let ss = fe_sq(&s);
    let w2 = fe_sub(&FE1, &ss);
    let w3 = fe_add(&FE1, &ss);
    P3 {
        x: fe_mul(&w0, &w3),
        y: fe_mul(&w2, &w1),
        z: fe_mul(&w1, &w3),
        t: fe_mul(&w0, &w2),
    }
}

/// `ristretto255_from_hash()` (`crypto_core_ristretto255_from_hash`).
pub fn ristretto_from_hash(h: &[u8; 64]) -> [u8; 32] {
    let mut h0 = [0u8; 32];
    h0.copy_from_slice(&h[..32]);
    let mut h1 = [0u8; 32];
    h1.copy_from_slice(&h[32..]);
    let p0 = ristretto_elligator(&fe_frombytes(&h0));
    let p1 = ristretto_elligator(&fe_frombytes(&h1));
    let p = p1p1_to_p3(&ge_add(&p0, &p3_to_cached(&p1)));
    ristretto_p3_tobytes(&p)
}

/// `crypto_core_ristretto255_is_valid_point()`.
pub fn ristretto_is_valid_point(p: &[u8; 32]) -> bool {
    ristretto_frombytes(p).is_some()
}

/// `crypto_core_ristretto255_add()`.
pub fn ristretto_add(p: &[u8; 32], q: &[u8; 32]) -> Option<[u8; 32]> {
    let p = ristretto_frombytes(p)?;
    let q = ristretto_frombytes(q)?;
    Some(ristretto_p3_tobytes(&p1p1_to_p3(&ge_add(
        &p,
        &p3_to_cached(&q),
    ))))
}

/// `crypto_core_ristretto255_sub()`.
pub fn ristretto_sub(p: &[u8; 32], q: &[u8; 32]) -> Option<[u8; 32]> {
    let p = ristretto_frombytes(p)?;
    let q = ristretto_frombytes(q)?;
    Some(ristretto_p3_tobytes(&p1p1_to_p3(&ge_sub(
        &p,
        &p3_to_cached(&q),
    ))))
}

/// `crypto_scalarmult_ristretto255()`: `None` for an invalid point or an
/// identity result.
pub fn scalarmult_ristretto255(n: &[u8; 32], p: &[u8; 32]) -> Option<[u8; 32]> {
    let p = ristretto_frombytes(p)?;
    let mut t = *n;
    t[31] &= 127;
    let q = ristretto_p3_tobytes(&scalarmult(&t, &p));
    (is_zero(&q) == 0).then_some(q)
}

/// `crypto_scalarmult_ristretto255_base()`.
pub fn scalarmult_ristretto255_base(n: &[u8; 32]) -> Option<[u8; 32]> {
    let mut t = *n;
    t[31] &= 127;
    let q = ristretto_p3_tobytes(&scalarmult_base(&t));
    (is_zero(&q) == 0).then_some(q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sodium::utils::bin2hex;

    #[test]
    fn rfc7748_x25519() {
        let mut k = [0u8; 32];
        crate::sodium::utils::hex2bin(
            32,
            b"a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4",
            None,
        )
        .bin
        .iter()
        .enumerate()
        .for_each(|(i, &b)| k[i] = b);
        let mut u = [0u8; 32];
        crate::sodium::utils::hex2bin(
            32,
            b"e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c",
            None,
        )
        .bin
        .iter()
        .enumerate()
        .for_each(|(i, &b)| u[i] = b);
        assert_eq!(
            bin2hex(&x25519(&k, &u).unwrap()),
            b"c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552"
        );
        assert_eq!(x25519(&k, &[0; 32]), None);
    }

    #[test]
    fn base_point_round_trip() {
        let mut one = [0u8; 32];
        one[0] = 1;
        let b = p3_tobytes(&scalarmult_base(&one));
        let mut expect = [0x66u8; 32];
        expect[0] = 0x58;
        assert_eq!(b, expect);
        // Decoding negates: -B differs from B only in the sign bit.
        let p = ge_frombytes_negate_vartime(&b).unwrap();
        let mut neg = b;
        neg[31] ^= 0x80;
        assert_eq!(p3_tobytes(&p), neg);
        assert!(is_on_main_subgroup(&p));
    }

    #[test]
    fn scalars() {
        let mut two = [0u8; 32];
        two[0] = 2;
        let inv = sc_invert(&two);
        let mut one = [0u8; 32];
        one[0] = 1;
        assert_eq!(sc_mul(&inv, &two), one);
        assert_eq!(scalar_add(&scalar_negate(&one), &one), [0u8; 32]);
        assert!(sc_is_canonical(&one));
        assert!(!sc_is_canonical(&L));
        let mut wide = [0u8; 64];
        wide[..32].copy_from_slice(&L);
        assert_eq!(sc_reduce(&wide), [0u8; 32]);
    }

    #[test]
    fn ristretto_base() {
        let mut one = [0u8; 32];
        one[0] = 1;
        let b = scalarmult_ristretto255_base(&one).unwrap();
        assert_eq!(
            bin2hex(&b),
            b"e2f2ae0a6abc4e71a884a961c500515f58e30b6aa582dd8db6a65945e08d2d76"
        );
        assert!(ristretto_is_valid_point(&b));
        let two = ristretto_add(&b, &b).unwrap();
        assert_eq!(
            bin2hex(&two),
            b"6a493210f7499cd17fecb510ae0cea23a110e8d5b901f8acadd3095c73a3b919"
        );
        assert_eq!(ristretto_sub(&two, &b), Some(b));
    }

    /// The fixed workloads for instruction counts (`perf stat -e
    /// instructions:u` on the release test binary, run with `--ignored
    /// --exact sodium::ed25519::tests::<name>`).  Expected values from
    /// PHP 8.5's `sodium_crypto_scalarmult()`, `_scalarmult_base()` and
    /// `sodium_crypto_box()`.
    #[test]
    #[ignore = "performance workload"]
    fn workload_x25519_2000() {
        let pk = x25519_base(&[b'j'; 32]);
        assert_eq!(
            bin2hex(&pk),
            b"a6244664d91d63fce62edf776cbfda72c88b68025f05cb0ca76c460d37fb8d30"
        );
        let mut q = None;
        for _ in 0..2000 {
            q = x25519(&[b'k'; 32], &pk);
        }
        assert_eq!(
            bin2hex(&q.unwrap()),
            b"4ad936d23033f38118ee455fa5ca72e32e9aacd6217dd2549a23a359466b261c"
        );
    }

    /// [`workload_x25519_2000`] on ref10's ladder alone, the code other
    /// CPUs run.
    #[test]
    #[ignore = "performance workload"]
    fn workload_x25519_ref10_2000() {
        let pk = x25519_base(&[b'j'; 32]);
        let (t, x1) = (x25519_clamp(&[b'k'; 32]), fe_frombytes(&pk));
        let mut q = [0; 32];
        for _ in 0..2000 {
            q = x25519_ladder_ref10(&std::hint::black_box(t), &std::hint::black_box(x1));
        }
        assert_eq!(
            bin2hex(&q),
            b"4ad936d23033f38118ee455fa5ca72e32e9aacd6217dd2549a23a359466b261c"
        );
    }

    #[test]
    #[ignore = "performance workload"]
    fn workload_x25519_base_2000() {
        let mut q = [b'k'; 32];
        for _ in 0..2000 {
            q = x25519_base(&q);
        }
        assert_eq!(
            bin2hex(&q),
            b"6a04a0ded5946c0903a265445a8c9bb9e84ae545027b10b16eceb4ad0da7103a"
        );
    }

    #[test]
    #[ignore = "performance workload"]
    fn workload_box_2000() {
        use crate::sodium::boxes::{box_easy, box_seed_keypair};
        let (_, sk) = box_seed_keypair(&[b'k'; 32]);
        let (pk, _) = box_seed_keypair(&[b'j'; 32]);
        let mut c = Vec::new();
        for i in 0..2000 {
            c = box_easy(format!("x{i}").as_bytes(), &[b'n'; 24], &pk, &sk).unwrap();
        }
        assert_eq!(bin2hex(&c), b"ebdc74dacf2101d921eb90068d6a99e2007e1758a0");
    }
}
