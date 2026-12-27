// Derived from OpenSSL 3.0.13 crypto/dsa/dsa_ossl.c, dsa_gen.c,
// crypto/dh/dh_key.c, dh_gen.c and crypto/ffc/ffc_params_generate.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Finite-field keys: DSA (parameter and key generation, signatures) and
//! DH (safe-prime parameters with generator 2, keys, the shared secret),
//! as the default provider makes them.

use std::cmp::Ordering;

use super::asn1::{Reader, Writer};
use super::bn::{self, Bn};
use super::err::{self, lib};

/// Domain parameters (`FFC_PARAMS`).
#[derive(Debug, Clone)]
pub struct FfcParams {
    pub p: Bn,
    pub q: Option<Bn>,
    pub g: Bn,
    /// DH's `privateValueLength` (0 = unset).
    pub length: u32,
}

/// A DSA or DH key.
#[derive(Debug, Clone)]
pub struct FfcKey {
    pub params: FfcParams,
    pub pub_key: Option<Bn>,
    pub priv_key: Option<Bn>,
}

/// `DSA_R_*` / `DH_R_*` reasons raised here.
mod reason {
    pub const DSA_BAD_FFC_PARAMETERS: u32 = 114;
    pub const DSA_MISSING_PARAMETERS: u32 = 101;
    pub const DSA_MISSING_PRIVATE_KEY: u32 = 111;
    pub const DH_MODULUS_TOO_LARGE: u32 = 103;
    pub const DH_MODULUS_TOO_SMALL: u32 = 115;
    pub const DH_NO_PRIVATE_VALUE: u32 = 100;
    pub const DH_INVALID_SECRET: u32 = 128;
    pub const DH_BN_LIB: u32 = 3 | (0x2 << 18);
}

impl FfcKey {
    /// `DSA_bits` / `DH_bits`.
    pub fn bits(&self) -> u32 {
        bn::bits(&self.params.p)
    }

    /// The public key from the private one (`g^x mod p`).
    pub fn derive_public(&mut self) -> bool {
        let Some(x) = &self.priv_key else {
            return false;
        };
        match bn::mod_exp(&self.params.g, x, &self.params.p) {
            Some(y) => {
                self.pub_key = Some(y);
                true
            }
            None => false,
        }
    }
}

/// The public key `g^priv mod p` (`ossl_dh_generate_public_key`).
pub fn pub_from_priv(priv_key: &Bn, g: &Bn, p: &Bn) -> Option<Bn> {
    bn::mod_exp(g, priv_key, p)
}

/// The odd primes below 2048, as `BN_check_prime`'s trial division uses
/// before Miller-Rabin (`primes[]` of `bn_prime.h`, in part).
fn small_primes() -> &'static [u64] {
    static PRIMES: std::sync::OnceLock<Vec<u64>> = std::sync::OnceLock::new();
    PRIMES.get_or_init(|| {
        let mut out = Vec::new();
        let mut n = 3u64;
        while n < 2048 {
            if out
                .iter()
                .take_while(|&&p| p * p <= n)
                .all(|&p| !n.is_multiple_of(p))
            {
                out.push(n);
            }
            n += 2;
        }
        out
    })
}

/// Whether a small prime divides `n` (`n` itself above them all).
fn has_small_factor(n: &Bn) -> bool {
    let bytes = bn::to_be(n);
    let primes = small_primes();
    let mut i = 0;
    while i < primes.len() {
        // A product of primes below 2^56, so that `r << 8` fits in u64.
        let mut m = 1u64;
        let start = i;
        while i < primes.len() && m.checked_mul(primes[i]).is_some_and(|v| v < 1 << 56) {
            m *= primes[i];
            i += 1;
        }
        let r = bytes
            .iter()
            .fold(0u64, |r, &b| ((r << 8) | u64::from(b)) % m);
        if primes[start..i].iter().any(|&p| r % p == 0) {
            return true;
        }
    }
    false
}

fn is_prime(n: &Bn) -> bool {
    if bn::bits(n) > 11 && has_small_factor(n) {
        return false;
    }
    crypto_primes::is_prime(crypto_primes::Flavor::Any, n)
}

fn random_bits_top(bits: u32) -> Option<Bn> {
    let len32 = bits.div_ceil(8);
    let len = usize::try_from(len32).ok()?;
    let mut b = vec![0u8; len];
    getrandom::fill(&mut b).ok()?;
    let extra = len32 * 8 - bits;
    b[0] &= 0xff >> extra;
    b[0] |= 0x80 >> extra;
    Some(bn::from_be(&b))
}

/// DSA parameter generation for `pbits` (q of 224 bits below 3072, 256
/// from 3072, as the default provider's defaults): q prime, p = k·q + 1
/// prime of `pbits` bits, g = h^((p-1)/q) mod p for h = 2, 3, ….
pub fn dsa_paramgen(pbits: u32) -> Option<FfcParams> {
    if pbits < 1024 {
        err::raise(lib::DSA, reason::DSA_BAD_FFC_PARAMETERS);
        return None;
    }
    let qbits = if pbits >= 3072 { 256 } else { 224 };
    let one = bn::from_u64(1);
    loop {
        let q: Bn = loop {
            let c = random_bits_top(qbits)?;
            let c = if bn::is_odd(&c) { c } else { bn::add(&c, &one) };
            if bn::bits(&c) == qbits && is_prime(&c) {
                break c;
            }
        };
        let two_q = bn::shl(&q, 1);
        for _ in 0..4 * pbits {
            let x = random_bits_top(pbits)?;
            let c = bn::rem(&x, &two_q)?;
            let p = bn::add(&bn::sub(&x, &c)?, &one);
            if bn::bits(&p) != pbits {
                continue;
            }
            if !is_prime(&p) {
                continue;
            }
            let e = bn::div_rem(&bn::sub(&p, &one)?, &q)?.0;
            let mut h = bn::from_u64(2);
            loop {
                let g = bn::mod_exp(&h, &e, &p)?;
                if !bn::is_one(&g) {
                    return Some(FfcParams {
                        p,
                        q: Some(q),
                        g,
                        length: 0,
                    });
                }
                h = bn::add(&h, &one);
            }
        }
    }
}

/// `ossl_ffc_generate_private_key` for N = bits(q): uniform in [1, q-1].
fn priv_in_q(q: &Bn) -> Option<Bn> {
    bn::rand_range_nonzero(q)
}

/// DSA key generation from parameters.
pub fn dsa_keygen(params: &FfcParams) -> Option<FfcKey> {
    let Some(q) = &params.q else {
        err::raise(lib::DSA, reason::DSA_MISSING_PARAMETERS);
        return None;
    };
    // ossl_ffc_generate_private_key(N = bits(q), s = 80): N below 2s
    // fails without an error.
    if bn::bits(q) < 160 {
        return None;
    }
    let x = priv_in_q(q)?;
    let y = bn::mod_exp(&params.g, &x, &params.p)?;
    Some(FfcKey {
        params: params.clone(),
        pub_key: Some(y),
        priv_key: Some(x),
    })
}

/// The leftmost `bits(q)` bits of a digest, as an integer
/// (`dsa_do_sign_int`'s `BN_bin2bn(dgst, min(dlen, qlen))`).
fn digest_int(digest: &[u8], q: &Bn) -> Bn {
    let qlen = bn::bytes(q);
    let d = &digest[..digest.len().min(qlen)];
    bn::from_be(d)
}

/// `DSA_do_sign` + `i2d_DSA_SIG`.
pub fn dsa_sign(key: &FfcKey, digest: &[u8]) -> Option<Vec<u8>> {
    let (Some(q), Some(x)) = (&key.params.q, &key.priv_key) else {
        err::raise(lib::DSA, reason::DSA_MISSING_PRIVATE_KEY);
        return None;
    };
    let p = &key.params.p;
    let m = digest_int(digest, q);
    loop {
        let k = priv_in_q(q)?;
        let r = bn::rem(&bn::mod_exp(&key.params.g, &k, p)?, q)?;
        if bn::is_zero(&r) {
            continue;
        }
        let kinv = bn::mod_inv(&k, q)?;
        let s = bn::mod_mul(&kinv, &bn::mod_add(&m, &bn::mod_mul(x, &r, q)?, q)?, q)?;
        if bn::is_zero(&s) {
            continue;
        }
        return Some(encode_sig(&r, &s));
    }
}

/// `i2d_DSA_SIG` / `i2d_ECDSA_SIG`.
pub fn encode_sig(r: &Bn, s: &Bn) -> Vec<u8> {
    let mut w = Writer::new();
    w.seq(|w| {
        w.uint(r).uint(s);
    });
    w.finish()
}

/// `d2i_DSA_SIG` with the re-encoding check `DSA_verify` makes.
pub fn decode_sig(sig: &[u8]) -> Option<(Bn, Bn)> {
    let mut rd = Reader::new(sig);
    let mut s = rd.sequence().ok()?;
    let r = s.uint().ok()?;
    let ss = s.uint().ok()?;
    if !s.is_empty() || !rd.is_empty() || encode_sig(&r, &ss) != sig {
        return None;
    }
    Some((r, ss))
}

/// `DSA_verify`: 1 on a match, 0 on a mismatch, -1 on a bad signature.
pub fn dsa_verify(key: &FfcKey, digest: &[u8], sig: &[u8]) -> i32 {
    let (Some(q), Some(y)) = (&key.params.q, &key.pub_key) else {
        err::raise(lib::DSA, reason::DSA_MISSING_PARAMETERS);
        return -1;
    };
    let Some((r, s)) = decode_sig(sig) else {
        return -1;
    };
    // dsa_do_verify: q must be 160, 224 or 256 bits (DSA_R_BAD_Q_VALUE),
    // p at most OPENSSL_DSA_MAX_MODULUS_BITS (DSA_R_MODULUS_TOO_LARGE); an
    // out-of-range r or s is a mismatch, with no error.
    if !matches!(bn::bits(q), 160 | 224 | 256) {
        err::raise(lib::DSA, 102);
        return -1;
    }
    if bn::bits(&key.params.p) > 10_000 {
        err::raise(lib::DSA, 103);
        return -1;
    }
    let zero = bn::from_u64(0);
    if bn::cmp(&r, &zero) != Ordering::Greater
        || bn::cmp(&r, q) != Ordering::Less
        || bn::cmp(&s, &zero) != Ordering::Greater
        || bn::cmp(&s, q) != Ordering::Less
    {
        return 0;
    }
    let p = &key.params.p;
    let m = digest_int(digest, q);
    let v = (|| {
        let w = bn::mod_inv(&s, q)?;
        let u1 = bn::mod_mul(&m, &w, q)?;
        let u2 = bn::mod_mul(&r, &w, q)?;
        let t1 = bn::mod_exp(&key.params.g, &u1, p)?;
        let t2 = bn::mod_exp(y, &u2, p)?;
        bn::rem(&bn::mod_mul(&t1, &t2, p)?, q)
    })();
    match v {
        Some(v) if bn::cmp(&v, &r) == Ordering::Equal => 1,
        Some(_) => 0,
        None => -1,
    }
}

/// `dh_builtin_genparams(prime_len, DH_GENERATOR_2)`: a safe prime
/// p ≡ 23 (mod 24), g = 2.
pub fn dh_paramgen(pbits: u32) -> Option<FfcParams> {
    if pbits < 512 {
        err::raise(lib::DH, reason::DH_MODULUS_TOO_SMALL);
        return None;
    }
    let mut rng = super::OsRng;
    let t24 = bn::from_u64(24);
    let t23 = bn::from_u64(23);
    loop {
        let p: Bn = crypto_primes::random_prime(&mut rng, crypto_primes::Flavor::Safe, pbits);
        if bn::cmp(&bn::rem(&p, &t24)?, &t23) == Ordering::Equal {
            return Some(FfcParams {
                p,
                q: None,
                g: bn::from_u64(2),
                length: 0,
            });
        }
    }
}

/// `generate_key` (`dh_key.c`) from parameters, keeping a given private key.
pub fn dh_keygen(params: &FfcParams, priv_key: Option<Bn>) -> Option<FfcKey> {
    let p = &params.p;
    if bn::bits(p) > 10000 {
        err::raise(lib::DH, reason::DH_MODULUS_TOO_LARGE);
        return None;
    }
    if bn::bits(p) < 512 {
        err::raise(lib::DH, reason::DH_MODULUS_TOO_SMALL);
        return None;
    }
    let x = if let Some(x) = priv_key {
        x
    } else {
        let gen = || -> Option<Bn> {
            if let Some(q) = &params.q {
                return priv_in_q(q);
            }
            if params.length != 0 && params.length >= bn::bits(p) {
                return None;
            }
            let l = if params.length != 0 {
                params.length
            } else {
                bn::bits(p) - 1
            };
            let mut x = random_bits_top(l)?;
            if bn::cmp(&params.g, &bn::from_u64(2)) == Ordering::Equal
                && !bn::bit(p, 2)
                && bn::is_odd(&x)
            {
                x = bn::sub(&x, &bn::from_u64(1))?;
            }
            Some(x)
        };
        let Some(x) = gen() else {
            err::raise(lib::DH, reason::DH_BN_LIB);
            return None;
        };
        x
    };
    let y = bn::mod_exp(&params.g, &x, p)?;
    Some(FfcKey {
        params: params.clone(),
        pub_key: Some(y),
        priv_key: Some(x),
    })
}

/// `DH_compute_key`: the shared secret, leading zeros stripped.
pub fn dh_compute(key: &FfcKey, peer_pub: &Bn) -> Option<Vec<u8>> {
    let p = &key.params.p;
    if bn::bits(p) > 10000 {
        err::raise(lib::DH, reason::DH_MODULUS_TOO_LARGE);
        return None;
    }
    if bn::bits(p) < 512 {
        err::raise(lib::DH, reason::DH_MODULUS_TOO_SMALL);
        return None;
    }
    let Some(x) = &key.priv_key else {
        err::raise(lib::DH, reason::DH_NO_PRIVATE_VALUE);
        return None;
    };
    let z = bn::mod_exp(peer_pub, x, p)?;
    let pm1 = bn::sub(p, &bn::from_u64(1))?;
    if bn::cmp(&z, &bn::from_u64(1)) != Ordering::Greater || bn::cmp(&z, &pm1) == Ordering::Equal {
        err::raise(lib::DH, reason::DH_INVALID_SECRET);
        return None;
    }
    Some(bn::to_be(&z))
}

/// `DH_check_pub_key` as `EVP_PKEY_derive_set_peer` validates a peer:
/// 1 < y < p-1, and y^q = 1 when q is known.
pub fn dh_check_pub(params: &FfcParams, y: &Bn) -> bool {
    let one = bn::from_u64(1);
    let Some(pm1) = bn::sub(&params.p, &one) else {
        return false;
    };
    if bn::cmp(y, &one) != Ordering::Greater || bn::cmp(y, &pm1) != Ordering::Less {
        return false;
    }
    if let Some(q) = &params.q {
        return bn::mod_exp(y, q, &params.p).is_some_and(|r| bn::is_one(&r));
    }
    true
}

/// `i2d_DSAparams`: `Dss-Parms ::= SEQUENCE { p, q, g }`.
pub fn encode_dsa_params(p: &FfcParams, w: &mut Writer) {
    w.seq(|w| {
        w.uint(&p.p)
            .uint(p.q.as_ref().unwrap_or(&bn::from_u64(0)))
            .uint(&p.g);
    });
}

/// `i2d_DHparams`: `DHParameter ::= SEQUENCE { p, g, privateValueLength
/// OPTIONAL }`.
pub fn encode_dh_params(p: &FfcParams, w: &mut Writer) {
    w.seq(|w| {
        w.uint(&p.p).uint(&p.g);
        if p.length != 0 {
            w.small_uint(u64::from(p.length));
        }
    });
}

/// `i2d_DHxparams`: `DomainParameters ::= SEQUENCE { p, g, q, ... }`.
pub fn encode_dhx_params(p: &FfcParams, w: &mut Writer) {
    w.seq(|w| {
        w.uint(&p.p)
            .uint(&p.g)
            .uint(p.q.as_ref().unwrap_or(&bn::from_u64(0)));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsa_sign_verify() {
        let params = dsa_paramgen(1024).unwrap();
        assert_eq!(bn::bits(params.q.as_ref().unwrap()), 224);
        let k = dsa_keygen(&params).unwrap();
        let d = [7u8; 32];
        let s = dsa_sign(&k, &d).unwrap();
        assert_eq!(dsa_verify(&k, &d, &s), 1);
        assert_eq!(dsa_verify(&k, &[8u8; 32], &s), 0);
    }

    #[test]
    fn dh_agree() {
        let params = dh_paramgen(512).unwrap();
        let a = dh_keygen(&params, None).unwrap();
        let b = dh_keygen(&params, None).unwrap();
        let s1 = dh_compute(&a, b.pub_key.as_ref().unwrap()).unwrap();
        let s2 = dh_compute(&b, a.pub_key.as_ref().unwrap()).unwrap();
        assert_eq!(s1, s2);
    }
}
