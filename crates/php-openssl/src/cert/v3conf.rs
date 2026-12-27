// Derived from OpenSSL 3.0.13 crypto/x509/v3_conf.c, v3_utl.c, v3_lib.c,
// v3_bcons.c, v3_bitst.c, v3_extku.c, v3_skid.c, v3_akid.c, v3_ia5.c,
// v3_san.c, v3_int.c, v3_utf8.c, x509_v3.c, crypto/ocsp/v3_ocsp.c,
// crypto/ct/ct_x509v3.c, crypto/asn1/a_bitstr.c, a_int.c, crypto/bn/bn_conv.c
// and crypto/o_str.c.
//   Copyright 1999-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Extensions from an openssl.cnf section (`X509V3_EXT_add_nconf_sk`):
//! the `critical,` and `DER:` prefixes, the value lists, and the parsers of
//! the common extensions (basicConstraints, keyUsage, nsCertType,
//! extendedKeyUsage, the key identifiers, the Netscape strings and the
//! alternative names), raising the errors libcrypto raises. Extensions not
//! ported here (`ASN1:` values, certificatePolicies, CRL distribution
//! points, …) give [`Fail::Unsupported`], for the caller to hand the whole
//! section to libcrypto.

use sha1::{Digest, Sha1};

use super::mbstr::Inform;
use super::tlv;
use super::x509name::NameBuilder;
use crate::nconf::Conf;
use crate::obj;
use crate::pk::err::{lib, raise};

/// Why an extension section was not applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fail {
    /// libcrypto fails too; its errors are raised.
    Error,
    /// Not ported: libcrypto must do it.
    Unsupported,
}

type R<T> = Result<T, Fail>;

/// `X509V3_R_*`.
mod reason {
    pub const BAD_IP_ADDRESS: u32 = 118;
    pub const BAD_OBJECT: u32 = 119;
    pub const BN_DEC2BN_ERROR: u32 = 100;
    pub const DIRNAME_ERROR: u32 = 149;
    pub const ERROR_IN_EXTENSION: u32 = 128;
    pub const EXTENSION_NAME_ERROR: u32 = 115;
    pub const EXTENSION_SETTING_NOT_SUPPORTED: u32 = 103;
    pub const EXTENSION_VALUE_ERROR: u32 = 116;
    pub const INVALID_BOOLEAN_STRING: u32 = 104;
    pub const INVALID_EMPTY_NAME: u32 = 108;
    pub const INVALID_EXTENSION_STRING: u32 = 105;
    pub const INVALID_NAME: u32 = 106;
    pub const INVALID_NULL_ARGUMENT: u32 = 107;
    pub const INVALID_NULL_VALUE: u32 = 109;
    pub const INVALID_OBJECT_IDENTIFIER: u32 = 110;
    pub const MISSING_VALUE: u32 = 124;
    pub const NO_ISSUER_CERTIFICATE: u32 = 121;
    pub const NO_ISSUER_DETAILS: u32 = 127;
    pub const NO_SUBJECT_DETAILS: u32 = 125;
    pub const OTHERNAME_ERROR: u32 = 147;
    pub const SECTION_NOT_FOUND: u32 = 150;
    pub const UNABLE_TO_GET_ISSUER_KEYID: u32 = 123;
    pub const UNKNOWN_BIT_STRING_ARGUMENT: u32 = 111;
    pub const UNKNOWN_EXTENSION: u32 = 129;
    pub const UNKNOWN_EXTENSION_NAME: u32 = 130;
    pub const UNKNOWN_OPTION: u32 = 120;
    pub const UNSUPPORTED_OPTION: u32 = 117;
}

/// `CRYPTO_R_*` of `OPENSSL_hexstr2buf`.
const CRYPTO_R_HEX_STRING_TOO_SHORT: u32 = 121;
const CRYPTO_R_ILLEGAL_HEX_DIGIT: u32 = 102;
const CRYPTO_R_ODD_NUMBER_OF_DIGITS: u32 = 103;

fn x509v3_err(r: u32) {
    raise(lib::X509V3, r);
}

/// One `X509_EXTENSION`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ext {
    /// The OID contents.
    pub oid: Vec<u8>,
    /// Whether it is marked critical.
    pub critical: bool,
    /// The extension value (the OCTET STRING's contents).
    pub value: Vec<u8>,
}

impl Ext {
    /// The `Extension` SEQUENCE.
    pub fn to_der(&self) -> Vec<u8> {
        let mut v = tlv(0x06, &self.oid);
        if self.critical {
            v.extend_from_slice(&[0x01, 0x01, 0xFF]);
        }
        v.extend_from_slice(&tlv(0x04, &self.value));
        tlv(0x30, &v)
    }

    /// The NID of its type.
    pub fn nid(&self) -> i32 {
        obj::obj2nid(&self.oid)
    }
}

/// `X509_EXTENSIONS`: the SEQUENCE OF Extension.
pub fn extensions_der(exts: &[Ext]) -> Vec<u8> {
    let body: Vec<u8> = exts.iter().flat_map(Ext::to_der).collect();
    tlv(0x30, &body)
}

/// The certificate or request extensions are made for.
#[derive(Debug)]
pub struct Subject<'a> {
    /// Its subject name (`email:move` takes addresses out of it).
    pub name: &'a mut NameBuilder,
    /// Its `SubjectPublicKeyInfo`.
    pub spki: &'a [u8],
}

/// The issuer certificate (`ctx->issuer_cert`).
#[derive(Debug, Clone, Copy)]
pub enum Issuer<'a> {
    /// None (a request).
    None,
    /// The certificate being built issues itself: its issuer name and
    /// serial number contents; its extensions are the list being built.
    Itself {
        /// The issuer name's encoding.
        issuer_name: &'a [u8],
        /// The serial number's contents octets.
        serial: &'a [u8],
    },
    /// Another certificate.
    Cert(&'a super::Cert),
}

/// `X509V3_CTX`.
#[derive(Debug)]
pub struct Ctx<'a> {
    /// `X509V3_CTX_TEST`: syntax check only.
    pub test: bool,
    /// `subject_cert` or `subject_req`.
    pub subject: Option<Subject<'a>>,
    /// `issuer_cert`.
    pub issuer: Issuer<'a>,
}

impl Ctx<'_> {
    /// `X509V3_set_ctx_test`.
    pub fn test() -> Ctx<'static> {
        Ctx {
            test: true,
            subject: None,
            issuer: Issuer::None,
        }
    }
}

/// A `CONF_VALUE` of a value list or section.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cv {
    name: Vec<u8>,
    value: Option<Vec<u8>>,
}

/// `ossl_isspace`.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `strip_spaces`, quirk included: a single character followed by spaces
/// keeps them, as C's loop stops one short.
fn strip_spaces(s: &[u8]) -> Option<Vec<u8>> {
    let p = s.iter().position(|&c| !is_space(c))?;
    let s = &s[p..];
    let mut q = s.len() - 1;
    while q != 0 && is_space(s[q]) {
        q -= 1;
    }
    Some(if q == 0 { s.to_vec() } else { s[..=q].to_vec() })
}

/// `X509V3_parse_list`: `name[:value]` items separated by commas. The
/// scan stops at the first CR or LF, but the last item, as in C, runs to
/// the end of the string.
fn parse_list(line: &[u8]) -> Option<Vec<Cv>> {
    let line = &line[..line.iter().position(|&c| c == 0).unwrap_or(line.len())];
    let end = line
        .iter()
        .position(|&c| c == b'\r' || c == b'\n')
        .unwrap_or(line.len());
    let mut values = Vec::new();
    let mut in_value = false;
    let mut name = Vec::new();
    let mut q = 0;
    for (p, &c) in line[..end].iter().enumerate() {
        if in_value {
            if c == b',' {
                let Some(v) = strip_spaces(&line[q..p]) else {
                    x509v3_err(reason::INVALID_NULL_VALUE);
                    return None;
                };
                values.push(Cv {
                    name: std::mem::take(&mut name),
                    value: Some(v),
                });
                in_value = false;
                q = p + 1;
            }
        } else if c == b':' || c == b',' {
            let Some(n) = strip_spaces(&line[q..p]) else {
                x509v3_err(reason::INVALID_EMPTY_NAME);
                return None;
            };
            q = p + 1;
            if c == b':' {
                name = n;
                in_value = true;
            } else {
                values.push(Cv {
                    name: n,
                    value: None,
                });
            }
        }
    }
    if in_value {
        let Some(v) = strip_spaces(&line[q..]) else {
            x509v3_err(reason::INVALID_NULL_VALUE);
            return None;
        };
        values.push(Cv {
            name,
            value: Some(v),
        });
    } else {
        let Some(n) = strip_spaces(&line[q..]) else {
            x509v3_err(reason::INVALID_EMPTY_NAME);
            return None;
        };
        values.push(Cv {
            name: n,
            value: None,
        });
    }
    Some(values)
}

/// `X509V3_get_value_bool`: 0xff or 0.
fn value_bool(v: &Cv) -> R<u8> {
    match v.value.as_deref() {
        Some(b"TRUE" | b"true" | b"Y" | b"y" | b"YES" | b"yes") => Ok(0xff),
        Some(b"FALSE" | b"false" | b"N" | b"n" | b"NO" | b"no") => Ok(0),
        _ => {
            x509v3_err(reason::INVALID_BOOLEAN_STRING);
            Err(Fail::Error)
        }
    }
}

/// `i2c_ASN1_INTEGER`'s contents octets of a sign and big-endian
/// magnitude.
fn int_contents(neg: bool, mag: &[u8]) -> Vec<u8> {
    let mag = &mag[mag.iter().position(|&b| b != 0).unwrap_or(mag.len())..];
    let Some(&first) = mag.first() else {
        return vec![0];
    };
    if !neg {
        let mut v = Vec::with_capacity(mag.len() + 1);
        if first > 127 {
            v.push(0);
        }
        v.extend_from_slice(mag);
        return v;
    }
    // Two's complement of the magnitude.
    let mut v: Vec<u8> = mag.iter().map(|b| !b).collect();
    for b in v.iter_mut().rev() {
        let (n, carry) = b.overflowing_add(1);
        *b = n;
        if !carry {
            break;
        }
    }
    let pad = first > 128 || (first == 128 && mag[1..].iter().any(|&b| b != 0));
    if pad {
        v.insert(0, 0xff);
    }
    v
}

/// `n = n * base + d` over big-endian bytes.
fn mul_add(n: &mut Vec<u8>, base: u32, d: u32) {
    let mut carry = d;
    for b in n.iter_mut().rev() {
        let v = u32::from(*b) * base + carry;
        *b = v.to_le_bytes()[0];
        carry = v >> 8;
    }
    while carry > 0 {
        n.insert(0, carry.to_le_bytes()[0]);
        carry >>= 8;
    }
}

/// `s2i_ASN1_INTEGER`: the INTEGER's contents octets. `BN_dec2bn` and
/// `BN_hex2bn` take a `-` of their own, so `--5` is -5.
fn s2i_integer(value: Option<&[u8]>) -> R<Vec<u8>> {
    let Some(mut v) = value else {
        x509v3_err(reason::INVALID_NULL_VALUE);
        return Err(Fail::Error);
    };
    let mut neg = false;
    if let Some(r) = v.strip_prefix(b"-") {
        v = r;
        neg = true;
    }
    let (base, mut digits) = match v {
        [b'0', b'x' | b'X', r @ ..] => (16, r),
        _ => (10, v),
    };
    // BN_dec2bn / BN_hex2bn: an optional '-', then the digits, all of the
    // rest.
    let mut bn_neg = false;
    if let Some(r) = digits.strip_prefix(b"-") {
        digits = r;
        bn_neg = true;
    }
    let ok = !digits.is_empty() && digits.iter().all(|&c| char::from(c).is_digit(base));
    if !ok {
        x509v3_err(reason::BN_DEC2BN_ERROR);
        return Err(Fail::Error);
    }
    let mut mag = Vec::new();
    for &c in digits {
        mul_add(&mut mag, base, char::from(c).to_digit(base).unwrap_or(0));
    }
    let zero = mag.iter().all(|&b| b == 0);
    Ok(int_contents((neg || bn_neg) && !zero, &mag))
}

/// `OPENSSL_hexchar2int`.
fn hexchar(c: u8) -> Option<u8> {
    char::from(c)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

/// `OPENSSL_hexstr2buf`: hex digit pairs, `:` between them ignored.
fn hexstr2buf(s: &[u8]) -> Option<Vec<u8>> {
    if s.len() <= 1 {
        raise(lib::CRYPTO, CRYPTO_R_HEX_STRING_TOO_SHORT);
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let mut i = 0;
    while i < s.len() {
        let ch = s[i];
        i += 1;
        if ch == b':' {
            continue;
        }
        let Some(&cl) = s.get(i) else {
            raise(lib::CRYPTO, CRYPTO_R_ODD_NUMBER_OF_DIGITS);
            return None;
        };
        i += 1;
        let (Some(h), Some(l)) = (hexchar(ch), hexchar(cl)) else {
            raise(lib::CRYPTO, CRYPTO_R_ILLEGAL_HEX_DIGIT);
            return None;
        };
        out.push((h << 4) | l);
    }
    Some(out)
}

/// `ossl_v3_name_cmp(name, cmp) == 0`: `cmp`, alone or followed by `.`
/// and anything.
fn name_is(name: &[u8], cmp: &[u8]) -> bool {
    name.strip_prefix(cmp)
        .is_some_and(|r| r.is_empty() || r[0] == b'.')
}

/// `i2c_ASN1_BIT_STRING` of bits set by number.
fn bit_string(bits: &[usize]) -> Vec<u8> {
    let len = bits.iter().max().map_or(0, |&m| m / 8 + 1);
    let mut data = vec![0u8; len];
    for &b in bits {
        data[b / 8] |= 0x80 >> (b % 8);
    }
    while data.last() == Some(&0) {
        data.pop();
    }
    let unused = data
        .last()
        .map_or(0, |&j| u8::try_from(j.trailing_zeros()).unwrap_or(0));
    let mut v = vec![unused];
    v.extend_from_slice(&data);
    tlv(0x03, &v)
}

/// `key_usage_type_table`: bit, long name, short name.
const KEY_USAGE: &[(usize, &[u8], &[u8])] = &[
    (0, b"Digital Signature", b"digitalSignature"),
    (1, b"Non Repudiation", b"nonRepudiation"),
    (2, b"Key Encipherment", b"keyEncipherment"),
    (3, b"Data Encipherment", b"dataEncipherment"),
    (4, b"Key Agreement", b"keyAgreement"),
    (5, b"Certificate Sign", b"keyCertSign"),
    (6, b"CRL Sign", b"cRLSign"),
    (7, b"Encipher Only", b"encipherOnly"),
    (8, b"Decipher Only", b"decipherOnly"),
];

/// `ns_cert_type_table`.
const NS_CERT_TYPE: &[(usize, &[u8], &[u8])] = &[
    (0, b"SSL Client", b"client"),
    (1, b"SSL Server", b"server"),
    (2, b"S/MIME", b"email"),
    (3, b"Object Signing", b"objsign"),
    (4, b"Unused", b"reserved"),
    (5, b"SSL CA", b"sslCA"),
    (6, b"S/MIME CA", b"emailCA"),
    (7, b"Object Signing CA", b"objCA"),
];

/// `v2i_ASN1_BIT_STRING`.
fn v2i_bit_string(table: &[(usize, &[u8], &[u8])], nval: &[Cv]) -> R<Vec<u8>> {
    let mut bits = Vec::new();
    for v in nval {
        let Some(t) = table.iter().find(|t| t.2 == v.name || t.1 == v.name) else {
            x509v3_err(reason::UNKNOWN_BIT_STRING_ARGUMENT);
            return Err(Fail::Error);
        };
        bits.push(t.0);
    }
    Ok(bit_string(&bits))
}

/// `v2i_BASIC_CONSTRAINTS`.
fn v2i_basic_constraints(nval: &[Cv]) -> R<Vec<u8>> {
    let mut ca = 0u8;
    let mut pathlen = None;
    for v in nval {
        match &v.name[..] {
            b"CA" => ca = value_bool(v)?,
            b"pathlen" => pathlen = Some(s2i_integer(v.value.as_deref())?),
            _ => {
                x509v3_err(reason::INVALID_NAME);
                return Err(Fail::Error);
            }
        }
    }
    let mut body = Vec::new();
    if ca != 0 {
        body.extend_from_slice(&[0x01, 0x01, ca]);
    }
    if let Some(p) = pathlen {
        body.extend_from_slice(&tlv(0x02, &p));
    }
    Ok(tlv(0x30, &body))
}

/// `v2i_EXTENDED_KEY_USAGE`.
fn v2i_ext_key_usage(nval: &[Cv]) -> R<Vec<u8>> {
    let mut body = Vec::new();
    for v in nval {
        let text = v.value.as_deref().unwrap_or(&v.name);
        let Some(oid) = obj::txt2obj(text, false) else {
            x509v3_err(reason::INVALID_OBJECT_IDENTIFIER);
            return Err(Fail::Error);
        };
        if oid.is_empty() {
            // A name with no OID, which libcrypto fails to encode.
            return Err(Fail::Unsupported);
        }
        body.extend_from_slice(&tlv(0x06, &oid));
    }
    Ok(tlv(0x30, &body))
}

/// The public key bits of a `SubjectPublicKeyInfo`.
fn spki_key_bits(spki: &[u8]) -> Option<&[u8]> {
    use crate::pk::asn1::{tag, Reader};
    let mut r = Reader::new(spki);
    let mut s = r.sequence().ok()?;
    s.expect(tag::SEQUENCE).ok()?;
    let bits = s.expect(tag::BIT_STRING).ok()?;
    bits.value.get(1..)
}

/// `ossl_x509_pubkey_hash`: SHA-1 of the public key bits.
fn pubkey_hash(spki: &[u8]) -> R<Vec<u8>> {
    let bits = spki_key_bits(spki).ok_or(Fail::Unsupported)?;
    Ok(Sha1::digest(bits).to_vec())
}

/// `s2i_skey_id`.
fn s2i_skey_id(ctx: &Ctx<'_>, s: &[u8]) -> R<Vec<u8>> {
    let id = if s == b"none" {
        Vec::new()
    } else if s != b"hash" {
        hexstr2buf(s).ok_or(Fail::Error)?
    } else if ctx.test {
        Vec::new()
    } else {
        let Some(subj) = &ctx.subject else {
            x509v3_err(reason::NO_SUBJECT_DETAILS);
            return Err(Fail::Error);
        };
        pubkey_hash(subj.spki)?
    };
    Ok(tlv(0x04, &id))
}

/// The first extension of type `nid` the issuer has, from the list being
/// built when it issues itself.
fn issuer_ext<'b>(ctx: &'b Ctx<'_>, built: &'b [Ext], nid: i32) -> Option<&'b [u8]> {
    let oid = obj::nid2der(nid)?;
    match ctx.issuer {
        Issuer::None => None,
        Issuer::Itself { .. } => built.iter().find(|e| e.oid == oid).map(|e| &e.value[..]),
        Issuer::Cert(c) => c
            .extensions
            .iter()
            .find(|e| e.oid == oid)
            .map(|e| &e.value[..]),
    }
}

/// `X509V3_EXT_d2i` of a key identifier: the OCTET STRING's contents.
/// One that does not decode makes libcrypto raise decoder errors, not
/// ported: `Unsupported`.
fn d2i_octet_string(v: &[u8]) -> R<Vec<u8>> {
    let mut r = crate::pk::asn1::Reader::new(v);
    let t = r.any().map_err(|_| Fail::Unsupported)?;
    if t.tag != 0x04 {
        return Err(Fail::Unsupported);
    }
    Ok(t.value.to_vec())
}

/// `v2i_AUTHORITY_KEYID`.
fn v2i_authority_keyid(ctx: &Ctx<'_>, built: &[Ext], nval: &[Cv]) -> R<Vec<u8>> {
    if nval.len() == 1 && nval[0].name == b"none" {
        return Ok(tlv(0x30, &[]));
    }
    let (mut keyid, mut issuer) = (0, 0);
    for v in nval {
        let always = v.value.as_deref() == Some(b"always");
        match &v.name[..] {
            b"keyid" => keyid = if always { 2 } else { 1 },
            b"issuer" => issuer = if always { 2 } else { 1 },
            _ => {
                x509v3_err(reason::UNKNOWN_OPTION);
                return Err(Fail::Error);
            }
        }
    }
    if ctx.test {
        return Ok(tlv(0x30, &[]));
    }
    let (issuer_name, serial): (&[u8], &[u8]) = match ctx.issuer {
        Issuer::None => {
            x509v3_err(reason::NO_ISSUER_CERTIFICATE);
            return Err(Fail::Error);
        }
        Issuer::Itself {
            issuer_name,
            serial,
        } => (issuer_name, serial),
        Issuer::Cert(c) => (&c.issuer.der, &c.serial_der),
    };
    // With no issuer key given (PHP gives none), "self-signed" (`ss`)
    // means the certificate is its own issuer, so the issuer's key
    // identifier is always taken.
    let ss = matches!(ctx.issuer, Issuer::Itself { .. });
    let mut ikeyid = None;
    if keyid == 2 || (keyid == 1 && !ss) {
        if let Some(e) = issuer_ext(ctx, built, 82) {
            ikeyid = Some(d2i_octet_string(e)?);
        }
        if (keyid == 2 || issuer == 0) && ikeyid.as_ref().is_none_or(|k| k.len() <= 2) {
            x509v3_err(reason::UNABLE_TO_GET_ISSUER_KEYID);
            return Err(Fail::Error);
        }
    }
    let mut body = Vec::new();
    if let Some(k) = &ikeyid {
        body.extend_from_slice(&tlv(0x80, k));
    }
    if issuer == 2 || (issuer == 1 && ikeyid.is_none()) {
        let gen = tlv(0xA4, issuer_name);
        body.extend_from_slice(&tlv(0xA1, &gen));
        body.extend_from_slice(&tlv(0x82, serial));
    }
    Ok(tlv(0x30, &body))
}

/// `s2i_ASN1_IA5STRING` and the like: the value's bytes under `tag`.
fn s2i_string(tag: u8, s: Option<&[u8]>) -> R<Vec<u8>> {
    let Some(s) = s else {
        x509v3_err(reason::INVALID_NULL_ARGUMENT);
        return Err(Fail::Error);
    };
    Ok(tlv(tag, s))
}

/// `sscanf(in, "%d", …)` of one number at `p`: white space, a sign and
/// digits, stored to an `int` as glibc does (through a saturated `long`).
fn scan_int(s: &[u8], mut p: usize) -> Option<(i32, usize)> {
    while p < s.len() && is_space(s[p]) {
        p += 1;
    }
    let mut neg = false;
    if p < s.len() && (s[p] == b'-' || s[p] == b'+') {
        neg = s[p] == b'-';
        p += 1;
    }
    let start = p;
    let mut v: i64 = 0;
    while p < s.len() && s[p].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add(i64::from(s[p] - b'0'));
        p += 1;
    }
    if p == start {
        return None;
    }
    let v = if neg { v.saturating_neg() } else { v };
    // The `long` result is truncated to `int`.
    #[allow(clippy::cast_possible_truncation)]
    Some((v as i32, p))
}

/// `ipv4_from_asc`.
fn ipv4_from_asc(s: &[u8]) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    let mut p = 0;
    for (i, o) in out.iter_mut().enumerate() {
        if i > 0 {
            if s.get(p) != Some(&b'.') {
                return None;
            }
            p += 1;
        }
        let (v, np) = scan_int(s, p)?;
        *o = u8::try_from(v).ok()?;
        p = np;
    }
    match s.get(p) {
        None => Some(out),
        Some(&c) if is_space(c) => Some(out),
        _ => None,
    }
}

/// `ipv6_from_asc` with `ipv6_cb` over `CONF_parse_list(in, ':', 0, …)`.
fn ipv6_from_asc(s: &[u8]) -> Option<[u8; 16]> {
    let mut tmp = [0u8; 16];
    let mut total = 0usize;
    let mut zero_pos: Option<usize> = None;
    let mut zero_cnt = 0;
    let mut elems: Vec<&[u8]> = s.split(|&c| c == b':').collect();
    if s.is_empty() {
        elems = vec![&[]];
    }
    let count = elems.len();
    for (i, elem) in elems.into_iter().enumerate() {
        if total == 16 {
            return None;
        }
        if elem.is_empty() {
            match zero_pos {
                None => zero_pos = Some(total),
                Some(z) if z != total => return None,
                Some(_) => {}
            }
            zero_cnt += 1;
        } else if elem.len() > 4 {
            if total > 12 || i + 1 != count {
                return None;
            }
            tmp[total..total + 4].copy_from_slice(&ipv4_from_asc(elem)?);
            total += 4;
        } else {
            let mut num: u16 = 0;
            for &c in elem {
                num = (num << 4) | u16::from(hexchar(c)?);
            }
            tmp[total..total + 2].copy_from_slice(&num.to_be_bytes());
            total += 2;
        }
    }
    let mut v6 = [0u8; 16];
    match zero_pos {
        None => {
            if total != 16 {
                return None;
            }
            v6 = tmp;
        }
        Some(z) => {
            if total == 16 || zero_cnt > 3 {
                return None;
            }
            let ok = match zero_cnt {
                3 => total == 0,
                2 => z == 0 || z == total,
                _ => z != 0 && z != total,
            };
            if !ok {
                return None;
            }
            v6[..z].copy_from_slice(&tmp[..z]);
            let tail = total - z;
            v6[16 - tail..].copy_from_slice(&tmp[z..total]);
        }
    }
    Some(v6)
}

/// `a2i_IPADDRESS`.
fn a2i_ipaddress(s: &[u8]) -> Option<Vec<u8>> {
    if s.contains(&b':') {
        ipv6_from_asc(s).map(|a| a.to_vec())
    } else {
        ipv4_from_asc(s).map(|a| a.to_vec())
    }
}

/// `X509V3_NAME_from_section(nm, sk, MBSTRING_ASC)`.
fn name_from_section(sect: &[crate::nconf::ConfValue]) -> Option<NameBuilder> {
    let mut nm = NameBuilder::new();
    for v in sect {
        let mut ty = &v.name[..];
        if let Some(p) = ty.iter().position(|&c| c == b':' || c == b',' || c == b'.') {
            if p + 1 < ty.len() {
                ty = &ty[p + 1..];
            }
        }
        let mut mval = 0;
        if let Some(r) = ty.strip_prefix(b"+") {
            mval = -1;
            ty = r;
        }
        if !nm.add_entry_by_txt(ty, Inform::Asc, &v.value, -1, mval) {
            return None;
        }
    }
    Some(nm)
}

/// `v2i_GENERAL_NAME_ex`: the encoding of one `GeneralName`.
fn v2i_general_name(conf: &Conf, cnf: &Cv) -> R<Vec<u8>> {
    let Some(value) = cnf.value.as_deref() else {
        x509v3_err(reason::MISSING_VALUE);
        return Err(Fail::Error);
    };
    let name = &cnf.name[..];
    if name_is(name, b"email") {
        Ok(tlv(0x81, value))
    } else if name_is(name, b"URI") {
        Ok(tlv(0x86, value))
    } else if name_is(name, b"DNS") {
        Ok(tlv(0x82, value))
    } else if name_is(name, b"RID") {
        let Some(o) = obj::txt2obj(value, false) else {
            x509v3_err(reason::BAD_OBJECT);
            return Err(Fail::Error);
        };
        if o.is_empty() {
            return Err(Fail::Unsupported);
        }
        Ok(tlv(0x88, &o))
    } else if name_is(name, b"IP") {
        let Some(ip) = a2i_ipaddress(value) else {
            x509v3_err(reason::BAD_IP_ADDRESS);
            return Err(Fail::Error);
        };
        Ok(tlv(0x87, &ip))
    } else if name_is(name, b"dirName") {
        let Some(sect) = conf.section(value) else {
            x509v3_err(reason::SECTION_NOT_FOUND);
            x509v3_err(reason::DIRNAME_ERROR);
            return Err(Fail::Error);
        };
        let Some(nm) = name_from_section(sect) else {
            x509v3_err(reason::DIRNAME_ERROR);
            return Err(Fail::Error);
        };
        if !nm.encodable() {
            return Err(Fail::Unsupported);
        }
        Ok(tlv(0xA4, &nm.to_der()))
    } else if name_is(name, b"otherName") {
        if !value.contains(&b';') {
            x509v3_err(reason::OTHERNAME_ERROR);
            return Err(Fail::Error);
        }
        // The value is ASN1_generate_v3's syntax, not ported.
        Err(Fail::Unsupported)
    } else {
        x509v3_err(reason::UNSUPPORTED_OPTION);
        Err(Fail::Error)
    }
}

/// The `GeneralNames` of an alternative-name extension value, each one
/// as encoded. libcrypto decodes and re-encodes them, which keeps a DER
/// encoding as it is; anything else is not ported.
fn split_general_names(v: &[u8]) -> R<Vec<Vec<u8>>> {
    let mut r = crate::pk::asn1::Reader::new(v);
    let mut s = r.sequence().map_err(|_| Fail::Unsupported)?;
    let mut out = Vec::new();
    while !s.is_empty() {
        let before = s.rest();
        let t = s.any().map_err(|_| Fail::Unsupported)?;
        if t.tag & 0x1f > 8 || t.tag & 0xc0 != 0x80 {
            return Err(Fail::Unsupported);
        }
        out.push(before[..before.len() - s.rest().len()].to_vec());
    }
    Ok(out)
}

/// `v2i_subject_alt` and `v2i_issuer_alt`.
fn v2i_alt(
    conf: &Conf,
    ctx: &mut Ctx<'_>,
    built: &[Ext],
    nval: &[Cv],
    subject: bool,
) -> R<Vec<u8>> {
    let mut gens: Vec<Vec<u8>> = Vec::new();
    for cnf in nval {
        let v = cnf.value.as_deref();
        if subject && name_is(&cnf.name, b"email") && matches!(v, Some(b"copy" | b"move")) {
            copy_email(ctx, &mut gens, v == Some(b"move"))?;
        } else if !subject && name_is(&cnf.name, b"issuer") && v == Some(b"copy") {
            if ctx.test {
                continue;
            }
            if matches!(ctx.issuer, Issuer::None) {
                x509v3_err(reason::NO_ISSUER_DETAILS);
                return Err(Fail::Error);
            }
            if let Some(san) = issuer_ext(ctx, built, 85) {
                gens.extend(split_general_names(san)?);
            }
        } else {
            gens.push(v2i_general_name(conf, cnf)?);
        }
    }
    Ok(tlv(0x30, &gens.concat()))
}

/// `copy_email`: the subject's emailAddress entries as rfc822Names,
/// taken out of the subject with `move`.
fn copy_email(ctx: &mut Ctx<'_>, gens: &mut Vec<Vec<u8>>, move_p: bool) -> R<()> {
    if ctx.test {
        return Ok(());
    }
    let Some(subj) = ctx.subject.as_mut() else {
        x509v3_err(reason::NO_SUBJECT_DETAILS);
        return Err(Fail::Error);
    };
    let nm = &mut *subj.name;
    let mut i = -1;
    loop {
        i = nm.index_by_nid(48, i);
        let Ok(at) = usize::try_from(i) else {
            break;
        };
        gens.push(tlv(0x81, &nm.entries[at].value.data));
        if move_p {
            nm.delete_entry(at);
            i -= 1;
        }
    }
    Ok(())
}

/// A ported `v2i`: the configuration, the context, the extensions built
/// so far and the value's list.
type V2iFn = fn(&Conf, &mut Ctx<'_>, &[Ext], &[Cv]) -> R<Vec<u8>>;
/// A ported `s2i`.
type S2iFn = fn(&Ctx<'_>, &[u8]) -> R<Vec<u8>>;

/// How `X509V3_EXT_get_nid` handles an extension NID.
enum Method {
    /// `v2i`, ported.
    V2i(V2iFn),
    /// `s2i`, ported.
    S2i(S2iFn),
    /// A method with no `v2i`, `s2i` or `r2i`.
    NotSupported,
    /// A method not ported.
    Unported,
}

fn m_bit_string_ku(_: &Conf, _: &mut Ctx<'_>, _: &[Ext], n: &[Cv]) -> R<Vec<u8>> {
    v2i_bit_string(KEY_USAGE, n)
}
fn m_bit_string_ns(_: &Conf, _: &mut Ctx<'_>, _: &[Ext], n: &[Cv]) -> R<Vec<u8>> {
    v2i_bit_string(NS_CERT_TYPE, n)
}
fn m_bcons(_: &Conf, _: &mut Ctx<'_>, _: &[Ext], n: &[Cv]) -> R<Vec<u8>> {
    v2i_basic_constraints(n)
}
fn m_eku(_: &Conf, _: &mut Ctx<'_>, _: &[Ext], n: &[Cv]) -> R<Vec<u8>> {
    v2i_ext_key_usage(n)
}
fn m_akid(_: &Conf, ctx: &mut Ctx<'_>, b: &[Ext], n: &[Cv]) -> R<Vec<u8>> {
    v2i_authority_keyid(ctx, b, n)
}
fn m_san(c: &Conf, ctx: &mut Ctx<'_>, b: &[Ext], n: &[Cv]) -> R<Vec<u8>> {
    v2i_alt(c, ctx, b, n, true)
}
fn m_ian(c: &Conf, ctx: &mut Ctx<'_>, b: &[Ext], n: &[Cv]) -> R<Vec<u8>> {
    v2i_alt(c, ctx, b, n, false)
}
fn m_ia5(_: &Ctx<'_>, s: &[u8]) -> R<Vec<u8>> {
    s2i_string(0x16, Some(s))
}
fn m_utf8(_: &Ctx<'_>, s: &[u8]) -> R<Vec<u8>> {
    s2i_string(0x0C, Some(s))
}
// An `S2iFn`, so it returns the `R` the others need.
#[allow(clippy::unnecessary_wraps)]
fn m_null(_: &Ctx<'_>, _: &[u8]) -> R<Vec<u8>> {
    Ok(vec![0x05, 0x00])
}
fn m_int(_: &Ctx<'_>, s: &[u8]) -> R<Vec<u8>> {
    Ok(tlv(0x02, &s2i_integer(Some(s))?))
}

/// `X509V3_EXT_get_nid` over `standard_exts`.
fn method(nid: i32) -> Option<Method> {
    Some(match nid {
        71 => Method::V2i(m_bit_string_ns),
        72..=78 => Method::S2i(m_ia5),
        82 => Method::S2i(s2i_skey_id),
        83 => Method::V2i(m_bit_string_ku),
        85 => Method::V2i(m_san),
        86 => Method::V2i(m_ian),
        87 => Method::V2i(m_bcons),
        90 => Method::V2i(m_akid),
        126 => Method::V2i(m_eku),
        369 | 952 => Method::S2i(m_null),
        748 => Method::S2i(m_int),
        1007 => Method::S2i(m_utf8),
        84 | 88 | 140 | 141 | 142 | 366 | 367 | 370 | 371 | 430 | 771 | 951 | 954 | 1093 => {
            Method::NotSupported
        }
        89 | 103 | 143 | 177 | 290 | 291 | 368 | 398 | 401 | 663 | 666 | 747 | 770 | 857 | 1008
        | 1020 => Method::Unported,
        _ => return None,
    })
}

/// `do_ext_nconf`: the extension value.
fn do_ext_nconf(
    conf: &Conf,
    ctx: &mut Ctx<'_>,
    built: &[Ext],
    nid: i32,
    value: &[u8],
) -> R<Vec<u8>> {
    if nid == 0 {
        x509v3_err(reason::UNKNOWN_EXTENSION_NAME);
        return Err(Fail::Error);
    }
    match method(nid) {
        None => {
            x509v3_err(reason::UNKNOWN_EXTENSION);
            Err(Fail::Error)
        }
        Some(Method::Unported) => Err(Fail::Unsupported),
        Some(Method::NotSupported) => {
            x509v3_err(reason::EXTENSION_SETTING_NOT_SUPPORTED);
            Err(Fail::Error)
        }
        Some(Method::S2i(f)) => f(ctx, value),
        Some(Method::V2i(f)) => {
            let nval = if let Some(sect) = value.strip_prefix(b"@") {
                conf.section(sect).map(|s| {
                    s.iter()
                        .map(|v| Cv {
                            name: v.name.clone(),
                            value: Some(v.value.clone()),
                        })
                        .collect()
                })
            } else {
                parse_list(value)
            };
            match nval {
                Some(n) if !n.is_empty() => f(conf, ctx, built, &n),
                _ => {
                    x509v3_err(reason::INVALID_EXTENSION_STRING);
                    Err(Fail::Error)
                }
            }
        }
    }
}

/// `X509V3_EXT_nconf_int`: one `name = value` line.
fn ext_nconf(conf: &Conf, ctx: &mut Ctx<'_>, built: &[Ext], name: &[u8], value: &[u8]) -> R<Ext> {
    let mut value = value;
    let mut critical = false;
    if let Some(r) = value.strip_prefix(b"critical,") {
        critical = true;
        value = &r[r.iter().take_while(|&&c| is_space(c)).count()..];
    }
    let generic = if let Some(r) = value.strip_prefix(b"DER:") {
        Some((1, r))
    } else {
        value.strip_prefix(b"ASN1:").map(|r| (2, r))
    };
    if let Some((kind, r)) = generic {
        let r = &r[r.iter().take_while(|&&c| is_space(c)).count()..];
        let Some(oid) = obj::txt2obj(name, false) else {
            x509v3_err(reason::EXTENSION_NAME_ERROR);
            return Err(Fail::Error);
        };
        if kind == 2 || oid.is_empty() {
            // ASN1_generate_v3 is not ported, and libcrypto fails to
            // encode an object from a name with no OID.
            return Err(Fail::Unsupported);
        }
        let Some(der) = hexstr2buf(r) else {
            x509v3_err(reason::EXTENSION_VALUE_ERROR);
            return Err(Fail::Error);
        };
        return Ok(Ext {
            oid,
            critical,
            value: der,
        });
    }
    let nid = obj::sn2nid_bytes(name);
    match do_ext_nconf(conf, ctx, built, nid, value) {
        Ok(v) => Ok(Ext {
            oid: obj::nid2der(nid).map(<[u8]>::to_vec).unwrap_or_default(),
            critical,
            value: v,
        }),
        Err(Fail::Error) => {
            x509v3_err(reason::ERROR_IN_EXTENSION);
            Err(Fail::Error)
        }
        Err(Fail::Unsupported) => Err(Fail::Unsupported),
    }
}

/// `X509V3_EXT_add_nconf_sk(conf, ctx, section, sk)`: the extensions of
/// `section`, appended to `sk` (`None` checks the syntax only). A
/// missing section fails without an error, as in C.
pub fn add_nconf_sk(
    conf: &Conf,
    ctx: &mut Ctx<'_>,
    section: &[u8],
    sk: Option<&mut Vec<Ext>>,
) -> R<()> {
    let Some(nval) = conf.section(section) else {
        return Err(Fail::Error);
    };
    let mut local = Vec::new();
    let sk = sk.unwrap_or(&mut local);
    for val in nval {
        let ext = ext_nconf(conf, ctx, sk, &val.name, &val.value)?;
        sk.push(ext);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
