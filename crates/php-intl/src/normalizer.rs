// Derived from php-src ext/intl/normalizer/normalizer_normalize.cpp. Similarity metric to original: 10%
//   Copyright © The PHP Group and Contributors. Authors: Ed Batutis <ed@batutis.com>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `Normalizer` / `normalizer_*` (php-src `ext/intl/normalizer`).

use crate::error::{Error, Result, UErrorCode};
use crate::norm::{self, Form};
use crate::ustr;

/// `Normalizer::FORM_*` values.
pub mod form {
    /// `FORM_D` / `NFD`
    pub const D: i64 = 0x4;
    /// `FORM_KD` / `NFKD`
    pub const KD: i64 = 0x8;
    /// `FORM_C` / `NFC`
    pub const C: i64 = 0x10;
    /// `FORM_KC` / `NFKC`
    pub const KC: i64 = 0x20;
    /// `FORM_KC_CF` / `NFKC_CF`
    pub const KC_CF: i64 = 0x30;
}

fn to_form(f: i64) -> Option<Form> {
    Some(match f {
        form::D => Form::Nfd,
        form::KD => Form::Nfkd,
        form::C => Form::Nfc,
        form::KC => Form::Nfkc,
        form::KC_CF => Form::NfkcCf,
        _ => return None,
    })
}

/// Whether `s` is ASCII, which only `FORM_KC_CF` changes.
fn is_plain_ascii(form: Form, s: &[u8]) -> bool {
    form != Form::NfkcCf && s.is_ascii()
}

/// `Normalizer::normalize($string, $form)`.
pub fn normalize(s: &[u8], f: i64) -> Result<String> {
    let form =
        to_form(f).ok_or_else(|| Error::arg_value(2, "must be a valid normalization form"))?;
    if is_plain_ascii(form, s) {
        return Ok(String::from_utf8_lossy(s).into_owned());
    }
    let u =
        ustr::to_u16(s).map_err(|c| Error::global(c, "Error converting input string to UTF-16"))?;
    let out = norm::normalize(form, &u);
    ustr::from_u16(&out).map_err(|c| Error::global(c, "error converting normalized text UTF-8"))
}

/// `Normalizer::isNormalized($string, $form)`.
pub fn is_normalized(s: &[u8], f: i64) -> Result<bool> {
    let form =
        to_form(f).ok_or_else(|| Error::arg_value(2, "must be a valid normalization form"))?;
    if is_plain_ascii(form, s) {
        return Ok(true);
    }
    let u = ustr::to_u16(s).map_err(|c| Error::global(c, "Error converting string to UTF-16."))?;
    Ok(norm::is_normalized(form, &u))
}

/// `Normalizer::getRawDecomposition($string, $form)` (`Ok(None)` →
/// `null`).
pub fn raw_decomposition(s: &[u8], f: i64) -> Result<Option<String>> {
    let (cp, n) = ustr::u8_next(s);
    if n != s.len() {
        return Err(Error::global(
            UErrorCode::ILLEGAL_ARGUMENT_ERROR,
            "Input string must be exactly one UTF-8 encoded code point long.",
        ));
    }
    if !(0..=0x0010_ffff).contains(&cp) {
        return Err(Error::global(
            UErrorCode::ILLEGAL_ARGUMENT_ERROR,
            "Code point out of range",
        ));
    }
    let Some(form) = to_form(f) else {
        return Ok(Some(String::new()));
    };
    let cp = u32::try_from(cp).unwrap_or_default();
    Ok(norm::raw_decomposition(form, cp).map(|d| ustr::from_u16_lossy(&d)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm() {
        assert_eq!(normalize("e\u{301}".as_bytes(), form::C).unwrap(), "é");
        assert_eq!(normalize("é".as_bytes(), form::D).unwrap(), "e\u{301}");
        assert_eq!(normalize("ﬁ".as_bytes(), form::KC).unwrap(), "fi");
        assert!(is_normalized("é".as_bytes(), form::C).unwrap());
        assert!(!is_normalized("é".as_bytes(), form::D).unwrap());
        for f in [form::C, form::D, form::KC, form::KD, form::KC_CF] {
            for c in 0..=0x7F_u8 {
                let text = [b'a', c, b'a'];
                let kept = f != form::KC_CF || !c.is_ascii_uppercase();
                assert_eq!(is_normalized(&text, f).unwrap(), kept, "{f} {c}");
                let folded = if kept { c } else { c.to_ascii_lowercase() };
                let made = normalize(&text, f).unwrap();
                assert_eq!(made.as_bytes(), [b'a', folded, b'a'], "{f} {c}");
            }
        }
        assert!(is_normalized(b"", form::KC_CF).unwrap());
        assert_eq!(
            raw_decomposition("é".as_bytes(), form::C).unwrap().unwrap(),
            "e\u{301}"
        );
        assert_eq!(raw_decomposition(b"a", form::C).unwrap(), None);
        assert!(raw_decomposition(b"ab", form::C).is_err());
        assert!(normalize(b"x", 99).is_err());
    }
}
