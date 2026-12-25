// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `uloc_*` — locale identifiers.

#[cfg(test)]
use std::ffi::c_char;

use crate::error::UErrorCode;
use crate::ffi::{self, cstring};
use crate::locdisp;
use crate::uloc;

/// `uloc_getDefault()`.
pub fn get_default() -> String {
    uloc::default_locale().to_owned()
}

/// `setlocale(LC_MESSAGES, NULL)`: the process's message locale.
pub fn lc_messages() -> Option<Vec<u8>> {
    // SAFETY: a null locale only queries setlocale; the string it returns
    // is copied before any other locale call.
    unsafe {
        let p = libc::setlocale(libc::LC_MESSAGES, std::ptr::null());
        (!p.is_null()).then(|| std::ffi::CStr::from_ptr(p).to_bytes().to_vec())
    }
}

/// `uloc_setDefault()`.
pub fn set_default(locale: Option<&str>) -> Result<(), UErrorCode> {
    let c = locale.map(cstring);
    let mut st = UErrorCode::ZERO;
    // SAFETY: a null pointer resets to the host default; otherwise c is NUL-terminated.
    unsafe { ffi::uloc_setDefault(c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()), &mut st) };
    st.check()
}

/// `uloc_addLikelySubtags()`.
pub fn add_likely_subtags(locale: &str) -> Result<String, UErrorCode> {
    uloc::add_likely_subtags(locale.as_bytes()).map(|v| lossy(&v))
}

/// `uloc_minimizeSubtags()`.
pub fn minimize_subtags(locale: &str) -> Result<String, UErrorCode> {
    uloc::minimize_subtags(locale.as_bytes(), false).map(|v| lossy(&v))
}

fn lossy(v: &[u8]) -> String {
    String::from_utf8_lossy(v).into_owned()
}

/// `uloc_getLanguage()`.
pub fn language(locale: &str) -> Result<String, UErrorCode> {
    Ok(lossy(&uloc::language(locale.as_bytes())))
}

/// `uloc_getScript()`.
pub fn script(locale: &str) -> Result<String, UErrorCode> {
    Ok(lossy(&uloc::script(locale.as_bytes())))
}

/// `uloc_getCountry()`.
pub fn country(locale: &str) -> Result<String, UErrorCode> {
    Ok(lossy(&uloc::country(locale.as_bytes())))
}

/// `uloc_getVariant()`.
pub fn variant(locale: &str) -> Result<String, UErrorCode> {
    uloc::variant(locale.as_bytes()).map(|v| lossy(&v))
}

/// `uloc_getName()`.
pub fn name(locale: &str) -> Result<String, UErrorCode> {
    uloc::name(locale.as_bytes()).map(|v| lossy(&v))
}

/// `uloc_canonicalize()`.
pub fn canonicalize(locale: &str) -> Result<String, UErrorCode> {
    uloc::canonicalize(locale.as_bytes()).map(|v| lossy(&v))
}

/// `uloc_getBaseName()`.
pub fn base_name(locale: &str) -> Result<String, UErrorCode> {
    uloc::base_name(locale.as_bytes()).map(|v| lossy(&v))
}

/// `uloc_getParent()`.
pub fn parent(locale: &str) -> Result<String, UErrorCode> {
    Ok(lossy(&uloc::parent(locale.as_bytes())))
}

/// The getters by tag, using a fixed-size buffer like php-src does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// `uloc_getLanguage`
    Language,
    /// `uloc_getScript`
    Script,
    /// `uloc_getCountry`
    Country,
    /// `uloc_getVariant`
    Variant,
    /// `uloc_canonicalize`
    Canonicalize,
}

/// Calls the getter for `part` with a buffer of `cap` bytes, returning the
/// raw length-truncated value and the status (php-src's
/// `get_icu_value_internal` loop semantics are implemented by the caller).
pub fn get_part_raw(part: Part, locale: &str, cap: usize) -> (String, i32, UErrorCode) {
    let id = locale.as_bytes();
    let value = match part {
        Part::Language => Ok(uloc::language(id)),
        Part::Script => Ok(uloc::script(id)),
        Part::Country => Ok(uloc::country(id)),
        Part::Variant => uloc::variant(id),
        Part::Canonicalize => uloc::canonicalize(id),
    };
    match value {
        Ok(v) => {
            let (got, n, st) = uloc::extract(&v, cap);
            (lossy(got), n, st)
        }
        Err(e) => (String::new(), 0, e),
    }
}

/// `uloc_canonicalize` into a fixed buffer (php's `canonicalize_locale_string`).
pub fn canonicalize_fixed(locale: &str, cap: usize) -> (String, UErrorCode) {
    match uloc::canonicalize(locale.as_bytes()) {
        Ok(v) => {
            let (got, _, st) = uloc::extract(&v, cap);
            (lossy(got), st)
        }
        Err(e) => (String::new(), e),
    }
}

/// `uloc_getISO3Language()`.
pub fn iso3_language(locale: &str) -> String {
    uloc::iso3_language(locale.as_bytes()).to_owned()
}

/// `uloc_getISO3Country()`.
pub fn iso3_country(locale: &str) -> String {
    uloc::iso3_country(locale.as_bytes()).to_owned()
}

/// `uloc_getISOLanguages()`.
pub fn iso_languages() -> Vec<String> {
    uloc::iso_languages().map(str::to_owned).collect()
}

/// `uloc_getISOCountries()`.
pub fn iso_countries() -> Vec<String> {
    uloc::iso_countries().map(str::to_owned).collect()
}

/// `uloc_toLegacyKey()`.
pub fn to_legacy_key(keyword: &str) -> Option<String> {
    uloc::to_legacy_key(keyword.as_bytes()).map(|v| lossy(&v))
}

/// `uloc_toLegacyType()`.
pub fn to_legacy_type(legacy_key: &str, value: &str) -> Option<String> {
    uloc::to_legacy_type(legacy_key.as_bytes(), value.as_bytes()).map(|v| lossy(&v))
}

/// ICU4C's `uloc_toLegacyKey()`, the oracle of the port's tests.
#[cfg(test)]
pub fn icu4c_to_legacy_key(keyword: &str) -> Option<String> {
    let k = cstring(keyword);
    // SAFETY: k is NUL-terminated; ICU returns a static C string or NULL.
    unsafe { ffi::cstr_to_string(ffi::uloc_toLegacyKey(k.as_ptr())) }
}

/// ICU4C's `uloc_toLegacyType()`, the oracle of the port's tests.
#[cfg(test)]
pub fn icu4c_to_legacy_type(legacy_key: &str, value: &str) -> Option<String> {
    let k = cstring(legacy_key);
    let v = cstring(value);
    // SAFETY: k and v are NUL-terminated; ICU returns a static C string or NULL.
    unsafe { ffi::cstr_to_string(ffi::uloc_toLegacyType(k.as_ptr(), v.as_ptr())) }
}

/// Applies `uloc_setKeywordValue()` for each `(key, value)` pair onto `base`.
pub fn set_keywords(base: &str, keywords: &[(&str, &str)]) -> Result<String, UErrorCode> {
    let mut cap = base
        .len()
        .checked_add(2)
        .ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
    for (k, v) in keywords {
        cap = cap
            .checked_add(k.len())
            .and_then(|c| c.checked_add(v.len()))
            .and_then(|c| c.checked_add(2))
            .ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
    }
    i32::try_from(cap).map_err(|_| UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
    let mut buf = base.as_bytes().to_vec();
    for (k, v) in keywords {
        let (_, st) = uloc::set_keyword_value(k.as_bytes(), Some(v.as_bytes()), &mut buf, cap);
        st.check()?;
    }
    Ok(lossy(&buf))
}

/// `uloc_getKeywordValue()`; `Ok("")` when absent.
pub fn keyword_value(locale: &str, keyword: &str) -> Result<String, UErrorCode> {
    uloc::keyword_value(locale.as_bytes(), keyword.as_bytes()).map(|v| lossy(&v))
}

/// `uloc_setKeywordValue()` on `locale` (returns the new locale ID).
pub fn set_keyword_value(
    locale: &str,
    keyword: &str,
    value: Option<&str>,
) -> Result<String, UErrorCode> {
    let cap = locale.len() + keyword.len() + value.map_or(0, str::len) + 64;
    let mut buf = locale.as_bytes().to_vec();
    let (_, st) =
        uloc::set_keyword_value(keyword.as_bytes(), value.map(str::as_bytes), &mut buf, cap);
    st.check()?;
    Ok(lossy(&buf))
}

/// `uloc_openKeywords()` drained into `(keyword, value)` pairs.  `Ok(None)`
/// when ICU returns no enumeration (no keywords, or a malformed list).
pub fn keywords(locale: &str) -> Result<Option<Vec<(String, String)>>, UErrorCode> {
    let Some(keys) = uloc::keywords(locale.as_bytes()) else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for k in keys {
        let k = lossy(&k);
        let v = keyword_value(locale, &k)?;
        out.push((k, v));
    }
    Ok(Some(out))
}

/// Which `uloc_getDisplay*` function to call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    /// `uloc_getDisplayName`
    Name,
    /// `uloc_getDisplayLanguage`
    Language,
    /// `uloc_getDisplayScript`
    Script,
    /// `uloc_getDisplayCountry`
    Region,
    /// `uloc_getDisplayVariant`
    Variant,
}

/// `uloc_getDisplay*(locale, in_locale)` (`crate::locdisp`), called as
/// php-src master's `locale_icu_ustring()` calls it, with the status.
pub fn display(kind: Display, locale: &str, in_locale: &str) -> (Vec<u16>, UErrorCode) {
    let f = match kind {
        Display::Name => locdisp::display_name,
        Display::Language => locdisp::display_language,
        Display::Script => locdisp::display_script,
        Display::Region => locdisp::display_country,
        Display::Variant => locdisp::display_variant,
    };
    match locdisp::preflighted(|b, st| f(locale.as_bytes(), in_locale.as_bytes(), b, st)) {
        Ok(v) => (v, UErrorCode::ZERO),
        Err(e) => (Vec::new(), e),
    }
}

/// `uloc_getDisplayKeyword(keyword, displayLocale)`.
pub fn display_keyword(keyword: &str, in_locale: &str) -> Result<Vec<u16>, UErrorCode> {
    locdisp::preflighted(|b, st| {
        locdisp::display_keyword(keyword.as_bytes(), in_locale.as_bytes(), b, st)
    })
}

/// `uloc_getDisplayKeywordValue(locale, keyword, displayLocale)`.
pub fn display_keyword_value(
    locale: &str,
    keyword: &str,
    in_locale: &str,
) -> Result<Vec<u16>, UErrorCode> {
    locdisp::preflighted(|b, st| {
        locdisp::display_keyword_value(
            locale.as_bytes(),
            keyword.as_bytes(),
            in_locale.as_bytes(),
            b,
            st,
        )
    })
}

/// ICU4C's `uloc_toLanguageTag(locale, strict)`, unused by ext/intl.
#[cfg(test)]
pub fn to_language_tag(locale: &str, strict: bool) -> Result<String, UErrorCode> {
    let l = cstring(locale);
    let v = ffi::fill_c(|b, cap, st| {
        // SAFETY: b has `cap` bytes; l is NUL-terminated.
        unsafe { ffi::uloc_toLanguageTag(l.as_ptr(), b, cap, i8::from(strict), st) }
    })?;
    Ok(String::from_utf8_lossy(&v).into_owned())
}

/// ICU4C's `uloc_forLanguageTag(tag)` → `(locale id, parsed length)`,
/// the oracle of the port's tests.
#[cfg(test)]
pub fn for_language_tag(tag: &str) -> Result<(String, i32), UErrorCode> {
    let t = cstring(tag);
    let mut parsed = 0i32;
    let v = ffi::fill_c(|b, cap, st| {
        // SAFETY: b has `cap` bytes; t is NUL-terminated.
        unsafe { ffi::uloc_forLanguageTag(t.as_ptr(), b, cap, &mut parsed, st) }
    })?;
    Ok((String::from_utf8_lossy(&v).into_owned(), parsed))
}

/// ICU4C's `uloc_countAvailable()` / `uloc_getAvailable()`, the oracle of
/// `uloc::installed_locales`.
#[cfg(test)]
pub fn available() -> Vec<String> {
    // SAFETY: no preconditions.
    let n = unsafe { ffi::uloc_countAvailable() };
    (0..n)
        // SAFETY: i is within [0, count).
        .filter_map(|i| unsafe { ffi::cstr_to_string(ffi::uloc_getAvailable(i)) })
        .collect()
}

/// `uloc_isRightToLeft()`.
pub fn is_right_to_left(locale: &str) -> bool {
    uloc::is_right_to_left(locale.as_bytes())
}

/// `uloc_acceptLanguageFromHTTP()` against `available` (or all available
/// locales from `ures_openAvailableLocales`).  Returns `(result,
/// UAcceptResult, status)`.
pub fn accept_language_from_http(
    header: &str,
    available: Option<&[&str]>,
    cap: usize,
) -> (String, i32, UErrorCode) {
    let list: Option<Vec<&[u8]>> = available.map(|a| a.iter().map(|s| s.as_bytes()).collect());
    let (r, accept, st) = uloc::accept_language_from_http(header.as_bytes(), list.as_deref(), cap);
    (lossy(&r), accept, st)
}

/// ICU4C's `uloc_acceptLanguageFromHTTP()`, the oracle of the port's
/// tests; a failure to open the list is reported with `UAcceptResult ==
/// -1`.
#[cfg(test)]
pub fn icu4c_accept_language_from_http(
    header: &str,
    available: Option<&[&str]>,
    cap: usize,
) -> (String, i32, UErrorCode) {
    let h = cstring(header);
    let mut st = UErrorCode::ZERO;
    let owned: Vec<std::ffi::CString> = available
        .unwrap_or(&[])
        .iter()
        .map(|s| cstring(s))
        .collect();
    let ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
    let raw = match available {
        // SAFETY: ptrs points to NUL-terminated strings that outlive the
        // enumeration (it copies nothing but is closed before they drop).
        Some(_) => unsafe {
            ffi::uenum_openCharStringsEnumeration(ptrs.as_ptr(), ffi::len32(&ptrs), &mut st)
        },
        // SAFETY: no preconditions.
        None => unsafe { ffi::ures_openAvailableLocales(std::ptr::null(), &mut st) },
    };
    // SAFETY: raw is a freshly opened enumeration owned from here on.
    let avail = match unsafe { ffi::Enumeration::from_raw(raw, st) } {
        Ok(e) => e,
        Err(e) => return (String::new(), -1, e),
    };
    let mut buf = vec![0u8; cap + 1];
    let mut outres = 0i32;
    let mut st = UErrorCode::ZERO;
    // SAFETY: buf has more than `cap` bytes, h is NUL-terminated, avail is live.
    let n = unsafe {
        ffi::uloc_acceptLanguageFromHTTP(
            buf.as_mut_ptr().cast(),
            i32::try_from(cap).unwrap_or(i32::MAX),
            &mut outres,
            h.as_ptr(),
            avail.as_ptr(),
            &mut st,
        )
    };
    drop(avail);
    drop(owned);
    let m = usize::try_from(n).unwrap_or(0).min(cap);
    (
        String::from_utf8_lossy(&buf[..m]).into_owned(),
        if n < 0 { -2 } else { outres },
        st,
    )
}
