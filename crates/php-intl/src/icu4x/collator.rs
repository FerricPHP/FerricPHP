// Derived from ICU 74.2 icu4c/source/i18n/ucol_res.cpp (CollationLoader), rulebasedcollator.cpp (setAttribute, getAttribute, doCompare) and collationdata.h (isDigit, isUnsafeBackward).
//   © 2016 and later: Unicode, Inc. and others. License & terms of use: http://www.unicode.org/copyright.html
//   Copyright (C) 1996-2016, International Business Machines Corporation and others. All Rights Reserved.
//   Copyright (C) 2010-2015, International Business Machines Corporation and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! `ucol_*` on ICU4X: a `Collator` with ICU4C's attribute model, locale
//! fallback, valid and actual locales, warnings and rule strings, over
//! ICU 74.2's collation data (baked from its icuexportdata).
//!
//! `ucol_open()`'s locale walk is ported from `CollationLoader` and runs
//! over ICU 74.2's `coll` bundles ([`super::coll_bundles`]); the
//! comparison and sort-key engine is `icu_collator`, a port of ICU4C's
//! own, fed with the tailoring the walk selected.  The attributes follow
//! `RuleBasedCollator::setAttribute()`/`getAttribute()`; their defaults
//! come from the tailoring (ICU4X's metadata bits, and `[normalization
//! on]` from the rule strings).
//!
//! Differences from ICU4C that remain: ICU4X always brings its input to
//! NFD, so with `UCOL_NORMALIZATION_MODE` off a string that is not in FCD
//! form compares as its canonical equivalent would (ICU4C then works on
//! the raw text); ICU4X's decompositions are Unicode 18's, which differ
//! from ICU 74's (Unicode 15.1) only for code points 15.1 leaves
//! unassigned; and ICU's unified cache, which makes some valid locales
//! depend on which collators the process opened before, is not modelled:
//! every result is the one a fresh process gets.
//!
//! One ICU4C quirk is reproduced: with numeric ordering on, its
//! `doCompare()` skips an identical prefix and backs up only over the
//! code units its unsafe-backward set and `isDigit()` name. That leaves
//! out supplementary digits (it tests their lead surrogate) and, in a
//! tailoring, the digits from U+0660 the tailoring does not map, so it
//! can start comparing inside a number and order `9１２` before `9n` in
//! Swedish. ICU4X's own prefix skip is exact; where ICU4C's would start
//! inside a number, [`Collator::strcoll`] compares from where ICU4C does
//! ([`super::coll_unsafe_data`], generated from ICU4C 74.2).

use std::cmp::Ordering;

use icu_collator::options::{AlternateHandling, CaseLevel, CollatorOptions, Strength};
use icu_collator::preferences::{CollationCaseFirst, CollationNumericOrdering};
use icu_collator::provider::{
    CollationDiacriticsV1, CollationJamoV1, CollationMetadata, CollationMetadataV1,
    CollationReorderingV1, CollationRootV1, CollationSpecialPrimariesV1, CollationTailoringV1,
};
use icu_collator::CollatorPreferences;
use icu_normalizer::provider::{NormalizerNfdDataV1, NormalizerNfdTablesV1};
use icu_provider::prelude::*;

use super::coll_bundles::{ALIASES, BUNDLES, PARENTS};
use super::coll_unsafe_data::{ROOT, ROOT_DIGITS, TAILORINGS};
use super::Coll74;
use crate::error::UErrorCode;

/// One ICU `coll` resource bundle.
#[derive(Debug)]
pub struct Bundle {
    /// The bundle's locale ID (`de_AT`, `root`).
    pub name: &'static str,
    /// Whether it has a `collations` table.
    pub has_collations: bool,
    /// `collations/default`.
    pub default_type: Option<&'static str>,
    /// Its `collations/<type>` tailorings.
    pub types: &'static [CollType],
}

/// One `collations/<type>` tailoring.
#[derive(Debug)]
pub struct CollType {
    /// The type (`standard`, `phonebook`, `search`).
    pub name: &'static str,
    /// Its `Sequence`, as `getRules()` returns it.
    pub rules: &'static str,
    /// Whether its rules (imports included) turn on `[normalization on]`.
    pub normalization: bool,
}

// UColAttribute
const FRENCH: i32 = 0;
const ALTERNATE: i32 = 1;
const CASE_FIRST: i32 = 2;
const CASE_LEVEL: i32 = 3;
const NORMALIZATION: i32 = 4;
const STRENGTH: i32 = 5;
const HIRAGANA: i32 = 6;
const NUMERIC: i32 = 7;
// UColAttributeValue
const DEFAULT: i32 = -1;
const PRIMARY: i32 = 0;
const SECONDARY: i32 = 1;
const TERTIARY: i32 = 2;
const QUATERNARY: i32 = 3;
const IDENTICAL: i32 = 15;
const OFF: i32 = 16;
const ON: i32 = 17;
const SHIFTED: i32 = 20;
const NON_IGNORABLE: i32 = 21;
const LOWER_FIRST: i32 = 24;
const UPPER_FIRST: i32 = 25;
// ULocDataLocaleType
const ACTUAL_LOCALE: i32 = 0;
const VALID_LOCALE: i32 = 1;

fn bundle(name: &str) -> Option<&'static Bundle> {
    BUNDLES
        .binary_search_by(|b| b.name.cmp(name))
        .ok()
        .map(|i| &BUNDLES[i])
}

fn lookup(map: &'static [(&'static str, &'static str)], k: &str) -> Option<&'static str> {
    map.binary_search_by(|(a, _)| a.cmp(&k))
        .ok()
        .map(|i| map[i].1)
}

/// The resource-bundle parent of `name` (`%%Parent`, else truncation, else
/// root).
fn parent(name: &str) -> Option<String> {
    if let Some(p) = lookup(PARENTS, name) {
        return Some(p.to_owned());
    }
    if name == "root" {
        return None;
    }
    Some(name.rsplit_once('_').map_or("root", |(p, _)| p).to_owned())
}

/// `name` and its parents, aliases followed.
fn chain(name: &str) -> Vec<&'static Bundle> {
    let mut out = Vec::new();
    let mut cur = Some(name.to_owned());
    while let Some(n) = cur {
        let n = lookup(ALIASES, &n).map_or(n, str::to_owned);
        if let Some(b) = bundle(&n) {
            out.push(b);
        }
        cur = parent(&n);
    }
    out
}

/// Records the first warning, as ICU's status chain keeps it.
fn warn(st: &mut UErrorCode, found_in: &str, from: &str) {
    if *st == UErrorCode::ZERO && found_in != from {
        *st = if found_in == "root" {
            UErrorCode::USING_DEFAULT_WARNING
        } else {
            UErrorCode::USING_FALLBACK_WARNING
        };
    }
}

/// A parsed ICU locale ID: its base name and keywords.
struct LocaleId {
    base: String,
    keywords: Vec<(String, String)>,
}

/// `uloc_getName()`-style normalisation, enough for the collator: case of
/// each subtag, `-` as `_`, keywords lower-cased and split.  A keyword
/// with an empty key or value, or an empty `;;` item, makes the ID bogus
/// (`U_ILLEGAL_ARGUMENT_ERROR`), as ICU's keyword parser has it.
fn parse_id(id: &str) -> Result<LocaleId, UErrorCode> {
    let (base, kw) = id.split_once('@').unwrap_or((id, ""));
    if kw.contains('=') {
        for item in kw.split(';') {
            let (k, v) = item.split_once('=').unwrap_or((item, ""));
            if k.trim().is_empty() || v.trim().is_empty() {
                return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
            }
        }
    }
    let mut parts: Vec<String> = Vec::new();
    for (i, p) in base.split(['_', '-']).enumerate() {
        let s = if i == 0 {
            p.to_ascii_lowercase()
        } else if p.len() == 4 && p.bytes().all(|b| b.is_ascii_alphabetic()) && i == 1 {
            let mut s = p.to_ascii_lowercase();
            s[..1].make_ascii_uppercase();
            s
        } else {
            p.to_ascii_uppercase()
        };
        parts.push(s);
    }
    while parts.last().is_some_and(String::is_empty) && parts.len() > 1 {
        parts.pop();
    }
    let keywords = kw
        .split(';')
        .filter_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            Some((k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        })
        .fold(Vec::<(String, String)>::new(), |mut acc, (k, v)| {
            if !acc.iter().any(|(a, _)| *a == k) {
                acc.push((k, v));
            }
            acc
        });
    Ok(LocaleId {
        base: parts.join("_"),
        keywords,
    })
}

/// Where `ucol_open()` found a locale's collation.
#[derive(Debug, Clone)]
struct Resolved {
    valid: String,
    actual: String,
    /// The bundle holding the tailoring (`None`: the root collator).
    data: Option<(&'static Bundle, &'static CollType)>,
    status: UErrorCode,
}

fn with_type(base: &str, ty: &str, default: &str) -> String {
    if ty == default {
        base.to_owned()
    } else if base == "root" {
        format!("@collation={ty}")
    } else {
        format!("{base}@collation={ty}")
    }
}

fn default_type(from: &[&'static Bundle]) -> &'static str {
    from.iter()
        .find_map(|b| b.default_type)
        .unwrap_or("standard")
}

/// `CollationLoader::loadTailoring()`: the bundle walk, type fallback and
/// warnings.
fn resolve(base: &str, req_type: Option<&str>) -> Resolved {
    if base.is_empty() && req_type.is_none() || base == "root" && req_type.is_none() {
        return Resolved {
            valid: "root".into(),
            actual: "root".into(),
            data: None,
            status: UErrorCode::ZERO,
        };
    }
    let mut st = UErrorCode::ZERO;
    // ures_openNoDefault(): the deepest existing bundle (aliases followed)
    let target = lookup(ALIASES, base).unwrap_or(base);
    let open = chain(base);
    let found = open.first().map_or("root", |b| b.name);
    warn(&mut st, found, target);
    let valid_chain = chain(found);
    // ures_getByKey(bundle, "collations"), with fallback
    let colls = valid_chain
        .iter()
        .position(|b| b.has_collations)
        .unwrap_or(0);
    if let Some(b) = valid_chain.get(colls) {
        warn(&mut st, b.name, found);
    }
    let from = &valid_chain[colls.min(valid_chain.len().saturating_sub(1))..];
    let dflt = default_type(from);
    let mut ty: String = req_type.map_or_else(|| dflt.to_owned(), str::to_owned);
    let (mut tried_default, mut tried_search, mut tried_standard) = (false, false, false);
    let mut type_fallback = false;
    loop {
        tried_default |= ty == dflt;
        tried_search |= ty == "search";
        tried_standard |= ty == "standard";
        let hit = from
            .iter()
            .find_map(|b| b.types.iter().find(|t| t.name == ty).map(|t| (*b, t)));
        if let Some((b, t)) = hit {
            if let Some(first) = from.first() {
                warn(&mut st, b.name, first.name);
            }
            let valid = with_type(found, &ty, dflt);
            if b.name == "root" && ty == "standard" {
                if type_fallback && st == UErrorCode::ZERO {
                    st = UErrorCode::USING_DEFAULT_WARNING;
                }
                return Resolved {
                    valid,
                    actual: "root".into(),
                    data: None,
                    status: st,
                };
            }
            let actual = with_type(b.name, &ty, default_type(&chain(b.name)));
            return Resolved {
                valid,
                actual,
                data: Some((b, t)),
                status: st,
            };
        }
        if st == UErrorCode::ZERO {
            st = UErrorCode::USING_DEFAULT_WARNING;
        }
        type_fallback = true;
        if !tried_search && ty.len() > 6 && ty.starts_with("search") {
            ty.truncate(6);
        } else if !tried_default {
            dflt.clone_into(&mut ty);
        } else if !tried_standard {
            "standard".clone_into(&mut ty);
        } else {
            return Resolved {
                valid: found.to_owned(),
                actual: "root".into(),
                data: None,
                status: st,
            };
        }
    }
}

/// ICU's `collation=` keyword value as an ICU4X data attribute.
fn type_attr(ty: &str) -> &str {
    match ty {
        "standard" => "",
        "traditional" => "trad",
        "phonebook" => "phonebk",
        "dictionary" => "dict",
        t => t,
    }
}

/// The ICU4X data identifier of a bundle's locale (Chinese tailorings live
/// under `und-Hani`).
fn data_locale(bundle: &str) -> DataLocale {
    let s = match bundle {
        "root" => "und".to_owned(),
        "zh" => "und-Hani".to_owned(),
        b => b.replace('_', "-").replace("POSIX", "posix"),
    };
    s.parse().unwrap_or_default()
}

/// Serves ICU4X exactly the tailoring [`resolve`] chose, whatever it
/// asks for, with the backward-secondary bit of its metadata set as the
/// `UCOL_FRENCH_COLLATION` attribute says.
struct Provider {
    locale: DataLocale,
    attrs: String,
    french: Option<bool>,
}

impl Provider {
    /// Loads the chosen tailoring's `M`, except for a request for the root
    /// data (what ICU4X asks when the tailoring keeps the root's), which
    /// passes through.
    fn fixed<M: DataMarker>(&self, req: Option<DataRequest>) -> Result<DataResponse<M>, DataError>
    where
        Coll74: DataProvider<M>,
    {
        if let Some(req) = req {
            if req.id.locale.is_unknown() && req.id.marker_attributes.is_empty() {
                return Coll74.load(req);
            }
        }
        let attrs = DataMarkerAttributes::try_from_str(&self.attrs)
            .map_err(|_| DataErrorKind::InvalidRequest.into_error())?;
        Coll74.load(DataRequest {
            id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attrs, &self.locale),
            metadata: DataRequestMetadata::default(),
        })
    }
}

macro_rules! forward {
    ($($m:ty => $how:ident),* $(,)?) => {$(
        impl DataProvider<$m> for Provider {
            fn load(&self, req: DataRequest) -> Result<DataResponse<$m>, DataError> {
                forward!(@$how self, req)
            }
        }
    )*};
    (@fixed $s:ident, $req:ident) => { $s.fixed(Some($req)) };
    (@pass $s:ident, $req:ident) => { Coll74.load($req) };
    (@nfd $s:ident, $req:ident) => { icu_normalizer::provider::Baked.load($req) };
}

forward!(
    CollationTailoringV1 => fixed,
    CollationDiacriticsV1 => fixed,
    CollationReorderingV1 => fixed,
    CollationRootV1 => pass,
    CollationJamoV1 => pass,
    CollationSpecialPrimariesV1 => pass,
    NormalizerNfdDataV1 => nfd,
    NormalizerNfdTablesV1 => nfd,
);

impl DataProvider<CollationMetadataV1> for Provider {
    fn load(&self, req: DataRequest) -> Result<DataResponse<CollationMetadataV1>, DataError> {
        let mut r = self.fixed::<CollationMetadataV1>(Some(req))?;
        if let Some(f) = self.french {
            let mut bits = r.payload.get().bits;
            if f {
                bits |= 1 << 7;
            } else {
                bits &= !(1 << 7);
            }
            r.payload = DataPayload::from_owned(CollationMetadata { bits });
        }
        Ok(r)
    }
}

/// The attribute values set with `setAttribute()` (`None`: the tailoring's
/// default).
#[derive(Debug, Clone, Copy, Default)]
struct Explicit {
    french: Option<bool>,
    shifted: Option<bool>,
    case_first: Option<i32>,
    case_level: Option<bool>,
    normalization: Option<bool>,
    strength: Option<i32>,
    numeric: Option<bool>,
}

/// The tailoring's own attribute values.
#[derive(Debug, Clone, Copy)]
struct Defaults {
    french: bool,
    shifted: bool,
    case_first: i32,
    normalization: bool,
}

/// An ICU collator (`UCollator`) on ICU4X.
#[derive(Debug)]
pub struct Collator {
    coll: icu_collator::Collator,
    resolved: Resolved,
    defaults: Defaults,
    set: Explicit,
    unsafe_backward: UnsafeBackward,
}

/// What ICU4C's `CollationData::isUnsafeBackward(c, true)` reads for a
/// collator's data, beyond root's set and the ASCII digits.
#[derive(Debug, Clone, Copy)]
struct UnsafeBackward {
    /// Code units the tailoring's set adds to root's.
    extra: &'static [(u16, u16)],
    /// The digits from U+0660 the data tags as digits.
    digits: &'static [(u16, u16)],
}

impl UnsafeBackward {
    fn of(res: &Resolved) -> Self {
        let (b, t) = res
            .data
            .map_or(("root", "standard"), |(b, t)| (b.name, t.name));
        TAILORINGS
            .binary_search_by(|&(k, _, _)| {
                let (kb, kt) = k.split_once('/').unwrap_or((k, ""));
                kb.cmp(b).then_with(|| kt.cmp(t))
            })
            .map_or(
                Self {
                    extra: &[],
                    digits: ROOT_DIGITS,
                },
                |i| Self {
                    extra: TAILORINGS[i].1,
                    digits: TAILORINGS[i].2,
                },
            )
    }

    /// `isUnsafeBackward(u, true)`.
    fn contains(self, u: u16) -> bool {
        let within = |r: &[(u16, u16)]| {
            r.binary_search_by(|&(s, e)| {
                if e < u {
                    Ordering::Less
                } else if s > u {
                    Ordering::Greater
                } else {
                    Ordering::Equal
                }
            })
            .is_ok()
        };
        (0x30..=0x39).contains(&u) || within(ROOT) || within(self.extra) || within(self.digits)
    }
}

/// Whether `c` is a decimal digit (`[:Nd:]`, which the root data tags as
/// digits).
fn is_nd(c: u32) -> bool {
    crate::uprops::char_type(c) == 9
}

/// Where ICU4C's `doCompare()` starts comparing `a` and `b` in numeric
/// mode, when that is inside a number: after the identical prefix, backed
/// up while the code unit at the cut is unsafe. 0 when it starts at a
/// boundary ICU4X agrees with, as everywhere outside numbers.
fn numeric_cut(u: UnsafeBackward, a: &[u16], b: &[u16]) -> usize {
    let eq = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    if eq == 0 || (eq == a.len() && eq == b.len()) {
        return 0;
    }
    let mut p = eq;
    if a.get(eq).is_some_and(|&c| u.contains(c)) || b.get(eq).is_some_and(|&c| u.contains(c)) {
        loop {
            p -= 1;
            if p == 0 || !u.contains(a[p]) {
                break;
            }
        }
    }
    if p == 0 {
        return 0;
    }
    // The cut never splits a pair: trail surrogates are unsafe.
    let before = char::decode_utf16(a[..p].iter().rev().take(2).rev().copied())
        .filter_map(Result::ok)
        .last()
        .map(u32::from);
    let after = |s: &[u16]| {
        char::decode_utf16(s[p..].iter().copied())
            .next()
            .and_then(Result::ok)
            .is_some_and(|c| is_nd(u32::from(c)))
    };
    if before.is_some_and(is_nd) && (after(a) || after(b)) {
        p
    } else {
        0
    }
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider").finish_non_exhaustive()
    }
}

fn build(
    res: &Resolved,
    defaults: Defaults,
    set: &Explicit,
) -> Result<icu_collator::Collator, UErrorCode> {
    let (locale, attrs) = match res.data {
        Some((b, t)) => (data_locale(b.name), type_attr(t.name).to_owned()),
        None => (DataLocale::default(), String::new()),
    };
    let provider = Provider {
        locale,
        attrs,
        french: set.french,
    };
    let mut options = CollatorOptions::default();
    options.strength = Some(match set.strength.unwrap_or(TERTIARY) {
        PRIMARY => Strength::Primary,
        SECONDARY => Strength::Secondary,
        QUATERNARY => Strength::Quaternary,
        IDENTICAL => Strength::Identical,
        _ => Strength::Tertiary,
    });
    options.alternate_handling = Some(if set.shifted.unwrap_or(defaults.shifted) {
        AlternateHandling::Shifted
    } else {
        AlternateHandling::NonIgnorable
    });
    options.case_level = Some(if set.case_level.unwrap_or(false) {
        CaseLevel::On
    } else {
        CaseLevel::Off
    });
    // A placeholder locale: ICU4X's requests for the tailoring then differ
    // from its request for the root diacritics, which passes through.
    let zxx: icu_locale_core::Locale = "zxx"
        .parse()
        .map_err(|_| UErrorCode::INTERNAL_PROGRAM_ERROR)?;
    let mut prefs = CollatorPreferences::from(&zxx);
    prefs.case_first = Some(match set.case_first.unwrap_or(defaults.case_first) {
        UPPER_FIRST => CollationCaseFirst::Upper,
        LOWER_FIRST => CollationCaseFirst::Lower,
        _ => CollationCaseFirst::False,
    });
    prefs.numeric_ordering = Some(if set.numeric.unwrap_or(false) {
        CollationNumericOrdering::True
    } else {
        CollationNumericOrdering::False
    });
    icu_collator::Collator::try_new_unstable(&provider, prefs, options)
        .map_err(|_| UErrorCode::MISSING_RESOURCE_ERROR)
}

fn defaults_of(r: &Resolved) -> Defaults {
    let (locale, attrs, normalization) = match r.data {
        Some((b, t)) => (
            data_locale(b.name),
            type_attr(t.name).to_owned(),
            t.normalization,
        ),
        None => (DataLocale::default(), String::new(), false),
    };
    let bits = Provider {
        locale,
        attrs,
        french: None,
    }
    .fixed::<CollationMetadataV1>(None)
    .map_or(0, |m| m.payload.get().bits);
    Defaults {
        french: bits & (1 << 7) != 0,
        shifted: bits & (1 << 8) != 0,
        case_first: match (bits & (1 << 9) != 0, bits & (1 << 10) != 0) {
            (true, true) => UPPER_FIRST,
            (true, false) => LOWER_FIRST,
            _ => OFF,
        },
        normalization,
    }
}

fn flag(v: i32) -> Result<Option<bool>, UErrorCode> {
    match v {
        ON => Ok(Some(true)),
        OFF => Ok(Some(false)),
        DEFAULT => Ok(None),
        _ => Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
    }
}

fn on_off(b: bool) -> i32 {
    if b {
        ON
    } else {
        OFF
    }
}

impl Collator {
    /// `ucol_open(locale)` → the collator and the (warning) status.
    pub fn open(locale: &str) -> Result<(Self, UErrorCode), UErrorCode> {
        let id = parse_id(locale)?;
        let ty = id
            .keywords
            .iter()
            .find(|(k, _)| k == "collation")
            .map(|(_, v)| v.to_ascii_lowercase());
        let resolved = resolve(&id.base, ty.as_deref());
        let defaults = defaults_of(&resolved);
        let mut set = Explicit::default();
        // Collator::makeInstance(): the attribute keywords
        for (k, v) in &id.keywords {
            let v = v.to_ascii_lowercase();
            let yes = match v.as_str() {
                "yes" | "true" | "on" => Some(true),
                "no" | "false" | "off" => Some(false),
                _ => None,
            };
            match k.as_str() {
                "colnumeric" | "kn" => set.numeric = yes,
                "colbackwards" | "kb" => set.french = yes,
                "colnormalization" | "kk" => set.normalization = yes,
                "colcaselevel" | "kc" => set.case_level = yes,
                "colalternate" | "ka" => {
                    set.shifted = match v.as_str() {
                        "shifted" => Some(true),
                        "non-ignorable" | "noignore" => Some(false),
                        _ => None,
                    }
                }
                "colcasefirst" | "kf" => {
                    set.case_first = match v.as_str() {
                        "upper" => Some(UPPER_FIRST),
                        "lower" => Some(LOWER_FIRST),
                        "no" | "false" => Some(OFF),
                        _ => None,
                    }
                }
                "colstrength" | "ks" => {
                    set.strength = match v.as_str() {
                        "primary" | "level1" => Some(PRIMARY),
                        "secondary" | "level2" => Some(SECONDARY),
                        "tertiary" | "level3" => Some(TERTIARY),
                        "quaternary" | "level4" => Some(QUATERNARY),
                        "identical" | "identic" => Some(IDENTICAL),
                        _ => None,
                    }
                }
                _ => {}
            }
        }
        let coll = build(&resolved, defaults, &set)?;
        let st = resolved.status;
        let unsafe_backward = UnsafeBackward::of(&resolved);
        Ok((
            Self {
                coll,
                resolved,
                defaults,
                set,
                unsafe_backward,
            },
            st,
        ))
    }

    /// `ucol_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        Ok(Self {
            coll: build(&self.resolved, self.defaults, &self.set)?,
            resolved: self.resolved.clone(),
            defaults: self.defaults,
            set: self.set,
            unsafe_backward: self.unsafe_backward,
        })
    }

    /// `ucol_strcoll()` → -1/0/1.
    pub fn strcoll(&self, a: &[u16], b: &[u16]) -> i32 {
        let p = if self.set.numeric == Some(true) {
            numeric_cut(self.unsafe_backward, a, b)
        } else {
            0
        };
        match self.coll.as_borrowed().compare_utf16(&a[p..], &b[p..]) {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        }
    }

    /// `ucol_getAttribute()`.
    pub fn attribute(&self, attr: i32) -> Result<i32, UErrorCode> {
        let (d, e) = (&self.defaults, &self.set);
        Ok(match attr {
            FRENCH => on_off(e.french.unwrap_or(d.french)),
            ALTERNATE => {
                if e.shifted.unwrap_or(d.shifted) {
                    SHIFTED
                } else {
                    NON_IGNORABLE
                }
            }
            CASE_FIRST => e.case_first.unwrap_or(d.case_first),
            CASE_LEVEL => on_off(e.case_level.unwrap_or(false)),
            NORMALIZATION => on_off(e.normalization.unwrap_or(d.normalization)),
            STRENGTH => e.strength.unwrap_or(TERTIARY),
            HIRAGANA => OFF,
            NUMERIC => on_off(e.numeric.unwrap_or(false)),
            _ => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        })
    }

    /// `ucol_setAttribute()`.
    pub fn set_attribute(&mut self, attr: i32, value: i32) -> Result<(), UErrorCode> {
        let mut e = self.set;
        match attr {
            FRENCH => e.french = flag(value)?,
            ALTERNATE => {
                e.shifted = match value {
                    SHIFTED => Some(true),
                    NON_IGNORABLE => Some(false),
                    DEFAULT => None,
                    _ => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
                }
            }
            CASE_FIRST => {
                e.case_first = match value {
                    OFF | LOWER_FIRST | UPPER_FIRST => Some(value),
                    DEFAULT => None,
                    _ => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
                }
            }
            CASE_LEVEL => e.case_level = flag(value)?,
            NORMALIZATION => e.normalization = flag(value)?,
            STRENGTH => {
                e.strength = match value {
                    PRIMARY | SECONDARY | TERTIARY | QUATERNARY | IDENTICAL => Some(value),
                    DEFAULT => None,
                    _ => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
                }
            }
            HIRAGANA => {
                flag(value)?;
                return Ok(());
            }
            NUMERIC => e.numeric = flag(value)?,
            _ => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        }
        self.coll = build(&self.resolved, self.defaults, &e)?;
        self.set = e;
        Ok(())
    }

    /// `ucol_getStrength()`.
    pub fn strength(&self) -> i32 {
        self.attribute(STRENGTH).unwrap_or(TERTIARY)
    }

    /// `ucol_setStrength()` (errors ignored, as ICU's C API does).
    pub fn set_strength(&mut self, s: i32) {
        let _ = self.set_attribute(STRENGTH, s);
    }

    /// `ucol_getRules()`: the tailoring rules (empty for the root collator).
    pub fn rules(&self) -> Vec<u16> {
        self.resolved
            .data
            .map(|(_, t)| t.rules.encode_utf16().collect())
            .unwrap_or_default()
    }

    /// `ucol_getLocaleByType()`.
    pub fn locale_by_type(&self, ty: i32) -> Result<String, UErrorCode> {
        match ty {
            ACTUAL_LOCALE => Ok(self.resolved.actual.clone()),
            VALID_LOCALE => Ok(self.resolved.valid.clone()),
            _ => Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        }
    }

    /// `ucol_getSortKey()` without the trailing NUL.
    pub fn sort_key(&self, s: &[u16]) -> Option<Vec<u8>> {
        let mut k = Vec::new();
        let Ok(()) = self.coll.as_borrowed().write_sort_key_utf16_to(s, &mut k);
        Some(k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With numeric ordering on, comparisons of strings that share a
    /// prefix equal ICU4C 74.2's, including where its identical-prefix skip
    /// starts inside a number (supplementary digits everywhere, digits from
    /// U+0660 that a tailoring does not map).
    #[test]
    fn numeric_prefix_cut_matches_icu4c() {
        use crate::sys::ucol::Collator as Icu;
        let parts: Vec<Vec<u16>> = [
            "1", "9", "0", "12", "２", "１", "٢", "۵", "𝟐", "𝟗", "n", "a", "\u{301}", " ", "-",
            "ä", "ö", "ｶ", "ー", "ch", "日",
        ]
        .iter()
        .map(|s| s.encode_utf16().collect())
        .collect();
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % n as u64).unwrap_or(0)
        };
        let locales = [
            "en",
            "root",
            "sv",
            "fi",
            "da",
            "nb",
            "ja",
            "de",
            "zh",
            "ar",
            "fa",
            "th",
            "hi",
            "@collation=search",
            "@collation=eor",
            "sv@collation=search",
            "ja@collation=unihan",
        ];
        // Cases where ICU4X's own prefix skip gives another answer.
        let mut quirks = 0;
        for loc in locales {
            let (mut ours, _) = Collator::open(loc).unwrap();
            ours.set_attribute(NUMERIC, ON).unwrap();
            let (mut icu, _) = Icu::open(loc).unwrap();
            icu.set_attribute(NUMERIC, ON).unwrap();
            for _ in 0..4000 {
                let mut piece = |k: usize| {
                    let mut v = Vec::new();
                    for _ in 0..next(k) {
                        v.extend_from_slice(&parts[next(parts.len())]);
                    }
                    v
                };
                let prefix = piece(4);
                let (sa, sb) = (piece(3), piece(3));
                let a = [prefix.as_slice(), &sa].concat();
                let b = [prefix.as_slice(), &sb].concat();
                let want = icu.strcoll(&a, &b);
                assert_eq!(
                    ours.strcoll(&a, &b),
                    want,
                    "{loc}: {:?} vs {:?}",
                    String::from_utf16_lossy(&a),
                    String::from_utf16_lossy(&b)
                );
                let uncut = ours.coll.as_borrowed().compare_utf16(&a, &b) as i32;
                quirks += usize::from(uncut != want);
            }
        }
        assert!(quirks > 100, "{quirks}");
    }

    fn loc(l: &str) -> (i32, String, String) {
        let (c, st) = Collator::open(l).unwrap();
        (
            st.0,
            c.locale_by_type(VALID_LOCALE).unwrap(),
            c.locale_by_type(ACTUAL_LOCALE).unwrap(),
        )
    }

    /// `ucol_open()`'s warnings and locales, from ICU 74.2 (a fresh
    /// process each, as php8.5 -d extension=intl gives them).
    #[test]
    fn open_locales_match_icu74() {
        for (l, st, valid, actual) in [
            ("root", 0, "root", "root"),
            ("en", -127, "en", "root"),
            ("en_US", -127, "en_US", "root"),
            ("en_US_POSIX", 0, "en_US_POSIX", "en_US_POSIX"),
            ("xx", -127, "root", "root"),
            ("xx_YY", -127, "root", "root"),
            ("de", -127, "de", "root"),
            ("de_DE", -128, "de", "root"),
            ("de_AT", -127, "de_AT", "root"),
            (
                "de_DE@collation=phonebook",
                -128,
                "de@collation=phonebook",
                "de@collation=phonebook",
            ),
            (
                "de@collation=phonebook",
                0,
                "de@collation=phonebook",
                "de@collation=phonebook",
            ),
            (
                "de_AT@collation=phonebook",
                0,
                "de_AT@collation=phonebook",
                "de_AT@collation=phonebook",
            ),
            (
                "es@collation=traditional",
                0,
                "es@collation=traditional",
                "es@collation=traditional",
            ),
            ("es_ES", -128, "es", "es"),
            ("fr_CA", 0, "fr_CA", "fr_CA"),
            ("fr", -127, "fr", "root"),
            ("zh", 0, "zh", "zh"),
            ("zh_TW", -128, "zh_Hant_TW", "zh@collation=stroke"),
            ("zh_Hant_TW", -128, "zh_Hant_TW", "zh@collation=stroke"),
            ("zh_CN", -128, "zh_Hans_CN", "zh"),
            ("zh_Hant", -128, "zh_Hant", "zh@collation=stroke"),
            (
                "zh_Hant@collation=pinyin",
                -128,
                "zh_Hant@collation=pinyin",
                "zh",
            ),
            ("ja", 0, "ja", "ja"),
            ("ja_JP", -128, "ja", "ja"),
            ("sr_Latn", 0, "sr_Latn", "sr_Latn"),
            ("sr_Latn_RS", -128, "sr_Latn_RS", "sr_Latn"),
            ("sr", 0, "sr", "sr"),
            ("sr_RS", -128, "sr_Cyrl_RS", "sr"),
            ("nb", -128, "nb", "no"),
            ("nn", -128, "nn", "no"),
            ("sv", 0, "sv", "sv"),
            (
                "sv@collation=search",
                0,
                "sv@collation=search",
                "sv@collation=search",
            ),
            (
                "sv@collation=searchjl",
                -127,
                "sv@collation=search",
                "sv@collation=search",
            ),
            ("en@collation=phonebook", -127, "en", "root"),
            ("ru_RU", -128, "ru", "ru"),
            ("lt_LT", -128, "lt", "lt"),
            ("th", 0, "th", "th"),
            ("ar_SA", -128, "ar_SA", "ar"),
            ("he_IL", -128, "he_IL", "he"),
            ("iw_IL", -128, "he_IL", "he"),
            ("in", -127, "id", "root"),
            ("id", -127, "id", "root"),
            ("yue", -128, "zh_Hant", "zh@collation=stroke"),
            ("pa_IN", -128, "pa_Guru_IN", "pa"),
            ("ff_Adlm", 0, "ff_Adlm", "ff_Adlm"),
            ("en_GB", -128, "en", "root"),
            ("da", 0, "da", "da"),
            ("xx@collation=phonebook", -127, "root", "root"),
            ("de@collation=bogus", -127, "de", "root"),
            (
                "root@collation=emoji",
                0,
                "@collation=emoji",
                "@collation=emoji",
            ),
            (
                "en@collation=emoji",
                -127,
                "en@collation=emoji",
                "@collation=emoji",
            ),
        ] {
            assert_eq!(loc(l), (st, valid.to_owned(), actual.to_owned()), "{l}");
        }
    }

    /// Attribute defaults from the tailorings, as ICU 74.2 reports them.
    #[test]
    fn attribute_defaults_match_icu74() {
        for (l, attrs) in [
            ("en_US", [OFF, NON_IGNORABLE, OFF, OFF, OFF, TERTIARY, OFF]),
            ("fr_CA", [ON, NON_IGNORABLE, OFF, OFF, OFF, TERTIARY, OFF]),
            ("th", [OFF, SHIFTED, OFF, OFF, ON, TERTIARY, OFF]),
            (
                "da",
                [OFF, NON_IGNORABLE, UPPER_FIRST, OFF, OFF, TERTIARY, OFF],
            ),
            ("he_IL", [OFF, NON_IGNORABLE, OFF, OFF, ON, TERTIARY, OFF]),
            (
                "sv@collation=search",
                [OFF, NON_IGNORABLE, OFF, OFF, ON, TERTIARY, OFF],
            ),
        ] {
            let (c, _) = Collator::open(l).unwrap();
            let got: Vec<i32> = [0, 1, 2, 3, 4, 5, 7]
                .iter()
                .map(|&a| c.attribute(a).unwrap())
                .collect();
            assert_eq!(got, attrs, "{l}");
        }
    }

    #[test]
    fn compare_sort_keys_and_rules() {
        let (c, _) = Collator::open("en_US").unwrap();
        let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(c.strcoll(&u("a"), &u("B")), -1);
        assert_eq!(c.strcoll(&u("côte"), &u("cote")), 1);
        // collator_get_sort_key_variant7.phpt (ICU 62.1 to 76.1)
        let hex = |k: Vec<u8>| {
            k.iter().fold(String::new(), |mut h, b| {
                use std::fmt::Write as _;
                let _ = write!(h, "{b:02x}");
                h
            })
        };
        assert_eq!(hex(c.sort_key(&u("abc")).unwrap()), "2a2c2e01070107");
        assert_eq!(hex(c.sort_key(&u("")).unwrap()), "0101");
        assert_eq!(c.rules(), Vec::<u16>::new());
        let (de, _) = Collator::open("de_DE@collation=phonebook").unwrap();
        assert!(String::from_utf16(&de.rules()).unwrap().contains('ä'));
        let (mut fr, _) = Collator::open("fr").unwrap();
        // côte > coté forwards, < backwards (French), as in ICU 74.2
        assert_eq!(fr.strcoll(&u("côte"), &u("coté")), 1);
        fr.set_attribute(FRENCH, ON).unwrap();
        assert_eq!(fr.strcoll(&u("côte"), &u("coté")), -1);
        assert_eq!(fr.attribute(FRENCH).unwrap(), ON);
        assert_eq!(
            fr.set_attribute(FRENCH, 99),
            Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR)
        );
        assert_eq!(
            fr.set_attribute(42, ON),
            Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR)
        );
        // tailorings: [reorder Cyrl] for ru, y = i for lt (collator_compare_variant2.phpt)
        let (ru, _) = Collator::open("ru_RU").unwrap();
        assert_eq!(ru.strcoll(&u("а"), &u("b")), -1);
        assert_eq!(hex(ru.sort_key(&u("абг")).unwrap()), "27060c1001070107");
        let (lt, _) = Collator::open("lt_LT").unwrap();
        assert_eq!(lt.strcoll(&u("y"), &u("k")), -1);
    }

    /// `collator_create_errors.phpt`: bogus keyword lists.
    #[test]
    fn bogus_ids() {
        for l in [
            "uk-ua_CALIFORNIA@currency=;currency=GRN",
            "uk@currency=",
            "uk@=x",
            "x@a=b;;c=d",
        ] {
            assert_eq!(
                Collator::open(l).err(),
                Some(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
                "{l}"
            );
        }
        let (c, _) = Collator::open("de@collation=phonebook;collation=trad").unwrap();
        assert_eq!(
            c.locale_by_type(VALID_LOCALE).unwrap(),
            "de@collation=phonebook"
        );
        let (c, _) = Collator::open("de@COLLATION=PHONEBOOK").unwrap();
        assert_eq!(
            c.locale_by_type(ACTUAL_LOCALE).unwrap(),
            "de@collation=phonebook"
        );
    }
}
