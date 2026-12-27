// Derived from OpenSSL 3.0.13 crypto/pkcs7/pk7_asn1.c, crypto/cms/cms_asn1.c,
// crypto/pem/pem_lib.c (PEM_bytes_read_bio, check_pem), crypto/pem/pem_all.c,
// crypto/asn1/x_int64.c, crypto/x509/x_attrib.c and x_crl.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `PEM_read_bio_PKCS7` and `PEM_read_bio_CMS`, and the certificates and
//! CRLs of a signed-data, as `openssl_pkcs7_read` and `openssl_cms_read`
//! take them.
//!
//! [`read`] and [`read_cms`] answer only for a DER signed-data structure,
//! decoded as `d2i_PKCS7`'s or `d2i_CMS_ContentInfo`'s templates decode
//! it; anything else (another content type, BER, an encrypted PEM block,
//! a certificate or revocation choice other than an X.509 one, a structure
//! libcrypto refuses or decodes raising errors) is `None`, and the caller
//! leaves the input to libcrypto, which raises C's errors.

use crate::pk::asn1::{tag, Reader, Tlv};
use crate::pk::{err, pem};

use super::pkcs12::{canonical_cert, canonical_signed};
use super::{crl_info_ok, name_field, object_ok, spki, Cert, Int};

/// `NID_pkcs7_data`'s and `NID_pkcs7_signed`'s OIDs.
const PKCS7_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01];
const PKCS7_SIGNED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02];

/// The structures read: PKCS#7's (`pk7_asn1.c`) or CMS's (`cms_asn1.c`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flavour {
    Pkcs7,
    Cms,
}

/// `check_pem(nm, PEM_STRING_PKCS7)` and `check_pem(nm, PEM_STRING_CMS)`:
/// the block names each reader stops at (some CAs label PKCS#7 as a
/// certificate; CMS is read from PKCS#7 blocks, not the other way round).
fn block_name(f: Flavour, name: &str) -> bool {
    match f {
        Flavour::Pkcs7 => matches!(name, "PKCS7" | "PKCS #7 SIGNED DATA" | "CERTIFICATE"),
        Flavour::Cms => matches!(name, "CMS" | "PKCS7" | "CERTIFICATE"),
    }
}

/// An `ASN1_INTEGER` field.
fn integer(r: &mut Reader<'_>) -> Option<()> {
    Int::decode(r.expect(tag::INTEGER).ok()?.value).map(|_| ())
}

/// A version: PKCS#7's `ASN1_INTEGER`, or CMS's `INT32` (`uint32_c2i`: a
/// value in the range of an `int32_t`; the empty contents it also reads
/// are left to libcrypto).
fn version(f: Flavour, r: &mut Reader<'_>) -> Option<()> {
    match f {
        Flavour::Pkcs7 => integer(r),
        Flavour::Cms => {
            let v = Int::decode(r.expect(tag::INTEGER).ok()?.value)?.int64()?;
            i32::try_from(v).ok().map(|_| ())
        }
    }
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

/// A `PKCS7_SIGNER_INFO` or `CMS_SignerInfo`, whose signer CMS may name
/// by its subject key identifier (`[0] IMPLICIT OCTET STRING`).
fn signer_info(f: Flavour, r: &mut Reader<'_>) -> Option<()> {
    let mut si = r.sequence().ok()?;
    version(f, &mut si)?;
    if f == Flavour::Cms && si.peek_tag() == Some(0x80) {
        si.any().ok()?;
    } else {
        let mut ias = si.sequence().ok()?;
        name_field(&mut ias)?;
        integer(&mut ias)?;
        if !ias.is_empty() {
            return None;
        }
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

/// The inner `contents` PKCS7 of a signed-data (data, with or without its
/// OCTET STRING), or CMS's `EncapsulatedContentInfo` (any type, with an
/// optional OCTET STRING).
fn inner_contents(f: Flavour, r: &mut Reader<'_>) -> Option<()> {
    let mut p = r.sequence().ok()?;
    if object(&mut p)? != PKCS7_DATA && f == Flavour::Pkcs7 {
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

/// A `PKCS7_SIGNED` or `CMS_SignedData`: its certificates and CRLs, in
/// order (CMS's other certificate and revocation choices are left to
/// libcrypto).
fn signed(f: Flavour, r: &mut Reader<'_>) -> Option<Signed> {
    let mut s = r.sequence().ok()?;
    version(f, &mut s)?;
    let mut md = Reader::new(s.expect(tag::SET).ok()?.value);
    while !md.is_empty() {
        algor(&mut md)?;
    }
    inner_contents(f, &mut s)?;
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
        signer_info(f, &mut sis)?;
    }
    s.is_empty().then_some(out)
}

/// `PEM_read_bio_PKCS7` of `data`, then the certificates and CRLs of its
/// signed-data, in order (none when the content is absent). `None` leaves
/// the input to libcrypto; no error is left raised either way.
#[must_use]
pub fn read(data: &[u8]) -> Option<Signed> {
    read_flavour(Flavour::Pkcs7, data)
}

/// `PEM_read_bio_CMS` of `data`, then `CMS_get1_certs` and
/// `CMS_get1_crls` of its signed-data. `None` leaves the input to
/// libcrypto; no error is left raised either way.
#[must_use]
pub fn read_cms(data: &[u8]) -> Option<Signed> {
    read_flavour(Flavour::Cms, data)
}

/// `PEM_read_bio_CMS` of `data` up to its `d2i`: the contents of the
/// first block `check_pem` takes for CMS. `None`, raising nothing, leaves
/// `data` to libcrypto: no such block, an encrypted one, or a block before
/// it libcrypto stops at.
#[must_use]
pub fn cms_pem_block(data: &[u8]) -> Option<Vec<u8>> {
    let mark = err::set_mark();
    let r = cms_pem_block_inner(data);
    if r.is_none() {
        err::pop_to_mark(mark);
    }
    r
}

fn cms_pem_block_inner(data: &[u8]) -> Option<Vec<u8>> {
    let mut lines = pem::Lines::new(data);
    let block = loop {
        let b = pem::read_block(&mut lines)?;
        if block_name(Flavour::Cms, &b.name) {
            break b;
        }
    };
    matches!(pem::cipher_info(&block.header), Ok(None)).then_some(block.data)
}

/// `PEM_read_bio_X509`, and `PEM_ASN1_read_bio` with `d2i_X509` and
/// `PEM_STRING_X509`: the first "CERTIFICATE" block of `data` (or one
/// with the old name "X509 CERTIFICATE", which `check_pem` also takes),
/// decoded. `None`, raising nothing, leaves `data` to libcrypto: no such
/// block, an encrypted one, a block before it libcrypto stops at, or DER
/// that `d2i_X509` would not read as Rust does.
pub fn read_x509(data: &[u8]) -> Option<Cert> {
    let mark = err::set_mark();
    let r = read_x509_inner(data);
    if r.is_none() {
        err::pop_to_mark(mark);
    }
    r
}

fn read_x509_inner(data: &[u8]) -> Option<Cert> {
    let mut lines = pem::Lines::new(data);
    let block = loop {
        let b = pem::read_block(&mut lines)?;
        if matches!(b.name.as_str(), "CERTIFICATE" | "X509 CERTIFICATE") {
            break b;
        }
    };
    if !matches!(pem::cipher_info(&block.header), Ok(None)) {
        return None;
    }
    // d2i_X509 reads the first TLV and leaves what follows.
    let der = canonical_cert(&block.data)?;
    Cert::decode(&der)
}

fn read_flavour(f: Flavour, data: &[u8]) -> Option<Signed> {
    let mark = err::set_mark();
    let r = read_inner(f, data);
    if r.is_none() {
        err::pop_to_mark(mark);
    }
    r
}

fn read_inner(f: Flavour, data: &[u8]) -> Option<Signed> {
    let mut lines = pem::Lines::new(data);
    let block = loop {
        let b = pem::read_block(&mut lines)?;
        if block_name(f, &b.name) {
            break b;
        }
    };
    if !matches!(pem::cipher_info(&block.header), Ok(None)) {
        return None;
    }
    content_info(f, &block.data)
}

/// The signed-data `ContentInfo` at the start of `der`.
fn content_info(f: Flavour, der: &[u8]) -> Option<Signed> {
    let mut top = Reader::new(der);
    let mut p7 = top.sequence().ok()?;
    if object(&mut p7)? != PKCS7_SIGNED {
        return None;
    }
    // CMS's content is not optional.
    let Some(mut content) = p7.context(0).ok()? else {
        return (p7.is_empty() && f == Flavour::Pkcs7).then(Signed::default);
    };
    let out = signed(f, &mut content)?;
    (content.is_empty() && p7.is_empty()).then_some(out)
}

/// `d2i_PKCS7` of `der` reading a signed-data structure as Rust reads it
/// (see the module notes): its certificates and CRLs. `None`, raising
/// nothing, for anything else.
pub(super) fn decode_signed(der: &[u8]) -> Option<Signed> {
    let mark = err::set_mark();
    let r = content_info(Flavour::Pkcs7, der);
    if r.is_none() {
        err::pop_to_mark(mark);
    }
    r
}

/// `d2i_CMS_ContentInfo` of `der` reading a signed-data structure as
/// Rust reads it (see the module notes). `None`, raising nothing, for
/// anything else.
pub(super) fn decode_signed_cms(der: &[u8]) -> Option<Signed> {
    let mark = err::set_mark();
    let r = content_info(Flavour::Cms, der);
    if r.is_none() {
        err::pop_to_mark(mark);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compares `read` over `testdata/<dir>/` with what /usr/bin/php8.5
    /// returned (`expected.txt`: the PEM blocks, or `false`); returns the
    /// count of cases read in Rust. The `ffi-` cases must be left to
    /// libcrypto.
    fn compare(dir: &str, read: fn(&[u8]) -> Option<Signed>) -> usize {
        let dir = format!("{}/src/cert/testdata/{dir}/", env!("CARGO_MANIFEST_DIR"));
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
        n
    }

    // The certificates and CRLs of a certs-only PKCS#7 (`openssl
    // crl2pkcs7`) and a signed message's (`openssl smime -sign -outform
    // PEM`) come back in order, as openssl_pkcs7_read returns them; the
    // `ffi-` cases (enveloped data, BER, a CRL whose authority key
    // identifier does not decode, one whose distribution point is named
    // relative to its issuer) are left to libcrypto.
    #[test]
    fn reads_as_php_does() {
        assert!(compare("p7", read) >= 12);
    }

    // openssl_cms_read over `openssl cms -sign` output (signers named by
    // issuer and serial or by key identifier, another eContentType, no
    // certificates) and PKCS#7 and CMS blocks; a "PKCS #7 SIGNED DATA"
    // block is not CMS, and CMS's content is not optional.
    #[test]
    fn reads_cms_as_php_does() {
        assert!(compare("cms", read_cms) >= 9);
    }

    /// `PEM_read_bio_X509` over `data`: libcrypto's DER, or `None`.
    fn libcrypto_x509(data: &[u8]) -> Option<Vec<u8>> {
        let bio = crate::ffi::Bio::mem_buf(data)?;
        let x = crate::ffi::X509Cert::read_pem(&bio);
        crate::ffi::err_clear();
        x?.to_der()
    }

    #[test]
    fn reads_certificates_as_libcrypto_does() {
        let dir = format!("{}/src/cert/testdata/", env!("CARGO_MANIFEST_DIR"));
        let mut blocks = Vec::new();
        for f in [
            "dh", "dsa", "ec", "ed448", "exts", "pol", "pss1", "rsapssr2",
        ] {
            let text = std::fs::read_to_string(format!("{dir}{f}.pem")).unwrap();
            for b in text.split_inclusive("-----END CERTIFICATE-----\n") {
                if b.contains("-----BEGIN CERTIFICATE-----") {
                    blocks.push(b.to_owned());
                }
            }
        }
        assert!(blocks.len() > 30, "{}", blocks.len());
        let first = blocks[0].clone();
        let body = first
            .split_once("-----BEGIN CERTIFICATE-----\n")
            .unwrap()
            .1
            .split_once("-----END CERTIFICATE-----")
            .unwrap()
            .0
            .to_owned();
        let der = pem::decode_base64(body.replace('\n', "").as_bytes()).unwrap();
        let mut junk = der.clone();
        junk.extend_from_slice(&[0x05, 0x00]);
        let reblock = |name: &str, header: &[u8], d: &[u8]| {
            String::from_utf8(pem::write_block(name, header, d)).unwrap()
        };
        // Read here, as libcrypto reads them.
        let rust = [
            format!("leading text\n{first}"),
            reblock("X509 CERTIFICATE", b"", &der),
            reblock("CERTIFICATE", b"", &junk),
            format!("{}{first}", reblock("PRIVATE KEY", b"", b"\x30\x00")),
            format!("{first}garbage after"),
        ];
        // Left to libcrypto.
        let ffi = [
            reblock("TRUSTED CERTIFICATE", b"", &der),
            reblock(
                "CERTIFICATE",
                b"Proc-Type: 4,ENCRYPTED\nDEK-Info: DES-CBC,0011223344556677\n",
                &der,
            ),
            reblock("CERTIFICATE", b"", &der[..der.len() - 1]),
            "no PEM here".to_owned(),
            String::new(),
        ];
        let mut n = 0;
        for b in blocks.iter().chain(&rust) {
            let got = read_x509(b.as_bytes());
            assert_eq!(err::peek_last(), 0);
            if let Some(c) = got {
                assert_eq!(Some(c.der), libcrypto_x509(b.as_bytes()), "{b}");
                n += 1;
            }
        }
        assert!(n >= blocks.len() * 9 / 10, "{n} of {}", blocks.len());
        for b in &rust {
            assert!(read_x509(b.as_bytes()).is_some(), "{b}");
        }
        for b in &ffi {
            assert!(read_x509(b.as_bytes()).is_none(), "{b}");
            assert_eq!(err::peek_last(), 0);
        }
    }
}
