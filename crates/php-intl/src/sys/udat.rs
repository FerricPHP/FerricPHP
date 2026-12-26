// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The classic date formatter of the former `udat_*` binding.
//!
//! ICU is gone from the build. Until the Rust date formatter lands,
//! [`DateFormat::open`] fails with `U_UNSUPPORTED_ERROR`, so the methods of
//! the (uninhabited) handle can never run.

use super::Never;
use crate::error::UErrorCode;
use crate::sys::ucal::Calendar;

/// A date formatter. None can be made yet (see the module docs).
#[derive(Debug)]
pub struct DateFormat(Never);

#[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)]
impl DateFormat {
    /// `udat_open(timeStyle, dateStyle, locale, tz, pattern)`.
    pub fn open(
        _time_style: i32,
        _date_style: i32,
        _locale: Option<&str>,
        _tz: Option<&[u16]>,
        _pattern: Option<&[u16]>,
    ) -> Result<Self, UErrorCode> {
        Err(UErrorCode::UNSUPPORTED_ERROR)
    }

    /// `udat_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        self.0.any()
    }

    /// `udat_format()`.
    pub fn format(&self, _date: f64) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `udat_formatCalendar()`.
    pub fn format_calendar(&self, _cal: &mut Calendar) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `udat_parse()`.
    pub fn parse(&self, _text: &[u16], _pos: &mut i32) -> Result<f64, UErrorCode> {
        self.0.any()
    }

    /// `udat_parseCalendar()`.
    pub fn parse_calendar(
        &self,
        _cal: &mut Calendar,
        _text: &[u16],
        _pos: &mut i32,
    ) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `udat_toPattern()`.
    pub fn to_pattern(&self, _localized: bool) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `udat_applyPattern()`.
    pub fn apply_pattern(&mut self, _localized: bool, _pattern: &[u16]) {
        match self.0 {}
    }

    /// A copy of the formatter's calendar (`udat_getCalendar()` + clone).
    pub fn calendar(&self) -> Result<Calendar, UErrorCode> {
        self.0.any()
    }

    /// `udat_setCalendar()`.
    pub fn set_calendar(&mut self, _cal: &Calendar) {
        match self.0 {}
    }

    /// `udat_isLenient()`.
    pub fn is_lenient(&self) -> bool {
        self.0.any()
    }

    /// `udat_setLenient()`.
    pub fn set_lenient(&mut self, _v: bool) {
        match self.0 {}
    }

    /// `udat_getLocaleByType()`.
    pub fn locale_by_type(&self, _ty: i32) -> Result<String, UErrorCode> {
        self.0.any()
    }

    /// `udat_setContext()`.
    pub fn set_context(&mut self, _value: i32) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// The formatter's own calendar, borrowed.
    pub fn own_calendar(&self) -> OwnCalendar<'_> {
        self.0.any()
    }

    /// `udat_parseCalendar()` into the formatter's own calendar.
    pub fn parse_own_calendar(
        &mut self,
        _text: &[u16],
        _pos: Option<&mut i32>,
    ) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `udat_parse()` with an optional position.
    pub fn parse_opt(&self, _text: &[u16], _pos: Option<&mut i32>) -> Result<f64, UErrorCode> {
        self.0.any()
    }
}

/// A borrowed view of the formatter's own calendar.
#[derive(Debug)]
pub struct OwnCalendar<'a> {
    cal: Calendar,
    _fmt: std::marker::PhantomData<&'a DateFormat>,
}

impl std::ops::Deref for OwnCalendar<'_> {
    type Target = Calendar;
    fn deref(&self) -> &Calendar {
        &self.cal
    }
}
