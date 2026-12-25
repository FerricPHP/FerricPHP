// Derived from OpenSSL 3.0.13 crypto/x509/x_all.c, crypto/asn1/a_verify.c,
// crypto/x509/x509_cmp.c, crypto/x509/x_pubkey.c, crypto/evp/p_lib.c,
// crypto/evp/keymgmt_lib.c, crypto/rsa/rsa_ameth.c, crypto/asn1/x_algor.c,
// crypto/ec/ec_lib.c, crypto/ffc/ffc_params.c, crypto/objects/obj_xref.c,
// crypto/objects/obj_xref.h, crypto/core_namemap.c and the match functions of
// providers/implementations/keymgmt/rsa_kmgmt.c, dsa_kmgmt.c, dh_kmgmt.c,
// ec_kmgmt.c and ecx_kmgmt.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `X509_verify`, `X509_check_private_key` and the `EVP_PKEY_eq` they use.

use std::cmp::Ordering;

use super::{nid2sn, obj2nid, Cert, Int};
use crate::evp::digest::{Md, MdAlg};
use crate::pk::asn1::Reader;
use crate::pk::err::{self, lib};
use crate::pk::{bn, ec, Key, Pkey};

/// `sigoid_srt`: signature NID, digest NID (0 for none), key NID.
const SIGOID: &[(i32, i32, i32)] = &[
    (7, 3, 6),          // RSA-MD2
    (8, 4, 6),          // RSA-MD5
    (42, 41, 6),        // RSA-SHA
    (65, 64, 6),        // RSA-SHA1
    (66, 41, 116),      // DSA-SHA
    (70, 64, 67),       // DSA-SHA1-old
    (96, 95, 6),        // RSA-MDC2
    (104, 4, 19),       // RSA-NP-MD5
    (113, 64, 116),     // DSA-SHA1
    (115, 64, 19),      // RSA-SHA1-2
    (119, 117, 6),      // RSA-RIPEMD160
    (396, 257, 6),      // RSA-MD4
    (416, 64, 408),     // ecdsa-with-SHA1
    (668, 672, 6),      // RSA-SHA256
    (669, 673, 6),      // RSA-SHA384
    (670, 674, 6),      // RSA-SHA512
    (671, 675, 6),      // RSA-SHA224
    (791, 0, 408),      // ecdsa-with-Recommended
    (792, 0, 408),      // ecdsa-with-Specified
    (793, 675, 408),    // ecdsa-with-SHA224
    (794, 672, 408),    // ecdsa-with-SHA256
    (795, 673, 408),    // ecdsa-with-SHA384
    (796, 674, 408),    // ecdsa-with-SHA512
    (802, 675, 116),    // dsa_with_SHA224
    (803, 672, 116),    // dsa_with_SHA256
    (807, 809, 811),    // id-GostR3411-94-with-GostR3410-2001
    (808, 809, 812),    // id-GostR3411-94-with-GostR3410-94
    (852, 809, 850),    // id-GostR3411-94-with-GostR3410-94-cc
    (853, 809, 851),    // id-GostR3411-94-with-GostR3410-2001-cc
    (912, 0, 912),      // RSASSA-PSS
    (936, 64, 946),     // dhSinglePass-stdDH-sha1kdf-scheme
    (937, 675, 946),    // dhSinglePass-stdDH-sha224kdf-scheme
    (938, 672, 946),    // dhSinglePass-stdDH-sha256kdf-scheme
    (939, 673, 946),    // dhSinglePass-stdDH-sha384kdf-scheme
    (940, 674, 946),    // dhSinglePass-stdDH-sha512kdf-scheme
    (941, 64, 947),     // dhSinglePass-cofactorDH-sha1kdf-scheme
    (942, 675, 947),    // dhSinglePass-cofactorDH-sha224kdf-scheme
    (943, 672, 947),    // dhSinglePass-cofactorDH-sha256kdf-scheme
    (944, 673, 947),    // dhSinglePass-cofactorDH-sha384kdf-scheme
    (945, 674, 947),    // dhSinglePass-cofactorDH-sha512kdf-scheme
    (985, 982, 979),    // id-tc26-signwithdigest-gost3410-2012-256
    (986, 983, 980),    // id-tc26-signwithdigest-gost3410-2012-512
    (1087, 0, 1087),    // ED25519
    (1088, 0, 1088),    // ED448
    (1116, 1096, 6),    // id-rsassa-pkcs1-v1_5-with-sha3-224
    (1117, 1097, 6),    // id-rsassa-pkcs1-v1_5-with-sha3-256
    (1118, 1098, 6),    // id-rsassa-pkcs1-v1_5-with-sha3-384
    (1119, 1099, 6),    // id-rsassa-pkcs1-v1_5-with-sha3-512
    (1204, 1143, 1172), // SM2-SM3
];

const NID_RSA_PSS: i32 = 912;
const NID_SM2: i32 = 1172;
const NID_MGF1: i32 = 911;

const ASN1_R_INVALID_BIT_STRING_BITS_LEFT: u32 = 220;
const ASN1_R_UNKNOWN_DIGEST: u32 = 229;
const ASN1_R_UNKNOWN_MESSAGE_DIGEST_ALGORITHM: u32 = 161;
const ASN1_R_UNKNOWN_SIGNATURE_ALGORITHM: u32 = 199;
const ASN1_R_WRONG_PUBLIC_KEY_TYPE: u32 = 200;
const RSA_R_INVALID_PSS_PARAMETERS: u32 = 149;
const RSA_R_INVALID_SALT_LENGTH: u32 = 150;
const RSA_R_INVALID_TRAILER: u32 = 139;
const X509_R_KEY_TYPE_MISMATCH: u32 = 115;
const X509_R_KEY_VALUES_MISMATCH: u32 = 116;
const X509_R_UNKNOWN_KEY_TYPE: u32 = 117;
const X509_R_UNABLE_TO_GET_CERTS_PUBLIC_KEY: u32 = 108;
const EVP_R_DECODE_ERROR: u32 = 114;
const EVP_R_DIFFERENT_KEY_TYPES: u32 = 101;
const R_EVP_LIB: u32 = 6 | err::COMMON;

/// `OBJ_find_sigid_algs`: the digest and key NIDs of a signature NID.
pub fn find_sigid_algs(sig: i32) -> Option<(i32, i32)> {
    if sig == 0 {
        return None;
    }
    SIGOID
        .iter()
        .find(|t| t.0 == sig)
        .map(|&(_, md, pk)| (md, pk))
}

/// The key type a provider gives the key: libcrypto's decoders make an EC
/// key on the SM2 curve an SM2 key.
pub fn key_type(k: &Pkey) -> i32 {
    match k.key() {
        Key::Ec { key, .. } if key.group.nid == NID_SM2 => NID_SM2,
        _ => k.id(),
    }
}

/// `EVP_PKEY_is_a(pkey, OBJ_nid2sn(nid))` for a key of type `ty`: the
/// keymgmt's names, with the aliases the namemap takes from the legacy
/// ASN.1 methods (`RSA` for rsaEncryption, `DSA-old` for DSA).
pub fn is_a(ty: i32, nid: i32) -> bool {
    match nid {
        6 | 19 => ty == 6,
        116 | 67 | 66 | 113 | 70 => ty == 116,
        0 => false,
        _ => ty == nid,
    }
}

/// `check_sig_alg_match(pkey, subject) == X509_V_OK` for the key `spki`
/// encodes and the certificate's inner signature algorithm.
pub fn sig_alg_matches(spki: &[u8], sig_nid: i32) -> bool {
    let mark = err::set_mark();
    let key = Pkey::from_spki(spki);
    err::pop_to_mark(mark);
    let Some(key) = key else {
        return false;
    };
    let Some((_, pk)) = find_sigid_algs(sig_nid) else {
        return false;
    };
    let ty = key_type(&key);
    is_a(ty, pk) || (ty == 6 && pk == NID_RSA_PSS)
}

/// `X509_get0_pubkey`: the certificate's key, decoded as `d2i_X509`
/// decodes it (its errors dropped), or `EVP_R_DECODE_ERROR`.
pub fn get0_pubkey(c: &Cert) -> Option<Pkey> {
    let mark = err::set_mark();
    let key = Pkey::from_spki(&c.spki);
    err::pop_to_mark(mark);
    if key.is_none() {
        err::raise(lib::EVP, EVP_R_DECODE_ERROR);
    }
    key
}

fn bn_eq(a: &bn::Bn, b: &bn::Bn) -> bool {
    bn::cmp(a, b) == Ordering::Equal
}

/// The keypair half of a provider's `match`: the public keys if both have
/// one, else the private keys if both have one; neither is a mismatch.
fn keypair_match(
    pub1: Option<&bn::Bn>,
    pub2: Option<&bn::Bn>,
    priv1: Option<&bn::Bn>,
    priv2: Option<&bn::Bn>,
) -> bool {
    match (pub1, pub2, priv1, priv2) {
        (Some(a), Some(b), _, _) | (_, _, Some(a), Some(b)) => bn_eq(a, b),
        _ => false,
    }
}

/// `EC_GROUP_cmp(a, b) == 0`.
fn group_eq(a: &ec::Group, b: &ec::Group) -> bool {
    if a.nid != 0 && b.nid != 0 && a.nid != b.nid {
        return false;
    }
    if !bn_eq(&a.p, &b.p) || !bn_eq(&a.a, &b.a) || !bn_eq(&a.b, &b.b) {
        return false;
    }
    if !bn_eq(&a.gx, &b.gx) || !bn_eq(&a.gy, &b.gy) || !bn_eq(&a.order, &b.order) {
        return false;
    }
    match (&a.cofactor, &b.cofactor) {
        (Some(x), Some(y)) if !bn::is_zero(x) && !bn::is_zero(y) => bn_eq(x, y),
        _ => true,
    }
}

/// `EVP_PKEY_eq(a, b)`: 1 for the same key, 0 for different keys, -1 for
/// keys of different types (`EVP_R_DIFFERENT_KEY_TYPES` raised).
///
/// `a` is a certificate's key and `b` one PHP read. libcrypto reads an SM2
/// private key as a legacy key, and a legacy key of another type is told
/// apart by its NID, without the error.
pub fn pkey_eq(a: &Pkey, b: &Pkey) -> i32 {
    if key_type(a) != key_type(b) {
        if key_type(b) != NID_SM2 {
            err::raise(lib::EVP, EVP_R_DIFFERENT_KEY_TYPES);
        }
        return -1;
    }
    // SELECT_PARAMETERS, plus the public key when both have one, else the
    // key pair: either way each match function compares the public keys
    // first.
    let ok = match (a.key(), b.key()) {
        (Key::Rsa(x), Key::Rsa(y)) => bn_eq(&x.e, &y.e) && bn_eq(&x.n, &y.n),
        (Key::Dsa(x), Key::Dsa(y)) | (Key::Dh { key: x, .. }, Key::Dh { key: y, .. }) => {
            keypair_match(
                x.pub_key.as_ref(),
                y.pub_key.as_ref(),
                x.priv_key.as_ref(),
                y.priv_key.as_ref(),
            ) && bn_eq(&x.params.p, &y.params.p)
                && bn_eq(&x.params.g, &y.params.g)
        }
        (Key::Ec { key: x, .. }, Key::Ec { key: y, .. }) => {
            group_eq(&x.group, &y.group)
                && match (&x.pub_key, &y.pub_key) {
                    (Some(p), Some(q)) => bn_eq(&p.x, &q.x) && bn_eq(&p.y, &q.y),
                    _ => keypair_match(None, None, x.priv_key.as_ref(), y.priv_key.as_ref()),
                }
        }
        (Key::Ecx(x), Key::Ecx(y)) => x.kind == y.kind && x.pub_key == y.pub_key,
        _ => return -2,
    };
    i32::from(ok)
}

/// `X509_check_private_key(x, k)`.
pub fn check_private_key(c: &Cert, k: &Pkey) -> bool {
    let Some(xk) = get0_pubkey(c) else {
        err::raise(lib::X509, X509_R_UNABLE_TO_GET_CERTS_PUBLIC_KEY);
        return false;
    };
    let ret = pkey_eq(&xk, k);
    match ret {
        0 => err::raise(lib::X509, X509_R_KEY_VALUES_MISMATCH),
        -1 => err::raise(lib::X509, X509_R_KEY_TYPE_MISMATCH),
        -2 => err::raise(lib::X509, X509_R_UNKNOWN_KEY_TYPE),
        _ => {}
    }
    ret > 0
}

/// `EVP_get_digestbynid`.
fn digest_by_nid(nid: i32) -> Option<Md> {
    Md::get_digestbyname(&nid2sn(nid)?)
}

/// `ossl_x509_algor_get_md`: SHA-1 for an absent algorithm.
fn algor_get_md(alg: Option<&[u8]>) -> Option<Md> {
    let Some(alg) = alg else {
        return Some(Md::Provided(MdAlg::Sha1));
    };
    let md = Reader::new(alg)
        .sequence()
        .and_then(|mut s| s.oid().map(obj2nid))
        .ok()
        .and_then(digest_by_nid);
    if md.is_none() {
        err::raise(lib::ASN1, ASN1_R_UNKNOWN_DIGEST);
    }
    md
}

/// The parameters of an RSASSA-PSS signature algorithm.
struct PssParams {
    md: Md,
    mgf1: Md,
    salt: i32,
}

/// `ossl_rsa_pss_decode` + `ossl_rsa_pss_get_param`, raising what they
/// raise; `None` once `RSA_R_INVALID_PSS_PARAMETERS` is due.
fn pss_params(params: Option<&[u8]>) -> Option<PssParams> {
    // ASN1_TYPE_unpack_sequence: no parameters, or not a SEQUENCE, is NULL.
    let p = params?;
    let mut top = Reader::new(p);
    let seq = top.any().ok()?;
    if seq.tag != 0x30 {
        return None;
    }
    let mut s = Reader::new(seq.value);
    let mut field = |n: u8| -> Result<Option<&[u8]>, ()> {
        match s.context(n) {
            Ok(Some(mut r)) => {
                let raw = r.rest();
                r.any().map_err(|_| ())?;
                Ok(Some(raw))
            }
            Ok(None) => Ok(None),
            Err(e) => {
                err::asn1_decode_failed(e);
                Err(())
            }
        }
    };
    let hash = field(0).ok()?;
    let mask = field(1).ok()?;
    let salt = field(2).ok()?;
    let trailer = field(3).ok()?;
    let int_of = |der: &[u8]| -> Option<i64> {
        let t = Reader::new(der).expect(0x02).ok()?;
        Some(Int::from_content(t.value).get())
    };
    // ossl_x509_algor_mgf1_decode: an MGF1 algorithm whose parameters are
    // an AlgorithmIdentifier.
    let mask_hash = match mask {
        None => None,
        Some(m) => {
            let mut r = Reader::new(m).sequence().ok()?;
            if obj2nid(r.oid().ok()?) != NID_MGF1 || r.is_empty() {
                return None;
            }
            let inner = r.any().ok()?;
            if inner.tag != 0x30 {
                return None;
            }
            Some(inner.raw)
        }
    };
    let md = algor_get_md(hash)?;
    let mgf1 = algor_get_md(mask_hash)?;
    let salt = match salt {
        Some(d) => int_of(d)?,
        None => 20,
    };
    let trailer = match trailer {
        Some(d) => int_of(d)?,
        None => 1,
    };
    // rsa_pss_verify_param.
    if salt < 0 {
        err::raise(lib::RSA, RSA_R_INVALID_SALT_LENGTH);
        return None;
    }
    if trailer != 1 {
        err::raise(lib::RSA, RSA_R_INVALID_TRAILER);
        return None;
    }
    Some(PssParams {
        md,
        mgf1,
        salt: i32::try_from(salt).unwrap_or(i32::MAX),
    })
}

/// `X509_verify(x, pkey)` for a key held here: 1, 0 or -1. `None` for a
/// key libcrypto must check (SM2, whose signatures are not ported).
pub fn x509_verify(c: &Cert, k: &Pkey) -> Option<i32> {
    // X509_ALGOR_cmp of the outer and inner algorithms.
    if c.sig_alg != c.tbs_sig_alg {
        return Some(0);
    }
    item_verify(&c.sig_alg, c.sig_unused, &c.signature, &c.tbs, k)
}

/// `ASN1_item_verify_ctx`: the signature `sig` (with `sig_unused` unused
/// bits) by algorithm `sig_alg` over the encoding `tbs`, checked with `k`.
/// 1, 0 or -1 with the errors raised; `None` for an SM2 key, which is not
/// ported.
pub fn item_verify(
    sig_alg: &(Vec<u8>, Option<Vec<u8>>),
    sig_unused: u8,
    sig: &[u8],
    tbs: &[u8],
    k: &Pkey,
) -> Option<i32> {
    if sig_unused & 7 != 0 {
        err::raise(lib::ASN1, ASN1_R_INVALID_BIT_STRING_BITS_LEFT);
        return Some(-1);
    }
    let Some((mdnid, pknid)) = find_sigid_algs(obj2nid(&sig_alg.0)) else {
        err::raise(lib::ASN1, ASN1_R_UNKNOWN_SIGNATURE_ALGORITHM);
        return Some(-1);
    };
    let ty = key_type(k);
    if ty == NID_SM2 {
        return None;
    }
    let (md, pss) = if mdnid == 0 && pknid == NID_RSA_PSS {
        if ty != 6 && ty != NID_RSA_PSS {
            err::raise(lib::ASN1, ASN1_R_WRONG_PUBLIC_KEY_TYPE);
            return Some(-1);
        }
        let Some(p) = pss_params(sig_alg.1.as_deref()) else {
            err::raise(lib::RSA, RSA_R_INVALID_PSS_PARAMETERS);
            err::raise(lib::ASN1, err::R_INTERNAL_ERROR);
            return Some(-1);
        };
        let Some(md) = crate::asym::sign_init(Some(p.md), k) else {
            err::raise(lib::ASN1, err::R_INTERNAL_ERROR);
            return Some(-1);
        };
        // EVP_PKEY_CTX_set_rsa_pss_saltlen and _set_rsa_mgf1_md, which a
        // restricted key holds to its own.
        let restricted = match k.key() {
            Key::Rsa(r) => r.pss_restrictions(),
            _ => None,
        };
        if restricted.is_some_and(|r| p.salt < r.salt) {
            err::raise(lib::PROV, crate::asym::PROV_R_PSS_SALTLEN_TOO_SMALL);
            err::raise(lib::ASN1, err::R_INTERNAL_ERROR);
            return Some(-1);
        }
        let Some(mgf1) = crate::asym::setup_mgf1_md(p.mgf1) else {
            err::raise(lib::ASN1, err::R_INTERNAL_ERROR);
            return Some(-1);
        };
        if restricted.is_some_and(|r| digest_by_nid(r.mgf1_nid) != Some(Md::Provided(mgf1))) {
            err::raise(lib::PROV, crate::asym::PROV_R_DIGEST_NOT_ALLOWED);
            err::raise(lib::ASN1, err::R_INTERNAL_ERROR);
            return Some(-1);
        }
        (md, Some((mgf1, p.salt)))
    } else {
        if !is_a(ty, pknid) {
            err::raise(lib::ASN1, ASN1_R_WRONG_PUBLIC_KEY_TYPE);
            return Some(-1);
        }
        let md = if mdnid == 0 {
            None
        } else {
            let Some(md) = digest_by_nid(mdnid) else {
                err::raise(lib::ASN1, ASN1_R_UNKNOWN_MESSAGE_DIGEST_ALGORITHM);
                return Some(-1);
            };
            Some(md)
        };
        let Some(md) = crate::asym::sign_init(md, k) else {
            err::raise(lib::ASN1, R_EVP_LIB);
            return Some(0);
        };
        (md, None)
    };
    let ret = match pss {
        Some((mgf1, salt)) => crate::asym::verify_pss_mgf1(md, mgf1, k, sig, tbs, salt),
        None => crate::asym::digest_verify(md, k, sig, tbs, None),
    };
    if ret <= 0 {
        err::raise(lib::ASN1, R_EVP_LIB);
        return Some(ret);
    }
    Some(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pk::pem::decode_base64;

    /// A self-signed Ed25519 certificate made by `openssl req -x509`.
    const ED_CERT: &str = "MIIBLDCB36ADAgECAhRLj89NpHrSagx29qC9Gl2E6z/oXDAFBgMrZXAwDDEKMAgG\
        A1UEAwwBdDAeFw0yNjEyMjUxNTE5NDNaFw0yNzAxMjQxNTE5NDNaMAwxCjAIBgNV\
        BAMMAXQwKjAFBgMrZXADIQAK7904b8ifOMrFtXS1ZPBPlX5/C8EDw2AYmuD2fbnD\
        QqNTMFEwHQYDVR0OBBYEFGIrKUTy3mn/FanBqZm/ECpN8BEPMB8GA1UdIwQYMBaA\
        FGIrKUTy3mn/FanBqZm/ECpN8BEPMA8GA1UdEwEB/wQFMAMBAf8wBQYDK2VwA0EA\
        VuUkg9lCBEbzulu+ia10a1srSW7k2nekR4ns0J02eE/hmicXxgoYh29H+fRX7kYZ\
        DyayTicvAMy6YEdY8KfVAg==";
    const ED_KEY: &str = "MC4CAQAwBQYDK2VwBCIEIM8Y3yto4f72EUWc1gfgb+5DL00htd02oThmUXE+nFkl";
    const EC_KEY: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg1b90sFXKXxrLYW1C\
        y0xYPNtgr2kEr9eyZdJOtqc5ysehRANCAATzqewD41HnqHWBFRhWFqCEzQWWX+7n\
        rlXMMn0Ka0S7XGoY4Rn9sRShKXYgszmqqGw77xuCYewjuX0pkaceCVNO";

    fn b64(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        decode_base64(s.as_bytes()).expect("base64")
    }

    fn drain() -> Vec<u64> {
        let mut v = Vec::new();
        loop {
            let e = err::get_error();
            if e == 0 {
                return v;
            }
            v.push(e);
        }
    }

    fn pack(lib: u32, reason: u32) -> u64 {
        (u64::from(lib) << 23) | u64::from(reason)
    }

    #[test]
    fn sigid_table_and_key_names() {
        assert_eq!(find_sigid_algs(668), Some((672, 6)));
        assert_eq!(find_sigid_algs(1087), Some((0, 1087)));
        assert_eq!(find_sigid_algs(6), None);
        assert_eq!(find_sigid_algs(0), None);
        assert!(is_a(6, 19) && is_a(116, 67) && is_a(408, 408));
        assert!(!is_a(408, 1172) && !is_a(6, 912) && !is_a(912, 6));
    }

    // Values from /usr/bin/php8.5: openssl_x509_check_private_key and
    // openssl_x509_verify, with the errors they leave queued.
    #[test]
    fn verify_and_check_as_libcrypto() {
        drain();
        let cert = Cert::decode(&b64(ED_CERT)).expect("cert");
        let ed = Pkey::from_pkcs8(&b64(ED_KEY)).expect("ed key");
        let ec = Pkey::from_pkcs8(&b64(EC_KEY)).expect("ec key");
        assert!(check_private_key(&cert, &ed));
        assert_eq!(x509_verify(&cert, &ed), Some(1));
        assert_eq!(drain(), Vec::<u64>::new());

        assert!(!check_private_key(&cert, &ec));
        assert_eq!(drain(), [pack(lib::EVP, 101), pack(lib::X509, 115)]);
        assert_eq!(x509_verify(&cert, &ec), Some(-1));
        assert_eq!(drain(), [pack(lib::ASN1, 200)]);

        let mut bad = cert.clone();
        bad.sig_alg.0 = vec![0x2b, 0x65, 0x71]; // Ed448 outside, Ed25519 inside
        assert_eq!(x509_verify(&bad, &ed), Some(0));
        assert_eq!(drain(), Vec::<u64>::new());

        let mut bad = cert.clone();
        bad.signature[0] ^= 1;
        assert_eq!(x509_verify(&bad, &ed), Some(0));
        assert_eq!(drain().last(), Some(&pack(lib::ASN1, R_EVP_LIB)));

        let mut bad = cert;
        bad.sig_unused = 1;
        assert_eq!(x509_verify(&bad, &ed), Some(-1));
        assert_eq!(drain(), [pack(lib::ASN1, 220)]);
    }
}
