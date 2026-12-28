// Derived from libexslt (libxslt 1.1.45) date.c, through libxml-rs 0.1.0-alpha.60 src/exslt/dates/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved. Authors: Charlie Bozeman <cbozeman@HiWAAY.net>, Thomas Broyer <tbroyer@ltgt.net>
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! The `date:` functions of libexslt: the XML Schema dates and durations
//! of date.c and the arithmetic on them. A year of 0 or less is one before
//! the common era, less one: -0001 is held as 0.

use super::stack::{arity, node_set};
use super::{register, ExsltFunction};
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::{node_string_value, string_to_number, XPathValue};

/// `exsltDateType`: which parts a date has, as bits. The order counts:
/// everything from `GYEAR` on has a year.
type Kind = u32;
const TIME: Kind = 1;
const GDAY: Kind = 2;
const GMONTH: Kind = 4;
const GMONTHDAY: Kind = GMONTH | GDAY;
const GYEAR: Kind = 8;
const GYEARMONTH: Kind = GYEAR | GMONTH;
const DATE: Kind = GYEAR | GMONTH | GDAY;
const DATETIME: Kind = DATE | TIME;

const SECS_PER_MIN: i64 = 60;
const SECS_PER_HOUR: i64 = 3600;
const SECS_PER_DAY: i64 = 86400;
const DAY_SECONDS: f64 = 86400.0;
const DAYS_PER_EPOCH: i64 = 400 * 365 + 100 - 4 + 1;
const YEARS_PER_EPOCH: i64 = 400;
const YEAR_MAX: i64 = i64::MAX;
const YEAR_MIN: i64 = -i64::MAX + 1;

/// `exsltDateVal`.
#[derive(Clone, Copy)]
struct Date {
    kind: Kind,
    year: i64,
    mon: i64,
    day: i64,
    hour: i64,
    min: i64,
    sec: f64,
    /// Whether the text had a `Z` (an offset doesn't set it).
    tz_flag: bool,
    /// The zone's offset in minutes.
    tzo: i64,
}

/// `exsltDateDurVal`: `sec` is less than a day and never negative.
#[derive(Clone, Copy, Default)]
struct Duration {
    mon: i64,
    day: i64,
    sec: f64,
}

/// `IS_LEAP`.
fn is_leap(year: i64) -> bool {
    year & 3 == 0 && (year % 25 != 0 || year & 15 == 0)
}

/// `MAX_DAYINMONTH`.
fn days_in_month(year: i64, mon: i64) -> i64 {
    match mon {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `DAY_IN_YEAR`.
fn day_in_year(day: i64, mon: i64, year: i64) -> i64 {
    (1..mon).map(|m| days_in_month(year, m)).sum::<i64>() + day
}

/// What is left of the text a date is parsed from; it reads NULs behind
/// its end.
#[derive(Clone, Copy)]
struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn at(&self, i: usize) -> u8 {
        self.0.get(i).copied().unwrap_or(0)
    }

    fn cur(&self) -> u8 {
        self.at(0)
    }

    fn skip(&mut self, n: usize) {
        self.0 = self.0.get(n..).unwrap_or(&[]);
    }

    /// The value of the digit under the cursor.
    fn digit(&self) -> Option<i64> {
        let c = self.cur();
        c.is_ascii_digit().then(|| i64::from(c - b'0'))
    }

    /// `PARSE_2_DIGITS` for a number from `min` to `max`.
    fn two_digits(&mut self, min: i64, max: i64) -> Option<i64> {
        let (a, b) = (self.at(0), self.at(1));
        if !a.is_ascii_digit() || !b.is_ascii_digit() {
            return None;
        }
        self.skip(2);
        let val = i64::from(a - b'0') * 10 + i64::from(b - b'0');
        (min..=max).contains(&val).then_some(val)
    }

    fn expect(&mut self, c: u8) -> Option<()> {
        (self.cur() == c).then(|| self.skip(1))
    }
}

impl Date {
    /// `exsltDateCreateDate`.
    fn new(kind: Kind) -> Self {
        Date {
            kind,
            year: 0,
            mon: 1,
            day: 1,
            hour: 0,
            min: 0,
            sec: 0.0,
            tz_flag: false,
            tzo: 0,
        }
    }

    /// `VALID_DATE`.
    fn valid_date(&self) -> bool {
        (1..=12).contains(&self.mon) && self.day <= days_in_month(self.year, self.mon)
    }

    /// `VALID_TIME`.
    fn valid_time(&self) -> bool {
        self.hour <= 23
            && self.min <= 59
            && (0.0..60.0).contains(&self.sec)
            && (-1439..1440).contains(&self.tzo)
    }

    /// `_exsltDateParseGYear`.
    fn parse_year(&mut self, cur: &mut Cursor) -> Option<()> {
        let negative = cur.cur() == b'-';
        if negative {
            cur.skip(1);
        }
        let first = cur.cur();
        let mut digits = 0;
        while let Some(d) = cur.digit() {
            if self.year >= YEAR_MAX / 10 {
                return None;
            }
            self.year = self.year * 10 + d;
            cur.skip(1);
            digits += 1;
        }
        if digits < 4 || (digits > 4 && first == b'0') || self.year == 0 {
            return None;
        }
        if negative {
            self.year = -self.year + 1;
        }
        Some(())
    }

    fn parse_month(&mut self, cur: &mut Cursor) -> Option<()> {
        self.mon = cur.two_digits(1, 12)?;
        Some(())
    }

    fn parse_day(&mut self, cur: &mut Cursor) -> Option<()> {
        self.day = cur.two_digits(1, 31)?;
        Some(())
    }

    /// `_exsltDateParseTime`: the cursor moves only when it is one.
    fn parse_time(&mut self, cur: &mut Cursor) -> Option<()> {
        let mut at = *cur;
        let hour = at.two_digits(0, 23)?;
        at.expect(b':')?;
        self.hour = hour;
        self.min = at.two_digits(0, 59)?;
        at.expect(b':')?;
        self.sec = f64::from(i32::try_from(at.two_digits(0, 99)?).unwrap_or(0));
        if at.cur() == b'.' {
            at.skip(1);
            at.digit()?;
            let mut mult = 1.0;
            while let Some(d) = at.digit() {
                mult /= 10.0;
                self.sec += f64::from(i32::try_from(d).unwrap_or(0)) * mult;
                at.skip(1);
            }
        }
        if !self.valid_time() {
            return None;
        }
        *cur = at;
        Some(())
    }

    /// `_exsltDateParseTimeZone`.
    fn parse_zone(&mut self, cur: &mut Cursor) -> Option<()> {
        match cur.cur() {
            0 => {
                self.tz_flag = false;
                self.tzo = 0;
            }
            b'Z' => {
                self.tz_flag = true;
                self.tzo = 0;
                cur.skip(1);
            }
            sign @ (b'+' | b'-') => {
                cur.skip(1);
                let hours = cur.two_digits(0, 23)?;
                cur.expect(b':')?;
                self.tzo = hours * 60 + cur.two_digits(0, 59)?;
                if sign == b'-' {
                    self.tzo = -self.tzo;
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// `RETURN_TYPE_IF_VALID`: the date ends here, or with a zone. `Some`
    /// ends the parse, with the date or without.
    fn ends(&mut self, cur: &mut Cursor, kind: Kind) -> Option<Option<Date>> {
        if !matches!(cur.cur(), 0 | b'Z' | b'+' | b'-') {
            return None;
        }
        let mut at = *cur;
        self.parse_zone(&mut at)?;
        *cur = at;
        self.kind = kind;
        Some((cur.0.is_empty()).then_some(*self))
    }

    /// `exsltDateParse`.
    fn parse(text: &str) -> Option<Date> {
        // A string ends at its first NUL.
        let text = text.as_bytes().split(|b| *b == 0).next().unwrap_or(&[]);
        let mut dt = Date::new(0);
        let mut cur = Cursor(text);
        if cur.at(0) == b'-' && cur.at(1) == b'-' {
            cur.skip(2);
            if cur.cur() == b'-' {
                cur.skip(1);
                dt.parse_day(&mut cur)?;
                return dt.ends(&mut cur, GDAY)?;
            }
            dt.parse_month(&mut cur)?;
            cur.expect(b'-')?;
            if cur.cur() == b'-' {
                cur.skip(1);
                return dt.ends(&mut cur, GMONTH)?;
            }
            dt.parse_day(&mut cur)?;
            return dt.ends(&mut cur, GMONTHDAY)?;
        }
        if cur.cur().is_ascii_digit() && dt.parse_time(&mut cur).is_some() {
            if let Some(end) = dt.ends(&mut cur, TIME) {
                return end;
            }
        }
        cur = Cursor(text);
        dt.parse_year(&mut cur)?;
        if let Some(end) = dt.ends(&mut cur, GYEAR) {
            return end;
        }
        cur.expect(b'-')?;
        dt.parse_month(&mut cur)?;
        if let Some(end) = dt.ends(&mut cur, GYEARMONTH) {
            return end;
        }
        cur.expect(b'-')?;
        dt.parse_day(&mut cur)?;
        if !dt.valid_date() {
            return None;
        }
        if let Some(end) = dt.ends(&mut cur, DATE) {
            return end;
        }
        cur.expect(b'T')?;
        dt.parse_time(&mut cur)?;
        dt.parse_zone(&mut cur)?;
        if !cur.0.is_empty() || !dt.valid_time() {
            return None;
        }
        dt.kind = DATETIME;
        Some(dt)
    }

    /// `exsltDateCurrent`: the time the system's zone has (not PHP's
    /// `date.timezone`), or `SOURCE_DATE_EPOCH` in UTC.
    fn now() -> Option<Date> {
        // SAFETY: getenv, strtol and the *_r functions on local data; a
        // zeroed tm is a valid one.
        unsafe {
            let mut local: libc::tm = core::mem::zeroed();
            let mut gm: libc::tm = core::mem::zeroed();
            let mut secs: libc::time_t = 0;
            let mut fixed = false;
            let epoch = libc::getenv(c"SOURCE_DATE_EPOCH".as_ptr());
            if !epoch.is_null() {
                *libc::__errno_location() = 0;
                // strtoll: a long has 32 bits in the WebAssembly build, a time_t 64.
                secs = libc::strtoll(epoch, core::ptr::null_mut(), 10);
                fixed = *libc::__errno_location() == 0
                    && !libc::gmtime_r(&raw const secs, &raw mut local).is_null();
            }
            if !fixed {
                secs = libc::time(core::ptr::null_mut());
                if libc::localtime_r(&raw const secs, &raw mut local).is_null() {
                    return None;
                }
            }
            if libc::gmtime_r(&raw const secs, &raw mut gm).is_null() {
                return None;
            }
            let day_seconds = |t: &libc::tm| {
                i64::from(t.tm_hour) * SECS_PER_HOUR
                    + i64::from(t.tm_min) * SECS_PER_MIN
                    + i64::from(t.tm_sec)
            };
            // The two differ by less than a day.
            let ahead = (local.tm_year, local.tm_mon, local.tm_mday)
                .cmp(&(gm.tm_year, gm.tm_mon, gm.tm_mday)) as i64;
            Some(Date {
                kind: DATETIME,
                year: i64::from(local.tm_year) + 1900,
                mon: i64::from(local.tm_mon) + 1,
                day: i64::from(local.tm_mday),
                hour: i64::from(local.tm_hour),
                min: i64::from(local.tm_min),
                sec: f64::from(local.tm_sec),
                tz_flag: false,
                tzo: (day_seconds(&local) - day_seconds(&gm) + ahead * SECS_PER_DAY) / 60,
            })
        }
    }

    /// The date a function is asked about: its argument, or now; `None`
    /// when it isn't of one of `kinds`.
    fn of(text: Option<&str>, kinds: &[Kind]) -> Option<Date> {
        match text {
            None => Date::now(),
            Some(text) => Date::parse(text).filter(|d| kinds.contains(&d.kind)),
        }
    }

    /// `exsltFormatGYear`.
    fn format_year(&self, out: &mut String) {
        let mut year = self.year;
        if year <= 0 {
            out.push('-');
            year = -year + 1;
        }
        out.push_str(&format!("{year:04}"));
    }

    /// `exsltFormatYearMonthDay`.
    fn format_day(&self, out: &mut String) {
        self.format_year(out);
        out.push_str(&format!("-{:02}-{:02}", self.mon, self.day));
    }

    /// `exsltFormatTime`.
    fn format_time(&self, out: &mut String) {
        let whole = self.sec.floor();
        #[allow(clippy::cast_possible_truncation)]
        let (secs, nsecs) = (
            whole as i64,
            ((self.sec - whole) * 1e9 + 0.5).floor() as i64,
        );
        out.push_str(&format!("{:02}:{:02}:{secs:02}", self.hour, self.min));
        format_nanoseconds(out, nsecs.min(999_999_999));
    }

    /// `exsltFormatTimeZone`.
    fn format_zone(&self, out: &mut String) {
        if self.tzo == 0 {
            out.push('Z');
        } else {
            let sign = if self.tzo < 0 { '-' } else { '+' };
            let tzo = self.tzo.abs();
            out.push_str(&format!("{sign}{:02}:{:02}", tzo / 60, tzo % 60));
        }
    }

    /// The zone of everything but a date and time, which always has one.
    fn format_known_zone(&self, out: &mut String) {
        if self.tz_flag || self.tzo != 0 {
            self.format_zone(out);
        }
    }

    /// `exsltDateFormatDate`.
    fn format_as_date(&self) -> String {
        let mut out = String::new();
        self.format_day(&mut out);
        self.format_known_zone(&mut out);
        out
    }

    /// `exsltDateFormatTime`.
    fn format_as_time(&self) -> String {
        let mut out = String::new();
        self.format_time(&mut out);
        self.format_known_zone(&mut out);
        out
    }

    /// `exsltDateFormat`: nothing for a kind without a year.
    fn format(&self) -> String {
        let mut out = String::new();
        match self.kind {
            DATETIME => {
                self.format_day(&mut out);
                out.push('T');
                self.format_time(&mut out);
                self.format_zone(&mut out);
            }
            DATE => return self.format_as_date(),
            TIME => return self.format_as_time(),
            kind if kind & GYEAR != 0 => {
                self.format_year(&mut out);
                if kind == GYEARMONTH {
                    out.push_str(&format!("-{:02}", self.mon));
                }
                self.format_known_zone(&mut out);
            }
            _ => {}
        }
        out
    }

    /// `_exsltDateCastYMToDays`.
    fn year_month_days(&self) -> i64 {
        let y = self.year;
        let days = day_in_year(0, self.mon, y);
        if y <= 0 {
            (y - 1) * 365 + (y / 4 - y / 100 + y / 400) + days - 1
        } else {
            (y - 1) * 365 + ((y - 1) / 4 - (y - 1) / 100 + (y - 1) / 400) + days
        }
    }

    /// `TIME_TO_NUMBER`.
    #[allow(clippy::cast_precision_loss)]
    fn time_seconds(&self) -> f64 {
        (self.hour * SECS_PER_HOUR + self.min * SECS_PER_MIN) as f64 + self.sec
    }

    /// `_exsltDateTruncateDate`.
    fn truncate(&mut self, kind: Kind) {
        if kind & TIME == 0 {
            self.hour = 0;
            self.min = 0;
            self.sec = 0.0;
        }
        if kind & GDAY == 0 {
            self.day = 1;
        }
        if kind & GMONTH == 0 {
            self.mon = 1;
        }
        if kind & GYEAR == 0 {
            self.year = 0;
        }
        self.kind = kind;
    }

    fn day_in_year(&self) -> i64 {
        day_in_year(self.day, self.mon, self.year)
    }

    /// `_exsltDateAdd`.
    #[allow(clippy::cast_possible_truncation)]
    fn add(&self, dur: &Duration) -> Option<Date> {
        let mut ret = Date::new(self.kind);
        let mut temp = self.mon + dur.mon % 12;
        let mut carry = dur.mon / 12;
        if temp < 1 {
            temp += 12;
            carry -= 1;
        } else if temp > 12 {
            temp -= 12;
            carry += 1;
        }
        ret.mon = temp;
        carry += (dur.day / DAYS_PER_EPOCH) * YEARS_PER_EPOCH;
        if (carry > 0 && self.year > YEAR_MAX - carry)
            || (carry < 0 && self.year < YEAR_MIN - carry)
        {
            return None;
        }
        ret.year = self.year + carry;
        ret.tzo = self.tzo;
        ret.tz_flag = self.tz_flag;

        let sum = self.sec + dur.sec;
        ret.sec = sum % 60.0;
        carry = (sum / 60.0) as i64;
        temp = self.min + carry % 60;
        carry /= 60;
        if temp >= 60 {
            temp -= 60;
            carry += 1;
        }
        ret.min = temp;
        temp = self.hour + carry % 24;
        carry /= 24;
        if temp >= 24 {
            temp -= 24;
            carry += 1;
        }
        ret.hour = temp;

        temp = self.day.clamp(1, days_in_month(ret.year, ret.mon));
        temp += dur.day % DAYS_PER_EPOCH + carry;
        loop {
            if temp < 1 {
                if ret.mon > 1 {
                    ret.mon -= 1;
                } else {
                    if ret.year == YEAR_MIN {
                        return None;
                    }
                    ret.mon = 12;
                    ret.year -= 1;
                }
                temp += days_in_month(ret.year, ret.mon);
            } else if temp > days_in_month(ret.year, ret.mon) {
                temp -= days_in_month(ret.year, ret.mon);
                if ret.mon < 12 {
                    ret.mon += 1;
                } else {
                    if ret.year == YEAR_MAX {
                        return None;
                    }
                    ret.mon = 1;
                    ret.year += 1;
                }
            } else {
                break;
            }
        }
        ret.day = temp;

        // The result has the parts that are needed to say it.
        if ret.kind != DATETIME {
            if ret.hour != 0 || ret.min != 0 || ret.sec != 0.0 {
                ret.kind = DATETIME;
            } else if ret.kind != DATE {
                if ret.day != 1 {
                    ret.kind = DATE;
                } else if ret.kind != GYEARMONTH && ret.mon != 1 {
                    ret.kind = GYEARMONTH;
                }
            }
        }
        Some(ret)
    }
}

/// `exsltFormatNanoseconds`: the digits behind the point, less the zeros
/// at their end.
fn format_nanoseconds(out: &mut String, nsecs: i64) {
    if nsecs > 0 {
        let digits = format!("{nsecs:09}");
        out.push('.');
        out.push_str(digits.trim_end_matches('0'));
    }
}

/// `_exsltDateDifference`: in months for two years or months, unless
/// `in_days`.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn difference(mut x: Date, mut y: Date, in_days: bool) -> Option<Duration> {
    if x.kind < GYEAR || y.kind < GYEAR {
        return None;
    }
    if x.kind < y.kind {
        y.truncate(x.kind);
    } else if y.kind < x.kind {
        x.truncate(y.kind);
    }
    let mut ret = Duration::default();
    let within = |limit: i64, inclusive: bool| {
        [x.year, y.year].iter().all(|year| {
            let (low, high) = (i64::MIN / limit, i64::MAX / limit);
            if inclusive {
                (low..=high).contains(year)
            } else {
                *year > low && *year < high
            }
        })
    };
    if (x.kind == GYEAR || x.kind == GYEARMONTH) && !in_days {
        if !within(24, false) {
            return None;
        }
        ret.mon = (y.year - x.year) * 12 + (y.mon - x.mon);
        return Some(ret);
    }
    if !within(731, true) {
        return None;
    }
    ret.sec = y.time_seconds() - x.time_seconds();
    ret.sec += ((x.tzo - y.tzo) * SECS_PER_MIN) as f64;
    let carry = (ret.sec / DAY_SECONDS).floor() as i64;
    ret.sec -= (carry * SECS_PER_DAY) as f64;
    ret.day = y.year_month_days() - x.year_month_days();
    ret.day += y.day - x.day;
    ret.day += carry;
    Some(ret)
}

impl Duration {
    /// `exsltDateParseDuration`.
    #[allow(clippy::cast_precision_loss)]
    fn parse(text: &str) -> Option<Duration> {
        let text = text.as_bytes().split(|b| *b == 0).next().unwrap_or(&[]);
        let mut cur = Cursor(text);
        let negative = cur.cur() == b'-';
        if negative {
            cur.skip(1);
        }
        cur.expect(b'P')?;
        if cur.0.is_empty() {
            return None;
        }
        let mut dur = Duration::default();
        let mut secs: i64 = 0;
        let mut fraction = 0.0;
        // The designators in their order; the time's begin at 3.
        let mut seq = 0;
        while !cur.0.is_empty() {
            let designators = *b"YMDHMS";
            if seq >= designators.len() {
                return None;
            }
            if cur.cur() == b'T' {
                if seq > 3 {
                    return None;
                }
                cur.skip(1);
                seq = 3;
            } else if seq == 3 {
                return None;
            }
            let mut num: i64 = 0;
            let mut has_digits = false;
            while let Some(digit) = cur.digit() {
                num = num.checked_mul(10)?.checked_add(digit)?;
                has_digits = true;
                cur.skip(1);
            }
            let has_fraction = cur.cur() == b'.';
            if has_fraction {
                cur.skip(1);
                let mut mult = 1.0;
                while let Some(digit) = cur.digit() {
                    mult /= 10.0;
                    fraction += digit as f64 * mult;
                    has_digits = true;
                    cur.skip(1);
                }
            }
            while cur.cur() != designators[seq] {
                seq += 1;
                if seq == 3 || seq == designators.len() {
                    return None;
                }
            }
            cur.skip(1);
            if !has_digits || (has_fraction && seq != 5) {
                return None;
            }
            match seq {
                0 => dur.mon = num.checked_mul(12)?,
                1 => dur.mon = dur.mon.checked_add(num)?,
                2 => dur.day = num,
                3 => {
                    dur.day = dur.day.checked_add(num / 24)?;
                    secs = num % 24 * SECS_PER_HOUR;
                }
                4 => {
                    dur.day = dur.day.checked_add(num / 1440)?;
                    secs += num % 1440 * SECS_PER_MIN;
                }
                _ => {
                    dur.day = dur.day.checked_add(num / SECS_PER_DAY)?;
                    secs += num % SECS_PER_DAY;
                }
            }
            seq += 1;
        }
        dur.day = dur.day.checked_add(secs / SECS_PER_DAY)?;
        dur.sec = (secs % SECS_PER_DAY) as f64 + fraction;
        if negative {
            dur.mon = -dur.mon;
            dur.day = -dur.day;
            if dur.sec != 0.0 {
                dur.sec = DAY_SECONDS - dur.sec;
                dur.day -= 1;
            }
        }
        Some(dur)
    }

    /// `_exsltDateAddDurCalc`: `None` when the sum overflows, or its months
    /// and its days have different signs.
    fn add(&self, other: &Duration) -> Option<Duration> {
        // LONG_MIN is refused too.
        let sum = |a: i64, b: i64| a.checked_add(b).filter(|s| a >= 0 || *s != i64::MIN);
        let mut ret = Duration {
            mon: sum(self.mon, other.mon)?,
            day: sum(self.day, other.day)?,
            sec: self.sec + other.sec,
        };
        if ret.sec >= DAY_SECONDS {
            ret.day = ret.day.checked_add(1)?;
            ret.sec -= DAY_SECONDS;
        }
        let mixed = if ret.day >= 0 {
            (ret.day > 0 || ret.sec > 0.0) && ret.mon < 0
        } else {
            ret.mon > 0
        };
        (!mixed).then_some(ret)
    }

    /// `exsltDateFormatDuration`.
    #[allow(clippy::cast_possible_truncation)]
    fn format(&self) -> String {
        if self.sec == 0.0 && self.day == 0 && self.mon == 0 {
            return "P0D".to_string();
        }
        let (mut secs, mut days, mut months) = (self.sec, self.day, self.mon);
        let mut out = String::new();
        if days < 0 {
            if secs != 0.0 {
                secs = DAY_SECONDS - secs;
                days += 1;
            }
            days = -days;
            out.push('-');
        }
        if months < 0 {
            months = -months;
            out = "-".to_string();
        }
        out.push('P');
        let mut part = |number: i64, designator: char| {
            if number != 0 {
                out.push_str(&number.to_string());
                out.push(designator);
            }
        };
        part(months / 12, 'Y');
        part(months % 12, 'M');
        part(days, 'D');
        let whole = secs.floor();
        let mut int_secs = whole as i64;
        let mut nsecs = ((secs - whole) * 1e9 + 0.5).floor() as i64;
        if nsecs >= 1_000_000_000 {
            nsecs -= 1_000_000_000;
            int_secs += 1;
        }
        if int_secs > 0 || nsecs > 0 {
            out.push('T');
            for (unit, designator) in [(SECS_PER_HOUR, 'H'), (SECS_PER_MIN, 'M')] {
                if int_secs >= unit {
                    out.push_str(&format!("{}{designator}", int_secs / unit));
                    int_secs %= unit;
                }
            }
            if int_secs > 0 || nsecs > 0 {
                out.push_str(&int_secs.to_string());
                format_nanoseconds(&mut out, nsecs);
                out.push('S');
            }
        }
        out
    }
}

/// `_exsltDateDayInWeek`: 0 is Sunday.
fn day_in_week(yday: i64, year: i64) -> i64 {
    if year <= 0 {
        let day = (year % 7 - 2 + (year / 4 - year / 100 + year / 400) + yday) % 7;
        if day < 0 {
            day + 7
        } else {
            day
        }
    } else {
        let before = year - 1;
        ((year % 7 - 1) + (before / 4 - before / 100 + before / 400) + yday) % 7
    }
}

/// The kinds with a day of a year.
const DAYS: &[Kind] = &[DATETIME, DATE];
/// The kinds with a year.
const YEARS: &[Kind] = &[DATETIME, DATE, GYEARMONTH, GYEAR];
/// The kinds with a month.
const MONTHS: &[Kind] = &[DATETIME, DATE, GYEARMONTH, GMONTH, GMONTHDAY];
/// The kinds with a day of a month.
const MONTH_DAYS: &[Kind] = &[DATETIME, DATE, GMONTHDAY, GDAY];
/// The kinds with a time.
const TIMES: &[Kind] = &[DATETIME, TIME];

/// `exsltDateWeekInYear`: the week with the year's first Thursday is 1.
fn week_in_year(dt: &Date) -> i64 {
    let mut diy = dt.day_in_year();
    let diw = (day_in_week(diy, dt.year) + 6) % 7;
    diy += 3 - diw;
    if diy < 1 {
        // Thursday is in the preceding year.
        let mut year = dt.year - 1;
        if year == 0 {
            year -= 1;
        }
        diy += day_in_year(31, 12, year);
    } else if diy > day_in_year(31, 12, dt.year) {
        diy -= day_in_year(31, 12, dt.year);
    }
    (diy - 1) / 7 + 1
}

/// `exsltDateWeekInMonth`: weeks begin on Monday.
fn week_in_month(dt: &Date) -> i64 {
    let first = day_in_year(1, dt.mon, dt.year);
    let weekday = (day_in_week(first, dt.year) + 6) % 7;
    (dt.day + weekday - 1) / 7 + 1
}

const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// The optional argument as a string.
fn text(args: &[XPathValue]) -> Result<Option<String>, String> {
    arity(args, 0, 1)?;
    Ok(args.first().map(XPathValue::as_string))
}

/// A number of the date asked about, NaN when it has none.
fn number(
    args: &[XPathValue],
    kinds: &[Kind],
    get: impl Fn(&Date) -> f64,
) -> Result<XPathValue, String> {
    let date = Date::of(text(args)?.as_deref(), kinds);
    Ok(XPathValue::Number(date.map_or(f64::NAN, |d| get(&d))))
}

/// The same for a number that is an integer.
#[allow(clippy::cast_precision_loss)]
fn integer(
    args: &[XPathValue],
    kinds: &[Kind],
    get: impl Fn(&Date) -> i64,
) -> Result<XPathValue, String> {
    number(args, kinds, |d| get(d) as f64)
}

/// A string about the date asked about, empty when it has none.
fn string(
    args: &[XPathValue],
    kinds: &[Kind],
    get: impl Fn(&Date) -> String,
) -> Result<XPathValue, String> {
    let date = Date::of(text(args)?.as_deref(), kinds);
    Ok(XPathValue::String(
        date.map(|d| get(&d)).unwrap_or_default(),
    ))
}

/// The entry of a table of names for a number from 0 on.
fn name(names: &[&str], index: i64, len: usize) -> String {
    let name = usize::try_from(index).ok().and_then(|i| names.get(i));
    name.map(|n| n[..n.len().min(len)].to_string())
        .unwrap_or_default()
}

/// The functions of the date asked about.
macro_rules! of_date {
    ($($fn_name:ident($kinds:expr) $kind:ident $get:expr;)*) => {$(
        fn $fn_name(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
            $kind(args, $kinds, $get)
        }
    )*};
}

of_date! {
    date_fn(DAYS) string Date::format_as_date;
    time_fn(TIMES) string Date::format_as_time;
    year_fn(YEARS) integer |d| if d.year <= 0 { d.year - 1 } else { d.year };
    month_in_year_fn(MONTHS) integer |d| d.mon;
    month_name_fn(MONTHS) string |d| name(&MONTH_NAMES, d.mon - 1, usize::MAX);
    month_abbreviation_fn(MONTHS) string |d| name(&MONTH_NAMES, d.mon - 1, 3);
    week_in_year_fn(DAYS) integer week_in_year;
    week_in_month_fn(DAYS) integer week_in_month;
    day_in_year_fn(DAYS) integer Date::day_in_year;
    day_in_month_fn(MONTH_DAYS) integer |d| d.day;
    day_of_week_in_month_fn(DAYS) integer |d| (d.day - 1) / 7 + 1;
    day_in_week_fn(DAYS) integer |d| day_in_week(d.day_in_year(), d.year) + 1;
    day_name_fn(DAYS) string |d| name(&DAY_NAMES, day_in_week(d.day_in_year(), d.year), usize::MAX);
    day_abbreviation_fn(DAYS) string |d| name(&DAY_NAMES, day_in_week(d.day_in_year(), d.year), 3);
    hour_in_day_fn(TIMES) integer |d| d.hour;
    minute_in_hour_fn(TIMES) integer |d| d.min;
    second_in_minute_fn(TIMES) number |d| d.sec;
}

/// `date:date-time()`.
fn date_time_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 0, 0)?;
    let now = Date::now().map(|d| d.format());
    Ok(XPathValue::String(now.unwrap_or_default()))
}

/// `date:leap-year(date?)`: NaN when it has no year.
fn leap_year_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let date = Date::of(text(args)?.as_deref(), YEARS);
    Ok(date.map_or(XPathValue::Number(f64::NAN), |d| {
        XPathValue::Boolean(is_leap(d.year))
    }))
}

/// `exsltDateSeconds`: since 1970 for a date, the length of a duration
/// without months.
#[allow(clippy::cast_precision_loss)]
fn seconds(text: Option<&str>) -> f64 {
    let date = text.map_or_else(Date::now, Date::parse);
    let duration = match (date, text) {
        (Some(d), _) if d.kind >= GYEAR => {
            let mut epoch = Date::new(DATETIME);
            epoch.year = 1970;
            epoch.tz_flag = true;
            difference(epoch, d, true)
        }
        (None, Some(text)) => Duration::parse(text).filter(|d| d.mon == 0),
        _ => None,
    };
    duration.map_or(f64::NAN, |d| d.day as f64 * DAY_SECONDS + d.sec)
}

fn seconds_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    Ok(XPathValue::Number(seconds(text(args)?.as_deref())))
}

/// `date:duration(seconds?)`.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn duration_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let secs = text(args)?.map_or_else(|| seconds(None), |t| string_to_number(&t));
    let days = (secs / DAY_SECONDS).floor();
    let out = if days > i64::MIN as f64 && days < i64::MAX as f64 {
        Duration {
            mon: 0,
            day: days as i64,
            sec: secs - days * DAY_SECONDS,
        }
        .format()
    } else {
        String::new()
    };
    Ok(XPathValue::String(out))
}

/// A function of two strings, empty when it has no result.
fn of_two(
    args: &[XPathValue],
    get: impl Fn(&str, &str) -> Option<String>,
) -> Result<XPathValue, String> {
    arity(args, 2, 2)?;
    let result = get(&args[0].as_string(), &args[1].as_string());
    Ok(XPathValue::String(result.unwrap_or_default()))
}

/// `date:add(date, duration)`.
fn add_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    of_two(args, |x, y| {
        let date = Date::parse(x).filter(|d| d.kind >= GYEAR)?;
        Some(date.add(&Duration::parse(y)?)?.format())
    })
}

/// `date:add-duration(duration, duration)`.
fn add_duration_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    of_two(args, |x, y| {
        let sum = Duration::parse(x)?.add(&Duration::parse(y)?)?;
        Some(sum.format())
    })
}

/// `date:difference(date, date)`.
fn difference_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    of_two(args, |x, y| {
        let duration = difference(Date::parse(x)?, Date::parse(y)?, false)?;
        Some(duration.format())
    })
}

/// `date:sum(node-set)` of durations: empty when one isn't, or the sum
/// can't be said.
fn sum_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 1)?;
    let set = node_set(&args[0])?;
    if set.is_empty() {
        return Ok(XPathValue::String(String::new()));
    }
    let mut total = Some(Duration::default());
    for node in set.iter() {
        total = total.and_then(|t| t.add(&Duration::parse(&node_string_value(node))?));
    }
    let sum = total.map(|t| t.format()).unwrap_or_default();
    Ok(XPathValue::String(sum))
}

/// `exsltDateRegister`.
pub fn register_all() {
    for (name, f) in [
        ("add", add_fn as ExsltFunction),
        ("add-duration", add_duration_fn),
        ("date", date_fn),
        ("date-time", date_time_fn),
        ("day-abbreviation", day_abbreviation_fn),
        ("day-in-month", day_in_month_fn),
        ("day-in-week", day_in_week_fn),
        ("day-in-year", day_in_year_fn),
        ("day-name", day_name_fn),
        ("day-of-week-in-month", day_of_week_in_month_fn),
        ("difference", difference_fn),
        ("duration", duration_fn),
        ("hour-in-day", hour_in_day_fn),
        ("leap-year", leap_year_fn),
        ("minute-in-hour", minute_in_hour_fn),
        ("month-abbreviation", month_abbreviation_fn),
        ("month-in-year", month_in_year_fn),
        ("month-name", month_name_fn),
        ("second-in-minute", second_in_minute_fn),
        ("seconds", seconds_fn),
        ("sum", sum_fn),
        ("time", time_fn),
        ("week-in-month", week_in_month_fn),
        ("week-in-year", week_in_year_fn),
        ("year", year_fn),
    ] {
        register(&format!("date:{name}"), f);
    }
}
