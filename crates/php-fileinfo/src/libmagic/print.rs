// Copyright (c) Ian F. Darwin 1986-1995.
// Software written by Ian F. Darwin and others;
// maintained 1995-present by Christos Zoulas and others.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice immediately at the beginning of the file, without modification,
//    this list of conditions, and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND
// ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE FOR
// ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
// OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
// HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
// LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
// OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
// SUCH DAMAGE.
//
// Copyright (c) 2008 Christos Zoulas
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE NETBSD FOUNDATION, INC. AND CONTRIBUTORS
// ``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
// TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
// PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE FOUNDATION OR CONTRIBUTORS
// BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Derived from php-src ext/fileinfo/libmagic/print.c, ext/fileinfo/libmagic/cdf_time.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `print.c` (the date, time and number formatting `mprint()` uses) and
//! `cdf_time.c`'s `cdf_timestamp_to_timespec()`.  Local time is the C
//! library's: the zone named by `$TZ`, else `/etc/localtime`.

use std::sync::Arc;

/// `FILE_T_LOCAL`.
pub(crate) const FILE_T_LOCAL: i32 = 1;
/// `FILE_T_WINDOWS`.
pub(crate) const FILE_T_WINDOWS: i32 = 2;

/// `MAX_CTIME`: Dec 31, 23:59:59 9999.
const MAX_CTIME: i64 = 0x3a_fff4_87cf;

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Broken-down time (`struct tm` fields libmagic uses).
#[derive(Debug, Clone, Copy, Default)]
struct Tm {
    sec: i64,
    min: i64,
    hour: i64,
    mday: i64,
    mon: i64,
    year: i64,
    wday: i64,
}

/// Days from 1970-01-01 to the civil date `y-m-d` (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `gmtime_r()`.
fn gmtime(t: i64) -> Tm {
    let days = t.div_euclid(86_400);
    let rem = t.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    Tm {
        sec: rem % 60,
        min: (rem / 60) % 60,
        hour: rem / 3600,
        mday: d,
        mon: m - 1,
        year: y - 1900,
        wday: (days + 4).rem_euclid(7),
    }
}

/// The C library's local zone.
fn local_zone() -> Option<Arc<php_date::tz::TzInfo>> {
    let name = if let Ok(tz) = std::env::var("TZ") {
        tz.trim_start_matches(':').to_owned()
    } else {
        let target = std::fs::read_link("/etc/localtime").ok()?;
        let s = target.to_string_lossy().into_owned();
        let i = s.find("zoneinfo/")?;
        s[i + 9..].to_owned()
    };
    if name.is_empty() {
        return php_date::tz::get("UTC");
    }
    php_date::tz::get(&name)
}

/// `localtime_r()`.
fn localtime(t: i64) -> Tm {
    match local_zone().and_then(|z| php_date::api::localtime_fields(t, &z)) {
        Some([s, i, h, d, m, y, wday, _, _]) => Tm {
            sec: s,
            min: i,
            hour: h,
            mday: d,
            mon: m,
            year: y,
            wday,
        },
        None => gmtime(t),
    }
}

/// `mktime()` with `tm_isdst = 0`, the only way libmagic calls it: the
/// fields are local standard time.  Like glibc, when the zone is on
/// daylight time at that instant, the offset comes from the nearest
/// instant on standard time (probing 601200 s apart), or failing that is
/// the daylight offset less an hour.
fn mktime(tm: &Tm) -> i64 {
    const STRIDE: i64 = 601_200;
    const DELTA_BOUND: i64 = 457_243_200 / 2 + STRIDE;
    let utc = days_from_civil(tm.year + 1900, tm.mon + 1, tm.mday) * 86_400
        + tm.hour * 3600
        + tm.min * 60
        + tm.sec;
    let Some(zone) = local_zone() else { return utc };
    let at = |t: i64| {
        zone.offset_dst_at(t)
            .map_or((0, false), |(o, d)| (i64::from(o), d))
    };
    let mut t = utc - at(utc).0;
    t = utc - at(t).0;
    let (off, dst) = at(t);
    if !dst {
        return t;
    }
    let mut delta = STRIDE;
    while delta < DELTA_BOUND {
        for direction in [-1, 1] {
            let (o, d) = at(t + delta * direction);
            if !d {
                return utc - o;
            }
        }
        delta += STRIDE;
    }
    utc - off + 3600
}

/// `asctime_r()` without the newline.
fn asctime(tm: &Tm) -> String {
    let wday = DAYS[usize::try_from(tm.wday.rem_euclid(7)).unwrap_or(0)];
    let mon = MONTHS[usize::try_from(tm.mon.rem_euclid(12)).unwrap_or(0)];
    format!(
        "{wday} {mon}{:3} {:02}:{:02}:{:02} {}",
        tm.mday,
        tm.hour,
        tm.min,
        tm.sec,
        tm.year + 1900
    )
}

const CDF_BASE_YEAR: i64 = 1601;
const CDF_TIME_PREC: i64 = 10_000_000;
const MDAYS: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

fn isleap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

fn cdf_getdays(year: i64) -> i64 {
    (CDF_BASE_YEAR..year)
        .map(|y| i64::from(isleap(y)) + 365)
        .sum()
}

fn cdf_getday(year: i64, mut days: i64) -> i64 {
    for (m, &md) in MDAYS.iter().enumerate() {
        let sub = md + i64::from(m == 1 && isleap(year));
        if days < sub {
            return days;
        }
        days -= sub;
    }
    days
}

fn cdf_getmonth(year: i64, mut days: i64) -> i64 {
    for (m, &md) in MDAYS.iter().enumerate() {
        days -= md;
        if m == 1 && isleap(year) {
            days -= 1;
        }
        if days <= 0 {
            return i64::try_from(m).unwrap_or(12);
        }
    }
    12
}

/// `cdf_timestamp_to_timespec()`: sets `*sec` to the seconds since the
/// epoch of a Windows FILETIME (100 ns units since 1601), by libmagic's
/// approximation.  On failure (-1) `*sec` keeps its value, unless
/// `mktime()` itself failed, which leaves -1 there.
pub(crate) fn cdf_timestamp_to_timespec(sec: &mut i64, t: i64) -> i32 {
    let mut t = t / CDF_TIME_PREC;
    let mut tm = Tm {
        sec: t % 60,
        ..Tm::default()
    };
    t /= 60;
    tm.min = t % 60;
    t /= 60;
    tm.hour = t % 24;
    t /= 24;
    // XXX: Approx
    tm.year = CDF_BASE_YEAR + t / 365;
    if tm.year > 9999 {
        return -1;
    }
    let rdays = cdf_getdays(tm.year);
    t -= rdays - 1;
    tm.mday = cdf_getday(tm.year, t);
    tm.mon = cdf_getmonth(tm.year, t);
    tm.year -= 1900;
    // mktime() normalises out-of-range fields.
    *sec = mktime(&tm);
    if *sec == -1 {
        return -1;
    }
    0
}

/// `cdf_ctime()` without the newline.
pub(crate) fn cdf_ctime(sec: i64) -> Vec<u8> {
    if sec > MAX_CTIME {
        return format!("*Bad* {sec:#018x}").into_bytes();
    }
    asctime(&localtime(sec)).into_bytes()
}

/// `file_fmtdatetime()`.
pub(crate) fn file_fmtdatetime(v: u64, flags: i32) -> Vec<u8> {
    #[allow(clippy::cast_possible_wrap)]
    let t = if flags & FILE_T_WINDOWS != 0 {
        let mut t = 0;
        if cdf_timestamp_to_timespec(&mut t, v as i64) == -1 {
            return b"*Invalid datetime*".to_vec();
        }
        t
    } else {
        v as i64
    };
    if t > MAX_CTIME {
        return b"*Invalid datetime*".to_vec();
    }
    let tm = if flags & FILE_T_LOCAL != 0 {
        localtime(t)
    } else {
        gmtime(t)
    };
    if tm.year + 1900 > 9999 || tm.year + 1900 < -999 {
        return b"*Invalid datetime*".to_vec();
    }
    asctime(&tm).into_bytes()
}

/// `file_fmtdate()`: an MS-DOS date.
pub(crate) fn file_fmtdate(v: u16) -> Vec<u8> {
    let mday = i64::from(v & 0x1f);
    let mut mon = i64::from((v >> 5) & 0xf) - 1;
    if !(0..=11).contains(&mon) {
        mon = 0;
    }
    let year = i64::from(v >> 9) + 80 + 1900;
    format!(
        "{} {mday:02} {year}",
        MONTHS[usize::try_from(mon).unwrap_or(0)]
    )
    .into_bytes()
}

/// `file_fmttime()`: an MS-DOS time.
pub(crate) fn file_fmttime(v: u16) -> Vec<u8> {
    let sec = (v & 0x1f) * 2;
    let min = (v >> 5) & 0x3f;
    let hour = v >> 11;
    format!("{hour:02}:{min:02}:{sec:02}").into_bytes()
}

/// `file_fmtnum()`: a number in `base` printed in decimal.
pub(crate) fn file_fmtnum(us: &[u8], base: u32) -> Vec<u8> {
    let s = super::file::cstr(us);
    let (val, end, erange) = super::cstd::strtoull_radix(s, 0, base);
    if end < s.len() || erange {
        return b"*Invalid number*".to_vec();
    }
    val.to_string().into_bytes()
}

/// glibc's `%g` (precision 6), for `snprintf(buf, "%g", v)`.
pub(crate) fn c_g(v: f64) -> String {
    if v.is_nan() {
        return if v.is_sign_negative() {
            "-nan".into()
        } else {
            "nan".into()
        };
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf".into() } else { "inf".into() };
    }
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let e = format!("{v:.5e}");
    let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let x: i32 = exp.parse().unwrap_or(0);
    if (-4..6).contains(&x) {
        let prec = usize::try_from(5 - x).unwrap_or(0);
        trim_zeros(&format!("{v:.prec$}")).to_owned()
    } else {
        let mant = trim_zeros(mant);
        let sign = if x < 0 { '-' } else { '+' };
        format!("{mant}e{sign}{:02}", x.abs())
    }
}

fn trim_zeros(s: &str) -> &str {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_dates() {
        assert_eq!(file_fmtdatetime(0, 0), b"Thu Jan  1 00:00:00 1970");
        assert_eq!(
            file_fmtdatetime(1_000_000_000, 0),
            b"Sun Sep  9 01:46:40 2001"
        );
        assert_eq!(file_fmtdate(0x2c21), b"Jan 01 2002");
        assert_eq!(file_fmttime(0x6000), b"12:00:00");
    }

    #[test]
    fn glibc_g() {
        assert_eq!(c_g(1.5), "1.5");
        assert_eq!(c_g(1e-5), "1e-05");
        assert_eq!(c_g(123_456_789.0), "1.23457e+08");
        assert_eq!(c_g(100_000.0), "100000");
    }
}
