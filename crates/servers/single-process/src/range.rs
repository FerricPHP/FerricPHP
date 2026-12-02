// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The conditional and partial requests of static files (RFC 9110 §13 and
//! §14): `If-None-Match`, `If-Modified-Since`, `Range` and `If-Range`
//! against a file's `ETag` and modification time. Pure functions; `http`
//! applies them.
//!
//! A `Range` of several ranges is answered with the whole file (a server
//! may ignore a `Range` header), as is a range that is not valid syntax or
//! a unit other than `bytes`.

/// What a `Range` header asks of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// The whole file: no (usable) `Range`.
    Whole,
    /// Bytes `start..=end` (206).
    Part {
        /// The first byte.
        start: u64,
        /// The last byte, inclusive.
        end: u64,
    },
    /// No byte of the file lies in the range (416).
    Unsatisfiable,
}

/// A byte position of a `Range`: `None` unless all digits. A number too large for `u64`
/// saturates, which reads as "beyond the end of any file" (RFC 9110
/// §14.1.2).
fn position(s: &str) -> Option<u64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| {
        s.bytes().fold(0u64, |n, b| {
            n.saturating_mul(10).saturating_add(u64::from(b - b'0'))
        })
    })
}

/// Reads the `Range` header `value` against a file of `size` bytes.
pub fn parse_range(value: &str, size: u64) -> Wanted {
    let value = value.trim();
    let Some((unit, spec)) = value.split_once('=') else {
        return Wanted::Whole;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") || spec.contains(',') {
        return Wanted::Whole;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return Wanted::Whole;
    };
    match (position(first.trim()), position(last.trim())) {
        // `-N`: the last N bytes.
        (None, Some(n)) if first.trim().is_empty() => {
            if n == 0 || size == 0 {
                Wanted::Unsatisfiable
            } else {
                Wanted::Part {
                    start: size.saturating_sub(n),
                    end: size - 1,
                }
            }
        }
        // `N-`: from byte N.
        (Some(start), None) if last.trim().is_empty() => {
            if start >= size {
                Wanted::Unsatisfiable
            } else {
                Wanted::Part {
                    start,
                    end: size - 1,
                }
            }
        }
        // `N-M`.
        (Some(start), Some(end)) => {
            if end < start {
                // Not a valid range: ignored.
                Wanted::Whole
            } else if start >= size {
                Wanted::Unsatisfiable
            } else {
                Wanted::Part {
                    start,
                    end: end.min(size - 1),
                }
            }
        }
        _ => Wanted::Whole,
    }
}

/// Whether the `If-None-Match` header `value` matches `etag` (weak
/// comparison: a `W/` prefix is ignored; `*` matches any file).
pub fn none_match(value: &str, etag: &str) -> bool {
    let bare = |s: &str| s.trim().trim_start_matches("W/").to_string();
    let ours = bare(etag);
    value
        .split(',')
        .map(bare)
        .any(|tag| tag == "*" || tag == ours)
}

/// Whether the `If-Range` header `value` (an entity tag or a date) says
/// the file is still the one the client has: a tag must be ours (strong
/// comparison), a date must be the file's modification time.
pub fn if_range_holds(value: &str, etag: &str, modified: i64) -> bool {
    let v = value.trim();
    if v.starts_with('"') || v.starts_with("W/") {
        return !v.starts_with("W/") && v == etag;
    }
    parse_http_date(v) == Some(modified)
}

/// `If-Modified-Since`: whether the file, modified at `modified` (Unix
/// seconds), is not newer than the date in `value`. An unreadable date
/// says nothing (the request is not conditional).
pub fn not_modified_since(value: &str, modified: i64) -> bool {
    parse_http_date(value.trim()).is_some_and(|since| modified <= since)
}

/// Days since the epoch of a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// An HTTP date in the IMF-fixdate form (`Sun, 06 Nov 1994 08:49:37 GMT`),
/// as Unix seconds. The obsolete forms are not read.
pub fn parse_http_date(s: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut it = s.split_ascii_whitespace();
    let day_name = it.next()?;
    if !day_name.ends_with(',') || day_name.len() != 4 {
        return None;
    }
    let day: i64 = it.next()?.parse().ok()?;
    let month_name = it.next()?;
    let month = i64::try_from(MONTHS.iter().position(|m| *m == month_name)?).ok()? + 1;
    let year: i64 = it.next()?.parse().ok()?;
    let mut clock = it.next()?.split(':');
    let hour: i64 = clock.next()?.parse().ok()?;
    let minute: i64 = clock.next()?.parse().ok()?;
    let second: i64 = clock.next()?.parse().ok()?;
    if clock.next().is_some() || it.next()? != "GMT" || it.next().is_some() {
        return None;
    }
    if !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_read_as_nginx_reads_them() {
        let part = |start, end| Wanted::Part { start, end };
        assert_eq!(parse_range("bytes=0-9", 100), part(0, 9));
        assert_eq!(parse_range("bytes=90-", 100), part(90, 99));
        assert_eq!(parse_range("bytes=-10", 100), part(90, 99));
        assert_eq!(parse_range("bytes=-500", 100), part(0, 99));
        assert_eq!(parse_range("bytes=50-500", 100), part(50, 99));
        assert_eq!(parse_range("bytes=100-", 100), Wanted::Unsatisfiable);
        assert_eq!(parse_range("bytes=200-300", 100), Wanted::Unsatisfiable);
        assert_eq!(parse_range("bytes=-0", 100), Wanted::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-", 0), Wanted::Unsatisfiable);
        assert_eq!(parse_range("bytes=9-0", 100), Wanted::Whole);
        assert_eq!(parse_range("bytes=0-1,5-6", 100), Wanted::Whole);
        assert_eq!(parse_range("items=0-1", 100), Wanted::Whole);
        assert_eq!(parse_range("bytes=a-b", 100), Wanted::Whole);
        assert_eq!(parse_range("bytes=-", 100), Wanted::Whole);
        assert_eq!(parse_range("bytes=1", 100), Wanted::Whole);
    }

    #[test]
    fn range_edge_cases_follow_rfc_9110() {
        let part = |start, end| Wanted::Part { start, end };
        assert_eq!(parse_range("bytes=0-0", 100), part(0, 0));
        assert_eq!(parse_range("bytes=99-99", 100), part(99, 99));
        assert_eq!(parse_range("bytes=100-100", 100), Wanted::Unsatisfiable);
        assert_eq!(parse_range("bytes=-1", 100), part(99, 99));
        assert_eq!(parse_range("bytes=-100", 100), part(0, 99));
        assert_eq!(parse_range("bytes=-1", 0), Wanted::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-0", 0), Wanted::Unsatisfiable);
        assert_eq!(parse_range("BYTES=0-9", 100), part(0, 9));
        assert_eq!(parse_range("Bytes=0-9", 100), part(0, 9));
        assert_eq!(parse_range("  bytes=0-9  ", 100), part(0, 9));
        assert_eq!(parse_range("bytes= 0 - 9 ", 100), part(0, 9));
        // Numbers beyond u64 clamp to the end of the file.
        assert_eq!(
            parse_range("bytes=0-99999999999999999999999", 100),
            part(0, 99)
        );
        assert_eq!(
            parse_range("bytes=99999999999999999999999-", 100),
            Wanted::Unsatisfiable
        );
        assert_eq!(
            parse_range("bytes=-99999999999999999999999", 100),
            part(0, 99)
        );
        // Syntax errors and unknown units are ignored.
        assert_eq!(parse_range("", 100), Wanted::Whole);
        assert_eq!(parse_range("bytes", 100), Wanted::Whole);
        assert_eq!(parse_range("bytes=", 100), Wanted::Whole);
        assert_eq!(parse_range("bytes=--5", 100), Wanted::Whole);
        assert_eq!(parse_range("bytes=+1-5", 100), Wanted::Whole);
        assert_eq!(parse_range("bytes=1-2-3", 100), Wanted::Whole);
        assert_eq!(parse_range("0-9", 100), Wanted::Whole);
        assert_eq!(parse_range("bytes=0-9,", 100), Wanted::Whole);
    }

    #[test]
    fn if_range_needs_a_strong_exact_match() {
        let t = 784_111_777;
        let date = php_cli_server::status::http_date(t);
        assert!(if_range_holds(&format!("  {date}  "), "\"a\"", t));
        assert!(!if_range_holds("", "\"a\"", t));
        assert!(!if_range_holds("\"a\"x", "\"a\"", t));
        assert!(!if_range_holds("W/\"a\"", "W/\"a\"", t));
        assert!(!if_range_holds("garbage", "\"a\"", t));
    }

    #[test]
    fn entity_tags_match_as_a_list() {
        assert!(none_match("\"a\"", "\"a\""));
        assert!(none_match("\"b\", \"a\"", "\"a\""));
        assert!(none_match("W/\"a\"", "\"a\""));
        assert!(none_match("*", "\"a\""));
        assert!(!none_match("\"b\"", "\"a\""));
    }

    #[test]
    fn dates_round_trip_with_the_formatter() {
        assert_eq!(
            parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(784_111_777)
        );
        for t in [0, 784_111_777, 1_700_000_000, 4_102_444_799] {
            let text = php_cli_server::status::http_date(t);
            assert_eq!(parse_http_date(&text), Some(t), "{text}");
        }
        assert_eq!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"), None);
        assert_eq!(parse_http_date("garbage"), None);
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 PST"), None);
    }

    #[test]
    fn conditions_compare_with_the_file() {
        let t = 784_111_777;
        let date = php_cli_server::status::http_date(t);
        assert!(not_modified_since(&date, t));
        assert!(not_modified_since(&date, t - 10));
        assert!(!not_modified_since(&date, t + 1));
        assert!(!not_modified_since("garbage", t));
        assert!(if_range_holds("\"a\"", "\"a\"", t));
        assert!(!if_range_holds("\"b\"", "\"a\"", t));
        assert!(!if_range_holds("W/\"a\"", "\"a\"", t));
        assert!(if_range_holds(&date, "\"a\"", t));
        assert!(!if_range_holds(&date, "\"a\"", t + 1));
    }
}
