// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Calendars and the time-zone functions of the former `ucal_*` binding.
//!
//! ICU is gone from the build. Until the Rust calendar lands, no calendar
//! can be made: [`Calendar::open`] fails with `U_UNSUPPORTED_ERROR`, so the
//! methods of the (uninhabited) handle can never run, and the zone queries
//! fail the same way.

use super::Never;
use crate::error::UErrorCode;

/// `UCalendarType`.
pub mod caltype {
    /// `UCAL_TRADITIONAL` / `UCAL_DEFAULT`
    pub const TRADITIONAL: i32 = 0;
    /// `UCAL_GREGORIAN`
    pub const GREGORIAN: i32 = 1;
}

const UNSUPPORTED: UErrorCode = UErrorCode::UNSUPPORTED_ERROR;

/// A calendar. None can be made yet (see the module docs).
#[derive(Debug)]
pub struct Calendar(Never);

#[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)]
impl Calendar {
    /// `ucal_open(zone, locale, type)`.
    pub fn open(
        _zone: Option<&[u16]>,
        _locale: Option<&str>,
        _ty: i32,
    ) -> Result<Self, UErrorCode> {
        Err(UNSUPPORTED)
    }

    /// `ucal_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getMillis()`.
    pub fn millis(&self) -> Result<f64, UErrorCode> {
        self.0.any()
    }

    /// `ucal_setMillis()`.
    pub fn set_millis(&mut self, _t: f64) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `ucal_get()`.
    pub fn get(&self, _field: i32) -> Result<i32, UErrorCode> {
        self.0.any()
    }

    /// `ucal_set()`.
    pub fn set(&mut self, _field: i32, _value: i32) {
        match self.0 {}
    }

    /// `ucal_isSet()`.
    pub fn is_set(&self, _field: i32) -> bool {
        self.0.any()
    }

    /// `ucal_clear()`.
    pub fn clear(&mut self) {
        match self.0 {}
    }

    /// `ucal_clearField()`.
    pub fn clear_field(&mut self, _field: i32) {
        match self.0 {}
    }

    /// `ucal_add()`.
    pub fn add(&mut self, _field: i32, _amount: i32) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `ucal_roll()`.
    pub fn roll(&mut self, _field: i32, _amount: i32) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `ucal_getLimit()`.
    pub fn limit(&self, _field: i32, _ty: i32) -> Result<i32, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getAttribute()`.
    pub fn attribute(&self, _attr: i32) -> i32 {
        self.0.any()
    }

    /// `ucal_setAttribute()`.
    pub fn set_attribute(&mut self, _attr: i32, _v: i32) {
        match self.0 {}
    }

    /// `ucal_getTimeZoneID()`.
    pub fn time_zone_id(&self) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `ucal_setTimeZone()`.
    pub fn set_time_zone(&mut self, _id: &[u16]) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `ucal_getTimeZoneDisplayName()`.
    pub fn time_zone_display_name(&self, _ty: i32, _locale: &str) -> Result<Vec<u16>, UErrorCode> {
        self.0.any()
    }

    /// `ucal_inDaylightTime()`.
    pub fn in_daylight_time(&self) -> Result<bool, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getGregorianChange()`.
    pub fn gregorian_change(&self) -> Result<f64, UErrorCode> {
        self.0.any()
    }

    /// `ucal_setGregorianChange()`.
    pub fn set_gregorian_change(&mut self, _d: f64) -> Result<(), UErrorCode> {
        self.0.any()
    }

    /// `ucal_equivalentTo()`.
    pub fn equivalent_to(&self, _other: &Calendar) -> bool {
        self.0.any()
    }

    /// `ucal_getLocaleByType()`.
    pub fn locale_by_type(&self, _ty: i32) -> Result<String, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getType()`.
    pub fn cal_type(&self) -> Result<String, UErrorCode> {
        self.0.any()
    }

    /// `Calendar::getTemporalMonthCode()`.
    pub fn temporal_month_code(&self) -> Result<String, UErrorCode> {
        self.0.any()
    }

    /// Whether the calendar is a `GregorianCalendar`.
    pub fn is_gregorian(&self) -> bool {
        self.0.any()
    }

    /// `ucal_getDayOfWeekType()`.
    pub fn day_of_week_type(&self, _dow: i32) -> Result<i32, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getWeekendTransition()`.
    pub fn weekend_transition(&self, _dow: i32) -> Result<i32, UErrorCode> {
        self.0.any()
    }

    /// `ucal_isWeekend()`.
    pub fn is_weekend(&self, _date: f64) -> Result<bool, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getFieldDifference()`.
    pub fn field_difference(&mut self, _target: f64, _field: i32) -> Result<i32, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getTimeZoneTransitionDate()`.
    pub fn transition(&self, _ty: i32) -> Result<Option<f64>, UErrorCode> {
        self.0.any()
    }

    /// `ucal_getTimeZoneOffsetFromLocal()`.
    pub fn offset_from_local(
        &self,
        _non_existing: i32,
        _duplicated: i32,
    ) -> Result<(i32, i32), UErrorCode> {
        self.0.any()
    }
}

/// `ucal_getNow()`: milliseconds since the Unix epoch.
pub fn now() -> f64 {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    d.as_secs_f64() * 1000.0
}

/// `ucal_getDefaultTimeZone()`.
pub fn default_time_zone() -> Result<Vec<u16>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_getDSTSavings()`.
pub fn dst_savings(_id: &[u16]) -> Result<i32, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_getCanonicalTimeZoneID()`: the canonical ID and whether it is a
/// system zone.
pub fn canonical_id(_id: &[u16]) -> Result<(Vec<u16>, bool), UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_getIanaTimeZoneID()`.
pub fn iana_id(_id: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_getWindowsTimeZoneID()`.
pub fn windows_id(_id: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_getTimeZoneIDForWindowsID()`.
pub fn id_for_windows_id(_winid: &[u16], _region: Option<&str>) -> Result<Vec<u16>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// Result of [`id_for_windows_id_ascii`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinIdAscii {
    /// Found an ASCII IANA ID of `n` bytes written into `out[..n]`.
    Found(usize),
    /// Unknown Windows timezone ID.
    Unknown,
    /// The caller should fall back to the general path
    /// ([`id_for_windows_id`]).
    Fallback,
}

/// Stack fast path for [`id_for_windows_id`]; always defers to it for now.
pub fn id_for_windows_id_ascii(
    _win: &[u8],
    _region: Option<&[u8]>,
    _out: &mut [u8; 128],
) -> WinIdAscii {
    WinIdAscii::Fallback
}

/// `ucal_getTZDataVersion()`: the tz data version of the ICU 74.2 data the
/// Rust tables come from.
pub fn tz_data_version() -> Result<String, UErrorCode> {
    Ok("2023c".to_owned())
}

/// `ucal_openTimeZones()`.
pub fn all_time_zones() -> Result<Vec<String>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_openCountryTimeZones()`.
pub fn country_time_zones(_country: &str) -> Result<Vec<String>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// `ucal_openTimeZoneIDEnumeration()`.
pub fn time_zone_id_enumeration(
    _zone_type: i32,
    _region: Option<&str>,
    _raw_offset: Option<i32>,
) -> Result<Vec<String>, UErrorCode> {
    Err(UNSUPPORTED)
}

/// ICU's `CAL_TYPES`: every calendar type, in ICU's order.
const CAL_TYPES: [&str; 18] = [
    "gregorian",
    "japanese",
    "buddhist",
    "roc",
    "persian",
    "islamic-civil",
    "islamic",
    "hebrew",
    "chinese",
    "indian",
    "coptic",
    "ethiopic",
    "ethiopic-amete-alem",
    "iso8601",
    "dangi",
    "islamic-umalqura",
    "islamic-tbla",
    "islamic-rgsa",
];

/// `supplementalData/calendarPreferenceData` of ICU 74.2 (CLDR 44): the
/// regions whose preference is not plain `gregorian` (the `001` default).
const CALENDAR_PREFERENCE: [(&[&str], &[&str]); 14] = [
    (
        &["AE", "BH", "KW", "QA"],
        &[
            "gregorian",
            "islamic-umalqura",
            "islamic",
            "islamic-civil",
            "islamic-tbla",
        ],
    ),
    (
        &["AF", "IR"],
        &[
            "persian",
            "gregorian",
            "islamic",
            "islamic-civil",
            "islamic-tbla",
        ],
    ),
    (
        &["AL", "AZ", "MV", "TJ", "TM", "TR", "UZ", "XK"],
        &["gregorian", "islamic-civil", "islamic-tbla"],
    ),
    (
        &[
            "BD", "DJ", "DZ", "EH", "ER", "ID", "IQ", "JO", "KM", "LB", "LY", "MA", "MR", "MY",
            "NE", "OM", "PK", "PS", "SD", "SY", "TD", "TN", "YE",
        ],
        &["gregorian", "islamic", "islamic-civil", "islamic-tbla"],
    ),
    (&["CN", "CX", "HK", "MO", "SG"], &["gregorian", "chinese"]),
    (
        &["EG"],
        &[
            "gregorian",
            "coptic",
            "islamic",
            "islamic-civil",
            "islamic-tbla",
        ],
    ),
    (&["ET"], &["gregorian", "ethiopic"]),
    (
        &["IL"],
        &[
            "gregorian",
            "hebrew",
            "islamic",
            "islamic-civil",
            "islamic-tbla",
        ],
    ),
    (&["IN"], &["gregorian", "indian"]),
    (&["JP"], &["gregorian", "japanese"]),
    (&["KR"], &["gregorian", "dangi"]),
    (
        &["SA"],
        &["islamic-umalqura", "gregorian", "islamic", "islamic-rgsa"],
    ),
    (&["TH"], &["buddhist", "gregorian"]),
    (&["TW"], &["gregorian", "roc", "chinese"]),
];

/// `ulocimp_getRegionForSupplementalData(locale, inferRegion = true)` as of
/// ICU 74: a six-letter `rg` keyword ending in `zzzz`, else the region
/// subtag, else the region of the likely subtags.
fn region_for_supplemental_data(locale: &str) -> String {
    if let Ok(rg) = super::loc::keyword_value(locale, "rg") {
        let rg = rg.to_ascii_uppercase();
        if rg.len() == 6 && rg.ends_with("ZZZZ") {
            return rg[..2].to_owned();
        }
    }
    match super::loc::country(locale) {
        Ok(region) if !region.is_empty() => region,
        _ => super::loc::add_likely_subtags(locale)
            .and_then(|full| super::loc::country(&full))
            .unwrap_or_default(),
    }
}

/// `ucal_getKeywordValuesForLocale()`. ICU ignores the key: the values are
/// the calendar types the locale's region prefers, then (unless only the
/// commonly used ones are asked for) every other type.
pub fn keyword_values_for_locale(
    _key: &str,
    locale: &str,
    commonly_used: bool,
) -> Result<Vec<String>, UErrorCode> {
    let region = region_for_supplemental_data(locale);
    let preferred = CALENDAR_PREFERENCE
        .iter()
        .find(|(regions, _)| regions.contains(&region.as_str()))
        .map_or(&["gregorian"][..], |&(_, order)| order);
    let mut values: Vec<String> = preferred.iter().map(|&t| t.to_owned()).collect();
    if !commonly_used {
        for t in CAL_TYPES {
            if !preferred.contains(&t) {
                values.push(t.to_owned());
            }
        }
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::keyword_values_for_locale;

    fn common(locale: &str) -> String {
        keyword_values_for_locale("calendar", locale, true)
            .expect("values")
            .join(" ")
    }

    // Expected values: /usr/bin/php8.5 (ICU 74.2),
    // IntlCalendar::getKeywordValuesForLocale('calendar', $locale, true).
    #[test]
    fn commonly_used_values_follow_the_region() {
        for (locale, want) in [
            (
                "fa_IR",
                "persian gregorian islamic islamic-civil islamic-tbla",
            ),
            (
                "fa-IR",
                "persian gregorian islamic islamic-civil islamic-tbla",
            ),
            ("fa", "persian gregorian islamic islamic-civil islamic-tbla"),
            ("ar", "gregorian coptic islamic islamic-civil islamic-tbla"),
            ("th", "buddhist gregorian"),
            ("ja", "gregorian japanese"),
            ("zh", "gregorian chinese"),
            ("zh_Hant", "gregorian roc chinese"),
            ("he", "gregorian hebrew islamic islamic-civil islamic-tbla"),
            ("und_SA", "islamic-umalqura gregorian islamic islamic-rgsa"),
            ("und_001", "gregorian"),
            ("en", "gregorian"),
            ("xx", "gregorian"),
            ("en_US@rg=thzzzz", "buddhist gregorian"),
            (
                "en@rg=sazzzz",
                "islamic-umalqura gregorian islamic islamic-rgsa",
            ),
            ("ar_SA@rg=uszzzz", "gregorian"),
            ("en@rg=th", "gregorian"),
            ("en@sd=thbk", "gregorian"),
            ("en_US@calendar=japanese", "gregorian"),
        ] {
            assert_eq!(common(locale), want, "{locale}");
        }
    }

    #[test]
    fn all_values_append_the_other_types_in_icu_order() {
        let fa = keyword_values_for_locale("calendar", "fa_IR", false).expect("values");
        assert_eq!(
            fa.join(" "),
            "persian gregorian islamic islamic-civil islamic-tbla japanese buddhist roc \
             hebrew chinese indian coptic ethiopic ethiopic-amete-alem iso8601 dangi \
             islamic-umalqura islamic-rgsa"
        );
        let en = keyword_values_for_locale("currency", "en", false).expect("values");
        assert_eq!(
            en.join(" "),
            "gregorian japanese buddhist roc persian islamic-civil islamic hebrew chinese \
             indian coptic ethiopic ethiopic-amete-alem iso8601 dangi islamic-umalqura \
             islamic-tbla islamic-rgsa"
        );
    }
}
