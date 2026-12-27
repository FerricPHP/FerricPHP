// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The set `Spoofchecker::setAllowedChars()` parses its pattern into, on
//! `icu_properties`' `UnicodeSet` parser; the checker itself is
//! [`crate::spoof`].

use icu_casemap::{CaseMapCloser, CaseMapper, ClosureSink};
use icu_collections::codepointinvlist::CodePointInversionListBuilder;
use icu_properties::unicodeset_parse::{self, ParseErrorKind};

use crate::error::UErrorCode;

/// `USET_IGNORE_SPACE`.
const IGNORE_SPACE: u32 = 1;
/// `USET_CASE_INSENSITIVE`.
const CASE_INSENSITIVE: u32 = 2;
/// `USET_ADD_CASE_MAPPINGS`.
const ADD_CASE_MAPPINGS: u32 = 4;
/// `USET_CASE_MASK`: both bits are `USET_SIMPLE_CASE_INSENSITIVE`.
const CASE_MASK: u32 = CASE_INSENSITIVE | ADD_CASE_MAPPINGS;

/// `U_MALFORMED_SET`.
const MALFORMED_SET: UErrorCode = UErrorCode(0x1_0002);

/// A parsed set: its code point ranges and its strings.
#[derive(Debug, Default)]
pub struct UnicodeSet {
    ranges: Vec<(u32, u32)>,
    strings: Vec<Vec<u16>>,
}

impl UnicodeSet {
    /// `uset_openEmpty()`.
    ///
    /// # Errors
    /// None; the `Result` keeps the shape of the ICU call.
    pub fn empty() -> Result<Self, UErrorCode> {
        Ok(Self::default())
    }

    /// `uset_applyPattern()`: the whole pattern must be one set, as
    /// `UnicodeSet::applyPattern()` requires (trailing white space is
    /// skipped under `USET_IGNORE_SPACE`).
    pub fn apply_pattern(&mut self, pattern: &[u16], options: u32, st: &mut UErrorCode) {
        if st.is_failure() {
            return;
        }
        let Ok(source) = String::from_utf16(pattern) else {
            *st = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
            return;
        };
        let (source, props_stood_in) = match resolve_properties(&source) {
            Some((s, used)) => (s, used),
            None => (source, false),
        };
        let (source, stood_in) = match stand_in_surrogates(&source) {
            Some(s) => (s, true),
            None => (source, props_stood_in),
        };
        match unicodeset_parse::parse(&source) {
            Ok((set, consumed)) => {
                let rest = source.get(consumed..).unwrap_or_default();
                let rest = if options & IGNORE_SPACE != 0 {
                    rest.trim_start()
                } else {
                    rest
                };
                if !rest.is_empty() {
                    *st = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
                    return;
                }
                let ranges = set
                    .code_points()
                    .iter_ranges()
                    .map(|r| (*r.start(), *r.end()));
                let strings = set.strings().iter().map(str::to_owned);
                let (ranges, strings) = close_over(ranges.collect(), strings.collect(), options);
                let back = |s: &String| -> Vec<u16> {
                    let mut v = Vec::with_capacity(s.len());
                    for c in s.chars() {
                        match surrogate_of(u32::from(c)).filter(|_| stood_in) {
                            Some(u) => v.push(u),
                            None => v.extend_from_slice(c.encode_utf16(&mut [0u16; 2])),
                        }
                    }
                    v
                };
                self.strings = strings.iter().map(back).collect();
                self.ranges = if stood_in {
                    surrogates_back(&ranges)
                } else {
                    ranges
                };
            }
            Err(e) => {
                *st = match e.kind() {
                    ParseErrorKind::UnknownProperty => UErrorCode::ILLEGAL_ARGUMENT_ERROR,
                    _ => MALFORMED_SET,
                };
            }
        }
    }

    /// `uset_compact()`: nothing to do.
    pub fn compact(&mut self) {}

    /// The set's ranges and strings, as the Rust spoof checker holds them.
    pub fn items(&self) -> crate::spoof::CharSet {
        crate::spoof::CharSet::from_items(self.ranges.clone(), self.strings.clone())
    }

    /// The set's sorted inclusive code-point ranges `(start, end)`.
    pub(crate) fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }
}

/// The first of the plane 15 private use code points that stand in for
/// surrogates while ICU4X parses: U+F0000 is U+D800, up to U+F07FF for
/// U+DFFF.
const STAND_IN: u32 = 0xF_0000;

/// The surrogate a stand-in code point stands for.
fn surrogate_of(c: u32) -> Option<u16> {
    if (STAND_IN..STAND_IN + 0x800).contains(&c) {
        u16::try_from(c - STAND_IN + 0xD800).ok()
    } else {
        None
    }
}

/// `pattern` with each surrogate it writes as an escape (`\uD800`,
/// `\U0000D800`, `\x{D800}`) replaced: ICU's parser takes surrogate code
/// points, ICU4X's only scalar values. A lead surrogate followed by a
/// trail one (escaped) is one supplementary code point, as
/// `u_unescapeAt()` joins them; a lone one becomes its [`STAND_IN`].
/// `None` when there is no such escape.
fn stand_in_surrogates(pattern: &str) -> Option<String> {
    let chars: Vec<char> = pattern.chars().collect();
    // An escape at `i` (the backslash): its value and its length.
    let escape = |i: usize| -> Option<(u32, usize)> {
        let hex = |from: usize, n: usize| -> Option<u32> {
            let digits: String = chars.get(from..from + n)?.iter().collect();
            if n == 0 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            u32::from_str_radix(&digits, 16).ok()
        };
        match chars.get(i + 1)? {
            'u' => Some((hex(i + 2, 4)?, 6)),
            'U' => Some((hex(i + 2, 8)?, 10)),
            'x' if chars.get(i + 2) == Some(&'{') => {
                let close = (i + 3..chars.len().min(i + 12)).find(|&k| chars[k] == '}')?;
                Some((hex(i + 3, close - i - 3)?, close - i + 1))
            }
            _ => None,
        }
    };
    let mut out = String::with_capacity(pattern.len());
    let mut changed = false;
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '\\' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        match escape(i) {
            Some((v, n)) if (0xD800..0xE000).contains(&v) => {
                changed = true;
                let trail = if v < 0xDC00 {
                    escape(i + n).filter(|&(t, _)| (0xDC00..0xE000).contains(&t))
                } else {
                    None
                };
                if let Some((t, m)) = trail {
                    let c = 0x1_0000 + ((v - 0xD800) << 10) + (t - 0xDC00);
                    out.extend(char::from_u32(c));
                    i += n + m;
                } else {
                    out.extend(char::from_u32(STAND_IN + v - 0xD800));
                    i += n;
                }
            }
            Some((_, n)) => {
                out.extend(&chars[i..i + n]);
                i += n;
            }
            None => {
                // `\\`, `\]` and the like: the escaped character too.
                out.extend(&chars[i..(i + 2).min(chars.len())]);
                i += 2;
            }
        }
    }
    changed.then_some(out)
}

/// `UCHAR_SCRIPT`.
const SCRIPT: i32 = 0x100A;
/// `UCHAR_GENERAL_CATEGORY`.
const GENERAL_CATEGORY: i32 = 0x1005;
/// `UCHAR_GENERAL_CATEGORY_MASK`.
const GENERAL_CATEGORY_MASK: i32 = 0x2000;
/// `UCHAR_BINARY_LIMIT` of the property data in [`crate::uprops`].
const BINARY_LIMIT: i32 = 75;
/// `UCHAR_INT_START` and `UCHAR_INT_LIMIT` of ICU 74.
const INT_PROPS: std::ops::Range<i32> = 0x1000..0x1019;

/// The set a property expression names, as ICU's
/// `UnicodeSet::applyPropertyAlias()` resolves it over ICU 74.2's data:
/// with a value, the property (matched loosely, as `u_getPropertyEnum()`
/// matches) and its value; without, a general category (or group), then
/// a script, then a binary property, and `ANY`, `ASCII` and `Assigned`.
/// `None` for what it leaves to ICU4X's parser (numeric values, ages,
/// names, script extensions).
fn property_set(expr: &str) -> Option<Vec<(u32, u32)>> {
    use crate::uprops as pnames;
    use crate::uprops;
    let (name, value) = match expr.split_once('=') {
        Some((n, v)) => (n.trim(), Some(v.trim())),
        None => (expr.trim(), None),
    };
    let Some(value) = value else {
        let b = name.as_bytes();
        let gc = pnames::property_value_enum(GENERAL_CATEGORY_MASK, b);
        if gc >= 0 {
            return uprops::property_ranges(GENERAL_CATEGORY_MASK, gc);
        }
        let sc = pnames::property_value_enum(SCRIPT, b);
        if sc >= 0 {
            return uprops::property_ranges(SCRIPT, sc);
        }
        let folded: String = name
            .chars()
            .filter(|c| !matches!(c, ' ' | '_' | '-'))
            .flat_map(char::to_lowercase)
            .collect();
        match folded.as_str() {
            "any" => return Some(vec![(0, 0x10_FFFF)]),
            "ascii" => return Some(vec![(0, 0x7F)]),
            "assigned" => {
                let unassigned = uprops::property_ranges(GENERAL_CATEGORY_MASK, 1)?;
                return Some(complement(&unassigned));
            }
            _ => {}
        }
        let p = pnames::property_enum(b);
        return (0..BINARY_LIMIT)
            .contains(&p)
            .then(|| uprops::property_ranges(p, 1))
            .flatten();
    };
    let p = pnames::property_enum(name.as_bytes());
    let (which, v) = if p == GENERAL_CATEGORY || p == GENERAL_CATEGORY_MASK {
        (
            GENERAL_CATEGORY_MASK,
            pnames::property_value_enum(GENERAL_CATEGORY_MASK, value.as_bytes()),
        )
    } else if (0..BINARY_LIMIT).contains(&p) || INT_PROPS.contains(&p) {
        (p, pnames::property_value_enum(p, value.as_bytes()))
    } else {
        return None;
    };
    (v >= 0)
        .then(|| uprops::property_ranges(which, v))
        .flatten()
}

/// The code points `ranges` leaves out.
fn complement(ranges: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut next = 0u32;
    for &(lo, hi) in ranges {
        if lo > next {
            out.push((next, lo - 1));
        }
        next = hi + 1;
    }
    if next <= 0x10_FFFF {
        out.push((next, 0x10_FFFF));
    }
    out
}

/// `pattern` with each property expression it can resolve
/// (`[:name:]`, `[:^name:]`, `\p{name}`, `\P{name}`, with or without
/// `=value`) written out as the set of ranges [`property_set`] gives, so
/// that names match as loosely as in ICU and the data is ICU 74.2's;
/// surrogates are written as their [`STAND_IN`]s. The flag says whether a
/// stand-in was written. `None` when nothing was replaced.
fn resolve_properties(pattern: &str) -> Option<(String, bool)> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let (mut changed, mut stood_in) = (false, false);
    let mut i = 0;
    while i < chars.len() {
        // The expression's body, whether it is negated, and its end.
        let found = match (chars[i], chars.get(i + 1)) {
            ('[', Some(':')) => {
                let neg = chars.get(i + 2) == Some(&'^');
                let from = i + 2 + usize::from(neg);
                (from + 1..chars.len())
                    .find(|&k| chars[k - 1] == ':' && chars[k] == ']')
                    .map(|k| (chars[from..k - 1].iter().collect::<String>(), neg, k + 1))
            }
            ('\\', Some(&p @ ('p' | 'P'))) if chars.get(i + 2) == Some(&'{') => (i + 3
                ..chars.len())
                .find(|&k| chars[k] == '}')
                .map(|k| (chars[i + 3..k].iter().collect::<String>(), p == 'P', k + 1)),
            ('\\', Some(_)) => {
                out.extend(&chars[i..i + 2]);
                i += 2;
                continue;
            }
            _ => None,
        };
        let Some((body, neg, end)) = found else {
            out.push(chars[i]);
            i += 1;
            continue;
        };
        let Some(set) = property_set(&body) else {
            out.extend(&chars[i..end]);
            i = end;
            continue;
        };
        changed = true;
        out.push('[');
        if neg {
            out.push('^');
        }
        let point = |c: u32, stood_in: &mut bool| {
            if (0xD800..0xE000).contains(&c) {
                *stood_in = true;
                format!("\\U{:08X}", c - 0xD800 + STAND_IN)
            } else {
                format!("\\U{c:08X}")
            }
        };
        for &(lo, hi) in &set {
            // A range across the surrogates is cut around them.
            let mut parts = Vec::with_capacity(3);
            if lo < 0xD800 && hi >= 0xD800 {
                parts.push((lo, 0xD7FF));
                parts.push((0xD800, hi.min(0xDFFF)));
                if hi > 0xDFFF {
                    parts.push((0xE000, hi));
                }
            } else if lo <= 0xDFFF && hi > 0xDFFF {
                parts.push((lo, 0xDFFF));
                parts.push((0xE000, hi));
            } else {
                parts.push((lo, hi));
            }
            for (a, z) in parts {
                out.push_str(&point(a, &mut stood_in));
                if z != a {
                    out.push('-');
                    out.push_str(&point(z, &mut stood_in));
                }
            }
        }
        out.push(']');
        i = end;
    }
    changed.then_some((out, stood_in))
}

/// `ranges` with the stand-ins back as the surrogates they stand for.
fn surrogates_back(ranges: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let end = STAND_IN + 0x7FF;
    let mut b = CodePointInversionListBuilder::new();
    for &(lo, hi) in ranges {
        b.add_range32(lo..=hi);
        if lo <= end && hi >= STAND_IN {
            let (a, z) = (lo.max(STAND_IN), hi.min(end));
            b.remove_range32(a..=z);
            b.add_range32(a - STAND_IN + 0xD800..=z - STAND_IN + 0xD800);
        }
    }
    b.build()
        .iter_ranges()
        .map(|r| (*r.start(), *r.end()))
        .collect()
}

/// The code points and strings a case closure adds.
struct Sink {
    points: CodePointInversionListBuilder,
    strings: Vec<String>,
}

impl ClosureSink for Sink {
    fn add_char(&mut self, c: char) {
        self.points.add_char(c);
    }

    fn add_string(&mut self, string: &str) {
        self.strings.push(string.to_owned());
    }
}

impl Sink {
    /// A full case mapping of a code point: one code point, or a string.
    fn add_mapping(&mut self, s: &str) {
        let mut it = s.chars();
        match (it.next(), it.next()) {
            (Some(c), None) => self.points.add_char(c),
            (Some(_), Some(_)) => self.strings.push(s.to_owned()),
            _ => {}
        }
    }
}

/// `UnicodeSet::closeOver(options & USET_CASE_MASK)`, applied once to the
/// parsed set (ICU applies it to each bracketed subset as it parses; the
/// two differ only for a set operation over sets that differ in case):
/// `USET_CASE_INSENSITIVE` adds each code point's case closure and each
/// string's (or, when it has none, its full case folding);
/// `USET_ADD_CASE_MAPPINGS` adds the full lowercase, titlecase, uppercase
/// and case folding of each code point and string; both together
/// (`USET_SIMPLE_CASE_INSENSITIVE`) add the simple mappings of each code
/// point.
fn close_over(
    ranges: Vec<(u32, u32)>,
    strings: Vec<String>,
    options: u32,
) -> (Vec<(u32, u32)>, Vec<String>) {
    let mode = options & CASE_MASK;
    if mode == 0 {
        return (ranges, strings);
    }
    let closer = CaseMapCloser::new();
    let mapper = CaseMapper::new();
    let root = icu_locale_core::LanguageIdentifier::UNKNOWN;
    let mut sink = Sink {
        points: CodePointInversionListBuilder::new(),
        strings: Vec::new(),
    };
    for &(a, b) in &ranges {
        sink.points.add_range32(a..=b);
        for c in (a..=b).filter_map(char::from_u32) {
            let mut buf = [0u8; 4];
            let one: &str = c.encode_utf8(&mut buf);
            match mode {
                CASE_INSENSITIVE => closer.add_case_closure_to(c, &mut sink),
                ADD_CASE_MAPPINGS => {
                    sink.add_mapping(&mapper.lowercase_to_string(one, &root));
                    sink.add_mapping(&mapper.titlecase_segment_with_only_case_data_to_string(
                        one,
                        &root,
                        icu_casemap::options::TitlecaseOptions::default(),
                    ));
                    sink.add_mapping(&mapper.uppercase_to_string(one, &root));
                    sink.add_mapping(&mapper.fold_string(one));
                }
                _ => {
                    for m in [
                        mapper.simple_lowercase(c),
                        mapper.simple_titlecase(c),
                        mapper.simple_uppercase(c),
                        mapper.simple_fold(c),
                    ] {
                        sink.points.add_char(m);
                    }
                }
            }
        }
    }
    let mut out_strings = strings.clone();
    for s in &strings {
        match mode {
            CASE_INSENSITIVE => {
                let folded = mapper.fold_string(s).into_owned();
                if !closer.add_string_case_closure_to(&folded, &mut sink) {
                    sink.strings.push(folded);
                }
            }
            ADD_CASE_MAPPINGS => {
                sink.add_mapping(&mapper.lowercase_to_string(s, &root));
                sink.add_mapping(&mapper.titlecase_segment_with_only_case_data_to_string(
                    s,
                    &root,
                    icu_casemap::options::TitlecaseOptions::default(),
                ));
                sink.add_mapping(&mapper.uppercase_to_string(s, &root));
                sink.add_mapping(&mapper.fold_string(s));
            }
            _ => {}
        }
    }
    out_strings.append(&mut sink.strings);
    out_strings.sort();
    out_strings.dedup();
    let ranges = sink
        .points
        .build()
        .iter_ranges()
        .map(|r| (*r.start(), *r.end()))
        .collect();
    (ranges, out_strings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(pattern: &str, options: u32) -> Result<UnicodeSet, UErrorCode> {
        let mut s = UnicodeSet::default();
        let mut st = UErrorCode::ZERO;
        let p: Vec<u16> = pattern.encode_utf16().collect();
        s.apply_pattern(&p, options, &mut st);
        if st.is_failure() {
            Err(st)
        } else {
            Ok(s)
        }
    }

    /// Escaped surrogates are code points, as in ICU's `UnicodeSet`
    /// (master's `spoofchecker_get_allowed_chars.phpt` reads `[\uD800]`
    /// back), and an escaped pair is one supplementary code point.
    #[test]
    fn surrogate_escapes() {
        assert_eq!(set(r"[\uD800]", 0).unwrap().ranges, [(0xD800, 0xD800)]);
        assert_eq!(
            set(r"[a\x{DFFF}]", 0).unwrap().ranges,
            [(0x61, 0x61), (0xDFFF, 0xDFFF)]
        );
        assert_eq!(set(r"[𐀀]", 0).unwrap().ranges, [(0x1_0000, 0x1_0000)]);
        assert_eq!(
            set(r"[\uD800-\uDBFF]", 0).unwrap().ranges,
            [(0xD800, 0xDBFF)]
        );
        assert_eq!(
            set(r"[\\u]", 0).unwrap().ranges,
            [(0x5C, 0x5C), (0x75, 0x75)]
        );
    }

    /// Property names match as loosely as in ICU, over ICU 74.2's data
    /// (`spoofchecker_get_allowed_chars.phpt`: `[[A-C]&[:upper:]]`).
    #[test]
    fn properties_match_loosely() {
        let upper = set("[:upper:]", 0).unwrap().ranges;
        assert_eq!(set(r"\p{Uppercase}", 0).unwrap().ranges, upper);
        assert_eq!(set("[:Upper Case:]", 0).unwrap().ranges, upper);
        assert_eq!(set("[[A-C]&[:upper:]]", 0).unwrap().ranges, [(0x41, 0x43)]);
        assert_eq!(set("[:^ascii:]", 0).unwrap().ranges, [(0x80, 0x10_FFFF)]);
        assert_eq!(set("[:gc=Cs:]", 0).unwrap().ranges, [(0xD800, 0xDFFF)]);
        assert_eq!(
            set(r"[\p{sc=Grek}&[α-γ]]", 0).unwrap().ranges,
            [(0x3B1, 0x3B3)]
        );
        assert!(set("[:nosuchproperty:]", 0).is_err());
    }

    /// `USET_CASE_INSENSITIVE` closes the set over case (`spoofchecker_008.phpt`:
    /// `[a-z]` allows `ABC`); `USET_ADD_CASE_MAPPINGS` adds the mappings.
    #[test]
    fn case_options() {
        assert_eq!(set("[a-c]", 0).unwrap().ranges, [(0x61, 0x63)]);
        assert_eq!(
            set("[a-c]", CASE_INSENSITIVE).unwrap().ranges,
            [(0x41, 0x43), (0x61, 0x63)]
        );
        assert_eq!(
            set("[a-c]", ADD_CASE_MAPPINGS).unwrap().ranges,
            [(0x41, 0x43), (0x61, 0x63)]
        );
        let ss = set("[ß]", ADD_CASE_MAPPINGS).unwrap();
        assert!(ss.strings.contains(&"SS".encode_utf16().collect()));
        assert!(set("[a-z", 0).is_err());
        assert_eq!(set("A-Z]", 0).err(), Some(MALFORMED_SET));
    }
}
