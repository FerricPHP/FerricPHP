// Derived from php-src ext/date/php_date.c. Similarity metric to original: 13%
//   Copyright © The PHP Group and Contributors. Authors: Derick Rethans <derick@derickrethans.nl>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `date()` / `DateTime::format()` and `DateInterval::format()` (ports of
//! `date_format()` and `date_interval_format()` from `php_date.c`).

use std::sync::Arc;

use php_runtime::string::ZStrBuilder;
use php_runtime::ZStr;

use crate::dow::{
    day_of_week, day_of_year, days_in_month, is_leap, iso_day_of_week, isoweek_from_date,
};
use crate::time::{unixtime2ymdhis, RelTime, Time, ZoneType};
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

fn day_name_ymd(y: i64, m: i64, d: i64, full: bool) -> &'static str {
    let dow = usize::try_from(day_of_week(y, m, d)).unwrap_or(0) % 7;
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

/// The abbreviation of a [`BorrowedOffset`].
#[derive(Clone, Copy)]
enum BorrowedAbbr<'a> {
    /// The zone's or the time's own.
    Name(&'a str),
    /// `GMT±HHMM`, what a fixed UTC offset (in seconds) is called.
    Gmt(i32),
}

impl BorrowedAbbr<'_> {
    /// Whether `p` writes `Z` for it: it is `UTC`, `Z` or `GMT+0000`.
    fn is_utc(self) -> bool {
        match self {
            Self::Name(name) => matches!(name, "UTC" | "Z" | "GMT+0000"),
            Self::Gmt(offset) => (0..60).contains(&offset),
        }
    }

    fn push_to<S: ByteSink>(self, out: &mut S) {
        match self {
            Self::Name(name) => out.push_bytes(name.as_bytes()),
            Self::Gmt(offset) => {
                out.push_bytes(if offset < 0 { b"GMT-" } else { b"GMT+" });
                push_2d(out, i64::from((offset / 3600).abs()));
                push_2d(out, i64::from(((offset % 3600) / 60).abs()));
            }
        }
    }
}

/// [`TimeOffset`] without the owned abbreviation.
#[derive(Clone, Copy)]
struct BorrowedOffset<'a> {
    offset: i32,
    is_dst: bool,
    abbr: BorrowedAbbr<'a>,
}

/// [`time_offset`] without allocating.
fn borrowed_time_offset(t: &Time) -> BorrowedOffset<'_> {
    let none = BorrowedOffset {
        offset: 0,
        is_dst: false,
        abbr: BorrowedAbbr::Name(""),
    };
    match t.zone_type {
        ZoneType::Abbr => BorrowedOffset {
            offset: int(t.z + t.dst * 3600),
            is_dst: t.dst != 0,
            abbr: BorrowedAbbr::Name(t.tz_abbr.as_deref().unwrap_or_default()),
        },
        ZoneType::Offset => {
            let offset = int(t.z);
            BorrowedOffset {
                offset,
                is_dst: false,
                abbr: BorrowedAbbr::Gmt(offset),
            }
        }
        ZoneType::Id => t.tz_info.as_ref().map_or(none, |tz| {
            let (offset, is_dst, abbr) = tz.zone_at(t.sse);
            BorrowedOffset {
                offset,
                is_dst,
                abbr: BorrowedAbbr::Name(abbr),
            }
        }),
        ZoneType::None => none,
    }
}

/// Where [`format_fields_into`] takes the zone letters from.
#[derive(Clone, Copy)]
enum ZoneSource<'a> {
    /// No local time (`gmdate()`).
    Gmt,
    /// A named zone whose offset is already known.
    ResolvedId {
        tz_name: &'a str,
        info: BorrowedOffset<'a>,
    },
    /// The time's own zone, looked up when a letter first needs it.
    Time(&'a Time),
}

/// Output sink shared by the `Vec<u8>` and stack-buffered [`ZStr`] formatters.
trait ByteSink {
    fn push_byte(&mut self, b: u8);
    fn push_bytes(&mut self, s: &[u8]);
}

impl ByteSink for Vec<u8> {
    #[inline]
    fn push_byte(&mut self, b: u8) {
        self.push(b);
    }

    #[inline]
    fn push_bytes(&mut self, s: &[u8]) {
        self.extend_from_slice(s);
    }
}

/// The bytes [`StackZStrSink`] holds on the stack: more than any of the
/// `DATE_*` formats writes.
const STACK_BYTES: usize = 64;

/// A sink on the stack that ends up as a [`ZStr`]: up to [`STACK_BYTES`]
/// bytes become the string directly (without a block when it is short enough
/// to be inline), more go on in a [`ZStrBuilder`], whose block the string
/// keeps.
struct StackZStrSink {
    buf: [u8; STACK_BYTES],
    len: usize,
    /// Everything once `buf` was too small; no capacity before that.
    spill: ZStrBuilder,
}

impl StackZStrSink {
    const fn new() -> Self {
        Self {
            buf: [0; STACK_BYTES],
            len: 0,
            spill: ZStrBuilder::new(),
        }
    }

    #[cold]
    #[inline(never)]
    fn spill_bytes(&mut self, s: &[u8]) {
        if self.spill.capacity() == 0 {
            self.spill = ZStrBuilder::with_capacity((self.len + s.len()).max(2 * STACK_BYTES));
            self.spill.push_bytes(&self.buf[..self.len]);
        }
        self.spill.push_bytes(s);
    }

    fn finish(self) -> ZStr {
        if self.spill.capacity() == 0 {
            ZStr::new(&self.buf[..self.len])
        } else {
            self.spill.finish()
        }
    }
}

impl ByteSink for StackZStrSink {
    #[inline]
    fn push_byte(&mut self, b: u8) {
        self.push_bytes(&[b]);
    }

    #[inline]
    fn push_bytes(&mut self, s: &[u8]) {
        let end = self.len + s.len();
        if self.spill.capacity() == 0 && end <= STACK_BYTES {
            self.buf[self.len..end].copy_from_slice(s);
            self.len = end;
        } else {
            self.spill_bytes(s);
        }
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

/// `date_format()` of broken-down fields (`y` to `us`) and their timestamp.
fn format_fields_into<'a, S: ByteSink>(
    out: &mut S,
    format: &[u8],
    y: i64,
    m: i64,
    d: i64,
    h: i64,
    min: i64,
    s: i64,
    us: i64,
    sse: i64,
    zone_src: ZoneSource<'a>,
) {
    if format.is_empty() {
        return;
    }
    let localtime = !matches!(zone_src, ZoneSource::Gmt);
    // The zone's offset view is read only when a letter needs it (the
    // lookup is the dearest part of a plain date).
    let mut offset: Option<BorrowedOffset<'a>> = match zone_src {
        ZoneSource::ResolvedId { info, .. } => Some(info),
        ZoneSource::Gmt | ZoneSource::Time(_) => None,
    };
    macro_rules! zone {
        () => {{
            if let ZoneSource::Time(t) = zone_src {
                if offset.is_none() {
                    offset = Some(borrowed_time_offset(t));
                }
            }
            offset.as_ref()
        }};
    }
    let mut iso: Option<(i64, i64)> = None;
    let mut idx = 0;
    while idx < format.len() {
        let c = format[idx];
        idx += 1;
        match c {
            b'd' => push_2d(out, i64::from(int(d))),
            b'D' => out.push_bytes(day_name_ymd(y, m, d, false).as_bytes()),
            b'j' => push_int(out, i64::from(int(d)), 0),
            b'l' => out.push_bytes(day_name_ymd(y, m, d, true).as_bytes()),
            b'S' => out.push_bytes(english_suffix(d).as_bytes()),
            b'w' => push_int(out, day_of_week(y, m, d), 0),
            b'N' => push_int(out, iso_day_of_week(y, m, d), 0),
            b'z' => push_int(out, i64::from(int(day_of_year(y, m, d))), 0),
            b'W' | b'o' => {
                let (w, oy) = *iso.get_or_insert_with(|| isoweek_from_date(y, m, d));
                if c == b'W' {
                    push_2d(out, i64::from(int(w)));
                } else {
                    push_int(out, oy, 0);
                }
            }
            b'F' => out.push_bytes(month_name(m, true).as_bytes()),
            b'm' => push_2d(out, i64::from(int(m))),
            b'M' => out.push_bytes(month_name(m, false).as_bytes()),
            b'n' => push_int(out, i64::from(int(m)), 0),
            b't' => push_int(out, days_in_month(y, m), 0),
            b'L' => out.push_byte(if is_leap(i64::from(int(y))) {
                b'1'
            } else {
                b'0'
            }),
            b'y' => push_2d(out, i64::from(int(y % 100))),
            b'Y' => {
                if y < 0 {
                    out.push_byte(b'-');
                }
                push_4d(out, i64::try_from(abs_year(y)).unwrap_or(i64::MAX));
            }
            b'x' => {
                if y < 0 {
                    out.push_byte(b'-');
                } else if y >= 10000 {
                    out.push_byte(b'+');
                }
                push_4d(out, i64::try_from(abs_year(y)).unwrap_or(i64::MAX));
            }
            b'X' => {
                out.push_byte(if y < 0 { b'-' } else { b'+' });
                push_4d(out, i64::try_from(abs_year(y)).unwrap_or(i64::MAX));
            }
            b'a' => out.push_bytes(if h >= 12 { b"pm" } else { b"am" }),
            b'A' => out.push_bytes(if h >= 12 { b"PM" } else { b"AM" }),
            b'B' => push_int(out, swatch_beat(sse), 3),
            b'g' => push_int(
                out,
                if h % 12 != 0 {
                    i64::from(int(h % 12))
                } else {
                    12
                },
                0,
            ),
            b'G' => push_int(out, i64::from(int(h)), 0),
            b'h' => push_2d(
                out,
                if h % 12 != 0 {
                    i64::from(int(h % 12))
                } else {
                    12
                },
            ),
            b'H' => push_2d(out, i64::from(int(h))),
            b'i' => push_2d(out, i64::from(int(min))),
            b's' => push_2d(out, i64::from(int(s))),
            b'u' => push_int(out, i64::from(int(us)), 6),
            b'v' => push_int(out, i64::from(int(us / 1000)), 3),
            b'I' => out.push_byte(if zone!().is_some_and(|o| o.is_dst) {
                b'1'
            } else {
                b'0'
            }),
            b'p' | b'P' | b'O' => {
                let z = zone!();
                let off = z.map_or(0, |o| o.offset);
                if c == b'p' && z.is_none_or(|o| o.abbr.is_utc()) {
                    out.push_byte(b'Z');
                } else {
                    out.push_byte(if localtime && off < 0 { b'-' } else { b'+' });
                    push_2d(out, i64::from((off / 3600).abs()));
                    if c != b'O' {
                        out.push_byte(b':');
                    }
                    push_2d(out, i64::from(((off % 3600) / 60).abs()));
                }
            }
            b'T' => match zone!() {
                Some(o) => o.abbr.push_to(out),
                None => out.push_bytes(b"GMT"),
            },
            b'e' => match zone_src {
                ZoneSource::Gmt => out.push_bytes(b"UTC"),
                ZoneSource::ResolvedId { tz_name, .. } => out.push_bytes(tz_name.as_bytes()),
                ZoneSource::Time(t) => match t.zone_type {
                    ZoneType::Id => {
                        if let Some(tz) = &t.tz_info {
                            out.push_bytes(tz.name.as_bytes());
                        }
                    }
                    ZoneType::Abbr => {
                        if let Some(o) = zone!() {
                            o.abbr.push_to(out);
                        }
                    }
                    ZoneType::Offset => {
                        let off = zone!().map_or(0, |o| o.offset);
                        push_offset_string(out, i64::from(off));
                    }
                    ZoneType::None => {}
                },
            },
            b'Z' => push_int(out, i64::from(zone!().map_or(0, |o| o.offset)), 0),
            b'c' => {
                let off = zone!().map_or(0, |o| o.offset);
                push_4d(out, y);
                out.push_byte(b'-');
                push_2d(out, i64::from(int(m)));
                out.push_byte(b'-');
                push_2d(out, i64::from(int(d)));
                out.push_byte(b'T');
                push_2d(out, i64::from(int(h)));
                out.push_byte(b':');
                push_2d(out, i64::from(int(min)));
                out.push_byte(b':');
                push_2d(out, i64::from(int(s)));
                out.push_byte(if localtime && off < 0 { b'-' } else { b'+' });
                push_2d(out, i64::from((off / 3600).abs()));
                out.push_byte(b':');
                push_2d(out, i64::from(((off % 3600) / 60).abs()));
            }
            b'r' => {
                let off = zone!().map_or(0, |o| o.offset);
                out.push_bytes(day_name_ymd(y, m, d, false).as_bytes());
                out.push_bytes(b", ");
                push_2d(out, i64::from(int(d)));
                out.push_byte(b' ');
                out.push_bytes(month_name(m, false).as_bytes());
                out.push_byte(b' ');
                push_4d(out, y);
                out.push_byte(b' ');
                push_2d(out, i64::from(int(h)));
                out.push_byte(b':');
                push_2d(out, i64::from(int(min)));
                out.push_byte(b':');
                push_2d(out, i64::from(int(s)));
                out.push_byte(b' ');
                out.push_byte(if localtime && off < 0 { b'-' } else { b'+' });
                push_2d(out, i64::from((off / 3600).abs()));
                push_2d(out, i64::from(((off % 3600) / 60).abs()));
            }
            b'U' => push_int(out, sse, 0),
            b'\\' => {
                out.push_byte(format.get(idx).copied().unwrap_or(0));
                idx += 1;
            }
            other => out.push_byte(other),
        }
    }
}

/// `date()` of `ts` in `tz`, or `gmdate()` without one: what
/// [`format_fields_into`] writes for `Time::from_timestamp_in(ts, tz)` or
/// `Time::from_gmt(ts)`, with one transition lookup and no [`Time`].
fn format_timestamp_into<S: ByteSink>(out: &mut S, format: &[u8], ts: i64, tz: Option<&TzInfo>) {
    let Some(tz) = tz else {
        let (y, m, d, h, i, s) = unixtime2ymdhis(ts);
        format_fields_into(out, format, y, m, d, h, i, s, 0, ts, ZoneSource::Gmt);
        return;
    };
    // (A zone without a type for `ts` leaves the `Time` all zero.)
    let (sse, (y, m, d, h, i, s), (offset, is_dst, abbr)) = match tz.local_info(ts) {
        Some(info) => (
            ts,
            unixtime2ymdhis(ts.wrapping_add(i64::from(info.0))),
            info,
        ),
        None => (0, (0, 0, 0, 0, 0, 0), tz.zone_at(0)),
    };
    let zone = ZoneSource::ResolvedId {
        tz_name: &tz.name,
        info: BorrowedOffset {
            offset,
            is_dst,
            abbr: BorrowedAbbr::Name(abbr),
        },
    };
    format_fields_into(out, format, y, m, d, h, i, s, 0, sse, zone);
}

/// [`format_fields_into`] of the fields of `t`.
fn format_time_into<S: ByteSink>(out: &mut S, format: &[u8], t: &Time, localtime: bool) {
    let zone = if localtime {
        ZoneSource::Time(t)
    } else {
        ZoneSource::Gmt
    };
    format_fields_into(out, format, t.y, t.m, t.d, t.h, t.i, t.s, t.us, t.sse, zone);
}

/// `date_format()`: format `t` according to PHP's `date()` format string.
///
/// `localtime` is `false` for `gmdate()` (and for times without a zone).
pub fn format_date(format: &[u8], t: &Time, localtime: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(format.len() * 2);
    format_time_into(&mut out, format, t, localtime);
    out
}

/// [`format_date`] as a PHP string, without an intermediate buffer on the
/// heap.
pub fn format_date_to_zstr(format: &[u8], t: &Time, localtime: bool) -> ZStr {
    let mut sink = StackZStrSink::new();
    format_time_into(&mut sink, format, t, localtime);
    sink.finish()
}

/// `date($format, $ts)` in `tz`, or `gmdate($format, $ts)` without one, as a
/// PHP string: [`format_date`] of `Time::from_timestamp_in(ts, tz)` or
/// `Time::from_gmt(ts)`, without building either.
pub fn format_timestamp_into_zstr(format: &[u8], ts: i64, tz: Option<&TzInfo>) -> ZStr {
    let mut sink = StackZStrSink::new();
    format_timestamp_into(&mut sink, format, ts, tz);
    sink.finish()
}

/// [`format_timestamp_into_zstr`] as a `Vec`.
pub fn format_timestamp_into_vec(format: &[u8], ts: i64, tz: Option<&TzInfo>) -> Vec<u8> {
    let mut out = Vec::with_capacity(format.len() * 2);
    format_timestamp_into(&mut out, format, ts, tz);
    out
}

/// [`push_int`] of width 2, short for the two-digit values.
#[inline]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn push_2d<S: ByteSink>(out: &mut S, v: i64) {
    if (0..100).contains(&v) {
        let n = v as u8;
        out.push_bytes(&[b'0' + n / 10, b'0' + n % 10]);
    } else {
        push_int(out, v, 2);
    }
}

/// [`push_int`] of width 4, short for the four-digit years.
#[inline]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn push_4d<S: ByteSink>(out: &mut S, v: i64) {
    if (0..10000).contains(&v) {
        let n = v as u32;
        out.push_bytes(&[
            b'0' + (n / 1000) as u8,
            b'0' + ((n / 100) % 10) as u8,
            b'0' + ((n / 10) % 10) as u8,
            b'0' + (n % 10) as u8,
        ]);
    } else {
        push_int(out, v, 4);
    }
}

/// Append `v` in decimal, zero padded to `width` characters (a minus sign
/// counts, as in Rust's `{:0N}` and C's `%0Nd`).
#[allow(clippy::cast_possible_truncation)]
fn push_int<S: ByteSink>(out: &mut S, v: i64, width: usize) {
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
        out.push_byte(b'-');
    }
    for _ in len + usize::from(v < 0)..width {
        out.push_byte(b'0');
    }
    out.push_bytes(&digits[pos..]);
}

/// Writes `+HH:MM` (or `+HH:MM:SS` when there are seconds) directly into `out`.
fn push_offset_string<S: ByteSink>(out: &mut S, offset: i64) {
    let seconds = offset % 60;
    out.push_byte(if offset < 0 { b'-' } else { b'+' });
    let h = (offset / 3600).abs();
    let m = ((offset % 3600) / 60).abs();
    push_2d(out, h);
    out.push_byte(b':');
    push_2d(out, m);
    if seconds != 0 {
        out.push_byte(b':');
        push_2d(out, seconds.abs());
    }
}

/// [`format_date`] for `&str` formats, returning a `String` (lossy only if
/// the format itself contains invalid UTF-8 escapes).
pub fn format(format: &str, t: &Time, localtime: bool) -> String {
    String::from_utf8_lossy(&format_date(format.as_bytes(), t, localtime)).into_owned()
}

/// `gmdate($format, $ts)`.
pub fn date_gmt(format: &str, ts: i64) -> String {
    String::from_utf8_lossy(&format_timestamp_into_vec(format.as_bytes(), ts, None)).into_owned()
}

/// `date($format, $ts)` in zone `tz`.
pub fn date_local(format: &str, ts: i64, tz: &Arc<TzInfo>) -> String {
    String::from_utf8_lossy(&format_timestamp_into_vec(
        format.as_bytes(),
        ts,
        Some(tz.as_ref()),
    ))
    .into_owned()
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

    /// Results that end just before, at and after the end of the buffer, with
    /// a piece written across it.
    #[test]
    fn zstr_of_any_length() {
        let utc = tz::get("UTC").unwrap();
        let t = Time::from_timestamp_in(0, &utc);
        for tail in ["", "Y", "D, d M Y H:i:s", "e"] {
            for n in (0..=70).chain([128, 256]) {
                let f = format!("{}{tail}", "-".repeat(n)).into_bytes();
                let expected = format_date(&f, &t, true);
                assert_eq!(format_date_to_zstr(&f, &t, true).as_bytes(), expected);
                assert_eq!(
                    format_timestamp_into_zstr(&f, 0, Some(&utc)).as_bytes(),
                    expected
                );
            }
        }
        assert_eq!(
            format_date(format!("{}Y", "-".repeat(62)).as_bytes(), &t, true),
            format!("{}1970", "-".repeat(62)).into_bytes()
        );
    }

    /// Values of php8.5.
    #[test]
    fn zone_letters_of_offsets_and_abbreviations() {
        let zone = |t: &Time| String::from_utf8(format_date(b"P p O T e Z I", t, true)).unwrap();
        let mut t = Time::from_gmt(1_700_000_000);
        for (offset, expected) in [
            (0, "+00:00 Z +0000 GMT+0000 +00:00 0 0"),
            (7200, "+02:00 +02:00 +0200 GMT+0200 +02:00 7200 0"),
            (-19_800, "-05:30 -05:30 -0530 GMT-0530 -05:30 -19800 0"),
        ] {
            t.set_timezone_from_offset(offset);
            assert_eq!(zone(&t), expected);
        }
        for (abbr, offset, dst, expected) in [
            ("UTC", 0, 0, "+00:00 Z +0000 UTC UTC 0 0"),
            ("Z", 0, 0, "+00:00 Z +0000 Z Z 0 0"),
            ("EDT", -18_000, 1, "-04:00 -04:00 -0400 EDT EDT -14400 1"),
        ] {
            t.set_timezone_from_abbr(abbr, offset, dst);
            assert_eq!(zone(&t), expected);
        }
    }
}
