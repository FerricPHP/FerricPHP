// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Calendars and the time-zone functions of the former `ucal_*` binding.
//!
//! ICU is gone from the build. Until the Rust calendar lands, no calendar
//! can be made: [`Calendar::open`] fails with `U_UNSUPPORTED_ERROR`, so the
//! methods of the (uninhabited) handle can never run, and the zone queries
//! fail the same way.

use super::Never;
use crate::error::UErrorCode;

/// `UCalendarType`.
pub mod caltype {
    /// `UCAL_TRADITIONAL` / `UCAL_DEFAULT`
    pub const TRADITIONAL: i32 = 0;
    /// `UCAL_GREGORIAN`
    pub const GREGORIAN: i32 = 1;
}

const UNSUPPORTED: UErrorCode = UErrorCode::UNSUPPORTED_ERROR;

/// A calendar. None can be made yet (see the module docs).
#[derive(Debug)]
pub struct Calendar(Never);

#[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)]
impl Calendar {
    /// `ucal_open(zone, locale, type)`.
    pub fn open(
        _zone: Option<&[u16]>,
        _locale: Option<&str>,
        _ty: i32,
    ) -> Result<Self, UErrorCode> {
        Err(UNSUPPORTED)
    }

    /// `ucal_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getMillis()`.
    pub fn millis(&self) -> Result<f64, UErrorCode> {
        self.0.any()
    }

    /// `ucal_setMillis()`.
    pub fn set_millis(&mut self, _t: f64) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `ucal_get()`.
    pub fn get(&self, _field: i32) -> Result<i32, UErrorCode> {
        self.0.any()
    }

    /// `ucal_set()`.
    pub fn set(&mut self, _field: i32, _value: i32) {
        match self.0 {}
    }

    /// `ucal_isSet()`.
    pub fn is_set(&self, _field: i32) -> bool {
        self.0.any()
    }

    /// `ucal_clear()`.
    pub fn clear(&mut self) {
        match self.0 {}
    }

    /// `ucal_clearField()`.
    pub fn clear_field(&mut self, _field: i32) {
        match self.0 {}
    }

    /// `ucal_add()`.
    pub fn add(&mut self, _field: i32, _amount: i32) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `ucal_roll()`.
    pub fn roll(&mut self, _field: i32, _amount: i32) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `ucal_getLimit()`.
    pub fn limit(&self, _field: i32, _ty: i32) -> Result<i32, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getAttribute()`.
    pub fn attribute(&self, _attr: i32) -> i32 {
        self.0.any()
    }

    /// `ucal_setAttribute()`.
    pub fn set_attribute(&mut self, _attr: i32, _v: i32) {
        match self.0 {}
    }

    /// `ucal_getTimeZoneID()`.
    pub fn time_zone_id(&self) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `ucal_setTimeZone()`.
    pub fn set_time_zone(&mut self, _id: &[u16]) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `ucal_getTimeZoneDisplayName()`.
    pub fn time_zone_display_name(&self, _ty: i32, _locale: &str) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `ucal_inDaylightTime()`.
    pub fn in_daylight_time(&self) -> Result<bool, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getGregorianChange()`.
    pub fn gregorian_change(&self) -> Result<f64, UErrorCode> {
        self.0.any()
    }

    /// `ucal_setGregorianChange()`.
    pub fn set_gregorian_change(&mut self, _d: f64) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `ucal_equivalentTo()`.
    pub fn equivalent_to(&self, _other: &Calendar) -> bool {
        self.0.any()
    }

    /// `ucal_getLocaleByType()`.
    pub fn locale_by_type(&self, _ty: i32) -> Result<String, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getType()`.
    pub fn cal_type(&self) -> Result<String, UErrorCode> {
        self.0.any()
    }

    /// `Calendar::getTemporalMonthCode()`.
    pub fn temporal_month_code(&self) -> Result<String, UErrorCode> {
        self.0.any()
    }

    /// Whether the calendar is a `GregorianCalendar`.
    pub fn is_gregorian(&self) -> bool {
        self.0.any()
    }

    /// `ucal_getDayOfWeekType()`.
    pub fn day_of_week_type(&self, _dow: i32) -> Result<i32, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getWeekendTransition()`.
    pub fn weekend_transition(&self, _dow: i32) -> Result<i32, UErrorCode> {
        self.0.any()
    }

    /// `ucal_isWeekend()`.
    pub fn is_weekend(&self, _date: f64) -> Result<bool, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getFieldDifference()`.
    pub fn field_difference(&mut self, _target: f64, _field: i32) -> Result<i32, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getTimeZoneTransitionDate()`.
    pub fn transition(&self, _ty: i32) -> Result<Option<f64>, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getTimeZoneOffsetFromLocal()`.
    pub fn offset_from_local(
        &self,
        _non_existing: i32,
        _duplicated: i32,
    ) -> Result<(i32, i32), UErrorCode> {
        self.0.any()
    }
}

/// `ucal_getNow()`: milliseconds since the Unix epoch.
pub fn now() -> f64 {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    d.as_secs_f64() * 1000.0
}

/// `ucal_getDefaultTimeZone()`.
pub fn default_time_zone() -> Result<Vec<u16>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_getDSTSavings()`.
pub fn dst_savings(_id: &[u16]) -> Result<i32, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_getCanonicalTimeZoneID()`: the canonical ID and whether it is a
/// system zone.
pub fn canonical_id(_id: &[u16]) -> Result<(Vec<u16>, bool), UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_getIanaTimeZoneID()`.
pub fn iana_id(_id: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_getWindowsTimeZoneID()`.
pub fn windows_id(_id: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_getTimeZoneIDForWindowsID()`.
pub fn id_for_windows_id(_winid: &[u16], _region: Option<&str>) -> Result<Vec<u16>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// Result of [`id_for_windows_id_ascii`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinIdAscii {
    /// Found an ASCII IANA ID of `n` bytes written into `out[..n]`.
    Found(usize),
    /// Unknown Windows timezone ID.
    Unknown,
    /// The caller should fall back to the general path
    /// ([`id_for_windows_id`]).
    Fallback,
}

/// Stack fast path for [`id_for_windows_id`]; always defers to it for now.
pub fn id_for_windows_id_ascii(
    _win: &[u8],
    _region: Option<&[u8]>,
    _out: &mut [u8; 128],
) -> WinIdAscii {
    WinIdAscii::Fallback
}

/// `ucal_getTZDataVersion()`: the tz data version of the ICU 74.2 data the
/// Rust tables come from.
pub fn tz_data_version() -> Result<String, UErrorCode> {
    Ok("2023c".to_owned())
}

/// `ucal_openTimeZones()`.
pub fn all_time_zones() -> Result<Vec<String>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_openCountryTimeZones()`.
pub fn country_time_zones(_country: &str) -> Result<Vec<String>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_openTimeZoneIDEnumeration()`.
pub fn time_zone_id_enumeration(
    _zone_type: i32,
    _region: Option<&str>,
    _raw_offset: Option<i32>,
) -> Result<Vec<String>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_getKeywordValuesForLocale()`.
pub fn keyword_values_for_locale(
    _key: &str,
    _locale: &str,
    _commonly_used: bool,
) -> Result<Vec<String>, UErrorCode> {
    Err(UNSUPPORTED)
}
