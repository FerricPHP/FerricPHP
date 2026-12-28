// Derived from libxml2 2.15.3 xmlschemastypes.c.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! The built-in simple types: which strings are values of them, and how values compare.

use std::borrow::Cow;
use std::cmp::Ordering;

use crate::libxml2::xml::chvalid::{is_combining, is_digit, is_extender, is_letter};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Builtin {
    AnySimple,
    String,
    NormalizedString,
    Token,
    Language,
    Nmtoken,
    Name,
    NcName,
    Id,
    IdRef,
    Entity,
    Notation,
    QName,
    AnyUri,
    Boolean,
    Decimal,
    Integer,
    NonPositiveInteger,
    NegativeInteger,
    NonNegativeInteger,
    PositiveInteger,
    Long,
    Int,
    Short,
    Byte,
    UnsignedLong,
    UnsignedInt,
    UnsignedShort,
    UnsignedByte,
    Float,
    Double,
    Duration,
    DateTime,
    Time,
    Date,
    GYear,
    GYearMonth,
    GMonth,
    GMonthDay,
    GDay,
    HexBinary,
    Base64Binary,
}

/// The atomic types with the types they are derived from, each after its base.
pub(super) const ATOMIC: [(&str, Builtin, Builtin); 41] = {
    use Builtin as B;
    [
        ("string", B::String, B::AnySimple),
        ("normalizedString", B::NormalizedString, B::String),
        ("token", B::Token, B::NormalizedString),
        ("language", B::Language, B::Token),
        ("NMTOKEN", B::Nmtoken, B::Token),
        ("Name", B::Name, B::Token),
        ("NCName", B::NcName, B::Name),
        ("ID", B::Id, B::NcName),
        ("IDREF", B::IdRef, B::NcName),
        ("ENTITY", B::Entity, B::NcName),
        ("NOTATION", B::Notation, B::AnySimple),
        ("QName", B::QName, B::AnySimple),
        ("anyURI", B::AnyUri, B::AnySimple),
        ("boolean", B::Boolean, B::AnySimple),
        ("decimal", B::Decimal, B::AnySimple),
        ("integer", B::Integer, B::Decimal),
        ("nonPositiveInteger", B::NonPositiveInteger, B::Integer),
        ("negativeInteger", B::NegativeInteger, B::NonPositiveInteger),
        ("nonNegativeInteger", B::NonNegativeInteger, B::Integer),
        ("positiveInteger", B::PositiveInteger, B::NonNegativeInteger),
        ("long", B::Long, B::Integer),
        ("int", B::Int, B::Long),
        ("short", B::Short, B::Int),
        ("byte", B::Byte, B::Short),
        ("unsignedLong", B::UnsignedLong, B::NonNegativeInteger),
        ("unsignedInt", B::UnsignedInt, B::UnsignedLong),
        ("unsignedShort", B::UnsignedShort, B::UnsignedInt),
        ("unsignedByte", B::UnsignedByte, B::UnsignedShort),
        ("float", B::Float, B::AnySimple),
        ("double", B::Double, B::AnySimple),
        ("duration", B::Duration, B::AnySimple),
        ("dateTime", B::DateTime, B::AnySimple),
        ("time", B::Time, B::AnySimple),
        ("date", B::Date, B::AnySimple),
        ("gYear", B::GYear, B::AnySimple),
        ("gYearMonth", B::GYearMonth, B::AnySimple),
        ("gMonth", B::GMonth, B::AnySimple),
        ("gMonthDay", B::GMonthDay, B::AnySimple),
        ("gDay", B::GDay, B::AnySimple),
        ("hexBinary", B::HexBinary, B::AnySimple),
        ("base64Binary", B::Base64Binary, B::AnySimple),
    ]
};

/// What is done to the white space of a value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Space {
    Preserve,
    Replace,
    Collapse,
}

pub(super) const fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

pub(super) fn collapse(value: &str) -> Cow<'_, str> {
    let trimmed = value.trim_matches(is_blank);
    let mut last = 0;
    let clean = trimmed.bytes().all(|b| {
        let again = b == b' ' && last == b' ';
        last = b;
        !again && !matches!(b, b'\t' | b'\n' | b'\r')
    });
    if clean {
        return Cow::Borrowed(trimmed);
    }
    let words: Vec<&str> = trimmed.split(is_blank).filter(|w| !w.is_empty()).collect();
    Cow::Owned(words.join(" "))
}

pub(super) fn normalize(value: &str, space: Space) -> Cow<'_, str> {
    match space {
        Space::Collapse => collapse(value),
        Space::Replace if value.contains(['\t', '\n', '\r']) => {
            Cow::Owned(value.replace(['\t', '\n', '\r'], " "))
        }
        _ => Cow::Borrowed(value),
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(super) enum Value<'a> {
    Str(Cow<'a, str>),
    /// Namespace and local name of a `QName` or `NOTATION`.
    Name(Option<Cow<'a, str>>, Cow<'a, str>),
    Bool(bool),
    Decimal(Decimal<'a>),
    Float(f64),
    Date(Date),
    Duration(Duration),
    /// The canonical form and the number of octets.
    Binary(String, usize),
    List(Vec<Value<'a>>),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Decimal<'a> {
    negative: bool,
    /// Without leading zeros.
    integral: Cow<'a, str>,
    /// Without zeros at the end.
    fraction: Cow<'a, str>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Date {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: f64,
    /// Minutes from UTC.
    zone: Option<i64>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Duration {
    months: i64,
    days: i64,
    seconds: f64,
}

/// Whether there is a minus, and what is behind the sign.
fn signed(value: &str) -> (bool, &str) {
    match value.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, value.strip_prefix('+').unwrap_or(value)),
    }
}

impl<'a> Decimal<'a> {
    fn new(value: &'a str) -> Option<Self> {
        let (negative, digits) = signed(value);
        let (integral, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let all_digits = |s: &str| s.as_bytes().iter().all(u8::is_ascii_digit);
        if integral.is_empty() && fraction.is_empty()
            || !all_digits(integral)
            || !all_digits(fraction)
        {
            return None;
        }
        Some(Self {
            negative,
            integral: integral.trim_start_matches('0').into(),
            fraction: fraction.trim_end_matches('0').into(),
        })
    }

    fn is_zero(&self) -> bool {
        self.integral.is_empty() && self.fraction.is_empty()
    }

    fn compare(&self, other: &Decimal<'_>) -> Ordering {
        let sign = |d: &Decimal<'_>| match (d.is_zero(), d.negative) {
            (true, _) => 0,
            (false, true) => -1,
            (false, false) => 1,
        };
        let size = |d: &Decimal<'_>| d.integral.len();
        let by_sign = sign(self).cmp(&sign(other));
        let absolute = size(self)
            .cmp(&size(other))
            .then_with(|| self.integral.cmp(&other.integral))
            .then_with(|| self.fraction.cmp(&other.fraction));
        by_sign.then(if sign(self) < 0 {
            absolute.reverse()
        } else {
            absolute
        })
    }

    fn total_digits(&self) -> usize {
        (self.integral.len() + self.fraction.len()).max(1)
    }
}

/// The smallest and the largest value of the types made of `integer`.
const fn bounds(builtin: Builtin) -> (Option<i128>, Option<i128>) {
    match builtin {
        Builtin::NonPositiveInteger => (None, Some(0)),
        Builtin::NegativeInteger => (None, Some(-1)),
        Builtin::NonNegativeInteger => (Some(0), None),
        Builtin::PositiveInteger => (Some(1), None),
        Builtin::Long => (
            Some(-9_223_372_036_854_775_808),
            Some(9_223_372_036_854_775_807),
        ),
        Builtin::Int => (Some(-2_147_483_648), Some(2_147_483_647)),
        Builtin::Short => (Some(-32_768), Some(32_767)),
        Builtin::Byte => (Some(-128), Some(127)),
        Builtin::UnsignedLong => (Some(0), Some(18_446_744_073_709_551_615)),
        Builtin::UnsignedInt => (Some(0), Some(4_294_967_295)),
        Builtin::UnsignedShort => (Some(0), Some(65_535)),
        Builtin::UnsignedByte => (Some(0), Some(255)),
        _ => (None, None),
    }
}

fn integer(builtin: Builtin, value: &str) -> Option<Value<'_>> {
    let (negative, digits) = signed(value);
    if digits.is_empty() || !digits.as_bytes().iter().all(u8::is_ascii_digit) {
        return None;
    }
    let digits = digits.trim_start_matches('0');
    let decimal = Decimal {
        negative,
        integral: digits.into(),
        fraction: "".into(),
    };
    let (min, max) = bounds(builtin);
    // More digits than an `i128` holds are outside of every bound.
    let size = if digits.len() < 20 {
        let add = |n: u64, digit| n * 10 + u64::from(digit - b'0');
        digits.bytes().fold(0, add).into()
    } else {
        digits.parse().unwrap_or(i128::MAX)
    };
    let number = if negative { -size } else { size };
    let fits = min.is_none_or(|min| number >= min) && max.is_none_or(|max| number <= max);
    fits.then_some(Value::Decimal(decimal))
}

fn float(builtin: Builtin, value: &str) -> Option<Value<'static>> {
    let special = match value {
        "NaN" => Some(f64::NAN),
        "INF" => Some(f64::INFINITY),
        "-INF" => Some(f64::NEG_INFINITY),
        _ => None,
    };
    if let Some(special) = special {
        return Some(Value::Float(special));
    }
    let digits = value.strip_prefix(['-', '+']).unwrap_or(value);
    let (mantissa, exponent) = digits.split_once(['e', 'E']).unwrap_or((digits, ""));
    let exponent = exponent.strip_prefix(['-', '+']).unwrap_or(exponent);
    if mantissa.starts_with(['-', '+'])
        || Decimal::new(mantissa).is_none()
        || !exponent.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    // "1e" is a number to libxml2, not to Rust.
    let number = value.trim_end_matches(['e', 'E', '-', '+']);
    Some(Value::Float(if builtin == Builtin::Float {
        f64::from(number.parse::<f32>().ok()?)
    } else {
        number.parse().ok()?
    }))
}

const fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Reads the parts of a date.
struct Scan<'a>(&'a str);

impl Scan<'_> {
    fn eat(&mut self, text: &str) -> Option<()> {
        self.0 = self.0.strip_prefix(text)?;
        Some(())
    }

    fn two(&mut self, min: i64, max: i64) -> Option<i64> {
        let digits = self.0.get(..2)?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        self.0 = &self.0[2..];
        digits.parse().ok().filter(|n| (min..=max).contains(n))
    }

    fn year(&mut self) -> Option<i64> {
        let negative = self.eat("-").is_some();
        let len = self.0.bytes().take_while(u8::is_ascii_digit).count();
        let (digits, rest) = self.0.split_at(len);
        if len < 4 || len > 4 && digits.starts_with('0') {
            return None;
        }
        self.0 = rest;
        let year: i64 = digits.parse().ok().filter(|year| *year != 0)?;
        Some(if negative { -year } else { year })
    }

    fn time(&mut self, date: &mut Date) -> Option<()> {
        date.hour = self.two(0, 24)?;
        self.eat(":")?;
        date.minute = self.two(0, 59)?;
        self.eat(":")?;
        let start = self.0;
        self.two(0, 59)?;
        if self.eat(".").is_some() {
            let len = self.0.bytes().take_while(u8::is_ascii_digit).count();
            if len == 0 {
                return None;
            }
            self.0 = &self.0[len..];
        }
        date.second = start[..start.len() - self.0.len()].parse().ok()?;
        (date.hour < 24 || date.minute == 0 && date.second == 0.0).then_some(())
    }

    fn zone(&mut self) -> Option<Option<i64>> {
        if self.0.is_empty() {
            return Some(None);
        }
        if self.eat("Z").is_some() {
            return Some(Some(0));
        }
        let sign = if self.eat("-").is_some() {
            -1
        } else {
            self.eat("+").map(|()| 1)?
        };
        let hours = self.two(0, 23)?;
        self.eat(":")?;
        let minutes = hours * 60 + self.two(0, 59)?;
        (minutes <= 840).then_some(Some(sign * minutes))
    }
}

fn date(builtin: Builtin, value: &str) -> Option<Value<'static>> {
    let mut scan = Scan(value);
    let mut date = Date {
        year: 0,
        month: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0.0,
        zone: None,
    };
    match builtin {
        Builtin::Time => scan.time(&mut date)?,
        Builtin::GDay => {
            scan.eat("---")?;
            date.day = scan.two(1, 31)?;
        }
        Builtin::GMonth | Builtin::GMonthDay => {
            scan.eat("--")?;
            date.month = scan.two(1, 12)?;
            if builtin == Builtin::GMonthDay {
                scan.eat("-")?;
                date.day = scan.two(1, days_in_month(0, date.month))?;
            }
        }
        _ => {
            date.year = scan.year()?;
            if builtin != Builtin::GYear {
                scan.eat("-")?;
                date.month = scan.two(1, 12)?;
            }
            if matches!(builtin, Builtin::Date | Builtin::DateTime) {
                scan.eat("-")?;
                date.day = scan.two(1, days_in_month(date.year, date.month))?;
            }
            if builtin == Builtin::DateTime {
                scan.eat("T")?;
                scan.time(&mut date)?;
            }
        }
    }
    date.zone = scan.zone()?;
    if !scan.0.is_empty() {
        return None;
    }
    if !matches!(builtin, Builtin::Date | Builtin::DateTime | Builtin::Time) {
        // libxml2 compares these without their time zone, but knows whether there is one.
        date.zone = date.zone.map(|_| 0);
    }
    Some(Value::Date(date))
}

impl Date {
    /// Days and seconds, in UTC where the time zone is known.
    fn instant(&self) -> (i64, f64) {
        // There is no year 0. The algorithm counts years from March.
        let year = if self.year < 0 {
            self.year + 1
        } else {
            self.year
        };
        let (month, day) = (self.month.max(1), self.day.max(1));
        let shifted = if month <= 2 { year - 1 } else { year };
        let era = shifted.div_euclid(400);
        let year_of_era = shifted.rem_euclid(400);
        let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        let days =
            era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        let minutes = self.hour * 60 + self.minute - self.zone.unwrap_or(0);
        #[allow(clippy::cast_precision_loss)] // fewer than 1,440
        let rest = minutes.rem_euclid(1440) as f64;
        (days + minutes.div_euclid(1440), rest * 60.0 + self.second)
    }

    fn compare(&self, other: &Self) -> Option<Ordering> {
        const MAX_YEAR: i64 = i64::MAX / 366;
        if self.year.abs() > MAX_YEAR || other.year.abs() > MAX_YEAR {
            return None;
        }
        let order = self.instant().partial_cmp(&other.instant())?;
        (order.is_ne() || self.zone.is_some() == other.zone.is_some()).then_some(order)
    }
}

impl Duration {
    fn new(value: &str) -> Option<Self> {
        const UNITS: &[u8; 6] = b"YMDHMS";
        let (sign, rest) = value
            .strip_prefix('-')
            .map_or((1, value), |rest| (-1, rest));
        let mut rest = rest.strip_prefix('P').filter(|rest| !rest.is_empty())?;
        let (mut months, mut days, mut seconds, mut fraction) = (0i64, 0i64, 0i64, 0.0);
        let mut unit = 0;
        while !rest.is_empty() {
            if unit >= UNITS.len() {
                return None;
            }
            if let Some(time) = rest.strip_prefix('T') {
                if unit > 3 {
                    return None;
                }
                rest = time;
                unit = 3;
            } else if unit == 3 {
                return None;
            }
            let len = rest.bytes().take_while(u8::is_ascii_digit).count();
            let number: i64 = if len == 0 {
                0
            } else {
                rest[..len].parse().ok()?
            };
            rest = &rest[len..];
            let mut has_digits = len > 0;
            let mut has_fraction = false;
            if let Some(after) = rest.strip_prefix('.') {
                let len = after.bytes().take_while(u8::is_ascii_digit).count();
                if len > 0 {
                    fraction = format!("0.{}", &after[..len]).parse().ok()?;
                    has_digits = true;
                }
                has_fraction = true;
                rest = &after[len..];
            }
            let designator = *rest.as_bytes().first()?;
            while designator != UNITS[unit] {
                unit += 1;
                if unit == 3 || unit == UNITS.len() {
                    return None;
                }
            }
            rest = &rest[1..];
            if !has_digits || has_fraction && unit != 5 {
                return None;
            }
            match unit {
                0 => months = number.checked_mul(12)?,
                1 => months = months.checked_add(number)?,
                2 => days = number,
                _ => {
                    let (per_day, size) = [(24, 3600), (1440, 60), (86_400, 1)][unit - 3];
                    days = days.checked_add(number / per_day)?;
                    seconds += number % per_day * size;
                }
            }
            unit += 1;
        }
        days = days.checked_add(seconds / 86_400)?;
        #[allow(clippy::cast_precision_loss)] // fewer than 86,400
        let seconds = (seconds % 86_400) as f64 + fraction;
        Some(Self {
            months: sign * months,
            days: sign * days,
            seconds: if sign < 0 { -seconds } else { seconds },
        })
    }

    fn compare(&self, other: &Self) -> Option<Ordering> {
        const DAYS: [[i64; 12]; 2] = [
            [0, 28, 59, 89, 120, 150, 181, 212, 242, 273, 303, 334],
            [0, 31, 62, 92, 123, 153, 184, 215, 245, 276, 306, 337],
        ];
        let months = self.months.checked_sub(other.months)?;
        let mut days = self.days.checked_sub(other.days)?;
        let mut seconds = self.seconds - other.seconds;
        // Each is less than a day.
        if seconds >= 86_400.0 {
            seconds -= 86_400.0;
            days += 1;
        } else if seconds <= -86_400.0 {
            seconds += 86_400.0;
            days -= 1;
        }
        let rest = days.cmp(&0).then(seconds.partial_cmp(&0.0)?);
        if months == 0 {
            return Some(rest);
        }
        let (order, months, days) = if months > 0 {
            if days >= 0 && seconds >= 0.0 {
                return Some(Ordering::Greater);
            }
            (Ordering::Greater, months, -days)
        } else {
            if days <= 0 && seconds <= 0.0 {
                return Some(Ordering::Less);
            }
            (Ordering::Less, -months, days)
        };
        let years = months / 12;
        let longest = if years == 0 {
            0
        } else {
            years.checked_mul(365)? + (years + 3) / 4
        };
        let shortest = if years == 0 { 0 } else { longest - 1 };
        let month = usize::try_from(months % 12).ok()?;
        let (shortest, longest) = (shortest + DAYS[0][month], longest + DAYS[1][month]);
        if shortest == longest && longest == days {
            Some(Ordering::Equal)
        } else if longest < days {
            Some(order.reverse())
        } else if shortest > days {
            Some(order)
        } else {
            None
        }
    }
}

fn base64(value: &str) -> Option<Value<'static>> {
    let clean: String = value.chars().filter(|&c| !is_blank(c)).collect();
    let digits = clean.trim_end_matches('=');
    let padding = clean.len() - digits.len();
    let code = |b: u8| match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    if !digits.bytes().all(|b| code(b).is_some()) {
        return None;
    }
    let last = digits.bytes().last().and_then(code).unwrap_or(0);
    let fits = match padding {
        0 => digits.len() % 4 == 0,
        1 => digits.len() % 4 == 3 && last & 3 == 0,
        2 => digits.len() % 4 == 2 && last & 15 == 0,
        _ => false,
    };
    fits.then(|| Value::Binary(digits.to_string(), digits.len() * 3 / 4))
}

fn is_uri(value: &str) -> bool {
    let mut masked: Vec<u8> = value
        .bytes()
        .map(|b| match b {
            0..=32
            | 127..
            | b'<'
            | b'>'
            | b'"'
            | b'{'
            | b'}'
            | b'|'
            | b'\\'
            | b'^'
            | b'`'
            | b'\'' => b'_',
            b => b,
        })
        .collect();
    if masked.is_empty() {
        return true;
    }
    masked.push(0);
    // SAFETY: a NUL-terminated string; the URI is freed after the check for NULL.
    unsafe {
        let uri = crate::libxml2::abi::exports_xml2::xmlParseURI(masked.as_ptr().cast());
        let valid = !uri.is_null();
        if valid {
            crate::libxml2::abi::exports_xml2::xmlFreeURI(uri);
        }
        valid
    }
}

/// Whether a name may begin with `c`: as in the fifth edition of XML 1.0.
const fn starts_name(c: char) -> bool {
    matches!(c, ':' | '_' | 'A'..='Z' | 'a'..='z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}'
        | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}'
        | '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}'
        | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}'
        | '\u{10000}'..='\u{EFFFF}')
}

const fn continues_name(c: char) -> bool {
    starts_name(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

/// `\i` of a pattern: as in the earlier editions, which is what libxml2 has there.
pub(super) fn is_name_start_char(c: char) -> bool {
    matches!(c, '_' | ':') || is_letter(u32::from(c))
}

/// `\c` of a pattern.
pub(super) fn is_name_char(c: char) -> bool {
    let code = u32::from(c);
    is_name_start_char(c)
        || matches!(c, '.' | '-')
        || is_digit(code)
        || is_combining(code)
        || is_extender(code)
}

/// Of the ASCII characters: whether they may begin (1) and continue (2) a name.
const ASCII_NAMES: [u8; 128] = {
    let mut table = [0; 128];
    let mut i = 0;
    while i < 128u8 {
        table[i as usize] = starts_name(i as char) as u8 | (continues_name(i as char) as u8) << 1;
        i += 1;
    }
    table
};

fn is_name(value: &str) -> bool {
    match value.bytes().next() {
        Some(first @ 0..128) if ASCII_NAMES[usize::from(first)] & 1 == 0 => false,
        _ => value.starts_with(starts_name) && is_nmtoken(value),
    }
}

fn is_nmtoken(value: &str) -> bool {
    let fits = |b: u8| ASCII_NAMES.get(usize::from(b)).is_some_and(|b| b & 2 != 0);
    !value.is_empty() && (value.bytes().all(fits) || value.chars().all(continues_name))
}

pub(super) fn is_nc_name(value: &str) -> bool {
    is_name(value) && !value.contains(':')
}

/// Whether `value` is a name that may have a prefix.
pub(super) fn is_qname(value: &str) -> bool {
    let (prefix, local) = value
        .split_once(':')
        .map_or((None, value), |(p, l)| (Some(p), l));
    is_nc_name(local) && prefix.is_none_or(is_nc_name)
}

fn is_language(value: &str) -> bool {
    value.split('-').enumerate().all(|(i, part)| {
        (1..=8).contains(&part.len())
            && part
                .bytes()
                .all(|b| b.is_ascii_alphabetic() || i > 0 && b.is_ascii_digit())
    })
}

/// The value of `builtin` that `text` stands for, if it does.
///
/// White space around it is skipped where libxml2 skips it. A `QName` needs `lookup`, which gives
/// the namespace of a prefix.
pub(super) fn parse<'a>(
    builtin: Builtin,
    text: &'a str,
    lookup: impl Fn(Option<&str>) -> Option<&'a str>,
) -> Option<Value<'a>> {
    use Builtin as B;
    if matches!(
        builtin,
        B::AnySimple | B::String | B::NormalizedString | B::Token
    ) {
        return Some(Value::Str(text.into()));
    }
    let value = text.trim_matches(is_blank);
    if text.ends_with(is_blank) {
        // What libxml2 doesn't expect after some values.
        let refused = match builtin {
            B::Float | B::Double => value.ends_with(['N', 'F']),
            B::DateTime => date(builtin, value)
                .is_some_and(|v| matches!(v, Value::Date(d) if d.zone.is_none())),
            B::Duration
            | B::Time
            | B::Date
            | B::GYear
            | B::GYearMonth
            | B::GMonth
            | B::GMonthDay
            | B::GDay => true,
            _ => false,
        };
        if refused {
            return None;
        }
    }
    let string = |valid: bool| valid.then(|| Value::Str(text.into()));
    match builtin {
        B::AnySimple | B::String | B::NormalizedString | B::Token => None,
        B::Language => string(is_language(&collapse(value))),
        B::Nmtoken => string(is_nmtoken(value)),
        B::Name => is_name(value).then(|| Value::Str(value.into())),
        B::NcName | B::Id | B::IdRef | B::Entity => string(is_nc_name(value)),
        B::AnyUri => string(is_uri(&collapse(value))),
        B::QName | B::Notation => {
            if !is_qname(value) {
                return None;
            }
            let (prefix, local) = value
                .split_once(':')
                .map_or((None, value), |(p, l)| (Some(p), l));
            let ns = lookup(prefix);
            if prefix.is_some() && ns.is_none() {
                return None;
            }
            Some(Value::Name(ns.map(Cow::Borrowed), local.into()))
        }
        B::Boolean => match value {
            "true" | "1" => Some(Value::Bool(true)),
            "false" | "0" => Some(Value::Bool(false)),
            _ => None,
        },
        B::Decimal => Decimal::new(value).map(Value::Decimal),
        B::Float | B::Double => float(builtin, value),
        B::Duration => Duration::new(value).map(Value::Duration),
        B::DateTime
        | B::Time
        | B::Date
        | B::GYear
        | B::GYearMonth
        | B::GMonth
        | B::GMonthDay
        | B::GDay => date(builtin, value),
        B::HexBinary => (value.len() % 2 == 0 && value.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| Value::Binary(value.to_ascii_uppercase(), value.len() / 2)),
        B::Base64Binary => base64(value),
        _ => integer(builtin, value),
    }
}

impl Value<'_> {
    /// A value of the schema, which outlives the text it was made of.
    pub(super) fn into_owned(self) -> Value<'static> {
        let own = |text: Cow<'_, str>| Cow::Owned(text.into_owned());
        match self {
            Self::Str(text) => Value::Str(own(text)),
            Self::Name(ns, local) => Value::Name(ns.map(own), own(local)),
            Self::Bool(value) => Value::Bool(value),
            Self::Decimal(d) => Value::Decimal(Decimal {
                negative: d.negative,
                integral: own(d.integral),
                fraction: own(d.fraction),
            }),
            Self::Float(value) => Value::Float(value),
            Self::Date(value) => Value::Date(value),
            Self::Duration(value) => Value::Duration(value),
            Self::Binary(text, octets) => Value::Binary(text, octets),
            Self::List(items) => Value::List(items.into_iter().map(Value::into_owned).collect()),
        }
    }

    /// How two values of a type compare; `None` where neither comes first.
    pub(super) fn compare(&self, other: &Value<'_>) -> Option<Ordering> {
        match (self, other) {
            (Self::Decimal(a), Value::Decimal(b)) => Some(a.compare(b)),
            (Self::Float(a), Value::Float(b)) => Some(match (a.is_nan(), b.is_nan()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => a.partial_cmp(b)?,
            }),
            (Self::Date(a), Value::Date(b)) => a.compare(b),
            (Self::Duration(a), Value::Duration(b)) => a.compare(b),
            _ => (self == other).then_some(Ordering::Equal),
        }
    }

    pub(super) fn equals(&self, other: &Value<'_>) -> bool {
        match (self, other) {
            (Self::List(a), Value::List(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.equals(b))
            }
            _ => self.compare(other) == Some(Ordering::Equal),
        }
    }

    /// All digits and those of the fraction, of a decimal.
    pub(super) fn digits(&self) -> Option<(usize, usize)> {
        match self {
            Self::Decimal(d) => Some((d.total_digits(), d.fraction.len())),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{collapse, parse, Builtin as B, Value};
    use std::cmp::Ordering::{Equal, Greater, Less};

    fn value(builtin: B, text: &str) -> Option<Value<'_>> {
        parse(builtin, text, |prefix| {
            (prefix == Some("p")).then_some("urn:p")
        })
    }

    /// The answers are libxml2's (`DOMDocument::schemaValidateSource()` of PHP 8.5).
    #[test]
    fn lexical_forms() {
        for (builtin, yes, no) in [
            (
                B::Decimal,
                &["5.", ".5", "-0", " 1 "][..],
                &["", ".", "+", "1e3", "1,0"][..],
            ),
            (B::Byte, &["-128", "+127", "007"], &["128", "-129", "1.0"]),
            (
                B::UnsignedLong,
                &["18446744073709551615", "-0"],
                &["18446744073709551616", "-1"],
            ),
            (
                B::Double,
                &["INF", "-INF", "NaN", "1e", "1.5E-3", ".5"],
                &["+INF", "inf", "e1", "NaN "],
            ),
            (
                B::Date,
                &["2024-02-29", "-0044-03-15Z", "12024-01-01+14:00"],
                &[
                    "2023-02-29",
                    "0000-01-01",
                    "2024-1-1",
                    "2024-01-01+14:01",
                    "012024-01-01",
                ],
            ),
            (
                B::DateTime,
                &["2024-01-01T24:00:00", "2024-01-01T23:59:59.5Z"],
                &["2024-01-01T24:00:01", "2024-01-01", "2024-01-01T10:00"],
            ),
            (B::GMonthDay, &["--02-29"], &["--02-30", "02-29"]),
            (
                B::Duration,
                &["P1Y2M3DT4H5M6.7S", "-P1D", "PT36H"],
                &["P", "1D", "P1H", "P1.5D", "PT"],
            ),
            (B::Language, &["en", "de-CH-1996"], &["", "e1", "abcdefghi"]),
            (B::NcName, &["a.b-c", "é"], &["a:b", "1a", ""]),
            (B::QName, &["a", "p:a"], &["q:a", ":a", "p:"]),
            (
                B::AnyUri,
                &["", "a b", "http://x/%20?y#z"],
                &["%", "a:b:c://["],
            ),
            (B::HexBinary, &["", "0aFF"], &["abc", "xy"]),
            (
                B::Base64Binary,
                &["", "YQ==", "Y W J j"],
                &["YQ=", "YR==", "YQ==a"],
            ),
        ] {
            for text in yes {
                assert!(value(builtin, text).is_some(), "{builtin:?} {text:?}");
            }
            for text in no {
                assert!(value(builtin, text).is_none(), "{builtin:?} {text:?}");
            }
        }
    }

    #[test]
    fn order() {
        for (builtin, a, b, order) in [
            (B::Decimal, "-1.50", "-1.5", Some(Equal)),
            (B::Decimal, "-10", "-9.99", Some(Less)),
            (B::Decimal, "100", "99.9", Some(Greater)),
            (B::Double, "INF", "1e300", Some(Greater)),
            (
                B::DateTime,
                "2024-01-01T00:00:00+02:00",
                "2023-12-31T22:00:00Z",
                Some(Equal),
            ),
            (
                B::DateTime,
                "2024-01-01T00:00:00",
                "2024-01-01T00:00:00Z",
                None,
            ),
            (B::Date, "-0001-12-31", "0001-01-01", Some(Less)),
            (B::Duration, "P1M", "P30D", None),
            (B::Duration, "P1M", "P32D", Some(Less)),
            (B::Duration, "PT60M", "PT1H", Some(Equal)),
        ] {
            let (a, b) = (value(builtin, a).unwrap(), value(builtin, b).unwrap());
            assert_eq!(a.compare(&b), order, "{a:?} {b:?}");
            assert_eq!(b.compare(&a), order.map(std::cmp::Ordering::reverse));
        }
    }

    #[test]
    fn white_space() {
        assert_eq!(collapse("  a \t\n b "), "a b");
        assert_eq!(collapse("a b"), "a b");
    }
}
