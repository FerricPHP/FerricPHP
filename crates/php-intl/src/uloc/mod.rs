// Derived from ICU 74.2 icu4c/source/common/uloc.cpp (the locale ID
// parser: ulocimp_getLanguage/Script/Country, _getVariant, _canonicalize,
// ulocimp_getKeywords, ulocimp_getKeywordValue, uloc_setKeywordValue,
// uloc_openKeywords, ulocimp_getParent, uloc_getISO3Language/Country),
// common/locid.cpp (Locale::init), common/bytestream.cpp
// (CheckedArrayByteSink) and common/ustring.cpp (u_terminateChars).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved. (uloc.cpp, locid.cpp; ustring.cpp: 1998-2016)
//   Copyright (C) 2009-2011, International Business Machines Corporation and
//   others. All Rights Reserved. Copyright 2007 Google Inc. All Rights
//   Reserved. (bytestream.cpp)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's `uloc_*` locale ID parsing in Rust: the field getters, `getName`,
//! `getBaseName` and `canonicalize`, keywords, `getParent` and the ISO
//! tables, the default locale (`default.rs`), likely subtags and
//! `uloc_isRightToLeft` (`likely.rs`), `uscript_getCode` (`uscript.rs`) and
//! `uloc_acceptLanguageFromHTTP` (`locmatch.rs`).
//! IDs with a BCP 47 extension go through `ulocimp_forLanguageTag` first
//! (`langtag.rs`, with the extension keys and types of `keytype.rs`), as
//! `uloc.cpp` sends them.
//!
//! The functions take the bytes before the first NUL, as the C functions
//! see a `char *`, and return the bytes ICU would append to its sink.

mod default;
mod keytype;
mod keytype_data;
mod langtag;
mod likely;
mod likely_data;
mod locmatch;
mod locmatch_data;
mod tables;
mod uscript;

pub use default::default_locale;
pub use keytype::{to_legacy_key, to_legacy_type};
pub use langtag::for_language_tag;
pub use likely::{add_likely_subtags, is_right_to_left, minimize_subtags, script_is_right_to_left};
pub use locmatch::accept_language_from_http;

/// `uloc_getAvailable()` over `uloc_countAvailable()`, which is also
/// `ures_openAvailableLocales(NULL)` and `Calendar::getAvailableLocales()`:
/// the installed locales of ICU 74.2's locales tree, in key order.
pub fn installed_locales() -> &'static [&'static str] {
    locmatch_data::INSTALLED_LOCALES
}
pub use uscript::script_codes;

use crate::error::UErrorCode;
use tables::{
    CANONICALIZE_MAP, COUNTRIES, COUNTRIES_3, DEPRECATED_COUNTRIES, DEPRECATED_LANGUAGES,
    LANGUAGES, LANGUAGES_3, REPLACEMENT_COUNTRIES, REPLACEMENT_LANGUAGES,
};

/// `ULOC_KEYWORD_BUFFER_LEN`.
const KEYWORD_BUFFER_LEN: usize = 25;
/// `ULOC_MAX_NO_KEYWORDS`.
const MAX_NO_KEYWORDS: usize = 25;
/// `ULOC_KEYWORDS_CAPACITY`.
const KEYWORDS_CAPACITY: usize = 96;
/// `ULOC_LANG_CAPACITY`.
const LANG_CAPACITY: usize = 12;

/// `_ULOC_CANONICALIZE`.
const CANONICALIZE: u32 = 0x1;
/// `_ULOC_STRIP_KEYWORDS`.
const STRIP_KEYWORDS: u32 = 0x2;

/// The bytes a `char *` holds: those before the first NUL.
fn head(s: &[u8]) -> &[u8] {
    s.iter().position(|&b| b == 0).map_or(s, |n| &s[..n])
}

/// `s[i]`, or the terminating NUL past the end.
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// `strchr(s + from, c)` as an index into `s`.
fn find(s: &[u8], from: usize, c: u8) -> Option<usize> {
    s.get(from..)?
        .iter()
        .position(|&b| b == c)
        .map(|n| from + n)
}

/// `_isIDSeparator`.
fn is_sep(c: u8) -> bool {
    c == b'_' || c == b'-'
}

/// `_isTerminator`: the dot of the POSIX form ends a field too.
fn is_term(c: u8) -> bool {
    c == 0 || c == b'.' || c == b'@'
}

/// `UPRV_ISALPHANUM`.
fn is_alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

/// `UPRV_OK_VALUE_PUNCTUATION`: allowed in legacy key values.
fn ok_value_punct(c: u8) -> bool {
    matches!(c, b'_' | b'-' | b'+' | b'/')
}

/// `_findIndex`: the position of `key` in the two `nullptr`-terminated
/// parts of `list`.
fn find_index(list: &[Option<&str>], key: &[u8]) -> Option<usize> {
    let mut nulls = 0;
    for (i, e) in list.iter().enumerate() {
        match e {
            Some(e) if e.as_bytes() == key => return Some(i),
            Some(_) => {}
            None => {
                nulls += 1;
                if nulls == 2 {
                    break;
                }
            }
        }
    }
    None
}

/// The entry of `list` at `i` as bytes.
fn entry(list: &[Option<&'static str>], i: usize) -> &'static [u8] {
    list.get(i)
        .copied()
        .flatten()
        .unwrap_or_default()
        .as_bytes()
}

/// `getShortestSubtagLength`: the last subtag counts only when it is the
/// whole ID.
fn shortest_subtag_length(id: &[u8]) -> usize {
    let mut length = id.len();
    let mut tmp = 0;
    let mut reset = true;
    for &c in id {
        if is_sep(c) {
            if tmp != 0 && tmp < length {
                length = tmp;
            }
            reset = true;
        } else {
            if reset {
                tmp = 0;
                reset = false;
            }
            tmp += 1;
        }
    }
    length
}

/// `_hasBCP47Extension`.
pub(crate) fn has_bcp47_extension(id: &[u8]) -> bool {
    !id.contains(&b'@') && shortest_subtag_length(id) == 1
}

/// `ulocimp_forLanguageTag(id, -1, sink, nullptr, status)`: the ID to
/// parse from then on (`id` itself when the result is empty).
fn from_language_tag(id: &[u8]) -> Result<Vec<u8>, UErrorCode> {
    let (v, _, st) = for_language_tag(head(id));
    if st.is_failure() {
        return Err(st);
    }
    Ok(if v.is_empty() { id.to_vec() } else { v })
}

/// The ID that `uloc_getVariant`, `uloc_openKeywords` and
/// `ulocimp_getKeywordValue` parse: a BCP 47 one converted first.
fn parsed_id(id: &[u8]) -> Result<Vec<u8>, UErrorCode> {
    if has_bcp47_extension(id) {
        from_language_tag(id)
    } else {
        Ok(id.to_vec())
    }
}

/// `ulocimp_getLanguage(id + pos, &end)`.
fn get_language(id: &[u8], pos: usize) -> (Vec<u8>, usize) {
    let mut p = pos;
    let rest = &id[pos.min(id.len())..];
    if rest.eq_ignore_ascii_case(b"root") {
        p += 4;
    } else if rest.len() >= 3
        && rest[..3].eq_ignore_ascii_case(b"und")
        && matches!(at(id, p + 3), 0 | b'-' | b'_' | b'@')
    {
        p += 3;
    }
    let mut result = Vec::new();
    // `_isIDPrefix`: an `i-` or `x-` prefix is copied.
    if matches!(at(id, p), b'x' | b'X' | b'i' | b'I') && is_sep(at(id, p + 1)) {
        result.push(at(id, p).to_ascii_lowercase());
        result.push(b'-');
        p += 2;
    }
    while !is_term(at(id, p)) && !is_sep(at(id, p)) {
        result.push(at(id, p).to_ascii_lowercase());
        p += 1;
    }
    if result.len() == 3 {
        if let Some(i) = find_index(LANGUAGES_3, &result) {
            result = entry(LANGUAGES, i).to_vec();
        }
    }
    (result, p)
}

/// `ulocimp_getScript(id + pos, &end)`: exactly four letters.
fn get_script(id: &[u8], pos: usize) -> (Vec<u8>, usize) {
    let mut n = 0;
    while !is_term(at(id, pos + n))
        && !is_sep(at(id, pos + n))
        && at(id, pos + n).is_ascii_alphabetic()
    {
        n += 1;
    }
    if n != 4 {
        return (Vec::new(), pos);
    }
    let mut result = Vec::with_capacity(4);
    result.push(at(id, pos).to_ascii_uppercase());
    result.extend(id[pos + 1..pos + 4].iter().map(u8::to_ascii_lowercase));
    (result, pos + 4)
}

/// `ulocimp_getCountry(id + pos, &end)`: two or three characters.
fn get_country(id: &[u8], pos: usize) -> (Vec<u8>, usize) {
    let mut n = 0;
    while !is_term(at(id, pos + n)) && !is_sep(at(id, pos + n)) {
        n += 1;
    }
    if n != 2 && n != 3 {
        return (Vec::new(), pos);
    }
    let mut result: Vec<u8> = id[pos..pos + n]
        .iter()
        .map(u8::to_ascii_uppercase)
        .collect();
    if n == 3 {
        if let Some(i) = find_index(COUNTRIES_3, &result) {
            result = entry(COUNTRIES, i).to_vec();
        }
    }
    (result, pos + n)
}

/// `_getVariant(id + pos, prev, sink, need_separator)`.
fn get_variant(id: &[u8], pos: usize, prev: u8, out: &mut Vec<u8>, mut need_separator: bool) {
    let mut has_variant = false;
    let mut p = pos;
    if is_sep(prev) {
        while !is_term(at(id, p)) {
            if need_separator {
                out.push(b'_');
                need_separator = false;
            }
            let c = at(id, p).to_ascii_uppercase();
            out.push(if c == b'-' { b'_' } else { c });
            has_variant = true;
            p += 1;
        }
    }
    if has_variant {
        return;
    }
    if prev != b'@' {
        match find(id, p, b'@') {
            Some(i) => p = i + 1,
            None => return,
        }
    }
    while !is_term(at(id, p)) {
        if need_separator {
            out.push(b'_');
            need_separator = false;
        }
        let c = at(id, p).to_ascii_uppercase();
        out.push(if c == b'-' || c == b',' { b'_' } else { c });
        p += 1;
    }
}

/// `ulocimp_getKeywords(s, '@', sink, values_too)`: the keywords sorted,
/// trimmed, lowercased and without duplicates, `k=v;k=v` with values or
/// NUL-terminated keys without.
fn get_keywords(s: &[u8], out: &mut Vec<u8>, values_too: bool) -> Result<(), UErrorCode> {
    struct Keyword<'a> {
        key: Vec<u8>,
        value: &'a [u8],
    }
    let mut list: Vec<Keyword> = Vec::new();
    let mut pos = Some(0usize);
    while let Some(mut p) = pos {
        while at(s, p) == b' ' {
            p += 1;
        }
        if at(s, p) == 0 {
            break;
        }
        if list.len() == MAX_NO_KEYWORDS {
            return Err(UErrorCode::INTERNAL_PROGRAM_ERROR);
        }
        let equal = find(s, p, b'=');
        let semicolon = find(s, p, b';');
        let Some(mut equal) = equal.filter(|&e| semicolon.is_none_or(|sc| sc >= e)) else {
            return Err(UErrorCode::INVALID_FORMAT_ERROR);
        };
        if equal - p >= KEYWORD_BUFFER_LEN {
            return Err(UErrorCode::INTERNAL_PROGRAM_ERROR);
        }
        let key: Vec<u8> = s[p..equal]
            .iter()
            .filter(|&&c| c != b' ')
            .map(u8::to_ascii_lowercase)
            .collect();
        if key.is_empty() {
            return Err(UErrorCode::INVALID_FORMAT_ERROR);
        }
        equal += 1;
        while at(s, equal) == b' ' {
            equal += 1;
        }
        if at(s, equal) == 0 || Some(equal) == semicolon {
            return Err(UErrorCode::INVALID_FORMAT_ERROR);
        }
        let end = semicolon.unwrap_or(s.len());
        let mut tail = end;
        while tail > equal && s[tail - 1] == b' ' {
            tail -= 1;
        }
        let value = &s[equal..tail];
        pos = semicolon.map(|sc| sc + 1);
        if !list.iter().any(|k| k.key == key) {
            list.push(Keyword { key, value });
        }
    }
    list.sort_by(|a, b| a.key.cmp(&b.key));
    let n = list.len();
    for (i, k) in list.iter().enumerate() {
        out.extend_from_slice(&k.key);
        if values_too {
            out.push(b'=');
            out.extend_from_slice(k.value);
            if i + 1 < n {
                out.push(b';');
            }
        } else {
            out.push(0);
        }
    }
    Ok(())
}

/// `_canonicalize(id, sink, options)`.
#[allow(clippy::too_many_lines)] // one C function, kept whole to follow it
fn canonicalize_with(id: &[u8], options: u32) -> Result<Vec<u8>, UErrorCode> {
    let id = head(id);
    let s = if has_bcp47_extension(id) {
        let mut hyphens = id.to_vec();
        // Underscores become hyphens unless the extension is at the start.
        if id.contains(&b'_') && at(id, 1) != b'-' && at(id, 1) != b'_' {
            for c in &mut hyphens {
                if *c == b'_' {
                    *c = b'-';
                }
            }
        }
        from_language_tag(&hyphens)?
    } else {
        id.to_vec()
    };
    let s = &s[..];
    let mut field_count = 0;
    let mut script_size = 0;
    let mut variant_size = 0;
    let (mut tag, mut p) = get_language(s, 0);
    if tag.len() == 9 && s.starts_with(b"i-default") {
        tag = crate::sys::loc::get_default().into_bytes();
    } else if is_sep(at(s, p)) {
        field_count += 1;
        tag.push(b'_');
        let (script, script_end) = get_script(s, p + 1);
        tag.extend_from_slice(&script);
        script_size = script.len();
        if script_size > 0 {
            p = script_end;
            field_count += 1;
            if is_sep(at(s, p)) {
                tag.push(b'_');
            }
        }
        if is_sep(at(s, p)) {
            let (country, country_end) = get_country(s, p + 1);
            tag.extend_from_slice(&country);
            if !country.is_empty() {
                p = country_end;
            }
            if is_sep(at(s, p)) {
                if !is_sep(at(s, p + 1)) {
                    field_count += 1;
                    tag.push(b'_');
                }
                let before = tag.len();
                get_variant(s, p + 1, at(s, p), &mut tag, false);
                variant_size = tag.len() - before;
                if variant_size > 0 {
                    p += variant_size + 1;
                }
            }
        }
    }
    // A POSIX charset, `mr.utf8`.
    if options & CANONICALIZE == 0 && at(s, p) == b'.' {
        while !matches!(at(s, p), 0 | b'@') {
            tag.push(at(s, p));
            p += 1;
        }
    }
    let keywords_start = find(s, p, b'@');
    let (assign, separator) = match keywords_start {
        Some(k) => (find(s, k, b'='), find(s, k, b';')),
        None => (None, None),
    };
    // A POSIX variant, `mr@FOO`.
    if options & CANONICALIZE == 0 && assign.is_none() {
        if let Some(k) = keywords_start {
            tag.extend_from_slice(&s[k..]);
        }
    }
    if options & CANONICALIZE != 0 {
        if let (Some(k), None) = (keywords_start, assign) {
            if field_count < 2 || (field_count < 3 && script_size > 0) {
                loop {
                    tag.push(b'_');
                    field_count += 1;
                    if field_count >= 2 {
                        break;
                    }
                }
            }
            get_variant(s, k + 1, b'@', &mut tag, variant_size > 0);
        }
        if let Some(&(from, to)) = CANONICALIZE_MAP
            .iter()
            .find(|(from, _)| from.as_bytes() == &tag[..])
        {
            if !(from.is_empty() && keywords_start.is_some()) {
                tag = to.as_bytes().to_vec();
            }
        }
    }
    if options & STRIP_KEYWORDS == 0 {
        if let (Some(k), Some(a)) = (keywords_start, assign) {
            if separator.is_none_or(|sc| sc > a) {
                tag.push(b'@');
                get_keywords(&s[k + 1..], &mut tag, true)?;
            }
        }
    }
    Ok(tag)
}

/// `ulocimp_getName`.
pub fn name(id: &[u8]) -> Result<Vec<u8>, UErrorCode> {
    canonicalize_with(id, 0)
}

/// `ulocimp_getBaseName`.
pub fn base_name(id: &[u8]) -> Result<Vec<u8>, UErrorCode> {
    canonicalize_with(id, STRIP_KEYWORDS)
}

/// `ulocimp_canonicalize`.
pub fn canonicalize(id: &[u8]) -> Result<Vec<u8>, UErrorCode> {
    canonicalize_with(id, CANONICALIZE)
}

/// `uloc_getLanguage`.
pub fn language(id: &[u8]) -> Vec<u8> {
    get_language(head(id), 0).0
}

/// `uloc_getScript`.
pub fn script(id: &[u8]) -> Vec<u8> {
    let id = head(id);
    let (_, p) = get_language(id, 0);
    if is_sep(at(id, p)) {
        get_script(id, p + 1).0
    } else {
        Vec::new()
    }
}

/// `uloc_getCountry`.
pub fn country(id: &[u8]) -> Vec<u8> {
    let id = head(id);
    let (_, mut p) = get_language(id, 0);
    if is_sep(at(id, p)) {
        let (_, script_end) = get_script(id, p + 1);
        if script_end != p + 1 {
            p = script_end;
        }
        if is_sep(at(id, p)) {
            return get_country(id, p + 1).0;
        }
    }
    Vec::new()
}

/// `uloc_getVariant`.
pub fn variant(id: &[u8]) -> Result<Vec<u8>, UErrorCode> {
    let s = parsed_id(head(id))?;
    let s = &s[..];
    let mut out = Vec::new();
    let (_, mut p) = get_language(s, 0);
    if is_sep(at(s, p)) {
        let (_, script_end) = get_script(s, p + 1);
        if script_end != p + 1 {
            p = script_end;
        }
        if is_sep(at(s, p)) {
            let (_, country_end) = get_country(s, p + 1);
            if country_end != p + 1 {
                p = country_end;
            }
            if is_sep(at(s, p)) {
                // Without a country, skip a second separator.
                if p != country_end && is_sep(at(s, p + 1)) {
                    p += 1;
                }
                get_variant(s, p + 1, at(s, p), &mut out, false);
            }
        }
    }
    Ok(out)
}

/// `ulocimp_getParent`: up to the last underscore, without a leading `und`.
pub fn parent(id: &[u8]) -> Vec<u8> {
    let id = head(id);
    let i = id.iter().rposition(|&c| c == b'_').unwrap_or(0);
    if i == 0 {
        return Vec::new();
    }
    if id.len() >= 4 && id[..4].eq_ignore_ascii_case(b"und_") {
        return id[3..i].to_vec();
    }
    id[..i].to_vec()
}

/// The language, script and region as uresbund.cpp's `getParentLocaleID`
/// reads them: `ulocimp_getLanguage`, then `ulocimp_getScript` and
/// `ulocimp_getCountry`, each after one skipped `_`.
pub fn parent_subtags(name: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let name = head(name);
    let (language, mut p) = get_language(name, 0);
    if at(name, p) == b'_' {
        p += 1;
    }
    let (script, mut p) = get_script(name, p);
    if at(name, p) == b'_' {
        p += 1;
    }
    let (region, _) = get_country(name, p);
    (language, script, region)
}

/// `ulocimp_getScript(id, nullptr)`: a script at the very start of `id`.
pub fn leading_script(id: &[u8]) -> Vec<u8> {
    get_script(head(id), 0).0
}

/// The fields of an `icu::Locale` that `Locale::init` sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleParts {
    /// `getName()`.
    pub full: Vec<u8>,
    /// `getLanguage()`.
    pub language: Vec<u8>,
    /// `getScript()`.
    pub script: Vec<u8>,
    /// `getCountry()`.
    pub country: Vec<u8>,
    /// `getVariant()`: the base name from the first variant on.
    pub variant: Vec<u8>,
}

/// `icu::Locale(id)`, that is `Locale::init(id, false)` of ICU 74.2
/// common/locid.cpp (with `initBaseName`), or `None` for a bogus locale
/// (`uloc_getName` fails, or the language field does not fit
/// `ULOC_LANG_CAPACITY`).
pub fn locale_parts(id: &[u8]) -> Option<LocaleParts> {
    let full = name(id).ok()?;
    let length = full.len();
    let at_sign = find(&full, 0, b'@');
    // `field[5]`: up to four `_`-separated fields before the `@`.
    let mut field = [0usize; 5];
    let mut field_len = [0usize; 5];
    let mut idx = 1;
    while idx < field.len() - 1 {
        let Some(sep) = find(&full, field[idx - 1], b'_') else {
            break;
        };
        if at_sign.is_some_and(|a| sep >= a) {
            break;
        }
        field[idx] = sep + 1;
        field_len[idx - 1] = sep - field[idx - 1];
        idx += 1;
    }
    // The last field's `@foo` or `.foo` POSIX cruft is not counted.
    let last = field[idx - 1];
    field_len[idx - 1] = match (find(&full, last, b'@'), find(&full, last, b'.')) {
        (Some(a), Some(d)) => a.min(d) - last,
        (Some(e), None) | (None, Some(e)) => e - last,
        (None, None) => length - last,
    };
    if field_len[0] >= LANG_CAPACITY {
        return None;
    }
    let slice = |k: usize| full[field[k]..field[k] + field_len[k]].to_vec();
    let language = slice(0);
    let mut variant_field = 1;
    let mut script = Vec::new();
    if field_len[1] == 4
        && full[field[1]..field[1] + 4]
            .iter()
            .all(u8::is_ascii_alphabetic)
    {
        script = slice(1);
        variant_field += 1;
    }
    let mut country = Vec::new();
    if field_len[variant_field] == 2 || field_len[variant_field] == 3 {
        country = slice(variant_field);
        variant_field += 1;
    } else if field_len[variant_field] == 0 {
        // A script or country empty but a variant next (`en__POSIX`).
        variant_field += 1;
    }
    let mut variant_begin = length;
    if field_len[variant_field] > 0 {
        variant_begin = field[variant_field];
    }
    // `initBaseName`: the full name before keywords.
    let mut base_len = length;
    if let (Some(a), Some(e)) = (at_sign, find(&full, 0, b'=')) {
        if a < e {
            base_len = a;
            variant_begin = variant_begin.min(base_len);
        }
    }
    let variant = full[variant_begin..base_len].to_vec();
    Some(LocaleParts {
        full,
        language,
        script,
        country,
        variant,
    })
}

/// `icu::Locale(id)`: the full name and the language field, or `None`
/// for a bogus locale (see [`locale_parts`]).
pub fn locale_init(id: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    locale_parts(id).map(|p| (p.full, p.language))
}

/// `icu::Locale(id).getISO3Language()`: of the full name, empty for a
/// bogus locale.
pub fn locale_iso3_language(id: &[u8]) -> &'static str {
    locale_init(id).map_or("", |(full, _)| iso3_language(&full))
}

/// `locale_canonKeywordName`: lowercase ASCII letters and digits, at most
/// 24 of them.
fn canon_keyword_name(name: &[u8]) -> Result<Vec<u8>, UErrorCode> {
    let mut out = Vec::with_capacity(name.len());
    for &c in name {
        if !is_alnum(c) {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        if out.len() >= KEYWORD_BUFFER_LEN - 1 {
            return Err(UErrorCode::INTERNAL_PROGRAM_ERROR);
        }
        out.push(c.to_ascii_lowercase());
    }
    if out.is_empty() {
        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    Ok(out)
}

/// One `key=value` entry of a keyword list starting after the `@` or `;`
/// at `start`, as `ulocimp_getKeywordValue` and `uloc_setKeywordValue`
/// read it: the canonical key, the trimmed value's range and the next `;`.
struct Entry {
    key: Vec<u8>,
    value: (usize, usize),
    next: Option<usize>,
}

/// Reads the entry after `start`; `check_value` makes an empty value an
/// error before the key is compared (`uloc_setKeywordValue` does that).
fn read_entry(s: &[u8], start: usize, check_value: bool) -> Result<Entry, UErrorCode> {
    let mut p = start + 1;
    let Some(equal) = find(s, p, b'=') else {
        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    };
    while at(s, p) == b' ' {
        p += 1;
    }
    let mut tail = equal;
    while tail > p && s[tail - 1] == b' ' {
        tail -= 1;
    }
    if p == tail {
        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    let mut key = Vec::new();
    for &c in &s[p..tail] {
        if !is_alnum(c) {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        if key.len() >= KEYWORD_BUFFER_LEN - 1 {
            return Err(UErrorCode::INTERNAL_PROGRAM_ERROR);
        }
        key.push(c.to_ascii_lowercase());
    }
    let next = find(s, equal, b';');
    let mut v = equal + 1;
    while at(s, v) == b' ' {
        v += 1;
    }
    let mut vtail = next.unwrap_or(s.len());
    while vtail > v && s[vtail - 1] == b' ' {
        vtail -= 1;
    }
    if check_value && v == vtail {
        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    Ok(Entry {
        key,
        value: (v, vtail),
        next,
    })
}

/// `ulocimp_getKeywordValue`: empty when the keyword is absent.
pub fn keyword_value(id: &[u8], keyword: &[u8]) -> Result<Vec<u8>, UErrorCode> {
    let (value, status) = keyword_value_sink(id, keyword);
    if status.is_failure() {
        Err(status)
    } else {
        Ok(value)
    }
}

/// `ulocimp_getKeywordValue` into a sink: what it appended, and the status.
/// ICU appends the value byte by byte as it checks it, so a value with a
/// bad byte leaves the bytes before it behind its error.
pub fn keyword_value_sink(id: &[u8], keyword: &[u8]) -> (Vec<u8>, UErrorCode) {
    let keyword = head(keyword);
    if keyword.is_empty() {
        return (Vec::new(), UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    let name = match canon_keyword_name(keyword) {
        Ok(n) => n,
        Err(e) => return (Vec::new(), e),
    };
    let id = head(id);
    // A failed conversion leaves the ID, which has no `@`: nothing is found,
    // and the error stays.
    let s = if has_bcp47_extension(id) {
        match from_language_tag(id) {
            Ok(s) => s,
            Err(e) => return (Vec::new(), e),
        }
    } else {
        id.to_vec()
    };
    let mut start = find(&s, 0, b'@');
    while let Some(k) = start {
        let e = match read_entry(&s, k, false) {
            Ok(e) => e,
            Err(err) => return (Vec::new(), err),
        };
        if e.key == name {
            let (v, vtail) = e.value;
            if v == vtail {
                return (Vec::new(), UErrorCode::ILLEGAL_ARGUMENT_ERROR);
            }
            let value = &s[v..vtail];
            return match value
                .iter()
                .position(|&c| !is_alnum(c) && !ok_value_punct(c))
            {
                Some(bad) => (value[..bad].to_vec(), UErrorCode::ILLEGAL_ARGUMENT_ERROR),
                None => (value.to_vec(), UErrorCode::ZERO),
            };
        }
        start = e.next;
    }
    (Vec::new(), UErrorCode::ZERO)
}

/// `uloc_setKeywordValue(keyword, value, buffer, capacity)` on the locale ID
/// in `buf` (without its NUL): returns ICU's length and status, and updates
/// `buf` as ICU updates the buffer (it is left alone on an error).
pub fn set_keyword_value(
    keyword: &[u8],
    value: Option<&[u8]>,
    buf: &mut Vec<u8>,
    capacity: usize,
) -> (i32, UErrorCode) {
    let len32 = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
    let keyword = head(keyword);
    if keyword.is_empty() || capacity <= 1 {
        return (0, UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    let cut = head(buf).len();
    buf.truncate(cut);
    let buf_len = buf.len();
    if capacity < buf_len {
        return (0, UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    let name = match canon_keyword_name(keyword) {
        Ok(n) => n,
        Err(e) => return (0, e),
    };
    let mut val = Vec::new();
    for &c in head(value.unwrap_or_default()) {
        if !is_alnum(c) && !ok_value_punct(c) {
            return (0, UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        if val.len() >= KEYWORDS_CAPACITY {
            return (0, UErrorCode::INTERNAL_PROGRAM_ERROR);
        }
        val.push(c);
    }
    let at_sign = find(buf, 0, b'@');
    if at_sign.is_none_or(|a| a + 1 == buf_len) {
        if val.is_empty() {
            return (len32(buf_len), UErrorCode::ZERO);
        }
        let mut need = buf_len + 1 + name.len() + 1 + val.len();
        if at_sign.is_some() {
            need -= 1;
        }
        if need >= capacity {
            return (len32(need), UErrorCode::BUFFER_OVERFLOW_ERROR);
        }
        buf.truncate(at_sign.unwrap_or(buf_len));
        buf.push(b'@');
        buf.extend_from_slice(&name);
        buf.push(b'=');
        buf.extend_from_slice(&val);
        return (len32(need), UErrorCode::ZERO);
    }
    let Some(at_sign) = at_sign else {
        return (len32(buf_len), UErrorCode::ZERO);
    };
    let mut updated = Vec::new();
    let mut handled = false;
    let mut prefix = b'@';
    let push = |updated: &mut Vec<u8>, prefix: &mut u8, k: &[u8], v: &[u8]| {
        updated.push(*prefix);
        *prefix = b';';
        updated.extend_from_slice(k);
        updated.push(b'=');
        updated.extend_from_slice(v);
    };
    let mut start = Some(at_sign);
    while let Some(k) = start {
        let e = match read_entry(buf, k, true) {
            Ok(e) => e,
            Err(err) => return (0, err),
        };
        let (v, vtail) = e.value;
        match name.cmp(&e.key) {
            std::cmp::Ordering::Equal => {
                if !val.is_empty() {
                    push(&mut updated, &mut prefix, &name, &val);
                }
                handled = true;
            }
            ord => {
                if ord == std::cmp::Ordering::Less && !val.is_empty() && !handled {
                    push(&mut updated, &mut prefix, &name, &val);
                    handled = true;
                }
                push(&mut updated, &mut prefix, &e.key, &buf[v..vtail]);
            }
        }
        if e.next.is_none() && !val.is_empty() && !handled {
            push(&mut updated, &mut prefix, &name, &val);
            handled = true;
        }
        start = e.next;
    }
    if !handled {
        return (len32(buf_len), UErrorCode::ZERO);
    }
    let need = at_sign;
    if updated.len() >= capacity - need {
        return (
            len32(need + updated.len()),
            UErrorCode::BUFFER_OVERFLOW_ERROR,
        );
    }
    buf.truncate(at_sign);
    buf.extend_from_slice(&updated);
    (len32(buf.len()), UErrorCode::ZERO)
}

/// `uloc_openKeywords`: the sorted keyword names, `None` where ICU returns
/// no enumeration (no `@`, or an error, which the caller does not see).
pub fn keywords(id: &[u8]) -> Option<Vec<Vec<u8>>> {
    open_keywords(id).ok().flatten()
}

/// `uloc_openKeywords` with its status: `Ok(None)` for no `@`.
pub fn open_keywords(id: &[u8]) -> Result<Option<Vec<Vec<u8>>>, UErrorCode> {
    let s = parsed_id(head(id))?;
    let s = &s[..];
    let (_, mut p) = get_language(s, 0);
    if is_sep(at(s, p)) {
        let (_, script_end) = get_script(s, p + 1);
        if script_end != p + 1 {
            p = script_end;
        }
        if is_sep(at(s, p)) {
            p = get_country(s, p + 1).1;
        }
    }
    let Some(k) = find(s, p, b'@') else {
        return Ok(None);
    };
    let mut list = Vec::new();
    get_keywords(&s[k + 1..], &mut list, false)?;
    Ok(Some(
        list.split(|&c| c == 0)
            .filter(|k| !k.is_empty())
            .map(<[u8]>::to_vec)
            .collect(),
    ))
}

/// `uloc_getISO3Language`: empty when the language has no entry.
pub fn iso3_language(id: &[u8]) -> &'static str {
    let lang = language(id);
    if lang.len() >= LANG_CAPACITY {
        return "";
    }
    find_index(LANGUAGES, &lang).map_or("", |i| {
        LANGUAGES_3.get(i).copied().flatten().unwrap_or_default()
    })
}

/// `uloc_getISO3Country`: empty when the country has no entry.
pub fn iso3_country(id: &[u8]) -> &'static str {
    let c = country(id);
    if c.len() >= LANG_CAPACITY {
        return "";
    }
    find_index(COUNTRIES, &c).map_or("", |i| {
        COUNTRIES_3.get(i).copied().flatten().unwrap_or_default()
    })
}

/// `uloc_getISOLanguages`: the table up to its first `nullptr`.
pub fn iso_languages() -> impl Iterator<Item = &'static str> {
    LANGUAGES.iter().map_while(|e| *e)
}

/// `uloc_getISOCountries`: the table up to its first `nullptr`.
pub fn iso_countries() -> impl Iterator<Item = &'static str> {
    COUNTRIES.iter().map_while(|e| *e)
}

/// `uloc_getCurrentLanguageID`: the replacement of a deprecated code.
pub fn current_language_id(id: &str) -> &str {
    find_index(DEPRECATED_LANGUAGES, id.as_bytes())
        .and_then(|i| REPLACEMENT_LANGUAGES.get(i).copied().flatten())
        .unwrap_or(id)
}

/// `uloc_getCurrentCountryID`: the replacement of a deprecated code.
pub fn current_country_id(id: &str) -> &str {
    find_index(DEPRECATED_COUNTRIES, id.as_bytes())
        .and_then(|i| REPLACEMENT_COUNTRIES.get(i).copied().flatten())
        .unwrap_or(id)
}

/// `CheckedArrayByteSink` then `u_terminateChars` into a buffer of
/// `capacity` bytes: the bytes that fit, ICU's length and status.
pub fn extract(value: &[u8], capacity: usize) -> (&[u8], i32, UErrorCode) {
    let n = value.len();
    let st = match n.cmp(&capacity) {
        std::cmp::Ordering::Greater => UErrorCode::BUFFER_OVERFLOW_ERROR,
        std::cmp::Ordering::Equal => UErrorCode::STRING_NOT_TERMINATED_WARNING,
        std::cmp::Ordering::Less => UErrorCode::ZERO,
    };
    (
        &value[..n.min(capacity)],
        i32::try_from(n).unwrap_or(i32::MAX),
        st,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[u8]) -> &str {
        std::str::from_utf8(v).unwrap_or("<bad utf-8>")
    }

    #[test]
    fn tables_line_up() {
        assert_eq!(LANGUAGES.len(), LANGUAGES_3.len());
        assert_eq!(COUNTRIES.len(), COUNTRIES_3.len());
        assert_eq!(iso3_language(b"en"), "eng");
        assert_eq!(iso3_language(b"ace"), "ace");
        assert_eq!(iso3_language(b"in"), "ind");
        assert_eq!(iso3_country(b"de_DE"), "DEU");
        assert_eq!(iso3_country(b"en_ZR"), "ZAR");
        assert_eq!(iso_languages().count(), 601);
        assert_eq!(iso_countries().count(), 254);
        assert_eq!(current_language_id("iw"), "he");
        assert_eq!(current_country_id("ZR"), "CD");
    }

    #[test]
    fn getters() {
        assert_eq!(s(&language(b"ENG_us")), "en");
        assert_eq!(s(&language(b"root")), "");
        assert_eq!(s(&language(b"und_US")), "");
        assert_eq!(s(&language(b"X-klingon")), "x-klingon");
        assert_eq!(s(&script(b"sr_cyrl_RS")), "Cyrl");
        assert_eq!(s(&script(b"sr_RS")), "");
        assert_eq!(s(&country(b"sr_Cyrl_srb")), "RS");
        assert_eq!(s(&country(b"en_1234")), "");
        assert_eq!(s(&variant(b"en__posix").unwrap_or_default()), "POSIX");
        assert_eq!(s(&variant(b"de_DE_1901-x").unwrap_or_default()), "1901_X");
        assert_eq!(s(&parent(b"und_Latn_US")), "_Latn");
        assert_eq!(s(&parent(b"en_US_POSIX")), "en_US");
        assert_eq!(s(&parent(b"en")), "");
    }

    #[test]
    fn names() {
        let n = |id: &[u8]| s(&name(id).unwrap_or_default()).to_owned();
        let c = |id: &[u8]| s(&canonicalize(id).unwrap_or_default()).to_owned();
        let b = |id: &[u8]| s(&base_name(id).unwrap_or_default()).to_owned();
        assert_eq!(n(b"en-us"), "en_US");
        assert_eq!(
            n(b"de@collation=phonebook;currency=EUR"),
            "de@collation=phonebook;currency=EUR"
        );
        assert_eq!(
            n(b"de@ currency = EUR ; collation=phonebook"),
            "de@collation=phonebook;currency=EUR"
        );
        assert_eq!(b(b"de_DE@collation=phonebook"), "de_DE");
        assert_eq!(n(b"en_US.utf8@euro"), "en_US.utf8@euro");
        assert_eq!(c(b"en_US.utf8@euro"), "en_US_EURO");
        assert_eq!(c(b"zh__GUOYU"), "zh");
        assert_eq!(c(b"art__LOJBAN"), "jbo");
        assert_eq!(n(b"de@collation"), "de@collation");
        assert_eq!(name(b"de@a=b;c"), Err(UErrorCode::INVALID_FORMAT_ERROR));
    }

    #[test]
    fn keywords_and_values() {
        assert_eq!(
            keywords(b"de_DE@currency=EUR;collation=phonebook"),
            Some(vec![b"collation".to_vec(), b"currency".to_vec()])
        );
        assert_eq!(keywords(b"de_DE"), None);
        assert_eq!(keywords(b"de@"), Some(Vec::new()));
        assert_eq!(keywords(b"de@collation"), None);
        assert_eq!(
            keyword_value(b"de@currency= EUR ;collation=phonebook", b"CURRENCY"),
            Ok(b"EUR".to_vec())
        );
        assert_eq!(
            keyword_value(b"de@currency=EUR", b"calendar"),
            Ok(Vec::new())
        );
        assert_eq!(
            keyword_value(b"de@currency=E UR", b"currency"),
            Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR)
        );
        let mut buf = b"de_DE@currency=EUR".to_vec();
        let (n, st) = set_keyword_value(b"collation", Some(b"phonebook"), &mut buf, 64);
        assert_eq!(
            (s(&buf), n, st),
            (
                "de_DE@collation=phonebook;currency=EUR",
                38,
                UErrorCode::ZERO
            )
        );
        let (n, st) = set_keyword_value(b"currency", None, &mut buf, 64);
        assert_eq!(
            (s(&buf), n, st),
            ("de_DE@collation=phonebook", 25, UErrorCode::ZERO)
        );
        let mut buf = b"de".to_vec();
        let (n, st) = set_keyword_value(b"a", Some(b"b"), &mut buf, 6);
        assert_eq!(
            (s(&buf), n, st),
            ("de", 6, UErrorCode::BUFFER_OVERFLOW_ERROR)
        );
    }

    #[test]
    fn locale_objects() {
        let li = |id: &[u8]| locale_init(id).map(|(f, l)| (s(&f).to_owned(), s(&l).to_owned()));
        assert_eq!(li(b"en_US"), Some(("en_US".into(), "en".into())));
        assert_eq!(
            li(b"x-klingon@a=b"),
            Some(("x-klingon@a=b".into(), "x-klingon".into()))
        );
        assert_eq!(li(b"es.utf8@x"), Some(("es.utf8@x".into(), "es".into())));
        assert_eq!(
            li(b"abcdefghijk_US"),
            Some(("abcdefghijk_US".into(), "abcdefghijk".into()))
        );
        assert_eq!(li(b"abcdefghijkl_US"), None);
        assert_eq!(li(b"x-abcdefghij@a=b"), None);
        // A one-letter subtag sends the ID through `uloc_forLanguageTag`.
        assert_eq!(li(b"x-klingon"), Some(("@x=klingon".into(), String::new())));
        assert_eq!(li(b"de@a=b;c"), None);
        assert_eq!(locale_iso3_language(b"deu-Cyrl@UK_u_ca_japanese"), "deu");
        assert_eq!(locale_iso3_language(b"de@a=;b=c"), "");
        let ps = |id: &[u8]| {
            let (l, sc, r) = parent_subtags(id);
            format!("{}|{}|{}", s(&l), s(&sc), s(&r))
        };
        assert_eq!(ps(b"de_Cyrl@UK_u_ca_japanese"), "de|Cyrl|");
        assert_eq!(ps(b"zh_Hant_TW"), "zh|Hant|TW");
        assert_eq!(ps(b"en_US"), "en||US");
        assert_eq!(s(&leading_script(b"Latn_US")), "Latn");
    }

    #[test]
    fn extract_semantics() {
        assert_eq!(
            extract(b"abc", 2),
            (&b"ab"[..], 3, UErrorCode::BUFFER_OVERFLOW_ERROR)
        );
        assert_eq!(
            extract(b"abc", 3),
            (&b"abc"[..], 3, UErrorCode::STRING_NOT_TERMINATED_WARNING)
        );
        assert_eq!(extract(b"abc", 4), (&b"abc"[..], 3, UErrorCode::ZERO));
    }
}
