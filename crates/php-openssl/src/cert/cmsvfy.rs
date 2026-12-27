// Derived from OpenSSL 3.0.13 crypto/cms/cms_smime.c (CMS_verify,
// cms_copy_content, check_content), crypto/cms/cms_sd.c
// (CMS_set1_signers_certs, CMS_SignerInfo_verify,
// CMS_SignerInfo_verify_content, CMS_get0_signers), crypto/cms/cms_att.c
// (ossl_cms_si_check_attributes), crypto/cms/cms_lib.c (CMS_dataInit,
// ossl_cms_DigestAlgorithm_find_ctx, ossl_cms_ias_cert_cmp,
// ossl_cms_keyid_cert_cmp), crypto/cms/cms_rsa.c (rsa_cms_verify),
// crypto/cms/cms_asn1.c and crypto/x509/x509_att.c
// (X509at_get0_data_by_OBJ).
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `CMS_verify` of the signed data `PEM_read_bio_CMS`, `d2i_CMS_bio` or
//! `SMIME_read_CMS` read.
//!
//! [`Received::decode`] holds a structure only where
//! `d2i_CMS_ContentInfo` reads it as Rust does and `i2d_CMS_ContentInfo`
//! gives the input back (data content, certificates alone, no CRLs), so
//! the attributes signed are in the order read and `PEM_write_bio_CMS`
//! writes the input. [`verify`] leaves to libcrypto ([`Unsupported`]) the
//! digests not listed in [`super::p7verify`], keys other than RSA, DSA and
//! EC, RSASSA-PSS signatures, `CMS_CADES` checks, digests a signer names that
//! the structure does not list, and what `X509_verify_cert`'s port leaves
//! to it.

use crate::evp::digest::Md;
use crate::pk::asn1::{tag, Reader, Writer};
use crate::pk::{err, Pkey};

use super::p7::signer_supported;
use super::p7verify::{algor, attributes, md_of_nid, set_of, Attribute};
use super::smime::{self, Source};
use super::vfy::{self, Entry, Store, Unsupported};
use super::{purpose, Cert, Int, Name};

/// `ERR_LIB_CMS`.
const LIB_CMS: u32 = 46;

/// `CMS_R_*` of verification.
mod reason {
    pub const CERTIFICATE_VERIFY_ERROR: u32 = 100;
    pub const CONTENT_VERIFY_ERROR: u32 = 109;
    pub const ERROR_READING_MESSAGEDIGEST_ATTRIBUTE: u32 = 114;
    pub const MESSAGEDIGEST_ATTRIBUTE_WRONG_LENGTH: u32 = 120;
    pub const NO_CONTENT: u32 = 127;
    pub const NO_SIGNERS: u32 = 135;
    pub const SIGNER_CERTIFICATE_NOT_FOUND: u32 = 138;
    pub const SMIME_TEXT_ERROR: u32 = 140;
    pub const VERIFICATION_FAILURE: u32 = 158;
    pub const ATTRIBUTE_ERROR: u32 = 161;
}

/// The `CMS_*` flags `CMS_verify` reads beyond [`smime::flags`].
mod cflags {
    pub const NO_CONTENT_VERIFY: u32 = 0x4;
    pub const NO_ATTR_VERIFY: u32 = 0x8;
    pub const NO_SIGNER_CERT_VERIFY: u32 = 0x20;
    pub const CADES: u32 = 0x0010_0000;
}

const NID_RSA_ENCRYPTION: i32 = 6;
const NID_PKCS7_DATA: i32 = 21;
const NID_PKCS7_SIGNED: i32 = 22;
const NID_MESSAGE_DIGEST: i32 = 51;
const NID_RSASSA_PSS: i32 = 912;
const PKEY_RSA: i32 = 6;

/// `X509_PURPOSE_SMIME_SIGN` and `X509_TRUST_EMAIL`, which the
/// `"smime_sign"` parameters set.
const SMIME_SIGN: (i32, i32) = (4, 4);

/// `CMS_ATTR_F_*`.
const ATTR_SIGNED: u32 = 0x01;
const ATTR_UNSIGNED: u32 = 0x02;
const ATTR_REQUIRED_COND: u32 = 0x10;
const ATTR_ONLY_ONE: u32 = 0x20;
const ATTR_ONE_ATTR_VALUE: u32 = 0x40;

/// `cms_attribute_properties`: contentType, messageDigest, signingTime,
/// countersignature, and ESS's signingCertificate, signingCertificateV2
/// and receiptRequest.
const ATTRIBUTE_PROPERTIES: [(i32, u32); 7] = [
    (
        50,
        ATTR_SIGNED | ATTR_ONLY_ONE | ATTR_ONE_ATTR_VALUE | ATTR_REQUIRED_COND,
    ),
    (
        51,
        ATTR_SIGNED | ATTR_ONLY_ONE | ATTR_ONE_ATTR_VALUE | ATTR_REQUIRED_COND,
    ),
    (52, ATTR_SIGNED | ATTR_ONLY_ONE | ATTR_ONE_ATTR_VALUE),
    (53, ATTR_UNSIGNED),
    (223, ATTR_SIGNED | ATTR_ONLY_ONE | ATTR_ONE_ATTR_VALUE),
    (1086, ATTR_SIGNED | ATTR_ONLY_ONE | ATTR_ONE_ATTR_VALUE),
    (212, ATTR_SIGNED | ATTR_ONLY_ONE | ATTR_ONE_ATTR_VALUE),
];

fn oid(nid: i32) -> &'static [u8] {
    crate::obj::nid2der(nid).unwrap_or_default()
}

/// A `CMS_SignerIdentifier`.
#[derive(Debug, Clone)]
enum Sid {
    IssuerSerial(Name, Int),
    KeyId(Vec<u8>),
}

/// A `CMS_SignerInfo` as `CMS_verify` uses it.
#[derive(Debug, Clone)]
struct SignerInfo {
    sid: Sid,
    /// `digestAlgorithm`'s NID.
    md: i32,
    /// The signed attributes (`None`: absent).
    signed: Option<Vec<Attribute>>,
    /// Their `CMS_Attributes_Verify` encoding: a SET of them in the order
    /// read.
    signed_der: Vec<u8>,
    /// The unsigned attributes (`None`: absent).
    unsigned: Option<Vec<Attribute>>,
    /// `signatureAlgorithm`'s NID.
    sig_alg: i32,
    signature: Vec<u8>,
}

/// A signed-data `CMS_ContentInfo` as `d2i_CMS_ContentInfo` reads it.
#[derive(Debug, Clone)]
pub struct Received {
    /// The encoding, which `i2d_CMS_ContentInfo` gives back.
    pub der: Vec<u8>,
    /// The NIDs of `digestAlgorithms`, in order.
    md_algs: Vec<i32>,
    /// `eContent`; `None` for a detached signature.
    content: Option<Vec<u8>>,
    /// The certificates' encodings; `None` when the field is absent.
    certs: Option<Vec<Vec<u8>>>,
    signers: Vec<SignerInfo>,
}

/// The attributes of an implicitly tagged SET OF.
struct AttrSet {
    /// As read.
    attrs: Vec<Attribute>,
    /// Their `CMS_Attributes_Verify` encoding: a SET of them in the order
    /// read.
    verify_der: Vec<u8>,
    /// Their `i2d` encoding: sorted, under the field's tag.
    der: Vec<u8>,
}

/// The attributes of the field tagged `tag_byte`, if it is next.
fn attribute_set(r: &mut Reader<'_>, tag_byte: u8) -> Result<Option<AttrSet>, ()> {
    if r.peek_tag() != Some(tag_byte) {
        return Ok(None);
    }
    let t = r.any().map_err(|_| ())?;
    let (attrs, enc) = attributes(&t).ok_or(())?;
    let mut v = Writer::new();
    v.cons(tag::SET, |w| {
        for a in &enc {
            w.raw(a);
        }
    });
    let mut sorted: Vec<&Vec<u8>> = enc.iter().collect();
    sorted.sort();
    let mut s = Writer::new();
    s.cons(tag_byte, |w| {
        for a in sorted {
            w.raw(a);
        }
    });
    Ok(Some(AttrSet {
        attrs,
        verify_der: v.finish(),
        der: s.finish(),
    }))
}

/// A `CMS_SignerInfo` and its `i2d` encoding.
fn signer_info(r: &mut Reader<'_>) -> Option<(SignerInfo, Vec<u8>)> {
    let mut si = r.sequence().ok()?;
    let version = si.expect(tag::INTEGER).ok()?.value;
    let mut w = Writer::new();
    let mut body = Writer::new();
    body.tlv(tag::INTEGER, version);
    let sid = if si.peek_tag() == Some(0x80) {
        let k = si.any().ok()?.value.to_vec();
        body.tlv(0x80, &k);
        Sid::KeyId(k)
    } else {
        let mut ias = si.sequence().ok()?;
        let name = ias.any().ok()?;
        let issuer = Name::decode(&name)?;
        let serial_c = ias.expect(tag::INTEGER).ok()?.value;
        let serial = Int::decode(serial_c)?;
        if !ias.is_empty() {
            return None;
        }
        // The name keeps the encoding it was read from.
        body.seq(|w| {
            w.raw(name.raw).tlv(tag::INTEGER, serial_c);
        });
        Sid::IssuerSerial(issuer, serial)
    };
    let (md, md_enc) = algor(&mut si)?;
    body.raw(&md_enc);
    let signed = attribute_set(&mut si, 0xa0).ok()?;
    let (sig_alg, sig_enc) = algor(&mut si)?;
    let signature = si.octets().ok()?.to_vec();
    let unsigned = attribute_set(&mut si, 0xa1).ok()?;
    if !si.is_empty() {
        return None;
    }
    if let Some(a) = &signed {
        body.raw(&a.der);
    }
    body.raw(&sig_enc).octets(&signature);
    if let Some(a) = &unsigned {
        body.raw(&a.der);
    }
    let body = body.finish();
    w.seq(|w| {
        w.raw(&body);
    });
    let (signed, signed_der) = match signed {
        Some(a) => (Some(a.attrs), a.verify_der),
        None => (None, Vec::new()),
    };
    Some((
        SignerInfo {
            sid,
            md,
            signed,
            signed_der,
            unsigned: unsigned.map(|a| a.attrs),
            sig_alg,
            signature,
        },
        w.finish(),
    ))
}

impl Received {
    /// `d2i_CMS_ContentInfo` of `der`, a signed-data structure with data
    /// content, certificates alone and no CRLs that
    /// `i2d_CMS_ContentInfo` encodes as `der`; `None` (nothing raised)
    /// for anything else.
    #[must_use]
    pub fn decode(der: &[u8]) -> Option<Received> {
        super::pkcs7::decode_signed_cms(der)?;
        let mut top = Reader::new(der);
        let ci = top.expect(tag::SEQUENCE).ok()?;
        let mut ci = Reader::new(ci.value);
        if ci.oid().ok()? != oid(NID_PKCS7_SIGNED) {
            return None;
        }
        let mut c = ci.context(0).ok()??;
        let mut sd = c.sequence().ok()?;
        if !top.is_empty() || !ci.is_empty() || !c.is_empty() {
            return None;
        }
        let version = sd.expect(tag::INTEGER).ok()?.value;
        let mut md_set = Reader::new(sd.expect(tag::SET).ok()?.value);
        let (mut md_algs, mut md_enc) = (Vec::new(), Vec::new());
        while !md_set.is_empty() {
            let (nid, e) = algor(&mut md_set)?;
            md_algs.push(nid);
            md_enc.push(e);
        }
        let mut inner = sd.sequence().ok()?;
        if inner.oid().ok()? != oid(NID_PKCS7_DATA) {
            return None;
        }
        let content = match inner.context(0).ok()? {
            Some(mut o) => {
                let v = o.octets().ok()?.to_vec();
                if !o.is_empty() {
                    return None;
                }
                Some(v)
            }
            None => None,
        };
        if !inner.is_empty() {
            return None;
        }
        let certs = if sd.peek_tag() == Some(0xa0) {
            let mut l = Reader::new(sd.any().ok()?.value);
            let mut v = Vec::new();
            while !l.is_empty() {
                let raw = l.expect(tag::SEQUENCE).ok()?.raw;
                v.push(super::pkcs12::canonical_cert(raw)?);
            }
            Some(v)
        } else {
            None
        };
        if sd.peek_tag() == Some(0xa1) {
            return None;
        }
        let mut si_set = Reader::new(sd.expect(tag::SET).ok()?.value);
        let (mut signers, mut si_enc) = (Vec::new(), Vec::new());
        while !si_set.is_empty() {
            let (si, e) = signer_info(&mut si_set)?;
            signers.push(si);
            si_enc.push(e);
        }
        if !sd.is_empty() {
            return None;
        }
        let mut w = Writer::new();
        w.seq(|w| {
            w.oid(oid(NID_PKCS7_SIGNED)).cons(0xa0, |w| {
                w.seq(|w| {
                    w.tlv(tag::INTEGER, version);
                    set_of(w, &md_enc);
                    w.seq(|w| {
                        w.oid(oid(NID_PKCS7_DATA));
                        if let Some(c) = &content {
                            w.cons(0xa0, |w| {
                                w.octets(c);
                            });
                        }
                    });
                    if let Some(cs) = &certs {
                        let mut v: Vec<&Vec<u8>> = cs.iter().collect();
                        v.sort();
                        w.cons(0xa0, |w| {
                            for c in v {
                                w.raw(c);
                            }
                        });
                    }
                    set_of(w, &si_enc);
                });
            });
        });
        if w.finish() != der {
            return None;
        }
        Some(Received {
            der: der.to_vec(),
            md_algs,
            content,
            certs,
            signers,
        })
    }
}

/// What `CMS_verify` did: its result, what it wrote to `out`, and the
/// encodings of the certificates `CMS_get0_signers` gives (once it
/// succeeded).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub out: Vec<u8>,
    pub signers: Vec<Vec<u8>>,
}

/// `CMS_SignerInfo_cert_cmp(si, cert) == 0`.
fn cert_matches(sid: &Sid, cert: &Cert) -> Result<bool, Unsupported> {
    match sid {
        Sid::IssuerSerial(issuer, serial) => {
            Ok(issuer.cmp_name(&cert.issuer).is_eq() && *serial == cert.serial)
        }
        // X509_get0_subject_key_id: none once caching the extensions
        // failed, which raises an error (left to libcrypto).
        Sid::KeyId(k) => match purpose::subject_key_id(cert) {
            Ok(Some(skid)) => Ok(skid == *k),
            Ok(None) => Ok(false),
            Err(_) => Err(Unsupported),
        },
    }
}

/// `CMS_set1_signers_certs`: for each signer, the first certificate that
/// matches among `certs`, else (unless `CMS_NOINTERN`) among the
/// structure's own; `None` unless all are found.
fn signer_certs<'a>(
    cms: &Received,
    others: Option<&'a [Entry]>,
    own: Option<&'a [Entry]>,
    flags: u32,
) -> Result<Option<Vec<&'a Entry>>, Unsupported> {
    let find = |sid: &Sid, l: Option<&'a [Entry]>| -> Result<Option<&'a Entry>, Unsupported> {
        for e in l.unwrap_or_default() {
            if cert_matches(sid, e.parts().0)? {
                return Ok(Some(e));
            }
        }
        Ok(None)
    };
    let mut out = Vec::new();
    for si in &cms.signers {
        let mut found = find(&si.sid, others)?;
        if found.is_none() && flags & smime::flags::NOINTERN == 0 {
            found = find(&si.sid, own)?;
        }
        let Some(e) = found else {
            return Ok(None);
        };
        out.push(e);
    }
    Ok(Some(out))
}

/// `cms_check_attribute` of one entry of [`ATTRIBUTE_PROPERTIES`].
fn check_attribute(nid: i32, flags: u32, ty: u32, attrs: Option<&[Attribute]>) -> bool {
    let attrs = attrs.unwrap_or_default();
    let o = oid(nid);
    let mut found = attrs.iter().filter(|a| a.oid == o);
    match found.next() {
        // Allowed here, once if only one may be, with one value if only
        // one may be, and with some.
        Some(at) => {
            let count = at.values.len();
            flags & ty != 0
                && (flags & ATTR_ONLY_ONE == 0 || found.next().is_none())
                && (flags & ATTR_ONE_ATTR_VALUE == 0 || count == 1)
                && count != 0
        }
        // A missing attribute is required among others.
        None => attrs.is_empty() || flags & ATTR_REQUIRED_COND == 0 || flags & ty == 0,
    }
}

/// `ossl_cms_si_check_attributes`.
fn check_attributes(si: &SignerInfo) -> bool {
    ATTRIBUTE_PROPERTIES.iter().all(|&(nid, flags)| {
        check_attribute(nid, flags, ATTR_SIGNED, si.signed.as_deref())
            && check_attribute(nid, flags, ATTR_UNSIGNED, si.unsigned.as_deref())
    })
}

/// The signer's key, as `X509_get_pubkey` gives it, if this crate
/// verifies with it.
fn signer_key(cert: &Cert) -> Result<Pkey, Unsupported> {
    let mark = err::set_mark();
    let key = Pkey::from_spki(&cert.spki);
    err::pop_to_mark(mark);
    let key = key.ok_or(Unsupported)?;
    if signer_supported(&key) {
        Ok(key)
    } else {
        Err(Unsupported)
    }
}

/// `cms_sd_asn1_ctrl(si, 1)`: `rsa_cms_verify` for RSA keys (RSASSA-PSS
/// signatures are libcrypto's), nothing for DSA and EC ones.
fn asn1_ctrl_verify(si: &SignerInfo, key: &Pkey) -> Result<bool, Unsupported> {
    if super::verify::key_type(key) != PKEY_RSA {
        return Ok(true);
    }
    if si.sig_alg == NID_RSASSA_PSS {
        return Err(Unsupported);
    }
    Ok(si.sig_alg == NID_RSA_ENCRYPTION
        || super::verify::find_sigid_algs(si.sig_alg)
            .is_some_and(|(_, pk)| pk == NID_RSA_ENCRYPTION))
}

/// `CMS_SignerInfo_verify`: the signature of the signed attributes; 1, or
/// 0 or -1 with the error raised.
fn signer_info_verify(si: &SignerInfo, key: &Pkey) -> Result<i32, Unsupported> {
    if !check_attributes(si) {
        err::raise(LIB_CMS, reason::ATTRIBUTE_ERROR);
        return Ok(-1);
    }
    let a = md_of_nid(si.md).ok_or(Unsupported)?;
    let md = crate::asym::sign_init(Some(Md::Provided(a)), key).ok_or(Unsupported)?;
    if !asn1_ctrl_verify(si, key)? {
        return Ok(-1);
    }
    let r = crate::asym::digest_verify(md, key, &si.signature, &si.signed_der, None);
    if r <= 0 {
        err::raise(LIB_CMS, reason::VERIFICATION_FAILURE);
    }
    Ok(r)
}

/// `CMS_SignerInfo_verify_content` over the content `data`: 1, or 0 or -1
/// with the error raised.
fn signer_info_verify_content(
    si: &SignerInfo,
    key: &Pkey,
    data: &[u8],
    md_algs: &[i32],
) -> Result<i32, Unsupported> {
    use reason as r;
    // CMS_signed_get0_data_by_OBJ(si, messageDigest, -3, OCTET STRING):
    // the only such attribute, with one value (another type raises
    // X509_R_WRONG_TYPE: left to libcrypto).
    let os = match si.signed.as_deref() {
        Some(attrs) => {
            let o = oid(NID_MESSAGE_DIGEST);
            let mut found = attrs.iter().filter(|a| a.oid == o);
            let value = match (found.next(), found.next()) {
                (Some(at), None) if at.values.len() == 1 => Some(&at.values[0]),
                _ => None,
            };
            let Some(value) = value else {
                err::raise(LIB_CMS, r::ERROR_READING_MESSAGEDIGEST_ATTRIBUTE);
                return Ok(-1);
            };
            let t = Reader::new(value).any().map_err(|_| Unsupported)?;
            if t.tag != tag::OCTET_STRING {
                return Err(Unsupported);
            }
            Some(t.value.to_vec())
        }
        None => None,
    };
    // ossl_cms_DigestAlgorithm_find_ctx: the digest BIO of the signer's
    // digest (one matched by its key type is libcrypto's).
    if !md_algs.contains(&si.md) {
        return Err(Unsupported);
    }
    let a = md_of_nid(si.md).ok_or(Unsupported)?;
    if let Some(os) = os {
        let mval = Md::Provided(a).digest(data).ok_or(Unsupported)?;
        if mval.len() != os.len() {
            err::raise(LIB_CMS, r::MESSAGEDIGEST_ATTRIBUTE_WRONG_LENGTH);
            return Ok(-1);
        }
        if mval != os {
            err::raise(LIB_CMS, r::VERIFICATION_FAILURE);
            return Ok(0);
        }
        return Ok(1);
    }
    // EVP_PKEY_verify of the digest, with the signature digest set.
    let md = crate::asym::sign_init(Some(Md::Provided(a)), key).ok_or(Unsupported)?;
    if !asn1_ctrl_verify(si, key)? {
        return Ok(-1);
    }
    if crate::asym::digest_verify(md, key, &si.signature, data, None) <= 0 {
        err::raise(LIB_CMS, r::VERIFICATION_FAILURE);
        return Ok(0);
    }
    Ok(1)
}

/// `CMS_verify(cms, certs, store, dcont, out, flags)` at the time `now`:
/// `others` the `certs` argument, `store` the CA store (needed unless
/// `CMS_NO_SIGNER_CERT_VERIFY`), `dcont` the detached content and the
/// BIO it is read from, `out` whether there is an output BIO.
///
/// # Errors
///
/// [`Unsupported`] when libcrypto must verify; errors raised here may
/// then be queued, and the caller drops them.
pub fn verify(
    cms: &Received,
    others: Option<&[Entry]>,
    store: Option<&mut Store>,
    dcont: Option<(&[u8], Source)>,
    out: bool,
    flags: u32,
    now: i64,
) -> Result<Outcome, Unsupported> {
    use reason as r;
    let failed = |reason, out: Vec<u8>| {
        err::raise(LIB_CMS, reason);
        Ok(Outcome {
            ok: false,
            out,
            signers: Vec::new(),
        })
    };
    let quiet = |out: Vec<u8>| {
        Ok(Outcome {
            ok: false,
            out,
            signers: Vec::new(),
        })
    };
    if flags & cflags::CADES != 0 {
        return Err(Unsupported);
    }
    // check_content.
    if dcont.is_none() && cms.content.is_none() {
        return failed(r::NO_CONTENT, Vec::new());
    }
    if cms.signers.is_empty() {
        return failed(r::NO_SIGNERS, Vec::new());
    }
    let own = match &cms.certs {
        Some(v) => Some(
            v.iter()
                .map(|d| Entry::from_der(d))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        None => None,
    };
    let Some(signers) = signer_certs(cms, others, own.as_deref(), flags)? else {
        return failed(r::SIGNER_CERTIFICATE_NOT_FOUND, Vec::new());
    };
    let keys = signers
        .iter()
        .map(|e| signer_key(e.parts().0))
        .collect::<Result<Vec<_>, _>>()?;
    if flags & cflags::NO_SIGNER_CERT_VERIFY == 0 {
        let store = store.ok_or(Unsupported)?;
        // CMS_get1_certs: none when the structure has no certificate.
        let untrusted = own.as_deref().filter(|v| !v.is_empty());
        for e in &signers {
            let (leaf, cache) = e.parts();
            if vfy::verify_cert(store, leaf, cache, untrusted, SMIME_SIGN, now)?.result <= 0 {
                return failed(r::CERTIFICATE_VERIFY_ERROR, Vec::new());
            }
        }
    }
    if flags & cflags::NO_ATTR_VERIFY == 0 {
        for (si, key) in cms.signers.iter().zip(&keys) {
            if si.signed.is_some() && signer_info_verify(si, key)? <= 0 {
                return quiet(Vec::new());
            }
        }
    }
    // CMS_dataInit: a digest BIO for each algorithm.
    for &nid in &cms.md_algs {
        md_of_nid(nid).ok_or(Unsupported)?;
    }
    // Without CMS_BINARY, detached content is canonicalised as it is
    // written through the digests; else the content is read as it is.
    let data = match dcont {
        Some((d, src)) if flags & smime::flags::BINARY == 0 => {
            smime::crlf_copy(src, d, flags & !smime::flags::TEXT)
        }
        Some((d, _)) => d.to_vec(),
        None => cms.content.clone().unwrap_or_default(),
    };
    // cms_get_text_bio: a null BIO without out, whose SMIME_text finds no
    // headers.
    let written = if flags & smime::flags::TEXT != 0 {
        let Some(t) = smime::text(if out { &data } else { &[] }) else {
            return failed(r::SMIME_TEXT_ERROR, Vec::new());
        };
        t
    } else if out {
        data.clone()
    } else {
        Vec::new()
    };
    if flags & cflags::NO_CONTENT_VERIFY == 0 {
        for (si, key) in cms.signers.iter().zip(&keys) {
            if signer_info_verify_content(si, key, &data, &cms.md_algs)? <= 0 {
                return failed(r::CONTENT_VERIFY_ERROR, written);
            }
        }
    }
    Ok(Outcome {
        ok: true,
        out: written,
        signers: signers.iter().map(|e| e.parts().0.der.clone()).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // The NIDs of cms_attribute_properties.
    #[test]
    fn attribute_nids() {
        let names: Vec<&str> = ATTRIBUTE_PROPERTIES
            .iter()
            .map(|(nid, _)| crate::obj::nid2sn(*nid).unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "contentType",
                "messageDigest",
                "signingTime",
                "countersignature",
                "id-smime-aa-signingCertificate",
                "id-smime-aa-signingCertificateV2",
                "id-smime-aa-receiptRequest"
            ]
        );
        assert_eq!(crate::obj::nid2sn(NID_RSASSA_PSS), Some("RSASSA-PSS"));
    }
}
