// Derived from OpenSSL 3.0.13 crypto/pem/pem_pkey.c, crypto/evp/evp_pkey.c,
// crypto/x509/x_pubkey.c, crypto/asn1/tasn_dec.c and
// providers/implementations/encode_decode/{decode_der2key.c,
// decode_pem2der.c, decode_epki2pki.c, encode_key2any.c}.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Asymmetric keys in safe Rust, in place of libcrypto's `EVP_PKEY`: RSA,
//! DSA, DH, EC (prime curves) and the RFC 8410 curves, their PEM and DER
//! forms (PKCS#8, encrypted PKCS#8, the traditional PKCS#1, SEC1 and DSA
//! forms, `SubjectPublicKeyInfo`), and the errors OpenSSL 3's decoders and
//! its legacy fallback leave on the error queue when a key does not load.

pub mod asn1;
pub mod bn;
pub mod curve448;
pub mod dh_named;
pub mod ec;
pub mod ecx;
pub mod err;
pub mod ffc;
pub mod pem;
pub mod pkcs8;
pub mod rsa;

use std::convert::Infallible;
use std::rc::Rc;

use asn1::{tag, DerError, Reader, Writer};
use bn::Bn;
use ec::{EcKey, Group, Point};
use ecx::{EcxKey, EcxKind};
use err::lib;
use ffc::{FfcKey, FfcParams};
use rsa::{RsaKey, RsaKind};

/// The operating system's random source, for `crypto-primes` and the key
/// generators.
#[derive(Debug, Clone, Copy, Default)]
pub struct OsRng;

impl rand_core::TryRng for OsRng {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        let mut b = [0u8; 4];
        self.try_fill_bytes(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        let mut b = [0u8; 8];
        self.try_fill_bytes(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Infallible> {
        // The kernel's getrandom(2) does not fail once the pool is
        // initialised; libcrypto's DRBG would abort the operation, and an
        // infallible generator has no error to return.
        #[allow(clippy::expect_used)]
        getrandom::fill(dst).expect("getrandom failed");
        Ok(())
    }
}

impl rand_core::TryCryptoRng for OsRng {}

/// `EVP_PKEY_*` ids.
pub mod id {
    pub const RSA: i32 = 6;
    pub const RSA_PSS: i32 = 912;
    pub const DSA: i32 = 116;
    pub const DH: i32 = 28;
    pub const DHX: i32 = 920;
    pub const EC: i32 = 408;
    pub const X25519: i32 = 1034;
    pub const X448: i32 = 1035;
    pub const ED25519: i32 = 1087;
    pub const ED448: i32 = 1088;
}

/// Object identifiers (contents octets).
pub mod oid {
    pub const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
    pub const RSA_PSS: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0a];
    pub const DSA: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x38, 0x04, 0x01];
    pub const DH: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x03, 0x01];
    pub const DHX: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3e, 0x02, 0x01];
    pub const EC: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
}

/// The key material.
#[derive(Debug, Clone)]
pub enum Key {
    Rsa(RsaKey),
    Dsa(FfcKey),
    /// PKCS#3 DH (`dhx` false) or X9.42 DH (`dhx` true).
    Dh {
        key: FfcKey,
        dhx: bool,
    },
    Ec {
        key: EcKey,
        explicit: bool,
    },
    Ecx(EcxKey),
}

/// An `EVP_PKEY`: shared, immutable key material.
#[derive(Debug, Clone)]
pub struct Pkey(Rc<Key>);

/// `ERR_raise(ERR_LIB_ASN1, …)` the way a failed `ASN1_item_d2i` leaves
/// it: the reasons of the failing element, then one "nested asn1 error"
/// for it and one for each template around it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Fail {
    /// A malformed or unexpected element `depth` templates down.
    Der(DerError, u32),
    /// A required field missing, `depth` templates down.
    Missing(u32),
    /// Content `d2i` accepts but the key import refuses (no ASN.1 error).
    Content,
}

impl Fail {
    fn raise(self) {
        match self {
            Fail::Der(e, depth) => {
                match e {
                    DerError::WrongTag => err::raise(lib::ASN1, 168),
                    DerError::TooLong => {
                        err::raise(lib::ASN1, 155);
                        err::raise(lib::ASN1, 102);
                    }
                    DerError::HeaderTooLong => {
                        err::raise(lib::ASN1, 123);
                        err::raise(lib::ASN1, 102);
                    }
                    DerError::Bad => {}
                }
                for _ in 0..=depth {
                    err::raise(lib::ASN1, err::R_NESTED_ASN1_ERROR);
                }
            }
            // The SEQUENCE missing the field raises ASN1_R_FIELD_MISSING
            // itself; only the templates around it add a nested error.
            Fail::Missing(depth) => {
                err::raise(lib::ASN1, 121);
                for _ in 1..depth {
                    err::raise(lib::ASN1, err::R_NESTED_ASN1_ERROR);
                }
            }
            Fail::Content => {}
        }
    }
}

/// A reader that knows its template depth, for [`Fail`].
struct Dec<'a> {
    r: Reader<'a>,
    depth: u32,
}

impl<'a> Dec<'a> {
    fn top(data: &'a [u8]) -> Self {
        Dec {
            r: Reader::new(data),
            depth: 0,
        }
    }

    fn fail(&self, e: DerError) -> Fail {
        if self.r.is_empty() && self.depth > 0 {
            Fail::Missing(self.depth)
        } else {
            Fail::Der(e, self.depth)
        }
    }

    fn seq(&mut self) -> Result<Dec<'a>, Fail> {
        let s = self.r.sequence().map_err(|e| self.fail(e))?;
        Ok(Dec {
            r: s,
            depth: self.depth + 1,
        })
    }

    fn uint(&mut self) -> Result<Bn, Fail> {
        self.r.uint().map_err(|e| self.fail(e))
    }

    fn int(&mut self) -> Result<i64, Fail> {
        self.r.small_int().map_err(|e| self.fail(e))
    }

    fn oid(&mut self) -> Result<&'a [u8], Fail> {
        self.r.oid().map_err(|e| self.fail(e))
    }

    fn octets(&mut self) -> Result<&'a [u8], Fail> {
        self.r.octets().map_err(|e| self.fail(e))
    }

    fn bits(&mut self) -> Result<&'a [u8], Fail> {
        self.r.bits().map_err(|e| self.fail(e))
    }

    fn any(&mut self) -> Result<asn1::Tlv<'a>, Fail> {
        self.r.any().map_err(|e| self.fail(e))
    }

    fn peek(&self) -> Option<u8> {
        self.r.peek_tag()
    }

    fn is_empty(&self) -> bool {
        self.r.is_empty()
    }
}

/// An `AlgorithmIdentifier`: the OID and the raw parameters, if any.
struct AlgId<'a> {
    oid: &'a [u8],
    params: Option<asn1::Tlv<'a>>,
}

fn alg_id<'a>(d: &mut Dec<'a>) -> Result<AlgId<'a>, Fail> {
    let mut s = d.seq()?;
    let oid = s.oid()?;
    let params = if s.is_empty() { None } else { Some(s.any()?) };
    Ok(AlgId { oid, params })
}

/// A whole DER structure: trailing bytes after it are ignored, as `d2i`
/// ignores them.
fn parse<'a, T>(der: &'a [u8], f: impl FnOnce(&mut Dec<'a>) -> Result<T, Fail>) -> Result<T, Fail> {
    let mut d = Dec::top(der);
    f(&mut d)
}

fn ffc_params_dsa(t: &asn1::Tlv<'_>) -> Result<FfcParams, Fail> {
    if t.tag != tag::SEQUENCE {
        return Err(Fail::Der(DerError::WrongTag, 0));
    }
    let mut d = Dec {
        r: Reader::new(t.value),
        depth: 1,
    };
    let p = d.uint()?;
    let q = d.uint()?;
    let g = d.uint()?;
    Ok(FfcParams {
        p,
        q: Some(q),
        g,
        length: 0,
    })
}

fn ffc_params_dh(t: &asn1::Tlv<'_>) -> Result<FfcParams, Fail> {
    if t.tag != tag::SEQUENCE {
        return Err(Fail::Der(DerError::WrongTag, 0));
    }
    let mut d = Dec {
        r: Reader::new(t.value),
        depth: 1,
    };
    let p = d.uint()?;
    let g = d.uint()?;
    let length = if d.peek() == Some(tag::INTEGER) {
        u32::try_from(d.int()?).map_err(|_| Fail::Content)?
    } else {
        0
    };
    Ok(FfcParams {
        p,
        q: None,
        g,
        length,
    })
}

fn ffc_params_dhx(t: &asn1::Tlv<'_>) -> Result<FfcParams, Fail> {
    if t.tag != tag::SEQUENCE {
        return Err(Fail::Der(DerError::WrongTag, 0));
    }
    let mut d = Dec {
        r: Reader::new(t.value),
        depth: 1,
    };
    let p = d.uint()?;
    let g = d.uint()?;
    let q = d.uint()?;
    Ok(FfcParams {
        p,
        q: Some(q),
        g,
        length: 0,
    })
}

/// `ECParameters`: a named curve OID or explicit parameters.
fn ec_group(t: &asn1::Tlv<'_>) -> Result<(Rc<Group>, bool), Fail> {
    match t.tag {
        tag::OID => {
            let nid = ec::curve_nid_by_oid(t.value);
            if nid == 0 {
                err::raise(lib::EC, ec::reason::UNKNOWN_GROUP);
                return Err(Fail::Content);
            }
            Group::by_nid(nid).map(|g| (g, false)).ok_or(Fail::Content)
        }
        tag::SEQUENCE => {
            let g = Group::from_explicit(t.raw).ok_or(Fail::Content)?;
            // ossl_ec_group_new_from_ecparameters: parameters that match a
            // built-in curve, seed and cofactor left out of the match, give
            // that curve's group (its seed only if they carry one), which
            // keeps its explicit encoding.
            let mut dup = g.clone();
            dup.seed = None;
            dup.cofactor = None;
            let nid = dup.check_named_curve();
            if nid == 0 {
                return Ok((Rc::new(g), true));
            }
            let mut named = Group::by_nid(nid).ok_or(Fail::Content)?.as_ref().clone();
            if g.seed.is_none() {
                named.seed = None;
            }
            Ok((Rc::new(named), true))
        }
        _ => Err(Fail::Der(DerError::WrongTag, 0)),
    }
}

/// `ECPrivateKey` (RFC 5915), with the group from outside when given.
fn ec_private(der: &[u8], outer: Option<(Rc<Group>, bool)>) -> Result<Key, Fail> {
    parse(der, |d| {
        let mut s = d.seq()?;
        let _version = s.int()?;
        let dbytes = s.octets()?;
        let mut params = None;
        let mut pub_bits = None;
        if s.peek() == Some(0xa0) {
            let t = s.any()?;
            let inner = Reader::new(t.value).any().map_err(|e| Fail::Der(e, 2))?;
            params = Some(inner);
        }
        if s.peek() == Some(0xa1) {
            let t = s.any()?;
            let mut r = Reader::new(t.value);
            pub_bits = Some(r.bits().map_err(|e| Fail::Der(e, 2))?);
        }
        let (group, explicit) = if let Some(g) = outer {
            g
        } else {
            let Some(p) = params else {
                err::raise(lib::EC, 115); // EC_R_MISSING_PARAMETERS
                return Err(Fail::Content);
            };
            ec_group(&p)?
        };
        let priv_key = bn::from_be(dbytes);
        let pub_key = match pub_bits {
            Some(b) => Some(group.decode_point(b).ok_or(Fail::Content)?),
            None => Some(group.mul_generator(&priv_key).ok_or(Fail::Content)?),
        };
        // EC_KEY_oct2key keeps the form of the public key it reads.
        let conv_form = pub_bits.and_then(<[u8]>::first).map_or(4, |b| b & !1);
        Ok(Key::Ec {
            key: EcKey {
                group,
                pub_key,
                priv_key: Some(priv_key),
                conv_form,
            },
            explicit,
        })
    })
}

/// `RSAPrivateKey` (PKCS#1).
fn rsa_private(der: &[u8]) -> Result<Key, Fail> {
    parse(der, |d| {
        let mut s = d.seq()?;
        let version = s.int()?;
        let n = s.uint()?;
        let e = s.uint()?;
        let dd = s.uint()?;
        let p = s.uint()?;
        let q = s.uint()?;
        let dmp1 = s.uint()?;
        let dmq1 = s.uint()?;
        let iqmp = s.uint()?;
        if version != 0 {
            // Multi-prime keys are not handled here.
            err::raise(lib::RSA, 166); // RSA_R_INVALID_MULTI_PRIME_KEY
            return Err(Fail::Content);
        }
        Ok(Key::Rsa(RsaKey {
            n,
            e,
            d: Some(dd),
            p: Some(p),
            q: Some(q),
            dmp1: Some(dmp1),
            dmq1: Some(dmq1),
            iqmp: Some(iqmp),
            kind: RsaKind::Rsa,
        }))
    })
}

/// `RSAPublicKey` (PKCS#1).
fn rsa_public(der: &[u8]) -> Result<Key, Fail> {
    parse(der, |d| {
        let mut s = d.seq()?;
        let n = s.uint()?;
        let e = s.uint()?;
        Ok(Key::Rsa(RsaKey {
            n,
            e,
            d: None,
            p: None,
            q: None,
            dmp1: None,
            dmq1: None,
            iqmp: None,
            kind: RsaKind::Rsa,
        }))
    })
}

/// The traditional `DSAPrivateKey` (OpenSSL's own form).
fn dsa_private(der: &[u8]) -> Result<Key, Fail> {
    parse(der, |d| {
        let mut s = d.seq()?;
        let _version = s.int()?;
        let p = s.uint()?;
        let q = s.uint()?;
        let g = s.uint()?;
        let y = s.uint()?;
        let x = s.uint()?;
        Ok(Key::Dsa(FfcKey {
            params: FfcParams {
                p,
                q: Some(q),
                g,
                length: 0,
            },
            pub_key: Some(y),
            priv_key: Some(x),
        }))
    })
}

/// `ossl_rsa_param_decode`: an RSASSA-PSS key, restricted when its
/// algorithm has parameters.
fn with_pss(key: Key, params: Option<&asn1::Tlv<'_>>) -> Result<Key, Fail> {
    let Key::Rsa(mut k) = key else {
        return Err(Fail::Content);
    };
    let restrictions = match params {
        None => None,
        Some(t) if t.tag == tag::SEQUENCE => {
            Some(rsa::pss_params_decode(t.raw).ok_or(Fail::Content)?)
        }
        Some(_) => {
            err::raise(lib::RSA, 149); // RSA_R_INVALID_PSS_PARAMETERS
            return Err(Fail::Content);
        }
    };
    k.kind = RsaKind::Pss(restrictions);
    Ok(Key::Rsa(k))
}

/// The `AlgorithmIdentifier` an RSA key is encoded under (`prepare_rsa_params`).
fn rsa_alg_der(k: &RsaKey) -> Option<Vec<u8>> {
    let params = match k.kind {
        RsaKind::Pss(Some(p)) => Some(rsa::pss_params_encode(&p)?),
        _ => None,
    };
    let mut w = Writer::new();
    w.seq(|a| match k.kind {
        RsaKind::Rsa => {
            a.oid(oid::RSA).null();
        }
        RsaKind::Pss(_) => {
            a.oid(oid::RSA_PSS);
            if let Some(p) = &params {
                a.raw(p);
            }
        }
    });
    Some(w.finish())
}

/// `PrivateKeyInfo` / `OneAsymmetricKey` (PKCS#8, RFC 5958).
fn pkcs8_private(der: &[u8]) -> Result<Key, Fail> {
    let (alg_oid, params, inner) = parse(der, |d| {
        let mut s = d.seq()?;
        let _version = s.int()?;
        let alg = alg_id(&mut s)?;
        let inner = s.octets()?;
        Ok((alg.oid, alg.params, inner))
    })?;
    key_from_pkcs8_parts(alg_oid, params.as_ref(), inner)
}

/// `EVP_PKCS82PKEY`: the key of an algorithm and its private key octets.
fn key_from_pkcs8_parts(
    alg: &[u8],
    params: Option<&asn1::Tlv<'_>>,
    inner: &[u8],
) -> Result<Key, Fail> {
    let int_key = |inner: &[u8]| parse(inner, Dec::uint);
    match alg {
        oid::RSA => rsa_private(inner),
        oid::RSA_PSS => with_pss(rsa_private(inner)?, params),
        oid::DSA => {
            let params = ffc_params_dsa(params.ok_or(Fail::Content)?)?;
            let x = int_key(inner)?;
            let y = ffc::pub_from_priv(&x, &params.g, &params.p).ok_or(Fail::Content)?;
            Ok(Key::Dsa(FfcKey {
                params,
                pub_key: Some(y),
                priv_key: Some(x),
            }))
        }
        oid::DH | oid::DHX => {
            let dhx = alg == oid::DHX;
            let t = params.ok_or(Fail::Content)?;
            let params = if dhx {
                ffc_params_dhx(t)?
            } else {
                ffc_params_dh(t)?
            };
            let x = int_key(inner)?;
            let y = ffc::pub_from_priv(&x, &params.g, &params.p).ok_or(Fail::Content)?;
            Ok(Key::Dh {
                key: FfcKey {
                    params,
                    pub_key: Some(y),
                    priv_key: Some(x),
                },
                dhx,
            })
        }
        oid::EC => {
            let g = ec_group(params.ok_or(Fail::Content)?)?;
            ec_private(inner, Some(g))
        }
        _ => {
            if let Some(kind) = EcxKind::from_oid(alg) {
                let raw = parse(inner, Dec::octets)?;
                return EcxKey::from_raw(kind, Some(raw), None)
                    .map(Key::Ecx)
                    .ok_or(Fail::Content);
            }
            // EVP_R_UNSUPPORTED_PRIVATE_KEY_ALGORITHM
            err::raise(lib::EVP, 118);
            Err(Fail::Content)
        }
    }
}

/// `SubjectPublicKeyInfo`.
fn spki_public(der: &[u8]) -> Result<Key, Fail> {
    let (alg_oid, params, bits) = parse(der, |d| {
        let mut s = d.seq()?;
        let alg = alg_id(&mut s)?;
        let bits = s.bits()?;
        Ok((alg.oid, alg.params, bits))
    })?;
    let int_key = |b: &[u8]| parse(b, Dec::uint);
    match alg_oid {
        oid::RSA => rsa_public(bits),
        oid::RSA_PSS => with_pss(rsa_public(bits)?, params.as_ref()),
        oid::DSA => {
            let params = ffc_params_dsa(&params.ok_or(Fail::Content)?)?;
            Ok(Key::Dsa(FfcKey {
                params,
                pub_key: Some(int_key(bits)?),
                priv_key: None,
            }))
        }
        oid::DH | oid::DHX => {
            let dhx = alg_oid == oid::DHX;
            let t = params.ok_or(Fail::Content)?;
            let params = if dhx {
                ffc_params_dhx(&t)?
            } else {
                ffc_params_dh(&t)?
            };
            Ok(Key::Dh {
                key: FfcKey {
                    params,
                    pub_key: Some(int_key(bits)?),
                    priv_key: None,
                },
                dhx,
            })
        }
        oid::EC => {
            let (group, explicit) = ec_group(&params.ok_or(Fail::Content)?)?;
            let pt = group.decode_point(bits).ok_or(Fail::Content)?;
            Ok(Key::Ec {
                key: EcKey {
                    group,
                    pub_key: Some(pt),
                    priv_key: None,
                    // o2i_ECPublicKey keeps the encoding's form.
                    conv_form: bits.first().map_or(4, |b| b & !1),
                },
                explicit,
            })
        }
        _ => {
            if let Some(kind) = EcxKind::from_oid(alg_oid) {
                return EcxKey::from_raw(kind, None, Some(bits))
                    .map(Key::Ecx)
                    .ok_or(Fail::Content);
            }
            // EVP_R_UNSUPPORTED_ALGORITHM
            err::raise(lib::EVP, 156);
            Err(Fail::Content)
        }
    }
}

/// Which key `pem_read_bio_key` wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Want {
    Private,
    Public,
}

/// The decoder chain's attempt on one PEM block (`OSSL_DECODER_from_bio`):
/// `Ok(None)` when no decoder takes it (nothing raised; the provider
/// decoders keep their errors to themselves).
fn decoder_try(block: &pem::Block, want: Want, pass: Option<&[u8]>) -> Result<Option<Key>, ()> {
    let name = block.name.as_str();
    match want {
        Want::Private => {
            let der = match name {
                "ENCRYPTED PRIVATE KEY" => match pkcs8::decrypt(&block.data, pass) {
                    Some(d) => d,
                    None => return Err(()),
                },
                "PRIVATE KEY" | "RSA PRIVATE KEY" | "DSA PRIVATE KEY" | "EC PRIVATE KEY" => {
                    match pem::cipher_info(&block.header) {
                        Ok(None) => block.data.clone(),
                        Ok(Some(info)) => match pem::do_header(&info, &block.data, pass) {
                            Some(d) => d,
                            None => return Err(()),
                        },
                        Err(()) => return Err(()),
                    }
                }
                _ => return Ok(None),
            };
            let mark = err::set_mark();
            // der2key: PKCS#8, then each type-specific form.
            let key = pkcs8_private(&der)
                .or_else(|_| rsa_private(&der))
                .or_else(|_| dsa_private(&der))
                .or_else(|_| ec_private(&der, None))
                .ok();
            err::pop_to_mark(mark);
            Ok(key)
        }
        Want::Public => {
            let mark = err::set_mark();
            let key = match name {
                "PUBLIC KEY" => spki_public(&block.data).ok(),
                "RSA PUBLIC KEY" => rsa_public(&block.data).ok(),
                _ => None,
            };
            err::pop_to_mark(mark);
            Ok(key)
        }
    }
}

/// `pem_read_bio_key_decoder`.
fn read_decoder(data: &[u8], want: Want, pass: Option<&[u8]>) -> Option<Key> {
    let mut lines = pem::Lines::new(data);
    let mut mark = err::set_mark();
    loop {
        let start = lines.rest().len();
        let attempt = err::set_mark();
        // pem2der keeps the PEM reading errors to itself.
        let block = pem::read_block(&mut lines);
        err::pop_to_mark(attempt);
        let outcome = match block {
            Some(b) => decoder_try(&b, want, pass),
            None => Ok(None),
        };
        if let Ok(Some(key)) = outcome {
            err::pop_to_mark(mark);
            return Some(key);
        }
        // OSSL_DECODER_from_bio: nothing decoded and nothing said.
        if err::set_mark() == attempt {
            err::raise(lib::DECODER, err::R_UNSUPPORTED);
        }
        let rest = lines.rest().len();
        if rest == 0 || rest >= start {
            return None;
        }
        if err::first_since(mark).is_some_and(|e| err::reason_of(e) == err::R_UNSUPPORTED) {
            err::pop_to_mark(mark);
            mark = err::set_mark();
        } else {
            return None;
        }
    }
}

/// `ossl_pem_check_suffix(nm, "PRIVATE KEY")` with a known type prefix.
fn legacy_private_type(name: &str) -> Option<&'static str> {
    let prefix = name.strip_suffix(" PRIVATE KEY")?;
    [
        "RSA", "DSA", "EC", "DH", "X25519", "X448", "ED25519", "ED448",
    ]
    .into_iter()
    .find(|t| *t == prefix)
}

/// `pem_read_bio_key_legacy`.
fn read_legacy(data: &[u8], want: Want, pass: Option<&[u8]>) -> Option<Key> {
    let mark = err::set_mark();
    let mut lines = pem::Lines::new(data);
    let block = loop {
        let Some(b) = pem::read_block(&mut lines) else {
            err::pop_to_mark(mark);
            return None;
        };
        let ok = match want {
            Want::Private => {
                b.name == "PRIVATE KEY"
                    || b.name == "ENCRYPTED PRIVATE KEY"
                    || legacy_private_type(&b.name).is_some()
            }
            Want::Public => b.name == "PUBLIC KEY",
        };
        if ok {
            break b;
        }
    };
    // PEM_bytes_read_bio: a traditional header is decrypted here.
    let der = match pem::cipher_info(&block.header) {
        Ok(None) => block.data.clone(),
        Ok(Some(info)) => {
            let Some(d) = pem::do_header(&info, &block.data, pass) else {
                err::pop_to_mark(mark);
                return None;
            };
            d
        }
        Err(()) => {
            err::pop_to_mark(mark);
            return None;
        }
    };
    // ERR_clear_last_mark: what follows stays on the queue.
    let r = match (want, block.name.as_str()) {
        (Want::Public, _) => spki_public(&der),
        (Want::Private, "PRIVATE KEY") => pkcs8_private(&der),
        (Want::Private, "ENCRYPTED PRIVATE KEY") => match pkcs8::decrypt_legacy(&der, pass) {
            Some(p8) => pkcs8_private(&p8),
            None => Err(Fail::Content),
        },
        (Want::Private, name) => match legacy_private_type(name) {
            Some("RSA") => legacy_typed(&der, id::RSA, rsa_private),
            Some("DSA") => legacy_typed(&der, id::DSA, dsa_private),
            Some("EC") => legacy_typed(&der, id::EC, |d| ec_private(d, None)),
            _ => Err(Fail::Content),
        },
    };
    match r {
        Ok(k) => Some(k),
        Err(f) => {
            f.raise();
            if err::peek_last() == 0 {
                err::raise(lib::PEM, err::R_ASN1_LIB);
            }
            None
        }
    }
}

/// `ossl_d2i_PrivateKey_legacy`: the type's own form, then PKCS#8 of the
/// same type (whose success drops the first attempt's errors).
fn legacy_typed(
    der: &[u8],
    ty: i32,
    f: impl FnOnce(&[u8]) -> Result<Key, Fail>,
) -> Result<Key, Fail> {
    let mark = err::set_mark();
    match f(der) {
        Ok(k) => Ok(k),
        Err(e) => {
            e.raise();
            // old_dsa_priv_decode adds ERR_R_DSA_LIB when d2i fails; the
            // RSA and EC decoders add nothing.
            if ty == id::DSA && !matches!(e, Fail::Content) {
                err::raise(lib::DSA, err::R_DSA_LIB);
            }
            let k = pkcs8_private(der)?;
            err::pop_to_mark(mark);
            if Pkey::new(k.clone()).id() == ty {
                Ok(k)
            } else {
                Err(Fail::Content)
            }
        }
    }
}

/// `pem_read_bio_key`: the decoders, then the legacy readers; errors stay
/// on the queue only when both fail.
fn read_key(data: &[u8], want: Want, pass: Option<&[u8]>) -> Option<Pkey> {
    let mark = err::set_mark();
    let key = read_decoder(data, want, pass).or_else(|| read_legacy(data, want, pass));
    if key.is_some() {
        err::pop_to_mark(mark);
    }
    key.map(Pkey::new)
}

impl Pkey {
    /// Wraps key material.
    pub fn new(key: Key) -> Pkey {
        Pkey(Rc::new(key))
    }

    /// The key material.
    pub fn key(&self) -> &Key {
        &self.0
    }

    /// `PEM_read_bio_PrivateKey`.
    pub fn read_private(data: &[u8], pass: Option<&[u8]>) -> Option<Pkey> {
        read_key(data, Want::Private, pass)
    }

    /// `PEM_read_bio_PUBKEY`.
    pub fn read_public(data: &[u8]) -> Option<Pkey> {
        read_key(data, Want::Public, None)
    }

    /// `d2i_PUBKEY`.
    pub fn from_spki(der: &[u8]) -> Option<Pkey> {
        match spki_public(der) {
            Ok(k) => Some(Pkey::new(k)),
            Err(f) => {
                f.raise();
                None
            }
        }
    }

    /// `d2i_AutoPrivateKey` of PKCS#8.
    pub fn from_pkcs8(der: &[u8]) -> Option<Pkey> {
        match pkcs8_private(der) {
            Ok(k) => Some(Pkey::new(k)),
            Err(f) => {
                f.raise();
                None
            }
        }
    }

    /// `EVP_PKEY_get_id` (also its base id: no aliases are made here).
    pub fn id(&self) -> i32 {
        match &*self.0 {
            Key::Rsa(k) if k.is_pss() => id::RSA_PSS,
            Key::Rsa(_) => id::RSA,
            Key::Dsa(_) => id::DSA,
            Key::Dh { dhx: false, .. } => id::DH,
            Key::Dh { dhx: true, .. } => id::DHX,
            Key::Ec { .. } => id::EC,
            Key::Ecx(k) => match k.kind {
                EcxKind::X25519 => id::X25519,
                EcxKind::X448 => id::X448,
                EcxKind::Ed25519 => id::ED25519,
                EcxKind::Ed448 => id::ED448,
            },
        }
    }

    /// `EVP_PKEY_get_base_id`.
    pub fn base_id(&self) -> i32 {
        self.id()
    }

    /// `EVP_PKEY_type(EVP_PKEY_get_id(key))`: DHX is its own type.
    pub fn type_of_id(&self) -> i32 {
        self.id()
    }

    /// Whether the private half is present.
    pub fn has_private(&self) -> bool {
        match &*self.0 {
            Key::Rsa(k) => k.is_private(),
            Key::Dsa(k) | Key::Dh { key: k, .. } => k.priv_key.is_some(),
            Key::Ec { key, .. } => key.priv_key.is_some(),
            Key::Ecx(k) => k.priv_key.is_some(),
        }
    }

    /// `EVP_PKEY_get_bits`.
    pub fn bits(&self) -> u32 {
        match &*self.0 {
            Key::Rsa(k) => k.bits(),
            Key::Dsa(k) | Key::Dh { key: k, .. } => k.bits(),
            Key::Ec { key, .. } => key.group.order_bits(),
            Key::Ecx(k) => k.bits(),
        }
    }

    /// `EVP_PKEY_get_size`.
    pub fn size(&self) -> usize {
        match &*self.0 {
            Key::Rsa(k) => k.size(),
            Key::Dsa(k) => {
                let q = k.params.q.as_ref().map_or(0, bn::bytes);
                // DSA_size: SEQUENCE of two INTEGERs of q's size plus a sign byte.
                let int_len = q + 1 + 2;
                let content = 2 * int_len;
                content + if content >= 128 { 3 } else { 2 }
            }
            Key::Dh { key, .. } => bn::bytes(&key.params.p),
            Key::Ec { key, .. } => key.sig_size(),
            Key::Ecx(k) => k.size(),
        }
    }

    /// The `SubjectPublicKeyInfo` (`i2d_PUBKEY`).
    pub fn spki_der(&self) -> Option<Vec<u8>> {
        let mut w = Writer::new();
        match &*self.0 {
            Key::Rsa(k) => {
                let mut inner = Writer::new();
                inner.seq(|s| {
                    s.uint(&k.n).uint(&k.e);
                });
                let inner = inner.finish();
                let alg = rsa_alg_der(k)?;
                w.seq(|s| {
                    s.raw(&alg);
                    s.bits(&inner);
                });
            }
            Key::Dsa(k) => {
                let y = k.pub_key.as_ref()?;
                let mut inner = Writer::new();
                inner.uint(y);
                let inner = inner.finish();
                w.seq(|s| {
                    s.seq(|a| {
                        a.oid(oid::DSA);
                        ffc::encode_dsa_params(&k.params, a);
                    });
                    s.bits(&inner);
                });
            }
            Key::Dh { key, dhx } => {
                let y = key.pub_key.as_ref()?;
                let mut inner = Writer::new();
                inner.uint(y);
                let inner = inner.finish();
                w.seq(|s| {
                    s.seq(|a| {
                        if *dhx {
                            a.oid(oid::DHX);
                            ffc::encode_dhx_params(&key.params, a);
                        } else {
                            a.oid(oid::DH);
                            ffc::encode_dh_params(&key.params, a);
                        }
                    });
                    s.bits(&inner);
                });
            }
            Key::Ec { key, explicit } => {
                let pt = key.pub_key.as_ref()?;
                let enc = key.group.encode_point_form(pt, key.conv_form);
                w.seq(|s| {
                    s.seq(|a| {
                        a.oid(oid::EC);
                        encode_ec_params(&key.group, *explicit, a);
                    });
                    s.bits(&enc);
                });
            }
            Key::Ecx(k) => {
                w.seq(|s| {
                    s.seq(|a| {
                        a.oid(k.kind.oid());
                    });
                    s.bits(&k.pub_key);
                });
            }
        }
        Some(w.finish())
    }

    /// The unencrypted `PrivateKeyInfo` (`i2d_PKCS8_PRIV_KEY_INFO`), as
    /// OpenSSL 3's encoders write it.
    pub fn pkcs8_der(&self) -> Option<Vec<u8>> {
        let mut w = Writer::new();
        match &*self.0 {
            Key::Rsa(k) => {
                let inner = rsa_private_der(k)?;
                let alg = rsa_alg_der(k)?;
                w.seq(|s| {
                    s.small_uint(0);
                    s.raw(&alg);
                    s.octets(&inner);
                });
            }
            Key::Dsa(k) => {
                let x = k.priv_key.as_ref()?;
                let mut inner = Writer::new();
                inner.uint(x);
                let inner = inner.finish();
                w.seq(|s| {
                    s.small_uint(0);
                    s.seq(|a| {
                        a.oid(oid::DSA);
                        ffc::encode_dsa_params(&k.params, a);
                    });
                    s.octets(&inner);
                });
            }
            Key::Dh { key, dhx } => {
                let x = key.priv_key.as_ref()?;
                let mut inner = Writer::new();
                inner.uint(x);
                let inner = inner.finish();
                w.seq(|s| {
                    s.small_uint(0);
                    s.seq(|a| {
                        if *dhx {
                            a.oid(oid::DHX);
                            ffc::encode_dhx_params(&key.params, a);
                        } else {
                            a.oid(oid::DH);
                            ffc::encode_dh_params(&key.params, a);
                        }
                    });
                    s.octets(&inner);
                });
            }
            Key::Ec { key, explicit } => {
                let d = key.priv_key.as_ref()?;
                let ol = key.group.order_bits().div_ceil(8) as usize;
                let dbytes = bn::to_be_padded(d, ol)?;
                let pub_enc = key
                    .pub_key
                    .as_ref()
                    .map(|p| key.group.encode_point_form(p, key.conv_form));
                let mut inner = Writer::new();
                inner.seq(|s| {
                    s.small_uint(1).octets(&dbytes);
                    if let Some(p) = &pub_enc {
                        s.cons(0xa1, |c| {
                            c.bits(p);
                        });
                    }
                });
                let inner = inner.finish();
                w.seq(|s| {
                    s.small_uint(0);
                    s.seq(|a| {
                        a.oid(oid::EC);
                        encode_ec_params(&key.group, *explicit, a);
                    });
                    s.octets(&inner);
                });
            }
            Key::Ecx(k) => {
                let raw = k.priv_key.as_ref()?;
                let mut inner = Writer::new();
                inner.octets(raw);
                let inner = inner.finish();
                w.seq(|s| {
                    s.small_uint(0);
                    s.seq(|a| {
                        a.oid(k.kind.oid());
                    });
                    s.octets(&inner);
                });
            }
        }
        Some(w.finish())
    }

    /// `PEM_write_bio_PUBKEY`.
    pub fn public_pem(&self) -> Option<Vec<u8>> {
        Some(pem::write_block("PUBLIC KEY", b"", &self.spki_der()?))
    }

    /// `PEM_write_bio_PrivateKey`: PKCS#8, encrypted with PBES2 under
    /// `cipher` when a passphrase is given.
    pub fn private_pem(&self, cipher: Option<(crate::evp::Cipher, &[u8])>) -> Option<Vec<u8>> {
        let der = self.pkcs8_der()?;
        match cipher {
            None => Some(pem::write_block("PRIVATE KEY", b"", &der)),
            Some((c, pass)) => {
                let enc = pkcs8::encrypt(&der, c, pass)?;
                Some(pem::write_block("ENCRYPTED PRIVATE KEY", b"", &enc))
            }
        }
    }

    /// The same key in libcrypto, for the parts of `ext/openssl` still on
    /// it (X.509, CSRs, PKCS#7, CMS, PKCS#12, SPKI, TLS).
    pub fn to_ffi(&self) -> Option<crate::ffi::Pkey> {
        if self.has_private() {
            crate::ffi::Pkey::from_der_private(&self.pkcs8_der()?)
        } else {
            crate::ffi::Pkey::from_der_public(&self.spki_der()?)
        }
    }

    /// A libcrypto key (a certificate's, a CSR's) as a Rust one.
    pub fn from_ffi(k: &crate::ffi::Pkey) -> Option<Pkey> {
        let der = k.public_der()?;
        Pkey::from_spki(&der)
    }
}

/// `i2d_RSAPrivateKey`. A key made from `n`, `e` and `d` alone has no
/// factors to write, which the encoder refuses as libcrypto's does.
fn rsa_private_der(k: &RsaKey) -> Option<Vec<u8>> {
    let (Some(d), Some(p), Some(q), Some(dp), Some(dq), Some(qi)) =
        (&k.d, &k.p, &k.q, &k.dmp1, &k.dmq1, &k.iqmp)
    else {
        err::raise(lib::ASN1, 222); // ASN1_R_ILLEGAL_ZERO_CONTENT
        err::raise(lib::PROV, 256 | (0x3 << 18)); // ERR_R_MALLOC_FAILURE
        return None;
    };
    let mut w = Writer::new();
    w.seq(|s| {
        s.small_uint(0)
            .uint(&k.n)
            .uint(&k.e)
            .uint(d)
            .uint(p)
            .uint(q)
            .uint(dp)
            .uint(dq)
            .uint(qi);
    });
    Some(w.finish())
}

/// `i2d_ECPKParameters`: the curve's OID, or explicit parameters for a
/// custom curve or one read explicitly.
fn encode_ec_params(group: &Group, explicit: bool, w: &mut Writer) {
    if explicit && group.nid != 0 {
        let mut g = group.clone();
        g.nid = 0;
        g.encode_params(w);
    } else {
        group.encode_params(w);
    }
}

/// A point from an EC key's group.
pub fn ec_point(key: &EcKey, buf: &[u8]) -> Option<Point> {
    key.group.decode_point(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junk_is_unsupported() {
        assert!(Pkey::read_private(b"junk", Some(b"")).is_none());
        assert_eq!(err::get_error(), 0x1E08_010C);
        assert_eq!(err::get_error(), 0);
    }

    // EC keys with explicit P-256 parameters (`ecforms.pem`; compressed,
    // hybrid, PKCS#8) re-exported as /usr/bin/php8.5's
    // openssl_pkey_export and openssl_pkey_get_details()["key"] write them
    // (`ecforms.txt`): the public key keeps the form it was read in.
    #[test]
    fn ec_keys_keep_their_point_form() {
        let keys = include_str!("testdata/ecforms.pem");
        let want = include_str!("testdata/ecforms.txt");
        let sections = |t: &'static str| {
            t.split("=== ")
                .filter(|s| !s.is_empty())
                .filter_map(|s| s.split_once('\n'))
                .collect::<Vec<_>>()
        };
        let want = sections(want);
        let keys = sections(keys);
        assert_eq!(keys.len(), 5);
        for ((name, key), (wname, text)) in keys.iter().zip(&want) {
            assert_eq!(name, wname);
            let k = Pkey::read_private(key.as_bytes(), Some(b"")).unwrap();
            let mut got = k.private_pem(None).unwrap();
            got.extend(k.public_pem().unwrap());
            assert_eq!(String::from_utf8(got).unwrap(), *text, "{name}");
        }
    }

    // ossl_ec_group_new_from_ecparameters: explicit parameters equal to a
    // built-in curve but for the seed decode to that curve, with its seed;
    // others keep the form their generator is encoded in.
    #[test]
    fn explicit_parameters_of_a_built_in_curve() {
        let mut der = Writer::new();
        let mut g = Group::by_nid(415).unwrap().as_ref().clone();
        g.nid = 0;
        g.seed = Some(vec![0xaa; 20]);
        g.encode_params(&mut der);
        let der = der.finish();
        let (named, explicit) = ec_group(&Reader::new(&der).any().unwrap()).unwrap();
        assert!(explicit);
        assert_eq!(named.nid, 415);
        assert_eq!(named.seed, Group::by_nid(415).unwrap().seed);
        g.seed = None;
        let mut der = Writer::new();
        g.encode_params(&mut der);
        let der = der.finish();
        let (named, _) = ec_group(&Reader::new(&der).any().unwrap()).unwrap();
        assert_eq!((named.nid, named.seed.as_ref()), (415, None));
        // The generator doubled: a custom curve, its base compressed.
        let two = bn::from_u64(2);
        let g2 = g.mul_generator(&two).unwrap();
        g.gx = g2.x;
        g.gy = g2.y;
        g.form = 2;
        let mut der = Writer::new();
        g.encode_params(&mut der);
        let der = der.finish();
        let (custom, _) = ec_group(&Reader::new(&der).any().unwrap()).unwrap();
        assert_eq!((custom.nid, custom.form), (0, 2));
        let mut again = Writer::new();
        custom.encode_params(&mut again);
        assert_eq!(again.finish(), der);
    }

    #[test]
    fn rsa_pkcs8_roundtrip() {
        let k = rsa::generate(1024).unwrap();
        let p = Pkey::new(Key::Rsa(k));
        let pem = p.private_pem(None).unwrap();
        let q = Pkey::read_private(&pem, Some(b"")).unwrap();
        assert_eq!(q.pkcs8_der(), p.pkcs8_der());
        let pubpem = p.public_pem().unwrap();
        let r = Pkey::read_public(&pubpem).unwrap();
        assert_eq!(r.spki_der(), p.spki_der());
        assert!(Pkey::read_public(&pem).is_none());
        assert_eq!(err::get_error(), 0x1E08_010C);
    }

    #[test]
    fn encrypted_pkcs8_roundtrip() {
        let g = Group::by_nid(415).unwrap();
        let p = Pkey::new(Key::Ec {
            key: EcKey::generate(g).unwrap(),
            explicit: false,
        });
        let c = crate::evp::Cipher::by_name(b"DES-EDE3-CBC").unwrap();
        let pem = p.private_pem(Some((c, b"secret"))).unwrap();
        assert!(pem.starts_with(b"-----BEGIN ENCRYPTED PRIVATE KEY-----\n"));
        let q = Pkey::read_private(&pem, Some(b"secret")).unwrap();
        assert_eq!(q.pkcs8_der(), p.pkcs8_der());
        assert!(Pkey::read_private(&pem, Some(b"wrong")).is_none());
        let mut codes = Vec::new();
        loop {
            let e = err::get_error();
            if e == 0 {
                break;
            }
            codes.push(e);
        }
        assert_eq!(codes, [0x1C80_0064, 0x1180_0074, 0x1C80_0064, 0x1180_0074]);
    }

    // RSASSA-PSS public keys from `openssl genpkey -algorithm RSA-PSS`, as
    // /usr/bin/php8.5 prints them: restricted to SHA-384 with SHA-256
    // MGF1 and 30-byte salts, and to the defaults (an empty SEQUENCE).
    #[test]
    fn pss_restrictions_round_trip() {
        use rsa::PssParams30;
        let cases = [
            (
                "MIHTMEEGCSqGSIb3DQEBCjA0oA8wDQYJYIZIAWUDBAICBQChHDAaBgkqhkiG9w0B\
                 AQgwDQYJYIZIAWUDBAIBBQCiAwIBHgOBjQAwgYkCgYEAwINkk4vmnDH1gjdz83zl\
                 JQMUZ4NmcoaWjmfgkR7Ub2pjcHpL2xniFQNM4zjFWmHytnaAzIuEjYoudoXaIX1/\
                 7VIrYjLRIjU0k/9mbdTC1YjVgPKej9FXFDvXwfYTI8ij15PQC23WQ6qgxck/m3YD\
                 fj3GsQEzXPFSgwMpFDMY8D8CAwEAAQ==",
                PssParams30 {
                    md_nid: 673,
                    mgf1_nid: 672,
                    salt: 30,
                    trailer: 1,
                },
            ),
            (
                "MIGfMA0GCSqGSIb3DQEBCjAAA4GNADCBiQKBgQC8kbYe/Zrg6bf8thct4UEk9y0r\
                 Wqm/78XyD4R2ohNrGpgm+F9vkT2bzke0YvnHEUDZowMUJCfZhs+yN8J8HmQJeTdf\
                 gv3ZxcEaiIBYfvHbZvVUGfKd5hf9z9DefztSCVLOjbgd5rdNHsEq5CsxDyueFoHW\
                 LY+i+qBETrQi9onoOQIDAQAB",
                PssParams30 {
                    md_nid: 64,
                    mgf1_nid: 64,
                    salt: 20,
                    trailer: 1,
                },
            ),
        ];
        for (b64, want) in cases {
            let s: String = b64.split_whitespace().collect();
            let der = pem::decode_base64(s.as_bytes()).expect("base64");
            let k = Pkey::from_spki(&der).expect("RSA-PSS key");
            assert_eq!(k.id(), id::RSA_PSS);
            let Key::Rsa(r) = k.key() else {
                panic!("not RSA")
            };
            assert_eq!(r.pss_restrictions(), Some(want));
            assert_eq!(k.spki_der().as_deref(), Some(&der[..]));
        }
    }
}
