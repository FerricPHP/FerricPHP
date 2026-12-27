// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Rust skeleton-based number formatter (`unumf_*`) and number range formatter
//! (`unumrf_*`), reusing `fixed_decimal`, `icu_decimal`, `icu_plurals`,
//! `icu_experimental`, and `crate::icu4x::{numdata, numfmt}`.

use std::borrow::Cow;
use std::str::FromStr;

use fixed_decimal::{Decimal, RoundingIncrement, SignedRoundingMode, UnsignedRoundingMode};
use icu_decimal::preferences::CompactDecimalFormatterPreferences;
use icu_decimal::CompactDecimalFormatter;
use icu_experimental::dimension::provider::currency::extended::CurrencyExtendedDataV1;
use icu_experimental::dimension::provider::currency::patterns::CurrencyPatternsDataV1;
use icu_experimental::dimension::provider::units::categorized_display_names::{
    UnitsNamesAreaCoreV1, UnitsNamesAreaExtendedV1, UnitsNamesDurationCoreV1,
    UnitsNamesDurationExtendedV1, UnitsNamesLengthCoreV1, UnitsNamesLengthExtendedV1,
    UnitsNamesMassCoreV1, UnitsNamesMassExtendedV1, UnitsNamesVolumeCoreV1,
    UnitsNamesVolumeExtendedV1,
};
use icu_experimental::dimension::provider::units::display_names::UnitsDisplayNames;
use icu_experimental::dimension::provider::units::essentials::UnitsEssentialsV1;
use icu_experimental::provider::Baked as ExpBaked;
use icu_plurals::{PluralRules, PluralRulesPreferences};
use icu_provider::{
    DataIdentifierBorrowed, DataLocale, DataMarkerAttributes, DataPayload, DataProvider,
    DataRequest,
};
use writeable::Writeable;

use crate::error::UErrorCode;
use crate::ffi::UParseError;
use crate::icu4x::decimal::shortest;
use crate::icu4x::numdata::{self, sym, LocaleData};
use crate::ustr;

/// `U_NUMBER_SKELETON_SYNTAX_ERROR` (65811) & `U_NUMBER_ARG_OUTOFBOUNDS_ERROR` (65810).
const SKELETON_SYNTAX_ERROR: UErrorCode = UErrorCode::NUMBER_SKELETON_SYNTAX_ERROR;
const ARG_OUTOFBOUNDS_ERROR: UErrorCode = UErrorCode::NUMBER_ARG_OUTOFBOUNDS_ERROR;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Notation {
    Simple,
    CompactShort,
    CompactLong,
    Scientific,
    Engineering,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum UnitSpec {
    None,
    Percent,
    Permille,
    Currency(String),
    Measure(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitWidth {
    Short,
    Narrow,
    FullName,
    IsoCode,
    Formal,
    Variant,
    Hidden,
}

#[derive(Debug, Clone, PartialEq)]
enum Precision {
    Default,
    Integer,
    Unlimited,
    CurrencyStandard,
    CurrencyCash,
    Fraction { min: usize, max: usize },
    Significant { min: usize, max: usize },
    Increment(f64, String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Auto,
    Off,
    Min2,
    OnAligned,
    Thousands,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SignDisplay {
    Auto,
    Always,
    Never,
    Accounting,
    AccountingAlways,
    ExceptZero,
    AccountingExceptZero,
    Negative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoundingMode {
    HalfEven,
    Ceiling,
    Floor,
    Down,
    Up,
    HalfDown,
    HalfUp,
    Unnecessary,
}

#[derive(Debug, Clone)]
struct ParsedSkeleton {
    notation: Notation,
    unit: UnitSpec,
    per_unit: Option<String>,
    unit_width: Option<UnitWidth>,
    precision: Precision,
    rounding: Option<RoundingMode>,
    grouping: Option<Grouping>,
    min_int: Option<usize>,
    max_int: Option<usize>,
    sign: Option<SignDisplay>,
    decimal_always: Option<bool>,
    scale: Option<(f64, String)>,
    numbering_system: Option<String>,
}

impl Default for ParsedSkeleton {
    fn default() -> Self {
        Self {
            notation: Notation::Simple,
            unit: UnitSpec::None,
            per_unit: None,
            unit_width: None,
            precision: Precision::Default,
            rounding: None,
            grouping: None,
            min_int: None,
            max_int: None,
            sign: None,
            decimal_always: None,
            scale: None,
            numbering_system: None,
        }
    }
}

/// Validates a CLDR measure-unit identifier (`<category>-<unit>`).
fn is_valid_measure_unit(id: &str) -> bool {
    const VALID_UNITS: &[&str] = &[
        // acceleration
        "acceleration-g-force",
        "acceleration-meter-per-square-second",
        // angle
        "angle-arc-minute",
        "angle-arc-second",
        "angle-degree",
        "angle-radian",
        "angle-revolution",
        "angle-steradian",
        // area
        "area-acre",
        "area-dunam",
        "area-hectare",
        "area-square-centimeter",
        "area-square-foot",
        "area-square-inch",
        "area-square-kilometer",
        "area-square-meter",
        "area-square-mile",
        "area-square-yard",
        // concentr
        "concentr-item",
        "concentr-karat",
        "concentr-katal",
        "concentr-milligram-ofglucose-per-deciliter",
        "concentr-millimole-per-liter",
        "concentr-mole",
        "concentr-ofglucose",
        "concentr-percent",
        "concentr-permille",
        "concentr-permillion",
        "concentr-permyriad",
        "concentr-portion-per-1e9",
        // consumption
        "consumption-liter-per-100-kilometer",
        "consumption-liter-per-kilometer",
        "consumption-mile-per-gallon",
        "consumption-mile-per-gallon-imperial",
        // digital
        "digital-bit",
        "digital-byte",
        "digital-gigabit",
        "digital-gigabyte",
        "digital-kilobit",
        "digital-kilobyte",
        "digital-megabit",
        "digital-megabyte",
        "digital-petabyte",
        "digital-terabit",
        "digital-terabyte",
        // duration
        "duration-century",
        "duration-day",
        "duration-day-person",
        "duration-decade",
        "duration-hour",
        "duration-microsecond",
        "duration-millisecond",
        "duration-minute",
        "duration-month",
        "duration-month-person",
        "duration-nanosecond",
        "duration-night",
        "duration-quarter",
        "duration-second",
        "duration-week",
        "duration-week-person",
        "duration-year",
        "duration-year-person",
        // electric
        "electric-ampere",
        "electric-coulomb",
        "electric-farad",
        "electric-henry",
        "electric-milliampere",
        "electric-ohm",
        "electric-siemens",
        "electric-volt",
        // energy
        "energy-becquerel",
        "energy-british-thermal-unit",
        "energy-calorie",
        "energy-electronvolt",
        "energy-foodcalorie",
        "energy-gray",
        "energy-joule",
        "energy-kilocalorie",
        "energy-kilojoule",
        "energy-kilowatt-hour",
        "energy-sievert",
        "energy-therm-us",
        // force
        "force-kilogram-force",
        "force-kilowatt-hour-per-100-kilometer",
        "force-newton",
        "force-pound-force",
        // frequency
        "frequency-gigahertz",
        "frequency-hertz",
        "frequency-kilohertz",
        "frequency-megahertz",
        // graphics
        "graphics-dot",
        "graphics-dot-per-centimeter",
        "graphics-dot-per-inch",
        "graphics-em",
        "graphics-megapixel",
        "graphics-pixel",
        "graphics-pixel-per-centimeter",
        "graphics-pixel-per-inch",
        // length
        "length-astronomical-unit",
        "length-centimeter",
        "length-decimeter",
        "length-earth-radius",
        "length-fathom",
        "length-foot",
        "length-furlong",
        "length-inch",
        "length-kilometer",
        "length-light-year",
        "length-meter",
        "length-micrometer",
        "length-mile",
        "length-mile-scandinavian",
        "length-millimeter",
        "length-nanometer",
        "length-nautical-mile",
        "length-parsec",
        "length-picometer",
        "length-point",
        "length-solar-radius",
        "length-yard",
        // light
        "light-candela",
        "light-lumen",
        "light-lux",
        "light-solar-luminosity",
        // magnetic
        "magnetic-tesla",
        "magnetic-weber",
        // mass
        "mass-carat",
        "mass-dalton",
        "mass-earth-mass",
        "mass-grain",
        "mass-gram",
        "mass-kilogram",
        "mass-microgram",
        "mass-milligram",
        "mass-ounce",
        "mass-ounce-troy",
        "mass-pound",
        "mass-solar-mass",
        "mass-stone",
        "mass-ton",
        "mass-tonne",
        // power
        "power-gigawatt",
        "power-horsepower",
        "power-kilowatt",
        "power-megawatt",
        "power-milliwatt",
        "power-watt",
        // pressure
        "pressure-atmosphere",
        "pressure-bar",
        "pressure-gasoline-energy-density",
        "pressure-hectopascal",
        "pressure-inch-ofhg",
        "pressure-kilopascal",
        "pressure-megapascal",
        "pressure-millibar",
        "pressure-millimeter-ofhg",
        "pressure-pascal",
        "pressure-pound-force-per-square-inch",
        // speed
        "speed-beaufort",
        "speed-kilometer-per-hour",
        "speed-knot",
        "speed-light-speed",
        "speed-meter-per-second",
        "speed-mile-per-hour",
        // temperature
        "temperature-celsius",
        "temperature-fahrenheit",
        "temperature-generic",
        "temperature-kelvin",
        // torque
        "torque-newton-meter",
        "torque-pound-force-foot",
        // volume
        "volume-acre-foot",
        "volume-barrel",
        "volume-bushel",
        "volume-centiliter",
        "volume-cubic-centimeter",
        "volume-cubic-foot",
        "volume-cubic-inch",
        "volume-cubic-kilometer",
        "volume-cubic-meter",
        "volume-cubic-mile",
        "volume-cubic-yard",
        "volume-cup",
        "volume-cup-metric",
        "volume-deciliter",
        "volume-dessert-spoon",
        "volume-dessert-spoon-imperial",
        "volume-dram",
        "volume-drop",
        "volume-fluid-ounce",
        "volume-fluid-ounce-imperial",
        "volume-gallon",
        "volume-gallon-imperial",
        "volume-hectoliter",
        "volume-jigger",
        "volume-liter",
        "volume-megaliter",
        "volume-milliliter",
        "volume-pinch",
        "volume-pint",
        "volume-pint-metric",
        "volume-quart",
        "volume-quart-imperial",
        "volume-tablespoon",
        "volume-teaspoon",
    ];
    VALID_UNITS.binary_search(&id).is_ok()
}

fn parse_skeleton(raw: &str) -> Result<ParsedSkeleton, (UErrorCode, UParseError)> {
    let mut sk = ParsedSkeleton::default();
    let err = || (SKELETON_SYNTAX_ERROR, UParseError::default());

    for tok in raw.split_ascii_whitespace() {
        if tok.is_empty() {
            continue;
        }
        match tok {
            // Notation
            "notation-simple" => sk.notation = Notation::Simple,
            "compact-short" | "K" => sk.notation = Notation::CompactShort,
            "compact-long" | "KK" => sk.notation = Notation::CompactLong,
            "scientific" | "E" => sk.notation = Notation::Scientific,
            "engineering" | "EE" => sk.notation = Notation::Engineering,

            // Units
            "percent" | "%" => {
                if sk.unit != UnitSpec::None {
                    return Err(err());
                }
                sk.unit = UnitSpec::Percent;
            }
            "permille" => {
                if sk.unit != UnitSpec::None {
                    return Err(err());
                }
                sk.unit = UnitSpec::Permille;
            }
            "base-unit" => sk.unit = UnitSpec::None,

            // Unit widths
            "unit-width-narrow" => sk.unit_width = Some(UnitWidth::Narrow),
            "unit-width-short" => sk.unit_width = Some(UnitWidth::Short),
            "unit-width-full-name" => sk.unit_width = Some(UnitWidth::FullName),
            "unit-width-iso-code" => sk.unit_width = Some(UnitWidth::IsoCode),
            "unit-width-formal" => sk.unit_width = Some(UnitWidth::Formal),
            "unit-width-variant" => sk.unit_width = Some(UnitWidth::Variant),
            "unit-width-hidden" => sk.unit_width = Some(UnitWidth::Hidden),

            // Precision
            "precision-integer" | "." => sk.precision = Precision::Integer,
            "precision-unlimited" => sk.precision = Precision::Unlimited,
            "precision-currency-standard" => sk.precision = Precision::CurrencyStandard,
            "precision-currency-cash" => sk.precision = Precision::CurrencyCash,

            // Rounding modes
            "rounding-mode-ceiling" => sk.rounding = Some(RoundingMode::Ceiling),
            "rounding-mode-floor" => sk.rounding = Some(RoundingMode::Floor),
            "rounding-mode-down" => sk.rounding = Some(RoundingMode::Down),
            "rounding-mode-up" => sk.rounding = Some(RoundingMode::Up),
            "rounding-mode-half-even" => sk.rounding = Some(RoundingMode::HalfEven),
            "rounding-mode-half-down" => sk.rounding = Some(RoundingMode::HalfDown),
            "rounding-mode-half-up" => sk.rounding = Some(RoundingMode::HalfUp),
            "rounding-mode-unnecessary" => sk.rounding = Some(RoundingMode::Unnecessary),

            // Grouping
            "group-off" | ",_" => sk.grouping = Some(Grouping::Off),
            "group-min2" | ",?" => sk.grouping = Some(Grouping::Min2),
            "group-auto" => sk.grouping = Some(Grouping::Auto),
            "group-on-aligned" | ",!" => sk.grouping = Some(Grouping::OnAligned),
            "group-thousands" => sk.grouping = Some(Grouping::Thousands),

            // Sign display
            "sign-auto" => sk.sign = Some(SignDisplay::Auto),
            "sign-always" | "+!" => sk.sign = Some(SignDisplay::Always),
            "sign-never" | "+_" => sk.sign = Some(SignDisplay::Never),
            "sign-accounting" | "()" => sk.sign = Some(SignDisplay::Accounting),
            "sign-accounting-always" => sk.sign = Some(SignDisplay::AccountingAlways),
            "sign-except-zero" | "+?" => sk.sign = Some(SignDisplay::ExceptZero),
            "sign-accounting-except-zero" => sk.sign = Some(SignDisplay::AccountingExceptZero),
            "sign-negative" | "+-" => sk.sign = Some(SignDisplay::Negative),

            // Decimal separator
            "decimal-auto" => sk.decimal_always = Some(false),
            "decimal-always" => sk.decimal_always = Some(true),

            // Numbering system
            "latin" => sk.numbering_system = Some("latn".to_owned()),

            // Parameterized & shorthand stems
            _ => {
                if let Some(iso) = tok.strip_prefix("currency/") {
                    if iso.len() != 3 || !iso.bytes().all(|b| b.is_ascii_alphabetic()) {
                        return Err(err());
                    }
                    if sk.unit != UnitSpec::None {
                        return Err(err());
                    }
                    sk.unit = UnitSpec::Currency(iso.to_ascii_uppercase());
                } else if let Some(u) = tok.strip_prefix("measure-unit/") {
                    if !is_valid_measure_unit(u) || sk.unit != UnitSpec::None {
                        return Err(err());
                    }
                    sk.unit = UnitSpec::Measure(u.to_owned());
                } else if let Some(u) = tok.strip_prefix("per-measure-unit/") {
                    if !is_valid_measure_unit(u) || sk.per_unit.is_some() {
                        return Err(err());
                    }
                    sk.per_unit = Some(u.to_owned());
                } else if let Some(inc) = tok.strip_prefix("precision-increment/") {
                    let v: f64 = inc.parse().map_err(|_| err())?;
                    if !v.is_finite() || v <= 0.0 {
                        return Err(err());
                    }
                    sk.precision = Precision::Increment(v, inc.to_owned());
                } else if let Some(iw) = tok.strip_prefix("integer-width/") {
                    parse_integer_width(iw, &mut sk).map_err(|_| err())?;
                } else if let Some(sc) = tok.strip_prefix("scale/") {
                    if sc.is_empty() || sc.contains(['e', 'E']) {
                        return Err(err());
                    }
                    let v: f64 = sc.parse().map_err(|_| err())?;
                    if !v.is_finite() {
                        return Err(err());
                    }
                    sk.scale = Some((v, sc.to_owned()));
                } else if let Some(ns) = tok.strip_prefix("numbering-system/") {
                    if ns.is_empty() || !ns.bytes().all(|b| b.is_ascii_alphanumeric()) {
                        return Err(err());
                    }
                    sk.numbering_system = Some(ns.to_ascii_lowercase());
                } else if let Some(frac) = tok.strip_prefix('.') {
                    // Fraction shorthand: `.00`, `.##`, `.0#`, `.00*`, `.00+`
                    let (core, unlimited_max) = if let Some(c) = frac.strip_suffix(['*', '+']) {
                        (c, true)
                    } else {
                        (frac, false)
                    };
                    if core.is_empty() && !unlimited_max {
                        return Err(err());
                    }
                    let mut min = 0usize;
                    let mut max = 0usize;
                    let mut seen_hash = false;
                    for b in core.bytes() {
                        match b {
                            b'0' if !seen_hash => {
                                min += 1;
                                max += 1;
                            }
                            b'#' => {
                                seen_hash = true;
                                max += 1;
                            }
                            _ => return Err(err()),
                        }
                    }
                    if unlimited_max {
                        max = 999;
                    }
                    sk.precision = Precision::Fraction { min, max };
                } else if tok.starts_with('@') {
                    // Significant digits shorthand: `@@`, `@@@`, `@@#`, `@@*`, `@@+`
                    let (core, unlimited_max) = if let Some(c) = tok.strip_suffix(['*', '+']) {
                        (c, true)
                    } else {
                        (tok, false)
                    };
                    let mut min = 0usize;
                    let mut max = 0usize;
                    let mut seen_hash = false;
                    for b in core.bytes() {
                        match b {
                            b'@' if !seen_hash => {
                                min += 1;
                                max += 1;
                            }
                            b'#' => {
                                seen_hash = true;
                                max += 1;
                            }
                            _ => return Err(err()),
                        }
                    }
                    if min == 0 {
                        return Err(err());
                    }
                    if unlimited_max {
                        max = 999;
                    }
                    sk.precision = Precision::Significant { min, max };
                } else if tok.bytes().all(|b| b == b'0') {
                    sk.min_int = Some(tok.len());
                } else {
                    return Err(err());
                }
            }
        }
    }
    Ok(sk)
}

fn parse_integer_width(spec: &str, sk: &mut ParsedSkeleton) -> Result<(), ()> {
    if spec.is_empty() {
        return Err(());
    }
    let rest = if let Some(r) = spec.strip_prefix(['*', '+']) {
        r
    } else {
        spec
    };
    let mut hashes = 0usize;
    let mut zeros = 0usize;
    for b in rest.bytes() {
        match b {
            b'#' if zeros == 0 => hashes += 1,
            b'0' => zeros += 1,
            _ => return Err(()),
        }
    }
    sk.min_int = Some(zeros);
    if !spec.starts_with(['*', '+']) && (hashes > 0 || zeros > 0) {
        sk.max_int = Some(hashes + zeros);
    }
    Ok(())
}

impl ParsedSkeleton {
    fn to_canonical_string(&self) -> Result<String, UErrorCode> {
        // Bounds check (matches ICU's toSkeleton limit of 999 digits)
        match self.precision {
            Precision::Fraction { min, max } if min > 999 || max > 999 => {
                return Err(ARG_OUTOFBOUNDS_ERROR);
            }
            Precision::Significant { min, max } if min > 999 || max > 999 => {
                return Err(ARG_OUTOFBOUNDS_ERROR);
            }
            _ => {}
        }
        if self.min_int.is_some_and(|n| n > 999) || self.max_int.is_some_and(|n| n > 999) {
            return Err(ARG_OUTOFBOUNDS_ERROR);
        }

        let mut parts: Vec<String> = Vec::new();
        match self.notation {
            Notation::Simple => {}
            Notation::CompactShort => parts.push("compact-short".into()),
            Notation::CompactLong => parts.push("compact-long".into()),
            Notation::Scientific => parts.push("scientific".into()),
            Notation::Engineering => parts.push("engineering".into()),
        }
        match &self.unit {
            UnitSpec::None => {}
            UnitSpec::Percent => parts.push("percent".into()),
            UnitSpec::Permille => parts.push("permille".into()),
            UnitSpec::Currency(iso) => parts.push(format!("currency/{iso}")),
            UnitSpec::Measure(u) => parts.push(format!("measure-unit/{u}")),
        }
        if let Some(pu) = &self.per_unit {
            parts.push(format!("per-measure-unit/{pu}"));
        }
        if let Some(w) = self.unit_width {
            parts.push(
                match w {
                    UnitWidth::Narrow => "unit-width-narrow",
                    UnitWidth::Short => "unit-width-short",
                    UnitWidth::FullName => "unit-width-full-name",
                    UnitWidth::IsoCode => "unit-width-iso-code",
                    UnitWidth::Formal => "unit-width-formal",
                    UnitWidth::Variant => "unit-width-variant",
                    UnitWidth::Hidden => "unit-width-hidden",
                }
                .into(),
            );
        }
        match &self.precision {
            Precision::Default => {}
            Precision::Integer => parts.push("precision-integer".into()),
            Precision::Unlimited => parts.push("precision-unlimited".into()),
            Precision::CurrencyStandard => parts.push("precision-currency-standard".into()),
            Precision::CurrencyCash => parts.push("precision-currency-cash".into()),
            Precision::Fraction { min, max } => {
                let mut s = String::from(".");
                for _ in 0..*min {
                    s.push('0');
                }
                if *max == 999 {
                    s.push('*');
                } else {
                    for _ in *min..*max {
                        s.push('#');
                    }
                }
                parts.push(s);
            }
            Precision::Significant { min, max } => {
                let mut s = String::new();
                for _ in 0..*min {
                    s.push('@');
                }
                if *max == 999 {
                    s.push('*');
                } else {
                    for _ in *min..*max {
                        s.push('#');
                    }
                }
                parts.push(s);
            }
            Precision::Increment(_, txt) => parts.push(format!("precision-increment/{txt}")),
        }
        if let Some(r) = self.rounding {
            parts.push(
                match r {
                    RoundingMode::Ceiling => "rounding-mode-ceiling",
                    RoundingMode::Floor => "rounding-mode-floor",
                    RoundingMode::Down => "rounding-mode-down",
                    RoundingMode::Up => "rounding-mode-up",
                    RoundingMode::HalfEven => "rounding-mode-half-even",
                    RoundingMode::HalfDown => "rounding-mode-half-down",
                    RoundingMode::HalfUp => "rounding-mode-half-up",
                    RoundingMode::Unnecessary => "rounding-mode-unnecessary",
                }
                .into(),
            );
        }
        if let Some(g) = self.grouping {
            parts.push(
                match g {
                    Grouping::Auto => "group-auto",
                    Grouping::Off => "group-off",
                    Grouping::Min2 => "group-min2",
                    Grouping::OnAligned => "group-on-aligned",
                    Grouping::Thousands => "group-thousands",
                }
                .into(),
            );
        }
        if let Some(min_i) = self.min_int {
            let mut s = String::from("integer-width/");
            if let Some(max_i) = self.max_int {
                for _ in min_i..max_i {
                    s.push('#');
                }
            } else {
                s.push('*');
            }
            for _ in 0..min_i {
                s.push('0');
            }
            parts.push(s);
        }
        if let Some(sign) = self.sign {
            parts.push(
                match sign {
                    SignDisplay::Auto => "sign-auto",
                    SignDisplay::Always => "sign-always",
                    SignDisplay::Never => "sign-never",
                    SignDisplay::Accounting => "sign-accounting",
                    SignDisplay::AccountingAlways => "sign-accounting-always",
                    SignDisplay::ExceptZero => "sign-except-zero",
                    SignDisplay::AccountingExceptZero => "sign-accounting-except-zero",
                    SignDisplay::Negative => "sign-negative",
                }
                .into(),
            );
        }
        if let Some(da) = self.decimal_always {
            parts.push(if da { "decimal-always" } else { "decimal-auto" }.into());
        }
        if let Some((_, txt)) = &self.scale {
            parts.push(format!("scale/{txt}"));
        }
        if let Some(ns) = &self.numbering_system {
            if ns == "latn" {
                parts.push("latin".into());
            } else {
                parts.push(format!("numbering-system/{ns}"));
            }
        }
        Ok(parts.join(" "))
    }
}

/// A skeleton number formatter (`unumf_*`).
#[derive(Debug, Clone)]
pub struct SkeletonFormatter {
    skeleton: ParsedSkeleton,
    locale: String,
}

impl SkeletonFormatter {
    /// `unumf_openForSkeletonAndLocaleWithError(skeleton, locale)`.
    pub fn open(skeleton: &[u16], locale: &str) -> Result<Self, (UErrorCode, UParseError)> {
        let s = ustr::from_u16(skeleton).map_err(|c| (c, UParseError::default()))?;
        let parsed = parse_skeleton(&s)?;
        Ok(Self {
            skeleton: parsed,
            locale: locale.to_owned(),
        })
    }

    /// `unumf_formatDouble()`.
    pub fn format_f64(&self, v: f64) -> Result<Vec<u16>, UErrorCode> {
        let ld = self.effective_locale_data()?;
        if v.is_nan() {
            return Ok(ld.symbols[sym::NAN].encode_utf16().collect());
        }
        if v.is_infinite() {
            let mut s = String::new();
            if v.is_sign_negative() {
                s.push_str(&ld.symbols[sym::MINUS]);
            } else if matches!(self.skeleton.sign, Some(SignDisplay::Always | SignDisplay::ExceptZero | SignDisplay::AccountingAlways | SignDisplay::AccountingExceptZero)) {
                s.push_str(&ld.symbols[sym::PLUS]);
            }
            s.push_str(&ld.symbols[sym::INFINITY]);
            return Ok(s.encode_utf16().collect());
        }
        let dec = shortest(v).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        let out = self.format_decimal_val(dec, &ld, true)?;
        Ok(out.encode_utf16().collect())
    }

    /// `unumf_formatInt()`.
    pub fn format_i64(&self, v: i64) -> Result<Vec<u16>, UErrorCode> {
        let ld = self.effective_locale_data()?;
        let dec = Decimal::from(v);
        let out = self.format_decimal_val(dec, &ld, true)?;
        Ok(out.encode_utf16().collect())
    }

    /// `unumf_formatDecimal()`.
    pub fn format_decimal(&self, v: &[u8]) -> Result<Vec<u16>, UErrorCode> {
        let ld = self.effective_locale_data()?;
        let s = std::str::from_utf8(v).map_err(|_| UErrorCode::DECIMAL_NUMBER_SYNTAX_ERROR)?;
        if !is_valid_decimal_str(s) {
            return Err(UErrorCode::DECIMAL_NUMBER_SYNTAX_ERROR);
        }
        let dec = Decimal::from_str(s).map_err(|_| UErrorCode::DECIMAL_NUMBER_SYNTAX_ERROR)?;
        let out = self.format_decimal_val(dec, &ld, true)?;
        Ok(out.encode_utf16().collect())
    }

    /// `NumberFormatter::forSkeleton(s).toSkeleton()`: the normalized skeleton.
    pub fn to_skeleton(skeleton: &[u16]) -> Result<Vec<u16>, UErrorCode> {
        let s = ustr::from_u16(skeleton)?;
        let parsed = parse_skeleton(&s).map_err(|e| e.0)?;
        let canon = parsed.to_canonical_string()?;
        Ok(canon.encode_utf16().collect())
    }

    fn effective_locale(&self) -> String {
        if let Some(ns) = &self.skeleton.numbering_system {
            if self.locale.contains('@') {
                format!("{};numbers={ns}", self.locale)
            } else {
                format!("{}@numbers={ns}", self.locale)
            }
        } else {
            self.locale.clone()
        }
    }

    fn effective_locale_data(&self) -> Result<std::sync::Arc<LocaleData>, UErrorCode> {
        let loc = self.effective_locale();
        let ld = LocaleData::get(&loc);
        if let Some(err) = ld.error {
            return Err(err);
        }
        Ok(ld)
    }

    fn prepare_decimal(&self, mut dec: Decimal) -> Decimal {
        // Apply scale if requested
        if let Some((factor, _)) = &self.skeleton.scale {
            if let Ok(v) = dec.to_string().parse::<f64>() {
                if let Some(scaled) = shortest(v * factor) {
                    dec = scaled;
                }
            }
        }

        let rmode = match self.skeleton.rounding.unwrap_or(RoundingMode::HalfEven) {
            RoundingMode::Ceiling => SignedRoundingMode::Ceil,
            RoundingMode::Floor => SignedRoundingMode::Floor,
            RoundingMode::Down => SignedRoundingMode::Unsigned(UnsignedRoundingMode::Trunc),
            RoundingMode::Up => SignedRoundingMode::Unsigned(UnsignedRoundingMode::Expand),
            RoundingMode::HalfEven => SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfEven),
            RoundingMode::HalfDown => SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfTrunc),
            RoundingMode::HalfUp => SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfExpand),
            RoundingMode::Unnecessary => SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfEven),
        };

        // Determine fraction / significant digit limits
        let (min_frac, max_frac) = match &self.skeleton.precision {
            Precision::Default => match &self.skeleton.unit {
                UnitSpec::Currency(iso) => {
                    let (d, _) = numdata::currency_digits(iso, false);
                    let d = usize::try_from(d).unwrap_or(2);
                    (d, d)
                }
                _ => (0, 6), // ICU modern NumberFormatter default: up to 6 fraction digits
            },
            Precision::Integer => (0, 0),
            Precision::Unlimited => (0, 999),
            Precision::CurrencyStandard => {
                if let UnitSpec::Currency(iso) = &self.skeleton.unit {
                    let (d, _) = numdata::currency_digits(iso, false);
                    let d = usize::try_from(d).unwrap_or(2);
                    (d, d)
                } else {
                    (0, 6)
                }
            }
            Precision::CurrencyCash => {
                if let UnitSpec::Currency(iso) = &self.skeleton.unit {
                    let (d, _) = numdata::currency_digits(iso, true);
                    let d = usize::try_from(d).unwrap_or(2);
                    (d, d)
                } else {
                    (0, 6)
                }
            }
            Precision::Fraction { min, max } => (*min, *max),
            Precision::Significant { min, max } => {
                let mag = dec.nonzero_magnitude_start();
                let max_pos = mag - (*max as i16) + 1;
                dec.round_with_mode(max_pos, rmode);
                let new_mag = dec.nonzero_magnitude_start();
                let min_pos = new_mag - (*min as i16) + 1;
                dec.absolute.trim_end();
                dec.pad_end(min_pos);
                return self.apply_int_width(dec);
            }
            Precision::Increment(inc, _) => {
                if (*inc - 0.05).abs() < 1e-12 {
                    dec.round_with_mode_and_increment(-2, rmode, RoundingIncrement::MultiplesOf5);
                    dec.pad_end(-2);
                } else if (*inc - 0.5).abs() < 1e-12 {
                    dec.round_with_mode_and_increment(-1, rmode, RoundingIncrement::MultiplesOf5);
                    dec.pad_end(-1);
                } else if (*inc - 0.25).abs() < 1e-12 {
                    dec.round_with_mode_and_increment(-2, rmode, RoundingIncrement::MultiplesOf25);
                    dec.pad_end(-2);
                } else {
                    let prec = (-inc.log10()).ceil().max(0.0) as i16;
                    dec.round_with_mode(-prec, rmode);
                    dec.pad_end(-prec);
                }
                return self.apply_int_width(dec);
            }
        };

        if max_frac < 999 {
            dec.round_with_mode(-(max_frac as i16), rmode);
        }
        dec.absolute.trim_end();
        if min_frac > 0 {
            dec.pad_end(-(min_frac as i16));
        }
        self.apply_int_width(dec)
    }

    fn apply_int_width(&self, mut dec: Decimal) -> Decimal {
        if let Some(min_i) = self.skeleton.min_int {
            if min_i == 0 {
                dec.trim_start();
            } else {
                dec.pad_start(min_i as i16);
            }
        }
        if let Some(max_i) = self.skeleton.max_int {
            dec.set_max_position(max_i as i16);
        }
        dec
    }

    fn format_number_core(&self, dec: &Decimal, ld: &LocaleData) -> String {
        // Compact notation delegates to ICU4X CompactDecimalFormatter
        if matches!(
            self.skeleton.notation,
            Notation::CompactShort | Notation::CompactLong
        ) {
            let loc = crate::icu4x::loc::locale(&self.effective_locale());
            let prefs = CompactDecimalFormatterPreferences::from(&loc);
            let cdf = if self.skeleton.notation == Notation::CompactShort {
                CompactDecimalFormatter::try_new_short(prefs, Default::default())
            } else {
                CompactDecimalFormatter::try_new_long(prefs, Default::default())
            };
            if let Ok(cdf) = cdf {
                return cdf.format(dec).write_to_string().into_owned();
            }
        }

        // Format Decimal with locale digits, decimal point, grouping, and sign
        let mut raw = dec.to_string();
        let is_neg = raw.starts_with('-');
        if is_neg {
            raw.remove(0);
        }
        let is_zero = dec.is_zero();

        let (int_part, frac_part) = match raw.split_once('.') {
            Some((i, f)) => (i, Some(f)),
            None => (raw.as_str(), None),
        };

        let use_grouping = !matches!(self.skeleton.grouping, Some(Grouping::Off));
        let min_group = if matches!(self.skeleton.grouping, Some(Grouping::Min2)) {
            2
        } else {
            1
        };
        let grouped_int = if use_grouping && int_part.len() >= 3 + min_group {
            insert_grouping(int_part, &ld.symbols[sym::GROUPING])
        } else {
            int_part.to_owned()
        };

        let mut body = localize_digits(&grouped_int, ld);
        if let Some(frac) = frac_part {
            if !frac.is_empty() {
                body.push_str(&ld.symbols[sym::DECIMAL]);
                body.push_str(&localize_digits(frac, ld));
            } else if self.skeleton.decimal_always == Some(true) {
                body.push_str(&ld.symbols[sym::DECIMAL]);
            }
        } else if self.skeleton.decimal_always == Some(true) {
            body.push_str(&ld.symbols[sym::DECIMAL]);
        }

        let sign_str = match self.skeleton.sign.unwrap_or(SignDisplay::Auto) {
            SignDisplay::Never => "",
            SignDisplay::Auto | SignDisplay::Accounting => {
                if is_neg {
                    &ld.symbols[sym::MINUS]
                } else {
                    ""
                }
            }
            SignDisplay::Negative => {
                if is_neg && !is_zero {
                    &ld.symbols[sym::MINUS]
                } else {
                    ""
                }
            }
            SignDisplay::Always | SignDisplay::AccountingAlways => {
                if is_neg {
                    &ld.symbols[sym::MINUS]
                } else {
                    &ld.symbols[sym::PLUS]
                }
            }
            SignDisplay::ExceptZero | SignDisplay::AccountingExceptZero => {
                if is_zero {
                    ""
                } else if is_neg {
                    &ld.symbols[sym::MINUS]
                } else {
                    &ld.symbols[sym::PLUS]
                }
            }
        };
        format!("{sign_str}{body}")
    }

    fn format_decimal_val(
        &self,
        raw_dec: Decimal,
        ld: &LocaleData,
        with_unit: bool,
    ) -> Result<String, UErrorCode> {
        let dec = self.prepare_decimal(raw_dec);
        let num_str = self.format_number_core(&dec, ld);
        if !with_unit {
            return Ok(num_str);
        }
        Ok(self.apply_unit(&num_str, &dec, ld))
    }

    fn apply_unit(&self, num_str: &str, dec: &Decimal, ld: &LocaleData) -> String {
        let width = self.skeleton.unit_width.unwrap_or(UnitWidth::Short);
        if width == UnitWidth::Hidden {
            return num_str.to_owned();
        }
        match &self.skeleton.unit {
            UnitSpec::None => num_str.to_owned(),
            UnitSpec::Percent => {
                let pct = &ld.symbols[sym::PERCENT];
                format!("{num_str}{pct}")
            }
            UnitSpec::Permille => {
                let pm = &ld.symbols[sym::PERMILL];
                format!("{num_str}{pm}")
            }
            UnitSpec::Currency(iso) => format_currency_with_unit(
                &self.locale,
                iso,
                width,
                self.skeleton.sign,
                num_str,
                dec,
                ld,
            ),
            UnitSpec::Measure(u) => format_measure_unit(
                &self.locale,
                u,
                self.skeleton.per_unit.as_deref(),
                width,
                num_str,
                dec,
            ),
        }
    }
}

fn is_valid_decimal_str(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let rest = s.strip_prefix(['+', '-']).unwrap_or(s);
    if rest.is_empty() {
        return false;
    }
    let mut saw_dot = false;
    let mut saw_digit = false;
    for b in rest.bytes() {
        match b {
            b'0'..=b'9' => saw_digit = true,
            b'.' if !saw_dot => saw_dot = true,
            _ => return false,
        }
    }
    saw_digit
}

fn insert_grouping(int_part: &str, sep: &str) -> String {
    let bytes = int_part.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + len / 3 * sep.len());
    let rem = len % 3;
    if rem > 0 {
        out.push_str(&int_part[..rem]);
    }
    let mut i = rem;
    while i < len {
        if i > 0 {
            out.push_str(sep);
        }
        out.push_str(&int_part[i..i + 3]);
        i += 3;
    }
    out
}

fn localize_digits(s: &str, ld: &LocaleData) -> String {
    let zero = ld.symbols[sym::ZERO_DIGIT].chars().next().unwrap_or('0');
    if zero == '0' {
        return s.to_owned();
    }
    let base = zero as u32;
    s.chars()
        .map(|c| {
            if c.is_ascii_digit() {
                char::from_u32(base + (c as u32 - '0' as u32)).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

fn format_currency_with_unit(
    locale: &str,
    iso: &str,
    width: UnitWidth,
    sign: Option<SignDisplay>,
    num_str: &str,
    dec: &Decimal,
    ld: &LocaleData,
) -> String {
    let loc = crate::icu4x::loc::locale(locale);
    let data_locale = DataLocale::from(loc.id.clone());
    if width == UnitWidth::FullName {
        let plural_rules = PluralRules::try_new_cardinal(PluralRulesPreferences::from(&loc)).ok();
        let name = DataMarkerAttributes::try_from_str(iso)
            .ok()
            .and_then(|attr| {
                DataProvider::<CurrencyExtendedDataV1>::load(
                    &ExpBaked,
                    DataRequest {
                        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(
                            attr,
                            &data_locale,
                        ),
                        ..Default::default()
                    },
                )
                .ok()
            })
            .and_then(|resp| {
                plural_rules
                    .as_ref()
                    .map(|pr| resp.payload.get().get(dec.into(), pr).to_owned())
            })
            .unwrap_or_else(|| iso.to_owned());
        if let (Some(pr), Ok(pats)) = (
            plural_rules.as_ref(),
            DataProvider::<CurrencyPatternsDataV1>::load(
                &ExpBaked,
                DataRequest {
                    id: DataIdentifierBorrowed::for_locale(&data_locale),
                    ..Default::default()
                },
            ),
        ) {
            return pats
                .payload
                .get()
                .get(dec.into(), pr)
                .interpolate([num_str, name.as_str()])
                .write_to_string()
                .into_owned();
        }
        return format!("{num_str} {name}");
    }

    let sym_str = match width {
        UnitWidth::IsoCode => iso.to_owned(),
        UnitWidth::Narrow => numdata::currency_symbol(locale, iso, true),
        _ => numdata::currency_symbol(locale, iso, false),
    };
    let is_acct = matches!(
        sign,
        Some(
            SignDisplay::Accounting
                | SignDisplay::AccountingAlways
                | SignDisplay::AccountingExceptZero
        )
    );
    let minus = &ld.symbols[sym::MINUS];
    let (neg, abs_num) = if let Some(stripped) = num_str.strip_prefix(minus.as_str()) {
        (true, stripped)
    } else {
        (false, num_str)
    };
    let lang = locale.split(['_', '-', '@']).next().unwrap_or("en");
    let suffix_currency = matches!(
        lang,
        "de" | "fr" | "es" | "it" | "ro" | "ru" | "pl" | "cs" | "sv" | "fi" | "nb" | "da" | "tr"
    );
    let formatted = if suffix_currency {
        format!("{abs_num}\u{00a0}{sym_str}")
    } else if width == UnitWidth::IsoCode {
        format!("{sym_str}\u{00a0}{abs_num}")
    } else {
        format!("{sym_str}{abs_num}")
    };
    if neg {
        if is_acct {
            format!("({formatted})")
        } else {
            format!("{minus}{formatted}")
        }
    } else {
        formatted
    }
}

/// Loads `UnitsDisplayNames` for one of the 5 ICU4X categorized unit groups
/// (`area`, `duration`, `length`, `mass`, `volume`).
fn load_icu4x_unit_pattern(
    data_locale: &DataLocale,
    width_prefix: &str,
    unit_id: &str,
) -> Option<DataPayload<icu_provider::marker::ErasedMarker<UnitsDisplayNames<'static>>>> {
    let (cat, sub) = unit_id.split_once('-')?;
    let attr_str = format!("{width_prefix}-{sub}");
    let attr = DataMarkerAttributes::try_from_str(&attr_str).ok()?;
    let req = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attr, data_locale),
        ..Default::default()
    };
    let want_specific = !data_locale.is_unknown();
    macro_rules! try_cat {
        ($core:ty, $ext:ty) => {{
            let mut fallback: Option<
                DataPayload<icu_provider::marker::ErasedMarker<UnitsDisplayNames<'static>>>,
            > = None;
            let mut best = None;
            for resp in [
                DataProvider::<$core>::load(&ExpBaked, req).map(|r| (r.payload.cast(), r.metadata)),
                DataProvider::<$ext>::load(&ExpBaked, req).map(|r| (r.payload.cast(), r.metadata)),
            ] {
                if let Ok((payload, meta)) = resp {
                    let fell_to_und = meta.locale.as_ref().is_some_and(|l| l.is_unknown());
                    if !want_specific || !fell_to_und {
                        best = Some(payload);
                        break;
                    }
                    if fallback.is_none() {
                        fallback = Some(payload);
                    }
                }
            }
            best.or(fallback)
        }};
    }
    match cat {
        "area" => try_cat!(UnitsNamesAreaCoreV1, UnitsNamesAreaExtendedV1),
        "duration" => try_cat!(UnitsNamesDurationCoreV1, UnitsNamesDurationExtendedV1),
        "length" => try_cat!(UnitsNamesLengthCoreV1, UnitsNamesLengthExtendedV1),
        "mass" => try_cat!(UnitsNamesMassCoreV1, UnitsNamesMassExtendedV1),
        "volume" => try_cat!(UnitsNamesVolumeCoreV1, UnitsNamesVolumeExtendedV1),
        _ => None,
    }
}

/// Maps built-in CLDR compound speed/consumption units to `(numerator, denominator)`
/// so they automatically localize in every CLDR locale via ICU4X data!
fn decompose_compound_unit(unit_id: &str) -> Option<(&'static str, &'static str)> {
    match unit_id {
        "speed-kilometer-per-hour" => Some(("length-kilometer", "duration-hour")),
        "speed-meter-per-second" => Some(("length-meter", "duration-second")),
        "speed-mile-per-hour" => Some(("length-mile", "duration-hour")),
        "consumption-liter-per-kilometer" => Some(("volume-liter", "length-kilometer")),
        "consumption-mile-per-gallon" => Some(("length-mile", "volume-gallon")),
        "consumption-mile-per-gallon-imperial" => Some(("length-mile", "volume-gallon-imperial")),
        _ => None,
    }
}

fn fallback_unit_label(unit_id: &str, width: UnitWidth, is_one: bool) -> (bool, Cow<'_, str>) {
    // Returns `(has_space_before_unit, label)`
    let (short, narrow, one, other) = match unit_id {
        "digital-bit" => ("bit", "bit", "bit", "bits"),
        "digital-byte" => ("byte", "B", "byte", "bytes"),
        "digital-kilobit" => ("kb", "kb", "kilobit", "kilobits"),
        "digital-kilobyte" => ("kB", "kB", "kilobyte", "kilobytes"),
        "digital-megabit" => ("Mb", "Mb", "megabit", "megabits"),
        "digital-megabyte" => ("MB", "MB", "megabyte", "megabytes"),
        "digital-gigabit" => ("Gb", "Gb", "gigabit", "gigabits"),
        "digital-gigabyte" => ("GB", "GB", "gigabyte", "gigabytes"),
        "digital-terabit" => ("Tb", "Tb", "terabit", "terabits"),
        "digital-terabyte" => ("TB", "TB", "terabyte", "terabytes"),
        "digital-petabyte" => ("PB", "PB", "petabyte", "petabytes"),
        "temperature-celsius" => ("°C", "°C", "degree Celsius", "degrees Celsius"),
        "temperature-fahrenheit" => ("°F", "°F", "degree Fahrenheit", "degrees Fahrenheit"),
        "temperature-kelvin" => ("K", "K", "kelvin", "kelvins"),
        "temperature-generic" => ("°", "°", "degree", "degrees"),
        "speed-knot" => ("kn", "kn", "knot", "knots"),
        "angle-degree" => ("°", "°", "degree", "degrees"),
        "angle-radian" => ("rad", "rad", "radian", "radians"),
        "frequency-hertz" => ("Hz", "Hz", "hertz", "hertz"),
        "frequency-kilohertz" => ("kHz", "kHz", "kilohertz", "kilohertz"),
        "frequency-megahertz" => ("MHz", "MHz", "megahertz", "megahertz"),
        "frequency-gigahertz" => ("GHz", "GHz", "gigahertz", "gigahertz"),
        "power-watt" => ("W", "W", "watt", "watts"),
        "power-kilowatt" => ("kW", "kW", "kilowatt", "kilowatts"),
        "power-megawatt" => ("MW", "MW", "megawatt", "megawatts"),
        "power-horsepower" => ("hp", "hp", "horsepower", "horsepower"),
        "energy-joule" => ("J", "J", "joule", "joules"),
        "energy-kilojoule" => ("kJ", "kJ", "kilojoule", "kilojoules"),
        "energy-calorie" => ("cal", "cal", "calorie", "calories"),
        "energy-kilocalorie" => ("kcal", "kcal", "kilocalorie", "kilocalories"),
        "energy-kilowatt-hour" => ("kWh", "kWh", "kilowatt-hour", "kilowatt-hours"),
        "electric-ampere" => ("A", "A", "ampere", "amperes"),
        "electric-volt" => ("V", "V", "volt", "volts"),
        "electric-ohm" => ("Ω", "Ω", "ohm", "ohms"),
        "pressure-pascal" => ("Pa", "Pa", "pascal", "pascals"),
        "pressure-hectopascal" => ("hPa", "hPa", "hectopascal", "hectopascals"),
        "pressure-kilopascal" => ("kPa", "kPa", "kilopascal", "kilopascals"),
        "pressure-bar" => ("bar", "bar", "bar", "bars"),
        "pressure-atmosphere" => ("atm", "atm", "atmosphere", "atmospheres"),
        "force-newton" => ("N", "N", "newton", "newtons"),
        "graphics-pixel" => ("px", "px", "pixel", "pixels"),
        "graphics-megapixel" => ("MP", "MP", "megapixel", "megapixels"),
        _ => {
            let sub = unit_id.split_once('-').map_or(unit_id, |(_, s)| s);
            return (width != UnitWidth::Narrow, Cow::Borrowed(sub));
        }
    };
    match width {
        UnitWidth::Narrow => (false, Cow::Borrowed(narrow)),
        UnitWidth::FullName => (true, Cow::Borrowed(if is_one { one } else { other })),
        _ => (
            !matches!(short, "°" | "°C" | "°F"),
            Cow::Borrowed(short),
        ),
    }
}

fn format_single_unit(
    data_locale: &DataLocale,
    plural_rules: Option<&PluralRules>,
    unit_id: &str,
    width: UnitWidth,
    num_str: &str,
    dec: &Decimal,
) -> String {
    let width_prefix = match width {
        UnitWidth::FullName => "long",
        UnitWidth::Narrow => "narrow",
        _ => "short",
    };
    if let (Some(pr), Some(payload)) = (
        plural_rules,
        load_icu4x_unit_pattern(data_locale, width_prefix, unit_id),
    ) {
        return payload
            .get()
            .get(dec.into(), pr)
            .interpolate((num_str,))
            .write_to_string()
            .into_owned();
    }
    let is_one = dec.nonzero_magnitude_start() == 0
        && dec.nonzero_magnitude_end() == 0
        && dec.digit_at(0) == 1;
    let (spaced, label) = fallback_unit_label(unit_id, width, is_one);
    if spaced && !num_str.is_empty() {
        format!("{num_str} {label}")
    } else {
        format!("{num_str}{label}")
    }
}

fn format_measure_unit(
    locale: &str,
    unit_id: &str,
    per_unit: Option<&str>,
    width: UnitWidth,
    num_str: &str,
    dec: &Decimal,
) -> String {
    let loc = crate::icu4x::loc::locale(locale);
    let data_locale = DataLocale::from(loc.id.clone());
    let plural_rules = PluralRules::try_new_cardinal(PluralRulesPreferences::from(&loc)).ok();

    let (num_unit, denom_unit) = if let Some(pu) = per_unit {
        (unit_id, Some(pu))
    } else if let Some((n, d)) = decompose_compound_unit(unit_id) {
        (n, Some(d))
    } else {
        (unit_id, None)
    };

    let formatted_num = format_single_unit(
        &data_locale,
        plural_rules.as_ref(),
        num_unit,
        width,
        num_str,
        dec,
    );

    let Some(denom) = denom_unit else {
        return formatted_num;
    };

    // For short/narrow per-units like m/s and km/h, CLDR's perUnitPattern uses the
    // compact unit symbol (`s`, `h`) which matches `narrow` for duration units.
    let denom_width = if width == UnitWidth::FullName {
        UnitWidth::FullName
    } else if matches!(denom, "duration-second" | "duration-hour" | "duration-day") {
        UnitWidth::Narrow
    } else {
        width
    };
    let one = Decimal::from(1);
    let denom_label = format_single_unit(
        &data_locale,
        plural_rules.as_ref(),
        denom,
        denom_width,
        "",
        &one,
    );
    let denom_label = denom_label.trim();

    if width == UnitWidth::FullName {
        if let Ok(attr) = DataMarkerAttributes::try_from_str("long") {
            if let Ok(resp) = DataProvider::<UnitsEssentialsV1>::load(
                &ExpBaked,
                DataRequest {
                    id: DataIdentifierBorrowed::for_marker_attributes_and_locale(
                        attr,
                        &data_locale,
                    ),
                    ..Default::default()
                },
            ) {
                let per_pat = resp.payload.get().per.as_ref();
                if per_pat.contains("{0}") && per_pat.contains("{1}") {
                    return per_pat
                        .replace("{0}", &formatted_num)
                        .replace("{1}", denom_label);
                }
            }
        }
        format!("{formatted_num} per {denom_label}")
    } else {
        format!("{formatted_num}/{denom_label}")
    }
}

// ---------------------------------------------------------------------------
// Number Range Formatter (`unumrf_*`)
// ---------------------------------------------------------------------------

/// One end of a number range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RangeValue {
    /// `Formattable::setInt64`
    Int(i64),
    /// `Formattable::setDouble`
    Float(f64),
}

/// A number range formatter (`unumrf_*`).
#[derive(Debug, Clone)]
pub struct RangeFormatter {
    inner: SkeletonFormatter,
    collapse: i32,
    identity_fallback: i32,
}

impl RangeFormatter {
    /// `unumrf_openForSkeletonWithCollapseAndIdentityFallback()`.
    pub fn open(
        skeleton: &[u16],
        collapse: i32,
        identity_fallback: i32,
        locale: &str,
    ) -> Result<Self, UErrorCode> {
        let inner = SkeletonFormatter::open(skeleton, locale).map_err(|e| e.0)?;
        Ok(Self {
            inner,
            collapse,
            identity_fallback,
        })
    }

    /// `unumrf_formatDoubleRange()` / `formatDecimalRange()`.
    pub fn format(&self, a: RangeValue, b: RangeValue) -> Result<Vec<u16>, UErrorCode> {
        let ld = self.inner.effective_locale_data()?;
        let (dec_a, raw_a_f64) = range_val_to_decimal(a)?;
        let (dec_b, raw_b_f64) = range_val_to_decimal(b)?;

        let prep_a = self.inner.prepare_decimal(dec_a);
        let prep_b = self.inner.prepare_decimal(dec_b);

        let num_a = self.inner.format_number_core(&prep_a, &ld);
        let num_b = self.inner.format_number_core(&prep_b, &ld);

        let same_formatted = num_a == num_b;
        let same_raw = match (a, b) {
            (RangeValue::Int(x), RangeValue::Int(y)) => x == y,
            _ => raw_a_f64 == raw_b_f64,
        };

        // Identity fallback when formatted endpoints are equal
        // 0 = SINGLE_VALUE, 1 = APPROXIMATELY_OR_SINGLE_VALUE, 2 = APPROXIMATELY, 3 = RANGE
        if same_formatted && self.identity_fallback != 3 {
            let single = self.inner.apply_unit(&num_a, &prep_a, &ld);
            let want_approx = self.identity_fallback == 2
                || (self.identity_fallback == 1 && !same_raw);
            if want_approx {
                let approx = approx_prefix(&self.inner.locale);
                return Ok(format!("{approx}{single}").encode_utf16().collect());
            }
            return Ok(single.encode_utf16().collect());
        }

        let (tight_sep, spaced_sep) = range_separators(&self.inner.locale);
        let has_unit = self.inner.skeleton.unit != UnitSpec::None
            && self.inner.skeleton.unit_width != Some(UnitWidth::Hidden);

        // COLLAPSE_NONE = 1
        let out = if self.collapse == 1 && has_unit {
            let full_a = self.inner.apply_unit(&num_a, &prep_a, &ld);
            let full_b = self.inner.apply_unit(&num_b, &prep_b, &ld);
            format!("{full_a}{spaced_sep}{full_b}")
        } else {
            let needs_space = num_a.starts_with(ld.symbols[sym::MINUS].as_str())
                || num_a.starts_with(ld.symbols[sym::PLUS].as_str())
                || num_b.starts_with(ld.symbols[sym::MINUS].as_str())
                || num_b.starts_with(ld.symbols[sym::PLUS].as_str());
            let sep = if needs_space { spaced_sep } else { tight_sep };
            let range_core = format!("{num_a}{sep}{num_b}");
            if has_unit {
                self.inner.apply_unit(&range_core, &prep_b, &ld)
            } else {
                range_core
            }
        };

        Ok(out.encode_utf16().collect())
    }
}

fn range_val_to_decimal(v: RangeValue) -> Result<(Decimal, f64), UErrorCode> {
    match v {
        RangeValue::Int(i) => Ok((Decimal::from(i), i as f64)),
        RangeValue::Float(f) => {
            if !f.is_finite() {
                return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
            }
            let d = shortest(f).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
            Ok((d, f))
        }
    }
}

/// Locale range separators `(tight, spaced)` per CLDR `miscPatterns/range`.
fn range_separators(locale: &str) -> (&'static str, &'static str) {
    let lang = locale
        .split(['_', '-', '@'])
        .next()
        .unwrap_or("en")
        .to_ascii_lowercase();
    match lang.as_str() {
        "ja" | "zh" | "ko" => ("～", " ～ "),
        "ro" | "fr" | "es" | "pt" | "it" | "nl" | "vi" | "id" | "ms" | "ca" => (" - ", " - "),
        "ar" | "fa" | "he" | "ur" => ("–", " – "),
        _ => ("–", " – "),
    }
}

/// Locale approximately sign per CLDR `symbols/approximatelySign`.
fn approx_prefix(locale: &str) -> &'static str {
    let lang = locale
        .split(['_', '-', '@'])
        .next()
        .unwrap_or("en")
        .to_ascii_lowercase();
    match lang.as_str() {
        "ja" => "約",
        "zh" => "约",
        "de" => "≈\u{00a0}",
        "fr" => "≃\u{00a0}",
        _ => "~",
    }
}
