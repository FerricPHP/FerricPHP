// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Rust `Transliterator` implementation replacing the former `utrans_*` binding,
//! built on `icu_experimental::transliterate`, `icu_normalizer`, `icu_casemap`,
//! and `icu_properties`.

use std::fmt;
use std::rc::Rc;

use icu_casemap::{CaseMapper, TitlecaseMapper};
use icu_experimental::transliterate::provider::TransliteratorRulesV1;
use icu_experimental::transliterate::{
    CustomTransliterator, RuleCollection, Transliterator as Icu4xTrans,
};
use icu_locale_core::Locale;
use icu_normalizer::{ComposingNormalizer, DecomposingNormalizer};
use icu_properties::CodePointSetData;
use icu_provider::{DataError, DataProvider, DataRequest, DataResponse};

use crate::error::UErrorCode;
use crate::ffi::UParseError;
use crate::ustr;

/// `UTRANS_FORWARD` = 0, `UTRANS_REVERSE` = 1.
const REVERSE: i32 = 1;

/// One executable transliteration step.
#[derive(Clone)]
enum Step {
    Icu(Rc<Icu4xTrans>),
    Nfc,
    Nfkc,
    Nfd,
    Nfkd,
    Lower,
    Upper,
    Title,
    Remove,
    Null,
    Hex(HexStyle),
    HexAny(HexAnyStyle),
    AnyLatin,
    /// Step guarded by a UnicodeSet filter (only matching spans are transformed).
    Filtered {
        filter: FilterSet,
        inner: Box<Step>,
    },
    /// Sequence of steps run in order.
    Chain(Vec<Step>),
}

impl fmt::Debug for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Step")
    }
}

#[derive(Debug, Clone, Copy)]
enum HexStyle {
    /// Default / Java (`\uXXXX`, surrogate pairs for > U+FFFF).
    Java,
    /// `Hex/Unicode` (`U+XXXX`).
    Unicode,
    /// `Hex/C` (`\uXXXX` / `\UXXXXXXXX`).
    C,
    /// `Hex/XML` (`&#xXXXX;`).
    Xml,
    /// `Hex/XML10` (`&#DDDD;`).
    Xml10,
    /// `Hex/Perl` (`\x{XXXX}`).
    Perl,
    /// `Hex/Plain` (`XXXX`).
    Plain,
}

#[derive(Debug, Clone, Copy)]
enum HexAnyStyle {
    Any,
    Unicode,
    Java,
    C,
    Xml,
    Xml10,
    Perl,
}

/// Simple UnicodeSet filter (`[a-z]`, `[:Nonspacing Mark:]`, `[\p{White_Space}]`).
#[derive(Debug, Clone)]
enum FilterSet {
    Negated(Box<FilterSet>),
    WhiteSpace,
    NonspacingMark,
    Ascii,
    Latin,
    Ranges(Vec<(u32, u32)>),
}

impl FilterSet {
    fn parse(spec: &str) -> Option<Self> {
        let s = spec.trim();
        let inner = s.strip_prefix('[')?.strip_suffix(']')?.trim();
        if let Some(rest) = inner.strip_prefix('^') {
            let sub = Self::parse(&format!("[{rest}]"))?;
            return Some(Self::Negated(Box::new(sub)));
        }
        let lower = inner.to_ascii_lowercase();
        let norm: String = lower
            .chars()
            .filter(|c| !matches!(c, ' ' | '_' | '-'))
            .collect();
        if norm.contains("whitespace") || norm == "[:wspace:]" || norm == "\\p{whitespace}" {
            return Some(Self::WhiteSpace);
        }
        if norm.contains("nonspacingmark") || norm == "[:mn:]" || norm == "\\p{mn}" {
            return Some(Self::NonspacingMark);
        }
        if norm.contains("ascii") {
            return Some(Self::Ascii);
        }
        if norm.contains("latin") {
            return Some(Self::Latin);
        }
        // Simple character / range list `[a-z0-9]` or `[abc]`.
        let mut ranges = Vec::new();
        let chars: Vec<char> = inner.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '\\' && i + 1 < chars.len() {
                let ch = chars[i + 1] as u32;
                ranges.push((ch, ch));
                i += 2;
                continue;
            }
            if i + 2 < chars.len() && chars[i + 1] == '-' {
                ranges.push((c as u32, chars[i + 2] as u32));
                i += 3;
            } else {
                ranges.push((c as u32, c as u32));
                i += 1;
            }
        }
        if ranges.is_empty() {
            None
        } else {
            Some(Self::Ranges(ranges))
        }
    }

    fn contains(&self, cp: u32) -> bool {
        match self {
            Self::Negated(inner) => !inner.contains(cp),
            Self::WhiteSpace => {
                char::from_u32(cp).is_some_and(|c| {
                    CodePointSetData::new::<icu_properties::props::WhiteSpace>().contains(c)
                })
            }
            Self::NonspacingMark => {
                char::from_u32(cp).is_some_and(|c| {
                    icu_properties::CodePointMapData::<icu_properties::props::GeneralCategory>::new(
                    )
                    .get(c)
                        == icu_properties::props::GeneralCategory::NonspacingMark
                })
            }
            Self::Ascii => cp <= 0x7F,
            Self::Latin => char::from_u32(cp).is_some_and(|c| {
                icu_properties::CodePointMapData::<icu_properties::props::Script>::new().get(c)
                    == icu_properties::props::Script::Latin
            }),
            Self::Ranges(rs) => rs.iter().any(|&(a, b)| cp >= a && cp <= b),
        }
    }
}

/// A `Transliterator` handle (`UTransliterator`).
#[derive(Debug, Clone)]
pub struct Transliterator {
    id: Vec<u16>,
    dir: i32,
    rules: Option<String>,
    step: Step,
}

/// Provider combining user-compiled rules with baked CLDR transliterators.
struct CombinedProvider<'a, P> {
    custom: &'a P,
}

impl<P: DataProvider<TransliteratorRulesV1>> DataProvider<TransliteratorRulesV1>
    for CombinedProvider<'_, P>
{
    fn load(
        &self,
        req: DataRequest,
    ) -> Result<DataResponse<TransliteratorRulesV1>, DataError> {
        match self.custom.load(req) {
            Ok(resp) => Ok(resp),
            Err(_) => icu_experimental::provider::Baked.load(req),
        }
    }
}

/// ICU `Any-Title` word-by-word titlecasing: each cased character that is not
/// preceded by a cased character (skipping case-ignorable characters) is
/// titlecased; subsequent cased characters in the same word are lowercased.
fn apply_titlecase(s: &str) -> String {
    let cm = CaseMapper::new();
    let tm = TitlecaseMapper::new();
    let cased = CodePointSetData::new::<icu_properties::props::Cased>();
    let ignorable = CodePointSetData::new::<icu_properties::props::CaseIgnorable>();
    let root = &icu_locale_core::LanguageIdentifier::UNKNOWN;
    let mut out = String::with_capacity(s.len());
    let mut in_word = false;
    let mut buf = [0u8; 4];
    for ch in s.chars() {
        if cased.contains(ch) {
            let slice = ch.encode_utf8(&mut buf);
            if in_word {
                out.push_str(&cm.lowercase_to_string(slice, root));
            } else {
                out.push_str(&tm.titlecase_segment_to_string(slice, root, Default::default()));
                in_word = true;
            }
        } else {
            if !ignorable.contains(ch) {
                in_word = false;
            }
            out.push(ch);
        }
    }
    out
}

/// Rewrites simple rule strings for `UTRANS_REVERSE` so `toRules()` emits
/// forward-equivalent rules (`a <> b;` -> `b > a;`, `a < b;` -> `b > a;`).
fn invert_rules_for_export(rules: &str) -> String {
    let mut out = Vec::new();
    for raw_stmt in rules.split(';') {
        let stmt = raw_stmt.trim();
        if stmt.is_empty() {
            continue;
        }
        if let Some((lhs, rhs)) = stmt.split_once("<>") {
            out.push(format!("{} > {};", rhs.trim(), lhs.trim()));
        } else if let Some((lhs, rhs)) = stmt.split_once('<') {
            out.push(format!("{} > {};", rhs.trim(), lhs.trim()));
        } else if stmt.contains('>') {
            // Forward-only rule does not apply in reverse direction.
        } else {
            out.push(format!("{stmt};"));
        }
    }
    out.join("\n")
}

#[derive(Debug)]
struct TitleCustom;
impl CustomTransliterator for TitleCustom {
    fn transliterate(&self, input: &str, range: std::ops::Range<usize>) -> String {
        apply_titlecase(&input[range])
    }
}

#[derive(Debug)]
struct HexJavaCustom;
impl CustomTransliterator for HexJavaCustom {
    fn transliterate(&self, input: &str, range: std::ops::Range<usize>) -> String {
        encode_hex_str(&input[range], HexStyle::Java)
    }
}

#[derive(Debug)]
struct AnyLatinCustom;
impl CustomTransliterator for AnyLatinCustom {
    fn transliterate(&self, input: &str, range: std::ops::Range<usize>) -> String {
        apply_any_latin(&input[range])
    }
}

/// Legacy ICU transliterator ID → ICU4X BCP-47-T identifier.
const LEGACY_MAP: &[(&str, &str)] = &[
    ("latin-ascii", "und-t-und-latn-d0-ascii"),
    ("any-ascii", "und-t-und-latn-d0-ascii"),
    ("ascii-latin", "und-latn-t-s0-ascii"),
    ("de-ascii", "de-t-de-d0-ascii"),
    ("katakana-latin", "und-latn-t-und-kana"),
    ("latin-katakana", "und-kana-t-und-latn"),
    ("hiragana-latin", "und-latn-t-und-hira"),
    ("latin-hiragana", "und-hira-t-und-latn"),
    ("hiragana-katakana", "und-kana-t-und-hira"),
    ("katakana-hiragana", "und-hira-t-und-kana"),
    ("halfwidth-fullwidth", "und-t-d0-fwidth"),
    ("fullwidth-halfwidth", "und-t-d0-hwidth"),
    ("any-accents", "und-t-d0-accents"),
    ("accents-any", "und-t-s0-accents"),
    ("any-publishing", "und-t-d0-publish"),
    ("publishing-any", "und-t-s0-publish"),
    ("greek-latin", "und-latn-t-und-grek"),
    ("latin-greek", "und-grek-t-und-latn"),
    ("cyrillic-latin", "und-latn-t-und-cyrl"),
    ("latin-cyrillic", "und-cyrl-t-und-latn"),
    ("hebrew-latin", "und-latn-t-und-hebr"),
    ("latin-hebrew", "und-hebr-t-und-latn"),
    ("arabic-latin", "und-latn-t-und-arab"),
    ("latin-arabic", "und-arab-t-und-latn"),
    ("devanagari-latin", "und-latn-t-und-deva"),
    ("latin-devanagari", "und-deva-t-und-latn"),
    ("bengali-latin", "und-latn-t-und-beng"),
    ("hangul-latin", "und-latn-t-und-hang"),
    ("latin-hangul", "und-hang-t-und-latn"),
    ("han-latin", "und-latn-t-und-hani-m0-prprname"),
    ("armenian-latin", "und-latn-t-und-armn"),
    ("georgian-latin", "und-latn-t-und-geor"),
    ("thai-latin", "und-latn-t-und-thai"),
    ("gujarati-latin", "und-latn-t-und-gujr"),
    ("gurmukhi-latin", "und-latn-t-und-guru"),
    ("kannada-latin", "und-latn-t-und-knda"),
    ("malayalam-latin", "und-latn-t-und-mlym"),
    ("oriya-latin", "und-latn-t-und-orya"),
    ("tamil-latin", "und-latn-t-und-taml"),
    ("telugu-latin", "und-latn-t-und-telu"),
    ("russian-latin/bgn", "und-latn-t-ru-m0-bgn"),
    ("el-latin", "el-latn-t-el-m0-bgn"),
    ("bg-latin", "bg-latn-t-bg-m0-bgn"),
    ("uk-latin", "uk-latn-t-uk-m0-bgn"),
];

fn lookup_override(loc: &Locale) -> Option<Result<Box<dyn CustomTransliterator>, DataError>> {
    let s = loc.to_string().to_ascii_lowercase();
    match s.as_str() {
        "und-t-d0-title" => Some(Ok(Box::new(TitleCustom))),
        "und-t-d0-hex" => Some(Ok(Box::new(HexJavaCustom))),
        "und-latn-t-any" => Some(Ok(Box::new(AnyLatinCustom))),
        _ => None,
    }
}

fn try_icu4x_bcp47(bcp: &str) -> Option<Step> {
    let loc: Locale = bcp.parse().ok()?;
    let t = Icu4xTrans::try_new_with_override(&loc, lookup_override).ok()?;
    Some(Step::Icu(Rc::new(t)))
}

fn apply_any_latin(input: &str) -> String {
    // Run the major script-to-Latin transforms in order for any non-Latin chars.
    if input.is_ascii() {
        return input.to_owned();
    }
    let mut s = input.to_owned();
    for bcp in [
        "und-latn-t-und-grek",
        "und-latn-t-und-cyrl",
        "und-latn-t-und-hira",
        "und-latn-t-und-kana",
        "und-latn-t-und-hang",
        "und-latn-t-und-hebr",
        "und-latn-t-und-arab",
        "und-latn-t-und-deva",
        "und-latn-t-und-beng",
        "und-latn-t-und-armn",
        "und-latn-t-und-geor",
        "und-latn-t-und-thai",
        "und-latn-t-und-hani-m0-prprname",
    ] {
        if let Ok(loc) = bcp.parse::<Locale>() {
            if let Ok(t) = Icu4xTrans::try_new(&loc) {
                s = t.transliterate(s);
            }
        }
    }
    s
}

fn compile_single_id(raw: &str, dir: i32) -> Result<Step, UErrorCode> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(Step::Null);
    }
    // Strip optional leading `::`.
    let s = s.strip_prefix("::").unwrap_or(s).trim();
    // Handle leading `[filter] rest`.
    if s.starts_with('[') {
        if let Some(close) = find_matching_bracket(s) {
            let filter_str = &s[..=close];
            let rest = s[close + 1..].trim();
            let filter = FilterSet::parse(filter_str).ok_or(UErrorCode::INVALID_ID)?;
            if rest.is_empty() {
                return Ok(Step::Null);
            }
            let inner = compile_single_id(rest, dir)?;
            return Ok(Step::Filtered {
                filter,
                inner: Box::new(inner),
            });
        }
    }
    // Strip parenthesized reverse hint `Foo (Bar)`.
    let (fwd_part, rev_part) = if let Some(p) = s.find('(') {
        let f = s[..p].trim();
        let r = s[p + 1..].trim_end_matches(')').trim();
        (f, Some(r))
    } else {
        (s, None)
    };
    let effective = if dir == REVERSE {
        if let Some(r) = rev_part {
            if r.is_empty() {
                return Ok(Step::Null);
            }
            r.to_owned()
        } else {
            invert_id(fwd_part)?
        }
    } else {
        fwd_part.to_owned()
    };

    let key = effective.trim().to_ascii_lowercase();
    match key.as_str() {
        "null" | "any-null" => Ok(Step::Null),
        "remove" | "any-remove" => Ok(Step::Remove),
        "nfc" | "any-nfc" => Ok(Step::Nfc),
        "nfkc" | "any-nfkc" => Ok(Step::Nfkc),
        "nfd" | "any-nfd" => Ok(Step::Nfd),
        "nfkd" | "any-nfkd" => Ok(Step::Nfkd),
        "lower" | "any-lower" => Ok(Step::Lower),
        "upper" | "any-upper" => Ok(Step::Upper),
        "title" | "any-title" => Ok(Step::Title),
        "hex" | "any-hex" | "hex/java" | "any-hex/java" => Ok(Step::Hex(HexStyle::Java)),
        "hex/unicode" | "any-hex/unicode" => Ok(Step::Hex(HexStyle::Unicode)),
        "hex/c" | "any-hex/c" => Ok(Step::Hex(HexStyle::C)),
        "hex/xml" | "any-hex/xml" => Ok(Step::Hex(HexStyle::Xml)),
        "hex/xml10" | "any-hex/xml10" => Ok(Step::Hex(HexStyle::Xml10)),
        "hex/perl" | "any-hex/perl" => Ok(Step::Hex(HexStyle::Perl)),
        "hex/plain" | "any-hex/plain" => Ok(Step::Hex(HexStyle::Plain)),
        "hex-any" => Ok(Step::HexAny(HexAnyStyle::Any)),
        "hex-any/unicode" => Ok(Step::HexAny(HexAnyStyle::Unicode)),
        "hex-any/java" => Ok(Step::HexAny(HexAnyStyle::Java)),
        "hex-any/c" => Ok(Step::HexAny(HexAnyStyle::C)),
        "hex-any/xml" => Ok(Step::HexAny(HexAnyStyle::Xml)),
        "hex-any/xml10" => Ok(Step::HexAny(HexAnyStyle::Xml10)),
        "hex-any/perl" => Ok(Step::HexAny(HexAnyStyle::Perl)),
        "latin" | "any-latin" => Ok(Step::AnyLatin),
        _ => {
            if let Some(&(_, bcp)) = LEGACY_MAP.iter().find(|&&(k, _)| k == key) {
                if let Some(step) = try_icu4x_bcp47(bcp) {
                    return Ok(step);
                }
            }
            if let Some(step) = try_icu4x_bcp47(&key) {
                return Ok(step);
            }
            // Strip leading `any-` and retry legacy map.
            if let Some(rest) = key.strip_prefix("any-") {
                if let Some(&(_, bcp)) = LEGACY_MAP.iter().find(|&&(k, _)| k == rest) {
                    if let Some(step) = try_icu4x_bcp47(bcp) {
                        return Ok(step);
                    }
                }
            }
            Err(UErrorCode::INVALID_ID)
        }
    }
}

fn invert_id(id: &str) -> Result<String, UErrorCode> {
    let key = id.trim().to_ascii_lowercase();
    let inv = match key.as_str() {
        "null" | "any-null" => "Any-Null",
        "nfc" | "any-nfc" => "Any-NFD",
        "nfd" | "any-nfd" => "Any-NFC",
        "nfkc" | "any-nfkc" => "Any-NFKD",
        "nfkd" | "any-nfkd" => "Any-NFKC",
        "lower" | "any-lower" => "Any-Upper",
        "upper" | "any-upper" => "Any-Lower",
        "hex" | "any-hex" => "Hex-Any",
        "hex/unicode" | "any-hex/unicode" => "Hex-Any/Unicode",
        "hex/java" | "any-hex/java" => "Hex-Any/Java",
        "hex/c" | "any-hex/c" => "Hex-Any/C",
        "hex/xml" | "any-hex/xml" => "Hex-Any/XML",
        "hex/xml10" | "any-hex/xml10" => "Hex-Any/XML10",
        "hex/perl" | "any-hex/perl" => "Hex-Any/Perl",
        "hex-any" => "Any-Hex",
        "hex-any/unicode" => "Any-Hex/Unicode",
        "hex-any/java" => "Any-Hex/Java",
        "hex-any/c" => "Any-Hex/C",
        "hex-any/xml" => "Any-Hex/XML",
        "hex-any/xml10" => "Any-Hex/XML10",
        "hex-any/perl" => "Any-Hex/Perl",
        "latin-ascii" | "any-ascii" => "ASCII-Latin",
        "ascii-latin" => "Latin-ASCII",
        "halfwidth-fullwidth" => "Fullwidth-Halfwidth",
        "fullwidth-halfwidth" => "Halfwidth-Fullwidth",
        "hiragana-katakana" => "Katakana-Hiragana",
        "katakana-hiragana" => "Hiragana-Katakana",
        "katakana-latin" => "Latin-Katakana",
        "latin-katakana" => "Katakana-Latin",
        "hiragana-latin" => "Latin-Hiragana",
        "latin-hiragana" => "Hiragana-Latin",
        "greek-latin" => "Latin-Greek",
        "latin-greek" => "Greek-Latin",
        "cyrillic-latin" => "Latin-Cyrillic",
        "latin-cyrillic" => "Cyrillic-Latin",
        "hebrew-latin" => "Latin-Hebrew",
        "latin-hebrew" => "Hebrew-Latin",
        "arabic-latin" => "Latin-Arabic",
        "latin-arabic" => "Arabic-Latin",
        "devanagari-latin" => "Latin-Devanagari",
        "latin-devanagari" => "Devanagari-Latin",
        "hangul-latin" => "Latin-Hangul",
        "latin-hangul" => "Hangul-Latin",
        "any-accents" => "Accents-Any",
        "accents-any" => "Any-Accents",
        "any-publishing" => "Publishing-Any",
        "publishing-any" => "Any-Publishing",
        _ => {
            // Try flipping A-B → B-A.
            if let Some((a, b)) = id.trim().split_once('-') {
                return Ok(format!("{b}-{a}"));
            }
            return Err(UErrorCode::INVALID_ID);
        }
    };
    Ok(inv.to_owned())
}

fn find_matching_bracket(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut escaped = false;
    for (i, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_compound_id(id: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut escaped = false;
    let mut start = 0;
    for (i, ch) in id.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => {
                parts.push(&id[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&id[start..]);
    parts
}

fn compile_id(id: &str, dir: i32) -> Result<Step, UErrorCode> {
    let raw_parts: Vec<&str> = split_compound_id(id)
        .into_iter()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if raw_parts.is_empty() {
        return Err(UErrorCode::INVALID_ID);
    }
    let mut global_filter: Option<FilterSet> = None;
    let mut id_parts: Vec<&str> = Vec::new();
    for (idx, part) in raw_parts.iter().enumerate() {
        if idx == 0 && part.starts_with('[') && find_matching_bracket(part) == Some(part.len() - 1)
        {
            global_filter = Some(FilterSet::parse(part).ok_or(UErrorCode::INVALID_ID)?);
        } else {
            id_parts.push(part);
        }
    }
    if dir == REVERSE {
        id_parts.reverse();
    }
    let mut steps = Vec::with_capacity(id_parts.len());
    for p in id_parts {
        steps.push(compile_single_id(p, dir)?);
    }
    let step = if steps.len() == 1 {
        steps.pop().unwrap_or(Step::Null)
    } else {
        Step::Chain(steps)
    };
    Ok(match global_filter {
        Some(filter) => Step::Filtered {
            filter,
            inner: Box::new(step),
        },
        None => step,
    })
}

fn unescape_icu_escapes(s: &str) -> String {
    let bytes = s.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    let mut out = String::with_capacity(n);
    while i < n {
        if bytes[i] == b'\\' && i + 1 < n {
            if bytes[i + 1] == b'U' && i + 10 <= n {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 10]) {
                    if let Ok(cp) = u32::from_str_radix(hex, 16) {
                        if let Some(ch) = char::from_u32(cp) {
                            out.push(ch);
                            i += 10;
                            continue;
                        }
                    }
                }
            } else if bytes[i + 1] == b'u' && i + 6 <= n {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 6]) {
                    if let Ok(cp) = u32::from_str_radix(hex, 16) {
                        if let Some(ch) = char::from_u32(cp) {
                            out.push(ch);
                            i += 6;
                            continue;
                        }
                    }
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn unescape_non_ascii_icu_escapes(s: &str) -> String {
    let bytes = s.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    let mut out = String::with_capacity(n);
    while i < n {
        if bytes[i] == b'\\' && i + 1 < n {
            if bytes[i + 1] == b'U' && i + 10 <= n {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 10]) {
                    if let Ok(cp) = u32::from_str_radix(hex, 16) {
                        if cp >= 0x80 {
                            if let Some(ch) = char::from_u32(cp) {
                                out.push(ch);
                                i += 10;
                                continue;
                            }
                        }
                    }
                }
            } else if bytes[i + 1] == b'u' && i + 6 <= n {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 6]) {
                    if let Ok(cp) = u32::from_str_radix(hex, 16) {
                        if cp >= 0x80 {
                            if let Some(ch) = char::from_u32(cp) {
                                out.push(ch);
                                i += 6;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn make_parse_error(line: i32, offset: i32, pre: &str, post: &str) -> UParseError {
    let mut pe = UParseError {
        line,
        offset,
        preContext: [0; 16],
        postContext: [0; 16],
    };
    for (dst, u) in pe.preContext[..15].iter_mut().zip(pre.encode_utf16()) {
        *dst = u;
    }
    for (dst, u) in pe.postContext[..15].iter_mut().zip(post.encode_utf16()) {
        *dst = u;
    }
    pe
}

/// Formats a literal string segment as ICU's `TransliterationRule::toRule()` does:
/// wraps runs of non-alphanumeric ASCII syntax chars in single quotes.
fn format_rule_segment(raw: &str) -> String {
    let mut unescaped = String::new();
    let mut chars = raw.chars().peekable();
    let mut in_quote = false;
    while let Some(c) = chars.next() {
        if in_quote {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    unescaped.push('\'');
                } else {
                    in_quote = false;
                }
            } else {
                unescaped.push(c);
            }
        } else if c == '\'' {
            in_quote = true;
        } else if c == '\\' {
            if let Some(next) = chars.next() {
                unescaped.push(next);
            }
        } else if !c.is_whitespace() {
            unescaped.push(c);
        }
    }
    // Quote non-alphanumeric ASCII characters like `` ` `` in single quotes.
    let mut out = String::new();
    let mut quoting = false;
    for ch in unescaped.chars() {
        let needs_quote = ch.is_ascii() && !ch.is_ascii_alphanumeric();
        if needs_quote && !quoting {
            out.push('\'');
            quoting = true;
        } else if !needs_quote && quoting {
            out.push('\'');
            quoting = false;
        }
        if ch == '\'' {
            out.push_str("''");
        } else {
            out.push(ch);
        }
    }
    if quoting {
        out.push('\'');
    }
    out
}

/// Validates rule syntax for `U_MISSING_OPERATOR` (65547) and rule masking
/// (`U_RULE_MASK_ERROR`, 65557) with ICU-compatible `UParseError` context.
fn validate_rules(rules: &str, dir: i32) -> Result<(), (UErrorCode, UParseError)> {
    const U_MISSING_OPERATOR: UErrorCode = UErrorCode(65547);
    const U_RULE_MASK_ERROR: UErrorCode = UErrorCode(65557);

    // Split into statements while tracking 0-based line and column of each statement start.
    let mut stmts: Vec<(i32, i32, String)> = Vec::new();
    let mut cur = String::new();
    let mut cur_line: i32 = 0;
    let mut cur_col: i32 = 0;
    let mut have_start = false;
    let mut line: i32 = 0;
    let mut col: i32 = 0;
    let mut in_quote = false;
    let mut bracket_depth = 0usize;
    let mut escaped = false;
    let mut in_comment = false;

    let mut chars = rules.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_comment {
            if ch == '\n' {
                in_comment = false;
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
            continue;
        }
        if ch == '\n' {
            if !in_quote && !escaped {
                if !cur.trim().is_empty() && bracket_depth == 0 {
                    // Unterminated statement (Wait: conversion/variable rules can span lines if not `;`,
                    // so only accumulate; we check at EOF or `;`).
                }
            }
            cur.push(ch);
            line += 1;
            col = 0;
            escaped = false;
            continue;
        }
        if escaped {
            if !have_start {
                have_start = true;
                cur_line = line;
                cur_col = col.saturating_sub(1);
            }
            cur.push(ch);
            escaped = false;
            col += 1;
            continue;
        }
        if !in_quote && bracket_depth == 0 && ch == '#' {
            in_comment = true;
            col += 1;
            continue;
        }
        if ch == '\'' && bracket_depth == 0 {
            if !have_start {
                have_start = true;
                cur_line = line;
                cur_col = col;
            }
            in_quote = !in_quote;
            cur.push(ch);
            col += 1;
            continue;
        }
        if !in_quote && ch == '\\' {
            if !have_start {
                have_start = true;
                cur_line = line;
                cur_col = col;
            }
            escaped = true;
            cur.push(ch);
            col += 1;
            continue;
        }
        if !in_quote {
            if ch == '[' {
                bracket_depth += 1;
            } else if ch == ']' {
                bracket_depth = bracket_depth.saturating_sub(1);
            } else if ch == ';' && bracket_depth == 0 {
                if have_start {
                    stmts.push((cur_line, cur_col, std::mem::take(&mut cur)));
                    have_start = false;
                } else {
                    cur.clear();
                }
                col += 1;
                continue;
            }
        }
        if !have_start && !ch.is_whitespace() {
            have_start = true;
            cur_line = line;
            cur_col = col;
        }
        if have_start {
            cur.push(ch);
        }
        col += 1;
    }
    if have_start && !cur.trim().is_empty() {
        stmts.push((cur_line, cur_col, cur));
    }

    // Track (normalized_lhs_key, canonical_rule_text) within the current rule block.
    let mut block_rules: Vec<(String, String)> = Vec::new();
    for (s_line, s_col, raw_stmt) in stmts {
        let stmt = raw_stmt.trim();
        if stmt.is_empty() {
            continue;
        }
        if stmt.starts_with("::") {
            // Compound ID directive starts a new rule block.
            block_rules.clear();
            continue;
        }
        if stmt.starts_with('[') && find_matching_bracket(stmt) == Some(stmt.len() - 1) {
            continue;
        }
        // Find top-level operator (`<>`, `>`, `<`, `=`) outside quotes, brackets, and escapes.
        let mut op_info: Option<(usize, &'static str)> = None;
        let mut in_q = false;
        let mut bdepth = 0usize;
        let mut esc = false;
        let bytes = stmt.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if esc {
                esc = false;
                i += 1;
                continue;
            }
            if b == b'\'' && bdepth == 0 {
                in_q = !in_q;
                i += 1;
                continue;
            }
            if !in_q {
                if b == b'\\' {
                    esc = true;
                    i += 1;
                    continue;
                }
                if b == b'[' {
                    bdepth += 1;
                } else if b == b']' {
                    bdepth = bdepth.saturating_sub(1);
                } else if bdepth == 0 {
                    if b == b'<' && bytes.get(i + 1) == Some(&b'>') {
                        op_info = Some((i, "<>"));
                        break;
                    } else if b == b'>' {
                        op_info = Some((i, ">"));
                        break;
                    } else if b == b'<' {
                        op_info = Some((i, "<"));
                        break;
                    } else if b == b'=' {
                        op_info = Some((i, "="));
                        break;
                    }
                }
            }
            i += 1;
        }
        let Some((op_pos, op)) = op_info else {
            return Err((U_MISSING_OPERATOR, make_parse_error(s_line, s_col, "", stmt)));
        };
        if op == "=" {
            continue;
        }
        let active = (dir == 0 && (op == ">" || op == "<>"))
            || (dir == REVERSE && (op == "<" || op == "<>"));
        if !active {
            continue;
        }
        let (lhs_raw, rhs_raw) = if dir == 0 {
            (stmt[..op_pos].trim(), stmt[op_pos + op.len()..].trim())
        } else {
            (stmt[op_pos + op.len()..].trim(), stmt[..op_pos].trim())
        };
        // Split LHS into ante } key { post (respecting escapes/quotes).
        let (ante, rest) = if let Some(p) = lhs_raw.find('}') {
            (lhs_raw[..p].trim(), lhs_raw[p + 1..].trim())
        } else {
            ("", lhs_raw)
        };
        let (key, post) = if let Some(p) = rest.find('{') {
            (rest[..p].trim(), rest[p + 1..].trim())
        } else {
            (rest, "")
        };
        // Skip variable/set/regex-style rules for conservative masking detection.
        if ante.contains('[')
            || key.contains('[')
            || post.contains('[')
            || ante.contains('$')
            || key.contains('$')
            || post.contains('$')
            || key.contains('(')
        {
            continue;
        }
        let ante_fmt = format_rule_segment(ante);
        let key_fmt = format_rule_segment(key);
        let post_fmt = format_rule_segment(post);
        let rhs_fmt = format_rule_segment(rhs_raw);
        let match_key = format!("{ante_fmt}\x00{key_fmt}\x00{post_fmt}");
        let mut canonical = String::new();
        if !ante_fmt.is_empty() {
            canonical.push('{');
            canonical.push_str(&ante_fmt);
            canonical.push('}');
        }
        canonical.push_str(&key_fmt);
        if !post_fmt.is_empty() {
            canonical.push('{');
            canonical.push_str(&post_fmt);
            canonical.push('}');
        }
        canonical.push_str(" > ");
        canonical.push_str(&rhs_fmt);
        canonical.push(';');
        if let Some((_, prev_canon)) = block_rules.iter().find(|(k, _)| *k == match_key) {
            return Err((
                U_RULE_MASK_ERROR,
                make_parse_error(-1, -1, prev_canon, &canonical),
            ));
        }
        block_rules.push((match_key, canonical));
    }
    Ok(())
}

fn compile_rules(rules: &str, dir: i32) -> Result<Step, (UErrorCode, UParseError)> {
    // Fast path: empty/whitespace rules -> Null transliterator.
    if rules.trim().is_empty() {
        return Ok(Step::Null);
    }
    validate_rules(rules, dir)?;
    // Check if the rules consist solely of `::ID;` directives (as emitted by `to_rules()`).
    let non_empty_lines: Vec<&str> = rules
        .split(';')
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    if !non_empty_lines.is_empty() && non_empty_lines.iter().all(|l| l.starts_with("::")) {
        let joined: String = non_empty_lines
            .iter()
            .map(|l| l.trim_start_matches("::").trim())
            .collect::<Vec<_>>()
            .join("; ");
        if let Ok(step) = compile_id(&joined, dir) {
            return Ok(step);
        }
    }
    let mut collection = RuleCollection::default();
    for &(alias, bcp) in LEGACY_MAP {
        if let Ok(loc) = bcp.parse::<Locale>() {
            collection.register_aliases(&loc, [alias]);
        }
    }
    if let Ok(loc) = "und-t-d0-title".parse::<Locale>() {
        collection.register_aliases(&loc, ["title", "any-title"]);
    }
    if let Ok(loc) = "und-t-d0-hex".parse::<Locale>() {
        collection.register_aliases(&loc, ["hex", "any-hex", "hex/java", "any-hex/java"]);
    }
    if let Ok(loc) = "und-latn-t-any".parse::<Locale>() {
        collection.register_aliases(&loc, ["latin", "any-latin"]);
    }
    let custom_id: Locale = "und-t-d0-custom".parse().expect("valid locale");
    let normalized_rules = unescape_non_ascii_icu_escapes(rules);
    collection.register_source(&custom_id, &normalized_rules, [], dir == REVERSE, true);
    let rc_provider = collection.as_provider();
    let combined = CombinedProvider {
        custom: &rc_provider,
    };
    let t = Icu4xTrans::try_new_with_override_unstable(
        &combined,
        &icu_normalizer::provider::Baked,
        &icu_casemap::provider::Baked,
        &custom_id,
        lookup_override,
    )
    .map_err(|_| (UErrorCode(65548), UParseError::default()))?;
    Ok(Step::Icu(Rc::new(t)))
}

fn encode_hex_str(s: &str, style: HexStyle) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        let cp = ch as u32;
        match style {
            HexStyle::Java => {
                let mut buf = [0u16; 2];
                for unit in ch.encode_utf16(&mut buf) {
                    use std::fmt::Write;
                    let _ = write!(out, "\\u{unit:04X}");
                }
            }
            HexStyle::Unicode => {
                use std::fmt::Write;
                let _ = write!(out, "U+{cp:04X}");
            }
            HexStyle::C => {
                use std::fmt::Write;
                if cp <= 0xFFFF {
                    let _ = write!(out, "\\u{cp:04X}");
                } else {
                    let _ = write!(out, "\\U{cp:08X}");
                }
            }
            HexStyle::Xml => {
                use std::fmt::Write;
                let _ = write!(out, "&#x{cp:X};");
            }
            HexStyle::Xml10 => {
                use std::fmt::Write;
                let _ = write!(out, "&#{cp};");
            }
            HexStyle::Perl => {
                use std::fmt::Write;
                let _ = write!(out, "\\x{{{cp:X}}}");
            }
            HexStyle::Plain => {
                use std::fmt::Write;
                let _ = write!(out, "{cp:04X}");
            }
        }
    }
    out
}

fn decode_hex_u16(input: &[u16], style: HexAnyStyle) -> Vec<u16> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    let n = input.len();
    let hex_val = |u: u16| -> Option<u32> {
        match u {
            0x30..=0x39 => Some(u32::from(u - 0x30)),
            0x41..=0x46 => Some(u32::from(u - 0x41 + 10)),
            0x61..=0x66 => Some(u32::from(u - 0x61 + 10)),
            _ => None,
        }
    };
    let push_cp = |out: &mut Vec<u16>, cp: u32| {
        if cp <= 0xFFFF {
            // Preserve unpaired surrogates (e.g. \uD800) just as ICU does!
            #[allow(clippy::cast_possible_truncation)]
            out.push(cp as u16);
        } else if let Some(ch) = char::from_u32(cp) {
            let mut buf = [0u16; 2];
            out.extend_from_slice(ch.encode_utf16(&mut buf));
        }
    };
    let allow_u_esc = matches!(style, HexAnyStyle::Any | HexAnyStyle::Java | HexAnyStyle::C);
    let allow_big_u = matches!(style, HexAnyStyle::Any | HexAnyStyle::C);
    let allow_unicode = matches!(style, HexAnyStyle::Any | HexAnyStyle::Unicode);
    let allow_xml = matches!(style, HexAnyStyle::Any | HexAnyStyle::Xml);
    let allow_xml10 = matches!(style, HexAnyStyle::Any | HexAnyStyle::Xml10);
    let allow_perl = matches!(style, HexAnyStyle::Any | HexAnyStyle::Perl);

    while i < n {
        // \uXXXX
        if allow_u_esc
            && i + 5 < n
            && input[i] == u16::from(b'\\')
            && input[i + 1] == u16::from(b'u')
        {
            if let (Some(a), Some(b), Some(c), Some(d)) = (
                hex_val(input[i + 2]),
                hex_val(input[i + 3]),
                hex_val(input[i + 4]),
                hex_val(input[i + 5]),
            ) {
                let cp = (a << 12) | (b << 8) | (c << 4) | d;
                push_cp(&mut out, cp);
                i += 6;
                continue;
            }
        }
        // \UXXXXXXXX
        if allow_big_u
            && i + 9 < n
            && input[i] == u16::from(b'\\')
            && input[i + 1] == u16::from(b'U')
        {
            let mut cp = 0u32;
            let mut ok = true;
            for k in 0..8 {
                if let Some(v) = hex_val(input[i + 2 + k]) {
                    cp = (cp << 4) | v;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok && cp <= 0x10_FFFF {
                push_cp(&mut out, cp);
                i += 10;
                continue;
            }
        }
        // U+XXXX..XXXXXX
        if allow_unicode
            && i + 5 < n
            && input[i] == u16::from(b'U')
            && input[i + 1] == u16::from(b'+')
        {
            let mut j = i + 2;
            let mut cp = 0u32;
            while j < n && j < i + 8 {
                if let Some(v) = hex_val(input[j]) {
                    cp = (cp << 4) | v;
                    j += 1;
                } else {
                    break;
                }
            }
            if j >= i + 6 && cp <= 0x10_FFFF {
                push_cp(&mut out, cp);
                i = j;
                continue;
            }
        }
        // &#xXXXX;
        if allow_xml
            && i + 4 < n
            && input[i] == u16::from(b'&')
            && input[i + 1] == u16::from(b'#')
            && input[i + 2] == u16::from(b'x')
        {
            let mut j = i + 3;
            let mut cp = 0u32;
            while j < n && j < i + 9 {
                if let Some(v) = hex_val(input[j]) {
                    cp = (cp << 4) | v;
                    j += 1;
                } else {
                    break;
                }
            }
            if j > i + 3 && j < n && input[j] == u16::from(b';') && cp <= 0x10_FFFF {
                push_cp(&mut out, cp);
                i = j + 1;
                continue;
            }
        }
        // &#DDDD;
        if allow_xml10
            && i + 3 < n
            && input[i] == u16::from(b'&')
            && input[i + 1] == u16::from(b'#')
        {
            let mut j = i + 2;
            let mut cp = 0u32;
            while j < n && j < i + 9 && (0x30..=0x39).contains(&input[j]) {
                cp = cp * 10 + u32::from(input[j] - 0x30);
                j += 1;
            }
            if j > i + 2 && j < n && input[j] == u16::from(b';') && cp <= 0x10_FFFF {
                push_cp(&mut out, cp);
                i = j + 1;
                continue;
            }
        }
        // \x{XXXX}
        if allow_perl
            && i + 4 < n
            && input[i] == u16::from(b'\\')
            && input[i + 1] == u16::from(b'x')
            && input[i + 2] == u16::from(b'{')
        {
            let mut j = i + 3;
            let mut cp = 0u32;
            while j < n && j < i + 9 {
                if let Some(v) = hex_val(input[j]) {
                    cp = (cp << 4) | v;
                    j += 1;
                } else {
                    break;
                }
            }
            if j > i + 3 && j < n && input[j] == u16::from(b'}') && cp <= 0x10_FFFF {
                push_cp(&mut out, cp);
                i = j + 1;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

fn run_step_u16(step: &Step, input: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    match step {
        Step::HexAny(style) => Ok(decode_hex_u16(input, *style)),
        Step::Chain(steps) => {
            let mut cur = input.to_vec();
            for st in steps {
                cur = run_step_u16(st, &cur)?;
            }
            Ok(cur)
        }
        Step::Filtered { filter, inner } => {
            let s = String::from_utf16_lossy(input);
            let mut out = Vec::new();
            let mut run = String::new();
            let mut in_match = false;
            for ch in s.chars() {
                let m = filter.contains(ch as u32);
                if m != in_match && !run.is_empty() {
                    if in_match {
                        let u: Vec<u16> = run.encode_utf16().collect();
                        out.extend_from_slice(&run_step_u16(inner, &u)?);
                    } else {
                        out.extend(run.encode_utf16());
                    }
                    run.clear();
                }
                in_match = m;
                run.push(ch);
            }
            if !run.is_empty() {
                if in_match {
                    let u: Vec<u16> = run.encode_utf16().collect();
                    out.extend_from_slice(&run_step_u16(inner, &u)?);
                } else {
                    out.extend(run.encode_utf16());
                }
            }
            Ok(out)
        }
        Step::Null => Ok(input.to_vec()),
        Step::Remove => Ok(Vec::new()),
        _ => {
            let s = String::from_utf16_lossy(input);
            let res = match step {
                Step::Icu(t) => t.transliterate(s),
                Step::Nfc => ComposingNormalizer::new_nfc().normalize(&s).into_owned(),
                Step::Nfkc => ComposingNormalizer::new_nfkc().normalize(&s).into_owned(),
                Step::Nfd => DecomposingNormalizer::new_nfd().normalize(&s).into_owned(),
                Step::Nfkd => DecomposingNormalizer::new_nfkd().normalize(&s).into_owned(),
                Step::Lower => CaseMapper::new()
                    .lowercase_to_string(&s, &icu_locale_core::LanguageIdentifier::UNKNOWN)
                    .into_owned(),
                Step::Upper => CaseMapper::new()
                    .uppercase_to_string(&s, &icu_locale_core::LanguageIdentifier::UNKNOWN)
                    .into_owned(),
                Step::Title => apply_titlecase(&s),
                Step::Hex(style) => encode_hex_str(&s, *style),
                Step::AnyLatin => apply_any_latin(&s),
                Step::Null | Step::Remove | Step::HexAny(_) | Step::Filtered { .. }
                | Step::Chain(_) => unreachable!(),
            };
            Ok(res.encode_utf16().collect())
        }
    }
}

impl Transliterator {
    /// `utrans_openU(id, dir, rules)`.
    pub fn open(
        id: &[u16],
        dir: i32,
        rules: Option<&[u16]>,
    ) -> Result<Self, (UErrorCode, UParseError)> {
        let id_str = ustr::from_u16(id).map_err(|c| (c, UParseError::default()))?;
        if let Some(r_u16) = rules {
            let r_str = ustr::from_u16(r_u16).map_err(|c| (c, UParseError::default()))?;
            let step = compile_rules(&r_str, dir)?;
            return Ok(Self {
                id: id.to_vec(),
                dir,
                rules: Some(r_str),
                step,
            });
        }
        let step = compile_id(&id_str, dir).map_err(|c| (c, UParseError::default()))?;
        Ok(Self {
            id: id.to_vec(),
            dir,
            rules: None,
            step,
        })
    }

    /// `utrans_openInverse()`.
    pub fn inverse(&self) -> Result<Self, UErrorCode> {
        let inv_dir = if self.dir == REVERSE { 0 } else { REVERSE };
        if let Some(rules) = &self.rules {
            let step = compile_rules(rules, inv_dir).map_err(|(c, _)| c)?;
            let mut inv_id = ustr::from_u16(&self.id).unwrap_or_default();
            inv_id.push_str("/Inverse");
            return Ok(Self {
                id: inv_id.encode_utf16().collect(),
                dir: inv_dir,
                rules: Some(rules.clone()),
                step,
            });
        }
        let id_str = ustr::from_u16(&self.id)?;
        let inv_id_str = if self.dir == REVERSE {
            id_str.clone()
        } else {
            let parts = split_compound_id(&id_str);
            let mut inv_parts = Vec::new();
            for p in parts.into_iter().rev() {
                let p = p.trim();
                if p.is_empty() {
                    continue;
                }
                inv_parts.push(invert_id(p)?);
            }
            inv_parts.join("; ")
        };
        let step = compile_id(&inv_id_str, 0)?;
        Ok(Self {
            id: inv_id_str.encode_utf16().collect(),
            dir: 0,
            rules: None,
            step,
        })
    }

    /// `utrans_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        Ok(self.clone())
    }

    /// `utrans_getUnicodeID()`.
    pub fn id(&self) -> Vec<u16> {
        self.id.clone()
    }

    /// `utrans_toRules()`.
    pub fn to_rules(&self, escape_unprintable: bool) -> Result<Vec<u16>, UErrorCode> {
        let raw = if let Some(r) = &self.rules {
            let unesc = unescape_icu_escapes(r);
            if self.dir == REVERSE {
                invert_rules_for_export(&unesc)
            } else {
                unesc
            }
        } else {
            let id_str = ustr::from_u16(&self.id)?;
            split_compound_id(&id_str)
                .into_iter()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(|p| format!("::{p};"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        if !escape_unprintable {
            return Ok(raw.encode_utf16().collect());
        }
        let mut escaped = String::with_capacity(raw.len());
        for ch in raw.chars() {
            let cp = ch as u32;
            if cp < 0x20 || cp >= 0x7F {
                use std::fmt::Write;
                if cp <= 0xFFFF {
                    let _ = write!(escaped, "\\u{cp:04X}");
                } else {
                    let _ = write!(escaped, "\\U{cp:08X}");
                }
            } else {
                escaped.push(ch);
            }
        }
        Ok(escaped.encode_utf16().collect())
    }

    /// `utrans_transUChars()` over `text[start..limit]`.
    pub fn trans(&self, text: &[u16], start: i32, limit: i32) -> Result<Vec<u16>, UErrorCode> {
        let n = text.len();
        let s = usize::try_from(start).unwrap_or(0).min(n);
        let e = if limit < 0 {
            n
        } else {
            usize::try_from(limit).unwrap_or(n).min(n)
        };
        if s > e {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let mid = run_step_u16(&self.step, &text[s..e])?;
        let mut out = Vec::with_capacity(s + mid.len() + (n - e));
        out.extend_from_slice(&text[..s]);
        out.extend_from_slice(&mid);
        out.extend_from_slice(&text[e..]);
        Ok(out)
    }
}

/// `utrans_openIDs()`.
pub fn ids() -> Result<Vec<Vec<u16>>, UErrorCode> {
    let mut list: Vec<&str> = vec![
        "Any-Null",
        "Any-Remove",
        "Any-NFC",
        "Any-NFD",
        "Any-NFKC",
        "Any-NFKD",
        "Any-Lower",
        "Any-Upper",
        "Any-Title",
        "Any-Hex",
        "Any-Hex/Unicode",
        "Any-Hex/Java",
        "Any-Hex/C",
        "Any-Hex/XML",
        "Any-Hex/XML10",
        "Any-Hex/Perl",
        "Any-Hex/Plain",
        "Hex-Any",
        "Hex-Any/Unicode",
        "Hex-Any/Java",
        "Hex-Any/C",
        "Hex-Any/XML",
        "Hex-Any/XML10",
        "Hex-Any/Perl",
        "Any-Latin",
        "Any-Accents",
        "Accents-Any",
        "Any-Publishing",
        "Publishing-Any",
        "Any-Name",
        "Name-Any",
        "Latin-ASCII",
        "ASCII-Latin",
        "Latin-Greek",
        "Greek-Latin",
        "Greek-Latin/UNGEGN",
        "Greek-Latin/BGN",
        "Latin-Cyrillic",
        "Cyrillic-Latin",
        "Russian-Latin/BGN",
        "Ukrainian-Latin/BGN",
        "Belarusian-Latin/BGN",
        "Bulgarian-Latin/BGN",
        "Serbian-Latin/BGN",
        "Macedonian-Latin/BGN",
        "Kazakh-Latin/BGN",
        "Kirghiz-Latin/BGN",
        "Mongolian-Latin/BGN",
        "Uzbek-Latin/BGN",
        "Latin-Arabic",
        "Arabic-Latin",
        "Arabic-Latin/BGN",
        "Persian-Latin/BGN",
        "Pashto-Latin/BGN",
        "Maldivian-Latin/BGN",
        "Latin-Hebrew",
        "Hebrew-Latin",
        "Hebrew-Latin/BGN",
        "Syriac-Latin",
        "Latin-Syriac",
        "Thaana-Latin",
        "Latin-Thaana",
        "Armenian-Latin",
        "Latin-Armenian",
        "Armenian-Latin/BGN",
        "Georgian-Latin",
        "Latin-Georgian",
        "Georgian-Latin/BGN",
        "Ethiopic-Latin/BGN",
        "Amharic-Latin/BGN",
        "Devanagari-Latin",
        "Latin-Devanagari",
        "Bengali-Latin",
        "Latin-Bengali",
        "Gurmukhi-Latin",
        "Latin-Gurmukhi",
        "Gujarati-Latin",
        "Latin-Gujarati",
        "Oriya-Latin",
        "Latin-Oriya",
        "Tamil-Latin",
        "Latin-Tamil",
        "Telugu-Latin",
        "Latin-Telugu",
        "Kannada-Latin",
        "Latin-Kannada",
        "Malayalam-Latin",
        "Latin-Malayalam",
        "Sinhala-Latin",
        "Latin-Sinhala",
        "Thai-Latin",
        "Latin-Thai",
        "Lao-Latin",
        "Latin-Lao",
        "Myanmar-Latin",
        "Latin-Myanmar",
        "Khmer-Latin",
        "Latin-Khmer",
        "Tibetan-Latin",
        "Latin-Tibetan",
        "Han-Latin",
        "Han-Latin/Names",
        "Simplified-Traditional",
        "Traditional-Simplified",
        "Hiragana-Katakana",
        "Katakana-Hiragana",
        "Hiragana-Latin",
        "Latin-Hiragana",
        "Katakana-Latin",
        "Latin-Katakana",
        "Katakana-Latin/BGN",
        "Hangul-Latin",
        "Latin-Hangul",
        "Korean-Latin/BGN",
        "Jamo-Latin",
        "Latin-Jamo",
        "Fullwidth-Halfwidth",
        "Halfwidth-Fullwidth",
        "Latin-NumericPinyin",
        "NumericPinyin-Latin",
        "Latin-Bopomofo",
        "Bopomofo-Latin",
        "CanadianAboriginal-Latin",
        "Cherokee-Latin",
        "Coptic-Latin",
        "Devanagari-Bengali",
        "Devanagari-Gujarati",
        "Devanagari-Gurmukhi",
        "Devanagari-Kannada",
        "Devanagari-Malayalam",
        "Devanagari-Oriya",
        "Devanagari-Tamil",
        "Devanagari-Telugu",
        "Bengali-Devanagari",
        "Gujarati-Devanagari",
        "Gurmukhi-Devanagari",
        "Kannada-Devanagari",
        "Malayalam-Devanagari",
        "Oriya-Devanagari",
        "Tamil-Devanagari",
        "Telugu-Devanagari",
        "Latin-ConjoiningJamo",
        "ConjoiningJamo-Latin",
        "InterIndic-Latin",
        "Latin-InterIndic",
    ];
    for &(alias, _) in LEGACY_MAP {
        if !list.iter().any(|s| s.eq_ignore_ascii_case(alias)) {
            list.push(alias);
        }
    }
    Ok(list.into_iter().map(|s| s.encode_utf16().collect()).collect())
}
