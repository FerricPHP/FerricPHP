// Derived from ICU 74.2 icu4c/source/i18n/dtptngen.cpp
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! Rust date/time pattern generator replacing ICU's `udatpg_*` binding,
//! backed by `icu_datetime`.

#![allow(clippy::match_same_arms, clippy::too_many_lines)]

use icu_calendar::{cal, types::RataDie, Date};
use icu_datetime::fieldsets::builder::{DateFields, FieldSetBuilder, ZoneStyle};
use icu_datetime::input::{Time, TimeZone, ZonedDateTime};
use icu_datetime::options::{Length, SubsecondDigits, TimePrecision, YearStyle};
use icu_datetime::preferences::HourCycle;
use icu_datetime::{DateTimeFormatterPreferences, FixedCalendarDateTimeFormatter};
use icu_time::zone::{UtcOffset, ZoneNameTimestamp};
use php_intl_dates::Dates;
use writeable::Writeable;

use crate::error::UErrorCode;
use crate::locdisp::resbund;
use crate::sys::ucal::{self, UNIX_EPOCH_RD};
use crate::ustr;

/// A date/time pattern generator (`udatpg_*`).
#[derive(Debug, Clone)]
pub struct PatternGenerator {
    locale: String,
}

impl PatternGenerator {
    /// `udatpg_open(locale)`.
    pub fn open(locale: &str) -> Result<Self, UErrorCode> {
        let loc = if locale.is_empty() {
            crate::common::default_locale()
        } else {
            locale.to_owned()
        };
        Ok(Self { locale: loc })
    }

    /// `udatpg_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        Ok(self.clone())
    }

    /// `udatpg_getBestPattern()`.
    pub fn best_pattern(&mut self, skel_u16: &[u16]) -> Result<Vec<u16>, UErrorCode> {
        let skel = ustr::from_u16(skel_u16)?;
        let clean = extract_skeleton(&skel, false);
        if clean.is_empty() {
            return Ok(Vec::new());
        }
        // Fractions have no skeletons of their own: they follow the seconds.
        let fraction = clean.chars().filter(|&c| c == 'S').count();
        let seconds = clean.contains('s');
        let clean = if seconds {
            clean.replace('S', "")
        } else {
            clean
        };
        let mut pat = best_pattern_for_locale(&self.locale, &clean);
        if fraction > 0 && seconds {
            let data = crate::icu4x::numdata::LocaleData::get(&self.locale);
            let decimal = &data.symbols[crate::icu4x::numdata::sym::DECIMAL];
            if let Some(end) = pat.rfind('s') {
                pat.insert_str(end + 1, &format!("{decimal}{}", "S".repeat(fraction)));
            }
        }
        Ok(pat.encode_utf16().collect())
    }
}

/// `udatpg_getSkeleton()`.
pub fn skeleton(pattern: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    let s = ustr::from_u16(pattern)?;
    Ok(extract_skeleton(&s, false).encode_utf16().collect())
}

/// `udatpg_getBaseSkeleton()`.
pub fn base_skeleton(pattern: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    let s = ustr::from_u16(pattern)?;
    Ok(extract_skeleton(&s, true).encode_utf16().collect())
}

/// Canonical ICU skeleton field slot ordering.
fn field_slot(ch: char) -> Option<usize> {
    match ch {
        'G' => Some(0),
        'y' | 'Y' | 'u' | 'U' | 'r' => Some(1),
        'Q' | 'q' => Some(2),
        'M' | 'L' => Some(3),
        'w' | 'W' => Some(4),
        'd' | 'D' | 'F' | 'g' => Some(5),
        'E' | 'e' | 'c' => Some(6),
        'a' | 'b' | 'B' => Some(7),
        'h' | 'H' | 'k' | 'K' | 'j' | 'J' | 'C' => Some(8),
        'm' => Some(9),
        's' | 'A' => Some(10),
        'S' => Some(11),
        'z' | 'Z' | 'O' | 'v' | 'V' | 'X' | 'x' => Some(12),
        _ => None,
    }
}

fn canonical_skeleton_char(ch: char) -> char {
    match ch {
        'L' => 'M',
        'q' => 'Q',
        'c' => 'e',
        _ => ch,
    }
}

/// Extracts either the canonical skeleton (`base == false`) or base skeleton (`base == true`).
fn extract_skeleton(pattern: &str, base: bool) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let n = chars.len();
    let mut i = 0;
    let mut slots: [Option<(char, usize)>; 13] = [None; 13];

    while i < n {
        let c = chars[i];
        if c == '\'' {
            if i + 1 < n && chars[i + 1] == '\'' {
                i += 2;
                continue;
            }
            i += 1;
            while i < n {
                if chars[i] == '\'' {
                    if i + 1 < n && chars[i + 1] == '\'' {
                        i += 2;
                    } else {
                        i += 1;
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if c.is_ascii_alphabetic() {
            let start = i;
            while i < n && chars[i] == c {
                i += 1;
            }
            let len = i - start;
            if let Some(slot) = field_slot(c) {
                let canon = canonical_skeleton_char(c);
                // Keep first occurrence per slot (matching ICU's canonical field table).
                if slots[slot].is_none() {
                    slots[slot] = Some((canon, len));
                }
            }
        } else {
            i += 1;
        }
    }

    let mut out = String::new();
    for entry in slots.into_iter().flatten() {
        let (ch, len) = entry;
        if base {
            // Base skeleton: numeric fields collapse to 1 char, while text-width
            // month/quarter/weekday fields (`MMM`, `MMMM`, `MMMMM`, `EEE`, etc.) keep their length.
            let (bch, blen) = match ch {
                'M' if len >= 3 => ('M', len),
                'M' => ('M', 1),
                'Q' if len >= 3 => ('Q', len),
                'Q' => ('Q', 1),
                'E' | 'e' if len >= 4 => ('E', len),
                'E' | 'e' => ('E', 1),
                'y' | 'Y' | 'u' | 'U' | 'r' => ('y', 1),
                'H' | 'k' => ('H', 1),
                'h' | 'K' => ('h', 1),
                'j' | 'J' | 'C' => ('j', 1),
                'z' | 'Z' | 'O' | 'v' | 'V' | 'X' | 'x' => (ch, 1),
                other => (other, 1),
            };
            for _ in 0..blen {
                out.push(bch);
            }
        } else {
            for _ in 0..len {
                out.push(ch);
            }
        }
    }
    out
}

/// The fields of a skeleton that numbers may be written for.
fn is_numeric_field(ch: char, len: usize) -> bool {
    match ch {
        'M' | 'L' | 'Q' | 'q' | 'e' | 'c' => len < 3,
        'G' | 'E' | 'a' | 'b' | 'B' | 'z' | 'v' | 'V' | 'O' => false,
        _ => true,
    }
}

type Fields = [Option<(char, usize)>; 13];

/// `getBestRaw()` for the skeletons that the locale has a pattern for: the
/// pattern of `fields` in `availableFormats`, and the skeleton it is under.
fn available(locale: &str, fields: &Fields) -> Option<(&'static str, String)> {
    let default = crate::common::default_locale();
    let bundle = resbund::open(crate::locdisp::cal(), locale.as_bytes(), &default).ok()?;
    let kind = ucal::calendar_kind_from_locale(locale, ucal::caltype::TRADITIONAL);
    // A field in the widths CLDR has skeletons with, the closest first.
    let widths = |field: Option<(char, usize)>| match field {
        None => vec![String::new()],
        Some(('M' | 'L', 4..)) => vec!["MMMM".to_owned(), "MMM".to_owned()],
        Some(('Q', 4..)) => vec!["QQQQ".to_owned(), "QQQ".to_owned()],
        Some((c @ ('M' | 'L' | 'Q'), 3)) => vec![c.to_string().replace('L', "M").repeat(3)],
        Some(('E', 4..)) => vec!["EEEE".to_owned(), "E".to_owned()],
        // Any name of the time zone goes where the generic one does.
        Some(('z', _)) => vec!["z".to_owned(), "v".to_owned()],
        // Those of the calendars with eras have four digits.
        Some(('y' | 'Y' | 'u' | 'U' | 'r', _)) => vec!["y".to_owned(), "yyyy".to_owned()],
        Some((c, _)) => vec![c.to_string().replace('L', "M")],
    };
    let mut keys = vec![String::new()];
    // The order of the fields in a skeleton of CLDR.
    for slot in [0, 1, 2, 3, 4, 6, 5, 7, 8, 9, 10, 11, 12] {
        let widths = widths(fields[slot]);
        let longer = |key: &String| {
            widths
                .iter()
                .map(|w| format!("{key}{w}"))
                .collect::<Vec<_>>()
        };
        keys = keys.iter().flat_map(longer).collect();
    }
    let kinds = [kind.as_str(), "gregorian"];
    let found = kinds.into_iter().find_map(|kind| {
        keys.iter().find_map(|key| {
            let path = format!("calendar/{kind}/availableFormats/{key}");
            Some((bundle.lookup(&path)?, key.clone()))
        })
    });
    found
}

/// `adjustFieldTypes()`: `pattern`, found under the skeleton `key`, with the
/// widths of the fields asked for.
fn adjust(pattern: &str, key: &str, fields: &Fields) -> String {
    let mut of_key: Fields = [None; 13];
    for (c, len) in runs(key) {
        if let Some(slot) = field_slot(c) {
            of_key[slot] = Some((c, len));
        }
    }
    let mut out = String::new();
    let mut quoted = false;
    for (c, len) in runs(pattern) {
        if c == '\'' && len % 2 == 1 {
            quoted = !quoted;
        }
        let slot = field_slot(c).filter(|_| !quoted);
        let asked = slot.and_then(|slot| Some((slot, fields[slot]?)));
        let Some((slot, (ask, ask_len))) = asked else {
            out.extend(std::iter::repeat_n(c, len));
            continue;
        };
        let ask_len = if ask == 'E' { ask_len.max(3) } else { ask_len };
        let key_len = of_key[slot].map_or(0, |f| f.1);
        let key_numeric = of_key[slot].is_some_and(|f| is_numeric_field(f.0, f.1));
        // The widths of hours, minutes and seconds are the locale's, and so
        // is a number in place of a name.
        let keep =
            matches!(slot, 8..=10) || key_len == ask_len || is_numeric_field(c, len) != key_numeric;
        let len = if keep { len } else { ask_len };
        let c = match slot {
            1 if ask != 'Y' => c,
            3 | 6 | 8 => c,
            _ => ask,
        };
        out.extend(std::iter::repeat_n(c, len));
    }
    out
}

/// The runs of the same character.
fn runs(text: &str) -> Vec<(char, usize)> {
    let mut runs: Vec<(char, usize)> = Vec::new();
    for c in text.chars() {
        match runs.last_mut() {
            Some(run) if run.0 == c => run.1 += 1,
            _ => runs.push((c, 1)),
        }
    }
    runs
}

/// The pattern of the full or the long style, whose skeletons ICU knows as
/// well: of a date with a weekday, and of a time with its zone.
fn of_style(locale: &str, fields: &Fields) -> Option<String> {
    let style = match (fields[3], fields[6], fields[10], fields[12]) {
        (Some((_, 4)), Some(('E', 4)), None, None) => 4,
        (None, None, Some(_), Some(('z', len))) => usize::from(len < 4),
        _ => return None,
    };
    let kind = ucal::calendar_kind_from_locale(locale, ucal::caltype::TRADITIONAL);
    let pattern = *crate::sys::udat::date_time_patterns(locale, &kind).get(style)?;
    let mut own: Fields = [None; 13];
    for (c, len) in runs(&extract_skeleton(pattern, false)) {
        own[field_slot(c)?] = Some((c, len));
    }
    // AM and PM go with the hours.
    own[7] = None;
    let same = |(a, b): (&Option<(char, usize)>, &Option<(char, usize)>)| match (a, b) {
        (Some(a), Some(b)) => a.0 == b.0,
        (a, b) => a.is_none() && b.is_none(),
    };
    let long = |f: Option<(char, usize)>| f.is_none_or(|f| f.1 == 4);
    let names = |f: &Fields| long(f[3]) && long(f[6]);
    (own.iter().zip(fields).all(same) && names(&own))
        .then(|| adjust(pattern, &extract_skeleton(pattern, false), fields))
}

/// `getBestPattern()` from the locale's `availableFormats`: of all the fields,
/// or of the date and of the time, put together.
fn from_available(locale: &str, fields: &Fields) -> Option<String> {
    let mut fields = *fields;
    if let Some(('j', len)) = fields[8] {
        // The hours of the locale's time.
        let time = crate::sys::udat::date_time_patterns(locale, "gregorian")
            .get(3)
            .copied()?;
        let hour = runs(time)
            .into_iter()
            .find(|r| matches!(r.0, 'H' | 'h' | 'K' | 'k'))?;
        let cycle = crate::sys::loc::keyword_value(locale, "hours").unwrap_or_default();
        let hour = match cycle.as_str() {
            "h11" | "h12" => 'h',
            "h23" | "h24" => 'H',
            _ if matches!(hour.0, 'H' | 'k') => 'H',
            _ => 'h',
        };
        fields[8] = Some((hour, len));
    }
    // The pattern of `h` has AM and PM without being asked for them.
    if matches!(fields[7], Some(('a', _))) && fields[8].is_some() {
        fields[7] = None;
    }
    let find = |fields: &Fields| {
        let (pattern, key) = available(locale, fields)?;
        Some(adjust(pattern, &key, fields))
    };
    if let Some(pattern) = of_style(locale, &fields).or_else(|| find(&fields)) {
        return Some(pattern);
    }
    // CLDR's patterns with a week depend on its number, and ICU has none.
    if fields[4].is_some() {
        return Some(String::new());
    }
    let (mut date, mut time) = (fields, fields);
    date[7..].fill(None);
    time[..7].fill(None);
    if date == fields || time == fields {
        return None;
    }
    let date = of_style(locale, &date).or_else(|| find(&date))?;
    let time = of_style(locale, &time).or_else(|| find(&time))?;
    let style = match (fields[3], fields[6]) {
        (Some((_, 4)), Some(_)) => 0,
        (Some((_, 4)), None) => 1,
        (Some((_, 3)), _) => 2,
        _ => 3,
    };
    Some(crate::sys::udat::glue_of_style(locale, style, &date, &time))
}

fn best_pattern_for_locale(locale: &str, clean_skel: &str) -> String {
    let mut fields: [Option<(char, usize)>; 13] = [None; 13];
    let chars: Vec<char> = clean_skel.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        while i < chars.len() && chars[i] == c {
            i += 1;
        }
        if let Some(slot) = field_slot(c) {
            fields[slot] = Some((c, i - start));
        }
    }

    if let Some(pattern) = from_available(locale, &fields) {
        return pattern;
    }

    let has_era = fields[0].is_some();
    let has_year = fields[1].is_some();
    let has_month = fields[3].is_some();
    let has_day = fields[5].is_some();
    let has_weekday = fields[6].is_some();
    let has_hour = fields[8].is_some();
    let has_min = fields[9].is_some();
    let has_sec = fields[10].is_some() || fields[11].is_some();
    let _has_zone = fields[12].is_some();

    let mut builder = FieldSetBuilder::new();
    builder.date_fields = match (has_year, has_month, has_day, has_weekday) {
        (true, true, true, true) => Some(DateFields::YMDE),
        (true, true, true, false) => Some(DateFields::YMD),
        (false, true, true, true) => Some(DateFields::MDE),
        (false, true, true, false) => Some(DateFields::MD),
        (false, false, true, true) => Some(DateFields::DE),
        (false, false, true, false) => Some(DateFields::D),
        (false, false, false, true) => Some(DateFields::E),
        (true, true, false, false) => Some(DateFields::YM),
        (false, true, false, false) => Some(DateFields::M),
        (true, false, false, false) => Some(DateFields::Y),
        _ => None,
    };

    // Determine length from month/weekday field width.
    let length = if let Some((_, ml)) = fields[3] {
        match ml {
            4.. => Length::Long,
            3 => Length::Medium,
            _ => Length::Short,
        }
    } else if let Some((_, wl)) = fields[6] {
        match wl {
            4.. => Length::Long,
            3 => Length::Medium,
            _ => Length::Short,
        }
    } else {
        Length::Short
    };
    builder.length = Some(length);

    if has_era {
        builder.year_style = Some(YearStyle::WithEra);
    } else if let Some((_, yl)) = fields[1] {
        if yl >= 4 {
            builder.year_style = Some(YearStyle::Full);
        }
    }

    if has_hour || has_min || has_sec {
        builder.time_precision = if let Some((sc, sl)) = fields[11].or(fields[10]) {
            if sc == 'S' {
                Some(TimePrecision::Subsecond(match sl {
                    1 => SubsecondDigits::S1,
                    2 => SubsecondDigits::S2,
                    3 => SubsecondDigits::S3,
                    4 => SubsecondDigits::S4,
                    5 => SubsecondDigits::S5,
                    6 => SubsecondDigits::S6,
                    7 => SubsecondDigits::S7,
                    8 => SubsecondDigits::S8,
                    _ => SubsecondDigits::S9,
                }))
            } else {
                Some(TimePrecision::Second)
            }
        } else if has_min {
            Some(TimePrecision::Minute)
        } else {
            Some(TimePrecision::Hour)
        };
    }

    if let Some((zc, zl)) = fields[12] {
        builder.zone_style = Some(match (zc, zl) {
            ('z', 4..) => ZoneStyle::SpecificLong,
            ('z', _) => ZoneStyle::SpecificShort,
            ('v', 4..) => ZoneStyle::GenericLong,
            ('v', _) => ZoneStyle::GenericShort,
            ('O', 4..) => ZoneStyle::LocalizedOffsetLong,
            ('O', _) => ZoneStyle::LocalizedOffsetShort,
            ('V', 3) => ZoneStyle::ExemplarCity,
            ('V', _) => ZoneStyle::Location,
            _ => ZoneStyle::SpecificShort,
        });
    }

    let loc = crate::icu4x::loc::locale(locale);
    let mut prefs = DateTimeFormatterPreferences::from(&loc);
    if let Some((hc, _)) = fields[8] {
        match hc {
            'H' | 'k' => prefs.hour_cycle = Some(HourCycle::H23),
            'h' => prefs.hour_cycle = Some(HourCycle::H12),
            'K' => prefs.hour_cycle = Some(HourCycle::H11),
            _ => {}
        }
    }

    let sample_zdt = ZonedDateTime {
        date: Date::from_rata_die(RataDie::new(UNIX_EPOCH_RD), cal::Gregorian),
        time: Time::start_of_day(),
        zone: TimeZone::UNKNOWN
            .with_offset(Some(UtcOffset::zero()))
            .with_zone_name_timestamp(ZoneNameTimestamp::from_epoch_seconds(0)),
    };

    let mut base_pat = builder
        .clone()
        .build_composite()
        .ok()
        .and_then(|fset| {
            FixedCalendarDateTimeFormatter::<cal::Gregorian, _>::try_new_unstable(
                &Dates, prefs, fset,
            )
            .ok()
        })
        .map(|dtf| {
            dtf.format(&sample_zdt)
                .pattern()
                .write_to_string()
                .into_owned()
        })
        .unwrap_or_else(|| clean_skel.to_owned());

    // Some locales (e.g. `de`) use a numeric month in `Length::Medium` (`dd.MM.y`),
    // whereas skeleton `MMM` expects the text-month spacing from `Length::Long` (`d. MMMM y` -> `dd. MMM YYYY`),
    // while keeping the medium datetime glue (`, ` rather than `'um'`).
    if matches!(fields[3], Some((_, 3))) && pattern_month_width(&base_pat).is_some_and(|w| w <= 2) {
        let mut date_only = builder.clone();
        date_only.time_precision = None;
        date_only.zone_style = None;
        let med_date = date_only
            .clone()
            .build_composite()
            .ok()
            .and_then(|fset| {
                FixedCalendarDateTimeFormatter::<cal::Gregorian, _>::try_new_unstable(
                    &Dates, prefs, fset,
                )
                .ok()
            })
            .map(|dtf| {
                dtf.format(&sample_zdt)
                    .pattern()
                    .write_to_string()
                    .into_owned()
            });
        date_only.length = Some(Length::Long);
        let long_date = date_only
            .build_composite()
            .ok()
            .and_then(|fset| {
                FixedCalendarDateTimeFormatter::<cal::Gregorian, _>::try_new_unstable(
                    &Dates, prefs, fset,
                )
                .ok()
            })
            .map(|dtf| {
                dtf.format(&sample_zdt)
                    .pattern()
                    .write_to_string()
                    .into_owned()
            });
        if let (Some(md), Some(ld)) = (med_date, long_date) {
            if base_pat.contains(&md) {
                base_pat = base_pat.replacen(&md, &ld, 1);
            } else {
                base_pat = ld;
            }
        }
    }

    // Patch exact requested field widths/symbols onto the locale's resolved pattern
    // (e.g. `MMM d, y` + `YYYYMMMdd` -> `MMM dd, YYYY`; `d. MMM y` + `YYYYMMMdd` -> `dd. MMM YYYY`;
    // `h:mm a` + `jjmm` keeps `h:mm a`, while `HH:mm` + `jjmm` keeps `HH:mm`).
    apply_skeleton_overrides(&base_pat, &fields)
}

fn pattern_month_width(pattern: &str) -> Option<usize> {
    let chars: Vec<char> = pattern.chars().collect();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        if chars[i] == '\'' {
            i += 1;
            while i < n {
                if chars[i] == '\'' {
                    i += 1;
                    if i < n && chars[i] == '\'' {
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if matches!(chars[i], 'M' | 'L') {
            let start = i;
            let ch = chars[i];
            while i < n && chars[i] == ch {
                i += 1;
            }
            return Some(i - start);
        }
        i += 1;
    }
    None
}

fn apply_skeleton_overrides(pattern: &str, fields: &[Option<(char, usize)>; 13]) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let n = chars.len();
    let mut i = 0;
    let mut out = String::with_capacity(pattern.len() + 8);
    while i < n {
        let c = chars[i];
        if c == '\'' {
            out.push('\'');
            i += 1;
            while i < n {
                out.push(chars[i]);
                if chars[i] == '\'' {
                    i += 1;
                    if i < n && chars[i] == '\'' {
                        out.push('\'');
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if c.is_ascii_alphabetic() {
            let start = i;
            while i < n && chars[i] == c {
                i += 1;
            }
            let cur_len = i - start;
            if let Some(slot) = field_slot(c) {
                if let Some((req_ch, req_len)) = fields[slot] {
                    match slot {
                        // Year: honor `Y`/`u` symbol and requested width (`yy`, `YYYY`, etc.)
                        1 => {
                            let use_ch = if req_ch == 'Y' || req_ch == 'u' {
                                req_ch
                            } else {
                                c
                            };
                            let use_len = if req_len == 1 { cur_len } else { req_len };
                            for _ in 0..use_len {
                                out.push(use_ch);
                            }
                            continue;
                        }
                        // Month: honor numeric padding (`MM`) or requested text width
                        3 => {
                            let use_len = if req_len == 2 && cur_len <= 2 {
                                2
                            } else if req_len >= 3 {
                                req_len
                            } else {
                                cur_len
                            };
                            for _ in 0..use_len {
                                out.push(c);
                            }
                            continue;
                        }
                        // Day: honor `dd` padding
                        5 => {
                            let use_len = if req_len == 2 && c == 'd' { 2 } else { cur_len };
                            for _ in 0..use_len {
                                out.push(c);
                            }
                            continue;
                        }
                        // Weekday: a short name for a short one
                        6 if c == 'E' && req_ch == 'E' => {
                            let use_len = match req_len {
                                1..=3 if cur_len > 3 => 1,
                                1..=3 => cur_len,
                                _ => req_len,
                            };
                            for _ in 0..use_len {
                                out.push(c);
                            }
                            continue;
                        }
                        // Hour: for `j`, ICU keeps 12-hour `h` unpadded (`h:mm a`) and 24-hour `HH` padded (`HH:mm`)
                        8 => {
                            let use_len = if req_ch == 'j' {
                                if c == 'h' || c == 'K' {
                                    1
                                } else {
                                    req_len.max(cur_len)
                                }
                            } else if req_len == 2 {
                                2
                            } else {
                                cur_len
                            };
                            for _ in 0..use_len {
                                out.push(c);
                            }
                            continue;
                        }
                        // Minutes/seconds: honor 2-digit padding
                        9 | 10 => {
                            let use_len = req_len.max(cur_len);
                            for _ in 0..use_len {
                                out.push(c);
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
            }
            for _ in 0..cur_len {
                out.push(c);
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}
