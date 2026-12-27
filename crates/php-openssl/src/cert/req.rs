// Derived from OpenSSL 3.0.13 crypto/x509/x_req.c, crypto/x509/x509_req.c
// and crypto/x509/x_attrib.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! A decoded certificate signing request (`X509_REQ`), its attributes and
//! the extensions of its `extensionRequest` attribute
//! (`X509_REQ_get_extensions`).

use super::{alg_id, extension_list, obj2nid, Extension, Int, Name};
use crate::pk::asn1::{tag, Reader};

/// `NID_ext_req` and `NID_ms_ext_req`, the attributes holding requested
/// extensions (`ext_nids`).
pub const EXT_NIDS: [i32; 2] = [172, 171];

/// One `X509_ATTRIBUTE`: its type and its values (tag and contents of
/// each `ASN1_TYPE`).
#[derive(Debug, Clone)]
pub struct Attribute {
    pub oid: Vec<u8>,
    pub values: Vec<(u8, Vec<u8>)>,
}

/// A decoded `X509_REQ`.
#[derive(Debug, Clone)]
pub struct Req {
    /// The `CertificationRequestInfo` encoding, as signed.
    pub tbs: Vec<u8>,
    /// `X509_REQ_get_version` (0 for v1).
    pub version: i64,
    pub subject: Name,
    /// The `SubjectPublicKeyInfo` encoding.
    pub spki: Vec<u8>,
    pub attributes: Vec<Attribute>,
    pub sig_alg: (Vec<u8>, Option<Vec<u8>>),
    /// The signature bits (the unused-bits octet dropped).
    pub signature: Vec<u8>,
    pub sig_unused: u8,
}

impl Req {
    /// Decodes the DER of a request libcrypto has read; `None` for what
    /// is not decoded here (BER forms, constructed strings).
    pub fn decode(der: &[u8]) -> Option<Req> {
        let mut top = Reader::new(der);
        let mut whole = top.sequence().ok()?;
        let info_tlv = whole.expect(tag::SEQUENCE).ok()?;
        let mut info = Reader::new(info_tlv.value);
        let sig_alg = alg_id(&mut whole).ok()?;
        let sig_bits = whole.expect(tag::BIT_STRING).ok()?.value;
        let (&sig_unused, sig) = sig_bits.split_first()?;
        let version = Int::from_content(info.expect(tag::INTEGER).ok()?.value).get();
        let subject = Name::decode(&info.any().ok()?)?;
        let spki = info.expect(tag::SEQUENCE).ok()?.raw.to_vec();
        let mut attributes = Vec::new();
        if !info.is_empty() {
            let a = info.expect(0xa0).ok()?;
            let mut set = Reader::new(a.value);
            while !set.is_empty() {
                let mut at = set.sequence().ok()?;
                let oid = at.oid().ok()?.to_vec();
                let vals = at.expect(tag::SET).ok()?;
                if !at.is_empty() {
                    return None;
                }
                let mut v = Reader::new(vals.value);
                let mut values = Vec::new();
                while !v.is_empty() {
                    let t = v.any().ok()?;
                    // ASN1_TYPE keeps SEQUENCE, SET and non-universal
                    // values whole; a constructed string would be
                    // collected, which is not done here.
                    let raw = matches!(t.tag, 0x30 | 0x31) || t.tag & 0xc0 != 0;
                    if t.tag & 0x20 != 0 && !raw {
                        return None;
                    }
                    let data = if raw { t.raw } else { t.value };
                    values.push((t.tag, data.to_vec()));
                }
                attributes.push(Attribute { oid, values });
            }
        }
        if !info.is_empty() || !whole.is_empty() || !top.is_empty() {
            return None;
        }
        Some(Req {
            tbs: info_tlv.raw.to_vec(),
            version,
            subject,
            spki,
            attributes,
            sig_alg,
            signature: sig.to_vec(),
            sig_unused,
        })
    }

    /// `X509_REQ_get_extensions`: the requested extensions (none without
    /// an `extensionRequest`); `None` where C raises an error.
    pub fn extensions(&self) -> Option<Vec<Extension>> {
        let Some(a) = EXT_NIDS
            .iter()
            .find_map(|&n| self.attributes.iter().find(|a| obj2nid(&a.oid) == n))
        else {
            return Some(Vec::new());
        };
        // X509_ATTRIBUTE_get0_type(attr, 0): none is no extensions, and
        // anything but a SEQUENCE is X509_R_WRONG_TYPE.
        match a.values.first() {
            None => Some(Vec::new()),
            Some((0x30, raw)) => extension_list(raw),
            Some(_) => None,
        }
    }
}
