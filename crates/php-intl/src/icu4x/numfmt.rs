// Derived from ICU 74.2 icu4c/source/i18n/decimfmt.cpp (DecimalFormat's
// attributes, affixes, toPattern), number_mapper.cpp
// (NumberPropertyMapper::oldToNew), number_formatimpl.cpp (writeNumber,
// writeIntegerDigits), number_rounding.cpp (RoundingImpl::apply,
// chooseMultiplierAndApply), number_scientific.cpp (ScientificHandler,
// ScientificModifier), number_grouping.cpp (Grouper::forProperties,
// groupAtPosition), number_integerwidth.cpp, number_padding.cpp
// (Padder::padAndApply), number_patternmodifier.cpp (the affix symbols),
// number_affixutils.cpp, currencyspacing in number_modifiers.cpp
// (CurrencySpacingEnabledModifier), numparse_impl.cpp (the parse loop),
// dcfmtsym.cpp (DecimalFormatSymbols::setSymbol), unum.cpp (the unum_*
// dispatch) and numfmt.cpp (NumberFormat's own digit limits).
//   © 2016 and later: Unicode, Inc. and others.
//   unum.cpp, numfmt.cpp: Copyright (C) 1996-2015, International Business
//   Machines Corporation and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! The classic `NumberFormat` (`unum_*`): ICU's `DecimalFormat` over the
//! locale data of [`super::numdata`], rounding with `fixed_decimal`,
//! compact notation with `icu_decimal`, and the rule-based styles of
//! [`super::rbnf`].

use std::str::FromStr;
use std::sync::Arc;

use fixed_decimal::{Decimal, RoundingIncrement, Sign, SignedRoundingMode, UnsignedRoundingMode};
use icu_decimal::preferences::CompactDecimalFormatterPreferences;
use icu_decimal::CompactDecimalFormatter;
use writeable::Writeable;

use super::decimal::shortest;
use super::numdata::{self, sym, LocaleData};
use super::numpat::{self, Affixes, Props, Token};
use super::plurals::PluralRules;
use super::rbnf::{Rbnf, RbnfKind};
use crate::error::UErrorCode;

/// A number parsed into a `Formattable`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Parsed {
    /// `kDouble`
    Double(f64),
    /// `kLong` (int32)
    Long(i32),
    /// `kInt64`
    Int64(i64),
}

/// `UParseError`: where a pattern failed (always line 0, offset 0, as
/// `DecimalFormat::applyPattern()` never fills it in).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParseError {
    pub line: i32,
    pub offset: i32,
}

/// `UNumberFormatStyle`.
mod style {
    pub const PATTERN_DECIMAL: i32 = 0;
    pub const DECIMAL: i32 = 1;
    pub const CURRENCY: i32 = 2;
    pub const PERCENT: i32 = 3;
    pub const SCIENTIFIC: i32 = 4;
    pub const SPELLOUT: i32 = 5;
    pub const ORDINAL: i32 = 6;
    pub const DURATION: i32 = 7;
    pub const NUMBERING_SYSTEM: i32 = 8;
    pub const PATTERN_RULEBASED: i32 = 9;
    pub const CURRENCY_ISO: i32 = 10;
    pub const CURRENCY_PLURAL: i32 = 11;
    pub const CURRENCY_ACCOUNTING: i32 = 12;
    pub const CASH_CURRENCY: i32 = 13;
    pub const COMPACT_SHORT: i32 = 14;
    pub const COMPACT_LONG: i32 = 15;
    pub const CURRENCY_STANDARD: i32 = 16;
}

/// `UNumberFormatAttribute`.
mod attr {
    pub const PARSE_INT_ONLY: i32 = 0;
    pub const GROUPING_USED: i32 = 1;
    pub const DECIMAL_ALWAYS_SHOWN: i32 = 2;
    pub const MAX_INTEGER_DIGITS: i32 = 3;
    pub const MIN_INTEGER_DIGITS: i32 = 4;
    pub const INTEGER_DIGITS: i32 = 5;
    pub const MAX_FRACTION_DIGITS: i32 = 6;
    pub const MIN_FRACTION_DIGITS: i32 = 7;
    pub const FRACTION_DIGITS: i32 = 8;
    pub const MULTIPLIER: i32 = 9;
    pub const GROUPING_SIZE: i32 = 10;
    pub const ROUNDING_MODE: i32 = 11;
    pub const ROUNDING_INCREMENT: i32 = 12;
    pub const FORMAT_WIDTH: i32 = 13;
    pub const PADDING_POSITION: i32 = 14;
    pub const SECONDARY_GROUPING_SIZE: i32 = 15;
    pub const SIGNIFICANT_DIGITS_USED: i32 = 16;
    pub const MIN_SIGNIFICANT_DIGITS: i32 = 17;
    pub const MAX_SIGNIFICANT_DIGITS: i32 = 18;
    pub const LENIENT_PARSE: i32 = 19;
    pub const PARSE_ALL_INPUT: i32 = 20;
    pub const SCALE: i32 = 21;
    pub const MINIMUM_GROUPING_DIGITS: i32 = 22;
    pub const CURRENCY_USAGE: i32 = 23;
    pub const FORMAT_FAIL_IF_MORE_THAN_MAX_DIGITS: i32 = 0x1000;
    pub const PARSE_NO_EXPONENT: i32 = 0x1001;
    pub const PARSE_DECIMAL_MARK_REQUIRED: i32 = 0x1002;
    pub const PARSE_CASE_SENSITIVE: i32 = 0x1003;
    pub const SIGN_ALWAYS_SHOWN: i32 = 0x1004;
}

/// `UNumberFormatTextAttribute`.
mod text {
    pub const POSITIVE_PREFIX: i32 = 0;
    pub const POSITIVE_SUFFIX: i32 = 1;
    pub const NEGATIVE_PREFIX: i32 = 2;
    pub const NEGATIVE_SUFFIX: i32 = 3;
    pub const PADDING_CHARACTER: i32 = 4;
    pub const CURRENCY_CODE: i32 = 5;
    pub const DEFAULT_RULESET: i32 = 6;
    pub const PUBLIC_RULESETS: i32 = 7;
}

const MAX_INT_FRAC_SIG: i32 = 999;
const DEFAULT_MAX_INTEGER_DIGITS: i32 = 2_000_000_000;
const DEFAULT_MIN_INTEGER_DIGITS: i32 = 127;
/// `UNUM_ROUND_HALFEVEN`.
const HALF_EVEN: i32 = 4;
/// `UNUM_ROUND_UNNECESSARY`.
const UNNECESSARY: i32 = 7;
const NBSP: char = '\u{a0}';

/// `[:Bidi_Control:]`, the parser's strict ignorables.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The fields `NumberFormat` itself keeps (`fMaxIntegerDigits`, ...).
#[derive(Debug, Clone, Copy)]
struct Base {
    max_int: i32,
    min_int: i32,
    max_frac: i32,
    min_frac: i32,
    lenient: bool,
    rounding_mode: i32,
}

impl Base {
    fn new(rounding_mode: i32) -> Self {
        Self {
            max_int: DEFAULT_MAX_INTEGER_DIGITS,
            min_int: 1,
            max_frac: 3,
            min_frac: 0,
            lenient: false,
            rounding_mode,
        }
    }

    fn set_max_int(&mut self, v: i32) {
        self.max_int = v.clamp(0, DEFAULT_MAX_INTEGER_DIGITS);
        if self.min_int > self.max_int {
            self.min_int = self.max_int;
        }
    }

    fn set_min_int(&mut self, v: i32) {
        self.min_int = v.clamp(0, DEFAULT_MIN_INTEGER_DIGITS);
        if self.min_int > self.max_int {
            self.max_int = self.min_int;
        }
    }

    fn set_max_frac(&mut self, v: i32) {
        self.max_frac = v.clamp(0, DEFAULT_MAX_INTEGER_DIGITS);
        if self.max_frac < self.min_frac {
            self.min_frac = self.max_frac;
        }
    }

    fn set_min_frac(&mut self, v: i32) {
        self.min_frac = v.clamp(0, DEFAULT_MIN_INTEGER_DIGITS);
        if self.max_frac < self.min_frac {
            self.max_frac = self.min_frac;
        }
    }
}

/// A rounding strategy (`Precision`).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Prec {
    Bogus,
    Unlimited,
    /// min, max fraction digits (max -1: none).
    Fraction(i32, i32),
    /// min, max significant digits.
    Significant(i32, i32),
    /// The increment's digits and magnitude, and the minimum fraction.
    Increment(u64, i32, i32),
    /// The currency's own precision (`true`: cash).
    Currency(bool),
}

impl Prec {
    /// `Precision::increment(double)`.
    fn increment(v: f64) -> Self {
        let Some(d) = shortest(v) else {
            return Self::Bogus;
        };
        let s = d.absolute.to_string();
        let (ip, fp) = s.split_once('.').unwrap_or((&s, ""));
        let digits = format!("{ip}{fp}");
        let mut magnitude = -i32::try_from(fp.len()).unwrap_or(0);
        let mut n: u64 = digits.trim_start_matches('0').parse().unwrap_or(0);
        while n != 0 && n % 10 == 0 {
            n /= 10;
            magnitude += 1;
        }
        Self::Increment(n, magnitude, if magnitude > 0 { 0 } else { -magnitude })
    }

    fn with_min_fraction(self, min: i32) -> Self {
        match self {
            Self::Increment(n, m, _) if (0..=MAX_INT_FRAC_SIG).contains(&min) => {
                Self::Increment(n, m, min)
            }
            p => p,
        }
    }

    /// `Precision::withCurrency()`.
    fn for_currency(cash: bool, iso: &str) -> Self {
        let (digits, incr) = numdata::currency_digits(iso, cash);
        if incr == 0.0 {
            Self::Fraction(digits, digits)
        } else {
            Self::increment(incr)
        }
    }
}

/// `ScientificNotation`.
#[derive(Debug, Clone, Copy)]
struct Sci {
    engineering: i32,
    require_min_int: bool,
    min_exp: i32,
    sign_always: bool,
}

/// The settings `NumberPropertyMapper::oldToNew()` makes of the
/// properties, and the properties it exports.
#[derive(Debug, Clone)]
struct Macros {
    currency: String,
    use_currency: bool,
    affixes: Affixes,
    min_int: i32,
    max_int: i32,
    fail_if_more: bool,
    precision: Prec,
    mode: i32,
    g1: i32,
    g2: i32,
    sci: Option<Sci>,
    pad: Option<(char, i32, i32)>,
    decimal_always: bool,
    multiplier: i32,
    pow10: i32,
    ex_min_int: i32,
    ex_max_int: i32,
    ex_min_frac: i32,
    ex_max_frac: i32,
    ex_min_sig: i32,
    ex_max_sig: i32,
    ex_increment: f64,
    ex_mode: i32,
}

/// A `DecimalFormat` (or `CompactDecimalFormat`).
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // ICU's flags, one field each
struct Df {
    props: Props,
    currency: Option<String>,
    cash: Option<bool>,
    plural: bool,
    compact: Option<bool>,
    symbols: Vec<String>,
    custom_currency: bool,
    custom_intl: bool,
    sign_always: bool,
    multiplier_scale: i32,
    min_grouping: i32,
    parse_no_exponent: bool,
    parse_decimal_required: bool,
    parse_case_sensitive: bool,
    fail_if_more: bool,
    no_locale: bool,
    base: Base,
    m: Macros,
}

#[derive(Debug, Clone)]
enum Kind {
    Decimal(Box<Df>),
    Rbnf(Box<Rbnf>, Base),
}

/// A `UNumberFormat`.
#[derive(Debug, Clone)]
pub struct NumberFormat {
    data: Arc<LocaleData>,
    kind: Kind,
}

/// A number to format.
#[derive(Debug, Clone)]
enum Num {
    Finite(Decimal),
    NaN,
    Inf(bool),
}

fn num_f64(v: f64) -> Num {
    if v.is_nan() {
        return Num::NaN;
    }
    if v.is_infinite() {
        return Num::Inf(v < 0.0);
    }
    let mut d = shortest(v).unwrap_or_default();
    if v.is_sign_negative() {
        d.sign = Sign::Negative;
    }
    Num::Finite(d)
}

fn i16c(v: i32) -> i16 {
    i16::try_from(v.clamp(-16000, 16000)).unwrap_or(0)
}

fn mode_of(mode: i32) -> SignedRoundingMode {
    use UnsignedRoundingMode as U;
    match mode {
        0 => SignedRoundingMode::Ceil,
        1 => SignedRoundingMode::Floor,
        2 => SignedRoundingMode::Unsigned(U::Trunc),
        3 => SignedRoundingMode::Unsigned(U::Expand),
        5 => SignedRoundingMode::Unsigned(U::HalfTrunc),
        6 => SignedRoundingMode::Unsigned(U::HalfExpand),
        9 => SignedRoundingMode::HalfCeil,
        10 => SignedRoundingMode::HalfFloor,
        _ => SignedRoundingMode::Unsigned(U::HalfEven),
    }
}

/// The decimal's magnitude of its most significant digit (0 for zero).
fn magnitude(d: &Decimal) -> i32 {
    if d.absolute.is_zero() {
        0
    } else {
        i32::from(d.absolute.nonzero_magnitude_start())
    }
}

/// `d` × `m`, exactly.
fn multiply(d: &Decimal, m: i32) -> Decimal {
    let s = d.absolute.to_string();
    let (ip, fp) = s.split_once('.').unwrap_or((&s, ""));
    let digits: Vec<u8> = format!("{ip}{fp}").bytes().map(|b| b - b'0').collect();
    let factor = u64::from(m.unsigned_abs());
    let mut out: Vec<u8> = Vec::with_capacity(digits.len() + 12);
    let mut carry: u64 = 0;
    for &dg in digits.iter().rev() {
        let v = u64::from(dg) * factor + carry;
        out.push(u8::try_from(v % 10).unwrap_or(0));
        carry = v / 10;
    }
    while carry > 0 {
        out.push(u8::try_from(carry % 10).unwrap_or(0));
        carry /= 10;
    }
    out.reverse();
    let mut text: String = out.iter().map(|&b| char::from(b'0' + b)).collect();
    if !fp.is_empty() {
        let at = text.len() - fp.len();
        text.insert(at, '.');
    }
    let mut r = Decimal::from_str(&text).unwrap_or_default();
    let neg = (d.sign == Sign::Negative) != (m < 0);
    if neg {
        r.sign = Sign::Negative;
    }
    r
}

/// The integer and fraction digits of a rounded decimal.
fn digit_strings(d: &Decimal) -> (String, String) {
    let s = d.absolute.to_string();
    let (ip, fp) = s.split_once('.').unwrap_or((&s, ""));
    (ip.trim_start_matches('0').to_owned(), fp.to_owned())
}

/// `[:digit:]`.
fn is_nd(c: char) -> bool {
    crate::uprops::char_type(u32::from(c)) == 9
}

/// `[[:^S:]&[:^Z:]]`.
fn currency_match(c: char) -> bool {
    !matches!(crate::uprops::char_type(u32::from(c)), 12..=14 | 24..=27)
}

impl Df {
    fn new(data: &LocaleData) -> Self {
        let props = Props::default();
        let m = Macros {
            currency: data.currency.clone(),
            use_currency: false,
            affixes: Affixes::of(&props),
            min_int: 1,
            max_int: -1,
            fail_if_more: false,
            precision: Prec::Bogus,
            mode: HALF_EVEN,
            g1: -1,
            g2: -1,
            sci: None,
            pad: None,
            decimal_always: false,
            multiplier: 1,
            pow10: 0,
            ex_min_int: 1,
            ex_max_int: i32::MAX,
            ex_min_frac: 0,
            ex_max_frac: -1,
            ex_min_sig: -1,
            ex_max_sig: -1,
            ex_increment: 0.0,
            ex_mode: HALF_EVEN,
        };
        Self {
            props,
            currency: None,
            cash: None,
            plural: false,
            compact: None,
            symbols: data.symbols.clone(),
            custom_currency: false,
            custom_intl: false,
            sign_always: false,
            multiplier_scale: 0,
            min_grouping: -1,
            parse_no_exponent: false,
            parse_decimal_required: false,
            parse_case_sensitive: false,
            fail_if_more: false,
            no_locale: false,
            base: Base::new(HALF_EVEN),
            m,
        }
    }

    /// `DecimalFormat::touch()`.
    fn touch(&mut self, data: &LocaleData) {
        self.m = self.old_to_new(data);
        let m = &self.m;
        self.base.set_max_int(m.ex_max_int);
        self.base.set_min_int(m.ex_min_int);
        self.base.set_max_frac(m.ex_max_frac);
        self.base.set_min_frac(m.ex_min_frac);
    }

    /// `NumberPropertyMapper::oldToNew()`.
    #[allow(clippy::too_many_lines)]
    fn old_to_new(&self, data: &LocaleData) -> Macros {
        let p = &self.props;
        let affixes = Affixes::of(p);
        let use_currency =
            self.currency.is_some() || self.plural || self.cash.is_some() || affixes.has_currency();
        let currency = self
            .currency
            .clone()
            .unwrap_or_else(|| data.currency.clone());
        let cash = self.cash.unwrap_or(false);
        let (mut max_int, mut min_int, mut max_frac, mut min_frac) =
            (p.max_int, p.min_int, p.max_frac, p.min_frac);
        let (mut min_sig, mut max_sig) = (p.min_sig, p.max_sig);
        let mode = p.rounding_mode.unwrap_or(HALF_EVEN);
        let explicit_frac = min_frac != -1 || max_frac != -1;
        let explicit_sig = min_sig != -1 || max_sig != -1;
        if use_currency && (min_frac == -1 || max_frac == -1) {
            let digits = numdata::currency_digits(&currency, cash).0;
            if min_frac == -1 && max_frac == -1 {
                min_frac = digits;
                max_frac = digits;
            } else if min_frac == -1 {
                min_frac = max_frac.min(digits);
            } else {
                max_frac = min_frac.max(digits);
            }
        }
        if min_int == 0 && max_frac != 0 {
            min_frac = if min_frac < 0 || (min_frac == 0 && max_int == 0) {
                1
            } else {
                min_frac
            };
            max_frac = if max_frac < 0 {
                -1
            } else {
                max_frac.max(min_frac)
            };
            min_int = 0;
            max_int = if (0..=MAX_INT_FRAC_SIG).contains(&max_int) {
                max_int
            } else {
                -1
            };
        } else {
            min_frac = min_frac.max(0);
            max_frac = if max_frac < 0 {
                -1
            } else {
                max_frac.max(min_frac)
            };
            min_int = if min_int <= 0 || min_int > MAX_INT_FRAC_SIG {
                1
            } else {
                min_int
            };
            max_int = if (0..=MAX_INT_FRAC_SIG).contains(&max_int) {
                max_int.max(min_int)
            } else {
                -1
            };
        }
        let mut precision = Prec::Bogus;
        if self.cash.is_some() {
            precision = Prec::Currency(cash);
        } else if p.rounding_increment != 0.0 {
            precision = if numpat::ignore_rounding_increment(p.rounding_increment, max_frac) {
                Prec::Fraction(min_frac, max_frac)
            } else {
                Prec::increment(p.rounding_increment).with_min_fraction(min_frac)
            };
        } else if explicit_sig {
            min_sig = min_sig.clamp(1, MAX_INT_FRAC_SIG);
            max_sig = if max_sig < 0 {
                MAX_INT_FRAC_SIG
            } else {
                max_sig.max(min_sig).min(MAX_INT_FRAC_SIG)
            };
            precision = Prec::Significant(min_sig, max_sig);
        } else if explicit_frac {
            precision = Prec::Fraction(min_frac, max_frac);
        } else if use_currency {
            precision = Prec::Currency(false);
        }
        let mut m_precision = precision;
        let mut m_mode = HALF_EVEN;
        if precision != Prec::Bogus {
            m_mode = mode;
        }
        let (mut iw_min, mut iw_max) = (min_int, max_int);
        let (g1, g2) = if p.grouping_used {
            let (a, b) = (p.grouping_size, p.secondary_grouping_size);
            let a2 = if a > 0 {
                a
            } else if b > 0 {
                b
            } else {
                a
            };
            (a2, if b > 0 { b } else { a2 })
        } else {
            (-1, -1)
        };
        let pad = (p.format_width > 0).then(|| {
            let c = p
                .pad_string
                .as_deref()
                .and_then(|s| s.chars().next())
                .unwrap_or(' ');
            (
                c,
                p.format_width,
                p.pad_position.unwrap_or(numpat::pad::BEFORE_PREFIX),
            )
        });
        let mut sci = None;
        if p.min_exp != -1 {
            if max_int > 8 {
                max_int = min_int;
                iw_min = min_int;
                iw_max = max_int;
            } else if max_int > min_int && min_int > 1 {
                min_int = 1;
                iw_min = min_int;
                iw_max = max_int;
            }
            let engineering = if max_int < 0 { -1 } else { max_int };
            sci = Some(Sci {
                engineering,
                require_min_int: engineering == min_int,
                min_exp: p.min_exp,
                sign_always: p.exponent_sign_always_shown,
            });
            if matches!(m_precision, Prec::Fraction(..)) {
                let (max_i, min_i, min_f, max_f) = (p.max_int, p.min_int, p.min_frac, p.max_frac);
                m_precision = if min_i == 0 && max_f == 0 {
                    Prec::Unlimited
                } else if min_i == 0 && min_f == 0 {
                    Prec::Significant(1, max_f + 1)
                } else {
                    let max_s = min_i + max_f;
                    let min_i2 = if max_i > min_i && min_i > 1 { 1 } else { min_i };
                    Prec::Significant(min_i2 + min_f, max_s)
                };
                m_mode = mode;
            }
        }
        let pow10 = p.magnitude_multiplier + self.multiplier_scale;
        // Exported properties.
        let rounding = match precision {
            Prec::Currency(c) => Prec::for_currency(c, &currency),
            other => other,
        };
        let (mut ex_min_frac, mut ex_max_frac, mut ex_min_sig, mut ex_max_sig) =
            (min_frac, max_frac, min_sig, max_sig);
        let mut ex_increment = 0.0;
        match rounding {
            Prec::Fraction(a, b) => {
                ex_min_frac = a;
                ex_max_frac = b;
            }
            Prec::Increment(n, mag, mf) => {
                ex_min_frac = mf;
                ex_max_frac = mf;
                #[allow(clippy::cast_precision_loss)]
                {
                    ex_increment = n as f64 * 10f64.powi(mag);
                }
            }
            Prec::Significant(a, b) => {
                ex_min_sig = a;
                ex_max_sig = b;
            }
            _ => {}
        }
        Macros {
            currency,
            use_currency,
            affixes,
            min_int: iw_min,
            max_int: iw_max,
            fail_if_more: self.fail_if_more,
            precision: m_precision,
            mode: m_mode,
            g1,
            g2,
            sci,
            pad,
            decimal_always: p.decimal_always_shown,
            multiplier: p.multiplier,
            pow10,
            ex_min_int: min_int,
            ex_max_int: if max_int == -1 { i32::MAX } else { max_int },
            ex_min_frac,
            ex_max_frac,
            ex_min_sig,
            ex_max_sig,
            ex_increment,
            ex_mode: mode,
        }
    }

    /// `RoundingImpl::apply()`.
    #[allow(clippy::many_single_char_names)]
    fn round(&self, d: &mut Decimal) -> Result<(), UErrorCode> {
        let m = &self.m;
        let before = (m.mode == UNNECESSARY).then(|| d.clone());
        let mode = mode_of(m.mode);
        let precision = match m.precision {
            Prec::Currency(cash) => Prec::for_currency(cash, &m.currency),
            Prec::Bogus => {
                if self.compact.is_some() {
                    Prec::Significant(2, 2)
                } else if m.use_currency {
                    Prec::for_currency(false, &m.currency)
                } else {
                    Prec::Fraction(0, 6)
                }
            }
            p => p,
        };
        match precision {
            Prec::Unlimited | Prec::Bogus | Prec::Currency(_) => {}
            Prec::Fraction(min, max) => {
                if max != -1 {
                    d.round_with_mode(i16c(-max), mode);
                }
                d.absolute.trim_end();
                if min > 0 {
                    d.absolute.pad_end(i16c(-min));
                }
            }
            Prec::Significant(min, max) => {
                if max != -1 {
                    d.round_with_mode(i16c(magnitude(d) - max + 1), mode);
                }
                d.absolute.trim_end();
                let display = magnitude(d) - min + 1;
                if display < 0 {
                    d.absolute.pad_end(i16c(display));
                }
            }
            Prec::Increment(n, mag, min_frac) => {
                let inc = match n {
                    1 => Some(RoundingIncrement::MultiplesOf1),
                    2 => Some(RoundingIncrement::MultiplesOf2),
                    5 => Some(RoundingIncrement::MultiplesOf5),
                    25 => Some(RoundingIncrement::MultiplesOf25),
                    _ => None,
                };
                if let Some(inc) = inc {
                    d.round_with_mode_and_increment(i16c(mag), mode, inc);
                } else {
                    #[allow(clippy::cast_precision_loss)]
                    let step = n as f64 * 10f64.powi(mag);
                    let v: f64 = d.to_string().parse().unwrap_or(0.0);
                    let q = shortest(v / step).unwrap_or_default();
                    let mut q = q;
                    q.round_with_mode(0, mode);
                    let qv: f64 = q.to_string().parse().unwrap_or(0.0);
                    let neg = d.sign == Sign::Negative;
                    *d = shortest(qv * step).unwrap_or_default();
                    d.round_with_mode(i16c(mag.min(0)), mode);
                    if neg {
                        d.sign = Sign::Negative;
                    }
                }
                d.absolute.trim_end();
                if min_frac > 0 {
                    d.absolute.pad_end(i16c(-min_frac));
                }
            }
        }
        if let Some(b) = before {
            let mut a = d.clone();
            a.absolute.trim_end();
            let mut b = b;
            b.absolute.trim_end();
            if a.absolute.to_string() != b.absolute.to_string() {
                return Err(UErrorCode::FORMAT_INEXACT_ERROR);
            }
        }
        Ok(())
    }

    /// `ScientificHandler::getMultiplier()`.
    fn sci_multiplier(sci: &Sci, magnitude: i32) -> i32 {
        let interval = sci.engineering;
        let shown = if sci.require_min_int {
            interval
        } else if interval <= 1 {
            1
        } else {
            (magnitude % interval + interval) % interval + 1
        };
        shown - magnitude - 1
    }

    /// The scaled, rounded and width-limited number with its exponent.
    fn quantity(&self, mut d: Decimal) -> Result<(Decimal, Option<i32>), UErrorCode> {
        let m = &self.m;
        if m.multiplier != 1 {
            d = multiply(&d, m.multiplier);
        }
        if m.pow10 != 0 {
            d.multiply_pow10(i16c(m.pow10));
        }
        let mut exponent = None;
        if let Some(sci) = m.sci {
            if d.absolute.is_zero() {
                self.round(&mut d)?;
                exponent = Some(0);
            } else {
                let mag = magnitude(&d);
                let mult = Self::sci_multiplier(&sci, mag);
                d.multiply_pow10(i16c(mult));
                // The zeros of an integer are not digits of the number.
                d.absolute.trim_end();
                self.round(&mut d)?;
                let mut used = mult;
                if !d.absolute.is_zero() && magnitude(&d) != mag + mult {
                    let m2 = Self::sci_multiplier(&sci, mag + 1);
                    if m2 != mult {
                        d.multiply_pow10(i16c(m2 - mult));
                        self.round(&mut d)?;
                        used = m2;
                    }
                }
                exponent = Some(-used);
            }
        } else {
            self.round(&mut d)?;
        }
        if m.max_int != -1 {
            if m.fail_if_more && m.max_int < magnitude(&d) {
                return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
            }
            // A zero has no digits to drop, and fixed_decimal's
            // set_max_position() asserts that some remain.
            if !d.absolute.is_zero() {
                d.absolute.set_max_position(i16c(m.max_int));
            }
        }
        Ok((d, exponent))
    }

    fn digit(&self, n: u8) -> &str {
        if n == 0 {
            &self.symbols[sym::ZERO_DIGIT]
        } else {
            &self.symbols[sym::ONE_DIGIT + usize::from(n) - 1]
        }
    }

    /// `writeNumber()`: the digits, separators and exponent.
    fn write_number(&self, d: &Decimal, exponent: Option<i32>) -> String {
        let m = &self.m;
        let (mut int, frac) = digit_strings(d);
        let min_int = usize::try_from(m.min_int.max(0)).unwrap_or(0);
        while int.len() < min_int {
            int.insert(0, '0');
        }
        let money = m.use_currency;
        let group = if money {
            &self.symbols[sym::MONETARY_GROUPING]
        } else {
            &self.symbols[sym::GROUPING]
        };
        let mut out = String::new();
        let n = int.len();
        for (k, b) in int.bytes().enumerate() {
            out.push_str(self.digit(b - b'0'));
            let pos = i32::try_from(n - 1 - k).unwrap_or(0);
            if pos > 0 && m.g1 > 0 {
                let p = pos - m.g1;
                let upper = i32::try_from(n).unwrap_or(0) - 1;
                if p >= 0 && p % m.g2.max(1) == 0 && upper - m.g1 + 1 >= self.min_grouping {
                    out.push_str(group);
                }
            }
        }
        if !frac.is_empty() || m.decimal_always {
            out.push_str(if money {
                &self.symbols[sym::MONETARY_SEPARATOR]
            } else {
                &self.symbols[sym::DECIMAL]
            });
        }
        for b in frac.bytes() {
            out.push_str(self.digit(b - b'0'));
        }
        if out.is_empty() {
            out.push_str(self.digit(0));
        }
        if let (Some(e), Some(sci)) = (exponent, m.sci) {
            out.push_str(&self.symbols[sym::EXPONENTIAL]);
            if e < 0 {
                out.push_str(&self.symbols[sym::MINUS]);
            } else if sci.sign_always {
                out.push_str(&self.symbols[sym::PLUS]);
            }
            let digits = e.unsigned_abs().to_string();
            let width = usize::try_from(sci.min_exp.max(0)).unwrap_or(0);
            for _ in digits.len()..width {
                out.push_str(self.digit(0));
            }
            for b in digits.bytes() {
                out.push_str(self.digit(b - b'0'));
            }
        }
        out
    }

    /// The text of currency sign `n` (`¤` to `¤¤¤¤¤`).
    fn currency_text(&self, data: &LocaleData, n: usize, value: Option<&Decimal>) -> String {
        let iso = &self.m.currency;
        match n {
            1 => {
                if self.custom_currency {
                    self.symbols[sym::CURRENCY].clone()
                } else {
                    numdata::currency_symbol(&data.id, iso, false)
                }
            }
            2 => {
                if self.custom_intl {
                    self.symbols[sym::INTL_CURRENCY].clone()
                } else {
                    iso.clone()
                }
            }
            3 => long_name(data, iso, value),
            5 => numdata::currency_symbol(&data.id, iso, true),
            _ => "\u{fffd}".to_owned(),
        }
    }

    /// An affix pattern's text, with whether each character came from a
    /// currency sign.
    fn expand(
        &self,
        data: &LocaleData,
        pattern: &str,
        value: Option<&Decimal>,
    ) -> Vec<(char, bool)> {
        let mut out = Vec::new();
        for t in numpat::tokens(pattern) {
            let (s, cur) = match t {
                Token::Literal(c) => {
                    out.push((c, false));
                    continue;
                }
                Token::Minus => (self.symbols[sym::MINUS].clone(), false),
                Token::Plus => (self.symbols[sym::PLUS].clone(), false),
                Token::Percent => (self.symbols[sym::PERCENT].clone(), false),
                Token::PerMille => (self.symbols[sym::PERMILL].clone(), false),
                Token::Currency(n) => (self.currency_text(data, n, value), true),
            };
            out.extend(s.chars().map(|c| (c, cur)));
        }
        out
    }

    /// The prefix and suffix patterns for a number of sign `negative`
    /// (`PatternStringUtils::patternInfoToStringBuilder()`; a positive
    /// number under `SIGN_ALWAYS_SHOWN` takes the negative subpattern
    /// with its minus sign made a plus, or a plus before the prefix).
    fn affix_patterns(&self, negative: bool) -> (String, String) {
        let a = &self.m.affixes;
        if negative {
            return (a.neg_prefix.clone(), a.neg_suffix.clone());
        }
        if !self.sign_always {
            return (a.pos_prefix.clone(), a.pos_suffix.clone());
        }
        let has = |s: &str, t: &Token| numpat::tokens(s).contains(t);
        if has(&a.pos_prefix, &Token::Plus) || has(&a.pos_suffix, &Token::Plus) {
            return (a.pos_prefix.clone(), a.pos_suffix.clone());
        }
        if a.has_negative_subpattern()
            && (has(&a.neg_prefix, &Token::Minus) || has(&a.neg_suffix, &Token::Minus))
        {
            return (plus_for_minus(&a.neg_prefix), plus_for_minus(&a.neg_suffix));
        }
        (format!("+{}", a.pos_prefix), a.pos_suffix.clone())
    }

    /// Formats a number.
    fn format(&self, data: &LocaleData, n: Num) -> Result<String, UErrorCode> {
        if let (Some(long), Num::Finite(d)) = (self.compact, &n) {
            return Ok(self.compact(data, long, d));
        }
        let (body, negative, value) = match n {
            Num::NaN => (self.symbols[sym::NAN].clone(), false, None),
            Num::Inf(neg) => (self.symbols[sym::INFINITY].clone(), neg, None),
            Num::Finite(d) => {
                let neg = d.sign == Sign::Negative;
                let (q, e) = self.quantity(d)?;
                (self.write_number(&q, e), neg, Some(q))
            }
        };
        let (pp, sp) = self.affix_patterns(negative);
        let prefix = self.expand(data, &pp, value.as_ref());
        let suffix = self.expand(data, &sp, value.as_ref());
        let mut body: Vec<char> = body.chars().collect();
        // CurrencySpacingEnabledModifier.
        if self.m.use_currency {
            if let (Some(&(c, true)), Some(&d)) = (prefix.last(), body.first()) {
                if currency_match(c) && is_nd(d) {
                    body.insert(0, NBSP);
                }
            }
            if let (Some(&(c, true)), Some(&d)) = (suffix.first(), body.last()) {
                if currency_match(c) && is_nd(d) {
                    body.push(NBSP);
                }
            }
        }
        let prefix: String = prefix.into_iter().map(|(c, _)| c).collect();
        let suffix: String = suffix.into_iter().map(|(c, _)| c).collect();
        let body: String = body.into_iter().collect();
        let Some((pad, width, position)) = self.m.pad else {
            return Ok(format!("{prefix}{body}{suffix}"));
        };
        let len = prefix.chars().count() + body.chars().count() + suffix.chars().count();
        let need = usize::try_from(width).unwrap_or(0).saturating_sub(len);
        let fill: String = std::iter::repeat_n(pad, need).collect();
        Ok(match position {
            numpat::pad::AFTER_PREFIX => format!("{prefix}{fill}{body}{suffix}"),
            numpat::pad::BEFORE_SUFFIX => format!("{prefix}{body}{fill}{suffix}"),
            numpat::pad::AFTER_SUFFIX => format!("{prefix}{body}{suffix}{fill}"),
            _ => format!("{fill}{prefix}{body}{suffix}"),
        })
    }

    /// `CompactDecimalFormat`, on `icu_decimal`.
    fn compact(&self, data: &LocaleData, long: bool, d: &Decimal) -> String {
        let prefs = CompactDecimalFormatterPreferences::from(&data.locale);
        let options = icu_decimal::options::CompactDecimalFormatterOptions::default();
        let f = if long {
            CompactDecimalFormatter::try_new_long(prefs, options)
        } else {
            CompactDecimalFormatter::try_new_short(prefs, options)
        };
        let Ok(f) = f else {
            return d.to_string();
        };
        let text = f.format(d).write_to_string().into_owned();
        // Where the number is in it.
        let number = |s: &str| {
            let from = s.find(char::is_numeric)?;
            let last = s.rfind(char::is_numeric)?;
            Some(from..last + s[last..].chars().next()?.len_utf8())
        };
        let (Some(n), false) = (number(&text), d.absolute.is_zero()) else {
            return text;
        };
        let shown = text[n.clone()].chars().filter(|c| c.is_numeric()).count();
        if shown < 4 || magnitude(d) < 4 {
            return text;
        }
        // More than three digits: whatever is between them groups them, for
        // which the format's symbols have the text.
        let mut out = text[..n.start].to_owned();
        let mut digits = text[n.clone()].split(|c: char| !c.is_numeric());
        out.push_str(digits.next().unwrap_or_default());
        for group in digits.filter(|g| !g.is_empty()) {
            out.push_str(&self.symbols[sym::GROUPING]);
            out.push_str(group);
        }
        // Of a number from 10^18 on, plural rules see the digits below that
        // (see `plurals.rs`): of a round one there are none.
        let word = (shown > 18).then(|| {
            let rules = PluralRules::open(&data.id, 0).ok()?;
            let mut large = Decimal::from(1);
            large.multiply_pow10(20);
            let count = |d| rules.select_decimal(Some(d));
            if count(large) != count(1.into()) {
                return None;
            }
            // That of a single one.
            let mut one = Decimal::from(1);
            one.multiply_pow10(i16c(magnitude(d) + 1) - i16::try_from(shown).ok()?);
            let one = f.format(&one).write_to_string().into_owned();
            number(&one).map(|n| one[n.end..].to_owned())
        });
        match word.flatten() {
            Some(word) => out.push_str(&word),
            None => out.push_str(&text[n.end..]),
        }
        out
    }

    /// `getAffixImpl()`: an affix as text.
    fn affix_text(&self, data: &LocaleData, prefix: bool, negative: bool) -> String {
        let (p, s) = self.affix_patterns(negative);
        let pat = if prefix { p } else { s };
        self.expand(data, &pat, None)
            .into_iter()
            .map(|(c, _)| c)
            .collect()
    }

    /// `DecimalFormat::toPattern()`.
    fn to_pattern(&self) -> String {
        if self.compact.is_some() {
            return "#".to_owned();
        }
        let mut t = self.props.clone();
        let use_currency = self.currency.is_some()
            || self.plural
            || self.cash.is_some()
            || t.currency_as_decimal
            || Affixes::of(&t).has_currency();
        if use_currency {
            t.min_frac = self.m.ex_min_frac;
            t.max_frac = self.m.ex_max_frac;
            t.rounding_increment = self.m.ex_increment;
        }
        numpat::to_pattern(&t)
    }

    fn set_currency(&mut self, data: &LocaleData, iso: &str) -> Result<(), UErrorCode> {
        let u: Vec<char> = iso.chars().collect();
        if u.len() != 3 {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        if !u.iter().all(char::is_ascii_alphabetic) {
            return Err(UErrorCode::INVARIANT_CONVERSION_ERROR);
        }
        let iso = iso.to_ascii_uppercase();
        if self.currency.as_deref() == Some(iso.as_str()) {
            return Ok(());
        }
        self.symbols[sym::INTL_CURRENCY].clone_from(&iso);
        self.symbols[sym::CURRENCY] = numdata::currency_symbol(&data.id, &iso, false);
        self.custom_currency = false;
        self.custom_intl = false;
        self.currency = Some(iso);
        self.touch(data);
        Ok(())
    }
}

/// An affix pattern with its unquoted minus signs made plus signs.
fn plus_for_minus(pattern: &str) -> String {
    let mut quoted = false;
    pattern
        .chars()
        .map(|c| {
            if c == '\'' {
                quoted = !quoted;
            }
            if c == '-' && !quoted {
                '+'
            } else {
                c
            }
        })
        .collect()
}

/// The plural-dependent display name of `iso` for `value` (`¤¤¤`).
fn long_name(data: &LocaleData, iso: &str, value: Option<&Decimal>) -> String {
    let count = value.and_then(|v| {
        let rules = PluralRules::open(&data.id, 0).ok()?;
        // Of the magnitude, whatever the sign.
        Some(rules.select_decimal(Some(v.clone().with_sign(Sign::None))))
    });
    numdata::currency_plural(&data.id, iso, count.unwrap_or("other"))
}

impl NumberFormat {
    /// `unum_open(style, pattern, locale)`.
    pub fn open(
        style: i32,
        pattern: Option<&[u16]>,
        locale: &str,
    ) -> Result<Self, (UErrorCode, ParseError)> {
        let fail = |c: UErrorCode| (c, ParseError::default());
        let data = LocaleData::get(locale);
        let pattern = pattern.map(String::from_utf16_lossy);
        let rbnf = |k: RbnfKind| -> Result<Self, (UErrorCode, ParseError)> {
            let r = Rbnf::open(k, locale).map_err(fail)?;
            Ok(Self {
                data: Arc::clone(&data),
                kind: Kind::Rbnf(Box::new(r), Base::new(UNNECESSARY)),
            })
        };
        // UNUM_NUMBERING_SYSTEM with a `numbers` keyword goes through
        // NumberFormat::createInstance(UNUM_DEFAULT), as the other styles
        // that makeInstance() serves.
        let numbers_keyword =
            crate::uloc::keyword_value(locale.as_bytes(), b"numbers").is_ok_and(|v| !v.is_empty());
        let style = if style == style::NUMBERING_SYSTEM && numbers_keyword {
            style::DECIMAL
        } else {
            style
        };
        let rule_based = matches!(
            style,
            style::SPELLOUT
                | style::ORDINAL
                | style::DURATION
                | style::NUMBERING_SYSTEM
                | style::PATTERN_RULEBASED
        );
        if let (false, Some(e)) = (rule_based, data.error) {
            return Err(fail(e));
        }
        // makeInstance(): an algorithmic numbering system makes a
        // rule-based format.
        let made = matches!(
            style,
            style::DECIMAL
                | style::CURRENCY
                | style::PERCENT
                | style::SCIENTIFIC
                | style::CURRENCY_ISO
                | style::CURRENCY_PLURAL
                | style::CURRENCY_ACCOUNTING
                | style::CASH_CURRENCY
                | style::CURRENCY_STANDARD
        );
        if let (true, Some(a)) = (made, &data.algorithmic) {
            let kind = if a.spellout {
                RbnfKind::Spellout
            } else {
                RbnfKind::NumberingSystem
            };
            let mut r = Rbnf::open(kind, &a.locale).map_err(fail)?;
            r.set_default_ruleset(&a.ruleset).map_err(fail)?;
            return Ok(Self {
                data: Arc::clone(&data),
                kind: Kind::Rbnf(Box::new(r), Base::new(UNNECESSARY)),
            });
        }
        let (pat, ignore) = match style {
            style::SPELLOUT => return rbnf(RbnfKind::Spellout),
            style::ORDINAL => return rbnf(RbnfKind::Ordinal),
            style::DURATION => return rbnf(RbnfKind::Duration),
            style::NUMBERING_SYSTEM => return rbnf(RbnfKind::NumberingSystem),
            style::PATTERN_RULEBASED => {
                let rules = pattern.unwrap_or_default();
                return rbnf(RbnfKind::Rules(rules));
            }
            style::PATTERN_DECIMAL => (pattern.unwrap_or_default(), true),
            style::DECIMAL | style::COMPACT_SHORT | style::COMPACT_LONG => {
                (data.decimal.clone(), true)
            }
            style::PERCENT => (data.percent.clone(), true),
            style::SCIENTIFIC => (data.scientific.clone(), true),
            style::CURRENCY | style::CASH_CURRENCY | style::CURRENCY_STANDARD => {
                (data.currency_pattern.clone(), true)
            }
            style::CURRENCY_ISO => (data.currency_pattern.replace('¤', "¤¤"), true),
            style::CURRENCY_ACCOUNTING => (data.accounting.clone(), true),
            style::CURRENCY_PLURAL => {
                let int_part = data
                    .decimal
                    .split(';')
                    .next()
                    .and_then(|pos| pos.split('.').next())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("#,##0");
                let unit = numdata::currency_unit_pattern(&data.id);
                let number = format!("{int_part}.00");
                (unit.replace("{0}", &number).replace("{1}", "¤¤¤"), true)
            }
            _ => return Err(fail(UErrorCode::UNSUPPORTED_ERROR)),
        };
        let mut df = Df::new(&data);
        df.no_locale = matches!(
            style,
            style::PATTERN_DECIMAL | style::COMPACT_SHORT | style::COMPACT_LONG
        );
        numpat::apply(&pat, &mut df.props, ignore).map_err(|e| fail(e.code))?;
        match style {
            style::CASH_CURRENCY => df.cash = Some(true),
            style::CURRENCY_PLURAL => df.plural = true,
            style::COMPACT_SHORT => df.compact = Some(false),
            style::COMPACT_LONG => df.compact = Some(true),
            _ => {}
        }
        if df.compact.is_some() {
            df.props.min_frac = -1;
            df.props.max_frac = -1;
        }
        df.touch(&data);
        Ok(Self {
            data,
            kind: Kind::Decimal(Box::new(df)),
        })
    }

    /// `unum_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        Ok(self.clone())
    }

    fn format_num(&self, n: Num) -> Result<Vec<u16>, UErrorCode> {
        match &self.kind {
            Kind::Decimal(df) => Ok(df.format(&self.data, n)?.encode_utf16().collect()),
            Kind::Rbnf(r, b) => {
                let v = match n {
                    Num::NaN => f64::NAN,
                    Num::Inf(true) => f64::NEG_INFINITY,
                    Num::Inf(false) => f64::INFINITY,
                    Num::Finite(d) => d.to_string().parse().unwrap_or(0.0),
                };
                Ok(r.format_f64(v, b.max_frac, b.rounding_mode)?
                    .encode_utf16()
                    .collect())
            }
        }
    }

    /// The maximum fraction digits (`getMaximumFractionDigits()`).
    pub(crate) fn max_fraction_digits(&self) -> i32 {
        self.base().max_frac
    }

    /// `format(double)` as a string; "" on error.
    pub(crate) fn format_f64_string(&self, n: f64) -> String {
        self.format_f64(n)
            .map(|v| String::from_utf16_lossy(&v))
            .unwrap_or_default()
    }

    /// `format(int64_t)` as a string; "" on error.
    pub(crate) fn format_i64_string(&self, n: i64) -> String {
        self.format_i64(n)
            .map(|v| String::from_utf16_lossy(&v))
            .unwrap_or_default()
    }

    /// `toPattern()` as a string.
    pub(crate) fn pattern_string(&self) -> String {
        self.to_pattern()
            .map(|v| String::from_utf16_lossy(&v))
            .unwrap_or_default()
    }

    /// `parse(text, result, pos)` from the start of `text`: the value and
    /// how many characters matched.
    pub(crate) fn parse_chars(&self, text: &[char]) -> Option<(f64, usize)> {
        let mut at = 0;
        let chars: Vec<(char, usize)> = text
            .iter()
            .map(|&c| {
                let a = at;
                at += c.len_utf16();
                (c, a)
            })
            .collect();
        let (v, end) = match &self.kind {
            Kind::Decimal(df) => df.parse(&self.data, &chars, 0, false).ok()?,
            Kind::Rbnf(r, b) => {
                let (v, end) = r.parse(&chars, 0, b.lenient).ok()?;
                (ParsedValue::Double(v), end)
            }
        };
        #[allow(clippy::cast_precision_loss)]
        let v = match v.formattable() {
            Parsed::Double(d) => d,
            Parsed::Long(l) => f64::from(l),
            Parsed::Int64(l) => l as f64,
        };
        Some((v, end))
    }

    /// `unum_format()` (int32).
    pub fn format_i32(&self, n: i32) -> Result<Vec<u16>, UErrorCode> {
        self.format_i64(i64::from(n))
    }

    /// `unum_formatInt64()`.
    pub fn format_i64(&self, n: i64) -> Result<Vec<u16>, UErrorCode> {
        if let Kind::Rbnf(r, _) = &self.kind {
            return Ok(r.format_i64(n)?.encode_utf16().collect());
        }
        self.format_num(Num::Finite(Decimal::from(n)))
    }

    /// `unum_formatDouble()`.
    pub fn format_f64(&self, n: f64) -> Result<Vec<u16>, UErrorCode> {
        if let Kind::Rbnf(r, b) = &self.kind {
            return Ok(r
                .format_f64(n, b.max_frac, b.rounding_mode)?
                .encode_utf16()
                .collect());
        }
        self.format_num(num_f64(n))
    }

    /// `unum_formatDoubleCurrency()`: formats with `currency` (an ISO
    /// code) as the formatter's currency.
    pub fn format_currency(&self, n: f64, currency: &[u16]) -> Result<Vec<u16>, UErrorCode> {
        let iso = String::from_utf16_lossy(currency);
        let iso = iso.trim_end_matches('\0');
        match &self.kind {
            Kind::Decimal(df) => {
                let mut df = df.clone();
                df.set_currency(&self.data, iso)?;
                Ok(df.format(&self.data, num_f64(n))?.encode_utf16().collect())
            }
            // `CurrencyUnit` refuses the code, whatever would come of it.
            Kind::Rbnf(..) if matches!(iso.chars().count(), 1 | 2) => {
                Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR)
            }
            Kind::Rbnf(..) => self.format_f64(n),
        }
    }

    fn base(&self) -> &Base {
        match &self.kind {
            Kind::Decimal(df) => &df.base,
            Kind::Rbnf(_, b) => b,
        }
    }

    /// `unum_getAttribute()`; -1 where unsupported.
    pub fn attribute(&self, a: i32) -> i32 {
        let b = self.base();
        match a {
            attr::LENIENT_PARSE => return i32::from(b.lenient),
            attr::MAX_INTEGER_DIGITS => return b.max_int,
            attr::MIN_INTEGER_DIGITS | attr::INTEGER_DIGITS => return b.min_int,
            attr::MAX_FRACTION_DIGITS => return b.max_frac,
            attr::MIN_FRACTION_DIGITS | attr::FRACTION_DIGITS => return b.min_frac,
            _ => {}
        }
        let Kind::Decimal(df) = &self.kind else {
            return if a == attr::ROUNDING_MODE {
                b.rounding_mode
            } else {
                -1
            };
        };
        let p = &df.props;
        match a {
            attr::ROUNDING_MODE => df.m.ex_mode,
            attr::PARSE_INT_ONLY => i32::from(p.parse_int_only),
            attr::GROUPING_USED => i32::from(p.grouping_used),
            attr::DECIMAL_ALWAYS_SHOWN => i32::from(p.decimal_always_shown),
            attr::MULTIPLIER => {
                if p.multiplier != 1 {
                    p.multiplier
                } else if p.magnitude_multiplier != 0 {
                    10i32.saturating_pow(p.magnitude_multiplier.unsigned_abs())
                } else {
                    1
                }
            }
            attr::SCALE => df.multiplier_scale,
            attr::GROUPING_SIZE => p.grouping_size.max(0),
            attr::FORMAT_WIDTH => p.format_width,
            attr::PADDING_POSITION => p.pad_position.unwrap_or(numpat::pad::BEFORE_PREFIX),
            attr::SECONDARY_GROUPING_SIZE => p.secondary_grouping_size.max(0),
            attr::SIGNIFICANT_DIGITS_USED => i32::from(p.min_sig != -1 || p.max_sig != -1),
            attr::MIN_SIGNIFICANT_DIGITS => df.m.ex_min_sig,
            attr::MAX_SIGNIFICANT_DIGITS => df.m.ex_max_sig,
            attr::MINIMUM_GROUPING_DIGITS => df.min_grouping,
            attr::CURRENCY_USAGE => i32::from(df.cash == Some(true)),
            attr::PARSE_NO_EXPONENT => i32::from(df.parse_no_exponent),
            attr::PARSE_DECIMAL_MARK_REQUIRED => i32::from(df.parse_decimal_required),
            attr::PARSE_CASE_SENSITIVE => i32::from(df.parse_case_sensitive),
            attr::SIGN_ALWAYS_SHOWN => i32::from(df.sign_always),
            attr::FORMAT_FAIL_IF_MORE_THAN_MAX_DIGITS => i32::from(df.fail_if_more),
            _ => -1,
        }
    }

    /// `unum_setAttribute()`.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)]
    pub fn set_attribute(&mut self, a: i32, v: i32) {
        let data = Arc::clone(&self.data);
        let df = match &mut self.kind {
            Kind::Rbnf(_, b) => {
                match a {
                    attr::LENIENT_PARSE => b.lenient = v != 0,
                    attr::MAX_INTEGER_DIGITS => b.set_max_int(v),
                    attr::MIN_INTEGER_DIGITS => b.set_min_int(v),
                    attr::INTEGER_DIGITS => {
                        b.set_min_int(v);
                        b.set_max_int(v);
                    }
                    attr::MAX_FRACTION_DIGITS => b.set_max_frac(v),
                    attr::MIN_FRACTION_DIGITS => b.set_min_frac(v),
                    attr::FRACTION_DIGITS => {
                        b.set_min_frac(v);
                        b.set_max_frac(v);
                    }
                    attr::ROUNDING_MODE => b.rounding_mode = v,
                    _ => {}
                }
                return;
            }
            Kind::Decimal(df) => df,
        };
        let p = &mut df.props;
        match a {
            attr::LENIENT_PARSE => {
                df.base.lenient = v != 0;
                p.lenient = v != 0;
            }
            attr::PARSE_INT_ONLY => p.parse_int_only = v != 0,
            attr::GROUPING_USED => p.grouping_used = v != 0,
            attr::DECIMAL_ALWAYS_SHOWN => p.decimal_always_shown = v != 0,
            attr::MAX_INTEGER_DIGITS => {
                if p.min_int >= 0 && p.min_int > v {
                    p.min_int = v;
                }
                p.max_int = v;
            }
            attr::MIN_INTEGER_DIGITS => {
                if p.max_int >= 0 && p.max_int < v {
                    p.max_int = v;
                }
                p.min_int = v;
            }
            attr::INTEGER_DIGITS => {
                if p.max_int >= 0 && p.max_int < v {
                    p.max_int = v;
                }
                p.min_int = v;
                df.touch(&data);
                let p = &mut df.props;
                if p.min_int >= 0 && p.min_int > v {
                    p.min_int = v;
                }
                p.max_int = v;
            }
            attr::MAX_FRACTION_DIGITS => {
                let v = v.min(MAX_INT_FRAC_SIG);
                if p.min_frac >= 0 && p.min_frac > v {
                    p.min_frac = v;
                }
                p.max_frac = v;
            }
            attr::MIN_FRACTION_DIGITS => {
                if p.max_frac >= 0 && p.max_frac < v {
                    p.max_frac = v;
                }
                p.min_frac = v;
            }
            attr::FRACTION_DIGITS => {
                if p.max_frac >= 0 && p.max_frac < v {
                    p.max_frac = v;
                }
                p.min_frac = v;
                let w = v.min(MAX_INT_FRAC_SIG);
                if p.min_frac >= 0 && p.min_frac > w {
                    p.min_frac = w;
                }
                p.max_frac = w;
            }
            attr::SIGNIFICANT_DIGITS_USED => {
                let used = p.min_sig != -1 || p.max_sig != -1;
                if (v != 0) == used {
                    return;
                }
                if v != 0 {
                    p.min_sig = 1;
                    p.max_sig = 6;
                } else {
                    p.min_sig = -1;
                    p.max_sig = -1;
                }
            }
            attr::MAX_SIGNIFICANT_DIGITS => {
                if p.min_sig >= 0 && p.min_sig > v {
                    p.min_sig = v;
                }
                p.max_sig = v;
            }
            attr::MIN_SIGNIFICANT_DIGITS => {
                if p.max_sig >= 0 && p.max_sig < v {
                    p.max_sig = v;
                }
                p.min_sig = v;
            }
            attr::MULTIPLIER => {
                let m = if v == 0 { 1 } else { v };
                let mut delta = 0;
                let mut value = m;
                while value != 1 {
                    delta += 1;
                    let t = value / 10;
                    if t * 10 != value {
                        delta = -1;
                        break;
                    }
                    value = t;
                }
                if delta == -1 {
                    p.magnitude_multiplier = 0;
                    p.multiplier = m;
                } else {
                    p.magnitude_multiplier = delta;
                    p.multiplier = 1;
                }
            }
            attr::SCALE => df.multiplier_scale = v,
            attr::GROUPING_SIZE => p.grouping_size = v,
            attr::ROUNDING_MODE => p.rounding_mode = Some(v),
            attr::FORMAT_WIDTH => p.format_width = v,
            attr::PADDING_POSITION => p.pad_position = Some(v),
            attr::SECONDARY_GROUPING_SIZE => p.secondary_grouping_size = v,
            attr::MINIMUM_GROUPING_DIGITS => df.min_grouping = v,
            attr::CURRENCY_USAGE => df.cash = Some(v == 1),
            attr::PARSE_ALL_INPUT => {}
            attr::PARSE_NO_EXPONENT => df.parse_no_exponent = v != 0,
            attr::PARSE_DECIMAL_MARK_REQUIRED => df.parse_decimal_required = v != 0,
            attr::PARSE_CASE_SENSITIVE => df.parse_case_sensitive = v != 0,
            attr::SIGN_ALWAYS_SHOWN => df.sign_always = v != 0,
            attr::FORMAT_FAIL_IF_MORE_THAN_MAX_DIGITS => df.fail_if_more = v != 0,
            _ => return,
        }
        df.touch(&data);
    }

    /// `unum_getDoubleAttribute()`.
    pub fn double_attribute(&self, a: i32) -> f64 {
        match &self.kind {
            Kind::Decimal(df) if a == attr::ROUNDING_INCREMENT => df.m.ex_increment,
            _ => -1.0,
        }
    }

    /// `unum_setDoubleAttribute()`.
    pub fn set_double_attribute(&mut self, a: i32, v: f64) {
        let data = Arc::clone(&self.data);
        if let Kind::Decimal(df) = &mut self.kind {
            if a == attr::ROUNDING_INCREMENT {
                df.props.rounding_increment = v;
                df.touch(&data);
            }
        }
    }

    /// `unum_getTextAttribute()`.
    pub fn text_attribute(&self, a: i32) -> Result<Vec<u16>, UErrorCode> {
        let s = match &self.kind {
            Kind::Decimal(df) => match a {
                text::POSITIVE_PREFIX => df.affix_text(&self.data, true, false),
                text::POSITIVE_SUFFIX => df.affix_text(&self.data, false, false),
                text::NEGATIVE_PREFIX => df.affix_text(&self.data, true, true),
                text::NEGATIVE_SUFFIX => df.affix_text(&self.data, false, true),
                text::PADDING_CHARACTER => {
                    df.props.pad_string.clone().unwrap_or_else(|| " ".into())
                }
                text::CURRENCY_CODE => df.m.currency.clone(),
                _ => return Err(UErrorCode::UNSUPPORTED_ERROR),
            },
            Kind::Rbnf(r, _) => match a {
                text::DEFAULT_RULESET => r.default_ruleset(),
                text::PUBLIC_RULESETS => r.public_rulesets(),
                _ => return Err(UErrorCode::UNSUPPORTED_ERROR),
            },
        };
        Ok(s.encode_utf16().collect())
    }

    /// `unum_setTextAttribute()`.
    pub fn set_text_attribute(&mut self, a: i32, v: &[u16]) -> Result<(), UErrorCode> {
        let s = String::from_utf16_lossy(v);
        let data = Arc::clone(&self.data);
        match &mut self.kind {
            Kind::Decimal(df) => {
                let p = &mut df.props;
                match a {
                    text::POSITIVE_PREFIX => p.pos_prefix = Some(s),
                    text::POSITIVE_SUFFIX => p.pos_suffix = Some(s),
                    text::NEGATIVE_PREFIX => p.neg_prefix = Some(s),
                    text::NEGATIVE_SUFFIX => p.neg_suffix = Some(s),
                    text::PADDING_CHARACTER => {
                        p.pad_string = s.chars().next().map(String::from);
                    }
                    text::CURRENCY_CODE => return df.set_currency(&data, &s),
                    _ => return Err(UErrorCode::UNSUPPORTED_ERROR),
                }
                df.touch(&data);
                Ok(())
            }
            Kind::Rbnf(r, _) => {
                if a == text::DEFAULT_RULESET {
                    r.set_default_ruleset(&s)
                } else {
                    Err(UErrorCode::UNSUPPORTED_ERROR)
                }
            }
        }
    }

    /// `unum_getSymbol()`.
    pub fn symbol(&self, s: i32) -> Result<Vec<u16>, UErrorCode> {
        let Kind::Decimal(df) = &self.kind else {
            return Err(UErrorCode::UNSUPPORTED_ERROR);
        };
        let i = usize::try_from(s).map_err(|_| UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        let v = df
            .symbols
            .get(i)
            .ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        Ok(v.encode_utf16().collect())
    }

    /// `unum_setSymbol()` (`DecimalFormatSymbols::setSymbol()`, digits
    /// propagated from a Unicode zero digit).
    pub fn set_symbol(&mut self, s: i32, v: &[u16]) -> Result<(), UErrorCode> {
        let data = Arc::clone(&self.data);
        let Kind::Decimal(df) = &mut self.kind else {
            return Err(UErrorCode::UNSUPPORTED_ERROR);
        };
        let i = usize::try_from(s).map_err(|_| UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        if i >= sym::COUNT {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let value = String::from_utf16_lossy(v);
        if i == sym::CURRENCY {
            df.custom_currency = true;
        } else if i == sym::INTL_CURRENCY {
            df.custom_intl = true;
        }
        if i == sym::ZERO_DIGIT {
            let mut cs = value.chars();
            if let (Some(z), None) = (cs.next(), cs.next()) {
                if crate::uprops::char_digit_value(u32::from(z)) == 0 {
                    for k in 1..=9u32 {
                        if let Some(c) = char::from_u32(u32::from(z) + k) {
                            df.symbols[sym::ONE_DIGIT + k as usize - 1] = c.to_string();
                        }
                    }
                }
            }
        }
        df.symbols[i] = value;
        df.touch(&data);
        Ok(())
    }

    /// `unum_toPattern()`.
    pub fn to_pattern(&self) -> Result<Vec<u16>, UErrorCode> {
        let s = match &self.kind {
            Kind::Decimal(df) => df.to_pattern(),
            Kind::Rbnf(r, _) => r.rules(),
        };
        Ok(s.encode_utf16().collect())
    }

    /// `unum_applyPattern()`.
    pub fn apply_pattern(&mut self, p: &[u16]) -> Result<(), (UErrorCode, ParseError)> {
        let data = Arc::clone(&self.data);
        let Kind::Decimal(df) = &mut self.kind else {
            return Err((UErrorCode::UNSUPPORTED_ERROR, ParseError::default()));
        };
        let pattern = String::from_utf16_lossy(p);
        numpat::apply(&pattern, &mut df.props, false)
            .map_err(|e| (e.code, ParseError::default()))?;
        df.touch(&data);
        Ok(())
    }

    /// `unum_getLocaleByType()`: the installed locale the data came from
    /// (`ULOC_ACTUAL_LOCALE`, `ULOC_VALID_LOCALE`).
    pub fn locale_by_type(&self, ty: i32) -> Result<String, UErrorCode> {
        match (ty, &self.kind) {
            (0 | 1, Kind::Rbnf(r, _)) => Ok(r.valid_locale().to_owned()),
            // `new DecimalFormat` and `new CompactDecimalFormat` are told none.
            (0 | 1, Kind::Decimal(df)) if df.no_locale => Ok(String::new()),
            (0 | 1, _) => Ok(self.data.valid.clone()),
            _ => Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        }
    }

    // ---- parsing ----

    /// `unum_parseToUFormattable()`.
    pub fn parse_formattable(&self, text: &[u16], pos: &mut i32) -> Result<Parsed, UErrorCode> {
        let chars = utf16_chars(text);
        if matches!(self.kind, Kind::Decimal(_))
            && usize::try_from(*pos).map_or(true, |pos| pos > text.len())
        {
            // `DecimalFormat::parse()` leaves the result as it was made.
            return Ok(Parsed::Long(0));
        }
        let start = utf16_to_char_index(&chars, *pos)?;
        let (value, end) = match &self.kind {
            Kind::Decimal(df) => df.parse(&self.data, &chars, start, false)?,
            Kind::Rbnf(r, b) => {
                let (v, end) = r.parse(&chars, start, b.lenient)?;
                *pos = char_index_to_utf16(&chars, end);
                // `RuleBasedNumberFormat::parse()`: an integral double in
                // int32 range is a long.
                #[allow(clippy::cast_possible_truncation, clippy::float_cmp)]
                return Ok(
                    if !v.is_nan()
                        && v == v.trunc()
                        && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v)
                    {
                        Parsed::Long(v as i32)
                    } else {
                        Parsed::Double(v)
                    },
                );
            }
        };
        *pos = char_index_to_utf16(&chars, end);
        Ok(value.formattable())
    }

    /// `unum_parse()` (int32).
    pub fn parse_i32(&self, text: &[u16], pos: &mut i32) -> Result<i32, UErrorCode> {
        let mut p = *pos;
        let v = self.parse_formattable(text, &mut p)?;
        let r = match v {
            Parsed::Long(l) => l,
            Parsed::Int64(l) => i32::try_from(l).map_err(|_| UErrorCode::INVALID_FORMAT_ERROR)?,
            Parsed::Double(d) => {
                if d.is_nan() {
                    0
                } else if d > f64::from(i32::MAX) || d < f64::from(i32::MIN) {
                    return Err(UErrorCode::INVALID_FORMAT_ERROR);
                } else {
                    #[allow(clippy::cast_possible_truncation)]
                    {
                        d as i32
                    }
                }
            }
        };
        *pos = p;
        Ok(r)
    }

    /// `unum_parseInt64()`.
    pub fn parse_i64(&self, text: &[u16], pos: &mut i32) -> Result<i64, UErrorCode> {
        let mut p = *pos;
        let v = self.parse_formattable(text, &mut p)?;
        let r = match v {
            Parsed::Long(l) => i64::from(l),
            Parsed::Int64(l) => l,
            Parsed::Double(d) => {
                #[allow(clippy::cast_precision_loss)]
                if d.is_nan() {
                    0
                } else if d > i64::MAX as f64
                    || d < i64::MIN as f64
                    || (d == i64::MAX as f64 && matches!(self.kind, Kind::Decimal(_)))
                {
                    return Err(UErrorCode::INVALID_FORMAT_ERROR);
                } else {
                    // (2^63 of a rule-based format, which has no decimals to
                    // look at, passes, and comes to the least one in C.)
                    crate::numfmt::c_double_to_i64(d)
                }
            }
        };
        *pos = p;
        Ok(r)
    }

    /// `unum_parseDouble()`.
    pub fn parse_f64(&self, text: &[u16], pos: &mut i32) -> Result<f64, UErrorCode> {
        let mut p = *pos;
        let v = self.parse_formattable(text, &mut p)?;
        *pos = p;
        #[allow(clippy::cast_precision_loss)]
        Ok(match v {
            Parsed::Double(d) => d,
            Parsed::Long(l) => f64::from(l),
            Parsed::Int64(l) => l as f64,
        })
    }

    /// `unum_parseDoubleCurrency()` → `(value, ISO code)`.
    pub fn parse_currency(
        &self,
        text: &[u16],
        pos: &mut i32,
    ) -> Result<(f64, Vec<u16>), UErrorCode> {
        let Kind::Decimal(df) = &self.kind else {
            return Err(UErrorCode::PARSE_ERROR);
        };
        let chars = utf16_chars(text);
        let start = utf16_to_char_index(&chars, *pos)?;
        let (v, end, iso) = df.parse_with_currency(&self.data, &chars, start)?;
        *pos = char_index_to_utf16(&chars, end);
        #[allow(clippy::cast_precision_loss)]
        let d = match v.formattable() {
            Parsed::Double(d) => d,
            Parsed::Long(l) => f64::from(l),
            Parsed::Int64(l) => l as f64,
        };
        Ok((d, iso.encode_utf16().collect()))
    }
}

fn utf16_chars(text: &[u16]) -> Vec<(char, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    for c in char::decode_utf16(text.iter().copied()) {
        let c = c.unwrap_or('\u{fffd}');
        out.push((c, at));
        at += c.len_utf16();
    }
    out
}

fn utf16_to_char_index(chars: &[(char, usize)], pos: i32) -> Result<usize, UErrorCode> {
    let p = usize::try_from(pos).map_err(|_| UErrorCode::PARSE_ERROR)?;
    if p == chars.last().map_or(0, |&(c, a)| a + c.len_utf16()) {
        return Ok(chars.len());
    }
    chars
        .iter()
        .position(|&(_, a)| a >= p)
        .ok_or(UErrorCode::PARSE_ERROR)
}

fn char_index_to_utf16(chars: &[(char, usize)], i: usize) -> i32 {
    let at = chars.get(i).map_or_else(
        || chars.last().map_or(0, |&(c, a)| a + c.len_utf16()),
        |&(_, a)| a,
    );
    i32::try_from(at).unwrap_or(i32::MAX)
}

/// A parsed value before it becomes a `Formattable`.
#[derive(Debug, Clone)]
enum ParsedValue {
    Decimal(Decimal),
    Double(f64),
}

impl ParsedValue {
    /// `Formattable::adoptDecimalQuantity()`: an integer that fits is a
    /// long or an int64, anything else a double.
    fn formattable(&self) -> Parsed {
        match self {
            Self::Double(d) => Parsed::Double(*d),
            Self::Decimal(d) => {
                let s = d.to_string();
                let negzero = d.sign == Sign::Negative && d.absolute.is_zero();
                if !negzero && !s.contains('.') {
                    if let Ok(i) = i64::from_str(&s) {
                        return i32::try_from(i).map_or(Parsed::Int64(i), Parsed::Long);
                    }
                }
                let v: f64 = s.parse().unwrap_or(0.0);
                Parsed::Double(if negzero { -0.0 } else { v })
            }
        }
    }
}

/// What a parse has found so far (`ParsedNumber`).
#[derive(Debug, Clone, Default)]
struct Found {
    number: Option<ParsedValue>,
    exponent: Option<i32>,
    negative: bool,
    has_decimal: bool,
    currency: Option<String>,
    /// Whether a currency may be another than the format's.
    any_currency: bool,
    /// The end of what counted (`charEnd`).
    end: usize,
}

impl Found {
    fn seen_number(&self) -> bool {
        self.number.is_some()
    }
}

/// The characters that stand for a symbol (`static_unicode_sets.cpp`; root's
/// `parse` data).
mod unisets {
    pub const COMMA: &str = ",，﹐︐⹁،٫、﹑､︑";
    pub const STRICT_COMMA: &str = ",，﹐︐⹁٫";
    pub const PERIOD: &str = ".．․﹒。｡︒";
    pub const STRICT_PERIOD: &str = ".．․﹒｡";
    pub const MINUS: &str = "-－﹣‐‑‒–−⁻₋➖";
    pub const PLUS: &str = "+＋﬩﹢⁺₊➕";
    pub const PERCENT: &str = "%％﹪٪";
    pub const PERMILLE: &str = "‰؉";
    /// `OTHER_GROUPING_SEPARATORS`, the apostrophes among them.
    pub const OTHER_GROUPING: &str = "٬‘'＇’՚᾽᾿ʼ \u{a0}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\
        \u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{202f}\u{205f}\u{3000}";
}

impl Df {
    fn digit_value(&self, c: char) -> Option<u8> {
        for n in 0..10u8 {
            let d = self.digit(n);
            let mut it = d.chars();
            if it.next() == Some(c) && it.next().is_none() {
                return Some(n);
            }
        }
        let v = crate::uprops::char_digit_value(u32::from(c));
        u8::try_from(v).ok().filter(|&v| v < 10 && is_nd(c))
    }

    /// `StringSegment::startsWith()`: where `s` ends, if it is at `at`.
    fn matches_at(chars: &[(char, usize)], at: usize, s: &str, fold: bool) -> Option<usize> {
        let mut i = at;
        for c in s.chars() {
            let &(t, _) = chars.get(i)?;
            let same = t == c || (fold && t.to_lowercase().eq(c.to_lowercase()));
            if !same {
                return None;
            }
            i += 1;
        }
        (i > at).then_some(i)
    }

    /// `SymbolMatcher::match()`: `symbol`, or any character of `set`.
    fn symbol_at(
        chars: &[(char, usize)],
        at: usize,
        symbol: &str,
        set: &str,
        fold: bool,
    ) -> Option<usize> {
        Self::matches_at(chars, at, symbol, fold).or_else(|| {
            let &(c, _) = chars.get(at)?;
            set.contains(c).then_some(at + 1)
        })
    }

    fn minus_at(&self, chars: &[(char, usize)], at: usize, fold: bool) -> Option<usize> {
        Self::symbol_at(chars, at, &self.symbols[sym::MINUS], unisets::MINUS, fold)
    }

    fn plus_at(&self, chars: &[(char, usize)], at: usize, fold: bool) -> Option<usize> {
        Self::symbol_at(chars, at, &self.symbols[sym::PLUS], unisets::PLUS, fold)
    }

    /// Skips what a matcher ignores (`IgnorablesMatcher`).
    fn skip_ignorables(&self, chars: &[(char, usize)], mut at: usize) -> usize {
        while chars.get(at).is_some_and(|&(c, _)| self.is_ignorable(c)) {
            at += 1;
        }
        at
    }

    /// `STRICT_IGNORABLES` or, for a lenient format, `DEFAULT_IGNORABLES`.
    fn is_ignorable(&self, c: char) -> bool {
        is_bidi_control(c)
            || (self.base.lenient
                && (c == '\t'
                    || (c.is_whitespace() && !c.is_control())
                    || matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')))
    }

    /// `AffixPatternMatcher::match()`: the affix pattern `pattern` at `at`.
    /// Signs and currencies it finds go to `found`.
    fn affix_at(
        &self,
        data: &LocaleData,
        chars: &[(char, usize)],
        at: usize,
        pattern: &str,
        found: &mut Found,
    ) -> Option<usize> {
        let fold = !self.parse_case_sensitive;
        let mut new = found.clone();
        let mut i = at;
        for t in numpat::tokens(pattern) {
            if self.base.lenient {
                i = self.skip_ignorables(chars, i);
            }
            let symbol = |n: usize, set| Self::symbol_at(chars, i, &self.symbols[n], set, fold);
            i = match t {
                Token::Literal(c) if self.base.lenient && self.is_ignorable(c) => i,
                Token::Literal(c) => Self::matches_at(chars, i, c.encode_utf8(&mut [0; 4]), fold)?,
                Token::Minus => {
                    new.negative = true;
                    self.minus_at(chars, i, fold)?
                }
                Token::Plus => self.plus_at(chars, i, fold)?,
                Token::Percent => symbol(sym::PERCENT, unisets::PERCENT)?,
                Token::PerMille => symbol(sym::PERMILL, unisets::PERMILLE)?,
                Token::Currency(_) => self.currency_at(data, chars, i, &mut new)?,
            };
        }
        *found = new;
        (i > at).then_some(i)
    }

    /// `CombinedCurrencyMatcher::match()`: a currency at `at`, with the space
    /// that is put between it and the number.
    fn currency_at(
        &self,
        data: &LocaleData,
        chars: &[(char, usize)],
        at: usize,
        found: &mut Found,
    ) -> Option<usize> {
        if found.currency.is_some() {
            return None;
        }
        let space = |i: usize| i + usize::from(chars.get(i).is_some_and(|&(c, _)| c == NBSP));
        let from = if found.seen_number() { space(at) } else { at };
        let (end, iso) = self.match_currency(data, chars, from, found.any_currency)?;
        found.currency = Some(iso);
        found.end = end;
        Some(if found.seen_number() { end } else { space(end) })
    }

    /// `DecimalMatcher::validateGroup()`: whether a group of `count` digits
    /// may stand after a separator of kind `separator` (-1: none before, 0:
    /// the first group, 1: grouping, 2: decimal).
    fn group_is_valid(&self, separator: i32, count: i32, primary: bool) -> bool {
        let (g1, g2) = (self.m.g1, self.m.g2);
        if self.base.lenient {
            return separator != 1 || count != 1;
        }
        match (separator, primary) {
            (0, false) => count != 0 && count <= g2,
            (1, true) => count == g1,
            (1, false) => count == g2,
            _ => true,
        }
    }

    /// `DecimalMatcher::match()`: the digits at `at` with their separators.
    fn decimal_at(
        &self,
        chars: &[(char, usize)],
        at: usize,
        money: bool,
        found: &mut Found,
    ) -> Option<usize> {
        let fold = !self.parse_case_sensitive;
        let strict = !self.base.lenient;
        let (grouping, decimal) = if money {
            (sym::MONETARY_GROUPING, sym::MONETARY_SEPARATOR)
        } else {
            (sym::GROUPING, sym::DECIMAL)
        };
        let (grouping, decimal) = (&self.symbols[grouping], &self.symbols[decimal]);
        let [commas, periods] = if strict {
            [unisets::STRICT_COMMA, unisets::STRICT_PERIOD]
        } else {
            [unisets::COMMA, unisets::PERIOD]
        };
        let is_single = |set: &str| {
            let mut c = decimal.chars();
            c.next().is_some_and(|c| set.contains(c)) && c.next().is_none()
        };
        let decimals = if is_single(commas) {
            commas
        } else if is_single(periods) {
            periods
        } else {
            decimal.get(..decimal.chars().next().map_or(0, char::len_utf8))?
        };
        let groups = |c: char| {
            commas.contains(c) || periods.contains(c) || unisets::OTHER_GROUPING.contains(c)
        };
        let no_groups = self.m.g1 <= 0;
        let mut digits: Option<String> = Some(String::new());
        let mut fraction = 0usize;
        // The separators as they were written first.
        let (mut group_text, mut decimal_text): (Option<String>, Option<String>) = (None, None);
        // Offset, kind of the separator before, and digits of the group that
        // is read and of the one before it.
        let (mut offset, mut kind, mut count) = (at, 0, 0);
        let (mut last_offset, mut last_kind, mut last_count) = (at, -1, -1);
        let mut i = at;
        while let Some(&(c, _)) = chars.get(i) {
            if let Some(v) = self.digit_value(c) {
                if let Some(d) = &mut digits {
                    d.push(char::from(b'0' + v));
                }
                count += 1;
                fraction += usize::from(decimal_text.is_some());
                i += 1;
                continue;
            }
            let (mut is_decimal, mut is_group) = (false, false);
            if decimal_text.is_none() && Self::matches_at(chars, i, decimal, fold).is_some() {
                is_decimal = true;
                decimal_text = Some(decimal.clone());
            }
            if let Some(g) = &group_text {
                is_group = Self::matches_at(chars, i, g, fold).is_some();
            } else if !no_groups
                && decimal_text.is_none()
                && Self::matches_at(chars, i, grouping, fold).is_some()
            {
                is_group = true;
                group_text = Some(grouping.clone());
            }
            if !is_group && decimal_text.is_none() && decimals.contains(c) {
                is_decimal = true;
                decimal_text = Some(c.to_string());
            }
            if !no_groups && group_text.is_none() && decimal_text.is_none() && groups(c) {
                is_group = true;
                group_text = Some(c.to_string());
            }
            if !(is_decimal || is_group)
                || (is_decimal && self.props.parse_int_only)
                || (kind == 2 && is_group)
            {
                break;
            }
            let before_is_valid = self.group_is_valid(last_kind, last_count, false);
            let is_valid = self.group_is_valid(kind, count, true);
            if !before_is_valid || (is_decimal && !is_valid) {
                if !(is_group && count == 0) && strict {
                    digits = None;
                }
                break;
            } else if strict && count == 0 && kind == 1 {
                break;
            }
            last_offset = offset;
            last_count = count;
            last_kind = if is_decimal { -1 } else { kind };
            if count != 0 {
                offset = i;
            }
            (kind, count) = (if is_group { 1 } else { 2 }, 0);
            let text = if is_group { &group_text } else { &decimal_text };
            i += text.as_ref().map_or(1, |t| t.chars().count());
        }
        // A separator at the end is not part of the number.
        if kind != 2 && count == 0 {
            i = offset;
            (offset, kind, count) = (last_offset, last_kind, last_count);
            (last_offset, last_kind, last_count) = (at, 0, 1);
        }
        let before_is_valid = self.group_is_valid(last_kind, last_count, false);
        let is_valid = self.group_is_valid(kind, count, true);
        if strict {
            if kind != 2 && !(before_is_valid && is_valid) {
                digits = None;
            }
        } else {
            let mut extra = 0;
            if !before_is_valid {
                i = last_offset;
                extra = last_count + count;
            } else if !is_valid && (last_kind != 0 || last_count != 0) {
                i = offset;
                extra = count;
            }
            if let Some(d) = &mut digits {
                d.truncate(d.len() - usize::try_from(extra).unwrap_or(0).min(d.len()));
            }
        }
        let mut digits = digits.filter(|d| !d.is_empty())?;
        if fraction > 0 && fraction <= digits.len() {
            digits.insert(digits.len() - fraction, '.');
        }
        if digits.starts_with('.') {
            digits.insert(0, '0');
        }
        found.number = Some(ParsedValue::Decimal(Decimal::from_str(&digits).ok()?));
        found.has_decimal = decimal_text.is_some();
        found.end = i;
        Some(i)
    }

    /// `ScientificMatcher::match()`: the exponent at `at`.
    fn exponent_at(&self, chars: &[(char, usize)], at: usize, found: &mut Found) -> Option<usize> {
        let fold = !self.parse_case_sensitive;
        let i = Self::matches_at(chars, at, &self.symbols[sym::EXPONENTIAL], fold)?;
        let i = self.skip_ignorables(chars, i);
        let (i, sign) = if let Some(i) = self.minus_at(chars, i, fold) {
            (i, -1)
        } else {
            (self.plus_at(chars, i, fold).unwrap_or(i), 1)
        };
        let i = self.skip_ignorables(chars, i);
        let digit = |i: usize| chars.get(i).and_then(|&(c, _)| self.digit_value(c));
        let digits: String = (i..)
            .map_while(digit)
            .map(|v| char::from(b'0' + v))
            .collect();
        if digits.is_empty() {
            return None;
        }
        found.exponent = Some(sign * digits.parse::<i32>().unwrap_or(i32::MAX / 2));
        found.end = i + digits.len();
        Some(found.end)
    }

    /// `NumberParserImpl::parse()`, greedily, with the matchers of
    /// `createParserFromProperties()`; `any_currency` for `parseCurrency()`.
    fn parse_inner(
        &self,
        data: &LocaleData,
        chars: &[(char, usize)],
        start: usize,
        any_currency: bool,
    ) -> Result<(ParsedValue, usize, Option<String>), UErrorCode> {
        let fold = !self.parse_case_sensitive;
        let a = &self.m.affixes;
        let money = any_currency || self.m.use_currency;
        let (plus, plain);
        let positive = if self.sign_always {
            plus = self.affix_patterns(false);
            [plus.0.as_str(), plus.1.as_str()]
        } else {
            plain = (&a.pos_prefix, &a.pos_suffix);
            [plain.0.as_str(), plain.1.as_str()]
        };
        // The pairs of prefix and suffix, longer ones first.
        let mut affixes = vec![(positive, false)];
        let negative = [a.neg_prefix.as_str(), a.neg_suffix.as_str()];
        if negative != positive {
            affixes.push((negative, true));
        }
        if self.base.lenient {
            for ([prefix, suffix], neg) in affixes.clone() {
                if !prefix.is_empty() && !suffix.is_empty() {
                    if !neg || prefix != positive[0] {
                        affixes.push(([prefix, ""], neg));
                    }
                    if !neg || suffix != positive[1] {
                        affixes.push((["", suffix], neg));
                    }
                }
            }
        }
        let len = |s: &str| s.encode_utf16().count();
        affixes.sort_by_key(|([p, s], _)| std::cmp::Reverse((len(p), len(s))));
        let mut found = Found {
            any_currency,
            ..Found::default()
        };
        // The prefix and suffix patterns that were found.
        let (mut prefix, mut suffix): (Option<&str>, Option<&str>) = (None, None);
        let is = |want: &str, got: Option<&str>| want == got.unwrap_or_default();
        let mut i = start;
        while i < chars.len() {
            let seen = found.seen_number();
            let affix = affixes.iter().find_map(|&([p, s], _)| {
                let (pattern, free) = if seen {
                    (s, suffix.is_none() && is(p, prefix))
                } else {
                    (p, prefix.is_none())
                };
                let mut new = found.clone();
                let end = (free && !pattern.is_empty())
                    .then(|| self.affix_at(data, chars, i, pattern, &mut new))??;
                new.end = new.end.max(end);
                Some((pattern, end, new))
            });
            if let Some((pattern, end, new)) = affix {
                *(if seen { &mut suffix } else { &mut prefix }) = Some(pattern);
                (found, i) = (new, end);
                continue;
            }
            let symbol = |n: usize, set| Self::symbol_at(chars, i, &self.symbols[n], set, fold);
            let next = if let Some(end) = money
                .then(|| self.currency_at(data, chars, i, &mut found))
                .flatten()
            {
                end
            } else if let Some(end) = (self.base.lenient && !seen)
                .then(|| self.plus_at(chars, i, fold))
                .flatten()
            {
                found.end = end;
                end
            } else if let Some(end) = (self.base.lenient && !seen)
                .then(|| self.minus_at(chars, i, fold))
                .flatten()
            {
                (found.negative, found.end) = (true, end);
                end
            } else if let Some(end) = (!seen).then(|| symbol(sym::NAN, "")).flatten() {
                (found.number, found.end) = (Some(ParsedValue::Double(f64::NAN)), end);
                end
            } else if let Some(end) = (!seen).then(|| symbol(sym::INFINITY, "∞")).flatten() {
                (found.number, found.end) = (Some(ParsedValue::Double(f64::INFINITY)), end);
                end
            } else if self.is_ignorable(chars[i].0)
                || self.m.pad.is_some_and(|(pad, ..)| pad == chars[i].0)
            {
                i + 1
            } else if let Some(end) = (!seen)
                .then(|| self.decimal_at(chars, i, money, &mut found))
                .flatten()
            {
                end
            } else if let Some(end) = (seen
                && found.exponent.is_none()
                && (!self.parse_no_exponent || self.props.min_exp > 0))
                .then(|| self.exponent_at(chars, i, &mut found))
                .flatten()
            {
                end
            } else {
                break;
            };
            i = next;
        }
        let pair = affixes
            .iter()
            .find(|([p, s], _)| is(p, prefix) && is(s, suffix));
        let fails = (!self.base.lenient && pair.is_none())
            || (any_currency && found.currency.is_none())
            || (self.parse_decimal_required
                && found.has_decimal
                    != (self.props.decimal_always_shown || self.props.max_frac != 0));
        let (Some(mut value), false) = (found.number, fails) else {
            return Err(UErrorCode::PARSE_ERROR);
        };
        let negative = found.negative || pair.is_some_and(|&(_, neg)| neg);
        // Undo the multiplier.
        let p = &self.props;
        let scale = found.exponent.unwrap_or(0) - (p.magnitude_multiplier + self.multiplier_scale);
        if let ParsedValue::Decimal(d) = &mut value {
            if scale != 0 {
                d.multiply_pow10(i16c(scale));
            }
            if p.multiplier != 1 && p.multiplier != 0 {
                let v: f64 = d.to_string().parse().unwrap_or(0.0);
                value = ParsedValue::Double(v / f64::from(p.multiplier));
            }
        }
        if negative {
            value = match value {
                ParsedValue::Decimal(mut d) => {
                    d.sign = Sign::Negative;
                    ParsedValue::Decimal(d)
                }
                ParsedValue::Double(v) => ParsedValue::Double(-v),
            };
        }
        Ok((value, found.end, found.currency))
    }

    /// The currency at `at` and where it ends: the format's own by its symbol
    /// or code, or by its names; with `any`, whatever the locale has a symbol,
    /// a name or a code for (`uprv_parseCurrency()`).
    fn match_currency(
        &self,
        data: &LocaleData,
        chars: &[(char, usize)],
        at: usize,
        any: bool,
    ) -> Option<(usize, String)> {
        let iso = &self.m.currency;
        let own = |end: usize| (end, iso.clone());
        if let Some(end) = Self::matches_at(chars, at, &self.currency_text(data, 1, None), false) {
            return Some(own(end));
        }
        if let Some(end) = Self::matches_at(chars, at, &self.currency_text(data, 2, None), true) {
            return Some(own(end));
        }
        if !any {
            let counts = ["zero", "one", "two", "few", "many", "other"];
            let names = counts.map(|count| numdata::currency_plural(&data.id, iso, count));
            let ends = names
                .iter()
                .filter_map(|n| Self::matches_at(chars, at, n, true));
            return ends.max().map(own);
        }
        let mut best: Option<(usize, String)> = None;
        numdata::each_currency(&data.id, |iso, text, fold| {
            let end = Self::matches_at(chars, at, text, fold);
            if let Some(end) = end.filter(|end| best.as_ref().is_none_or(|(b, _)| end > b)) {
                best = Some((end, iso.to_owned()));
            }
        });
        best
    }

    fn parse(
        &self,
        data: &LocaleData,
        chars: &[(char, usize)],
        start: usize,
        with_currency: bool,
    ) -> Result<(ParsedValue, usize), UErrorCode> {
        let (v, e, _) = self.parse_inner(data, chars, start, with_currency)?;
        Ok((v, e))
    }

    fn parse_with_currency(
        &self,
        data: &LocaleData,
        chars: &[(char, usize)],
        start: usize,
    ) -> Result<(ParsedValue, usize, String), UErrorCode> {
        let (v, e, c) = self.parse_inner(data, chars, start, true)?;
        let c = c.ok_or(UErrorCode::PARSE_ERROR)?;
        Ok((v, e, c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(style: i32, locale: &str) -> NumberFormat {
        NumberFormat::open(style, None, locale).unwrap()
    }

    fn s(v: Result<Vec<u16>, UErrorCode>) -> String {
        String::from_utf16_lossy(&v.unwrap())
    }

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    // Expected values: ICU 74.2 through /usr/bin/php8.5.
    #[test]
    fn decimal_styles() {
        let f = fmt(style::DECIMAL, "en_US");
        assert_eq!(s(f.format_f64(-1_234_567.891)), "-1,234,567.891");
        assert_eq!(s(f.format_f64(0.5)), "0.5");
        assert_eq!(s(f.format_f64(f64::NAN)), "NaN");
        assert_eq!(s(f.format_f64(f64::NEG_INFINITY)), "-∞");
        assert_eq!(s(f.format_f64(-0.0)), "-0");
        assert_eq!(s(f.format_f64(-0.0001)), "-0");
        assert_eq!(s(f.format_i64(-1_234_567)), "-1,234,567");
        assert_eq!(s(f.to_pattern()), "#,##0.###");
        let f = fmt(style::PERCENT, "en_US");
        assert_eq!(s(f.format_f64(0.5)), "50%");
        assert_eq!(s(f.format_f64(f64::NAN)), "NaN%");
        let f = fmt(style::CURRENCY, "en_US");
        assert_eq!(s(f.format_f64(-1_234_567.891)), "-$1,234,567.89");
        assert_eq!(s(f.format_f64(f64::NAN)), "$NaN");
        assert_eq!(s(f.format_currency(12.5, &u("EUR"))), "€12.50");
        assert_eq!(s(f.format_currency(12.5, &u("JPY"))), "¥12");
        assert_eq!(s(f.format_currency(-12.5, &u("CHF"))), "-CHF\u{a0}12.50");
        let f = fmt(style::SCIENTIFIC, "en_US");
        assert_eq!(s(f.format_f64(-1_234_567.891)), "-1.234567891E6");
        assert_eq!(s(f.format_f64(0.5)), "5E-1");
        assert_eq!(s(f.format_f64(0.000_123_456)), "1.23456E-4");
        let f = fmt(style::CURRENCY_ISO, "en_US");
        assert_eq!(s(f.format_f64(-1_234_567.891)), "-USD\u{a0}1,234,567.89");
        let f = fmt(style::CURRENCY_ACCOUNTING, "en_US");
        assert_eq!(s(f.format_f64(-1.5)), "($1.50)");
        assert_eq!(s(f.to_pattern()), "¤#,##0.00;(¤#,##0.00)");
        let f = fmt(style::CURRENCY, "de_DE");
        assert_eq!(s(f.format_currency(1234.5, &u("EUR"))), "1.234,50\u{a0}€");
        let f = fmt(style::DECIMAL, "hi_IN");
        assert_eq!(s(f.format_f64(-1_234_567.891)), "-12,34,567.891");
        let f = fmt(style::CURRENCY, "ja_JP");
        assert_eq!(s(f.format_f64(-1_234_567.891)), "-￥1,234,568");
        assert_eq!(s(f.to_pattern()), "¤#,##0");
        let f = fmt(style::CASH_CURRENCY, "de_CH");
        assert_eq!(s(f.format_f64(1234.57)), "CHF\u{a0}1’234.55");
    }

    #[test]
    fn attributes_and_symbols() {
        let mut f = fmt(style::DECIMAL, "en_US");
        let attrs: Vec<i32> = (0..20).map(|a| f.attribute(a)).collect();
        assert_eq!(
            attrs,
            [
                0,
                1,
                0,
                2_000_000_000,
                1,
                1,
                3,
                0,
                0,
                1,
                3,
                4,
                -1,
                -1,
                0,
                0,
                0,
                -1,
                -1,
                0
            ]
        );
        f.set_attribute(attr::MAX_FRACTION_DIGITS, 1);
        assert_eq!(s(f.to_pattern()), "#,##0.#");
        assert_eq!(s(f.format_f64(1.25)), "1.2");
        f.set_attribute(attr::GROUPING_USED, 0);
        assert_eq!(s(f.to_pattern()), "0.#");
        assert_eq!(s(f.format_f64(12345.2)), "12345.2");
        f.set_symbol(i32::try_from(sym::DECIMAL).unwrap(), &u("*"))
            .unwrap();
        assert_eq!(s(f.format_f64(12345.2)), "12345*2");
        f.set_text_attribute(text::POSITIVE_PREFIX, &u("+"))
            .unwrap();
        assert_eq!(s(f.format_f64(12345.2)), "+12345*2");
        assert_eq!(s(f.to_pattern()), "'+'0.#;-0.#");
        let mut f = fmt(style::DECIMAL, "en_US");
        f.set_attribute(attr::FORMAT_WIDTH, 10);
        f.set_text_attribute(text::PADDING_CHARACTER, &u("*"))
            .unwrap();
        assert_eq!(s(f.format_f64(123.0)), "*******123");
        let mut f = fmt(style::DECIMAL, "en_US");
        f.set_attribute(attr::SIGNIFICANT_DIGITS_USED, 1);
        f.set_attribute(attr::MAX_SIGNIFICANT_DIGITS, 3);
        assert_eq!(s(f.format_f64(12345.0)), "12,300");
        assert_eq!(s(f.to_pattern()), "#,@##.###");
        let f = fmt(style::DECIMAL, "en_US");
        let syms: Vec<String> = (0..29).map(|i| s(f.symbol(i))).collect();
        assert_eq!(
            syms[..17],
            [
                ".", ",", ";", "%", "0", "#", "-", "+", "$", "USD", ".", "E", "‰", "*", "∞", "NaN",
                "@"
            ]
        );
        assert_eq!(s(f.text_attribute(text::NEGATIVE_PREFIX)), "-");
        assert_eq!(s(f.text_attribute(text::CURRENCY_CODE)), "USD");
    }

    #[test]
    fn parsing() {
        let f = fmt(style::DECIMAL, "en_US");
        let parse = |t: &str| {
            let mut p = 0;
            f.parse_f64(&u(t), &mut p).map(|v| (v, p))
        };
        assert_eq!(parse("123abc"), Ok((123.0, 3)));
        assert_eq!(parse("1,234.5"), Ok((1234.5, 7)));
        assert_eq!(parse("-1,234.5"), Ok((-1234.5, 8)));
        assert_eq!(parse("1e3"), Ok((1000.0, 3)));
        assert_eq!(parse("12%"), Ok((12.0, 2)));
        assert_eq!(parse("abc"), Err(UErrorCode::PARSE_ERROR));
        let f = fmt(style::PERCENT, "en_US");
        let mut p = 0;
        assert_eq!(f.parse_f64(&u("12%"), &mut p), Ok(0.12));
        assert_eq!(p, 3);
        let f = fmt(style::CURRENCY, "en_US");
        let mut p = 0;
        let (v, c) = f.parse_currency(&u("$12.50"), &mut p).unwrap();
        assert_eq!(
            (v, String::from_utf16_lossy(&c), p),
            (12.5, "USD".to_owned(), 6)
        );
        // Bidi controls are ignorable; the spacing a prefix currency
        // inserts is matched (expected: /usr/bin/php8.5, positions here
        // in UTF-16).
        let f = fmt(style::DECIMAL, "en_US");
        let mut p = 0;
        assert_eq!(f.parse_f64(&u("\u{200e}-5"), &mut p), Ok(-5.0));
        assert_eq!(p, 3);
        let currency = |l: &str, t: &str| {
            let mut p = 0;
            fmt(style::CURRENCY, l)
                .parse_currency(&u(t), &mut p)
                .map(|(v, c)| (v, String::from_utf16_lossy(&c), p))
        };
        assert_eq!(
            currency("af_ZA", "R\u{a0}1\u{a0}234,50"),
            Ok((1234.5, "ZAR".to_owned(), 10))
        );
        assert_eq!(
            currency("en_US", "$\u{a0}12"),
            Ok((12.0, "USD".to_owned(), 4))
        );
        assert_eq!(currency("en_US", "$ 12"), Err(UErrorCode::PARSE_ERROR));
        assert_eq!(
            currency("bm_ML", "F\u{202f}CFA\u{a0}1,234"),
            Ok((1234.0, "XOF".to_owned(), 11))
        );
    }
}
