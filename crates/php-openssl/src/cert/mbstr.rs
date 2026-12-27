// Derived from OpenSSL 3.0.13 crypto/asn1/a_mbstr.c, crypto/asn1/a_strnid.c,
// crypto/asn1/tbl_standard.h and crypto/asn1/a_utf8.c.
//   Copyright 1999-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Strings for names and attributes: `ASN1_mbstring_ncopy` picks the
//! narrowest string type of a mask that holds every character, and
//! `ASN1_STRING_set_by_NID` takes the mask and size limits from
//! `tbl_standard` and the global mask `string_mask` sets.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::pk::err::{lib, raise};

/// `B_ASN1_*`: the string types of a mask.
pub mod b {
    pub const NUMERIC: u64 = 0x1;
    pub const PRINTABLE: u64 = 0x2;
    pub const T61: u64 = 0x4;
    pub const IA5: u64 = 0x10;
    pub const UNIVERSAL: u64 = 0x100;
    pub const BMP: u64 = 0x800;
    pub const UTF8: u64 = 0x2000;
    /// `DIRSTRING_TYPE`.
    pub const DIRSTRING: u64 = PRINTABLE | T61 | BMP | UTF8;
    /// `PKCS9STRING_TYPE`.
    pub const PKCS9STRING: u64 = DIRSTRING | IA5;
}

/// `V_ASN1_*` tags of the string types.
pub mod tag {
    pub const UTF8: u8 = 12;
    pub const NUMERIC: u8 = 18;
    pub const PRINTABLE: u8 = 19;
    pub const T61: u8 = 20;
    pub const IA5: u8 = 22;
    pub const UNIVERSAL: u8 = 28;
    pub const BMP: u8 = 30;
}

/// The input forms PHP passes: `MBSTRING_UTF8` and `MBSTRING_ASC`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inform {
    /// `MBSTRING_UTF8`.
    Utf8,
    /// `MBSTRING_ASC`: one character per byte.
    Asc,
}

/// An `ASN1_STRING`: its type and contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsnStr {
    /// The `V_ASN1_*` tag.
    pub tag: u8,
    /// The contents octets.
    pub data: Vec<u8>,
}

/// `global_mask`, process-wide as libcrypto's is (PHP never resets it).
static GLOBAL_MASK: AtomicU64 = AtomicU64::new(b::UTF8);

/// `ASN1_STRING_get_default_mask`.
pub fn default_mask() -> u64 {
    GLOBAL_MASK.load(Ordering::Relaxed)
}

/// `ASN1_STRING_set_default_mask`.
pub fn set_default_mask(mask: u64) {
    GLOBAL_MASK.store(mask, Ordering::Relaxed);
}

/// `strtoul(s, &end, 0)` that must use all of `s`, or `None`.
fn strtoul_all(s: &[u8]) -> Option<u64> {
    let mut i = s.iter().take_while(|&&c| is_space(c)).count();
    let neg = match s.get(i) {
        Some(b'-') => {
            i += 1;
            true
        }
        Some(b'+') => {
            i += 1;
            false
        }
        _ => false,
    };
    let rest = &s[i..];
    let (base, digits) = if (rest.starts_with(b"0x") || rest.starts_with(b"0X"))
        && rest.get(2).is_some_and(u8::is_ascii_hexdigit)
    {
        (16, &rest[2..])
    } else if rest.first() == Some(&b'0') {
        (8, rest)
    } else {
        (10, rest)
    };
    let n = digits
        .iter()
        .take_while(|&&c| char::from(c).is_digit(base))
        .count();
    if n == 0 || n != digits.len() {
        return None;
    }
    let mut v: u64 = 0;
    let mut overflow = false;
    for &c in digits {
        let d = u64::from(char::from(c).to_digit(base).unwrap_or(0));
        match v
            .checked_mul(u64::from(base))
            .and_then(|x| x.checked_add(d))
        {
            Some(x) => v = x,
            None => overflow = true,
        }
    }
    if overflow {
        return Some(u64::MAX);
    }
    Some(if neg { v.wrapping_neg() } else { v })
}

/// The mask `ASN1_STRING_set_default_mask_asc` sets for `p`.
fn parse_mask_asc(p: &[u8]) -> Option<u64> {
    let p = &p[..p.iter().position(|&c| c == 0).unwrap_or(p.len())];
    if let Some(m) = p.strip_prefix(b"MASK:") {
        if m.is_empty() {
            return None;
        }
        return strtoul_all(m);
    }
    match p {
        b"nombstr" => Some(!(b::BMP | b::UTF8)),
        b"pkix" => Some(!b::T61),
        b"utf8only" => Some(b::UTF8),
        b"default" => Some(0xFFFF_FFFF),
        _ => None,
    }
}

/// `ASN1_STRING_set_default_mask_asc`.
pub fn set_default_mask_asc(p: &[u8]) -> bool {
    parse_mask_asc(p).map(set_default_mask).is_some()
}

/// `ossl_isspace`.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `ossl_isasn1print`: the `PrintableString` characters.
fn is_asn1print(c: u32) -> bool {
    u8::try_from(c).is_ok_and(|c| {
        c.is_ascii_alphanumeric()
            || matches!(
                c,
                b' ' | b'\'' | b'(' | b')' | b'+' | b',' | b'-' | b'.' | b'/' | b':' | b'=' | b'?'
            )
    })
}

/// `is_unicode_valid`.
fn is_unicode_valid(v: u32) -> bool {
    v <= 0x10_FFFF && !(0xD800..=0xDFFF).contains(&v)
}

/// The characters of `input`, or `None` when UTF-8 input is malformed.
/// `UTF8_getc` with `in_utf8`'s check accepts exactly what `str::from_utf8`
/// does: no overlong forms, surrogates or values past U+10FFFF.
fn chars(input: &[u8], inform: Inform) -> Option<Vec<u32>> {
    match inform {
        Inform::Asc => Some(input.iter().map(|&c| u32::from(c)).collect()),
        Inform::Utf8 => std::str::from_utf8(input)
            .ok()
            .map(|s| s.chars().map(u32::from).collect()),
    }
}

/// `ASN1_R_*` raised here.
const ASN1_R_ILLEGAL_CHARACTERS: u32 = 124;
const ASN1_R_INVALID_UTF8STRING: u32 = 134;
const ASN1_R_STRING_TOO_LONG: u32 = 151;
const ASN1_R_STRING_TOO_SHORT: u32 = 152;

/// `ASN1_mbstring_ncopy`: `None` after raising the error C raises.
pub fn mbstring_ncopy(
    input: &[u8],
    inform: Inform,
    mask: u64,
    minsize: i64,
    maxsize: i64,
) -> Option<AsnStr> {
    let mut mask = if mask == 0 { b::DIRSTRING } else { mask };
    let Some(cs) = chars(input, inform) else {
        raise(lib::ASN1, ASN1_R_INVALID_UTF8STRING);
        return None;
    };
    let nchar = i64::try_from(cs.len()).unwrap_or(i64::MAX);
    if minsize > 0 && nchar < minsize {
        raise(lib::ASN1, ASN1_R_STRING_TOO_SHORT);
        return None;
    }
    if maxsize > 0 && nchar > maxsize {
        raise(lib::ASN1, ASN1_R_STRING_TOO_LONG);
        return None;
    }
    // type_str, character by character.
    for &v in &cs {
        if mask & b::NUMERIC != 0 && !(v == u32::from(b' ') || (0x30..=0x39).contains(&v)) {
            mask &= !b::NUMERIC;
        }
        if mask & b::PRINTABLE != 0 && !is_asn1print(v) {
            mask &= !b::PRINTABLE;
        }
        if mask & b::IA5 != 0 && v > 127 {
            mask &= !b::IA5;
        }
        if mask & b::T61 != 0 && v > 0xff {
            mask &= !b::T61;
        }
        if mask & b::BMP != 0 && v > 0xffff {
            mask &= !b::BMP;
        }
        if mask & b::UTF8 != 0 && !is_unicode_valid(v) {
            mask &= !b::UTF8;
        }
        if mask == 0 {
            raise(lib::ASN1, ASN1_R_ILLEGAL_CHARACTERS);
            return None;
        }
    }
    let (t, data) = if mask & b::NUMERIC != 0 {
        (tag::NUMERIC, narrow(&cs))
    } else if mask & b::PRINTABLE != 0 {
        (tag::PRINTABLE, narrow(&cs))
    } else if mask & b::IA5 != 0 {
        (tag::IA5, narrow(&cs))
    } else if mask & b::T61 != 0 {
        (tag::T61, narrow(&cs))
    } else if mask & b::BMP != 0 {
        let d = cs
            .iter()
            .flat_map(|&v| u16::try_from(v).unwrap_or(0).to_be_bytes())
            .collect();
        (tag::BMP, d)
    } else if mask & b::UNIVERSAL != 0 {
        (
            tag::UNIVERSAL,
            cs.iter().flat_map(|v| v.to_be_bytes()).collect(),
        )
    } else {
        let d = match inform {
            Inform::Utf8 => input.to_vec(),
            Inform::Asc => cs
                .iter()
                .filter_map(|&v| char::from_u32(v))
                .collect::<String>()
                .into_bytes(),
        };
        (tag::UTF8, d)
    };
    Some(AsnStr { tag: t, data })
}

/// `cpy_asc`: one byte per character (each one fits, by the type test).
fn narrow(cs: &[u32]) -> Vec<u8> {
    cs.iter().map(|&v| v.to_le_bytes()[0]).collect()
}

/// `ASN1_STRING_TABLE`: nid, minsize, maxsize, mask, `STABLE_NO_MASK`.
type Table = (i32, i64, i64, u64, bool);

/// `tbl_standard`, sorted by NID.
static TBL_STANDARD: &[Table] = &[
    (13, 1, 64, b::DIRSTRING, false),
    (14, 2, 2, b::PRINTABLE, true),
    (15, 1, 128, b::DIRSTRING, false),
    (16, 1, 128, b::DIRSTRING, false),
    (17, 1, 64, b::DIRSTRING, false),
    (18, 1, 64, b::DIRSTRING, false),
    (48, 1, 128, b::IA5, true),
    (49, 1, -1, b::PKCS9STRING, false),
    (54, 1, -1, b::PKCS9STRING, false),
    (55, 1, -1, b::DIRSTRING, false),
    (99, 1, 32768, b::DIRSTRING, false),
    (100, 1, 32768, b::DIRSTRING, false),
    (101, 1, 32768, b::DIRSTRING, false),
    (105, 1, 64, b::PRINTABLE, true),
    (156, -1, -1, b::BMP, true),
    (173, 1, 32768, b::DIRSTRING, false),
    (174, -1, -1, b::PRINTABLE, true),
    (391, 1, -1, b::IA5, true),
    (417, -1, -1, b::BMP, true),
    (460, 1, 256, b::IA5, true),
    (957, 2, 2, b::PRINTABLE, true),
    (1004, 1, 12, b::NUMERIC, true),
    (1005, 1, 13, b::NUMERIC, true),
    (1006, 1, 11, b::NUMERIC, true),
    (1090, 3, 3, b::PRINTABLE, true),
    (1091, 3, 3, b::NUMERIC, true),
    (1092, 0, -1, b::UTF8, true),
    (1208, 1, 128, b::UTF8, true),
];

/// `ASN1_STRING_TABLE_get` over the built-in table.
fn table_get(nid: i32) -> Option<&'static Table> {
    TBL_STANDARD
        .binary_search_by_key(&nid, |t| t.0)
        .ok()
        .map(|i| &TBL_STANDARD[i])
}

/// `ASN1_STRING_set_by_NID`: the string for attribute or name type `nid`.
pub fn set_by_nid(input: &[u8], inform: Inform, nid: i32) -> Option<AsnStr> {
    let global = default_mask();
    match table_get(nid) {
        Some(&(_, min, max, mask, no_mask)) => {
            let mask = if no_mask { mask } else { mask & global };
            mbstring_ncopy(input, inform, mask, min, max)
        }
        None => mbstring_ncopy(input, inform, b::DIRSTRING & global, 0, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi;

    fn drain() -> Vec<u64> {
        std::iter::from_fn(|| Some(crate::pk::err::get_error()).filter(|&e| e != 0)).collect()
    }

    #[test]
    fn table_is_libcrypto_s() {
        ffi::init();
        for nid in 0..1300 {
            let ours = table_get(nid).map(|&(n, min, max, mask, no)| (n, min, max, mask, no));
            assert_eq!(ours, ffi::asn1_string_table(nid), "{nid}");
        }
    }

    #[test]
    fn copies_as_libcrypto() {
        ffi::init();
        let inputs: &[&[u8]] = &[
            b"",
            b"AU",
            b"A",
            b"abc 123",
            b"12 34",
            b"a@b.c",
            b"caf\xc3\xa9",
            b"\xe2\x82\xac",
            b"\xf0\x9f\x98\x80",
            b"\xff",
            b"\xc0\x80",
            b"\xed\xa0\x80",
            b"x\x00y",
            b"x*y",
            b"x&y",
        ];
        let masks = [
            0,
            b::PRINTABLE,
            b::IA5,
            b::NUMERIC,
            b::T61,
            b::BMP,
            b::UNIVERSAL,
            b::UTF8,
            b::DIRSTRING,
            b::PKCS9STRING,
            0x8,
            0xFFFF_FFFF,
            b::PRINTABLE | b::BMP,
        ];
        let mut bad = Vec::new();
        for input in inputs {
            for inform in [Inform::Utf8, Inform::Asc] {
                for &mask in &masks {
                    for (min, max) in [(0, 0), (2, 3), (-1, -1)] {
                        let ours =
                            mbstring_ncopy(input, inform, mask, min, max).map(|s| (s.tag, s.data));
                        let ours_e = drain();
                        let theirs =
                            ffi::asn1_mbstring_ncopy(input, inform == Inform::Utf8, mask, min, max);
                        let theirs_e = drain();
                        if (&ours, &ours_e) != (&theirs, &theirs_e) {
                            bad.push(format!(
                                "{input:?} {inform:?} {mask:#x} {min},{max}: {ours:?} {ours_e:x?} vs {theirs:?} {theirs_e:x?}"
                            ));
                        }
                    }
                }
            }
        }
        // Every byte as a PrintableString.
        for c in 0..=255u8 {
            let ours = mbstring_ncopy(&[c], Inform::Asc, b::PRINTABLE, 0, 0).is_some();
            drain();
            let theirs = ffi::asn1_mbstring_ncopy(&[c], false, b::PRINTABLE, 0, 0).is_some();
            drain();
            if ours != theirs {
                bad.push(format!("printable {c:#x}: {ours} vs {theirs}"));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn mask_asc() {
        for (s, want) in [
            (&b"MASK:4294967295"[..], Some(0xFFFF_FFFF)),
            (b"MASK:0x2000", Some(0x2000)),
            (b"MASK:010", Some(8)),
            (b"MASK: 7", Some(7)),
            (b"MASK:-1", Some(u64::MAX)),
            (b"MASK:99999999999999999999999", Some(u64::MAX)),
            (b"MASK:", None),
            (b"MASK: ", None),
            (b"MASK:0x", None),
            (b"MASK:12z", None),
            (b"nombstr", Some(!(b::BMP | b::UTF8))),
            (b"pkix", Some(!b::T61)),
            (b"utf8only", Some(b::UTF8)),
            (b"default", Some(0xFFFF_FFFF)),
            (b"Default", None),
        ] {
            assert_eq!(parse_mask_asc(s), want, "{s:?}");
        }
    }
}
