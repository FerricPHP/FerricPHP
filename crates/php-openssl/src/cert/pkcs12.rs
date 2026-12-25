// Derived from OpenSSL 3.0.13 crypto/pkcs12/p12_kiss.c, p12_mutl.c,
// p12_key.c, p12_crpt.c, p12_decr.c, p12_add.c, p12_utl.c, p12_crt.c,
// p12_attr.c, crypto/asn1/a_utf8.c, a_mbstr.c, tasn_enc.c,
// crypto/evp/evp_pbe.c and providers/implementations/kdfs/pkcs12kdf.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `PKCS12_create` + `i2d_PKCS12` for `openssl_pkcs12_export` ([`create`])
//! and `d2i_PKCS12_bio` + `PKCS12_parse` for `openssl_pkcs12_read`: the MAC
//! check (the PKCS#12 key derivation with HMAC), the authenticated safes
//! (plain, or encrypted under a PKCS#12 PBE or PBES2), and the split of the
//! bags into the private key, its certificate and the other certificates.
//!
//! [`parse`] answers only for files it reads as libcrypto does and that
//! open without an error; anything else (a wrong password, an algorithm the
//! default provider lacks, BER or a malformed structure) is `None`, and the
//! caller leaves the file to libcrypto, which raises C's errors.

use crate::evp::digest::MdAlg;
use crate::evp::{Cipher, CipherCtx};
use crate::pk::asn1::{tag, Reader, Tlv, Writer};
use crate::pk::{err, pkcs8, Pkey};

use super::{verify, Cert};

/// `NID_pkcs7_data`'s OID.
const PKCS7_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01];
/// `NID_pkcs7_encrypted`'s OID.
const PKCS7_ENCRYPTED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x06];
/// The bag types under `pkcs-12 10 1`.
const BAG_PREFIX: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x0a, 0x01];
/// `NID_x509Certificate`'s OID (`certTypes 1`).
const X509_CERTIFICATE: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x16, 0x01];
/// The PKCS#12 PBE algorithms under `pkcs-12 1`.
const PBE_PREFIX: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x01];
/// `NID_pbes2`'s OID.
const PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d];

/// `NID_friendlyName` and `NID_localKeyID`'s OIDs.
const FRIENDLY_NAME: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x14];
const LOCAL_KEY_ID: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x15];
/// `NID_sha256`'s OID.
const SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
/// `PKCS12_DEFAULT_ITER` and `PKCS12_SALT_LEN`.
const DEFAULT_ITER: u32 = 2048;
const SALT_LEN: usize = 8;

/// `PKCS12_KEY_ID`, `PKCS12_IV_ID`, `PKCS12_MAC_ID`.
const KEY_ID: u8 = 1;
const IV_ID: u8 = 2;
const MAC_ID: u8 = 3;

/// What `PKCS12_parse` hands back: the key, the certificate that matches
/// it, and the other certificates in bag order (each as DER).
#[derive(Debug)]
pub struct Parsed {
    pub key: Option<Pkey>,
    pub cert: Option<Vec<u8>>,
    pub ca: Vec<Vec<u8>>,
}

/// `UTF8_getc`: the length of the character at the start of `s` and its
/// value, or a negative error.
fn utf8_getc(s: &[u8]) -> (i32, u32) {
    let cont = |b: u8| b & 0xc0 == 0x80;
    let Some(&b0) = s.first() else {
        return (0, 0);
    };
    if b0 & 0x80 == 0 {
        (1, u32::from(b0))
    } else if b0 & 0xe0 == 0xc0 {
        if s.len() < 2 {
            return (-1, 0);
        }
        if !cont(s[1]) {
            return (-3, 0);
        }
        let v = (u32::from(b0 & 0x1f) << 6) | u32::from(s[1] & 0x3f);
        if v < 0x80 {
            return (-4, 0);
        }
        (2, v)
    } else if b0 & 0xf0 == 0xe0 {
        if s.len() < 3 {
            return (-1, 0);
        }
        if !cont(s[1]) || !cont(s[2]) {
            return (-3, 0);
        }
        let v =
            (u32::from(b0 & 0xf) << 12) | (u32::from(s[1] & 0x3f) << 6) | u32::from(s[2] & 0x3f);
        if v < 0x800 {
            return (-4, 0);
        }
        if (0xd800..0xe000).contains(&v) {
            return (-2, 0);
        }
        (3, v)
    } else if b0 & 0xf8 == 0xf0 {
        if s.len() < 4 {
            return (-1, 0);
        }
        if !cont(s[1]) || !cont(s[2]) || !cont(s[3]) {
            return (-3, 0);
        }
        let v = (u32::from(b0 & 0x7) << 18)
            | (u32::from(s[1] & 0x3f) << 12)
            | (u32::from(s[2] & 0x3f) << 6)
            | u32::from(s[3] & 0x3f);
        if v < 0x10000 {
            return (-4, 0);
        }
        (4, v)
    } else {
        (-2, 0)
    }
}

/// `OPENSSL_utf82uni`: the password as a NUL-terminated big-endian
/// `BMPString`; not UTF-8, it falls back to `OPENSSL_asc2uni` (one zero
/// octet before each byte). `None` past U+10FFFF.
fn utf82uni(pass: &[u8]) -> Option<Vec<u8>> {
    let mut chars = Vec::new();
    let mut i = 0;
    while i < pass.len() {
        let (j, v) = utf8_getc(&pass[i..]);
        if j < 0 {
            let mut out: Vec<u8> = pass.iter().flat_map(|&b| [0, b]).collect();
            out.extend_from_slice(&[0, 0]);
            return Some(out);
        }
        if v > 0x10_ffff {
            return None;
        }
        chars.push(v);
        i += usize::try_from(j).ok()?;
    }
    let mut out = Vec::with_capacity(chars.len() * 2 + 2);
    for v in chars {
        if v >= 0x10000 {
            let v = v - 0x10000;
            let hi = 0xd800 + (v >> 10);
            let lo = 0xdc00 + (v & 0x3ff);
            for u in [hi, lo] {
                out.extend_from_slice(&u.to_be_bytes()[2..]);
            }
        } else {
            out.extend_from_slice(&v.to_be_bytes()[2..]);
        }
    }
    out.extend_from_slice(&[0, 0]);
    Some(out)
}

/// `pkcs12kdf_derive`: `n` bytes of key material for `id` from the
/// `BMPString` password `pass`.
fn pkcs12_kdf(md: MdAlg, pass: &[u8], salt: &[u8], id: u8, iter: u32, n: usize) -> Vec<u8> {
    let u = md.size();
    let v = md.block_size();
    let d = vec![id; v];
    let fill = |src: &[u8]| -> Vec<u8> {
        if src.is_empty() {
            return Vec::new();
        }
        let len = v * src.len().div_ceil(v);
        src.iter().copied().cycle().take(len).collect()
    };
    let mut i_buf = fill(salt);
    i_buf.extend(fill(pass));
    let mut out = Vec::with_capacity(n);
    loop {
        let mut ai = md.digest_of(&[&d, &i_buf]);
        for _ in 1..iter {
            ai = md.digest_of(&[&ai]);
        }
        let take = (n - out.len()).min(u);
        out.extend_from_slice(&ai[..take]);
        if out.len() >= n {
            return out;
        }
        let b: Vec<u8> = (0..v).map(|j| ai[j % u]).collect();
        for ij in i_buf.chunks_mut(v) {
            // Ij = Ij + B + 1.
            let mut c: u16 = 1;
            for k in (0..v).rev() {
                c += u16::from(ij[k]) + u16::from(b[k]);
                ij[k] = c.to_le_bytes()[0];
                c >>= 8;
            }
        }
    }
}

/// `PKCS12_key_gen_utf8_ex`: `None` for the NULL password (no octets at
/// all, not even the terminator).
fn key_gen(
    md: MdAlg,
    pass: Option<&[u8]>,
    salt: &[u8],
    id: u8,
    iter: u32,
    n: usize,
) -> Option<Vec<u8>> {
    let uni = match pass {
        None => Vec::new(),
        Some(p) => utf82uni(p)?,
    };
    Some(pkcs12_kdf(md, &uni, salt, id, iter, n))
}

/// An `ASN1_INTEGER_get` iteration count, as the KDF takes it: libcrypto
/// refuses a negative one, and zero or one past `int` is left to it.
fn iterations(r: &mut Reader<'_>) -> Option<u32> {
    let it = r.small_int().ok()?;
    u32::try_from(it)
        .ok()
        .filter(|&i| i >= 1 && i32::try_from(i).is_ok())
}

/// The digest of a `MacData` algorithm: those the default provider
/// fetches by the OID's name (no GOST).
fn mac_md(oid: &[u8]) -> Option<MdAlg> {
    const NIST: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02];
    if oid == [0x2b, 0x0e, 0x03, 0x02, 0x1a] {
        return Some(MdAlg::Sha1);
    }
    if oid == [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x05] {
        return Some(MdAlg::Md5);
    }
    Some(match oid.strip_prefix(NIST)? {
        [1] => MdAlg::Sha256,
        [2] => MdAlg::Sha384,
        [3] => MdAlg::Sha512,
        [4] => MdAlg::Sha224,
        [5] => MdAlg::Sha512_224,
        [6] => MdAlg::Sha512_256,
        [7] => MdAlg::Sha3_224,
        [8] => MdAlg::Sha3_256,
        [9] => MdAlg::Sha3_384,
        [10] => MdAlg::Sha3_512,
        _ => return None,
    })
}

/// An `X509_ALGOR`: the OID and the parameter's TLV.
fn algor<'a>(r: &mut Reader<'a>) -> Option<(&'a [u8], Option<Tlv<'a>>)> {
    let mut a = r.sequence().ok()?;
    let oid = a.oid().ok()?;
    let param = if a.is_empty() {
        None
    } else {
        Some(a.any().ok()?)
    };
    a.is_empty().then_some((oid, param))
}

/// The PFX decoded (`d2i_PKCS12`): the authenticated safes' encoding and
/// the `MacData`.
struct Pfx<'a> {
    auth_safes: &'a [u8],
    mac: Option<Mac<'a>>,
}

struct Mac<'a> {
    md: MdAlg,
    digest: &'a [u8],
    salt: &'a [u8],
    iter: u32,
}

fn decode_pfx(der: &[u8]) -> Option<Pfx<'_>> {
    let mut top = Reader::new(der);
    let mut s = top.sequence().ok()?;
    s.small_int().ok()?; // version, not checked
                         // authSafe: a ContentInfo of type data with its OCTET STRING.
    let mut ci = s.sequence().ok()?;
    if ci.oid().ok()? != PKCS7_DATA {
        return None;
    }
    let mut content = ci.context(0).ok()??;
    let auth_safes = content.octets().ok()?;
    if !content.is_empty() || !ci.is_empty() {
        return None;
    }
    let mac = if s.is_empty() {
        None
    } else {
        let mut m = s.sequence().ok()?;
        let mut dinfo = m.sequence().ok()?;
        let (oid, _) = algor(&mut dinfo)?;
        let digest = dinfo.octets().ok()?;
        let salt = m.octets().ok()?;
        let iter = if m.is_empty() { 1 } else { iterations(&mut m)? };
        if !dinfo.is_empty() || !m.is_empty() {
            return None;
        }
        Some(Mac {
            md: mac_md(oid)?,
            digest,
            salt,
            iter,
        })
    };
    s.is_empty().then_some(Pfx { auth_safes, mac })
}

/// `PKCS12_verify_mac`: whether the MAC matches under `pass`.
fn verify_mac(pfx: &Pfx<'_>, mac: &Mac<'_>, pass: Option<&[u8]>) -> Option<bool> {
    let key = key_gen(mac.md, pass, mac.salt, MAC_ID, mac.iter, mac.md.size())?;
    let got = mac.md.hmac(&key, pfx.auth_safes)?;
    Some(got == mac.digest)
}

/// `PKCS12_pbe_crypt_ex` decrypting `data` under the PBE `alg`.
fn pbe_decrypt(
    alg: &[u8],
    param: Option<&Tlv<'_>>,
    pass: Option<&[u8]>,
    data: &[u8],
) -> Option<Vec<u8>> {
    if alg == PBES2 {
        // PKCS5_v2_PBE_keyivgen: the password's bytes, as PKCS#8 takes
        // them; the parameters and data rebuilt as the X509_SIG it reads.
        let mut sig = Writer::new();
        sig.seq(|w| {
            w.seq(|a| {
                a.oid(alg);
                if let Some(p) = param {
                    a.raw(p.raw);
                }
            });
            w.octets(data);
        });
        return pkcs8::decrypt_legacy(&sig.finish(), Some(pass.unwrap_or_default()));
    }
    // PKCS12_PBE_keyivgen_ex with SHA-1; RC2 and RC4 are legacy-only.
    let cipher = match alg.strip_prefix(PBE_PREFIX)? {
        [3] => Cipher::by_name_quiet(b"DES-EDE3-CBC")?,
        [4] => Cipher::by_name_quiet(b"DES-EDE-CBC")?,
        _ => return None,
    };
    let param = param.filter(|p| p.tag == tag::SEQUENCE)?;
    let mut pbe = Reader::new(param.value);
    let salt = pbe.octets().ok()?;
    let iter = iterations(&mut pbe)?;
    if !pbe.is_empty() {
        return None;
    }
    let keylen = usize::try_from(cipher.key_length()).ok()?;
    let ivlen = usize::try_from(cipher.iv_length()).ok()?;
    let key = key_gen(MdAlg::Sha1, pass, salt, KEY_ID, iter, keylen)?;
    let iv = key_gen(MdAlg::Sha1, pass, salt, IV_ID, iter, ivlen)?;
    let mut ctx = CipherCtx::new();
    if !ctx.init(Some(cipher), Some(&key), Some(&iv), false) {
        return None;
    }
    let mut out = ctx.update(data)?;
    ctx.finalize(false, &mut out).then_some(out)
}

/// The first TLV of `der`, as `ASN1_item_d2i` takes it (what follows is
/// ignored).
fn first_tlv(der: &[u8]) -> Option<&[u8]> {
    Some(Reader::new(der).any().ok()?.raw)
}

/// The bags' attributes (`SET OF X509_ATTRIBUTE`), checked as `d2i` does;
/// nothing `openssl_pkcs12_read` returns depends on them.
fn attributes_ok(r: &mut Reader<'_>) -> bool {
    let Ok(set) = r.expect(tag::SET) else {
        return false;
    };
    let mut set = Reader::new(set.value);
    while !set.is_empty() {
        let Ok(mut a) = set.sequence() else {
            return false;
        };
        if a.oid().is_err() || a.expect(tag::SET).is_err() || !a.is_empty() {
            return false;
        }
    }
    true
}

/// One decoded `PKCS12_SAFEBAG`.
enum Bag<'a> {
    Key(&'a [u8]),
    ShroudedKey(&'a [u8]),
    Cert(&'a [u8]),
    Safes(Vec<Bag<'a>>),
    Other,
}

/// `d2i` of a `SEQUENCE OF SafeBag`.
fn decode_bags(der: &[u8]) -> Option<Vec<Bag<'_>>> {
    let mut top = Reader::new(der);
    let mut list = top.sequence().ok()?;
    let mut bags = Vec::new();
    while !list.is_empty() {
        let mut b = list.sequence().ok()?;
        let id = b.oid().ok()?;
        let mut value = b.context(0).ok()??;
        if !b.is_empty() && !attributes_ok(&mut b) {
            return None;
        }
        if !b.is_empty() {
            return None;
        }
        let bag = match id.strip_prefix(BAG_PREFIX) {
            Some([1]) => Bag::Key(value.expect(tag::SEQUENCE).ok()?.raw),
            Some([2]) => Bag::ShroudedKey(value.expect(tag::SEQUENCE).ok()?.raw),
            Some([3]) => {
                let mut cb = value.sequence().ok()?;
                let cert_id = cb.oid().ok()?;
                let mut cv = cb.context(0).ok()??;
                if !cb.is_empty() {
                    return None;
                }
                if cert_id == X509_CERTIFICATE {
                    let c = cv.octets().ok()?;
                    if !cv.is_empty() {
                        return None;
                    }
                    Bag::Cert(c)
                } else {
                    // Another certificate type (SDSI, ...): left to libcrypto.
                    return None;
                }
            }
            Some([6]) => Bag::Safes(decode_bags(value.any().ok()?.raw)?),
            // CRLs, secrets and unknown bags: skipped.
            _ => {
                value.any().ok()?;
                Bag::Other
            }
        };
        if !value.is_empty() {
            return None;
        }
        bags.push(bag);
    }
    top.is_empty().then_some(bags)
}

/// An `EncryptedData`'s algorithm and contents.
fn decode_encrypted<'a>(r: &mut Reader<'a>) -> Option<(&'a [u8], Option<Tlv<'a>>, &'a [u8])> {
    let mut ed = r.sequence().ok()?;
    ed.small_int().ok()?; // version
    let mut eci = ed.sequence().ok()?;
    eci.oid().ok()?; // contentType
    let (alg, param) = algor(&mut eci)?;
    // encryptedContent [0] IMPLICIT OCTET STRING, primitive.
    let data = eci.expect(0x80).ok()?.value;
    (eci.is_empty() && ed.is_empty()).then_some((alg, param, data))
}

/// `X509_check_private_key` without leaving an error.
fn matches(cert: &Cert, key: &Pkey) -> bool {
    let mark = err::set_mark();
    let ok = verify::check_private_key(cert, key);
    err::pop_to_mark(mark);
    ok
}

/// The certificate as `PEM_write_bio_X509` re-encodes it after `d2i_X509`
/// (the TBS kept as read): `None` unless that is the input itself and
/// `d2i_X509` would decode it ([`super::cinf_ok`]).
pub(super) fn canonical_cert(der: &[u8]) -> Option<Vec<u8>> {
    canonical_signed(der, super::cinf_ok)
}

/// A signed structure (the signed info, its signature algorithm and the
/// signature BIT STRING: a certificate or a CRL) as `i2d` re-encodes it
/// after `d2i` (the info kept as read): `None` unless that is the input
/// itself and `info_ok` accepts the info's contents.
pub(super) fn canonical_signed(der: &[u8], info_ok: fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    let mut top = Reader::new(der);
    let whole = top.expect(tag::SEQUENCE).ok()?;
    let mut c = Reader::new(whole.value);
    let tbs = c.expect(tag::SEQUENCE).ok()?;
    if !info_ok(tbs.value) {
        return None;
    }
    let (oid, param) = algor(&mut c)?;
    let sig = c.expect(tag::BIT_STRING).ok()?.value;
    if !c.is_empty() {
        return None;
    }
    let (&unused, bits) = sig.split_first()?;
    if unused > 7 || (bits.is_empty() && unused != 0) {
        return None;
    }
    if bits.last().is_some_and(|&b| b & !(0xff << unused) != 0) {
        return None;
    }
    let mut w = Writer::new();
    w.seq(|s| {
        s.raw(tbs.raw);
        s.seq(|a| {
            a.oid(oid);
            match &param {
                Some(p) if p.tag & 0x20 == 0 => {
                    a.tlv(p.tag, p.value);
                }
                Some(p) => {
                    a.raw(p.raw);
                }
                None => {}
            }
        });
        let mut v = vec![unused];
        v.extend_from_slice(bits);
        s.tlv(tag::BIT_STRING, &v);
    });
    let out = w.finish();
    (out == whole.raw).then_some(out)
}

/// The state `parse_bags` carries: the first key and every certificate.
#[derive(Default)]
struct Found {
    key: Option<Pkey>,
    certs: Vec<(Cert, Vec<u8>)>,
}

/// `parse_bag` for each of `bags`.
fn parse_bags(bags: &[Bag<'_>], pass: Option<&[u8]>, found: &mut Found) -> Option<()> {
    for bag in bags {
        match bag {
            Bag::Key(p8) => {
                if found.key.is_none() {
                    found.key = Some(Pkey::from_pkcs8(p8)?);
                }
            }
            Bag::ShroudedKey(sig) => {
                if found.key.is_none() {
                    let mut r = Reader::new(sig);
                    let mut s = r.sequence().ok()?;
                    let (alg, param) = algor(&mut s)?;
                    let data = s.octets().ok()?;
                    if !s.is_empty() {
                        return None;
                    }
                    let p8 = pbe_decrypt(alg, param.as_ref(), pass, data)?;
                    found.key = Some(Pkey::from_pkcs8(first_tlv(&p8)?)?);
                }
            }
            Bag::Cert(der) => {
                let der = canonical_cert(first_tlv(der)?)?;
                found.certs.push((Cert::decode(&der)?, der));
            }
            Bag::Safes(inner) => parse_bags(inner, pass, found)?,
            Bag::Other => {}
        }
    }
    Some(())
}

/// `parse_pk12`: every authenticated safe, plain or encrypted.
fn parse_pk12(auth_safes: &[u8], pass: Option<&[u8]>) -> Option<Found> {
    let mut top = Reader::new(auth_safes);
    let mut list = top.sequence().ok()?;
    if !top.is_empty() {
        return None;
    }
    let mut found = Found::default();
    while !list.is_empty() {
        let mut ci = list.sequence().ok()?;
        let ty = ci.oid().ok()?;
        let mut content = ci.context(0).ok()??;
        if !ci.is_empty() {
            return None;
        }
        if ty == PKCS7_DATA {
            let bags = decode_bags(content.octets().ok()?)?;
            parse_bags(&bags, pass, &mut found)?;
        } else if ty == PKCS7_ENCRYPTED {
            let (alg, param, data) = decode_encrypted(&mut content)?;
            let plain = pbe_decrypt(alg, param.as_ref(), pass, data)?;
            let bags = decode_bags(first_tlv(&plain)?)?;
            parse_bags(&bags, pass, &mut found)?;
        } else {
            // Enveloped, signed, ...: decoded by libcrypto's templates.
            return None;
        }
        if !content.is_empty() {
            return None;
        }
    }
    Some(found)
}

/// `d2i_PKCS12` of the first TLV of `der`, then `PKCS12_parse(p12, pass,
/// &pkey, &cert, &ca)`, `pass` cut at its first NUL as a C string is.
/// `None` when libcrypto would fail or this port does not follow it; no
/// error is left raised either way.
#[must_use]
pub fn parse(der: &[u8], pass: &[u8]) -> Option<Parsed> {
    let mark = err::set_mark();
    let r = parse_inner(der, pass);
    if r.is_none() {
        err::pop_to_mark(mark);
    }
    r
}

fn parse_inner(der: &[u8], pass: &[u8]) -> Option<Parsed> {
    let pass = &pass[..pass.iter().position(|&b| b == 0).unwrap_or(pass.len())];
    let pfx = decode_pfx(first_tlv(der)?)?;
    // A zero-length password may mean none at all, or the empty one.
    let pass = if pass.is_empty() {
        match &pfx.mac {
            None => None,
            Some(m) if verify_mac(&pfx, m, None)? => None,
            Some(m) if verify_mac(&pfx, m, Some(b""))? => Some(&b""[..]),
            Some(_) => return None,
        }
    } else {
        let m = pfx.mac.as_ref()?;
        if !verify_mac(&pfx, m, Some(pass))? {
            return None;
        }
        Some(pass)
    };
    let found = parse_pk12(pfx.auth_safes, pass)?;
    let mut cert = None;
    let mut ca = Vec::new();
    for (c, der) in found.certs {
        if cert.is_none() && found.key.as_ref().is_some_and(|k| matches(&c, k)) {
            cert = Some(der);
        } else {
            ca.push(der);
        }
    }
    Some(Parsed {
        key: found.key,
        cert,
        ca,
    })
}

/// A string as a C string: up to its first NUL.
fn c_str(s: &[u8]) -> &[u8] {
    &s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())]
}

/// `ASN1_mbstring_copy` of UTF-8 into a `BMPString`: `None` for invalid
/// UTF-8 or a character past U+FFFF, which libcrypto refuses.
fn utf8_to_bmp(s: &[u8]) -> Option<Vec<u8>> {
    let s = std::str::from_utf8(s).ok()?;
    let mut out = Vec::with_capacity(s.len() * 2);
    for c in s.chars() {
        let u = u16::try_from(u32::from(c)).ok()?;
        out.extend_from_slice(&u.to_be_bytes());
    }
    Some(out)
}

/// A `SET OF` as `tasn_enc.c` writes it: the encodings sorted
/// (`der_cmp`: the common prefix, then the length).
fn set_of(w: &mut Writer, mut items: Vec<Vec<u8>>) {
    items.sort_by(|a, b| {
        let n = a.len().min(b.len());
        a[..n].cmp(&b[..n]).then(a.len().cmp(&b.len()))
    });
    w.cons(tag::SET, |s| {
        for i in &items {
            s.raw(i);
        }
    });
}

/// A `PKCS12_SAFEBAG` of type `pkcs-12 10 1 kind` with its attributes.
fn safe_bag(w: &mut Writer, kind: u8, value: &[u8], attrs: Vec<Vec<u8>>) {
    let mut id = BAG_PREFIX.to_vec();
    id.push(kind);
    w.seq(|b| {
        b.oid(&id);
        b.cons(0xa0, |v| {
            v.raw(value);
        });
        if !attrs.is_empty() {
            set_of(b, attrs);
        }
    });
}

/// An `X509_ATTRIBUTE` with one value.
fn attribute(oid: &[u8], value_tag: u8, value: &[u8]) -> Vec<u8> {
    let mut w = Writer::new();
    w.seq(|a| {
        a.oid(oid);
        a.cons(tag::SET, |v| {
            v.tlv(value_tag, value);
        });
    });
    w.finish()
}

/// `PKCS12_create(pass, name, pkey, cert, ca, 0, 0, 0, 0, 0)` and
/// `i2d_PKCS12` with OpenSSL 3's defaults: the certificates in a safe
/// encrypted under PBES2 with AES-256-CBC, the key in a shrouded bag under
/// the same, both with the friendly name and the certificate's SHA-1 as
/// local key id, and a SHA-256 MAC, 2048 iterations each and 8-byte
/// salts. The key must match `cert` (the caller checked). `None` for what
/// libcrypto would refuse (a name that is not UTF-8 within the BMP, a
/// password past U+10FFFF), which the caller leaves to it; no error is
/// left raised.
#[must_use]
pub fn create(
    pass: &[u8],
    name: Option<&[u8]>,
    key: &Pkey,
    cert: &[u8],
    ca: &[Vec<u8>],
) -> Option<Vec<u8>> {
    let mark = err::set_mark();
    let r = create_inner(c_str(pass), name.map(c_str), key, cert, ca);
    if r.is_none() {
        err::pop_to_mark(mark);
    }
    r
}

fn create_inner(
    pass: &[u8],
    name: Option<&[u8]>,
    key: &Pkey,
    cert: &[u8],
    ca: &[Vec<u8>],
) -> Option<Vec<u8>> {
    let name = match name {
        Some(n) => Some(utf8_to_bmp(n)?),
        None => None,
    };
    // The MAC key's password, checked first: nothing is made without it.
    utf82uni(pass)?;
    let keyid = MdAlg::Sha1.digest_of(&[cert]);
    let attrs = || {
        let mut a = Vec::new();
        if let Some(n) = &name {
            a.push(attribute(FRIENDLY_NAME, 0x1e, n));
        }
        a.push(attribute(LOCAL_KEY_ID, tag::OCTET_STRING, &keyid));
        a
    };
    let cert_bag = |w: &mut Writer, der: &[u8], attrs: Vec<Vec<u8>>| {
        let mut v = Writer::new();
        v.seq(|c| {
            c.oid(X509_CERTIFICATE);
            c.cons(0xa0, |o| {
                o.octets(der);
            });
        });
        safe_bag(w, 3, &v.finish(), attrs);
    };
    let mut certs = Writer::new();
    certs.seq(|l| {
        cert_bag(l, cert, attrs());
        for c in ca {
            cert_bag(l, c, Vec::new());
        }
    });
    let aes = Cipher::by_name_quiet(b"AES-256-CBC")?;
    // PKCS12_pack_p7encdata_ex: PBES2 as PKCS8_encrypt_ex sets it up.
    let sig = pkcs8::encrypt(&certs.finish(), aes, pass)?;
    let mut r = Reader::new(&sig);
    let mut s = r.sequence().ok()?;
    let alg = s.expect(tag::SEQUENCE).ok()?.raw;
    let enc = s.octets().ok()?;
    let shrouded = pkcs8::encrypt(&key.pkcs8_der()?, aes, pass)?;
    let mut keys = Writer::new();
    keys.seq(|l| safe_bag(l, 2, &shrouded, attrs()));
    let keys = keys.finish();
    let mut safes = Writer::new();
    safes.seq(|l| {
        l.seq(|ci| {
            ci.oid(PKCS7_ENCRYPTED);
            ci.cons(0xa0, |c| {
                c.seq(|ed| {
                    ed.small_uint(0);
                    ed.seq(|eci| {
                        eci.oid(PKCS7_DATA).raw(alg).tlv(0x80, enc);
                    });
                });
            });
        });
        l.seq(|ci| {
            ci.oid(PKCS7_DATA);
            ci.cons(0xa0, |c| {
                c.octets(&keys);
            });
        });
    });
    let safes = safes.finish();
    let mut salt = [0u8; SALT_LEN];
    getrandom::fill(&mut salt).ok()?;
    let mac_key = key_gen(MdAlg::Sha256, Some(pass), &salt, MAC_ID, DEFAULT_ITER, 32)?;
    let mac = MdAlg::Sha256.hmac(&mac_key, &safes)?;
    let mut w = Writer::new();
    w.seq(|p| {
        p.small_uint(3);
        p.seq(|ci| {
            ci.oid(PKCS7_DATA);
            ci.cons(0xa0, |c| {
                c.octets(&safes);
            });
        });
        p.seq(|m| {
            m.seq(|d| {
                d.seq(|a| {
                    a.oid(SHA256).null();
                });
                d.octets(&mac);
            });
            m.octets(&salt).small_uint(u64::from(DEFAULT_ITER));
        });
    });
    Some(w.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    // OPENSSL_utf82uni, as PKCS12_key_gen_utf8 takes a password.
    #[test]
    fn passwords_as_bmp_strings() {
        assert_eq!(utf82uni(b"").unwrap(), [0, 0]);
        assert_eq!(utf82uni(b"ab").unwrap(), [0, b'a', 0, b'b', 0, 0]);
        assert_eq!(
            utf82uni("é😀".as_bytes()).unwrap(),
            [0x00, 0xe9, 0xd8, 0x3d, 0xde, 0x00, 0, 0]
        );
        // Not UTF-8: OPENSSL_asc2uni.
        assert_eq!(utf82uni(b"\xe9a").unwrap(), [0, 0xe9, 0, b'a', 0, 0]);
        // Past U+10FFFF.
        assert!(utf82uni(b"\xf7\xbf\xbf\xbf").is_none());
    }

    // openssl_pkcs12_read of `openssl pkcs12 -export` files as
    // /usr/bin/php8.5 returns them (`testdata/p12/expected.txt`: the
    // certificate, key and extra certificates, or false). Those this port
    // leaves to libcrypto are a wrong password, a MAC-less file with a
    // password, RC2 (legacy-only) and Camellia under PBES2.
    #[test]
    fn reads_as_php_does() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/cert/testdata/p12/");
        let want = std::fs::read_to_string(format!("{dir}expected.txt")).unwrap();
        let mut n = 0;
        for case in want.split("=== ").filter(|c| !c.is_empty()) {
            let (head, text) = case.split_once('\n').unwrap();
            let (name, pass) = head.split_once(' ').unwrap();
            let pass: Vec<u8> = (0..pass.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&pass[i..i + 2], 16).unwrap())
                .collect();
            let data = std::fs::read(format!("{dir}{name}.p12")).unwrap();
            let got = parse(&data, &pass);
            let left = text == "false\n" || name == "camellia";
            assert_eq!(got.is_none(), left, "{name}");
            assert_eq!(err::peek_last(), 0, "{name}");
            let Some(p) = got else { continue };
            let pem = |d: &[u8]| crate::pk::pem::write_block("CERTIFICATE", b"", d);
            let mut out = Vec::new();
            if let Some(c) = &p.cert {
                out.extend(pem(c));
            }
            if let Some(k) = &p.key {
                out.extend(k.private_pem(None).unwrap());
            }
            for c in p.ca.iter().rev() {
                out.extend(pem(c));
            }
            assert_eq!(String::from_utf8(out).unwrap(), text, "{name}");
            n += 1;
        }
        assert_eq!(n, 15);
    }

    // What create writes reads back, and has openssl pkcs12 -export's
    // layout (checked against /usr/bin/php8.5's openssl_pkcs12_export by
    // `openssl asn1parse`: the same tags and lengths, salts and IVs aside).
    #[test]
    fn create_reads_back() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/cert/testdata/p12/");
        let data = std::fs::read(format!("{dir}extra2.p12")).unwrap();
        let p = parse(&data, b"qwerty").unwrap();
        let key = p.key.unwrap();
        let cert = p.cert.unwrap();
        let der = create(b"pw\0x", Some("é".as_bytes()), &key, &cert, &p.ca).unwrap();
        let q = parse(&der, b"pw").unwrap();
        assert_eq!(q.cert.unwrap(), cert);
        assert_eq!(q.ca, p.ca);
        assert_eq!(q.key.unwrap().pkcs8_der(), key.pkcs8_der());
        assert!(parse(&der, b"wrong").is_none());
        // Past the BMP: left to libcrypto.
        assert!(create(b"pw", Some("😀".as_bytes()), &key, &cert, &[]).is_none());
    }

    fn hex(s: &str) -> Vec<u8> {
        s.split(':')
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    // RFC 7292 B.2's derivation, the values from OpenSSL 3.0.13's
    // PKCS12KDF (`openssl kdf ... PKCS12KDF`) with the password "smeg" as
    // a terminated BMPString.
    #[test]
    fn key_derivation() {
        let salt = [0x0a, 0x58, 0xcf, 0x64, 0x53, 0x0d, 0x82, 0x3f];
        let mac = key_gen(MdAlg::Sha1, Some(b"smeg"), &salt, MAC_ID, 1000, 20).unwrap();
        assert_eq!(
            mac,
            hex("EE:DA:64:54:43:82:74:51:E9:75:36:94:F9:0E:E9:B9:CF:92:48:FF")
        );
        let iv = key_gen(MdAlg::Sha256, Some(b"smeg"), &salt, IV_ID, 3, 70).unwrap();
        assert_eq!(
            iv,
            hex(
                "BB:C0:80:0B:78:B6:69:84:B4:B1:DE:14:1B:DE:B2:D0:4B:11:95:21:E1:4D:DB:EA:\
                 3A:62:DF:7E:E9:C1:C4:B6:99:E8:69:77:C0:E1:11:10:EC:EF:2C:7E:EE:06:6F:CE:\
                 13:E1:DE:6E:F4:E0:74:50:3C:84:B6:3F:9E:54:AB:6A:4F:C9:BA:51:25:38"
            )
        );
        let key = key_gen(MdAlg::Sha1, Some(b"smeg"), &salt, KEY_ID, 1, 24).unwrap();
        assert_eq!(
            key,
            hex("8A:AA:E6:29:7B:6C:B0:46:42:AB:5B:07:78:51:28:4E:B7:12:8F:1A:2A:7F:BC:A3")
        );
        // The NULL password: no octets at all.
        let none = key_gen(MdAlg::Sha1, None, &salt, KEY_ID, 1, 24).unwrap();
        assert_ne!(
            none,
            key_gen(MdAlg::Sha1, Some(b""), &salt, KEY_ID, 1, 24).unwrap()
        );
    }
}
