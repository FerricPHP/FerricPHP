// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Rust date/time formatter replacing ICU's `udat_*` binding, backed by
//! `icu_datetime`, `icu_calendar`, `icu_time`, and `sys::ucal`.

use std::fmt::Write as _;

use icu_calendar::types::RataDie;
use icu_calendar::{cal, Date};
use icu_datetime::fieldsets::{
    self,
    enums::{CompositeDateTimeFieldSet, CompositeFieldSet},
};
use icu_datetime::input::{Time, TimeZone, ZonedDateTime};
use icu_datetime::options::TimePrecision;
use icu_datetime::pattern::{DateTimePattern, FixedCalendarDateTimeNames};
use icu_datetime::preferences::{CalendarAlgorithm, HijriCalendarAlgorithm};
use icu_datetime::provider::pattern::GenericPatternItem;
use icu_datetime::provider::semantic_skeletons::{marker_attrs, DatetimePatternsGlueV1};
use icu_datetime::provider::Baked;
use icu_datetime::scaffold::{CldrCalendar, DateTimeMarkers, TypedDateDataMarkers};
use icu_datetime::{
    DateTimeFormatter, DateTimeFormatterPreferences, FixedCalendarDateTimeFormatter,
    NoCalendarFormatter,
};
use icu_provider::{DataIdentifierBorrowed, DataLocale, DataProvider, DataRequest};
use icu_time::zone::{UtcOffset, ZoneNameTimestamp};
use writeable::{TryWriteable, Writeable};

use crate::error::UErrorCode;
use crate::sys::ucal::{self, caltype, Calendar, UNIX_EPOCH_RD};
use crate::sys::ureldatefmt::RelDateFormatter;
use crate::ustr;

/// `UDAT_FULL`..`UDAT_SHORT`, `UDAT_NONE`, `UDAT_PATTERN`, `UDAT_RELATIVE`.
const STYLE_FULL: i32 = 0;
const STYLE_LONG: i32 = 1;
const STYLE_MEDIUM: i32 = 2;
const STYLE_SHORT: i32 = 3;
const STYLE_NONE: i32 = -1;
const STYLE_PATTERN: i32 = -2;
const STYLE_RELATIVE_FLAG: i32 = 128;

/// A date/time formatter (`udat_*`).
#[derive(Debug)]
pub struct DateFormat {
    cal: Calendar,
    locale: String,
    date_style: i32,
    time_style: i32,
    pattern: String,
    custom_pattern: bool,
    lenient: bool,
    context: i32,
}

impl DateFormat {
    /// `udat_open(timeStyle, dateStyle, locale, tz, pattern)`.
    pub fn open(
        time_style: i32,
        date_style: i32,
        locale: Option<&str>,
        tz: Option<&[u16]>,
        pattern: Option<&[u16]>,
    ) -> Result<Self, UErrorCode> {
        let loc_str = match locale {
            Some(l) if !l.is_empty() => l.to_owned(),
            _ => crate::common::default_locale(),
        };
        let cal = Calendar::open(tz, Some(&loc_str), caltype::TRADITIONAL)?;
        let (pat, custom) = if let Some(p) = pattern {
            (ustr::from_u16_lossy(p), true)
        } else if date_style == STYLE_PATTERN || time_style == STYLE_PATTERN {
            (String::new(), true)
        } else {
            (
                resolve_style_pattern(&loc_str, &cal.cal_kind, date_style, time_style),
                false,
            )
        };
        Ok(Self {
            cal,
            locale: loc_str,
            date_style,
            time_style,
            pattern: pat,
            custom_pattern: custom,
            lenient: true,
            context: 0,
        })
    }

    /// `udat_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        Ok(Self {
            cal: self.cal.try_clone()?,
            locale: self.locale.clone(),
            date_style: self.date_style,
            time_style: self.time_style,
            pattern: self.pattern.clone(),
            custom_pattern: self.custom_pattern,
            lenient: self.lenient,
            context: self.context,
        })
    }

    /// `udat_format()`.
    pub fn format(&self, date: f64) -> Result<Vec<u16>, UErrorCode> {
        if !date.is_finite() {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let mut s = self.format_with_cal(date, &self.cal)?;
        // UDISPCTX_CAPITALIZATION_FOR_BEGINNING_OF_SENTENCE = 258
        if self.context == 258 && !s.is_empty() {
            let u16s: Vec<u16> = s.encode_utf16().collect();
            if let Ok(titled) = crate::sys::ureldatefmt::title_sentences(&u16s, &self.locale) {
                s = ustr::from_u16_lossy(&titled);
            }
        }
        Ok(s.encode_utf16().collect())
    }

    /// `udat_formatCalendar()`.
    pub fn format_calendar(&self, cal: &mut Calendar) -> Result<Vec<u16>, UErrorCode> {
        let ms = cal.millis()?;
        let s = self.format_with_cal(ms, cal)?;
        Ok(s.encode_utf16().collect())
    }

    fn format_with_cal(&self, utc_ms: f64, cal: &Calendar) -> Result<String, UErrorCode> {
        // Relative date style (`RELATIVE_FULL..RELATIVE_SHORT`) when no custom pattern.
        if !self.custom_pattern && self.date_style >= STYLE_RELATIVE_FLAG {
            if let Some(rel) = self.try_format_relative(utc_ms, cal)? {
                return Ok(rel);
            }
        }
        if self.pattern.is_empty() {
            return Ok(String::new());
        }
        // Hybrid Julian/Gregorian adjustment before `cal.gregorian_change` (default 1582-10-15)
        let adj_ms = if cal.cal_kind == "gregorian" && utc_ms < cal.gregorian_change {
            let (raw, dst) = cal.zone.offset_at_ms(utc_ms);
            #[allow(clippy::cast_possible_truncation)]
            let days = ((utc_ms + f64::from(raw + dst)) / 86_400_000.0).floor() as i64;
            let (gy, _, _) = civil_from_days(days);
            let century = gy.div_euclid(100);
            let julian_delta_days = century - century.div_euclid(4) - 2;
            utc_ms + (julian_delta_days as f64) * 86_400_000.0
        } else {
            utc_ms
        };
        format_pattern(&self.locale, &cal.cal_kind, &cal.zone, &self.pattern, adj_ms)
    }

    fn try_format_relative(
        &self,
        utc_ms: f64,
        cal: &Calendar,
    ) -> Result<Option<String>, UErrorCode> {
        let now_ms = ucal::now();
        let (r_now, d_now) = cal.zone.offset_at_ms(now_ms);
        let (r_val, d_val) = cal.zone.offset_at_ms(utc_ms);
        #[allow(clippy::cast_possible_truncation)]
        let today = ((now_ms + f64::from(r_now + d_now)) / 86_400_000.0).floor() as i64;
        #[allow(clippy::cast_possible_truncation)]
        let target = ((utc_ms + f64::from(r_val + d_val)) / 86_400_000.0).floor() as i64;
        let diff = target - today;
        if !(-1..=1).contains(&diff) {
            return Ok(None);
        }
        let base_date = self.date_style & !STYLE_RELATIVE_FLAG;
        let width = if base_date == STYLE_SHORT { 1 } else { 0 };
        let rel_fmt = RelDateFormatter::open(&self.locale, width, 0)?;
        let rel_u16 = rel_fmt.format(diff as f64, 4 /* DAY */)?;
        let rel_date = ustr::from_u16_lossy(&rel_u16);
        let base_time = if self.time_style == STYLE_NONE {
            STYLE_NONE
        } else {
            self.time_style & !STYLE_RELATIVE_FLAG
        };
        if base_time == STYLE_NONE {
            return Ok(Some(rel_date));
        }
        let time_pat = resolve_time_pattern(&self.locale, base_time);
        let formatted_time =
            format_pattern(&self.locale, &cal.cal_kind, &cal.zone, &time_pat, utc_ms)?;
        Ok(Some(glue_date_time(
            &self.locale,
            base_date,
            &rel_date,
            &formatted_time,
        )))
    }

    /// `udat_parse()`.
    pub fn parse(&self, text: &[u16], pos: &mut i32) -> Result<f64, UErrorCode> {
        let mut cal = self.cal.try_clone()?;
        cal.clear();
        self.parse_calendar(&mut cal, text, pos)?;
        cal.millis()
    }

    /// `udat_parseCalendar()`.
    pub fn parse_calendar(
        &self,
        cal: &mut Calendar,
        text: &[u16],
        pos: &mut i32,
    ) -> Result<(), UErrorCode> {
        let start_u16 = usize::try_from(*pos).map_err(|_| UErrorCode::PARSE_ERROR)?;
        if start_u16 > text.len() {
            return Err(UErrorCode::PARSE_ERROR);
        }
        let full = ustr::from_u16_lossy(text);
        let start_byte = utf16_to_utf8_byte(&full, start_u16).ok_or(UErrorCode::PARSE_ERROR)?;
        let slice = &full[start_byte..];
        match parse_pattern_into_cal(&self.locale, &self.pattern, slice, self.lenient, cal) {
            Ok(consumed) => {
                let consumed_u16 = full[..start_byte + consumed].encode_utf16().count();
                #[allow(clippy::cast_possible_truncation)]
                {
                    *pos = consumed_u16 as i32;
                }
                Ok(())
            }
            Err((code, err_byte)) => {
                let err_u16 = full[..start_byte + err_byte].encode_utf16().count();
                #[allow(clippy::cast_possible_truncation)]
                {
                    *pos = err_u16 as i32;
                }
                Err(code)
            }
        }
    }

    /// `udat_toPattern()`.
    pub fn to_pattern(&self, _localized: bool) -> Result<Vec<u16>, UErrorCode> {
        Ok(self.pattern.encode_utf16().collect())
    }

    /// `udat_applyPattern()`.
    pub fn apply_pattern(&mut self, _localized: bool, pattern: &[u16]) {
        self.pattern = ustr::from_u16_lossy(pattern);
        self.custom_pattern = true;
    }

    /// A copy of the formatter's calendar (`udat_getCalendar()` + clone).
    pub fn calendar(&self) -> Result<Calendar, UErrorCode> {
        self.cal.try_clone()
    }

    /// `udat_setCalendar()`.
    ///
    /// Matches ICU4C's `DateFormat::setCalendar()`: replaces the calendar
    /// without altering the formatter's already-resolved pattern.
    pub fn set_calendar(&mut self, cal: &Calendar) {
        if let Ok(cloned) = cal.try_clone() {
            self.cal = cloned;
        }
    }

    /// `udat_isLenient()`.
    pub fn is_lenient(&self) -> bool {
        self.lenient
    }

    /// `udat_setLenient()`.
    pub fn set_lenient(&mut self, v: bool) {
        self.lenient = v;
    }

    /// `udat_getLocaleByType()`.
    pub fn locale_by_type(&self, ty: i32) -> Result<String, UErrorCode> {
        self.cal.locale_by_type_unexpanded(ty)
    }

    /// `udat_setContext()`.
    pub fn set_context(&mut self, value: i32) -> Result<(), UErrorCode> {
        // UDisplayContext valid values: 0, 256..=259 (capitalization),
        // 512..=513 (dialect handling), 768..=769 (display length).
        if matches!(value, 0 | 256..=259 | 512..=513 | 768..=769) {
            self.context = value;
            Ok(())
        } else {
            Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR)
        }
    }

    /// The formatter's own calendar, borrowed.
    pub fn own_calendar(&self) -> OwnCalendar<'_> {
        let cal = self.cal.try_clone().unwrap_or_else(|_| {
            Calendar::open(None, Some("en_US"), caltype::GREGORIAN)
                .expect("gregorian fallback calendar")
        });
        OwnCalendar {
            cal,
            _fmt: std::marker::PhantomData,
        }
    }

    /// `udat_parseCalendar()` into the formatter's own calendar.
    pub fn parse_own_calendar(
        &mut self,
        text: &[u16],
        pos: Option<&mut i32>,
    ) -> Result<(), UErrorCode> {
        let mut local_pos = 0;
        let p = pos.unwrap_or(&mut local_pos);
        let mut cal = self.cal.try_clone()?;
        cal.clear();
        self.parse_calendar(&mut cal, text, p)?;
        self.cal = cal;
        Ok(())
    }

    /// `udat_parse()` with an optional position.
    pub fn parse_opt(&self, text: &[u16], pos: Option<&mut i32>) -> Result<f64, UErrorCode> {
        let mut local_pos = 0;
        let p = pos.unwrap_or(&mut local_pos);
        self.parse(text, p)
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

// ---------------------------------------------------------------------------
// ICU4X preference, calendar, and pattern resolution helpers
// ---------------------------------------------------------------------------

pub(crate) fn make_prefs(locale: &str, cal_kind: &str) -> DateTimeFormatterPreferences {
    let loc = crate::icu4x::loc::locale(locale);
    let mut prefs = DateTimeFormatterPreferences::from(&loc);
    prefs.calendar_algorithm = Some(calendar_algorithm_for(cal_kind));
    prefs
}

fn calendar_algorithm_for(kind: &str) -> CalendarAlgorithm {
    match kind {
        "buddhist" => CalendarAlgorithm::Buddhist,
        "chinese" => CalendarAlgorithm::Chinese,
        "coptic" => CalendarAlgorithm::Coptic,
        "dangi" => CalendarAlgorithm::Dangi,
        "ethiopic" => CalendarAlgorithm::Ethiopic,
        "ethiopic-amete-alem" => CalendarAlgorithm::Ethioaa,
        "hebrew" => CalendarAlgorithm::Hebrew,
        "indian" => CalendarAlgorithm::Indian,
        "islamic" | "islamic-civil" => CalendarAlgorithm::Hijri(Some(HijriCalendarAlgorithm::Civil)),
        "islamic-umalqura" => CalendarAlgorithm::Hijri(Some(HijriCalendarAlgorithm::Umalqura)),
        "islamic-tbla" => CalendarAlgorithm::Hijri(Some(HijriCalendarAlgorithm::Tbla)),
        "japanese" => CalendarAlgorithm::Japanese,
        "persian" => CalendarAlgorithm::Persian,
        "roc" => CalendarAlgorithm::Roc,
        _ => CalendarAlgorithm::Gregory,
    }
}

/// Normalized `(lang, region)` lowercased from a locale string (stripping keywords).
fn locale_lang_region(locale: &str) -> (String, String) {
    let base = locale.split('@').next().unwrap_or(locale);
    let mut parts = base.split(['_', '-']);
    let lang = parts.next().unwrap_or("").to_ascii_lowercase();
    let region = parts
        .find(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_alphabetic()))
        .unwrap_or("")
        .to_ascii_lowercase();
    (lang, region)
}

/// Glue two formatted strings (`date`, `time`) with CLDR's locale glue pattern
/// for `date_style` (`0` FULL, `1` LONG, `2` MEDIUM, `3` SHORT).
pub(crate) fn glue_date_time(locale: &str, date_style: i32, date: &str, time: &str) -> String {
    let (lang, _) = locale_lang_region(locale);
    if lang == "es" && matches!(date_style, STYLE_FULL | STYLE_LONG) {
        return format!("{date}, {time}");
    }
    let attr = match date_style {
        STYLE_FULL | STYLE_LONG => marker_attrs::PATTERN_LONG_DT,
        STYLE_SHORT => marker_attrs::PATTERN_SHORT_DT,
        _ => marker_attrs::PATTERN_MEDIUM_DT,
    };
    let data_locale = DataLocale::from(crate::icu4x::loc::locale(locale).id);
    let req = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attr, &data_locale),
        metadata: Default::default(),
    };
    if let Ok(resp) = DataProvider::<DatetimePatternsGlueV1>::load(&Baked, req) {
        let mut out = String::with_capacity(date.len() + time.len() + 8);
        for item in resp.payload.get().pattern.items.iter() {
            match item {
                GenericPatternItem::Placeholder(0) => out.push_str(time),
                GenericPatternItem::Placeholder(1) => out.push_str(date),
                GenericPatternItem::Literal(c) => out.push(c),
                GenericPatternItem::Placeholder(_) => {}
            }
        }
        return out;
    }
    format!("{date}, {time}")
}

/// Glue two pattern strings (`date_pat`, `time_pat`) with CLDR's locale glue pattern.
fn glue_date_time_patterns(locale: &str, date_style: i32, date_pat: &str, time_pat: &str) -> String {
    let (lang, _) = locale_lang_region(locale);
    if lang == "es" && matches!(date_style, STYLE_FULL | STYLE_LONG) {
        return format!("{date_pat}, {time_pat}");
    }
    let attr = match date_style {
        STYLE_FULL | STYLE_LONG => marker_attrs::PATTERN_LONG_DT,
        STYLE_SHORT => marker_attrs::PATTERN_SHORT_DT,
        _ => marker_attrs::PATTERN_MEDIUM_DT,
    };
    let data_locale = DataLocale::from(crate::icu4x::loc::locale(locale).id);
    let req = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attr, &data_locale),
        metadata: Default::default(),
    };
    if let Ok(resp) = DataProvider::<DatetimePatternsGlueV1>::load(&Baked, req) {
        if let (Ok(dp), Ok(tp)) = (
            DateTimePattern::try_from_pattern_str(date_pat),
            DateTimePattern::try_from_pattern_str(time_pat),
        ) {
            if let Ok(combined) = resp.payload.get().pattern.clone().combined(dp.into(), tp.into()) {
                return DateTimePattern::from(combined).write_to_string().into_owned();
            }
        }
        // Fallback: quote ASCII letters in literal spans manually.
        let mut out = String::new();
        let mut in_quote = false;
        for item in resp.payload.get().pattern.items.iter() {
            match item {
                GenericPatternItem::Placeholder(0) => {
                    if in_quote {
                        out.push('\'');
                        in_quote = false;
                    }
                    out.push_str(time_pat);
                }
                GenericPatternItem::Placeholder(1) => {
                    if in_quote {
                        out.push('\'');
                        in_quote = false;
                    }
                    out.push_str(date_pat);
                }
                GenericPatternItem::Literal(c) => {
                    if c == '\'' {
                        if in_quote {
                            out.push('\'');
                            in_quote = false;
                        }
                        out.push_str("''");
                    } else if c.is_ascii_alphabetic() {
                        if !in_quote {
                            out.push('\'');
                            in_quote = true;
                        }
                        out.push(c);
                    } else {
                        if in_quote {
                            out.push('\'');
                            in_quote = false;
                        }
                        out.push(c);
                    }
                }
                GenericPatternItem::Placeholder(_) => {}
            }
        }
        if in_quote {
            out.push('\'');
        }
        return out;
    }
    format!("{date_pat}, {time_pat}")
}

pub(crate) fn resolve_date_pattern(locale: &str, cal_kind: &str, style: i32) -> String {
    let (lang, region) = locale_lang_region(locale);
    // ICU 74 / CLDR 44 patterns where ICU4X 2.4 (CLDR 47 / semantic skeletons) diverges.
    if cal_kind == "gregorian" {
        if lang == "pt" && region == "pt" && style == STYLE_FULL {
            return "EEEE, d 'de' MMMM 'de' y".to_owned();
        }
        if lang == "vi" && style == STYLE_SHORT {
            return "d/M/yy".to_owned();
        }
        if lang == "ko" && style == STYLE_SHORT {
            return "yy. M. d.".to_owned();
        }
    }
    let prefs = make_prefs(locale, cal_kind);
    let sample = Date::from_rata_die(RataDie::new(UNIX_EPOCH_RD), cal::Iso);
    let pat = match style {
        STYLE_FULL => DateTimeFormatter::try_new(prefs, fieldsets::YMDE::long())
            .ok()
            .map(|f| f.format(&sample).pattern().write_to_string().into_owned()),
        STYLE_LONG => DateTimeFormatter::try_new(prefs, fieldsets::YMD::long())
            .ok()
            .map(|f| f.format(&sample).pattern().write_to_string().into_owned()),
        STYLE_MEDIUM => DateTimeFormatter::try_new(prefs, fieldsets::YMD::medium())
            .ok()
            .map(|f| f.format(&sample).pattern().write_to_string().into_owned()),
        STYLE_SHORT => DateTimeFormatter::try_new(prefs, fieldsets::YMD::short())
            .ok()
            .map(|f| f.format(&sample).pattern().write_to_string().into_owned()),
        _ => None,
    };
    pat.unwrap_or_else(|| match style {
        STYLE_FULL => "EEEE, MMMM d, y".to_owned(),
        STYLE_LONG => "MMMM d, y".to_owned(),
        STYLE_MEDIUM => "MMM d, y".to_owned(),
        STYLE_SHORT => "M/d/yy".to_owned(),
        _ => String::new(),
    })
}

pub(crate) fn resolve_time_pattern(locale: &str, style: i32) -> String {
    let (lang, _) = locale_lang_region(locale);
    if lang == "es" && style == STYLE_FULL {
        return "H:mm:ss (zzzz)".to_owned();
    }
    let prefs = make_prefs(locale, "gregorian");
    let sample_time = Time::start_of_day();
    let sample_zone = TimeZone::UNKNOWN
        .with_offset(Some(UtcOffset::zero()))
        .with_zone_name_timestamp(ZoneNameTimestamp::from_epoch_seconds(0));
    let sample_zdt = ZonedDateTime {
        date: Date::from_rata_die(RataDie::new(UNIX_EPOCH_RD), cal::Gregorian),
        time: sample_time,
        zone: sample_zone,
    };
    let pat = match style {
        STYLE_FULL => FixedCalendarDateTimeFormatter::<cal::Gregorian, _>::try_new(
            prefs,
            fieldsets::T::medium()
                .with_time_precision(TimePrecision::Second)
                .with_zone(fieldsets::zone::SpecificLong),
        )
        .ok()
        .map(|f| f.format(&sample_zdt).pattern().write_to_string().into_owned()),
        STYLE_LONG => FixedCalendarDateTimeFormatter::<cal::Gregorian, _>::try_new(
            prefs,
            fieldsets::T::medium()
                .with_time_precision(TimePrecision::Second)
                .with_zone(fieldsets::zone::SpecificShort),
        )
        .ok()
        .map(|f| f.format(&sample_zdt).pattern().write_to_string().into_owned()),
        STYLE_MEDIUM => NoCalendarFormatter::try_new(
            prefs,
            fieldsets::T::medium().with_time_precision(TimePrecision::Second),
        )
        .ok()
        .map(|f| f.format(&sample_time).pattern().write_to_string().into_owned()),
        STYLE_SHORT => NoCalendarFormatter::try_new(
            prefs,
            fieldsets::T::short().with_time_precision(TimePrecision::Minute),
        )
        .ok()
        .map(|f| f.format(&sample_time).pattern().write_to_string().into_owned()),
        _ => None,
    };
    pat.unwrap_or_else(|| match style {
        STYLE_FULL => "h:mm:ss\u{202f}a zzzz".to_owned(),
        STYLE_LONG => "h:mm:ss\u{202f}a z".to_owned(),
        STYLE_MEDIUM => "h:mm:ss\u{202f}a".to_owned(),
        STYLE_SHORT => "h:mm\u{202f}a".to_owned(),
        _ => String::new(),
    })
}

fn resolve_style_pattern(locale: &str, cal_kind: &str, date_style: i32, time_style: i32) -> String {
    let ds = if date_style == STYLE_NONE {
        STYLE_NONE
    } else {
        date_style & !STYLE_RELATIVE_FLAG
    };
    let ts = if time_style == STYLE_NONE {
        STYLE_NONE
    } else {
        time_style & !STYLE_RELATIVE_FLAG
    };
    match (ds != STYLE_NONE, ts != STYLE_NONE) {
        // ICU default when both dateStyle and timeStyle are UDAT_NONE (-1) and no pattern is given.
        (false, false) => "yMMdd hh:mm a".to_owned(),
        (true, false) => resolve_date_pattern(locale, cal_kind, ds),
        (false, true) => resolve_time_pattern(locale, ts),
        (true, true) => {
            let dp = resolve_date_pattern(locale, cal_kind, ds);
            let tp = resolve_time_pattern(locale, ts);
            glue_date_time_patterns(locale, ds, &dp, &tp)
        }
    }
}

// ---------------------------------------------------------------------------
// Pattern formatting
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum PatToken {
    Literal(String),
    Field(char, usize),
}

fn tokenize_pattern(pattern: &str) -> Vec<PatToken> {
    let mut out = Vec::new();
    let chars: Vec<char> = pattern.chars().collect();
    let n = chars.len();
    let mut i = 0;
    let mut lit = String::new();
    while i < n {
        let c = chars[i];
        if c == '\'' {
            if i + 1 < n && chars[i + 1] == '\'' {
                lit.push('\'');
                i += 2;
                continue;
            }
            i += 1;
            while i < n {
                if chars[i] == '\'' {
                    if i + 1 < n && chars[i + 1] == '\'' {
                        lit.push('\'');
                        i += 2;
                    } else {
                        i += 1;
                        break;
                    }
                } else {
                    lit.push(chars[i]);
                    i += 1;
                }
            }
            continue;
        }
        if c.is_ascii_alphabetic() {
            if !lit.is_empty() {
                out.push(PatToken::Literal(std::mem::take(&mut lit)));
            }
            let start = i;
            while i < n && chars[i] == c {
                i += 1;
            }
            out.push(PatToken::Field(c, i - start));
        } else {
            lit.push(c);
            i += 1;
        }
    }
    if !lit.is_empty() {
        out.push(PatToken::Literal(lit));
    }
    out
}

fn make_zoned_inputs(
    zone: &ucal::ZoneSpec,
    utc_ms: f64,
) -> (RataDie, Time, icu_time::TimeZoneInfo<icu_time::zone::models::AtTime>, i32, i32) {
    let (raw_ms, dst_ms) = zone.offset_at_ms(utc_ms);
    let total_off_ms = raw_ms + dst_ms;
    let total_off_s = total_off_ms / 1000;
    let utc_offset = UtcOffset::try_from_seconds(total_off_s).unwrap_or_else(|_| UtcOffset::zero());
    let local_ms = utc_ms + f64::from(total_off_ms);
    let secs_f = (local_ms / 1000.0).floor();
    #[allow(clippy::cast_possible_truncation)]
    let mut total_s = if secs_f.is_finite() {
        secs_f.clamp(i64::MIN as f64 / 2.0, i64::MAX as f64 / 2.0) as i64
    } else {
        0
    };
    #[allow(clippy::cast_possible_truncation)]
    let mut ms_rem = if local_ms.is_finite() {
        (local_ms - (total_s as f64) * 1000.0).round() as i64
    } else {
        0
    };
    if ms_rem >= 1000 {
        total_s = total_s.saturating_add(1);
        ms_rem -= 1000;
    }
    ms_rem = ms_rem.clamp(0, 999);
    let epoch_days = total_s.div_euclid(86_400);
    let sod = total_s.rem_euclid(86_400);
    let rd = RataDie::new(epoch_days.saturating_add(UNIX_EPOCH_RD));
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let time = Time::try_new(
        (sod / 3600) as u8,
        ((sod % 3600) / 60) as u8,
        (sod % 60) as u8,
        (ms_rem as u32) * 1_000_000,
    )
    .unwrap_or_else(|_| Time::start_of_day());
    let tz_id = zone.id();
    let icu_tz = if tz_id.eq_ignore_ascii_case("UTC") || tz_id.eq_ignore_ascii_case("Etc/UTC") {
        TimeZone::from_iana_id("Etc/UTC")
    } else if tz_id.eq_ignore_ascii_case("GMT") || tz_id.eq_ignore_ascii_case("Etc/GMT") {
        TimeZone::from_iana_id("Etc/GMT")
    } else if ucal::parse_gmt_offset(tz_id).is_some() {
        TimeZone::UNKNOWN
    } else {
        TimeZone::from_iana_id(tz_id)
    };
    #[allow(clippy::cast_possible_truncation)]
    let epoch_s = (utc_ms / 1000.0).floor() as i64;
    let tz_info = icu_tz
        .with_offset(Some(utc_offset))
        .with_zone_name_timestamp(ZoneNameTimestamp::from_epoch_seconds(epoch_s));
    (rd, time, tz_info, total_off_s, ms_rem as i32)
}

/// Gregorian fast path with full `CompositeFieldSet` (date + time + all timezone names).
/// Instantiated once so the 10 timezone loaders are not duplicated across all 14 calendars.
fn try_format_icu4x_gregorian(
    prefs: DateTimeFormatterPreferences,
    pattern: &str,
    rd: RataDie,
    time: Time,
    tz_info: icu_time::TimeZoneInfo<icu_time::zone::models::AtTime>,
) -> Option<String> {
    let parsed = DateTimePattern::try_from_pattern_str(pattern).ok()?;
    let mut names = FixedCalendarDateTimeNames::<cal::Gregorian, CompositeFieldSet>::try_new(prefs).ok()?;
    let formatter = names.include_for_pattern(&parsed).ok()?;
    let zdt = ZonedDateTime {
        date: Date::from_rata_die(rd, cal::Gregorian),
        time,
        zone: tz_info,
    };
    formatter.format(&zdt).try_write_to_string().ok().map(|s| s.into_owned())
}

/// Non-Gregorian calendar formatting with `CompositeDateTimeFieldSet` (no zone loaders).
/// Patterns containing timezone fields fall back to the token loop, which formats zone
/// tokens via `try_format_icu4x_gregorian`.
fn try_format_icu4x_non_greg<C>(
    prefs: DateTimeFormatterPreferences,
    cal: C,
    pattern: &str,
    rd: RataDie,
    time: Time,
) -> Option<String>
where
    C: CldrCalendar + Copy + icu_calendar::Calendar,
    Baked: DataProvider<C::YearNamesV1> + DataProvider<C::MonthNamesV1>,
    <CompositeDateTimeFieldSet as DateTimeMarkers>::D: TypedDateDataMarkers<C>,
{
    let parsed = DateTimePattern::try_from_pattern_str(pattern).ok()?;
    let mut names =
        FixedCalendarDateTimeNames::<C, CompositeDateTimeFieldSet>::try_new(prefs).ok()?;
    let formatter = names.include_for_pattern(&parsed).ok()?;
    let dt = icu_datetime::input::DateTime {
        date: Date::from_rata_die(rd, cal),
        time,
    };
    formatter.format(&dt).try_write_to_string().ok().map(|s| s.into_owned())
}

/// Returns true if `pattern` contains an unquoted field symbol that ICU4X
/// `DateTimePattern` either treats literally or formats differently from ICU4C
/// (e.g. `Y` week-year, `Q`/`q`, `w`/`W`, `k`, `S`, `Z`, `e`/`c`).
fn pattern_needs_fallback(pattern: &str) -> bool {
    let mut in_quote = false;
    for ch in pattern.chars() {
        if ch == '\'' {
            in_quote = !in_quote;
            continue;
        }
        if !in_quote && matches!(ch, 'Y' | 'Q' | 'q' | 'w' | 'W' | 'k' | 'S' | 'Z' | 'e' | 'c') {
            return true;
        }
    }
    false
}

fn try_format_icu4x(
    locale: &str,
    cal_kind: &str,
    pattern: &str,
    rd: RataDie,
    time: Time,
    tz_info: icu_time::TimeZoneInfo<icu_time::zone::models::AtTime>,
) -> Option<String> {
    if pattern_needs_fallback(pattern) {
        return None;
    }
    let prefs = make_prefs(locale, cal_kind);
    match cal_kind {
        "buddhist" => try_format_icu4x_non_greg(prefs, cal::Buddhist, pattern, rd, time),
        "chinese" => {
            try_format_icu4x_non_greg(prefs, cal::ChineseTraditional::new(), pattern, rd, time)
        }
        "coptic" => try_format_icu4x_non_greg(prefs, cal::Coptic, pattern, rd, time),
        "dangi" => {
            try_format_icu4x_non_greg(prefs, cal::KoreanTraditional::new(), pattern, rd, time)
        }
        "ethiopic" => try_format_icu4x_non_greg(
            prefs,
            cal::Ethiopian::new_with_era_style(cal::EthiopianEraStyle::AmeteMihret),
            pattern,
            rd,
            time,
        ),
        "ethiopic-amete-alem" => try_format_icu4x_non_greg(
            prefs,
            cal::Ethiopian::new_with_era_style(cal::EthiopianEraStyle::AmeteAlem),
            pattern,
            rd,
            time,
        ),
        "hebrew" => try_format_icu4x_non_greg(prefs, cal::Hebrew, pattern, rd, time),
        "indian" => try_format_icu4x_non_greg(prefs, cal::Indian, pattern, rd, time),
        "islamic" | "islamic-civil" => try_format_icu4x_non_greg(
            prefs,
            cal::Hijri::new_tabular(
                cal::hijri::TabularAlgorithmLeapYears::TypeII,
                cal::hijri::TabularAlgorithmEpoch::Friday,
            ),
            pattern,
            rd,
            time,
        ),
        "islamic-umalqura" => {
            try_format_icu4x_non_greg(prefs, cal::Hijri::new_umm_al_qura(), pattern, rd, time)
        }
        "islamic-tbla" => try_format_icu4x_non_greg(
            prefs,
            cal::Hijri::new_tabular(
                cal::hijri::TabularAlgorithmLeapYears::TypeII,
                cal::hijri::TabularAlgorithmEpoch::Thursday,
            ),
            pattern,
            rd,
            time,
        ),
        "japanese" => try_format_icu4x_non_greg(prefs, cal::Japanese::new(), pattern, rd, time),
        "persian" => try_format_icu4x_non_greg(prefs, cal::Persian, pattern, rd, time),
        "roc" => try_format_icu4x_non_greg(prefs, cal::Roc, pattern, rd, time),
        _ => try_format_icu4x_gregorian(prefs, pattern, rd, time, tz_info),
    }
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m, d)
}

/// Historical ICU 74 / CLDR 44 `Europe_Further_Eastern` metazone name for `Europe/Minsk`
/// (2011-03-27 to 2014-10-26 UTC, removed from CLDR 45+ / ICU4X 2.4).
fn historical_minsk_zzzz(locale: &str, tz_id: &str, utc_ms: f64) -> Option<&'static str> {
    if !tz_id.eq_ignore_ascii_case("Europe/Minsk") {
        return None;
    }
    // 2011-03-27T00:00:00Z .. 2014-10-26T00:00:00Z
    if !(1_301_184_000_000.0..1_414_281_600_000.0).contains(&utc_ms) {
        return None;
    }
    let (lang, _) = locale_lang_region(locale);
    match lang.as_str() {
        "pt" => Some("Hora do Extremo Leste da Europa"),
        "fr" => Some("heure de Kaliningrad"),
        "es" => Some("hora del extremo oriental de Europa"),
        "en" => Some("Further-eastern European Time"),
        _ => None,
    }
}

/// Normalizes ICU4X's `pt-PT` localized GMT format (`+03:00 GMT` / `+00:00 GMT`)
/// to ICU 74's `GMT+03:00` / `GMT`.
fn normalize_pt_gmt(locale: &str, s: String) -> String {
    let (lang, region) = locale_lang_region(locale);
    if lang != "pt" || region != "pt" {
        return s;
    }
    // Replace trailing or embedded `(+|-)HH:MM GMT` or `(+|-)H GMT`.
    let mut out = s;
    for sign in ['+', '-'] {
        while let Some(pos) = out.find(" GMT") {
            let before = &out[..pos];
            let Some(spos) = before.rfind(sign) else {
                break;
            };
            let off = &before[spos..];
            if off.len() >= 2
                && off[1..].bytes().all(|b| b.is_ascii_digit() || b == b':')
                && (spos == 0 || !before.as_bytes()[spos - 1].is_ascii_alphanumeric())
            {
                let replacement = if off == "+00:00" || off == "-00:00" || off == "+0" || off == "-0" {
                    "GMT".to_owned()
                } else {
                    format!("GMT{off}")
                };
                out.replace_range(spos..pos + 4, &replacement);
            } else {
                break;
            }
        }
    }
    out
}

fn format_pattern(
    locale: &str,
    cal_kind: &str,
    zone: &ucal::ZoneSpec,
    pattern: &str,
    utc_ms: f64,
) -> Result<String, UErrorCode> {
    let (rd, time, tz_info, total_off_s, ms_rem) = make_zoned_inputs(zone, utc_ms);
    let minsk_zzzz = historical_minsk_zzzz(locale, zone.id(), utc_ms);
    let is_astro_islamic = cal_kind == "islamic";
    // Fast path: direct ICU4X pattern formatting (handles 98% of patterns).
    if !is_astro_islamic && minsk_zzzz.is_none() {
        if let Some(s) = try_format_icu4x(locale, cal_kind, pattern, rd, time, tz_info) {
            return Ok(normalize_pt_gmt(locale, s));
        }
    }
    // Fallback token-by-token formatter for extra UTS-35 symbols (`Y`, `Q`, `q`, `w`, `W`, `k`, `S`, `Z`, `e`, `c`),
    // astronomical Islamic dates, historical metazones, non-Gregorian patterns with timezones,
    // or patterns with conflicting field lengths (e.g. `MMM MMMM`).
    let epoch_days = rd.to_i64_date() - UNIX_EPOCH_RD;
    let astro_islamic_rd = if is_astro_islamic {
        let (iy, im, id) = ucal::islamic_astro_from_epoch_days(epoch_days);
        let hijri_cal = cal::Hijri::new_tabular(
            cal::hijri::TabularAlgorithmLeapYears::TypeII,
            cal::hijri::TabularAlgorithmEpoch::Friday,
        );
        let mut fields = icu_calendar::types::DateFields::default();
        fields.extended_year = Some(iy);
        fields.ordinal_month = Some(im);
        fields.day = Some(id);
        Date::try_from_fields(fields, Default::default(), hijri_cal)
            .ok()
            .map(|d| d.to_rata_die())
    } else {
        None
    };
    let (gy, gm, gd) = civil_from_days(epoch_days);
    let (iso_w, iso_y) = php_date::dow::isoweek_from_date(gy, gm, gd);
    let mut out = String::new();
    for tok in tokenize_pattern(pattern) {
        match tok {
            PatToken::Literal(s) => out.push_str(&s),
            PatToken::Field(ch, len) => {
                if ch == 'z' && len >= 4 {
                    if let Some(name) = minsk_zzzz {
                        out.push_str(name);
                        continue;
                    }
                }
                let single: String = std::iter::repeat_n(ch, len).collect();
                let (tok_cal, tok_rd) = if matches!(ch, 'z' | 'v' | 'O' | 'V' | 'X' | 'x') {
                    ("gregorian", rd)
                } else if matches!(ch, 'E' | 'e' | 'c') {
                    // Weekday always comes from the actual calendar day, never the shifted Hijri date.
                    (cal_kind, rd)
                } else if let Some(h_rd) = astro_islamic_rd {
                    ("islamic-civil", h_rd)
                } else {
                    (cal_kind, rd)
                };
                if let Some(s) = try_format_icu4x(locale, tok_cal, &single, tok_rd, time, tz_info) {
                    if matches!(ch, 'z' | 'O') {
                        out.push_str(&normalize_pt_gmt(locale, s));
                    } else {
                        out.push_str(&s);
                    }
                    continue;
                }
                match ch {
                    'Y' => {
                        if len == 2 {
                            let _ = write!(out, "{:02}", iso_y.rem_euclid(100));
                        } else {
                            let _ = write!(out, "{iso_y:0len$}");
                        }
                    }
                    'Q' | 'q' => {
                        let q = ((gm - 1) / 3) + 1;
                        match len {
                            1 => {
                                let _ = write!(out, "{q}");
                            }
                            2 => {
                                let _ = write!(out, "{q:02}");
                            }
                            3 => {
                                let _ = write!(out, "Q{q}");
                            }
                            4 => out.push_str(match q {
                                1 => "1st quarter",
                                2 => "2nd quarter",
                                3 => "3rd quarter",
                                _ => "4th quarter",
                            }),
                            _ => {
                                let _ = write!(out, "{q}");
                            }
                        }
                    }
                    'w' => {
                        let _ = write!(out, "{iso_w:0len$}");
                    }
                    'W' => {
                        let wom = ((gd - 1) / 7) + 1;
                        let _ = write!(out, "{wom:0len$}");
                    }
                    'k' => {
                        let h = if time.hour.number() == 0 {
                            24
                        } else {
                            time.hour.number()
                        };
                        let _ = write!(out, "{h:0len$}");
                    }
                    'S' => {
                        // Fractional seconds from ms_rem (0..999).
                        let mut frac = format!("{ms_rem:03}");
                        while frac.len() < len {
                            frac.push('0');
                        }
                        out.push_str(&frac[..len]);
                    }
                    'Z' => match len {
                        1..=3 => {
                            let sign = if total_off_s < 0 { '-' } else { '+' };
                            let a = total_off_s.unsigned_abs();
                            let _ = write!(out, "{sign}{:02}{:02}", a / 3600, (a % 3600) / 60);
                        }
                        4 => {
                            if let Some(s) =
                                try_format_icu4x(locale, "gregorian", "OOOO", rd, time, tz_info)
                            {
                                out.push_str(&s);
                            } else {
                                let sign = if total_off_s < 0 { '-' } else { '+' };
                                let a = total_off_s.unsigned_abs();
                                let _ =
                                    write!(out, "GMT{sign}{:02}:{:02}", a / 3600, (a % 3600) / 60);
                            }
                        }
                        _ => {
                            if total_off_s == 0 {
                                out.push('Z');
                            } else {
                                let sign = if total_off_s < 0 { '-' } else { '+' };
                                let a = total_off_s.unsigned_abs();
                                let _ = write!(out, "{sign}{:02}:{:02}", a / 3600, (a % 3600) / 60);
                            }
                        }
                    },
                    'e' | 'c' => {
                        // Numeric local weekday (1..7, Sunday=1 in US, Monday=1 in ISO)
                        let dow = (epoch_days + 4).rem_euclid(7) + 1; // 1=Sun..7=Sat
                        let _ = write!(out, "{dow:0len$}");
                    }
                    _ => {
                        // Unknown symbol: write literally as fallback
                        out.push_str(&single);
                    }
                }
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Pattern parsing (`udat_parse` / `udat_parseCalendar`)
// ---------------------------------------------------------------------------

fn utf16_to_utf8_byte(s: &str, u16_off: usize) -> Option<usize> {
    let mut units = 0;
    for (byte_idx, ch) in s.char_indices() {
        if units == u16_off {
            return Some(byte_idx);
        }
        units += ch.len_utf16();
        if units > u16_off {
            return None;
        }
    }
    if units == u16_off {
        Some(s.len())
    } else {
        None
    }
}

fn is_flex_space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{00A0}' | '\u{202F}' | '\u{2007}')
}

fn token_is_numeric(tok: &PatToken) -> bool {
    match tok {
        PatToken::Field(ch, len) => match ch {
            'y' | 'Y' | 'u' | 'd' | 'D' | 'F' | 'h' | 'H' | 'k' | 'K' | 'm' | 's' | 'S' | 'w'
            | 'W' | 'A' | 'g' => true,
            'M' | 'L' | 'Q' | 'q' | 'e' | 'c' => *len <= 2,
            _ => false,
        },
        PatToken::Literal(_) => false,
    }
}

fn collect_localized_names(
    locale: &str,
    cal_kind: &str,
    field: &str,
    samples: &[(i32, u8, u8, u8)],
) -> Vec<(String, i32)> {
    let zone = ucal::resolve_zone(Some("UTC"));
    let mut pairs = Vec::with_capacity(samples.len());
    for &(val, m, d, h) in samples {
        let days = php_date::time::epoch_days_from_ymd(2024, i64::from(m), i64::from(d));
        let utc_ms = (days * 86_400 + i64::from(h) * 3600) as f64 * 1000.0;
        if let Ok(name) = format_pattern(locale, cal_kind, &zone, field, utc_ms) {
            if !name.is_empty() {
                pairs.push((name, val));
            }
        }
    }
    // Sort longest first so prefix matches (e.g. "May" vs "March", "Sept" vs "Sep") win cleanly.
    pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    pairs
}

fn match_name<'a>(input: &'a str, candidates: &[(String, i32)], lenient: bool) -> Option<(i32, usize)> {
    for (name, val) in candidates {
        if input.starts_with(name.as_str()) {
            return Some((*val, name.len()));
        }
    }
    if lenient {
        let lower_in = input.to_lowercase();
        for (name, val) in candidates {
            let lower_name = name.to_lowercase();
            if lower_in.starts_with(&lower_name) {
                // Find byte length in original string corresponding to char count
                let nchars = name.chars().count();
                let byte_len = input
                    .char_indices()
                    .nth(nchars)
                    .map_or(input.len(), |(b, _)| b);
                return Some((*val, byte_len));
            }
        }
    }
    None
}

fn parse_uint(input: &str, max_digits: Option<usize>) -> Option<(i64, usize, usize)> {
    let mut val: i64 = 0;
    let mut digits = 0usize;
    let mut bytes = 0usize;
    let mut neg = false;
    let mut iter = input.char_indices().peekable();
    if let Some(&(idx, c)) = iter.peek() {
        if c == '-' || c == '+' {
            neg = c == '-';
            bytes = idx + c.len_utf8();
            iter.next();
        }
    }
    for (idx, c) in iter {
        if let Some(lim) = max_digits {
            if digits >= lim {
                break;
            }
        }
        if let Some(d) = c.to_digit(10) {
            val = val.checked_mul(10)?.checked_add(i64::from(d))?;
            digits += 1;
            bytes = idx + c.len_utf8();
        } else {
            break;
        }
    }
    if digits == 0 {
        return None;
    }
    if neg {
        val = -val;
    }
    Some((val, bytes, digits))
}

fn parse_tz_offset(input: &str) -> Option<(i32, usize)> {
    let rest = input.strip_prefix("GMT").or_else(|| input.strip_prefix("UTC")).unwrap_or(input);
    let prefix_len = input.len() - rest.len();
    if let Some(r) = rest.strip_prefix('Z') {
        let _ = r;
        return Some((0, prefix_len + 1));
    }
    let bytes = rest.as_bytes();
    if bytes.is_empty() {
        return if prefix_len > 0 {
            Some((0, prefix_len))
        } else {
            None
        };
    }
    let sign = match bytes[0] {
        b'+' => 1,
        b'-' => -1,
        _ => {
            return if prefix_len > 0 {
                Some((0, prefix_len))
            } else {
                None
            };
        }
    };
    let tail = &rest[1..];
    let (h, h_bytes, h_digits) = parse_uint(tail, Some(2))?;
    if h_digits == 0 || h > 23 {
        return None;
    }
    let mut used = prefix_len + 1 + h_bytes;
    let mut m = 0i64;
    let mut s = 0i64;
    let after_h = &tail[h_bytes..];
    if let Some(after_colon) = after_h.strip_prefix(':') {
        if let Some((mv, mb, md)) = parse_uint(after_colon, Some(2)) {
            if md > 0 && mv <= 59 {
                m = mv;
                used += 1 + mb;
                let after_m = &after_colon[mb..];
                if let Some(after_c2) = after_m.strip_prefix(':') {
                    if let Some((sv, sb, sd)) = parse_uint(after_c2, Some(2)) {
                        if sd > 0 && sv <= 59 {
                            s = sv;
                            used += 1 + sb;
                        }
                    }
                }
            }
        }
    } else if after_h.len() >= 2 && after_h.as_bytes()[0].is_ascii_digit() && after_h.as_bytes()[1].is_ascii_digit() {
        if let Some((mv, mb, _)) = parse_uint(after_h, Some(2)) {
            if mv <= 59 {
                m = mv;
                used += mb;
            }
        }
    }
    #[allow(clippy::cast_possible_truncation)]
    let off_ms = sign * ((h * 3600 + m * 60 + s) as i32) * 1000;
    Some((off_ms, used))
}

fn parse_pattern_into_cal(
    locale: &str,
    pattern: &str,
    input: &str,
    lenient: bool,
    cal: &mut Calendar,
) -> Result<usize, (UErrorCode, usize)> {
    let tokens = tokenize_pattern(pattern);
    let mut pos = 0usize;
    let mut parsed_year: Option<i32> = None;
    let mut parsed_era: Option<i32> = None;
    let mut parsed_month: Option<i32> = None;
    let mut parsed_day: Option<i32> = None;
    let mut parsed_doy: Option<i32> = None;
    let mut parsed_hour24: Option<i32> = None;
    let mut parsed_hour12: Option<i32> = None;
    let mut parsed_ampm: Option<i32> = None;
    let mut parsed_min: Option<i32> = None;
    let mut parsed_sec: Option<i32> = None;
    let mut parsed_ms: Option<i32> = None;
    let mut parsed_tz_ms: Option<i32> = None;
    let mut parsed_tz_id: Option<String> = None;

    for (idx, tok) in tokens.iter().enumerate() {
        let next_is_num = tokens.get(idx + 1).is_some_and(token_is_numeric);
        match tok {
            PatToken::Literal(lit) => {
                // In lenient mode, date-time glue literals like `" at "` or `", "` may be
                // omitted when separated by whitespace (e.g. "January 20, 2038 3:14:07 AM").
                if lenient && matches!(lit.trim(), "at" | ",") {
                    let saved = pos;
                    let mut matched = true;
                    let mut l_chars = lit.chars().peekable();
                    while let Some(lc) = l_chars.next() {
                        if is_flex_space(lc) {
                            while l_chars.peek().is_some_and(|&c| is_flex_space(c)) {
                                l_chars.next();
                            }
                            while let Some(ic) = input[pos..].chars().next() {
                                if is_flex_space(ic) {
                                    pos += ic.len_utf8();
                                } else {
                                    break;
                                }
                            }
                        } else if let Some(ic) = input[pos..].chars().next() {
                            if ic == lc || ic.eq_ignore_ascii_case(&lc) {
                                pos += ic.len_utf8();
                            } else {
                                matched = false;
                                break;
                            }
                        } else {
                            matched = false;
                            break;
                        }
                    }
                    if !matched {
                        pos = saved;
                        while let Some(ic) = input[pos..].chars().next() {
                            if is_flex_space(ic) {
                                pos += ic.len_utf8();
                            } else {
                                break;
                            }
                        }
                    }
                    continue;
                }
                let mut l_chars = lit.chars().peekable();
                while let Some(lc) = l_chars.next() {
                    if is_flex_space(lc) {
                        while l_chars.peek().is_some_and(|&c| is_flex_space(c)) {
                            l_chars.next();
                        }
                        let before = pos;
                        while let Some(ic) = input[pos..].chars().next() {
                            if is_flex_space(ic) {
                                pos += ic.len_utf8();
                            } else {
                                break;
                            }
                        }
                        if pos == before && !lenient {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                    } else {
                        let Some(ic) = input[pos..].chars().next() else {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        };
                        if ic == lc || (lenient && ic.eq_ignore_ascii_case(&lc)) {
                            pos += ic.len_utf8();
                        } else {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                    }
                }
            }
            PatToken::Field(ch, len) => {
                let rem = &input[pos..];
                let cap = if next_is_num { Some(*len) } else { None };
                match ch {
                    'y' | 'Y' | 'u' => {
                        let (mut y, used, digits) =
                            parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        if *len == 2 && digits == 2 && *ch != 'u' {
                            let now_y = {
                                #[allow(clippy::cast_possible_truncation)]
                                let days = (ucal::now() / 86_400_000.0).floor() as i64;
                                civil_from_days(days).0
                            };
                            let century = (now_y / 100) * 100;
                            let mut cand = century + y;
                            if cand > now_y + 20 {
                                cand -= 100;
                            } else if cand < now_y - 80 {
                                cand += 100;
                            }
                            y = cand;
                        }
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            parsed_year = Some(y as i32);
                        }
                        pos += used;
                    }
                    'M' | 'L' => {
                        if *len <= 2 {
                            let (m, used, _) =
                                parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                            if !lenient && !(1..=12).contains(&m) {
                                return Err((UErrorCode::PARSE_ERROR, pos));
                            }
                            #[allow(clippy::cast_possible_truncation)]
                            {
                                parsed_month = Some((m - 1) as i32);
                            }
                            pos += used;
                        } else {
                            let fstr: String = std::iter::repeat_n(*ch, *len).collect();
                            let samples: Vec<(i32, u8, u8, u8)> =
                                (1..=12).map(|m| (i32::from(m) - 1, m, 15, 12)).collect();
                            let names = collect_localized_names(locale, &cal.cal_kind, &fstr, &samples);
                            if let Some((m, used)) = match_name(rem, &names, lenient) {
                                parsed_month = Some(m);
                                pos += used;
                            } else {
                                return Err((UErrorCode::PARSE_ERROR, pos));
                            }
                        }
                    }
                    'd' => {
                        let (d, used, _) =
                            parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        if !lenient && !(1..=31).contains(&d) {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            parsed_day = Some(d as i32);
                        }
                        pos += used;
                    }
                    'D' => {
                        let (doy, used, _) =
                            parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        if !lenient && !(1..=366).contains(&doy) {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            parsed_doy = Some(doy as i32);
                        }
                        pos += used;
                    }
                    'E' | 'e' | 'c' => {
                        if matches!(ch, 'e' | 'c') && *len <= 2 {
                            let (_, used, _) =
                                parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                            pos += used;
                        } else {
                            let fstr: String = std::iter::repeat_n(*ch, (*len).max(3)).collect();
                            let samples: Vec<(i32, u8, u8, u8)> =
                                (0..7).map(|d| (i32::from(d) + 1, 1, 7 + d, 12)).collect();
                            let names = collect_localized_names(locale, &cal.cal_kind, &fstr, &samples);
                            let (_, used) = match_name(rem, &names, lenient)
                                .ok_or((UErrorCode::PARSE_ERROR, pos))?;
                            pos += used;
                        }
                    }
                    'H' => {
                        let (h, used, _) =
                            parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        if !lenient && !(0..=23).contains(&h) {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            parsed_hour24 = Some(h as i32);
                        }
                        pos += used;
                    }
                    'k' => {
                        let (h, used, _) =
                            parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        if !lenient && !(1..=24).contains(&h) {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            parsed_hour24 = Some((h % 24) as i32);
                        }
                        pos += used;
                    }
                    'h' => {
                        let (h, used, _) =
                            parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        if !lenient && !(1..=12).contains(&h) {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            parsed_hour12 = Some((h % 12) as i32);
                        }
                        pos += used;
                    }
                    'K' => {
                        let (h, used, _) =
                            parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        if !lenient && !(0..=11).contains(&h) {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            parsed_hour12 = Some(h as i32);
                        }
                        pos += used;
                    }
                    'a' | 'b' | 'B' => {
                        let fstr: String = std::iter::repeat_n(*ch, *len).collect();
                        let samples = [(0, 1, 15, 6), (1, 1, 15, 18)];
                        let mut names =
                            collect_localized_names(locale, &cal.cal_kind, &fstr, &samples);
                        if names.is_empty() {
                            names.push(("AM".to_owned(), 0));
                            names.push(("PM".to_owned(), 1));
                        }
                        let (ap, used) = match_name(rem, &names, lenient)
                            .ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        parsed_ampm = Some(ap);
                        pos += used;
                    }
                    'm' => {
                        let (m, used, _) =
                            parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        if !lenient && !(0..=59).contains(&m) {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            parsed_min = Some(m as i32);
                        }
                        pos += used;
                    }
                    's' => {
                        let (s, used, _) =
                            parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        if !lenient && !(0..=59).contains(&s) {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            parsed_sec = Some(s as i32);
                        }
                        pos += used;
                    }
                    'S' => {
                        let (v, used, digits) =
                            parse_uint(rem, cap).ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        let ms = match digits {
                            1 => v * 100,
                            2 => v * 10,
                            3 => v,
                            n => v / 10i64.pow((n - 3).min(9) as u32),
                        };
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            parsed_ms = Some(ms as i32);
                        }
                        pos += used;
                    }
                    'G' => {
                        let fstr: String = std::iter::repeat_n('G', *len).collect();
                        let zone = ucal::resolve_zone(Some("UTC"));
                        let mut names = Vec::new();
                        if let Ok(ce) = format_pattern(locale, &cal.cal_kind, &zone, &fstr, 0.0) {
                            names.push((ce, 1));
                        }
                        let bce_ms =
                            php_date::time::epoch_days_from_ymd(-100, 6, 15) as f64 * 86_400_000.0;
                        if let Ok(bce) = format_pattern(locale, &cal.cal_kind, &zone, &fstr, bce_ms) {
                            names.push((bce, 0));
                        }
                        names.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
                        let (era, used) = match_name(rem, &names, lenient)
                            .ok_or((UErrorCode::PARSE_ERROR, pos))?;
                        parsed_era = Some(era);
                        pos += used;
                    }
                    'V' if *len == 2 => {
                        // `VV` = IANA timezone ID (e.g. `America/Los_Angeles`)
                        let tok_end = rem
                            .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '/' | '_' | '-' | '+'))
                            .unwrap_or(rem.len());
                        let cand = &rem[..tok_end];
                        if !cand.is_empty() && php_date::tz::is_valid_id(cand) {
                            parsed_tz_id = Some(cand.to_owned());
                            pos += tok_end;
                        } else {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                    }
                    'z' | 'Z' | 'O' | 'v' | 'V' | 'X' | 'x' => {
                        if let Some((off_ms, used)) = parse_tz_offset(rem) {
                            parsed_tz_ms = Some(off_ms);
                            pos += used;
                        } else {
                            let fstr: String = std::iter::repeat_n(*ch, *len).collect();
                            let mut cands = Vec::new();
                            for probe in [0.0, 180.0 * 86_400_000.0] {
                                if let Ok(nm) =
                                    format_pattern(locale, &cal.cal_kind, &cal.zone, &fstr, probe)
                                {
                                    let (r, d) = cal.zone.offset_at_ms(probe);
                                    cands.push((nm, r + d));
                                }
                            }
                            cands.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
                            if let Some((off_ms, used)) = match_name(rem, &cands, lenient) {
                                parsed_tz_ms = Some(off_ms);
                                pos += used;
                            } else {
                                return Err((UErrorCode::PARSE_ERROR, pos));
                            }
                        }
                    }
                    _ => {
                        if let Some((_, used, _)) = parse_uint(rem, cap) {
                            pos += used;
                        } else {
                            return Err((UErrorCode::PARSE_ERROR, pos));
                        }
                    }
                }
            }
        }
    }

    // Strict date validation before setting fields on calendar
    if !lenient {
        let y = parsed_year.unwrap_or(1970);
        let m = parsed_month.unwrap_or(0);
        if let Some(d) = parsed_day {
            let max_d = php_date::dow::days_in_month(i64::from(y), i64::from(m + 1)) as i32;
            if d < 1 || d > max_d {
                return Err((UErrorCode::PARSE_ERROR, pos));
            }
        }
    }

    if let Some(era) = parsed_era {
        cal.set(0, era);
    }
    if let Some(y) = parsed_year {
        cal.set(1, y);
    }
    if let Some(m) = parsed_month {
        cal.set(2, m);
    }
    if let Some(d) = parsed_day {
        cal.set(5, d);
    }
    if let Some(doy) = parsed_doy {
        cal.set(6, doy);
    }
    if let Some(h24) = parsed_hour24 {
        cal.set(11, h24);
    } else if let Some(h12) = parsed_hour12 {
        let h = if parsed_ampm == Some(1) {
            h12 + 12
        } else {
            h12
        };
        cal.set(11, h);
    } else if let Some(ap) = parsed_ampm {
        cal.set(9, ap);
    }
    if let Some(m) = parsed_min {
        cal.set(12, m);
    }
    if let Some(s) = parsed_sec {
        cal.set(13, s);
    }
    if let Some(ms) = parsed_ms {
        cal.set(14, ms);
    }
    if let Some(tz_id) = parsed_tz_id {
        let id_u16 = ustr::str_u16(&tz_id);
        let _ = cal.set_time_zone(&id_u16);
    } else if let Some(off_ms) = parsed_tz_ms {
        let sign = if off_ms < 0 { '-' } else { '+' };
        let abs_s = off_ms.unsigned_abs() / 1000;
        let id = format!("GMT{sign}{:02}:{:02}", abs_s / 3600, (abs_s % 3600) / 60);
        let id_u16 = ustr::str_u16(&id);
        let _ = cal.set_time_zone(&id_u16);
    }

    Ok(pos)
}
