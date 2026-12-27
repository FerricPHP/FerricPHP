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

/// `chopLocale()`: drop the last `_` subtag.
fn chop(name: &str) -> Option<String> {
    name.rfind('_').map(|i| name[..i].to_owned())
}

/// `getParentLocaleID()`: the next locale ID to try after `name`, which
/// has no bundle (`orig` is the ID first asked for).  `None`: fall back
/// to root.
#[must_use]
pub fn parent_locale_id(name: &str, orig: &str, default_root: bool) -> Option<String> {
    // `hasVariant()`: `uloc_getVariant()` finds one.
    let has_variant = crate::uloc::variant(name.as_bytes()).is_ok_and(|v| !v.is_empty());
    if name.is_empty() || name.ends_with('_') || has_variant {
        return chop(name);
    }
    let (lang, script, region) = crate::uloc::parent_subtags(name.as_bytes());
    let lossy = |v: &[u8]| String::from_utf8_lossy(v).into_owned();
    let (lang, script, region) = (lossy(&lang), lossy(&script), lossy(&region));
    if default_root {
        if let Some(parent) = lookup(PARENT_LOCALE, name) {
            return Some(parent.to_owned());
        }
    }
    if !script.is_empty() && !region.is_empty() {
        Some(if default_script(&lang, &region) == script {
            format!("{lang}_{region}")
        } else {
            format!("{lang}_{script}")
        })
    } else if !region.is_empty() {
        // ICU reads the original ID's script from its start
        // (`ulocimp_getScript(origName, nullptr)`).
        let orig_script = crate::uloc::leading_script(orig.as_bytes());
        Some(if orig_script.is_empty() {
            format!("{lang}_{}", default_script(&lang, &region))
        } else {
            format!("{lang}_{}", lossy(&orig_script))
        })
    } else if !script.is_empty() {
        (!default_root || default_script(&lang, "") == script).then_some(lang)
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
