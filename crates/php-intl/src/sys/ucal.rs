// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Rust `Calendar` and `TimeZone` implementation replacing the former `ucal_*`
//! binding, reusing `php-date` (IANA tzdb + Gregorian math) and `icu_calendar`
//! (non-Gregorian calendars + locale week rules).

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use icu_calendar::types::{Month, RataDie, Weekday};
use icu_calendar::week::WeekInformation;
use icu_calendar::{AnyCalendar, AnyCalendarKind, Date};
use icu_locale_core::Locale;
use icu_provider::DataProvider;
use icu_time::provider::windows::TimezoneIdentifiersWindowsV1;
use icu_time::provider::Baked as TimeBaked;
use icu_time::zone::iana::IanaParserExtended;
use icu_time::zone::WindowsParser;

use crate::error::UErrorCode;
use crate::ustr;

/// `UCalendarType`.
pub mod caltype {
    /// `UCAL_TRADITIONAL` / `UCAL_DEFAULT`
    pub const TRADITIONAL: i32 = 0;
    /// `UCAL_GREGORIAN`
    pub const GREGORIAN: i32 = 1;
}

/// Default Julian → Gregorian cutover (1582-10-15T00:00:00Z in ms).
const DEFAULT_GREGORIAN_CHANGE_MS: f64 = -12_219_292_800_000.0;
/// Unix epoch (1970-01-01) as Rata Die (days since 0001-01-01 = 1).
pub(crate) const UNIX_EPOCH_RD: i64 = 719_163;
/// Unix epoch (1970-01-01) as Julian Day Number.
const UNIX_EPOCH_JDN: i64 = 2_440_588;
const MS_PER_DAY: i64 = 86_400_000;

/// Resolved timezone backing `Calendar` and `IntlTimeZone`.
#[derive(Debug, Clone)]
pub(crate) enum ZoneSpec {
    Iana(String, Arc<php_date::tz::TzInfo>),
    Fixed { id: String, offset_ms: i32 },
}

impl ZoneSpec {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Iana(id, _) | Self::Fixed { id, .. } => id,
        }
    }

    /// Standard (raw) offset and DST savings (both in ms) at UTC timestamp `utc_ms`.
    pub(crate) fn offset_at_ms(&self, utc_ms: f64) -> (i32, i32) {
        match self {
            Self::Fixed { offset_ms, .. } => (*offset_ms, 0),
            Self::Iana(_, info) => {
                #[allow(clippy::cast_possible_truncation)]
                let ts = (utc_ms / 1000.0).floor() as i64;
                let (total_s, isdst, _) = info.zone_at(ts);
                let total_ms = total_s.saturating_mul(1000);
                if !isdst {
                    (total_ms, 0)
                } else {
                    let std_s = iana_std_offset_secs(info, ts).unwrap_or(total_s - 3600);
                    let std_ms = std_s.saturating_mul(1000);
                    let dst_ms = total_ms.saturating_sub(std_ms);
                    if dst_ms == 0 {
                        (total_ms - 3_600_000, 3_600_000)
                    } else {
                        (std_ms, dst_ms)
                    }
                }
            }
        }
    }

    pub(crate) fn utc_from_local_ms(
        &self,
        local_ms: f64,
        non_existing: i32,
        duplicated: i32,
    ) -> f64 {
        if non_existing == 2 {
            if let Self::Iana(_, _) = self {
                let (raw0, dst0) = self.offset_at_ms(local_ms);
                let utc_a = local_ms - f64::from(raw0 + dst0);
                let (raw_a, dst_a) = self.offset_at_ms(utc_a);
                let utc_b = local_ms - f64::from(raw_a + dst_a);
                let (raw_b, dst_b) = self.offset_at_ms(utc_b);
                if raw_a + dst_a != raw_b + dst_b {
                    if let Some(t_ms) = self.transition_ms(utc_a.min(utc_b), 0) {
                        return t_ms;
                    }
                }
            }
        }
        let (raw_off, dst_off) = self.offset_from_local_ms(local_ms, non_existing, duplicated);
        local_ms - f64::from(raw_off + dst_off)
    }

    pub(crate) fn offset_from_local_ms(
        &self,
        local_ms: f64,
        non_existing: i32,
        duplicated: i32,
    ) -> (i32, i32) {
        match self {
            Self::Fixed { offset_ms, .. } => (*offset_ms, 0),
            Self::Iana(_, _) => {
                // First pass at raw offset, then refine; check transition around local_ms.
                let (raw0, dst0) = self.offset_at_ms(local_ms);
                let utc_a = local_ms - f64::from(raw0 + dst0);
                let (raw_a, dst_a) = self.offset_at_ms(utc_a);
                let utc_b = local_ms - f64::from(raw_a + dst_a);
                let (raw_b, dst_b) = self.offset_at_ms(utc_b);
                if raw_a + dst_a == raw_b + dst_b {
                    // Check if local_ms falls in a repeated (fall-back) hour:
                    // probe 1 hour earlier/later to detect overlap.
                    let (raw_prev, dst_prev) = self.offset_at_ms(utc_a - 3_600_000.0);
                    if raw_prev + dst_prev > raw_a + dst_a {
                        let utc_alt = local_ms - f64::from(raw_prev + dst_prev);
                        let (r2, d2) = self.offset_at_ms(utc_alt);
                        if r2 + d2 == raw_prev + dst_prev {
                            // Repeated local time: duplicated==1 (LOCAL_FORMER) uses earlier offset.
                            if duplicated == 1 {
                                return (r2, d2);
                            }
                            return (raw_a, dst_a);
                        }
                    }
                    (raw_a, dst_a)
                } else {
                    // Transition crossed (spring-forward gap):
                    // `utc_a = local - off0` landed after the jump (off_a = DST, earlier UTC),
                    // `utc_b = local - off_a` landed before the jump (off_b = STD, later UTC).
                    // WALLTIME_LAST (0) = forward into DST (later wall time, off_b);
                    // WALLTIME_FIRST (1) = backward into STD (earlier wall time, off_a).
                    if non_existing == 1 {
                        // WALLTIME_FIRST / LOCAL_FORMER
                        (raw_b, dst_b)
                    } else {
                        // WALLTIME_LAST / LOCAL_LATTER
                        (raw_a, dst_a)
                    }
                }
            }
        }
    }

    pub(crate) fn in_dst_at_ms(&self, utc_ms: f64) -> bool {
        self.offset_at_ms(utc_ms).1 != 0
    }

    pub(crate) fn dst_savings_ms(&self) -> i32 {
        match self {
            Self::Fixed { .. } => 0,
            Self::Iana(_, info) => {
                // Check recent/future transitions or POSIX rule for DST savings.
                let now_s = (now() / 1000.0) as i64;
                let (r_jan, d_jan) = self.offset_at_ms((now_s - 180 * 86400) as f64 * 1000.0);
                if d_jan != 0 {
                    return d_jan;
                }
                let (_, d_jul) = self.offset_at_ms((now_s + 180 * 86400) as f64 * 1000.0);
                if d_jul != 0 {
                    return d_jul;
                }
                let _ = r_jan;
                if let Some(p) = &info.posix {
                    if p.dst_end.is_some() {
                        #[allow(clippy::cast_possible_truncation)]
                        return (p.dst_offset - p.std_offset).saturating_mul(1000) as i32;
                    }
                }
                0
            }
        }
    }

    pub(crate) fn transition_ms(&self, base_ms: f64, ty: i32) -> Option<f64> {
        let Self::Iana(_, info) = self else {
            return None;
        };
        #[allow(clippy::cast_possible_truncation)]
        let base_s = (base_ms / 1000.0).floor() as i64;
        // ty: 0 = NEXT, 1 = NEXT_INCLUSIVE, 2 = PREVIOUS, 3 = PREVIOUS_INCLUSIVE
        let is_prev = matches!(ty, 2 | 3);
        let inclusive = matches!(ty, 1 | 3);
        if is_prev {
            let mut best: Option<i64> = None;
            let start = base_s.saturating_sub(20 * 366 * 86400);
            let end = base_s.saturating_add(1);
            info.transitions_with(start, end, |tr| {
                if tr.ts == start {
                    return;
                }
                let ok = if inclusive {
                    tr.ts <= base_s
                } else {
                    tr.ts < base_s
                };
                if ok {
                    best = Some(tr.ts);
                }
            });
            best.map(|s| s as f64 * 1000.0)
        } else {
            let mut found: Option<i64> = None;
            let start = base_s.saturating_sub(1);
            // When probing from far in the past (e.g. `rule_fingerprint` starting at
            // -4.32e12 s), ensure the search window reaches into the real tzdb transition era.
            let end = base_s.max(0).saturating_add(40 * 366 * 86400);
            info.transitions_with_stop(start, end, |tr| {
                if tr.ts == start {
                    return true;
                }
                let ok = if inclusive {
                    tr.ts >= base_s
                } else {
                    tr.ts > base_s
                };
                if ok {
                    found = Some(tr.ts);
                    return false;
                }
                true
            });
            found.map(|s| s as f64 * 1000.0)
        }
    }
}

fn iana_std_offset_secs(info: &php_date::tz::TzInfo, ts: i64) -> Option<i32> {
    // Check 180 days earlier/later for a non-DST entry (standard offset in that era).
    for delta in [-180 * 86400, 180 * 86400, -90 * 86400, 90 * 86400] {
        let (off, isdst, _) = info.zone_at(ts.saturating_add(delta));
        if !isdst {
            return Some(off);
        }
    }
    if let Some(p) = &info.posix {
        #[allow(clippy::cast_possible_truncation)]
        return Some(p.std_offset as i32);
    }
    None
}

/// Parses ICU fixed GMT/UTC offset strings (`GMT+05:30`, `GMT-00:30`,
/// `GMT+01:02:03`, `UTC+2`, `+02:00`, `GMT`, `UTC`).
pub(crate) fn parse_gmt_offset(raw: &str) -> Option<(String, i32)> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("GMT")
        || s.eq_ignore_ascii_case("UTC")
        || s.eq_ignore_ascii_case("UT")
        || s.eq_ignore_ascii_case("GMT+0")
        || s.eq_ignore_ascii_case("GMT-0")
        || s.eq_ignore_ascii_case("GMT+00:00")
        || s.eq_ignore_ascii_case("GMT-00:00")
    {
        return Some((s.to_owned(), 0));
    }
    let rest = s
        .strip_prefix("GMT")
        .or_else(|| s.strip_prefix("gmt"))
        .or_else(|| s.strip_prefix("UTC"))
        .or_else(|| s.strip_prefix("utc"))
        .or_else(|| s.strip_prefix("UT"))
        .or_else(|| {
            if s.starts_with('+') || s.starts_with('-') {
                Some(s)
            } else {
                None
            }
        })?;
    let (sign, digits) = if let Some(d) = rest.strip_prefix('+') {
        (1i32, d)
    } else if let Some(d) = rest.strip_prefix('-') {
        (-1i32, d)
    } else {
        return None;
    };
    if digits.is_empty() {
        return None;
    }
    let (h, m, sec): (i32, i32, i32) = if digits.contains(':') {
        let mut parts = digits.split(':');
        let hs = parts.next()?;
        let ms = parts.next()?;
        let ss = parts.next();
        if parts.next().is_some() || hs.len() > 2 || ms.len() != 2 {
            return None;
        }
        let h: i32 = hs.parse().ok()?;
        let m: i32 = ms.parse().ok()?;
        let sec: i32 = match ss {
            Some(x) if x.len() == 2 => x.parse().ok()?,
            None => 0,
            _ => return None,
        };
        (h, m, sec)
    } else {
        match digits.len() {
            1 | 2 => (digits.parse().ok()?, 0, 0),
            3 => (digits[..1].parse().ok()?, digits[1..].parse().ok()?, 0),
            4 => (digits[..2].parse().ok()?, digits[2..].parse().ok()?, 0),
            6 => (
                digits[..2].parse().ok()?,
                digits[2..4].parse().ok()?,
                digits[4..6].parse().ok()?,
            ),
            _ => return None,
        }
    };
    if !(0..=23).contains(&h) || !(0..=59).contains(&m) || !(0..=59).contains(&sec) {
        return None;
    }
    let total_secs = sign * (h * 3600 + m * 60 + sec);
    let canon = format_gmt_id(total_secs);
    Some((canon, total_secs * 1000))
}

fn format_gmt_id(total_secs: i32) -> String {
    let sign = if total_secs < 0 { '-' } else { '+' };
    let abs = total_secs.unsigned_abs();
    let h = abs / 3600;
    let m = (abs % 3600) / 60;
    let s = abs % 60;
    if s == 0 {
        format!("GMT{sign}{h:02}:{m:02}")
    } else {
        format!("GMT{sign}{h:02}:{m:02}:{s:02}")
    }
}

pub(crate) fn resolve_zone(id: Option<&str>) -> ZoneSpec {
    let Some(raw) = id.filter(|s| !s.is_empty()) else {
        return resolve_zone(Some(&default_tz_string()));
    };
    if raw.eq_ignore_ascii_case("Etc/Unknown") {
        return ZoneSpec::Fixed {
            id: "Etc/Unknown".to_owned(),
            offset_ms: 0,
        };
    }
    if let Some(info) = php_date::tz::get(raw) {
        return ZoneSpec::Iana(raw.to_owned(), info);
    }
    // ICU legacy 3-letter timezone aliases (e.g. `PST` -> `America/Los_Angeles`).
    if let Some(target) = legacy_icu_tz_alias(raw) {
        if let Some(info) = php_date::tz::get(target) {
            return ZoneSpec::Iana(raw.to_owned(), info);
        }
    }
    if let Some((canon, offset_ms)) = parse_gmt_offset(raw) {
        return ZoneSpec::Fixed {
            id: canon,
            offset_ms,
        };
    }
    ZoneSpec::Fixed {
        id: "Etc/Unknown".to_owned(),
        offset_ms: 0,
    }
}

fn legacy_icu_tz_alias(id: &str) -> Option<&'static str> {
    Some(match id {
        "ACT" => "Australia/Darwin",
        "AET" => "Australia/Sydney",
        "AGT" => "America/Argentina/Buenos_Aires",
        "ART" => "Africa/Cairo",
        "AST" => "America/Anchorage",
        "BET" => "America/Sao_Paulo",
        "BST" => "Asia/Dhaka",
        "CAT" => "Africa/Harare",
        "CNT" => "America/St_Johns",
        "CST" => "America/Chicago",
        "CTT" => "Asia/Shanghai",
        "EAT" => "Africa/Addis_Ababa",
        "ECT" => "Europe/Paris",
        "EST" => "EST",
        "HST" => "HST",
        "IET" => "America/Indiana/Indianapolis",
        "IST" => "Asia/Kolkata",
        "JST" => "Asia/Tokyo",
        "MIT" => "Pacific/Apia",
        "MST" => "MST",
        "NET" => "Asia/Yerevan",
        "NST" => "Pacific/Auckland",
        "PLT" => "Asia/Karachi",
        "PNT" => "America/Phoenix",
        "PRT" => "America/Puerto_Rico",
        "PST" => "America/Los_Angeles",
        "SST" => "Pacific/Guadalcanal",
        "VST" => "Asia/Ho_Chi_Minh",
        _ => return None,
    })
}

fn default_tz_string() -> String {
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim_start_matches(':');
        if !tz.is_empty() && (php_date::tz::get(tz).is_some() || parse_gmt_offset(tz).is_some()) {
            return tz.to_owned();
        }
    }
    "UTC".to_owned()
}

fn calendar_kind_from_locale(locale: &str, ty: i32) -> String {
    if ty == caltype::GREGORIAN {
        return "gregorian".to_owned();
    }
    if let Ok(cal) = super::loc::keyword_value(locale, "calendar") {
        if !cal.is_empty() {
            let c = cal.to_ascii_lowercase();
            return match c.as_str() {
                "gregory" => "gregorian".to_owned(),
                "ethioaa" => "ethiopic-amete-alem".to_owned(),
                "islamicc" => "islamic-civil".to_owned(),
                _ => c,
            };
        }
    }
    // Check region's default calendar (e.g. th_TH -> buddhist, fa_IR -> persian).
    let region = region_for_supplemental_data(locale);
    if let Some(&(_, order)) = CALENDAR_PREFERENCE
        .iter()
        .find(|(regions, _)| regions.contains(&region.as_str()))
    {
        if let Some(&first) = order.first() {
            return first.to_owned();
        }
    }
    "gregorian".to_owned()
}

/// Astronomical Islamic (`calendar=islamic`) calendar matching ICU4C's
/// `IslamicCalendar` (`islamcal.cpp` + `astro.cpp`), returning `(year, month 1..=12, day 1..=30)`
/// from Unix `epoch_days` (days since 1970-01-01).
pub(crate) fn islamic_astro_from_epoch_days(epoch_days: i64) -> (i32, u8, u8) {
    const SYNODIC_MONTH: f64 = 29.530_588_853;
    const JD_EPOCH: f64 = 2_447_891.5;
    const HIJRA_JD: f64 = 1_948_439.5;
    const TWO_PI: f64 = std::f64::consts::TAU;
    const DEG: f64 = std::f64::consts::PI / 180.0;
    const SUN_ETA_G: f64 = 279.403_303 * DEG;
    const SUN_OMEGA_G: f64 = 282.768_422 * DEG;
    const SUN_E: f64 = 0.016_713;
    const MOON_L0: f64 = 318.351_648 * DEG;
    const MOON_P0: f64 = 36.340_410 * DEG;

    fn norm_angle(a: f64) -> f64 {
        a.rem_euclid(TWO_PI)
    }

    fn true_anomaly(mean_anom: f64, ecc: f64) -> f64 {
        let mut e = mean_anom;
        for _ in 0..10 {
            let delta = e - ecc * e.sin() - mean_anom;
            e -= delta / (1.0 - ecc * e.cos());
            if delta.abs() < 1e-5 {
                break;
            }
        }
        2.0 * ((e / 2.0).tan() * ((1.0 + ecc) / (1.0 - ecc)).sqrt()).atan()
    }

    fn moon_age_days(jd: f64) -> f64 {
        let day = jd - JD_EPOCH;
        let mean_anom_sun = norm_angle((TWO_PI / 365.242_191) * day + SUN_ETA_G - SUN_OMEGA_G);
        let sun_lon = norm_angle(true_anomaly(mean_anom_sun, SUN_E) + SUN_OMEGA_G);
        let mean_lon = norm_angle(13.176_396_6 * DEG * day + MOON_L0);
        let mut mean_anom = norm_angle(mean_lon - 0.111_404_1 * DEG * day - MOON_P0);
        let evection = 1.2739 * DEG * (2.0 * (mean_lon - sun_lon) - mean_anom).sin();
        let annual = 0.1858 * DEG * mean_anom_sun.sin();
        let a3 = 0.37 * DEG * mean_anom_sun.sin();
        mean_anom += evection - annual - a3;
        let eq_center = 6.2886 * DEG * mean_anom.sin();
        let a4 = 0.214 * DEG * (2.0 * mean_anom).sin();
        let mut moon_lon = mean_lon + evection + eq_center - annual + a4;
        let variation = 0.6583 * DEG * (2.0 * (moon_lon - sun_lon)).sin();
        moon_lon = norm_angle(moon_lon + variation);
        let mut age = norm_angle(moon_lon - sun_lon) / TWO_PI;
        if age > 0.5 {
            age -= 1.0;
        }
        age * SYNODIC_MONTH
    }

    fn true_month_start(month: i64) -> i64 {
        #[allow(clippy::cast_possible_truncation)]
        let mut origin = ((month as f64) * SYNODIC_MONTH).floor() as i64;
        let mut age = moon_age_days(HIJRA_JD + origin as f64);
        if age >= 0.0 {
            while age >= 0.0 {
                origin -= 1;
                age = moon_age_days(HIJRA_JD + origin as f64);
            }
            origin += 1;
        } else {
            while age < 0.0 {
                origin += 1;
                age = moon_age_days(HIJRA_JD + origin as f64);
            }
        }
        origin
    }

    let days = epoch_days + 492_148;
    #[allow(clippy::cast_possible_truncation)]
    let mut month = (((days - 29) as f64) / SYNODIC_MONTH).floor() as i64;
    while true_month_start(month + 1) <= days {
        month += 1;
    }
    while true_month_start(month) > days {
        month -= 1;
    }
    #[allow(clippy::cast_possible_truncation)]
    let year = (month.div_euclid(12) + 1) as i32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let m = (month.rem_euclid(12) + 1) as u8;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let d = (days - true_month_start(month) + 1).clamp(1, 30) as u8;
    (year, m, d)
}

fn to_any_calendar_kind(cal_type: &str) -> AnyCalendarKind {
    match cal_type {
        "buddhist" => AnyCalendarKind::Buddhist,
        "chinese" => AnyCalendarKind::Chinese,
        "coptic" => AnyCalendarKind::Coptic,
        "dangi" => AnyCalendarKind::Dangi,
        "ethiopic" => AnyCalendarKind::Ethiopian,
        "ethiopic-amete-alem" => AnyCalendarKind::EthiopianAmeteAlem,
        "hebrew" => AnyCalendarKind::Hebrew,
        "indian" => AnyCalendarKind::Indian,
        "islamic" | "islamic-civil" => AnyCalendarKind::HijriTabularTypeIIFriday,
        "islamic-tbla" => AnyCalendarKind::HijriTabularTypeIIThursday,
        "islamic-umalqura" => AnyCalendarKind::HijriUmmAlQura,
        "japanese" => AnyCalendarKind::Japanese,
        "persian" => AnyCalendarKind::Persian,
        "roc" => AnyCalendarKind::Roc,
        "iso8601" => AnyCalendarKind::Iso,
        _ => AnyCalendarKind::Gregorian,
    }
}

fn weekday_to_icu(w: Weekday) -> i32 {
    match w {
        Weekday::Sunday => 1,
        Weekday::Monday => 2,
        Weekday::Tuesday => 3,
        Weekday::Wednesday => 4,
        Weekday::Thursday => 5,
        Weekday::Friday => 6,
        Weekday::Saturday => 7,
    }
}

fn icu_to_weekday(dow: i32) -> Option<Weekday> {
    match dow {
        1 => Some(Weekday::Sunday),
        2 => Some(Weekday::Monday),
        3 => Some(Weekday::Tuesday),
        4 => Some(Weekday::Wednesday),
        5 => Some(Weekday::Thursday),
        6 => Some(Weekday::Friday),
        7 => Some(Weekday::Saturday),
        _ => None,
    }
}

fn parse_icu4x_locale(locale: &str) -> Locale {
    let tag = locale
        .split('@')
        .next()
        .unwrap_or(locale)
        .replace('_', "-");
    tag.parse().unwrap_or_else(|_| Locale::UNKNOWN)
}

/// Decomposed local date/time fields (Gregorian/proleptic).
#[derive(Debug, Clone, Copy)]
struct LocalParts {
    era: i32,
    year: i32,       // positive era year (e.g. 2026)
    ext_year: i32,   // extended year (e.g. 2026, 0 = 1 BCE)
    month: i32,      // 0-based (0..=11)
    day: i32,        // 1..=31
    doy: i32,        // 1..=366
    dow: i32,        // 1=Sun..=7=Sat
    hour: i32,       // 0..=23
    minute: i32,     // 0..=59
    second: i32,     // 0..=59
    ms: i32,         // 0..=999
    raw_offset: i32, // ms
    dst_offset: i32, // ms
    epoch_days: i64, // days since 1970-01-01
}

/// A Rust `Calendar` (`UCalendar`) backed by `php-date` + `icu_calendar`.
#[derive(Debug, Clone)]
pub struct Calendar {
    pub(crate) zone: ZoneSpec,
    pub(crate) locale: String,
    pub(crate) cal_kind: String,
    millis: f64,
    fields: [Option<i32>; 24],
    fields_set: Cell<[bool; 24]>,
    dirty_time: bool,
    lenient: bool,
    first_dow: i32,
    min_days: i32,
    repeated_wall_time: i32,
    skipped_wall_time: i32,
    pub(crate) gregorian_change: f64,
}

fn default_min_days_for_locale(locale: &str, cal_kind: &str) -> i32 {
    if cal_kind == "iso8601" {
        return 4;
    }
    // Extract region (2 uppercase letters) or infer from language for CLDR minDays = 4 regions.
    let base = locale.split('@').next().unwrap_or(locale);
    let mut parts = base.split(['_', '-']);
    let lang = parts.next().unwrap_or("").to_ascii_lowercase();
    let region = parts
        .find(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_alphabetic()))
        .map(|r| r.to_ascii_uppercase());
    if let Some(r) = region.as_deref() {
        return if matches!(
            r,
            "AD" | "AN" | "AT" | "AX" | "BE" | "BG" | "CH" | "CZ" | "DE" | "DK" | "EE" | "ES"
                | "FI" | "FJ" | "FO" | "FR" | "GB" | "GF" | "GG" | "GI" | "GP" | "GR" | "HR"
                | "HU" | "IE" | "IM" | "IS" | "IT" | "JE" | "LI" | "LT" | "LU" | "LV" | "MC"
                | "MQ" | "NL" | "NO" | "PL" | "PM" | "PT" | "RE" | "RO" | "RU" | "SE" | "SI"
                | "SJ" | "SK" | "SM" | "VA" | "YT"
        ) {
            4
        } else {
            1
        };
    }
    if matches!(
        lang.as_str(),
        "de" | "fr" | "nl" | "es" | "it" | "sv" | "da" | "fi" | "pl" | "ru" | "cs" | "sk"
            | "hu" | "ro" | "bg" | "el" | "hr" | "sl" | "et" | "lv" | "lt" | "is" | "nb" | "nn"
            | "no"
    ) {
        4
    } else {
        1
    }
}

impl Calendar {
    /// `ucal_open(zone, locale, type)`.
    pub fn open(zone: Option<&[u16]>, locale: Option<&str>, ty: i32) -> Result<Self, UErrorCode> {
        let loc_raw = locale.unwrap_or("");
        let locale_norm = if loc_raw.is_empty() {
            super::loc::get_default()
        } else {
            super::loc::name(loc_raw).unwrap_or_else(|_| loc_raw.to_owned())
        };
        let zone_str = match zone {
            Some(z) => Some(ustr::from_u16(z)?),
            None => None,
        };
        let resolved_zone = resolve_zone(zone_str.as_deref());
        let cal_kind = calendar_kind_from_locale(&locale_norm, ty);
        let icu_loc = parse_icu4x_locale(&locale_norm);
        let first_dow = WeekInformation::try_new(icu_loc.into())
            .map_or(1, |w| weekday_to_icu(w.first_weekday));
        let min_days = default_min_days_for_locale(&locale_norm, &cal_kind);
        Ok(Self {
            zone: resolved_zone,
            locale: locale_norm,
            cal_kind,
            millis: now().trunc(),
            fields: [None; 24],
            fields_set: Cell::new([true; 24]),
            dirty_time: false,
            lenient: true,
            first_dow,
            min_days,
            repeated_wall_time: 0,
            skipped_wall_time: 0,
            gregorian_change: DEFAULT_GREGORIAN_CHANGE_MS,
        })
    }

    /// `ucal_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        Ok(self.clone())
    }

    fn is_non_gregorian(&self) -> bool {
        !matches!(self.cal_kind.as_str(), "gregorian" | "iso8601")
    }

    fn compute_millis(&self) -> Result<f64, UErrorCode> {
        if !self.dirty_time {
            return Ok(self.millis);
        }
        let base = self.decompose_utc_ms(self.millis);
        // Resolve year/era
        let mut ext_year = if let Some(ey) = self.fields[19] {
            ey
        } else if let Some(y) = self.fields[1] {
            if self.fields[0] == Some(0) {
                1 - y
            } else {
                y
            }
        } else {
            base.ext_year
        };
        let mut month = self.fields[2]
            .or(self.fields[23])
            .unwrap_or(base.month);
        let day = self.fields[5].unwrap_or(base.day);
        let hour = if let Some(hod) = self.fields[11] {
            hod
        } else if let Some(h12) = self.fields[10] {
            let ampm = self.fields[9].unwrap_or(if base.hour >= 12 { 1 } else { 0 });
            ampm * 12 + (h12 % 12)
        } else {
            base.hour
        };
        let minute = self.fields[12].unwrap_or(base.minute);
        let second = self.fields[13].unwrap_or(base.second);
        let ms = self.fields[14].unwrap_or(base.ms);

        if !self.lenient {
            if !(0..=11).contains(&month)
                || !(0..=23).contains(&hour)
                || !(0..=59).contains(&minute)
                || !(0..=59).contains(&second)
                || !(0..=999).contains(&ms)
            {
                return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
            }
            let dim = php_date::dow::days_in_month(i64::from(ext_year), i64::from(month + 1)) as i32;
            if day < 1 || day > dim {
                return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
            }
        }

        // Normalize month overflow/underflow into years.
        if !(0..=11).contains(&month) {
            let dy = month.div_euclid(12);
            ext_year = ext_year.saturating_add(dy);
            month = month.rem_euclid(12);
        }

        let epoch_days = if let Some(jd) = self.fields[20] {
            i64::from(jd) - UNIX_EPOCH_JDN
        } else if self.cal_kind == "hebrew"
            && (self.fields[1].is_some() || self.fields[2].is_some() || self.fields[5].is_some())
        {
            // Hebrew calendar: month 0..=12 (in leap years, 5 = Adar I M05L, 6 = Adar II M06, 7..=12 = M07..M12;
            // in common years, ICU still numbers Nisan as 6 (M07), skipping 5).
            let hy = self.fields[1].or(self.fields[19]).unwrap_or(5730);
            let hm = self.fields[2].or(self.fields[23]).unwrap_or(0);
            let hd = u8::try_from(day.clamp(1, 30)).unwrap_or(1);
            let icu_month = match hm {
                0..=4 => Month::new(u8::try_from(hm + 1).unwrap_or(1)),
                5 => Month::leap(5),
                6 => Month::new(6),
                7..=12 => Month::new(u8::try_from(hm).unwrap_or(7)),
                _ => Month::new(1),
            };
            if let Ok(date) = Date::try_new_hebrew_v2(hy, icu_month, hd) {
                date.to_rata_die().to_i64_date() - UNIX_EPOCH_RD
            } else {
                php_date::time::epoch_days_from_ymd(i64::from(ext_year), i64::from(month + 1), 1)
                    + i64::from(day - 1)
            }
        } else if let Some(doy) = self.fields[6] {
            php_date::time::epoch_days_from_ymd(i64::from(ext_year), 1, 1) + i64::from(doy - 1)
        } else {
            php_date::time::epoch_days_from_ymd(i64::from(ext_year), i64::from(month + 1), 1)
                + i64::from(day - 1)
        };

        let local_ms_in_day = if let Some(mid) = self.fields[21] {
            i64::from(mid)
        } else {
            i64::from(hour) * 3_600_000
                + i64::from(minute) * 60_000
                + i64::from(second) * 1000
                + i64::from(ms)
        };
        let local_ms = (epoch_days as f64) * (MS_PER_DAY as f64) + (local_ms_in_day as f64);
        if self.fields[15].is_some() || self.fields[16].is_some() {
            let raw_off = self.fields[15].unwrap_or(base.raw_offset);
            let dst_off = self.fields[16].unwrap_or(base.dst_offset);
            Ok(local_ms - f64::from(raw_off + dst_off))
        } else {
            Ok(self.zone.utc_from_local_ms(
                local_ms,
                self.skipped_wall_time,
                self.repeated_wall_time,
            ))
        }
    }

    fn decompose_utc_ms(&self, utc_ms: f64) -> LocalParts {
        let (raw_offset, dst_offset) = self.zone.offset_at_ms(utc_ms);
        let local_ms = utc_ms + f64::from(raw_offset + dst_offset);
        let total_ms = local_ms.floor() as i64;
        let epoch_days = total_ms.div_euclid(MS_PER_DAY);
        let ms_in_day = total_ms.rem_euclid(MS_PER_DAY);
        let ms = (ms_in_day % 1000) as i32;
        let secs_in_day = ms_in_day / 1000;
        let second = (secs_in_day % 60) as i32;
        let minute = ((secs_in_day / 60) % 60) as i32;
        let hour = (secs_in_day / 3600) as i32;
        let (y, m, d) = php_date::time::date_from_epoch_days(epoch_days);
        let doy = (php_date::dow::day_of_year(y, m, d) + 1) as i32;
        // php_date::dow::day_of_week: 0=Sun..=6=Sat -> ICU: 1=Sun..=7=Sat.
        let dow = (php_date::dow::day_of_week(y, m, d) + 1) as i32;
        let ext_year = y as i32;
        let (era, year) = if ext_year <= 0 {
            (0, 1 - ext_year)
        } else {
            (1, ext_year)
        };
        LocalParts {
            era,
            year,
            ext_year,
            month: (m - 1) as i32,
            day: d as i32,
            doy,
            dow,
            hour,
            minute,
            second,
            ms,
            raw_offset,
            dst_offset,
            epoch_days,
        }
    }

    /// `ucal_getMillis()`.
    pub fn millis(&self) -> Result<f64, UErrorCode> {
        self.compute_millis()
    }

    /// `ucal_setMillis()`.
    pub fn set_millis(&mut self, t: f64) -> Result<(), UErrorCode> {
        if !t.is_finite() {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        self.millis = t.trunc();
        self.fields = [None; 24];
        self.dirty_time = false;
        Ok(())
    }

    /// `ucal_get()`.
    pub fn get(&self, field: i32) -> Result<i32, UErrorCode> {
        if !(0..24).contains(&field) {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let utc_ms = self.compute_millis()?;
        self.fields_set.set([true; 24]);
        let p = self.decompose_utc_ms(utc_ms);
        if self.is_non_gregorian() && matches!(field, 0 | 1 | 2 | 5 | 6 | 19 | 22 | 23) {
            let rd = RataDie::new(p.epoch_days + UNIX_EPOCH_RD);
            let cal = AnyCalendar::new(to_any_calendar_kind(&self.cal_kind));
            let date = Date::from_rata_die(rd, cal);
            let yi = date.year();
            let mi = date.month();
            return Ok(match field {
                0 => 1,
                1 => yi.era_year_or_related_iso(),
                2 => i32::from(mi.ordinal.saturating_sub(1)),
                5 => i32::from(date.day_of_month().0),
                6 => i32::from(date.day_of_year().0),
                19 => yi.extended_year(),
                22 => i32::from(mi.to_input().is_leap()),
                23 => i32::from(mi.ordinal.saturating_sub(1)),
                _ => unreachable!(),
            });
        }
        let dow_local = ((p.dow - self.first_dow).rem_euclid(7)) + 1;
        let (iso_y, iso_w) =
            php_date::dow::isoweek_from_date(i64::from(p.ext_year), i64::from(p.month + 1), i64::from(p.day));
        Ok(match field {
            0 => p.era,
            1 => p.year,
            2 => p.month,
            3 => iso_w as i32,
            4 => ((p.day - 1) / 7) + 1,
            5 => p.day,
            6 => p.doy,
            7 => p.dow,
            8 => ((p.day - 1) / 7) + 1,
            9 => i32::from(p.hour >= 12),
            10 => p.hour % 12,
            11 => p.hour,
            12 => p.minute,
            13 => p.second,
            14 => p.ms,
            15 => p.raw_offset,
            16 => p.dst_offset,
            17 => iso_y as i32,
            18 => dow_local,
            19 => p.ext_year,
            20 => (p.epoch_days + UNIX_EPOCH_JDN) as i32,
            21 => p.hour * 3_600_000 + p.minute * 60_000 + p.second * 1000 + p.ms,
            22 => 0,
            23 => p.month,
            _ => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        })
    }

    /// `ucal_set()`.
    pub fn set(&mut self, field: i32, value: i32) {
        if let Ok(idx) = usize::try_from(field) {
            if idx < 24 {
                self.fields[idx] = Some(value);
                let mut s = self.fields_set.get();
                s[idx] = true;
                self.fields_set.set(s);
                self.dirty_time = true;
            }
        }
    }

    /// `ucal_isSet()`.
    pub fn is_set(&self, field: i32) -> bool {
        usize::try_from(field)
            .ok()
            .and_then(|i| self.fields_set.get().get(i).copied())
            .unwrap_or(false)
    }

    /// `ucal_clear()`.
    pub fn clear(&mut self) {
        self.fields = [None; 24];
        self.fields_set.set([false; 24]);
        let (raw, dst) = self.zone.offset_from_local_ms(0.0, self.skipped_wall_time, self.repeated_wall_time);
        self.millis = -f64::from(raw + dst);
        self.dirty_time = false;
    }

    /// `ucal_clearField()`.
    pub fn clear_field(&mut self, field: i32) {
        if let Ok(idx) = usize::try_from(field) {
            if idx < 24 {
                if !self.dirty_time {
                    let p = self.decompose_utc_ms(self.millis);
                    self.fields[0] = Some(p.era);
                    self.fields[1] = Some(p.year);
                    self.fields[2] = Some(p.month);
                    self.fields[5] = Some(p.day);
                    self.fields[11] = Some(p.hour);
                    self.fields[12] = Some(p.minute);
                    self.fields[13] = Some(p.second);
                    self.fields[14] = Some(p.ms);
                    self.fields[19] = Some(p.ext_year);
                }
                self.fields[idx] = match idx {
                    0 => Some(1),
                    1 | 19 => Some(1970),
                    2 | 23 => Some(0),
                    5 | 6 => Some(1),
                    9 | 10 | 11 | 12 | 13 | 14 | 21 => Some(0),
                    _ => None,
                };
                let mut s = self.fields_set.get();
                s[idx] = false;
                self.fields_set.set(s);
                self.dirty_time = true;
            }
        }
    }

    /// `ucal_add()`.
    pub fn add(&mut self, field: i32, amount: i32) -> Result<(), UErrorCode> {
        if !(0..24).contains(&field) {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let utc_ms = self.compute_millis()?;
        self.millis = utc_ms;
        self.fields = [None; 24];
        self.dirty_time = false;
        if amount == 0 {
            return Ok(());
        }
        match field {
            14 => self.millis += f64::from(amount),
            13 => self.millis += f64::from(amount) * 1000.0,
            12 => self.millis += f64::from(amount) * 60_000.0,
            10 | 11 => self.millis += f64::from(amount) * 3_600_000.0,
            9 => self.millis += f64::from(amount) * 12.0 * 3_600_000.0,
            5 | 6 | 7 | 8 | 18 | 20 => {
                let p = self.decompose_utc_ms(self.millis);
                let mut tmp = self.clone();
                tmp.set(1, p.year);
                tmp.set(0, p.era);
                tmp.set(2, p.month);
                tmp.set(5, p.day.saturating_add(amount));
                self.millis = tmp.compute_millis()?;
            }
            3 | 4 => {
                let p = self.decompose_utc_ms(self.millis);
                let mut tmp = self.clone();
                tmp.set(1, p.year);
                tmp.set(0, p.era);
                tmp.set(2, p.month);
                tmp.set(5, p.day.saturating_add(amount.saturating_mul(7)));
                self.millis = tmp.compute_millis()?;
            }
            2 | 23 => {
                let p = self.decompose_utc_ms(self.millis);
                let total_m = p.month + amount;
                let dy = total_m.div_euclid(12);
                let new_m = total_m.rem_euclid(12);
                let new_y = p.ext_year + dy;
                let max_d = php_date::dow::days_in_month(i64::from(new_y), i64::from(new_m + 1)) as i32;
                let new_d = p.day.min(max_d);
                let mut tmp = self.clone();
                tmp.set(19, new_y);
                tmp.set(2, new_m);
                tmp.set(5, new_d);
                self.millis = tmp.compute_millis()?;
            }
            1 | 17 | 19 => {
                let p = self.decompose_utc_ms(self.millis);
                let new_y = p.ext_year + amount;
                let max_d = php_date::dow::days_in_month(i64::from(new_y), i64::from(p.month + 1)) as i32;
                let new_d = p.day.min(max_d);
                let mut tmp = self.clone();
                tmp.set(19, new_y);
                tmp.set(2, p.month);
                tmp.set(5, new_d);
                self.millis = tmp.compute_millis()?;
            }
            21 => self.millis += f64::from(amount),
            _ => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        }
        Ok(())
    }

    /// `ucal_roll()`.
    pub fn roll(&mut self, field: i32, amount: i32) -> Result<(), UErrorCode> {
        let min = self.limit(field, 4)?;
        let max = self.limit(field, 5)?;
        let span = max - min + 1;
        if span <= 0 {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let cur = self.get(field)?;
        let next = min + (cur - min + amount).rem_euclid(span);
        self.set(field, next);
        let m = self.compute_millis()?;
        self.set_millis(m)
    }

    /// `ucal_getLimit()`.
    pub fn limit(&self, field: i32, ty: i32) -> Result<i32, UErrorCode> {
        if !(0..24).contains(&field) {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        // ty: 0=MIN, 1=MAX, 2=GREATEST_MIN, 3=LEAST_MAX, 4=ACTUAL_MIN, 5=ACTUAL_MAX
        let is_min = matches!(ty, 0 | 2 | 4);
        let is_actual_max = ty == 5;
        let is_least_max = ty == 3;
        Ok(match field {
            0 => i32::from(!is_min),
            1 | 17 => {
                if is_min {
                    1
                } else {
                    292_278_994
                }
            }
            2 | 23 => {
                if is_min {
                    0
                } else {
                    11
                }
            }
            3 => {
                if is_min {
                    1
                } else if is_least_max {
                    52
                } else {
                    53
                }
            }
            4 => {
                if is_min {
                    0
                } else if is_least_max {
                    4
                } else {
                    6
                }
            }
            5 => {
                if is_min {
                    1
                } else if is_least_max {
                    28
                } else if is_actual_max {
                    let utc_ms = self.compute_millis().unwrap_or(self.millis);
                    let p = self.decompose_utc_ms(utc_ms);
                    php_date::dow::days_in_month(i64::from(p.ext_year), i64::from(p.month + 1)) as i32
                } else {
                    31
                }
            }
            6 => {
                if is_min {
                    1
                } else if is_least_max {
                    365
                } else if is_actual_max {
                    let utc_ms = self.compute_millis().unwrap_or(self.millis);
                    let p = self.decompose_utc_ms(utc_ms);
                    if php_date::dow::is_leap(i64::from(p.ext_year)) {
                        366
                    } else {
                        365
                    }
                } else {
                    366
                }
            }
            7 | 18 => {
                if is_min {
                    1
                } else {
                    7
                }
            }
            8 => {
                if is_min {
                    1
                } else if is_least_max {
                    4
                } else {
                    5
                }
            }
            9 => i32::from(!is_min),
            10 => {
                if is_min {
                    0
                } else {
                    11
                }
            }
            11 => {
                if is_min {
                    0
                } else {
                    23
                }
            }
            12 | 13 => {
                if is_min {
                    0
                } else {
                    59
                }
            }
            14 => {
                if is_min {
                    0
                } else {
                    999
                }
            }
            15 => {
                if is_min {
                    -43_200_000
                } else {
                    50_400_000
                }
            }
            16 => {
                if is_min {
                    0
                } else {
                    7_200_000
                }
            }
            19 => {
                if is_min {
                    -292_275_055
                } else {
                    292_278_994
                }
            }
            20 => {
                if is_min {
                    -2_130_706_432
                } else {
                    2_130_706_432
                }
            }
            21 => {
                if is_min {
                    0
                } else {
                    86_399_999
                }
            }
            22 => 0,
            _ => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        })
    }

    /// `ucal_getAttribute()`.
    pub fn attribute(&self, attr: i32) -> i32 {
        match attr {
            0 => i32::from(self.lenient),
            1 => self.first_dow,
            2 => self.min_days,
            3 => self.repeated_wall_time,
            4 => self.skipped_wall_time,
            _ => -1,
        }
    }

    /// `ucal_setAttribute()`.
    pub fn set_attribute(&mut self, attr: i32, v: i32) {
        match attr {
            0 => self.lenient = v != 0,
            1 => self.first_dow = v,
            2 => self.min_days = v,
            3 => self.repeated_wall_time = v,
            4 => self.skipped_wall_time = v,
            _ => {}
        }
    }

    /// `ucal_getTimeZoneID()`.
    pub fn time_zone_id(&self) -> Result<Vec<u16>, UErrorCode> {
        Ok(self.zone.id().encode_utf16().collect())
    }

    /// `ucal_setTimeZone()`.
    pub fn set_time_zone(&mut self, id: &[u16]) -> Result<(), UErrorCode> {
        let s = ustr::from_u16(id)?;
        self.zone = resolve_zone(Some(&s));
        // If the calendar was cleared (no fields set, not dirty), keep the
        // wall-clock epoch 1970-01-01 00:00:00 in the newly assigned timezone.
        if !self.dirty_time && self.fields_set.get().iter().all(|&b| !b) {
            let (raw, dst) = self.zone.offset_from_local_ms(
                0.0,
                self.skipped_wall_time,
                self.repeated_wall_time,
            );
            self.millis = -f64::from(raw + dst);
        }
        Ok(())
    }

    /// `ucal_getTimeZoneDisplayName()`.
    pub fn time_zone_display_name(&self, ty: i32, locale: &str) -> Result<Vec<u16>, UErrorCode> {
        let is_dst_type = matches!(ty, 2 | 3);
        let is_short = matches!(ty, 1 | 3);
        let pat_u16 = ustr::str_u16(if is_short { "z" } else { "zzzz" });
        let id_u16: Vec<u16> = self.zone.id().encode_utf16().collect();
        // Pick a timestamp whose DST state matches `is_dst_type` (Jan vs Jul 2024).
        let jan_ms = 1_705_276_800_000.0_f64; // 2024-01-15 UTC
        let jul_ms = 1_721_001_600_000.0_f64; // 2024-07-15 UTC
        let probe_ms = if self.zone.in_dst_at_ms(jan_ms) == is_dst_type {
            jan_ms
        } else if self.zone.in_dst_at_ms(jul_ms) == is_dst_type {
            jul_ms
        } else {
            self.compute_millis().unwrap_or(self.millis)
        };
        let loc = if locale.is_empty() {
            &self.locale
        } else {
            locale
        };
        if let Ok(df) = crate::sys::udat::DateFormat::open(
            -2,
            -2,
            Some(loc),
            Some(&id_u16),
            Some(&pat_u16),
        ) {
            if let Ok(out) = df.format(probe_ms) {
                if !out.is_empty() {
                    return Ok(out);
                }
            }
        }
        Ok(id_u16)
    }

    /// `ucal_inDaylightTime()`.
    pub fn in_daylight_time(&self) -> Result<bool, UErrorCode> {
        let utc_ms = self.compute_millis()?;
        Ok(self.zone.in_dst_at_ms(utc_ms))
    }

    /// `ucal_getGregorianChange()`.
    pub fn gregorian_change(&self) -> Result<f64, UErrorCode> {
        Ok(self.gregorian_change)
    }

    /// `ucal_setGregorianChange()`.
    pub fn set_gregorian_change(&mut self, d: f64) -> Result<(), UErrorCode> {
        self.gregorian_change = d;
        Ok(())
    }

    /// `ucal_equivalentTo()`.
    pub fn equivalent_to(&self, other: &Calendar) -> bool {
        self.cal_kind == other.cal_kind
            && self.zone.id() == other.zone.id()
            && self.lenient == other.lenient
            && self.first_dow == other.first_dow
            && self.min_days == other.min_days
            && self.repeated_wall_time == other.repeated_wall_time
            && self.skipped_wall_time == other.skipped_wall_time
    }

    /// Locale resolution without region expansion (used by `udat_getLocaleByType()`).
    pub fn locale_by_type_unexpanded(&self, ty: i32) -> Result<String, UErrorCode> {
        self.resolve_locale_by_type(ty, false)
    }

    /// `ucal_getLocaleByType()`.
    pub fn locale_by_type(&self, ty: i32) -> Result<String, UErrorCode> {
        self.resolve_locale_by_type(ty, true)
    }

    fn resolve_locale_by_type(&self, ty: i32, expand_region: bool) -> Result<String, UErrorCode> {
        // ULOC_ACTUAL_LOCALE = 0, ULOC_VALID_LOCALE = 1
        if ty != 0 && ty != 1 {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let base = self.locale.split('@').next().unwrap_or(&self.locale);
        let base = base.split('.').next().unwrap_or(base);
        // Strip legacy POSIX `_EURO` variant if present (`fr_CA@euro` canonicalizes to `fr_CA`).
        let base = base.strip_suffix("_EURO").unwrap_or(base);
        let installed = crate::uloc::installed_locales();
        // Resolve VALID_LOCALE by walking parent chain until found in installed locales.
        let mut valid = base.replace('-', "_");
        while !valid.is_empty() && valid != "root" && !installed.contains(&valid.as_str()) {
            if let Some((parent, _)) = valid.rsplit_once('_') {
                valid = parent.to_owned();
            } else {
                valid = "root".to_owned();
                break;
            }
        }
        if valid.is_empty() {
            valid = "root".to_owned();
        }
        // ICU Calendar resolves regionless locales (e.g. `nl`, `fr`, `pt`, `zh_Hant`) to their
        // likely-subtags region (`nl_NL`, `fr_FR`, `pt_BR`, `zh_Hant_TW`) for VALID_LOCALE, while
        // ACTUAL_LOCALE reflects the bundle holding the calendar data (`nl`, `fr`, `pt`, `zh_Hant`).
        if expand_region
            && valid != "root"
            && super::loc::country(&valid).map_or(true, |c| c.is_empty())
        {
            if let Ok(full) = super::loc::add_likely_subtags(&valid) {
                let lang = super::loc::language(&full).unwrap_or_default();
                let script = super::loc::script(&full).unwrap_or_default();
                let region = super::loc::country(&full).unwrap_or_default();
                let had_script = super::loc::script(&valid).is_ok_and(|s| !s.is_empty());
                if !lang.is_empty() && !region.is_empty() {
                    let with_script = if !script.is_empty() {
                        Some(format!("{lang}_{script}_{region}"))
                    } else {
                        None
                    };
                    let lang_region = format!("{lang}_{region}");
                    if had_script {
                        if let Some(ws) = with_script.as_deref() {
                            if installed.contains(&ws) {
                                valid = ws.to_owned();
                            } else if installed.contains(&lang_region.as_str()) {
                                valid = lang_region;
                            }
                        }
                    } else if installed.contains(&lang_region.as_str()) {
                        valid = lang_region;
                    } else if let Some(ws) = with_script.as_deref() {
                        if installed.contains(&ws) {
                            valid = ws.to_owned();
                        }
                    }
                }
            }
        }
        if ty == 1 {
            return Ok(valid);
        }
        // ULOC_ACTUAL_LOCALE (0): ICU's calendar/date data usually resides at the base
        // language bundle (`ru`, `nl`, `fr`, `es`, `en`, `pt`, `de`) unless the region has its
        // own distinct bundle (`pt_PT`, `en_GB`, `en_AU`, `en_CA`, `fr_CA`, `es_MX`, `zh_Hant`, ...).
        if let Some((lang, _rest)) = valid.split_once('_') {
            let keep_region = if expand_region {
                matches!(
                    valid.as_str(),
                    "en_GB" | "en_AU" | "en_CA" | "de_AT" | "de_CH"
                        | "pt_PT" | "fr_CA" | "fr_CH" | "es_MX" | "es_419"
                        | "zh_Hant" | "zh_Hans" | "zh_TW" | "zh_HK" | "sr_Latn" | "sr_Cyrl"
                )
            } else {
                matches!(
                    valid.as_str(),
                    "en_US" | "en_GB" | "en_AU" | "en_CA" | "de_DE" | "de_AT" | "de_CH"
                        | "pt_PT" | "pt_BR" | "fr_CA" | "fr_CH" | "es_MX" | "es_419"
                        | "zh_Hant" | "zh_Hans" | "zh_TW" | "zh_HK" | "sr_Latn" | "sr_Cyrl"
                )
            };
            if !keep_region && installed.contains(&lang) {
                return Ok(lang.to_owned());
            }
        }
        Ok(valid)
    }

    /// `ucal_getType()`.
    pub fn cal_type(&self) -> Result<String, UErrorCode> {
        Ok(self.cal_kind.clone())
    }

    /// `Calendar::getTemporalMonthCode()`.
    pub fn temporal_month_code(&self) -> Result<String, UErrorCode> {
        let utc_ms = self.compute_millis()?;
        let p = self.decompose_utc_ms(utc_ms);
        let rd = RataDie::new(p.epoch_days + UNIX_EPOCH_RD);
        let cal = AnyCalendar::new(to_any_calendar_kind(&self.cal_kind));
        let date = Date::from_rata_die(rd, cal);
        Ok(date.month().to_input().code().0.to_string())
    }

    /// Whether the calendar is a `GregorianCalendar`.
    pub fn is_gregorian(&self) -> bool {
        matches!(self.cal_kind.as_str(), "gregorian" | "iso8601")
    }

    /// `ucal_getDayOfWeekType()`.
    pub fn day_of_week_type(&self, dow: i32) -> Result<i32, UErrorCode> {
        let w = icu_to_weekday(dow).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        let icu_loc = parse_icu4x_locale(&self.locale);
        let is_weekend = WeekInformation::try_new(icu_loc.into())
            .map_or_else(
                |_| matches!(w, Weekday::Saturday | Weekday::Sunday),
                |info| info.weekend.contains(w),
            );
        // UCAL_WEEKDAY = 0, UCAL_WEEKEND = 1
        Ok(i32::from(is_weekend))
    }

    /// `ucal_getWeekendTransition()`.
    pub fn weekend_transition(&self, dow: i32) -> Result<i32, UErrorCode> {
        let w = icu_to_weekday(dow).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        let icu_loc = parse_icu4x_locale(&self.locale);
        let weekend_days: (Weekday, Weekday) = WeekInformation::try_new(icu_loc.into()).map_or(
            (Weekday::Saturday, Weekday::Sunday),
            |info| {
                if info.weekend.contains(Weekday::Friday) && info.weekend.contains(Weekday::Saturday)
                {
                    (Weekday::Friday, Weekday::Saturday)
                } else {
                    (Weekday::Saturday, Weekday::Sunday)
                }
            },
        );
        if w == weekend_days.0 {
            Ok(0)
        } else if w == weekend_days.1 {
            Ok(86_400_000)
        } else {
            Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR)
        }
    }

    /// `ucal_isWeekend()`.
    pub fn is_weekend(&self, date: f64) -> Result<bool, UErrorCode> {
        let p = self.decompose_utc_ms(date);
        Ok(self.day_of_week_type(p.dow)? != 0)
    }

    /// `ucal_getFieldDifference()`.
    pub fn field_difference(&mut self, target: f64, field: i32) -> Result<i32, UErrorCode> {
        if !(0..24).contains(&field) {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let start = self.compute_millis()?;
        let diff_ms = target - start;
        let step_ms: f64 = match field {
            14 => 1.0,
            13 => 1_000.0,
            12 => 60_000.0,
            10 | 11 => 3_600_000.0,
            5 | 6 | 7 | 18 | 20 => 86_400_000.0,
            3 | 4 => 7.0 * 86_400_000.0,
            2 | 23 => 30.436_875 * 86_400_000.0,
            1 | 17 | 19 => 365.2425 * 86_400_000.0,
            _ => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        };
        let ratio = diff_ms / step_ms;
        if !ratio.is_finite() || ratio > f64::from(i32::MAX) || ratio < f64::from(i32::MIN) {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        #[allow(clippy::cast_possible_truncation)]
        let mut guess = ratio.trunc() as i32;
        if matches!(field, 1 | 2 | 5 | 6 | 17 | 19 | 23) {
            let dir = if diff_ms >= 0.0 { 1 } else { -1 };
            let mut probe = self.clone();
            probe.set_millis(start)?;
            probe.add(field, guess)?;
            while (dir > 0 && probe.millis()? > target) || (dir < 0 && probe.millis()? < target) {
                guess -= dir;
                probe = self.clone();
                probe.set_millis(start)?;
                probe.add(field, guess)?;
            }
            loop {
                let mut next = self.clone();
                next.set_millis(start)?;
                next.add(field, guess + dir)?;
                let m = next.millis()?;
                if (dir > 0 && m <= target) || (dir < 0 && m >= target) {
                    guess += dir;
                } else {
                    break;
                }
            }
            self.set_millis(start)?;
            self.add(field, guess)?;
        } else {
            self.set_millis(start)?;
            self.add(field, guess)?;
        }
        Ok(guess)
    }

    /// `ucal_getTimeZoneTransitionDate()`.
    pub fn transition(&self, ty: i32) -> Result<Option<f64>, UErrorCode> {
        let base = self.compute_millis()?;
        Ok(self.zone.transition_ms(base, ty))
    }

    /// `ucal_getTimeZoneOffsetFromLocal()`.
    pub fn offset_from_local(
        &self,
        non_existing: i32,
        duplicated: i32,
    ) -> Result<(i32, i32), UErrorCode> {
        let utc_ms = self.compute_millis()?;
        let p = self.decompose_utc_ms(utc_ms);
        let local_ms = utc_ms + f64::from(p.raw_offset + p.dst_offset);
        Ok(self.zone.offset_from_local_ms(local_ms, non_existing, duplicated))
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
    Ok(default_tz_string().encode_utf16().collect())
}

/// `ucal_getDSTSavings()`.
pub fn dst_savings(id: &[u16]) -> Result<i32, UErrorCode> {
    let s = ustr::from_u16(id)?;
    Ok(resolve_zone(Some(&s)).dst_savings_ms())
}

/// Cached `icu_time` Windows <-> BCP-47 <-> IANA maps.
struct WindowsTzTables {
    /// BCP-47 timezone subtag (`"uslax"`) -> Windows ID (`"Pacific Standard Time"`).
    bcp47_to_win: HashMap<String, String>,
    /// BCP-47 timezone subtag -> canonical IANA ID (`"America/Los_Angeles"`).
    bcp47_to_iana: HashMap<String, String>,
}

fn windows_tz_tables() -> &'static WindowsTzTables {
    static TABLES: OnceLock<WindowsTzTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut bcp47_to_iana: HashMap<String, String> = HashMap::new();
        for entry in IanaParserExtended::new().iter() {
            let bcp = entry.time_zone.0.as_str().to_owned();
            // ICU 74 canonical name overrides for legacy CLDR primary IDs
            let canon = match entry.canonical {
                "Asia/Kolkata" => "Asia/Calcutta",
                "Asia/Ho_Chi_Minh" => "Asia/Saigon",
                "Asia/Kathmandu" => "Asia/Katmandu",
                other => other,
            };
            bcp47_to_iana.entry(bcp).or_insert_with(|| canon.to_owned());
        }
        let mut bcp47_to_win: HashMap<String, String> = HashMap::new();
        if let Ok(resp) =
            DataProvider::<TimezoneIdentifiersWindowsV1>::load(&TimeBaked, Default::default())
        {
            let map = resp.payload.get();
            for (key, idx) in map.map.as_borrowed().iter() {
                let win_name = key.split('/').next().unwrap_or(&key);
                if let Some(tz) = map.bcp47_ids.get(idx) {
                    let bcp = tz.0.as_str().to_owned();
                    bcp47_to_win.entry(bcp).or_insert_with(|| win_name.to_owned());
                }
            }
        }
        // CLDR `windowsZones.xml` secondary IANA zones (ICU4X `TimezoneIdentifiersWindowsV1`
        // stores only the primary zone per `(WindowsID, territory)` key).
        for (iana, win) in [
            ("America/Indiana/Knox", "Central Standard Time"),
            ("America/Indiana/Tell_City", "Central Standard Time"),
            ("America/Menominee", "Central Standard Time"),
            ("America/North_Dakota/Beulah", "Central Standard Time"),
            ("America/North_Dakota/Center", "Central Standard Time"),
            ("America/North_Dakota/New_Salem", "Central Standard Time"),
            ("America/Detroit", "Eastern Standard Time"),
            ("America/Indiana/Petersburg", "Eastern Standard Time"),
            ("America/Indiana/Vincennes", "Eastern Standard Time"),
            ("America/Indiana/Winamac", "Eastern Standard Time"),
            ("America/Kentucky/Louisville", "Eastern Standard Time"),
            ("America/Kentucky/Monticello", "Eastern Standard Time"),
            ("America/Indiana/Marengo", "US Eastern Standard Time"),
            ("America/Indiana/Vevay", "US Eastern Standard Time"),
            ("America/Boise", "Mountain Standard Time"),
            ("America/Juneau", "Alaskan Standard Time"),
            ("America/Metlakatla", "Alaskan Standard Time"),
            ("America/Nome", "Alaskan Standard Time"),
            ("America/Sitka", "Alaskan Standard Time"),
            ("America/Yakutat", "Alaskan Standard Time"),
            ("America/Phoenix", "US Mountain Standard Time"),
            ("America/Toronto", "Eastern Standard Time"),
            ("America/Nipigon", "Eastern Standard Time"),
            ("America/Thunder_Bay", "Eastern Standard Time"),
            ("America/Iqaluit", "Eastern Standard Time"),
            ("America/Pangnirtung", "Eastern Standard Time"),
            ("America/Rainy_River", "Central Standard Time"),
            ("America/Rankin_Inlet", "Central Standard Time"),
            ("America/Resolute", "Central Standard Time"),
            ("America/Cambridge_Bay", "Mountain Standard Time"),
            ("America/Edmonton", "Mountain Standard Time"),
            ("America/Inuvik", "Mountain Standard Time"),
            ("America/Yellowknife", "Mountain Standard Time"),
            ("America/Vancouver", "Pacific Standard Time"),
            ("America/Glace_Bay", "Atlantic Standard Time"),
            ("America/Goose_Bay", "Atlantic Standard Time"),
            ("America/Moncton", "Atlantic Standard Time"),
            ("America/Blanc-Sablon", "SA Western Standard Time"),
            ("America/Atikokan", "SA Pacific Standard Time"),
            ("America/Creston", "US Mountain Standard Time"),
            ("America/Dawson_Creek", "US Mountain Standard Time"),
            ("America/Fort_Nelson", "US Mountain Standard Time"),
            ("America/Swift_Current", "Canada Central Standard Time"),
            ("Australia/Melbourne", "AUS Eastern Standard Time"),
            ("Australia/Currie", "Tasmania Standard Time"),
            ("Australia/Lindeman", "E. Australia Standard Time"),
            ("Asia/Urumqi", "Central Asia Standard Time"),
            ("Europe/Busingen", "W. Europe Standard Time"),
            ("Europe/Uzhgorod", "FLE Standard Time"),
            ("Europe/Zaporozhye", "FLE Standard Time"),
        ] {
            let p = IanaParserExtended::new().parse(iana);
            if !p.time_zone.is_unknown() {
                bcp47_to_win
                    .entry(p.time_zone.0.as_str().to_owned())
                    .or_insert_with(|| win.to_owned());
            }
        }
        WindowsTzTables {
            bcp47_to_win,
            bcp47_to_iana,
        }
    })
}

/// `ucal_getCanonicalTimeZoneID()`: the canonical ID and whether it is a
/// system zone.
pub fn canonical_id(id: &[u16]) -> Result<(Vec<u16>, bool), UErrorCode> {
    let s = ustr::from_u16(id)?;
    if s.is_empty() {
        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    if s.eq_ignore_ascii_case("Etc/Unknown") {
        return Ok(("Etc/Unknown".encode_utf16().collect(), false));
    }
    if let Some((canon, _)) = parse_gmt_offset(&s) {
        if !s.eq_ignore_ascii_case("GMT") && !s.eq_ignore_ascii_case("UTC") {
            return Ok((canon.encode_utf16().collect(), false));
        }
    }
    let parsed = IanaParserExtended::new().parse(&s);
    if !parsed.time_zone.is_unknown() {
        let canon = match parsed.canonical {
            "Etc/UTC" if s.eq_ignore_ascii_case("GMT") => "Etc/GMT",
            other => other,
        };
        return Ok((canon.encode_utf16().collect(), true));
    }
    if php_date::tz::is_valid_id(&s) {
        return Ok((s.encode_utf16().collect(), true));
    }
    Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR)
}

/// `ucal_getIanaTimeZoneID()`.
pub fn iana_id(id: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    let s = ustr::from_u16(id)?;
    let parsed = IanaParserExtended::new().parse(&s);
    if !parsed.time_zone.is_unknown() {
        return Ok(parsed.canonical.encode_utf16().collect());
    }
    if php_date::tz::is_valid_id(&s) {
        return Ok(s.encode_utf16().collect());
    }
    Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR)
}

/// All IANA IDs sharing the same CLDR zone identity as `id` (for `countEquivalentIDs` / `getEquivalentID`).
pub fn equivalent_ids(id: &[u16]) -> Vec<String> {
    let Ok(s) = ustr::from_u16(id) else {
        return Vec::new();
    };
    let parsed = IanaParserExtended::new().parse(&s);
    if parsed.time_zone.is_unknown() {
        return Vec::new();
    }
    let target = parsed.time_zone;
    let mut out: Vec<String> = IanaParserExtended::new()
        .iter_all()
        .filter(|e| e.time_zone == target)
        .map(|e| e.normalized.to_owned())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// `IntlTimeZone::getRegion($id)` (2-letter ISO region or `"001"` for non-regional zones).
pub fn region(id: &[u16]) -> Option<String> {
    let s = ustr::from_u16(id).ok()?;
    let parsed = IanaParserExtended::new().parse(&s);
    if parsed.time_zone.is_unknown() {
        return None;
    }
    let bcp = parsed.time_zone.0.as_str();
    if matches!(bcp, "utc" | "gmt" | "unk") || bcp.starts_with("utc") || bcp.starts_with("etc") {
        return Some("001".to_owned());
    }
    if bcp.len() >= 5 && bcp.as_bytes()[0].is_ascii_alphabetic() && bcp.as_bytes()[1].is_ascii_alphabetic() {
        return Some(bcp[..2].to_ascii_uppercase());
    }
    Some("001".to_owned())
}

/// `ucal_getWindowsTimeZoneID()`.
pub fn windows_id(id: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    let s = ustr::from_u16(id)?;
    let parsed = IanaParserExtended::new().parse(&s);
    if !parsed.time_zone.is_unknown() {
        let tables = windows_tz_tables();
        if let Some(win) = tables.bcp47_to_win.get(parsed.time_zone.0.as_str()) {
            return Ok(win.encode_utf16().collect());
        }
    }
    Ok(Vec::new())
}

/// `ucal_getTimeZoneIDForWindowsID()`.
pub fn id_for_windows_id(winid: &[u16], region: Option<&str>) -> Result<Vec<u16>, UErrorCode> {
    let win = ustr::from_u16(winid)?;
    let reg = region
        .filter(|r| !r.is_empty())
        .and_then(|r| r.parse::<icu_locale_core::subtags::Region>().ok());
    let parser = WindowsParser::new();
    let tz = parser.parse(&win, reg).or_else(|| parser.parse(&win, None));
    if let Some(tz) = tz {
        let tables = windows_tz_tables();
        if let Some(iana) = tables.bcp47_to_iana.get(tz.0.as_str()) {
            return Ok(iana.encode_utf16().collect());
        }
    }
    Ok(Vec::new())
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

/// `ucal_getTZDataVersion()`.
pub fn tz_data_version() -> Result<String, UErrorCode> {
    Ok(php_date::tz::version().to_owned())
}

/// `ucal_openTimeZones()`.
pub fn all_time_zones() -> Result<Vec<String>, UErrorCode> {
    Ok(php_date::tz::all_identifiers()
        .map(str::to_owned)
        .collect())
}

/// `ucal_openCountryTimeZones()`.
pub fn country_time_zones(country: &str) -> Result<Vec<String>, UErrorCode> {
    let c = country.to_ascii_uppercase();
    match php_date::tz::identifiers_list(php_date::tz::group::PER_COUNTRY, Some(&c)) {
        Ok(list) => Ok(list.into_iter().map(str::to_owned).collect()),
        Err(_) => Ok(Vec::new()),
    }
}

/// `ucal_openTimeZoneIDEnumeration()`.
pub fn time_zone_id_enumeration(
    zone_type: i32,
    region: Option<&str>,
    raw_offset: Option<i32>,
) -> Result<Vec<String>, UErrorCode> {
    let mut ids = match region {
        Some(r) if !r.is_empty() => country_time_zones(r)?,
        _ => all_time_zones()?,
    };
    if zone_type == 1 || zone_type == 2 {
        let parser = IanaParserExtended::new();
        ids.retain(|id| {
            let parsed = parser.parse(id);
            if parsed.time_zone.is_unknown() {
                return false;
            }
            let canon = match parsed.canonical {
                "Etc/UTC" if id.eq_ignore_ascii_case("GMT") => "Etc/GMT",
                other => other,
            };
            if canon != id {
                return false;
            }
            if zone_type == 2 {
                let bcp = parsed.time_zone.0.as_str();
                if matches!(bcp, "utc" | "gmt" | "unk")
                    || bcp.starts_with("utc")
                    || bcp.starts_with("etc")
                {
                    return false;
                }
                return bcp.len() >= 5
                    && bcp.as_bytes()[0].is_ascii_alphabetic()
                    && bcp.as_bytes()[1].is_ascii_alphabetic();
            }
            true
        });
    }
    if let Some(target_off) = raw_offset {
        let now_ms = now();
        ids.retain(|id| resolve_zone(Some(id)).offset_at_ms(now_ms).0 == target_off);
    }
    Ok(ids)
}

/// ICU's `CAL_TYPES`: every calendar type, in ICU's order.
const CAL_TYPES: [&str; 18] = [
    "gregorian",
    "japanese",
    "buddhist",
    "roc",
    "persian",
    "islamic-civil",
    "islamic",
    "hebrew",
    "chinese",
    "indian",
    "coptic",
    "ethiopic",
    "ethiopic-amete-alem",
    "iso8601",
    "dangi",
    "islamic-umalqura",
    "islamic-tbla",
    "islamic-rgsa",
];

/// `supplementalData/calendarPreferenceData` of ICU 74.2 (CLDR 44): the
/// regions whose preference is not plain `gregorian` (the `001` default).
const CALENDAR_PREFERENCE: [(&[&str], &[&str]); 14] = [
    (
        &["AE", "BH", "KW", "QA"],
        &[
            "gregorian",
            "islamic-umalqura",
            "islamic",
            "islamic-civil",
            "islamic-tbla",
        ],
    ),
    (
        &["AF", "IR"],
        &[
            "persian",
            "gregorian",
            "islamic",
            "islamic-civil",
            "islamic-tbla",
        ],
    ),
    (
        &["AL", "AZ", "MV", "TJ", "TM", "TR", "UZ", "XK"],
        &["gregorian", "islamic-civil", "islamic-tbla"],
    ),
    (
        &[
            "BD", "DJ", "DZ", "EH", "ER", "ID", "IQ", "JO", "KM", "LB", "LY", "MA", "MR", "MY",
            "NE", "OM", "PK", "PS", "SD", "SY", "TD", "TN", "YE",
        ],
        &["gregorian", "islamic", "islamic-civil", "islamic-tbla"],
    ),
    (&["CN", "CX", "HK", "MO", "SG"], &["gregorian", "chinese"]),
    (
        &["EG"],
        &[
            "gregorian",
            "coptic",
            "islamic",
            "islamic-civil",
            "islamic-tbla",
        ],
    ),
    (&["ET"], &["gregorian", "ethiopic"]),
    (
        &["IL"],
        &[
            "gregorian",
            "hebrew",
            "islamic",
            "islamic-civil",
            "islamic-tbla",
        ],
    ),
    (&["IN"], &["gregorian", "indian"]),
    (&["JP"], &["gregorian", "japanese"]),
    (&["KR"], &["gregorian", "dangi"]),
    (
        &["SA"],
        &["islamic-umalqura", "gregorian", "islamic", "islamic-rgsa"],
    ),
    (&["TH"], &["buddhist", "gregorian"]),
    (&["TW"], &["gregorian", "roc", "chinese"]),
];

/// `ulocimp_getRegionForSupplementalData(locale, inferRegion = true)` as of
/// ICU 74: a six-letter `rg` keyword ending in `zzzz`, else the region
/// subtag, else the region of the likely subtags.
fn region_for_supplemental_data(locale: &str) -> String {
    if let Ok(rg) = super::loc::keyword_value(locale, "rg") {
        let rg = rg.to_ascii_uppercase();
        if rg.len() == 6 && rg.ends_with("ZZZZ") {
            return rg[..2].to_owned();
        }
    }
    match super::loc::country(locale) {
        Ok(region) if !region.is_empty() => region,
        _ => super::loc::add_likely_subtags(locale)
            .and_then(|full| super::loc::country(&full))
            .unwrap_or_default(),
    }
}

/// `ucal_getKeywordValuesForLocale()`. ICU ignores the key: the values are
/// the calendar types the locale's region prefers, then (unless only the
/// commonly used ones are asked for) every other type.
pub fn keyword_values_for_locale(
    _key: &str,
    locale: &str,
    commonly_used: bool,
) -> Result<Vec<String>, UErrorCode> {
    let region = region_for_supplemental_data(locale);
    let preferred = CALENDAR_PREFERENCE
        .iter()
        .find(|(regions, _)| regions.contains(&region.as_str()))
        .map_or(&["gregorian"][..], |&(_, order)| order);
    let mut values: Vec<String> = preferred.iter().map(|&t| t.to_owned()).collect();
    if !commonly_used {
        for t in CAL_TYPES {
            if !preferred.contains(&t) {
                values.push(t.to_owned());
            }
        }
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::keyword_values_for_locale;

    fn common(locale: &str) -> String {
        keyword_values_for_locale("calendar", locale, true)
            .expect("values")
            .join(" ")
    }

    // Expected values: /usr/bin/php8.5 (ICU 74.2),
    // IntlCalendar::getKeywordValuesForLocale('calendar', $locale, true).
    #[test]
    fn commonly_used_values_follow_the_region() {
        for (locale, want) in [
            (
                "fa_IR",
                "persian gregorian islamic islamic-civil islamic-tbla",
            ),
            (
                "fa-IR",
                "persian gregorian islamic islamic-civil islamic-tbla",
            ),
            ("fa", "persian gregorian islamic islamic-civil islamic-tbla"),
            ("ar", "gregorian coptic islamic islamic-civil islamic-tbla"),
            ("th", "buddhist gregorian"),
            ("ja", "gregorian japanese"),
            ("zh", "gregorian chinese"),
            ("zh_Hant", "gregorian roc chinese"),
            ("he", "gregorian hebrew islamic islamic-civil islamic-tbla"),
            ("und_SA", "islamic-umalqura gregorian islamic islamic-rgsa"),
            ("und_001", "gregorian"),
            ("en", "gregorian"),
            ("xx", "gregorian"),
            ("en_US@rg=thzzzz", "buddhist gregorian"),
            (
                "en@rg=sazzzz",
                "islamic-umalqura gregorian islamic islamic-rgsa",
            ),
            ("ar_SA@rg=uszzzz", "gregorian"),
            ("en@rg=th", "gregorian"),
            ("en@sd=thbk", "gregorian"),
            ("en_US@calendar=japanese", "gregorian"),
        ] {
            assert_eq!(common(locale), want, "{locale}");
        }
    }

    #[test]
    fn all_values_append_the_other_types_in_icu_order() {
        let fa = keyword_values_for_locale("calendar", "fa_IR", false).expect("values");
        assert_eq!(
            fa.join(" "),
            "persian gregorian islamic islamic-civil islamic-tbla japanese buddhist roc \
             hebrew chinese indian coptic ethiopic ethiopic-amete-alem iso8601 dangi \
             islamic-umalqura islamic-rgsa"
        );
        let en = keyword_values_for_locale("currency", "en", false).expect("values");
        assert_eq!(
            en.join(" "),
            "gregorian japanese buddhist roc persian islamic-civil islamic hebrew chinese \
             indian coptic ethiopic ethiopic-amete-alem iso8601 dangi islamic-umalqura \
             islamic-tbla islamic-rgsa"
        );
    }
}
