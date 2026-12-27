// Derived from libxml2 2.9.14 entities.c. Similarity metric to original: 0%
//   Copyright (C) 1998-2012 Daniel Veillard. All Rights Reserved. Author: Daniel Veillard <daniel@veillard.com>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! `xmlEncodeEntitiesReentrant`: the escaping `SimpleXML` applies to a value
//! before handing it to `xmlNodeSetContent`.
//!
//! `<`, `>` and `&` become entity references and non-ASCII UTF-8 becomes
//! character references, unless the document has a declared encoding or
//! is HTML, when such bytes pass through. Control characters other than
//! tab, newline and carriage return are dropped. Malformed UTF-8 and
//! characters outside XML's `Char` raise libxml2's errors, come out as a
//! reference to their first byte, and give the document the encoding
//! `ISO-8859-1`, after which the rest of the input passes through.

use super::chvalid::is_char;
use crate::error::{level, LibXmlError};

/// `XML_FROM_TREE`.
const FROM_TREE: i32 = 2;
/// `XML_ERR_INVALID_CHAR`.
const ERR_INVALID_CHAR: i32 = 9;
/// `XML_CHECK_NOT_UTF8`.
const CHECK_NOT_UTF8: i32 = 5032;

/// What `xmlEncodeEntitiesInternal` reads of the document, and the one
/// thing it changes in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocState {
    /// `doc->type == XML_HTML_DOCUMENT_NODE`.
    pub html: bool,
    /// `doc->encoding != NULL`; set when the encoding becomes
    /// `ISO-8859-1`, which the caller then stores in the document.
    pub has_encoding: bool,
}

/// `xmlEntitiesErr(code, msg)`: `__xmlSimpleError` with domain
/// `XML_FROM_TREE` and level `XML_ERR_ERROR`.
fn entities_err(code: i32, message: &[u8]) {
    let error = LibXmlError {
        domain: FROM_TREE,
        level: level::ERROR,
        code,
        column: 0,
        message: message.to_vec(),
        file: None,
        line: 0,
    };
    crate::error::raise(error, 0);
}

/// `&#%d;` of one byte.
fn decimal_ref(out: &mut Vec<u8>, b: u8) {
    out.extend_from_slice(format!("&#{b};").as_bytes());
}

/// `xmlEncodeEntitiesReentrant(doc, input)`; `input` ends at its first NUL.
#[must_use]
pub fn encode_entities_reentrant(doc: Option<&mut DocState>, input: &[u8]) -> Vec<u8> {
    encode_entities_internal(doc, input, false)
}

/// `xmlEncodeAttributeEntities(doc, input)`, which `xmlNodeListGetString`
/// applies to an attribute's text: in an HTML document a server-side
/// include (`<!--...-->`) and an HTML 4 `&{...}` script entity are kept.
#[must_use]
pub fn encode_attribute_entities(doc: Option<&mut DocState>, input: &[u8]) -> Vec<u8> {
    encode_entities_internal(doc, input, true)
}

/// `xmlEncodeEntitiesInternal(doc, input, attr)`.
fn encode_entities_internal(mut doc: Option<&mut DocState>, input: &[u8], attr: bool) -> Vec<u8> {
    let input = &input[..input.iter().position(|&b| b == 0).unwrap_or(input.len())];
    let at = |i: usize| input.get(i).copied().unwrap_or(0);
    let html = doc.as_ref().is_some_and(|d| d.html);
    let mut out = Vec::with_capacity(input.len());
    let mut cur = 0;
    while at(cur) != 0 {
        let c = at(cur);
        let rest = &input[cur..];
        match c {
            b'<' if html && attr && rest.starts_with(b"<!--") => {
                if let Some(end) = rest.windows(3).position(|w| w == b"-->") {
                    out.extend_from_slice(&rest[..end + 3]);
                    cur += end + 3;
                    continue;
                }
                out.extend_from_slice(b"&lt;");
            }
            b'&' if html && attr && at(cur + 1) == b'{' && rest.contains(&b'}') => {
                let end = rest.iter().position(|&b| b == b'}').unwrap_or(0);
                out.extend_from_slice(&rest[..=end]);
                cur += end + 1;
                continue;
            }
            b'<' => out.extend_from_slice(b"&lt;"),
            b'>' => out.extend_from_slice(b"&gt;"),
            b'&' => out.extend_from_slice(b"&amp;"),
            0x20..0x80 | b'\n' | b'\t' => out.push(c),
            b'\r' if html => out.push(c),
            0x80.. if doc.as_ref().is_some_and(|d| d.has_encoding) || html => out.push(c),
            0x80.. => {
                let bad = c & 0xc0 != 0xc0
                    || at(cur + 1) & 0xc0 != 0x80
                    || (c & 0xe0 == 0xe0 && at(cur + 2) & 0xc0 != 0x80)
                    || (c & 0xf0 == 0xf0 && at(cur + 3) & 0xc0 != 0x80)
                    || c & 0xf8 == 0xf8;
                let decoded = if bad {
                    None
                } else {
                    let tail = |i: usize| u32::from(at(cur + i) & 0x3f);
                    let lead = u32::from(c);
                    Some(if c < 0xe0 {
                        ((lead & 0x1f) << 6 | tail(1), 2)
                    } else if c < 0xf0 {
                        ((lead & 0x0f) << 12 | tail(1) << 6 | tail(2), 3)
                    } else {
                        (
                            (lead & 0x07) << 18 | tail(1) << 12 | tail(2) << 6 | tail(3),
                            4,
                        )
                    })
                };
                match decoded {
                    Some((val, len)) if is_char(val) => {
                        out.extend_from_slice(format!("&#x{val:X};").as_bytes());
                        cur += len;
                        continue;
                    }
                    _ => {
                        if bad {
                            entities_err(CHECK_NOT_UTF8, b"xmlEncodeEntities: input not UTF-8");
                        } else {
                            entities_err(
                                ERR_INVALID_CHAR,
                                b"xmlEncodeEntities: char out of range\n",
                            );
                        }
                        if let Some(d) = doc.as_deref_mut() {
                            d.has_encoding = true;
                        }
                        decimal_ref(&mut out, c);
                    }
                }
            }
            // IS_BYTE_CHAR: of the bytes left, only carriage return.
            b'\r' => decimal_ref(&mut out, c),
            _ => {}
        }
        cur += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{clear_errors, get_errors, use_internal_errors};
    use crate::raw::entities_oracle as c;

    const PIECES: &[&[u8]] = &[
        b"a",
        b"<",
        b">",
        b"&",
        b"\"",
        b"'",
        b" ",
        b"\t",
        b"\n",
        b"\r",
        b"\x01",
        b"\x1f",
        b"\x7f",
        b"\0",
        b"\xc3\xa9",
        b"\xe4\xb8\x80",
        b"\xf0\x9f\x98\x80",
        b"\xef\xbf\xbe",
        b"\xed\xa0\x80",
        b"\xc0\x80",
        b"\xe0\x80\x80",
        b"\xf4\x90\x80\x80",
        b"\xf8\x88\x80\x80",
        b"\x80",
        b"\xc3",
        b"\xe4\xb8",
        b"\xff",
        b"&{a}",
        b"<!--b-->",
    ];

    fn inputs() -> Vec<Vec<u8>> {
        let mut out: Vec<Vec<u8>> = PIECES.iter().map(|p| p.to_vec()).collect();
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..8_000 {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let mut s = Vec::new();
            for k in 0..(seed >> 60) {
                let i = usize::try_from((seed >> (k * 5 % 50)) % PIECES.len() as u64).unwrap_or(0);
                s.extend_from_slice(PIECES[i]);
            }
            out.push(s);
        }
        out
    }

    /// Output, the document's encoding afterwards, and the errors raised,
    /// against `xmlEncodeEntitiesReentrant` on a real document (and on
    /// none), for XML and HTML documents with and without an encoding.
    #[test]
    fn encoding_matches_libxml2() {
        if crate::raw::oracle_lib::absent() {
            return;
        }
        use_internal_errors(Some(true));
        for input in inputs() {
            for doc in [
                None,
                Some(DocState {
                    html: false,
                    has_encoding: false,
                }),
                Some(DocState {
                    html: false,
                    has_encoding: true,
                }),
                Some(DocState {
                    html: true,
                    has_encoding: false,
                }),
            ] {
                clear_errors();
                let want = c::encode_entities_reentrant(doc, &input);
                let want_errors = get_errors();
                clear_errors();
                let mut state = doc;
                let got = encode_entities_reentrant(state.as_mut(), &input);
                assert_eq!((got, state), want, "{input:?} in {doc:?}");
                assert_eq!(get_errors(), want_errors, "errors for {input:?} in {doc:?}");
            }
        }
        clear_errors();
        use_internal_errors(Some(false));
    }
}
