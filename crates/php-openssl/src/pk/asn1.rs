// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The DER the key formats need: a reader over a byte slice and a writer,
//! for the structures of PKCS#1, PKCS#3, PKCS#8, SEC1, RFC 3279 and
//! RFC 5280's `SubjectPublicKeyInfo`. Decoding failures carry the ASN.1
//! reason libcrypto's `ASN1_item_d2i` raises (`wrong tag`, `too long`, …).

use super::bn::{self, Bn};

/// Universal tags.
pub mod tag {
    pub const BOOLEAN: u8 = 0x01;
    pub const INTEGER: u8 = 0x02;
    pub const BIT_STRING: u8 = 0x03;
    pub const OCTET_STRING: u8 = 0x04;
    pub const NULL: u8 = 0x05;
    pub const OID: u8 = 0x06;
    pub const SEQUENCE: u8 = 0x30;
    pub const SET: u8 = 0x31;
}

/// Why a decode failed (`ASN1_R_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DerError {
    /// `ASN1_R_WRONG_TAG`.
    WrongTag,
    /// `ASN1_R_TOO_LONG` (a length past the end of the data).
    TooLong,
    /// `ASN1_R_HEADER_TOO_LONG`.
    HeaderTooLong,
    /// Anything else (bad content).
    Bad,
}

/// A reader over DER bytes.
#[derive(Debug, Clone, Copy)]
pub struct Reader<'a> {
    data: &'a [u8],
}

/// One element: its tag, its contents and the whole encoding.
#[derive(Debug, Clone, Copy)]
pub struct Tlv<'a> {
    /// The identifier octet.
    pub tag: u8,
    /// The contents octets.
    pub value: &'a [u8],
    /// Tag, length and contents.
    pub raw: &'a [u8],
}

impl<'a> Reader<'a> {
    /// A reader over `data`.
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data }
    }

    /// Bytes left.
    pub fn rest(&self) -> &'a [u8] {
        self.data
    }

    /// Whether everything was read.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// The next tag without consuming it.
    pub fn peek_tag(&self) -> Option<u8> {
        self.data.first().copied()
    }

    /// Reads any element.
    pub fn any(&mut self) -> Result<Tlv<'a>, DerError> {
        let d = self.data;
        if d.len() < 2 {
            return Err(DerError::HeaderTooLong);
        }
        let t = d[0];
        if t & 0x1f == 0x1f {
            return Err(DerError::Bad);
        }
        let (len, hl) = if d[1] < 0x80 {
            (usize::from(d[1]), 2)
        } else {
            let n = usize::from(d[1] & 0x7f);
            if n == 0 || n > 4 || d.len() < 2 + n {
                return Err(DerError::HeaderTooLong);
            }
            let mut l = 0usize;
            for &b in &d[2..2 + n] {
                l = (l << 8) | usize::from(b);
            }
            (l, 2 + n)
        };
        if d.len() - hl < len {
            return Err(DerError::TooLong);
        }
        let raw = &d[..hl + len];
        self.data = &d[hl + len..];
        Ok(Tlv {
            tag: t,
            value: &raw[hl..],
            raw,
        })
    }

    /// Reads an element with tag `t`.
    pub fn expect(&mut self, t: u8) -> Result<Tlv<'a>, DerError> {
        if self.peek_tag() != Some(t) {
            return Err(if self.data.is_empty() {
                DerError::HeaderTooLong
            } else {
                DerError::WrongTag
            });
        }
        self.any()
    }

    /// Reads a SEQUENCE and returns a reader over its contents.
    pub fn sequence(&mut self) -> Result<Reader<'a>, DerError> {
        Ok(Reader::new(self.expect(tag::SEQUENCE)?.value))
    }

    /// Reads a non-negative INTEGER.
    pub fn uint(&mut self) -> Result<Bn, DerError> {
        let v = self.expect(tag::INTEGER)?.value;
        if v.is_empty() || v[0] & 0x80 != 0 {
            return Err(DerError::Bad);
        }
        Ok(bn::from_be(v))
    }

    /// Reads an INTEGER as a small signed value.
    pub fn small_int(&mut self) -> Result<i64, DerError> {
        let v = self.expect(tag::INTEGER)?.value;
        if v.is_empty() || v.len() > 8 {
            return Err(DerError::Bad);
        }
        let mut x: i64 = if v[0] & 0x80 != 0 { -1 } else { 0 };
        for &b in v {
            x = (x << 8) | i64::from(b);
        }
        Ok(x)
    }

    /// Reads an OBJECT IDENTIFIER's contents.
    pub fn oid(&mut self) -> Result<&'a [u8], DerError> {
        Ok(self.expect(tag::OID)?.value)
    }

    /// Reads an OCTET STRING.
    pub fn octets(&mut self) -> Result<&'a [u8], DerError> {
        Ok(self.expect(tag::OCTET_STRING)?.value)
    }

    /// Reads a BIT STRING with no unused bits.
    pub fn bits(&mut self) -> Result<&'a [u8], DerError> {
        let v = self.expect(tag::BIT_STRING)?.value;
        match v.split_first() {
            Some((0, rest)) => Ok(rest),
            _ => Err(DerError::Bad),
        }
    }

    /// Reads an explicitly tagged `[n]` element if it is next.
    pub fn context(&mut self, n: u8) -> Result<Option<Reader<'a>>, DerError> {
        if self.peek_tag() == Some(0xa0 | n) {
            Ok(Some(Reader::new(self.any()?.value)))
        } else {
            Ok(None)
        }
    }
}

/// A DER writer.
#[derive(Debug, Default, Clone)]
pub struct Writer {
    out: Vec<u8>,
}

/// The DER length octets of `len`.
fn length(len: usize, out: &mut Vec<u8>) {
    if len < 0x80 {
        out.push(len.to_le_bytes()[0]);
    } else {
        let b = len.to_be_bytes();
        let start = b.iter().position(|&x| x != 0).unwrap_or(b.len() - 1);
        out.push(0x80 | (b.len() - start).to_le_bytes()[0]);
        out.extend_from_slice(&b[start..]);
    }
}

impl Writer {
    /// An empty writer.
    pub fn new() -> Self {
        Writer::default()
    }

    /// The encoding written so far.
    pub fn finish(self) -> Vec<u8> {
        self.out
    }

    /// Appends pre-encoded DER.
    pub fn raw(&mut self, der: &[u8]) -> &mut Self {
        self.out.extend_from_slice(der);
        self
    }

    /// Appends an element.
    pub fn tlv(&mut self, t: u8, value: &[u8]) -> &mut Self {
        self.out.push(t);
        length(value.len(), &mut self.out);
        self.out.extend_from_slice(value);
        self
    }

    /// Appends a constructed element built by `f`.
    pub fn cons(&mut self, t: u8, f: impl FnOnce(&mut Writer)) -> &mut Self {
        let mut w = Writer::new();
        f(&mut w);
        self.tlv(t, &w.out)
    }

    /// Appends a SEQUENCE built by `f`.
    pub fn seq(&mut self, f: impl FnOnce(&mut Writer)) -> &mut Self {
        self.cons(tag::SEQUENCE, f)
    }

    /// Appends a non-negative INTEGER.
    pub fn uint(&mut self, v: &Bn) -> &mut Self {
        let b = bn::to_be(v);
        self.uint_bytes(&b)
    }

    /// Appends a non-negative INTEGER from big-endian magnitude bytes.
    pub fn uint_bytes(&mut self, b: &[u8]) -> &mut Self {
        let start = b.iter().position(|&x| x != 0).unwrap_or(b.len());
        let b = &b[start..];
        let mut v = Vec::with_capacity(b.len() + 1);
        if b.is_empty() || b[0] & 0x80 != 0 {
            v.push(0);
        }
        v.extend_from_slice(b);
        self.tlv(tag::INTEGER, &v)
    }

    /// Appends a small non-negative INTEGER.
    pub fn small_uint(&mut self, v: u64) -> &mut Self {
        self.uint_bytes(&v.to_be_bytes())
    }

    /// Appends an OBJECT IDENTIFIER from its contents octets.
    pub fn oid(&mut self, oid: &[u8]) -> &mut Self {
        self.tlv(tag::OID, oid)
    }

    /// Appends NULL.
    pub fn null(&mut self) -> &mut Self {
        self.tlv(tag::NULL, &[])
    }

    /// Appends an OCTET STRING.
    pub fn octets(&mut self, v: &[u8]) -> &mut Self {
        self.tlv(tag::OCTET_STRING, v)
    }

    /// Appends a BIT STRING with no unused bits.
    pub fn bits(&mut self, v: &[u8]) -> &mut Self {
        let mut b = Vec::with_capacity(v.len() + 1);
        b.push(0);
        b.extend_from_slice(v);
        self.tlv(tag::BIT_STRING, &b)
    }
}

/// The contents octets of a dotted OID such as `1.2.840.10045.3.1.7`.
pub fn oid_from_dotted(s: &str) -> Option<Vec<u8>> {
    let arcs: Vec<u64> = s
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    if arcs.len() < 2 || arcs[0] > 2 || (arcs[0] < 2 && arcs[1] >= 40) {
        return None;
    }
    let mut out = Vec::new();
    let first = arcs[0] * 40 + arcs[1];
    for a in std::iter::once(first).chain(arcs[2..].iter().copied()) {
        let mut tmp = Vec::new();
        let mut v = a;
        tmp.push((v & 0x7f) as u8);
        v >>= 7;
        while v > 0 {
            tmp.push(0x80 | (v & 0x7f) as u8);
            v >>= 7;
        }
        tmp.reverse();
        out.extend(tmp);
    }
    Some(out)
}

/// The dotted form of OID contents octets.
pub fn oid_to_dotted(oid: &[u8]) -> Option<String> {
    let mut arcs = Vec::new();
    let mut v: u64 = 0;
    for (i, &b) in oid.iter().enumerate() {
        v = v.checked_mul(128)? | u64::from(b & 0x7f);
        if b & 0x80 == 0 {
            if arcs.is_empty() {
                let (a, b) = if v < 40 {
                    (0, v)
                } else if v < 80 {
                    (1, v - 40)
                } else {
                    (2, v - 80)
                };
                arcs.push(a);
                arcs.push(b);
            } else {
                arcs.push(v);
            }
            v = 0;
        } else if i + 1 == oid.len() {
            return None;
        }
    }
    if arcs.is_empty() {
        return None;
    }
    Some(
        arcs.iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("."),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oid_roundtrip() {
        let o = oid_from_dotted("1.2.840.10045.3.1.7").unwrap();
        assert_eq!(o, [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07]);
        assert_eq!(oid_to_dotted(&o).unwrap(), "1.2.840.10045.3.1.7");
    }

    #[test]
    fn write_read() {
        let mut w = Writer::new();
        w.seq(|w| {
            w.small_uint(0).uint(&bn::from_u64(0x80)).null();
        });
        let d = w.finish();
        assert_eq!(
            d,
            [0x30, 0x09, 0x02, 0x01, 0x00, 0x02, 0x02, 0x00, 0x80, 0x05, 0x00]
        );
        let mut r = Reader::new(&d);
        let mut s = r.sequence().unwrap();
        assert_eq!(s.small_int().unwrap(), 0);
        assert_eq!(bn::to_be(&s.uint().unwrap()), [0x80]);
        assert_eq!(s.expect(tag::NULL).unwrap().value, b"");
        assert!(s.is_empty());
        assert_eq!(
            Reader::new(&[0x30, 0x05, 0x00]).any().unwrap_err(),
            DerError::TooLong
        );
    }
}
