// Derived from OpenSSL 3.0.13 crypto/asn1/a_strex.c and charmap.h.
//   Copyright 2000-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `X509_NAME_print_ex(out, name, 0, XN_FLAG_ONELINE)`: `C = US, O = Foo`
//! with RFC 2253 escaping, as `GENERAL_NAME_print` shows a directory name.

use super::{nid2sn, obj2nid, obj2txt, vt, Name};

/// `char_type` of charmap.h.
#[rustfmt::skip]
const CHAR_TYPE: [u16; 128] = [
    1026,    2,    2,    2,    2,    2,    2,    2,    2,    2,    2,    2,
       2,    2,    2,    2,    2,    2,    2,    2,    2,    2,    2,    2,
       2,    2,    2,    2,    2,    2,    2,    2,  120,    0,    1,   40,
       0,    0,    0,   16, 1040, 1040, 33792,   25,   25, 16400, 8208,   16,
    4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112,   16,    9,
       9,   16,    9,   16,    0, 4112, 4112, 4112, 4112, 4112, 4112, 4112,
    4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112,
    4112, 4112, 4112, 4112, 4112, 4112, 4112,    0, 1025,    0,    0,    0,
       0, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112,
    4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112, 4112,
    4112, 4112, 4112,    0,    0,    0,    0,    2,
];

const ESC_2253: u16 = 0x1;
const ESC_CTRL: u16 = 0x2;
const ESC_MSB: u16 = 0x4;
const ESC_QUOTE: u16 = 0x8;
const FIRST_ESC_2253: u16 = 0x20;
const LAST_ESC_2253: u16 = 0x40;
const BS_ESC: u16 = ESC_2253 | FIRST_ESC_2253 | LAST_ESC_2253;
/// The escape flags of `XN_FLAG_ONELINE`.
const ONELINE_ESC: u16 = ESC_2253 | ESC_CTRL | ESC_MSB | ESC_QUOTE;

/// `tag2nbyte`: bytes per character of a string type, `None` to dump.
fn width(kind: u8) -> Option<u8> {
    match kind {
        vt::UTF8STRING => Some(0),
        vt::NUMERICSTRING
        | vt::PRINTABLESTRING
        | vt::T61STRING
        | vt::IA5STRING
        | vt::UTCTIME
        | vt::GENERALIZEDTIME
        | vt::VISIBLESTRING => Some(1),
        vt::UNIVERSALSTRING => Some(4),
        vt::BMPSTRING => Some(2),
        _ => None,
    }
}

/// `do_esc_char` for one byte (UTF-8 conversion leaves only bytes).
fn esc_char(out: &mut Vec<u8>, c: u8, flags: u16, quotes: &mut bool) {
    let ch = if c > 0x7f {
        flags & ESC_MSB
    } else {
        CHAR_TYPE[usize::from(c)] & flags
    };
    if ch & BS_ESC != 0 {
        if ch & ESC_QUOTE != 0 {
            *quotes = true;
            out.push(c);
        } else {
            out.extend_from_slice(&[b'\\', c]);
        }
    } else if ch & (ESC_CTRL | ESC_MSB) != 0 {
        out.extend_from_slice(format!("\\{c:02X}").as_bytes());
    } else if c == b'\\' {
        out.extend_from_slice(b"\\\\");
    } else {
        out.push(c);
    }
}

/// `do_print_ex` of one value; `None` when the string is malformed (C
/// returns -1 and the name stops printing).
fn print_value(kind: u8, value: &[u8], der: &[u8]) -> Option<Vec<u8>> {
    let Some(w) = width(kind) else {
        // ASN1_STRFLGS_DUMP_UNKNOWN | DUMP_DER: `#` and the DER in hex.
        let mut out = vec![b'#'];
        for &b in der {
            out.extend_from_slice(format!("{b:02X}").as_bytes());
        }
        return Some(out);
    };
    // UTF8_CONVERT: a UTF8String goes byte by byte; the others convert.
    let chars: Vec<u32> = match w {
        0 | 1 => value.iter().map(|&b| u32::from(b)).collect(),
        2 if value.len() % 2 == 0 => value
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u32::from(u16::from_be_bytes(*c)))
            .collect(),
        4 if value.len() % 4 == 0 => value
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_be_bytes(*c))
            .collect(),
        2 => {
            crate::pk::err::raise(crate::pk::err::lib::ASN1, 129);
            return None;
        }
        _ => {
            crate::pk::err::raise(crate::pk::err::lib::ASN1, 133);
            return None;
        }
    };
    let convert = w != 0;
    let mut body = Vec::new();
    let mut quotes = false;
    let n = chars.len();
    for (i, &c) in chars.iter().enumerate() {
        let mut flags = ONELINE_ESC;
        if i == 0 {
            flags |= FIRST_ESC_2253;
        }
        if i + 1 == n {
            flags = ONELINE_ESC | LAST_ESC_2253;
        }
        if convert {
            // UTF8_putc: nothing for a value UTF-8 cannot hold.
            let mut buf = [0u8; 4];
            let bytes: &[u8] = match char::from_u32(c) {
                Some(ch) => ch.encode_utf8(&mut buf).as_bytes(),
                None => &[],
            };
            for &b in bytes {
                esc_char(&mut body, b, flags, &mut quotes);
            }
        } else {
            esc_char(&mut body, u8::try_from(c).unwrap_or(0), flags, &mut quotes);
        }
    }
    if quotes {
        let mut q = Vec::with_capacity(body.len() + 2);
        q.push(b'"');
        q.extend(body);
        q.push(b'"');
        Some(q)
    } else {
        Some(body)
    }
}

/// `X509_NAME_print_ex(out, n, 0, XN_FLAG_ONELINE)`.
pub fn name_oneline_ex(n: &Name) -> Vec<u8> {
    let mut out = Vec::new();
    let mut prev = None;
    for e in &n.entries {
        if let Some(p) = prev {
            out.extend_from_slice(if p == e.set { b" + " } else { b", " });
        }
        prev = Some(e.set);
        let nid = obj2nid(&e.oid);
        let field = if nid == 0 {
            obj2txt(&e.oid, true, 80)
        } else {
            nid2sn(nid).unwrap_or_default()
        };
        out.extend_from_slice(field.as_bytes());
        out.extend_from_slice(b" = ");
        match print_value(e.kind, &e.value, &e.der) {
            Some(v) => out.extend(v),
            None => break,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_escape_as_rfc2253_oneline() {
        assert_eq!(
            print_value(vt::PRINTABLESTRING, b"Foo, Inc", b"").as_deref(),
            Some(&b"\"Foo, Inc\""[..])
        );
        assert_eq!(
            print_value(vt::UTF8STRING, b"a\\b", b"").as_deref(),
            Some(&b"a\\\\b"[..])
        );
        assert_eq!(
            print_value(vt::UTF8STRING, "é".as_bytes(), b"").as_deref(),
            Some(&b"\\C3\\A9"[..])
        );
        assert_eq!(
            print_value(vt::IA5STRING, b" x", b"").as_deref(),
            Some(&b"\" x\""[..])
        );
        assert_eq!(
            print_value(vt::OCTET_STRING, b"\x01", b"\x04\x01\x01").as_deref(),
            Some(&b"#040101"[..])
        );
    }
}
