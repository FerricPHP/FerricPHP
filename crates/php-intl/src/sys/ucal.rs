// Derived from ICU 74.2 icu4c/source/i18n/calendar.cpp, gregocal.cpp and
// hebrwcal.cpp, chnsecal.cpp, islamcal.cpp, astro.cpp (adding and rolling
// months, the astronomical Islamic months)
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's `Calendar` over the calendar systems of ICU4X's `icu_calendar`
//! (`calsys.rs`) and the time zones of its `zoneinfo64` (`zones.rs`), and the
//! `ucal_*` functions about time zones.

#![allow(
    clippy::cast_precision_loss,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    clippy::unused_self,
    clippy::wildcard_imports
)]

use std::cell::Cell;

use super::calsys::{self, Cutover, Limit, System};
use super::zones::{self, Side, Transition, ZoneSpec};
use crate::error::UErrorCode;
use crate::locdisp::resbund::{self, Node};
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

pub(crate) fn calendar_kind_from_locale(locale: &str, ty: i32) -> String {
    if ty == caltype::GREGORIAN {
        return "gregorian".to_owned();
    }
    if let Ok(cal) = super::loc::keyword_value(locale, "calendar") {
        if !cal.is_empty() {
            let c = cal.to_ascii_lowercase();
            let c = match c.as_str() {
                "gregory" => "gregorian",
                "ethioaa" => "ethiopic-amete-alem",
                "islamicc" => "islamic-civil",
                c => c,
            };
            if CAL_TYPES.contains(&c) {
                return c.to_owned();
            }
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

/// The days from the epoch of the Islamic calendar to 1970.
const ISLAMIC_EPOCH_DAYS: i64 = 492_148;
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

/// `IslamicCalendar::trueMonthStart()`: the day of the first new moon at or
/// after the mean one, counted from the epoch of the calendar.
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

/// The day of the Unix epoch that a month (from 0) starts on.
pub(crate) fn islamic_astro_month_start(year: i32, month: i32) -> i64 {
    true_month_start((i64::from(year) - 1) * 12 + i64::from(month)) - ISLAMIC_EPOCH_DAYS
}

/// `IslamicCalendar::handleComputeFields()`: the year, the month from 0 and
/// the day of a day of the Unix epoch at the time `utc_ms`.
pub(crate) fn islamic_astro(epoch_day: i64, utc_ms: f64) -> (i32, i32, i32) {
    let days = epoch_day + ISLAMIC_EPOCH_DAYS;
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    let floor = |n: f64| n.floor() as i64;
    #[allow(clippy::cast_precision_loss)]
    let mut month = floor(days as f64 / SYNODIC_MONTH);
    #[allow(clippy::cast_precision_loss)]
    let mean_start = floor(month as f64 * SYNODIC_MONTH);
    // The moon of now decides on a month that starts late.
    if days - mean_start >= 25 && moon_age_days(utc_ms / DAY_MS + 2_440_587.5) > 0.0 {
        month += 1;
    }
    while true_month_start(month) > days {
        month -= 1;
    }
    let year = int(month.div_euclid(12)) + 1;
    let day = int(days - true_month_start(month)) + 1;
    (year, int(month.rem_euclid(12)), day)
}

/// `UCalendarDateFields`.
pub(crate) mod field {
    pub const ERA: i32 = 0;
    pub const YEAR: i32 = 1;
    pub const MONTH: i32 = 2;
    pub const WEEK_OF_YEAR: i32 = 3;
    pub const WEEK_OF_MONTH: i32 = 4;
    pub const DAY_OF_MONTH: i32 = 5;
    pub const DAY_OF_YEAR: i32 = 6;
    pub const DAY_OF_WEEK: i32 = 7;
    pub const DAY_OF_WEEK_IN_MONTH: i32 = 8;
    pub const AM_PM: i32 = 9;
    pub const HOUR: i32 = 10;
    pub const HOUR_OF_DAY: i32 = 11;
    pub const MINUTE: i32 = 12;
    pub const SECOND: i32 = 13;
    pub const MILLISECOND: i32 = 14;
    pub const ZONE_OFFSET: i32 = 15;
    pub const DST_OFFSET: i32 = 16;
    pub const YEAR_WOY: i32 = 17;
    pub const DOW_LOCAL: i32 = 18;
    pub const EXTENDED_YEAR: i32 = 19;
    pub const JULIAN_DAY: i32 = 20;
    pub const MILLISECONDS_IN_DAY: i32 = 21;
    pub const IS_LEAP_MONTH: i32 = 22;
    pub const ORDINAL_MONTH: i32 = 23;
    pub const COUNT: usize = 24;
}
use field::*;

/// `kUnset`, `kInternallySet`, `kMinimumUserStamp`: a field's stamp says
/// whether and when it was set.
const UNSET: i32 = 0;
const INTERNALLY_SET: i32 = 1;
const USER_STAMP: i32 = 2;

/// The times a calendar can be at.
const MIN_MILLIS: f64 = -184_303_902_528_000_000.0;
const MAX_MILLIS: f64 = 183_882_168_921_600_000.0;

const DAY_MS: f64 = 86_400_000.0;
const WEEK_MS: f64 = 7.0 * DAY_MS;

/// `UCAL_WALLTIME_FIRST`, `UCAL_WALLTIME_NEXT_VALID`.
const WALLTIME_FIRST: i32 = 1;
const WALLTIME_NEXT_VALID: i32 = 2;

type Res<T> = Result<T, UErrorCode>;

const ILLEGAL: UErrorCode = UErrorCode::ILLEGAL_ARGUMENT_ERROR;

/// The time and the fields of a calendar, each computed from the other when
/// it is asked for.
#[derive(Debug, Clone, Copy)]
struct State {
    time: f64,
    fields: [i32; COUNT],
    stamps: [i32; COUNT],
    next_stamp: i32,
    is_time_set: bool,
    are_fields_set: bool,
    are_all_fields_set: bool,
    are_fields_virtually_set: bool,
}

fn at(field: i32) -> usize {
    usize::try_from(field).unwrap_or(0).min(COUNT - 1)
}

impl State {
    fn at_time(time: f64) -> Self {
        Self {
            time,
            fields: [0; COUNT],
            stamps: [UNSET; COUNT],
            next_stamp: USER_STAMP,
            is_time_set: true,
            are_fields_set: false,
            are_all_fields_set: false,
            are_fields_virtually_set: true,
        }
    }

    fn cleared(self) -> Self {
        Self {
            is_time_set: false,
            are_fields_virtually_set: false,
            next_stamp: self.next_stamp,
            ..Self::at_time(self.time)
        }
    }

    fn is_set(&self, field: i32) -> bool {
        self.are_fields_virtually_set || self.stamp(field) != UNSET
    }

    fn stamp(&self, field: i32) -> i32 {
        self.stamps[at(field)]
    }

    /// `internalGet()`.
    fn value(&self, field: i32) -> i32 {
        self.fields[at(field)]
    }

    /// `internalGet()` with a default value.
    fn value_or(&self, field: i32, default: i32) -> i32 {
        if self.stamp(field) > UNSET {
            self.value(field)
        } else {
            default
        }
    }

    /// `internalSet()`.
    fn put(&mut self, field: i32, value: i32) {
        self.fields[at(field)] = value;
        self.stamps[at(field)] = INTERNALLY_SET;
    }

    fn newest_stamp(&self, fields: std::ops::RangeInclusive<i32>) -> i32 {
        fields.map(|f| self.stamp(f)).max().unwrap_or(UNSET)
    }

    /// `newerField()`.
    fn newer(&self, default: i32, other: i32) -> i32 {
        if self.stamp(other) > self.stamp(default) {
            other
        } else {
            default
        }
    }

    /// `resolveFields()`: of the groups of lines, the first with a line
    /// whose fields are all set; of its lines, the one set last. A line is
    /// the field it stands for, whether it only stands for it, and the other
    /// fields it needs.
    fn resolve(&self, groups: &[&[(i32, bool, &[i32])]]) -> Option<i32> {
        let mut best = None;
        for group in groups {
            let mut best_stamp = UNSET;
            for &(field, remap, needs) in *group {
                let own = (!remap).then_some(field);
                let stamps = own.iter().chain(needs).map(|&f| self.stamp(f));
                if stamps.clone().any(|s| s == UNSET) {
                    continue;
                }
                let stamp = stamps.max().unwrap_or(UNSET);
                if stamp <= best_stamp {
                    continue;
                }
                if !remap || field != DAY_OF_MONTH || self.stamp(WEEK_OF_MONTH) < self.stamp(field)
                {
                    best = Some(field);
                }
                if best == Some(field) {
                    best_stamp = stamp;
                }
            }
            if best.is_some() {
                return best;
            }
        }
        None
    }

    /// The field that says which day it is (`kDatePrecedence`).
    fn best_date(&self, chinese: bool) -> Option<i32> {
        let other = if chinese {
            (DAY_OF_MONTH, true, &[IS_LEAP_MONTH][..])
        } else {
            (DAY_OF_MONTH, true, &[YEAR][..])
        };
        let first = [
            (DAY_OF_MONTH, false, &[][..]),
            (WEEK_OF_YEAR, false, &[DAY_OF_WEEK]),
            (WEEK_OF_MONTH, false, &[DAY_OF_WEEK]),
            (DAY_OF_WEEK_IN_MONTH, false, &[DAY_OF_WEEK]),
            (WEEK_OF_YEAR, false, &[DOW_LOCAL]),
            (WEEK_OF_MONTH, false, &[DOW_LOCAL]),
            (DAY_OF_WEEK_IN_MONTH, false, &[DOW_LOCAL]),
            (DAY_OF_YEAR, false, &[]),
            other,
            (WEEK_OF_YEAR, true, &[YEAR_WOY]),
        ];
        let lines = if chinese { &first[..9] } else { &first[..] };
        self.resolve(&[
            lines,
            &[
                (WEEK_OF_YEAR, false, &[]),
                (WEEK_OF_MONTH, false, &[]),
                (DAY_OF_WEEK_IN_MONTH, false, &[]),
                (DAY_OF_WEEK_IN_MONTH, true, &[DAY_OF_WEEK]),
                (DAY_OF_WEEK_IN_MONTH, true, &[DOW_LOCAL]),
            ],
        ])
    }

    fn best_year(&self) -> Option<i32> {
        self.resolve(&[&[
            (YEAR, false, &[]),
            (EXTENDED_YEAR, false, &[]),
            (YEAR_WOY, false, &[WEEK_OF_YEAR]),
        ]])
    }
}

/// A calendar (`UCalendar`): ICU's fields and rules over the calendar
/// systems of [`System`] and the time zones of [`ZoneSpec`].
#[derive(Debug, Clone)]
pub struct Calendar {
    pub(crate) zone: ZoneSpec,
    pub(crate) locale: String,
    pub(crate) cal_kind: String,
    system: System,
    state: Cell<State>,
    lenient: bool,
    first_dow: i32,
    min_days: i32,
    /// The first day of the weekend and its last one.
    weekend: (i32, i32),
    repeated_wall_time: i32,
    skipped_wall_time: i32,
    gregorian_change: f64,
    cutover: Cutover,
}

/// `Calendar::setWeekData()`: the first day of the week, how many days the
/// first week of a year has at least, and the first and last day of the
/// weekend.
fn week_data(locale: &str) -> [i32; 4] {
    let region = region_for_supplemental_data(locale);
    let data = crate::locdisp::cal().root("supplementalData");
    let of = |region| data.item_by_key("weekData")?.item_by_key(region);
    let mut week = [1, 1, 7, 1];
    if let Some(Node::Str(line)) = of(&region).or_else(|| of("001")) {
        let n: Vec<i32> = line.split(' ').filter_map(|n| n.parse().ok()).collect();
        if let [first, min_days, onset, _, cease, _] = n[..] {
            week = [first, min_days, onset, cease];
        }
    }
    let days = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
    let first = super::loc::keyword_value(locale, "fw").unwrap_or_default();
    if let Some(day) = (1..).zip(days).find(|d| d.1 == first) {
        week[0] = day.0;
    }
    week
}

impl Calendar {
    /// `ucal_open(zone, locale, type)`.
    pub fn open(zone: Option<&[u16]>, locale: Option<&str>, ty: i32) -> Res<Self> {
        let given = locale.unwrap_or("");
        let locale = if given.is_empty() {
            super::loc::get_default()
        } else {
            super::loc::name(given).unwrap_or_else(|_| given.to_owned())
        };
        let zone = match zone {
            Some(id) => ZoneSpec::create(&ustr::from_u16(id)?),
            None => ZoneSpec::host(),
        };
        let cal_kind = calendar_kind_from_locale(&locale, ty);
        let [mut first_dow, mut min_days, onset, cease] = week_data(&locale);
        if cal_kind == "iso8601" {
            let fw = super::loc::keyword_value(&locale, "fw").unwrap_or_default();
            if fw.is_empty() {
                first_dow = 2;
            }
            min_days = 4;
        }
        Ok(Self {
            zone,
            system: System::of(&cal_kind),
            locale,
            cal_kind,
            state: Cell::new(State::at_time(now().trunc())),
            lenient: true,
            first_dow,
            min_days,
            weekend: (onset, cease),
            repeated_wall_time: 0,
            skipped_wall_time: 0,
            gregorian_change: DEFAULT_GREGORIAN_CHANGE_MS,
            cutover: Cutover {
                day: -141_427,
                year: 1582,
            },
        })
    }

    /// `ucal_clone()`.
    pub fn try_clone(&self) -> Res<Self> {
        Ok(self.clone())
    }

    /// A copy at another time.
    pub(crate) fn at_time(&self, time: f64) -> Self {
        let copy = self.clone();
        copy.state
            .set(State::at_time(time.clamp(MIN_MILLIS, MAX_MILLIS)));
        copy
    }

    /// Lets `f` read or change the state.
    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut s = self.state.get();
        let result = f(&mut s);
        self.state.set(s);
        result
    }

    // --- Fields from the time ---

    /// `computeFields()`.
    fn compute_fields(&self, s: &mut State) {
        let (raw, dst) = self.zone.offset_at_ms(s.time);
        let local = s.time + f64::from(raw) + f64::from(dst);
        let days = (local / DAY_MS).floor();
        #[allow(clippy::cast_possible_truncation)]
        let (epoch_day, mut ms) = (days as i64, (local - days * DAY_MS) as i32);
        for f in 0..23 {
            s.stamps[at(f)] = INTERNALLY_SET;
        }
        let day = self.system.day(epoch_day, s.time, self.cutover);
        let dow = i32::try_from((epoch_day + 4).rem_euclid(7)).unwrap_or(0) + 1;
        for (field, value) in [
            (JULIAN_DAY, int(epoch_day + UNIX_EPOCH_JDN)),
            (DAY_OF_WEEK, dow),
            (DOW_LOCAL, (dow - self.first_dow).rem_euclid(7) + 1),
            (ERA, day.era),
            (YEAR, day.year),
            (EXTENDED_YEAR, day.extended_year),
            (MONTH, day.month),
            (ORDINAL_MONTH, day.ordinal_month),
            (IS_LEAP_MONTH, i32::from(day.leap_month)),
            (DAY_OF_MONTH, day.day),
            (DAY_OF_YEAR, day.day_of_year),
        ] {
            s.put(field, value);
        }
        self.compute_week_fields(s);
        s.put(MILLISECONDS_IN_DAY, ms);
        for (field, count) in [(MILLISECOND, 1000), (SECOND, 60), (MINUTE, 60)] {
            s.put(field, ms % count);
            ms /= count;
        }
        s.put(HOUR_OF_DAY, ms);
        s.put(AM_PM, ms / 12);
        s.put(HOUR, ms % 12);
        s.put(ZONE_OFFSET, raw);
        s.put(DST_OFFSET, dst);
    }

    /// `computeWeekFields()`.
    fn compute_week_fields(&self, s: &mut State) {
        let year = s.value(EXTENDED_YEAR);
        let (dow, doy) = (s.value(DAY_OF_WEEK), s.value(DAY_OF_YEAR));
        let mut week_year = year;
        let relative = (dow + 7 - self.first_dow) % 7;
        let jan_1 = (dow - doy + 7001 - self.first_dow) % 7;
        let mut week = (doy - 1 + jan_1) / 7;
        if 7 - jan_1 >= self.min_days {
            week += 1;
        }
        if week == 0 {
            // Of the last week of the year before.
            let doy = doy + self.system.year_length(year - 1, self.cutover);
            week = self.week_number(doy, doy, dow);
            week_year -= 1;
        } else {
            let last = self.system.year_length(year, self.cutover);
            if doy >= last - 5 {
                let last_relative = (relative + last - doy).rem_euclid(7);
                if 6 - last_relative >= self.min_days && doy + 7 - relative > last {
                    week = 1;
                    week_year += 1;
                }
            }
        }
        s.put(WEEK_OF_YEAR, week);
        s.put(YEAR_WOY, week_year);
        let day = s.value(DAY_OF_MONTH);
        s.put(WEEK_OF_MONTH, self.week_number(day, day, dow));
        s.put(DAY_OF_WEEK_IN_MONTH, (day - 1) / 7 + 1);
    }

    /// `weekNumber()`: the week a day is in of a period whose day number
    /// `day_of_period` is the weekday `dow`.
    fn week_number(&self, day: i32, day_of_period: i32, dow: i32) -> i32 {
        let start = (dow - self.first_dow - day_of_period + 1).rem_euclid(7);
        let week = (day + start - 1) / 7;
        week + i32::from(7 - start >= self.min_days)
    }

    // --- The time from fields ---

    /// `updateTime()`, if the time is not known.
    fn update_time(&self, s: &mut State) -> Res<()> {
        if !s.is_time_set {
            s.time = self.compute_time(s)?;
            if self.lenient || !s.are_all_fields_set {
                s.are_fields_set = false;
            }
            s.is_time_set = true;
            s.are_fields_virtually_set = false;
        }
        Ok(())
    }

    /// `complete()`.
    fn complete(&self, s: &mut State) -> Res<()> {
        self.update_time(s)?;
        if !s.are_fields_set {
            self.compute_fields(s);
            s.are_fields_set = true;
            s.are_all_fields_set = true;
        }
        Ok(())
    }

    /// `computeTime()`.
    fn compute_time(&self, s: &mut State) -> Res<f64> {
        if !self.lenient {
            self.validate_fields(s)?;
        }
        #[allow(clippy::cast_precision_loss)]
        let days = (self.compute_julian_day(s) - UNIX_EPOCH_JDN) as f64;
        let in_day = if s.stamp(MILLISECONDS_IN_DAY) >= USER_STAMP
            && s.newest_stamp(AM_PM..=MILLISECOND) <= s.stamp(MILLISECONDS_IN_DAY)
        {
            f64::from(s.value(MILLISECONDS_IN_DAY))
        } else {
            millis_in_day(s)
        };
        let local = days * DAY_MS + in_day;
        if s.stamp(ZONE_OFFSET) >= USER_STAMP || s.stamp(DST_OFFSET) >= USER_STAMP {
            return Ok(local - f64::from(s.value(ZONE_OFFSET)) - f64::from(s.value(DST_OFFSET)));
        }
        let side = |first, side_of_first, other| if first { side_of_first } else { other };
        let (raw, dst) = self.zone.offset_from_local_ms(
            local,
            side(
                self.skipped_wall_time == WALLTIME_FIRST,
                Side::Latter,
                Side::Former,
            ),
            side(
                self.repeated_wall_time == WALLTIME_FIRST,
                Side::Former,
                Side::Latter,
            ),
        );
        let time = local - f64::from(raw) - f64::from(dst);
        let total = |(raw, dst): (i32, i32)| raw + dst;
        if (!self.lenient || self.skipped_wall_time == WALLTIME_NEXT_VALID)
            && total(self.zone.offset_at_ms(time)) != raw + dst
        {
            // The clocks skip this time.
            if !self.lenient {
                return Err(ILLEGAL);
            }
            let previous = self.zone.transition_ms(time, Transition::PreviousInclusive);
            return previous.ok_or(UErrorCode::INTERNAL_PROGRAM_ERROR);
        }
        Ok(time)
    }

    /// `computeJulianDay()`.
    fn compute_julian_day(&self, s: &mut State) -> i64 {
        if s.stamp(JULIAN_DAY) >= USER_STAMP {
            let stamp = s
                .newest_stamp(ERA..=DAY_OF_WEEK_IN_MONTH)
                .max(s.newest_stamp(YEAR_WOY..=EXTENDED_YEAR))
                .max(s.stamp(ORDINAL_MONTH));
            if stamp <= s.stamp(JULIAN_DAY) {
                return i64::from(s.value(JULIAN_DAY));
            }
        }
        let best = s.best_date(self.system.is_chinese());
        let best = best.unwrap_or(DAY_OF_MONTH);
        let (mut day, mut gregorian) = self.julian_day_by(s, best, false);
        if self.system.is_gregorian() {
            // `GregorianCalendar::handleComputeJulianDay()`
            let cutover = self.cutover.day + UNIX_EPOCH_JDN;
            let in_year = |s: &State| s.value(EXTENDED_YEAR) == self.cutover.year;
            if best == WEEK_OF_YEAR && in_year(s) && day >= cutover {
                return self.julian_day_by(s, best, true).0;
            }
            if gregorian != (day >= cutover) {
                (day, gregorian) = self.julian_day_by(s, best, true);
            }
            if gregorian && in_year(s) {
                if best == DAY_OF_YEAR {
                    day -= i64::from(calsys::shift(self.cutover.year));
                } else if best == WEEK_OF_MONTH {
                    day += 14;
                }
            }
        }
        day
    }

    /// The Julian day number before the first of a month.
    fn before_month(&self, s: &State, year: i32, month: Option<i32>, other: bool) -> (i64, bool) {
        let leap = month.is_some() && s.value(IS_LEAP_MONTH) != 0;
        let month = month.unwrap_or(0);
        let (start, gregorian) = self
            .system
            .month_start(year, month, leap, self.cutover, other);
        (start + UNIX_EPOCH_JDN - 1, gregorian)
    }

    /// `handleComputeJulianDay()`: from the field `best`, and whether the
    /// month it counts from is of the Gregorian calendar.
    fn julian_day_by(&self, s: &mut State, best: i32, other: bool) -> (i64, bool) {
        let use_month = matches!(best, DAY_OF_MONTH | WEEK_OF_MONTH | DAY_OF_WEEK_IN_MONTH);
        let year = if best == WEEK_OF_YEAR && s.newer(YEAR_WOY, YEAR) == YEAR_WOY {
            s.value(YEAR_WOY)
        } else {
            self.extended_year(s)
        };
        s.put(EXTENDED_YEAR, year);
        let era_start = || self.system.era_start(self.era_or_none(s));
        let month = if s.is_set(MONTH) || s.is_set(ORDINAL_MONTH) {
            self.month(s)
        } else if self.system == System::Japanese && year == era_start().0 {
            era_start().1 - 1
        } else {
            0
        };
        let (start, gregorian) = self.before_month(s, year, use_month.then_some(month), other);
        let day = match best {
            DAY_OF_MONTH if s.is_set(DAY_OF_MONTH) => s.value_or(DAY_OF_MONTH, 1),
            DAY_OF_MONTH
                if self.system == System::Japanese
                    && (year, month + 1) == (era_start().0, era_start().1) =>
            {
                era_start().2
            }
            DAY_OF_MONTH => 1,
            DAY_OF_YEAR => s.value(DAY_OF_YEAR),
            _ => {
                return (
                    self.julian_day_by_week(s, best, year, start, other),
                    gregorian,
                )
            }
        };
        (start + i64::from(day), gregorian)
    }

    /// How many days after the first day of the week the Julian day is.
    fn relative_dow(&self, julian_day: i64) -> i32 {
        int((julian_day + 1).rem_euclid(7) + 1 - i64::from(self.first_dow)).rem_euclid(7)
    }

    fn julian_day_by_week(
        &self,
        s: &State,
        best: i32,
        year: i32,
        mut start: i64,
        other: bool,
    ) -> i64 {
        let mut first = self.relative_dow(start + 1);
        let dow = self.local_dow(s);
        let mut date = 1 - first + dow;
        if best == DAY_OF_WEEK_IN_MONTH {
            if date < 1 {
                date += 7;
            }
            let n = s.value_or(DAY_OF_WEEK_IN_MONTH, 1);
            if n >= 0 {
                date += 7 * (n - 1);
            } else {
                let length = self.month_length(s, year, self.month(s));
                date += ((length - date) / 7 + n + 1) * 7;
            }
            return start + i64::from(date);
        }
        let week = s.value(best);
        let year_of_week = s.is_set(YEAR_WOY)
            && (s.best_year() == Some(YEAR_WOY) || s.stamp(YEAR_WOY) == INTERNALLY_SET);
        if best == WEEK_OF_YEAR && !year_of_week {
            // The week may be of the year before or after.
            let next = self.before_month(s, year + 1, None, other).0;
            let next_first = self.relative_dow(next + 1);
            let mut moved = None;
            if week == 1 {
                if next_first > 0 && 7 - next_first >= self.min_days {
                    moved = Some(next);
                }
            } else if week >= self.get_limit(WEEK_OF_YEAR, Limit::LeastMaximum) {
                let short = 7 - first < self.min_days;
                let test = date + if short { 7 } else { 0 } + 7 * (week - 1);
                if start + i64::from(test) > next {
                    moved = Some(self.before_month(s, year - 1, None, other).0);
                }
            }
            if let Some(moved) = moved {
                start = moved;
                first = self.relative_dow(start + 1);
                date = 1 - first + dow;
            }
        }
        if 7 - first < self.min_days {
            date += 7;
        }
        start + i64::from(date) + 7 * (i64::from(week) - 1)
    }

    /// `getLocalDOW()`.
    fn local_dow(&self, s: &State) -> i32 {
        let best = s.resolve(&[&[(DAY_OF_WEEK, false, &[]), (DOW_LOCAL, false, &[])]]);
        let dow = match best {
            Some(DAY_OF_WEEK) => s.value(DAY_OF_WEEK) - self.first_dow,
            Some(_) => s.value(DOW_LOCAL) - 1,
            None => 0,
        };
        dow.rem_euclid(7)
    }

    /// `internalGetMonth()`.
    fn month(&self, s: &State) -> i32 {
        if s.stamp(ORDINAL_MONTH) <= s.stamp(MONTH) {
            return s.value(MONTH);
        }
        let ordinal = s.value(ORDINAL_MONTH);
        let skip = self.system == System::Hebrew
            && ordinal > 5
            && self.system.months_in_year(self.extended_year(s)) == 12;
        ordinal + i32::from(skip)
    }

    fn month_length(&self, s: &State, year: i32, month: i32) -> i32 {
        let leap = s.value(IS_LEAP_MONTH) != 0;
        self.system.month_length(year, month, leap, self.cutover)
    }

    fn era_or_none(&self, s: &State) -> Option<i32> {
        (s.stamp(ERA) > UNSET).then(|| s.value(ERA))
    }

    /// `handleGetExtendedYear()`.
    fn extended_year(&self, s: &State) -> i32 {
        const EPOCH_YEAR: i32 = 1970;
        let extended_first = s.newer(EXTENDED_YEAR, YEAR) == EXTENDED_YEAR;
        let extended_over_era = extended_first && s.newer(EXTENDED_YEAR, ERA) == EXTENDED_YEAR;
        let era = self.era_or_none(s);
        match self.system {
            System::Gregorian => {
                let mut by = EXTENDED_YEAR;
                for other in [YEAR, YEAR_WOY] {
                    if s.stamp(by) < s.stamp(other) {
                        by = other;
                    }
                }
                match by {
                    EXTENDED_YEAR => s.value_or(EXTENDED_YEAR, EPOCH_YEAR),
                    YEAR if era == Some(0) => 1 - s.value_or(YEAR, 1),
                    YEAR => s.value_or(YEAR, EPOCH_YEAR),
                    _ => {
                        let year = s.value(YEAR_WOY);
                        let year = if era == Some(0) { 1 - year } else { year };
                        self.extended_year_from_week(s, year, s.value(WEEK_OF_YEAR))
                    }
                }
            }
            System::Buddhist if extended_first => s.value_or(EXTENDED_YEAR, EPOCH_YEAR),
            System::Buddhist => s.value_or(YEAR, EPOCH_YEAR + 543) - 543,
            System::Roc | System::Japanese if extended_over_era => {
                s.value_or(EXTENDED_YEAR, EPOCH_YEAR)
            }
            System::Roc => match era {
                None | Some(1) => s.value_or(YEAR, 1) + 1911,
                Some(0) => 1912 - s.value_or(YEAR, 1),
                Some(_) => EPOCH_YEAR,
            },
            System::Japanese => s.value_or(YEAR, 1) + self.system.era_start(era).0 - 1,
            System::Chinese | System::Dangi => {
                if s.newest_stamp(ERA..=YEAR) <= s.stamp(EXTENDED_YEAR) {
                    s.value_or(EXTENDED_YEAR, 1)
                } else {
                    let epochs = if self.system == System::Dangi { 304 } else { 0 };
                    (s.value_or(ERA, 1) - 1) * 60 + s.value_or(YEAR, 1) - epochs
                }
            }
            _ if extended_first => s.value_or(EXTENDED_YEAR, 1),
            System::Coptic if era == Some(0) => 1 - s.value_or(YEAR, 1),
            System::Ethiopic if era.is_some_and(|era| era != 1) => s.value_or(YEAR, 1) - 5500,
            System::EthiopicAmeteAlem => s.value_or(YEAR, 5501) - 5500,
            _ => s.value_or(YEAR, 1),
        }
    }

    /// `handleGetExtendedYearFromWeekFields()`.
    fn extended_year_from_week(&self, s: &State, year: i32, week: i32) -> i32 {
        let least = self.get_limit(WEEK_OF_YEAR, Limit::LeastMaximum);
        match s.best_date(self.system.is_chinese()) {
            Some(WEEK_OF_YEAR) => {
                let dow = self.local_dow(s);
                let start = self.before_month(s, year, None, false).0;
                let next = self.before_month(s, year + 1, None, false).0;
                let first = self.relative_dow(start + 1);
                let in_year_before = 7 - first < self.min_days;
                if week == 1 {
                    year - i32::from(!in_year_before && dow < first)
                } else if week >= least {
                    let mut day = start + i64::from(7 - first + (week - 1) * 7 + dow);
                    if !in_year_before {
                        day -= 7;
                    }
                    year + i32::from(day + 1 >= next)
                } else {
                    year
                }
            }
            Some(DAY_OF_MONTH) => {
                let month = self.month(s);
                if month == 0 && week >= least {
                    year + 1
                } else if week == 1 && month != 0 {
                    year - 1
                } else {
                    year
                }
            }
            _ => year,
        }
    }

    /// `validateFields()`.
    fn validate_fields(&self, s: &State) -> Res<()> {
        for field in 0..24 {
            if s.stamp(field) < USER_STAMP {
                continue;
            }
            if self.system == System::Hebrew
                && matches!(field, MONTH | ORDINAL_MONTH)
                && self.system.months_in_year(self.extended_year(s)) == 12
                && self.month(s) == 5
            {
                return Err(ILLEGAL);
            }
            let value = s.value(field);
            let limits = match field {
                DAY_OF_MONTH => 1..=self.month_length(s, self.extended_year(s), self.month(s)),
                DAY_OF_YEAR => 1..=self.system.year_length(self.extended_year(s), self.cutover),
                DAY_OF_WEEK_IN_MONTH if value == 0 => return Err(ILLEGAL),
                _ => self.get_limit(field, Limit::Minimum)..=self.get_limit(field, Limit::Maximum),
            };
            if !limits.contains(&value) {
                return Err(ILLEGAL);
            }
        }
        Ok(())
    }

    // --- Reading and setting ---

    /// `ucal_getMillis()`.
    pub fn millis(&self) -> Res<f64> {
        self.with(|s| self.update_time(s).map(|()| s.time))
    }

    /// `ucal_setMillis()`.
    pub fn set_millis(&mut self, t: f64) -> Res<()> {
        let valid = MIN_MILLIS..=MAX_MILLIS;
        if t.is_nan() || !self.lenient && !valid.contains(&t) {
            return Err(ILLEGAL);
        }
        let next_stamp = self.state.get().next_stamp;
        self.state.set(State {
            next_stamp,
            ..State::at_time(t.clamp(MIN_MILLIS, MAX_MILLIS))
        });
        Ok(())
    }

    /// `ucal_get()`.
    pub fn get(&self, field: i32) -> Res<i32> {
        if !(0..24).contains(&field) {
            return Err(ILLEGAL);
        }
        self.with(|s| self.get_field(s, field))
    }

    fn get_field(&self, s: &mut State, field: i32) -> Res<i32> {
        self.complete(s)?;
        Ok(s.value(field))
    }

    /// `ucal_set()`.
    pub fn set(&mut self, field: i32, value: i32) {
        if (0..24).contains(&field) {
            self.with(|s| self.set_field(s, field, value));
        }
    }

    fn set_field(&self, s: &mut State, field: i32, value: i32) {
        if s.are_fields_virtually_set {
            self.compute_fields(s);
        }
        s.fields[at(field)] = value;
        if s.next_stamp == 10_000 {
            recalculate_stamps(s);
        }
        s.stamps[at(field)] = s.next_stamp;
        s.next_stamp += 1;
        s.is_time_set = false;
        s.are_fields_set = false;
        s.are_fields_virtually_set = false;
    }

    /// `ucal_isSet()`.
    pub fn is_set(&self, field: i32) -> bool {
        (0..24).contains(&field) && self.state.get().is_set(field)
    }

    /// `ucal_clear()`.
    pub fn clear(&mut self) {
        self.state.set(self.state.get().cleared());
    }

    /// `ucal_clearField()`.
    pub fn clear_field(&mut self, field: i32) {
        if (0..24).contains(&field) {
            self.with(|s| self.unset_field(s, field));
        }
    }

    fn unset_field(&self, s: &mut State, field: i32) {
        if s.are_fields_virtually_set {
            self.compute_fields(s);
        }
        let other = match field {
            MONTH => ORDINAL_MONTH,
            ORDINAL_MONTH => MONTH,
            _ => field,
        };
        for field in [field, other] {
            s.fields[at(field)] = 0;
            s.stamps[at(field)] = UNSET;
        }
        s.is_time_set = false;
        s.are_fields_set = false;
        s.are_all_fields_set = false;
        s.are_fields_virtually_set = false;
    }

    fn set_time(s: &mut State, time: f64) {
        *s = State {
            next_stamp: s.next_stamp,
            ..State::at_time(time)
        };
    }

    // --- Adding and rolling ---

    /// `ucal_add()`.
    pub fn add(&mut self, field: i32, amount: i32) -> Res<()> {
        self.with(|s| self.add_field(s, field, amount))
    }

    fn add_field(&self, s: &mut State, field: i32, amount: i32) -> Res<()> {
        if !(0..24).contains(&field) {
            return Err(ILLEGAL);
        }
        if amount == 0 {
            return Ok(());
        }
        let backwards = matches!(field, YEAR | YEAR_WOY) && self.years_go_backwards(s)?;
        let amount = if backwards {
            amount.saturating_neg()
        } else {
            amount
        };
        let unit = match field {
            ERA => {
                let era = self.get_field(s, ERA)?;
                self.set_field(s, ERA, era.wrapping_add(amount));
                return self.pin(s, ERA);
            }
            MONTH | ORDINAL_MONTH if self.system == System::Hebrew => {
                return self.add_hebrew_months(s, amount);
            }
            MONTH | ORDINAL_MONTH if self.system.is_chinese() => {
                return self.add_chinese_months(s, amount);
            }
            YEAR | YEAR_WOY | EXTENDED_YEAR | MONTH | ORDINAL_MONTH => {
                // Whatever the calendar allows, this may leave the month.
                let lenient = self.as_lenient();
                let value = lenient.get_field(s, field)?;
                lenient.set_field(s, field, value.wrapping_add(amount));
                lenient.pin(s, DAY_OF_MONTH)?;
                if !self.lenient {
                    lenient.complete(s)?;
                }
                return Ok(());
            }
            WEEK_OF_YEAR | WEEK_OF_MONTH | DAY_OF_WEEK_IN_MONTH => WEEK_MS,
            AM_PM => DAY_MS / 2.0,
            DAY_OF_MONTH | DAY_OF_YEAR | DAY_OF_WEEK | DOW_LOCAL | JULIAN_DAY => DAY_MS,
            HOUR_OF_DAY | HOUR => 3_600_000.0,
            MINUTE => 60_000.0,
            SECOND => 1000.0,
            MILLISECOND | MILLISECONDS_IN_DAY => 1.0,
            _ => return Err(ILLEGAL),
        };
        let keep_wall_time = unit >= DAY_MS / 2.0;
        let offset = |s: &State| s.value(DST_OFFSET) + s.value(ZONE_OFFSET);
        self.complete(s)?;
        let (old_offset, old_wall) = (offset(s), s.value(MILLISECONDS_IN_DAY));
        Self::set_time(s, s.time + f64::from(amount) * unit);
        if !keep_wall_time {
            return Ok(());
        }
        let time = s.time;
        self.complete(s)?;
        let adjust = (old_offset - offset(s)) % 86_400_000;
        if s.value(MILLISECONDS_IN_DAY) == old_wall || adjust == 0 {
            return Ok(());
        }
        Self::set_time(s, time + f64::from(adjust));
        self.complete(s)?;
        if s.value(MILLISECONDS_IN_DAY) != old_wall {
            // The clocks skip the time of day.
            match self.skipped_wall_time {
                WALLTIME_NEXT_VALID => {
                    let after = if adjust > 0 { s.time } else { time };
                    let before = Transition::PreviousInclusive;
                    if let Some(time) = self.zone.transition_ms(after, before) {
                        Self::set_time(s, time);
                    }
                }
                option if (option == WALLTIME_FIRST) == (adjust > 0) => Self::set_time(s, time),
                _ => {}
            }
        }
        Ok(())
    }

    fn as_lenient(&self) -> Self {
        let mut copy = self.clone();
        copy.lenient = true;
        copy
    }

    /// Whether the years of the calendar's era count down.
    fn years_go_backwards(&self, s: &mut State) -> Res<bool> {
        Ok(self.get_field(s, ERA)? == 0
            && (self.cal_kind == "gregorian"
                || matches!(self.system, System::Roc | System::Coptic)))
    }

    /// `pinField()`.
    fn pin(&self, s: &mut State, field: i32) -> Res<()> {
        let max = self.actual_maximum(*s, field)?;
        let min = self.actual_minimum(*s, field)?;
        let value = s.value(field);
        if value > max {
            self.set_field(s, field, max);
        } else if value < min {
            self.set_field(s, field, min);
        }
        Ok(())
    }

    /// `HebrewCalendar::add()`: a common year has no month 5, Adar I.
    fn add_hebrew_months(&self, s: &mut State, amount: i32) -> Res<()> {
        let mut month = self.get_field(s, MONTH)?;
        let mut year = self.get_field(s, YEAR)?;
        let common = |year| self.system.months_in_year(year) == 12;
        if amount > 0 {
            let mut across = month < 5;
            month = month.saturating_add(amount);
            loop {
                if across && month >= 5 && common(year) {
                    month += 1;
                }
                if month <= 12 {
                    break;
                }
                month -= 13;
                year += 1;
                across = true;
            }
        } else {
            let mut across = month > 5;
            month = month.saturating_add(amount);
            loop {
                if across && month <= 5 && common(year) {
                    month -= 1;
                }
                if month >= 0 {
                    break;
                }
                month += 13;
                year -= 1;
                across = true;
            }
        }
        self.set_field(s, MONTH, month);
        self.set_field(s, YEAR, year);
        self.pin(s, DAY_OF_MONTH)
    }

    /// `ChineseCalendar::add()`: months from new moon to new moon.
    fn add_chinese_months(&self, s: &mut State, amount: i32) -> Res<()> {
        self.complete(s)?;
        let day_of_month = s.value(DAY_OF_MONTH);
        let mut start = i64::from(s.value(JULIAN_DAY) - day_of_month + 1) - UNIX_EPOCH_JDN;
        for _ in 0..amount.unsigned_abs() {
            let day = self.system.day(start, 0.0, self.cutover);
            let length = self.system.month_length(
                day.extended_year,
                day.month,
                day.leap_month,
                self.cutover,
            );
            if amount > 0 {
                start += i64::from(length);
            } else {
                start -= 1;
                start -= i64::from(self.system.day(start, 0.0, self.cutover).day) - 1;
            }
        }
        let first = int(start + UNIX_EPOCH_JDN) - 1;
        if day_of_month > 29 {
            self.set_field(s, JULIAN_DAY, first + day_of_month - 1);
            self.complete(s)?;
            if self.actual_maximum(*s, DAY_OF_MONTH)? < day_of_month {
                return Ok(());
            }
        }
        self.set_field(s, JULIAN_DAY, first + day_of_month);
        Ok(())
    }

    /// `ucal_roll()`.
    pub fn roll(&mut self, field: i32, amount: i32) -> Res<()> {
        self.with(|s| self.roll_field(s, field, amount))
    }

    fn roll_field(&self, s: &mut State, field: i32, amount: i32) -> Res<()> {
        if amount == 0 {
            return Ok(());
        }
        self.complete(s)?;
        if !(0..24).contains(&field) {
            return Err(ILLEGAL);
        }
        let days = f64::from(amount) * DAY_MS;
        match field {
            WEEK_OF_YEAR if self.system.is_gregorian() => {
                self.roll_week_of_year(s, amount);
            }
            DAY_OF_MONTH | WEEK_OF_MONTH
                if self.system.is_gregorian()
                    && s.value(EXTENDED_YEAR) == self.cutover.year
                    && self.roll_in_cutover_month(s, field, amount) => {}
            DAY_OF_MONTH | AM_PM | MINUTE | SECOND | MILLISECOND | MILLISECONDS_IN_DAY | ERA => {
                let min = self.actual_minimum(*s, field)?;
                let max = self.actual_maximum(*s, field)?;
                let gap = max - min + 1;
                let value = s.value(field).wrapping_add(amount).wrapping_sub(min);
                self.set_field(s, field, value.rem_euclid(gap) + min);
            }
            HOUR | HOUR_OF_DAY => {
                let old = s.value(field);
                let hours = self.get_limit(field, Limit::Maximum) + 1;
                let new = old.wrapping_add(amount).rem_euclid(hours);
                Self::set_time(s, s.time + f64::from(new - old) * 3_600_000.0);
            }
            MONTH | ORDINAL_MONTH => return self.roll_month(s, amount),
            YEAR | YEAR_WOY => {
                let era = s.value(ERA);
                let backwards = self.years_go_backwards(s)?;
                let amount = if backwards {
                    amount.wrapping_neg()
                } else {
                    amount
                };
                let mut year = s.value(field).wrapping_add(amount);
                if era > 0 || year >= 1 {
                    let max = self.actual_maximum(*s, field)?;
                    if max < 32_768 {
                        if year < 1 {
                            year = max - (-year % max);
                        } else if year > max {
                            year = (year - 1) % max + 1;
                        }
                    } else if year < 1 {
                        year = 1;
                    }
                } else if backwards {
                    year = 1;
                }
                self.set_field(s, field, year);
                self.pin(s, MONTH)?;
                self.pin(s, DAY_OF_MONTH)?;
            }
            EXTENDED_YEAR => {
                self.set_field(s, field, s.value(field).wrapping_add(amount));
                self.pin(s, MONTH)?;
                self.pin(s, DAY_OF_MONTH)?;
            }
            WEEK_OF_MONTH => {
                let length = self.actual_maximum(*s, DAY_OF_MONTH)?;
                let day = self.roll_weeks(s, s.value(DAY_OF_MONTH), length, amount);
                self.set_field(s, DAY_OF_MONTH, day);
            }
            WEEK_OF_YEAR => {
                let length = self.actual_maximum(*s, DAY_OF_YEAR)?;
                let day = self.roll_weeks(s, s.value(DAY_OF_YEAR), length, amount);
                self.set_field(s, DAY_OF_YEAR, day);
                self.unset_field(s, MONTH);
            }
            DAY_OF_YEAR => {
                let start = s.time - f64::from(s.value(DAY_OF_YEAR) - 1) * DAY_MS;
                let year = f64::from(self.actual_maximum(*s, DAY_OF_YEAR)?) * DAY_MS;
                Self::set_time(s, start + (s.time + days - start).rem_euclid(year));
            }
            DAY_OF_WEEK | DOW_LOCAL => {
                let first = if field == DAY_OF_WEEK {
                    self.first_dow
                } else {
                    1
                };
                let lead = (s.value(field) - first).rem_euclid(7);
                let start = s.time - f64::from(lead) * DAY_MS;
                Self::set_time(s, start + (s.time + days - start).rem_euclid(WEEK_MS));
            }
            DAY_OF_WEEK_IN_MONTH => {
                let day = s.value(DAY_OF_MONTH);
                let before = (day - 1) / 7;
                let after = (self.actual_maximum(*s, DAY_OF_MONTH)? - day) / 7;
                let start = s.time - f64::from(before) * WEEK_MS;
                let gap = f64::from(before + after + 1) * WEEK_MS;
                let time = s.time + f64::from(amount) * WEEK_MS;
                Self::set_time(s, start + (time - start).rem_euclid(gap));
            }
            JULIAN_DAY => self.set_field(s, field, s.value(field).wrapping_add(amount)),
            _ => return Err(ILLEGAL),
        }
        Ok(())
    }

    fn roll_month(&self, s: &mut State, amount: i32) -> Res<()> {
        let month = s.value(MONTH);
        if self.system.is_chinese() {
            // `ChineseCalendar::roll()`, within the thirteen months of a
            // year with a leap month.
            let (year, ordinal) = (s.value(EXTENDED_YEAR), s.value(ORDINAL_MONTH));
            let leap_year = self.system.is_leap_year(year, self.cutover);
            let months = if leap_year { 13 } else { 12 };
            let new = ordinal.wrapping_add(amount).rem_euclid(months);
            return if new == ordinal {
                Ok(())
            } else {
                self.add_chinese_months(s, new - ordinal)
            };
        }
        let month = if self.system == System::Hebrew {
            let months = self.system.months_in_year(s.value(YEAR));
            let mut new = month + amount % months;
            if months == 12 {
                if amount > 0 && month < 5 && new >= 5 {
                    new += 1;
                } else if amount < 0 && month > 5 && new <= 5 {
                    new -= 1;
                }
            }
            (new + 13) % 13
        } else {
            let max = self.actual_maximum(*s, MONTH)?;
            month.wrapping_add(amount).rem_euclid(max + 1)
        };
        self.set_field(s, MONTH, month);
        self.pin(s, DAY_OF_MONTH)
    }

    /// The day `amount` weeks on in a period of `length` days, whose first
    /// and last weeks may be short.
    fn roll_weeks(&self, s: &State, day: i32, length: i32, amount: i32) -> i32 {
        let dow = (s.value(DAY_OF_WEEK) - self.first_dow).rem_euclid(7);
        let first = (dow - day + 1).rem_euclid(7);
        let start = if 7 - first < self.min_days { 8 } else { 1 } - first;
        let last = (length - day + dow) % 7;
        let gap = length + 7 - last - start;
        let days = i64::from(day) + i64::from(amount) * 7 - i64::from(start);
        (int(days.rem_euclid(i64::from(gap))) + start).clamp(1, length)
    }

    /// `GregorianCalendar::roll()` of a week of the year.
    fn roll_week_of_year(&self, s: &mut State, amount: i32) {
        let (mut week, year) = (s.value(WEEK_OF_YEAR), s.value(YEAR_WOY));
        let length = |year| self.system.year_length(year, self.cutover);
        let mut day = s.value(DAY_OF_YEAR);
        if self.month(s) == 0 {
            if week >= 52 {
                day += length(year);
            }
        } else if week == 1 {
            day -= length(year - 1);
        }
        week = week.wrapping_add(amount);
        if !(1..=52).contains(&week) {
            let mut last = length(year);
            let last_dow = (last - day + s.value(DAY_OF_WEEK) - self.first_dow).rem_euclid(7);
            if 6 - last_dow >= self.min_days {
                last -= 7;
            }
            let weeks = self.week_number(last, last, last_dow + 1);
            week = (week + weeks - 1) % weeks + 1;
        }
        self.set_field(s, WEEK_OF_YEAR, week);
        self.set_field(s, YEAR_WOY, year);
    }

    /// `GregorianCalendar::roll()` in the month that is ten days short;
    /// `false` in another one.
    fn roll_in_cutover_month(&self, s: &mut State, field: i32, amount: i32) -> bool {
        let max = self.month_length(s, s.value(EXTENDED_YEAR), self.month(s));
        let after = s.time >= self.gregorian_change;
        let day = s.value(DAY_OF_MONTH) - if after { 10 } else { 0 };
        let start = s.time - f64::from(day - 1) * DAY_MS;
        let length = max - 10;
        let end = start + f64::from(length) * DAY_MS;
        if start >= self.gregorian_change || end < self.gregorian_change {
            return false;
        }
        let time = if field == DAY_OF_MONTH {
            let into = s.time - start + f64::from(amount) * DAY_MS;
            into.rem_euclid(f64::from(length) * DAY_MS)
        } else {
            f64::from(self.roll_weeks(s, day, length, amount) - 1) * DAY_MS
        };
        Self::set_time(s, start + time);
        true
    }

    // --- Limits ---

    /// `getLimit()`.
    fn get_limit(&self, field: i32, limit: Limit) -> i32 {
        const HOUR_MS: i32 = 3_600_000;
        let row = match field {
            DAY_OF_WEEK | DOW_LOCAL => [1, 1, 7, 7],
            AM_PM | IS_LEAP_MONTH => [0, 0, 1, 1],
            HOUR => [0, 0, 11, 11],
            HOUR_OF_DAY => [0, 0, 23, 23],
            MINUTE | SECOND => [0, 0, 59, 59],
            MILLISECOND => [0, 0, 999, 999],
            ZONE_OFFSET => [-24 * HOUR_MS, -16 * HOUR_MS, 12 * HOUR_MS, 30 * HOUR_MS],
            DST_OFFSET => [-HOUR_MS, -HOUR_MS, 2 * HOUR_MS, 2 * HOUR_MS],
            JULIAN_DAY => [-0x7F00_0000, -0x7F00_0000, 0x7F00_0000, 0x7F00_0000],
            MILLISECONDS_IN_DAY => [0, 0, 24 * HOUR_MS - 1, 24 * HOUR_MS - 1],
            WEEK_OF_MONTH => {
                let days = |limit| self.system.limit(DAY_OF_MONTH, limit) + 7 - self.min_days;
                [
                    i32::from(self.min_days == 1),
                    1,
                    days(Limit::LeastMaximum) / 7,
                    (days(Limit::Maximum) + 6) / 7,
                ]
            }
            _ => return self.system.limit(field, limit),
        };
        row[match limit {
            Limit::Minimum => 0,
            Limit::GreatestMinimum => 1,
            Limit::LeastMaximum => 2,
            Limit::Maximum => 3,
        }]
    }

    /// `ucal_getLimit()`.
    pub fn limit(&self, field: i32, ty: i32) -> Res<i32> {
        if !(0..24).contains(&field) {
            return Err(ILLEGAL);
        }
        match ty {
            0 => Ok(self.get_limit(field, Limit::Minimum)),
            1 => Ok(self.get_limit(field, Limit::Maximum)),
            2 => Ok(self.get_limit(field, Limit::GreatestMinimum)),
            3 => Ok(self.get_limit(field, Limit::LeastMaximum)),
            4 => self.actual_minimum(self.state.get(), field),
            _ => self.actual_maximum(self.state.get(), field),
        }
    }

    /// `getActualMinimum()`.
    fn actual_minimum(&self, mut s: State, field: i32) -> Res<i32> {
        let mut value = self.get_limit(field, Limit::GreatestMinimum);
        let end = self.get_limit(field, Limit::Minimum);
        // Only a zone offset has two, and no time is in two zones.
        if value == end || self.system.is_gregorian() {
            return Ok(end);
        }
        let lenient = self.as_lenient();
        let mut result = value;
        while value >= end {
            lenient.set_field(&mut s, field, value);
            if lenient.get_field(&mut s, field)? != value {
                break;
            }
            result = value;
            value -= 1;
            if result - end > 1000 {
                break;
            }
        }
        Ok(result)
    }

    /// `getActualMaximum()`.
    fn actual_maximum(&self, mut s: State, field: i32) -> Res<i32> {
        let lenient = self.as_lenient();
        match field {
            DAY_OF_MONTH | DAY_OF_YEAR => {
                let leap = s.value(IS_LEAP_MONTH) != 0;
                lenient.prepare_actual(&mut s, field, false)?;
                lenient.complete(&mut s)?;
                let year = s.value(EXTENDED_YEAR);
                Ok(if field == DAY_OF_YEAR {
                    self.system.year_length(year, self.cutover)
                } else {
                    let month = s.value(MONTH);
                    self.system.month_length(year, month, leap, self.cutover)
                })
            }
            DAY_OF_WEEK | AM_PM | HOUR | HOUR_OF_DAY | MINUTE | SECOND | MILLISECOND
            | ZONE_OFFSET | DST_OFFSET | DOW_LOCAL | JULIAN_DAY | MILLISECONDS_IN_DAY => {
                Ok(self.get_limit(field, Limit::Maximum))
            }
            ORDINAL_MONTH => {
                self.complete(&mut s)?;
                let leap = self
                    .system
                    .is_leap_year(s.value(EXTENDED_YEAR), self.cutover);
                let limit = if leap {
                    Limit::Maximum
                } else {
                    Limit::LeastMaximum
                };
                Ok(self.get_limit(field, limit))
            }
            YEAR if self.system == System::Japanese => {
                let era = self.get_field(&mut s, ERA)?;
                if era == self.system.last_era() {
                    return Ok(self.get_limit(YEAR, Limit::Maximum));
                }
                let (next, month, day) = self.system.era_start(Some(era + 1));
                let years = next - self.system.era_start(Some(era)).0 + 1;
                Ok(years - i32::from((month, day) == (1, 1)))
            }
            YEAR if self.system.is_gregorian() => {
                let era = self.get_field(&mut s, ERA)?;
                let start = s;
                let (mut good, mut bad) = (1, 140_743);
                while good + 1 < bad {
                    let year = i32::midpoint(good, bad);
                    lenient.set_field(&mut s, YEAR, year);
                    lenient.complete(&mut s)?;
                    if s.value(YEAR) == year && s.value(ERA) == era {
                        good = year;
                    } else {
                        bad = year;
                        s = start;
                    }
                }
                Ok(good)
            }
            _ => {
                let from = self.get_limit(field, Limit::LeastMaximum);
                let to = self.get_limit(field, Limit::Maximum);
                self.actual_helper(s, field, from, to)
            }
        }
    }

    /// `prepareGetActual()`.
    fn prepare_actual(&self, s: &mut State, field: i32, minimum: bool) -> Res<()> {
        self.set_field(s, MILLISECONDS_IN_DAY, 0);
        let least = |field| self.get_limit(field, Limit::GreatestMinimum);
        match field {
            YEAR | EXTENDED_YEAR => self.set_field(s, DAY_OF_YEAR, least(DAY_OF_YEAR)),
            YEAR_WOY => {
                self.set_field(s, WEEK_OF_YEAR, least(WEEK_OF_YEAR));
                self.set_field(s, DAY_OF_MONTH, least(DAY_OF_MONTH));
            }
            MONTH => self.set_field(s, DAY_OF_MONTH, least(DAY_OF_MONTH)),
            DAY_OF_WEEK_IN_MONTH => {
                self.set_field(s, DAY_OF_MONTH, 1);
                let dow = self.get_field(s, DAY_OF_WEEK)?;
                self.set_field(s, DAY_OF_WEEK, dow);
            }
            WEEK_OF_MONTH | WEEK_OF_YEAR => {
                let mut dow = self.first_dow;
                if minimum {
                    dow = (dow + 6) % 7;
                    if dow < 1 {
                        dow += 7;
                    }
                }
                self.set_field(s, DAY_OF_WEEK, dow);
            }
            _ => {}
        }
        self.set_field(s, field, least(field));
        Ok(())
    }

    /// `getActualHelper()`: the last value from `value` on, up to `end`,
    /// that the field takes.
    fn actual_helper(&self, mut s: State, field: i32, mut value: i32, end: i32) -> Res<i32> {
        if value == end {
            return Ok(value);
        }
        let step = if end > value { 1 } else { -1 };
        self.complete(&mut s)?;
        let lenient = self.as_lenient();
        lenient.prepare_actual(&mut s, field, step < 0)?;
        lenient.set_field(&mut s, field, value);
        let mut result = value;
        if lenient.get_field(&mut s, field)? != value && field != WEEK_OF_MONTH && step > 0 {
            return Ok(result);
        }
        while value != end {
            value += step;
            lenient.add_field(&mut s, field, step)?;
            if lenient.get_field(&mut s, field)? != value {
                break;
            }
            result = value;
        }
        Ok(result)
    }

    // --- The rest of `ucal.h` ---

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
        let mut week = false;
        match attr {
            0 => self.lenient = v != 0,
            1 if (1..=7).contains(&v) && v != self.first_dow => {
                self.first_dow = v;
                week = true;
            }
            2 if v.clamp(1, 7) != self.min_days => {
                self.min_days = v.clamp(1, 7);
                week = true;
            }
            3 if matches!(v, 0 | 1) => self.repeated_wall_time = v,
            4 => self.skipped_wall_time = v,
            _ => {}
        }
        if week {
            self.with(|s| s.are_fields_set = false);
        }
    }

    /// `ucal_getTimeZoneID()`.
    pub fn time_zone_id(&self) -> Res<Vec<u16>> {
        Ok(self.zone.id().encode_utf16().collect())
    }

    /// `ucal_setTimeZone()`.
    pub fn set_time_zone(&mut self, id: &[u16]) -> Res<()> {
        self.set_zone(ZoneSpec::create(&ustr::from_u16(id)?));
        Ok(())
    }

    /// `adoptTimeZone()`.
    pub(crate) fn set_zone(&mut self, zone: ZoneSpec) {
        self.zone = zone;
        self.with(|s| s.are_fields_set = false);
    }

    /// `ucal_inDaylightTime()`.
    pub fn in_daylight_time(&self) -> Res<bool> {
        Ok(self.zone.uses_daylight_time(now()) && self.get(DST_OFFSET)? != 0)
    }

    /// `ucal_getGregorianChange()`.
    pub fn gregorian_change(&self) -> Res<f64> {
        Ok(self.gregorian_change)
    }

    /// `ucal_setGregorianChange()`.
    pub fn set_gregorian_change(&mut self, date: f64) -> Res<()> {
        let day = (date / DAY_MS).floor();
        let far = day.clamp(f64::from(i32::MIN), f64::from(i32::MAX));
        #[allow(clippy::float_cmp)]
        let far_away = far != day || day == f64::from(i32::MIN) || day == f64::from(i32::MAX);
        self.gregorian_change = if far_away { far * DAY_MS } else { date };
        // The year it is in, by the calendar as it was before.
        let default = Cutover {
            day: -141_427,
            year: 1582,
        };
        let (raw, dst) = self.zone.offset_at_ms(self.gregorian_change);
        let local = far * DAY_MS + (date - day * DAY_MS).clamp(0.0, DAY_MS);
        let local = ((local + f64::from(raw + dst)) / DAY_MS).floor();
        #[allow(clippy::cast_possible_truncation)]
        let (day, local) = (far as i64, local as i64);
        let year = System::Gregorian.day(local, 0.0, default).extended_year;
        self.cutover = Cutover { day, year };
        Ok(())
    }

    /// `GregorianCalendar::isLeapYear()`.
    pub fn is_leap_year(&self, year: i32) -> bool {
        calsys::gregorian_leap(year, self.cutover)
    }

    /// `ucal_equivalentTo()`.
    pub fn equivalent_to(&self, other: &Calendar) -> bool {
        #[allow(clippy::float_cmp)]
        let same_change =
            !self.system.is_gregorian() || self.gregorian_change == other.gregorian_change;
        self.cal_kind == other.cal_kind
            && same_change
            && self.zone.id() == other.zone.id()
            && self.lenient == other.lenient
            && self.first_dow == other.first_dow
            && self.min_days == other.min_days
            && self.weekend == other.weekend
            && self.repeated_wall_time == other.repeated_wall_time
            && self.skipped_wall_time == other.skipped_wall_time
    }

    /// `ucal_getLocaleByType()`: the bundles of the names of the months.
    pub fn locale_by_type(&self, ty: i32) -> Res<String> {
        if !matches!(ty, 0 | 1) {
            return Err(ILLEGAL);
        }
        let part = |f: fn(&str) -> Res<String>, of: &str| f(of).unwrap_or_default();
        let base = self.locale.split('@').next().unwrap_or_default();
        let min = super::loc::minimize_subtags(base).unwrap_or_default();
        let script = part(super::loc::script, base);
        let locale = if part(super::loc::country, base).is_empty()
            || !script.is_empty() && part(super::loc::script, &min).is_empty()
        {
            let max = super::loc::add_likely_subtags(base).unwrap_or_default();
            let (language, region) = (
                part(super::loc::language, &max),
                part(super::loc::country, &max),
            );
            if region.is_empty() {
                language
            } else {
                format!("{language}_{region}")
            }
        } else {
            base.to_owned()
        };
        let default = crate::common::default_locale();
        let bundle = resbund::open(crate::locdisp::cal(), locale.as_bytes(), &default)?;
        if ty == 1 {
            return Ok(bundle.chain[0].name().to_owned());
        }
        let of = |kind| bundle.lookup_with_locale(&format!("calendar/{kind}/monthNames"));
        let found = of(self.cal_kind.as_str()).or_else(|| of("gregorian"));
        Ok(found.map_or("root", |(name, _)| name).to_owned())
    }

    /// `ucal_getType()`.
    pub fn cal_type(&self) -> Res<String> {
        Ok(self.cal_kind.clone())
    }

    /// `getRelatedYear()`.
    pub(crate) fn related_year(&self) -> Res<i32> {
        Ok(self.system.related_year(self.get(EXTENDED_YEAR)?))
    }

    /// `setRelatedYear()`.
    pub(crate) fn set_related_year(&mut self, year: i32) {
        self.set(EXTENDED_YEAR, self.system.extended_year_from_related(year));
    }

    /// `Calendar::getTemporalMonthCode()`.
    pub fn temporal_month_code(&self) -> Res<String> {
        let month = self.get(MONTH)?;
        Ok(match self.system {
            System::Hebrew if month == 5 => "M05L".to_owned(),
            System::Hebrew if month > 5 => format!("M{month:02}"),
            _ if self.get(IS_LEAP_MONTH)? != 0 => format!("M{:02}L", month + 1),
            _ => format!("M{:02}", month + 1),
        })
    }

    /// Whether the day is one of the Julian calendar.
    pub(crate) fn is_julian(&self) -> Res<bool> {
        let day = i64::from(self.get(JULIAN_DAY)?) - UNIX_EPOCH_JDN;
        Ok(self.system.is_gregorian() && day < self.cutover.day)
    }

    /// Whether the year of a Hebrew calendar has Adar I.
    pub(crate) fn is_leap_hebrew_year(&self) -> Res<bool> {
        Ok(self.system.months_in_year(self.get(EXTENDED_YEAR)?) == 13)
    }

    /// Whether the calendar is a `GregorianCalendar`.
    pub fn is_gregorian(&self) -> bool {
        matches!(self.cal_kind.as_str(), "gregorian" | "iso8601")
    }

    /// `ucal_getDayOfWeekType()`: no region's weekend starts or ends within
    /// a day.
    pub fn day_of_week_type(&self, dow: i32) -> Res<i32> {
        if !(1..=7).contains(&dow) {
            return Err(ILLEGAL);
        }
        let (onset, cease) = self.weekend;
        let is_weekend = if onset <= cease {
            (onset..=cease).contains(&dow)
        } else {
            dow >= onset || dow <= cease
        };
        Ok(i32::from(is_weekend))
    }

    /// `ucal_getWeekendTransition()`.
    pub fn weekend_transition(&self, dow: i32) -> Res<i32> {
        if dow == self.weekend.0 {
            Ok(0)
        } else if dow == self.weekend.1 {
            Ok(86_400_000)
        } else {
            Err(ILLEGAL)
        }
    }

    /// `ucal_isWeekend()`.
    pub fn is_weekend(&self, date: f64) -> Res<bool> {
        Ok(self.day_of_week_type(self.at_time(date).get(DAY_OF_WEEK)?)? != 0)
    }

    /// `ucal_getFieldDifference()`.
    pub fn field_difference(&mut self, target: f64, field: i32) -> Res<i32> {
        if !(0..24).contains(&field) {
            return Err(ILLEGAL);
        }
        let start = self.millis()?;
        let result = self.with(|s| self.difference(s, start, target, field))?;
        self.with(|s| {
            Self::set_time(s, start);
            self.add_field(s, field, result)
        })?;
        Ok(result)
    }

    /// The largest amount that adds up to no more than `target`, by doubling
    /// it and then by halves.
    fn difference(&self, s: &mut State, start: f64, target: f64, field: i32) -> Res<i32> {
        let mut added = |amount| {
            Self::set_time(s, start);
            self.add_field(s, field, amount)?;
            self.update_time(s)?;
            Ok::<f64, UErrorCode>(s.time)
        };
        #[allow(clippy::float_cmp)]
        if start == target {
            return Ok(0);
        }
        let forward = start < target;
        let beyond = |time: f64| {
            if forward {
                time > target
            } else {
                time < target
            }
        };
        let (mut within, mut past) = (0i32, if forward { 1i32 } else { -1 });
        loop {
            let time = added(past)?;
            #[allow(clippy::float_cmp)]
            if time == target {
                return Ok(past);
            }
            if beyond(time) {
                break;
            }
            within = past;
            past = match past {
                i32::MAX | i32::MIN => return Err(ILLEGAL),
                n if n > i32::MAX / 2 => i32::MAX,
                n => n.wrapping_mul(2),
            };
        }
        while past.abs_diff(within) > 1 {
            let half = within + (past - within) / 2;
            let time = added(half)?;
            #[allow(clippy::float_cmp)]
            if time == target {
                return Ok(half);
            }
            if beyond(time) {
                past = half;
            } else {
                within = half;
            }
        }
        Ok(within)
    }

    /// `ucal_getTimeZoneTransitionDate()`.
    pub fn transition(&self, which: Transition) -> Res<Option<f64>> {
        Ok(self.zone.transition_ms(self.millis()?, which))
    }
}

/// `computeMillisInDay()`.
fn millis_in_day(s: &State) -> f64 {
    let hour_stamp = s.stamp(HOUR).max(s.stamp(AM_PM));
    let hours = if hour_stamp.max(s.stamp(HOUR_OF_DAY)) == UNSET {
        0.0
    } else if hour_stamp <= s.stamp(HOUR_OF_DAY) {
        f64::from(s.value(HOUR_OF_DAY))
    } else {
        f64::from(s.value(HOUR)) + 12.0 * f64::from(s.value(AM_PM))
    };
    let minutes = hours * 60.0 + f64::from(s.value(MINUTE));
    let seconds = minutes * 60.0 + f64::from(s.value(SECOND));
    seconds * 1000.0 + f64::from(s.value(MILLISECOND))
}

/// `recalculateStamp()`: the same order from the lowest numbers.
fn recalculate_stamps(s: &mut State) {
    let mut set: Vec<usize> = (0..COUNT).filter(|&f| s.stamps[f] >= USER_STAMP).collect();
    set.sort_by_key(|&f| s.stamps[f]);
    s.next_stamp = USER_STAMP;
    for f in set {
        s.stamps[f] = s.next_stamp;
        s.next_stamp += 1;
    }
}

#[allow(clippy::cast_possible_truncation)]
fn int(n: i64) -> i32 {
    n as i32
}

/// `ucal_getNow()`: milliseconds since the Unix epoch.
pub fn now() -> f64 {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    d.as_secs_f64() * 1000.0
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// `ucal_getDefaultTimeZone()`.
pub fn default_time_zone() -> Res<Vec<u16>> {
    Ok(utf16(ZoneSpec::host().id()))
}

/// `ucal_getDSTSavings()`.
pub fn dst_savings(id: &[u16]) -> Res<i32> {
    Ok(ZoneSpec::create(&ustr::from_u16(id)?).dst_savings_ms(now()))
}

/// `ucal_getCanonicalTimeZoneID()`: the canonical ID and whether it is a
/// system zone.
pub fn canonical_id(id: &[u16]) -> Res<(Vec<u16>, bool)> {
    let id = ustr::from_u16(id)?;
    if id == "Etc/Unknown" {
        return Ok((utf16(&id), false));
    }
    if let Some(zone) = zones::find(&id) {
        return Ok((utf16(zone.canonical), true));
    }
    let custom = zones::parse_custom_id(&id).ok_or(ILLEGAL)?;
    Ok((utf16(&zones::custom_id(custom)), false))
}

/// `ucal_getIanaTimeZoneID()`.
pub fn iana_id(id: &[u16]) -> Res<Vec<u16>> {
    let id = ustr::from_u16(id)?;
    let zone = zones::find(&id).filter(|z| z.id != "Etc/Unknown");
    zone.map(|z| utf16(z.iana)).ok_or(ILLEGAL)
}

/// `TimeZone::countEquivalentIDs()` and `getEquivalentID()`: the zones with
/// the rules of one.
pub fn equivalent_ids(id: &[u16]) -> Vec<&'static str> {
    let id = ustr::from_u16(id).unwrap_or_default();
    zones::find(&id).map_or_else(Vec::new, zones::SystemZone::equivalents)
}

/// `TimeZone::getRegion()`.
pub fn region(id: &[u16]) -> Option<String> {
    let id = ustr::from_u16(id).ok()?;
    zones::find(&id).map(|z| z.region.to_owned())
}

/// `ucal_getWindowsTimeZoneID()`: empty when there is none.
pub fn windows_id(id: &[u16]) -> Res<Vec<u16>> {
    let id = ustr::from_u16(id)?;
    Ok(zones::find(&id).map_or_else(Vec::new, |z| utf16(z.windows)))
}

/// `ucal_getTimeZoneIDForWindowsID()`: empty when there is none.
pub fn id_for_windows_id(winid: &[u16], region: Option<&str>) -> Res<Vec<u16>> {
    let name = ustr::from_u16(winid)?;
    Ok(zones::for_windows(&name, region).map_or_else(Vec::new, utf16))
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
pub fn tz_data_version() -> Res<String> {
    Ok(zones::version().to_owned())
}

/// `ucal_openTimeZones()`.
pub fn all_time_zones() -> Res<Vec<String>> {
    time_zone_id_enumeration(0, None, None)
}

/// `ucal_openCountryTimeZones()`.
pub fn country_time_zones(country: &str) -> Res<Vec<String>> {
    time_zone_id_enumeration(0, Some(country), None)
}

/// `ucal_openTimeZoneIDEnumeration()`: of any zone (0), of the canonical ones
/// (1), or of those in a region (2).
pub fn time_zone_id_enumeration(
    zone_type: i32,
    region: Option<&str>,
    raw_offset: Option<i32>,
) -> Res<Vec<String>> {
    let now = now();
    let ids = zones::all()
        .iter()
        .filter(|z| z.id != "Etc/Unknown")
        .filter(|z| zone_type == 0 || z.canonical == z.id)
        .filter(|z| zone_type != 2 || z.region != "001")
        .filter(|z| region.is_none_or(|r| z.region.eq_ignore_ascii_case(r)))
        .filter(|&z| raw_offset.is_none_or(|o| ZoneSpec::System(z).offset_at_ms(now).0 == o));
    Ok(ids.map(|z| z.id.to_owned()).collect())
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
