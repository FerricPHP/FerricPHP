// Derived from OpenSSL 3.0.13 crypto/cms/cms_smime.c, crypto/cms/cms_sd.c,
// crypto/cms/cms_lib.c, crypto/cms/cms_rsa.c, crypto/cms/cms_ec.c and
// crypto/cms/cms_asn1.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `CMS_sign` without streaming: a signed-data structure with one signer,
//! its signed attributes and certificates, as `CMS_add1_signer` and
//! `CMS_final` build it, encoded as `i2d_CMS_ContentInfo` encodes it.
//!
//! Signers are the keys [`super::p7::signer_supported`] takes, which sign
//! with SHA-256, their default digest; Ed25519 and Ed448 keys, which have
//! none, fail as they do in C.

use crate::evp::digest::{Md, MdAlg};
use crate::pk::asn1::{tag, Writer};
use crate::pk::err;
use crate::pk::Pkey;

use super::p7::{
    oid, signature_algorithm, smime_capabilities, Attr, NID_CONTENT_TYPE, NID_MESSAGE_DIGEST,
    NID_PKCS7_DATA, NID_SHA256, NID_SIGNING_TIME,
};
use super::smime::flags;
use super::{newcert, purpose, Cert};

/// `ERR_LIB_CMS`.
const LIB_CMS: u32 = 46;

/// `CMS_R_*`.
mod reason {
    pub const ADD_SIGNER_ERROR: u32 = 99;
    pub const CMS_DATAFINAL_ERROR: u32 = 103;
    pub const NO_DEFAULT_DIGEST: u32 = 128;
    pub const PRIVATE_KEY_DOES_NOT_MATCH_CERTIFICATE: u32 = 136;
    pub const SIGNFINAL_ERROR: u32 = 139;
    pub const CERTIFICATE_HAS_NO_KEYID: u32 = 160;
    pub const CERTIFICATE_ALREADY_PRESENT: u32 = 175;
}

const NID_PKCS7_SIGNED: i32 = 22;
/// `EVP_PKEY_ED25519`, `EVP_PKEY_ED448`.
const PKEY_ED25519: i32 = 1087;
const PKEY_ED448: i32 = 1088;

/// The flags `CMS_sign` is ported for: streaming, partial structures,
/// reused digests, key parameters, `CMS_ASCIICRLF` and `CMS_CADES` go to
/// libcrypto.
const UNPORTED: u32 = flags::STREAM
    | flags::PARTIAL
    | flags::REUSE_DIGEST
    | 0x40000 // CMS_KEY_PARAM
    | flags::ASCIICRLF
    | 0x0010_0000; // CMS_CADES

/// Whether `CMS_sign(cert, key, …, flags)` is ported: a key
/// [`super::p7::signer_supported`] takes or an Ed25519 or Ed448 one, a
/// certificate whose key this crate decodes and whose extensions
/// `X509_check_purpose` caches without error, and the flags.
#[must_use]
pub fn plan(cert: &Cert, key: &Pkey, flags: u32) -> bool {
    let ty = super::verify::key_type(key);
    if flags & UNPORTED != 0
        || !(super::p7::signer_supported(key) || matches!(ty, PKEY_ED25519 | PKEY_ED448))
    {
        return false;
    }
    let mark = err::set_mark();
    let decodes = Pkey::from_spki(&cert.spki).is_some();
    let skid = purpose::subject_key_id(cert);
    err::pop_to_mark(mark);
    decodes && skid.is_ok()
}

/// A `CMS_SignerIdentifier`.
#[derive(Debug, Clone)]
enum Sid {
    /// The issuer name's encoding and the serial number's INTEGER
    /// contents.
    IssuerSerial(Vec<u8>, Vec<u8>),
    /// The subject key identifier.
    KeyId(Vec<u8>),
}

/// A signed-data `CMS_ContentInfo` with one signer, between
/// `CMS_add1_signer` and its encoding.
#[derive(Debug, Clone)]
pub struct Signed {
    key: Pkey,
    sid: Sid,
    /// `signatureAlgorithm`'s encoding.
    sig_alg: Vec<u8>,
    /// The certificates in the order added, or `None` for none at all.
    certs: Option<Vec<Vec<u8>>>,
    /// `signedAttrs` in stack order, or `None` with `CMS_NOATTR`.
    attrs: Option<Vec<Attr>>,
    signature: Vec<u8>,
    /// `eContent`: `None` when detached.
    content: Option<Vec<u8>>,
}

impl Signed {
    /// `cms_SignerInfo_content_sign` for the content written through
    /// `CMS_dataInit`: the message digest, content type and signing time
    /// attributes and the signature over them, or, without attributes,
    /// the signature of the content; `false` with the errors raised.
    fn content_sign(&mut self, content: &[u8], now: i64) -> bool {
        let md = MdAlg::Sha256;
        let Some(digest) = Md::Provided(md).digest(content) else {
            return false;
        };
        let Some(attrs) = &mut self.attrs else {
            // EVP_SignFinal_ex of the content's digest.
            let Some(sig) = crate::asym::digest_sign(Some(md), &self.key, content, None) else {
                err::raise(LIB_CMS, reason::SIGNFINAL_ERROR);
                return false;
            };
            self.signature = sig;
            return true;
        };
        let mut v = Writer::new();
        v.octets(&digest);
        attrs.push(Attr::new(NID_MESSAGE_DIGEST, &v.finish()));
        let mut v = Writer::new();
        v.oid(oid(NID_PKCS7_DATA));
        attrs.push(Attr::new(NID_CONTENT_TYPE, &v.finish()));
        // CMS_SignerInfo_sign: the signing time unless one is there, as
        // X509_gmtime_adj gives it.
        if !attrs.iter().any(|a| a.nid == NID_SIGNING_TIME) {
            let Some((kind, t)) = newcert::gmtime_adj(now, 0) else {
                err::raise(LIB_CMS, err::R_MALLOC_FAILURE);
                return false;
            };
            let mut v = Writer::new();
            v.tlv(kind, &t);
            attrs.push(Attr::new(NID_SIGNING_TIME, &v.finish()));
        }
        // CMS_Attributes_Sign is a SET OF that reorders the stack.
        attrs.sort_by(|a, b| a.der.cmp(&b.der));
        let mut set = Writer::new();
        set.cons(tag::SET, |s| {
            for a in attrs.iter() {
                s.raw(&a.der);
            }
        });
        match crate::asym::digest_sign(Some(md), &self.key, &set.finish(), None) {
            Some(sig) => {
                self.signature = sig;
                true
            }
            None => false,
        }
    }

    /// `CMS_SignerInfo`'s encoding.
    fn signer_info(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.seq(|s| {
            let keyid = matches!(self.sid, Sid::KeyId(_));
            s.tlv(tag::INTEGER, &[if keyid { 3 } else { 1 }]);
            match &self.sid {
                Sid::IssuerSerial(issuer, serial) => {
                    s.seq(|ias| {
                        ias.raw(issuer).tlv(tag::INTEGER, serial);
                    });
                }
                Sid::KeyId(k) => {
                    s.tlv(0x80, k);
                }
            }
            // X509_ALGOR_set_md: SHA-256's parameters are absent.
            s.seq(|a| {
                a.oid(oid(NID_SHA256));
            });
            if let Some(attrs) = &self.attrs {
                s.cons(0xa0, |c| {
                    for a in attrs {
                        c.raw(&a.der);
                    }
                });
            }
            s.raw(&self.sig_alg).octets(&self.signature);
        });
        w.finish()
    }

    /// `i2d_CMS_ContentInfo`.
    #[must_use]
    pub fn to_der(&self) -> Vec<u8> {
        let si = self.signer_info();
        let keyid = matches!(self.sid, Sid::KeyId(_));
        let mut w = Writer::new();
        w.seq(|ci| {
            ci.oid(oid(NID_PKCS7_SIGNED)).cons(0xa0, |e| {
                e.seq(|sd| {
                    sd.tlv(tag::INTEGER, &[if keyid { 3 } else { 1 }]);
                    sd.cons(tag::SET, |set| {
                        set.seq(|a| {
                            a.oid(oid(NID_SHA256));
                        });
                    });
                    sd.seq(|c| {
                        c.oid(oid(NID_PKCS7_DATA));
                        if let Some(data) = &self.content {
                            c.cons(0xa0, |x| {
                                x.octets(data);
                            });
                        }
                    });
                    if let Some(certs) = &self.certs {
                        // An IMPLICIT SET OF: sorted by encoding.
                        let mut sorted: Vec<&Vec<u8>> = certs.iter().collect();
                        sorted.sort();
                        sd.cons(0xa0, |x| {
                            for c in sorted {
                                x.raw(c);
                            }
                        });
                    }
                    sd.cons(tag::SET, |set| {
                        set.raw(&si);
                    });
                });
            });
        });
        w.finish()
    }
}

/// `CMS_sign(signcert, pkey, certs, data, flags)` without the flags
/// [`plan`] refuses, `content` being what `SMIME_crlf_copy` made of
/// `data`: the structure, or `None` with the errors raised. `cert`, `key`
/// and `flags` must be ones [`plan`] takes; `others` are the certificates'
/// encodings.
#[must_use]
pub fn sign(
    cert: &Cert,
    key: &Pkey,
    others: &[Vec<u8>],
    content: &[u8],
    flags: u32,
    now: i64,
) -> Option<Signed> {
    let add_signer_failed = || {
        err::raise(LIB_CMS, reason::ADD_SIGNER_ERROR);
        None
    };
    // CMS_add1_signer.
    if !super::verify::check_private_key(cert, key) {
        err::raise(LIB_CMS, reason::PRIVATE_KEY_DOES_NOT_MATCH_CERTIFICATE);
        return add_signer_failed();
    }
    let sid = if flags & flags::USE_KEYID != 0 {
        let mark = err::set_mark();
        let skid = purpose::subject_key_id(cert);
        err::pop_to_mark(mark);
        let Ok(Some(k)) = skid else {
            err::raise(LIB_CMS, reason::CERTIFICATE_HAS_NO_KEYID);
            return add_signer_failed();
        };
        Sid::KeyId(k)
    } else {
        Sid::IssuerSerial(cert.issuer.der.clone(), cert.serial_der.clone())
    };
    // EVP_PKEY_get_default_digest_nid: none for Ed25519 and Ed448.
    if !super::p7::signer_supported(key) {
        err::raise(LIB_CMS, reason::NO_DEFAULT_DIGEST);
        return add_signer_failed();
    }
    let attrs = (flags & flags::NOATTR == 0).then(|| {
        if flags & flags::NOSMIMECAP == 0 {
            vec![smime_capabilities()]
        } else {
            Vec::new()
        }
    });
    let mut certs = (flags & flags::NOCERTS == 0).then(|| vec![cert.der.clone()]);
    // CMS_add1_cert of each further certificate: one already there is
    // refused.
    for c in others {
        let list = certs.get_or_insert_with(Vec::new);
        if list.contains(c) {
            err::raise(LIB_CMS, reason::CERTIFICATE_ALREADY_PRESENT);
            err::raise(LIB_CMS, err::R_MALLOC_FAILURE);
            return None;
        }
        list.push(c.clone());
    }
    let mut cms = Signed {
        key: key.clone(),
        sid,
        sig_alg: signature_algorithm(key),
        certs,
        attrs,
        signature: Vec::new(),
        content: (flags & flags::DETACHED == 0).then(|| content.to_vec()),
    };
    // CMS_final.
    if !cms.content_sign(content, now) {
        err::raise(LIB_CMS, reason::CMS_DATAFINAL_ERROR);
        return None;
    }
    Some(cms)
}
