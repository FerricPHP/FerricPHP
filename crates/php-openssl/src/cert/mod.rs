// Derived from OpenSSL 3.0.13 crypto/x509/x_x509.c, x_name.c, x_pubkey.c,
// x_exten.c, x_crl.c, x509_obj.c, x509_cmp.c, v3_lib.c, crypto/asn1/a_mbstr.c,
// a_strex.c, a_utf8.c, a_int.c, a_bitstr.c, tasn_dec.c and
// crypto/x509/v3_utl.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! X.509 certificates decoded in Rust: the fields `openssl_x509_parse`
//! shows, the forms of a name (`X509_NAME_oneline`, the canonical encoding
//! behind `X509_NAME_hash_ex` and `X509_NAME_cmp`), serial numbers as
//! `BN_bn2hex` and `i2s_ASN1_INTEGER` print them, the extension printers
//! ([`ext`]) and the purpose checks ([`purpose`]).

pub mod cmsenv;
pub mod cmssd;
pub mod cmsvfy;
pub mod ext;
pub mod mbstr;
pub mod newcert;
pub mod p7;
pub mod p7enc;
pub mod p7verify;
pub mod pkcs12;
pub mod pkcs7;
pub mod print;
pub mod purpose;
pub mod req;
pub mod smime;
pub mod spki;
pub mod text;
pub mod v3conf;
pub mod verify;
pub mod vfy;
pub mod x509att;
pub mod x509name;

use std::cmp::Ordering;
use std::fmt::Write as _;

use crate::pk::asn1::{tag, DerError, Reader, Tlv};
use crate::pk::err::{self, lib};

/// Universal type numbers (`V_ASN1_*`).
pub mod vt {
    pub const BOOLEAN: u8 = 1;
    pub const INTEGER: u8 = 2;
    pub const BIT_STRING: u8 = 3;
    pub const OCTET_STRING: u8 = 4;
    pub const OBJECT: u8 = 6;
    pub const UTF8STRING: u8 = 12;
    pub const SEQUENCE: u8 = 16;
    pub const NUMERICSTRING: u8 = 18;
    pub const PRINTABLESTRING: u8 = 19;
    pub const T61STRING: u8 = 20;
    pub const IA5STRING: u8 = 22;
    pub const UTCTIME: u8 = 23;
    pub const GENERALIZEDTIME: u8 = 24;
    pub const VISIBLESTRING: u8 = 26;
    pub const GENERALSTRING: u8 = 27;
    pub const UNIVERSALSTRING: u8 = 28;
    pub const BMPSTRING: u8 = 30;
}

const ASN1_R_ILLEGAL_CHARACTERS: u32 = 124;
const ASN1_R_INVALID_BMPSTRING_LENGTH: u32 = 129;
const ASN1_R_INVALID_UNIVERSALSTRING_LENGTH: u32 = 133;
const ASN1_R_INVALID_UTF8STRING: u32 = 134;
const X509_R_NAME_TOO_LONG: u32 = 134;
/// `NAME_ONELINE_MAX`.
const NAME_ONELINE_MAX: usize = 1024 * 1024;

/// `OBJ_obj2nid`: the built-in table, then the objects `openssl.cnf`'s
/// `oid_section` added.
pub fn obj2nid(der: &[u8]) -> i32 {
    crate::obj::obj2nid(der)
}

/// `OBJ_nid2sn`, added objects included.
pub fn nid2sn(nid: i32) -> Option<String> {
    crate::obj::nid2sn(nid).map(str::to_owned)
}

/// `OBJ_nid2ln`, added objects included.
pub fn nid2ln(nid: i32) -> Option<String> {
    crate::obj::nid2ln(nid).map(str::to_owned)
}

/// `OBJ_obj2txt(buf, size, obj, no_name)`, truncated as a `size`-byte
/// buffer truncates it.
pub fn obj2txt(der: &[u8], no_name: bool, size: usize) -> String {
    let nid = obj2nid(der);
    let mut s = if !no_name && nid != 0 {
        nid2ln(nid).or_else(|| nid2sn(nid))
    } else {
        None
    }
    .or_else(|| crate::obj::dotted(der))
    .unwrap_or_default();
    s.truncate(size.saturating_sub(1));
    s
}

/// `ossl_c2i_ASN1_OBJECT`'s encoding checks: contents that end inside a
/// sub-identifier, or a sub-identifier padded with a leading 0x80, do
/// not decode.
pub fn object_ok(c: &[u8]) -> bool {
    if c.last().is_none_or(|&b| b & 0x80 != 0) {
        return false;
    }
    if obj2nid(c) != 0 {
        return true;
    }
    !c.iter()
        .enumerate()
        .any(|(i, &b)| b == 0x80 && (i == 0 || c[i - 1] & 0x80 == 0))
}

/// `i2t_ASN1_OBJECT(buf, size, obj)`.
pub fn i2t(der: &[u8], size: usize) -> String {
    obj2txt(der, false, size)
}

/// An `ASN1_INTEGER`: sign and big-endian magnitude without leading zeros.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Int {
    pub neg: bool,
    pub mag: Vec<u8>,
}

impl Int {
    /// `c2i_ASN1_INTEGER` of DER contents: `None` where `c2i_ibuf` fails
    /// (no contents, or an illegal padding octet).
    pub fn decode(c: &[u8]) -> Option<Int> {
        let (&first, rest) = c.split_first()?;
        if let Some(&second) = rest.first() {
            let neg = first & 0x80 != 0;
            let pad = first == 0 || (first == 0xff && rest.iter().any(|&b| b != 0));
            if pad && neg == (second & 0x80 != 0) {
                return None;
            }
        }
        Some(Int::from_content(c))
    }

    /// `ASN1_INTEGER_get_int64`: `None` where it raises an error (a value
    /// past the range of an `int64_t`).
    pub fn int64(&self) -> Option<i64> {
        if self.mag.len() > 8 {
            return None;
        }
        let v = self
            .mag
            .iter()
            .fold(0u64, |acc, &b| (acc << 8) | u64::from(b));
        if !self.neg {
            return i64::try_from(v).ok();
        }
        match i64::try_from(v) {
            Ok(v) => Some(-v),
            Err(_) => (v == 1 << 63).then_some(i64::MIN),
        }
    }

    /// `c2i_ASN1_INTEGER` of DER contents (two's complement).
    pub fn from_content(c: &[u8]) -> Int {
        let neg = c.first().is_some_and(|&b| b & 0x80 != 0);
        let mut mag = if neg {
            // Two's complement negation.
            let mut v: Vec<u8> = c.iter().map(|b| !b).collect();
            for b in v.iter_mut().rev() {
                let (n, carry) = b.overflowing_add(1);
                *b = n;
                if !carry {
                    break;
                }
            }
            v
        } else {
            c.to_vec()
        };
        let z = mag.iter().take_while(|&&b| b == 0).count();
        mag.drain(..z);
        Int {
            neg: neg && !mag.is_empty(),
            mag,
        }
    }

    fn bits(&self) -> usize {
        self.mag.first().map_or(0, |&b| {
            (self.mag.len() - 1) * 8 + (8 - b.leading_zeros() as usize)
        })
    }

    /// `BN_bn2hex(ASN1_INTEGER_to_BN(a))`.
    pub fn bn2hex(&self) -> String {
        if self.mag.is_empty() {
            return "0".to_owned();
        }
        let mut s = String::with_capacity(self.mag.len() * 2 + 1);
        if self.neg {
            s.push('-');
        }
        for b in &self.mag {
            let _ = write!(s, "{b:02X}");
        }
        s
    }

    /// `i2s_ASN1_INTEGER`: decimal below 128 bits, else `0x` hex.
    pub fn i2s(&self) -> String {
        if self.bits() < 128 {
            let v = self
                .mag
                .iter()
                .fold(0u128, |acc, &b| (acc << 8) | u128::from(b));
            if self.neg {
                format!("-{v}")
            } else {
                v.to_string()
            }
        } else {
            let hex = self.bn2hex();
            match hex.strip_prefix('-') {
                Some(h) => format!("-0x{h}"),
                None => format!("0x{hex}"),
            }
        }
    }

    /// `ASN1_INTEGER_get` for small values (`-1` when it does not fit, as
    /// C's error return).
    pub fn get(&self) -> i64 {
        if self.mag.len() > 8 {
            return -1;
        }
        let v = self
            .mag
            .iter()
            .fold(0u64, |acc, &b| (acc << 8) | u64::from(b));
        match i64::try_from(v) {
            Ok(v) if self.neg => -v,
            Ok(v) => v,
            Err(_) => -1,
        }
    }

    /// `ASN1_INTEGER_cmp`.
    pub fn cmp_int(&self, o: &Int) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (n, _) => {
                let c = self
                    .mag
                    .len()
                    .cmp(&o.mag.len())
                    .then_with(|| self.mag.cmp(&o.mag));
                if n {
                    c.reverse()
                } else {
                    c
                }
            }
        }
    }
}

/// `OPENSSL_buf2hexstr`: upper-case hex pairs joined by `:`.
pub fn buf2hexstr(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 3);
    for (i, x) in b.iter().enumerate() {
        if i > 0 {
            s.push(':');
        }
        let _ = write!(s, "{x:02X}");
    }
    s
}

/// `ASN1_STRING_to_UTF8` of a string of universal type `kind`; `None` is
/// C's -1 (with an error raised when the contents are malformed).
pub fn to_utf8(kind: u8, data: &[u8]) -> Option<Vec<u8>> {
    let chars: Vec<u32> = match kind {
        vt::UTF8STRING => {
            // UTF8_getc plus in_utf8 accept exactly well-formed UTF-8.
            if std::str::from_utf8(data).is_err() {
                err::raise(lib::ASN1, ASN1_R_INVALID_UTF8STRING);
                return None;
            }
            return Some(data.to_vec());
        }
        vt::NUMERICSTRING
        | vt::PRINTABLESTRING
        | vt::T61STRING
        | vt::IA5STRING
        | vt::UTCTIME
        | vt::GENERALIZEDTIME
        | vt::VISIBLESTRING => data.iter().map(|&b| u32::from(b)).collect(),
        vt::BMPSTRING => {
            if data.len() % 2 != 0 {
                err::raise(lib::ASN1, ASN1_R_INVALID_BMPSTRING_LENGTH);
                return None;
            }
            data.as_chunks::<2>()
                .0
                .iter()
                .map(|c| u32::from(u16::from_be_bytes(*c)))
                .collect()
        }
        vt::UNIVERSALSTRING => {
            if data.len() % 4 != 0 {
                err::raise(lib::ASN1, ASN1_R_INVALID_UNIVERSALSTRING_LENGTH);
                return None;
            }
            data.as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_be_bytes(*c))
                .collect()
        }
        _ => return None,
    };
    let mut out = String::with_capacity(chars.len());
    for c in chars {
        // type_str: a character UTF-8 cannot hold.
        let Some(ch) = char::from_u32(c) else {
            err::raise(lib::ASN1, ASN1_R_ILLEGAL_CHARACTERS);
            return None;
        };
        out.push(ch);
    }
    Some(out.into_bytes())
}

/// One `X509_NAME_ENTRY`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The attribute type's OID contents.
    pub oid: Vec<u8>,
    /// Index of its RDN (`set`).
    pub set: usize,
    /// The value's universal type.
    pub kind: u8,
    /// The value's contents as `ASN1_STRING` data: a BIT STRING's bits
    /// without the unused-bits octet, a SEQUENCE whole.
    pub value: Vec<u8>,
    /// The value's whole encoding.
    pub der: Vec<u8>,
}

/// An `X509_NAME`: its entries and its canonical encoding.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Name {
    pub entries: Vec<Entry>,
    /// The DER encoding as read.
    pub der: Vec<u8>,
    canon: Vec<u8>,
}

/// ASN.1 types `asn1_string_canon` folds (`ASN1_MASK_CANON`).
fn canon_kind(kind: u8) -> bool {
    matches!(
        kind,
        vt::UTF8STRING
            | vt::BMPSTRING
            | vt::UNIVERSALSTRING
            | vt::PRINTABLESTRING
            | vt::T61STRING
            | vt::IA5STRING
            | vt::VISIBLESTRING
    )
}

/// `ossl_isspace`.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `asn1_string_canon`: UTF-8, outer white space dropped, inner runs
/// collapsed to one space, ASCII lower-cased.
fn string_canon(kind: u8, value: &[u8]) -> Option<(u8, Vec<u8>)> {
    if !canon_kind(kind) {
        return Some((kind, value.to_vec()));
    }
    let s = to_utf8(kind, value)?;
    let start = s.iter().position(|&b| !is_space(b)).unwrap_or(s.len());
    let end = s
        .iter()
        .rposition(|&b| !is_space(b))
        .map_or(start, |i| i + 1);
    let mut out = Vec::with_capacity(end - start);
    let mut i = start;
    while i < end {
        let b = s[i];
        if b >= 0x80 {
            out.push(b);
            i += 1;
        } else if is_space(b) {
            out.push(b' ');
            while i < end && is_space(s[i]) {
                i += 1;
            }
        } else {
            out.push(b.to_ascii_lowercase());
            i += 1;
        }
    }
    Some((vt::UTF8STRING, out))
}

/// The DER of one TLV.
pub(crate) fn tlv(t: u8, value: &[u8]) -> Vec<u8> {
    let mut out = vec![t];
    let n = value.len();
    if n < 0x80 {
        out.push(u8::try_from(n).unwrap_or(0));
    } else {
        let be = n.to_be_bytes();
        let z = be.iter().take_while(|&&b| b == 0).count();
        out.push(0x80 | u8::try_from(be.len() - z).unwrap_or(0));
        out.extend_from_slice(&be[z..]);
    }
    out.extend_from_slice(value);
    out
}

/// `der_cmp`, the SET OF sort order of `asn1_set_seq_out`.
pub(crate) fn der_cmp(a: &[u8], b: &[u8]) -> Ordering {
    let n = a.len().min(b.len());
    a[..n].cmp(&b[..n]).then(a.len().cmp(&b.len()))
}

impl Name {
    /// `x509_name_ex_d2i` of a whole `Name` (a SEQUENCE OF SET OF
    /// `AttributeTypeAndValue`).
    pub fn decode(t: &Tlv<'_>) -> Option<Name> {
        if t.tag != tag::SEQUENCE {
            return None;
        }
        let mut entries = Vec::new();
        let mut rdns = Reader::new(t.value);
        let mut set = 0;
        while !rdns.is_empty() {
            let rdn = rdns.expect(tag::SET).ok()?;
            let mut r = Reader::new(rdn.value);
            while !r.is_empty() {
                let mut atv = r.sequence().ok()?;
                let oid = atv.oid().ok()?.to_vec();
                let v = atv.any().ok()?;
                // ASN1_PRINTABLE: a universal string type, or a SEQUENCE.
                let (kind, value) = match v.tag {
                    0x30 => (vt::SEQUENCE, v.raw.to_vec()),
                    0x03 => (vt::BIT_STRING, v.value.get(1..)?.to_vec()),
                    t if t & 0xe0 == 0 => (t, v.value.to_vec()),
                    _ => return None,
                };
                entries.push(Entry {
                    oid,
                    set,
                    kind,
                    value,
                    der: v.raw.to_vec(),
                });
            }
            set += 1;
        }
        let mut n = Name {
            entries,
            der: t.raw.to_vec(),
            canon: Vec::new(),
        };
        n.canon = n.canonical()?;
        Some(n)
    }

    /// `x509_name_canon`: each RDN as a SET of canonical entries, the SETs
    /// concatenated; empty for an empty name.
    fn canonical(&self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.entries.len() {
            let set = self.entries[i].set;
            let mut items = Vec::new();
            while i < self.entries.len() && self.entries[i].set == set {
                let e = &self.entries[i];
                let mut body = tlv(tag::OID, &e.oid);
                if canon_kind(e.kind) {
                    let (k, v) = string_canon(e.kind, &e.value)?;
                    body.extend(tlv(k, &v));
                } else {
                    body.extend_from_slice(&e.der);
                }
                items.push(tlv(tag::SEQUENCE, &body));
                i += 1;
            }
            items.sort_by(|a, b| der_cmp(a, b));
            out.extend(tlv(tag::SET, &items.concat()));
        }
        Some(out)
    }

    /// `X509_NAME_hash_ex`: the first four bytes of the SHA-1 of the
    /// canonical encoding, little-endian.
    pub fn hash(&self) -> u32 {
        let md = crate::evp::digest::Md::by_name(b"sha1").and_then(|m| m.digest(&self.canon));
        md.map_or(0, |d| u32::from_le_bytes([d[0], d[1], d[2], d[3]]))
    }

    /// `X509_NAME_cmp`.
    pub fn cmp_name(&self, o: &Name) -> Ordering {
        self.canon
            .len()
            .cmp(&o.canon.len())
            .then_with(|| self.canon.cmp(&o.canon))
    }

    /// `X509_NAME_oneline(name, NULL, 0)`.
    pub fn oneline(&self) -> Option<Vec<u8>> {
        self.oneline_buf(None)
    }

    /// `X509_NAME_oneline` into a `len`-byte buffer (`None`: allocated):
    /// an entry that does not fit ends the text.
    pub fn oneline_buf(&self, len: Option<usize>) -> Option<Vec<u8>> {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        let mut out = Vec::new();
        let cap = len.map(|l| l.saturating_sub(1));
        let mut prev_set = None;
        for e in &self.entries {
            let nid = obj2nid(&e.oid);
            let s = (nid != 0)
                .then(|| nid2sn(nid))
                .flatten()
                .unwrap_or_else(|| i2t(&e.oid, 80));
            let q = &e.value;
            if q.len() > NAME_ONELINE_MAX {
                err::raise(lib::X509, X509_R_NAME_TOO_LONG);
                return None;
            }
            // A GeneralString of 4-byte characters with only the low bytes
            // set prints those bytes.
            let mut doit = [true; 4];
            if e.kind == vt::GENERALSTRING && q.len() % 4 == 0 {
                let mut nz = [false; 4];
                for (j, &b) in q.iter().enumerate() {
                    if b != 0 {
                        nz[j & 3] = true;
                    }
                }
                if !(nz[0] || nz[1] || nz[2]) {
                    doit = [false, false, false, true];
                }
            }
            let mut l2 = 0;
            for (j, &b) in q.iter().enumerate() {
                if !doit[j & 3] {
                    continue;
                }
                l2 += 1;
                if b == b'/' || b == b'+' {
                    l2 += 1;
                } else if !(b' '..=b'~').contains(&b) {
                    l2 += 3;
                }
            }
            let l = out.len() + 1 + s.len() + 1 + l2;
            if l > NAME_ONELINE_MAX {
                err::raise(lib::X509, X509_R_NAME_TOO_LONG);
                return None;
            }
            if cap.is_some_and(|c| l > c) {
                break;
            }
            out.push(if prev_set == Some(e.set) { b'+' } else { b'/' });
            out.extend_from_slice(s.as_bytes());
            out.push(b'=');
            for (j, &b) in q.iter().enumerate() {
                if !doit[j & 3] {
                    continue;
                }
                if (b' '..=b'~').contains(&b) {
                    if b == b'/' || b == b'+' {
                        out.push(b'\\');
                    }
                    out.push(b);
                } else {
                    out.extend_from_slice(&[
                        b'\\',
                        b'x',
                        HEX[usize::from(b >> 4)],
                        HEX[usize::from(b & 15)],
                    ]);
                }
            }
            prev_set = Some(e.set);
        }
        Some(out)
    }
}

/// An `ASN1_TIME`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Time {
    /// `V_ASN1_UTCTIME` or `V_ASN1_GENERALIZEDTIME`.
    pub kind: u8,
    pub data: Vec<u8>,
}

/// One `X509_EXTENSION`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extension {
    pub oid: Vec<u8>,
    pub critical: bool,
    /// The `extnValue` contents.
    pub value: Vec<u8>,
}

impl Extension {
    /// `OBJ_obj2nid` of the extension's type.
    pub fn nid(&self) -> i32 {
        obj2nid(&self.oid)
    }
}

/// An extension that occurs more than once (`X509_get_ext_d2i`'s -2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Duplicate;

/// The certificate `der` encodes, when it is the whole of `der` and
/// libcrypto reads it as Rust does: `d2i_X509` decodes it without raising
/// anything and `i2d_X509` gives `der` back.
pub fn decode_canonical(der: &[u8]) -> Option<Cert> {
    let c = pkcs12::canonical_cert(der).filter(|c| c.len() == der.len())?;
    Cert::decode(&c)
}

/// A decoded `X509`.
#[derive(Debug, Clone)]
pub struct Cert {
    /// The DER encoding.
    pub der: Vec<u8>,
    /// The `tbsCertificate` encoding, as signed.
    pub tbs: Vec<u8>,
    /// `X509_get_version` (0 for v1).
    pub version: i64,
    pub serial: Int,
    /// The serial number's INTEGER contents.
    pub serial_der: Vec<u8>,
    pub issuer: Name,
    pub not_before: Time,
    pub not_after: Time,
    pub subject: Name,
    /// The `SubjectPublicKeyInfo` encoding.
    pub spki: Vec<u8>,
    /// The `issuerUniqueID` and `subjectUniqueID` BIT STRING contents
    /// (with their unused-bits octet).
    pub issuer_uid: Option<Vec<u8>>,
    pub subject_uid: Option<Vec<u8>>,
    pub extensions: Vec<Extension>,
    /// The outer `signatureAlgorithm`: OID contents and raw parameters.
    pub sig_alg: (Vec<u8>, Option<Vec<u8>>),
    /// The `tbsCertificate`'s `signature` algorithm.
    pub tbs_sig_alg: (Vec<u8>, Option<Vec<u8>>),
    /// The signature bits (the unused-bits octet dropped).
    pub signature: Vec<u8>,
    /// The signature's unused-bits octet.
    pub sig_unused: u8,
}

fn alg_id(r: &mut Reader<'_>) -> Result<(Vec<u8>, Option<Vec<u8>>), DerError> {
    let mut s = r.sequence()?;
    let oid = s.oid()?.to_vec();
    let params = if s.is_empty() {
        None
    } else {
        Some(s.any()?.raw.to_vec())
    };
    Ok((oid, params))
}

/// `d2i_X509_EXTENSIONS` of the `SEQUENCE OF Extension` at the start of
/// `der`.
fn extension_list(der: &[u8]) -> Option<Vec<Extension>> {
    let mut outer = Reader::new(der);
    let mut list = outer.sequence().ok()?;
    let mut extensions = Vec::new();
    while !list.is_empty() {
        let mut e = list.sequence().ok()?;
        let oid = e.oid().ok()?.to_vec();
        let critical = e.peek_tag() == Some(tag::BOOLEAN)
            && e.any().ok()?.value.first().is_some_and(|&b| b != 0);
        let value = e.octets().ok()?.to_vec();
        extensions.push(Extension {
            oid,
            critical,
            value,
        });
    }
    Some(extensions)
}

fn time(r: &mut Reader<'_>) -> Option<Time> {
    let t = r.any().ok()?;
    let kind = match t.tag {
        0x17 => vt::UTCTIME,
        0x18 => vt::GENERALIZEDTIME,
        _ => return None,
    };
    Some(Time {
        kind,
        data: t.value.to_vec(),
    })
}

/// `X509_NAME_MAX`: the most of its input `x509_name_ex_d2i` reads.
const X509_NAME_MAX: usize = 1024 * 1024;

/// A field read: `Some` where libcrypto's template decodes it.
pub(super) type Field = Option<()>;

/// An `ASN1_INTEGER`, as `c2i_ASN1_INTEGER` takes it.
fn integer_field(r: &mut Reader<'_>) -> Field {
    Int::decode(r.expect(tag::INTEGER).ok()?.value).map(|_| ())
}

/// `ossl_c2i_ASN1_BIT_STRING`'s checks on a primitive BIT STRING's
/// contents.
fn bit_string_ok(c: &[u8]) -> bool {
    c.first().is_some_and(|&u| u <= 7)
}

/// An `X509_ALGOR`: an OBJECT and an optional ANY, nothing else.
fn algor_field(r: &mut Reader<'_>) -> Field {
    let mut a = r.sequence().ok()?;
    if !object_ok(a.oid().ok()?) {
        return None;
    }
    if !a.is_empty() {
        let t = a.any().ok()?;
        let (used, _) = spki::any(t.raw)?;
        if used != t.raw.len() {
            return None;
        }
    }
    a.is_empty().then_some(())
}

/// An `ASN1_TIME`: a primitive `UTCTime` or `GeneralizedTime` (`d2i` does not
/// read its contents).
fn time_field(r: &mut Reader<'_>) -> Field {
    matches!(r.any().ok()?.tag, 0x17 | 0x18).then_some(())
}

/// `x509_name_ex_d2i`: a SEQUENCE OF non-empty SET OF `X509_NAME_ENTRY`
/// whose values are of the universal types `ASN1_PRINTABLE` takes
/// (`B_ASN1_PRINTABLE` without `B_ASN1_UNKNOWN`), primitive, with the
/// lengths `asn1_ex_c2i` requires, then `x509_name_canon`.
pub(super) fn name_field(r: &mut Reader<'_>) -> Field {
    let t = r.expect(tag::SEQUENCE).ok()?;
    if t.raw.len() > X509_NAME_MAX {
        return None;
    }
    let mut rdns = Reader::new(t.value);
    while !rdns.is_empty() {
        let mut set = Reader::new(rdns.expect(tag::SET).ok()?.value);
        if set.is_empty() {
            return None;
        }
        while !set.is_empty() {
            let mut atv = set.sequence().ok()?;
            if !object_ok(atv.oid().ok()?) {
                return None;
            }
            let v = atv.any().ok()?;
            let ok = match v.tag {
                0x03 => bit_string_ok(v.value),
                0x0c | 0x12 | 0x13 | 0x14 | 0x16 | 0x30 => true,
                0x1c => v.value.len() % 4 == 0,
                0x1e => v.value.len() % 2 == 0,
                _ => false,
            };
            if !ok || !atv.is_empty() {
                return None;
            }
        }
    }
    Name::decode(&t).map(|_| ())
}

/// An `X509_EXTENSION`: an OBJECT, an optional one-octet BOOLEAN and a
/// primitive OCTET STRING. Returns the OBJECT and the OCTET STRING's
/// contents.
fn extension_field<'a>(r: &mut Reader<'a>) -> Option<(&'a [u8], &'a [u8])> {
    let mut e = r.sequence().ok()?;
    let oid = e.oid().ok()?;
    if !object_ok(oid) {
        return None;
    }
    if e.peek_tag() == Some(tag::BOOLEAN) && e.any().ok()?.value.len() != 1 {
        return None;
    }
    let value = e.octets().ok()?;
    e.is_empty().then_some((oid, value))
}

/// A `SEQUENCE OF X509_EXTENSION`.
fn extensions_field<'a>(r: &mut Reader<'a>) -> Option<Vec<(&'a [u8], &'a [u8])>> {
    let mut list = r.sequence().ok()?;
    let mut out = Vec::new();
    while !list.is_empty() {
        out.push(extension_field(&mut list)?);
    }
    Some(out)
}

/// `[n]` EXPLICIT around exactly one field that `f` reads, if it is next.
fn explicit(r: &mut Reader<'_>, n: u8, f: impl FnOnce(&mut Reader<'_>) -> Field) -> Field {
    if let Some(mut c) = r.context(n).ok()? {
        f(&mut c)?;
        if !c.is_empty() {
            return None;
        }
    }
    Some(())
}

/// Whether `d2i_X509` decodes the `tbsCertificate` contents `tbs`: the
/// `X509_CINF` template of `x_x509.c`, with `X509_VAL`, the
/// `X509_PUBKEY_INTERNAL` of `x_pubkey.c` (whose key need not decode) and
/// the names of `x_name.c`. Read as DER only: `false` wherever libcrypto
/// might refuse the input or reads it as BER, so that the caller can leave
/// such input to libcrypto, which raises C's errors. It may raise errors
/// when it answers `false`.
#[must_use]
pub fn cinf_ok(tbs: &[u8]) -> bool {
    fn cinf(t: &mut Reader<'_>) -> Field {
        explicit(t, 0, integer_field)?;
        integer_field(t)?;
        algor_field(t)?;
        name_field(t)?;
        let mut val = t.sequence().ok()?;
        time_field(&mut val)?;
        time_field(&mut val)?;
        if !val.is_empty() {
            return None;
        }
        name_field(t)?;
        let mut key = t.sequence().ok()?;
        algor_field(&mut key)?;
        if !bit_string_ok(key.expect(tag::BIT_STRING).ok()?.value) || !key.is_empty() {
            return None;
        }
        for uid in [0x81, 0x82] {
            if t.peek_tag() == Some(uid) && !bit_string_ok(t.any().ok()?.value) {
                return None;
            }
        }
        explicit(t, 3, |e| extensions_field(e).map(|_| ()))?;
        t.is_empty().then_some(())
    }
    cinf(&mut Reader::new(tbs)).is_some()
}

/// `X509V3_get_d2i` of extension `nid` in `exts` without raising an
/// error: absent or repeated (neither decoded), or once with a value its
/// method decodes. A value the printer port cannot follow counts as one
/// that raises.
fn ext_d2i_quiet(exts: &[(&[u8], &[u8])], nid: i32) -> bool {
    let mut found = exts.iter().filter(|(oid, _)| obj2nid(oid) == nid);
    match (found.next(), found.next()) {
        (Some((_, value)), None) => matches!(
            ext::print(nid, value),
            ext::Printed::Text(_) | ext::Printed::Failed(_)
        ),
        _ => true,
    }
}

/// An issuing distribution point whose name is relative to the CRL's
/// issuer: `DIST_POINT_set_dpname` builds that name, and may raise.
fn idp_relative(exts: &[(&[u8], &[u8])]) -> bool {
    exts.iter()
        .filter(|(oid, _)| obj2nid(oid) == ext::NID_ISSUING_DISTRIBUTION_POINT)
        .any(|(_, value)| {
            let mut r = Reader::new(value);
            let Ok(mut idp) = r.sequence() else {
                return true;
            };
            match idp.context(0) {
                Ok(Some(dp)) => dp.peek_tag() != Some(0xa0),
                Ok(None) => false,
                Err(_) => true,
            }
        })
}

/// Whether `d2i_X509_CRL` decodes the `tbsCertList` contents `tbs` and
/// its callbacks leave no error raised: the `X509_CRL_INFO` and
/// `X509_REVOKED` templates of `x_crl.c`, read as DER only, then the
/// extensions `crl_cb` and `crl_set_issuers` decode (the issuing
/// distribution point, authority key identifier, CRL and delta CRL
/// numbers, and each entry's certificate issuer and reason: one that
/// occurs once must decode). `false` wherever libcrypto might refuse the
/// input, read it as BER or raise, so that the caller can leave it to
/// libcrypto. It may raise errors when it answers `false`.
#[must_use]
pub fn crl_info_ok(tbs: &[u8]) -> bool {
    fn info(t: &mut Reader<'_>) -> Field {
        if t.peek_tag() == Some(tag::INTEGER) {
            integer_field(t)?;
        }
        algor_field(t)?;
        name_field(t)?;
        time_field(t)?;
        if matches!(t.peek_tag(), Some(0x17 | 0x18)) {
            time_field(t)?;
        }
        if t.peek_tag() == Some(tag::SEQUENCE) {
            let mut list = t.sequence().ok()?;
            while !list.is_empty() {
                let mut rev = list.sequence().ok()?;
                integer_field(&mut rev)?;
                time_field(&mut rev)?;
                if !rev.is_empty() {
                    let exts = extensions_field(&mut rev)?;
                    if !rev.is_empty()
                        || !ext_d2i_quiet(&exts, ext::NID_CERTIFICATE_ISSUER)
                        || !ext_d2i_quiet(&exts, ext::NID_CRL_REASON)
                    {
                        return None;
                    }
                }
            }
        }
        let mut exts = Vec::new();
        if let Some(mut c) = t.context(0).ok()? {
            exts = extensions_field(&mut c)?;
            if !c.is_empty() {
                return None;
            }
        }
        let quiet = [
            ext::NID_ISSUING_DISTRIBUTION_POINT,
            ext::NID_AUTHORITY_KEY_IDENTIFIER,
            ext::NID_CRL_NUMBER,
            ext::NID_DELTA_CRL,
        ]
        .into_iter()
        .all(|nid| ext_d2i_quiet(&exts, nid));
        (t.is_empty() && quiet && !idp_relative(&exts)).then_some(())
    }
    info(&mut Reader::new(tbs)).is_some()
}

impl Cert {
    /// Decodes the DER of a certificate libcrypto has read.
    pub fn decode(der: &[u8]) -> Option<Cert> {
        let mut top = Reader::new(der);
        let whole = top.any().ok()?;
        if whole.tag != tag::SEQUENCE {
            return None;
        }
        let mut c = Reader::new(whole.value);
        let tbs_tlv = c.expect(tag::SEQUENCE).ok()?;
        let sig_alg = alg_id(&mut c).ok()?;
        let sig_bits = c.expect(tag::BIT_STRING).ok()?.value;
        let sig_unused = *sig_bits.first()?;
        let sig = sig_bits[1..].to_vec();
        let mut t = Reader::new(tbs_tlv.value);
        let version = match t.context(0).ok()? {
            Some(mut v) => Int::from_content(v.expect(tag::INTEGER).ok()?.value).get(),
            None => 0,
        };
        let serial_der = t.expect(tag::INTEGER).ok()?.value.to_vec();
        let serial = Int::from_content(&serial_der);
        let tbs_sig_alg = alg_id(&mut t).ok()?;
        let issuer = Name::decode(&t.any().ok()?)?;
        let mut validity = t.sequence().ok()?;
        let not_before = time(&mut validity)?;
        let not_after = time(&mut validity)?;
        let subject = Name::decode(&t.any().ok()?)?;
        let spki = t.expect(tag::SEQUENCE).ok()?.raw.to_vec();
        let mut extensions = Vec::new();
        let (mut issuer_uid, mut subject_uid) = (None, None);
        while !t.is_empty() {
            let f = t.any().ok()?;
            match f.tag {
                0x81 => issuer_uid = Some(f.value.to_vec()),
                0x82 => subject_uid = Some(f.value.to_vec()),
                _ => {}
            }
            if f.tag != 0xa3 {
                continue;
            }
            extensions = extension_list(f.value)?;
        }
        Some(Cert {
            der: whole.raw.to_vec(),
            tbs: tbs_tlv.raw.to_vec(),
            version,
            serial,
            serial_der,
            issuer,
            not_before,
            not_after,
            subject,
            spki,
            issuer_uid,
            subject_uid,
            extensions,
            sig_alg,
            tbs_sig_alg,
            signature: sig,
            sig_unused,
        })
    }

    /// `X509_get_signature_nid`.
    pub fn signature_nid(&self) -> i32 {
        obj2nid(&self.sig_alg.0)
    }

    /// `X509_get_ext_by_NID(x, nid, -1)` with `X509_get_ext_d2i`'s
    /// duplicate check.
    pub fn ext_by_nid(&self, nid: i32) -> Result<Option<&Extension>, Duplicate> {
        let mut found = None;
        for e in &self.extensions {
            if e.nid() == nid {
                if found.is_some() {
                    return Err(Duplicate);
                }
                found = Some(e);
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `d2i_X509`'s verdict on an EC certificate with one byte changed, as
    // /usr/bin/php8.5's openssl_x509_read gives it: a padded serial, name
    // values of types `ASN1_PRINTABLE` refuses or of the wrong length, a
    // time of the wrong type, bad OIDs, an unused-bits count past 7, and
    // fields out of place.
    // `d2i_X509_CRL` on a CRL (revoked entries with reason codes, an
    // authority key identifier, an issuing distribution point, a CRL
    // number) with one byte changed, as /usr/bin/php8.5's
    // openssl_pkcs7_read shows it: `true` where it decodes the CRL leaving
    // no error, `false` where it fails or leaves errors raised (a reason
    // code or distribution point that does not decode).
    #[test]
    fn crls_decode_as_d2i_x509_crl_does() {
        let pem = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/cert/testdata/p7/crls.pem"
        ))
        .unwrap();
        let der = pkcs7::read(&pem).unwrap().crls.swap_remove(0);
        let tbs = |d: &[u8]| -> Vec<u8> {
            let mut r = Reader::new(d);
            let mut c = r.sequence().unwrap();
            c.expect(tag::SEQUENCE).unwrap().value.to_vec()
        };
        assert!(crl_info_ok(&tbs(&der)));
        let cases: [(usize, u8, bool); 13] = [
            (8, 0x0a, false),
            (37, 0x1a, false),
            (97, 0x18, true),
            (112, 0x13, false),
            (134, 0xff, false),
            (144, 0x18, false),
            (169, 0x02, false),
            (376, 0x00, true),
            (379, 0x31, false),
            (264, 0xa1, false),
            (127, 0x31, false),
            (270, 0x31, false),
            (276, 0x14, true),
        ];
        for (i, &(at, b, ok)) in cases.iter().enumerate() {
            let mut d = der.clone();
            d[at] = b;
            let mark = err::set_mark();
            assert_eq!(crl_info_ok(&tbs(&d)), ok, "case {i}");
            err::pop_to_mark(mark);
        }
    }

    #[test]
    fn certificates_decode_as_d2i_x509_does() {
        let pem = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/cert/testdata/p7/certs3.pem"
        ))
        .unwrap();
        let der = pkcs7::read(&pem).unwrap().certs.swap_remove(1);
        let tbs = |d: &[u8]| -> Vec<u8> {
            let mut r = Reader::new(d);
            let mut c = r.sequence().unwrap();
            c.expect(tag::SEQUENCE).unwrap().value.to_vec()
        };
        assert!(cinf_ok(&tbs(&der)));
        let cases: [(usize, u8, bool); 17] = [
            (15, 0x00, false),
            (58, 0x1a, false),
            (58, 0x13, true),
            (58, 0x15, false),
            (64, 0x18, true),
            (64, 0x13, false),
            (58, 0x1e, true),
            (58, 0x1c, false),
            (58, 0x04, false),
            (53, 0x05, false),
            (10, 0x0a, false),
            (134, 0x08, false),
            (131, 0x99, false),
            (44, 0x80, false),
            (8, 0xa1, false),
            (200, 0xa2, false),
            (204, 0x31, false),
        ];
        for (i, &(at, b, ok)) in cases.iter().enumerate() {
            let mut d = der.clone();
            d[at] = b;
            let mark = err::set_mark();
            assert_eq!(cinf_ok(&tbs(&d)), ok, "case {i}");
            err::pop_to_mark(mark);
        }
    }

    #[test]
    fn integers_print_as_libcrypto() {
        let i = Int::from_content(&[0x00, 0xff]);
        assert_eq!((i.bn2hex().as_str(), i.i2s().as_str()), ("FF", "255"));
        let n = Int::from_content(&[0xff, 0x01]);
        assert_eq!((n.bn2hex().as_str(), n.i2s().as_str()), ("-FF", "-255"));
        let z = Int::from_content(&[0]);
        assert_eq!((z.bn2hex().as_str(), z.i2s().as_str()), ("0", "0"));
        let mid = Int::from_content(&[0x01; 16]);
        assert_eq!(mid.i2s(), "1334440654591915542993625911497130241");
        let mut b = vec![0u8];
        b.extend([0xff; 16]);
        assert_eq!(
            Int::from_content(&b).i2s(),
            "0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF"
        );
        assert_eq!(buf2hexstr(&[0xde, 0xad]), "DE:AD");
        assert_eq!(buf2hexstr(&[]), "");
    }

    #[test]
    fn strings_convert_as_asn1_string_to_utf8() {
        assert_eq!(
            to_utf8(vt::PRINTABLESTRING, b"a\xe9").as_deref(),
            Some(&b"a\xc3\xa9"[..])
        );
        assert_eq!(
            to_utf8(vt::BMPSTRING, &[0, 0x41, 0x20, 0xac]).as_deref(),
            Some("A€".as_bytes())
        );
        assert_eq!(to_utf8(vt::OCTET_STRING, b"x"), None);
    }

    #[test]
    fn canonical_form_folds_case_and_space() {
        assert_eq!(
            string_canon(vt::PRINTABLESTRING, b"  Foo   Bar "),
            Some((vt::UTF8STRING, b"foo bar".to_vec()))
        );
        assert_eq!(
            string_canon(vt::NUMERICSTRING, b" 12 "),
            Some((vt::NUMERICSTRING, b" 12 ".to_vec()))
        );
    }
}
