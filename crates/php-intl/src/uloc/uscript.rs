// Derived from ICU 74.2 icu4c/source/common/uscript.cpp (getCodesFromLocale,
// uscript_getCode).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2014, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! `uscript_getCode()`: the scripts a script name or a locale stands for
//! (through its likely subtags), which the spoof checker's allowed locales
//! read.

use super::{add_likely_subtags, language, script};
use crate::uprops::property_value_enum;

/// `UCHAR_SCRIPT`.
const UCHAR_SCRIPT: i32 = 0x100A;
/// `USCRIPT_INVALID_CODE`.
const INVALID_CODE: i32 = -1;
/// `USCRIPT_BOPOMOFO`, `USCRIPT_HAN`, `USCRIPT_HANGUL`, `USCRIPT_HIRAGANA`,
/// `USCRIPT_KATAKANA`, `USCRIPT_SIMPLIFIED_HAN`, `USCRIPT_TRADITIONAL_HAN`.
const BOPOMOFO: i32 = 5;
const HAN: i32 = 17;
const HANGUL: i32 = 18;
const HIRAGANA: i32 = 20;
const KATAKANA: i32 = 22;
const SIMPLIFIED_HAN: i32 = 73;
const TRADITIONAL_HAN: i32 = 74;

/// `getCodesFromLocale`: empty when the locale names no script.
fn codes_from_locale(locale: &[u8]) -> Vec<i32> {
    // `uloc_getLanguage` and `uloc_getScript` into `char[8]` buffers.
    let lang = language(locale);
    if lang.len() >= 8 {
        return Vec::new();
    }
    match &lang[..] {
        b"ja" => return vec![KATAKANA, HIRAGANA, HAN],
        b"ko" => return vec![HANGUL, HAN],
        _ => {}
    }
    let scr = script(locale);
    if scr.len() >= 8 {
        return Vec::new();
    }
    if lang == b"zh" && scr == b"Hant" {
        return vec![HAN, BOPOMOFO];
    }
    if !scr.is_empty() {
        let code = property_value_enum(UCHAR_SCRIPT, &scr);
        if code != INVALID_CODE {
            if code == SIMPLIFIED_HAN || code == TRADITIONAL_HAN {
                return vec![HAN];
            }
            return vec![code];
        }
    }
    Vec::new()
}

/// `uscript_getCode(nameOrAbbrOrLocale, fillIn, capacity, err)` with room
/// for every result (at most three codes): the codes, empty if none.
pub fn script_codes(name_or_locale: &[u8]) -> Vec<i32> {
    let s = super::head(name_or_locale);
    let last_sep = s
        .iter()
        .rposition(|&b| b == b'-')
        .or_else(|| s.iter().rposition(|&b| b == b'_'));
    let mut tried_code = false;
    if last_sep.is_none_or(|p| (p == 3 && s.len() > 8) || (p == 7 && s.len() == 11)) {
        // Long and abbreviated script names first.
        let code = property_value_enum(UCHAR_SCRIPT, s);
        if code != INVALID_CODE {
            return vec![code];
        }
        tried_code = true;
    }
    let codes = codes_from_locale(s);
    if !codes.is_empty() {
        return codes;
    }
    if let Ok(likely) = add_likely_subtags(s) {
        let codes = codes_from_locale(&likely);
        if !codes.is_empty() {
            return codes;
        }
    }
    if !tried_code {
        let code = property_value_enum(UCHAR_SCRIPT, s);
        if code != INVALID_CODE {
            return vec![code];
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_code_values() {
        for (name, code) in [
            ("Bopo", BOPOMOFO),
            ("Hani", HAN),
            ("Hang", HANGUL),
            ("Hira", HIRAGANA),
            ("Kana", KATAKANA),
            ("Hans", SIMPLIFIED_HAN),
            ("Hant", TRADITIONAL_HAN),
        ] {
            assert_eq!(
                property_value_enum(UCHAR_SCRIPT, name.as_bytes()),
                code,
                "{name}"
            );
        }
    }

    #[test]
    fn codes() {
        let latn = property_value_enum(UCHAR_SCRIPT, b"Latn");
        let cyrl = property_value_enum(UCHAR_SCRIPT, b"Cyrl");
        let arab = property_value_enum(UCHAR_SCRIPT, b"Arab");
        assert_eq!(script_codes(b"en"), vec![latn]);
        assert_eq!(script_codes(b"Latin"), vec![latn]);
        assert_eq!(script_codes(b"ja"), vec![KATAKANA, HIRAGANA, HAN]);
        assert_eq!(script_codes(b"zh_TW"), vec![HAN, BOPOMOFO]);
        assert_eq!(script_codes(b"zh"), vec![HAN]);
        assert_eq!(script_codes(b"sr"), vec![cyrl]);
        assert_eq!(script_codes(b"ar_EG"), vec![arab]);
        assert_eq!(script_codes(b"xx_YY_ZZ"), Vec::<i32>::new());
    }
}
