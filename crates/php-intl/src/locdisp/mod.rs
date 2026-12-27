// Derived from ICU 74.2 icu4c/source/common/locdispnames.cpp
// (_getStringOrCopyKey, _getDisplayNameForComponent, uloc_getDisplay*),
// common/locresdata.cpp (uloc_getTableStringWithFallback), common/locid.cpp
// (Locale::createCanonical, KNOWN_CANONICALIZED, AliasReplacer's language
// replacement) and common/ustring.cpp (u_terminateUChars).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (C) 1997-2012, International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (C) 1998-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's locale display names (`uloc_getDisplayName`, `...Language`,
//! `...Script`, `...Country`, `...Variant`, `...Keyword`,
//! `...KeywordValue`) over ICU 74.2's `lang`, `region` and `curr` data.
//!
//! The functions keep ICU's buffer contract: they fill `dest` (its length
//! is the capacity) and return the full length, with
//! `U_BUFFER_OVERFLOW_ERROR` or `U_STRING_NOT_TERMINATED_WARNING` as ICU
//! sets them, because what `uloc_getDisplayName()` and
//! `uloc_getDisplayScript()` produce depends on the capacity.

pub mod resbund;

use std::sync::OnceLock;

use crate::error::UErrorCode;
use resbund::{Opened, Res, Tree};

/// Decompresses a build-time deflate-compressed UTF-8 table once into a
/// `'static str` (only invoked inside `OnceLock` on first access).
pub(crate) fn inflate_static(compressed: &[u8]) -> &'static str {
    use std::io::Read;
    let mut dec = flate2::read::DeflateDecoder::new(compressed);
    let mut out = String::new();
    dec.read_to_string(&mut out)
        .expect("built-in intl data is valid deflate UTF-8");
    Box::leak(out.into_boxed_str())
}

pub(crate) fn lang() -> &'static Tree {
    static T: OnceLock<Tree> = OnceLock::new();
    T.get_or_init(|| Tree::new(inflate_static(include_bytes!(concat!(env!("OUT_DIR"), "/lang.deflate")))))
}

pub(crate) fn region() -> &'static Tree {
    static T: OnceLock<Tree> = OnceLock::new();
    T.get_or_init(|| Tree::new(inflate_static(include_bytes!(concat!(env!("OUT_DIR"), "/region.deflate")))))
}

/// ICU's `curr` bundles: `Currencies` and `Currencies%narrow`.
pub(crate) fn curr() -> &'static Tree {
    static T: OnceLock<Tree> = OnceLock::new();
    T.get_or_init(|| Tree::new(inflate_static(include_bytes!(concat!(env!("OUT_DIR"), "/curr.deflate")))))
}

/// ICU's locale bundles' `NumberElements`, and `numberingSystems`.
pub(crate) fn num() -> &'static Tree {
    static T: OnceLock<Tree> = OnceLock::new();
    T.get_or_init(|| Tree::new(inflate_static(include_bytes!(concat!(env!("OUT_DIR"), "/num.deflate")))))
}

/// `uloc_getDefault()`.
pub(crate) fn default_locale() -> String {
    crate::sys::loc::get_default()
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn len_i32(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

fn idx(n: i32) -> usize {
    usize::try_from(n).unwrap_or(0)
}

/// `u_terminateUChars()`.
fn terminate(dest: &mut [u16], length: i32, status: &mut UErrorCode) -> i32 {
    if status.is_success() && length >= 0 {
        match length.cmp(&len_i32(dest.len())) {
            std::cmp::Ordering::Less => {
                dest[idx(length)] = 0;
                if *status == UErrorCode::STRING_NOT_TERMINATED_WARNING {
                    *status = UErrorCode::ZERO;
                }
            }
            std::cmp::Ordering::Equal => *status = UErrorCode::STRING_NOT_TERMINATED_WARNING,
            std::cmp::Ordering::Greater => *status = UErrorCode::BUFFER_OVERFLOW_ERROR,
        }
    }
    length
}

/// Copies what fits of `src` into `dest`.
fn copy_units(dest: &mut [u16], src: &[u16]) {
    let n = src.len().min(dest.len());
    dest[..n].copy_from_slice(&src[..n]);
}

/// `u_charsToUChars()`: each byte as a code unit.
fn chars_to_uchars(b: &[u8]) -> Vec<u16> {
    b.iter().map(|&c| u16::from(c)).collect()
}

/// `uprv_strtol(s, nullptr, 10)`.
fn strtol(s: &[u8]) -> i64 {
    let mut i = 0;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    let neg = match s.get(i) {
        Some(b'-') => {
            i += 1;
            true
        }
        Some(b'+') => {
            i += 1;
            false
        }
        _ => false,
    };
    let mut v: i64 = 0;
    while let Some(c) = s.get(i).filter(|c| c.is_ascii_digit()) {
        v = v.saturating_mul(10).saturating_add(i64::from(c - b'0'));
        i += 1;
    }
    if neg {
        -v
    } else {
        v
    }
}

/// Locale IDs `Locale::init(..., canonicalize)` takes as they are.
const KNOWN_CANONICALIZED: &[&str] = &[
    "c",
    "af",
    "af_ZA",
    "am",
    "am_ET",
    "ar",
    "ar_001",
    "as",
    "as_IN",
    "az",
    "az_AZ",
    "be",
    "be_BY",
    "bg",
    "bg_BG",
    "bn",
    "bn_IN",
    "bs",
    "bs_BA",
    "ca",
    "ca_ES",
    "cs",
    "cs_CZ",
    "cy",
    "cy_GB",
    "da",
    "da_DK",
    "de",
    "de_DE",
    "el",
    "el_GR",
    "en",
    "en_GB",
    "en_US",
    "es",
    "es_419",
    "es_ES",
    "et",
    "et_EE",
    "eu",
    "eu_ES",
    "fa",
    "fa_IR",
    "fi",
    "fi_FI",
    "fil",
    "fil_PH",
    "fr",
    "fr_FR",
    "ga",
    "ga_IE",
    "gl",
    "gl_ES",
    "gu",
    "gu_IN",
    "he",
    "he_IL",
    "hi",
    "hi_IN",
    "hr",
    "hr_HR",
    "hu",
    "hu_HU",
    "hy",
    "hy_AM",
    "id",
    "id_ID",
    "is",
    "is_IS",
    "it",
    "it_IT",
    "ja",
    "ja_JP",
    "jv",
    "jv_ID",
    "ka",
    "ka_GE",
    "kk",
    "kk_KZ",
    "km",
    "km_KH",
    "kn",
    "kn_IN",
    "ko",
    "ko_KR",
    "ky",
    "ky_KG",
    "lo",
    "lo_LA",
    "lt",
    "lt_LT",
    "lv",
    "lv_LV",
    "mk",
    "mk_MK",
    "ml",
    "ml_IN",
    "mn",
    "mn_MN",
    "mr",
    "mr_IN",
    "ms",
    "ms_MY",
    "my",
    "my_MM",
    "nb",
    "nb_NO",
    "ne",
    "ne_NP",
    "nl",
    "nl_NL",
    "no",
    "or",
    "or_IN",
    "pa",
    "pa_IN",
    "pl",
    "pl_PL",
    "ps",
    "ps_AF",
    "pt",
    "pt_BR",
    "pt_PT",
    "ro",
    "ro_RO",
    "ru",
    "ru_RU",
    "sd",
    "sd_IN",
    "si",
    "si_LK",
    "sk",
    "sk_SK",
    "sl",
    "sl_SI",
    "so",
    "so_SO",
    "sq",
    "sq_AL",
    "sr",
    "sr_Cyrl_RS",
    "sr_Latn",
    "sr_RS",
    "sv",
    "sv_SE",
    "sw",
    "sw_TZ",
    "ta",
    "ta_IN",
    "te",
    "te_IN",
    "th",
    "th_TH",
    "tk",
    "tk_TM",
    "tr",
    "tr_TR",
    "uk",
    "uk_UA",
    "ur",
    "ur_PK",
    "uz",
    "uz_UZ",
    "vi",
    "vi_VN",
    "yue",
    "yue_Hant",
    "yue_Hant_HK",
    "yue_HK",
    "zh",
    "zh_CN",
    "zh_Hans",
    "zh_Hans_CN",
    "zh_Hant",
    "zh_Hant_TW",
    "zh_TW",
    "zu",
    "zu_ZA",
];

/// metadata's `alias/language` entries for a bare language.
fn language_alias(language: &[u8]) -> Option<&'static str> {
    static T: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
    let t = T.get_or_init(|| {
        include_str!("alias.txt")
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .collect()
    });
    t.binary_search_by(|(k, _)| k.as_bytes().cmp(language))
        .ok()
        .map(|i| t[i].1)
}

/// `Locale::createCanonical(key).getName()` for a language subtag: the
/// canonicalized ID, with a deprecated or overlong language replaced as
/// metadata's `languageAlias` says ("" for a bogus locale).
fn create_canonical_name(key: &[u8]) -> Vec<u8> {
    let Ok(full) = crate::uloc::canonicalize(key) else {
        return Vec::new();
    };
    let Some((name, _)) = crate::uloc::locale_init(&full) else {
        return Vec::new();
    };
    if KNOWN_CANONICALIZED
        .iter()
        .any(|k| k.as_bytes() == name.as_slice())
    {
        return name;
    }
    // AliasReplacer: a bare language is matched by its `lang` key alone;
    // no replacement of a bare key leads to a further rule.
    if !name.is_empty() && !name.contains(&b'_') && !name.contains(&b'@') {
        if let Some(rep) = language_alias(&name) {
            return crate::uloc::locale_init(rep.as_bytes()).map_or_else(Vec::new, |(n, _)| n);
        }
    }
    name
}

/// `uloc_getTableStringWithFallback(path, locale, tableKey, subTableKey,
/// itemKey)`.
fn table_string_with_fallback(
    tree: &'static Tree,
    locale: &[u8],
    table_key: &str,
    sub_table_key: Option<&str>,
    item_key: &str,
    status: &mut UErrorCode,
) -> Option<&'static str> {
    let default = default_locale();
    let mut rb: Opened = match resbund::open(tree, locale, &default) {
        Ok(o) => o,
        Err(e) => {
            *status = e;
            return None;
        }
    };
    let mut error = rb.status;
    if error == UErrorCode::USING_DEFAULT_WARNING
        || (error == UErrorCode::USING_FALLBACK_WARNING
            && *status != UErrorCode::USING_DEFAULT_WARNING)
    {
        *status = error;
    }
    let mut item = None;
    loop {
        let top = rb.top();
        let mut table: Option<Res> = rb.by_key_with_fallback(Some(&top), table_key, &mut error);
        if let Some(sub) = sub_table_key {
            if let Some(t) = rb.by_key_with_fallback(table.as_ref(), sub, &mut error) {
                table = Some(t);
            }
        }
        if error.is_success() {
            item = rb.string_by_key_with_fallback(table.as_ref(), item_key, &mut error);
            if error.is_failure() {
                *status = error;
                error = UErrorCode::ZERO;
                // May be a deprecated code.
                let replacement = match table_key {
                    "Countries" => Some(crate::uloc::current_country_id(item_key)),
                    "Languages" => Some(crate::uloc::current_language_id(item_key)),
                    _ => None,
                };
                if let Some(rep) = replacement.filter(|r| r.as_ptr() != item_key.as_ptr()) {
                    item = rb.string_by_key_with_fallback(table.as_ref(), rep, &mut error);
                    if error.is_success() {
                        *status = error;
                        break;
                    }
                }
            } else {
                break;
            }
        }
        if error.is_failure() {
            // Still can't figure it out: try the "Fallback" item.
            *status = error;
            error = UErrorCode::ZERO;
            let fallback = rb.string_by_key_with_fallback(table.as_ref(), "Fallback", &mut error);
            if error.is_failure() {
                *status = error;
                break;
            }
            let explicit_fallback = fallback.unwrap_or("").to_owned();
            // Guard against recursive fallback.
            if explicit_fallback.as_bytes() == locale {
                *status = UErrorCode::INTERNAL_PROGRAM_ERROR;
                break;
            }
            match resbund::open(tree, explicit_fallback.as_bytes(), &default) {
                Ok(o) => {
                    error = o.status;
                    rb = o;
                }
                Err(e) => {
                    *status = e;
                    break;
                }
            }
        } else {
            break;
        }
    }
    item
}

/// `_getStringOrCopyKey(path, locale, tableKey, subTableKey, itemKey,
/// substitute)`, with `itemKey` given.
#[allow(clippy::too_many_arguments)]
fn string_or_copy_key(
    tree: &'static Tree,
    locale: &[u8],
    table_key: &str,
    sub_table_key: Option<&str>,
    item_key: &[u8],
    substitute: &[u8],
    dest: &mut [u16],
    status: &mut UErrorCode,
) -> i32 {
    let mut s = None;
    let is_language_code = table_key.starts_with("Languages");
    // A language code should not be a number.
    if is_language_code && strtol(item_key) != 0 {
        *status = UErrorCode::MISSING_RESOURCE_ERROR;
    } else {
        let key = lossy(item_key);
        s = table_string_with_fallback(tree, locale, table_key, sub_table_key, &key, status);
        if status.is_failure() && is_language_code {
            // Convert the code to its canonical form and try again (ICU-20870).
            *status = UErrorCode::ZERO;
            let canon = lossy(&create_canonical_name(item_key));
            s = table_string_with_fallback(tree, locale, table_key, sub_table_key, &canon, status);
        }
    }
    let length = if status.is_success() {
        let u: Vec<u16> = s.unwrap_or("").encode_utf16().collect();
        copy_units(dest, &u);
        len_i32(u.len())
    } else {
        // No string from a resource bundle: convert the substitute.
        copy_units(dest, &chars_to_uchars(substitute));
        *status = UErrorCode::USING_DEFAULT_WARNING;
        len_i32(substitute.len())
    };
    terminate(dest, length, status)
}

/// Which `uloc_get*` getter `_getDisplayNameForComponent()` runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Getter {
    Language,
    Script,
    Country,
    Variant,
}

/// `_getDisplayNameForComponent(locale, displayLocale, getter, tag)`.
fn display_name_for_component(
    locale: &[u8],
    display_locale: &[u8],
    dest: &mut [u16],
    getter: Getter,
    tag: &str,
    status: &mut UErrorCode,
) -> i32 {
    // ULOC_FULLNAME_CAPACITY * 4.
    const BUFFER: usize = 157 * 4;
    if status.is_failure() {
        return 0;
    }
    let mut value = match getter {
        Getter::Language => Ok(crate::uloc::language(locale)),
        Getter::Script => Ok(crate::uloc::script(locale)),
        Getter::Country => Ok(crate::uloc::country(locale)),
        Getter::Variant => crate::uloc::variant(locale),
    }
    .ok()
    .filter(|v| v.len() < BUFFER);
    let Some(value) = value.as_mut() else {
        *status = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
        return 0;
    };
    if value.is_empty() {
        // For the display name, an empty language is the unknown language
        // (ICU-20273).
        if getter == Getter::Language {
            *value = b"und".to_vec();
        } else {
            return terminate(dest, 0, status);
        }
    }
    let tree = if tag == "Countries" { region() } else { lang() };
    string_or_copy_key(tree, display_locale, tag, None, value, value, dest, status)
}

/// `uloc_getDisplayLanguage()`.
pub fn display_language(
    locale: &[u8],
    display_locale: &[u8],
    dest: &mut [u16],
    status: &mut UErrorCode,
) -> i32 {
    display_name_for_component(
        locale,
        display_locale,
        dest,
        Getter::Language,
        "Languages",
        status,
    )
}

/// `uloc_getDisplayScript()`: the stand-alone name, else the `Scripts`
/// one.
pub fn display_script(
    locale: &[u8],
    display_locale: &[u8],
    dest: &mut [u16],
    status: &mut UErrorCode,
) -> i32 {
    let mut err = UErrorCode::ZERO;
    let res = display_name_for_component(
        locale,
        display_locale,
        dest,
        Getter::Script,
        "Scripts%stand-alone",
        &mut err,
    );
    if dest.is_empty() && err == UErrorCode::BUFFER_OVERFLOW_ERROR {
        // For preflight, return the max of the value and the fallback.
        let fallback_res = display_name_for_component(
            locale,
            display_locale,
            dest,
            Getter::Script,
            "Scripts",
            status,
        );
        return fallback_res.max(res);
    }
    if err == UErrorCode::USING_DEFAULT_WARNING {
        display_name_for_component(
            locale,
            display_locale,
            dest,
            Getter::Script,
            "Scripts",
            status,
        )
    } else {
        *status = err;
        res
    }
}

/// `uloc_getDisplayScriptInContext()`.
fn display_script_in_context(
    locale: &[u8],
    display_locale: &[u8],
    dest: &mut [u16],
    status: &mut UErrorCode,
) -> i32 {
    display_name_for_component(
        locale,
        display_locale,
        dest,
        Getter::Script,
        "Scripts",
        status,
    )
}

/// `uloc_getDisplayCountry()`.
pub fn display_country(
    locale: &[u8],
    display_locale: &[u8],
    dest: &mut [u16],
    status: &mut UErrorCode,
) -> i32 {
    display_name_for_component(
        locale,
        display_locale,
        dest,
        Getter::Country,
        "Countries",
        status,
    )
}

/// `uloc_getDisplayVariant()`.
pub fn display_variant(
    locale: &[u8],
    display_locale: &[u8],
    dest: &mut [u16],
    status: &mut UErrorCode,
) -> i32 {
    display_name_for_component(
        locale,
        display_locale,
        dest,
        Getter::Variant,
        "Variants",
        status,
    )
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// `u_strstr()`.
fn find_units(hay: &[u16], needle: &[u16]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The sub-buffer at `p` of capacity `cap` (none when `cap` is 0).
fn at(dest: &mut [u16], p: i32, cap: i32) -> &mut [u16] {
    if cap <= 0 {
        &mut []
    } else {
        &mut dest[idx(p)..idx(p + cap)]
    }
}

/// `uloc_getDisplayName()`.
#[allow(clippy::too_many_lines)]
pub fn display_name(
    locale: &[u8],
    display_locale: &[u8],
    dest: &mut [u16],
    status: &mut UErrorCode,
) -> i32 {
    const SUB_LEN: i32 = 3;
    const DEFAULT_PAT_LEN: i32 = 9;
    if status.is_failure() {
        return 0;
    }
    let dest_capacity = len_i32(dest.len());
    let arg0: Vec<u16> = utf16("{0}");
    let arg1: Vec<u16> = utf16("{1}");
    let default_pattern = utf16("{0} ({1})");

    let (sep_found, pat_found) = {
        match resbund::open(lang(), display_locale, &default_locale()) {
            Ok(o) => {
                let mut st = o.status;
                let top = o.top();
                let dsp = o.by_key_with_fallback(Some(&top), "localeDisplayPattern", &mut st);
                let sep = o.string_by_key_with_fallback(dsp.as_ref(), "separator", &mut st);
                let pat = o.string_by_key_with_fallback(dsp.as_ref(), "pattern", &mut st);
                (sep, pat)
            }
            Err(_) => (None, None),
        }
    };
    // If we couldn't find any data, then use the defaults.
    let separator_full = match sep_found.filter(|s| !s.is_empty()) {
        Some(s) => utf16(s),
        None => utf16("{0}, {1}"),
    };
    let separator: Vec<u16> = {
        let p0 = find_units(&separator_full, &arg0);
        let p1 = find_units(&separator_full, &arg1);
        match (p0, p1) {
            (Some(p0), Some(p1)) if p1 >= p0 => separator_full[p0 + 3..p1].to_vec(),
            _ => {
                *status = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
                return 0;
            }
        }
    };
    let sep_len = len_i32(separator.len());

    let mut pattern = pat_found.map(utf16).unwrap_or_default();
    let mut pat_len = len_i32(pattern.len());
    let mut sub0_pos;
    let sub1_pos;
    let mut langi = 0;
    let mut format_open_paren = 0x0028; // (
    let mut format_replace_open_paren = 0x005B; // [
    let mut format_close_paren = 0x0029; // )
    let mut format_replace_close_paren = 0x005D; // ]
    if pat_len == 0 || (pat_len == DEFAULT_PAT_LEN && pattern == default_pattern) {
        pattern = default_pattern;
        pat_len = DEFAULT_PAT_LEN;
        sub0_pos = 0;
        sub1_pos = 5;
    } else {
        let (Some(p0), Some(p1)) = (find_units(&pattern, &arg0), find_units(&pattern, &arg1))
        else {
            *status = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
            return 0;
        };
        sub0_pos = len_i32(p0);
        let mut s1 = len_i32(p1);
        if s1 < sub0_pos {
            // A very odd pattern.
            std::mem::swap(&mut sub0_pos, &mut s1);
            langi = 1;
        }
        sub1_pos = s1;
        if pattern.contains(&0xFF08) {
            format_open_paren = 0xFF08; // fullwidth (
            format_replace_open_paren = 0xFF3B; // fullwidth [
            format_close_paren = 0xFF09; // fullwidth )
            format_replace_close_paren = 0xFF3D; // fullwidth ]
        }
    }

    let mut have_lang = true;
    let mut have_rest = true;
    let mut retry = false;
    let mut length;
    let mut passes = 0;
    loop {
        passes += 1;
        let mut p: i32 = 0;
        let mut pat_pos: i32 = 0;
        let mut lang_len: i32 = 0;
        let mut lang_pos: i32 = 0;
        let mut rest_len: i32 = 0;
        let mut rest_pos: i32 = 0;
        let mut kenum: Option<std::vec::IntoIter<Vec<u8>>> = None;

        // Prefix of pattern, extremely likely to be empty.
        if sub0_pos != 0 {
            if dest_capacity >= sub0_pos {
                while pat_pos < sub0_pos {
                    dest[idx(p)] = pattern[idx(pat_pos)];
                    p += 1;
                    pat_pos += 1;
                }
            } else {
                pat_pos = sub0_pos;
            }
            length = sub0_pos;
        } else {
            length = 0;
        }

        let mut subi = 0;
        let mut resti = 0;
        while subi < 2 {
            let mut subdone = false;
            let mut cap = dest_capacity - length;
            if cap <= 0 {
                cap = 0;
            } else {
                p = length;
            }
            if subi == langi {
                if have_lang {
                    lang_pos = length;
                    lang_len = display_language(locale, display_locale, at(dest, p, cap), status);
                    length += lang_len;
                    have_lang = lang_len > 0;
                }
                subdone = true;
            } else if !have_rest {
                subdone = true;
            } else {
                let mut len: i32;
                let r = resti;
                resti += 1;
                match r {
                    0 => {
                        rest_pos = length;
                        len = display_script_in_context(
                            locale,
                            display_locale,
                            at(dest, p, cap),
                            status,
                        );
                    }
                    1 => len = display_country(locale, display_locale, at(dest, p, cap), status),
                    2 => len = display_variant(locale, display_locale, at(dest, p, cap), status),
                    _ => {
                        if r == 3 {
                            kenum = open_keywords(locale, status).map(Vec::into_iter);
                        }
                        let kw = if status.is_failure() {
                            None
                        } else {
                            kenum.as_mut().and_then(Iterator::next)
                        };
                        if let Some(kw) = kw {
                            len = display_keyword(&kw, display_locale, at(dest, p, cap), status);
                            if len != 0 {
                                if len < cap {
                                    dest[idx(p + len)] = 0x3d; // '=', assume we'll need it
                                }
                                len += 1;
                                // Adjust for the call to get the keyword.
                                cap -= len;
                                if cap <= 0 {
                                    cap = 0;
                                } else {
                                    p += len;
                                }
                            }
                            // Reset for the call below.
                            if *status == UErrorCode::BUFFER_OVERFLOW_ERROR {
                                *status = UErrorCode::ZERO;
                            }
                            let vlen = display_keyword_value(
                                locale,
                                &kw,
                                display_locale,
                                at(dest, p, cap),
                                status,
                            );
                            if len != 0 {
                                if vlen == 0 {
                                    len -= 1; // remove the unneeded '='
                                }
                                // Restore cap and p to what they were at the start.
                                cap = dest_capacity - length;
                                if cap <= 0 {
                                    cap = 0;
                                } else {
                                    p = length;
                                }
                            }
                            len += vlen; // total added for key + '=' + value
                        } else {
                            len = 0; // mark that we didn't add a component
                            subdone = true;
                        }
                    }
                }

                if len > 0 {
                    // We added a component: add the separator and write it
                    // if there's room.
                    if len + sep_len <= cap {
                        let plimit = p + len;
                        while p < plimit {
                            let c = &mut dest[idx(p)];
                            if *c == format_open_paren {
                                *c = format_replace_open_paren;
                            } else if *c == format_close_paren {
                                *c = format_replace_close_paren;
                            }
                            p += 1;
                        }
                        for &u in &separator {
                            dest[idx(p)] = u;
                            p += 1;
                        }
                    }
                    length += len + sep_len;
                } else if subdone {
                    // Remove the separator if we added it.
                    if length != rest_pos {
                        length -= sep_len;
                    }
                    rest_len = length - rest_pos;
                    have_rest = rest_len > 0;
                }
            }

            if *status == UErrorCode::BUFFER_OVERFLOW_ERROR {
                *status = UErrorCode::ZERO;
            }

            if subdone {
                if have_lang && have_rest {
                    // Append the internal portion of the pattern the first
                    // time, or its last portion the second time.
                    pat_pos += SUB_LEN;
                    let padding = (if subi == 0 { sub1_pos } else { pat_len }) - pat_pos;
                    if length + padding <= dest_capacity {
                        p = length;
                        for _ in 0..padding {
                            dest[idx(p)] = pattern[idx(pat_pos)];
                            p += 1;
                            pat_pos += 1;
                        }
                    } else {
                        pat_pos += padding;
                    }
                    length += padding;
                } else if subi == 0 {
                    // Don't have the first component: reset for the second.
                    sub0_pos = 0;
                    length = 0;
                } else if length > 0 {
                    // The true length is the length of just the component we got.
                    length = if have_lang { lang_len } else { rest_len };
                    if !dest.is_empty() && sub0_pos != 0 {
                        if sub0_pos + length <= dest_capacity {
                            // First component not at the start of the result,
                            // but the full component is in the buffer.
                            let from = idx(if have_lang { lang_pos } else { rest_pos });
                            dest.copy_within(from..from + idx(length), 0);
                        } else {
                            // Would have fit, but didn't because of the pattern
                            // prefix.
                            sub0_pos = 0;
                            retry = true;
                        }
                    }
                }
                subi += 1;
            }
        }
        // ICU leaves `retry` set; its second pass has no prefix to retry for.
        if !retry || passes > 1 {
            break;
        }
    }
    terminate(dest, length, status)
}

/// `uloc_openKeywords()` as `uloc_getDisplayName()` reads it: `None` for
/// no enumeration (an error is left in `status`).
fn open_keywords(locale: &[u8], status: &mut UErrorCode) -> Option<Vec<Vec<u8>>> {
    match crate::uloc::open_keywords(locale) {
        Ok(v) => v,
        Err(e) => {
            *status = e;
            None
        }
    }
}

/// `uloc_getDisplayKeyword()`.
pub fn display_keyword(
    keyword: &[u8],
    display_locale: &[u8],
    dest: &mut [u16],
    status: &mut UErrorCode,
) -> i32 {
    if status.is_failure() {
        return 0;
    }
    string_or_copy_key(
        lang(),
        display_locale,
        "Keys",
        None,
        keyword,
        keyword,
        dest,
        status,
    )
}

/// `uloc_getDisplayKeywordValue()`.
pub fn display_keyword_value(
    locale: &[u8],
    keyword: &[u8],
    display_locale: &[u8],
    dest: &mut [u16],
    status: &mut UErrorCode,
) -> i32 {
    if status.is_failure() {
        return 0;
    }
    let (keyword_value, st) = crate::uloc::keyword_value_sink(locale, keyword);
    if st.is_failure() {
        *status = st;
    }
    let dest_capacity = dest.len();
    // The currency keyword's display name is in the curr tree.
    if keyword.eq_ignore_ascii_case(b"currency") {
        let mut disp_name = None;
        if status.is_success() {
            match resbund::open(curr(), display_locale, &default_locale()) {
                Ok(o) => {
                    if o.status != UErrorCode::ZERO {
                        *status = o.status;
                    }
                    let top = o.top();
                    let currencies = o.by_key(Some(&top), "Currencies", status);
                    let currency =
                        o.by_key_with_fallback(currencies.as_ref(), &lossy(&keyword_value), status);
                    disp_name = resbund::string_by_index(currency.as_ref(), 1, status);
                }
                Err(e) => *status = e,
            }
        }
        if status.is_failure() {
            if *status == UErrorCode::MISSING_RESOURCE_ERROR {
                // Write the value over if nothing is available.
                *status = UErrorCode::USING_DEFAULT_WARNING;
            } else {
                return 0;
            }
        }
        let units = match disp_name {
            Some(d) => utf16(d),
            None => chars_to_uchars(&keyword_value),
        };
        if units.len() <= dest_capacity {
            copy_units(dest, &units);
            return terminate(dest, len_i32(units.len()), status);
        }
        *status = UErrorCode::BUFFER_OVERFLOW_ERROR;
        return len_i32(units.len());
    }
    string_or_copy_key(
        lang(),
        display_locale,
        "Types",
        Some(lossy(keyword).as_str()),
        &keyword_value,
        &keyword_value,
        dest,
        status,
    )
}

/// Runs an ICU display function as php-src master's
/// `locale_icu_ustring()` does: a pre-flight with no buffer, then one call
/// with a buffer of exactly the length it reported.  ICU's results depend
/// on that capacity, as ICU4C 74.2 shows: `uloc_getDisplayScript("sr_Latn",
/// "zh")` keeps the code `Latn` (its stand-alone fallback ends exactly at
/// the capacity, which clears the warning that would pick `拉丁文`), and
/// `uloc_getDisplayName()` leaves the brackets of its last component
/// unreplaced; PHP 8.5's larger first buffer gives `拉丁文` and `[RDC]`.
pub fn preflighted(
    mut f: impl FnMut(&mut [u16], &mut UErrorCode) -> i32,
) -> Result<Vec<u16>, UErrorCode> {
    let mut status = UErrorCode::ZERO;
    let len = f(&mut [], &mut status);
    if status != UErrorCode::BUFFER_OVERFLOW_ERROR {
        return if status.is_success() {
            Ok(Vec::new())
        } else {
            Err(status)
        };
    }
    status = UErrorCode::ZERO;
    let mut buf = vec![0u16; idx(len)];
    let len = f(&mut buf, &mut status);
    if status.is_failure() {
        return Err(status);
    }
    buf.truncate(idx(len));
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(f: fn(&[u8], &[u8], &mut [u16], &mut UErrorCode) -> i32, l: &str, d: &str) -> String {
        let v = preflighted(|b, st| f(l.as_bytes(), d.as_bytes(), b, st)).unwrap();
        String::from_utf16(&v).unwrap()
    }

    // Expected values from php8.5 (ICU 74.2).
    #[test]
    fn components() {
        assert_eq!(name(display_language, "de_DE", "en"), "German");
        assert_eq!(name(display_language, "de_DE", "fr"), "allemand");
        assert_eq!(name(display_language, "aar", "en"), "Afar");
        assert_eq!(name(display_language, "123", "en"), "123");
        assert_eq!(name(display_language, "_DE", "en"), "Unknown language");
        assert_eq!(name(display_script, "zh_Hans", "en"), "Simplified Han");
        assert_eq!(name(display_country, "de_CD", "en"), "Congo - Kinshasa");
        assert_eq!(name(display_country, "de_XX", "en"), "XX");
        assert_eq!(name(display_variant, "de_DE_POSIX", "en"), "Computer");
    }

    #[test]
    fn names() {
        assert_eq!(
            name(display_name, "zh_Hans_CN", "en"),
            "Chinese (Simplified, China)"
        );
        assert_eq!(
            name(display_name, "de_CD", "en"),
            "German (Congo - Kinshasa)"
        );
        assert_eq!(
            name(display_name, "de_Latn_CD_POSIX@currency=EUR;calendar=buddhist", "de"),
            "Deutsch (Lateinisch, Kongo-Kinshasa, Posix, Kalender=Buddhistischer Kalender, Währung=Euro)"
        );
    }
}
