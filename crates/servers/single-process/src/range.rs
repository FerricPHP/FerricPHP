// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The conditional and partial requests of static files (RFC 9110 §13 and
//! §14): `If-Match`, `If-Unmodified-Since`, `If-None-Match`,
//! `If-Modified-Since`, `Range` and `If-Range` against a file's `ETag` and
//! modification time. Pure functions; `http` applies them.
//!
//! [`evaluate`] follows the order of RFC 9110 §13.2.2: `If-Match` (strong
//! comparison, 412 on a miss) or else `If-Unmodified-Since`, then
//! `If-None-Match` (weak comparison; 304 for GET and HEAD, 412 for other
//! methods) or else `If-Modified-Since` (GET and HEAD only). Entity tags are
//! parsed as RFC 9110 §8.8.3 has them, so a comma inside a quoted tag does
//! not split the list.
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

/// An entity-tag (RFC 9110 §8.8.3): the quoted opaque tag, and whether the
/// `W/` prefix marks it weak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntityTag<'a> {
    /// `W/"..."`.
    pub weak: bool,
    /// The characters between the quotes.
    pub opaque: &'a str,
}

impl EntityTag<'_> {
    /// Whether both tags are the same (§8.8.3.2): with `strong`, neither may
    /// be weak; otherwise the weakness is ignored.
    pub fn matches(&self, other: &EntityTag<'_>, strong: bool) -> bool {
        self.opaque == other.opaque && (!strong || (!self.weak && !other.weak))
    }
}

/// `etagc`: any visible ASCII but `"`, and obs-text.
fn etagc(b: u8) -> bool {
    b == 0x21 || (0x23..=0x7e).contains(&b) || b >= 0x80
}

/// The entity-tag at the start of `s`, and what follows it.
pub fn entity_tag(s: &str) -> Option<(EntityTag<'_>, &str)> {
    let (weak, body) = match s.strip_prefix("W/") {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    let inner = body.strip_prefix('"')?;
    let close = inner.find('"')?;
    let opaque = &inner[..close];
    opaque
        .bytes()
        .all(etagc)
        .then_some((EntityTag { weak, opaque }, &inner[close + 1..]))
}

/// Whether the entity-tag list (or `*`) `value` of an `If-Match` or
/// `If-None-Match` header holds a tag equal to `etag`: `strong` is the
/// comparison of `If-Match`, otherwise the weak one. `*` stands alone and
/// matches any file that exists, which every caller's file does. A list
/// that is not valid syntax matches nothing past the error.
pub fn tag_list_matches(value: &str, etag: &str, strong: bool) -> bool {
    const OWS_COMMA: [char; 3] = [' ', '\t', ','];
    if value.trim_matches([' ', '\t']) == "*" {
        return true;
    }
    let Some((ours, _)) = entity_tag(etag) else {
        return false;
    };
    let mut rest = value;
    loop {
        rest = rest.trim_start_matches(OWS_COMMA);
        let Some((tag, after)) = entity_tag(rest) else {
            return false;
        };
        if tag.matches(&ours, strong) {
            return true;
        }
        rest = after;
    }
}

/// Whether the `If-None-Match` header `value` matches `etag` (weak
/// comparison: a `W/` prefix is ignored; `*` matches any file).
pub fn none_match(value: &str, etag: &str) -> bool {
    tag_list_matches(value, etag, false)
}

/// Whether the `If-Match` header `value` holds `etag` (strong comparison: a
/// weak tag on either side never matches; `*` matches any file).
pub fn if_match(value: &str, etag: &str) -> bool {
    tag_list_matches(value, etag, true)
}

/// The values of one header field as RFC 9110 §5.3 reads repeated lines:
/// one list joined by ", " (borrowed when there is only one line).
pub fn join_field<'a>(
    values: impl IntoIterator<Item = &'a str>,
) -> Option<std::borrow::Cow<'a, str>> {
    let mut values = values.into_iter();
    let first = values.next()?;
    let Some(second) = values.next() else {
        return Some(std::borrow::Cow::Borrowed(first));
    };
    let mut joined = format!("{first}, {second}");
    for v in values {
        joined.push_str(", ");
        joined.push_str(v);
    }
    Some(std::borrow::Cow::Owned(joined))
}

/// The preconditions of a request.
#[derive(Debug, Default, Clone, Copy)]
pub struct Conditions<'a> {
    /// `If-Match`.
    pub if_match: Option<&'a str>,
    /// `If-Unmodified-Since`.
    pub if_unmodified_since: Option<&'a str>,
    /// `If-None-Match`.
    pub if_none_match: Option<&'a str>,
    /// `If-Modified-Since`.
    pub if_modified_since: Option<&'a str>,
}

/// What the preconditions decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precondition {
    /// Serve the file (a `Range` may still narrow it).
    Proceed,
    /// 304: the client's copy is current (GET and HEAD).
    NotModified,
    /// 412.
    Failed,
}

/// Evaluates the preconditions `c` against a file with `etag` that was
/// modified at `modified` (Unix seconds), in the order of RFC 9110 §13.2.2.
/// `get_like` is GET or HEAD, the only methods a 304 or `If-Modified-Since`
/// applies to. Dates that do not parse are ignored.
pub fn evaluate(c: &Conditions<'_>, get_like: bool, etag: &str, modified: i64) -> Precondition {
    if let Some(tags) = c.if_match {
        if !if_match(tags, etag) {
            return Precondition::Failed;
        }
    } else if let Some(date) = c.if_unmodified_since.and_then(parse_http_date) {
        if modified > date {
            return Precondition::Failed;
        }
    }
    if let Some(tags) = c.if_none_match {
        if none_match(tags, etag) {
            return if get_like {
                Precondition::NotModified
            } else {
                Precondition::Failed
            };
        }
    } else if get_like
        && c.if_modified_since
            .is_some_and(|d| not_modified_since(d, modified))
    {
        return Precondition::NotModified;
    }
    Precondition::Proceed
}

/// Whether the `If-Range` header `value` (an entity tag or a date) says
/// the file is still the one the client has: a tag must be ours (strong
/// comparison), a date must be the file's modification time.
pub fn if_range_holds(value: &str, etag: &str, modified: i64) -> bool {
    let v = value.trim();
    if v.starts_with('"') || v.starts_with("W/") {
        return match (entity_tag(v), entity_tag(etag)) {
            (Some((theirs, rest)), Some((ours, _))) => {
                rest.is_empty() && theirs.matches(&ours, true)
            }
            _ => false,
        };
    }
    parse_http_date(v) == Some(modified)
}

/// `If-Modified-Since`: whether the file, modified at `modified` (Unix
/// seconds), is not newer than the date in `value`. An unreadable date
/// says nothing (the request is not conditional).
pub fn not_modified_since(value: &str, modified: i64) -> bool {
    parse_http_date(value).is_some_and(|since| modified <= since)
}

/// Days since the epoch of a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> Option<i64> {
    let y = if m <= 2 { y.checked_sub(1)? } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era.checked_mul(146_097)?
        .checked_add(doe)?
        .checked_sub(719_468)
}

/// Parses an unsigned ASCII-digit field whose length lies in `min_len..=max_len`.
/// Rejects leading signs (`+`/`-`) and non-ASCII digits.
fn ascii_digits(s: &str, min_len: usize, max_len: usize) -> Option<i64> {
    if !(min_len..=max_len).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// The year of Unix time `t`.
fn year_of(t: i64) -> i64 {
    // The inverse of `days_from_civil`.
    let z = t.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let year = yoe + era * 400;
    if mp >= 10 {
        year + 1
    } else {
        year
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A month's number (1-12) by its three-letter name.
fn month_number(name: &str) -> Option<i64> {
    i64::try_from(MONTHS.iter().position(|m| *m == name)?)
        .ok()
        .map(|i| i + 1)
}

/// `hh:mm:ss` as seconds into the day (RFC 9110 §5.6.7: strictly 2-digit
/// non-negative ASCII fields).
fn clock_seconds(s: &str) -> Option<i64> {
    let mut clock = s.split(':');
    let hour = ascii_digits(clock.next()?, 2, 2)?;
    let minute = ascii_digits(clock.next()?, 2, 2)?;
    let second = ascii_digits(clock.next()?, 2, 2)?;
    if clock.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    hour.checked_mul(3600)?
        .checked_add(minute.checked_mul(60)?)?
        .checked_add(second)
}

/// The Unix time of a parsed date, when the date lies within RFC 9110's
/// 4-digit year range (`0000..=9999`).
fn civil_seconds(year: i64, month: i64, day: i64, clock: i64) -> Option<i64> {
    if !(0..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=86_400).contains(&clock)
    {
        return None;
    }
    days_from_civil(year, month, day)?
        .checked_mul(86_400)?
        .checked_add(clock)
}

/// An HTTP date (RFC 9110 §5.6.7) as Unix seconds: the IMF-fixdate
/// (`Sun, 06 Nov 1994 08:49:37 GMT`) and the two obsolete forms a recipient
/// must still read, `Sunday, 06-Nov-94 08:49:37 GMT` and
/// `Sun Nov  6 08:49:37 1994`.
pub fn parse_http_date(s: &str) -> Option<i64> {
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs(),
    )
    .ok()?;
    parse_http_date_in(s, year_of(now))
}

/// [`parse_http_date`] with the current year given: a two-digit year more
/// than 50 years ahead of it is read as the past century (RFC 9110
/// §5.6.7).
fn parse_http_date_in(s: &str, current_year: i64) -> Option<i64> {
    let mut it = s.split_ascii_whitespace();
    let first = it.next()?;
    let alphabetic = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphabetic());
    let Some(day_name) = first.strip_suffix(',') else {
        // asctime-date: `Sun Nov  6 08:49:37 1994`.
        if !alphabetic(first) {
            return None;
        }
        let month = month_number(it.next()?)?;
        let day = ascii_digits(it.next()?, 1, 2)?;
        let clock = clock_seconds(it.next()?)?;
        let year = ascii_digits(it.next()?, 4, 4)?;
        if it.next().is_some() {
            return None;
        }
        return civil_seconds(year, month, day, clock);
    };
    if !alphabetic(day_name) {
        return None;
    }
    let date = it.next()?;
    if let Some((day, rest)) = date.split_once('-') {
        // rfc850-date: `06-Nov-94 08:49:37 GMT`.
        let (month, yy) = rest.split_once('-')?;
        let day = ascii_digits(day, 1, 2)?;
        let yy = ascii_digits(yy, 2, 2)?;
        let clock = clock_seconds(it.next()?)?;
        if it.next()? != "GMT" || it.next().is_some() {
            return None;
        }
        let mut year = current_year - current_year.rem_euclid(100) + yy;
        if year > current_year + 50 {
            year -= 100;
        }
        return civil_seconds(year, month_number(month)?, day, clock);
    }
    // IMF-fixdate: `06 Nov 1994 08:49:37 GMT`.
    let day = ascii_digits(date, 1, 2)?;
    let month = month_number(it.next()?)?;
    let year = ascii_digits(it.next()?, 4, 4)?;
    let clock = clock_seconds(it.next()?)?;
    if it.next()? != "GMT" || it.next().is_some() {
        return None;
    }
    civil_seconds(year, month, day, clock)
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
        assert!(none_match("\"b\",\"a\"", "\"a\""));
        assert!(none_match(" \"b\" ,, \"a\" ", "\"a\""));
        assert!(none_match("W/\"a\"", "\"a\""));
        assert!(none_match("\"a\"", "W/\"a\""));
        assert!(none_match("*", "\"a\""));
        assert!(none_match(" * ", "\"a\""));
        assert!(!none_match("\"b\"", "\"a\""));
        assert!(!none_match("", "\"a\""));
        // A comma belongs to the tag it is quoted in.
        assert!(none_match("\"x,y\", \"z\"", "\"z\""));
        assert!(none_match("\"x,y\"", "\"x,y\""));
        assert!(!none_match("\"x,y\"", "\"x\""));
        assert!(!none_match("\"x,y\"", "\"y\""));
        // Tags are case-sensitive; unquoted or unterminated ones are no tags.
        assert!(!none_match("\"A\"", "\"a\""));
        assert!(!none_match("a", "a"));
        assert!(!none_match("\"a", "\"a\""));
        // `*` is not a member of a list.
        assert!(!none_match("\"b\", *", "\"a\""));
        // A list that breaks off stops matching at the error.
        assert!(!none_match("\"b\" junk, \"a\"", "\"a\""));
    }

    #[test]
    fn if_match_compares_strongly() {
        assert!(if_match("\"a\"", "\"a\""));
        assert!(if_match("\"b\", \"a\"", "\"a\""));
        assert!(if_match("*", "\"a\""));
        assert!(!if_match("W/\"a\"", "\"a\""));
        assert!(!if_match("\"a\"", "W/\"a\""));
        assert!(!if_match("\"b\"", "\"a\""));
    }

    #[test]
    fn repeated_header_lines_are_one_list() {
        assert_eq!(join_field([]), None);
        assert_eq!(join_field(["\"a\""]).as_deref(), Some("\"a\""));
        assert!(matches!(
            join_field(["x"]),
            Some(std::borrow::Cow::Borrowed(_))
        ));
        assert_eq!(
            join_field(["\"a\"", "\"b\"", "W/\"c\""]).as_deref(),
            Some("\"a\", \"b\", W/\"c\"")
        );
    }

    #[test]
    fn preconditions_follow_rfc_9110_order() {
        use Precondition::{Failed, NotModified, Proceed};
        // `If-Match`, `If-Unmodified-Since`, `If-None-Match`,
        // `If-Modified-Since` alone.
        fn m(v: &str) -> Conditions<'_> {
            Conditions {
                if_match: Some(v),
                ..Conditions::default()
            }
        }
        fn u(v: &str) -> Conditions<'_> {
            Conditions {
                if_unmodified_since: Some(v),
                ..Conditions::default()
            }
        }
        fn n(v: &str) -> Conditions<'_> {
            Conditions {
                if_none_match: Some(v),
                ..Conditions::default()
            }
        }
        fn s(v: &str) -> Conditions<'_> {
            Conditions {
                if_modified_since: Some(v),
                ..Conditions::default()
            }
        }
        let t = 784_111_777;
        let date = php_cli_server::status::http_date;
        let (old, new) = (date(t - 10), date(t + 10));
        let tag = "\"a\"";
        let run = |c: Conditions<'_>, get: bool| evaluate(&c, get, tag, t);
        assert_eq!(run(Conditions::default(), true), Proceed);

        // If-Match: strong, `*`, 412 on a miss, for every method.
        assert_eq!(run(m("\"a\""), true), Proceed);
        assert_eq!(run(m("\"b\", \"a\""), false), Proceed);
        assert_eq!(run(m("*"), false), Proceed);
        assert_eq!(run(m("\"b\""), true), Failed);
        assert_eq!(run(m("\"b\""), false), Failed);
        assert_eq!(run(m("W/\"a\""), true), Failed);

        // If-Unmodified-Since: 412 when the file is newer.
        assert_eq!(run(u(&new), false), Proceed);
        assert_eq!(run(u(&date(t)), true), Proceed);
        assert_eq!(run(u(&old), true), Failed);
        assert_eq!(run(u(&old), false), Failed);
        assert_eq!(run(u("garbage"), true), Proceed);
        // ... and only counts without If-Match.
        let both = Conditions {
            if_match: Some("\"a\""),
            if_unmodified_since: Some(&old),
            ..Conditions::default()
        };
        assert_eq!(run(both, true), Proceed);
        let both = Conditions {
            if_match: Some("\"b\""),
            if_unmodified_since: Some(&new),
            ..Conditions::default()
        };
        assert_eq!(run(both, true), Failed);

        // If-None-Match: 304 for GET and HEAD, 412 for the rest; weak.
        assert_eq!(run(n("W/\"a\""), true), NotModified);
        assert_eq!(run(n("\"b\", \"a\""), true), NotModified);
        assert_eq!(run(n("*"), true), NotModified);
        assert_eq!(run(n("*"), false), Failed);
        assert_eq!(run(n("\"a\""), false), Failed);
        assert_eq!(run(n("\"b\""), true), Proceed);
        assert_eq!(run(n("\"b\""), false), Proceed);

        // If-Modified-Since: 304 for GET and HEAD only, and not with
        // If-None-Match.
        assert_eq!(run(s(&new), true), NotModified);
        assert_eq!(run(s(&date(t)), true), NotModified);
        assert_eq!(run(s(&old), true), Proceed);
        assert_eq!(run(s(&new), false), Proceed);
        assert_eq!(run(s("garbage"), true), Proceed);
        let both = Conditions {
            if_none_match: Some("\"b\""),
            if_modified_since: Some(&new),
            ..Conditions::default()
        };
        assert_eq!(run(both, true), Proceed);

        // A failed If-Match wins over a matching If-None-Match.
        let both = Conditions {
            if_match: Some("\"b\""),
            if_none_match: Some("\"a\""),
            ..Conditions::default()
        };
        assert_eq!(run(both, true), Failed);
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
        assert_eq!(parse_http_date("garbage"), None);
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 PST"), None);
    }

    #[test]
    fn the_obsolete_date_forms_are_read() {
        let t = Some(784_111_777);
        assert_eq!(parse_http_date_in("Sun, 06 Nov 1994 08:49:37 GMT", 2026), t);
        assert_eq!(
            parse_http_date_in("Sunday, 06-Nov-94 08:49:37 GMT", 2026),
            t
        );
        assert_eq!(parse_http_date_in("Sun Nov  6 08:49:37 1994", 2026), t);
        // Two-digit years: within 50 years ahead is this century.
        assert_eq!(
            parse_http_date_in("Monday, 02-Jan-70 00:00:00 GMT", 2026),
            parse_http_date_in("Thu, 02 Jan 2070 00:00:00 GMT", 2026)
        );
        assert_eq!(
            parse_http_date_in("Monday, 02-Jan-75 00:00:00 GMT", 2026),
            parse_http_date_in("Fri, 02 Jan 2075 00:00:00 GMT", 2026)
        );
        assert_eq!(
            parse_http_date_in("Monday, 02-Jan-77 00:00:00 GMT", 2026),
            parse_http_date_in("Fri, 02 Jan 1977 00:00:00 GMT", 2026)
        );
        assert_eq!(
            parse_http_date_in("Sunday, 06-Nov-1994 08:49:37 GMT", 2026),
            None
        );
        assert_eq!(
            parse_http_date_in("Sun Nov 6 08:49:37 1994 GMT", 2026),
            None
        );
        assert_eq!(parse_http_date_in("Sun, 06 Nov 1994 08:49:37", 2026), None);
    }

    #[test]
    fn the_year_comes_from_the_time() {
        assert_eq!(year_of(0), 1970);
        assert_eq!(year_of(784_111_777), 1994);
        assert_eq!(year_of(951_782_399), 2000);
        assert_eq!(year_of(951_782_400), 2000);
        assert_eq!(year_of(1_793_702_574), 2026);
        assert_eq!(year_of(1_767_225_599), 2025);
        assert_eq!(year_of(1_767_225_600), 2026);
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
        assert!(!if_range_holds("\"a\"", "W/\"a\"", t));
        assert!(!if_range_holds("\"a\" x", "\"a\"", t));
        assert!(if_range_holds(&date, "\"a\"", t));
        assert!(!if_range_holds(&date, "\"a\"", t + 1));
    }

    #[test]
    fn hostile_http_dates_never_overflow_or_panic() {
        // ARITHOFL-001: negative clock components & non-2-digit signs.
        assert_eq!(
            parse_http_date("Sun, 06 Nov 1994 -99999999999999999:00:00 GMT"),
            None
        );
        assert_eq!(
            parse_http_date("Sun, 06 Nov 1994 00:-99999999999999999:00 GMT"),
            None
        );
        assert_eq!(
            parse_http_date("Sun, 06 Nov 1994 00:00:-99999999999999999 GMT"),
            None
        );
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 +8:49:37 GMT"), None);
        // ARITHOFL-002 / ARITHOFL-003: extreme/negative/out-of-range years.
        assert_eq!(
            parse_http_date("Sun, 06 Jan -9223372036854775808 08:49:37 GMT"),
            None
        );
        assert_eq!(
            parse_http_date("Sun, 06 Nov 999999999999999999 08:49:37 GMT"),
            None
        );
        assert_eq!(
            parse_http_date("Sun, 06 Nov -999999999999999999 08:49:37 GMT"),
            None
        );
        assert_eq!(
            parse_http_date("Sun Jan 6 08:49:37 -9223372036854775808"),
            None
        );
        assert_eq!(
            parse_http_date("Sun Nov 6 08:49:37 999999999999999999"),
            None
        );
        assert_eq!(parse_http_date("Sunday, -6-Nov-94 08:49:37 GMT"), None);
        assert_eq!(parse_http_date("Sunday, 06-Nov--1 08:49:37 GMT"), None);
        // Direct helper calls on extreme values also return None safely.
        assert_eq!(days_from_civil(i64::MIN, 1, 1), None);
        assert_eq!(days_from_civil(i64::MAX, 12, 31), None);
        assert_eq!(civil_seconds(292_277_026_596, 1, 1, 0), None);
        assert_eq!(civil_seconds(-1, 1, 1, 0), None);
    }
}
