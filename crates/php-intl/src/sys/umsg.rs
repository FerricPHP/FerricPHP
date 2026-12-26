// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The former `umsg_*` binding, which validated `MessageFormat` patterns
//! (formatting itself is in Rust, see `crate::msgformat`).
//!
//! ICU is gone from the build: [`MessageFormat::open`] fails with
//! `U_UNSUPPORTED_ERROR` until the Rust pattern check replaces it.

use super::Never;
use crate::error::UErrorCode;
use crate::ffi::UParseError;

/// A message format. None can be made yet (see the module docs).
#[derive(Debug)]
pub struct MessageFormat(Never);

#[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)]
impl MessageFormat {
    /// `umsg_open(pattern, locale)`.
    pub fn open(_pattern: &[u16], _locale: &str) -> Result<Self, (UErrorCode, UParseError)> {
        Err((UErrorCode::UNSUPPORTED_ERROR, UParseError::default()))
    }

    /// `umsg_applyPattern()`.
    pub fn apply_pattern(&mut self, _pattern: &[u16]) -> Result<(), (UErrorCode, UParseError)> {
        self.0.any()
    }

    /// `umsg_getLocale()`.
    pub fn locale(&self) -> String {
        self.0.any()
    }

    /// `umsg_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        self.0.any()
    }
}
