// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Skeleton-based number formatting of the former `unumf_*` binding (ICU's
//! `NumberFormatter`) and number ranges (`unumrf_*`).
//!
//! ICU is gone from the build. Until the Rust skeleton formatter lands, the
//! constructors fail with `U_UNSUPPORTED_ERROR`, so the methods of the
//! (uninhabited) handles can never run.

use super::Never;
use crate::error::UErrorCode;
use crate::ffi::UParseError;

/// A skeleton number formatter. None can be made yet (see the module docs).
#[derive(Debug)]
pub struct SkeletonFormatter(Never);

#[allow(clippy::unused_self)]
impl SkeletonFormatter {
    /// `unumf_openForSkeletonAndLocaleWithError(skeleton, locale)`.
    pub fn open(_skeleton: &[u16], _locale: &str) -> Result<Self, (UErrorCode, UParseError)> {
        Err((UErrorCode::UNSUPPORTED_ERROR, UParseError::default()))
    }

    /// `unumf_formatDouble()`.
    pub fn format_f64(&self, _v: f64) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `unumf_formatInt()`.
    pub fn format_i64(&self, _v: i64) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `unumf_formatDecimal()`.
    pub fn format_decimal(&self, _v: &[u8]) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `NumberFormatter::forSkeleton(s).toSkeleton()`: the normalized
    /// skeleton.
    pub fn to_skeleton(_skeleton: &[u16]) -> Result<Vec<u16>, UErrorCode> {
        Err(UErrorCode::UNSUPPORTED_ERROR)
    }
}

/// One end of a number range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RangeValue {
    /// `Formattable::setInt64`
    Int(i64),
    /// `Formattable::setDouble`
    Float(f64),
}

/// A number range formatter. None can be made yet (see the module docs).
#[derive(Debug)]
pub struct RangeFormatter(Never);

#[allow(clippy::unused_self)]
impl RangeFormatter {
    /// `unumrf_openForSkeletonWithCollapseAndIdentityFallback()`.
    pub fn open(
        _skeleton: &[u16],
        _collapse: i32,
        _identity_fallback: i32,
        _locale: &str,
    ) -> Result<Self, UErrorCode> {
        Err(UErrorCode::UNSUPPORTED_ERROR)
    }

    /// `unumrf_formatDoubleRange()` / `formatDecimalRange()`.
    pub fn format(&self, _a: RangeValue, _b: RangeValue) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }
}
