// Derived from OpenSSL 3.0.13 crypto/x509/v3_purp.c and
// crypto/objects/obj_xref.h.
//   Copyright 1999-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `X509_check_purpose`: the extension flags `ossl_x509v3_cache_extensions`
//! derives once per certificate, and the nine standard purpose checks.

use std::cell::Cell;

use super::ext::{self, GenName};
use super::{obj2nid, Cert};
use crate::pk::err::{self, lib};

const EXFLAG_BCONS: u32 = 0x1;
const EXFLAG_KUSAGE: u32 = 0x2;
const EXFLAG_XKUSAGE: u32 = 0x4;
const EXFLAG_NSCERT: u32 = 0x8;
const EXFLAG_CA: u32 = 0x10;
const EXFLAG_SI: u32 = 0x20;
const EXFLAG_V1: u32 = 0x40;
const EXFLAG_INVALID: u32 = 0x80;
const EXFLAG_CRITICAL: u32 = 0x200;
const EXFLAG_PROXY: u32 = 0x400;
const EXFLAG_SS: u32 = 0x2000;

/// The NIDs of `X509_supported_extension`: those the verifier reads, so
/// that they may be critical.
const SUPPORTED_EXTENSIONS: [i32; 15] = [
    71, 83, 85, 87, 89, 103, 126, 290, 291, 369, 401, 663, 666, 747, 748,
];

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
    /// `ex_pathlen`: the basic constraints' path length, -1 for none.
    pathlen: i64,
    /// `ex_pcpathlen`: the proxy certificate's path length, -1 for none.
    pcpathlen: i64,
}

/// The cache an `X509` keeps: computed on the first purpose check, which
/// alone raises `X509V3_R_INVALID_CERTIFICATE`.
#[derive(Debug, Default)]
pub struct Cache(Cell<Option<Flags>>);

/// `check_sig_alg_match(X509_get0_pubkey(x), x) == X509_V_OK`.
fn sig_alg_matches(x: &Cert) -> bool {
    super::verify::sig_alg_matches(&x.spki, obj2nid(&x.tbs_sig_alg.0))
}

/// `X509_check_akid(issuer, subject->akid) == X509_V_OK` for certificates
/// whose extensions decoded.
pub(super) fn akid_ok(issuer: &Cert, subject: &Cert) -> bool {
    let mark = err::set_mark();
    let akid = ext_d2i(
        subject,
        ext::NID_AUTHORITY_KEY_IDENTIFIER,
        ext::authority_key_id,
    );
    let skid = ext_d2i(issuer, ext::NID_SUBJECT_KEY_IDENTIFIER, ext::octet_string);
    err::pop_to_mark(mark);
    let akid = akid.ok().flatten();
    let skid = skid.ok().flatten();
    akid_matches(issuer, akid.as_ref(), skid.as_deref())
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

/// `X509_get0_subject_key_id(x)` of a certificate whose extensions
/// `ossl_x509v3_cache_extensions` takes as valid: the key identifier, if
/// any. `Err` for an invalid certificate, whose cache raises an error.
pub(super) fn subject_key_id(x: &Cert) -> Result<Option<Vec<u8>>, super::Duplicate> {
    if compute(x).ex & EXFLAG_INVALID != 0 {
        return Err(super::Duplicate);
    }
    ext_d2i(x, ext::NID_SUBJECT_KEY_IDENTIFIER, ext::octet_string)
}

fn compute(x: &Cert) -> Flags {
    let mut f = Flags {
        pathlen: -1,
        pcpathlen: -1,
        ..Flags::default()
    };
    let mark = err::set_mark();
    if x.version == 0 {
        f.ex |= EXFLAG_V1;
    }
    match ext_d2i(x, ext::NID_BASIC_CONSTRAINTS, ext::basic_constraints) {
        Ok(Some((ca, pathlen))) => {
            if ca {
                f.ex |= EXFLAG_CA;
            }
            match pathlen {
                Some(p) if p.neg => f.ex |= EXFLAG_INVALID,
                Some(p) => f.pathlen = p.get(),
                None => {}
            }
            f.ex |= EXFLAG_BCONS;
        }
        Ok(None) => {}
        Err(_) => f.ex |= EXFLAG_INVALID,
    }
    // proxyCertInfo (663): a CA, or alternative names, make it invalid.
    match ext_d2i(x, 663, ext::proxy_path_len) {
        Ok(Some(pc)) => {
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
            f.pcpathlen = pc.map_or(-1, |p| p.get());
            f.ex |= EXFLAG_PROXY;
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
    // Name constraints and the RFC 3779 blocks: decoded, and kept by C.
    if ext_d2i(x, 666, ext::name_constraints_decode).is_err()
        || ext_d2i(x, 290, ext::ip_addr_blocks).is_err()
        || ext_d2i(x, 291, ext::as_identifiers).is_err()
    {
        f.ex |= EXFLAG_INVALID;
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
    if x.extensions
        .iter()
        .any(|e| e.critical && !SUPPORTED_EXTENSIONS.contains(&e.nid()))
    {
        f.ex |= EXFLAG_CRITICAL;
    }
    err::pop_to_mark(mark);
    if f.ex & EXFLAG_INVALID != 0 {
        err::raise(lib::X509V3, X509V3_R_INVALID_CERTIFICATE);
    }
    f
}

impl Flags {
    /// `EXFLAG_INVALID`.
    pub fn invalid(&self) -> bool {
        self.ex & EXFLAG_INVALID != 0
    }

    /// `EXFLAG_SS`: self-issued, and its key may have signed it.
    pub fn self_signed(&self) -> bool {
        self.ex & EXFLAG_SS != 0
    }

    /// `EXFLAG_SI`: the subject is the issuer.
    pub fn self_issued(&self) -> bool {
        self.ex & EXFLAG_SI != 0
    }

    /// `EXFLAG_CRITICAL`: a critical extension the verifier does not know.
    pub fn critical(&self) -> bool {
        self.ex & EXFLAG_CRITICAL != 0
    }

    /// `EXFLAG_PROXY`.
    pub fn proxy(&self) -> bool {
        self.ex & EXFLAG_PROXY != 0
    }

    /// `ex_pathlen`.
    pub fn pathlen(&self) -> i64 {
        self.pathlen
    }

    /// `ex_pcpathlen`.
    pub fn proxy_pathlen(&self) -> i64 {
        self.pcpathlen
    }

    /// `X509_check_ca`: 0 for an invalid certificate.
    pub fn x509_check_ca(&self) -> i32 {
        if self.invalid() {
            0
        } else {
            self.check_ca()
        }
    }

    /// `ossl_x509_signing_allowed` for a subject that is no proxy.
    pub fn may_sign_certs(&self) -> bool {
        !self.ku_reject(KU_KEY_CERT_SIGN)
    }

    /// `ku_reject(issuer, KU_DIGITAL_SIGNATURE)`.
    pub fn ku_reject_digital_signature(&self) -> bool {
        self.ku_reject(KU_DIGITAL_SIGNATURE)
    }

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
    /// `ossl_x509v3_cache_extensions`: the flags, computed (and an invalid
    /// certificate reported) the first time only.
    pub fn flags(&self, x: &Cert) -> Flags {
        if let Some(f) = self.0.get() {
            return f;
        }
        let f = compute(x);
        self.0.set(Some(f));
        f
    }

    /// The cache's state, for [`Cache::restore`].
    pub fn saved(&self) -> Option<Flags> {
        self.0.get()
    }

    /// Puts back a state [`Cache::saved`] returned.
    pub fn restore(&self, s: Option<Flags>) {
        self.0.set(s);
    }

    /// `X509_check_purpose(x, id, ca)`.
    pub fn check_purpose(&self, x: &Cert, id: i32, ca: bool) -> i32 {
        let f = self.flags(x);
        if f.ex & EXFLAG_INVALID != 0 {
            return -1;
        }
        f.check(x, id, ca)
    }
}
