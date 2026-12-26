// Derived from ICU 74.2 icu4c/source/i18n/number_patternstring.cpp
// (PatternParser, PatternStringUtils::propertiesToPatternString),
// number_decimfmtprops.cpp (DecimalFormatProperties::clear),
// number_affixutils.cpp (AffixUtils::escape, the affix token walk) and
// number_mapper.cpp (PropertiesAffixPatternProvider).
//   © 2017 and later: Unicode, Inc. and others.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! `DecimalFormat` pattern strings (`#,##0.00;(#,##0.00)`): the property
//! bag a pattern sets and the pattern a property bag prints.  ICU4X has
//! no pattern strings; `NumberFormatter::setPattern()`/`getPattern()` and
//! `PATTERN_DECIMAL` need them.

use crate::error::UErrorCode;

/// `DecimalFormatProperties`: what a pattern and the attribute setters
/// configure.  `-1` and `None` are ICU's "unset".
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // ICU's flags, one field each
pub struct Props {
    pub decimal_always_shown: bool,
    pub exponent_sign_always_shown: bool,
    pub currency_as_decimal: bool,
    pub format_width: i32,
    pub grouping_size: i32,
    pub grouping_used: bool,
    /// Powers of ten the value is scaled by (2 for `%`, 3 for `‰`).
    pub magnitude_multiplier: i32,
    pub max_frac: i32,
    pub max_int: i32,
    pub max_sig: i32,
    pub min_exp: i32,
    pub min_frac: i32,
    pub min_int: i32,
    pub min_sig: i32,
    pub multiplier: i32,
    /// Literal affixes set through `setTextAttribute()`.
    pub neg_prefix: Option<String>,
    pub neg_suffix: Option<String>,
    pub pos_prefix: Option<String>,
    pub pos_suffix: Option<String>,
    /// Affix patterns from the pattern string.
    pub neg_prefix_pattern: Option<String>,
    pub neg_suffix_pattern: Option<String>,
    pub pos_prefix_pattern: Option<String>,
    pub pos_suffix_pattern: Option<String>,
    /// `UNumberFormatPadPosition`.
    pub pad_position: Option<i32>,
    pub pad_string: Option<String>,
    pub parse_int_only: bool,
    pub lenient: bool,
    pub rounding_increment: f64,
    pub rounding_mode: Option<i32>,
    pub secondary_grouping_size: i32,
}

impl Default for Props {
    /// `DecimalFormatProperties::clear()`.
    fn default() -> Self {
        Self {
            decimal_always_shown: false,
            exponent_sign_always_shown: false,
            currency_as_decimal: false,
            format_width: -1,
            grouping_size: -1,
            grouping_used: true,
            magnitude_multiplier: 0,
            max_frac: -1,
            max_int: -1,
            max_sig: -1,
            min_exp: -1,
            min_frac: -1,
            min_int: -1,
            min_sig: -1,
            multiplier: 1,
            neg_prefix: None,
            neg_suffix: None,
            pos_prefix: None,
            pos_suffix: None,
            neg_prefix_pattern: None,
            neg_suffix_pattern: None,
            pos_prefix_pattern: None,
            pos_suffix_pattern: None,
            pad_position: None,
            pad_string: None,
            parse_int_only: false,
            lenient: false,
            rounding_increment: 0.0,
            rounding_mode: None,
            secondary_grouping_size: -1,
        }
    }
}

/// `UNumberFormatPadPosition`.
pub mod pad {
    pub const BEFORE_PREFIX: i32 = 0;
    pub const AFTER_PREFIX: i32 = 1;
    pub const BEFORE_SUFFIX: i32 = 2;
    pub const AFTER_SUFFIX: i32 = 3;
}

/// A pattern syntax error: the status and the offset it was found at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatternError {
    pub code: UErrorCode,
    pub offset: usize,
}

#[derive(Debug, Default, Clone, Copy)]
struct Endpoints {
    start: usize,
    end: usize,
}

/// `ParsedSubpatternInfo`.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // ICU's flags, one field each
struct Sub {
    grouping_sizes: i64,
    integer_leading_hash: i32,
    integer_trailing_hash: i32,
    integer_numerals: i32,
    integer_at_signs: i32,
    integer_total: i32,
    fraction_numerals: i32,
    fraction_hash: i32,
    fraction_total: i32,
    has_decimal: bool,
    width_except_affixes: i32,
    padding_location: Option<i32>,
    rounding: Vec<(i32, u8)>,
    exponent_has_plus: bool,
    exponent_zeros: i32,
    has_percent: bool,
    has_permille: bool,
    has_currency: bool,
    has_currency_decimal: bool,
    prefix: Endpoints,
    suffix: Endpoints,
    padding: Endpoints,
}

impl Default for Sub {
    fn default() -> Self {
        Self {
            // 0x0000ffffffff0000: grouping sizes start at -1, -1, 0.
            grouping_sizes: 0x0000_ffff_ffff_0000,
            integer_leading_hash: 0,
            integer_trailing_hash: 0,
            integer_numerals: 0,
            integer_at_signs: 0,
            integer_total: 0,
            fraction_numerals: 0,
            fraction_hash: 0,
            fraction_total: 0,
            has_decimal: false,
            width_except_affixes: 0,
            padding_location: None,
            rounding: Vec::new(),
            exponent_has_plus: false,
            exponent_zeros: 0,
            has_percent: false,
            has_permille: false,
            has_currency: false,
            has_currency_decimal: false,
            prefix: Endpoints::default(),
            suffix: Endpoints::default(),
            padding: Endpoints::default(),
        }
    }
}

/// The recursive descent parser of `ParsedPatternInfo`.
struct Parser<'a> {
    p: &'a [char],
    offset: usize,
    sub: Sub,
}

fn err<T>(code: UErrorCode, offset: usize) -> Result<T, PatternError> {
    Err(PatternError { code, offset })
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.p.get(self.offset).copied()
    }

    fn peek2(&self) -> Option<char> {
        self.p.get(self.offset + 1).copied()
    }

    fn next(&mut self) {
        self.offset += 1;
    }

    fn subpattern(&mut self) -> Result<(), PatternError> {
        self.padding(pad::BEFORE_PREFIX)?;
        self.sub.prefix = self.affix()?;
        self.padding(pad::AFTER_PREFIX)?;
        self.format()?;
        self.exponent()?;
        self.padding(pad::BEFORE_SUFFIX)?;
        self.sub.suffix = self.affix()?;
        self.padding(pad::AFTER_SUFFIX)
    }

    fn padding(&mut self, location: i32) -> Result<(), PatternError> {
        if self.peek() != Some('*') {
            return Ok(());
        }
        if self.sub.padding_location.is_some() {
            return err(UErrorCode::MULTIPLE_PAD_SPECIFIERS, self.offset);
        }
        self.sub.padding_location = Some(location);
        self.next();
        let start = self.offset;
        self.literal()?;
        self.sub.padding = Endpoints {
            start,
            end: self.offset,
        };
        Ok(())
    }

    fn affix(&mut self) -> Result<Endpoints, PatternError> {
        let start = self.offset;
        loop {
            match self.peek() {
                None | Some('#' | '@' | ';' | '*' | '.' | ',' | '0'..='9') => break,
                Some('%') => self.sub.has_percent = true,
                Some('‰') => self.sub.has_permille = true,
                Some('¤') => self.sub.has_currency = true,
                _ => {}
            }
            self.literal()?;
        }
        Ok(Endpoints {
            start,
            end: self.offset,
        })
    }

    fn literal(&mut self) -> Result<(), PatternError> {
        match self.peek() {
            None => err(UErrorCode::PATTERN_SYNTAX_ERROR, self.offset),
            Some('\'') => {
                self.next();
                while self.peek() != Some('\'') {
                    if self.peek().is_none() {
                        return err(UErrorCode::PATTERN_SYNTAX_ERROR, self.offset);
                    }
                    self.next();
                }
                self.next();
                Ok(())
            }
            Some(_) => {
                self.next();
                Ok(())
            }
        }
    }

    fn format(&mut self) -> Result<(), PatternError> {
        self.integer_format()?;
        if self.peek() == Some('.') {
            self.next();
            self.sub.has_decimal = true;
            self.sub.width_except_affixes += 1;
            self.fraction_format()?;
        } else if self.peek() == Some('¤') {
            if !matches!(self.peek2(), Some('#' | '0'..='9')) {
                return Ok(());
            }
            self.sub.has_currency = true;
            self.sub.has_currency_decimal = true;
            self.sub.has_decimal = true;
            self.sub.width_except_affixes += 1;
            self.next();
            self.fraction_format()?;
        }
        Ok(())
    }

    fn integer_format(&mut self) -> Result<(), PatternError> {
        loop {
            let (c, offset) = (self.peek(), self.offset);
            let r = &mut self.sub;
            match c {
                Some(',') => {
                    r.width_except_affixes += 1;
                    r.grouping_sizes <<= 16;
                }
                Some('#') => {
                    if r.integer_numerals > 0 {
                        return err(UErrorCode::UNEXPECTED_TOKEN, offset);
                    }
                    r.width_except_affixes += 1;
                    r.grouping_sizes += 1;
                    if r.integer_at_signs > 0 {
                        r.integer_trailing_hash += 1;
                    } else {
                        r.integer_leading_hash += 1;
                    }
                    r.integer_total += 1;
                }
                Some('@') => {
                    if r.integer_numerals > 0 || r.integer_trailing_hash > 0 {
                        return err(UErrorCode::UNEXPECTED_TOKEN, offset);
                    }
                    r.width_except_affixes += 1;
                    r.grouping_sizes += 1;
                    r.integer_at_signs += 1;
                    r.integer_total += 1;
                }
                Some(c @ '0'..='9') => {
                    if r.integer_at_signs > 0 {
                        return err(UErrorCode::UNEXPECTED_TOKEN, offset);
                    }
                    r.width_except_affixes += 1;
                    r.grouping_sizes += 1;
                    r.integer_numerals += 1;
                    r.integer_total += 1;
                    let d = u8::try_from(u32::from(c) - u32::from('0')).unwrap_or(0);
                    // Digits after the first nonzero one count, as integer
                    // digits of the rounding increment.
                    if !r.rounding.is_empty() || c != '0' {
                        for e in &mut r.rounding {
                            e.0 += 1;
                        }
                        r.rounding.push((0, d));
                    }
                }
                _ => break,
            }
            self.next();
        }
        let g = self.sub.grouping_sizes;
        let g1 = sized(g);
        let g2 = sized(g >> 16);
        let g3 = sized(g >> 32);
        if g1 == 0 && g2 != -1 {
            return err(UErrorCode::UNEXPECTED_TOKEN, self.offset);
        }
        if g2 == 0 && g3 != -1 {
            return err(UErrorCode::PATTERN_SYNTAX_ERROR, self.offset);
        }
        Ok(())
    }

    fn fraction_format(&mut self) -> Result<(), PatternError> {
        let mut position = 0;
        loop {
            let (c, offset) = (self.peek(), self.offset);
            let r = &mut self.sub;
            match c {
                Some('#') => {
                    r.width_except_affixes += 1;
                    r.fraction_hash += 1;
                    r.fraction_total += 1;
                    position -= 1;
                }
                Some(c @ '0'..='9') => {
                    if r.fraction_hash > 0 {
                        return err(UErrorCode::UNEXPECTED_TOKEN, offset);
                    }
                    r.width_except_affixes += 1;
                    r.fraction_numerals += 1;
                    r.fraction_total += 1;
                    position -= 1;
                    if c != '0' {
                        let d = u8::try_from(u32::from(c) - u32::from('0')).unwrap_or(0);
                        r.rounding.push((position, d));
                    }
                }
                _ => return Ok(()),
            }
            self.next();
        }
    }

    fn exponent(&mut self) -> Result<(), PatternError> {
        if self.peek() != Some('E') {
            return Ok(());
        }
        if (self.sub.grouping_sizes & 0xffff_0000) != 0xffff_0000 {
            return err(UErrorCode::MALFORMED_EXPONENTIAL_PATTERN, self.offset);
        }
        self.next();
        self.sub.width_except_affixes += 1;
        if self.peek() == Some('+') {
            self.next();
            self.sub.exponent_has_plus = true;
            self.sub.width_except_affixes += 1;
        }
        while self.peek() == Some('0') {
            self.next();
            self.sub.exponent_zeros += 1;
            self.sub.width_except_affixes += 1;
        }
        Ok(())
    }
}

/// The 16-bit grouping width in the low bits of `v` (-1 when unset).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]
fn sized(v: i64) -> i32 {
    i32::from((v & 0xffff) as u16 as i16)
}

/// The rounding increment the pattern's digits spell (`0.05` for
/// `#,##0.05`), 0 when they are all zero.
fn increment(r: &[(i32, u8)]) -> f64 {
    r.iter()
        .map(|&(pos, d)| f64::from(d) * 10f64.powi(pos))
        .sum()
}

/// `AffixUtils::estimateLength()`: the length of an affix pattern without
/// its quoting.
pub fn estimate_length(pattern: &str) -> i32 {
    let cs: Vec<char> = pattern.chars().collect();
    let (mut n, mut i) = (0, 0);
    while i < cs.len() {
        if cs[i] == '\'' {
            if cs.get(i + 1) == Some(&'\'') {
                n += 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        n += 1;
        i += 1;
    }
    n
}

/// `PatternParser::parseToExistingProperties()`: applies `pattern` to
/// `props`.  An empty pattern resets them.
pub fn apply(pattern: &str, props: &mut Props, ignore_rounding: bool) -> Result<(), PatternError> {
    if pattern.is_empty() {
        *props = Props::default();
        return Ok(());
    }
    let chars: Vec<char> = pattern.chars().collect();
    let mut parser = Parser {
        p: &chars,
        offset: 0,
        sub: Sub::default(),
    };
    parser.subpattern()?;
    let positive = std::mem::take(&mut parser.sub);
    let mut negative = None;
    if parser.peek() == Some(';') {
        parser.next();
        if parser.peek().is_some() {
            parser.subpattern()?;
            negative = Some(std::mem::take(&mut parser.sub));
        }
    }
    if parser.peek().is_some() {
        return err(UErrorCode::UNQUOTED_SPECIAL, parser.offset);
    }
    let text = |e: Endpoints| chars[e.start..e.end].iter().collect::<String>();
    to_props(&positive, negative.as_ref(), props, ignore_rounding, &text);
    Ok(())
}

/// `PatternParser::patternInfoToProperties()`.
fn to_props(
    positive: &Sub,
    negative: Option<&Sub>,
    props: &mut Props,
    ignore_rounding_if_currency: bool,
    text: &dyn Fn(Endpoints) -> String,
) {
    let ignore_rounding = ignore_rounding_if_currency && positive.has_currency;
    let g = positive.grouping_sizes;
    let (g1, g2, g3) = (sized(g), sized(g >> 16), sized(g >> 32));
    if g2 == -1 {
        props.grouping_size = -1;
        props.grouping_used = false;
    } else {
        props.grouping_size = g1;
        props.grouping_used = true;
    }
    props.secondary_grouping_size = if g3 == -1 { -1 } else { g2 };

    let (min_int, min_frac) = if positive.integer_total == 0 && positive.fraction_total > 0 {
        (0, positive.fraction_numerals.max(1))
    } else if positive.integer_numerals == 0 && positive.fraction_numerals == 0 {
        (1, 0)
    } else {
        (positive.integer_numerals, positive.fraction_numerals)
    };

    let inc = increment(&positive.rounding);
    if positive.integer_at_signs > 0 {
        props.min_frac = -1;
        props.max_frac = -1;
        props.rounding_increment = 0.0;
        props.min_sig = positive.integer_at_signs;
        props.max_sig = positive.integer_at_signs + positive.integer_trailing_hash;
    } else {
        if ignore_rounding {
            props.min_frac = -1;
            props.max_frac = -1;
            props.rounding_increment = 0.0;
        } else {
            props.min_frac = min_frac;
            props.max_frac = positive.fraction_total;
            props.rounding_increment = inc;
        }
        props.min_sig = -1;
        props.max_sig = -1;
    }
    props.decimal_always_shown = positive.has_decimal && positive.fraction_total == 0;
    props.currency_as_decimal = positive.has_currency_decimal;
    if positive.exponent_zeros > 0 {
        props.exponent_sign_always_shown = positive.exponent_has_plus;
        props.min_exp = positive.exponent_zeros;
        if positive.integer_at_signs == 0 {
            props.min_int = positive.integer_numerals;
            props.max_int = positive.integer_total;
        } else {
            props.min_int = 1;
            props.max_int = -1;
        }
    } else {
        props.exponent_sign_always_shown = false;
        props.min_exp = -1;
        props.min_int = min_int;
        props.max_int = -1;
    }
    let pos_prefix = text(positive.prefix);
    let pos_suffix = text(positive.suffix);
    if let Some(loc) = positive.padding_location {
        props.format_width = positive.width_except_affixes
            + estimate_length(&pos_prefix)
            + estimate_length(&pos_suffix);
        let raw = text(positive.padding);
        let n = raw.chars().count();
        props.pad_string = Some(if n == 1 {
            raw
        } else if n == 2 {
            if raw.starts_with('\'') {
                "'".to_owned()
            } else {
                raw
            }
        } else {
            raw.chars().skip(1).take(n - 2).collect()
        });
        props.pad_position = Some(loc);
    } else {
        props.format_width = -1;
        props.pad_string = None;
        props.pad_position = None;
    }
    props.pos_prefix_pattern = Some(pos_prefix);
    props.pos_suffix_pattern = Some(pos_suffix);
    if let Some(n) = negative {
        props.neg_prefix_pattern = Some(text(n.prefix));
        props.neg_suffix_pattern = Some(text(n.suffix));
    } else {
        props.neg_prefix_pattern = None;
        props.neg_suffix_pattern = None;
    }
    props.magnitude_multiplier = if positive.has_percent {
        2
    } else if positive.has_permille {
        3
    } else {
        0
    };
}

/// `AffixUtils::escape()`: a literal affix as an affix pattern.
pub fn escape(input: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    for c in input.chars() {
        match c {
            '\'' => out.push_str("''"),
            '-' | '+' | '%' | '‰' | '¤' => {
                if !quoted {
                    out.push('\'');
                    quoted = true;
                }
                out.push(c);
            }
            _ => {
                if quoted {
                    out.push('\'');
                    quoted = false;
                }
                out.push(c);
            }
        }
    }
    if quoted {
        out.push('\'');
    }
    out
}

/// The four affix patterns in effect (`PropertiesAffixPatternProvider`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Affixes {
    pub pos_prefix: String,
    pub pos_suffix: String,
    pub neg_prefix: String,
    pub neg_suffix: String,
}

impl Affixes {
    /// `PropertiesAffixPatternProvider::setTo()`.
    pub fn of(p: &Props) -> Self {
        let pos_prefix = p
            .pos_prefix
            .as_deref()
            .map(escape)
            .or_else(|| p.pos_prefix_pattern.clone())
            .unwrap_or_default();
        let pos_suffix = p
            .pos_suffix
            .as_deref()
            .map(escape)
            .or_else(|| p.pos_suffix_pattern.clone())
            .unwrap_or_default();
        let neg_prefix = p
            .neg_prefix
            .as_deref()
            .map(escape)
            .or_else(|| p.neg_prefix_pattern.clone())
            .unwrap_or_else(|| format!("-{}", p.pos_prefix_pattern.as_deref().unwrap_or("")));
        let neg_suffix = p
            .neg_suffix
            .as_deref()
            .map(escape)
            .or_else(|| p.neg_suffix_pattern.clone())
            .unwrap_or_else(|| p.pos_suffix_pattern.clone().unwrap_or_default());
        Self {
            pos_prefix,
            pos_suffix,
            neg_prefix,
            neg_suffix,
        }
    }

    /// `hasNegativeSubpattern()`.
    pub fn has_negative_subpattern(&self) -> bool {
        self.neg_suffix != self.pos_suffix
            || !self.neg_prefix.starts_with('-')
            || self.neg_prefix[1..] != self.pos_prefix
    }

    /// Whether any affix holds a currency sign.
    pub fn has_currency(&self) -> bool {
        [
            &self.pos_prefix,
            &self.pos_suffix,
            &self.neg_prefix,
            &self.neg_suffix,
        ]
        .iter()
        .any(|a| tokens(a).iter().any(|t| matches!(t, Token::Currency(_))))
    }
}

/// An affix pattern token (`AffixUtils::nextToken()`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Literal(char),
    Minus,
    Plus,
    Percent,
    PerMille,
    /// `¤` repeated 1 to 5 times.
    Currency(usize),
}

/// The tokens of an affix pattern.
pub fn tokens(pattern: &str) -> Vec<Token> {
    let cs: Vec<char> = pattern.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut quoted = false;
    while i < cs.len() {
        let c = cs[i];
        if c == '\'' {
            if cs.get(i + 1) == Some(&'\'') {
                out.push(Token::Literal('\''));
                i += 2;
                continue;
            }
            quoted = !quoted;
            i += 1;
            continue;
        }
        if quoted {
            out.push(Token::Literal(c));
            i += 1;
            continue;
        }
        match c {
            '-' => out.push(Token::Minus),
            '+' => out.push(Token::Plus),
            '%' => out.push(Token::Percent),
            '‰' => out.push(Token::PerMille),
            '¤' => {
                let mut n = 1;
                while cs.get(i + n) == Some(&'¤') && n < 5 {
                    n += 1;
                }
                out.push(Token::Currency(n));
                i += n;
                continue;
            }
            _ => out.push(Token::Literal(c)),
        }
        i += 1;
    }
    out
}

/// `PatternStringUtils::ignoreRoundingIncrement()`.
pub fn ignore_rounding_increment(incr: f64, max_frac: i32) -> bool {
    let mut incr = incr * 2.0;
    if max_frac < 0 {
        return false;
    }
    let mut frac = 0;
    while frac <= max_frac && incr <= 1.0 {
        incr *= 10.0;
        frac += 1;
    }
    frac > max_frac
}

/// The digits of a rounding increment, as `toPlainString()` of the
/// increment scaled to an integer, and that scale.
fn increment_digits(incr: f64, min_int: i32) -> (String, i32) {
    let s = format!("{incr}");
    let (ip, fp) = s.split_once('.').unwrap_or((s.as_str(), ""));
    let fp = fp.trim_end_matches('0');
    let scale = -i32::try_from(fp.len()).unwrap_or(0);
    let mut digits = format!("{ip}{fp}").trim_start_matches('0').to_owned();
    if digits.is_empty() {
        digits.push('0');
    }
    while i32::try_from(digits.len()).unwrap_or(0) < min_int - scale {
        digits.insert(0, '0');
    }
    (digits, scale)
}

/// `PatternStringUtils::propertiesToPatternString()`.
#[allow(clippy::too_many_lines)]
pub fn to_pattern(p: &Props) -> String {
    const DOS_MAX: i32 = 100;
    let mut grouping1 = p.grouping_size.clamp(0, DOS_MAX);
    let mut grouping2 = p.secondary_grouping_size.clamp(0, DOS_MAX);
    let use_grouping = p.grouping_used;
    let padding_width = p.format_width.min(DOS_MAX);
    let min_int = p.min_int.clamp(0, DOS_MAX);
    let max_int = p.max_int.min(DOS_MAX);
    let min_frac = p.min_frac.clamp(0, DOS_MAX);
    let max_frac = p.max_frac.min(DOS_MAX);
    let min_sig = p.min_sig.min(DOS_MAX);
    let max_sig = p.max_sig.min(DOS_MAX);
    let exponent_digits = p.min_exp.min(DOS_MAX);
    let affixes = Affixes::of(p);

    let mut sb: Vec<char> = affixes.pos_prefix.chars().collect();
    let mut after_prefix = sb.len();

    if !use_grouping {
        grouping1 = 0;
        grouping2 = 0;
    } else if grouping1 == grouping2 {
        grouping1 = 0;
    }
    let grouping_length = grouping1 + grouping2 + 1;

    let mut digits: Vec<char> = Vec::new();
    let mut scale = 0i32;
    if max_sig != -1 {
        while i32::try_from(digits.len()).unwrap_or(0) < min_sig {
            digits.push('@');
        }
        while i32::try_from(digits.len()).unwrap_or(0) < max_sig {
            digits.push('#');
        }
    } else if p.rounding_increment != 0.0
        && !ignore_rounding_increment(p.rounding_increment, max_frac)
    {
        let (d, s) = increment_digits(p.rounding_increment, min_int);
        digits = d.chars().collect();
        scale = s;
    }
    let len = |d: &Vec<char>| i32::try_from(d.len()).unwrap_or(0);
    while len(&digits) + scale < min_int {
        digits.insert(0, '0');
    }
    while -scale < min_frac {
        digits.push('0');
        scale -= 1;
    }

    let mut m0 = grouping_length.max(len(&digits) + scale);
    m0 = if max_int == DOS_MAX {
        m0 - 1
    } else {
        max_int.max(m0) - 1
    };
    let m_n = if max_frac == DOS_MAX {
        scale
    } else {
        (-max_frac).min(scale)
    };
    let mut magnitude = m0;
    while magnitude >= m_n {
        let di = len(&digits) + scale - magnitude - 1;
        match usize::try_from(di).ok().and_then(|i| digits.get(i)) {
            Some(&c) => sb.push(c),
            None => sb.push('#'),
        }
        if magnitude == 0 && (p.decimal_always_shown || m_n < 0) {
            sb.push(if p.currency_as_decimal { '¤' } else { '.' });
        }
        if use_grouping {
            if magnitude > 0 && magnitude == grouping1 {
                sb.push(',');
            }
            if magnitude > grouping1 && grouping2 > 0 && (magnitude - grouping1) % grouping2 == 0 {
                sb.push(',');
            }
        }
        magnitude -= 1;
    }

    if exponent_digits != -1 {
        sb.push('E');
        if p.exponent_sign_always_shown {
            sb.push('+');
        }
        sb.extend(std::iter::repeat_n(
            '0',
            usize::try_from(exponent_digits).unwrap_or(0),
        ));
    }

    let mut before_suffix = sb.len();
    sb.extend(affixes.pos_suffix.chars());

    if padding_width > 0 {
        if let Some(loc) = p.pad_position {
            while padding_width > i32::try_from(sb.len()).unwrap_or(i32::MAX) {
                sb.insert(after_prefix, '#');
                before_suffix += 1;
            }
            let pad: Vec<char> = escape_padding(p.pad_string.as_deref().unwrap_or(" "));
            let at = match loc {
                pad::BEFORE_PREFIX => 0,
                pad::AFTER_PREFIX => after_prefix,
                pad::BEFORE_SUFFIX => before_suffix,
                _ => sb.len(),
            };
            let mut ins = vec!['*'];
            ins.extend(pad.iter());
            let added = ins.len();
            sb.splice(at..at, ins);
            if loc == pad::BEFORE_PREFIX || loc == pad::AFTER_PREFIX {
                after_prefix += added;
                before_suffix += added;
            }
        }
    }

    if affixes.has_negative_subpattern() {
        sb.push(';');
        sb.extend(affixes.neg_prefix.chars());
        let body: Vec<char> = sb[after_prefix..before_suffix].to_vec();
        sb.extend(body);
        sb.extend(affixes.neg_suffix.chars());
    }
    sb.into_iter().collect()
}

/// `escapePaddingString()`.
fn escape_padding(s: &str) -> Vec<char> {
    let s = if s.is_empty() { " " } else { s };
    let cs: Vec<char> = s.chars().collect();
    if cs.len() == 1 {
        if cs[0] == '\'' {
            return vec!['\'', '\''];
        }
        return cs;
    }
    let mut out = vec!['\''];
    for c in cs {
        if c == '\'' {
            out.extend(['\'', '\'']);
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(p: &str) -> String {
        // IGNORE_ROUNDING_NEVER, as `applyPattern()` parses.
        let mut props = Props::default();
        apply(p, &mut props, false).unwrap();
        to_pattern(&props)
    }

    #[test]
    fn patterns_print_as_icu_prints_them() {
        // Expected values: ICU 74.2 through /usr/bin/php8.5.
        for (p, want) in [
            ("0.0", "0.0"),
            ("#,##0.###", "#,##0.###"),
            ("0", "0"),
            ("#,##,##0.00", "#,##,##0.00"),
            ("@@#", "@@#"),
            ("0.00E0", "0.00E0"),
            ("##0.##E+00", "##0.##E+00"),
            ("#.", "0."),
            ("'#'#0", "'#'0"),
            ("*x#,##0.00", "*x#,##0.00"),
            ("#,##0.05", "#,##0.05"),
            ("0%", "0%"),
            ("¤#,##0.00;(¤#,##0.00)", "¤#,##0.00;(¤#,##0.00)"),
            (".##", "#.0#"),
            ("", "#"),
        ] {
            assert_eq!(round_trip(p), want, "{p}");
        }
    }

    #[test]
    fn literal_affixes_and_errors() {
        let mut props = Props::default();
        apply("#,##0.###", &mut props, true).unwrap();
        props.max_frac = 1;
        props.grouping_used = false;
        props.pos_prefix = Some("+".into());
        assert_eq!(to_pattern(&props), "'+'0.#;-0.#");
        let mut props = Props::default();
        apply("#,##0.###", &mut props, true).unwrap();
        props.min_sig = 1;
        props.max_sig = 3;
        assert_eq!(to_pattern(&props), "#,@##.###");
        assert!(apply("#,##0,", &mut Props::default(), true).is_err());
        assert!(apply("0#", &mut Props::default(), true).is_err());
        assert!(apply("'abc", &mut Props::default(), true).is_err());
    }
}
