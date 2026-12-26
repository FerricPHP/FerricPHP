// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Transliterators of the former `utrans_*` binding.
//!
//! ICU is gone from the build. Until the Rust transliterator lands,
//! [`Transliterator::open`] and [`ids`] fail with `U_UNSUPPORTED_ERROR`.

use super::Never;
use crate::error::UErrorCode;
use crate::ffi::UParseError;

/// A transliterator. None can be made yet (see the module docs).
#[derive(Debug)]
pub struct Transliterator(Never);

#[allow(clippy::unused_self)]
impl Transliterator {
    /// `utrans_openU(id, dir, rules)`.
    pub fn open(
        _id: &[u16],
        _dir: i32,
        _rules: Option<&[u16]>,
    ) -> Result<Self, (UErrorCode, UParseError)> {
        Err((UErrorCode::UNSUPPORTED_ERROR, UParseError::default()))
    }

    /// `utrans_openInverse()`.
    pub fn inverse(&self) -> Result<Self, UErrorCode> {
        self.0.any()
    }

    /// `utrans_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        self.0.any()
    }

    /// `utrans_getUnicodeID()`.
    pub fn id(&self) -> Vec<u16> {
        self.0.any()
    }

    /// `utrans_toRules()`.
    pub fn to_rules(&self, _escape_unprintable: bool) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `utrans_transUChars()` over `text[start..limit]`.
    pub fn trans(&self, _text: &[u16], _start: i32, _limit: i32) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }
}

/// `utrans_openIDs()`.
pub fn ids() -> Result<Vec<Vec<u16>>, UErrorCode> {
    Err(UErrorCode::UNSUPPORTED_ERROR)
}
