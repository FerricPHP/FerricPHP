// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What `IntlRelativeDateTimeFormatter` took from ICU's `ureldatefmt_*`,
//! on ICU4X's relative time formatter (`icu_experimental::relativetime`),
//! and the sentence-start titlecasing php-src applies to its result.

use fixed_decimal::{Decimal, SignedRoundingMode, UnsignedRoundingMode};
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

    fn run(&self, offset: f64, unit: i32, numeric: Numeric) -> Result<Vec<u16>, UErrorCode> {
        if !offset.is_finite() {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let f = self.formatter(unit, numeric)?;
        // The locale's decimal format: at most three fraction digits,
        // rounded half-even.
        let mut d: Decimal =
            crate::icu4x::decimal::shortest(offset).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        d.round_with_mode(
            -3,
            SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfEven),
        );
        d.absolute.trim_end();
        Ok(f.format(d).write_to_string().encode_utf16().collect())
    }

    /// `ureldatefmt_format()`: "yesterday" and the like where the locale
    /// has a phrase for the offset.
    ///
    /// # Errors
    /// `U_UNSUPPORTED_ERROR` for the weekday units.
    pub fn format(&self, offset: f64, unit: i32) -> Result<Vec<u16>, UErrorCode> {
        self.run(offset, unit, Numeric::Auto)
    }

    /// `ureldatefmt_formatNumeric()`.
    ///
    /// # Errors
    /// As [`Self::format`].
    pub fn format_numeric(&self, offset: f64, unit: i32) -> Result<Vec<u16>, UErrorCode> {
        self.run(offset, unit, Numeric::Always)
    }

    /// `ureldatefmt_combineDateAndTime()`: the locale's date-time glue
    /// pattern is not in ICU4X's relative time data yet.
    ///
    /// # Errors
    /// Always `U_UNSUPPORTED_ERROR`.
    pub fn combine(&self, _date: &[u16], _time: &[u16]) -> Result<Vec<u16>, UErrorCode> {
        Err(UErrorCode::UNSUPPORTED_ERROR)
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
/// titlecased and the rest is left as it is.
///
/// # Errors
/// None.
pub fn title_sentences(text: &[u16], _locale: &str) -> Result<Vec<u16>, UErrorCode> {
    let mut it = char::decode_utf16(text.iter().copied());
    let Some(Ok(first)) = it.next() else {
        return Ok(text.to_vec());
    };
    let c = u32::from(first);
    let t = uprops::char_mapping("totitle", c).unwrap_or(c);
    let t = char::from_u32(t).unwrap_or(first);
    let mut out = Vec::with_capacity(text.len());
    let mut buf = [0u16; 2];
    out.extend_from_slice(t.encode_utf16(&mut buf));
    out.extend_from_slice(&text[first.len_utf16()..]);
    Ok(out)
}

/// `u_islower()`: general category Ll.
#[must_use]
pub fn is_lower(c: u32) -> bool {
    uprops::char_type(c) == LOWERCASE_LETTER
}
