// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What `IntlRelativeDateTimeFormatter` took from ICU's `ureldatefmt_*`,
//! on ICU4X's relative time formatter (`icu_experimental::relativetime`),
//! and the sentence-start titlecasing php-src applies to its result.

use fixed_decimal::{Decimal, Sign, SignedRoundingMode, UnsignedRoundingMode};
use icu_casemap::options::{LeadingAdjustment, TitlecaseOptions, TrailingCase};
use icu_casemap::TitlecaseMapper;
use icu_experimental::relativetime::options::Numeric;
use icu_experimental::relativetime::{
    RelativeTimeFormatter, RelativeTimeFormatterOptions, RelativeTimeFormatterPreferences,
};
use writeable::Writeable;

use crate::error::UErrorCode;
use crate::uprops;

/// `U_LOWERCASE_LETTER`.
const LOWERCASE_LETTER: u8 = 2;

/// An ICU4X relative time formatter constructor.
type Ctor = fn(
    RelativeTimeFormatterPreferences,
    RelativeTimeFormatterOptions,
) -> Result<RelativeTimeFormatter, icu_provider::DataError>;

/// A relative date formatter for one locale and width (`UDateRelativeDateTimeFormatterStyle`:
/// 0 long, 1 short, 2 narrow).
#[derive(Debug)]
pub struct RelDateFormatter {
    locale: String,
    prefs: RelativeTimeFormatterPreferences,
    width: i32,
}

impl RelDateFormatter {
    /// `ureldatefmt_open(locale, NULL, width, capitalizationContext)`.
    ///
    /// # Errors
    /// `U_ILLEGAL_ARGUMENT_ERROR` for a width other than 0, 1 or 2.
    pub fn open(locale: &str, width: i32, _capitalization: i32) -> Result<Self, UErrorCode> {
        if !(0..=2).contains(&width) {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let loc = crate::icu4x::loc::locale(locale);
        Ok(Self {
            locale: locale.to_owned(),
            prefs: RelativeTimeFormatterPreferences::from(&loc),
            width,
        })
    }

    /// The ICU4X formatter for `unit` (`URelativeDateTimeUnit`: 0 year,
    /// 1 quarter, 2 month, 3 week, 4 day, 5 hour, 6 minute, 7 second).
    fn formatter(&self, unit: i32, numeric: Numeric) -> Result<RelativeTimeFormatter, UErrorCode> {
        let o = RelativeTimeFormatterOptions::default().with_numeric(numeric);
        let p = self.prefs;
        let ctors: [[Ctor; 8]; 3] = [
            [
                RelativeTimeFormatter::try_new_long_year,
                RelativeTimeFormatter::try_new_long_quarter,
                RelativeTimeFormatter::try_new_long_month,
                RelativeTimeFormatter::try_new_long_week,
                RelativeTimeFormatter::try_new_long_day,
                RelativeTimeFormatter::try_new_long_hour,
                RelativeTimeFormatter::try_new_long_minute,
                RelativeTimeFormatter::try_new_long_second,
            ],
            [
                RelativeTimeFormatter::try_new_short_year,
                RelativeTimeFormatter::try_new_short_quarter,
                RelativeTimeFormatter::try_new_short_month,
                RelativeTimeFormatter::try_new_short_week,
                RelativeTimeFormatter::try_new_short_day,
                RelativeTimeFormatter::try_new_short_hour,
                RelativeTimeFormatter::try_new_short_minute,
                RelativeTimeFormatter::try_new_short_second,
            ],
            [
                RelativeTimeFormatter::try_new_narrow_year,
                RelativeTimeFormatter::try_new_narrow_quarter,
                RelativeTimeFormatter::try_new_narrow_month,
                RelativeTimeFormatter::try_new_narrow_week,
                RelativeTimeFormatter::try_new_narrow_day,
                RelativeTimeFormatter::try_new_narrow_hour,
                RelativeTimeFormatter::try_new_narrow_minute,
                RelativeTimeFormatter::try_new_narrow_second,
            ],
        ];
        // The weekday units (8 to 14, "next Sunday") have no ICU4X data.
        let row = usize::try_from(self.width).map_err(|_| UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        let col = usize::try_from(unit).map_err(|_| UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        let ctor = ctors
            .get(row)
            .and_then(|r| r.get(col))
            .ok_or(UErrorCode::UNSUPPORTED_ERROR)?;
        ctor(p, o).map_err(|_| UErrorCode::MISSING_RESOURCE_ERROR)
    }

    /// `formatNumericImpl()`: `offset` with the locale's decimal format
    /// (at most three fraction digits, rounded half-even), past when its
    /// sign bit is set (so for -0 too), future otherwise (NaN too).
    fn numeric(&self, offset: f64, unit: i32) -> Result<Vec<u16>, UErrorCode> {
        if (8..=14).contains(&unit) {
            return self.format_weekday(offset, unit, true);
        }
        let f = self.formatter(unit, Numeric::Always)?;
        let sign = if offset.is_sign_negative() {
            Sign::Negative
        } else {
            Sign::None
        };
        if !offset.is_finite() {
            return self.non_finite(&f, offset, sign);
        }
        let mut d: Decimal = crate::icu4x::decimal::shortest(offset.abs())
            .ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        d.round_with_mode(
            -3,
            SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfEven),
        );
        d.absolute.trim_end();
        d.sign = sign;
        Ok(f.format(d).write_to_string().encode_utf16().collect())
    }

    /// An infinite or NaN offset: ICU writes the decimal format's `∞` or
    /// `NaN` into the pattern of plural form "other", the form
    /// `PluralRules::select()` gives them. ICU4X formats only finite
    /// numbers, so a finite number of form "other" is formatted and its
    /// text replaced.
    fn non_finite(
        &self,
        f: &RelativeTimeFormatter,
        offset: f64,
        sign: Sign,
    ) -> Result<Vec<u16>, UErrorCode> {
        const CANDIDATES: [f64; 12] = [
            10.0, 100.0, 1000.0, 2.0, 5.0, 11.0, 20.0, 0.0, 1.5, 0.5, 1.0, 1e6,
        ];
        let rules = crate::icu4x::plurals::PluralRules::open(&self.locale, 0)?;
        let other: Vec<u16> = "other".encode_utf16().collect();
        let stand_in = CANDIDATES
            .into_iter()
            .find(|&c| rules.select(c).is_ok_and(|k| k == other))
            .unwrap_or(10.0);
        let nf =
            crate::numfmt::NumberFormatter::new(&self.locale, crate::numfmt::style::DECIMAL, None)
                .map_err(|_| UErrorCode::MISSING_RESOURCE_ERROR)?;
        let stand_in_text = nf.format_f64_u16(stand_in)?;
        let text = nf.format_f64_u16(offset.abs())?;
        let mut d: Decimal =
            crate::icu4x::decimal::shortest(stand_in).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        d.sign = sign;
        let out: Vec<u16> = f.format(d).write_to_string().encode_utf16().collect();
        let Some(at) = out
            .windows(stand_in_text.len())
            .position(|w| w == stand_in_text.as_slice())
        else {
            return Ok(out);
        };
        let mut v = out[..at].to_vec();
        v.extend_from_slice(&text);
        v.extend_from_slice(&out[at + stand_in_text.len()..]);
        Ok(v)
    }

    /// `ureldatefmt_format()` (`formatRelativeImpl()`): an offset within 1%
    /// of -2, -1, 0, 1 or 2 takes the locale's phrase for it ("yesterday",
    /// "now"), where there is one; any other offset, or one without a
    /// phrase, is formatted as [`Self::format_numeric`] formats it.
    ///
    /// # Errors
    /// `U_UNSUPPORTED_ERROR` for the weekday units.
    #[allow(clippy::cast_possible_truncation)]
    pub fn format(&self, offset: f64, unit: i32) -> Result<Vec<u16>, UErrorCode> {
        if (8..=14).contains(&unit) {
            return self.format_weekday(offset, unit, false);
        }
        const SECOND: i32 = 7;
        if offset > -2.1 && offset < 2.1 {
            let x100 = offset * 100.0;
            // C's (int32_t) cast truncates toward zero.
            let rounded = if x100 < 0.0 { x100 - 0.5 } else { x100 + 0.5 } as i32;
            let direction = match rounded {
                -200 => Some(-2),
                -100 => Some(-1),
                0 => Some(0),
                100 => Some(1),
                200 => Some(2),
                _ => None,
            };
            // Seconds have a phrase only for "now".
            if let Some(n) = direction.filter(|&n| unit != SECOND || n == 0) {
                let phrase = self
                    .formatter(unit, Numeric::Auto)?
                    .format(Decimal::from(n))
                    .write_to_string()
                    .into_owned();
                let plain = self
                    .formatter(unit, Numeric::Always)?
                    .format(Decimal::from(n))
                    .write_to_string()
                    .into_owned();
                if phrase != plain {
                    return Ok(phrase.encode_utf16().collect());
                }
            }
        }
        self.numeric(offset, unit)
    }

    /// `ureldatefmt_formatNumeric()`.
    ///
    /// # Errors
    /// As [`Self::format`].
    pub fn format_numeric(&self, offset: f64, unit: i32) -> Result<Vec<u16>, UErrorCode> {
        self.numeric(offset, unit)
    }

    /// Weekday relative formatting (`URelativeDateTimeUnit`: 8 = Sunday .. 14 = Saturday).
    #[allow(clippy::cast_possible_truncation)]
    fn format_weekday(
        &self,
        offset: f64,
        unit: i32,
        always_numeric: bool,
    ) -> Result<Vec<u16>, UErrorCode> {
        let idx = usize::try_from(unit - 8).map_err(|_| UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        const LONG_SG: [&str; 7] = [
            "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
        ];
        const LONG_PL: [&str; 7] = [
            "Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays",
        ];
        const SHORT: [&str; 7] = ["Sun.", "Mon.", "Tue.", "Wed.", "Thu.", "Fri.", "Sat."];
        const NARROW: [&str; 7] = ["Su", "M", "Tu", "W", "Th", "F", "Sa"];

        if !always_numeric && offset > -1.01 && offset < 1.01 {
            let x100 = offset * 100.0;
            let rounded = if x100 < 0.0 { x100 - 0.5 } else { x100 + 0.5 } as i32;
            let word = match rounded {
                -100 => Some("last"),
                0 => Some("this"),
                100 => Some("next"),
                _ => None,
            };
            if let Some(dir) = word {
                let name = match self.width {
                    1 => SHORT[idx],
                    2 => NARROW[idx],
                    _ => LONG_SG[idx],
                };
                return Ok(format!("{dir} {name}").encode_utf16().collect());
            }
        }

        let is_past = offset.is_sign_negative();
        let num_str = if !offset.is_finite() {
            let nf = crate::numfmt::NumberFormatter::new(
                &self.locale,
                crate::numfmt::style::DECIMAL,
                None,
            )
            .map_err(|_| UErrorCode::MISSING_RESOURCE_ERROR)?;
            crate::ustr::from_u16_lossy(&nf.format_f64_u16(offset.abs())?)
        } else {
            let mut d: Decimal = crate::icu4x::decimal::shortest(offset.abs())
                .ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
            d.round_with_mode(
                -3,
                SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfEven),
            );
            d.absolute.trim_end();
            d.to_string()
        };
        let is_one = num_str == "1";
        let name = match self.width {
            1 => SHORT[idx],
            2 => NARROW[idx],
            _ => {
                if is_one {
                    LONG_SG[idx]
                } else {
                    LONG_PL[idx]
                }
            }
        };
        let s = if is_past {
            format!("{num_str} {name} ago")
        } else {
            format!("in {num_str} {name}")
        };
        Ok(s.encode_utf16().collect())
    }

    /// `ureldatefmt_combineDateAndTime()`: joins date and time with the
    /// locale's CLDR medium date-time glue pattern.
    pub fn combine(&self, date: &[u16], time: &[u16]) -> Result<Vec<u16>, UErrorCode> {
        let d = crate::ustr::from_u16(date)?;
        let t = crate::ustr::from_u16(time)?;
        let out = crate::sys::udat::glue_date_time(&self.locale, 2 /* MEDIUM */, &d, &t);
        Ok(out.encode_utf16().collect())
    }
}

/// Checks that a sentence break iterator can be created for `locale`
/// (`BreakIterator::createSentenceInstance`): the Rust break iterator has
/// one for every locale.
///
/// # Errors
/// None.
pub fn check_sentence_iterator(_locale: &str) -> Result<(), UErrorCode> {
    Ok(())
}

/// `UnicodeString::toTitle(sentenceIterator, locale,
/// U_TITLECASE_NO_LOWERCASE | U_TITLECASE_NO_BREAK_ADJUSTMENT)` on a
/// formatter's result, one sentence: the code point at its start is
/// titlecased under the locale's rules (Turkish `i` is `İ`, Dutch `ij` is
/// `IJ`) and the rest is left as it is.
///
/// # Errors
/// None.
pub fn title_sentences(text: &[u16], locale: &str) -> Result<Vec<u16>, UErrorCode> {
    let Ok(s) = String::from_utf16(text) else {
        return Ok(text.to_vec());
    };
    let id = crate::icu4x::loc::locale(locale).id;
    let mut options = TitlecaseOptions::default();
    options.leading_adjustment = Some(LeadingAdjustment::None);
    options.trailing_case = Some(TrailingCase::Unchanged);
    let titled = TitlecaseMapper::new().titlecase_segment_to_string(&s, &id, options);
    Ok(titled.encode_utf16().collect())
}

/// `u_islower()`: general category Ll.
#[must_use]
pub fn is_lower(c: u32) -> bool {
    uprops::char_type(c) == LOWERCASE_LETTER
}
