// Derived from ICU 74.2 icu4c/source/i18n/smpdtfmt.cpp, reldtfmt.cpp, datefmt.cpp,
// tzfmt.cpp and tzgnames.cpp
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! Rust date/time formatter replacing ICU's `udat_*` binding, backed by
//! `icu_datetime`, `icu_calendar`, `icu_time`, and `sys::ucal`.

#![allow(clippy::similar_names, clippy::too_many_lines)]

use std::borrow::Cow;
use std::fmt::Write as _;
use std::rc::Rc;

use icu_calendar::options::DateFromFieldsOptions;
use icu_calendar::types::{Month, RataDie};
use icu_calendar::{cal, Date};
use icu_datetime::fieldsets::enums::CompositeDateTimeFieldSet;
use icu_datetime::input::Time;
use icu_datetime::pattern::{DateTimePattern, FixedCalendarDateTimeNames};
use icu_datetime::preferences::{CalendarAlgorithm, HijriCalendarAlgorithm};
use icu_datetime::scaffold::{CldrCalendar, DateTimeMarkers, TypedDateDataMarkers};
use icu_datetime::DateTimeFormatterPreferences;
use icu_provider::DataProvider;
use php_intl_dates::Dates;
use writeable::TryWriteable;

use crate::error::UErrorCode;
use crate::icu4x::numdata::{sym, LocaleData};
use crate::icu4x::numfmt::NumberFormat;
use crate::locdisp::resbund::{self, Array, Node, Opened};
use crate::sys::ucal::{self, caltype, field, Calendar, UNIX_EPOCH_RD};
use crate::sys::zone_names::{digit_value, localized_digits, ZoneNames, ZoneStyle};
use crate::sys::zones::{self, ZoneSpec};
use crate::ustr;

/// `UDAT_NONE`, `UDAT_PATTERN`, `UDAT_RELATIVE`.
const STYLE_NONE: i32 = -1;
const STYLE_PATTERN: i32 = -2;
const STYLE_RELATIVE_FLAG: i32 = 128;

/// A date/time formatter (`udat_*`).
#[derive(Debug, Clone)]
pub struct DateFormat {
    cal: Calendar,
    locale: String,
    pattern: String,
    made: Made,
    overrides: Overrides,
    lenient: bool,
    context: i32,
}

/// Which of ICU's date formats `udat_open()` gives.
#[derive(Debug, Clone)]
enum Made {
    /// A `SimpleDateFormat` of a pattern, or of a locale alone: it has no
    /// locale IDs.
    Bare,
    /// A `SimpleDateFormat` of styles, and the locales of its patterns.
    Styles { valid: String, actual: String },
    /// A `RelativeDateFormat`: its two patterns, the one that combines them,
    /// and its own calendar.
    Relative {
        date: String,
        time: String,
        glue: String,
        own: Box<Calendar>,
    },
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
        let locale = match locale {
            Some(l) if !l.is_empty() => l.to_owned(),
            _ => crate::common::default_locale(),
        };
        let cal = Calendar::open(tz, Some(&locale), caltype::TRADITIONAL)?;
        let (made, pattern, overrides) = if time_style == STYLE_PATTERN {
            (
                Made::Bare,
                pattern.map_or_else(String::new, ustr::from_u16_lossy),
                Overrides::default(),
            )
        } else {
            of_styles(&locale, &cal, date_style, time_style)
        };
        let lenient = !matches!(made, Made::Relative { .. });
        Ok(Self {
            cal,
            locale,
            pattern,
            made,
            overrides,
            // A `RelativeDateFormat` is lenient once it is told to be.
            lenient,
            context: 0,
        })
    }

    /// `udat_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        Ok(self.clone())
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

    /// `cal`'s time zone is used; its fields only if it is of the
    /// formatter's own calendar system.
    fn format_with_cal(&self, utc_ms: f64, cal: &Calendar) -> Result<String, UErrorCode> {
        let (own, pattern) = match &self.made {
            Made::Relative { own, .. } => (&**own, self.relative_pattern(utc_ms, cal)),
            _ => (&self.cal, Cow::Borrowed(self.pattern.as_str())),
        };
        let mut own = if own.cal_kind == cal.cal_kind {
            cal.at_time(utc_ms)
        } else {
            own.at_time(utc_ms)
        };
        own.set_zone(cal.zone.clone());
        format_pattern(&self.locale, &own, &pattern, &self.overrides)
    }

    /// The pattern `RelativeDateFormat::format()` applies: the name of the
    /// day, when it has one, stands for the date.
    fn relative_pattern(&self, utc_ms: f64, cal: &Calendar) -> Cow<'_, str> {
        let Made::Relative {
            date, time, glue, ..
        } = &self.made
        else {
            return Cow::Borrowed(&self.pattern);
        };
        let day = |ms: f64| {
            let (raw, dst) = cal.zone.offset_at_ms(ms);
            ((ms + f64::from(raw + dst)) / 86_400_000.0).floor()
        };
        let diff = day(utc_ms) - day(ucal::now());
        let name = bundle(&self.locale)
            .and_then(|b| b.lookup(&format!("fields/day/relative/{diff}")))
            .filter(|_| !date.is_empty());
        match name {
            None => Cow::Borrowed(&self.pattern),
            Some(name) => {
                let name = format!("'{}'", name.replace('\'', "''"));
                Cow::Owned(if time.is_empty() {
                    name
                } else {
                    combine(glue, time, &name)
                })
            }
        }
    }

    /// `udat_parse()`.
    pub fn parse(&self, text: &[u16], pos: &mut i32) -> Result<f64, UErrorCode> {
        let mut cal = self.cal.clone();
        cal.clear();
        self.parse_calendar(&mut cal, text, pos)?;
        // A date that the calendar does not have, when it is not lenient.
        cal.millis().map_err(|_| UErrorCode::PARSE_ERROR)
    }

    /// `udat_parseCalendar()`: sets the fields that the text has. `pos` is
    /// moved to where they end, or to where one is not right.
    pub fn parse_calendar(
        &self,
        cal: &mut Calendar,
        text: &[u16],
        pos: &mut i32,
    ) -> Result<(), UErrorCode> {
        let start = usize::try_from(*pos).map_err(|_| UErrorCode::PARSE_ERROR)?;
        let (Some(before), Some(rest)) = (text.get(..start), text.get(start..)) else {
            return Err(UErrorCode::PARSE_ERROR);
        };
        let before = ustr::from_u16_lossy(before).chars().count();
        let chars: Vec<char> = ustr::from_u16_lossy(text).chars().collect();
        debug_assert!(before + rest.len() >= chars.len());
        let own = self.cal.at_time(0.0);
        let overrides = &self.overrides;
        let mut reader = Reader {
            writer: Writer::new(&self.locale, &own, &[], overrides.clone())?,
            text: chars,
            lenient: self.is_lenient() || matches!(self.made, Made::Relative { .. }),
            cal,
            ambiguous_year: false,
            hebrew_month: None,
            daylight: None,
            period: None,
        };
        let result = reader.read(&tokenize_pattern(&self.pattern), before);
        let (Ok(end) | Err(end)) = result;
        let units: usize = reader.text[..end].iter().map(|c| c.len_utf16()).sum();
        *pos = i32::try_from(units).unwrap_or(i32::MAX);
        result.map(|_| ()).map_err(|_| UErrorCode::PARSE_ERROR)
    }

    /// `udat_toPattern()`.
    pub fn to_pattern(&self, _localized: bool) -> Result<Vec<u16>, UErrorCode> {
        Ok(self.pattern.encode_utf16().collect())
    }

    /// `udat_applyPattern()`.
    ///
    /// Only a `SimpleDateFormat` has a pattern to set.
    pub fn apply_pattern(&mut self, _localized: bool, pattern: &[u16]) {
        if !matches!(self.made, Made::Relative { .. }) {
            self.pattern = ustr::from_u16_lossy(pattern);
        }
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
        self.lenient && self.cal.attribute(0) != 0
    }

    /// `udat_setLenient()`.
    pub fn set_lenient(&mut self, v: bool) {
        self.lenient = v;
        self.cal.set_attribute(0, i32::from(v));
    }

    /// `udat_getLocaleByType()`.
    pub fn locale_by_type(&self, ty: i32) -> Result<String, UErrorCode> {
        match (&self.made, ty) {
            (Made::Styles { actual, .. }, 0) => Ok(actual.clone()),
            (Made::Styles { valid, .. }, 1) => Ok(valid.clone()),
            (_, 0 | 1) => Ok(String::new()),
            _ => Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        }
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
        "islamic" | "islamic-civil" => {
            CalendarAlgorithm::Hijri(Some(HijriCalendarAlgorithm::Civil))
        }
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

/// The bundles of `locale` with `DateTimePatterns` (`ures_open()`).
fn bundle(locale: &str) -> Option<Rc<Opened>> {
    let default = crate::common::default_locale();
    resbund::open(crate::locdisp::cal(), locale.as_bytes(), &default).ok()
}

/// The array `name` of the calendar `kind`, or else of the Gregorian one, and
/// the bundle that has it.
fn calendar_array(bundle: &Opened, kind: &str, name: &str) -> Option<(&'static str, Array)> {
    [kind, "gregorian"].into_iter().find_map(|kind| {
        match bundle.lookup_with_locale(&format!("calendar/{kind}/{name}"))? {
            (locale, Node::Array(a)) => Some((locale, a)),
            _ => None,
        }
    })
}

/// A pattern of `DateTimePatterns`: a string, or an array of it and the
/// numbering system of its numbers.
fn pattern_at(patterns: Array, i: i32) -> Option<&'static str> {
    match patterns.get(usize::try_from(i).ok()?)? {
        Node::Str(s) => Some(s),
        Node::Array(a) => match a.get(0)? {
            Node::Str(s) => Some(s),
            _ => None,
        },
        _ => None,
    }
}

/// The numbering system of a pattern of `DateTimePatterns`.
fn numbers_at(patterns: Array, i: i32) -> Option<&'static str> {
    match patterns.get(usize::try_from(i).ok()?)? {
        Node::Array(a) => match a.get(1)? {
            Node::Str(s) => Some(s),
            _ => None,
        },
        _ => None,
    }
}

/// `SimpleFormatter::format(time, date)` of a pattern like `{1} 'at' {0}`.
fn combine(glue: &str, time: &str, date: &str) -> String {
    let mut out = String::with_capacity(glue.len() + time.len() + date.len());
    let glue = glue.replace("''", "'");
    let mut rest = glue.as_str();
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        out.push_str(if rest[at..].starts_with("{0}") {
            time
        } else {
            date
        });
        rest = rest.get(at + 3..).unwrap_or_default();
    }
    out + rest
}

/// `kDateTime`: `DateTimePatterns` has the patterns of the four time styles,
/// those of the four date styles, and from here the ones that combine them:
/// the default one and one of each date style.
const GLUE: i32 = 8;

/// The pattern that puts a date of `style` and a time together, `at` a time
/// or as a list.
fn glue_pattern(bundle: &Opened, kind: &str, style: i32, at: bool) -> Option<&'static str> {
    let at = at.then(|| calendar_array(bundle, kind, "DateTimePatterns%atTime"));
    if let Some((_, patterns)) = at.flatten() {
        return pattern_at(patterns, style);
    }
    let (_, patterns) = calendar_array(bundle, kind, "DateTimePatterns")?;
    pattern_at(patterns, GLUE + 1 + style).or_else(|| pattern_at(patterns, GLUE))
}

/// Joins a formatted date and time as `ureldatefmt_combineDateAndTime()`.
pub(crate) fn glue_date_time(locale: &str, date: &str, time: &str) -> String {
    glue_of_style(locale, 2 /* UDAT_MEDIUM */, date, time)
}

/// Puts a date of a style and a time together.
pub(crate) fn glue_of_style(locale: &str, style: i32, date: &str, time: &str) -> String {
    let kind = ucal::calendar_kind_from_locale(locale, caltype::TRADITIONAL);
    let glue = bundle(locale).and_then(|b| glue_pattern(&b, &kind, style, true));
    combine(glue.unwrap_or("{1} {0}"), time, date)
}

/// `DateFormat::create()`: the format and its pattern.
fn of_styles(locale: &str, cal: &Calendar, date: i32, time: i32) -> (Made, String, Overrides) {
    if date != STYLE_NONE && date & STYLE_RELATIVE_FLAG != 0 {
        if let Some(made) = relative(locale, cal, date & !STYLE_RELATIVE_FLAG, time) {
            return made;
        }
    }
    simple(locale, &cal.cal_kind, date, time)
        .unwrap_or_else(|| (Made::Bare, "yMMdd hh:mm a".to_owned(), Overrides::default()))
}

/// `RelativeDateFormat::RelativeDateFormat()`.
fn relative(
    locale: &str,
    cal: &Calendar,
    date: i32,
    time: i32,
) -> Option<(Made, String, Overrides)> {
    let kind = &cal.cal_kind;
    let (_, date_pattern, overrides) = simple(locale, kind, date, STYLE_NONE)?;
    let (time_pattern, glue) = if time == STYLE_NONE {
        (String::new(), "")
    } else {
        let bundle = bundle(locale)?;
        let glue = glue_pattern(&bundle, "gregorian", date, false)?;
        (simple(locale, kind, STYLE_NONE, time)?.1, glue)
    };
    let pattern = if time == STYLE_NONE {
        date_pattern.clone()
    } else {
        combine(glue, &time_pattern, &date_pattern)
    };
    let made = Made::Relative {
        date: date_pattern,
        time: time_pattern,
        glue: glue.to_owned(),
        own: Box::new(cal.clone()),
    };
    Some((made, pattern, overrides))
}

/// `SimpleDateFormat::construct()`; `None` is a failure.
fn simple(locale: &str, kind: &str, date: i32, time: i32) -> Option<(Made, String, Overrides)> {
    let bundle = bundle(locale)?;
    let (actual, patterns) = calendar_array(&bundle, kind, "DateTimePatterns")?;
    let valid = bundle.chain[0].name();
    let of_time = || {
        (0..=3).contains(&time).then_some(())?;
        time_of_region(locale, valid, time)
            .or_else(|| pattern_at(patterns, time).map(str::to_owned))
    };
    let of_date = || {
        (0..=3).contains(&date).then_some(())?;
        pattern_at(patterns, date + 4)
    };
    let pattern = match (date != STYLE_NONE, time != STYLE_NONE) {
        (true, true) => combine(
            glue_pattern(&bundle, kind, date, true)?,
            &of_time()?,
            of_date()?,
        ),
        (false, true) => of_time()?,
        (true, false) => of_date()?.to_owned(),
        (false, false) => return None,
    };
    let made = Made::Styles {
        valid: valid.to_owned(),
        actual: actual.to_owned(),
    };
    let numbers = |style: i32| numbers_at(patterns, style);
    let overrides = match (date != STYLE_NONE, time != STYLE_NONE) {
        (true, true) => Overrides::new(numbers(date + 4), numbers(time)),
        (true, false) => Overrides::new(numbers(date + 4), None),
        _ => Overrides::new(numbers(time), None),
    };
    Some((made, pattern, overrides))
}

/// The time pattern of a locale whose hours are not those of its bundle: it
/// says so (`rg`, `hours`), or its region has no bundle.
fn time_of_region(locale: &str, valid: &str, style: i32) -> Option<String> {
    let keyword = |k| super::loc::keyword_value(locale, k).is_ok_and(|v| !v.is_empty());
    let base = locale.split('@').next().unwrap_or(locale);
    let part = |f: fn(&str) -> Result<String, UErrorCode>, of| f(of).unwrap_or_default();
    let (language, region) = (
        part(super::loc::language, base),
        part(super::loc::country, base),
    );
    let other = (!region.is_empty() && region != part(super::loc::country, valid))
        || language != part(super::loc::language, valid);
    if base.is_empty() || !(keyword("rg") || keyword("hours") || other) {
        return None;
    }
    let skeleton = ["jmmsszzzz", "jmmssz", "jmmss", "jmm"][usize::try_from(style).ok()?];
    let mut generator = super::udatpg::PatternGenerator::open(locale).ok()?;
    let skeleton: Vec<u16> = skeleton.encode_utf16().collect();
    let pattern = generator.best_pattern(&skeleton).ok()?;
    Some(ustr::from_u16_lossy(&pattern)).filter(|p| !p.is_empty())
}

/// The `DateTimePatterns` of a calendar in `locale`.
pub(crate) fn date_time_patterns(locale: &str, kind: &str) -> Vec<&'static str> {
    let patterns = bundle(locale).and_then(|b| calendar_array(&b, kind, "DateTimePatterns"));
    let Some((_, patterns)) = patterns else {
        return Vec::new();
    };
    (0..).map_while(|i| pattern_at(patterns, i)).collect()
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

/// Writes the fields of `pattern` that ICU4X has names for: the date in
/// `calendar`, the time.
fn names_of<C>(
    prefs: DateTimeFormatterPreferences,
    calendar: C,
    pattern: &str,
    day: RataDie,
    time: Time,
) -> Option<String>
where
    C: CldrCalendar + Copy + icu_calendar::Calendar,
    Dates: DataProvider<C::YearNamesV1> + DataProvider<C::MonthNamesV1>,
    <CompositeDateTimeFieldSet as DateTimeMarkers>::D: TypedDateDataMarkers<C>,
{
    let pattern = DateTimePattern::try_from_pattern_str(pattern).ok()?;
    let mut names =
        FixedCalendarDateTimeNames::<C, CompositeDateTimeFieldSet>::try_new_unstable(&Dates, prefs)
            .ok()?;
    let formatter = names.load_for_pattern(&Dates, &pattern).ok()?;
    let date = icu_datetime::input::DateTime {
        date: Date::from_rata_die(day, calendar),
        time,
    };
    let formatted = formatter.format(&date);
    let text = formatted.try_write_to_string().ok()?;
    Some(text.into_owned())
}

/// [`names_of`] in the calendar `kind`.
fn icu4x(locale: &str, kind: &str, pattern: &str, day: RataDie, time: Time) -> Option<String> {
    use cal::hijri::{TabularAlgorithmEpoch as Epoch, TabularAlgorithmLeapYears::TypeII};
    use cal::{ChineseTraditional, Ethiopian, EthiopianEraStyle, Hijri, KoreanTraditional};
    let prefs = make_prefs(locale, kind);
    match kind {
        "buddhist" => names_of(prefs, cal::Buddhist, pattern, day, time),
        "chinese" => names_of(prefs, ChineseTraditional::new(), pattern, day, time),
        "coptic" => names_of(prefs, cal::Coptic, pattern, day, time),
        "dangi" => names_of(prefs, KoreanTraditional::new(), pattern, day, time),
        "ethiopic" => {
            let calendar = Ethiopian::new_with_era_style(EthiopianEraStyle::AmeteMihret);
            names_of(prefs, calendar, pattern, day, time)
        }
        "ethiopic-amete-alem" => {
            let calendar = Ethiopian::new_with_era_style(EthiopianEraStyle::AmeteAlem);
            names_of(prefs, calendar, pattern, day, time)
        }
        "hebrew" => names_of(prefs, cal::Hebrew, pattern, day, time),
        "indian" => names_of(prefs, cal::Indian, pattern, day, time),
        "islamic" | "islamic-rgsa" | "islamic-civil" => {
            let calendar = Hijri::new_tabular(TypeII, Epoch::Friday);
            names_of(prefs, calendar, pattern, day, time)
        }
        "islamic-umalqura" => names_of(prefs, Hijri::new_umm_al_qura(), pattern, day, time),
        "islamic-tbla" => {
            let calendar = Hijri::new_tabular(TypeII, Epoch::Thursday);
            names_of(prefs, calendar, pattern, day, time)
        }
        "japanese" => names_of(prefs, cal::Japanese::new(), pattern, day, time),
        "persian" => names_of(prefs, cal::Persian, pattern, day, time),
        "roc" => names_of(prefs, cal::Roc, pattern, day, time),
        _ => names_of(prefs, cal::Gregorian, pattern, day, time),
    }
}

/// The numbering system each field is written in that is not the locale's
/// (`fSharedNumberFormatters`): `d=hanidays` of a pattern of `rU年MMMd`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Overrides(Vec<(Option<char>, String)>);

/// The fields of a date and of a time that an override of all has.
const DATE_NUMBERS: &str = "yMdDFwWYugcLQqUr";
const TIME_NUMBERS: &str = "kHmsShKAZO";

impl Overrides {
    /// `processOverrideString()` of the date's and the time's.
    fn new(date: Option<&str>, time: Option<&str>) -> Self {
        let mut all = Vec::new();
        for (text, fields) in [(date, DATE_NUMBERS), (time, TIME_NUMBERS)] {
            for part in text.into_iter().flat_map(|t| t.split(';')) {
                match part.split_once('=') {
                    Some((field, system)) => all.push((field.chars().next(), system.to_owned())),
                    None => all.extend(fields.chars().map(|c| (Some(c), part.to_owned()))),
                }
            }
        }
        Self(all)
    }

    fn get(&self, field: char) -> Option<&str> {
        let same = |o: &&(Option<char>, String)| o.0 == Some(field);
        self.0.iter().rfind(same).map(|o| o.1.as_str())
    }
}

/// A date being written.
struct Writer<'a> {
    locale: &'a str,
    cal: &'a Calendar,
    overrides: Overrides,
    has_minute: bool,
    has_second: bool,
    utc_ms: f64,
    day: RataDie,
    /// A day in the same month and year for ICU4X, whose calendars have
    /// neither the Julian one before the Gregorian nor the astronomical
    /// Islamic one.
    month_day: RataDie,
    time: Time,
}

fn format_pattern(
    locale: &str,
    cal: &Calendar,
    pattern: &str,
    overrides: &Overrides,
) -> Result<String, UErrorCode> {
    let tokens = tokenize_pattern(pattern);
    let kind = cal.cal_kind.as_str();
    let mut overrides = overrides.clone();
    if overrides.0.is_empty()
        && kind == "japanese"
        && locale_lang_region(locale).0 == "ja"
        && pattern.contains('年')
    {
        // The first year of an era is 元年.
        overrides = Overrides::new(Some("y=jpanyear"), None);
    }
    let writer = Writer::new(locale, cal, &tokens, overrides)?;
    if let Some(text) = writer.whole(&tokens) {
        return Ok(text);
    }
    let mut out = String::new();
    for token in &tokens {
        match token {
            PatToken::Literal(text) => out.push_str(text),
            PatToken::Field(field, count) => writer.field(&mut out, *field, *count)?,
        }
    }
    Ok(out)
}

/// A day that ICU4X has the names of: its calendars end far from today, and
/// the Gregorian one has the same days every 400 years.
fn near(day: RataDie) -> RataDie {
    const YEARS: i64 = 146_097;
    let n = day.to_i64_date();
    if (-25 * YEARS..25 * YEARS).contains(&n) {
        day
    } else if n > 0 {
        RataDie::new(n.rem_euclid(YEARS) + 5 * YEARS)
    } else {
        RataDie::new(n.rem_euclid(YEARS) - 5 * YEARS)
    }
}

/// The Gregorian year from 1984 on with the name of a Chinese one.
fn cyclic_year(cal: &Calendar) -> Result<i32, UErrorCode> {
    Ok(1984 + cal.get(field::YEAR)? - 1)
}

/// A day that ICU4X has the names of the month and the era of `cal`'s for.
fn month_day(cal: &Calendar, day: RataDie) -> Result<RataDie, UErrorCode> {
    let kind = cal.cal_kind.as_str();
    let (year, month) = (cal.get(field::EXTENDED_YEAR)?, cal.get(field::MONTH)? + 1);
    if matches!(kind, "islamic" | "islamic-rgsa") {
        let mut fields = icu_calendar::types::DateFields::default();
        fields.extended_year = Some(year);
        fields.ordinal_month = u8::try_from(month).ok();
        fields.day = Some(1);
        let civil = cal::Hijri::new_tabular(
            cal::hijri::TabularAlgorithmLeapYears::TypeII,
            cal::hijri::TabularAlgorithmEpoch::Friday,
        );
        let date = Date::try_from_fields(fields, DateFromFieldsOptions::default(), civil);
        return Ok(date.map_or(day, |d| d.to_rata_die()));
    }
    if matches!(kind, "chinese" | "dangi") {
        // Of a year with this month in the sixty years ICU4X has tables of.
        let leap = cal.get(field::IS_LEAP_MONTH)? != 0;
        let number = u8::try_from(month).unwrap_or(1);
        let month = if leap {
            Month::leap(number)
        } else {
            Month::new(number)
        };
        let years = std::iter::once(cyclic_year(cal)?).chain(1984..2044);
        let first = |year| {
            let mut fields = icu_calendar::types::DateFields::default();
            fields.extended_year = Some(year);
            fields.month = Some(month);
            // Late enough to be in the month for both calendars.
            fields.day = Some(10);
            let calendar = cal::ChineseTraditional::new();
            Date::try_from_fields(fields, DateFromFieldsOptions::default(), calendar).ok()
        };
        let mut years = years;
        return Ok(years.find_map(first).map_or(day, |d| d.to_rata_die()));
    }
    if cal.is_julian()? {
        let first = php_date::time::epoch_days_from_ymd(i64::from(year), i64::from(month), 1);
        return Ok(near(RataDie::new(first + UNIX_EPOCH_RD)));
    }
    Ok(near(day))
}

impl<'a> Writer<'a> {
    fn new(
        locale: &'a str,
        cal: &'a Calendar,
        tokens: &[PatToken],
        overrides: Overrides,
    ) -> Result<Self, UErrorCode> {
        let has = |c| {
            let same = |t: &PatToken| matches!(t, PatToken::Field(f, _) if *f == c);
            tokens.iter().any(same)
        };
        let day = i64::from(cal.get(field::JULIAN_DAY)?) - 2_440_588 + UNIX_EPOCH_RD;
        let day = RataDie::new(day);
        let number = |field| cal.get(field).map(|n| u8::try_from(n).unwrap_or(0));
        let nanos = cal.get(field::MILLISECOND)?.unsigned_abs() * 1_000_000;
        let (hour, minute) = (number(field::HOUR_OF_DAY)?, number(field::MINUTE)?);
        let time = Time::try_new(hour, minute, number(field::SECOND)?, nanos);
        Ok(Self {
            locale,
            cal,
            overrides,
            has_minute: has('m'),
            has_second: has('s'),
            utc_ms: cal.millis()?,
            day,
            month_day: month_day(cal, day)?,
            time: time.unwrap_or_else(|_| Time::start_of_day()),
        })
    }

    /// The whole pattern by ICU4X, if it has every field as ICU has it.
    fn whole(&self, tokens: &[PatToken]) -> Option<String> {
        let mut pattern = String::new();
        // Whose months have other numbers.
        let kind = self.cal.cal_kind.as_str();
        if matches!(kind, "hebrew" | "chinese" | "dangi" | "japanese")
            || self.day != self.month_day
            || !self.overrides.0.is_empty()
            || self.cal.is_julian().ok()?
            || self.cal.get(field::EXTENDED_YEAR).ok()? < 1
        {
            return None;
        }
        let letters = |c: char, n| std::iter::repeat_n(c, n).collect::<String>();
        for token in tokens {
            match token {
                PatToken::Literal(text) => {
                    pattern.push('\'');
                    pattern.push_str(&text.replace('\'', "''"));
                    pattern.push('\'');
                }
                PatToken::Field('y', n @ 1..=4) => pattern.push_str(&letters('y', *n)),
                PatToken::Field(c @ ('d' | 'H' | 'h' | 'm' | 's'), n @ 1..=2) => {
                    pattern.push_str(&letters(*c, *n));
                }
                PatToken::Field('E', n @ 1..=5) => pattern.push_str(&letters('E', *n)),
                PatToken::Field(c @ ('M' | 'L'), n @ 1..=5) => pattern.push_str(&letters(*c, *n)),
                PatToken::Field('a', 1..=4) => pattern.push_str("aaaa"),
                PatToken::Field(..) => return None,
            }
        }
        icu4x(self.locale, kind, &pattern, self.day, self.time)
    }

    /// `SimpleDateFormat::subFormat()`.
    fn field(&self, out: &mut String, ch: char, count: usize) -> Result<(), UErrorCode> {
        let get = |field| self.cal.get(field);
        let kind = self.cal.cal_kind.as_str();
        let text = match ch {
            'G' if matches!(kind, "chinese" | "dangi") => self.number(ch, get(field::ERA)?, 1),
            'G' => self.era(get(field::ERA)?, count).to_owned(),
            'y' | 'Y' | 'U' => {
                let mut year = get(if ch == 'Y' {
                    field::YEAR_WOY
                } else {
                    field::YEAR
                })?;
                if ch == 'U' && matches!(kind, "chinese" | "dangi") {
                    // In summer the Chinese year is that of the Gregorian one.
                    let days = i64::from(cyclic_year(self.cal)?);
                    let days = php_date::time::epoch_days_from_ymd(days, 7, 1);
                    self.name('U', 1, RataDie::new(days + UNIX_EPOCH_RD))
                } else {
                    if self.overrides.get('y') == Some("hebr") && (5001..6000).contains(&year) {
                        year -= 5000;
                    }
                    if count == 2 {
                        self.last_digits(ch, year, 2)
                    } else {
                        self.number(ch, year, count)
                    }
                }
            }
            'M' | 'L' if count < 3 => {
                let mut month = get(field::MONTH)?;
                if kind == "hebrew" && month >= 6 && !self.cal.is_leap_hebrew_year()? {
                    month -= 1;
                }
                let number = self.number(ch, month + 1, count);
                if get(field::IS_LEAP_MONTH)? == 0 {
                    number
                } else {
                    // The pattern of a leap month, around the number.
                    let plain = (get(field::MONTH)? + 1).to_string();
                    let leap = self.name(ch, count, self.month_day);
                    leap.replacen(&plain, &number, 1)
                }
            }
            'M' | 'L' => self.name(ch, count.min(5), self.month_day),
            'd' => self.number(ch, get(field::DAY_OF_MONTH)?, count),
            'D' => self.number(ch, get(field::DAY_OF_YEAR)?, count),
            'F' => self.number(ch, get(field::DAY_OF_WEEK_IN_MONTH)?, count),
            'g' => self.number(ch, get(field::JULIAN_DAY)?, count),
            'u' => self.number(ch, get(field::EXTENDED_YEAR)?, count),
            'r' => self.number(ch, self.cal.related_year()?, count),
            'w' => self.number(ch, get(field::WEEK_OF_YEAR)?, count),
            'W' => self.number(ch, get(field::WEEK_OF_MONTH)?, count),
            'H' => self.number(ch, get(field::HOUR_OF_DAY)?, count),
            'K' => self.number(ch, get(field::HOUR)?, count),
            'k' | 'h' => {
                let (field, last) = if ch == 'k' {
                    (field::HOUR_OF_DAY, 24)
                } else {
                    (field::HOUR, 12)
                };
                let hour = get(field)?;
                self.number(ch, if hour == 0 { last } else { hour }, count)
            }
            'm' => self.number(ch, get(field::MINUTE)?, count),
            's' => self.number(ch, get(field::SECOND)?, count),
            'S' => {
                let ms = get(field::MILLISECOND)? / [100, 10, 1][count.min(3) - 1];
                let more = "0".repeat(count.saturating_sub(3));
                self.number(ch, ms, count.min(3)) + &self.digits(&more)
            }
            'A' => self.number(ch, get(field::MILLISECONDS_IN_DAY)?, count),
            'e' if count < 3 => self.number(ch, get(field::DOW_LOCAL)?, count),
            'c' if count < 3 => self.number(ch, get(field::DOW_LOCAL)?, 1),
            'E' | 'e' => self.name('E', if count < 7 { count.max(3) } else { 3 }, self.day),
            'c' => self.name('c', if count < 7 { count } else { 3 }, self.day),
            'a' => self.name('a', if count < 5 { 4 } else { 5 }, self.day),
            'b' => self.noon(count),
            'B' => self.day_period(count),
            'Q' | 'q' => {
                let quarter = get(field::MONTH)? / 3;
                let context = if ch == 'Q' { "format" } else { "stand-alone" };
                let width = match count {
                    3 => "abbreviated",
                    4 => "wide",
                    _ => "narrow",
                };
                let path = format!("quarters/{context}/{width}/{quarter}");
                if count < 3 {
                    self.number(ch, quarter + 1, count)
                } else {
                    self.of_calendar(&path).unwrap_or_default().to_owned()
                }
            }
            'z' | 'Z' | 'O' | 'v' | 'V' | 'X' | 'x' => self.zone(ch, count)?,
            // The pattern character of a leap month, which is written nothing for.
            'l' => String::new(),
            _ => return Err(UErrorCode::INVALID_FORMAT_ERROR),
        };
        out.push_str(&text);
        Ok(())
    }

    /// A field that ICU4X writes.
    fn name(&self, ch: char, count: usize, day: RataDie) -> String {
        let pattern: String = std::iter::repeat_n(ch, count).collect();
        let kind = self.cal.cal_kind.as_str();
        icu4x(self.locale, kind, &pattern, near(day), self.time).unwrap_or_default()
    }

    /// The name of an era, from ICU's bundle: ICU4X has only the last five
    /// of Japan.
    fn era(&self, era: i32, width: usize) -> &'static str {
        let of = |width| self.of_calendar(&format!("eras/{width}/{era}"));
        let wide = match width {
            4 => of("wide"),
            5 => of("narrow"),
            _ => None,
        };
        wide.or_else(|| of("abbreviated")).unwrap_or_default()
    }

    /// What the locale's bundle has for the calendar.
    fn of_calendar(&self, path: &str) -> Option<&'static str> {
        let bundle = bundle(self.locale)?;
        let of = |kind| bundle.lookup(&format!("calendar/{kind}/{path}"));
        of(self.cal.cal_kind.as_str()).or_else(|| of("gregorian"))
    }

    /// `zeroPaddingNumber()`.
    fn number(&self, field: char, value: i32, min_digits: usize) -> String {
        if let Some(system) = self.overrides.get(field) {
            let base = self.locale.split('@').next().unwrap_or_default();
            let locale = format!("{base}@numbers={system}");
            // UNUM_DECIMAL, UNUM_GROUPING_USED, UNUM_MIN_INTEGER_DIGITS
            if let Ok(mut format) = NumberFormat::open(1, None, &locale) {
                format.set_attribute(1, 0);
                format.set_attribute(4, i32::try_from(min_digits).unwrap_or(1));
                return format.format_i64_string(i64::from(value));
            }
        }
        self.signed(value < 0, &format!("{:0min_digits$}", value.unsigned_abs()))
    }

    /// A number of no more than `max_digits`, its last ones.
    fn last_digits(&self, field: char, value: i32, max_digits: usize) -> String {
        if self.overrides.get(field).is_some() {
            return self.number(field, value, max_digits);
        }
        let digits = format!("{:0max_digits$}", value.unsigned_abs());
        self.signed(value < 0, &digits[digits.len() - max_digits..])
    }

    fn signed(&self, negative: bool, digits: &str) -> String {
        let digits = self.digits(digits);
        if negative {
            let data = LocaleData::get(self.locale);
            format!("{}{digits}", data.symbols[sym::MINUS])
        } else {
            digits
        }
    }

    fn digits(&self, ascii: &str) -> String {
        localized_digits(self.locale, ascii)
    }

    /// `b`: noon has a name in some locales; every other time is AM or PM.
    fn noon(&self, count: usize) -> String {
        let is_noon = self.time.hour.number() == 12
            && !(self.has_minute && self.time.minute.number() != 0)
            && !(self.has_second && self.time.second.number() != 0);
        let noon = is_noon.then(|| self.period_name("noon", count)).flatten();
        noon.unwrap_or_else(|| self.name('a', if count < 5 { 4 } else { 5 }, self.day))
    }

    fn period_name(&self, period: &str, count: usize) -> Option<String> {
        let of = |width| self.of_calendar(&format!("dayPeriod/format/{width}/{period}"));
        let name = match count {
            0..=3 => None,
            5 => of("narrow"),
            _ => of("wide"),
        };
        name.or_else(|| of("abbreviated")).map(str::to_owned)
    }

    /// `DayPeriodRules::getInstance()`.
    fn period_rules(&self) -> Vec<&'static str> {
        let data = crate::locdisp::cal().root("supplementalData");
        let rules = data.item_by_key("dayPeriodRules");
        let mut locale = self.locale.split('@').next().unwrap_or_default();
        loop {
            if let Some(Node::Str(found)) = rules.and_then(|r| r.item_by_key(locale)) {
                return found.split(' ').collect();
            }
            match locale.rsplit_once('_') {
                Some((parent, _)) => locale = parent,
                None => return Vec::new(),
            }
        }
    }

    /// The period of each hour.
    fn period_hours(&self) -> Vec<&'static str> {
        let rules = self.period_rules();
        rules[rules.len().saturating_sub(24)..].to_vec()
    }

    /// `B`: the period of the day, by the rules of the language.
    fn day_period(&self, count: usize) -> String {
        let names = self.period_rules();
        // The names of midnight and noon, if there are, and of each hour.
        let hours = names.len().saturating_sub(24);
        let hour = usize::from(self.time.hour.number());
        let minute = if self.has_minute {
            self.time.minute.number()
        } else {
            0
        };
        let second = if self.has_second {
            self.time.second.number()
        } else {
            0
        };
        let of_hour = names.get(hours + hour).copied();
        let sharp = minute == 0 && second == 0 && hour == 12;
        // CLDR's midnight is of the day before, so ICU does not write it.
        let noon = sharp && names[..hours].contains(&"noon");
        let name = noon
            .then(|| self.period_name("noon", count))
            .flatten()
            .or_else(|| self.period_name(of_hour?, count));
        name.unwrap_or_else(|| self.name('a', if count < 5 { 4 } else { 5 }, self.day))
    }

    /// The time zone fields.
    fn zone(&self, ch: char, count: usize) -> Result<String, UErrorCode> {
        let zone = &self.cal.zone;
        let offset = self.cal.get(field::ZONE_OFFSET)? + self.cal.get(field::DST_OFFSET)?;
        let style = match (ch, count) {
            ('z', 0..=3) => ZoneStyle::Short,
            ('z', _) => ZoneStyle::Long,
            ('Z', 0..=3) => return Ok(iso_offset(offset, false, false, 3)),
            ('Z', 5) => return Ok(iso_offset(offset, true, true, 3)),
            ('Z', _) | ('O', 4) => ZoneStyle::LongGmt,
            ('O', 1) => ZoneStyle::ShortGmt,
            ('v', 1) => ZoneStyle::ShortGeneric,
            ('v', 4) => ZoneStyle::LongGeneric,
            ('V', 1) => return Ok(short_zone_id(zone).to_owned()),
            ('V', 2) => return Ok(zone.id().to_owned()),
            ('V', 3) => ZoneStyle::City,
            ('V', 4) => ZoneStyle::Location,
            ('X' | 'x', 1..=5) => {
                let extended = matches!(count, 3 | 5);
                let parts = [1, 2, 2, 3, 3][count - 1];
                return Ok(iso_offset(offset, extended, ch == 'X', parts));
            }
            _ => return Ok(String::new()),
        };
        Ok(ZoneNames::new(self.locale).format(zone, self.utc_ms, style))
    }
}

/// `TimeZoneFormat::formatOffsetISO8601()`: the hours, the minutes if `parts`
/// is not 1 or they are not zero, the seconds if it is 3 and they are not.
fn iso_offset(offset_ms: i32, extended: bool, utc: bool, parts: u32) -> String {
    let secs = offset_ms.unsigned_abs() / 1000;
    if utc && (secs == 0 || parts < 3 && secs < 60) {
        return "Z".to_owned();
    }
    let sign = if offset_ms < 0 && (secs >= 60 || parts == 3) {
        '-'
    } else {
        '+'
    };
    let (hour, minute, second) = (secs / 3600, secs / 60 % 60, secs % 60);
    let colon = if extended { ":" } else { "" };
    let mut out = format!("{sign}{hour:02}");
    if parts > 1 || minute != 0 {
        let _ = write!(out, "{colon}{minute:02}");
    }
    if parts == 3 && second != 0 {
        let _ = write!(out, "{colon}{second:02}");
    }
    out
}

/// `ZoneMeta::getShortID()`: the BCP 47 ID, or that of the unknown zone.
fn short_zone_id(zone: &ZoneSpec) -> &str {
    match zone {
        ZoneSpec::System(zone) if !zone.short_id.is_empty() => zone.short_id,
        _ => "unk",
    }
}

// ---------------------------------------------------------------------------
// Pattern parsing (`udat_parse` / `udat_parseCalendar`)
// ---------------------------------------------------------------------------

/// `PatternProps::isWhiteSpace()`.
fn is_pattern_space(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r' | ' ' | '\u{85}' | '\u{200E}' | '\u{200F}' | '\u{2028}' | '\u{2029}'
    )
}

/// `u_isUWhiteSpace()` or `PatternProps::isWhiteSpace()`.
fn is_space(c: char) -> bool {
    c.is_whitespace() || is_pattern_space(c)
}

/// `u_isWhitespace()`: without the spaces that do not break.
fn is_breaking_space(c: char) -> bool {
    matches!(c, '\u{1C}'..='\u{1F}')
        || c.is_whitespace() && !matches!(c, '\u{A0}' | '\u{2007}' | '\u{202F}')
}

/// Whether a field is a number (`DateFormatSymbols::isNumericField()`).
fn is_numeric(field: char, count: usize) -> bool {
    match field {
        'y' | 'Y' | 'u' | 'd' | 'D' | 'F' | 'h' | 'H' | 'k' | 'K' | 'm' | 's' | 'S' | 'w' | 'W'
        | 'A' | 'g' | 'r' => true,
        'M' | 'L' | 'Q' | 'q' | 'e' | 'c' => count <= 2,
        _ => false,
    }
}

/// `SimpleDateFormatStaticSets::getIgnorables()` of the field that follows a
/// literal the text does not have.
fn is_ignorable(field: Option<char>, c: char) -> bool {
    c.is_whitespace()
        || match field {
            Some('y' | 'Y' | 'M' | 'L' | 'd') => matches!(c, '-' | ',' | '.' | '/'),
            Some('H' | 'k' | 'K' | 'h' | 'm' | 's') => matches!(c, '-' | '.' | ':'),
            _ => false,
        }
}

/// `u_caseInsensitivePrefixMatch()` as `matchStringWithOptionalDot()` uses
/// it: how much of `text` is `name`, whose last dot may be left out.
fn match_name(text: &[char], name: &str) -> usize {
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let name: Vec<char> = name.chars().collect();
    let same = text.iter().zip(&name);
    let n = same.take_while(|(a, b)| fold(**a) == fold(**b)).count();
    if n > 0 && (n == name.len() || n + 1 == name.len() && name[n] == '.') {
        n
    } else {
        0
    }
}

/// A date being read (`SimpleDateFormat::parse()`).
struct Reader<'a> {
    writer: Writer<'a>,
    text: Vec<char>,
    lenient: bool,
    cal: &'a mut Calendar,
    /// The year has the digits in which the default century starts.
    ambiguous_year: bool,
    hebrew_month: Option<i32>,
    /// Whether the time zone is known by a name for daylight or standard
    /// time.
    daylight: Option<bool>,
    period: Option<String>,
}

impl Reader<'_> {
    /// The number at `pos`, of no more than `limit` digits, and where it
    /// ends (`parseInt()`).
    fn number(&self, field: char, pos: usize, limit: Option<usize>) -> Option<(i32, usize)> {
        if let Some(system) = self.writer.overrides.get(field) {
            let base = self.writer.locale.split('@').next().unwrap_or_default();
            let format = NumberFormat::open(1, None, &format!("{base}@numbers={system}"));
            let (value, length) = format.ok()?.parse_chars(&self.text[pos..])?;
            #[allow(clippy::cast_possible_truncation)]
            return (length > 0).then_some((value as i32, pos + length));
        }
        let digit = |c: char| digit_value(self.writer.locale, c);
        let data = LocaleData::get(self.writer.locale);
        let mut at = pos;
        let minus = |c: char| c == '-' || data.symbols[sym::MINUS].chars().eq([c]);
        let negative = limit.is_none() && self.text.get(at).copied().is_some_and(minus);
        at += usize::from(negative);
        let start = at;
        let end = limit.map_or(self.text.len(), |n| (pos + n).min(self.text.len()));
        let mut value = 0i64;
        while let Some(d) = self.text[..end].get(at).copied().and_then(digit) {
            value = value.saturating_mul(10).saturating_add(i64::from(d));
            at += 1;
        }
        let value = if negative { -value } else { value };
        #[allow(clippy::cast_possible_truncation)]
        let value = value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        (at > start).then_some((value, at))
    }

    /// `matchString()`: the longest of the names at `pos`, and where it ends.
    fn name(&self, pos: usize, names: &[(String, i32)]) -> Option<(i32, usize)> {
        let mut best = (0, 0);
        for (name, value) in names {
            let length = match_name(&self.text[pos..], name);
            if length > best.0 {
                best = (length, *value);
            }
        }
        (best.0 > 0).then_some((best.1, pos + best.0))
    }

    /// The names of the months in `width`.
    fn months(&self, ch: char, width: usize) -> Vec<(String, i32)> {
        // Of a leap year of the Hebrew calendar and of a common one, whose
        // Adar has another name.
        let years: &[i32] = match self.writer.cal.cal_kind.as_str() {
            "hebrew" => &[5784, 5785],
            _ => &[1],
        };
        let mut names = Vec::new();
        for &year in years {
            let now = self.writer.cal.at_time(0.0);
            let last = now.limit(field::MONTH, 1).unwrap_or(11);
            for month in 0..=last {
                let mut cal = now.clone();
                let year = if years.len() == 1 {
                    now.get(field::EXTENDED_YEAR).unwrap_or(year)
                } else {
                    year
                };
                cal.clear();
                cal.set(field::EXTENDED_YEAR, year);
                cal.set(field::MONTH, month);
                cal.set(field::DAY_OF_MONTH, 1);
                let Ok(day) = cal.get(field::JULIAN_DAY) else {
                    continue;
                };
                let day = RataDie::new(i64::from(day) - 2_440_588 + UNIX_EPOCH_RD);
                let day = month_day(&cal, day).unwrap_or(day);
                let month = cal.get(field::MONTH).unwrap_or(month);
                names.push((self.writer.name(ch, width, day), month));
            }
        }
        names
    }

    /// The names of the sixty years of a cycle.
    fn years(&self) -> Vec<(String, i32)> {
        let name = |n: i32| {
            let july = php_date::time::epoch_days_from_ymd(1983 + i64::from(n), 7, 1);
            let day = RataDie::new(july + UNIX_EPOCH_RD);
            (self.writer.name('U', 1, day), n)
        };
        (1..=60).map(name).collect()
    }

    fn weekdays(&self, ch: char, width: usize) -> Vec<(String, i32)> {
        // 1 January 2023 is a Sunday.
        let sunday = 19_358 + UNIX_EPOCH_RD;
        let name = |d: i32| {
            let day = RataDie::new(sunday + i64::from(d));
            (self.writer.name(ch, width, day), d + 1)
        };
        (0..7).map(name).collect()
    }

    fn am_pm(&self, width: usize) -> Vec<(String, i32)> {
        let name = |hour: u8| {
            let time = Time::try_new(hour * 12, 0, 0, 0).unwrap_or_else(|_| Time::start_of_day());
            let pattern: String = std::iter::repeat_n('a', width).collect();
            let kind = self.writer.cal.cal_kind.as_str();
            let name = icu4x(self.writer.locale, kind, &pattern, self.writer.day, time);
            (name.unwrap_or_default(), i32::from(hour))
        };
        [0, 1].map(name).into()
    }

    fn eras(&self, width: usize) -> Vec<(String, i32)> {
        let last = self.writer.cal.limit(field::ERA, 1).unwrap_or(0);
        let name = |era| (self.writer.era(era, width).to_owned(), era);
        (0..=last).map(name).collect()
    }

    fn quarters(&self, ch: char, width: &str) -> Vec<(String, i32)> {
        let context = if ch == 'Q' { "format" } else { "stand-alone" };
        let name = |quarter: i32| {
            let path = format!("quarters/{context}/{width}/{quarter}");
            let name = self.writer.of_calendar(&path).unwrap_or_default();
            (name.to_owned(), quarter * 3)
        };
        (0..4).map(name).collect()
    }

    /// The first of the lists that has the name at `pos`.
    fn any_name<const N: usize>(
        &self,
        pos: usize,
        lists: [&dyn Fn() -> Vec<(String, i32)>; N],
    ) -> Option<(i32, usize)> {
        lists.into_iter().find_map(|names| self.name(pos, &names()))
    }

    /// `matchLiterals()`.
    fn literal(&self, literal: &str, next: Option<char>, start: usize) -> Option<usize> {
        let mut literal: &str = literal;
        let mut t = start;
        if self.lenient {
            literal = literal.trim_matches(is_breaking_space);
            while self.text.get(t).copied().is_some_and(is_breaking_space) {
                t += 1;
            }
        }
        let literal: Vec<char> = literal.chars().collect();
        let mut p = 0;
        while p < literal.len() && t < self.text.len() {
            let from = p;
            while literal.get(p).copied().is_some_and(is_pattern_space) {
                p += 1;
            }
            if p > from {
                let from = t;
                while self.text.get(t).copied().is_some_and(is_space) {
                    t += 1;
                }
                if !self.lenient && t == from {
                    return None;
                }
                if p >= literal.len() {
                    break;
                }
            }
            match self.text.get(t) {
                Some(&c) if c == literal[p] => {}
                Some(&c) if self.lenient && is_pattern_space(c) => {
                    t += 1;
                    continue;
                }
                _ if self.lenient => break,
                _ => return None,
            }
            p += 1;
            t += 1;
        }
        if p == 0 {
            t = start;
            while self.text.get(t).is_some_and(|&c| is_ignorable(next, c)) {
                t += 1;
            }
        }
        Some(t)
    }

    /// `subParse()`: reads a field at `pos`, which is moved over spaces, of
    /// `count` characters if it `abuts` on another number. Returns where it
    /// ends.
    fn field(&mut self, pos: &mut usize, ch: char, count: usize, abuts: bool) -> Option<usize> {
        while self.text.get(*pos).copied().is_some_and(is_space) {
            *pos += 1;
        }
        let start = *pos;
        if start >= self.text.len() {
            return None;
        }
        let limit = abuts.then_some(count);
        if limit.is_some_and(|n| start + n > self.text.len()) {
            return None;
        }
        // A name may start like a number of Hebrew letters.
        let named = matches!(ch, 'M' | 'L' | 'E' | 'e' | 'c' | 'Q' | 'q') && count > 2;
        let number = if named {
            None
        } else {
            self.number(ch, start, limit)
        };
        let kind = self.writer.cal.cal_kind.clone();
        let chinese = matches!(kind.as_str(), "chinese" | "dangi");
        // How far off the calendar's limits what is written is.
        let bias = match ch {
            'M' | 'L' => Some((field::MONTH, 1)),
            'd' => Some((field::DAY_OF_MONTH, 0)),
            'm' => Some((field::MINUTE, 0)),
            's' => Some((field::SECOND, 0)),
            _ => None,
        };
        if let (false, Some((field, bias)), Some((value, _))) = (self.lenient, bias, number) {
            let limit = |ty| self.cal.limit(field, ty).unwrap_or(0) + bias;
            if !(limit(0)..=limit(1)).contains(&value) {
                return None;
            }
        }
        let two_digits = |end: usize| {
            let digit = |&c: &char| digit_value(self.writer.locale, c).is_some();
            end == start + 2 && self.text[start..end].iter().all(digit)
        };
        let (field, value, end) = match ch {
            'G' if !chinese => {
                let width = count.clamp(3, 5);
                let (era, end) = self.name(start, &self.eras(width))?;
                (field::ERA, era, end)
            }
            'y' | 'Y' => {
                let (mut year, end) = number?;
                if self.writer.overrides.get('y') == Some("hebr") && year < 1000 {
                    year += 5000;
                } else if two_digits(end) && !chinese && (count < 3 || ch == 'Y') {
                    if let Some(first) = self.default_century() {
                        self.ambiguous_year = year == first % 100;
                        year += first / 100 * 100 + if year < first % 100 { 100 } else { 0 };
                    }
                }
                if ch == 'Y' {
                    (field::YEAR_WOY, year, end)
                } else {
                    self.cal.set(field::YEAR, year);
                    if let Some(month) = self.hebrew_month.take() {
                        self.set_hebrew_month(month);
                    }
                    return Some(end);
                }
            }
            'U' => {
                let named = chinese.then(|| self.name(start, &self.years())).flatten();
                let (year, end) = named.or(number)?;
                (field::YEAR, year, end)
            }
            'r' => {
                let (year, end) = number?;
                self.cal.set_related_year(year);
                return Some(end);
            }
            'M' | 'L' => {
                let of = |width| move |r: &Self| r.months(ch, width);
                let (wide, short) = (of(4), of(3));
                let named = if number.is_some() {
                    None
                } else {
                    self.any_name(start, [&|| wide(self), &|| short(self)])
                };
                match (number, named) {
                    (Some((month, end)), _) if kind == "hebrew" => {
                        if self.cal.is_set(field::YEAR) {
                            self.set_hebrew_month(month);
                        } else {
                            self.hebrew_month = Some(month);
                        }
                        return Some(end);
                    }
                    (Some((month, end)), _) => (field::MONTH, month - 1, end),
                    (None, named) => {
                        let (month, end) = named?;
                        (field::MONTH, month, end)
                    }
                }
            }
            'k' | 'H' | 'h' | 'K' => {
                let (hour, end) = number?;
                if !(0..=24).contains(&hour) {
                    return None;
                }
                let (field, last) = match ch {
                    'k' => (field::HOUR_OF_DAY, 24),
                    'H' => (field::HOUR_OF_DAY, -1),
                    'h' => (field::HOUR, 12),
                    _ => (field::HOUR, -1),
                };
                (field, if hour == last { 0 } else { hour }, end)
            }
            'S' => {
                let (value, end) = number?;
                let digits = u32::try_from(end - start).unwrap_or(3);
                let ms = if digits < 3 {
                    value * 10i32.pow(3 - digits)
                } else {
                    value / 10i32.pow((digits - 3).min(9))
                };
                (field::MILLISECOND, ms, end)
            }
            'E' | 'e' | 'c' => {
                if let (true, true, Some((dow, end))) = (ch != 'E', count <= 2, number) {
                    (field::DOW_LOCAL, dow, end)
                } else {
                    let name = if ch == 'c' { 'c' } else { 'E' };
                    let of = |width| move |r: &Self| r.weekdays(name, width);
                    let (wide, short, shorter, narrow) = (of(4), of(3), of(6), of(5));
                    let named = self.any_name(
                        start,
                        [&|| wide(self), &|| short(self), &|| shorter(self), &|| {
                            narrow(self)
                        }],
                    );
                    let (dow, end) = named?;
                    (field::DAY_OF_WEEK, dow, end)
                }
            }
            'a' | 'b' | 'B' => {
                let half = self.any_name(start, [&|| self.am_pm(4), &|| self.am_pm(5)]);
                if let Some((half, end)) = half {
                    (field::AM_PM, half, end)
                } else if ch == 'a' {
                    return None;
                } else {
                    let (period, end) = self.day_period(start)?;
                    self.period = Some(period);
                    return Some(end);
                }
            }
            'Q' | 'q' => {
                if let Some((quarter, end)) = number.filter(|_| count <= 2) {
                    (field::MONTH, (quarter - 1) * 3, end)
                } else {
                    let of = |width| self.quarters(ch, width);
                    let named = self.any_name(
                        start,
                        [&|| of("wide"), &|| of("abbreviated"), &|| of("narrow")],
                    );
                    let (month, end) = named?;
                    (field::MONTH, month, end)
                }
            }
            'z' | 'Z' | 'O' | 'v' | 'V' | 'X' | 'x' => return self.zone(start, ch, count),
            _ => {
                let field = match ch {
                    'G' => field::ERA,
                    'd' => field::DAY_OF_MONTH,
                    'D' => field::DAY_OF_YEAR,
                    'F' => field::DAY_OF_WEEK_IN_MONTH,
                    'g' => field::JULIAN_DAY,
                    'u' => field::EXTENDED_YEAR,
                    'w' => field::WEEK_OF_YEAR,
                    'W' => field::WEEK_OF_MONTH,
                    'm' => field::MINUTE,
                    's' => field::SECOND,
                    'A' => field::MILLISECONDS_IN_DAY,
                    _ => return None,
                };
                let (value, end) = number?;
                if abuts && !self.lenient && end < start + count {
                    return None;
                }
                (field, value, end)
            }
        };
        self.cal.set(field, value);
        Some(end)
    }

    fn set_hebrew_month(&mut self, month: i32) {
        let leap = self.cal.is_leap_hebrew_year().unwrap_or(true);
        let month = if !leap && month >= 6 {
            month
        } else {
            month - 1
        };
        self.cal.set(field::MONTH, month);
    }

    /// `defaultCenturyStartYear()`: 80 years ago, in the calendars that
    /// have no short eras.
    fn default_century(&self) -> Option<i32> {
        if self.writer.cal.cal_kind == "japanese" {
            return None;
        }
        self.century_start().get(field::YEAR).ok()
    }

    fn century_start(&self) -> Calendar {
        let mut start = self.writer.cal.at_time(ucal::now());
        let _ = start.add(field::YEAR, -80);
        start
    }

    /// The name of a period of the day at `pos`.
    fn day_period(&self, pos: usize) -> Option<(String, usize)> {
        const PERIODS: [&str; 10] = [
            "midnight",
            "noon",
            "morning1",
            "afternoon1",
            "evening1",
            "night1",
            "morning2",
            "afternoon2",
            "evening2",
            "night2",
        ];
        let mut best = (0, "");
        for count in [3, 5, 4] {
            for period in PERIODS {
                let name = self.writer.period_name(period, count).unwrap_or_default();
                let length = match_name(&self.text[pos..], &name);
                if length > best.0 {
                    best = (length, period);
                }
            }
        }
        (best.0 > 0).then(|| (best.1.to_owned(), pos + best.0))
    }

    /// Reads a time zone: an offset, an ID or a name.
    fn zone(&mut self, pos: usize, ch: char, count: usize) -> Option<usize> {
        let rest: String = self.text[pos..].iter().collect();
        let chars = |bytes: usize| pos + rest[..bytes].chars().count();
        if ch == 'V' && count == 2 {
            let is_id = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+');
            let id = &rest[..rest.find(|c| !is_id(c)).unwrap_or(rest.len())];
            let zone = ZoneSpec::create(id);
            if zone.id() == "Etc/Unknown" && id != "Etc/Unknown" {
                return None;
            }
            self.cal.set_zone(zone);
            return Some(chars(id.len()));
        }
        let names = ZoneNames::new(self.writer.locale);
        if let Some((offset, bytes)) = names.parse_gmt(&rest).or_else(|| parse_tz_offset(&rest)) {
            self.cal
                .set_zone(ZoneSpec::create(&zones::custom_id(offset / 1000)));
            return Some(chars(bytes));
        }
        let style = match (ch, count) {
            ('z', 0..=3) => ZoneStyle::Short,
            ('z', _) => ZoneStyle::Long,
            ('v', 0..=3) => ZoneStyle::ShortGeneric,
            ('v', _) => ZoneStyle::LongGeneric,
            ('V', 3) => ZoneStyle::City,
            ('V', _) => ZoneStyle::Location,
            _ => return None,
        };
        let matches = |name: &str| match_name(&self.text[pos..], name);
        if matches!(style, ZoneStyle::Short | ZoneStyle::Long) {
            let (zone, daylight, length) = names.find(style == ZoneStyle::Short, matches)?;
            self.daylight = Some(daylight);
            self.cal.set_zone(zone);
            return Some(pos + length);
        }
        let now = ucal::now();
        let named = |zone: &ZoneSpec| matches(&names.format(zone, now, style));
        let own = self.cal.zone.clone();
        let mut best = (named(&own), own);
        if best.0 == 0 {
            for zone in zones::all().iter().filter(|z| z.canonical == z.id) {
                let zone = ZoneSpec::System(zone);
                let length = named(&zone);
                if length > best.0 {
                    best = (length, zone);
                }
            }
        }
        if best.0 == 0 {
            return None;
        }
        self.cal.set_zone(best.1);
        Some(pos + best.0)
    }

    /// What is only known once all is read.
    fn finish(&mut self) -> Result<(), UErrorCode> {
        if let Some(period) = self.period.take() {
            // The half of the day the period is in at this hour.
            let hours = self.writer.period_hours();
            let of = |hour: i32| hours.get(usize::try_from(hour).ok()?).copied();
            // Before the hour is read, which computes the other fields.
            let half_known = !self.cal.is_set(field::HOUR) || self.cal.is_set(field::HOUR_OF_DAY);
            let hour = self.cal.clone().get(field::HOUR)?;
            if !half_known {
                let pm = of(hour) != Some(period.as_str())
                    && (of(hour + 12) == Some(period.as_str()) || period == "noon");
                self.cal.set(field::AM_PM, i32::from(pm));
            }
        }
        if self.ambiguous_year {
            let start = self.century_start();
            if self.cal.clone().millis()? < start.millis()? {
                self.cal.set(field::YEAR, start.get(field::YEAR)? + 100);
            }
        }
        if let Some(daylight) = self.daylight {
            // The offsets of the zone then, for the time that was named.
            let mut local = self.cal.clone();
            local.set(field::ZONE_OFFSET, 0);
            local.set(field::DST_OFFSET, 0);
            let zone = &self.cal.zone;
            let side = (zones::Side::Former, zones::Side::Latter);
            let (raw, dst) = zone.offset_from_local_ms(local.millis()?, side.0, side.1);
            let dst = match (daylight, dst) {
                (false, _) => 0,
                (true, 0) => match zone.dst_savings_ms(ucal::now()) {
                    0 => 3_600_000,
                    savings => savings,
                },
                (true, dst) => dst,
            };
            self.cal.set(field::ZONE_OFFSET, raw);
            self.cal.set(field::DST_OFFSET, dst);
        }
        Ok(())
    }

    /// Reads the fields of the pattern from `pos` on: where they end, or
    /// where one is not right.
    fn read(&mut self, tokens: &[PatToken], mut pos: usize) -> Result<usize, usize> {
        let numeric = |i: usize| matches!(tokens.get(i), Some(PatToken::Field(ch, count)) if is_numeric(*ch, *count));
        let mut i = 0;
        // The first of the numbers that follow each other, where it starts,
        // and by how much it has been shortened to leave digits for them.
        let mut run: Option<(usize, usize, usize)> = None;
        while let Some(token) = tokens.get(i) {
            let (ch, mut count) = match token {
                PatToken::Literal(literal) => {
                    run = None;
                    let next = match tokens.get(i + 1) {
                        Some(PatToken::Field(ch, _)) => Some(*ch),
                        _ => None,
                    };
                    pos = self.literal(literal, next, pos).ok_or(pos)?;
                    i += 1;
                    continue;
                }
                PatToken::Field(ch, count) => (*ch, *count),
            };
            if !numeric(i) {
                run = None;
            } else if run.is_none() && numeric(i + 1) {
                run = Some((i, pos, 0));
            }
            if let Some((first, start, shorter)) = &mut run {
                if *first == i {
                    count -= *shorter;
                    *shorter += 1;
                    if count == 0 {
                        return Err(pos);
                    }
                }
                let (first, start) = (*first, *start);
                if let Some(end) = self.field(&mut pos, ch, count, true) {
                    pos = end;
                    i += 1;
                } else {
                    i = first;
                    pos = start;
                }
                continue;
            }
            if ch != 'l' {
                match self.field(&mut pos, ch, count, false) {
                    Some(end) => pos = end,
                    // An era may be missing, with the space after it.
                    None if ch == 'G' => {
                        if let Some(PatToken::Literal(text)) = tokens.get(i + 1) {
                            let rest = text.trim_start_matches(is_pattern_space);
                            if !rest.is_empty() {
                                pos = self.literal(rest, None, pos).ok_or(pos)?;
                            }
                            i += 1;
                        }
                    }
                    None => return Err(pos),
                }
            }
            i += 1;
        }
        // A dot that ends an abbreviation the pattern has none for.
        let after_name =
            matches!(tokens.last(), Some(PatToken::Field(c, n)) if !is_numeric(*c, *n));
        if self.lenient && after_name && self.text.get(pos) == Some(&'.') {
            pos += 1;
        }
        self.finish().map_err(|_| pos)?;
        Ok(pos)
    }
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
    let rest = input
        .strip_prefix("GMT")
        .or_else(|| input.strip_prefix("UTC"))
        .unwrap_or(input);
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
    } else if after_h.len() >= 2
        && after_h.as_bytes()[0].is_ascii_digit()
        && after_h.as_bytes()[1].is_ascii_digit()
    {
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
