// Derived from OpenSSL 3.0.13 crypto/ec/curve448/curve448.c and eddsa.c.
//   Copyright 2017-2022 The OpenSSL Project Authors. All Rights Reserved.
//   Copyright 2015-2016 Cryptography Research, Inc. Originally written by Mike Hamburg.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! X448 (RFC 7748) and pure Ed448 (RFC 8032) over `crypto-bigint`, with
//! the results libcrypto's `ossl_x448`, `ossl_x448_public_from_private`,
//! `ossl_ed448_public_from_private`, `ossl_ed448_sign` and
//! `ossl_ed448_verify` give: the scalar clamping, the `SigEd448` domain
//! prefix with an empty context, the all-zero X448 output refused, and
//! signatures whose S is not below the group order rejected. The
//! arithmetic is not constant time.

use std::cmp::Ordering;

use crypto_bigint::modular::{BoxedMontyForm, BoxedMontyParams};
use crypto_bigint::Resize;

use super::bn::{self, Bn};
use crate::evp::digest::shake256;

/// The order of the prime subgroup, `2^446 - 13818066809895115352007386748515426880336692474882178609894547503885`.
const ORDER_HEX: &str = "3fffffffffffffffffffffffffffffffffffffffffffffffffffffff7cca23e9c44edb49aed63690216cc2728dc58f552378c292ab5844f3";
/// The Ed448 base point (RFC 8032 section 5.2).
const BASE_X_HEX: &str = "4f1970c66bed0ded221d15a622bf36da9e146570470f1767ea6de324a3d3a46412ae1af72ab66511433b80e18b00938e2626a82bc70cc05e";
const BASE_Y_HEX: &str = "693f46716eb6bc248876203756c9c7624bea73736ca3984087789c1e05a0c2d73ad3ff1ce67c39c4fdbd132c4ed7c8ad9808795bf230fa14";

/// `(A - 2) / 4` of the Montgomery curve.
const A24: u64 = 39_081;
/// `-d` of the Edwards curve `x^2 + y^2 = 1 + d x^2 y^2`.
const MINUS_D: u64 = 39_081;

fn from_hex(h: &str) -> Bn {
    let bytes: Vec<u8> = h
        .as_bytes()
        .chunks(2)
        .map(|c| {
            let s = std::str::from_utf8(c).unwrap_or("00");
            u8::from_str_radix(s, 16).unwrap_or(0)
        })
        .collect();
    bn::from_be(&bytes)
}

fn from_le(b: &[u8]) -> Bn {
    let mut v = b.to_vec();
    v.reverse();
    bn::from_be(&v)
}

fn to_le(x: &Bn, len: usize) -> Option<Vec<u8>> {
    let mut v = bn::to_be_padded(x, len)?;
    v.reverse();
    Some(v)
}

/// GF(2^448 - 2^224 - 1).
struct Field {
    p: Bn,
    params: BoxedMontyParams,
    prec: u32,
}

impl Field {
    fn new() -> Option<Field> {
        let one = bn::from_u64(1);
        let p = bn::sub(&bn::shl(&one, 448), &bn::add(&bn::shl(&one, 224), &one))?;
        let params = bn::monty(&p)?;
        let prec = params.modulus().as_ref().bits_precision();
        Some(Field { p, params, prec })
    }

    fn fe(&self, v: &Bn) -> BoxedMontyForm {
        let r = bn::rem(v, &self.p).unwrap_or_else(|| bn::from_u64(0));
        BoxedMontyForm::new(r.resize_unchecked(self.prec), &self.params)
    }

    fn small(&self, v: u64) -> BoxedMontyForm {
        self.fe(&bn::from_u64(v))
    }

    /// `x^e` for an exponent given as a big integer.
    fn pow(x: &BoxedMontyForm, e: &Bn) -> BoxedMontyForm {
        let bits = bn::bits(e).max(64).div_ceil(64) * 64;
        x.pow(&e.clone().resize_unchecked(bits))
    }

    fn invert(&self, x: &BoxedMontyForm) -> BoxedMontyForm {
        // Fermat: x^(p-2), zero for zero.
        let e = bn::sub(&self.p, &bn::from_u64(2)).unwrap_or_else(|| bn::from_u64(0));
        Self::pow(x, &e)
    }

    fn eq(a: &BoxedMontyForm, b: &BoxedMontyForm) -> bool {
        a.retrieve() == b.retrieve()
    }
}

/// `ossl_x448`: the u-coordinate of `[k]u`, or `None` when it is zero
/// (a small-order input).
pub fn x448(k: &[u8], u: &[u8]) -> Option<Vec<u8>> {
    let f = Field::new()?;
    let mut k: [u8; 56] = k.try_into().ok()?;
    k[0] &= 0xFC;
    k[55] |= 0x80;
    let k = from_le(&k);
    let x1 = f.fe(&from_le(u));
    let (mut x2, mut z2) = (f.small(1), f.small(0));
    let (mut x3, mut z3) = (x1.clone(), f.small(1));
    let a24 = f.small(A24);
    let mut swap = false;
    for t in (0..448).rev() {
        let bit = bn::bit(&k, t);
        if swap != bit {
            std::mem::swap(&mut x2, &mut x3);
            std::mem::swap(&mut z2, &mut z3);
        }
        swap = bit;
        let a = x2.add(&z2);
        let aa = a.square();
        let b = x2.sub(&z2);
        let bb = b.square();
        let e = aa.sub(&bb);
        let c = x3.add(&z3);
        let d = x3.sub(&z3);
        let da = d.mul(&a);
        let cb = c.mul(&b);
        x3 = da.add(&cb).square();
        z3 = x1.mul(&da.sub(&cb).square());
        x2 = aa.mul(&bb);
        z2 = e.mul(&aa.add(&a24.mul(&e)));
    }
    if swap {
        std::mem::swap(&mut x2, &mut x3);
        std::mem::swap(&mut z2, &mut z3);
    }
    let r = x2.mul(&f.invert(&z2)).retrieve();
    if bn::is_zero(&r) {
        return None;
    }
    to_le(&r, 56)
}

/// `ossl_x448_public_from_private`: `X448(k, 5)`.
pub fn x448_public(k: &[u8]) -> Option<Vec<u8>> {
    let mut five = [0u8; 56];
    five[0] = 5;
    x448(k, &five)
}

/// A point of the Edwards curve in projective coordinates.
#[derive(Clone)]
struct Point {
    x: BoxedMontyForm,
    y: BoxedMontyForm,
    z: BoxedMontyForm,
}

struct Ed448 {
    f: Field,
    d: BoxedMontyForm,
    order: Bn,
    base: Point,
}

impl Ed448 {
    fn new() -> Option<Ed448> {
        let f = Field::new()?;
        let d = f.small(0).sub(&f.small(MINUS_D));
        let base = Point {
            x: f.fe(&from_hex(BASE_X_HEX)),
            y: f.fe(&from_hex(BASE_Y_HEX)),
            z: f.small(1),
        };
        Some(Ed448 {
            d,
            order: from_hex(ORDER_HEX),
            base,
            f,
        })
    }

    fn identity(&self) -> Point {
        Point {
            x: self.f.small(0),
            y: self.f.small(1),
            z: self.f.small(1),
        }
    }

    /// RFC 8032 section 5.2.4, addition.
    fn add(&self, p: &Point, q: &Point) -> Point {
        let a = p.z.mul(&q.z);
        let b = a.square();
        let c = p.x.mul(&q.x);
        let d = p.y.mul(&q.y);
        let e = self.d.mul(&c).mul(&d);
        let f = b.sub(&e);
        let g = b.add(&e);
        let h = p.x.add(&p.y).mul(&q.x.add(&q.y));
        Point {
            x: a.mul(&f).mul(&h.sub(&c).sub(&d)),
            y: a.mul(&g).mul(&d.sub(&c)),
            z: f.mul(&g),
        }
    }

    /// RFC 8032 section 5.2.4, doubling.
    fn double(p: &Point) -> Point {
        let b = p.x.add(&p.y).square();
        let c = p.x.square();
        let d = p.y.square();
        let e = c.add(&d);
        let h = p.z.square();
        let j = e.sub(&h.double());
        Point {
            x: b.sub(&e).mul(&j),
            y: e.mul(&c.sub(&d)),
            z: e.mul(&j),
        }
    }

    fn mul(&self, k: &Bn, p: &Point) -> Point {
        let mut r = self.identity();
        for i in (0..bn::bits(k)).rev() {
            r = Self::double(&r);
            if bn::bit(k, i) {
                r = self.add(&r, p);
            }
        }
        r
    }

    fn eq(p: &Point, q: &Point) -> bool {
        Field::eq(&p.x.mul(&q.z), &q.x.mul(&p.z)) && Field::eq(&p.y.mul(&q.z), &q.y.mul(&p.z))
    }

    /// The 57-byte encoding: y little-endian, the sign of x in the top bit.
    fn encode(&self, p: &Point) -> Option<Vec<u8>> {
        let zi = self.f.invert(&p.z);
        let x = p.x.mul(&zi).retrieve();
        let y = p.y.mul(&zi).retrieve();
        let mut out = to_le(&y, 57)?;
        if bn::is_odd(&x) {
            out[56] |= 0x80;
        }
        Some(out)
    }

    /// RFC 8032 section 5.2.3, decoding.
    fn decode(&self, b: &[u8]) -> Option<Point> {
        if b.len() != 57 || b[56] & 0x7F != 0 {
            return None;
        }
        let x0 = b[56] >> 7 == 1;
        let y = from_le(&b[..56]);
        if bn::cmp(&y, &self.f.p) != Ordering::Less {
            return None;
        }
        let f = &self.f;
        let y = f.fe(&y);
        let one = f.small(1);
        let yy = y.square();
        let u = yy.sub(&one);
        let v = self.d.mul(&yy).sub(&one);
        // x = u^3 v (u^5 v^3)^((p-3)/4).
        let u3 = u.square().mul(&u);
        let v3 = v.square().mul(&v);
        let e = bn::shr(&bn::sub(&f.p, &bn::from_u64(3))?, 2);
        let mut x = u3
            .mul(&v)
            .mul(&Field::pow(&u3.mul(&u.square()).mul(&v3), &e));
        if !Field::eq(&v.mul(&x.square()), &u) {
            return None;
        }
        let xi = x.retrieve();
        if bn::is_zero(&xi) && x0 {
            return None;
        }
        if bn::is_odd(&xi) != x0 {
            x = f.small(0).sub(&x);
        }
        Some(Point { x, y, z: one })
    }

    /// SHAKE256(dom4(0, "") || parts), 114 bytes, reduced mod the order.
    fn hash_scalar(&self, parts: &[&[u8]]) -> Option<Bn> {
        let mut all: Vec<&[u8]> = vec![b"SigEd448\x00\x00"];
        all.extend_from_slice(parts);
        bn::rem(&from_le(&shake256(&all, 114)), &self.order)
    }
}

/// The secret scalar and the prefix of an Ed448 private key.
fn expand(priv_key: &[u8]) -> (Bn, Vec<u8>) {
    let h = shake256(&[priv_key], 114);
    let mut s = h[..57].to_vec();
    s[0] &= 0xFC;
    s[55] |= 0x80;
    s[56] = 0;
    (from_le(&s), h[57..].to_vec())
}

/// `ossl_ed448_public_from_private`.
pub fn ed448_public(priv_key: &[u8]) -> Option<Vec<u8>> {
    if priv_key.len() != 57 {
        return None;
    }
    let c = Ed448::new()?;
    let (s, _) = expand(priv_key);
    c.encode(&c.mul(&s, &c.base))
}

/// `ossl_ed448_sign`: pure Ed448 with an empty context.
pub fn ed448_sign(priv_key: &[u8], pub_key: &[u8], msg: &[u8]) -> Option<Vec<u8>> {
    let c = Ed448::new()?;
    let (s, prefix) = expand(priv_key);
    let r = c.hash_scalar(&[&prefix, msg])?;
    let big_r = c.encode(&c.mul(&r, &c.base))?;
    let k = c.hash_scalar(&[&big_r, pub_key, msg])?;
    let sig_s = bn::rem(&bn::add(&r, &bn::mul(&k, &s)), &c.order)?;
    let mut out = big_r;
    out.extend_from_slice(&to_le(&sig_s, 57)?);
    Some(out)
}

/// `ossl_ed448_verify`: 1 for a valid signature, else 0.
pub fn ed448_verify(pub_key: &[u8], msg: &[u8], sig: &[u8]) -> i32 {
    let ok = (|| {
        if sig.len() != 114 {
            return None;
        }
        let c = Ed448::new()?;
        let sig_s = from_le(&sig[57..]);
        if bn::cmp(&sig_s, &c.order) != Ordering::Less {
            return None;
        }
        let a = c.decode(pub_key)?;
        let r = c.decode(&sig[..57])?;
        let k = c.hash_scalar(&[&sig[..57], pub_key, msg])?;
        // [4][S]B == [4](R + [k]A), as libcrypto compares on the isogenous
        // curve, where decoding multiplies by the cofactor.
        let lhs = c.mul(&sig_s, &c.base);
        let rhs = c.add(&r, &c.mul(&k, &a));
        let four = |p: &Point| Ed448::double(&Ed448::double(p));
        Some(Ed448::eq(&four(&lhs), &four(&rhs)))
    })();
    i32::from(ok == Some(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// RFC 7748 section 6.2.
    #[test]
    fn x448_rfc7748() {
        let a = unhex("9a8f4925d1519f5775cf46b04b5800d4ee9ee8bae8bc5565d498c28dd9c9baf574a9419744897391006382a6f127ab1d9ac2d8c0a598726b");
        let b = unhex("1c306a7ac2a0e2e0990b294470cba339e6453772b075811d8fad0d1d6927c120bb5ee8972b0d3e21374c9c921b09d1b0366f10b65173992d");
        let a_pub = x448_public(&a).unwrap();
        assert_eq!(a_pub, unhex("9b08f7cc31b7e3e67d22d5aea121074a273bd2b83de09c63faa73d2c22c5d9bbc836647241d953d40c5b12da88120d53177f80e532c41fa0"));
        let b_pub = x448_public(&b).unwrap();
        assert_eq!(b_pub, unhex("3eb7a829b0cd20f5bcfc0b599b6feccf6da4627107bdb0d4f345b43027d8b972fc3e34fb4232a13ca706dcb57aec3dae07bdc1c67bf33609"));
        let k = unhex("07fff4181ac6cc95ec1c16a94a0f74d12da232ce40a77552281d282bb60c0b56fd2464c335543936521c24403085d59a449a5037514a879d");
        assert_eq!(x448(&a, &b_pub).unwrap(), k);
        assert_eq!(x448(&b, &a_pub).unwrap(), k);
        assert_eq!(x448(&a, &[0u8; 56]), None);
    }

    /// RFC 8032 section 7.4, the "1 octet" vector.
    #[test]
    fn ed448_rfc8032() {
        let sk = unhex("c4eab05d357007c632f3dbb48489924d552b08fe0c353a0d4a1f00acda2c463afbea67c5e8d2877c5e3bc397a659949ef8021e954e0a12274e");
        let pk = unhex("43ba28f430cdff456ae531545f7ecd0ac834a55d9358c0372bfa0c6c6798c0866aea01eb00742802b8438ea4cb82169c235160627b4c3a9480");
        assert_eq!(ed448_public(&sk).unwrap(), pk);
        let sig = ed448_sign(&sk, &pk, b"\x03").unwrap();
        assert_eq!(sig, unhex("26b8f91727bd62897af15e41eb43c377efb9c610d48f2335cb0bd0087810f4352541b143c4b981b7e18f62de8ccdf633fc1bf037ab7cd779805e0dbcc0aae1cbcee1afb2e027df36bc04dcecbf154336c19f0af7e0a6472905e799f1953d2a0ff3348ab21aa4adafd1d234441cf807c03a00"));
        assert_eq!(ed448_verify(&pk, b"\x03", &sig), 1);
        assert_eq!(ed448_verify(&pk, b"\x04", &sig), 0);
        let mut bad = sig.clone();
        bad[113] = 0xFF;
        assert_eq!(ed448_verify(&pk, b"\x03", &bad), 0);
    }
}
