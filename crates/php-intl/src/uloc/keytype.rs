// Derived from ICU 74.2 icu4c/source/common/uloc_keytype.cpp
// (ulocimp_toLegacyKey, ulocimp_toLegacyType and the special type checks)
// and common/uloc.cpp (uloc_toLegacyKey, uloc_toLegacyType,
// isWellFormedLegacyKey, isWellFormedLegacyType).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 2014-2016, International Business Machines Corporation and
//   others. All Rights Reserved. (uloc_keytype.cpp; uloc.cpp: 1997-2016)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! Locale extension keys and types: their legacy (`@key=type`) forms, over
//! the maps `initFromResourceBundle` builds from ICU 74.2's `keyTypeData`
//! (`keytype_data.rs`).  Lookups ignore ASCII case, as ICU's
//! `uhash_hashIChars` tables do.

use super::keytype_data::{KeyData, KEYS, KEY_DATA};

/// `SPECIALTYPE_CODEPOINTS`, `SPECIALTYPE_REORDER_CODE`,
/// `SPECIALTYPE_RG_KEY_VALUE`.
const CODEPOINTS: u8 = 1;
const REORDER_CODE: u8 = 2;
const RG_KEY_VALUE: u8 = 4;

fn lookup<'a, T>(table: &'a [(&str, T)], key: &[u8]) -> Option<&'a T> {
    let key = key.to_ascii_lowercase();
    table
        .binary_search_by(|(k, _)| k.as_bytes().cmp(&key))
        .ok()
        .map(|i| &table[i].1)
}

fn key_data(key: &[u8]) -> Option<&'static KeyData> {
    lookup(KEYS, key).and_then(|&i| KEY_DATA.get(i))
}

/// `isSpecialTypeCodepoints`.
fn is_codepoints(val: &[u8]) -> bool {
    let mut len = 0;
    for &c in val {
        if c == b'-' {
            if !(4..=6).contains(&len) {
                return false;
            }
            len = 0;
        } else if c.is_ascii_hexdigit() {
            len += 1;
        } else {
            return false;
        }
    }
    (4..=6).contains(&len)
}

/// `isSpecialTypeReorderCode`.
fn is_reorder_code(val: &[u8]) -> bool {
    let mut len = 0;
    for &c in val {
        if c == b'-' {
            if !(3..=8).contains(&len) {
                return false;
            }
            len = 0;
        } else if c.is_ascii_alphabetic() {
            len += 1;
        } else {
            return false;
        }
    }
    (3..=8).contains(&len)
}

/// `isSpecialTypeRgKeyValue`.
fn is_rg_key_value(val: &[u8]) -> bool {
    let mut len = 0;
    for &c in val {
        if (len < 2 && c.is_ascii_alphabetic()) || (len >= 2 && (c == b'Z' || c == b'z')) {
            len += 1;
        } else {
            return false;
        }
    }
    len == 6
}

/// `ulocimp_toLegacyKey(key)`.
pub fn imp_to_legacy_key(key: &[u8]) -> Option<&'static str> {
    key_data(key).map(|d| d.legacy)
}

/// `ulocimp_toLegacyType(key, type, ...)`: the legacy type, or `type`
/// itself when it is one of the key's special types.
pub fn imp_to_legacy_type(key: &[u8], ty: &[u8]) -> Option<Vec<u8>> {
    let data = key_data(key)?;
    if let Some(legacy) = lookup_type(data, ty) {
        return Some(legacy.as_bytes().to_vec());
    }
    let special = data.special;
    let matched = (special & CODEPOINTS != 0 && is_codepoints(ty))
        || (special & REORDER_CODE != 0 && is_reorder_code(ty))
        || (special & RG_KEY_VALUE != 0 && is_rg_key_value(ty));
    matched.then(|| ty.to_vec())
}

/// The legacy form of `ty` in `data`'s type map.
fn lookup_type(data: &'static KeyData, ty: &[u8]) -> Option<&'static str> {
    let key = ty.to_ascii_lowercase();
    data.types
        .binary_search_by(|(k, _)| k.as_bytes().cmp(&key))
        .ok()
        .map(|i| data.types[i].1)
}

/// `isWellFormedLegacyKey`.
fn is_well_formed_legacy_key(key: &[u8]) -> bool {
    key.iter().all(u8::is_ascii_alphanumeric)
}

/// `isWellFormedLegacyType`.
fn is_well_formed_legacy_type(ty: &[u8]) -> bool {
    let mut len = 0;
    for &c in ty {
        if c == b'_' || c == b'/' || c == b'-' {
            if len == 0 {
                return false;
            }
            len = 0;
        } else if c.is_ascii_alphanumeric() {
            len += 1;
        } else {
            return false;
        }
    }
    len != 0
}

/// `uloc_toLegacyKey(keyword)`: the legacy key, else `keyword` when it is
/// well formed.
pub fn to_legacy_key(keyword: &[u8]) -> Option<Vec<u8>> {
    match imp_to_legacy_key(keyword) {
        Some(k) => Some(k.as_bytes().to_vec()),
        None => is_well_formed_legacy_key(keyword).then(|| keyword.to_vec()),
    }
}

/// `uloc_toLegacyType(keyword, value)`: the legacy type, else `value` when
/// it is well formed.
pub fn to_legacy_type(keyword: &[u8], value: &[u8]) -> Option<Vec<u8>> {
    imp_to_legacy_type(keyword, value)
        .or_else(|| is_well_formed_legacy_type(value).then(|| value.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str) -> Option<String> {
        to_legacy_key(k.as_bytes()).map(|v| String::from_utf8(v).unwrap())
    }

    fn ty(k: &str, v: &str) -> Option<String> {
        to_legacy_type(k.as_bytes(), v.as_bytes()).map(|v| String::from_utf8(v).unwrap())
    }

    #[test]
    fn matches_icu4c() {
        use crate::sys::loc::{icu4c_to_legacy_key, icu4c_to_legacy_type};
        let mut keys: Vec<String> = KEYS.iter().map(|(k, _)| (*k).to_owned()).collect();
        keys.extend(KEYS.iter().map(|(k, _)| k.to_ascii_uppercase()));
        keys.extend(["zz", "", "a-b", "x", "ca_", "Calendar", "TIMEZONE"].map(str::to_owned));
        let mut differences = Vec::new();
        for k in &keys {
            if key(k) != icu4c_to_legacy_key(k) {
                differences.push(format!("key {k:?}"));
            }
            let Some(d) = key_data(k.as_bytes()) else {
                continue;
            };
            let mut types: Vec<String> = d.types.iter().map(|(t, _)| (*t).to_owned()).collect();
            types.extend(d.types.iter().map(|(t, _)| t.to_ascii_uppercase()));
            types.extend(
                [
                    "",
                    "abc",
                    "0041",
                    "0041-00ff",
                    "004",
                    "latn-digit",
                    "la",
                    "gbzzzz",
                    "GBZZZZ",
                    "gbzzz",
                    "usca",
                    "a_b",
                    "a/b-c",
                    "a//b",
                    "a+b",
                    "Etc/GMT+1",
                    "x",
                ]
                .map(str::to_owned),
            );
            for t in &types {
                if ty(k, t) != icu4c_to_legacy_type(k, t) {
                    differences.push(format!(
                        "type {k:?} {t:?}: {:?} vs {:?}",
                        ty(k, t),
                        icu4c_to_legacy_type(k, t)
                    ));
                }
            }
        }
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    }

    #[test]
    fn keys_and_types() {
        assert_eq!(key("ca").as_deref(), Some("calendar"));
        assert_eq!(key("CA").as_deref(), Some("calendar"));
        assert_eq!(key("calendar").as_deref(), Some("calendar"));
        assert_eq!(key("zz").as_deref(), Some("zz"));
        assert_eq!(key("z-z"), None);
        assert_eq!(ty("calendar", "gregory").as_deref(), Some("gregorian"));
        assert_eq!(ty("ca", "islamicc").as_deref(), Some("islamic-civil"));
        assert_eq!(ty("tz", "usnyc").as_deref(), Some("America/New_York"));
        assert_eq!(ty("timezone", "aqams").as_deref(), Some("Pacific/Auckland"));
        assert_eq!(ty("ks", "level4").as_deref(), Some("quaternary"));
        assert_eq!(ty("kr", "latn-digit").as_deref(), Some("latn-digit"));
        assert_eq!(ty("vt", "0041").as_deref(), Some("0041"));
        assert_eq!(ty("rg", "gbzzzz").as_deref(), Some("gbzzzz"));
        assert_eq!(ty("ca", "a_b/c-d").as_deref(), Some("a_b/c-d"));
        assert_eq!(ty("ca", "a__b"), None);
        assert_eq!(ty("ca", "a+b"), None);
    }
}
