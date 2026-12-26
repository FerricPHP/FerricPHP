// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The date/time pattern generator of the former `udatpg_*` binding.
//!
//! ICU is gone from the build. Until the Rust pattern generator lands,
//! [`PatternGenerator::open`] and the skeleton functions fail with
//! `U_UNSUPPORTED_ERROR`.

use super::Never;
use crate::error::UErrorCode;

/// A pattern generator. None can be made yet (see the module docs).
#[derive(Debug)]
pub struct PatternGenerator(Never);

#[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)]
impl PatternGenerator {
    /// `udatpg_open(locale)`.
    pub fn open(_locale: &str) -> Result<Self, UErrorCode> {
        Err(UErrorCode::UNSUPPORTED_ERROR)
    }

    /// `udatpg_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        self.0.any()
    }

    /// `udatpg_getBestPattern()`.
    pub fn best_pattern(&mut self, _skeleton: &[u16]) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }
}

/// `udatpg_getSkeleton()`.
pub fn skeleton(_pattern: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    Err(UErrorCode::UNSUPPORTED_ERROR)
}

/// `udatpg_getBaseSkeleton()`.
pub fn base_skeleton(_pattern: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    Err(UErrorCode::UNSUPPORTED_ERROR)
}
