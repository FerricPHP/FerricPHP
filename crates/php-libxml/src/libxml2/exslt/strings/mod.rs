// Derived from libexslt (libxslt 1.1.45) strings.c, through libxml-rs 0.1.0-alpha.60 src/exslt/strings/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved.
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! The `str:` functions of libexslt. `str:tokenize` and `str:split` return
//! `token` elements, `str:replace` a text node, each in a fragment of the
//! transformation.

use core::ptr;

use super::stack::{
    arity, c_string, new_fragment, node_set, take_c_string, text_node_set, transform_context,
    transform_error, STACK_USAGE,
};
use super::{register, ExsltFunction};
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::{node_string_value, NodeSet, XPathValue};

/// A node-set of a `token` element for each of `tokens`.
fn token_elements<'a>(ctx: &XPathContext, tokens: impl Iterator<Item = &'a [u8]>) -> XPathValue {
    let mut set = NodeSet::new();
    let tctxt = transform_context(ctx);
    if tctxt.is_null() {
        transform_error(
            tctxt,
            ptr::null_mut(),
            "exslt:tokenize : internal error tctxt == NULL\n",
        );
        return XPathValue::NodeSet(set);
    }
    // SAFETY: the transformation is live; the elements belong to its new
    // fragment.
    unsafe {
        let container = new_fragment(tctxt);
        if container.is_null() {
            return XPathValue::NodeSet(set);
        }
        for token in tokens {
            let content = c_string(token);
            let node = crate::libxml2::abi::exports_tree::xmlNewDocRawNode(
                container,
                ptr::null_mut(),
                c"token".as_ptr().cast(),
                content.as_ptr(),
            );
            if !node.is_null() {
                crate::libxml2::abi::exports_xml2::xmlAddChild(container.cast(), node);
                set.push(node);
            }
        }
    }
    XPathValue::NodeSet(set)
}

/// `str:tokenize(string, delimiters?)`: any of the characters ends a
/// token; none at all makes each character one.
fn tokenize_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 2)?;
    let delimiters = args
        .get(1)
        .map_or_else(|| "\t\r\n ".to_string(), XPathValue::as_string);
    let string = args[0].as_string();
    if delimiters.is_empty() {
        let chars = string
            .char_indices()
            .map(|(i, c)| &string.as_bytes()[i..i + c.len_utf8()]);
        return Ok(token_elements(ctx, chars));
    }
    let tokens = string
        .split(|c| delimiters.contains(c))
        .filter(|t| !t.is_empty())
        .map(str::as_bytes);
    Ok(token_elements(ctx, tokens))
}

/// The tokens of `str:split`: the delimiter is a string, compared without
/// regard to ASCII case (`xmlStrncasecmp`); an empty one makes each byte a
/// token.
fn split<'a>(string: &'a [u8], delimiter: &[u8]) -> Vec<&'a [u8]> {
    let mut tokens = Vec::new();
    let (mut cur, mut token) = (0, 0);
    while cur < string.len() {
        if delimiter.is_empty() {
            if cur != token {
                tokens.push(&string[token..cur]);
                token += 1;
            }
        } else if string
            .get(cur..cur + delimiter.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(delimiter))
        {
            if cur != token {
                tokens.push(&string[token..cur]);
            }
            cur += delimiter.len() - 1;
            token = cur + 1;
        }
        cur += 1;
    }
    if token != cur {
        tokens.push(&string[token..cur]);
    }
    tokens
}

fn split_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 2)?;
    let delimiter = args
        .get(1)
        .map_or_else(|| " ".to_string(), XPathValue::as_string);
    let string = args[0].as_string();
    let tokens = split(string.as_bytes(), delimiter.as_bytes());
    Ok(token_elements(ctx, tokens.into_iter()))
}

/// The encoding argument of the URI functions, when there is one, is
/// `UTF-8`, or the result is empty.
fn is_utf8(encoding: Option<&XPathValue>) -> bool {
    encoding.is_none_or(|e| e.as_string() == "UTF-8")
}

/// `str:encode-uri(string, escape-reserved, encoding?)`.
fn encode_uri_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 2, 3)?;
    if !is_utf8(args.get(2)) {
        // The other arguments stay on libxml2's stack, below the empty string.
        return Err(STACK_USAGE.to_owned());
    }
    let keep = if args[1].as_boolean() {
        c"-_.!~*'()"
    } else {
        c"-_.!~*'();/?:@&=+$,[]"
    };
    let string = c_string(args[0].as_string().as_bytes());
    // SAFETY: both strings end in a NUL; the result is ours.
    let escaped = unsafe {
        take_c_string(
            crate::libxml2::abi::exports_xml2::xmlURIEscapeStr(
                string.as_ptr(),
                keep.as_ptr().cast(),
            )
            .cast(),
        )
    };
    let escaped = String::from_utf8(escaped.unwrap_or_default()).unwrap_or_default();
    Ok(XPathValue::String(escaped))
}

/// `str:decode-uri(string, encoding?)`: empty when the bytes are no UTF-8.
fn decode_uri_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 2)?;
    if !is_utf8(args.get(1)) {
        return Err(STACK_USAGE.to_owned());
    }
    let string = c_string(args[0].as_string().as_bytes());
    // SAFETY: the string ends in a NUL; the result is ours.
    let decoded = unsafe {
        take_c_string(crate::libxml2::abi::exports_xml2::xmlURIUnescapeString(
            string.as_ptr().cast(),
            0,
            ptr::null_mut(),
        ))
    };
    let decoded = String::from_utf8(decoded.unwrap_or_default()).unwrap_or_default();
    Ok(XPathValue::String(decoded))
}

/// The first `n` characters of `s`, and the rest (`xmlUTF8Strsize`).
fn split_chars(s: &str, n: usize) -> (&str, &str) {
    let at = s.char_indices().nth(n).map_or(s.len(), |(i, _)| i);
    s.split_at(at)
}

/// `str:padding(number, string?)`: at most 100,000 characters.
fn padding_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 2)?;
    let mut string = args.get(1).map(XPathValue::as_string).unwrap_or_default();
    if string.is_empty() {
        string.push(' ');
    }
    let number = args[0].as_number();
    // NaN and negative numbers are 0.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let number = number.clamp(0.0, 100_000.0) as usize;
    let len = string.chars().count();
    let mut out = string.repeat(number / len);
    out.push_str(split_chars(&string, number % len).0);
    Ok(XPathValue::String(out))
}

/// `str:align(string, padding, alignment?)`: as long as the padding, whose
/// characters stay where the string doesn't reach.
fn align_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 2, 3)?;
    let alignment = args.get(2).map(XPathValue::as_string).unwrap_or_default();
    let padding = args[1].as_string();
    let string = args[0].as_string();
    let (len, width) = (string.chars().count(), padding.chars().count());
    if len == width {
        return Ok(XPathValue::String(string));
    }
    if len > width {
        return Ok(XPathValue::String(
            split_chars(&string, width).0.to_string(),
        ));
    }
    let left = match alignment.as_str() {
        "right" => width - len,
        "center" => (width - len) / 2,
        _ => 0,
    };
    let before = split_chars(&padding, left).0;
    let behind = split_chars(&padding, left + len).1;
    Ok(XPathValue::String(format!("{before}{string}{behind}")))
}

/// `str:concat(node-set)`.
fn concat_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 1)?;
    let set = node_set(&args[0])?;
    Ok(XPathValue::String(
        set.iter().map(node_string_value).collect(),
    ))
}

/// `str:replace(string, search, replace)`: at each place the longest
/// search string found is replaced. Of node-sets, the string of a node of
/// the second replaces that of the node with the same number in the first,
/// a missing one deletes it, and a single string goes with the first node.
/// An empty search string puts its replacement between the characters that
/// no other one takes.
fn replace_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let strings = |value: &XPathValue| match value {
        XPathValue::NodeSet(set) => set.iter().map(node_string_value).collect(),
        other => vec![other.as_string()],
    };
    arity(args, 3, 3)?;
    let replace = strings(&args[2]);
    let search = strings(&args[1]);
    let string = args[0].as_string();
    let replacement = |i: usize| replace.get(i).map_or("", String::as_str);
    let empty = search
        .iter()
        .position(String::is_empty)
        .map_or("", replacement);

    let mut out = String::with_capacity(string.len());
    let mut rest = string.as_str();
    // Whether characters no search string took are waiting before `rest`.
    let mut kept = false;
    while let Some(c) = rest.chars().next() {
        let mut found: Option<usize> = None;
        for (i, s) in search.iter().enumerate() {
            if s.len() > found.map_or(0, |f| search[f].len()) && rest.starts_with(s.as_str()) {
                found = Some(i);
            }
        }
        if let Some(i) = found {
            out.push_str(replacement(i));
            rest = &rest[search[i].len()..];
            kept = false;
        } else {
            if kept {
                out.push_str(empty);
            }
            out.push(c);
            rest = &rest[c.len_utf8()..];
            kept = true;
        }
    }
    Ok(XPathValue::NodeSet(text_node_set(ctx, out.as_bytes())))
}

/// `exsltStrRegister`.
pub fn register_all() {
    for (name, f) in [
        ("tokenize", tokenize_fn as ExsltFunction),
        ("split", split_fn),
        ("encode-uri", encode_uri_fn),
        ("decode-uri", decode_uri_fn),
        ("padding", padding_fn),
        ("align", align_fn),
        ("concat", concat_fn),
        ("replace", replace_fn),
    ] {
        register(&format!("str:{name}"), f);
    }
}
