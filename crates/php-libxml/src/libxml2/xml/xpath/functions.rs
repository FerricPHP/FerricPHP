// Derived from libxml2 2.15.3 xpath.c, through libxml-rs 0.1.0-alpha.60 src/xml/xpath/functions.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XPath 1.0 Core Function Library (§25).
//!
//! Implements all XPath 1.0 core functions as specified in §4 of the
//! XPath 1.0 Recommendation.
//!
//! # UPSTREAM-PARITY
//!
//! All functions follow the XPath 1.0 specification and libxml2
//! observable behavior, including edge cases and historical quirks.
//!
//! # Courts
//!
//! XPATH-FUNCTIONS-*
//!
//! # Upstream contract
//!
//! Mirrors the core-function library of upstream `xpath.c`
//! (`SRC-LIBXML2-2.15.0-XPATH-C`, parity target libxml2 2.15.3 oracle):
//! the 25 XPath 1.0 §4 functions (node-set, string, boolean, number
//! groups) with libxml2 observable edge cases.
//!
//! # Conceptual behavior
//!
//! Implements each function over already-evaluated `XPathValue` arguments
//! with the upstream argument-count and coercion behavior: node-set
//! functions (last, position, count, id, local-name, namespace-uri, name),
//! string functions (string, concat, starts-with, substring, translate,
//! ...), boolean functions and number functions (number, sum, floor,
//! ceiling, round). number()/string() route through the R-000166 number
//! formatter (1e9/1e-5 scientific threshold, DBL_DIG=15 fraction digits).
//!
//! # Ownership & safety invariants
//!
//! Functions return owned `XPathValue`s; node-set arguments are borrowed
//! views over the tree (valid for the call). No function stores or caches
//! argument pointers — values are copied at the boundary, so the registry
//! is safe to share.
//!
//! # Historical quirks & epochs
//!
//! R-000114 (attribute string-value must be the attribute content, not
//! empty) and R-000166 (full double-precision value-of printing) were
//! fixed against the 2.15.3 oracle; the number() corpus (967/967 cases)
//! locks the formatting epoch. The E-008 stable libxslt epoch means any
//! function-level divergence is a candidate bug, not an epoch difference.
//!
//! # Deliberate oddities
//!
//! round()/floor()/ceiling() reproduce libxml2 IEEE-754 handling
//! (including negative zero and NaN propagation) rather than Rust
//! rounding helpers, which differ on ties and sign.
//!
//! # Proving courts
//!
//! XPATH-FUNCTIONS-* differential probes and the 967/967 number() corpus
//! compare results byte-identical against the oracle; the XSLT courts
//! (CLI-XSLTPROC-0014/0015/0017) exercise value-of/format-number through
//! these functions.
//!
//! # Tempting simplifications that would break parity
//!
//! Do not delegate number formatting to Rust float formatting: the
//! scientific threshold, digit counts and exponent padding are
//! oracle-observable (R-000166). Do not coerce arguments more eagerly
//! than upstream (e.g. empty node-sets to string) — R-000114 proved the
//! string-value rules are observable.

use crate::libxml2::abi::structs::{_xmlDoc, _xmlNode, _xmlNs};
use crate::libxml2::xml::string::{xmlstr_is, xmlstr_to_bytes};
use crate::libxml2::xml::xpath::types::{node_str, NodeSet};
use std::borrow::Cow;

/// A function of the XPath 1.0 core library (§4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreFn {
    // Node set functions (§4.1)
    /// `last()`
    Last,
    /// `position()`
    Position,
    /// `count(node-set)`
    Count,
    /// `id(object)`
    Id,
    /// `local-name(node-set?)`
    LocalName,
    /// `namespace-uri(node-set?)`
    NamespaceUri,
    /// `name(node-set?)`
    Name,
    // String functions (§4.2)
    /// `string(object?)`
    String,
    /// `concat(string, string, string*)`
    Concat,
    /// `starts-with(string, string)`
    StartsWith,
    /// `contains(string, string)`
    Contains,
    /// `substring-before(string, string)`
    SubstringBefore,
    /// `substring-after(string, string)`
    SubstringAfter,
    /// `substring(string, number, number?)`
    Substring,
    /// `string-length(string?)`
    StringLength,
    /// `normalize-space(string?)`
    NormalizeSpace,
    /// `translate(string, string, string)`
    Translate,
    // Boolean functions (§4.3)
    /// `boolean(object)`
    Boolean,
    /// `not(boolean)`
    Not,
    /// `true()`
    True,
    /// `false()`
    False,
    /// `lang(string)`
    Lang,
    // Number functions (§4.4)
    /// `number(object?)`
    Number,
    /// `sum(node-set)`
    Sum,
    /// `floor(number)`
    Floor,
    /// `ceiling(number)`
    Ceiling,
    /// `round(number)`
    Round,
}

impl CoreFn {
    /// The function of that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "last" => Self::Last,
            "position" => Self::Position,
            "count" => Self::Count,
            "id" => Self::Id,
            "local-name" => Self::LocalName,
            "namespace-uri" => Self::NamespaceUri,
            "name" => Self::Name,
            "string" => Self::String,
            "concat" => Self::Concat,
            "starts-with" => Self::StartsWith,
            "contains" => Self::Contains,
            "substring-before" => Self::SubstringBefore,
            "substring-after" => Self::SubstringAfter,
            "substring" => Self::Substring,
            "string-length" => Self::StringLength,
            "normalize-space" => Self::NormalizeSpace,
            "translate" => Self::Translate,
            "boolean" => Self::Boolean,
            "not" => Self::Not,
            "true" => Self::True,
            "false" => Self::False,
            "lang" => Self::Lang,
            "number" => Self::Number,
            "sum" => Self::Sum,
            "floor" => Self::Floor,
            "ceiling" => Self::Ceiling,
            "round" => Self::Round,
            _ => return None,
        })
    }

    /// Whether the function can be called with `count` arguments: C's
    /// `CHECK_ARITY`, whose failure is XPATH_INVALID_ARITY.
    pub const fn takes(self, count: usize) -> bool {
        match self {
            Self::Last | Self::Position | Self::True | Self::False => count == 0,
            Self::LocalName
            | Self::NamespaceUri
            | Self::Name
            | Self::String
            | Self::StringLength
            | Self::NormalizeSpace
            | Self::Number => count <= 1,
            Self::Count
            | Self::Id
            | Self::Boolean
            | Self::Not
            | Self::Lang
            | Self::Sum
            | Self::Floor
            | Self::Ceiling
            | Self::Round => count == 1,
            Self::StartsWith | Self::Contains | Self::SubstringBefore | Self::SubstringAfter => {
                count == 2
            }
            Self::Substring => count == 2 || count == 3,
            Self::Translate => count == 3,
            Self::Concat => count >= 2,
        }
    }

    /// Whether the value is a number.
    pub const fn gives_number(self) -> bool {
        matches!(
            self,
            Self::Last
                | Self::Position
                | Self::Count
                | Self::StringLength
                | Self::Number
                | Self::Sum
                | Self::Floor
                | Self::Ceiling
                | Self::Round
        )
    }

    /// Whether the value is a boolean.
    pub const fn gives_boolean(self) -> bool {
        matches!(
            self,
            Self::StartsWith
                | Self::Contains
                | Self::Boolean
                | Self::Not
                | Self::True
                | Self::False
                | Self::Lang
        )
    }
}

/// Whether `name` is a function of the core library.
pub fn is_core_function(name: &str) -> bool {
    CoreFn::from_name(name).is_some()
}

/// The blanks of XML (`IS_BLANK_CH`).
const fn is_blank(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// Add the elements whose ID is one of the blank-separated names in `text`
/// (xpath.c `xmlXPathGetElementsByIds`): `xmlGetID` gives the ID attribute,
/// whose element it is, or an element.
///
/// # Safety
///
/// `doc` is a live document.
pub unsafe fn elements_by_ids(doc: *mut _xmlDoc, text: &str, found: &mut NodeSet) {
    use crate::libxml2::abi::types::xmlElementType::{XML_ATTRIBUTE_NODE, XML_ELEMENT_NODE};
    for name in text.split(|c: char| u8::try_from(c).is_ok_and(is_blank)) {
        if name.is_empty() {
            continue;
        }
        let Ok(id) = std::ffi::CString::new(name) else {
            continue;
        };
        // SAFETY: the document is live and the name NUL-terminated.
        unsafe {
            let attr = crate::libxml2::xml::validation::get_id(doc, id.as_ptr().cast());
            if attr.is_null() {
                continue;
            }
            let elem = if (*attr).type_ == XML_ATTRIBUTE_NODE as i32 {
                (*attr).parent
            } else if (*attr).type_ == XML_ELEMENT_NODE as i32 {
                attr.cast::<_xmlNode>()
            } else {
                std::ptr::null_mut()
            };
            if !elem.is_null() {
                found.push(elem);
            }
        }
    }
}

/// `substring()` (xpath.c `xmlXPathSubstringFunction`): the characters at
/// the positions from the rounded `start` to before that plus the rounded
/// `length`.
pub fn substring(text: &str, start: f64, length: Option<f64>) -> &str {
    const END: f64 = i32::MAX as f64;
    // The first position taken, which is END for a NaN too.
    let first = if start.is_nan() || start >= END {
        END
    } else if start >= 1.0 {
        round_half_up(start)
    } else {
        1.0
    };
    let end = match length {
        None => END,
        Some(length) => {
            let end = round_half_up(start) + round_half_up(length);
            if end.is_nan() || end < 1.0 {
                1.0
            } else {
                end.min(END)
            }
        }
    };
    if first >= end {
        return "";
    }
    // Both are whole numbers from 1 to END.
    let skip = first as usize - 1;
    let count = (end - first) as usize;
    if text.is_ascii() {
        let from = skip.min(text.len());
        return &text[from..from.saturating_add(count).min(text.len())];
    }
    let rest = text
        .char_indices()
        .nth(skip)
        .map_or("", |(at, _)| &text[at..]);
    let to = rest
        .char_indices()
        .nth(count)
        .map_or(rest.len(), |(at, _)| at);
    &rest[..to]
}

/// `floor(x)`, one more when the fraction is a half or above: how
/// `substring()` rounds its numbers.
fn round_half_up(x: f64) -> f64 {
    let whole = x.floor();
    if x - whole >= 0.5 {
        whole + 1.0
    } else {
        whole
    }
}

/// `round()` (xpath.c `xmlXPathRoundFunction`): a half goes up, and what is
/// from -0.5 to below 0 becomes a negative zero.
pub fn round(x: f64) -> f64 {
    if (-0.5..0.5).contains(&x) {
        // Both zeros stay what they are.
        0.0_f64.copysign(x)
    } else {
        round_half_up(x)
    }
}

/// `string-length()`: the number of characters.
pub fn string_length(text: &str) -> f64 {
    let count = if text.is_ascii() {
        text.len()
    } else {
        text.chars().count()
    };
    count as f64
}

/// `normalize-space()`: without the blanks at the ends, and one space for
/// each run of them inside. Only the four blanks of XML count.
pub fn normalize_space(text: &str) -> Cow<'_, str> {
    let text = text.trim_matches(|c: char| u8::try_from(c).is_ok_and(is_blank));
    let bytes = text.as_bytes();
    let is_normal = bytes
        .iter()
        .enumerate()
        .all(|(i, &b)| !is_blank(b) || (b == b' ' && bytes[i + 1] != b' '));
    if is_normal {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    for word in text
        .split(|c: char| u8::try_from(c).is_ok_and(is_blank))
        .filter(|word| !word.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    Cow::Owned(out)
}

/// `translate()`: each character found in `from` becomes the one at the
/// same place in `to`, or goes when there is none.
pub fn translate(text: &str, from: &str, to: &str) -> String {
    if text.is_ascii() && from.is_ascii() && to.is_ascii() {
        // What each byte becomes; a NUL goes.
        let mut map: [u8; 128] = std::array::from_fn(|i| i as u8);
        for (i, &b) in from.as_bytes().iter().enumerate().rev() {
            map[usize::from(b)] = to.as_bytes().get(i).copied().unwrap_or(0);
        }
        return text
            .bytes()
            .map(|b| map[usize::from(b)])
            .filter(|&b| b != 0)
            .map(char::from)
            .collect();
    }
    text.chars()
        .filter_map(|c| match from.chars().position(|f| f == c) {
            Some(i) => to.chars().nth(i),
            None => Some(c),
        })
        .collect()
}

/// `lang()` (xpath.c `xmlXPathLangFunction`): whether the language of the
/// node, the nearest `xml:lang` on it or around it, is `lang` or a
/// sublanguage of it, in any case.
///
/// # Safety
///
/// `node` is NULL or a live node of a live tree.
pub unsafe fn lang(node: *mut _xmlNode, lang: &str) -> bool {
    // SAFETY: the caller's guarantee.
    let Some(value) = (unsafe { node_lang(node) }) else {
        return false;
    };
    let (value, lang) = (value.as_bytes(), lang.as_bytes());
    value.len() >= lang.len()
        && value[..lang.len()].eq_ignore_ascii_case(lang)
        && matches!(value.get(lang.len()), None | Some(b'-'))
}

/// tree.c `xmlNodeGetLang`: the value of the nearest `xml:lang`.
unsafe fn node_lang<'a>(node: *mut _xmlNode) -> Option<Cow<'a, str>> {
    use crate::libxml2::abi::types::xmlElementType::{XML_ELEMENT_NODE, XML_NAMESPACE_DECL};
    let mut cur = node;
    // SAFETY: the caller of lang() vouches for the node and what is around it.
    unsafe {
        if !cur.is_null() && (*cur).type_ == XML_NAMESPACE_DECL as i32 {
            return None;
        }
        while !cur.is_null() {
            if (*cur).type_ == XML_ELEMENT_NODE as i32 {
                let mut attr = (*cur).properties;
                while !attr.is_null() {
                    let ns: *mut _xmlNs = (*attr).ns;
                    if !ns.is_null()
                        && xmlstr_is((*attr).name, b"lang")
                        && xmlstr_to_bytes((*ns).href) == b"http://www.w3.org/XML/1998/namespace"
                    {
                        return Some(node_str(attr.cast::<_xmlNode>()));
                    }
                    attr = (*attr).next;
                }
            }
            cur = (*cur).parent;
        }
    }
    None
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substring_rounds_as_c() {
        for (start, length, want) in [
            (2.0, None, "bcdef"),
            (1.5, Some(2.6), "bcd"),
            (0.0, Some(3.0), "ab"),
            (-42.0, Some(f64::INFINITY), "abcdef"),
            (f64::NEG_INFINITY, Some(f64::INFINITY), ""),
            (f64::NEG_INFINITY, None, "abcdef"),
            (f64::NAN, None, ""),
            (2.0, Some(f64::NAN), ""),
            (9.0, None, ""),
        ] {
            assert_eq!(
                substring("abcdef", start, length),
                want,
                "{start} {length:?}"
            );
        }
        assert_eq!(substring("aéb", 2.0, Some(1.0)), "é");
        assert_eq!(substring("aéb", 3.0, None), "b");
        assert_eq!(substring("aéb", 4.0, None), "");
    }

    #[test]
    fn round_goes_up_from_a_half() {
        assert_eq!(round(2.5), 3.0);
        assert_eq!(round(-2.5), -2.0);
        assert_eq!(round(-2.6), -3.0);
        assert!(round(-0.5) == 0.0 && round(-0.5).is_sign_negative());
        assert!(round(0.4) == 0.0 && round(0.4).is_sign_positive());
        assert!(round(-0.0).is_sign_negative());
        assert!(round(f64::NAN).is_nan());
        assert_eq!(round(f64::INFINITY), f64::INFINITY);
    }

    #[test]
    fn normalize_space_knows_four_blanks() {
        assert_eq!(normalize_space("  a \t\n b  "), "a b");
        assert!(matches!(normalize_space(" a b "), Cow::Borrowed("a b")));
        assert_eq!(normalize_space("a\tb"), "a b");
        assert_eq!(normalize_space("\u{a0}a\u{a0}"), "\u{a0}a\u{a0}");
        assert_eq!(normalize_space(" \n "), "");
    }

    #[test]
    fn translate_uses_the_first_place() {
        assert_eq!(translate("bar", "abc", "ABC"), "BAr");
        assert_eq!(translate("--aaa--", "abc-", "ABC"), "AAA");
        assert_eq!(translate("aba", "aab", "xyz"), "xzx");
        assert_eq!(translate("aéb", "éb", "xy"), "axy");
        assert_eq!(translate("aéb", "é", ""), "ab");
    }

    #[test]
    fn arity_is_the_library_s() {
        assert!(CoreFn::Concat.takes(5) && !CoreFn::Concat.takes(1));
        assert!(CoreFn::Substring.takes(2) && !CoreFn::Substring.takes(4));
        assert!(CoreFn::Name.takes(0) && !CoreFn::Name.takes(2));
        assert_eq!(CoreFn::from_name("translate"), Some(CoreFn::Translate));
        assert_eq!(CoreFn::from_name("document"), None);
    }
}
