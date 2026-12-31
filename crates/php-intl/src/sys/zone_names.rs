// Derived from ICU 74.2 icu4c/source/i18n/tzfmt.cpp, tzgnames.cpp and
// tznames_impl.cpp
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! The names of time zones and how their offsets are written, from the
//! `zoneStrings` of ICU's bundles (`TimeZoneFormat`).

use std::rc::Rc;

use super::zones::{self, SystemZone, Transition, ZoneSpec};
use crate::icu4x::numdata::{sym, LocaleData};
use crate::locdisp::resbund::{self, Node, Opened};
use crate::ustr;

/// `UTimeZoneFormatStyle`, without those of ISO 8601 and of the IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZoneStyle {
    Long,
    Short,
    LongGeneric,
    ShortGeneric,
    LongGmt,
    ShortGmt,
    City,
    Location,
}

/// The half year in which daylight time makes a standard name wrong.
const DST_CHECK_MS: f64 = 184.0 * 86_400_000.0;

/// `TimeZoneFormat` of a locale.
pub(crate) struct ZoneNames<'a> {
    locale: &'a str,
    bundle: Option<Rc<Opened>>,
}

impl<'a> ZoneNames<'a> {
    pub fn new(locale: &'a str) -> Self {
        let default = crate::common::default_locale();
        let bundle = resbund::open(crate::locdisp::zone(), locale.as_bytes(), &default);
        Self {
            locale,
            bundle: bundle.ok(),
        }
    }

    /// A string of `zoneStrings`; CLDR marks a name that is not to be
    /// inherited.
    fn string(&self, key: &str) -> Option<&'static str> {
        let found = self
            .bundle
            .as_ref()?
            .lookup(&format!("zoneStrings/{key}"))?;
        (!found.is_empty() && found != "∅∅∅").then_some(found)
    }

    /// A name (`ls` of the long ones, the standard one) of a zone, or of a
    /// metazone, `meta`.
    fn name(&self, zone: &str, width: &str) -> Option<&'static str> {
        self.string(&format!("{}/{width}", zone.replace('/', ":")))
    }

    fn metazone(&self, metazone: &str, width: &str) -> Option<&'static str> {
        self.string(&format!("meta:{metazone}/{width}"))
    }

    /// `TimeZoneNames::getDisplayName()` for standard or daylight time at
    /// `utc_ms`, whether that is in force or not.
    pub fn specific(
        &self,
        zone: &ZoneSpec,
        utc_ms: f64,
        short: bool,
        daylight: bool,
    ) -> Option<&'static str> {
        let ZoneSpec::System(zone) = zone else {
            return None;
        };
        let width = match (short, daylight) {
            (false, false) => "ls",
            (false, true) => "ld",
            (true, false) => "ss",
            (true, true) => "sd",
        };
        let own = self.name(zone.canonical, width);
        own.or_else(|| self.metazone(zone.metazone(utc_ms)?, width))
    }

    /// `TimeZoneFormat::format()` of a zone at a time.
    pub fn format(&self, zone: &ZoneSpec, utc_ms: f64, style: ZoneStyle) -> String {
        let (raw, dst) = zone.offset_at_ms(utc_ms);
        let short = matches!(
            style,
            ZoneStyle::Short | ZoneStyle::ShortGeneric | ZoneStyle::ShortGmt
        );
        let name = match style {
            ZoneStyle::Long | ZoneStyle::Short => {
                let name = self.specific(zone, utc_ms, short, dst != 0);
                name.map(str::to_owned)
            }
            ZoneStyle::LongGeneric | ZoneStyle::ShortGeneric => {
                let name = self.generic(zone, utc_ms, short);
                name.or_else(|| self.location(zone))
            }
            ZoneStyle::Location => self.location(zone),
            ZoneStyle::City => {
                let city = match zone {
                    ZoneSpec::System(zone) => self.city(zone.canonical),
                    ZoneSpec::Fixed { .. } => None,
                };
                let unknown = || self.name("Etc/Unknown", "ec").unwrap_or("Unknown");
                Some(city.unwrap_or_else(|| unknown().to_owned()))
            }
            ZoneStyle::LongGmt | ZoneStyle::ShortGmt => None,
        };
        name.unwrap_or_else(|| self.gmt(raw + dst, short))
    }

    /// `getExemplarLocationName()`.
    fn city(&self, id: &str) -> Option<String> {
        if let Some(name) = self.name(id, "ec") {
            return Some(name.to_owned());
        }
        let (_, city) = id.rsplit_once('/')?;
        if id.starts_with("Etc/") || id.starts_with("SystemV/") {
            return None;
        }
        Some(city.replace('_', " "))
    }

    fn region(&self, region: &str) -> String {
        let id = format!("und_{region}");
        let kind = super::loc::Display::Region;
        ustr::from_u16_lossy(&super::loc::display(kind, &id, self.locale).0)
    }

    /// `getGenericLocationName()`: of a country, or of a city in one with
    /// several zones.
    pub fn location(&self, zone: &ZoneSpec) -> Option<String> {
        let ZoneSpec::System(zone) = zone else {
            return None;
        };
        let canonical = zones::find(zone.canonical)?;
        if canonical.region == "001" {
            return None;
        }
        let of = if canonical.primary {
            self.region(canonical.region)
        } else {
            self.city(canonical.id).unwrap_or_default()
        };
        let format = self.string("regionFormat").unwrap_or("{0}");
        Some(format.replace("{0}", &of))
    }

    /// `formatGenericNonLocationName()`: the time of a metazone, whether it is
    /// standard or daylight time.
    fn generic(&self, zone: &ZoneSpec, utc_ms: f64, short: bool) -> Option<String> {
        let ZoneSpec::System(system) = zone else {
            return None;
        };
        let width = if short { "sg" } else { "lg" };
        if let Some(name) = self.name(system.canonical, width) {
            return Some(name.to_owned());
        }
        let metazone = system.metazone(utc_ms)?;
        let generic = self.metazone(metazone, width);
        let (raw, dst) = zone.offset_at_ms(utc_ms);
        // Away from any daylight time the name is that of standard time.
        if dst == 0 && !Self::is_near_daylight_time(zone, utc_ms) {
            let standard = self.specific(zone, utc_ms, short, false);
            let same =
                |name: &&str| generic.is_some_and(|g| g.to_lowercase() == name.to_lowercase());
            if let Some(name) = standard.filter(|name| !same(name)) {
                return Some(name.to_owned());
            }
        }
        let generic = generic?;
        let golden = zones::of_metazone(metazone, &self.target_region());
        let golden = golden.filter(|&id| id != system.canonical);
        if let Some(golden) = golden.map(ZoneSpec::create) {
            let local = utc_ms + f64::from(raw + dst);
            let side = (zones::Side::Former, zones::Side::Latter);
            if golden.offset_from_local_ms(local, side.0, side.1) != (raw, dst) {
                return Some(self.partial_location(system, metazone, generic));
            }
        }
        Some(generic.to_owned())
    }

    fn is_near_daylight_time(zone: &ZoneSpec, utc_ms: f64) -> bool {
        let daylight = |ms: f64| zone.offset_at_ms(ms).1 != 0;
        let before = zone.transition_ms(utc_ms, Transition::PreviousInclusive);
        if before.is_some_and(|t| utc_ms - t < DST_CHECK_MS && daylight(t - 1.0)) {
            return true;
        }
        let after = zone.transition_ms(utc_ms, Transition::Next);
        after.is_some_and(|t| t - utc_ms < DST_CHECK_MS && daylight(t))
    }

    /// The region of the locale, or that of its likely subtags.
    fn target_region(&self) -> String {
        let region = super::loc::country(self.locale).unwrap_or_default();
        if !region.is_empty() {
            return region;
        }
        let full = super::loc::add_likely_subtags(self.locale).unwrap_or_default();
        super::loc::country(&full).unwrap_or_default()
    }

    /// `getPartialLocationName()`: `Pacific Time (Los Angeles)`.
    fn partial_location(&self, zone: &SystemZone, metazone: &str, name: &str) -> String {
        let region = zones::find(zone.canonical).map_or("001", |z| z.region);
        let location =
            if region != "001" && zones::of_metazone(metazone, region) == Some(zone.canonical) {
                self.region(region)
            } else {
                let city = self.city(zone.canonical);
                city.unwrap_or_else(|| zone.canonical.to_owned())
            };
        let format = self.string("fallbackFormat").unwrap_or("{1} ({0})");
        format.replace("{0}", &location).replace("{1}", name)
    }

    /// The parts of the format of an offset: its sign and what comes before
    /// the hours, what separates it from the minutes, and what follows them.
    fn offset_format(&self, negative: bool) -> (&'static str, &'static str, &'static str) {
        let formats = self.string("hourFormat").unwrap_or("+HH:mm;-HH:mm");
        let (positive, minus) = formats.split_once(';').unwrap_or((formats, formats));
        let format = if negative { minus } else { positive };
        let hours = format.find('H').unwrap_or(0);
        let after_hours = format.rfind('H').map_or(0, |i| i + 1);
        let minutes = format.find("mm").unwrap_or(format.len());
        (
            &format[..hours],
            &format[after_hours.min(minutes)..minutes],
            format.get(minutes + 2..).unwrap_or_default(),
        )
    }

    /// `formatOffsetLocalizedGMT()`.
    pub fn gmt(&self, offset_ms: i32, short: bool) -> String {
        let secs = offset_ms.unsigned_abs() / 1000;
        if secs == 0 {
            return self.string("gmtZeroFormat").unwrap_or("GMT").to_owned();
        }
        let (sign, separator, end) = self.offset_format(offset_ms < 0);
        let (hour, minute, second) = (secs / 3600, secs / 60 % 60, secs % 60);
        let digits = |text: String| localized_digits(self.locale, &text);
        let mut offset = sign.to_owned();
        offset += &digits(if short {
            hour.to_string()
        } else {
            format!("{hour:02}")
        });
        if !short || minute != 0 || second != 0 {
            offset += separator;
            offset += &digits(format!("{minute:02}"));
            if second != 0 {
                offset += separator;
                offset += &digits(format!("{second:02}"));
            }
            offset += end;
        }
        let format = self.string("gmtFormat").unwrap_or("GMT{0}");
        format.replace("{0}", &offset)
    }

    /// `parseOffsetLocalizedGMT()`: the offset at the start of `text` in the
    /// locale's format, in milliseconds, and its length.
    pub fn parse_gmt(&self, text: &str) -> Option<(i32, usize)> {
        let format = self.string("gmtFormat").unwrap_or("GMT{0}");
        let (before, after) = format.split_once("{0}")?;
        let rest = text.strip_prefix(before)?;
        for negative in [true, false] {
            let (sign, separator, end) = self.offset_format(negative);
            // What a date is read with skips spaces, and marks of direction.
            let bare = sign.trim_start_matches(['\u{200E}', '\u{200F}', ' ']);
            let signed = rest.strip_prefix(sign).or_else(|| rest.strip_prefix(bare));
            let Some(mut rest) = signed else {
                continue;
            };
            let mut fields = [0; 3];
            let mut n = 0;
            while n < 3 {
                let next = if n == 0 {
                    Some(rest)
                } else {
                    rest.strip_prefix(separator)
                };
                let Some((value, tail)) = next.and_then(|r| self.two_digits(r)) else {
                    break;
                };
                fields[n] = value;
                rest = tail;
                n += 1;
            }
            if n == 0 {
                continue;
            }
            // The short form does not have what follows the minutes.
            let whole = rest.strip_prefix(end).and_then(|r| r.strip_prefix(after));
            let Some(rest) = whole.or_else(|| rest.strip_prefix(after)) else {
                continue;
            };
            let secs = fields[0] * 3600 + fields[1] * 60 + fields[2];
            let offset = if negative { -secs } else { secs } * 1000;
            return Some((offset, text.len() - rest.len()));
        }
        let zero = self.string("gmtZeroFormat").unwrap_or("GMT");
        text.starts_with(zero).then_some((0, zero.len()))
    }

    fn two_digits<'t>(&self, text: &'t str) -> Option<(i32, &'t str)> {
        let digit = |c: char| digit_value(self.locale, c);
        let mut chars = text.chars();
        let mut value = digit(chars.next()?)?;
        let mut rest = chars.as_str();
        if let Some(d) = chars.next().and_then(digit) {
            value = value * 10 + d;
            rest = chars.as_str();
        }
        Some((value, rest))
    }

    /// `TimeZoneNames::find()`: of the names of standard and daylight time
    /// the one `matches` finds the longest, the zone it stands for, and
    /// whether it is of daylight time.
    pub fn find(
        &self,
        short: bool,
        matches: impl Fn(&str) -> usize,
    ) -> Option<(ZoneSpec, bool, usize)> {
        let widths = if short {
            [("ss", false), ("sd", true)]
        } else {
            [("ls", false), ("ld", true)]
        };
        let mut best: Option<(&'static str, bool, usize)> = None;
        for root in self.bundle.as_ref()?.bundles() {
            let Some(Node::Table(strings)) = root.item_by_key("zoneStrings") else {
                continue;
            };
            for (key, names) in strings.iter() {
                for (width, daylight) in widths {
                    let Some(Node::Str(name)) = names.item_by_key(width) else {
                        continue;
                    };
                    let length = matches(name);
                    // Another bundle's name may be hidden by a nearer one.
                    if length > best.map_or(0, |b| b.2)
                        && self.string(&format!("{key}/{width}")) == Some(name)
                    {
                        best = Some((key, daylight, length));
                    }
                }
            }
        }
        let (key, daylight, length) = best?;
        let id = match key.strip_prefix("meta:") {
            Some(metazone) => zones::of_metazone(metazone, &self.target_region())?.to_owned(),
            None => key.replace(':', "/"),
        };
        Some((ZoneSpec::create(&id), daylight, length))
    }
}

/// Digits as the locale writes them.
pub(crate) fn localized_digits(locale: &str, ascii: &str) -> String {
    let data = LocaleData::get(locale);
    if data.symbols[sym::ZERO_DIGIT] == "0" {
        return ascii.to_owned();
    }
    let digit = |c: char| match c.to_digit(10) {
        Some(0) => data.symbols[sym::ZERO_DIGIT].clone(),
        Some(n) => data.symbols[sym::ONE_DIGIT + n as usize - 1].clone(),
        None => c.to_string(),
    };
    ascii.chars().map(digit).collect()
}

/// The value of a digit, of ASCII or of the locale.
pub(crate) fn digit_value(locale: &str, c: char) -> Option<i32> {
    if let Some(d) = c.to_digit(10) {
        return i32::try_from(d).ok();
    }
    let data = LocaleData::get(locale);
    let own = |i: &i32| {
        let i = usize::try_from(*i).unwrap_or(0);
        let i = if i == 0 {
            sym::ZERO_DIGIT
        } else {
            sym::ONE_DIGIT + i - 1
        };
        data.symbols[i].chars().eq([c])
    };
    (0..10).find(own)
}
