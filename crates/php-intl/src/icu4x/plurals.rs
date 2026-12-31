// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Plural rules (`uplrules_*`, behind `MessageFormatter`'s `plural` and
//! `selectordinal` arguments) on ICU4X's `icu_plurals`.

use std::str::FromStr;

use fixed_decimal::Decimal;
use icu_plurals::{PluralCategory, PluralRules as Rules, PluralRulesPreferences};

use super::decimal::{self, Rounding};
use crate::error::UErrorCode;

/// A locale's cardinal or ordinal plural rules.
#[derive(Debug)]
pub struct PluralRules {
    rules: Rules,
    /// Whether they take a remainder of the number itself (`n % 100`), not of
    /// its integer digits (`i % 100`).
    of_number: bool,
}

/// The languages whose cardinal and ordinal rules (CLDR 44) do.
const OF_NUMBER: [&str; 2] = [
    "ar ars be br kw lt lv mo mt prg ro",
    "be en kk kw sq sv tk uk",
];

/// The CLDR keyword of `c`.
fn keyword(c: PluralCategory) -> &'static str {
    match c {
        PluralCategory::Zero => "zero",
        PluralCategory::One => "one",
        PluralCategory::Two => "two",
        PluralCategory::Few => "few",
        PluralCategory::Many => "many",
        PluralCategory::Other => "other",
    }
}

fn utf16(keyword: &str) -> Vec<u16> {
    keyword.encode_utf16().collect()
}

impl PluralRules {
    /// `uplrules_openForType(locale, type)` (0 = cardinal, 1 = ordinal).
    /// A locale without rules of its own gets its fallback's, down to the
    /// root's.
    pub fn open(locale: &str, ty: i32) -> Result<Self, UErrorCode> {
        let loc = super::loc::locale(locale);
        let prefs = PluralRulesPreferences::from(&loc);
        let rules = if ty == 1 {
            Rules::try_new_ordinal(prefs)
        } else {
            Rules::try_new_cardinal(prefs)
        };
        let language = loc.id.language;
        let mut of_number = OF_NUMBER[usize::from(ty == 1)].split(' ');
        Ok(Self {
            rules: rules.map_err(|_| UErrorCode::MISSING_RESOURCE_ERROR)?,
            of_number: of_number.any(|l| l == language.as_str()),
        })
    }

    /// The keyword of a decimal; `None` stands for NaN and the infinities.
    pub fn select_decimal(&self, d: Option<Decimal>) -> &'static str {
        // NaN and the infinities are "other".
        keyword(d.map_or(PluralCategory::Other, |mut d| {
            // ICU's integer operand is DecimalQuantity::toLong(true), which
            // keeps the digits below 10^18 only: 1e20 has i = 0, a French
            // "one". (icu_plurals adds 10^18 instead.)
            // `n` is a double, of which every digit counts.
            let large = *d.absolute.magnitude_range().end() >= 18;
            if large && self.of_number {
                let n: f64 = d.to_string().parse().unwrap_or(0.0);
                d = Decimal::from_str(&format!("{n:.0}")).unwrap_or(d);
            }
            if !d.absolute.is_zero() {
                d.absolute.set_max_position(18);
            }
            self.rules.category_for(&d)
        }))
    }

    /// `uplrules_select()`: the keyword for `n` with the fraction digits
    /// ICU's `FixedDecimal(double)` sees.
    pub fn select(&self, n: f64) -> Result<Vec<u16>, UErrorCode> {
        Ok(utf16(self.select_decimal(decimal::visible(n))))
    }

    /// `uplrules_selectWithFormat()`: the keyword for `n` as a format with
    /// the rounding settings `r` shows it.
    pub fn select_rounded(&self, n: f64, r: &Rounding) -> Result<Vec<u16>, UErrorCode> {
        Ok(utf16(self.select_decimal(r.apply(n))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kw(r: &PluralRules, n: f64) -> String {
        String::from_utf16_lossy(&r.select(n).unwrap())
    }

    #[test]
    fn cardinal_and_ordinal() {
        let en = PluralRules::open("en_US", 0).unwrap();
        assert_eq!(kw(&en, 1.0), "one");
        assert_eq!(kw(&en, 2.0), "other");
        assert_eq!(kw(&en, 1.5), "other");
        assert_eq!(kw(&en, f64::NAN), "other");
        let ord = PluralRules::open("en", 1).unwrap();
        assert_eq!(kw(&ord, 2.0), "two");
        assert_eq!(kw(&ord, 23.0), "few");
        let ru = PluralRules::open("ru_RU", 0).unwrap();
        assert_eq!(kw(&ru, 3.0), "few");
        assert_eq!(kw(&ru, 5.0), "many");
        assert_eq!(kw(&ru, 1.5), "other");
        let unknown = PluralRules::open("xx_YY", 0).unwrap();
        assert_eq!(kw(&unknown, 1.0), "other");
        // ICU's integer operand keeps the digits below 10^18: php8.5's
        // MessageFormatter('fr_FR', '{0,plural,one{one} other{other}}')
        // gives "one" for 1e20.
        let fr = PluralRules::open("fr_FR", 0).unwrap();
        assert_eq!(kw(&fr, 1e20), "one");
        assert_eq!(kw(&fr, 2e20), "one");
        assert_eq!(kw(&fr, 1e18), "one");
        assert_eq!(kw(&fr, 3e17), "many");
        assert_eq!(kw(&fr, 2e6), "many");
        assert_eq!(kw(&en, 1e20), "other");
    }

    #[test]
    fn with_format_rounding() {
        let en = PluralRules::open("en", 0).unwrap();
        let fixed = Rounding {
            min_fraction: 2,
            max_fraction: 2,
            ..Rounding::default()
        };
        // "1.00" has visible fraction digits: not "one" in English.
        let k = en.select_rounded(1.0, &fixed).unwrap();
        assert_eq!(String::from_utf16_lossy(&k), "other");
        let k = en.select_rounded(1.0004, &Rounding::default()).unwrap();
        assert_eq!(String::from_utf16_lossy(&k), "one");
    }
}
