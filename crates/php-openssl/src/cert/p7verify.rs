// Derived from OpenSSL 3.0.13 crypto/pkcs7/pk7_smime.c (PKCS7_verify,
// PKCS7_get0_signers), crypto/pkcs7/pk7_doit.c (PKCS7_dataInit,
// PKCS7_signatureVerify, PKCS7_digest_from_attributes), crypto/pkcs7/pk7_lib.c
// (PKCS7_get_detached), crypto/pkcs7/pk7_asn1.c, crypto/x509/x509_cmp.c
// (X509_find_by_issuer_and_serial) and crypto/evp/p_verify.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `PKCS7_verify` of the signed data `SMIME_read_PKCS7` read.
//!
//! [`Received::decode`] holds a structure only where `d2i_PKCS7` reads it
//! as Rust does and `i2d_PKCS7` gives the input back (data content, no
//! CRLs), so the order of its sets, the attributes signed and the
//! encoding `PEM_write_bio_PKCS7` writes are the input's. [`verify`]
//! leaves to libcrypto ([`Unsupported`]) the digests not listed here,
//! keys other than RSA, DSA and EC, and what `X509_verify_cert`'s port
//! leaves to it.

use crate::evp::digest::{Md, MdAlg};
use crate::pk::asn1::{tag, Reader, Tlv, Writer};
use crate::pk::{err, Pkey};

use super::p7::{signer_supported, LIB_PKCS7};
use super::smime::{self, flags};
use super::vfy::{self, Entry, Store, Unsupported};
use super::{object_ok, spki, Cert, Int, Name};

/// `PKCS7_R_*` of verification.
mod reason {
    pub const DIGEST_FAILURE: u32 = 101;
    pub const SIGNATURE_FAILURE: u32 = 105;
    pub const UNABLE_TO_FIND_MESSAGE_DIGEST: u32 = 108;
    pub const CERTIFICATE_VERIFY_ERROR: u32 = 117;
    pub const CONTENT_AND_DATA_PRESENT: u32 = 118;
    pub const NO_CONTENT: u32 = 122;
    pub const NO_SIGNATURES_ON_DATA: u32 = 123;
    pub const SIGNER_CERTIFICATE_NOT_FOUND: u32 = 128;
    pub const SMIME_TEXT_ERROR: u32 = 129;
}

const NID_PKCS7_DATA: i32 = 21;
const NID_PKCS7_SIGNED: i32 = 22;
const NID_MESSAGE_DIGEST: i32 = 51;

/// `X509_PURPOSE_SMIME_SIGN` and `X509_TRUST_EMAIL`, which the
/// `"smime_sign"` parameters set.
const SMIME_SIGN: (i32, i32) = (4, 4);

/// The digests `PKCS7_dataInit` fetches by an algorithm's long name here,
/// with the NID `EVP_MD_get_type` gives each (its OID's); the others are
/// left to libcrypto.
const DIGESTS: [(i32, MdAlg); 10] = [
    (4, MdAlg::Md5),
    (64, MdAlg::Sha1),
    (675, MdAlg::Sha224),
    (672, MdAlg::Sha256),
    (673, MdAlg::Sha384),
    (674, MdAlg::Sha512),
    (1096, MdAlg::Sha3_224),
    (1097, MdAlg::Sha3_256),
    (1098, MdAlg::Sha3_384),
    (1099, MdAlg::Sha3_512),
];

pub(super) fn md_of_nid(nid: i32) -> Option<MdAlg> {
    DIGESTS.iter().find(|(n, _)| *n == nid).map(|(_, a)| *a)
}

fn oid(nid: i32) -> &'static [u8] {
    crate::obj::nid2der(nid).unwrap_or_default()
}

/// One `X509_ATTRIBUTE`: its type and its values' encodings, in the
/// order read.
#[derive(Debug, Clone)]
pub(super) struct Attribute {
    pub(super) oid: Vec<u8>,
    pub(super) values: Vec<Vec<u8>>,
}

/// A `PKCS7_SIGNER_INFO` as `PKCS7_verify` uses it.
#[derive(Debug, Clone)]
struct SignerInfo {
    issuer: Name,
    serial: Int,
    /// `digest_alg`'s NID.
    md: i32,
    /// The authenticated attributes (`None`: absent).
    auth: Option<Vec<Attribute>>,
    /// Their `PKCS7_ATTR_VERIFY` encoding: a SET of them in the order
    /// read.
    auth_der: Vec<u8>,
    enc_digest: Vec<u8>,
}

/// A signed-data `PKCS7` as `d2i_PKCS7` reads it.
#[derive(Debug, Clone)]
pub struct Received {
    /// The encoding, which `i2d_PKCS7` gives back.
    pub der: Vec<u8>,
    /// The NIDs of `md_algs`, in order.
    md_algs: Vec<i32>,
    /// The content's octets; `None` for a detached signature.
    content: Option<Vec<u8>>,
    /// The certificates' encodings; `None` when the field is absent.
    certs: Option<Vec<Vec<u8>>>,
    signers: Vec<SignerInfo>,
}

/// A SET OF as `i2d` writes it: the encodings sorted.
pub(super) fn set_of(w: &mut Writer, items: &[Vec<u8>]) {
    let mut v: Vec<&Vec<u8>> = items.iter().collect();
    v.sort();
    w.cons(tag::SET, |w| {
        for i in v {
            w.raw(i);
        }
    });
}

/// An `X509_ALGOR`: its algorithm's NID and its `i2d` encoding.
pub(super) fn algor(r: &mut Reader<'_>) -> Option<(i32, Vec<u8>)> {
    let mut a = r.sequence().ok()?;
    let o = a.oid().ok()?;
    if !object_ok(o) {
        return None;
    }
    let param = if a.is_empty() {
        None
    } else {
        let t = a.any().ok()?;
        let (used, enc) = spki::any(t.raw)?;
        if used != t.raw.len() {
            return None;
        }
        Some(enc)
    };
    if !a.is_empty() {
        return None;
    }
    let mut w = Writer::new();
    w.seq(|w| {
        w.oid(o);
        if let Some(p) = &param {
            w.raw(p);
        }
    });
    Some((crate::obj::obj2nid(o), w.finish()))
}

/// The `X509_ATTRIBUTE`s of an implicitly tagged list: as read, and each
/// one's `i2d` encoding.
pub(super) fn attributes(t: &Tlv<'_>) -> Option<(Vec<Attribute>, Vec<Vec<u8>>)> {
    let mut l = Reader::new(t.value);
    let (mut out, mut enc) = (Vec::new(), Vec::new());
    while !l.is_empty() {
        let mut a = l.sequence().ok()?;
        let o = a.oid().ok()?;
        if !object_ok(o) {
            return None;
        }
        let mut set = Reader::new(a.expect(tag::SET).ok()?.value);
        let (mut values, mut venc) = (Vec::new(), Vec::new());
        while !set.is_empty() {
            let v = set.any().ok()?;
            let (used, e) = spki::any(v.raw)?;
            if used != v.raw.len() {
                return None;
            }
            values.push(v.raw.to_vec());
            venc.push(e);
        }
        if !a.is_empty() {
            return None;
        }
        let mut w = Writer::new();
        w.seq(|w| {
            w.oid(o);
            set_of(w, &venc);
        });
        out.push(Attribute {
            oid: o.to_vec(),
            values,
        });
        enc.push(w.finish());
    }
    Some((out, enc))
}

/// A `PKCS7_SIGNER_INFO` and its `i2d` encoding.
fn signer_info(r: &mut Reader<'_>) -> Option<(SignerInfo, Vec<u8>)> {
    let mut si = r.sequence().ok()?;
    let version = si.expect(tag::INTEGER).ok()?.value;
    let mut ias = si.sequence().ok()?;
    let name = ias.any().ok()?;
    let issuer = Name::decode(&name)?;
    let serial_c = ias.expect(tag::INTEGER).ok()?.value;
    let serial = Int::decode(serial_c)?;
    if !ias.is_empty() {
        return None;
    }
    let (md, md_enc) = algor(&mut si)?;
    let (auth, auth_enc) = if si.peek_tag() == Some(0xa0) {
        let (a, e) = attributes(&si.any().ok()?)?;
        (Some(a), Some(e))
    } else {
        (None, None)
    };
    let (_, enc_alg) = algor(&mut si)?;
    let enc_digest = si.octets().ok()?.to_vec();
    let unauth = if si.peek_tag() == Some(0xa1) {
        Some(attributes(&si.any().ok()?)?.1)
    } else {
        None
    };
    if !si.is_empty() {
        return None;
    }
    let mut w = Writer::new();
    w.seq(|w| {
        w.tlv(tag::INTEGER, version);
        // The name keeps the encoding it was read from.
        w.seq(|w| {
            w.raw(name.raw).tlv(tag::INTEGER, serial_c);
        });
        w.raw(&md_enc);
        // PKCS7_ATTRIBUTES: a SEQUENCE OF, kept in the order read.
        if let Some(e) = &auth_enc {
            w.cons(0xa0, |w| {
                for a in e {
                    w.raw(a);
                }
            });
        }
        w.raw(&enc_alg).octets(&enc_digest);
        if let Some(e) = &unauth {
            let mut v: Vec<&Vec<u8>> = e.iter().collect();
            v.sort();
            w.cons(0xa1, |w| {
                for a in v {
                    w.raw(a);
                }
            });
        }
    });
    let mut a = Writer::new();
    a.cons(tag::SET, |w| {
        for x in auth_enc.iter().flatten() {
            w.raw(x);
        }
    });
    Some((
        SignerInfo {
            issuer,
            serial,
            md,
            auth,
            auth_der: a.finish(),
            enc_digest,
        },
        w.finish(),
    ))
}

impl Received {
    /// `d2i_PKCS7` of `der`, a signed-data structure with data content
    /// and no CRLs that `i2d_PKCS7` encodes as `der`; `None` (nothing
    /// raised) for anything else.
    #[must_use]
    pub fn decode(der: &[u8]) -> Option<Received> {
        super::pkcs7::decode_signed(der)?;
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
                        w.cons(0xa0, |w| {
                            for c in cs {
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

/// What `PKCS7_verify` did: its result, what it wrote to `out`, and the
/// encodings of the certificates `PKCS7_get0_signers` finds (once it
/// succeeded).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub out: Vec<u8>,
    pub signers: Vec<Vec<u8>>,
}

/// `PKCS7_get0_signers`: for each signer, the first certificate of its
/// issuer and serial among `certs`, else (unless `PKCS7_NOINTERN`) among
/// the structure's own.
fn get0_signers<'a>(
    p7: &Received,
    others: Option<&'a [Entry]>,
    own: Option<&'a [Entry]>,
    flags: u32,
) -> Option<Vec<&'a Entry>> {
    p7.signers
        .iter()
        .map(|si| {
            // X509_find_by_issuer_and_serial: ASN1_INTEGER_cmp, then
            // X509_NAME_cmp.
            let find = |l: &'a [Entry]| {
                l.iter().find(|e| {
                    let c = e.parts().0;
                    c.serial == si.serial && c.issuer.cmp_name(&si.issuer).is_eq()
                })
            };
            others.and_then(find).or_else(|| {
                if flags & flags::NOINTERN == 0 {
                    own.and_then(find)
                } else {
                    None
                }
            })
        })
        .collect()
}

/// `PKCS7_verify(p7, certs, store, indata, out, flags)` at the time
/// `now`: `others` the `certs` argument, `store` the CA store (needed
/// unless `PKCS7_NOVERIFY`), `indata` the content `SMIME_read_PKCS7`
/// split off.
///
/// # Errors
///
/// [`Unsupported`] when libcrypto must verify; errors raised here may
/// then be queued, and the caller drops them.
pub fn verify(
    p7: &Received,
    others: Option<&[Entry]>,
    store: Option<&mut Store>,
    indata: Option<&[u8]>,
    flags: u32,
    now: i64,
) -> Result<Outcome, Unsupported> {
    use reason as r;
    let failed = |reason, out: Vec<u8>| {
        err::raise(LIB_PKCS7, reason);
        Ok(Outcome {
            ok: false,
            out,
            signers: Vec::new(),
        })
    };
    // PKCS7_get_detached: no content octets.
    let detached = p7.content.is_none();
    if detached && indata.is_none() {
        return failed(r::NO_CONTENT, Vec::new());
    }
    if flags & flags::NO_DUAL_CONTENT != 0 && !detached && indata.is_some() {
        return failed(r::CONTENT_AND_DATA_PRESENT, Vec::new());
    }
    if p7.signers.is_empty() {
        return failed(r::NO_SIGNATURES_ON_DATA, Vec::new());
    }
    let own = match &p7.certs {
        Some(v) => Some(
            v.iter()
                .map(|d| Entry::from_der(d))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        None => None,
    };
    let Some(signers) = get0_signers(p7, others, own.as_deref(), flags) else {
        return failed(r::SIGNER_CERTIFICATE_NOT_FOUND, Vec::new());
    };
    if flags & flags::NOVERIFY == 0 {
        let store = store.ok_or(Unsupported)?;
        for e in &signers {
            let (leaf, cache) = e.parts();
            // With PKCS7_NOCHAIN, no untrusted certificates and the
            // store's parameters; else the structure's, and "smime_sign".
            let (untrusted, purpose) = if flags & flags::NOCHAIN != 0 {
                (None, (0, 0))
            } else {
                (own.as_deref(), SMIME_SIGN)
            };
            if vfy::verify_cert(store, leaf, cache, untrusted, purpose, now)?.result <= 0 {
                return failed(r::CERTIFICATE_VERIFY_ERROR, Vec::new());
            }
        }
    }
    // PKCS7_dataInit: indata if given, else the content; a digest BIO for
    // each algorithm.
    let data = indata.or(p7.content.as_deref()).unwrap_or_default();
    for &nid in &p7.md_algs {
        md_of_nid(nid).ok_or(Unsupported)?;
    }
    let mut out = data.to_vec();
    if flags & flags::TEXT != 0 {
        let Some(t) = smime::text(&out) else {
            return failed(r::SMIME_TEXT_ERROR, Vec::new());
        };
        out = t;
    }
    if flags & flags::NOSIGS == 0 {
        for (si, e) in p7.signers.iter().zip(&signers) {
            if signature_verify(si, e.parts().0, data, &p7.md_algs)? <= 0 {
                return failed(r::SIGNATURE_FAILURE, out);
            }
        }
    }
    Ok(Outcome {
        ok: true,
        out,
        signers: signers.iter().map(|e| e.parts().0.der.clone()).collect(),
    })
}

/// `PKCS7_signatureVerify` over the content `data`: 1, or 0 or -1 with
/// the error raised.
fn signature_verify(
    si: &SignerInfo,
    signer: &Cert,
    data: &[u8],
    md_algs: &[i32],
) -> Result<i32, Unsupported> {
    use reason as r;
    let fail = |reason, ret| {
        err::raise(LIB_PKCS7, reason);
        Ok(ret)
    };
    // The digest BIO of the signer's digest (a signature OID in its place
    // would match by the digest's key type: left to libcrypto).
    let a = md_of_nid(si.md).ok_or(Unsupported)?;
    if !md_algs.contains(&si.md) {
        return fail(r::UNABLE_TO_FIND_MESSAGE_DIGEST, 0);
    }
    let digest = Md::Provided(a).digest(data).ok_or(Unsupported)?;
    let signed: &[u8] = match si.auth.as_deref() {
        Some(attrs) if !attrs.is_empty() => {
            let value = attrs
                .iter()
                .find(|x| x.oid == oid(NID_MESSAGE_DIGEST))
                .and_then(|x| x.values.first());
            let Some(value) = value else {
                return fail(r::UNABLE_TO_FIND_MESSAGE_DIGEST, 0);
            };
            // `astype->value.octet_string`: another type is libcrypto's.
            let t = Reader::new(value).any().map_err(|_| Unsupported)?;
            if t.tag != tag::OCTET_STRING {
                return Err(Unsupported);
            }
            if t.value != digest.as_slice() {
                return fail(r::DIGEST_FAILURE, -1);
            }
            &si.auth_der
        }
        _ => data,
    };
    // X509_get0_pubkey.
    let mark = err::set_mark();
    let key = Pkey::from_spki(&signer.spki);
    err::pop_to_mark(mark);
    let key = key.ok_or(Unsupported)?;
    if !signer_supported(&key) {
        return Err(Unsupported);
    }
    // EVP_VerifyFinal_ex: EVP_PKEY_verify with the signature digest set.
    let Some(md) = crate::asym::sign_init(Some(Md::Provided(a)), &key) else {
        return fail(r::SIGNATURE_FAILURE, -1);
    };
    if crate::asym::digest_verify(md, &key, &si.enc_digest, signed, None) <= 0 {
        return fail(r::SIGNATURE_FAILURE, -1);
    }
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The NIDs are those of the digests' OIDs, and the long names fetch
    // the digests.
    #[test]
    fn digests_by_nid() {
        for (nid, alg) in DIGESTS {
            let ln = crate::obj::nid2ln(nid).unwrap();
            assert_eq!(Md::by_name(ln.as_bytes()), Some(Md::Provided(alg)), "{ln}");
            assert!(crate::obj::nid2der(nid).is_some(), "{ln}");
        }
    }
}
