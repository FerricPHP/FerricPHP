// Derived from ICU 74.2 icu4c/source/i18n/listformatter.cpp (ListFormatter,
// PatternHandler, ContextualHandler, ListPatternsSink, FormattedListBuilder),
// common/simpleformatter.cpp (applyPatternMinMaxArguments,
// getTextWithNoArguments) and common/uresbund.cpp (entryOpen,
// findFirstExisting, loadParentsExceptRoot, init_entry's %%ALIAS,
// ures_getAllItemsWithFallback's walk of the bundle chain).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 2013-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (C) 2014-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's `ListFormatter` over ICU 74.2's `listPattern` data.
//!
//! A style ("standard", "or-short", "unit-narrow", ...) has four patterns,
//! `2`, `start`, `middle` and `end`, each taken from the first bundle of
//! the locale's resource chain that has it; a `/LOCALE/listPattern/...`
//! alias names another style, whose patterns fill the ones still missing.
//! The bundles' existence, `%%ALIAS`, `%%Parent` and `listPattern` tables
//! come from `data.txt` (`tools/gen_list_patterns.py`).

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::error::UErrorCode;
use crate::icu4x::locale_fallback::parent_locale_id;
use crate::uprops;

const DATA: &str = include_str!("data.txt");

/// One `listPattern/style/key` entry: a pattern, or an alias path.
#[derive(Debug, Clone, Copy)]
enum Item {
    Text(&'static str),
    Alias(&'static str),
}

/// A bundle's `listPattern` table: style → its keys and values.
type Styles = HashMap<&'static str, Vec<(&'static str, Item)>>;

/// The `locales` bundles.
#[derive(Debug, Default)]
struct Bundles {
    exists: HashSet<&'static str>,
    alias: HashMap<&'static str, &'static str>,
    parent: HashMap<&'static str, &'static str>,
    /// bundle → style → its keys in table order (or one alias, key "").
    styles: HashMap<&'static str, Styles>,
}

fn bundles() -> &'static Bundles {
    static B: OnceLock<Bundles> = OnceLock::new();
    B.get_or_init(|| {
        let mut b = Bundles::default();
        for line in DATA.lines() {
            let f: Vec<&'static str> = line.split('\t').collect();
            match f.as_slice() {
                ["B", name] => {
                    b.exists.insert(name);
                }
                ["A", name, target] => {
                    b.alias.insert(name, target);
                }
                ["P", name, parent] => {
                    b.parent.insert(name, parent);
                }
                ["L", name, style, key, kind, value] => {
                    let item = if *kind == "a" {
                        Item::Alias(value)
                    } else {
                        Item::Text(value)
                    };
                    b.styles
                        .entry(name)
                        .or_default()
                        .entry(style)
                        .or_default()
                        .push((key, item));
                }
                _ => {}
            }
        }
        // ResourceTable order: keys sorted.
        for styles in b.styles.values_mut() {
            for items in styles.values_mut() {
                items.sort_by_key(|&(k, _)| k);
            }
        }
        b
    })
}

/// `init_entry()`: the bundle `name` opens (following `%%ALIAS`), if it
/// has real data.
fn init_entry(name: &str) -> Option<&'static str> {
    let b = bundles();
    let name = if name.is_empty() { "root" } else { name };
    let &key = b.exists.get(name)?;
    match b.alias.get(key) {
        Some(target) => init_entry(target),
        None => Some(key),
    }
}

/// `chopLocale()`.
fn chop(name: &mut String) -> bool {
    match name.rfind('_') {
        Some(i) => {
            name.truncate(i);
            true
        }
        None => false,
    }
}

/// `mayHaveParent()`.
fn may_have_parent(name: &str) -> bool {
    !name.is_empty() && "nb nn".contains(name)
}

/// What `findFirstExisting()` reports besides the bundle.
struct Found {
    bundle: Option<&'static str>,
    is_root: bool,
    has_chopped: bool,
    is_default: bool,
}

/// `findFirstExisting()` for `URES_OPEN_LOCALE_DEFAULT_ROOT`; `name` is
/// left as the next locale ID to try.
fn find_first_existing(name: &mut String, default: &str) -> Found {
    let orig = name.clone();
    let mut found = Found {
        bundle: None,
        is_root: false,
        has_chopped: true,
        is_default: false,
    };
    while found.has_chopped && found.bundle.is_none() {
        let r = init_entry(name);
        found.is_default = default.as_bytes().starts_with(name.as_bytes());
        if let Some(r) = r {
            r.clone_into(name);
        }
        found.bundle = r;
        found.is_root = name == "root";
        found.has_chopped = if r.is_none() {
            match parent_locale_id(name, &orig, true) {
                Some(p) => {
                    *name = p;
                    true
                }
                None => false,
            }
        } else {
            chop(name)
        };
        if found.has_chopped && name.is_empty() {
            "und".clone_into(name);
        }
    }
    found
}

/// `loadParentsExceptRoot()`: the parents of the chain's last bundle, from
/// `%%Parent` or truncation; bundles without data stay in the chain.
fn load_parents(chain: &mut Vec<Option<&'static str>>, name: &mut String) {
    let b = bundles();
    loop {
        if let Some(Some(t1)) = chain.last() {
            if let Some(p) = b.parent.get(t1) {
                (*p).clone_into(name);
                if name == "root" {
                    return;
                }
            }
        }
        let t2 = init_entry(name);
        if chain.last() == Some(&t2) && t2.is_some() {
            // ICU links the entry to itself, which ends its loop.
            return;
        }
        chain.push(t2);
        if !(chop(name) || may_have_parent(name)) {
            return;
        }
    }
}

/// `entryOpen(nullptr, localeID, URES_OPEN_LOCALE_DEFAULT_ROOT)`: the
/// bundles with data, root last.
fn open_chain(locale_id: &str, default: &str) -> Vec<&'static str> {
    let mut name = locale_id.to_owned();
    let mut chain: Vec<Option<&'static str>> = Vec::new();
    let mut f = find_first_existing(&mut name, default);
    if f.bundle.is_none() && !f.is_default && !f.is_root {
        default.clone_into(&mut name);
        f = find_first_existing(&mut name, default);
    }
    if let Some(r) = f.bundle {
        chain.push(Some(r));
        if (f.has_chopped || may_have_parent(&name)) && !f.is_root {
            load_parents(&mut chain, &mut name);
        }
    }
    let mut out: Vec<&'static str> = chain.into_iter().flatten().collect();
    if out.last() != Some(&"root") {
        out.push("root");
    }
    out
}

/// A `SimpleFormatter` pattern with arguments `{0}` and `{1}`: the text
/// without them and where each was (`getTextWithNoArguments`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pattern {
    text: Vec<u16>,
    offsets: [i32; 2],
}

impl Pattern {
    /// `applyPatternMinMaxArguments(pattern, 2, 2)`.
    fn compile(pattern: &str) -> Result<Self, UErrorCode> {
        const APOS: u16 = 0x27;
        let src: Vec<u16> = pattern.encode_utf16().collect();
        let mut text = Vec::with_capacity(src.len());
        let mut offsets = [-1i32; 2];
        let mut max_arg = -1i32;
        let mut in_quote = false;
        let mut pos = 0;
        while pos < src.len() {
            let mut unit = src[pos];
            pos += 1;
            if unit == APOS {
                if src.get(pos) == Some(&APOS) {
                    pos += 1;
                } else if in_quote {
                    in_quote = false;
                    continue;
                } else if matches!(src.get(pos), Some(&(0x7B | 0x7D))) {
                    unit = src[pos];
                    pos += 1;
                    in_quote = true;
                }
            } else if !in_quote && unit == 0x7B {
                let digit = |cu: Option<&u16>| {
                    cu.and_then(|&cu| cu.checked_sub(0x30))
                        .filter(|&dv| dv <= 9)
                };
                let arg = if let (Some(dv), Some(&0x7D)) = (digit(src.get(pos)), src.get(pos + 1)) {
                    pos += 2;
                    i32::from(dv)
                } else {
                    // Multi-digit numbers (no leading zero), as ICU reads them.
                    let mut num = -1i32;
                    let mut last = 0u16;
                    if let Some(dv) = digit(src.get(pos)).filter(|&dv| dv >= 1) {
                        pos += 1;
                        num = i32::from(dv);
                        while let Some(&cu) = src.get(pos) {
                            pos += 1;
                            last = cu;
                            match cu.checked_sub(0x30).filter(|&dv| dv <= 9) {
                                Some(dv) => {
                                    num = num * 10 + i32::from(dv);
                                    if num >= 256 {
                                        break;
                                    }
                                }
                                None => break,
                            }
                        }
                    }
                    if num < 0 || last != 0x7D {
                        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
                    }
                    num
                };
                max_arg = max_arg.max(arg);
                if let Some(o) = usize::try_from(arg).ok().and_then(|a| offsets.get_mut(a)) {
                    *o = i32::try_from(text.len()).unwrap_or(i32::MAX);
                }
                continue;
            }
            text.push(unit);
        }
        if max_arg + 1 != 2 {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        Ok(Self { text, offsets })
    }

    /// `FormattedListBuilder::append()`: `{0}` is the list so far, `{1}`
    /// the next element.
    fn append(&self, list: &mut Vec<u16>, next: &[u16]) {
        let len = self.text.len();
        let at = |o: i32| usize::try_from(o).unwrap_or(0).min(len);
        let (o0, o1) = (self.offsets[0], self.offsets[1]);
        let t = &self.text;
        let mut out = Vec::with_capacity(list.len() + next.len() + len);
        if o0 <= o1 {
            out.extend_from_slice(&t[..at(o0)]);
            out.extend_from_slice(list);
            out.extend_from_slice(&t[at(o0)..at(o1).max(at(o0))]);
            out.extend_from_slice(next);
            out.extend_from_slice(&t[at(o1)..]);
        } else {
            out.extend_from_slice(&t[..at(o1)]);
            out.extend_from_slice(next);
            out.extend_from_slice(&t[at(o1)..at(o0)]);
            out.extend_from_slice(list);
            out.extend_from_slice(&t[at(o0)..]);
        }
        *list = out;
    }
}

/// The contextual two/end patterns of Spanish and Hebrew
/// (`createPatternHandler`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    None,
    /// "y" → "e" before "i", "hi" (not "hia", "hie").
    SpanishE,
    /// "o" → "u" before "o", "ho", "8", "11".
    SpanishU,
    /// "ו" → "ו-" before a non-Hebrew character.
    HebrewVavDash,
}

impl Context {
    fn applies(self, text: &[u16]) -> bool {
        let at = |i: usize| text.get(i).copied().unwrap_or(0);
        let ci =
            |i: usize, c: u8| at(i) == u16::from(c) || at(i) == u16::from(c.to_ascii_uppercase());
        let len = text.len();
        match self {
            Self::None => false,
            _ if len == 0 => false,
            Self::SpanishE => {
                (ci(0, b'h')
                    && len > 1
                    && ci(1, b'i')
                    && (len == 2 || !(ci(2, b'a') || ci(2, b'e'))))
                    || ci(0, b'i')
            }
            Self::SpanishU => {
                ci(0, b'o')
                    || at(0) == u16::from(b'8')
                    || (ci(0, b'h') && len > 1 && ci(1, b'o'))
                    || (len >= 2
                        && at(0) == u16::from(b'1')
                        && at(1) == u16::from(b'1')
                        && (len == 2 || at(2) == u16::from(b' ')))
            }
            Self::HebrewVavDash => {
                let c = char::decode_utf16(text.iter().copied())
                    .next()
                    .map_or(0xFFFD, |r| r.map_or(u32::from(at(0)), u32::from));
                uprops::script(c) != USCRIPT_HEBREW
            }
        }
    }
}

/// `USCRIPT_HEBREW`.
const USCRIPT_HEBREW: u8 = 19;

/// A list formatter: `ListFormatInternal`.
#[derive(Debug, Clone)]
pub struct ListFormatter {
    two: Pattern,
    start: Pattern,
    middle: Pattern,
    end: Pattern,
    context: Context,
    then_two: Pattern,
    then_end: Pattern,
}

/// `typeWidthToStyleString()`.
fn style(kind: i32, width: i32) -> Option<&'static str> {
    Some(match (kind, width) {
        (0, 0) => "standard",
        (0, 1) => "standard-short",
        (0, 2) => "standard-narrow",
        (1, 0) => "or",
        (1, 1) => "or-short",
        (1, 2) => "or-narrow",
        (2, 0) => "unit",
        (2, 1) => "unit-short",
        (2, 2) => "unit-narrow",
        _ => return None,
    })
}

/// `ListPatternsSink::setAliasedStyle()`: the style an alias path names.
fn aliased_style(alias: &str) -> Option<&str> {
    let rest = &alias[alias.find("listPattern/")? + "listPattern/".len()..];
    Some(rest.split('/').next().unwrap_or(rest))
}

impl ListFormatter {
    /// `ListFormatter::createInstance(Locale(locale_id), type, width)`;
    /// `locale_id` is ICU's name of the locale (`uloc_getName`),
    /// `language` its language and `default` ICU's default locale.
    ///
    /// # Errors
    /// `U_ILLEGAL_ARGUMENT_ERROR` for an unknown type or width, or a
    /// pattern ICU rejects; `U_MISSING_RESOURCE_ERROR` when the style lacks
    /// a pattern.
    pub fn open(
        locale_id: &str,
        language: &str,
        default: &str,
        kind: i32,
        width: i32,
    ) -> Result<Self, UErrorCode> {
        let style = style(kind, width).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        let b = bundles();
        // ures_getAllItemsWithFallback() visits, child first, each bundle
        // of the chain that has listPattern/<style>.
        let chain = open_chain(locale_id, default);
        let mut pats: [Option<&str>; 4] = [None; 4];
        let mut current = style.to_owned();
        loop {
            let mut aliased: Option<String> = None;
            for bundle in &chain {
                let Some(items) = b.styles.get(bundle).and_then(|s| s.get(current.as_str())) else {
                    continue;
                };
                aliased = None;
                for (key, item) in items {
                    let slot = match *key {
                        "" => {
                            if let Item::Alias(a) = item {
                                aliased = aliased_style(a).map(str::to_owned);
                            }
                            continue;
                        }
                        "2" => 0,
                        "start" => 1,
                        "middle" => 2,
                        "end" => 3,
                        _ => continue,
                    };
                    if pats[slot].is_none() {
                        match item {
                            Item::Alias(a) => {
                                if aliased.is_none() {
                                    aliased = aliased_style(a).map(str::to_owned);
                                }
                            }
                            Item::Text(t) => pats[slot] = Some(t),
                        }
                    }
                }
            }
            match aliased {
                Some(a) if a != current => current = a,
                _ => break,
            }
        }
        let [Some(two), Some(start), Some(middle), Some(end)] = pats else {
            return Err(UErrorCode::MISSING_RESOURCE_ERROR);
        };
        let (context, from, to) = match language {
            "es" if two == "{0} y {1}" || end == "{0} y {1}" => {
                (Context::SpanishE, "{0} y {1}", "{0} e {1}")
            }
            "es" if two == "{0} o {1}" || end == "{0} o {1}" => {
                (Context::SpanishU, "{0} o {1}", "{0} u {1}")
            }
            "he" | "iw" if two == "{0} \u{5D5}{1}" || end == "{0} \u{5D5}{1}" => {
                (Context::HebrewVavDash, "{0} \u{5D5}{1}", "{0} \u{5D5}-{1}")
            }
            _ => (Context::None, "", ""),
        };
        let then = |p: &str| {
            Pattern::compile(if context != Context::None && p == from {
                to
            } else {
                p
            })
        };
        Ok(Self {
            two: Pattern::compile(two)?,
            start: Pattern::compile(start)?,
            middle: Pattern::compile(middle)?,
            end: Pattern::compile(end)?,
            context,
            then_two: then(two)?,
            then_end: then(end)?,
        })
    }

    /// `format(items, n, ...)`.
    #[must_use]
    pub fn format(&self, items: &[Vec<u16>]) -> Vec<u16> {
        let Some((first, rest)) = items.split_first() else {
            return Vec::new();
        };
        let mut out = first.clone();
        let pick = |then: &Pattern, base: &Pattern, last: &[u16]| {
            if self.context.applies(last) {
                then.clone()
            } else {
                base.clone()
            }
        };
        match rest {
            [] => {}
            [second] => pick(&self.then_two, &self.two, second).append(&mut out, second),
            [mid @ .., last] => {
                self.start.append(&mut out, &mid[0]);
                for item in &mid[1..] {
                    self.middle.append(&mut out, item);
                }
                pick(&self.then_end, &self.end, last).append(&mut out, last);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(locale: &str, kind: i32, width: i32, items: &[&str]) -> String {
        let lang = locale.split('_').next().unwrap_or("");
        let f = ListFormatter::open(locale, lang, "en_US", kind, width).unwrap();
        let items: Vec<Vec<u16>> = items.iter().map(|s| s.encode_utf16().collect()).collect();
        String::from_utf16(&f.format(&items)).unwrap()
    }

    /// Outputs of `/usr/bin/php8.5` (ICU 74.2).
    #[test]
    fn formats_match_icu74() {
        assert_eq!(fmt("en_US", 0, 0, &["1", "2", "3"]), "1, 2, and 3");
        assert_eq!(fmt("en_US", 1, 0, &["1", "2"]), "1 or 2");
        assert_eq!(fmt("es", 0, 0, &["agua", "hielo"]), "agua y hielo");
        assert_eq!(fmt("es", 0, 0, &["agua", "hilo"]), "agua e hilo");
        assert_eq!(fmt("es", 0, 0, &["a", "Iglesia"]), "a e Iglesia");
        assert_eq!(fmt("es", 1, 0, &["siete", "ocho"]), "siete u ocho");
        assert_eq!(fmt("es", 1, 0, &["a", "b", "11"]), "a, b u 11");
        assert_eq!(fmt("he", 0, 0, &["a", "b"]), "a ו-b");
        assert_eq!(fmt("he", 0, 0, &["א", "ב"]), "א וב");
        assert_eq!(fmt("en", 2, 2, &["1", "2", "3"]), "1 2 3");
        assert_eq!(fmt("de", 0, 1, &["a", "b", "c", "d"]), "a, b, c und d");
        assert_eq!(fmt("en_150", 0, 0, &["a", "b", "c"]), "a, b and c");
        assert_eq!(fmt("ja", 1, 1, &["a", "b", "c"]), "a、b、またはc");
        assert_eq!(fmt("zh_Hant_HK", 0, 0, &["a", "b"]), "a及b");
    }

    #[test]
    fn patterns_compile_as_simple_formatter() {
        let p = Pattern::compile("{1} y '{'{0}").unwrap();
        assert_eq!(String::from_utf16(&p.text).unwrap(), " y {");
        assert_eq!(p.offsets, [4, 0]);
        assert!(Pattern::compile("{0}").is_err());
        assert!(Pattern::compile("{0} {2}").is_err());
    }
}
