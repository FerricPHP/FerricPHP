// Derived from libsodium 1.0.18 src/libsodium/crypto_scalarmult/curve25519/ref10/x25519_ref10.c
//   and crypto_core/ed25519/ref10/fe_25_5/fe.h (fe25519_mul()'s limbs and carry order)
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
//   (after the public-domain ref10 code of D. J. Bernstein, Niels Duif, Tanja Lange,
//   Peter Schwabe and Bo-Yin Yang)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! The X25519 Montgomery ladder of `x25519_ref10.c` with AVX2, four field
//! multiplications to an instruction, chosen at run time as libsodium
//! picks its sandy2x code on CPUs with AVX.
//!
//! A field element is ten limbs in radix 2^25.5, as in ref10's
//! `fe_25_5` code: limb i holds the bits from ⌈25.5·i⌉, 26 bits wide for
//! even i and 25 for odd.  A [`Fe4`] holds four elements, limb i of all
//! four in register i, one element to each 64-bit lane, the limb in its
//! low 32 bits for `vpmuludq`.
//!
//! The ladder keeps its two points in one [`Fe4`], `[x3, z3, x2, z2]`,
//! and runs each step in three four-way multiplications:
//!
//! 1. `[D·A, C·B, A², B²]`, from `[D, C, A, B]` and `[A, B, A, B]`, with
//!    `A = x2 + z2`, `B = x2 - z2`, `C = x3 + z3` and `D = x3 - z3`;
//! 2. `[(DA + CB)², (DA - CB)², AA·BB, E·(BB + 121666·E)]` with
//!    `E = AA - BB`: the new x3, a square on its way to z3, and the new
//!    x2 and z2;
//! 3. that times `[1, x1, 1, 1]`: the new `[x3, z3, x2, z2]`, carried.
//!
//! These are the products of ref10's ladder step, each computed as it is
//! there.  The conditional swap is folded into the permutation that
//! builds step 1's operands from the state, by an index the swap bit
//! flips, so no register depends on the scalar except through
//! `vpermd`'s index.
//!
//! Subtraction adds 2p first, so that limbs stay unsigned.  Carried limbs
//! are below 2^26, odd ones below 2^25 (plus at most 2^16 on limb 1 and
//! 2^12 on limb 5), so a sum or difference of two stays below 3·2^26
//! (3·2^25 + 2^16 for odd limbs): 19 times it is below 2^32, and each
//! 64-bit column sum of a product below 2^63.

#![allow(clippy::similar_names, clippy::many_single_char_names)]

use core::arch::x86_64::{
    __m256i, _mm256_add_epi32, _mm256_add_epi64, _mm256_and_si256, _mm256_blend_epi32,
    _mm256_extract_epi64, _mm256_mul_epu32, _mm256_permute4x64_epi64, _mm256_permutevar8x32_epi32,
    _mm256_set1_epi32, _mm256_set1_epi64x, _mm256_setr_epi32, _mm256_setr_epi64x,
    _mm256_setzero_si256, _mm256_shuffle_epi32, _mm256_sign_epi32, _mm256_slli_epi64,
    _mm256_srli_epi64, _mm256_xor_si256,
};
use core::hint::black_box;

use super::{fe_invert_chain, fe_mul, fe_sq, fe_tobytes, Fe};

/// Four field elements, limb by limb.
type Fe4 = [__m256i; 10];

/// The second operand of [`mul`], `[19·g, g]`: row i of the product
/// reads column k's operand at `10 - i + k`, `g` or, past the top limb,
/// `19·g` wrapped round to the bottom.
type Operand = [__m256i; 20];

/// 2p in radix 2^25.5.
const P2: [i64; 10] = [
    0x7ff_ffda, 0x3ff_fffe, 0x7ff_fffe, 0x3ff_fffe, 0x7ff_fffe, 0x3ff_fffe, 0x7ff_fffe, 0x3ff_fffe,
    0x7ff_fffe, 0x3ff_fffe,
];

/// Whether this CPU runs [`x25519_avx2`].
pub(super) fn available() -> bool {
    std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("bmi2")
}

/// `crypto_scalarmult_curve25519_ref10()` on the clamped scalar `t` and
/// the u-coordinate `x1`, from the ladder to the encoded result, or
/// `None` when the CPU has no AVX2 or no BMI2.
pub(super) fn x25519(t: &[u8; 32], x1: &Fe) -> Option<[u8; 32]> {
    if !available() {
        return None;
    }
    let mut u = [0i64; 10];
    for (k, &v) in x1.iter().enumerate() {
        // fe25519_frombytes() leaves 51-bit limbs.
        u[2 * k] = i64::try_from(v & 0x3ff_ffff).ok()?;
        u[2 * k + 1] = i64::try_from(v >> 26).ok()?;
    }
    // SAFETY: the CPU has AVX2 and BMI2, detected at run time just above.
    Some(unsafe { x25519_avx2(t, &u) })
}

/// The ladder, then x2/z2 with the inversion's squarings compiled for
/// BMI2, whose `mulx` saves the moves around each 64-bit product.
#[target_feature(enable = "avx2,bmi2")]
fn x25519_avx2(t: &[u8; 32], x1: &[i64; 10]) -> [u8; 32] {
    let (x2, z2) = ladder_avx2(t, x1);
    let z2 = fe_invert_chain(&to_fe(&z2), |f, n| {
        let mut s = *f;
        for _ in 0..n {
            s = fe_sq(&s);
        }
        s
    });
    fe_tobytes(&fe_mul(&to_fe(&x2), &z2))
}

/// Ten carried limbs as five of 51 bits (a limb pair can exceed 2^51 by
/// the carry left on its odd limb, which `fe25519_mul()` takes).
fn to_fe(a: &[u64; 10]) -> Fe {
    [
        a[0] + (a[1] << 26),
        a[2] + (a[3] << 26),
        a[4] + (a[5] << 26),
        a[6] + (a[7] << 26),
        a[8] + (a[9] << 26),
    ]
}

/// One operand of [`mul`], read with a volatile load.  As plain loads,
/// the ten rows' reads of one operand would merge into one value, which
/// LLVM keeps in a register across the product and spills; volatile ones
/// stay where they are, each folded into its `vpmuludq`.
#[inline]
#[target_feature(enable = "avx2")]
fn ld(x: &__m256i) -> __m256i {
    // SAFETY: `x` is a reference to an initialised `__m256i`, aligned
    // as its type requires.
    unsafe { core::ptr::read_volatile(x) }
}

/// Carries limb `i` into limb `j`, keeping `B` bits in limb `i`.
#[inline]
#[target_feature(enable = "avx2")]
fn carry_one<const B: i32>(h: &mut Fe4, i: usize, j: usize) {
    let c = _mm256_srli_epi64::<B>(h[i]);
    h[i] = _mm256_and_si256(h[i], _mm256_set1_epi64x((1 << B) - 1));
    h[j] = _mm256_add_epi64(h[j], c);
}

/// Carries limb 9 into limb 0, times 19 (as 16c + 2c + c: the carry can
/// exceed 32 bits).
#[inline]
#[target_feature(enable = "avx2")]
fn carry_top(h: &mut Fe4) {
    let c = _mm256_srli_epi64::<25>(h[9]);
    h[9] = _mm256_and_si256(h[9], _mm256_set1_epi64x((1 << 25) - 1));
    let c19 = _mm256_add_epi64(
        _mm256_add_epi64(c, _mm256_slli_epi64::<1>(c)),
        _mm256_slli_epi64::<4>(c),
    );
    h[0] = _mm256_add_epi64(h[0], c19);
}

/// The carry chain of `fe25519_mul()`.
#[inline]
#[target_feature(enable = "avx2")]
fn carry(mut h: Fe4) -> Fe4 {
    carry_one::<26>(&mut h, 0, 1);
    carry_one::<26>(&mut h, 4, 5);
    carry_one::<25>(&mut h, 1, 2);
    carry_one::<25>(&mut h, 5, 6);
    carry_one::<26>(&mut h, 2, 3);
    carry_one::<26>(&mut h, 6, 7);
    carry_one::<25>(&mut h, 3, 4);
    carry_one::<25>(&mut h, 7, 8);
    carry_one::<26>(&mut h, 4, 5);
    carry_one::<26>(&mut h, 8, 9);
    carry_top(&mut h);
    carry_one::<26>(&mut h, 0, 1);
    h
}

/// `fe25519_mul()` four times: `f·g`, with `x` holding `[19·g, g]`.
///
/// The product goes row by row, `f[i]` times every limb of g, each row
/// into all ten column sums, so that the sums stay in registers while
/// `f[i]`, `2·f[i]` and the operands stream past.  Odd limbs times odd
/// limbs count twice, as in ref10.
#[allow(clippy::too_many_lines)]
#[inline]
#[target_feature(enable = "avx2")]
fn mul(f: &Fe4, x: &Operand) -> Fe4 {
    // Row 0: f0·g, the columns below 0 wrapped round with 19·g.
    let fi = f[0];
    let mut h0 = _mm256_mul_epu32(fi, ld(&x[10]));
    let mut h1 = _mm256_mul_epu32(fi, ld(&x[11]));
    let mut h2 = _mm256_mul_epu32(fi, ld(&x[12]));
    let mut h3 = _mm256_mul_epu32(fi, ld(&x[13]));
    let mut h4 = _mm256_mul_epu32(fi, ld(&x[14]));
    let mut h5 = _mm256_mul_epu32(fi, ld(&x[15]));
    let mut h6 = _mm256_mul_epu32(fi, ld(&x[16]));
    let mut h7 = _mm256_mul_epu32(fi, ld(&x[17]));
    let mut h8 = _mm256_mul_epu32(fi, ld(&x[18]));
    let mut h9 = _mm256_mul_epu32(fi, ld(&x[19]));
    // Row 1: f1·g, the columns below 1 wrapped round with 19·g.
    let fi = f[1];
    let fi2 = _mm256_add_epi64(fi, fi);
    h0 = _mm256_add_epi64(h0, _mm256_mul_epu32(fi2, ld(&x[9])));
    h1 = _mm256_add_epi64(h1, _mm256_mul_epu32(fi, ld(&x[10])));
    h2 = _mm256_add_epi64(h2, _mm256_mul_epu32(fi2, ld(&x[11])));
    h3 = _mm256_add_epi64(h3, _mm256_mul_epu32(fi, ld(&x[12])));
    h4 = _mm256_add_epi64(h4, _mm256_mul_epu32(fi2, ld(&x[13])));
    h5 = _mm256_add_epi64(h5, _mm256_mul_epu32(fi, ld(&x[14])));
    h6 = _mm256_add_epi64(h6, _mm256_mul_epu32(fi2, ld(&x[15])));
    h7 = _mm256_add_epi64(h7, _mm256_mul_epu32(fi, ld(&x[16])));
    h8 = _mm256_add_epi64(h8, _mm256_mul_epu32(fi2, ld(&x[17])));
    h9 = _mm256_add_epi64(h9, _mm256_mul_epu32(fi, ld(&x[18])));
    // Row 2: f2·g, the columns below 2 wrapped round with 19·g.
    let fi = f[2];
    h0 = _mm256_add_epi64(h0, _mm256_mul_epu32(fi, ld(&x[8])));
    h1 = _mm256_add_epi64(h1, _mm256_mul_epu32(fi, ld(&x[9])));
    h2 = _mm256_add_epi64(h2, _mm256_mul_epu32(fi, ld(&x[10])));
    h3 = _mm256_add_epi64(h3, _mm256_mul_epu32(fi, ld(&x[11])));
    h4 = _mm256_add_epi64(h4, _mm256_mul_epu32(fi, ld(&x[12])));
    h5 = _mm256_add_epi64(h5, _mm256_mul_epu32(fi, ld(&x[13])));
    h6 = _mm256_add_epi64(h6, _mm256_mul_epu32(fi, ld(&x[14])));
    h7 = _mm256_add_epi64(h7, _mm256_mul_epu32(fi, ld(&x[15])));
    h8 = _mm256_add_epi64(h8, _mm256_mul_epu32(fi, ld(&x[16])));
    h9 = _mm256_add_epi64(h9, _mm256_mul_epu32(fi, ld(&x[17])));
    // Row 3: f3·g, the columns below 3 wrapped round with 19·g.
    let fi = f[3];
    let fi2 = _mm256_add_epi64(fi, fi);
    h0 = _mm256_add_epi64(h0, _mm256_mul_epu32(fi2, ld(&x[7])));
    h1 = _mm256_add_epi64(h1, _mm256_mul_epu32(fi, ld(&x[8])));
    h2 = _mm256_add_epi64(h2, _mm256_mul_epu32(fi2, ld(&x[9])));
    h3 = _mm256_add_epi64(h3, _mm256_mul_epu32(fi, ld(&x[10])));
    h4 = _mm256_add_epi64(h4, _mm256_mul_epu32(fi2, ld(&x[11])));
    h5 = _mm256_add_epi64(h5, _mm256_mul_epu32(fi, ld(&x[12])));
    h6 = _mm256_add_epi64(h6, _mm256_mul_epu32(fi2, ld(&x[13])));
    h7 = _mm256_add_epi64(h7, _mm256_mul_epu32(fi, ld(&x[14])));
    h8 = _mm256_add_epi64(h8, _mm256_mul_epu32(fi2, ld(&x[15])));
    h9 = _mm256_add_epi64(h9, _mm256_mul_epu32(fi, ld(&x[16])));
    // Row 4: f4·g, the columns below 4 wrapped round with 19·g.
    let fi = f[4];
    h0 = _mm256_add_epi64(h0, _mm256_mul_epu32(fi, ld(&x[6])));
    h1 = _mm256_add_epi64(h1, _mm256_mul_epu32(fi, ld(&x[7])));
    h2 = _mm256_add_epi64(h2, _mm256_mul_epu32(fi, ld(&x[8])));
    h3 = _mm256_add_epi64(h3, _mm256_mul_epu32(fi, ld(&x[9])));
    h4 = _mm256_add_epi64(h4, _mm256_mul_epu32(fi, ld(&x[10])));
    h5 = _mm256_add_epi64(h5, _mm256_mul_epu32(fi, ld(&x[11])));
    h6 = _mm256_add_epi64(h6, _mm256_mul_epu32(fi, ld(&x[12])));
    h7 = _mm256_add_epi64(h7, _mm256_mul_epu32(fi, ld(&x[13])));
    h8 = _mm256_add_epi64(h8, _mm256_mul_epu32(fi, ld(&x[14])));
    h9 = _mm256_add_epi64(h9, _mm256_mul_epu32(fi, ld(&x[15])));
    // Row 5: f5·g, the columns below 5 wrapped round with 19·g.
    let fi = f[5];
    let fi2 = _mm256_add_epi64(fi, fi);
    h0 = _mm256_add_epi64(h0, _mm256_mul_epu32(fi2, ld(&x[5])));
    h1 = _mm256_add_epi64(h1, _mm256_mul_epu32(fi, ld(&x[6])));
    h2 = _mm256_add_epi64(h2, _mm256_mul_epu32(fi2, ld(&x[7])));
    h3 = _mm256_add_epi64(h3, _mm256_mul_epu32(fi, ld(&x[8])));
    h4 = _mm256_add_epi64(h4, _mm256_mul_epu32(fi2, ld(&x[9])));
    h5 = _mm256_add_epi64(h5, _mm256_mul_epu32(fi, ld(&x[10])));
    h6 = _mm256_add_epi64(h6, _mm256_mul_epu32(fi2, ld(&x[11])));
    h7 = _mm256_add_epi64(h7, _mm256_mul_epu32(fi, ld(&x[12])));
    h8 = _mm256_add_epi64(h8, _mm256_mul_epu32(fi2, ld(&x[13])));
    h9 = _mm256_add_epi64(h9, _mm256_mul_epu32(fi, ld(&x[14])));
    // Row 6: f6·g, the columns below 6 wrapped round with 19·g.
    let fi = f[6];
    h0 = _mm256_add_epi64(h0, _mm256_mul_epu32(fi, ld(&x[4])));
    h1 = _mm256_add_epi64(h1, _mm256_mul_epu32(fi, ld(&x[5])));
    h2 = _mm256_add_epi64(h2, _mm256_mul_epu32(fi, ld(&x[6])));
    h3 = _mm256_add_epi64(h3, _mm256_mul_epu32(fi, ld(&x[7])));
    h4 = _mm256_add_epi64(h4, _mm256_mul_epu32(fi, ld(&x[8])));
    h5 = _mm256_add_epi64(h5, _mm256_mul_epu32(fi, ld(&x[9])));
    h6 = _mm256_add_epi64(h6, _mm256_mul_epu32(fi, ld(&x[10])));
    h7 = _mm256_add_epi64(h7, _mm256_mul_epu32(fi, ld(&x[11])));
    h8 = _mm256_add_epi64(h8, _mm256_mul_epu32(fi, ld(&x[12])));
    h9 = _mm256_add_epi64(h9, _mm256_mul_epu32(fi, ld(&x[13])));
    // Row 7: f7·g, the columns below 7 wrapped round with 19·g.
    let fi = f[7];
    let fi2 = _mm256_add_epi64(fi, fi);
    h0 = _mm256_add_epi64(h0, _mm256_mul_epu32(fi2, ld(&x[3])));
    h1 = _mm256_add_epi64(h1, _mm256_mul_epu32(fi, ld(&x[4])));
    h2 = _mm256_add_epi64(h2, _mm256_mul_epu32(fi2, ld(&x[5])));
    h3 = _mm256_add_epi64(h3, _mm256_mul_epu32(fi, ld(&x[6])));
    h4 = _mm256_add_epi64(h4, _mm256_mul_epu32(fi2, ld(&x[7])));
    h5 = _mm256_add_epi64(h5, _mm256_mul_epu32(fi, ld(&x[8])));
    h6 = _mm256_add_epi64(h6, _mm256_mul_epu32(fi2, ld(&x[9])));
    h7 = _mm256_add_epi64(h7, _mm256_mul_epu32(fi, ld(&x[10])));
    h8 = _mm256_add_epi64(h8, _mm256_mul_epu32(fi2, ld(&x[11])));
    h9 = _mm256_add_epi64(h9, _mm256_mul_epu32(fi, ld(&x[12])));
    // Row 8: f8·g, the columns below 8 wrapped round with 19·g.
    let fi = f[8];
    h0 = _mm256_add_epi64(h0, _mm256_mul_epu32(fi, ld(&x[2])));
    h1 = _mm256_add_epi64(h1, _mm256_mul_epu32(fi, ld(&x[3])));
    h2 = _mm256_add_epi64(h2, _mm256_mul_epu32(fi, ld(&x[4])));
    h3 = _mm256_add_epi64(h3, _mm256_mul_epu32(fi, ld(&x[5])));
    h4 = _mm256_add_epi64(h4, _mm256_mul_epu32(fi, ld(&x[6])));
    h5 = _mm256_add_epi64(h5, _mm256_mul_epu32(fi, ld(&x[7])));
    h6 = _mm256_add_epi64(h6, _mm256_mul_epu32(fi, ld(&x[8])));
    h7 = _mm256_add_epi64(h7, _mm256_mul_epu32(fi, ld(&x[9])));
    h8 = _mm256_add_epi64(h8, _mm256_mul_epu32(fi, ld(&x[10])));
    h9 = _mm256_add_epi64(h9, _mm256_mul_epu32(fi, ld(&x[11])));
    // Row 9: f9·g, the columns below 9 wrapped round with 19·g.
    let fi = f[9];
    let fi2 = _mm256_add_epi64(fi, fi);
    h0 = _mm256_add_epi64(h0, _mm256_mul_epu32(fi2, ld(&x[1])));
    h1 = _mm256_add_epi64(h1, _mm256_mul_epu32(fi, ld(&x[2])));
    h2 = _mm256_add_epi64(h2, _mm256_mul_epu32(fi2, ld(&x[3])));
    h3 = _mm256_add_epi64(h3, _mm256_mul_epu32(fi, ld(&x[4])));
    h4 = _mm256_add_epi64(h4, _mm256_mul_epu32(fi2, ld(&x[5])));
    h5 = _mm256_add_epi64(h5, _mm256_mul_epu32(fi, ld(&x[6])));
    h6 = _mm256_add_epi64(h6, _mm256_mul_epu32(fi2, ld(&x[7])));
    h7 = _mm256_add_epi64(h7, _mm256_mul_epu32(fi, ld(&x[8])));
    h8 = _mm256_add_epi64(h8, _mm256_mul_epu32(fi2, ld(&x[9])));
    h9 = _mm256_add_epi64(h9, _mm256_mul_epu32(fi, ld(&x[10])));
    carry([h0, h1, h2, h3, h4, h5, h6, h7, h8, h9])
}

/// `[19·g, g]` for [`mul`].
#[inline]
#[target_feature(enable = "avx2")]
fn operand(g: &Fe4) -> Operand {
    let c = _mm256_set1_epi64x(19);
    let mut x = [_mm256_setzero_si256(); 20];
    let (lo, hi) = x.split_at_mut(10);
    for ((l, h), &v) in lo.iter_mut().zip(hi.iter_mut()).zip(g) {
        *l = _mm256_mul_epu32(v, c);
        *h = v;
    }
    x
}

/// `fe25519_scalar_product(f, 121666)` four times.
#[inline]
#[target_feature(enable = "avx2")]
fn times_121666(f: &Fe4) -> Fe4 {
    let c = _mm256_set1_epi64x(121_666);
    let mut h = *f;
    for v in &mut h {
        *v = _mm256_mul_epu32(*v, c);
    }
    carry_one::<26>(&mut h, 0, 1);
    carry_one::<25>(&mut h, 1, 2);
    carry_one::<26>(&mut h, 2, 3);
    carry_one::<25>(&mut h, 3, 4);
    carry_one::<26>(&mut h, 4, 5);
    carry_one::<25>(&mut h, 5, 6);
    carry_one::<26>(&mut h, 6, 7);
    carry_one::<25>(&mut h, 7, 8);
    carry_one::<26>(&mut h, 8, 9);
    carry_top(&mut h);
    h
}

/// The ladder's constants.  They pass through [`black_box`], so that
/// LLVM reads them from memory as operands where they are needed instead
/// of building them anew in every step.
struct Consts {
    /// `[2p, 0, 0, 2p]` limb by limb: D and B subtract.
    off1: Fe4,
    /// `[0, 2p, 0, 2p]`: DA - CB and E subtract.
    off2: Fe4,
    /// `vpsignd` multipliers `[-1, +1, +1, -1]` for z3, z3, z2, z2.
    sign1: __m256i,
    /// `[+1, -1, +1, -1]` for DA, CB, AA, BB.
    sign2: __m256i,
    /// `[1, 1, 0, 1]` lanes of `[CB, DA, BB, AA]`.
    mask2: __m256i,
    /// Lane 3 alone.
    mask3: __m256i,
    /// `[x3, x3, x2, x2]` out of the state, unswapped.
    idx_x: __m256i,
    /// `[z3, z3, z2, z2]` out of the state, unswapped.
    idx_z: __m256i,
}

/// The ladder on 10-limb `x1`; returns (x2, z2) in 10 limbs.
#[target_feature(enable = "avx2")]
fn ladder_avx2(t: &[u8; 32], x1: &[i64; 10]) -> ([u64; 10], [u64; 10]) {
    let zero = _mm256_setzero_si256();
    let mut k = Consts {
        off1: [zero; 10],
        off2: [zero; 10],
        sign1: _mm256_setr_epi32(-1, 0, 1, 0, 1, 0, -1, 0),
        sign2: _mm256_setr_epi32(1, 0, -1, 0, 1, 0, -1, 0),
        mask2: _mm256_setr_epi64x(-1, -1, 0, -1),
        mask3: _mm256_setr_epi64x(0, 0, 0, -1),
        idx_x: _mm256_setr_epi32(0, 1, 0, 1, 4, 5, 4, 5),
        idx_z: _mm256_setr_epi32(2, 3, 2, 3, 6, 7, 6, 7),
    };
    // [1, x1, 1, 1], and the state [x3, z3, x2, z2] = [x1, 1, 1, 0].
    let mut by_x1 = [zero; 10];
    let mut m = [zero; 10];
    for i in 0..10 {
        let one = i64::from(i == 0);
        by_x1[i] = _mm256_setr_epi64x(one, x1[i], one, one);
        m[i] = _mm256_setr_epi64x(x1[i], one, one, 0);
        k.off1[i] = _mm256_setr_epi64x(P2[i], 0, 0, P2[i]);
        k.off2[i] = _mm256_setr_epi64x(0, P2[i], 0, P2[i]);
    }
    let by_x1 = operand(&by_x1);
    let k = black_box(&k);
    let mut swap = 0u32;
    for pos in (0..=254usize).rev() {
        let b = u32::from((t[pos / 8] >> (pos & 7)) & 1);
        swap ^= b;
        // Index 4 apart swaps the 128-bit halves: (x3, z3) for (x2, z2).
        let s = _mm256_set1_epi32(i32::from(swap == 1) << 2);
        let ix = _mm256_xor_si256(k.idx_x, s);
        let iz = _mm256_xor_si256(k.idx_z, s);
        swap = b;
        // [D, C, A, B] and [A, B, A, B].
        let mut f1 = [zero; 10];
        let mut g1 = [zero; 10];
        for i in 0..10 {
            let x = _mm256_permutevar8x32_epi32(m[i], ix);
            let z = _mm256_permutevar8x32_epi32(m[i], iz);
            f1[i] = _mm256_add_epi32(
                _mm256_add_epi32(x, k.off1[i]),
                _mm256_sign_epi32(z, k.sign1),
            );
            g1[i] = _mm256_permute4x64_epi64::<0xEE>(f1[i]);
        }
        // [DA, CB, AA, BB].
        let r = mul(&f1, &operand(&g1));
        // [DA + CB, DA - CB, AA, E] and [DA + CB, DA - CB, BB, BB + 121666·E].
        let mut f2 = [zero; 10];
        for i in 0..10 {
            let swapped = _mm256_shuffle_epi32::<0x4E>(r[i]);
            f2[i] = _mm256_add_epi32(
                _mm256_add_epi32(
                    _mm256_sign_epi32(r[i], k.sign2),
                    _mm256_and_si256(swapped, k.mask2),
                ),
                k.off2[i],
            );
        }
        let e121666 = times_121666(&f2);
        let mut g2 = [zero; 10];
        for i in 0..10 {
            let bb = _mm256_permute4x64_epi64::<0xF0>(r[i]);
            let bb_e = _mm256_add_epi64(bb, _mm256_and_si256(e121666[i], k.mask3));
            g2[i] = _mm256_blend_epi32::<0xF0>(f2[i], bb_e);
        }
        // [x3, (DA - CB)², x2, z2], then [x3, z3, x2, z2].
        let u = mul(&f2, &operand(&g2));
        m = mul(&u, &by_x1);
    }
    // The last conditional swap: (x2, z2) into lanes 0 and 1.
    let s = _mm256_set1_epi32(i32::from(swap == 0) << 2);
    let idx = _mm256_xor_si256(_mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7), s);
    let mut x2 = [0u64; 10];
    let mut z2 = [0u64; 10];
    for i in 0..10 {
        let v = _mm256_permutevar8x32_epi32(m[i], idx);
        x2[i] = _mm256_extract_epi64::<0>(v).cast_unsigned();
        z2[i] = _mm256_extract_epi64::<1>(v).cast_unsigned();
    }
    (x2, z2)
}

#[cfg(test)]
mod tests {
    use super::super::{fe_frombytes, x25519_clamp, x25519_ladder_ref10};
    use super::*;

    fn xorshift(seed: &mut u64) -> u8 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 32) as u8
    }

    fn with_kernel(n: &[u8; 32], p: &[u8; 32]) -> Option<[u8; 32]> {
        x25519(&x25519_clamp(n), &fe_frombytes(p))
    }

    fn with_ref10(n: &[u8; 32], p: &[u8; 32]) -> [u8; 32] {
        x25519_ladder_ref10(&x25519_clamp(n), &fe_frombytes(p))
    }

    /// The kernel against ref10's ladder on random scalars and points,
    /// and on points with every limb at or near its top.
    #[test]
    fn matches_ref10_ladder() {
        if !available() {
            return;
        }
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for _ in 0..300 {
            let mut n = [0u8; 32];
            let mut p = [0u8; 32];
            for b in n.iter_mut().chain(p.iter_mut()) {
                *b = xorshift(&mut seed);
            }
            assert_eq!(with_kernel(&n, &p), Some(with_ref10(&n, &p)), "{n:?} {p:?}");
        }
        for p in [[0xffu8; 32], [0xec; 32], [0x7f; 32], [0xed; 32]] {
            for n in [[0xffu8; 32], [0u8; 32], [0x55; 32]] {
                assert_eq!(with_kernel(&n, &p), Some(with_ref10(&n, &p)));
            }
        }
    }

    /// RFC 7748 section 5.2's iterated test, through `x25519()`: k = u = 9,
    /// then k, u = X25519(k, u), k.
    #[test]
    fn rfc7748_iterated() {
        let mut k = [0u8; 32];
        k[0] = 9;
        let mut u = k;
        for i in 1..=1000 {
            let r = super::super::x25519(&k, &u).unwrap_or([0; 32]);
            u = k;
            k = r;
            if i == 1 {
                assert_eq!(
                    crate::sodium::utils::bin2hex(&k),
                    b"422c8e7a6227d7bca1350b3e2bb7279f7897b87bb6854b783c60e80311ae3079"
                );
            }
        }
        assert_eq!(
            crate::sodium::utils::bin2hex(&k),
            b"684cf59ba83309552800ef566f2f4d3c1c3887c49360e3875f2eb94d99532c51"
        );
    }
}
