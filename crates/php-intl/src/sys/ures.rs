// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Resource bundles of the former `ures_*` binding.
//!
//! ICU is gone from the build. Until a Rust reader of ICU resource bundles
//! lands, [`Bundle::open`] fails with `U_UNSUPPORTED_ERROR`, so the methods
//! of the (uninhabited) handle can never run.

use super::Never;
use crate::error::UErrorCode;

/// `UResType` values.
pub mod restype {
    /// `URES_NONE`
    pub const NONE: i32 = -1;
    /// `URES_STRING`
    pub const STRING: i32 = 0;
    /// `URES_BINARY`
    pub const BINARY: i32 = 1;
    /// `URES_TABLE`
    pub const TABLE: i32 = 2;
    /// `URES_ALIAS`
    pub const ALIAS: i32 = 3;
    /// `URES_INT`
    pub const INT: i32 = 7;
    /// `URES_ARRAY`
    pub const ARRAY: i32 = 8;
    /// `URES_INT_VECTOR`
    pub const INT_VECTOR: i32 = 14;
}

/// A resource bundle. None can be made yet (see the module docs).
#[derive(Debug)]
pub struct Bundle(Never);

#[allow(clippy::unused_self)]
impl Bundle {
    /// `ures_open(package, locale)`; the second value is the warning status.
    pub fn open(_package: Option<&str>, _locale: &str) -> Result<(Self, UErrorCode), UErrorCode> {
        Err(UErrorCode::UNSUPPORTED_ERROR)
    }

    /// `ures_openDirect(package, locale)`.
    pub fn open_direct(
        _package: Option<&str>,
        _locale: &str,
    ) -> Result<(Self, UErrorCode), UErrorCode> {
        Err(UErrorCode::UNSUPPORTED_ERROR)
    }

    /// `ures_getByKey()`.
    pub fn by_key(&self, _key: &str) -> Result<(Self, UErrorCode), UErrorCode> {
        self.0.any()
    }

    /// `ures_getByIndex()`.
    pub fn by_index(&self, _idx: i32) -> Result<(Self, UErrorCode), UErrorCode> {
        self.0.any()
    }

    /// `ures_getType()`.
    pub fn res_type(&self) -> i32 {
        self.0.any()
    }

    /// `ures_getSize()`.
    pub fn size(&self) -> i32 {
        self.0.any()
    }

    /// `ures_getKey()`.
    pub fn key(&self) -> Option<String> {
        self.0.any()
    }

    /// `ures_getString()`.
    pub fn string(&self) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `ures_getStringByIndex()`.
    pub fn string_by_index(&self, _idx: i32) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `ures_getInt()`.
    pub fn int(&self) -> Result<i32, UErrorCode> {
        self.0.any()
    }

    /// `ures_getIntVector()`.
    pub fn int_vector(&self) -> Result<Vec<i32>, UErrorCode> {
        self.0.any()
    }

    /// `ures_getBinary()`.
    pub fn binary(&self) -> Result<Vec<u8>, UErrorCode> {
        self.0.any()
    }

    /// `ures_getLocaleByType()`.
    pub fn locale_by_type(&self, _ty: i32) -> Result<String, UErrorCode> {
        self.0.any()
    }
}

/// `ures_openAvailableLocales(package)`.
pub fn available_locales(_package: Option<&str>) -> Result<Vec<String>, UErrorCode> {
    Err(UErrorCode::UNSUPPORTED_ERROR)
}
