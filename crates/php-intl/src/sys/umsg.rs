// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Rust `MessageFormat` pattern validation replacing the former `umsg_*`
//! binding (formatting and parsing live in `crate::msgformat`).

use crate::error::UErrorCode;
use crate::ffi::UParseError;
use crate::msgpattern::MessagePattern;
use crate::sys::loc;

/// A validated `MessageFormat` handle (locale + pattern validation).
#[derive(Debug, Clone)]
pub struct MessageFormat {
    locale: String,
}

impl MessageFormat {
    /// `umsg_open(pattern, locale)`.
    pub fn open(pattern: &[u16], locale: &str) -> Result<Self, (UErrorCode, UParseError)> {
        if pattern.is_empty() {
            return Err((UErrorCode::ILLEGAL_ARGUMENT_ERROR, UParseError::default()));
        }
        let mut fmt = Self {
            locale: normalize_locale(locale),
        };
        fmt.apply_pattern(pattern)?;
        Ok(fmt)
    }

    /// `umsg_applyPattern()`.
    pub fn apply_pattern(&mut self, pattern: &[u16]) -> Result<(), (UErrorCode, UParseError)> {
        MessagePattern::parse_with_error(pattern)?;
        Ok(())
    }

    /// `umsg_getLocale()`.
    pub fn locale(&self) -> String {
        self.locale.clone()
    }

    /// `umsg_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        Ok(self.clone())
    }
}

fn normalize_locale(locale: &str) -> String {
    if locale.eq_ignore_ascii_case("root") {
        return "root".to_owned();
    }
    loc::name(locale).unwrap_or_else(|_| locale.to_owned())
}
