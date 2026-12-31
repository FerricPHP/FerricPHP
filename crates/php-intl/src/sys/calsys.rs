// Derived from ICU 74.2 icu4c/source/i18n: buddhcal.cpp, cecal.cpp,
// chnsecal.cpp, coptccal.cpp, dangical.cpp, ethpccal.cpp, gregocal.cpp,
// hebrwcal.cpp, indiancal.cpp, islamcal.cpp, japancal.cpp, persncal.cpp and
// taiwncal.cpp (the limits, eras and numbering of years and months)
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! The calendar systems behind [`super::ucal::Calendar`]: which year, month
//! and day a day is, and where months start, by ICU4X's `icu_calendar`,
//! with the numbers ICU has for years, eras and months.

#![allow(
    clippy::items_after_statements,
    clippy::match_same_arms,
    clippy::struct_field_names,
    clippy::too_many_lines,
    clippy::unused_self
)]

use std::sync::LazyLock;

use calendrical_calculations::chinese_based::{month_structure_for_year, ChineseBased, YearBounds};
use icu_calendar::options::{DateFromFieldsOptions, Overflow};
use icu_calendar::types::{DateFields, Month, RataDie};
use icu_calendar::{AnyCalendar, AnyCalendarKind, Date};

use super::ucal::{islamic_astro, islamic_astro_month_start, UNIX_EPOCH_RD};
use crate::locdisp::resbund::Node;

/// A calendar type of ICU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum System {
    /// `gregorian` and `iso8601`.
    Gregorian,
    Buddhist,
    Roc,
    Japanese,
    Hebrew,
    Chinese,
    Dangi,
    Indian,
    Persian,
    Coptic,
    Ethiopic,
    EthiopicAmeteAlem,
    /// `islamic` and `islamic-rgsa`: by the astronomical new moon.
    Islamic,
    IslamicCivil,
    IslamicTbla,
    IslamicUmalqura,
}

/// What a day is in a calendar, as ICU's `handleComputeFields()` numbers it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Day {
    pub era: i32,
    pub year: i32,
    pub extended_year: i32,
    /// From 0; Adar I of the Hebrew calendar has its number in every year.
    pub month: i32,
    /// From 0.
    pub ordinal_month: i32,
    pub leap_month: bool,
    pub day: i32,
    pub day_of_year: i32,
}

/// `UCAL_LIMIT_MINIMUM` … `UCAL_LIMIT_MAXIMUM`, the columns of the tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Limit {
    Minimum,
    GreatestMinimum,
    LeastMaximum,
    Maximum,
}

/// Where the Gregorian calendar takes over from the Julian one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cutover {
    pub day: i64,
    pub year: i32,
}

/// Where the Chinese calendar and the Korean one watch the moon in ICU.
#[derive(Debug)]
struct China;
#[derive(Debug)]
struct Korea;

/// A Gregorian year's first day.
const fn new_year(year: i64) -> RataDie {
    let y = year - 1;
    RataDie::new(365 * y + y / 4 - y / 100 + y / 400 + 1)
}

impl ChineseBased for China {
    fn utc_offset(_: RataDie) -> f64 {
        8.0 / 24.0
    }
    const EPOCH: RataDie = RataDie::new(-963_099);
    const DEBUG_NAME: &'static str = "chinese";
}

impl ChineseBased for Korea {
    fn utc_offset(day: RataDie) -> f64 {
        const Y1897: RataDie = new_year(1897);
        const Y1898: RataDie = new_year(1898);
        const Y1912: RataDie = new_year(1912);
        if (Y1897..Y1898).contains(&day) {
            7.0 / 24.0
        } else if day < Y1912 {
            8.0 / 24.0
        } else {
            9.0 / 24.0
        }
    }
    const EPOCH: RataDie = RataDie::new(-852_065);
    const DEBUG_NAME: &'static str = "dangi";
}

/// A month of a year of the Chinese calendar or the Korean one.
struct Moon {
    /// The Gregorian year that the year starts in.
    year: i32,
    first_of_year: RataDie,
    first: RataDie,
    length: i32,
    /// From 0.
    ordinal: i32,
    /// From 0; that of the month before it, if it is a leap month.
    number: i32,
    leap: bool,
}

/// The months of the year that `day` is in.
fn moons<C: ChineseBased>(day: RataDie) -> Vec<Moon> {
    let bounds = YearBounds::compute::<C>(day);
    let (long, leap) = month_structure_for_year::<C>(bounds.new_year, bounds.next_new_year);
    let year = Date::from_rata_die(
        bounds.new_year,
        AnyCalendar::new(AnyCalendarKind::Gregorian),
    );
    let year = year.year().extended_year();
    let leap = leap.map(i32::from);
    let mut first = bounds.new_year;
    let mut months = Vec::with_capacity(13);
    for (ordinal, long) in (0..).zip(long) {
        if first >= bounds.next_new_year {
            break;
        }
        let length = 29 + i32::from(long);
        let after_leap = leap.is_some_and(|leap| ordinal + 1 >= leap);
        months.push(Moon {
            year,
            first_of_year: bounds.new_year,
            first,
            length,
            ordinal,
            number: ordinal - i32::from(after_leap),
            leap: leap == Some(ordinal + 1),
        });
        first += i64::from(length);
    }
    months
}

/// The first day of each era of the Japanese calendar.
static ERAS: LazyLock<Vec<(i32, i32, i32)>> = LazyLock::new(|| {
    let data = crate::locdisp::cal().root("supplementalData");
    let Some(Node::Array(eras)) = data.item_by_key("eras") else {
        return Vec::new();
    };
    let start = |era| {
        let Node::Str(date) = era else { return None };
        let mut parts = date.split(' ').map_while(|p| p.parse().ok());
        Some((parts.next()?, parts.next()?, parts.next()?))
    };
    eras.iter().filter_map(start).collect()
});

fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// `n / 12` and the rest, to leave a month in its year.
fn split_month(year: i32, month: i32) -> (i32, i32) {
    (
        year.saturating_add(month.div_euclid(12)),
        month.rem_euclid(12),
    )
}

/// The day of the epoch of a date of the Julian calendar, `month` from 0.
fn julian_day(year: i32, month: i32) -> i64 {
    let y = i64::from(year) - 1;
    // Its 1 January of the year 1 is 719164 days before 1970.
    let before = 365 * y + y.div_euclid(4) - 719_164;
    before + i64::from(first_of_month(month, year % 4 == 0))
}

/// How many days of the year are before `month`.
fn first_of_month(month: i32, leap: bool) -> i32 {
    const DAYS: [i32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    DAYS[usize::try_from(month).unwrap_or(0).min(11)] + i32::from(leap && month > 1)
}

impl System {
    pub fn of(kind: &str) -> Self {
        match kind {
            "buddhist" => Self::Buddhist,
            "roc" => Self::Roc,
            "japanese" => Self::Japanese,
            "hebrew" => Self::Hebrew,
            "chinese" => Self::Chinese,
            "dangi" => Self::Dangi,
            "indian" => Self::Indian,
            "persian" => Self::Persian,
            "coptic" => Self::Coptic,
            "ethiopic" => Self::Ethiopic,
            "ethiopic-amete-alem" => Self::EthiopicAmeteAlem,
            "islamic" | "islamic-rgsa" => Self::Islamic,
            "islamic-civil" => Self::IslamicCivil,
            "islamic-tbla" => Self::IslamicTbla,
            "islamic-umalqura" => Self::IslamicUmalqura,
            _ => Self::Gregorian,
        }
    }

    /// Those that number the days of the Gregorian calendar, and before the
    /// cutover those of the Julian one.
    pub fn is_gregorian(self) -> bool {
        matches!(
            self,
            Self::Gregorian | Self::Buddhist | Self::Roc | Self::Japanese
        )
    }

    pub fn is_chinese(self) -> bool {
        matches!(self, Self::Chinese | Self::Dangi)
    }

    /// ICU4X's calendar with the same days.
    fn icu4x(self) -> AnyCalendar {
        AnyCalendar::new(match self {
            Self::Gregorian | Self::Buddhist | Self::Roc | Self::Japanese => {
                AnyCalendarKind::Gregorian
            }
            Self::Hebrew => AnyCalendarKind::Hebrew,
            Self::Chinese => AnyCalendarKind::Chinese,
            Self::Dangi => AnyCalendarKind::Dangi,
            Self::Indian => AnyCalendarKind::Indian,
            Self::Persian => AnyCalendarKind::Persian,
            Self::Coptic => AnyCalendarKind::Coptic,
            Self::Ethiopic | Self::EthiopicAmeteAlem => AnyCalendarKind::Ethiopian,
            Self::Islamic | Self::IslamicCivil => AnyCalendarKind::HijriTabularTypeIIFriday,
            Self::IslamicTbla => AnyCalendarKind::HijriTabularTypeIIThursday,
            Self::IslamicUmalqura => AnyCalendarKind::HijriUmmAlQura,
        })
    }

    /// The months of the year `day` is in, if ICU4X has no table of it.
    fn moons(self, day: RataDie) -> Option<Vec<Moon>> {
        // That of China starts with 1900, that of Korea with 1912.
        let first = new_year(if self == Self::Chinese { 1901 } else { 1913 });
        let tables = first..new_year(2100);
        // Astronomy is not to be relied on ten thousand years from now.
        const NEAR: std::ops::Range<RataDie> = RataDie::new(-3_600_000)..RataDie::new(3_600_000);
        if !self.is_chinese() || tables.contains(&day) || !NEAR.contains(&day) {
            return None;
        }
        Some(if self == Self::Chinese {
            moons::<China>(day)
        } else {
            moons::<Korea>(day)
        })
    }

    /// The month of a year that starts in the Gregorian year `year`.
    fn moon(self, year: i32, month: i32, leap: bool) -> Option<Moon> {
        // Every year has 1 July in it.
        let july = php_date::time::epoch_days_from_ymd(i64::from(year), 7, 1);
        let mut months = self.moons(RataDie::new(july + UNIX_EPOCH_RD))?;
        let is = |m: &Moon, leap| m.number == month && m.leap == leap;
        let i = months.iter().position(|m| is(m, leap));
        // A leap month that the year does not have is the month after.
        let i = i.or_else(|| Some(months.iter().position(|m| is(m, false))? + 1))?;
        (i < months.len()).then(|| months.swap_remove(i))
    }

    /// What ICU's `UCAL_EXTENDED_YEAR` has over ICU4X's.
    fn year_difference(self) -> i32 {
        match self {
            Self::Chinese => 2637,
            Self::Dangi => 2333,
            _ => 0,
        }
    }

    /// `handleComputeFields()` of a day of the Unix epoch, at a time in it.
    pub fn day(self, epoch_day: i64, utc_ms: f64, cutover: Cutover) -> Day {
        let rata_die = RataDie::new(epoch_day + UNIX_EPOCH_RD);
        let moons = self.moons(rata_die).unwrap_or_default();
        let moon = moons.iter().rfind(|m| m.first <= rata_die);
        let mut d = if self.is_gregorian() {
            gregorian(epoch_day, cutover)
        } else if let Some(moon) = moon {
            let day = i32::try_from(rata_die - moon.first).unwrap_or(0) + 1;
            let year = moon.year + self.year_difference();
            Day {
                ordinal_month: moon.ordinal,
                leap_month: moon.leap,
                ..plain(year, moon.number, day, rata_die - moon.first_of_year + 1)
            }
        } else if self == Self::Islamic {
            let (year, month, day) = islamic_astro(epoch_day, utc_ms);
            let start = islamic_astro_month_start(year, 0);
            plain(year, month, day, epoch_day - start + 1)
        } else {
            let date = Date::from_rata_die(rata_die, self.icu4x());
            let month = date.month();
            let ordinal = i32::from(month.ordinal) - 1;
            let year = date.year().extended_year() + self.year_difference();
            let doy = i64::from(date.day_of_year().0);
            let mut d = plain(year, ordinal, i32::from(date.day_of_month().0), doy);
            if self.is_chinese() {
                d.month = i32::from(month.number()) - 1;
                d.leap_month = month.to_input().is_leap();
            } else if self == Self::Hebrew && ordinal > 4 && !self.is_leap_hebrew(year) {
                d.month += 1;
            }
            d
        };
        let year = d.extended_year;
        (d.era, d.year) = match self {
            Self::Gregorian | Self::Coptic if year < 1 => (0, 1 - year),
            Self::Gregorian | Self::Coptic => (1, year),
            Self::Buddhist => (0, year + 543),
            Self::Roc if year <= 1911 => (0, 1912 - year),
            Self::Roc => (1, year - 1911),
            Self::Japanese => {
                let date = (year, d.month + 1, d.day);
                let era = ERAS.partition_point(|&start| start <= date).max(1) - 1;
                let start = ERAS.get(era).map_or(year, |e| e.0);
                (i32::try_from(era).unwrap_or(0), year - start + 1)
            }
            Self::Chinese | Self::Dangi => {
                // The sixty-year cycle is counted from the Chinese epoch.
                let cycles = year - self.year_difference() + 2637 - 1;
                (cycles.div_euclid(60) + 1, cycles.rem_euclid(60) + 1)
            }
            Self::Ethiopic if year > 0 => (1, year),
            Self::Ethiopic | Self::EthiopicAmeteAlem => (0, year + 5500),
            _ => (0, year),
        };
        d
    }

    fn is_leap_hebrew(self, year: i32) -> bool {
        (year.wrapping_mul(12).wrapping_add(17)).rem_euclid(19) >= 12
    }

    /// The numbers of the months of a year: `HebrewCalendar::monthsInYear()`.
    pub fn months_in_year(self, year: i32) -> i32 {
        match self {
            Self::Hebrew if self.is_leap_hebrew(year) => 13,
            Self::Hebrew => 12,
            Self::Coptic | Self::Ethiopic | Self::EthiopicAmeteAlem => 13,
            _ => 12,
        }
    }

    /// The year and month that a month past the end of a year is.
    fn normal_month(self, mut year: i32, mut month: i32) -> (i32, i32) {
        match self {
            Self::Hebrew => {
                while month < 0 {
                    year -= 1;
                    month += self.months_in_year(year);
                }
                while month > 12 {
                    month -= self.months_in_year(year);
                    year += 1;
                }
                (year, month)
            }
            Self::Coptic | Self::Ethiopic | Self::EthiopicAmeteAlem => {
                (year + month.div_euclid(13), month.rem_euclid(13))
            }
            _ => split_month(year, month),
        }
    }

    /// The first of a month that is not Gregorian.
    fn first(self, year: i32, month: i32, leap: bool) -> Option<Date<AnyCalendar>> {
        let (year, month) = self.normal_month(year, month);
        let number = u8::try_from(month + 1).ok()?;
        let mut fields = DateFields::default();
        fields.extended_year = Some(year - self.year_difference());
        fields.day = Some(1);
        match self {
            Self::Chinese | Self::Dangi if leap => fields.month = Some(Month::leap(number)),
            Self::Chinese | Self::Dangi => fields.month = Some(Month::new(number)),
            Self::Hebrew if month > 5 || month == 5 && !self.is_leap_hebrew(year) => {
                fields.month = Some(Month::new(u8::try_from(month.max(6)).ok()?));
            }
            Self::Hebrew if month == 5 => fields.month = Some(Month::leap(5)),
            _ => fields.ordinal_month = Some(number),
        }
        let mut options = DateFromFieldsOptions::default();
        options.overflow = Some(Overflow::Constrain);
        Date::try_from_fields(fields, options, self.icu4x()).ok()
    }

    /// `handleComputeMonthStart()`: the day of the epoch of the first of a
    /// month, and whether it is one of the Gregorian calendar, which `other`
    /// turns into the opposite.
    pub fn month_start(
        self,
        year: i32,
        month: i32,
        leap: bool,
        cutover: Cutover,
        other: bool,
    ) -> (i64, bool) {
        if self.is_gregorian() {
            let (year, month) = split_month(year, month);
            let gregorian = (year >= cutover.year) != other;
            let start = if gregorian {
                php_date::time::epoch_days_from_ymd(i64::from(year), i64::from(month) + 1, 1)
            } else {
                julian_day(year, month)
            };
            return (start, gregorian);
        }
        if self == Self::Islamic {
            let (year, month) = split_month(year, month);
            return (islamic_astro_month_start(year, month), true);
        }
        let related = split_month(year - self.year_difference(), month);
        if let Some(moon) = self.moon(related.0, related.1, leap) {
            return (moon.first.to_i64_date() - UNIX_EPOCH_RD, true);
        }
        let start = match self.first(year, month, leap) {
            Some(date) => date.to_rata_die().to_i64_date() - UNIX_EPOCH_RD,
            // Beyond ICU4X's years: as far away as so many of them are.
            None => i64::from(year) * 365,
        };
        (start, true)
    }

    /// `handleGetMonthLength()`.
    pub fn month_length(self, year: i32, month: i32, leap: bool, cutover: Cutover) -> i32 {
        if self.is_gregorian() {
            let (year, month) = split_month(year, month);
            return match month {
                1 => 28 + i32::from(gregorian_leap(year, cutover)),
                3 | 5 | 8 | 10 => 30,
                _ => 31,
            };
        }
        let related = split_month(year - self.year_difference(), month);
        if let Some(moon) = self.moon(related.0, related.1, leap) {
            return moon.length;
        }
        if self != Self::Islamic {
            return self
                .first(year, month, leap)
                .map_or(30, |date| i32::from(date.days_in_month()));
        }
        let start = |month| self.month_start(year, month, false, cutover, false).0;
        i32::try_from(start(month + 1) - start(month)).unwrap_or(30)
    }

    /// `handleGetYearLength()`.
    pub fn year_length(self, year: i32, cutover: Cutover) -> i32 {
        if self.is_gregorian() {
            return 365 + i32::from(gregorian_leap(year, cutover));
        }
        let start = |year| self.month_start(year, 0, false, cutover, false).0;
        i32::try_from(start(year + 1) - start(year)).unwrap_or(365)
    }

    /// `inTemporalLeapYear()`.
    pub fn is_leap_year(self, year: i32, cutover: Cutover) -> bool {
        let days = self.year_length(year, cutover);
        match self {
            Self::Hebrew => self.is_leap_hebrew(year),
            Self::Chinese | Self::Dangi => days > 360,
            Self::Islamic | Self::IslamicCivil | Self::IslamicTbla | Self::IslamicUmalqura => {
                days == 355
            }
            _ => days == 366,
        }
    }

    /// The first day of an era of the Japanese calendar, or of the one now.
    pub fn era_start(self, era: Option<i32>) -> (i32, i32, i32) {
        let era = era.and_then(|e| usize::try_from(e).ok());
        let era = era.unwrap_or(usize::MAX).min(ERAS.len().max(1) - 1);
        ERAS.get(era).copied().unwrap_or((1, 1, 1))
    }

    /// The number of the current era of the Japanese calendar.
    pub fn last_era(self) -> i32 {
        i32::try_from(ERAS.len()).unwrap_or(1) - 1
    }

    /// `getRelatedYear()`: the Gregorian year an extended year starts in.
    pub fn related_year(self, year: i32) -> i32 {
        match self {
            Self::Chinese | Self::Dangi => year - self.year_difference(),
            Self::Hebrew => year - 3760,
            Self::Coptic => year + 284,
            Self::Ethiopic => year + 8,
            Self::EthiopicAmeteAlem => year - 5492,
            Self::Indian => year + 79,
            Self::Persian => year + 622,
            Self::Islamic | Self::IslamicCivil | Self::IslamicTbla | Self::IslamicUmalqura => {
                // 65 Gregorian years are 67 Islamic ones.
                let (cycle, late) = if year >= 1397 {
                    ((year - 1397) / 67, (year - 1397) % 67 >= 33)
                } else {
                    ((year - 1396) / 67 - 1, (1396 - year) % 67 <= 33)
                };
                year + 579 - (2 * cycle + i32::from(late))
            }
            _ => year,
        }
    }

    /// The extended year [`Self::related_year`] is of.
    pub fn extended_year_from_related(self, related: i32) -> i32 {
        match self {
            Self::Islamic | Self::IslamicCivil | Self::IslamicTbla | Self::IslamicUmalqura => {
                let (cycle, late) = if related >= 1977 {
                    ((related - 1977) / 65, (related - 1977) % 65 >= 32)
                } else {
                    ((related - 1976) / 65 - 1, (1976 - related) % 65 <= 32)
                };
                related - 579 + 2 * cycle + i32::from(late)
            }
            // The years are as long as Gregorian ones.
            _ => related - self.related_year(0),
        }
    }

    /// `handleGetLimit()`, for the fields that depend on the calendar.
    pub fn limit(self, field: i32, limit: Limit) -> i32 {
        const YEARS: [i32; 4] = [-5_000_000, -5_000_000, 5_000_000, 5_000_000];
        const FROM_1: [i32; 4] = [1, 1, 5_000_000, 5_000_000];
        // The era, the year, the month, the ordinal month.
        let (era, year, month, ordinal) = match self {
            Self::Buddhist => (
                [0; 4],
                [1, 1, 140_742, 144_683],
                [0, 0, 11, 11],
                [0, 0, 11, 11],
            ),
            Self::Gregorian | Self::Roc => (
                [0, 0, 1, 1],
                [1, 1, 140_742, 144_683],
                [0, 0, 11, 11],
                [0, 0, 11, 11],
            ),
            Self::Japanese => (
                [0, 0, self.last_era(), self.last_era()],
                [1, 1, 1, 144_683 - self.era_start(None).0],
                [0, 0, 11, 11],
                [0, 0, 11, 11],
            ),
            Self::Coptic | Self::Ethiopic => ([0, 0, 1, 1], FROM_1, [0, 0, 12, 12], [0, 0, 12, 12]),
            Self::EthiopicAmeteAlem => ([0; 4], FROM_1, [0, 0, 12, 12], [0, 0, 12, 12]),
            Self::Hebrew => ([0; 4], YEARS, [0, 0, 12, 12], [0, 0, 11, 12]),
            Self::Chinese | Self::Dangi => (
                [1, 1, 83_333, 83_333],
                [1, 1, 60, 60],
                [0, 0, 11, 11],
                [0, 0, 11, 12],
            ),
            Self::Indian | Self::Persian => ([0; 4], YEARS, [0, 0, 11, 11], [0, 0, 11, 11]),
            Self::Islamic | Self::IslamicCivil | Self::IslamicTbla | Self::IslamicUmalqura => {
                ([0; 4], FROM_1, [0, 0, 11, 11], [0, 0, 11, 11])
            }
        };
        // The weeks and days of a year, the days of a month and the weeks of
        // a weekday in it.
        let (weeks, days, month_days, in_month) = match self {
            Self::Hebrew => (
                [1, 1, 51, 56],
                [1, 1, 353, 385],
                [1, 1, 29, 30],
                [-1, -1, 5, 5],
            ),
            Self::Chinese | Self::Dangi => (
                [1, 1, 50, 55],
                [1, 1, 353, 385],
                [1, 1, 29, 30],
                [-1, -1, 5, 5],
            ),
            Self::Islamic | Self::IslamicCivil | Self::IslamicTbla | Self::IslamicUmalqura => (
                [1, 1, 50, 51],
                [1, 1, 354, 355],
                [1, 1, 29, 31],
                [-1, -1, 5, 5],
            ),
            Self::Indian => (
                [1, 1, 52, 53],
                [1, 1, 365, 366],
                [1, 1, 30, 31],
                [-1, -1, 5, 5],
            ),
            Self::Persian => (
                [1, 1, 52, 53],
                [1, 1, 365, 366],
                [1, 1, 29, 31],
                [1, 1, 5, 5],
            ),
            Self::Coptic | Self::Ethiopic | Self::EthiopicAmeteAlem => (
                [1, 1, 52, 53],
                [1, 1, 365, 366],
                [1, 1, 5, 30],
                [-1, -1, 1, 5],
            ),
            _ => (
                [1, 1, 52, 53],
                [1, 1, 365, 366],
                [1, 1, 28, 31],
                [-1, -1, 4, 5],
            ),
        };
        let extended = match self {
            _ if self.is_gregorian() => [-140_742, -140_742, 140_742, 144_683],
            Self::Islamic | Self::IslamicCivil | Self::IslamicTbla | Self::IslamicUmalqura => {
                FROM_1
            }
            _ => YEARS,
        };
        let row = match field {
            0 => era,
            1 => year,
            2 => month,
            3 => weeks,
            5 => month_days,
            6 => days,
            8 => in_month,
            17 | 19 => extended,
            _ => ordinal,
        };
        row[match limit {
            Limit::Minimum => 0,
            Limit::GreatestMinimum => 1,
            Limit::LeastMaximum => 2,
            Limit::Maximum => 3,
        }]
    }
}

/// `GregorianCalendar::isLeapYear()`.
pub(crate) fn gregorian_leap(year: i32, cutover: Cutover) -> bool {
    if year >= cutover.year {
        is_leap(year)
    } else {
        year % 4 == 0
    }
}

/// `Grego::gregorianShift()`: how far apart the calendars are in a year.
pub(crate) fn shift(year: i32) -> i32 {
    let y = year - 1;
    y.div_euclid(400) - y.div_euclid(100) + 2
}

fn plain(year: i32, month: i32, day: i32, day_of_year: i64) -> Day {
    Day {
        era: 0,
        year,
        extended_year: year,
        month,
        ordinal_month: month,
        leap_month: false,
        day,
        day_of_year: i32::try_from(day_of_year).unwrap_or(1),
    }
}

/// `GregorianCalendar::handleComputeFields()`, without the era.
fn gregorian(epoch_day: i64, cutover: Cutover) -> Day {
    #[allow(clippy::cast_possible_truncation)]
    let int = |n: i64| n as i32;
    if epoch_day < cutover.day {
        // Days since the 1 January of the year 1 of the Julian calendar.
        let days = epoch_day + 719_164;
        let year = int((4 * days + 1464).div_euclid(1461));
        let day_of_year = int(epoch_day - julian_day(year, 0));
        let leap = year % 4 == 0;
        let month = (0..12).rfind(|&m| first_of_month(m, leap) <= day_of_year);
        let month = month.unwrap_or(0);
        let day = day_of_year - first_of_month(month, leap) + 1;
        return plain(year, month, day, i64::from(day_of_year) + 1);
    }
    let (year, month, day) = php_date::time::date_from_epoch_days(epoch_day);
    let (year, month, day) = (int(year), int(month) - 1, int(day));
    let mut day_of_year = first_of_month(month, is_leap(year)) + day;
    if year == cutover.year {
        day_of_year += shift(year);
    }
    plain(year, month, day, i64::from(day_of_year))
}
