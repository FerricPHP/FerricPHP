// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Rust date/time pattern generator replacing ICU's `udatpg_*` binding,
//! backed by `icu_datetime`.

use icu_calendar::{cal, types::RataDie, Date};
use icu_datetime::fieldsets::builder::{DateFields, FieldSetBuilder, ZoneStyle};
use icu_datetime::input::{Time, TimeZone, ZonedDateTime};
use icu_datetime::options::{Length, SubsecondDigits, TimePrecision, YearStyle};
use icu_datetime::preferences::HourCycle;
use icu_datetime::{DateTimeFormatterPreferences, FixedCalendarDateTimeFormatter};
use icu_time::zone::{UtcOffset, ZoneNameTimestamp};
use writeable::Writeable;

use crate::error::UErrorCode;
use crate::sys::ucal::UNIX_EPOCH_RD;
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
        let pat = best_pattern_for_locale(&self.locale, &clean);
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
        's' | 'S' | 'A' => Some(10),
        'z' | 'Z' | 'O' | 'v' | 'V' | 'X' | 'x' => Some(11),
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
    let mut slots: [Option<(char, usize)>; 12] = [None; 12];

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

fn best_pattern_for_locale(locale: &str, clean_skel: &str) -> String {
    let mut fields: [Option<(char, usize)>; 12] = [None; 12];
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

    let has_era = fields[0].is_some();
    let has_year = fields[1].is_some();
    let has_month = fields[3].is_some();
    let has_day = fields[5].is_some();
    let has_weekday = fields[6].is_some();
    let has_hour = fields[8].is_some();
    let has_min = fields[9].is_some();
    let has_sec = fields[10].is_some();
    let _has_zone = fields[11].is_some();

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
        builder.time_precision = if let Some((sc, sl)) = fields[10] {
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

    if let Some((zc, zl)) = fields[11] {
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
            FixedCalendarDateTimeFormatter::<cal::Gregorian, _>::try_new(prefs, fset).ok()
        })
        .map(|dtf| dtf.format(&sample_zdt).pattern().write_to_string().into_owned())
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
                FixedCalendarDateTimeFormatter::<cal::Gregorian, _>::try_new(prefs, fset).ok()
            })
            .map(|dtf| dtf.format(&sample_zdt).pattern().write_to_string().into_owned());
        date_only.length = Some(Length::Long);
        let long_date = date_only
            .build_composite()
            .ok()
            .and_then(|fset| {
                FixedCalendarDateTimeFormatter::<cal::Gregorian, _>::try_new(prefs, fset).ok()
            })
            .map(|dtf| dtf.format(&sample_zdt).pattern().write_to_string().into_owned());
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

fn apply_skeleton_overrides(pattern: &str, fields: &[Option<(char, usize)>; 12]) -> String {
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
