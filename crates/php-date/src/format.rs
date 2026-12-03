// Derived from php-src ext/date/php_date.c. Similarity metric to original: 13%
//   Copyright © The PHP Group and Contributors. Authors: Derick Rethans <derick@derickrethans.nl>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `date()` / `DateTime::format()` and `DateInterval::format()` (ports of
//! `date_format()` and `date_interval_format()` from `php_date.c`).

use std::sync::Arc;

use crate::dow::{
    day_of_week, day_of_year, days_in_month, is_leap, iso_day_of_week, isoweek_from_date,
};
use crate::time::{RelTime, Time, ZoneType};
use crate::tz::{TimeOffset, TzInfo};
use crate::UNSET;

/// Full month names.
pub const MON_FULL_NAMES: [&str; 12] = [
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
/// Abbreviated month names.
pub const MON_SHORT_NAMES: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
/// Full day names, Sunday first.
pub const DAY_FULL_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
/// Abbreviated day names, Sunday first.
pub const DAY_SHORT_NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// Predefined `DateTimeInterface` format constants.
pub mod formats {
    /// `DATE_ATOM`
    pub const ATOM: &str = "Y-m-d\\TH:i:sP";
    /// `DATE_COOKIE`
    pub const COOKIE: &str = "l, d-M-Y H:i:s T";
    /// `DATE_ISO8601`
    pub const ISO8601: &str = "Y-m-d\\TH:i:sO";
    /// `DATE_ISO8601_EXPANDED`
    pub const ISO8601_EXPANDED: &str = "X-m-d\\TH:i:sP";
    /// `DATE_RFC822`
    pub const RFC822: &str = "D, d M y H:i:s O";
    /// `DATE_RFC850`
    pub const RFC850: &str = "l, d-M-y H:i:s T";
    /// `DATE_RFC1036`
    pub const RFC1036: &str = "D, d M y H:i:s O";
    /// `DATE_RFC1123`
    pub const RFC1123: &str = "D, d M Y H:i:s O";
    /// `DATE_RFC7231`
    pub const RFC7231: &str = "D, d M Y H:i:s \\G\\M\\T";
    /// `DATE_RFC2822`
    pub const RFC2822: &str = "D, d M Y H:i:s O";
    /// `DATE_RFC3339`
    pub const RFC3339: &str = "Y-m-d\\TH:i:sP";
    /// `DATE_RFC3339_EXTENDED`
    pub const RFC3339_EXTENDED: &str = "Y-m-d\\TH:i:s.vP";
    /// `DATE_RSS`
    pub const RSS: &str = "D, d M Y H:i:s O";
    /// `DATE_W3C`
    pub const W3C: &str = "Y-m-d\\TH:i:sP";
}

/// English ordinal suffix for a day number (`S`).
pub fn english_suffix(number: i64) -> &'static str {
    if (10..=19).contains(&number) {
        return "th";
    }
    match number % 10 {
        1 => "st",
        2 => "nd",
        3 => "rd",
        _ => "th",
    }
}

fn month_name(m: i64, full: bool) -> &'static str {
    let idx = usize::try_from(m - 1).ok().filter(|&i| i < 12);
    match idx {
        Some(i) if full => MON_FULL_NAMES[i],
        Some(i) => MON_SHORT_NAMES[i],
        None => "",
    }
}

fn day_name(t: &Time, full: bool) -> &'static str {
    let dow = usize::try_from(day_of_week(t.y, t.m, t.d)).unwrap_or(0) % 7;
    if full {
        DAY_FULL_NAMES[dow]
    } else {
        DAY_SHORT_NAMES[dow]
    }
}

/// C's `(int)` truncation of a 64-bit value.
#[allow(clippy::cast_possible_truncation)]
fn int(v: i64) -> i32 {
    v as i32
}

/// The "offset" view of a time used by `date_format` for the `localtime`
/// case.
pub fn time_offset(t: &Time) -> TimeOffset {
    match t.zone_type {
        ZoneType::Abbr => TimeOffset {
            offset: int(t.z + t.dst * 3600),
            leap_secs: 0,
            is_dst: t.dst != 0,
            abbr: t.tz_abbr.clone().unwrap_or_default(),
            transition_time: 0,
        },
        ZoneType::Offset => {
            let offset = int(t.z);
            TimeOffset {
                offset,
                leap_secs: 0,
                is_dst: false,
                abbr: format!(
                    "GMT{}{:02}{:02}",
                    if offset < 0 { '-' } else { '+' },
                    (offset / 3600).abs(),
                    ((offset % 3600) / 60).abs()
                ),
                transition_time: 0,
            }
        }
        ZoneType::Id => match &t.tz_info {
            Some(tz) => tz.time_zone_info(t.sse),
            None => TimeOffset {
                offset: 0,
                leap_secs: 0,
                is_dst: false,
                abbr: String::new(),
                transition_time: 0,
            },
        },
        ZoneType::None => TimeOffset {
            offset: 0,
            leap_secs: 0,
            is_dst: false,
            abbr: String::new(),
            transition_time: 0,
        },
    }
}

fn abs_year(y: i64) -> u64 {
    y.unsigned_abs()
}

/// Swatch internet time (`B`) for a timestamp.
pub fn swatch_beat(sse: i64) -> i64 {
    let x = sse.wrapping_rem(86400).wrapping_add(3600);
    let mut retval = i64::from(int(sse.wrapping_sub(sse.wrapping_sub(x)).wrapping_mul(10)));
    if retval < 0 {
        retval += 864_000;
    }
    (retval / 864) % 1000
}

/// `date_format()`: format `t` according to PHP's `date()` format string.
///
/// `localtime` is `false` for `gmdate()` (and for times without a zone).
pub fn format_date(format: &[u8], t: &Time, localtime: bool) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(format.len() * 2);
    if format.is_empty() {
        return out;
    }
    // The zone's offset view is read only when a letter needs it (the
    // lookup is the dearest part of a plain date).
    let mut offset: Option<TimeOffset> = None;
    macro_rules! zone {
        () => {{
            if localtime && offset.is_none() {
                offset = Some(time_offset(t));
            }
            offset.as_ref()
        }};
    }
    let mut iso: Option<(i64, i64)> = None;
    let mut i = 0;
    while i < format.len() {
        let c = format[i];
        i += 1;
        match c {
            b'd' => push_int(&mut out, i64::from(int(t.d)), 2),
            b'D' => out.extend_from_slice(day_name(t, false).as_bytes()),
            b'j' => push_int(&mut out, i64::from(int(t.d)), 0),
            b'l' => out.extend_from_slice(day_name(t, true).as_bytes()),
            b'S' => out.extend_from_slice(english_suffix(t.d).as_bytes()),
            b'w' => push_int(&mut out, day_of_week(t.y, t.m, t.d), 0),
            b'N' => push_int(&mut out, iso_day_of_week(t.y, t.m, t.d), 0),
            b'z' => push_int(&mut out, i64::from(int(day_of_year(t.y, t.m, t.d))), 0),
            b'W' | b'o' => {
                let (w, y) = *iso.get_or_insert_with(|| isoweek_from_date(t.y, t.m, t.d));
                if c == b'W' {
                    push_int(&mut out, i64::from(int(w)), 2);
                } else {
                    push_int(&mut out, y, 0);
                }
            }
            b'F' => out.extend_from_slice(month_name(t.m, true).as_bytes()),
            b'm' => push_int(&mut out, i64::from(int(t.m)), 2),
            b'M' => out.extend_from_slice(month_name(t.m, false).as_bytes()),
            b'n' => push_int(&mut out, i64::from(int(t.m)), 0),
            b't' => push_int(&mut out, days_in_month(t.y, t.m), 0),
            b'L' => out.push(if is_leap(i64::from(int(t.y))) {
                b'1'
            } else {
                b'0'
            }),
            b'y' => push_int(&mut out, i64::from(int(t.y % 100)), 2),
            b'Y' => {
                if t.y < 0 {
                    out.push(b'-');
                }
                push_int(
                    &mut out,
                    i64::try_from(abs_year(t.y)).unwrap_or(i64::MAX),
                    4,
                );
            }
            b'x' => {
                if t.y < 0 {
                    out.push(b'-');
                } else if t.y >= 10000 {
                    out.push(b'+');
                }
                push_int(
                    &mut out,
                    i64::try_from(abs_year(t.y)).unwrap_or(i64::MAX),
                    4,
                );
            }
            b'X' => {
                out.push(if t.y < 0 { b'-' } else { b'+' });
                push_int(
                    &mut out,
                    i64::try_from(abs_year(t.y)).unwrap_or(i64::MAX),
                    4,
                );
            }
            b'a' => out.extend_from_slice(if t.h >= 12 { b"pm" } else { b"am" }),
            b'A' => out.extend_from_slice(if t.h >= 12 { b"PM" } else { b"AM" }),
            b'B' => push_int(&mut out, swatch_beat(t.sse), 3),
            b'g' => push_int(
                &mut out,
                if t.h % 12 != 0 {
                    i64::from(int(t.h % 12))
                } else {
                    12
                },
                0,
            ),
            b'G' => push_int(&mut out, i64::from(int(t.h)), 0),
            b'h' => push_int(
                &mut out,
                if t.h % 12 != 0 {
                    i64::from(int(t.h % 12))
                } else {
                    12
                },
                2,
            ),
            b'H' => push_int(&mut out, i64::from(int(t.h)), 2),
            b'i' => push_int(&mut out, i64::from(int(t.i)), 2),
            b's' => push_int(&mut out, i64::from(int(t.s)), 2),
            b'u' => push_int(&mut out, i64::from(int(t.us)), 6),
            b'v' => push_int(&mut out, i64::from(int(t.us / 1000)), 3),
            b'I' => out.push(if zone!().is_some_and(|o| o.is_dst) {
                b'1'
            } else {
                b'0'
            }),
            b'p' | b'P' | b'O' => {
                let z = zone!();
                let off = z.map_or(0, |o| o.offset);
                let is_z = c == b'p'
                    && z.is_none_or(|o| o.abbr == "UTC" || o.abbr == "Z" || o.abbr == "GMT+0000");
                if is_z {
                    out.push(b'Z');
                } else {
                    out.push(if localtime && off < 0 { b'-' } else { b'+' });
                    push_int(&mut out, i64::from((off / 3600).abs()), 2);
                    if c != b'O' {
                        out.push(b':');
                    }
                    push_int(&mut out, i64::from(((off % 3600) / 60).abs()), 2);
                }
            }
            b'T' => match zone!() {
                Some(o) => out.extend_from_slice(o.abbr.as_bytes()),
                None => out.extend_from_slice(b"GMT"),
            },
            b'e' => {
                if localtime {
                    match t.zone_type {
                        ZoneType::Id => {
                            if let Some(tz) = &t.tz_info {
                                out.extend_from_slice(tz.name.as_bytes());
                            }
                        }
                        ZoneType::Abbr => {
                            if let Some(o) = zone!() {
                                out.extend_from_slice(o.abbr.as_bytes());
                            }
                        }
                        ZoneType::Offset => {
                            let off = zone!().map_or(0, |o| o.offset);
                            out.extend_from_slice(offset_string(i64::from(off)).as_bytes());
                        }
                        ZoneType::None => {}
                    }
                } else {
                    out.extend_from_slice(b"UTC");
                }
            }
            b'Z' => push_int(&mut out, i64::from(zone!().map_or(0, |o| o.offset)), 0),
            b'c' => {
                let off = zone!().map_or(0, |o| o.offset);
                push_int(&mut out, t.y, 4);
                out.push(b'-');
                push_int(&mut out, i64::from(int(t.m)), 2);
                out.push(b'-');
                push_int(&mut out, i64::from(int(t.d)), 2);
                out.push(b'T');
                push_int(&mut out, i64::from(int(t.h)), 2);
                out.push(b':');
                push_int(&mut out, i64::from(int(t.i)), 2);
                out.push(b':');
                push_int(&mut out, i64::from(int(t.s)), 2);
                out.push(if localtime && off < 0 { b'-' } else { b'+' });
                push_int(&mut out, i64::from((off / 3600).abs()), 2);
                out.push(b':');
                push_int(&mut out, i64::from(((off % 3600) / 60).abs()), 2);
            }
            b'r' => {
                let off = zone!().map_or(0, |o| o.offset);
                out.extend_from_slice(day_name(t, false).as_bytes());
                out.extend_from_slice(b", ");
                push_int(&mut out, i64::from(int(t.d)), 2);
                out.push(b' ');
                out.extend_from_slice(month_name(t.m, false).as_bytes());
                out.push(b' ');
                push_int(&mut out, t.y, 4);
                out.push(b' ');
                push_int(&mut out, i64::from(int(t.h)), 2);
                out.push(b':');
                push_int(&mut out, i64::from(int(t.i)), 2);
                out.push(b':');
                push_int(&mut out, i64::from(int(t.s)), 2);
                out.push(b' ');
                out.push(if localtime && off < 0 { b'-' } else { b'+' });
                push_int(&mut out, i64::from((off / 3600).abs()), 2);
                push_int(&mut out, i64::from(((off % 3600) / 60).abs()), 2);
            }
            b'U' => push_int(&mut out, t.sse, 0),
            b'\\' => {
                out.push(format.get(i).copied().unwrap_or(0));
                i += 1;
            }
            other => out.push(other),
        }
    }
    out
}

/// Append `v` in decimal, zero padded to `width` characters (a minus sign
/// counts, as in Rust's `{:0N}` and C's `%0Nd`).
#[allow(clippy::cast_possible_truncation)]
fn push_int(out: &mut Vec<u8>, v: i64, width: usize) {
    let mut digits = [0u8; 20];
    let mut n = v.unsigned_abs();
    let mut pos = digits.len();
    loop {
        pos -= 1;
        digits[pos] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    let len = digits.len() - pos;
    if v < 0 {
        out.push(b'-');
    }
    for _ in len + usize::from(v < 0)..width {
        out.push(b'0');
    }
    out.extend_from_slice(&digits[pos..]);
}

/// [`format_date`] for `&str` formats, returning a `String` (lossy only if
/// the format itself contains invalid UTF-8 escapes).
pub fn format(format: &str, t: &Time, localtime: bool) -> String {
    String::from_utf8_lossy(&format_date(format.as_bytes(), t, localtime)).into_owned()
}

/// `gmdate($format, $ts)`.
pub fn date_gmt(format: &str, ts: i64) -> String {
    let t = Time::from_gmt(ts);
    self::format(format, &t, false)
}

/// `date($format, $ts)` in zone `tz`.
pub fn date_local(format: &str, ts: i64, tz: &Arc<TzInfo>) -> String {
    let t = Time::from_timestamp_in(ts, tz);
    self::format(format, &t, true)
}

/// `+HH:MM` (or `+HH:MM:SS` when there are seconds) for a UTC offset, as
/// used for offset-type timezone names (`date_create_tz_offset_str`).
pub fn offset_string(offset: i64) -> String {
    let seconds = offset % 60;
    let sign = if offset < 0 { '-' } else { '+' };
    let h = (offset / 3600).abs();
    let m = ((offset % 3600) / 60).abs();
    if seconds == 0 {
        format!("{sign}{h:02}:{m:02}")
    } else {
        format!("{sign}{h:02}:{m:02}:{:02}", seconds.abs())
    }
}

/// `DateInterval::format()`.
pub fn format_interval(format: &[u8], t: &RelTime) -> Vec<u8> {
    let mut out = Vec::with_capacity(format.len() * 2);
    let mut have_spec = false;
    for &c in format {
        if have_spec {
            let s = match c {
                b'Y' => format!("{:02}", int(t.y)),
                b'y' => format!("{}", int(t.y)),
                b'M' => format!("{:02}", int(t.m)),
                b'm' => format!("{}", int(t.m)),
                b'D' => format!("{:02}", int(t.d)),
                b'd' => format!("{}", int(t.d)),
                b'H' => format!("{:02}", int(t.h)),
                b'h' => format!("{}", int(t.h)),
                b'I' => format!("{:02}", int(t.i)),
                b'i' => format!("{}", int(t.i)),
                b'S' => format!("{:02}", t.s),
                b's' => format!("{}", t.s),
                b'F' => format!("{:06}", t.us),
                b'f' => format!("{}", t.us),
                b'a' => {
                    if i64::from(int(t.days)) == UNSET {
                        "(unknown)".to_string()
                    } else {
                        format!("{}", int(t.days))
                    }
                }
                b'r' => (if t.invert != 0 { "-" } else { "" }).to_string(),
                b'R' => (if t.invert != 0 { "-" } else { "+" }).to_string(),
                b'%' => "%".to_string(),
                other => {
                    out.push(b'%');
                    out.push(other);
                    have_spec = false;
                    continue;
                }
            };
            out.extend_from_slice(s.as_bytes());
            have_spec = false;
        } else if c == b'%' {
            have_spec = true;
        } else {
            out.push(c);
        }
    }
    out
}

/// The `struct tm` view `strftime()` works on.
#[derive(Debug, Clone)]
struct Tm {
    year: i64,
    mon: i64,
    mday: i64,
    hour: i64,
    min: i64,
    sec: i64,
    wday: i64,
    yday: i64,
    gmtoff: i64,
    zone: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pad {
    Default,
    None,
    Space,
    Zero,
}

fn push_padded(out: &mut Vec<u8>, s: &[u8], width: usize, pad: Pad) {
    let fill = if pad == Pad::Zero { b'0' } else { b' ' };
    for _ in s.len()..width {
        out.push(fill);
    }
    out.extend_from_slice(s);
}

/// glibc's `DO_NUMBER` / `DO_YEARISH` padding.
fn push_number(
    out: &mut Vec<u8>,
    v: i64,
    digits: usize,
    width: Option<usize>,
    pad: Pad,
    default_pad: Pad,
) {
    let pad = match pad {
        Pad::Default if default_pad == Pad::None && width.is_some() => Pad::Zero,
        Pad::Default => default_pad,
        p => p,
    };
    let neg = v < 0;
    let mag = v.unsigned_abs().to_string();
    let (fill, min) = match (pad, width) {
        (Pad::None, None) => (b'0', 0),
        (Pad::None | Pad::Space, Some(w)) => (b' ', w),
        (Pad::Space, None) => (b' ', digits),
        (_, Some(w)) => (b'0', w),
        (_, None) => (b'0', digits),
    };
    let len = mag.len() + usize::from(neg);
    if fill == b'0' {
        if neg {
            out.push(b'-');
        }
        for _ in len..min {
            out.push(b'0');
        }
    } else {
        for _ in len..min {
            out.push(b' ');
        }
        if neg {
            out.push(b'-');
        }
    }
    out.extend_from_slice(mag.as_bytes());
}

fn strftime_into(out: &mut Vec<u8>, format: &[u8], tm: &Tm) {
    let mut i = 0;
    while i < format.len() {
        if format[i] != b'%' {
            out.push(format[i]);
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        let mut pad = Pad::Default;
        let (mut upcase, mut swapcase) = (false, false);
        while let Some(&c) = format.get(i) {
            match c {
                b'_' => pad = Pad::Space,
                b'-' => pad = Pad::None,
                b'0' => pad = Pad::Zero,
                b'^' => upcase = true,
                b'#' => swapcase = true,
                _ => break,
            }
            i += 1;
        }
        let mut width: Option<usize> = None;
        while let Some(&c) = format.get(i).filter(|c| c.is_ascii_digit()) {
            width = Some(width.unwrap_or(0) * 10 + usize::from(c - b'0'));
            i += 1;
        }
        if matches!(format.get(i), Some(b'E' | b'O')) {
            i += 1;
        }
        let Some(&conv) = format.get(i) else {
            out.extend_from_slice(&format[start..]);
            break;
        };
        i += 1;
        let text = |out: &mut Vec<u8>, s: &str, lower_on_swap: bool| {
            let mut b = s.as_bytes().to_vec();
            if upcase || (swapcase && !lower_on_swap) {
                b.make_ascii_uppercase();
            } else if swapcase {
                b.make_ascii_lowercase();
            }
            push_padded(
                out,
                &b,
                width.unwrap_or(0),
                if pad == Pad::Zero {
                    Pad::Zero
                } else {
                    Pad::Space
                },
            );
        };
        let mon_idx = usize::try_from(tm.mon).ok().filter(|&m| m < 12);
        let wday_idx = usize::try_from(tm.wday).ok().filter(|&d| d < 7);
        let year = tm.year + 1900;
        let hour12 = if tm.hour % 12 == 0 { 12 } else { tm.hour % 12 };
        let iso = || {
            let (w, y) = isoweek_from_date(year, tm.mon + 1, tm.mday);
            (w, y)
        };
        let sub = |out: &mut Vec<u8>, f: &[u8]| {
            let mut tmp = Vec::new();
            strftime_into(&mut tmp, f, tm);
            if upcase {
                tmp.make_ascii_uppercase();
            }
            push_padded(
                out,
                &tmp,
                width.unwrap_or(0),
                if pad == Pad::Zero {
                    Pad::Zero
                } else {
                    Pad::Space
                },
            );
        };
        match conv {
            b'a' => text(out, wday_idx.map_or("?", |d| DAY_SHORT_NAMES[d]), false),
            b'A' => text(out, wday_idx.map_or("?", |d| DAY_FULL_NAMES[d]), false),
            b'b' | b'h' => text(out, mon_idx.map_or("?", |m| MON_SHORT_NAMES[m]), false),
            b'B' => text(out, mon_idx.map_or("?", |m| MON_FULL_NAMES[m]), false),
            b'p' => text(out, if tm.hour >= 12 { "PM" } else { "AM" }, true),
            b'P' => text(out, if tm.hour >= 12 { "pm" } else { "am" }, false),
            b'Z' => text(out, &tm.zone, true),
            b'%' => text(out, "%", false),
            b'n' => text(out, "\n", false),
            b't' => text(out, "\t", false),
            b'c' => sub(out, b"%a %b %e %H:%M:%S %Y"),
            b'D' | b'x' => sub(out, b"%m/%d/%y"),
            b'F' => sub(out, b"%Y-%m-%d"),
            b'r' => sub(out, b"%I:%M:%S %p"),
            b'R' => sub(out, b"%H:%M"),
            b'T' | b'X' => sub(out, b"%H:%M:%S"),
            b'C' => push_number(out, year.div_euclid(100), 1, width, pad, Pad::None),
            b'Y' => push_number(out, year, 1, width, pad, Pad::None),
            b'G' => push_number(out, iso().1, 1, width, pad, Pad::None),
            b'y' => push_number(out, year.rem_euclid(100), 2, width, pad, Pad::Zero),
            b'g' => push_number(out, iso().1.rem_euclid(100), 2, width, pad, Pad::Zero),
            b'V' => push_number(out, iso().0, 2, width, pad, Pad::Zero),
            b'd' => push_number(out, tm.mday, 2, width, pad, Pad::Zero),
            b'e' => push_number(out, tm.mday, 2, width, pad, Pad::Space),
            b'H' => push_number(out, tm.hour, 2, width, pad, Pad::Zero),
            b'k' => push_number(out, tm.hour, 2, width, pad, Pad::Space),
            b'I' => push_number(out, hour12, 2, width, pad, Pad::Zero),
            b'l' => push_number(out, hour12, 2, width, pad, Pad::Space),
            b'j' => push_number(out, tm.yday + 1, 3, width, pad, Pad::Zero),
            b'm' => push_number(out, tm.mon + 1, 2, width, pad, Pad::Zero),
            b'M' => push_number(out, tm.min, 2, width, pad, Pad::Zero),
            b'S' => push_number(out, tm.sec, 2, width, pad, Pad::Zero),
            b'u' => push_number(out, (tm.wday + 6) % 7 + 1, 1, width, pad, Pad::Zero),
            b'w' => push_number(out, tm.wday, 1, width, pad, Pad::Zero),
            b'U' => push_number(out, (tm.yday - tm.wday + 7) / 7, 2, width, pad, Pad::Zero),
            b'W' => push_number(
                out,
                (tm.yday - (tm.wday + 6) % 7 + 7) / 7,
                2,
                width,
                pad,
                Pad::Zero,
            ),
            b's' => {
                let v =
                    crate::time::ymdhis_to_sse(year, tm.mon + 1, tm.mday, tm.hour, tm.min, tm.sec);
                push_number(out, v, 1, width, pad, Pad::None);
            }
            b'z' => {
                let diff = tm.gmtoff;
                out.push(if diff < 0 { b'-' } else { b'+' });
                let d = diff.abs();
                let v = (d / 3600) * 100 + (d / 60) % 60;
                push_number(
                    out,
                    v,
                    4,
                    width.map(|w| w.saturating_sub(1)),
                    Pad::Zero,
                    Pad::Zero,
                );
            }
            _ => out.extend_from_slice(&format[start..i]),
        }
    }
}

/// `strftime()` (`tz` = default zone) / `gmstrftime()` (`tz` = `None`) in
/// the C locale, following glibc's conversions and flags. `None` means
/// PHP returns `false` (empty format or empty result).
///
/// `%s` assumes the process timezone is UTC (glibc consults `TZ`).
pub fn strftime(format: &[u8], ts: i64, tz: Option<&Arc<TzInfo>>) -> Option<Vec<u8>> {
    if format.is_empty() {
        return None;
    }
    let (t, gmtoff, zone) = match tz {
        Some(tz) => {
            let t = Time::from_timestamp_in(ts, tz);
            let off = tz.time_zone_info(ts);
            (t, i64::from(off.offset), off.abbr)
        }
        None => (Time::from_gmt(ts), 0, "GMT".to_string()),
    };
    let tm = Tm {
        year: t.y - 1900,
        mon: t.m - 1,
        mday: t.d,
        hour: t.h,
        min: t.i,
        sec: t.s,
        wday: day_of_week(t.y, t.m, t.d),
        yday: day_of_year(t.y, t.m, t.d),
        gmtoff,
        zone,
    };
    let mut out = Vec::new();
    strftime_into(&mut out, format, &tm);
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tz;

    #[test]
    fn gmdate_basics() {
        assert_eq!(date_gmt("Y-m-d H:i:s", 0), "1970-01-01 00:00:00");
        assert_eq!(
            date_gmt("D, d M Y H:i:s O", 1_234_567_890),
            "Fri, 13 Feb 2009 23:31:30 +0000"
        );
        assert_eq!(date_gmt("c", 1_234_567_890), "2009-02-13T23:31:30+00:00");
        assert_eq!(
            date_gmt("r", 1_234_567_890),
            "Fri, 13 Feb 2009 23:31:30 +0000"
        );
        assert_eq!(date_gmt("T e P p Z I", 0), "GMT UTC +00:00 Z 0 0");
        assert_eq!(date_gmt("\\Y\\m\\d", 0), "Ymd");
        assert_eq!(
            date_gmt("jS F, l z t L N w W o", 1_234_567_890),
            "13th February, Friday 43 28 0 5 5 07 2009"
        );
        assert_eq!(date_gmt("B", 0), "041");
        assert_eq!(date_gmt("g G h H a A", 13 * 3600), "1 13 01 13 pm PM");
        assert_eq!(date_gmt("x X", 0), "1970 +1970");
        assert_eq!(format_date(b"\\", &Time::from_gmt(0), false), b"\0");
    }

    #[test]
    fn local_date() {
        let tz = tz::get("Europe/Amsterdam").unwrap();
        assert_eq!(
            date_local("Y-m-d H:i:s T e P O Z I U", 1_121_373_041, &tz),
            "2005-07-14 22:30:41 CEST Europe/Amsterdam +02:00 +0200 7200 1 1121373041"
        );
    }

    // Expected values from php8.5.
    #[test]
    fn local_date_every_letter_and_negative_years() {
        let tz = tz::get("Europe/Paris").unwrap();
        assert_eq!(
            date_local(
                "d D j l S w N z W o F m M n t L y Y a A B g G h H i s u v I O P p T e Z c r U",
                1_700_000_000,
                &tz
            ),
            "14 Tue 14 Tuesday th 2 2 317 46 2023 November 11 Nov 11 30 0 23 2023 pm PM 967 11 23 11 23 13 20 000000 000 0 +0100 +01:00 +01:00 CET Europe/Paris 3600 2023-11-14T23:13:20+01:00 Tue, 14 Nov 2023 23:13:20 +0100 1700000000"
        );
        assert_eq!(
            date_local("Y-m-d \\Y\\\\ x X c", -62_200_000_000, &tz),
            "-0002-12-17 Y\\ -0002 -0002 -002-12-17T14:22:41+00:09"
        );
    }

    #[test]
    fn offsets_and_suffixes() {
        assert_eq!(offset_string(3600), "+01:00");
        assert_eq!(offset_string(-19800), "-05:30");
        assert_eq!(offset_string(3601), "+01:00:01");
        assert_eq!(english_suffix(1), "st");
        assert_eq!(english_suffix(11), "th");
        assert_eq!(english_suffix(22), "nd");
        assert_eq!(english_suffix(23), "rd");
    }

    #[test]
    fn strftime_c_locale() {
        let f = |fmt: &str, ts: i64| {
            String::from_utf8(strftime(fmt.as_bytes(), ts, None).unwrap()).unwrap()
        };
        assert_eq!(
            f("[%Y][%C][%y][%G][%g][%F][%D][%10Y][%_5m][%-d][%^a][%#B][%q][%Ec][%Oy][%+][%5%][%-5H][%P][%k][%l][%e][%U][%W][%V][%z][%Z]", -30_000_000_000),
            "[1019][10][19][1019][19][1019-05-04][05/04/19][0000001019][    5][4][TUE][MAY][%q][Tue May  4 18:40:00 1019][19][%+][    %][   18][pm][18][ 6][ 4][18][18][18][+0000][GMT]"
        );
        assert_eq!(
            f("[%Y][%C][%y][%10Y]", -63_000_000_000),
            "[-27][-1][73][-000000027]"
        );
        assert_eq!(
            f("[%Y][%C][%y][%G][%g]", -62_000_000_000),
            "[5][0][05][5][05]"
        );
        assert!(strftime(b"", 0, None).is_none());
        let tz = tz::get("America/New_York").unwrap();
        assert_eq!(
            String::from_utf8(strftime(b"%z %Z %H", 0, Some(&tz)).unwrap()).unwrap(),
            "-0500 EST 19"
        );
    }

    #[test]
    fn interval_format() {
        let r = RelTime {
            y: 1,
            m: 2,
            d: 3,
            h: 4,
            i: 5,
            s: 6,
            us: 7,
            days: UNSET,
            invert: 1,
            ..RelTime::default()
        };
        assert_eq!(
            format_interval(
                b"%y %Y %m %M %d %D %h %H %i %I %s %S %f %F %a %r %R %% %z",
                &r
            ),
            b"1 01 2 02 3 03 4 04 5 05 6 06 7 000007 (unknown) - - % %z".to_vec()
        );
    }
}
