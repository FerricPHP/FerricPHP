// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Doubles as `fixed_decimal` decimals, rounded the way an ICU
//! `DecimalFormat`'s settings round them (`formatToDecimalQuantity()`).

use std::str::FromStr;

use fixed_decimal::{Decimal, SignedRoundingMode, UnsignedRoundingMode};

/// `UNumberFormatAttribute` values the rounding reads.
pub mod attr {
    /// `UNUM_MAX_FRACTION_DIGITS`
    pub const MAX_FRACTION_DIGITS: i32 = 6;
    /// `UNUM_MIN_FRACTION_DIGITS`
    pub const MIN_FRACTION_DIGITS: i32 = 7;
    /// `UNUM_MULTIPLIER`
    pub const MULTIPLIER: i32 = 9;
    /// `UNUM_ROUNDING_MODE`
    pub const ROUNDING_MODE: i32 = 11;
    /// `UNUM_SIGNIFICANT_DIGITS_USED`
    pub const SIGNIFICANT_DIGITS_USED: i32 = 16;
    /// `UNUM_MIN_SIGNIFICANT_DIGITS`
    pub const MIN_SIGNIFICANT_DIGITS: i32 = 17;
    /// `UNUM_MAX_SIGNIFICANT_DIGITS`
    pub const MAX_SIGNIFICANT_DIGITS: i32 = 18;
}

/// The decimal written out from a mantissa's digits and its exponent
/// (`digits` × 10^(`exp` + 1 − `digits.len()`)).
fn plain(digits: &str, exp: i32) -> String {
    let n = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    let point = exp + 1; // digits before the decimal point
    if point <= 0 {
        let zeros = usize::try_from(-point).unwrap_or(0);
        format!("0.{}{digits}", "0".repeat(zeros))
    } else if point >= n {
        let zeros = usize::try_from(point - n).unwrap_or(0);
        format!("{digits}{}", "0".repeat(zeros))
    } else {
        let p = usize::try_from(point).unwrap_or(0);
        format!("{}.{}", &digits[..p], &digits[p..])
    }
}

/// `v` written as the shortest decimal that reads back as `v` (what
/// `DecimalQuantity::setToDouble()` keeps); `None` for NaN and infinities.
pub fn shortest(v: f64) -> Option<Decimal> {
    if !v.is_finite() {
        return None;
    }
    let s = format!("{:e}", v.abs());
    let (mant, exp) = s.split_once('e')?;
    let exp: i32 = exp.parse().ok()?;
    let digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    let mut d = Decimal::from_str(&plain(&digits, exp)).ok()?;
    if v.is_sign_negative() && v != 0.0 {
        d.sign = fixed_decimal::Sign::Negative;
    }
    Some(d)
}

/// `FixedDecimal(double)`: `v` with the fraction digits `%1.15e` shows,
/// trailing zeros dropped, as ICU's `PluralRules::select(double)` reads
/// it; `None` for NaN and infinities.
pub fn visible(v: f64) -> Option<Decimal> {
    if !v.is_finite() {
        return None;
    }
    let a = v.abs();
    // FixedDecimal::decimals(): integers and up to 3 fraction digits fast.
    let fast = [1.0, 10.0, 100.0, 1000.0]
        .into_iter()
        .position(|p| (a * p).fract() == 0.0)
        .and_then(|nd| i32::try_from(nd).ok());
    let frac = if let Some(f) = fast {
        f
    } else {
        let s = format!("{a:.15e}");
        let (mant, exp) = s.split_once('e')?;
        let exp: i32 = exp.parse().ok()?;
        let fraction = mant.split_once('.').map_or("", |(_, f)| f);
        let kept = i32::try_from(fraction.trim_end_matches('0').len()).unwrap_or(15);
        (kept - exp).max(0)
    };
    let s = format!("{v:.prec$}", prec = usize::try_from(frac).unwrap_or(0));
    Decimal::from_str(&s).ok()
}

/// ICU's `UNumberFormatRoundingMode` as a `fixed_decimal` mode
/// (`UNUM_ROUND_UNNECESSARY` rounds half-even).
pub fn rounding_mode(mode: i32) -> SignedRoundingMode {
    use UnsignedRoundingMode as U;
    match mode {
        0 => SignedRoundingMode::Ceil,
        1 => SignedRoundingMode::Floor,
        2 => SignedRoundingMode::Unsigned(U::Trunc),
        3 => SignedRoundingMode::Unsigned(U::Expand),
        5 => SignedRoundingMode::Unsigned(U::HalfTrunc),
        6 => SignedRoundingMode::Unsigned(U::HalfExpand),
        _ => SignedRoundingMode::Unsigned(U::HalfEven),
    }
}

/// The rounding settings of a `DecimalFormat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rounding {
    /// `UNUM_MULTIPLIER` (0 and 1 leave the value alone).
    pub multiplier: i32,
    /// `(min, max)` significant digits when `UNUM_SIGNIFICANT_DIGITS_USED`.
    pub significant: Option<(i32, i32)>,
    /// `UNUM_MIN_FRACTION_DIGITS`.
    pub min_fraction: i32,
    /// `UNUM_MAX_FRACTION_DIGITS`.
    pub max_fraction: i32,
    /// `UNUM_ROUNDING_MODE`.
    pub mode: i32,
}

impl Default for Rounding {
    /// A decimal-style `NumberFormat`'s defaults.
    fn default() -> Self {
        Self {
            multiplier: 1,
            significant: None,
            min_fraction: 0,
            max_fraction: 3,
            mode: 4,
        }
    }
}

fn magnitude(v: i32) -> i16 {
    i16::try_from(v.clamp(-999, 999)).unwrap_or(0)
}

impl Rounding {
    /// The settings read through `attribute(UNumberFormatAttribute)`.
    pub fn from_attributes(attribute: impl Fn(i32) -> i32) -> Self {
        let sig = attribute(attr::SIGNIFICANT_DIGITS_USED) != 0;
        Self {
            multiplier: attribute(attr::MULTIPLIER),
            significant: sig.then(|| {
                (
                    attribute(attr::MIN_SIGNIFICANT_DIGITS),
                    attribute(attr::MAX_SIGNIFICANT_DIGITS),
                )
            }),
            min_fraction: attribute(attr::MIN_FRACTION_DIGITS),
            max_fraction: attribute(attr::MAX_FRACTION_DIGITS),
            mode: attribute(attr::ROUNDING_MODE),
        }
    }

    /// `v` scaled and rounded as the format would show it; `None` for NaN
    /// and infinities.
    pub fn apply(&self, v: f64) -> Option<Decimal> {
        let v = if matches!(self.multiplier, 0 | 1) {
            v
        } else {
            v * f64::from(self.multiplier)
        };
        let mut d = shortest(v)?;
        let mode = rounding_mode(self.mode);
        if let Some((min, max)) = self.significant {
            if max > 0 && !d.absolute.is_zero() {
                let start = i32::from(d.absolute.nonzero_magnitude_start());
                d.round_with_mode(magnitude(start - max + 1), mode);
            }
            d.absolute.trim_end();
            if min > 0 {
                let start = i32::from(d.absolute.nonzero_magnitude_start());
                d.absolute.pad_end(magnitude((start - min + 1).min(0)));
            }
        } else {
            d.round_with_mode(magnitude(-self.max_fraction), mode);
            d.absolute.trim_end();
            d.absolute.pad_end(magnitude(-self.min_fraction.max(0)));
        }
        Some(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortest_and_visible() {
        assert_eq!(shortest(1.5).unwrap().to_string(), "1.5");
        assert_eq!(shortest(-0.25).unwrap().to_string(), "-0.25");
        assert_eq!(
            shortest(1e21).unwrap().to_string(),
            "1000000000000000000000"
        );
        assert_eq!(shortest(1e-7).unwrap().to_string(), "0.0000001");
        assert_eq!(
            shortest(0.1 + 0.2).unwrap().to_string(),
            "0.30000000000000004"
        );
        assert!(shortest(f64::NAN).is_none());
        assert_eq!(visible(0.1 + 0.2).unwrap().to_string(), "0.3");
        assert_eq!(visible(2.0).unwrap().to_string(), "2");
        assert_eq!(visible(1.25).unwrap().to_string(), "1.25");
    }

    #[test]
    fn rounding_like_a_decimal_format() {
        let r = Rounding::default();
        assert_eq!(r.apply(1.23456).unwrap().to_string(), "1.235");
        assert_eq!(r.apply(1.0).unwrap().to_string(), "1");
        let fixed = Rounding {
            min_fraction: 2,
            max_fraction: 2,
            ..Rounding::default()
        };
        assert_eq!(fixed.apply(1.0).unwrap().to_string(), "1.00");
        assert_eq!(fixed.apply(0.125).unwrap().to_string(), "0.12");
        let sig = Rounding {
            significant: Some((3, 3)),
            ..Rounding::default()
        };
        assert_eq!(sig.apply(1234.5).unwrap().to_string(), "1230");
        assert_eq!(sig.apply(1.0).unwrap().to_string(), "1.00");
        let pct = Rounding {
            multiplier: 100,
            max_fraction: 0,
            ..Rounding::default()
        };
        assert_eq!(pct.apply(0.256).unwrap().to_string(), "26");
    }
}
