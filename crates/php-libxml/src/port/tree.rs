// Derived from libxml2 2.9.14 tree.c and parserInternals.c. Similarity metric to original: 4%
//   Copyright (C) 1998-2012 Daniel Veillard. All Rights Reserved. Author: Daniel Veillard <daniel@veillard.com>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! The name checks and `QName` splitting of libxml2's `tree.c`:
//! `xmlValidateName`, `xmlValidateNCName`, `xmlValidateQName`,
//! `xmlSplitQName2` and `xmlSplitQName3`, with the context-free form of
//! `xmlStringCurrentChar` (`parserInternals.c`) they read characters with.
//!
//! As in C, a string ends at its first NUL byte, and malformed UTF-8 reads
//! as that end: `"a\xFF"` is a valid name. A well-formed sequence whose
//! value is not an XML `Char` (`U+FFFE`, an overlong NUL) raises libxml2's
//! "Char 0x%X out of allowed range" error, which PHP reports, and is
//! still used as that value.

use super::chvalid::{is_blank, is_char, is_combining, is_digit, is_extender, is_letter};
use crate::error::{level, LibXmlError};

/// `XML_FROM_PARSER`.
const FROM_PARSER: i32 = 1;
/// `XML_ERR_INVALID_CHAR`.
const ERR_INVALID_CHAR: i32 = 9;

/// The byte at `i`, or the terminating NUL past the end.
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// `xmlStringCurrentChar(NULL, cur, &len)`: the code point at the start of
/// `s` and its length in bytes; `(0, 0)` for malformed UTF-8.
fn string_current_char(s: &[u8]) -> (u32, usize) {
    let c = at(s, 0);
    if c & 0x80 == 0 {
        return (u32::from(c), 1);
    }
    let byte = |i: usize| u32::from(at(s, i));
    let cont = |i: usize| at(s, i) & 0xc0 == 0x80;
    if !cont(1) {
        return (0, 0);
    }
    let (val, len) = if c & 0xe0 == 0xe0 {
        if !cont(2) {
            return (0, 0);
        }
        if c & 0xf0 == 0xf0 {
            if c & 0xf8 != 0xf0 || !cont(3) {
                return (0, 0);
            }
            let v = (byte(0) & 0x7) << 18 | (byte(1) & 0x3f) << 12 | (byte(2) & 0x3f) << 6;
            (v | byte(3) & 0x3f, 4)
        } else {
            (
                (byte(0) & 0xf) << 12 | (byte(1) & 0x3f) << 6 | byte(2) & 0x3f,
                3,
            )
        }
    } else {
        // Any lead byte below 0xE0, a stray continuation byte included.
        ((byte(0) & 0x1f) << 6 | byte(1) & 0x3f, 2)
    };
    if !is_char(val) {
        // xmlErrEncodingInt(NULL, XML_ERR_INVALID_CHAR, ..., val).
        let error = LibXmlError {
            domain: FROM_PARSER,
            level: level::FATAL,
            code: ERR_INVALID_CHAR,
            column: 0,
            message: format!("Char 0x{val:X} out of allowed range\n").into_bytes(),
            file: None,
            line: 0,
        };
        crate::error::raise(error, i32::try_from(val).unwrap_or(i32::MAX));
    }
    (val, len)
}

/// The complex half of the validators: a walk over `CUR_SCHAR`.
struct Chars<'a> {
    s: &'a [u8],
    pos: usize,
    c: u32,
    len: usize,
}

impl<'a> Chars<'a> {
    fn new(s: &'a [u8]) -> Self {
        let (c, len) = string_current_char(s);
        Self { s, pos: 0, c, len }
    }

    fn advance(&mut self) {
        self.pos += self.len;
        let (c, len) = string_current_char(self.s.get(self.pos..).unwrap_or_default());
        self.c = c;
        self.len = len;
    }

    fn is(&self, b: u8) -> bool {
        self.c == u32::from(b)
    }

    /// `while (IS_BLANK(c))`, when `space` asks for it.
    fn skip_blanks(&mut self, space: bool) {
        if space {
            while is_blank(self.c) {
                self.advance();
            }
        }
    }

    /// `IS_LETTER(c) || c == '_'`.
    fn at_nc_start(&self) -> bool {
        is_letter(self.c) || self.is(b'_')
    }

    /// The `NCNameChar` loop.
    fn skip_nc_chars(&mut self) {
        while is_letter(self.c)
            || is_digit(self.c)
            || self.is(b'.')
            || self.is(b'-')
            || self.is(b'_')
            || is_combining(self.c)
            || is_extender(self.c)
        {
            self.advance();
        }
    }
}

/// `IS_BLANK_CH`.
fn blank_ch(b: u8) -> bool {
    matches!(b, 0x20 | 0x9 | 0xa | 0xd)
}

/// The ASCII fast path: start characters, then name characters; `colon`
/// lets `:` be both (`xmlValidateName`). Returns where the name ends.
fn ascii_name(value: &[u8], mut cur: usize, colon: bool) -> Option<usize> {
    let b = at(value, cur);
    if !(b.is_ascii_alphabetic() || b == b'_' || (colon && b == b':')) {
        return None;
    }
    cur += 1;
    loop {
        let b = at(value, cur);
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.') || (colon && b == b':') {
            cur += 1;
        } else {
            return Some(cur);
        }
    }
}

/// `while (IS_BLANK_CH(*cur)) cur++`, when `space` asks for it.
fn skip_blank_bytes(value: &[u8], mut cur: usize, space: bool) -> usize {
    if space {
        while blank_ch(at(value, cur)) {
            cur += 1;
        }
    }
    cur
}

/// `xmlValidateNCName(value, space) == 0`: whether `value` is an `NCName`,
/// with surrounding blanks allowed when `space` is set.
#[must_use]
pub fn validate_ncname(value: &[u8], space: bool) -> bool {
    let cur = skip_blank_bytes(value, 0, space);
    if let Some(cur) = ascii_name(value, cur, false) {
        if at(value, skip_blank_bytes(value, cur, space)) == 0 {
            return true;
        }
    }
    let mut c = Chars::new(value);
    c.skip_blanks(space);
    if !c.at_nc_start() {
        return false;
    }
    c.advance();
    c.skip_nc_chars();
    c.skip_blanks(space);
    c.c == 0
}

/// The ASCII fast path of `xmlValidateQName`: whether it accepts `value`.
fn qname_fast(value: &[u8], space: bool) -> bool {
    let cur = skip_blank_bytes(value, 0, space);
    let Some(mut cur) = ascii_name(value, cur, false) else {
        return false;
    };
    if at(value, cur) == b':' {
        match ascii_name(value, cur + 1, false) {
            Some(end) => cur = end,
            None => return false,
        }
    }
    at(value, skip_blank_bytes(value, cur, space)) == 0
}

/// `xmlValidateQName(value, space) == 0`: whether `value` is a `QName`
/// (an `NCName`, or two joined by one colon).
#[must_use]
pub fn validate_qname(value: &[u8], space: bool) -> bool {
    if qname_fast(value, space) {
        return true;
    }
    let mut c = Chars::new(value);
    c.skip_blanks(space);
    if !c.at_nc_start() {
        return false;
    }
    c.advance();
    c.skip_nc_chars();
    if c.is(b':') {
        c.advance();
        if !c.at_nc_start() {
            return false;
        }
        c.advance();
        c.skip_nc_chars();
    }
    c.skip_blanks(space);
    c.c == 0
}

/// `xmlValidateName(value, space) == 0`: whether `value` is a `Name`
/// (colons allowed anywhere).
#[must_use]
pub fn validate_name(value: &[u8], space: bool) -> bool {
    let cur = skip_blank_bytes(value, 0, space);
    if let Some(cur) = ascii_name(value, cur, true) {
        if at(value, skip_blank_bytes(value, cur, space)) == 0 {
            return true;
        }
    }
    let mut c = Chars::new(value);
    c.skip_blanks(space);
    if !(c.at_nc_start() || c.is(b':')) {
        return false;
    }
    c.advance();
    loop {
        c.skip_nc_chars();
        if !c.is(b':') {
            break;
        }
        c.advance();
    }
    c.skip_blanks(space);
    c.c == 0
}

/// The string C sees: up to the first NUL.
fn cstr(s: &[u8]) -> &[u8] {
    s.iter().position(|&b| b == 0).map_or(s, |end| &s[..end])
}

/// `xmlSplitQName2`: `(prefix, local)` of `prefix:local`, cut at the first
/// colon without validating either part; `None` when there is no colon or
/// the name starts with one.
#[must_use]
pub fn split_qname2(name: &[u8]) -> Option<(&[u8], &[u8])> {
    let name = cstr(name);
    if name.first() == Some(&b':') {
        return None;
    }
    let len = name.iter().position(|&b| b == b':')?;
    Some((&name[..len], &name[len + 1..]))
}

/// `xmlSplitQName3`: the prefix length and the local part, cut as
/// [`split_qname2`] cuts.
#[must_use]
pub fn split_qname3(name: &[u8]) -> Option<(usize, &[u8])> {
    split_qname2(name).map(|(prefix, local)| (prefix.len(), local))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{clear_errors, get_errors, use_internal_errors};
    use crate::raw::tree_oracle as c;

    /// Pieces the generated names are made of: ASCII name characters,
    /// blanks, colons, and UTF-8 from every class the validators test,
    /// with malformed, overlong, surrogate and out-of-range sequences.
    const PIECES: &[&[u8]] = &[
        b"a",
        b"Z",
        b"_",
        b"-",
        b".",
        b":",
        b"0",
        b"9",
        b" ",
        b"\t",
        b"\n",
        b"\r",
        b"\0",
        b"\xc3\xa9",
        b"\xc3\x97",
        b"\xc2\xb7",
        b"\xc4\x80",
        b"\xcc\x80",
        b"\xd9\xa0",
        b"\xcb\x90",
        b"\xe4\xb8\x80",
        b"\xe3\x80\x87",
        b"\xe3\x80\xa1",
        b"\xe2\x80\x8c",
        b"\xef\xbf\xbe",
        b"\xef\xbf\xbd",
        b"\xed\xa0\x80",
        b"\xc0\x80",
        b"\xe0\x80\x80",
        b"\xf0\x80\x80\x80",
        b"\xf0\x90\x80\x80",
        b"\xf4\x90\x80\x80",
        b"\xf7\xbf\xbf\xbf",
        b"\xf8\x88\x80\x80\x80",
        b"\x80",
        b"\xbf\xbf",
        b"\xe4\xb8",
        b"\xff",
        b"\xc2",
        b"\xe2\x80\xa8",
        b"\xc2\x85",
        b"\x01",
        b"\x7f",
    ];

    /// The result, the errors raised and libxml2's last error, from `f`.
    fn observe(f: impl FnOnce() -> bool) -> (bool, Vec<LibXmlError>, Option<LibXmlError>) {
        clear_errors();
        let ok = f();
        let errors = get_errors();
        let last = crate::raw::errors::last_error();
        clear_errors();
        (ok, errors, last)
    }

    fn names() -> Vec<Vec<u8>> {
        let mut out: Vec<Vec<u8>> = PIECES.iter().map(|p| p.to_vec()).collect();
        out.extend(
            [
                &b""[..],
                b"xml:lang",
                b"a:b:c",
                b":a",
                b"a:",
                b" a ",
                b"a\xff",
            ]
            .map(<[u8]>::to_vec),
        );
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        for _ in 0..20_000 {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let mut s = Vec::new();
            for k in 0..(seed >> 60) {
                let i = usize::try_from((seed >> (k * 6 % 54)) % PIECES.len() as u64).unwrap_or(0);
                s.extend_from_slice(PIECES[i]);
            }
            out.push(s);
        }
        out
    }

    type Validator = fn(&[u8], bool) -> bool;

    #[test]
    fn validators_match_libxml2() {
        use_internal_errors(Some(true));
        for name in names() {
            for space in [false, true] {
                let checks: [(&str, Validator, Validator); 3] = [
                    ("Name", validate_name, c::validate_name),
                    ("NCName", validate_ncname, c::validate_ncname),
                    ("QName", validate_qname, c::validate_qname),
                ];
                for (what, port, oracle) in checks {
                    let want = observe(|| oracle(&name, space));
                    let got = observe(|| port(&name, space));
                    assert_eq!(got, want, "xmlValidate{what}({name:?}, {space})");
                }
            }
        }
        use_internal_errors(Some(false));
    }

    #[test]
    fn splitting_matches_libxml2() {
        for name in names() {
            let want = c::split_qname2(&name);
            let got = split_qname2(&name).map(|(p, l)| (p.to_vec(), l.to_vec()));
            assert_eq!(got, want, "xmlSplitQName2({name:?})");
            let want = c::split_qname3(&name);
            let got = split_qname3(&name).map(|(n, l)| (n, l.to_vec()));
            assert_eq!(got, want, "xmlSplitQName3({name:?})");
        }
    }

    /// With internal errors off, the error PHP shows as a warning reaches
    /// libxml's last error as it does from C.
    #[test]
    fn errors_reach_the_last_error_as_from_c() {
        use_internal_errors(Some(false));
        crate::error::take_diagnostics();
        assert!(!validate_name(b"a\xef\xbf\xbe", false));
        let last = crate::raw::errors::last_error().expect("last error set");
        assert_eq!(last.message, b"Char 0xFFFE out of allowed range\n");
        assert_eq!((last.domain, last.code, last.level), (1, 9, 3));
        assert_eq!(crate::error::take_diagnostics().len(), 1);
        crate::raw::errors::reset_last_error();
    }
}
