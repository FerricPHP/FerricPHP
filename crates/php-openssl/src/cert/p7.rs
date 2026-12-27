// Derived from OpenSSL 3.0.13 crypto/pkcs7/pk7_smime.c, crypto/pkcs7/pk7_lib.c,
// crypto/pkcs7/pk7_doit.c, crypto/pkcs7/pk7_attr.c and crypto/pkcs7/pk7_asn1.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `PKCS7_sign` without streaming: a signed-data structure with one
//! signer, its authenticated attributes and certificates, as
//! `PKCS7_sign_add_signer` and `PKCS7_dataFinal` build it, encoded as
//! `i2d_PKCS7` encodes it.
//!
//! Signers are RSA (not RSASSA-PSS), EC (not SM2) and DSA keys, which
//! sign with SHA-256, their default digest; [`signer_supported`] says
//! whether a key is one.

use crate::evp::digest::{Md, MdAlg};
use crate::pk::asn1::{tag, Writer};
use crate::pk::err;
use crate::pk::{Key, Pkey};

use super::newcert;
use super::smime::flags;
use super::Cert;

/// `ERR_LIB_PKCS7`.
pub const LIB_PKCS7: u32 = 33;

/// `PKCS7_R_*`.
pub mod reason {
    pub const PRIVATE_KEY_DOES_NOT_MATCH_CERTIFICATE: u32 = 127;
    pub const PKCS7_ADD_SIGNER_ERROR: u32 = 153;
    pub const PKCS7_DATASIGN: u32 = 145;
}

/// `ERR_R_EVP_LIB`.
const R_EVP_LIB: u32 = 6 | err::COMMON;

pub(super) const NID_PKCS7_DATA: i32 = 21;
const NID_PKCS7_SIGNED: i32 = 22;
pub(super) const NID_CONTENT_TYPE: i32 = 50;
pub(super) const NID_MESSAGE_DIGEST: i32 = 51;
pub(super) const NID_SIGNING_TIME: i32 = 52;
pub(super) const NID_SMIME_CAPABILITIES: i32 = 167;
pub(super) const NID_SHA256: i32 = 672;
const NID_RSA_ENCRYPTION: i32 = 6;
const NID_ECDSA_WITH_SHA256: i32 = 794;
const NID_DSA_WITH_SHA256: i32 = 802;
const NID_AES_256_CBC: i32 = 427;
const NID_AES_192_CBC: i32 = 423;
const NID_AES_128_CBC: i32 = 419;
const NID_DES_EDE3_CBC: i32 = 44;
const NID_RC2_CBC: i32 = 37;
const NID_DES_CBC: i32 = 31;

/// `EVP_PKEY_RSA`, `EVP_PKEY_DSA`, `EVP_PKEY_EC`.
const PKEY_RSA: i32 = 6;
const PKEY_DSA: i32 = 116;
const PKEY_EC: i32 = 408;

/// The OID contents of a NID of the built-in table.
pub(super) fn oid(nid: i32) -> &'static [u8] {
    crate::obj::nid2der(nid).unwrap_or_default()
}

/// The `SMIMECapabilities` `PKCS7_sign_add_signer` adds: the ciphers
/// `EVP_get_cipherbynid` finds, in its order, with the RC2 key sizes;
/// the GOST digests and cipher need an engine, which is not loaded.
pub(super) const SMIME_CAPS: [(i32, Option<u8>); 8] = [
    (NID_AES_256_CBC, None),
    (NID_AES_192_CBC, None),
    (NID_AES_128_CBC, None),
    (NID_DES_EDE3_CBC, None),
    (NID_RC2_CBC, Some(128)),
    (NID_RC2_CBC, Some(64)),
    (NID_DES_CBC, None),
    (NID_RC2_CBC, Some(40)),
];

/// Whether `PKCS7_SIGNER_INFO_set` is ported for the key: an RSA, DSA or
/// EC key (`EVP_PKEY_get_default_digest_nid` gives SHA-256 for each);
/// RSASSA-PSS, SM2 and the others go to libcrypto.
pub fn signer_supported(key: &Pkey) -> bool {
    matches!(super::verify::key_type(key), PKEY_RSA | PKEY_DSA | PKEY_EC)
        && matches!(key.key(), Key::Rsa(_) | Key::Dsa(_) | Key::Ec { .. })
}

/// One `X509_ATTRIBUTE` of the authenticated attributes: its NID and DER
/// encoding.
#[derive(Debug, Clone)]
pub(super) struct Attr {
    pub(super) nid: i32,
    pub(super) der: Vec<u8>,
}

impl Attr {
    /// `X509_ATTRIBUTE_create(nid, …)` of one value's encoding.
    pub(super) fn new(nid: i32, value: &[u8]) -> Attr {
        let mut w = Writer::new();
        w.seq(|s| {
            s.oid(oid(nid)).cons(tag::SET, |v| {
                v.raw(value);
            });
        });
        Attr {
            nid,
            der: w.finish(),
        }
    }
}

/// A signed-data `PKCS7` with one signer, between `PKCS7_sign_add_signer`
/// and its encoding.
#[derive(Debug, Clone)]
pub struct Signed {
    key: Pkey,
    md: MdAlg,
    /// `PKCS7_SIGNER_INFO`'s `issuer_and_serial`: the issuer name's
    /// encoding and the serial number's INTEGER contents.
    issuer: Vec<u8>,
    serial: Vec<u8>,
    /// `digest_enc_alg`'s encoding.
    sig_alg: Vec<u8>,
    /// The certificates, in the order added.
    certs: Option<Vec<Vec<u8>>>,
    /// `auth_attr` in stack order, or `None` with `PKCS7_NOATTR`.
    attrs: Option<Vec<Attr>>,
    /// `enc_digest`.
    signature: Vec<u8>,
    /// `d.sign->contents->d.data`: `None` once detached.
    content: Option<Vec<u8>>,
}

impl Signed {
    /// The digest NIDs of `md_algs`, for `micalg`.
    pub fn md_nids(&self) -> Vec<i32> {
        vec![NID_SHA256]
    }

    /// `PKCS7_dataFinal` for a signed-data written through `content`: the
    /// signing time unless one is there, the message digest and the
    /// signature, or `false` with the errors raised.
    pub fn final_(&mut self, content: &[u8], now: i64) -> bool {
        let Some(digest) = Md::Provided(self.md).digest(content) else {
            return false;
        };
        if let Some(attrs) = &mut self.attrs {
            // do_pkcs7_signed_attrib.
            if !attrs.iter().any(|a| a.nid == NID_SIGNING_TIME) {
                let Some((_, t)) = newcert::gmtime_adj(now, 0) else {
                    return false;
                };
                // The attribute's type is V_ASN1_UTCTIME whatever the
                // time's form.
                let mut v = Writer::new();
                v.tlv(newcert::UTCTIME, &t);
                attrs.push(Attr::new(NID_SIGNING_TIME, &v.finish()));
            }
            let mut v = Writer::new();
            v.octets(&digest);
            let md = Attr::new(NID_MESSAGE_DIGEST, &v.finish());
            // add_attribute: an attribute of the NID is replaced.
            match attrs.iter_mut().find(|a| a.nid == NID_MESSAGE_DIGEST) {
                Some(a) => *a = md,
                None => attrs.push(md),
            }
            // PKCS7_SIGNER_INFO_sign: PKCS7_ATTR_SIGN sorts the SET
            // OF encodings and the stack with them.
            attrs.sort_by(|a, b| a.der.cmp(&b.der));
            let mut set = Writer::new();
            set.cons(tag::SET, |s| {
                for a in attrs.iter() {
                    s.raw(&a.der);
                }
            });
            match crate::asym::digest_sign(Some(self.md), &self.key, &set.finish(), None) {
                Some(sig) => self.signature = sig,
                None => return false,
            }
        } else {
            // EVP_SignFinal_ex of the content's digest.
            let Some(sig) = crate::asym::digest_sign(Some(self.md), &self.key, content, None)
            else {
                err::raise(LIB_PKCS7, R_EVP_LIB);
                return false;
            };
            self.signature = sig;
        }
        true
    }

    /// `PKCS7_SIGNER_INFO`'s encoding.
    fn signer_info(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.seq(|s| {
            s.tlv(tag::INTEGER, &[1]);
            s.seq(|ias| {
                ias.raw(&self.issuer).tlv(tag::INTEGER, &self.serial);
            });
            s.seq(|a| {
                a.oid(oid(NID_SHA256)).null();
            });
            if let Some(attrs) = &self.attrs {
                // An IMPLICIT SEQUENCE OF: the stack's order, sorted when
                // it was signed.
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

    /// `i2d_PKCS7`.
    pub fn to_der(&self) -> Vec<u8> {
        let si = self.signer_info();
        let mut w = Writer::new();
        w.seq(|ci| {
            ci.oid(oid(NID_PKCS7_SIGNED)).cons(0xa0, |e| {
                e.seq(|sd| {
                    sd.tlv(tag::INTEGER, &[1]);
                    sd.cons(tag::SET, |set| {
                        set.seq(|a| {
                            a.oid(oid(NID_SHA256)).null();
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
                        sd.cons(0xa0, |x| {
                            for c in certs {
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

/// The signature algorithm `PKCS7_SIGNER_INFO_set` (and CMS's
/// `cms_sd_asn1_ctrl`) set for a key [`signer_supported`] takes:
/// rsaEncryption for RSA, the signature algorithm of SHA-256 and the key
/// for EC and DSA, without parameters.
pub(super) fn signature_algorithm(key: &Pkey) -> Vec<u8> {
    let mut sig_alg = Writer::new();
    sig_alg.seq(|a| match key.key() {
        Key::Rsa(_) => {
            a.oid(oid(NID_RSA_ENCRYPTION)).null();
        }
        Key::Dsa(_) => {
            a.oid(oid(NID_DSA_WITH_SHA256));
        }
        _ => {
            a.oid(oid(NID_ECDSA_WITH_SHA256));
        }
    });
    sig_alg.finish()
}

/// The `SMIMECapabilities` attribute of [`SMIME_CAPS`].
pub(super) fn smime_capabilities() -> Attr {
    let mut caps = Writer::new();
    caps.seq(|s| {
        for (nid, bits) in SMIME_CAPS {
            s.seq(|a| {
                a.oid(oid(nid));
                if let Some(b) = bits {
                    a.tlv(tag::INTEGER, &newcert::int64_contents(i64::from(b)));
                }
            });
        }
    });
    Attr::new(NID_SMIME_CAPABILITIES, &caps.finish())
}

/// `PKCS7_sign(signcert, pkey, certs, data, flags)` without
/// `PKCS7_STREAM` and `PKCS7_PARTIAL`, `content` being what
/// `SMIME_crlf_copy` made of `data`: the structure, or `None` with the
/// errors raised. `key` must be one [`signer_supported`] takes, and
/// `cert`'s key one this crate decodes.
pub fn sign(
    cert: &Cert,
    key: &Pkey,
    others: &[Vec<u8>],
    content: &[u8],
    flags: u32,
    now: i64,
) -> Option<Signed> {
    // PKCS7_sign_add_signer.
    if !super::verify::check_private_key(cert, key) {
        err::raise(LIB_PKCS7, reason::PRIVATE_KEY_DOES_NOT_MATCH_CERTIFICATE);
        err::raise(LIB_PKCS7, reason::PKCS7_ADD_SIGNER_ERROR);
        return None;
    }
    // PKCS7_SIGNER_INFO_set: rsaEncryption for RSA, the signature
    // algorithm of the digest and key for EC and DSA.
    let sig_alg = signature_algorithm(key);
    let attrs = (flags & flags::NOATTR == 0).then(|| {
        let mut v = Writer::new();
        v.oid(oid(NID_PKCS7_DATA));
        let mut attrs = vec![Attr::new(NID_CONTENT_TYPE, &v.finish())];
        if flags & flags::NOSMIMECAP == 0 {
            attrs.push(smime_capabilities());
        }
        attrs
    });
    let certs = (flags & flags::NOCERTS == 0).then(|| {
        let mut v = vec![cert.der.clone()];
        v.extend(others.iter().cloned());
        v
    });
    let mut p7 = Signed {
        key: key.clone(),
        md: MdAlg::Sha256,
        issuer: cert.issuer.der.clone(),
        serial: cert.serial_der.clone(),
        sig_alg,
        certs,
        attrs,
        signature: Vec::new(),
        content: (flags & flags::DETACHED == 0).then(|| content.to_vec()),
    };
    // PKCS7_final.
    if !p7.final_(content, now) {
        err::raise(LIB_PKCS7, reason::PKCS7_DATASIGN);
        return None;
    }
    Some(p7)
}
