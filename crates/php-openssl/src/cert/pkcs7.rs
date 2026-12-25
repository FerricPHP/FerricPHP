// Derived from OpenSSL 3.0.13 crypto/pkcs7/pk7_asn1.c, crypto/pem/pem_lib.c
// (PEM_bytes_read_bio, check_pem), crypto/pem/pem_all.c,
// crypto/x509/x_attrib.c and x_crl.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `PEM_read_bio_PKCS7` and the certificates and CRLs of a signed-data
//! PKCS#7, as `openssl_pkcs7_read` takes them.
//!
//! [`read`] answers only for a DER signed-data structure, decoded as
//! `d2i_PKCS7`'s templates decode it; anything else (another content type,
//! BER, an encrypted PEM block, a structure libcrypto refuses or decodes
//! raising errors) is `None`, and the caller leaves the input to libcrypto,
//! which raises C's errors.

use crate::pk::asn1::{tag, Reader, Tlv};
use crate::pk::{err, pem};

use super::pkcs12::{canonical_cert, canonical_signed};
use super::{crl_info_ok, object_ok, spki, Cert, Int, Name};

/// `NID_pkcs7_data`'s and `NID_pkcs7_signed`'s OIDs.
const PKCS7_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01];
const PKCS7_SIGNED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02];

/// `check_pem(nm, PEM_STRING_PKCS7)`: the block names `PEM_read_bio_PKCS7`
/// stops at (some CAs label PKCS#7 as a certificate; a CMS block is not
/// read as PKCS#7, only the other way round).
fn pkcs7_name(name: &str) -> bool {
    matches!(name, "PKCS7" | "PKCS #7 SIGNED DATA" | "CERTIFICATE")
}

/// An `ASN1_INTEGER` field.
fn integer(r: &mut Reader<'_>) -> Option<()> {
    Int::decode(r.expect(tag::INTEGER).ok()?.value).map(|_| ())
}

/// An `ASN1_OBJECT` field.
fn object<'a>(r: &mut Reader<'a>) -> Option<&'a [u8]> {
    let o = r.oid().ok()?;
    object_ok(o).then_some(o)
}

/// An ANY, checked by the template decoder's port.
fn any(r: &mut Reader<'_>) -> Option<()> {
    let t = r.any().ok()?;
    let (used, _) = spki::any(t.raw)?;
    (used == t.raw.len()).then_some(())
}

/// An `X509_ALGOR`.
fn algor(r: &mut Reader<'_>) -> Option<()> {
    let mut a = r.sequence().ok()?;
    object(&mut a)?;
    if !a.is_empty() {
        any(&mut a)?;
    }
    a.is_empty().then_some(())
}

/// The `X509_ATTRIBUTE`s inside a `SET OF` or an implicitly tagged list.
fn attributes(t: &Tlv<'_>) -> Option<()> {
    let mut l = Reader::new(t.value);
    while !l.is_empty() {
        let mut a = l.sequence().ok()?;
        object(&mut a)?;
        let mut set = Reader::new(a.expect(tag::SET).ok()?.value);
        while !set.is_empty() {
            any(&mut set)?;
        }
        if !a.is_empty() {
            return None;
        }
    }
    Some(())
}

/// A `PKCS7_SIGNER_INFO`.
fn signer_info(r: &mut Reader<'_>) -> Option<()> {
    let mut si = r.sequence().ok()?;
    integer(&mut si)?;
    let mut ias = si.sequence().ok()?;
    Name::decode(&ias.any().ok()?)?;
    integer(&mut ias)?;
    if !ias.is_empty() {
        return None;
    }
    algor(&mut si)?;
    if si.peek_tag() == Some(0xa0) {
        attributes(&si.any().ok()?)?;
    }
    algor(&mut si)?;
    si.octets().ok()?;
    if si.peek_tag() == Some(0xa1) {
        attributes(&si.any().ok()?)?;
    }
    si.is_empty().then_some(())
}

/// The inner `contents` PKCS7 of a signed-data: data, with or without
/// its OCTET STRING.
fn inner_contents(r: &mut Reader<'_>) -> Option<()> {
    let mut p = r.sequence().ok()?;
    if object(&mut p)? != PKCS7_DATA {
        return None;
    }
    if let Some(mut c) = p.context(0).ok()? {
        c.octets().ok()?;
        if !c.is_empty() {
            return None;
        }
    }
    p.is_empty().then_some(())
}

/// The certificates and CRLs of a signed-data, each as `i2d` encodes it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Signed {
    pub certs: Vec<Vec<u8>>,
    pub crls: Vec<Vec<u8>>,
}

/// A `PKCS7_SIGNED`: its certificates and CRLs, in order.
fn signed(r: &mut Reader<'_>) -> Option<Signed> {
    let mut s = r.sequence().ok()?;
    integer(&mut s)?;
    let mut md = Reader::new(s.expect(tag::SET).ok()?.value);
    while !md.is_empty() {
        algor(&mut md)?;
    }
    inner_contents(&mut s)?;
    let mut out = Signed::default();
    if s.peek_tag() == Some(0xa0) {
        let mut l = Reader::new(s.any().ok()?.value);
        while !l.is_empty() {
            let der = canonical_cert(l.expect(tag::SEQUENCE).ok()?.raw)?;
            Cert::decode(&der)?;
            out.certs.push(der);
        }
    }
    if s.peek_tag() == Some(0xa1) {
        let mut l = Reader::new(s.any().ok()?.value);
        while !l.is_empty() {
            let raw = l.expect(tag::SEQUENCE).ok()?.raw;
            out.crls.push(canonical_signed(raw, crl_info_ok)?);
        }
    }
    let mut sis = Reader::new(s.expect(tag::SET).ok()?.value);
    while !sis.is_empty() {
        signer_info(&mut sis)?;
    }
    s.is_empty().then_some(out)
}

/// `PEM_read_bio_PKCS7` of `data`, then the certificates and CRLs of its
/// signed-data, in order (none when the content is absent). `None` leaves
/// the input to libcrypto; no error is left raised either way.
#[must_use]
pub fn read(data: &[u8]) -> Option<Signed> {
    let mark = err::set_mark();
    let r = read_inner(data);
    if r.is_none() {
        err::pop_to_mark(mark);
    }
    r
}

fn read_inner(data: &[u8]) -> Option<Signed> {
    let mut lines = pem::Lines::new(data);
    let block = loop {
        let b = pem::read_block(&mut lines)?;
        if pkcs7_name(&b.name) {
            break b;
        }
    };
    if !matches!(pem::cipher_info(&block.header), Ok(None)) {
        return None;
    }
    let mut top = Reader::new(&block.data);
    let mut p7 = top.sequence().ok()?;
    if object(&mut p7)? != PKCS7_SIGNED {
        return None;
    }
    let Some(mut content) = p7.context(0).ok()? else {
        return p7.is_empty().then(Signed::default);
    };
    let out = signed(&mut content)?;
    (content.is_empty() && p7.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The certificates and CRLs of a certs-only PKCS#7 (`openssl
    // crl2pkcs7`) and a signed message's (`openssl smime -sign -outform
    // PEM`) come back in order, as /usr/bin/php8.5's openssl_pkcs7_read
    // returns them (`testdata/p7/expected.txt`, `false` where it fails);
    // the `ffi-` cases (enveloped data, BER, a CRL whose authority key
    // identifier does not decode, one whose distribution point is named
    // relative to its issuer) are left to libcrypto.
    #[test]
    fn reads_as_php_does() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/cert/testdata/p7/");
        let want = std::fs::read_to_string(format!("{dir}expected.txt")).unwrap();
        let mut n = 0;
        for case in want.split("=== ").filter(|c| !c.is_empty()) {
            let (name, text) = case.split_once('\n').unwrap();
            let data = std::fs::read(format!("{dir}{name}.pem")).unwrap();
            let got = read(&data);
            assert_eq!(err::peek_last(), 0, "{name}");
            if name.starts_with("ffi-") || text == "false\n" {
                assert!(got.is_none(), "{name}");
                continue;
            }
            let mut out = String::new();
            let got = got.unwrap();
            for c in &got.certs {
                out.push_str(&String::from_utf8(pem::write_block("CERTIFICATE", b"", c)).unwrap());
            }
            for c in &got.crls {
                out.push_str(&String::from_utf8(pem::write_block("X509 CRL", b"", c)).unwrap());
            }
            assert_eq!(out, text, "{name}");
            n += 1;
        }
        assert!(n >= 12);
    }
}
