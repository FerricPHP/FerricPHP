// Derived from ICU 74.2 icu4c/source/i18n/dcfmtsym.cpp
// (DecimalFormatSymbols::initialize, setCurrency, the symbols' defaults
// and keys), i18n/numsys.cpp (NumberingSystem::createInstance,
// createInstanceByName), i18n/number_utils.cpp (getPatternForStyle),
// i18n/numfmt.cpp (NumberFormat::makeInstance: the currency patterns and
// algorithmic numbering systems) and common/ucurr.cpp (ucurr_forLocale:
// the region's currency; ucurr_getName; the supplemental currencyData),
// over ICU 74.2's locale and currency bundles.
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (C) 2010-2015, International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (c) 2002-2016, International Business Machines
//   Corporation and others.  All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! What a `NumberFormatter` reads from the locale: the numbering system,
//! the 29 `DecimalFormatSymbols`, the decimal, percent, currency,
//! accounting and scientific patterns and the region's currency.
//!
//! They come from ICU 74.2's own bundles (`NumberElements` of the locale
//! bundles, `numberingSystems`, the `curr` bundles' `Currencies`;
//! `tools/gen_display_names.py`), read with ICU's resource fallback, so
//! that they are the ones C PHP's ICU 74.2 reads, with the region
//! currencies and their digits of `supplementalData`.  ICU4X's compiled
//! number data is CLDR 49 and covers only part of CLDR's locales (agq,
//! for one, falls back to root's separators there).

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

use icu_locale_core::Locale;

use crate::error::UErrorCode;
use crate::locdisp::resbund::{self, Node, Opened};
use crate::locdisp::{curr, default_locale, num};
use crate::uloc;

/// `DecimalFormatSymbols::ENumberFormatSymbol`.
pub mod sym {
    pub const DECIMAL: usize = 0;
    pub const GROUPING: usize = 1;
    pub const PATTERN_SEPARATOR: usize = 2;
    pub const PERCENT: usize = 3;
    pub const ZERO_DIGIT: usize = 4;
    pub const DIGIT: usize = 5;
    pub const MINUS: usize = 6;
    pub const PLUS: usize = 7;
    pub const CURRENCY: usize = 8;
    pub const INTL_CURRENCY: usize = 9;
    pub const MONETARY_SEPARATOR: usize = 10;
    pub const EXPONENTIAL: usize = 11;
    pub const PERMILL: usize = 12;
    pub const PAD_ESCAPE: usize = 13;
    pub const INFINITY: usize = 14;
    pub const NAN: usize = 15;
    pub const SIGNIFICANT_DIGIT: usize = 16;
    pub const MONETARY_GROUPING: usize = 17;
    pub const ONE_DIGIT: usize = 18;
    pub const EXPONENT_MULTIPLICATION: usize = 27;
    pub const APPROXIMATELY: usize = 28;
    pub const COUNT: usize = 29;
}

/// The locale's number data.
#[derive(Debug)]
pub struct LocaleData {
    /// The ICU4X locale the data was read for (compact notation and
    /// currency long names).
    pub locale: Locale,
    /// The ICU locale ID it was read for (`ucurr_getName()`'s locale).
    pub id: String,
    /// The bundle the locale opens (`getLocale()`).
    pub valid: String,
    /// The symbols, with the region's currency's.
    pub symbols: Vec<String>,
    /// The ISO code of the region's currency (`XXX` without one).
    pub currency: String,
    /// The patterns of the decimal, percent, currency, accounting and
    /// scientific styles.
    pub decimal: String,
    pub percent: String,
    pub currency_pattern: String,
    pub accounting: String,
    pub scientific: String,
    /// `NumberingSystem::createInstance()`'s failure (an unknown
    /// `@numbers`): every style but the rule-based ones fails with it.
    pub error: Option<UErrorCode>,
    /// An algorithmic numbering system: the formats that
    /// `NumberFormat::createInstance()` makes are rule-based ones.
    pub algorithmic: Option<Algorithmic>,
}

/// An algorithmic numbering system's rules (`makeInstance()`).
#[derive(Debug, Clone)]
pub struct Algorithmic {
    /// The locale of the rules.
    pub locale: String,
    /// `SpelloutRules` rather than `NumberingSystemRules`.
    pub spellout: bool,
    /// The rule set to make the default.
    pub ruleset: String,
}

/// `DecimalFormatSymbols::initialize()`'s fallbacks.
const DEFAULT_SYMBOLS: [&str; sym::COUNT] = [
    ".",
    "",
    ";",
    "%",
    "0",
    "#",
    "-",
    "+",
    "\u{a4}",
    "\u{a4}\u{a4}",
    ".",
    "E",
    "\u{2030}",
    "*",
    "\u{221e}",
    "\u{fffd}",
    "@",
    "",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "\u{d7}",
    "~",
];

/// `gNumberElementKeys`: the `symbols` key of each symbol, if CLDR has it.
const SYMBOL_KEYS: [Option<&str>; sym::COUNT] = [
    Some("decimal"),
    Some("group"),
    None,
    Some("percentSign"),
    None,
    None,
    Some("minusSign"),
    Some("plusSign"),
    None,
    None,
    Some("currencyDecimal"),
    Some("exponential"),
    Some("perMille"),
    None,
    Some("infinity"),
    Some("nan"),
    None,
    Some("currencyGroup"),
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    Some("superscriptingExponent"),
    Some("approximatelySign"),
];

/// `supplementalData/<table>/<key>`.
fn supplemental(table: &str, key: &str) -> Option<&'static str> {
    match num()
        .root("supplementalData")
        .item_by_key(table)?
        .item_by_key(key)?
    {
        Node::Str(s) => Some(s),
        _ => None,
    }
}

/// `ucurr_forLocale()`: the `currency` keyword, else the region's
/// currency (`CurrencyMap`: its first legal tender); `None` without
/// either.
pub fn locale_currency(id: &str) -> Option<String> {
    if let Ok(v) = uloc::keyword_value(id.as_bytes(), b"currency") {
        if v.len() == 3 {
            return Some(String::from_utf8_lossy(&v).to_ascii_uppercase());
        }
    }
    let region = String::from_utf8_lossy(&uloc::country(id.as_bytes())).into_owned();
    if region.is_empty() {
        return None;
    }
    supplemental("CurrencyMap", &region).map(str::to_owned)
}

/// `ucurr_getName(UCURR_SYMBOL_NAME)` (or `UCURR_NARROW_SYMBOL_NAME`) of
/// `iso` in locale `id`: the ISO code when the bundles have none.
pub fn currency_symbol(id: &str, iso: &str, narrow: bool) -> String {
    let iso = iso.to_ascii_uppercase();
    let Ok(rb) = resbund::open(curr(), id.as_bytes(), &default_locale()) else {
        return iso;
    };
    if narrow {
        if let Some(s) = rb.lookup(&format!("Currencies%narrow/{iso}")) {
            return s.to_owned();
        }
    }
    match rb.lookup_node(&format!("Currencies/{iso}")) {
        Some(Node::Array(items)) => match items.get(0) {
            Some(Node::Str(s)) => s.to_owned(),
            _ => iso,
        },
        _ => iso,
    }
}

/// `ucurr_getPluralName()`: the name of `iso` in locale `id` for a number of
/// the plural category `count`, else its long name, else the code.
pub fn currency_plural(id: &str, iso: &str, count: &str) -> String {
    let iso = iso.to_ascii_uppercase();
    let Ok(rb) = resbund::open(curr(), id.as_bytes(), &default_locale()) else {
        return iso;
    };
    let plural = |count: &str| rb.lookup(&format!("CurrencyPlurals/{iso}/{count}"));
    let name = plural(count).or_else(|| plural("other"));
    let name = name.or_else(|| rb.lookup(&format!("Currencies/{iso}/1")));
    name.map_or_else(|| iso.clone(), str::to_owned)
}

/// `collectCurrencyNames()`: calls `f` with each currency's code and a text
/// that stands for it in locale `id`, and whether case doesn't matter. The
/// nearest locale that knows a currency is the one that counts.
pub fn each_currency(id: &str, mut f: impl FnMut(&str, &str, bool)) {
    let Ok(rb) = resbund::open(curr(), id.as_bytes(), &default_locale()) else {
        return;
    };
    let (mut known, mut named) = (HashSet::new(), HashSet::new());
    for bundle in rb.bundles() {
        if let Some(Node::Table(currencies)) = bundle.item_by_key("Currencies") {
            for (iso, texts) in currencies.iter().filter(|(iso, _)| known.insert(*iso)) {
                let Node::Array(texts) = texts else {
                    continue;
                };
                if let Some(Node::Str(symbol)) = texts.get(0) {
                    f(iso, symbol, false);
                    for (one, other) in [
                        ("¥", "￥"),
                        ("$", "﹩"),
                        ("$", "＄"),
                        ("₨", "₹"),
                        ("£", "₤"),
                    ] {
                        if symbol == one || symbol == other {
                            f(iso, one, false);
                            f(iso, other, false);
                        }
                    }
                }
                if let Some(Node::Str(name)) = texts.get(1) {
                    f(iso, name, true);
                }
                f(iso, iso, true);
            }
        }
        if let Some(Node::Table(plurals)) = bundle.item_by_key("CurrencyPlurals") {
            for (iso, names) in plurals.iter().filter(|(iso, _)| named.insert(*iso)) {
                if let Node::Table(names) = names {
                    for (_, name) in names.iter() {
                        if let Node::Str(name) = name {
                            f(iso, name, true);
                        }
                    }
                }
            }
        }
    }
}

/// `CurrencyPluralInfo`: how locale `id` puts a number (`{0}`) and the plural
/// name of its currency (`{1}`) together.
pub fn currency_unit_pattern(id: &str) -> &'static str {
    let rb = resbund::open(curr(), id.as_bytes(), &default_locale()).ok();
    rb.and_then(|rb| rb.lookup("CurrencyUnitPatterns/other"))
        .unwrap_or("{0} {1}")
}

/// `DecimalFormatSymbols::setCurrency()`'s format data of `iso` in locale
/// `id`: the currency pattern and the monetary decimal and grouping
/// separators, for the few currencies the `curr` bundles give them.
fn currency_format(id: &str, iso: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let rb = resbund::open(curr(), id.as_bytes(), &default_locale()).ok()?;
    let Some(Node::Array(items)) = rb.lookup_node(&format!("Currencies/{iso}")) else {
        return None;
    };
    let Some(Node::Array(f)) = items.get(2) else {
        return None;
    };
    match (f.get(0), f.get(1), f.get(2)) {
        (Some(Node::Str(p)), Some(Node::Str(d)), Some(Node::Str(g))) => Some((p, d, g)),
        _ => None,
    }
}

/// `ucurr_getDefaultFractionDigitsForUsage()` and
/// `ucurr_getRoundingIncrementForUsage()`: the digits of `iso` and the
/// rounding increment (0 for none), for cash when `cash`.
pub fn currency_digits(iso: &str, cash: bool) -> (i32, f64) {
    // _findMetaData(): the currency's CurrencyMeta, else DEFAULT's.
    let meta = supplemental("CurrencyMeta", &iso.to_ascii_uppercase())
        .or_else(|| supplemental("CurrencyMeta", "DEFAULT"))
        .unwrap_or("2 0 2 0");
    let v: Vec<i32> = meta
        .split_ascii_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect();
    let (digits, increment) = match (v.as_slice(), cash) {
        ([d, r, _, _], false) | ([_, _, d, r], true) => (*d, *r),
        _ => (2, 0),
    };
    // A rounding value of 0 or 1 indicates no rounding.
    let step = if increment >= 2 && (0..=9).contains(&digits) {
        f64::from(increment) / 10f64.powi(digits)
    } else {
        0.0
    };
    (digits, step)
}

/// A numbering system (`numberingSystems/<name>`).
struct NumberingSystem {
    name: String,
    radix: u32,
    algorithmic: bool,
    desc: &'static str,
}

/// `NumberingSystem::createInstance(locale)`: the `numbers` keyword, or
/// the locale's `default`, `native`, `traditional` or `finance` system;
/// `latn` when none resolves.
fn numbering_system(rb: &Opened, id: &str) -> Result<NumberingSystem, UErrorCode> {
    let mut name = uloc::keyword_value(id.as_bytes(), b"numbers")
        .map(|v| String::from_utf8_lossy(&v).into_owned())
        .unwrap_or_default();
    let mut resolved = !matches!(
        name.as_str(),
        "" | "default" | "native" | "traditional" | "finance"
    );
    if name.is_empty() {
        "default".clone_into(&mut name);
    }
    while !resolved {
        if let Some(ns) = rb.lookup(&format!("NumberElements/{name}")) {
            if !ns.is_empty() && ns.len() < 96 {
                ns.clone_into(&mut name);
                resolved = true;
                continue;
            }
        }
        match name.as_str() {
            "native" | "finance" => "default".clone_into(&mut name),
            "traditional" => "native".clone_into(&mut name),
            _ => {
                return Ok(NumberingSystem {
                    name: "latn".to_owned(),
                    radix: 10,
                    algorithmic: false,
                    desc: "0123456789",
                })
            }
        }
    }
    // createInstanceByName()
    let systems = num()
        .root("numberingSystems")
        .item_by_key("numberingSystems");
    let Some(entry) = systems.and_then(|t| t.item_by_key(&name)) else {
        return Err(UErrorCode::UNSUPPORTED_ERROR);
    };
    let field = |k: &str| match entry.item_by_key(k) {
        Some(Node::Str(s)) => s,
        _ => "",
    };
    Ok(NumberingSystem {
        radix: field("radix").parse().unwrap_or(10),
        algorithmic: field("algorithmic") == "1",
        desc: field("desc"),
        name,
    })
}

/// `getPatternForStyle()`: `NumberElements/<ns>/patterns/<key>`, else the
/// `latn` one.
fn pattern(rb: &Opened, ns: &str, key: &str) -> String {
    rb.lookup(&format!("NumberElements/{ns}/patterns/{key}"))
        .or_else(|| rb.lookup(&format!("NumberElements/latn/patterns/{key}")))
        .unwrap_or_default()
        .to_owned()
}

impl LocaleData {
    /// The data of the ICU locale ID `id`, built once per ID.
    pub fn get(id: &str) -> Arc<Self> {
        static CACHE: OnceLock<Mutex<HashMap<String, Arc<LocaleData>>>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(d) = cache.lock().ok().and_then(|m| m.get(id).cloned()) {
            return d;
        }
        let d = Arc::new(Self::build(id));
        if let Ok(mut m) = cache.lock() {
            m.insert(id.to_owned(), Arc::clone(&d));
        }
        d
    }

    #[allow(clippy::too_many_lines)]
    fn build(id: &str) -> Self {
        let locale = super::loc::locale(id);
        let rb = resbund::open(num(), id.as_bytes(), &default_locale());
        let valid = rb
            .as_ref()
            .ok()
            .and_then(|r| r.chain.first().map(|b| b.name()))
            .unwrap_or("root")
            .to_owned();
        let mut symbols: Vec<String> = DEFAULT_SYMBOLS.iter().map(|&s| s.to_owned()).collect();
        let mut data = Self {
            locale,
            id: id.to_owned(),
            valid,
            symbols: Vec::new(),
            currency: "XXX".to_owned(),
            decimal: String::new(),
            percent: String::new(),
            currency_pattern: String::new(),
            accounting: String::new(),
            scientific: String::new(),
            error: None,
            algorithmic: None,
        };
        let Ok(rb) = rb else {
            data.symbols = symbols;
            return data;
        };
        let ns = match numbering_system(&rb, id) {
            Ok(ns) => ns,
            Err(e) => {
                data.error = Some(e);
                NumberingSystem {
                    name: "latn".to_owned(),
                    radix: 10,
                    algorithmic: false,
                    desc: "0123456789",
                }
            }
        };
        // The symbols: the numbering system's, then latn's.
        let sym_ns = if ns.radix == 10 && !ns.algorithmic {
            for (i, c) in ns.desc.chars().take(10).enumerate() {
                symbols[if i == 0 {
                    sym::ZERO_DIGIT
                } else {
                    sym::ONE_DIGIT + i - 1
                }] = c.to_string();
            }
            ns.name.as_str()
        } else {
            "latn"
        };
        let mut seen = [false; sym::COUNT];
        for (i, key) in SYMBOL_KEYS.iter().enumerate() {
            let Some(key) = key else { continue };
            let found = rb
                .lookup(&format!("NumberElements/{sym_ns}/symbols/{key}"))
                .or_else(|| rb.lookup(&format!("NumberElements/latn/symbols/{key}")));
            if let Some(v) = found {
                v.clone_into(&mut symbols[i]);
                seen[i] = true;
            }
        }
        // resolveMissingMonetarySeparators()
        if !seen[sym::MONETARY_SEPARATOR] {
            let decimal = symbols[sym::DECIMAL].clone();
            symbols[sym::MONETARY_SEPARATOR] = decimal;
        }
        if !seen[sym::MONETARY_GROUPING] {
            let grouping = symbols[sym::GROUPING].clone();
            symbols[sym::MONETARY_GROUPING] = grouping;
        }
        data.decimal = pattern(&rb, &ns.name, "decimalFormat");
        data.percent = pattern(&rb, &ns.name, "percentFormat");
        data.currency_pattern = pattern(&rb, &ns.name, "currencyFormat");
        data.accounting = pattern(&rb, &ns.name, "accountingFormat");
        data.scientific = pattern(&rb, &ns.name, "scientificFormat");
        // setCurrency(): the symbols, and the currency's own pattern and
        // monetary separators.
        if let Some(iso) = locale_currency(id) {
            symbols[sym::CURRENCY] = currency_symbol(id, &iso, false);
            symbols[sym::INTL_CURRENCY].clone_from(&iso);
            if let Some((p, d, g)) = currency_format(id, &iso) {
                g.clone_into(&mut symbols[sym::MONETARY_GROUPING]);
                d.clone_into(&mut symbols[sym::MONETARY_SEPARATOR]);
                p.clone_into(&mut data.currency_pattern);
                p.clone_into(&mut data.accounting);
            }
            data.currency = iso;
        }
        if ns.algorithmic {
            let desc = ns.desc;
            data.algorithmic = Some(match (desc.find('/'), desc.rfind('/')) {
                (Some(first), Some(last)) if last > first => Algorithmic {
                    locale: desc[..first].to_owned(),
                    spellout: &desc[first + 1..last] == "SpelloutRules",
                    ruleset: desc[last + 1..].to_owned(),
                },
                _ => Algorithmic {
                    locale: id.to_owned(),
                    spellout: false,
                    ruleset: desc.to_owned(),
                },
            });
        }
        data.symbols = symbols;
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_currencies() {
        assert_eq!(locale_currency("en_US").as_deref(), Some("USD"));
        assert_eq!(locale_currency("de_DE").as_deref(), Some("EUR"));
        assert_eq!(locale_currency("de"), None);
        assert_eq!(locale_currency("en_UK"), None);
        assert_eq!(
            locale_currency("en_US@currency=eur").as_deref(),
            Some("EUR")
        );
    }

    #[test]
    fn data_from_icu_bundles() {
        // Expected values: ICU 74.2 through /usr/bin/php8.5.
        let d = LocaleData::get("en_US");
        assert_eq!(d.decimal, "#,##0.###");
        assert_eq!(d.percent, "#,##0%");
        assert_eq!(d.currency_pattern, "¤#,##0.00");
        assert_eq!(d.accounting, "¤#,##0.00;(¤#,##0.00)");
        assert_eq!(d.scientific, "#E0");
        assert_eq!(d.symbols[sym::CURRENCY], "$");
        assert_eq!(d.symbols[sym::INTL_CURRENCY], "USD");
        assert_eq!(d.valid, "en_US");
        let d = LocaleData::get("de_DE");
        assert_eq!(d.currency_pattern, "#,##0.00\u{a0}¤");
        assert_eq!(d.percent, "#,##0\u{a0}%");
        assert_eq!(d.symbols[sym::DECIMAL], ",");
        assert_eq!(d.symbols[sym::GROUPING], ".");
        let d = LocaleData::get("hi_IN");
        assert_eq!(d.decimal, "#,##,##0.###");
        assert_eq!(d.scientific, "[#E0]");
        let d = LocaleData::get("ru_RU");
        assert_eq!(d.symbols[sym::NAN], "не\u{a0}число");
        // CLDR 44's Swiss grouping, not CLDR 49's apostrophe.
        let d = LocaleData::get("de_CH");
        assert_eq!(d.symbols[sym::GROUPING], "\u{2019}");
        assert_eq!(d.symbols[sym::MONETARY_GROUPING], "\u{2019}");
        assert_eq!(d.currency_pattern, "¤\u{a0}#,##0.00;¤-#,##0.00");
        // A locale ICU4X's compiled data lacks.
        let d = LocaleData::get("agq");
        assert_eq!(d.symbols[sym::GROUPING], "\u{a0}");
        assert_eq!(d.currency_pattern, "#,##0.00¤");
        // No region: no currency, and DecimalFormatSymbols' signs.
        let d = LocaleData::get("af");
        assert_eq!(d.symbols[sym::CURRENCY], "¤");
        assert_eq!(d.symbols[sym::INTL_CURRENCY], "¤¤");
        // Arabic digits and the numbering system's symbols.
        let d = LocaleData::get("ar");
        assert_eq!(d.symbols[sym::ZERO_DIGIT], "٠");
        assert_eq!(d.symbols[sym::ONE_DIGIT + 8], "٩");
        assert_eq!(d.symbols[sym::DECIMAL], "٫");
        assert_eq!(d.symbols[sym::PERCENT], "٪\u{61c}");
        assert_eq!(d.symbols[sym::MINUS], "\u{61c}-");
        assert_eq!(d.symbols[sym::NAN], "ليس\u{a0}رقم");
        assert_eq!(d.currency_pattern, "\u{200f}#,##0.00\u{a0}¤");
        assert_eq!(d.accounting, "\u{200f}#,##0.00\u{a0}¤");
        let d = LocaleData::get("ar@numbers=latn");
        assert_eq!(
            d.currency_pattern,
            "\u{200f}#,##0.00\u{a0}¤;\u{200f}-#,##0.00\u{a0}¤"
        );
        assert_eq!(d.valid, "ar");
        // The currency's own format data in the curr bundles.
        let d = LocaleData::get("en_BE");
        assert_eq!(d.currency_pattern, "¤#,##0.00");
        assert_eq!(d.accounting, "¤#,##0.00");
        assert_eq!(d.symbols[sym::MONETARY_SEPARATOR], ".");
        assert_eq!(d.symbols[sym::MONETARY_GROUPING], ",");
        let d = LocaleData::get("tr_TR");
        assert_eq!(d.percent, "%#,##0");
        assert_eq!(d.currency_pattern, "¤#,##0.00");
        assert_eq!(d.symbols[sym::CURRENCY], "₺");
        let d = LocaleData::get("pt_CV");
        assert_eq!(d.symbols[sym::MONETARY_SEPARATOR], "$");
        // Numbering systems.
        assert_eq!(
            LocaleData::get("en@numbers=xyz").error,
            Some(UErrorCode::UNSUPPORTED_ERROR)
        );
        let d = LocaleData::get("en@numbers=arab");
        assert_eq!(d.currency_pattern, "#,##0.00\u{a0}¤");
        assert_eq!(d.symbols[sym::ZERO_DIGIT], "٠");
        let a = LocaleData::get("en@numbers=hebr")
            .algorithmic
            .clone()
            .unwrap();
        assert_eq!(
            (a.locale.as_str(), a.spellout, a.ruleset.as_str()),
            ("en@numbers=hebr", false, "%hebrew")
        );
        // CLDR 44's region currencies and digits, not CLDR 49's.
        assert_eq!(locale_currency("en_ZW").as_deref(), Some("USD"));
        assert_eq!(currency_digits("IDR", false), (2, 0.0));
        assert_eq!(currency_digits("IDR", true), (0, 0.0));
        assert_eq!(currency_digits("XYZ", false), (2, 0.0));
        assert_eq!(currency_digits("JPY", false), (0, 0.0));
        assert_eq!(currency_digits("CHF", true), (2, 0.05));
        assert_eq!(currency_symbol("en", "UAH", false), "UAH");
        assert_eq!(currency_symbol("en", "UAH", true), "₴");
    }
}
