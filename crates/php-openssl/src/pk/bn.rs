// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Big integers for the key code, over `crypto-bigint`'s [`BoxedUint`]:
//! what `ext/openssl` and libcrypto's key code ask of `BIGNUM`
//! (`BN_bin2bn`, `BN_bn2bin`, `BN_num_bits`, `BN_mod_exp`, …).
//!
//! `BoxedUint` has a fixed precision per value; the helpers here bring the
//! operands of each operation to one precision first, so callers can treat
//! the values as plain non-negative integers. Exponentiation with a secret
//! exponent runs in Montgomery form, in constant time for a given
//! precision.

use std::cmp::Ordering;
use std::fmt::Write as _;

use crypto_bigint::modular::{BoxedMontyForm, BoxedMontyParams};
use crypto_bigint::{BoxedUint, NonZero, Odd, Resize};

/// A non-negative integer.
pub type Bn = BoxedUint;

/// The precision used for a value of `bits` significant bits: at least 64.
fn prec(bits: u32) -> u32 {
    bits.max(64).div_ceil(64) * 64
}

/// `BN_bin2bn`: big-endian bytes (leading zeros allowed).
pub fn from_be(bytes: &[u8]) -> Bn {
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
    let bytes = &bytes[start..];
    let bits = u32::try_from(bytes.len() * 8).unwrap_or(u32::MAX);
    BoxedUint::from_be_slice_vartime(bytes).resize_unchecked(prec(bits))
}

/// A small integer.
pub fn from_u64(v: u64) -> Bn {
    BoxedUint::from(v)
}

/// `BN_bn2bin`: big-endian bytes without leading zeros (empty for zero).
pub fn to_be(x: &Bn) -> Vec<u8> {
    let b = x.to_be_bytes();
    let start = b.iter().position(|&v| v != 0).unwrap_or(b.len());
    b[start..].to_vec()
}

/// `BN_bn2binpad`: big-endian bytes left-padded with zeros to `len`, or
/// `None` when the value does not fit.
pub fn to_be_padded(x: &Bn, len: usize) -> Option<Vec<u8>> {
    let v = to_be(x);
    if v.len() > len {
        return None;
    }
    let mut out = vec![0u8; len - v.len()];
    out.extend_from_slice(&v);
    Some(out)
}

/// `BN_num_bits`.
pub fn bits(x: &Bn) -> u32 {
    x.bit_width()
}

/// `BN_num_bytes`.
pub fn bytes(x: &Bn) -> usize {
    bits(x).div_ceil(8) as usize
}

/// `BN_is_zero`.
pub fn is_zero(x: &Bn) -> bool {
    bits(x) == 0
}

/// `BN_is_odd`.
pub fn is_odd(x: &Bn) -> bool {
    bit(x, 0)
}

/// `BN_is_one`.
pub fn is_one(x: &Bn) -> bool {
    cmp(x, &from_u64(1)) == Ordering::Equal
}

/// Both values at the precision of the wider one (and at least `min`).
fn same(a: &Bn, b: &Bn, min: u32) -> (Bn, Bn) {
    let p = prec(bits(a).max(bits(b)).max(min));
    (a.clone().resize_unchecked(p), b.clone().resize_unchecked(p))
}

/// `BN_cmp` (both non-negative).
pub fn cmp(a: &Bn, b: &Bn) -> Ordering {
    let (a, b) = same(a, b, 0);
    a.cmp_vartime(&b)
}

/// `a + b`.
pub fn add(a: &Bn, b: &Bn) -> Bn {
    let (a, b) = same(a, b, bits(a).max(bits(b)) + 1);
    a.wrapping_add(&b)
}

/// `a - b`, or `None` when `b > a`.
pub fn sub(a: &Bn, b: &Bn) -> Option<Bn> {
    if cmp(a, b) == Ordering::Less {
        return None;
    }
    let (a, b) = same(a, b, 0);
    Some(a.wrapping_sub(&b))
}

/// `a * b`.
pub fn mul(a: &Bn, b: &Bn) -> Bn {
    let p = prec(bits(a) + bits(b));
    let (a, b) = (a.clone().resize_unchecked(p), b.clone().resize_unchecked(p));
    a.wrapping_mul(&b)
}

/// `a mod m` (`m` non-zero).
pub fn rem(a: &Bn, m: &Bn) -> Option<Bn> {
    let (a, m) = same(a, m, 0);
    let m = NonZero::new(m).into_option()?;
    Some(a.rem(&m))
}

/// `(a / m, a mod m)`.
pub fn div_rem(a: &Bn, m: &Bn) -> Option<(Bn, Bn)> {
    let (a, m) = same(a, m, 0);
    let m = NonZero::new(m).into_option()?;
    Some(a.div_rem(&m))
}

/// `(a * b) mod m`.
pub fn mod_mul(a: &Bn, b: &Bn, m: &Bn) -> Option<Bn> {
    rem(&mul(a, b), m)
}

/// `(a + b) mod m`.
pub fn mod_add(a: &Bn, b: &Bn, m: &Bn) -> Option<Bn> {
    rem(&add(a, b), m)
}

/// `(a - b) mod m`, for any `a`, `b`.
pub fn mod_sub(a: &Bn, b: &Bn, m: &Bn) -> Option<Bn> {
    let a = rem(a, m)?;
    let b = rem(b, m)?;
    if cmp(&a, &b) == Ordering::Less {
        sub(&add(&a, m), &b)
    } else {
        sub(&a, &b)
    }
}

/// `a^-1 mod m`, or `None` when no inverse exists.
pub fn mod_inv(a: &Bn, m: &Bn) -> Option<Bn> {
    if is_zero(m) {
        return None;
    }
    let a = rem(a, m)?;
    let (a, m) = same(&a, m, 0);
    let m = NonZero::new(m).into_option()?;
    a.invert_mod(&m).into_option()
}

/// Montgomery parameters for an odd modulus above one.
pub fn monty(m: &Bn) -> Option<BoxedMontyParams> {
    if !is_odd(m) || is_one(m) {
        return None;
    }
    let m = m.clone().resize_unchecked(prec(bits(m)));
    let odd = Odd::new(m).into_option()?;
    Some(BoxedMontyParams::new(odd))
}

/// `BN_mod_exp_mont_consttime`: `base^exp mod m` for an odd `m > 1`.
pub fn mod_exp(base: &Bn, exp: &Bn, m: &Bn) -> Option<Bn> {
    let params = monty(m)?;
    Some(mod_exp_with(base, exp, &params))
}

/// [`mod_exp`] with precomputed parameters.
pub fn mod_exp_with(base: &Bn, exp: &Bn, params: &BoxedMontyParams) -> Bn {
    let m: &Bn = params.modulus().as_ref();
    let p = m.bits_precision();
    let b = rem(base, m)
        .unwrap_or_else(|| from_u64(0))
        .resize_unchecked(p);
    let exp = exp.clone().resize_unchecked(prec(bits(exp)));
    BoxedMontyForm::new(b, params).pow(&exp).retrieve()
}

/// `BN_gcd`.
pub fn gcd(a: &Bn, b: &Bn) -> Bn {
    let (mut a, mut b) = (a.clone(), b.clone());
    while !is_zero(&b) {
        let r = rem(&a, &b).unwrap_or_else(|| from_u64(0));
        a = b;
        b = r;
    }
    a
}

/// `a >> n`.
pub fn shr(a: &Bn, n: u32) -> Bn {
    a.shr(n)
}

/// `a << n`.
pub fn shl(a: &Bn, n: u32) -> Bn {
    let a = a.clone().resize_unchecked(prec(bits(a) + n));
    a.shl(n)
}

/// `BN_is_bit_set`.
pub fn bit(a: &Bn, n: u32) -> bool {
    n < a.bits_precision() && bool::from(a.bit(n))
}

/// `BN_bn2hex`: upper-case hex, `0` for zero.
pub fn to_hex(a: &Bn) -> String {
    let v = to_be(a);
    if v.is_empty() {
        return "0".into();
    }
    v.iter()
        .fold(String::with_capacity(v.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02X}");
            s
        })
}

/// `BN_bn2dec`.
pub fn to_dec(a: &Bn) -> String {
    if is_zero(a) {
        return "0".into();
    }
    let ten19 = from_u64(10_000_000_000_000_000_000);
    let mut parts = Vec::new();
    let mut x = a.clone();
    while !is_zero(&x) {
        let Some((q, r)) = div_rem(&x, &ten19) else {
            break;
        };
        let r = to_be(&r);
        let mut v = 0u64;
        for b in r {
            v = (v << 8) | u64::from(b);
        }
        parts.push(v);
        x = q;
    }
    let mut s = String::new();
    for (i, p) in parts.iter().rev().enumerate() {
        if i == 0 {
            s.push_str(&p.to_string());
        } else {
            let _ = write!(s, "{p:019}");
        }
    }
    s
}

/// Uniformly random integer in `[0, n)`, from the OS generator.
pub fn rand_range(n: &Bn) -> Option<Bn> {
    if is_zero(n) {
        return None;
    }
    let len = bytes(n) + 8;
    let mut buf = vec![0u8; len];
    getrandom::fill(&mut buf).ok()?;
    rem(&from_be(&buf), n)
}

/// Random integer in `[1, n)`.
pub fn rand_range_nonzero(n: &Bn) -> Option<Bn> {
    if bits(n) < 2 {
        return None;
    }
    loop {
        let r = rand_range(n)?;
        if !is_zero(&r) {
            return Some(r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_arith() {
        let a = from_be(&[0, 0, 1, 2, 3]);
        assert_eq!(to_be(&a), vec![1, 2, 3]);
        assert_eq!(bits(&a), 17);
        let b = from_u64(1000);
        assert_eq!(to_dec(&mul(&a, &b)), (0x01_0203_u64 * 1000).to_string());
        assert_eq!(
            to_dec(&sub(&a, &b).unwrap()),
            (0x01_0203_u64 - 1000).to_string()
        );
        assert!(sub(&b, &a).is_none());
        assert_eq!(
            to_dec(&mod_exp(&from_u64(4), &from_u64(13), &from_u64(497)).unwrap()),
            "445"
        );
        assert_eq!(to_dec(&mod_inv(&from_u64(3), &from_u64(11)).unwrap()), "4");
        assert_eq!(to_dec(&mod_inv(&from_u64(3), &from_u64(10)).unwrap()), "7");
        assert_eq!(to_hex(&from_be(&[0xab, 0x01])), "AB01");
        assert_eq!(
            to_dec(&from_be(&[0xff; 20])),
            "1461501637330902918203684832716283019655932542975"
        );
        assert_eq!(
            to_dec(&mod_sub(&from_u64(3), &from_u64(5), &from_u64(7)).unwrap()),
            "5"
        );
        assert_eq!(to_dec(&gcd(&from_u64(12), &from_u64(18))), "6");
        assert_eq!(to_dec(&shl(&from_u64(1), 70)), "1180591620717411303424");
    }
}
