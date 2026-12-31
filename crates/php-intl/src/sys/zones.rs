// Derived from ICU 74.2 icu4c/source/i18n/timezone.cpp and olsontz.cpp
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (c) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! The time zones: ICU's `zoneinfo64` (tz 2023c, `zoneinfo64.res`), read with
//! ICU4X's `zoneinfo64` crate, and what CLDR 44.1 says of each zone
//! (`../locdisp/zones.txt`, written by `tools/gen_display_names.py`).

use std::sync::LazyLock;

use zoneinfo64::{Zone, ZoneInfo64};

/// A line of `zones.txt`, whose zones are in the order of their IDs.
#[derive(Debug)]
pub(crate) struct SystemZone {
    pub id: &'static str,
    pub region: &'static str,
    /// The zone whose rules it has: itself, or the one it is a link to.
    target: &'static str,
    /// The canonical ID in CLDR.
    pub canonical: &'static str,
    /// The canonical ID in the tz database.
    pub iana: &'static str,
    /// The Windows zone, or an empty string.
    pub windows: &'static str,
    /// Whether it is the zone that its region is known by.
    pub primary: bool,
    /// Its BCP 47 ID, or an empty string.
    pub short_id: &'static str,
    /// The metazones it has been in, and from when to when in seconds.
    metazones: &'static str,
    /// The standard offsets and what daylight time adds to them, in
    /// milliseconds.
    offsets: Vec<(i32, i32)>,
    zone: Zone<'static>,
}

struct Zones {
    version: &'static str,
    zones: Vec<SystemZone>,
    /// Each Windows zone and its first zone in each region.
    windows: ByRegion,
    /// Each metazone and the zone it is known by in each region.
    metazones: ByRegion,
}

/// Names, and for each the zone in a region, the first of them `001`'s.
type ByRegion = Vec<(&'static str, Vec<(&'static str, &'static str)>)>;

fn in_region(all: &ByRegion, name: &str, region: Option<&str>) -> Option<&'static str> {
    let i = all.binary_search_by_key(&name, |e| e.0).ok()?;
    let of = |region: &str| all[i].1.iter().find(|r| r.0 == region).map(|r| r.1);
    region.and_then(of).or_else(|| of("001"))
}

static INFO: LazyLock<ZoneInfo64<'static>> = LazyLock::new(|| {
    let words = include_bytes!("zoneinfo64.res")
        .chunks_exact(4)
        .map(|w| u32::from_ne_bytes([w[0], w[1], w[2], w[3]]));
    let words: &'static [u32] = Vec::leak(words.collect());
    ZoneInfo64::try_from_u32s(words).expect("zoneinfo64.res is a resource bundle of time zones")
});

static ZONES: LazyLock<Zones> = LazyLock::new(|| {
    let mut all = Zones {
        version: "",
        zones: Vec::new(),
        windows: Vec::new(),
        metazones: Vec::new(),
    };
    for line in include_str!("../locdisp/zones.txt").lines() {
        if let Some(version) = line.strip_prefix('=') {
            all.version = version;
            continue;
        }
        let mut parts = line.split('\t');
        let by_region = match line.as_bytes().first() {
            Some(b'>') => Some(&mut all.windows),
            Some(b'*') => Some(&mut all.metazones),
            _ => None,
        };
        if let Some(by_region) = by_region {
            parts = line[1..].split('\t');
            let name = parts.next().unwrap_or_default();
            by_region.push((name, parts.filter_map(|p| p.split_once(' ')).collect()));
            continue;
        }
        let mut part = || parts.next().unwrap_or_default();
        let (id, region, target, canonical, iana, windows) =
            (part(), part(), part(), part(), part(), part());
        let (primary, short_id, metazones) = (part() == "1", part(), part());
        let or = |s: &'static str, other| if s.is_empty() { other } else { s };
        let target = or(target, id);
        let canonical = or(canonical, id);
        let millis = |s: &str| s.parse::<i32>().unwrap_or(0) * 1000;
        let offsets = part().split(' ').filter_map(|p| p.split_once(','));
        all.zones.push(SystemZone {
            id,
            region,
            target,
            canonical,
            iana: or(iana, canonical),
            windows,
            primary,
            short_id,
            metazones,
            offsets: offsets.map(|(a, b)| (millis(a), millis(b))).collect(),
            zone: INFO.get(id).expect("the bundle has each zone of zones.txt"),
        });
    }
    all
});

/// `TimeZone::getTZDataVersion()`.
pub(crate) fn version() -> &'static str {
    ZONES.version
}

/// Every zone of `zoneinfo64`, in the order of its `Names`.
pub(crate) fn all() -> &'static [SystemZone] {
    &ZONES.zones
}

/// The system zone with exactly this ID.
pub(crate) fn find(id: &str) -> Option<&'static SystemZone> {
    let zones = all();
    let i = zones.binary_search_by_key(&id, |z| z.id).ok()?;
    Some(&zones[i])
}

/// `TimeZone::getIDForWindowsID()`.
pub(crate) fn for_windows(name: &str, region: Option<&str>) -> Option<&'static str> {
    in_region(&ZONES.windows, name, region)
}

/// `TimeZoneNames::getReferenceZoneID()`: the zone a metazone is known by.
pub(crate) fn of_metazone(name: &str, region: &str) -> Option<&'static str> {
    in_region(&ZONES.metazones, name, Some(region))
}

impl SystemZone {
    /// `TimeZoneNames::getMetaZoneID()`.
    pub fn metazone(&self, utc_ms: f64) -> Option<&'static str> {
        let secs = seconds(utc_ms);
        self.metazones.split(';').find_map(|period| {
            let mut parts = period.split(' ');
            let name = parts.next()?;
            let mut time = || parts.next()?.parse::<i64>().ok();
            (time()? <= secs && secs < time()?).then_some(name)
        })
    }

    /// `TimeZone::getEquivalentID()`: the zones with the rules of this one,
    /// or none when there is no other.
    pub fn equivalents(&self) -> Vec<&'static str> {
        let same = all().iter().filter(|z| z.target == self.target);
        let ids: Vec<_> = same.map(|z| z.id).collect();
        if ids.len() == 1 {
            Vec::new()
        } else {
            ids
        }
    }

    /// The standard offset and the daylight saving from `secs` on.
    fn offset_at(&self, secs: i64) -> (i32, i32) {
        let offset = self.zone.for_timestamp(secs);
        let total = offset.offset.seconds() * 1000;
        let offsets = match self.offsets.as_slice() {
            [] => find(self.target).map_or(&[][..], |z| &z.offsets),
            own => own,
        };
        let same =
            |&&(raw, dst): &&(i32, i32)| raw + dst == total && (dst != 0) == offset.rule_applies;
        let mut found = offsets.iter().filter(same).copied();
        match (found.next(), found.next()) {
            (Some(one), None) => one,
            (None, _) => (total, 0),
            (Some(one), Some(other)) => {
                // Daylight time of one hour, or of two an hour further west
                // (Lisbon has had both): the standard offset stays.
                let since = self.zone.prev_transition(secs, false, false);
                let raw = since.map(|t| self.offset_at(t.since - 1).0);
                if raw == Some(other.0) {
                    other
                } else {
                    one
                }
            }
        }
    }

    /// The transitions which change nothing are left out, as ICU does.
    fn changes_at(&self, secs: i64) -> bool {
        self.offset_at(secs) != self.offset_at(secs - 1)
    }

    /// Whether the offsets of another zone, and when each starts, are those
    /// of this one.
    fn offsets_and_changes_are(&self, other: &Self) -> bool {
        // Until 2100, when only rules are left.
        const END: i64 = 4_102_444_800;
        let changes = |zone: &Self| {
            let first = zone.next(i64::from(i32::MIN) * 4);
            std::iter::successors(first, |&secs| zone.next(secs))
                .take_while(|&secs| secs < END)
                .map(|secs| (secs, zone.offset_at(secs)))
                .collect::<Vec<_>>()
        };
        changes(self) == changes(other)
    }

    /// The first transition after `secs`.
    fn next(&self, mut secs: i64) -> Option<i64> {
        loop {
            secs = self.zone.next_transition(secs, false)?.since;
            if self.changes_at(secs) {
                return Some(secs);
            }
        }
    }

    /// The last transition before `secs`.
    fn previous(&self, mut secs: i64) -> Option<i64> {
        loop {
            secs = self.zone.prev_transition(secs, true, false)?.since;
            if secs == i64::MIN {
                return None;
            }
            if self.changes_at(secs) {
                return Some(secs);
            }
        }
    }
}

/// `UTimeZoneTransitionType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transition {
    Next,
    NextInclusive,
    Previous,
    PreviousInclusive,
}

/// Which side of a transition a local time is on that it skips or repeats
/// (`UCAL_TZ_LOCAL_FORMER`, `UCAL_TZ_LOCAL_LATTER`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Former,
    Latter,
}

/// An ICU `TimeZone`.
#[derive(Debug, Clone)]
pub(crate) enum ZoneSpec {
    /// An `OlsonTimeZone`.
    System(&'static SystemZone),
    /// A `SimpleTimeZone`: of a custom ID, or the unknown zone.
    Fixed { id: String, offset_ms: i32 },
}

fn seconds(ms: f64) -> i64 {
    #[allow(clippy::cast_possible_truncation)]
    let secs = (ms / 1000.0).floor() as i64;
    // Far enough for any date, near enough for the crate's arithmetic.
    secs.clamp(-1 << 48, 1 << 48)
}

#[allow(clippy::cast_precision_loss)]
fn millis(secs: i64) -> f64 {
    secs as f64 * 1000.0
}

impl ZoneSpec {
    /// `TimeZone::createTimeZone()`.
    pub fn create(id: &str) -> Self {
        if let Some(zone) = find(id) {
            return Self::System(zone);
        }
        match parse_custom_id(id) {
            Some(secs) => Self::Fixed {
                id: custom_id(secs),
                offset_ms: secs * 1000,
            },
            None => Self::Fixed {
                id: "Etc/Unknown".to_owned(),
                offset_ms: 0,
            },
        }
    }

    /// `TimeZone::createDefault()`: the zone of the host.
    pub fn host() -> Self {
        let of_env = std::env::var("TZ").ok();
        let of_env = of_env.map(|tz| tz.trim_start_matches(':').to_owned());
        let of_link = || {
            let link = std::fs::read_link("/etc/localtime").ok()?;
            let (_, id) = link.to_str()?.split_once("zoneinfo/")?;
            Some(id.to_owned())
        };
        let id = of_env.filter(|tz| !tz.is_empty()).or_else(of_link);
        id.map(|id| Self::create(&id))
            .filter(|zone| zone.id() != "Etc/Unknown")
            .unwrap_or_else(|| Self::create("UTC"))
    }

    pub fn id(&self) -> &str {
        match self {
            Self::System(zone) => zone.id,
            Self::Fixed { id, .. } => id,
        }
    }

    /// The standard offset and the daylight saving at `utc_ms`, in
    /// milliseconds.
    pub fn offset_at_ms(&self, utc_ms: f64) -> (i32, i32) {
        match self {
            Self::System(zone) => zone.offset_at(seconds(utc_ms)),
            Self::Fixed { offset_ms, .. } => (*offset_ms, 0),
        }
    }

    /// `BasicTimeZone::getOffsetFromLocal()`: `skipped` and `repeated` say
    /// which side a time is on that the clocks skip or have twice.
    pub fn offset_from_local_ms(&self, local_ms: f64, skipped: Side, repeated: Side) -> (i32, i32) {
        let Self::System(zone) = self else {
            return self.offset_at_ms(local_ms);
        };
        let local = seconds(local_ms);
        // Only a transition less than a day away can matter.
        let mut at = zone.previous(local + 86_401);
        let mut before = zone.offset_at(local + 86_400);
        while let Some(secs) = at {
            before = zone.offset_at(secs - 1);
            let after = zone.offset_at(secs);
            let forward = after.0 + after.1 >= before.0 + before.1;
            let first_side = if forward { skipped } else { repeated };
            let by = if forward == (first_side == Side::Latter) {
                before
            } else {
                after
            };
            if local >= secs + i64::from((by.0 + by.1) / 1000) {
                return after;
            }
            at = zone.previous(secs);
        }
        before
    }

    /// `ucal_getTimeZoneTransitionDate()`.
    pub fn transition_ms(&self, base_ms: f64, which: Transition) -> Option<f64> {
        let Self::System(zone) = self else {
            return None;
        };
        let base = seconds(base_ms);
        #[allow(clippy::float_cmp)]
        let whole = millis(base) == base_ms;
        let found = match which {
            Transition::Next => zone.next(base),
            Transition::NextInclusive => zone.next(if whole { base - 1 } else { base }),
            Transition::Previous => zone.previous(if whole { base } else { base + 1 }),
            Transition::PreviousInclusive => zone.previous(base + 1),
        };
        found.map(millis)
    }

    /// `TimeZone::hasSameRules()`.
    pub fn has_same_rules(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::System(a), Self::System(b)) => {
                // ICU finds zones alike that have no transitions.
                let none = |z: &SystemZone| z.next(i64::from(i32::MIN) * 4).is_none();
                a.target == b.target || none(a) && none(b) || a.offsets_and_changes_are(b)
            }
            (Self::Fixed { offset_ms: a, .. }, Self::Fixed { offset_ms: b, .. }) => a == b,
            _ => false,
        }
    }

    /// `TimeZone::getDSTSavings()`: of the rule that a zone ends with, or
    /// else an hour if it observes daylight time in the year of `now`.
    pub fn dst_savings_ms(&self, now: f64) -> i32 {
        const HOUR: i32 = 3_600_000;
        let Self::System(zone) = self else {
            return HOUR;
        };
        // 2100, when only rules are left.
        let mut at = zone.next(4_102_444_800);
        for _ in 0..2 {
            let Some(secs) = at else { break };
            let (_, dst) = zone.offset_at(secs);
            if dst != 0 {
                return dst;
            }
            at = zone.next(secs);
        }
        if self.uses_daylight_time(now) {
            HOUR
        } else {
            0
        }
    }

    /// `TimeZone::useDaylightTime()`: at any time in the year of `now`.
    pub fn uses_daylight_time(&self, now: f64) -> bool {
        let Self::System(zone) = self else {
            return false;
        };
        let (year, _, _) = php_date::time::date_from_epoch_days(seconds(now).div_euclid(86_400));
        let start_of = |year| php_date::time::epoch_days_from_ymd(year, 1, 1) * 86_400;
        let (start, end) = (start_of(year), start_of(year + 1));
        let mut at = Some(start);
        while let Some(secs) = at.filter(|&secs| secs < end) {
            if zone.offset_at(secs).1 != 0 {
                return true;
            }
            at = zone.next(secs);
        }
        false
    }
}

/// `TimeZone::parseCustomID()`: the seconds of `GMT±h`, `±hh`, `±hmm`,
/// `±hhmm`, `±hhmmss`, `±hh:mm` or `±hh:mm:ss`.
pub(crate) fn parse_custom_id(id: &str) -> Option<i32> {
    let (gmt, rest) = id.split_at_checked(3)?;
    let sign = match rest.as_bytes().first()? {
        b'-' => -1,
        b'+' => 1,
        _ => return None,
    };
    let digits = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<i32>().ok())?
    };
    let parts: Vec<&str> = rest[1..].split(':').collect();
    let (hour, min, sec) = match parts[..] {
        [all] => {
            let n = digits(all)?;
            match all.len() {
                1 | 2 => (n, 0, 0),
                3 | 4 => (n / 100, n % 100, 0),
                5 | 6 => (n / 10_000, n / 100 % 100, n % 100),
                _ => return None,
            }
        }
        [hour, ref rest @ ..] if rest.len() <= 2 && matches!(hour.len(), 1 | 2) => {
            if rest.iter().any(|p| p.len() != 2) {
                return None;
            }
            let sec = rest.get(1).map_or(Some(0), |s| digits(s))?;
            (digits(hour)?, digits(rest[0])?, sec)
        }
        _ => return None,
    };
    let valid = gmt.eq_ignore_ascii_case("GMT") && hour <= 23 && min <= 59 && sec <= 59;
    valid.then_some(sign * (hour * 3600 + min * 60 + sec))
}

/// `TimeZone::formatCustomID()`.
pub(crate) fn custom_id(secs: i32) -> String {
    if secs == 0 {
        return "GMT".to_owned();
    }
    let sign = if secs < 0 { '-' } else { '+' };
    let abs = secs.unsigned_abs();
    let (hour, min, sec) = (abs / 3600, abs / 60 % 60, abs % 60);
    if sec == 0 {
        format!("GMT{sign}{hour:02}:{min:02}")
    } else {
        format!("GMT{sign}{hour:02}:{min:02}:{sec:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values: /usr/bin/php8.5 (ICU 74.2, tz 2023c).
    #[test]
    fn local_times_at_a_transition() {
        let zone = ZoneSpec::create("America/New_York");
        let off = |ms, skipped, repeated| zone.offset_from_local_ms(ms, skipped, repeated);
        let (std, dst) = ((-18_000_000, 0), (-18_000_000, 3_600_000));
        // 2013-03-10 02:30, which is skipped, and 2013-11-03 01:30, twice.
        assert_eq!(off(1_362_882_600_000.0, Side::Former, Side::Latter), std);
        assert_eq!(off(1_362_882_600_000.0, Side::Latter, Side::Latter), dst);
        assert_eq!(off(1_383_442_200_000.0, Side::Former, Side::Former), dst);
        assert_eq!(off(1_383_442_200_000.0, Side::Former, Side::Latter), std);
    }

    #[test]
    fn custom_ids() {
        for (id, want) in [
            ("GMT+5", "GMT+05:00"),
            ("gmt-0330", "GMT-03:30"),
            ("GMT+1:02", "GMT+01:02"),
            ("GMT+01:02:03", "GMT+01:02:03"),
            ("GMT-00:00", "GMT"),
            ("GMT+24", "Etc/Unknown"),
            ("GMT+1:2", "Etc/Unknown"),
            ("+01:00", "Etc/Unknown"),
            ("UTC+1", "Etc/Unknown"),
            ("", "Etc/Unknown"),
        ] {
            assert_eq!(ZoneSpec::create(id).id(), want, "{id}");
        }
    }
}
