// Derived from php-src ext/intl/normalizer/normalizer_normalize.cpp. Similarity metric to original: 10%
//   Copyright © The PHP Group and Contributors. Authors: Ed Batutis <ed@batutis.com>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `Normalizer` / `normalizer_*` (php-src `ext/intl/normalizer`).

use php_runtime::string::ZStrBuilder;
use php_runtime::ZStr;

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

/// Result of the direct UTF-8 fast check ([`check_plain_utf8`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastNorm {
    /// Input is valid UTF-8 (`len <= i32::MAX`) and already normalized in the
    /// requested form.
    AlreadyPlain,
    /// Input requires the full UTF-16 normalization or check path.
    NeedsNormalize(Form),
}

/// Validates `f` and runs [`norm::is_all_plain_utf8`] directly on UTF-8 bytes
/// with zero allocations.
///
/// `is_check` selects the exact ICU conversion error message:
/// - `false` (`normalize`): `"Error converting input string to UTF-16"`
/// - `true` (`isNormalized`): `"Error converting string to UTF-16."`
pub fn check_plain_utf8(s: &[u8], f: i64, is_check: bool) -> Result<FastNorm> {
    let form =
        to_form(f).ok_or_else(|| Error::arg_value(2, "must be a valid normalization form"))?;
    if s.len() > i32::MAX as usize {
        return Ok(FastNorm::NeedsNormalize(form));
    }
    match norm::is_all_plain_utf8(s, form) {
        Some(true) => Ok(FastNorm::AlreadyPlain),
        Some(false) => Ok(FastNorm::NeedsNormalize(form)),
        None => Err(Error::global(
            UErrorCode::INVALID_CHAR_FOUND,
            if is_check {
                "Error converting string to UTF-16."
            } else {
                "Error converting input string to UTF-16"
            },
        )),
    }
}

/// Full normalization of `s` in `form`, encoding the normalized UTF-16 output
/// directly into a [`ZStr`] without an intermediate `String` allocation.
pub fn normalize_form_to_zstr(s: &[u8], form: Form) -> Result<ZStr> {
    let u =
        ustr::to_u16(s).map_err(|c| Error::global(c, "Error converting input string to UTF-16"))?;
    let out = norm::normalize(form, &u);
    let mut stack = [0u8; 64];
    let mut stack_len = 0usize;
    let mut builder: Option<ZStrBuilder> = None;
    let mut enc = [0u8; 4];
    for c in char::decode_utf16(out.iter().copied()) {
        let ch = c.map_err(|_| {
            Error::global(
                UErrorCode::INVALID_CHAR_FOUND,
                "error converting normalized text UTF-8",
            )
        })?;
        let bytes = ch.encode_utf8(&mut enc).as_bytes();
        if let Some(buf) = builder.as_mut() {
            buf.push_bytes(bytes);
        } else if stack_len + bytes.len() <= stack.len() {
            stack[stack_len..stack_len + bytes.len()].copy_from_slice(bytes);
            stack_len += bytes.len();
        } else {
            let mut buf = ZStrBuilder::with_capacity(
                (out.len() + out.len() / 4).max(stack_len + bytes.len()),
            );
            buf.push_bytes(&stack[..stack_len]);
            buf.push_bytes(bytes);
            builder = Some(buf);
        }
    }
    let z = builder.map_or_else(|| ZStr::new(&stack[..stack_len]), ZStrBuilder::finish);
    z.mark_valid_utf8();
    Ok(z)
}

/// Full `isNormalized` check of `s` in `form` after [`check_plain_utf8`]
/// returned [`FastNorm::NeedsNormalize`].
pub fn is_normalized_form(s: &[u8], form: Form) -> Result<bool> {
    let u = ustr::to_u16(s).map_err(|c| Error::global(c, "Error converting string to UTF-16."))?;
    Ok(norm::is_normalized(form, &u))
}

/// `Normalizer::normalize($string, $form)`.
pub fn normalize(s: &[u8], f: i64) -> Result<String> {
    match check_plain_utf8(s, f, false)? {
        FastNorm::AlreadyPlain => Ok(String::from_utf8(s.to_vec())
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())),
        FastNorm::NeedsNormalize(form) => {
            let u = ustr::to_u16(s)
                .map_err(|c| Error::global(c, "Error converting input string to UTF-16"))?;
            let out = norm::normalize(form, &u);
            ustr::from_u16(&out)
                .map_err(|c| Error::global(c, "error converting normalized text UTF-8"))
        }
    }
}

/// `Normalizer::isNormalized($string, $form)`.
pub fn is_normalized(s: &[u8], f: i64) -> Result<bool> {
    match check_plain_utf8(s, f, true)? {
        FastNorm::AlreadyPlain => Ok(true),
        FastNorm::NeedsNormalize(form) => is_normalized_form(s, form),
    }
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

    #[test]
    fn fast_plain_and_zstr_parity() {
        // Cyrillic plain text takes `AlreadyPlain` for NFC/NFD/NFKC/NFKD, never for KC_CF.
        let cyr = "Привет, Москва! 2026".as_bytes();
        for f in [form::C, form::D, form::KC, form::KD] {
            assert_eq!(
                check_plain_utf8(cyr, f, false).unwrap(),
                FastNorm::AlreadyPlain
            );
            assert_eq!(
                check_plain_utf8(cyr, f, true).unwrap(),
                FastNorm::AlreadyPlain
            );
        }
        assert!(matches!(
            check_plain_utf8(cyr, form::KC_CF, false).unwrap(),
            FastNorm::NeedsNormalize(Form::NfkcCf)
        ));

        // `FORM_KC_CF` folds ASCII A..=Z across both <= 64B stack and > 64B ZStrBuilder paths.
        for len in [1usize, 7, 8, 16, 63, 64, 65, 128] {
            let upper = "A".repeat(len);
            let expected = "a".repeat(len);
            assert!(matches!(
                check_plain_utf8(upper.as_bytes(), form::KC_CF, false).unwrap(),
                FastNorm::NeedsNormalize(Form::NfkcCf)
            ));
            let z = normalize_form_to_zstr(upper.as_bytes(), Form::NfkcCf).unwrap();
            assert_eq!(z.as_bytes(), expected.as_bytes());
            assert!(z.is_valid_utf8());
        }

        // Decomposed combining mark -> ZStr matches `normalize()`.
        let decomp = "café ".repeat(20);
        let nfd = normalize_form_to_zstr(decomp.as_bytes(), Form::Nfd).unwrap();
        assert_eq!(
            nfd.as_bytes(),
            normalize(decomp.as_bytes(), form::D).unwrap().as_bytes()
        );
        assert!(nfd.is_valid_utf8());
        assert!(!is_normalized_form(nfd.as_bytes(), Form::Nfc).unwrap());
        let nfc = normalize_form_to_zstr(nfd.as_bytes(), Form::Nfc).unwrap();
        assert_eq!(nfc.as_bytes(), decomp.as_bytes());

        // Exact ICU error code and message split between `normalize` and `isNormalized`.
        let err_norm = check_plain_utf8(b"abc\xff", form::C, false).unwrap_err();
        assert_eq!(err_norm.intl_code(), UErrorCode::INVALID_CHAR_FOUND);
        assert_eq!(
            err_norm.intl_message(),
            Some("Error converting input string to UTF-16")
        );
        let err_check = check_plain_utf8(b"abc\xff", form::C, true).unwrap_err();
        assert_eq!(err_check.intl_code(), UErrorCode::INVALID_CHAR_FOUND);
        assert_eq!(
            err_check.intl_message(),
            Some("Error converting string to UTF-16.")
        );
        assert!(matches!(
            check_plain_utf8(b"abc", 99, false),
            Err(Error::ArgumentValue { arg: 2, .. })
        ));
    }
}
