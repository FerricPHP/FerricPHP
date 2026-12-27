// Derived from libexslt (libxslt 1.1.45) strings.c, through libxml-rs 0.1.0-alpha.60 src/exslt/strings/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved.
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! EXSLT Strings (str:) — str:tokenize, str:replace, str:padding, str:align,
//! str:concat, str:split, str:encode-uri, str:decode-uri (§35).
//!
//! # UPSTREAM-PARITY
//!
//! Upstream libxslt (libexslt/strings.c) semantics:
//!
//! - `str:tokenize(string, delimiters)` — splits the string on any of the
//!   delimiter characters (default: whitespace); returns a node-set of text
//!   nodes.
//! - `str:replace(string, search, replace)` — replaces every occurrence of
//!   the search string with the replacement.
//! - `str:padding(length, character)` — a string of `length` copies of the
//!   first character of `character` (default: space).
//! - `str:align(string, padding, alignment)` — pads/truncates `string` to
//!   the length of `padding`, aligning left, right, or center.
//! - `str:concat(sep, node-set)` — concatenates the string values of the
//!   node-set separated by `sep`.
//! - `str:split(string, delimiter)` — splits on the exact delimiter
//!   (default: space) and returns a node-set of text nodes.
//! - `str:encode-uri(string, escape)` — percent-encodes the string;
//!   `escape` selects which characters are escaped (default: none beyond
//!   the required set). Non-ASCII characters are UTF-8 encoded.
//! - `str:decode-uri(string)` — percent-decodes the string.
//!
//! # Ownership & safety invariants
//!
//! `str:tokenize`/`str:split` return node-sets of freshly allocated text
//! nodes owned by the returned XPathValue's document (freed with the
//! value); the string functions return fresh string values. No module state
//! is retained across calls, so there is no global registry to
//! initialize/tear down.
//!
//! # Historical quirks & epochs
//!
//! E-008: the libxslt epoch is stable (1.1.26..1.1.45). The subtle
//! boundaries are the tokenize-vs-split distinction (ANY delimiter
//! character vs the exact delimiter string) and the encode-uri default
//! escape set — both must match upstream strings.c exactly, not the
//! generic RFC 3986 set.
//!
//! # Proving courts
//!
//! CLI-XSLTPROC-0003 exercises str: alongside exsl:node-set and math:/set:
//! byte-identical against the oracle xsltproc; the module unit tests
//! (cargo test --lib exslt::strings) cover tokenize/split/replace/padding/
//! align/encode-uri/decode-uri including delimiter edge cases.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to implement str:encode-uri with a generic
//! percent-encoding crate. Upstream's escape-set selection (which
//! characters are left unescaped depends on the `escape` argument and the
//! required RFC set) is hand-rolled and does not match general encoders.
//! Another shortcut, treating str:tokenize like str:split (exact
//! delimiter), changes results whenever multi-character delimiters appear;
//! the differential CLI court regresses both.

use super::{register, ExsltFunction};
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::{node_string_value, NodeSet, XPathValue};

/// str:tokenize(string, delimiters) — split on any delimiter character.
fn tokenize_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let s = str_at(args, 0);
    let delims: Vec<u8> = match args.get(1) {
        Some(v) => v.as_string().into_bytes(),
        None => b" \t\n\r".to_vec(),
    };
    let mut out = NodeSet::new();
    let mut current: Vec<u8> = Vec::new();
    for b in s.bytes() {
        if delims.contains(&b) {
            if !current.is_empty() {
                push_text(&mut out, &current);
                current.clear();
            }
        } else {
            current.push(b);
        }
    }
    if !current.is_empty() {
        push_text(&mut out, &current);
    }
    Ok(XPathValue::NodeSet(out))
}

/// str:split(string, delimiter) — split on the exact delimiter substring.
fn split_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let s = str_at(args, 0);
    let delim = match args.get(1) {
        Some(v) => v.as_string(),
        None => " ".to_string(),
    };
    let mut out = NodeSet::new();
    if delim.is_empty() {
        push_text(&mut out, s.as_bytes());
        return Ok(XPathValue::NodeSet(out));
    }
    for part in s.split(&delim) {
        push_text(&mut out, part.as_bytes());
    }
    Ok(XPathValue::NodeSet(out))
}

/// str:replace(string, search, replace) — replace all occurrences.
fn replace_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let s = str_at(args, 0);
    let search = str_at(args, 1);
    let replace = str_at(args, 2);
    if search.is_empty() {
        return Ok(XPathValue::String(s));
    }
    Ok(XPathValue::String(s.replace(&search, &replace)))
}

/// str:padding(length, character) — a repeated-character padding string.
fn padding_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let len = match args.first() {
        Some(v) => v.as_number().round() as i64,
        None => return Ok(XPathValue::String(String::new())),
    };
    if len <= 0 {
        return Ok(XPathValue::String(String::new()));
    }
    let ch = match args.get(1) {
        Some(v) => v.as_string().chars().next().unwrap_or(' '),
        None => ' ',
    };
    Ok(XPathValue::String(ch.to_string().repeat(len as usize)))
}

/// str:align(string, padding, alignment) — pad/truncate to padding's length.
fn align_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    // UPSTREAM-PARITY (libexslt strings.c exsltStrAlignFunction): the padding
    // string is the alignment canvas, not a source of repeated spaces. A
    // string shorter than the padding is centred (floor) / right-aligned by
    // slicing the padding's own characters, and a string at least as long as
    // the padding is truncated to the padding's width.
    let s = str_at(args, 0);
    let padding = str_at(args, 1);
    let alignment = match args.get(2) {
        Some(v) => v.as_string(),
        None => String::new(),
    };
    let str_l = s.chars().count();
    let padding_l = padding.chars().count();

    if str_l == padding_l {
        return Ok(XPathValue::String(s));
    }
    if str_l > padding_l {
        return Ok(XPathValue::String(s.chars().take(padding_l).collect()));
    }

    let out = if alignment == "right" {
        let head: String = padding.chars().take(padding_l - str_l).collect();
        format!("{head}{s}")
    } else if alignment == "center" {
        let left = (padding_l - str_l) / 2;
        let head: String = padding.chars().take(left).collect();
        let right_start = char_byte_offset(&padding, left + str_l);
        format!("{head}{s}{}", &padding[right_start..])
    } else {
        let str_s = char_byte_offset(&padding, str_l);
        format!("{s}{}", &padding[str_s..])
    };
    Ok(XPathValue::String(out))
}

/// Byte offset of the `n`-th character of `s` (`s.len()` when `s` has fewer
/// than `n` characters). Mirrors `xmlUTF8Strsize`.
fn char_byte_offset(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map(|(i, _)| i).unwrap_or(s.len())
}

/// str:concat(sep, node-set) — concatenate string values with a separator.
fn concat_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let sep = str_at(args, 0);
    let ns = match args.get(1) {
        Some(XPathValue::NodeSet(ns)) => ns.clone(),
        _ => NodeSet::new(),
    };
    let parts: Vec<String> = ns.iter().map(node_string_value).collect();
    Ok(XPathValue::String(parts.join(&sep)))
}

/// str:encode-uri(string, escape) — percent-encode a URI.
fn encode_uri_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let s = str_at(args, 0);
    let escape = match args.get(1) {
        Some(v) => v.as_string(),
        None => String::new(),
    };
    // Characters allowed unescaped in a URI (RFC 3986 unreserved + reserved,
    // plus '%'); everything else (space, controls, non-ASCII) is escaped.
    let allowed = |c: char| {
        c.is_ascii_alphanumeric()
            || matches!(
                c,
                '-' | '_'
                    | '.'
                    | '~'
                    | ':'
                    | '/'
                    | '?'
                    | '#'
                    | '['
                    | ']'
                    | '@'
                    | '!'
                    | '$'
                    | '&'
                    | '\''
                    | '('
                    | ')'
                    | '*'
                    | '+'
                    | ','
                    | ';'
                    | '='
                    | '%'
            )
    };
    // The `escape` parameter selects additional characters to escape
    // (e.g. "all" escapes everything except the unreserved set).
    let escape_all = escape == "all" || escape.contains("ALL");
    let mut out = String::new();
    for c in s.chars() {
        let mut buf = [0u8; 4];
        let bytes = c.encode_utf8(&mut buf).as_bytes();
        let need_escape = if escape_all {
            !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'))
        } else {
            !allowed(c) || !c.is_ascii() || (escape.contains(c) && c.is_ascii())
        };
        if need_escape {
            for b in bytes {
                out.push_str(&format!("%{:02X}", b));
            }
        } else {
            out.push(c);
        }
    }
    Ok(XPathValue::String(out))
}

/// str:decode-uri(string) — percent-decode a URI.
fn decode_uri_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let s = str_at(args, 0);
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h = hex_val(bytes[i + 1]);
            let l = hex_val(bytes[i + 2]);
            if let (Some(h), Some(l)) = (h, l) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    Ok(XPathValue::String(
        String::from_utf8_lossy(&out).into_owned(),
    ))
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn str_at(args: &[XPathValue], index: usize) -> String {
    match args.get(index) {
        Some(v) => v.as_string(),
        None => String::new(),
    }
}

/// Create a text node with the given bytes and push it into a node-set.
///
/// # Safety
///
/// - `buf` is a NUL-terminated copy of `bytes` (a trailing `\0` is
///   pushed) that stays alive for the duration of the `new_text` call,
///   which duplicates the content into heap-owned node memory before
///   returning; the node is NULL or a valid text node and is pushed only
///   when non-NULL.
fn push_text(ns: &mut NodeSet, bytes: &[u8]) {
    let mut buf = bytes.to_vec();
    buf.push(0);
    let node = unsafe {
        crate::libxml2::xml::tree::new_text(
            buf.as_ptr() as *const crate::libxml2::abi::types::xmlChar
        )
    };
    if !node.is_null() {
        ns.push(node);
    }
}

/// `(local-name, implementation)` pairs for the EXSLT Strings module, in
/// upstream `exsltStrXpathCtxtRegister` order.
pub const FUNCTIONS: &[(&str, ExsltFunction)] = &[
    ("tokenize", tokenize_fn as ExsltFunction),
    ("split", split_fn as ExsltFunction),
    ("replace", replace_fn as ExsltFunction),
    ("padding", padding_fn as ExsltFunction),
    ("align", align_fn as ExsltFunction),
    ("concat", concat_fn as ExsltFunction),
    ("encode-uri", encode_uri_fn as ExsltFunction),
    ("decode-uri", decode_uri_fn as ExsltFunction),
];

/// Register all `str:` functions.
pub fn register_all() {
    for (name, f) in FUNCTIONS {
        register(&format!("str:{name}"), *f);
    }
}

