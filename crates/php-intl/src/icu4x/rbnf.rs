// Derived from ICU 74.2 icu4c/source/i18n/rbnf.cpp (RuleBasedNumberFormat:
// the constructors, init, stripWhitespace, initDefaultRuleSet, format,
// parse, getRules), nfrs.cpp (NFRuleSet: parseRules, setNonNumericalRule,
// findDoubleRule, findNormalRule, findFractionRuleSetRule, parse,
// appendRules, util64_fromDouble), nfrule.cpp (NFRule: makeRules,
// parseRuleDescriptor, extractSubstitutions, expectedExponent, doFormat,
// shouldRollBack, doParse, matchToDelimiter, findText, _appendRuleText)
// and nfsubs.cpp (the substitutions).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2015, International Business Machines Corporation
//   and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's rule-based number format (`SPELLOUT`, `ORDINAL`, `DURATION`,
//! `NUMBERING_SYSTEM`, `PATTERN_RULEBASED`).  No Rust crate interprets
//! RBNF rules; this is ICU's interpreter over the CLDR 44.1 rules ICU 74.2
//! ships (`rbnf_data.txt`).  Lenient parsing compares exactly: ICU's
//! collator-based matching is not ported.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::decimal::{rounding_mode, shortest};
use super::numdata::{sym, LocaleData};
use super::numfmt::NumberFormat;
use super::plurals::PluralRules;
use crate::error::UErrorCode;

/// The deflate-compressed rules of every ICU locale (inflated once on demand).
const DATA_DEFLATE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rbnf_data.deflate"));

/// `kNegativeNumberRule` and the other special base values.
const NEGATIVE: i64 = -1;
const IMPROPER_FRACTION: i64 = -2;
const PROPER_FRACTION: i64 = -3;
const DEFAULT_RULE: i64 = -4;
const INFINITY: i64 = -5;
const NAN: i64 = -6;

/// `nonNumericalRules` slots.
const NEGATIVE_INDEX: usize = 0;
const IMPROPER_INDEX: usize = 1;
const PROPER_INDEX: usize = 2;
const DEFAULT_INDEX: usize = 3;
const INFINITY_INDEX: usize = 4;
const NAN_INDEX: usize = 5;

const RECURSION_LIMIT: u32 = 64;
/// `MAX_INT64_IN_DOUBLE`.
const MAX_INT64_IN_DOUBLE: i64 = 0x001F_FFFF_FFFF_FFFF;
/// `uprv_maxMantissa()`: `pow(2.0, DBL_MANT_DIG + 1.0) - 1.0`, which
/// rounds to 2^54 in a double.
const MAX_MANTISSA: f64 = 18_014_398_509_481_984.0;

/// Which rules to open.
#[derive(Debug, Clone)]
pub enum RbnfKind {
    Spellout,
    Ordinal,
    Duration,
    NumberingSystem,
    /// `UNUM_PATTERN_RULEBASED`: rules given as text.
    Rules(String),
}

/// One locale's bundle in `rbnf_data.txt`.
#[derive(Default)]
struct Bundle {
    parent: Option<&'static str>,
    alias: Option<&'static str>,
    rules: HashMap<&'static str, String>,
}

fn bundles() -> &'static HashMap<&'static str, Bundle> {
    static B: OnceLock<HashMap<&'static str, Bundle>> = OnceLock::new();
    B.get_or_init(|| {
        let mut map: HashMap<&'static str, Bundle> = HashMap::new();
        let mut current: Option<(&'static str, &'static str)> = None;
        let data = crate::locdisp::inflate_static(DATA_DEFLATE);
        for line in data.lines() {
            if let Some(s) = line.strip_prefix('|') {
                if let Some((loc, ty)) = current {
                    let b = map.entry(loc).or_default();
                    b.rules.entry(ty).or_default().push_str(s);
                }
            } else if let Some(rest) = line.strip_prefix('@') {
                if let Some((loc, ty)) = rest.split_once(' ') {
                    map.entry(loc).or_default();
                    current = Some((loc, ty));
                }
            } else if let Some(rest) = line.strip_prefix('^') {
                if let Some((loc, parent)) = rest.split_once(' ') {
                    let b = map.entry(loc).or_default();
                    if parent != "-" {
                        b.parent = Some(parent);
                    }
                }
            } else if let Some(rest) = line.strip_prefix('=') {
                if let Some((loc, target)) = rest.split_once(' ') {
                    map.entry(loc).or_default().alias = Some(target);
                }
            }
        }
        map
    })
}

/// `ures_open(U_ICUDATA_RBNF, locale)` then
/// `ures_getByKeyWithFallback("RBNFRules/<tag>")`: the bundle the rules
/// come from and the rules.
fn find_rules(locale: &str, tag: &str) -> Option<(String, &'static str)> {
    let map = bundles();
    let base = crate::uloc::base_name(locale.as_bytes())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    // The first bundle on the requested locale's chain, else on the
    // default locale's, else root.
    let first = |name: &str| -> Option<String> {
        let mut cur = name.to_owned();
        loop {
            if cur.is_empty() || cur == "root" {
                return None;
            }
            if map.contains_key(cur.as_str()) {
                return Some(cur);
            }
            cur = super::locale_fallback::parent_locale_id(&cur, name, true)?;
        }
    };
    let start = first(&base)
        .or_else(|| first(crate::uloc::default_locale()))
        .unwrap_or_else(|| "root".to_owned());
    let mut cur = start;
    let mut valid: Option<String> = None;
    let mut hops = 0;
    loop {
        hops += 1;
        if hops > 32 {
            return None;
        }
        let Some(b) = map.get(cur.as_str()) else {
            if cur == "root" {
                return None;
            }
            cur = super::locale_fallback::parent_locale_id(&cur, &cur, true)
                .unwrap_or_else(|| "root".to_owned());
            continue;
        };
        if let Some(target) = b.alias {
            target.clone_into(&mut cur);
            continue;
        }
        if valid.is_none() {
            valid = Some(cur.clone());
        }
        if let Some(r) = b.rules.get(tag) {
            return Some((valid.unwrap_or(cur), r.as_str()));
        }
        if cur == "root" {
            return None;
        }
        cur = match b.parent {
            Some(p) => p.to_owned(),
            None => match cur.rfind('_') {
                Some(i) => cur[..i].to_owned(),
                None => "root".to_owned(),
            },
        };
    }
}

/// A substitution's kind (`NFSubstitution` subclasses).
#[derive(Debug, Clone, PartialEq)]
enum SubKind {
    SameValue,
    Multiplier {
        divisor: i64,
    },
    Modulus {
        divisor: i64,
        rule_to_use: Option<usize>,
    },
    IntegralPart,
    FractionalPart {
        by_digits: bool,
        use_spaces: bool,
    },
    AbsoluteValue,
    Numerator {
        denominator: f64,
        with_zeros: bool,
    },
}

/// What a substitution formats with.
#[derive(Debug, Clone)]
enum Target {
    Set(usize),
    Format(Box<NumberFormat>),
}

#[derive(Debug, Clone)]
struct Sub {
    pos: usize,
    kind: SubKind,
    target: Target,
}

/// `PluralFormat` of a `$(ordinal,one{st}other{th})$` rule.
#[derive(Debug, Clone)]
struct Plural {
    ordinal: bool,
    /// (selector, message): `one`, `=1`, ...
    messages: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
struct Rule {
    base: i64,
    radix: i64,
    exponent: i16,
    decimal_point: char,
    text: Vec<char>,
    sub1: Option<Sub>,
    sub2: Option<Sub>,
    plural: Option<Plural>,
}

#[derive(Debug, Clone)]
struct RuleSet {
    name: String,
    rules: Vec<usize>,
    nonnum: [Option<usize>; 6],
    fraction_rules: Vec<usize>,
    fraction: bool,
    public: bool,
    parseable: bool,
}

/// A `RuleBasedNumberFormat`.
#[derive(Debug, Clone)]
pub struct Rbnf {
    locale: String,
    valid: String,
    rules: Vec<Rule>,
    sets: Vec<RuleSet>,
    default_set: Option<usize>,
    default_inf: usize,
    default_nan: usize,
    decimal: char,
}

fn pow(base: i64, exp: i16) -> i64 {
    let mut r: i64 = 1;
    for _ in 0..exp.max(0) {
        r = r.wrapping_mul(base);
    }
    r
}

/// `util64_fromDouble()`.
#[allow(clippy::cast_possible_truncation)]
fn from_double(d: f64) -> i64 {
    if d.is_nan() {
        return 0;
    }
    let d = d.clamp(-MAX_MANTISSA, MAX_MANTISSA);
    let r = d.abs().floor() as i64;
    if d < 0.0 {
        -r
    } else {
        r
    }
}

fn gcd(a: i64, b: i64) -> i64 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn lcm(a: i64, b: i64) -> i64 {
    if a == 0 || b == 0 {
        return 0;
    }
    (a / gcd(a, b)).wrapping_mul(b)
}

/// `PatternProps::isWhiteSpace()`.
fn is_ws(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r' | ' ' | '\u{85}' | '\u{200e}' | '\u{200f}' | '\u{2028}' | '\u{2029}'
    )
}

fn find(hay: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(from.min(hay.len()));
    }
    if hay.len() < needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()] == *needle)
}

fn find_str(hay: &[char], needle: &str, from: usize) -> Option<usize> {
    let n: Vec<char> = needle.chars().collect();
    find(hay, &n, from)
}

/// `RuleBasedNumberFormat::stripWhitespace()`.
fn strip_whitespace(d: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(d.len());
    let mut start = 0;
    while start < d.len() {
        while start < d.len() && is_ws(d[start]) {
            start += 1;
        }
        match d[start..].iter().position(|&c| c == ';') {
            None => {
                out.extend_from_slice(&d[start..]);
                break;
            }
            Some(p) => {
                out.extend_from_slice(&d[start..=start + p]);
                start += p + 1;
            }
        }
    }
    out
}

impl Plural {
    fn parse(ordinal: bool, text: &str) -> Self {
        let cs: Vec<char> = text.chars().collect();
        let mut messages = Vec::new();
        let mut i = 0;
        while i < cs.len() {
            while i < cs.len() && is_ws(cs[i]) {
                i += 1;
            }
            let start = i;
            while i < cs.len() && cs[i] != '{' && !is_ws(cs[i]) {
                i += 1;
            }
            let selector: String = cs[start..i].iter().collect();
            while i < cs.len() && cs[i] != '{' {
                i += 1;
            }
            if i >= cs.len() {
                break;
            }
            i += 1;
            let mut depth = 1;
            let body_start = i;
            while i < cs.len() {
                match cs[i] {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            let body: String = cs[body_start..i.min(cs.len())].iter().collect();
            messages.push((selector, body));
            i += 1;
        }
        Self { ordinal, messages }
    }

    /// `PluralFormat::format(int32_t)`.
    fn format(&self, locale: &str, n: i32) -> String {
        let exact = format!("={n}");
        let keyword = PluralRules::open(locale, i32::from(self.ordinal))
            .and_then(|r| r.select(f64::from(n)))
            .map_or_else(|_| "other".to_owned(), |k| String::from_utf16_lossy(&k));
        let pick = |sel: &str| self.messages.iter().find(|(s, _)| s == sel);
        let msg = pick(&exact)
            .or_else(|| pick(&keyword))
            .or_else(|| pick("other"))
            .map_or("", |(_, m)| m.as_str());
        msg.replace('#', &n.to_string())
    }
}

/// Builds the rule sets from a description (`init()`).
struct Builder<'a> {
    r: &'a mut Rbnf,
}

impl Builder<'_> {
    #[allow(clippy::unused_self)]
    fn new_rule(&mut self, text: &[char]) -> Result<Rule, UErrorCode> {
        let mut rule = Rule {
            base: 0,
            radix: 10,
            exponent: 0,
            decimal_point: '\0',
            text: text.to_vec(),
            sub1: None,
            sub2: None,
            plural: None,
        };
        if !rule.text.is_empty() {
            rule.parse_descriptor()?;
        }
        Ok(rule)
    }

    /// `NFRule::makeRules()`.
    fn make_rules(
        &mut self,
        description: &[char],
        set: usize,
        predecessor: Option<usize>,
    ) -> Result<(), UErrorCode> {
        let mut rule1 = self.new_rule(description)?;
        let desc = rule1.text.clone();
        let brack1 = desc.iter().position(|&c| c == '[');
        let brack2 = brack1.and_then(|_| desc.iter().position(|&c| c == ']'));
        let special = matches!(rule1.base, PROPER_FRACTION | NEGATIVE | INFINITY | NAN);
        let mut rule2: Option<Rule> = None;
        match (brack1, brack2) {
            (Some(b1), Some(b2)) if b1 <= b2 && !special => {
                let is_fraction_set = self.r.sets[set].fraction;
                if (rule1.base > 0 && rule1.base % pow(rule1.radix, rule1.exponent) == 0)
                    || rule1.base == IMPROPER_FRACTION
                    || rule1.base == DEFAULT_RULE
                {
                    let mut r2 = self.new_rule(&[])?;
                    if rule1.base >= 0 {
                        r2.base = rule1.base;
                        if !is_fraction_set {
                            rule1.base += 1;
                        }
                    } else if rule1.base == IMPROPER_FRACTION {
                        r2.base = PROPER_FRACTION;
                    } else if rule1.base == DEFAULT_RULE {
                        r2.base = rule1.base;
                        rule1.base = IMPROPER_FRACTION;
                    }
                    r2.radix = rule1.radix;
                    r2.exponent = rule1.exponent;
                    let mut sbuf: Vec<char> = desc[..b1].to_vec();
                    sbuf.extend_from_slice(&desc[b2 + 1..]);
                    self.extract_substitutions(&mut r2, set, &sbuf, predecessor)?;
                    rule2 = Some(r2);
                }
                let mut sbuf: Vec<char> = desc[..b1].to_vec();
                sbuf.extend_from_slice(&desc[b1 + 1..b2]);
                sbuf.extend_from_slice(&desc[b2 + 1..]);
                self.extract_substitutions(&mut rule1, set, &sbuf, predecessor)?;
            }
            _ => {
                self.extract_substitutions(&mut rule1, set, &desc, predecessor)?;
            }
        }
        if let Some(r2) = rule2 {
            self.add(set, r2);
        }
        self.add(set, rule1);
        Ok(())
    }

    fn add(&mut self, set: usize, rule: Rule) {
        let base = rule.base;
        let point = rule.decimal_point;
        let idx = self.r.rules.len();
        self.r.rules.push(rule);
        let decimal = self.r.decimal;
        let rs = &mut self.r.sets[set];
        if base >= 0 {
            rs.rules.push(idx);
            return;
        }
        // `setNonNumericalRule()`, `setBestFractionRule()`.
        let slot = match base {
            NEGATIVE => NEGATIVE_INDEX,
            IMPROPER_FRACTION => IMPROPER_INDEX,
            PROPER_FRACTION => PROPER_INDEX,
            DEFAULT_RULE => DEFAULT_INDEX,
            INFINITY => INFINITY_INDEX,
            _ => NAN_INDEX,
        };
        if matches!(slot, IMPROPER_INDEX | PROPER_INDEX | DEFAULT_INDEX) {
            rs.fraction_rules.push(idx);
            if rs.nonnum[slot].is_none() || decimal == point {
                rs.nonnum[slot] = Some(idx);
            }
        } else {
            rs.nonnum[slot] = Some(idx);
        }
    }

    /// `NFRule::extractSubstitutions()`.
    fn extract_substitutions(
        &mut self,
        rule: &mut Rule,
        set: usize,
        text: &[char],
        predecessor: Option<usize>,
    ) -> Result<(), UErrorCode> {
        rule.text = text.to_vec();
        rule.sub1 = self.extract_substitution(rule, set, predecessor)?;
        if rule.sub1.is_some() {
            rule.sub2 = self.extract_substitution(rule, set, predecessor)?;
        }
        let start = find_str(&rule.text, "$(", 0);
        let end = start.and_then(|s| find_str(&rule.text, ")$", s));
        if let (Some(s), Some(e)) = (start, end) {
            let comma = find_str(&rule.text, ",", s).ok_or(UErrorCode::PARSE_ERROR)?;
            let ty: String = rule.text[s + 2..comma].iter().collect();
            let ordinal = if ty.starts_with("cardinal") {
                false
            } else if ty.starts_with("ordinal") {
                true
            } else {
                return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
            };
            let body: String = rule.text[comma + 1..e].iter().collect();
            rule.plural = Some(Plural::parse(ordinal, &body));
        }
        Ok(())
    }

    /// `NFRule::extractSubstitution()`.
    fn extract_substitution(
        &mut self,
        rule: &mut Rule,
        set: usize,
        predecessor: Option<usize>,
    ) -> Result<Option<Sub>, UErrorCode> {
        const PREFIXES: [&str; 11] = [
            "<<", "<%", "<#", "<0", ">>", ">%", ">#", ">0", "=%", "=#", "=0",
        ];
        let Some(start) = PREFIXES
            .iter()
            .filter_map(|p| find_str(&rule.text, p, 0))
            .min()
        else {
            return Ok(None);
        };
        let text = &rule.text;
        let end = if find_str(text, ">>>", 0) == Some(start) {
            Some(start + 2)
        } else {
            let c = text[start];
            let e = text[start + 1..]
                .iter()
                .position(|&x| x == c)
                .map(|p| p + start + 1);
            match e {
                Some(e) if c == '<' && e + 1 < text.len() && text[e + 1] == c => Some(e + 1),
                e => e,
            }
        };
        let Some(end) = end else {
            return Ok(None);
        };
        let token: Vec<char> = text[start..=end].to_vec();
        let sub = self.make_substitution(start, rule, predecessor, set, &token)?;
        rule.text.drain(start..=end);
        Ok(sub)
    }

    /// `NFSubstitution::makeSubstitution()`.
    fn make_substitution(
        &mut self,
        pos: usize,
        rule: &Rule,
        predecessor: Option<usize>,
        set: usize,
        token: &[char],
    ) -> Result<Option<Sub>, UErrorCode> {
        let Some(&first) = token.first() else {
            return Ok(None);
        };
        let fraction_rule = matches!(
            rule.base,
            IMPROPER_FRACTION | PROPER_FRACTION | DEFAULT_RULE
        );
        let is_fraction_set = self.r.sets[set].fraction;
        let token_str: String = token.iter().collect();
        let divisor = || -> Result<i64, UErrorCode> {
            let d = pow(rule.radix, rule.exponent);
            if d == 0 {
                Err(UErrorCode::PARSE_ERROR)
            } else {
                Ok(d)
            }
        };
        let (kind, own) = match first {
            '<' => {
                if rule.base == NEGATIVE {
                    return Err(UErrorCode::PARSE_ERROR);
                } else if fraction_rule {
                    (SubKind::IntegralPart, set)
                } else if is_fraction_set {
                    let with_zeros = token_str.ends_with("<<");
                    #[allow(clippy::cast_precision_loss)]
                    let kind = SubKind::Numerator {
                        denominator: rule.base as f64,
                        with_zeros,
                    };
                    let own = self.r.default_set.unwrap_or(set);
                    let desc: Vec<char> = if with_zeros {
                        token[..token.len() - 1].to_vec()
                    } else {
                        token.to_vec()
                    };
                    let target = self.target(&desc, own)?;
                    return Ok(Some(Sub { pos, kind, target }));
                } else {
                    (
                        SubKind::Multiplier {
                            divisor: divisor()?,
                        },
                        set,
                    )
                }
            }
            '>' => {
                if rule.base == NEGATIVE {
                    (SubKind::AbsoluteValue, set)
                } else if fraction_rule {
                    let target = self.target(token, set)?;
                    let same = matches!(target, Target::Set(s) if s == set);
                    let by_digits = token_str == ">>" || token_str == ">>>" || same;
                    if !by_digits {
                        if let Target::Set(s) = target {
                            self.r.sets[s].fraction = true;
                        }
                    }
                    let kind = SubKind::FractionalPart {
                        by_digits,
                        use_spaces: token_str != ">>>",
                    };
                    return Ok(Some(Sub { pos, kind, target }));
                } else if is_fraction_set {
                    return Err(UErrorCode::PARSE_ERROR);
                } else {
                    let rule_to_use = (token_str == ">>>").then_some(predecessor).flatten();
                    (
                        SubKind::Modulus {
                            divisor: divisor()?,
                            rule_to_use,
                        },
                        set,
                    )
                }
            }
            '=' => {
                if token_str == "==" {
                    // `SameValueSubstitution` refuses "==".
                    let _ = self.target(token, set)?;
                    return Err(UErrorCode::PARSE_ERROR);
                }
                (SubKind::SameValue, set)
            }
            _ => return Err(UErrorCode::PARSE_ERROR),
        };
        let target = self.target(token, own)?;
        Ok(Some(Sub { pos, kind, target }))
    }

    /// The `NFSubstitution` constructor: what the token's inside names.
    fn target(&mut self, token: &[char], own: usize) -> Result<Target, UErrorCode> {
        let inner: &[char] = if token.len() >= 2 && token[0] == token[token.len() - 1] {
            &token[1..token.len() - 1]
        } else if token.is_empty() {
            token
        } else {
            return Err(UErrorCode::PARSE_ERROR);
        };
        match inner.first() {
            None | Some('>') => Ok(Target::Set(own)),
            Some('%') => {
                let name: String = inner.iter().collect();
                self.r
                    .find_set(&name)
                    .map(Target::Set)
                    .ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)
            }
            Some('#' | '0') => {
                let pattern: Vec<u16> = inner.iter().collect::<String>().encode_utf16().collect();
                let nf = NumberFormat::open(0, Some(&pattern), &self.r.locale).map_err(|e| e.0)?;
                Ok(Target::Format(Box::new(nf)))
            }
            _ => Err(UErrorCode::PARSE_ERROR),
        }
    }

    /// `NFRuleSet::parseRules()`.
    fn parse_rules(&mut self, set: usize, description: &[char]) -> Result<(), UErrorCode> {
        let mut old = 0;
        while old < description.len() {
            let p = description[old..]
                .iter()
                .position(|&c| c == ';')
                .map_or(description.len(), |p| p + old);
            let predecessor = self.r.sets[set].rules.last().copied();
            self.make_rules(&description[old..p], set, predecessor)?;
            old = p + 1;
        }
        let mut default_base: i64 = 0;
        let fraction = self.r.sets[set].fraction;
        let ids = self.r.sets[set].rules.clone();
        for id in ids {
            let rule = &mut self.r.rules[id];
            if rule.base == 0 {
                rule.set_base_value(default_base);
            } else {
                if rule.base < default_base {
                    return Err(UErrorCode::PARSE_ERROR);
                }
                default_base = rule.base;
            }
            if !fraction {
                default_base += 1;
            }
        }
        Ok(())
    }
}

impl Rule {
    /// `NFRule::parseRuleDescriptor()`.
    fn parse_descriptor(&mut self) -> Result<(), UErrorCode> {
        let text = std::mem::take(&mut self.text);
        let mut rest: &[char] = &text;
        if let Some(colon) = text.iter().position(|&c| c == ':') {
            let descriptor = &text[..colon];
            let mut p = colon + 1;
            while p < text.len() && is_ws(text[p]) {
                p += 1;
            }
            rest = &text[p..];
            let first = descriptor.first().copied().unwrap_or(' ');
            let last = descriptor.last().copied().unwrap_or(' ');
            if first.is_ascii_digit() && last != 'x' {
                let mut val: i64 = 0;
                let mut i = 0;
                let mut c = ' ';
                while i < descriptor.len() {
                    c = descriptor[i];
                    if let Some(d) = c.to_digit(10) {
                        val = val.wrapping_mul(10).wrapping_add(i64::from(d));
                    } else if c == '/' || c == '>' {
                        break;
                    } else if !(is_ws(c) || c == ',' || c == '.') {
                        return Err(UErrorCode::PARSE_ERROR);
                    }
                    i += 1;
                }
                self.set_base_value(val);
                if c == '/' {
                    val = 0;
                    i += 1;
                    while i < descriptor.len() {
                        c = descriptor[i];
                        if let Some(d) = c.to_digit(10) {
                            val = val.wrapping_mul(10).wrapping_add(i64::from(d));
                        } else if c == '>' {
                            break;
                        } else if !(is_ws(c) || c == ',' || c == '.') {
                            return Err(UErrorCode::PARSE_ERROR);
                        }
                        i += 1;
                    }
                    self.radix = val;
                    if self.radix == 0 {
                        return Err(UErrorCode::PARSE_ERROR);
                    }
                    self.exponent = self.expected_exponent();
                }
                if c == '>' {
                    while i < descriptor.len() {
                        if descriptor[i] == '>' && self.exponent > 0 {
                            self.exponent -= 1;
                        } else {
                            return Err(UErrorCode::PARSE_ERROR);
                        }
                        i += 1;
                    }
                }
            } else if descriptor.starts_with(&['-', 'x']) {
                self.base = NEGATIVE;
            } else if descriptor.len() == 3 {
                let s: String = descriptor.iter().collect();
                if first == '0' && last == 'x' {
                    self.base = PROPER_FRACTION;
                    self.decimal_point = descriptor[1];
                } else if first == 'x' && last == 'x' {
                    self.base = IMPROPER_FRACTION;
                    self.decimal_point = descriptor[1];
                } else if first == 'x' && last == '0' {
                    self.base = DEFAULT_RULE;
                    self.decimal_point = descriptor[1];
                } else if s == "NaN" {
                    self.base = NAN;
                } else if s == "Inf" {
                    self.base = INFINITY;
                }
            }
        }
        let rest = if rest.first() == Some(&'\'') {
            &rest[1..]
        } else {
            rest
        };
        self.text = rest.to_vec();
        Ok(())
    }

    /// `NFRule::setBaseValue()`.
    fn set_base_value(&mut self, v: i64) {
        self.base = v;
        self.radix = 10;
        if v >= 1 {
            self.exponent = self.expected_exponent();
            let divisor = pow(self.radix, self.exponent);
            for sub in [&mut self.sub1, &mut self.sub2].into_iter().flatten() {
                match &mut sub.kind {
                    SubKind::Multiplier { divisor: d } | SubKind::Modulus { divisor: d, .. } => {
                        *d = divisor;
                    }
                    _ => {}
                }
            }
        } else {
            self.exponent = 0;
        }
    }

    /// `NFRule::expectedExponent()`.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    fn expected_exponent(&self) -> i16 {
        if self.radix == 0 || self.base < 1 {
            return 0;
        }
        let mut r = ((self.base as f64).ln() / (self.radix as f64).ln()) as i16;
        if pow(self.radix, r + 1) <= self.base {
            r += 1;
        }
        r
    }

    fn divisor(&self) -> i64 {
        pow(self.radix, self.exponent)
    }

    /// `NFRule::shouldRollBack()`.
    fn should_roll_back(&self, n: i64) -> bool {
        let modulus = [&self.sub1, &self.sub2]
            .into_iter()
            .flatten()
            .any(|s| matches!(s.kind, SubKind::Modulus { .. }));
        if modulus {
            let re = self.divisor();
            re != 0 && n % re == 0 && self.base % re != 0
        } else {
            false
        }
    }

    fn plural_bounds(&self) -> Option<(usize, usize)> {
        let s = find_str(&self.text, "$(", 0)?;
        let e = find_str(&self.text, ")$", s)?;
        Some((s, e))
    }
}

/// The value a substitution parsed.
type Parse = Option<(f64, usize)>;

impl Sub {
    fn transform_i64(&self, n: i64) -> i64 {
        match self.kind {
            SubKind::SameValue | SubKind::IntegralPart => n,
            SubKind::Multiplier { divisor } => n / divisor,
            SubKind::Modulus { divisor, .. } => n % divisor,
            SubKind::FractionalPart { .. } => 0,
            SubKind::AbsoluteValue => n.wrapping_abs(),
            SubKind::Numerator { denominator, .. } => n.wrapping_mul(from_double(denominator)),
        }
    }

    #[allow(clippy::cast_precision_loss)]
    fn transform_f64(&self, n: f64) -> f64 {
        match self.kind {
            SubKind::SameValue => n,
            SubKind::Multiplier { divisor } => {
                let floor = match &self.target {
                    Target::Set(_) => true,
                    Target::Format(nf) => nf.max_fraction_digits() == 0,
                };
                if floor {
                    (n / divisor as f64).floor()
                } else {
                    n / divisor as f64
                }
            }
            SubKind::Modulus { divisor, .. } => n % divisor as f64,
            SubKind::IntegralPart => n.floor(),
            SubKind::FractionalPart { .. } => n - n.floor(),
            SubKind::AbsoluteValue => n.abs(),
            SubKind::Numerator { denominator, .. } => (n * denominator + 0.5).floor(),
        }
    }

    /// `calcUpperBound()`.
    #[allow(clippy::cast_precision_loss)]
    fn upper_bound(&self, old: f64) -> f64 {
        match self.kind {
            SubKind::SameValue => old,
            SubKind::Multiplier { divisor } | SubKind::Modulus { divisor, .. } => divisor as f64,
            SubKind::IntegralPart | SubKind::AbsoluteValue => f64::MAX,
            SubKind::FractionalPart { .. } => 0.0,
            SubKind::Numerator { denominator, .. } => denominator,
        }
    }

    /// `composeRuleValue()`.
    #[allow(clippy::cast_precision_loss)]
    fn compose(&self, new: f64, old: f64) -> f64 {
        match self.kind {
            SubKind::SameValue => new,
            SubKind::Multiplier { divisor } => new * divisor as f64,
            SubKind::Modulus { divisor, .. } => old - old % divisor as f64 + new,
            SubKind::IntegralPart | SubKind::FractionalPart { .. } => new + old,
            SubKind::AbsoluteValue => -new,
            SubKind::Numerator { .. } => new / old,
        }
    }

    /// The token `toString()` prints.
    fn token(&self, r: &Rbnf) -> String {
        let c = match self.kind {
            SubKind::SameValue => '=',
            SubKind::Multiplier { .. } | SubKind::IntegralPart | SubKind::Numerator { .. } => '<',
            _ => '>',
        };
        if matches!(
            self.kind,
            SubKind::Modulus {
                rule_to_use: Some(_),
                ..
            }
        ) {
            return ">>>".to_owned();
        }
        let inner = match &self.target {
            Target::Set(s) => r.sets[*s].name.clone(),
            Target::Format(nf) => nf.pattern_string(),
        };
        format!("{c}{inner}{c}")
    }
}

fn insert(buf: &mut Vec<char>, pos: usize, s: &[char]) {
    let pos = pos.min(buf.len());
    buf.splice(pos..pos, s.iter().copied());
}

fn insert_str(buf: &mut Vec<char>, pos: usize, s: &str) {
    let v: Vec<char> = s.chars().collect();
    insert(buf, pos, &v);
}

impl Rbnf {
    /// `RuleBasedNumberFormat(tag, locale)` and
    /// `RuleBasedNumberFormat(rules, locale)`.
    #[allow(clippy::needless_pass_by_value)] // callers build the kind in place
    pub fn open(kind: RbnfKind, locale: &str) -> Result<Self, UErrorCode> {
        let (valid, rules) = match &kind {
            RbnfKind::Rules(text) => (locale.to_owned(), text.clone()),
            k => {
                let tag = match k {
                    RbnfKind::Spellout => "SpelloutRules",
                    RbnfKind::Ordinal => "OrdinalRules",
                    RbnfKind::Duration => "DurationRules",
                    _ => "NumberingSystemRules",
                };
                let (valid, r) =
                    find_rules(locale, tag).ok_or(UErrorCode::MISSING_RESOURCE_ERROR)?;
                (valid, r.to_owned())
            }
        };
        let data = LocaleData::get(locale);
        let decimal = data.symbols[sym::DECIMAL].chars().next().unwrap_or('.');
        let mut r = Self {
            locale: locale.to_owned(),
            valid,
            rules: Vec::new(),
            sets: Vec::new(),
            default_set: None,
            default_inf: 0,
            default_nan: 0,
            decimal,
        };
        let inf: Vec<char> = format!("Inf: {}", data.symbols[sym::INFINITY])
            .chars()
            .collect();
        let nan: Vec<char> = format!("NaN: {}", data.symbols[sym::NAN]).chars().collect();
        let mut b = Builder { r: &mut r };
        let inf = b.new_rule(&inf)?;
        let nan = b.new_rule(&nan)?;
        r.default_inf = r.rules.len();
        r.rules.push(inf);
        r.default_nan = r.rules.len();
        r.rules.push(nan);
        r.init(&rules)?;
        Ok(r)
    }

    /// `RuleBasedNumberFormat::init()`.
    fn init(&mut self, rules: &str) -> Result<(), UErrorCode> {
        let description: Vec<char> = rules.chars().collect();
        if description.is_empty() {
            return Err(UErrorCode::MEMORY_ALLOCATION_ERROR);
        }
        let mut description = strip_whitespace(&description);
        if let Some(lp) = find_str(&description, "%%lenient-parse:", 0) {
            if lp == 0 || description[lp - 1] == ';' {
                let end = find_str(&description, ";%", lp).unwrap_or(description.len() - 1);
                description.drain(lp..=end.min(description.len() - 1));
            }
        }
        let mut pieces: Vec<Vec<char>> = Vec::new();
        let mut start = 0;
        while let Some(p) = find_str(&description, ";%", start) {
            pieces.push(description[start..=p].to_vec());
            start = p + 1;
        }
        pieces.push(description[start..].to_vec());
        let mut bodies = Vec::with_capacity(pieces.len());
        for piece in pieces {
            if piece.is_empty() {
                return Err(UErrorCode::PARSE_ERROR);
            }
            let (mut name, body): (String, Vec<char>) = if piece[0] == '%' {
                let colon = piece
                    .iter()
                    .position(|&c| c == ':')
                    .ok_or(UErrorCode::PARSE_ERROR)?;
                let mut p = colon + 1;
                while p < piece.len() && is_ws(piece[p]) {
                    p += 1;
                }
                (piece[..colon].iter().collect(), piece[p..].to_vec())
            } else {
                ("%default".to_owned(), piece)
            };
            if body.is_empty() {
                return Err(UErrorCode::PARSE_ERROR);
            }
            let public = !name.starts_with("%%");
            let mut parseable = true;
            if name.ends_with("@noparse") {
                parseable = false;
                name.truncate(name.len() - 8);
            }
            self.sets.push(RuleSet {
                name,
                rules: Vec::new(),
                nonnum: [None; 6],
                fraction_rules: Vec::new(),
                fraction: false,
                public,
                parseable,
            });
            bodies.push(body);
        }
        self.init_default_set();
        let mut b = Builder { r: self };
        for (i, body) in bodies.iter().enumerate() {
            b.parse_rules(i, body)?;
        }
        Ok(())
    }

    /// `initDefaultRuleSet()`.
    fn init_default_set(&mut self) {
        self.default_set = None;
        if self.sets.is_empty() {
            return;
        }
        for (i, s) in self.sets.iter().enumerate() {
            if matches!(
                s.name.as_str(),
                "%spellout-numbering" | "%digits-ordinal" | "%duration"
            ) {
                self.default_set = Some(i);
                return;
            }
        }
        let mut p = self.sets.len() - 1;
        self.default_set = Some(p);
        if !self.sets[p].public {
            while p > 0 {
                p -= 1;
                if self.sets[p].public {
                    self.default_set = Some(p);
                    break;
                }
            }
        }
    }

    fn find_set(&self, name: &str) -> Option<usize> {
        self.sets.iter().position(|s| s.name == name)
    }

    /// The bundle locale the rules came from.
    pub fn valid_locale(&self) -> &str {
        &self.valid
    }

    /// `getDefaultRuleSetName()`.
    pub fn default_ruleset(&self) -> String {
        match self.default_set {
            Some(i) if self.sets[i].public => self.sets[i].name.clone(),
            _ => String::new(),
        }
    }

    /// The public rule sets, each followed by `;` (`UNUM_PUBLIC_RULESETS`).
    pub fn public_rulesets(&self) -> String {
        self.sets
            .iter()
            .filter(|s| s.public)
            .fold(String::new(), |mut out, s| {
                out.push_str(&s.name);
                out.push(';');
                out
            })
    }

    /// `setDefaultRuleSet()`.
    pub fn set_default_ruleset(&mut self, name: &str) -> Result<(), UErrorCode> {
        if name.is_empty() {
            self.init_default_set();
            return Ok(());
        }
        if name.starts_with("%%") {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let i = self
            .find_set(name)
            .ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        self.default_set = Some(i);
        Ok(())
    }

    /// `getRules()`.
    pub fn rules(&self) -> String {
        let mut out = String::new();
        for s in &self.sets {
            out.push_str(&s.name);
            out.push_str(":\n");
            for &r in &s.rules {
                self.append_rule_text(r, &mut out);
                out.push('\n');
            }
            for (slot, rule) in s.nonnum.iter().enumerate() {
                let Some(rule) = *rule else { continue };
                if matches!(slot, IMPROPER_INDEX | PROPER_INDEX | DEFAULT_INDEX) {
                    let base = self.rules[rule].base;
                    for &f in &s.fraction_rules {
                        if self.rules[f].base == base {
                            self.append_rule_text(f, &mut out);
                            out.push('\n');
                        }
                    }
                } else {
                    self.append_rule_text(rule, &mut out);
                    out.push('\n');
                }
            }
        }
        out
    }

    /// `NFRule::_appendRuleText()`.
    fn append_rule_text(&self, id: usize, out: &mut String) {
        let rule = &self.rules[id];
        let point = if rule.decimal_point == '\0' {
            '.'
        } else {
            rule.decimal_point
        };
        match rule.base {
            NEGATIVE => out.push_str("-x"),
            IMPROPER_FRACTION => {
                out.push('x');
                out.push(point);
                out.push('x');
            }
            PROPER_FRACTION => {
                out.push('0');
                out.push(point);
                out.push('x');
            }
            DEFAULT_RULE => {
                out.push('x');
                out.push(point);
                out.push('0');
            }
            INFINITY => out.push_str("Inf"),
            NAN => out.push_str("NaN"),
            _ => {
                out.push_str(&rule.base.to_string());
                if rule.radix != 10 {
                    out.push('/');
                    out.push_str(&rule.radix.to_string());
                }
                for _ in 0..(rule.expected_exponent() - rule.exponent).max(0) {
                    out.push('>');
                }
            }
        }
        out.push_str(": ");
        if rule.text.first() == Some(&' ') && rule.sub1.as_ref().is_none_or(|s| s.pos != 0) {
            out.push('\'');
        }
        let mut text = rule.text.clone();
        if let Some(s) = &rule.sub2 {
            insert_str(&mut text, s.pos, &s.token(self));
        }
        if let Some(s) = &rule.sub1 {
            insert_str(&mut text, s.pos, &s.token(self));
        }
        out.extend(text);
        out.push(';');
    }

    // ---- formatting ----

    /// `format(int64_t)` with the default rule set.
    pub fn format_i64(&self, n: i64) -> Result<String, UErrorCode> {
        let Some(set) = self.default_set else {
            return Ok(String::new());
        };
        if n == i64::MIN {
            let nf = NumberFormat::open(1, None, &self.locale).map_err(|e| e.0)?;
            return Ok(String::from_utf16_lossy(&nf.format_i64(n)?));
        }
        let mut buf = Vec::new();
        self.set_format_i64(set, n, &mut buf, 0, 0);
        Ok(buf.into_iter().collect())
    }

    /// `format(double)` with the default rule set, rounded to
    /// `max_frac` digits unless the mode is `UNNECESSARY`.
    pub fn format_f64(&self, n: f64, max_frac: i32, mode: i32) -> Result<String, UErrorCode> {
        let Some(set) = self.default_set else {
            return Ok(String::new());
        };
        let mut n = n;
        if mode != 7 && n.is_finite() {
            if let Some(mut d) = shortest(n) {
                let neg = n.is_sign_negative();
                let mag = i16::try_from(-max_frac.clamp(0, 16000)).unwrap_or(0);
                d.round_with_mode(mag, rounding_mode(mode));
                n = d.to_string().parse().unwrap_or(n);
                if neg && n == 0.0 {
                    n = -0.0;
                }
            }
        }
        let mut buf = Vec::new();
        self.set_format_f64(set, n, &mut buf, 0, 0);
        Ok(buf.into_iter().collect())
    }

    /// `NFRuleSet::format(int64_t)`.
    fn set_format_i64(&self, set: usize, n: i64, buf: &mut Vec<char>, pos: usize, depth: u32) {
        if depth >= RECURSION_LIMIT {
            return;
        }
        if let Some(rule) = self.find_normal_rule(set, n) {
            self.rule_format_i64(rule, n, buf, pos, depth + 1);
        }
    }

    /// `NFRuleSet::format(double)`.
    fn set_format_f64(&self, set: usize, n: f64, buf: &mut Vec<char>, pos: usize, depth: u32) {
        if depth >= RECURSION_LIMIT {
            return;
        }
        if let Some(rule) = self.find_double_rule(set, n) {
            self.rule_format_f64(rule, n, buf, pos, depth + 1);
        }
    }

    /// `findDoubleRule()`.
    #[allow(clippy::float_cmp)] // ICU's exact tests for an integral value
    fn find_double_rule(&self, set: usize, n: f64) -> Option<usize> {
        let s = &self.sets[set];
        if s.fraction {
            return self.find_fraction_rule(set, n);
        }
        if n.is_nan() {
            return Some(s.nonnum[NAN_INDEX].unwrap_or(self.default_nan));
        }
        let mut n = n;
        if n < 0.0 {
            if let Some(r) = s.nonnum[NEGATIVE_INDEX] {
                return Some(r);
            }
            n = -n;
        }
        if n.is_infinite() {
            return Some(s.nonnum[INFINITY_INDEX].unwrap_or(self.default_inf));
        }
        if n != n.floor() {
            if n < 1.0 {
                if let Some(r) = s.nonnum[PROPER_INDEX] {
                    return Some(r);
                }
            }
            if let Some(r) = s.nonnum[IMPROPER_INDEX] {
                return Some(r);
            }
        }
        if let Some(r) = s.nonnum[DEFAULT_INDEX] {
            return Some(r);
        }
        self.find_normal_rule(set, from_double(n + 0.5))
    }

    /// `findNormalRule()`.
    #[allow(clippy::cast_precision_loss)]
    fn find_normal_rule(&self, set: usize, n: i64) -> Option<usize> {
        let s = &self.sets[set];
        if s.fraction {
            return self.find_fraction_rule(set, n as f64);
        }
        let mut n = n;
        if n < 0 {
            if let Some(r) = s.nonnum[NEGATIVE_INDEX] {
                return Some(r);
            }
            n = n.wrapping_neg();
        }
        let rules = &s.rules;
        if rules.is_empty() {
            return s.nonnum[DEFAULT_INDEX];
        }
        let (mut lo, mut hi) = (0usize, rules.len());
        while lo < hi {
            let mid = usize::midpoint(lo, hi);
            match self.rules[rules[mid]].base.cmp(&n) {
                std::cmp::Ordering::Equal => return Some(rules[mid]),
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Less => lo = mid + 1,
            }
        }
        if hi == 0 {
            return None;
        }
        let mut result = rules[hi - 1];
        if self.rules[result].should_roll_back(n) {
            if hi == 1 {
                return None;
            }
            result = rules[hi - 2];
        }
        Some(result)
    }

    /// `findFractionRuleSetRule()`.
    #[allow(clippy::cast_precision_loss)]
    fn find_fraction_rule(&self, set: usize, n: f64) -> Option<usize> {
        let rules = &self.sets[set].rules;
        let first = *rules.first()?;
        let mut lcm_v = self.rules[first].base;
        for &r in &rules[1..] {
            lcm_v = lcm(lcm_v, self.rules[r].base);
        }
        if lcm_v == 0 {
            return Some(first);
        }
        let numerator = from_double(n * lcm_v as f64 + 0.5);
        let mut difference = from_double(MAX_MANTISSA);
        let mut winner = 0;
        for (i, &r) in rules.iter().enumerate() {
            let mut temp = numerator.wrapping_mul(self.rules[r].base) % lcm_v;
            if lcm_v - temp < temp {
                temp = lcm_v - temp;
            }
            if temp < difference {
                difference = temp;
                winner = i;
                if difference == 0 {
                    break;
                }
            }
        }
        if winner + 1 < rules.len()
            && self.rules[rules[winner + 1]].base == self.rules[rules[winner]].base
        {
            let v = self.rules[rules[winner]].base as f64 * n;
            if !(0.5..2.0).contains(&v) {
                winner += 1;
            }
        }
        Some(rules[winner])
    }

    /// Inserts a rule's text (with its plural part formatted) and returns
    /// the shift for substitutions after the plural part.
    fn insert_rule_text(
        &self,
        rule: &Rule,
        plural_value: impl FnOnce() -> i32,
        buf: &mut Vec<char>,
        pos: usize,
    ) -> (usize, isize) {
        #[allow(clippy::single_match_else)]
        match (&rule.plural, rule.plural_bounds()) {
            (Some(pl), Some((ps, pe))) => {
                let initial = buf.len();
                if pe + 2 <= rule.text.len() {
                    insert(buf, pos, &rule.text[pe + 2..]);
                }
                insert_str(buf, pos, &pl.format(&self.locale, plural_value()));
                if ps > 0 {
                    insert(buf, pos, &rule.text[..ps]);
                }
                let added = buf.len() - initial;
                let offset = rule.text.len().cast_signed() - added.cast_signed();
                (ps, offset)
            }
            _ => {
                insert(buf, pos, &rule.text);
                (rule.text.len(), 0)
            }
        }
    }

    /// The base position ICU hands a substitution: `pos - lengthOffset`
    /// for one after the plural part. It may be negative; only the sum
    /// with the substitution's own offset is a position.
    fn sub_pos(pos: usize, sub: &Sub, plural_start: usize, offset: isize) -> isize {
        pos.cast_signed() - if sub.pos > plural_start { offset } else { 0 }
    }

    /// `_pos + this->pos`, pinned at the start as `UnicodeString::insert`
    /// pins it.
    fn sub_at(pos: isize, sub: &Sub) -> usize {
        (pos + sub.pos.cast_signed()).max(0).cast_unsigned()
    }

    /// `NFRule::doFormat(int64_t)`.
    #[allow(clippy::cast_possible_truncation)]
    fn rule_format_i64(&self, id: usize, n: i64, buf: &mut Vec<char>, pos: usize, depth: u32) {
        let rule = &self.rules[id];
        let divisor = rule.divisor();
        let (ps, offset) = self.insert_rule_text(
            rule,
            || {
                if divisor == 0 {
                    0
                } else {
                    (n / divisor) as i32
                }
            },
            buf,
            pos,
        );
        if let Some(s) = &rule.sub2 {
            self.sub_format_i64(s, n, buf, Self::sub_pos(pos, s, ps, offset), depth);
        }
        if let Some(s) = &rule.sub1 {
            self.sub_format_i64(s, n, buf, Self::sub_pos(pos, s, ps, offset), depth);
        }
    }

    /// `NFRule::doFormat(double)`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    fn rule_format_f64(&self, id: usize, n: f64, buf: &mut Vec<char>, pos: usize, depth: u32) {
        let rule = &self.rules[id];
        let divisor = rule.divisor() as f64;
        let (ps, offset) = self.insert_rule_text(
            rule,
            || {
                if (0.0..1.0).contains(&n) {
                    (n * divisor).round() as i32
                } else {
                    (n / divisor) as i32
                }
            },
            buf,
            pos,
        );
        if let Some(s) = &rule.sub2 {
            self.sub_format_f64(s, n, buf, Self::sub_pos(pos, s, ps, offset), depth);
        }
        if let Some(s) = &rule.sub1 {
            self.sub_format_f64(s, n, buf, Self::sub_pos(pos, s, ps, offset), depth);
        }
    }

    /// `doSubstitution(int64_t)`.
    #[allow(clippy::cast_precision_loss)]
    fn sub_format_i64(&self, sub: &Sub, n: i64, buf: &mut Vec<char>, pos: isize, depth: u32) {
        let at = Self::sub_at(pos, sub);
        match sub.kind {
            SubKind::FractionalPart { .. } | SubKind::Numerator { .. } => return,
            SubKind::Modulus {
                rule_to_use: Some(r),
                ..
            } => {
                self.rule_format_i64(r, sub.transform_i64(n), buf, at, depth);
                return;
            }
            _ => {}
        }
        match &sub.target {
            Target::Set(s) => self.set_format_i64(*s, sub.transform_i64(n), buf, at, depth),
            Target::Format(nf) => {
                let text = if n <= MAX_INT64_IN_DOUBLE {
                    let mut d = sub.transform_f64(n as f64);
                    if nf.max_fraction_digits() == 0 {
                        d = d.floor();
                    }
                    nf.format_f64_string(d)
                } else {
                    nf.format_i64_string(sub.transform_i64(n))
                };
                insert_str(buf, at, &text);
            }
        }
    }

    /// `doSubstitution(double)`.
    #[allow(clippy::float_cmp)] // ICU's exact tests for an integral value
    fn sub_format_f64(&self, sub: &Sub, n: f64, buf: &mut Vec<char>, pos: isize, depth: u32) {
        let at = Self::sub_at(pos, sub);
        match sub.kind {
            SubKind::Modulus {
                rule_to_use: Some(r),
                ..
            } => {
                self.rule_format_f64(r, sub.transform_f64(n), buf, at, depth);
                return;
            }
            SubKind::FractionalPart {
                by_digits: true,
                use_spaces,
            } => {
                let Target::Set(set) = sub.target else { return };
                let digits = shortest(n)
                    .map(|d| {
                        let s = d.absolute.to_string();
                        s.split_once('.')
                            .map(|(_, f)| f.to_owned())
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                let mut pad = false;
                for b in digits.bytes().rev() {
                    if pad && use_spaces {
                        insert(buf, at, &[' ']);
                    } else {
                        pad = true;
                    }
                    self.set_format_i64(set, i64::from(b - b'0'), buf, at, depth);
                }
                if !pad {
                    self.set_format_i64(set, 0, buf, at, depth);
                }
                return;
            }
            SubKind::Numerator {
                denominator,
                with_zeros,
            } => {
                let d = sub.transform_f64(n);
                let long = from_double(d);
                let mut apos = pos;
                if let (true, Target::Set(set)) = (with_zeros, &sub.target) {
                    let mut nf = long;
                    let len = buf.len();
                    loop {
                        nf = nf.wrapping_mul(10);
                        #[allow(clippy::cast_precision_loss)]
                        if (nf as f64) >= denominator {
                            break;
                        }
                        insert(buf, Self::sub_at(apos, sub), &[' ']);
                        self.set_format_i64(*set, 0, buf, Self::sub_at(apos, sub), depth);
                    }
                    apos += (buf.len() - len).cast_signed();
                }
                #[allow(clippy::cast_precision_loss)]
                match &sub.target {
                    Target::Set(set) if d == long as f64 => {
                        self.set_format_i64(*set, long, buf, Self::sub_at(apos, sub), depth);
                    }
                    Target::Set(set) => {
                        self.set_format_f64(*set, d, buf, Self::sub_at(apos, sub), depth);
                    }
                    Target::Format(nf) => {
                        insert_str(buf, Self::sub_at(apos, sub), &nf.format_f64_string(d));
                    }
                }
                return;
            }
            _ => {}
        }
        let d = sub.transform_f64(n);
        if d.is_infinite() {
            if let Target::Set(set) = sub.target {
                if let Some(r) = self.find_double_rule(set, f64::INFINITY) {
                    self.rule_format_f64(r, d, buf, at, depth);
                }
            }
            return;
        }
        match &sub.target {
            Target::Set(set) if d == d.floor() => {
                self.set_format_i64(*set, from_double(d), buf, at, depth);
            }
            Target::Set(set) => self.set_format_f64(*set, d, buf, at, depth),
            Target::Format(nf) => insert_str(buf, at, &nf.format_f64_string(d)),
        }
    }

    // ---- parsing ----

    /// `RuleBasedNumberFormat::parse()`: the value and the end of the
    /// longest match from `start`.
    pub fn parse(
        &self,
        text: &[(char, usize)],
        start: usize,
        _lenient: bool,
    ) -> Result<(f64, usize), UErrorCode> {
        let work: Vec<char> = text[start.min(text.len())..]
            .iter()
            .map(|&(c, _)| c)
            .collect();
        let mut best: Parse = None;
        for (i, s) in self.sets.iter().enumerate() {
            if !(s.public && s.parseable) {
                continue;
            }
            if let Some((v, end)) = self.set_parse(i, &work, f64::MAX, 0) {
                if end > best.map_or(0, |b| b.1) {
                    best = Some((v, end));
                    if end == work.len() {
                        break;
                    }
                }
            }
        }
        match best {
            Some((v, end)) if end > 0 => Ok((v, start + end)),
            _ => Err(UErrorCode::PARSE_ERROR),
        }
    }

    /// `NFRuleSet::parse()`: the value and how many characters matched.
    fn set_parse(&self, set: usize, text: &[char], upper: f64, mask: u32) -> Parse {
        if text.is_empty() {
            return None;
        }
        let s = &self.sets[set];
        let mut mask = mask;
        let mut best: Parse = None;
        for (i, r) in s.nonnum.iter().enumerate() {
            let Some(r) = *r else { continue };
            if (mask >> i) & 1 != 0 {
                continue;
            }
            mask |= 1 << i;
            if let Some((v, end)) = self.rule_parse(r, text, false, upper, mask) {
                if end > best.map_or(0, |b| b.1) {
                    best = Some((v, end));
                }
            }
        }
        let ub = from_double(upper);
        for &r in s.rules.iter().rev() {
            if best.map_or(0, |b| b.1) >= text.len() {
                break;
            }
            if !s.fraction && self.rules[r].base >= ub {
                continue;
            }
            if let Some((v, end)) = self.rule_parse(r, text, s.fraction, upper, mask) {
                if end > best.map_or(0, |b| b.1) {
                    best = Some((v, end));
                }
            }
        }
        best
    }

    /// `NFRule::doParse()`.
    #[allow(clippy::cast_precision_loss)]
    fn rule_parse(&self, id: usize, text: &[char], fraction: bool, upper: f64, mask: u32) -> Parse {
        let rule = &self.rules[id];
        let len = rule.text.len();
        let sub1_pos = rule.sub1.as_ref().map_or(len, |s| s.pos);
        let sub2_pos = rule.sub2.as_ref().map_or(len, |s| s.pos);
        let prefix = &rule.text[..sub1_pos];
        let mut work: &[char] = text;
        let mut pp = 0;
        if !prefix.is_empty() && work.starts_with(prefix) {
            pp = prefix.len();
            work = &work[prefix.len()..];
        }
        let prefix_len = text.len() - work.len();
        if pp == 0 && sub1_pos != 0 {
            return None;
        }
        if rule.base == INFINITY {
            return Some((f64::INFINITY, pp));
        }
        if rule.base == NAN {
            return Some((f64::NAN, pp));
        }
        let mut hwm = 0;
        let mut result = 0.0;
        let mut start = 0;
        let base = if rule.base <= 0 {
            0.0
        } else {
            rule.base as f64
        };
        loop {
            let delim1 = &rule.text[sub1_pos..sub2_pos.max(sub1_pos)];
            let (partial, p1) = self.match_to_delimiter(
                rule,
                work,
                start,
                base,
                delim1,
                rule.sub1.as_ref(),
                mask,
                upper,
            );
            if p1 != 0 || rule.sub1.is_none() {
                start = p1;
                let work2 = &work[p1..];
                let delim2 = &rule.text[sub2_pos.min(len)..];
                let (partial, p2) = self.match_to_delimiter(
                    rule,
                    work2,
                    0,
                    partial,
                    delim2,
                    rule.sub2.as_ref(),
                    mask,
                    upper,
                );
                if (p2 != 0 || rule.sub2.is_none()) && prefix_len + p1 + p2 > hwm {
                    hwm = prefix_len + p1 + p2;
                    result = partial;
                }
            }
            if !(sub1_pos != sub2_pos && p1 > 0 && p1 < work.len() && p1 != start) {
                break;
            }
        }
        if fraction && hwm > 0 && rule.sub1.is_none() {
            result = 1.0 / result;
        }
        if hwm == 0 {
            return None;
        }
        Some((result, hwm))
    }

    /// `NFRule::matchToDelimiter()`: the value and the end of the match
    /// (0: none).
    #[allow(clippy::too_many_arguments)]
    fn match_to_delimiter(
        &self,
        rule: &Rule,
        text: &[char],
        start: usize,
        base: f64,
        delimiter: &[char],
        sub: Option<&Sub>,
        mask: u32,
        upper: f64,
    ) -> (f64, usize) {
        if !delimiter.is_empty() {
            let Some(sub) = sub else { return (0.0, 0) };
            let mut found = self.find_text(rule, text, delimiter, start);
            while let Some((d, dlen)) = found {
                if d > 0 {
                    if let Some((v, end)) = self.sub_parse(sub, &text[..d], base, upper, mask) {
                        if end == d {
                            return (v, d + dlen);
                        }
                    }
                }
                found = self.find_text(rule, text, delimiter, d + dlen.max(1));
            }
            return (0.0, 0);
        }
        let Some(sub) = sub else {
            return (base, 0);
        };
        match self.sub_parse(sub, text, base, upper, mask) {
            Some((v, end)) if end != 0 => (v, end),
            _ => (0.0, 0),
        }
    }

    /// `NFRule::findText()`: where `key` (or, for a plural rule, one of
    /// its messages with the text around it) starts, and its length.
    #[allow(clippy::unused_self)]
    fn find_text(
        &self,
        rule: &Rule,
        text: &[char],
        key: &[char],
        from: usize,
    ) -> Option<(usize, usize)> {
        if let (Some(pl), Some((ps, pe))) = (&rule.plural, rule.plural_bounds()) {
            // `PluralFormat::parseType()`: the longest message found.
            let mut best: Option<(usize, usize)> = None;
            for (_, msg) in &pl.messages {
                let m: Vec<char> = msg.chars().collect();
                if m.is_empty() {
                    continue;
                }
                let at = if text.get(from..).is_some_and(|t| t.starts_with(&m)) {
                    Some(from)
                } else {
                    find(text, &m, from)
                };
                if let Some(at) = at {
                    if best.is_none_or(|(b, l)| at >= b && m.len() > l) {
                        best = Some((at, m.len()));
                    }
                }
            }
            let (start, mlen) = best?;
            let prefix = &rule.text[..ps];
            let suffix = &rule.text[(pe + 2).min(rule.text.len())..];
            let ok_prefix = start >= prefix.len() && text[start - prefix.len()..start] == *prefix;
            let ok_suffix = text
                .get(start + mlen..start + mlen + suffix.len())
                .is_some_and(|s| s == suffix);
            return (ok_prefix && ok_suffix)
                .then(|| (start - prefix.len(), mlen + prefix.len() + suffix.len()));
        }
        find(text, key, from).map(|p| (p, key.len()))
    }

    /// `NFSubstitution::doParse()` and its overrides.
    fn sub_parse(&self, sub: &Sub, text: &[char], base: f64, upper: f64, mask: u32) -> Parse {
        match sub.kind {
            SubKind::Modulus {
                rule_to_use: Some(r),
                ..
            } => {
                let (v, end) = self.rule_parse(r, text, false, upper, mask)?;
                return Some((sub.compose(v, base), end));
            }
            SubKind::FractionalPart {
                by_digits: true, ..
            } => {
                let Target::Set(set) = sub.target else {
                    return None;
                };
                let mut work: &[char] = text;
                let mut consumed = 0;
                let mut digits = String::new();
                loop {
                    if work.is_empty() {
                        break;
                    }
                    let Some((v, end)) = self.set_parse(set, work, 10.0, mask) else {
                        break;
                    };
                    if end == 0 {
                        break;
                    }
                    let d = from_double(v).clamp(0, 9);
                    digits.push(char::from(b'0' + u8::try_from(d).unwrap_or(0)));
                    consumed += end;
                    work = &work[end..];
                    while work.first() == Some(&' ') {
                        work = &work[1..];
                        consumed += 1;
                    }
                }
                let v: f64 = format!("0.{digits}0").parse().unwrap_or(0.0);
                return Some((sub.compose(v, base), consumed));
            }
            SubKind::Numerator { with_zeros, .. } => {
                let mut zeros = 0;
                let mut offset = 0;
                if with_zeros {
                    if let Target::Set(set) = sub.target {
                        let mut work: &[char] = text;
                        while !work.is_empty() {
                            let Some((_, end)) = self.set_parse(set, work, 1.0, mask) else {
                                break;
                            };
                            if end == 0 {
                                break;
                            }
                            zeros += 1;
                            offset += end;
                            work = &work[end..];
                            while work.first() == Some(&' ') {
                                work = &work[1..];
                                offset += 1;
                            }
                        }
                    }
                }
                let base2 = if with_zeros { 1.0 } else { base };
                let (v, end) = self.plain_sub_parse(sub, &text[offset..], base2, upper, mask)?;
                if with_zeros {
                    let n = from_double(v);
                    let mut d: i64 = 1;
                    while d <= n {
                        d = d.wrapping_mul(10);
                    }
                    for _ in 0..zeros {
                        d = d.wrapping_mul(10);
                    }
                    #[allow(clippy::cast_precision_loss)]
                    return Some((n as f64 / d as f64, offset + end));
                }
                return Some((v, offset + end));
            }
            SubKind::FractionalPart { .. } => {
                return self.plain_sub_parse(sub, text, base, 0.0, mask);
            }
            _ => {}
        }
        self.plain_sub_parse(sub, text, base, upper, mask)
    }

    fn plain_sub_parse(&self, sub: &Sub, text: &[char], base: f64, upper: f64, mask: u32) -> Parse {
        let upper = sub.upper_bound(upper);
        let (v, end) = match &sub.target {
            Target::Set(set) => self.set_parse(*set, text, upper, mask)?,
            Target::Format(nf) => nf.parse_chars(text)?,
        };
        if end == 0 {
            return None;
        }
        Some((sub.compose(v, base), end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spell(kind: RbnfKind, locale: &str, n: f64) -> String {
        Rbnf::open(kind, locale)
            .unwrap()
            .format_f64(n, 3, 7)
            .unwrap()
    }

    fn spell_i(kind: RbnfKind, locale: &str, n: i64) -> String {
        Rbnf::open(kind, locale).unwrap().format_i64(n).unwrap()
    }

    // Expected values: ICU 74.2 through /usr/bin/php8.5.
    #[test]
    fn english() {
        assert_eq!(
            spell(RbnfKind::Spellout, "en_US", 1_234_567.891),
            "one million two hundred thirty-four thousand five hundred sixty-seven point eight nine one"
        );
        assert_eq!(
            spell(RbnfKind::Spellout, "en_US", -12.5),
            "minus twelve point five"
        );
        assert_eq!(
            spell(RbnfKind::Spellout, "en_US", 0.25),
            "zero point two five"
        );
        assert_eq!(spell_i(RbnfKind::Spellout, "en_US", 42), "forty-two");
        assert_eq!(
            spell_i(RbnfKind::Ordinal, "en_US", 1_234_567),
            "1,234,567th"
        );
        assert_eq!(spell_i(RbnfKind::Ordinal, "en_US", -12), "\u{2212}12th");
        assert_eq!(spell_i(RbnfKind::Ordinal, "en_US", 22), "22nd");
        assert_eq!(spell_i(RbnfKind::Duration, "en_US", 1_234_567), "342:56:07");
        assert_eq!(spell_i(RbnfKind::Duration, "en_US", -12), "-12 sec.");
        assert_eq!(
            spell_i(RbnfKind::NumberingSystem, "en_US", 1_234_568),
            "1,234,568"
        );
        let r = Rbnf::open(RbnfKind::Spellout, "en_US").unwrap();
        assert_eq!(r.default_ruleset(), "%spellout-numbering");
        assert_eq!(
            r.public_rulesets(),
            "%spellout-numbering-year;%spellout-numbering;%spellout-numbering-verbose;\
             %spellout-cardinal;%spellout-cardinal-verbose;%spellout-ordinal;\
             %spellout-ordinal-verbose;"
        );
        let text: Vec<(char, usize)> = "one hundred twenty-three"
            .chars()
            .enumerate()
            .map(|(i, c)| (c, i))
            .collect();
        assert_eq!(r.parse(&text, 0, false), Ok((123.0, 24)));
        let r = Rbnf::open(RbnfKind::Ordinal, "en_US").unwrap();
        let text: Vec<(char, usize)> = "1st".chars().enumerate().map(|(i, c)| (c, i)).collect();
        assert_eq!(r.parse(&text, 0, false), Ok((1.0, 3)));
    }

    #[test]
    fn other_locales() {
        assert_eq!(
            spell(RbnfKind::Spellout, "fr", 1_234_567.891_234_567_9),
            "un million deux cent trente-quatre mille cinq cent soixante-sept virgule huit neuf un deux trois quatre cinq six sept neuf"
        );
        assert_eq!(
            spell_i(RbnfKind::Ordinal, "fr", 1_234_567),
            "1\u{202f}234\u{202f}567e"
        );
        assert_eq!(
            spell(RbnfKind::Spellout, "ru_UA", 1_234_567.891_234_567_9),
            "один миллион двести тридцать четыре тысячи пятьсот шестьдесят семь целых восемьдесят девять миллионов сто двадцать три тысячи четыреста пятьдесят семь стомиллионных"
        );
    }

    #[test]
    fn rule_text() {
        let r = Rbnf::open(RbnfKind::Rules("#####.###".into()), "en_US").unwrap();
        assert_eq!(r.format_i64(5).unwrap(), "#####.###");
        assert_eq!(
            Rbnf::open(RbnfKind::Rules(String::new()), "en_US").unwrap_err(),
            UErrorCode::MEMORY_ALLOCATION_ERROR
        );
    }
}
