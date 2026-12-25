// Derived from OpenSSL 3.0.13 crypto/x509/v3_purp.c and
// crypto/objects/obj_xref.h.
//   Copyright 1999-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `X509_check_purpose`: the extension flags `ossl_x509v3_cache_extensions`
//! derives once per certificate, and the nine standard purpose checks.

use std::cell::Cell;

use super::ext::{self, GenName};
use super::{nid2sn, obj2nid, Cert};
use crate::pk::err::{self, lib};

const EXFLAG_BCONS: u32 = 0x1;
const EXFLAG_KUSAGE: u32 = 0x2;
const EXFLAG_XKUSAGE: u32 = 0x4;
const EXFLAG_NSCERT: u32 = 0x8;
const EXFLAG_CA: u32 = 0x10;
const EXFLAG_SI: u32 = 0x20;
const EXFLAG_V1: u32 = 0x40;
const EXFLAG_INVALID: u32 = 0x80;
const EXFLAG_SS: u32 = 0x2000;

const KU_DIGITAL_SIGNATURE: u32 = 0x0080;
const KU_NON_REPUDIATION: u32 = 0x0040;
const KU_KEY_ENCIPHERMENT: u32 = 0x0020;
const KU_KEY_AGREEMENT: u32 = 0x0008;
const KU_KEY_CERT_SIGN: u32 = 0x0004;
const KU_CRL_SIGN: u32 = 0x0002;

const NS_SSL_CLIENT: u32 = 0x80;
const NS_SSL_SERVER: u32 = 0x40;
const NS_SMIME: u32 = 0x20;
const NS_SSL_CA: u32 = 0x04;
const NS_SMIME_CA: u32 = 0x02;
const NS_ANY_CA: u32 = NS_SSL_CA | NS_SMIME_CA | 0x01;

const XKU_SSL_SERVER: u32 = 0x1;
const XKU_SSL_CLIENT: u32 = 0x2;
const XKU_SMIME: u32 = 0x4;
const XKU_CODE_SIGN: u32 = 0x8;
const XKU_SGC: u32 = 0x10;
const XKU_OCSP_SIGN: u32 = 0x20;
const XKU_TIMESTAMP: u32 = 0x40;
const XKU_DVCS: u32 = 0x80;
const XKU_ANYEKU: u32 = 0x100;

const X509V3_R_INVALID_CERTIFICATE: u32 = 158;

/// The standard purposes: id, name, short name.
pub const PURPOSES: [(i32, &str, &str); 9] = [
    (1, "SSL client", "sslclient"),
    (2, "SSL server", "sslserver"),
    (3, "Netscape SSL server", "nssslserver"),
    (4, "S/MIME signing", "smimesign"),
    (5, "S/MIME encryption", "smimeencrypt"),
    (6, "CRL signing", "crlsign"),
    (7, "Any Purpose", "any"),
    (8, "OCSP helper", "ocsphelper"),
    (9, "Time Stamp signing", "timestampsign"),
];

/// What `ossl_x509v3_cache_extensions` records.
#[derive(Debug, Clone, Copy, Default)]
pub struct Flags {
    ex: u32,
    kusage: u32,
    xkusage: u32,
    nscert: u32,
}

/// The cache an `X509` keeps: computed on the first purpose check, which
/// alone raises `X509V3_R_INVALID_CERTIFICATE`.
#[derive(Debug, Default)]
pub struct Cache(Cell<Option<Flags>>);

/// `OBJ_find_sigid_algs`' key type, as the names `EVP_PKEY_is_a` accepts.
fn sig_key_names(sig_nid: i32) -> Option<&'static [&'static str]> {
    const RSA: &[&str] = &["rsaEncryption", "RSA"];
    const TABLE: &[(&str, &[&str])] = &[
        ("RSA-MD2", RSA),
        ("RSA-MD5", RSA),
        ("RSA-SHA", RSA),
        ("RSA-SHA1", RSA),
        ("DSA-SHA", &["DSA"]),
        ("DSA-SHA1-old", &[]),
        ("RSA-MDC2", RSA),
        ("RSA-NP-MD5", RSA),
        ("DSA-SHA1", &["DSA"]),
        ("RSA-SHA1-2", RSA),
        ("RSA-RIPEMD160", RSA),
        ("RSA-MD4", RSA),
        ("ecdsa-with-SHA1", &["EC"]),
        ("RSA-SHA256", RSA),
        ("RSA-SHA384", RSA),
        ("RSA-SHA512", RSA),
        ("RSA-SHA224", RSA),
        ("ecdsa-with-Recommended", &["EC"]),
        ("ecdsa-with-Specified", &["EC"]),
        ("ecdsa-with-SHA224", &["EC"]),
        ("ecdsa-with-SHA256", &["EC"]),
        ("ecdsa-with-SHA384", &["EC"]),
        ("ecdsa-with-SHA512", &["EC"]),
        ("dsa_with_SHA224", &["DSA"]),
        ("dsa_with_SHA256", &["DSA"]),
        ("RSASSA-PSS", &["RSA-PSS", "RSA"]),
        ("ED25519", &["ED25519"]),
        ("ED448", &["ED448"]),
        ("RSA-SHA3-224", RSA),
        ("RSA-SHA3-256", RSA),
        ("RSA-SHA3-384", RSA),
        ("RSA-SHA3-512", RSA),
        ("SM2-SM3", &["SM2"]),
    ];
    let sn = nid2sn(sig_nid)?;
    TABLE.iter().find(|(s, _)| *s == sn).map(|(_, k)| *k)
}

/// The key type names of a public key (`EVP_PKEY_is_a`).
fn key_names(der: &[u8]) -> Option<&'static str> {
    let k = crate::pk::Pkey::from_spki(der)?;
    Some(match k.id() {
        6 => "RSA",
        912 => "RSA-PSS",
        116 => "DSA",
        408 => "EC",
        1172 => "SM2",
        1087 => "ED25519",
        1088 => "ED448",
        _ => "",
    })
}

/// `check_sig_alg_match(X509_get0_pubkey(x), x) == X509_V_OK`.
fn sig_alg_matches(x: &Cert) -> bool {
    let Some(have) = key_names(&x.spki) else {
        return false;
    };
    sig_key_names(x.signature_nid()).is_some_and(|names| names.contains(&have))
}

/// `X509_check_akid(x, akid) == X509_V_OK`.
fn akid_matches(x: &Cert, akid: Option<&ext::AuthorityKeyId>, skid: Option<&[u8]>) -> bool {
    let Some(a) = akid else {
        return true;
    };
    if let (Some(k), Some(s)) = (&a.keyid, skid) {
        if k.as_slice() != s {
            return false;
        }
    }
    if let Some(serial) = &a.serial {
        let akid_serial = super::Int::from_content(serial);
        // ASN1_INTEGER_cmp over the stored magnitude (the [2] contents are
        // kept as an INTEGER's).
        if x.serial.cmp_int(&akid_serial).is_ne() {
            return false;
        }
    }
    if let Some(gens) = &a.issuer {
        if let Some(GenName::Dir(n)) = gens.iter().find(|g| matches!(g, GenName::Dir(_))) {
            if n.cmp_name(&x.issuer).is_ne() {
                return false;
            }
        }
    }
    true
}

/// `X509_get_ext_d2i` for one decoder: `Ok(None)` when absent,
/// `Err` (`EXFLAG_INVALID`) when repeated or malformed.
fn ext_d2i<T>(
    x: &Cert,
    nid: i32,
    f: impl Fn(&[u8]) -> Option<T>,
) -> Result<Option<T>, super::Duplicate> {
    match x.ext_by_nid(nid)? {
        None => Ok(None),
        Some(e) => f(&e.value).map(Some).ok_or(super::Duplicate),
    }
}

fn compute(x: &Cert) -> Flags {
    let mut f = Flags::default();
    let mark = err::set_mark();
    if x.version == 0 {
        f.ex |= EXFLAG_V1;
    }
    match ext_d2i(x, ext::NID_BASIC_CONSTRAINTS, ext::basic_constraints) {
        Ok(Some((ca, pathlen))) => {
            if ca {
                f.ex |= EXFLAG_CA;
            }
            if pathlen.is_some_and(|p| p.neg) {
                f.ex |= EXFLAG_INVALID;
            }
            f.ex |= EXFLAG_BCONS;
        }
        Ok(None) => {}
        Err(_) => f.ex |= EXFLAG_INVALID,
    }
    // proxyCertInfo (663): only its presence and well-formedness matter
    // here; a CA, or alternative names, make it invalid.
    match x.ext_by_nid(663) {
        Ok(Some(_)) => {
            let alt = x
                .ext_by_nid(ext::NID_SUBJECT_ALT_NAME)
                .ok()
                .flatten()
                .is_some()
                || x.ext_by_nid(ext::NID_ISSUER_ALT_NAME)
                    .ok()
                    .flatten()
                    .is_some();
            if f.ex & EXFLAG_CA != 0 || alt {
                f.ex |= EXFLAG_INVALID;
            }
        }
        Ok(None) => {}
        Err(_) => f.ex |= EXFLAG_INVALID,
    }
    match ext_d2i(x, ext::NID_KEY_USAGE, ext::bit_string) {
        Ok(Some(b)) => {
            f.kusage =
                b.first().map_or(0, |&v| u32::from(v)) | b.get(1).map_or(0, |&v| u32::from(v) << 8);
            f.ex |= EXFLAG_KUSAGE;
            if f.kusage == 0 {
                f.ex |= EXFLAG_INVALID;
            }
        }
        Ok(None) => {}
        Err(_) => f.ex |= EXFLAG_INVALID,
    }
    match ext_d2i(x, ext::NID_EXT_KEY_USAGE, ext::ext_key_usage) {
        Ok(Some(oids)) => {
            f.ex |= EXFLAG_XKUSAGE;
            for o in &oids {
                f.xkusage |= match obj2nid(o) {
                    129 => XKU_SSL_SERVER,
                    130 => XKU_SSL_CLIENT,
                    132 => XKU_SMIME,
                    131 => XKU_CODE_SIGN,
                    137 | 139 => XKU_SGC,
                    180 => XKU_OCSP_SIGN,
                    133 => XKU_TIMESTAMP,
                    297 => XKU_DVCS,
                    910 => XKU_ANYEKU,
                    _ => 0,
                };
            }
        }
        Ok(None) => {}
        Err(_) => f.ex |= EXFLAG_INVALID,
    }
    match ext_d2i(x, ext::NID_NETSCAPE_CERT_TYPE, ext::bit_string) {
        Ok(Some(b)) => {
            f.nscert = b.first().map_or(0, |&v| u32::from(v));
            f.ex |= EXFLAG_NSCERT;
        }
        Ok(None) => {}
        Err(_) => f.ex |= EXFLAG_INVALID,
    }
    let skid = ext_d2i(x, ext::NID_SUBJECT_KEY_IDENTIFIER, ext::octet_string);
    let akid = ext_d2i(x, ext::NID_AUTHORITY_KEY_IDENTIFIER, ext::authority_key_id);
    if skid.is_err() || akid.is_err() {
        f.ex |= EXFLAG_INVALID;
    }
    if x.subject.cmp_name(&x.issuer).is_eq() {
        f.ex |= EXFLAG_SI;
        let skid = skid.as_ref().ok().and_then(|s| s.as_deref());
        let akid = akid.as_ref().ok().and_then(Option::as_ref);
        if akid_matches(x, akid, skid) && sig_alg_matches(x) {
            f.ex |= EXFLAG_SS;
        }
    }
    if ext_d2i(x, ext::NID_SUBJECT_ALT_NAME, ext::general_names).is_err() {
        f.ex |= EXFLAG_INVALID;
    }
    // name constraints (666) and the RFC 3779 blocks (290, 291) are only
    // checked for being single.
    for nid in [666, 290, 291] {
        if x.ext_by_nid(nid).is_err() {
            f.ex |= EXFLAG_INVALID;
        }
    }
    // setup_crldp: each point needs a name or a CRL issuer.
    match ext_d2i(x, ext::NID_CRL_DISTRIBUTION_POINTS, ext::crl_dist_points) {
        Ok(Some(points)) => {
            if points
                .iter()
                .any(|p| p.name.is_none() && p.crl_issuer.as_ref().is_none_or(Vec::is_empty))
            {
                f.ex |= EXFLAG_INVALID;
            }
        }
        Ok(None) => {}
        Err(_) => f.ex |= EXFLAG_INVALID,
    }
    err::pop_to_mark(mark);
    if f.ex & EXFLAG_INVALID != 0 {
        err::raise(lib::X509V3, X509V3_R_INVALID_CERTIFICATE);
    }
    f
}

impl Flags {
    fn ku_reject(&self, usage: u32) -> bool {
        self.ex & EXFLAG_KUSAGE != 0 && self.kusage & usage == 0
    }

    fn xku_reject(&self, usage: u32) -> bool {
        self.ex & EXFLAG_XKUSAGE != 0 && self.xkusage & usage == 0
    }

    fn ns_reject(&self, usage: u32) -> bool {
        self.ex & EXFLAG_NSCERT != 0 && self.nscert & usage == 0
    }

    fn check_ca(&self) -> i32 {
        if self.ku_reject(KU_KEY_CERT_SIGN) {
            return 0;
        }
        if self.ex & EXFLAG_BCONS != 0 {
            i32::from(self.ex & EXFLAG_CA != 0)
        } else if self.ex & (EXFLAG_V1 | EXFLAG_SS) == EXFLAG_V1 | EXFLAG_SS {
            3
        } else if self.ex & EXFLAG_KUSAGE != 0 {
            4
        } else if self.ex & EXFLAG_NSCERT != 0 && self.nscert & NS_ANY_CA != 0 {
            5
        } else {
            0
        }
    }

    fn check_ssl_ca(&self) -> i32 {
        let r = self.check_ca();
        if r == 0 {
            return 0;
        }
        i32::from(r != 5 || self.nscert & NS_SSL_CA != 0)
    }

    fn ssl_server(&self, ca: bool) -> i32 {
        if self.xku_reject(XKU_SSL_SERVER | XKU_SGC) {
            return 0;
        }
        if ca {
            return self.check_ssl_ca();
        }
        if self.ns_reject(NS_SSL_SERVER)
            || self.ku_reject(KU_DIGITAL_SIGNATURE | KU_KEY_ENCIPHERMENT | KU_KEY_AGREEMENT)
        {
            return 0;
        }
        1
    }

    fn smime(&self, ca: bool) -> i32 {
        if self.xku_reject(XKU_SMIME) {
            return 0;
        }
        if ca {
            let r = self.check_ca();
            if r == 0 {
                return 0;
            }
            return if r != 5 || self.nscert & NS_SMIME_CA != 0 {
                r
            } else {
                0
            };
        }
        if self.ex & EXFLAG_NSCERT != 0 {
            if self.nscert & NS_SMIME != 0 {
                return 1;
            }
            if self.nscert & NS_SSL_CLIENT != 0 {
                return 2;
            }
            return 0;
        }
        1
    }

    fn check(&self, x: &Cert, id: i32, ca: bool) -> i32 {
        match id {
            1 => {
                if self.xku_reject(XKU_SSL_CLIENT) {
                    0
                } else if ca {
                    self.check_ssl_ca()
                } else {
                    i32::from(
                        !(self.ku_reject(KU_DIGITAL_SIGNATURE | KU_KEY_AGREEMENT)
                            || self.ns_reject(NS_SSL_CLIENT)),
                    )
                }
            }
            2 => self.ssl_server(ca),
            3 => {
                let r = self.ssl_server(ca);
                if r == 0 || ca {
                    r
                } else if self.ku_reject(KU_KEY_ENCIPHERMENT) {
                    0
                } else {
                    r
                }
            }
            4 | 5 => {
                let r = self.smime(ca);
                if r == 0 || ca {
                    return r;
                }
                let need = if id == 4 {
                    KU_DIGITAL_SIGNATURE | KU_NON_REPUDIATION
                } else {
                    KU_KEY_ENCIPHERMENT
                };
                if self.ku_reject(need) {
                    0
                } else {
                    r
                }
            }
            6 => {
                if ca {
                    let r = self.check_ca();
                    if r == 2 {
                        0
                    } else {
                        r
                    }
                } else {
                    i32::from(!self.ku_reject(KU_CRL_SIGN))
                }
            }
            7 => 1,
            8 => {
                if ca {
                    self.check_ca()
                } else {
                    1
                }
            }
            9 => {
                if ca {
                    return self.check_ca();
                }
                let sig = KU_NON_REPUDIATION | KU_DIGITAL_SIGNATURE;
                if self.ex & EXFLAG_KUSAGE != 0
                    && (self.kusage & !sig != 0 || self.kusage & sig == 0)
                {
                    return 0;
                }
                if self.ex & EXFLAG_XKUSAGE == 0 || self.xkusage != XKU_TIMESTAMP {
                    return 0;
                }
                let eku = x
                    .extensions
                    .iter()
                    .find(|e| e.nid() == ext::NID_EXT_KEY_USAGE);
                i32::from(eku.is_none_or(|e| e.critical))
            }
            _ => -1,
        }
    }
}

impl Cache {
    /// `X509_check_purpose(x, id, ca)`.
    pub fn check_purpose(&self, x: &Cert, id: i32, ca: bool) -> i32 {
        let f = if let Some(f) = self.0.get() {
            f
        } else {
            let f = compute(x);
            self.0.set(Some(f));
            f
        };
        if f.ex & EXFLAG_INVALID != 0 {
            return -1;
        }
        f.check(x, id, ca)
    }
}
