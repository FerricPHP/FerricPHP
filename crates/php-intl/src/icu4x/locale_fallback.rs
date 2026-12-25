// Derived from ICU 74.2 icu4c/source/common/uresbund.cpp (getDefaultScript,
// getParentLocaleID, chopLocale, findFirstExisting).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's resource bundle fallback: which locale ID `ures_open()` tries
//! after one that has no bundle.  ICU 74 drops a region for the default
//! script of the language and region (`zh_TW` → `zh_Hant`), a default
//! script for the bare language, and, for `URES_OPEN_LOCALE_DEFAULT_ROOT`
//! only, follows CLDR's parent locales first.

use super::locale_fallback_data::{DEFAULT_SCRIPT, PARENT_LOCALE};

fn lookup(t: &'static [(&'static str, &'static str)], k: &str) -> Option<&'static str> {
    t.binary_search_by(|(key, _)| key.as_bytes().cmp(k.as_bytes()))
        .ok()
        .map(|i| t[i].1)
}

/// `getDefaultScript()`: the script of `language_region`, else of
/// `language`, else `Latn`.
#[must_use]
pub fn default_script(language: &str, region: &str) -> &'static str {
    let by_region = if region.is_empty() {
        None
    } else {
        lookup(DEFAULT_SCRIPT, &format!("{language}_{region}"))
    };
    by_region
        .or_else(|| lookup(DEFAULT_SCRIPT, language))
        .unwrap_or("Latn")
}

/// The language, script and region of a base name, as
/// `ulocimp_getLanguage`, `ulocimp_getScript` and `ulocimp_getCountry`
/// read them, and whether a variant follows.
struct Parts<'a> {
    language: &'a str,
    script: &'a str,
    region: &'a str,
    variant: bool,
}

fn is_script(s: &str) -> bool {
    s.len() == 4 && s.bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_region(s: &str) -> bool {
    (s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic()))
        || (s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()))
}

fn parts(name: &str) -> Parts<'_> {
    let mut it = name.split('_');
    let language = it.next().unwrap_or("");
    let rest: Vec<&str> = it.collect();
    let mut i = 0;
    let script = match rest.first() {
        Some(s) if is_script(s) => {
            i = 1;
            *s
        }
        _ => "",
    };
    let region = match rest.get(i) {
        Some(s) if is_region(s) => {
            i += 1;
            *s
        }
        _ => "",
    };
    // `uloc_getVariant()`: anything after the region, or a subtag that
    // is neither script nor region (`de__PHONEBOOK`, `en_POSIX`).
    let variant = rest[i..].iter().any(|s| !s.is_empty()) || rest.len() > i + 1;
    Parts {
        language,
        script,
        region,
        variant,
    }
}

/// `chopLocale()`: drop the last `_` subtag.
fn chop(name: &str) -> Option<String> {
    name.rfind('_').map(|i| name[..i].to_owned())
}

/// `getParentLocaleID()`: the next locale ID to try after `name`, which
/// has no bundle (`orig` is the ID first asked for).  `None`: fall back
/// to root.
#[must_use]
pub fn parent_locale_id(name: &str, orig: &str, default_root: bool) -> Option<String> {
    let p = parts(name);
    if name.is_empty() || name.ends_with('_') || p.variant {
        return chop(name);
    }
    if default_root {
        if let Some(parent) = lookup(PARENT_LOCALE, name) {
            return Some(parent.to_owned());
        }
    }
    let lang = p.language;
    if !p.script.is_empty() && !p.region.is_empty() {
        Some(if default_script(lang, p.region) == p.script {
            format!("{lang}_{}", p.region)
        } else {
            format!("{lang}_{}", p.script)
        })
    } else if !p.region.is_empty() {
        // ICU reads the original ID's script from its start, so it is
        // only ever found when the ID begins with four letters.
        let orig_script = orig.split('_').next().filter(|s| is_script(s)).map(|s| {
            let mut t = s.to_ascii_lowercase();
            t[..1].make_ascii_uppercase();
            t
        });
        Some(match orig_script {
            Some(s) => format!("{lang}_{s}"),
            None => format!("{lang}_{}", default_script(lang, p.region)),
        })
    } else if !p.script.is_empty() {
        (!default_root || default_script(lang, "") == p.script).then(|| lang.to_owned())
    } else {
        None
    }
}

/// `findFirstExisting()` for `URES_OPEN_LOCALE_ROOT` (`ures_openNoDefault`):
/// the first locale ID from `name` for which `exists` holds, else `None`
/// (root).
pub fn first_existing(name: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let mut cur = name.to_owned();
    loop {
        if cur == "root" || cur.is_empty() {
            return None;
        }
        if exists(&cur) {
            return Some(cur);
        }
        match parent_locale_id(&cur, name, false) {
            Some(p) if p.is_empty() || p == "und" => return None,
            Some(p) => cur = p,
            None => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parents_follow_icu74() {
        assert_eq!(default_script("zh", "TW"), "Hant");
        assert_eq!(default_script("zh", ""), "Hans");
        assert_eq!(default_script("ja", "JP"), "Jpan");
        assert_eq!(default_script("de", "DE"), "Latn");
        assert_eq!(
            parent_locale_id("zh_TW", "zh_TW", false).as_deref(),
            Some("zh_Hant")
        );
        assert_eq!(
            parent_locale_id("zh_Hant_TW", "zh_Hant_TW", false).as_deref(),
            Some("zh_TW")
        );
        assert_eq!(
            parent_locale_id("zh_Hans_TW", "zh_Hans_TW", false).as_deref(),
            Some("zh_Hans")
        );
        assert_eq!(
            parent_locale_id("en_Latn_US", "en_Latn_US", false).as_deref(),
            Some("en_US")
        );
        assert_eq!(
            parent_locale_id("ja_Latn", "ja_Latn", false).as_deref(),
            Some("ja")
        );
        assert_eq!(parent_locale_id("ja_Latn", "ja_Latn", true), None);
        assert_eq!(
            parent_locale_id("es_MX", "es_MX", true).as_deref(),
            Some("es_419")
        );
        assert_eq!(
            parent_locale_id("es_MX", "es_MX", false).as_deref(),
            Some("es_Latn")
        );
        assert_eq!(
            parent_locale_id("de__PHONEBOOK", "de__PHONEBOOK", false).as_deref(),
            Some("de_")
        );
        assert_eq!(
            parent_locale_id("de_", "de__PHONEBOOK", false).as_deref(),
            Some("de")
        );
        assert_eq!(
            parent_locale_id("en_US_POSIX", "en_US_POSIX", false).as_deref(),
            Some("en_US")
        );
        assert_eq!(parent_locale_id("de", "de", false), None);
    }
}
