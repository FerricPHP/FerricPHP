// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The set `Spoofchecker::setAllowedChars()` parses its pattern into, on
//! `icu_properties`' `UnicodeSet` parser; the checker itself is
//! [`crate::spoof`].

use icu_properties::unicodeset_parse::{self, ParseErrorKind};

use crate::error::UErrorCode;

/// `USET_IGNORE_SPACE`.
const IGNORE_SPACE: u32 = 1;

/// `U_MALFORMED_SET`.
const MALFORMED_SET: UErrorCode = UErrorCode(0x1_0002);

/// A parsed set: its code point ranges and its strings.
#[derive(Debug, Default)]
pub struct UnicodeSet {
    ranges: Vec<(u32, u32)>,
    strings: Vec<Vec<u16>>,
}

impl UnicodeSet {
    /// `uset_openEmpty()`.
    ///
    /// # Errors
    /// None; the `Result` keeps the shape of the ICU call.
    pub fn empty() -> Result<Self, UErrorCode> {
        Ok(Self::default())
    }

    /// `uset_applyPattern()`: the whole pattern must be one set, as
    /// `UnicodeSet::applyPattern()` requires (trailing white space is
    /// skipped under `USET_IGNORE_SPACE`).
    pub fn apply_pattern(&mut self, pattern: &[u16], options: u32, st: &mut UErrorCode) {
        if st.is_failure() {
            return;
        }
        let Ok(source) = String::from_utf16(pattern) else {
            *st = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
            return;
        };
        match unicodeset_parse::parse(&source) {
            Ok((set, consumed)) => {
                let rest = source.get(consumed..).unwrap_or_default();
                let rest = if options & IGNORE_SPACE != 0 {
                    rest.trim_start()
                } else {
                    rest
                };
                if !rest.is_empty() {
                    *st = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
                    return;
                }
                self.ranges = set
                    .code_points()
                    .iter_ranges()
                    .map(|r| (*r.start(), *r.end()))
                    .collect();
                self.strings = set
                    .strings()
                    .iter()
                    .map(|s| s.encode_utf16().collect())
                    .collect();
            }
            Err(e) => {
                *st = match e.kind() {
                    ParseErrorKind::UnknownProperty => UErrorCode::ILLEGAL_ARGUMENT_ERROR,
                    _ => MALFORMED_SET,
                };
            }
        }
    }

    /// `uset_compact()`: nothing to do.
    pub fn compact(&mut self) {}

    /// The set's ranges and strings, as the Rust spoof checker holds them.
    pub fn items(&self) -> crate::spoof::CharSet {
        crate::spoof::CharSet::from_items(self.ranges.clone(), self.strings.clone())
    }
}
