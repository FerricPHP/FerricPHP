// Derived from ICU 74.2 icu4c/source/common/putil.cpp
// (uprv_getPOSIXIDForCategory, uprv_getPOSIXIDForDefaultLocale,
// uprv_getDefaultLocaleID) and common/locid.cpp
// (locale_set_default_internal, Locale::getDefault).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's default locale (`uloc_getDefault()`): the POSIX locale of
//! `LC_MESSAGES` (else `LC_ALL`, `LC_MESSAGES` or `LANG` from the
//! environment), with its codeset dropped and its `@modifier` made a
//! variant, canonicalized.  ICU works it out once, the first time it is
//! asked, and so does this.

use std::sync::OnceLock;

/// `uprv_getPOSIXIDForCategory(LC_MESSAGES)`, from what `setlocale()`
/// reports and the environment.
fn posix_id(current: Option<Vec<u8>>, env: impl Fn(&str) -> Option<Vec<u8>>) -> Vec<u8> {
    let is_c = |s: &[u8]| s == b"C" || s == b"POSIX";
    let mut id = current;
    if id.as_deref().is_none_or(is_c) {
        // Maybe we got some garbage: try the environment (an empty
        // variable counts, as ICU's getenv() tests only for null).
        id = env("LC_ALL")
            .or_else(|| env("LC_MESSAGES"))
            .or_else(|| env("LANG"));
    }
    match id {
        Some(id) if !is_c(&id) => id,
        // Nothing worked: a POSIX default.
        _ => b"en_US_POSIX".to_vec(),
    }
}

/// `uprv_getPOSIXIDForDefaultLocale()`.
fn host_posix_id() -> Vec<u8> {
    posix_id(crate::sys::loc::lc_messages(), |k| {
        std::env::var_os(k).map(|v| std::os::unix::ffi::OsStrExt::as_bytes(v.as_os_str()).to_vec())
    })
}

/// `uprv_getDefaultLocaleID()`: `ll_CC.charset@modifier` → `ll_CC_modifier`.
fn corrected_id(posix_id: &[u8]) -> Vec<u8> {
    let mut corrected = posix_id.to_vec();
    if let Some(i) = corrected.iter().position(|&c| c == b'.') {
        corrected.truncate(i);
    }
    if let Some(i) = corrected.iter().position(|&c| c == b'@') {
        corrected.truncate(i);
    }
    if corrected == b"C" || corrected == b"POSIX" {
        corrected = b"en_US_POSIX".to_vec();
    }
    // The *uncorrected* ID's last `@` gives the variant.
    if let Some(at) = posix_id.iter().rposition(|&c| c == b'@') {
        let mut p = &posix_id[at + 1..];
        if p == b"nynorsk" {
            p = b"NY";
        }
        if corrected.contains(&b'_') {
            corrected.push(b'_');
        } else {
            corrected.extend_from_slice(b"__");
        }
        // Not the codeset after it.
        let end = p.iter().position(|&c| c == b'.').unwrap_or(p.len());
        corrected.extend_from_slice(&p[..end]);
    }
    corrected
}

/// `locale_set_default_internal(nullptr)`: the canonicalized ID, as a
/// `Locale` names it ("" when ICU cannot).
fn default_name(posix_id: &[u8]) -> String {
    let name = super::canonicalize(&corrected_id(posix_id))
        .ok()
        .and_then(|c| super::locale_init(&c))
        .map(|(name, _)| name)
        .unwrap_or_default();
    String::from_utf8_lossy(&name).into_owned()
}

/// `uloc_getDefault()`.
pub fn default_locale() -> &'static str {
    static D: OnceLock<String> = OnceLock::new();
    D.get_or_init(|| default_name(&host_posix_id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<Vec<u8>> + 'a {
        move |k| {
            vars.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.as_bytes().to_vec())
        }
    }

    // Expected values from php8.5 (ICU 74.2) run under each environment.
    #[test]
    fn host_ids() {
        let id = |cur: Option<&str>, vars: &[(&str, &str)]| {
            default_name(&posix_id(cur.map(|c| c.as_bytes().to_vec()), env(vars)))
        };
        assert_eq!(id(Some("C"), &[]), "en_US_POSIX");
        assert_eq!(
            id(Some("C.UTF-8"), &[("LANG", "de_DE.UTF-8")]),
            "en_US_POSIX"
        );
        assert_eq!(id(Some("C"), &[("LANG", "en_AU.UTF-8")]), "en_AU");
        assert_eq!(
            id(Some("C"), &[("LC_ALL", "sr_RS.UTF-8@latin")]),
            "sr_RS_LATIN"
        );
        assert_eq!(id(Some("C"), &[("LANG", "no_NO@nynorsk")]), "no_NO_NY");
        assert_eq!(
            id(Some("C"), &[("LC_MESSAGES", "iw_IL"), ("LANG", "de")]),
            "iw_IL"
        );
        assert_eq!(id(Some("C"), &[("LANG", "C")]), "en_US_POSIX");
        assert_eq!(id(Some("fr_FR.UTF-8"), &[("LANG", "de")]), "fr_FR");
        assert_eq!(id(Some("C"), &[("LANG", "de@euro")]), "de__EURO");
        assert_eq!(id(Some("C"), &[("LANG", "ab_CD.EF@GH.IJ")]), "ab_CD_GH");
        assert_eq!(id(Some("C"), &[("LANG", "_CD.EF@GH")]), "_CD_GH");
        assert_eq!(id(Some("C"), &[("LC_ALL", ""), ("LANG", "de")]), "");
    }
}
