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
//! ICU4X always brings its input to NFD, while ICU4C with
//! `UCOL_NORMALIZATION_MODE` off collates text that is not in FCD form in
//! its raw order; a grapheme joiner between the code points NFD would
//! swap keeps that order ([`raw_order`]).
//!
//! Differences from ICU4C that remain: with normalization off, a
//! discontiguous contraction ICU4C completes past an out-of-order mark,
//! and U+0344 and the Tibetan composite vowels, which ICU4C reads as one
//! code point and ICU4X as two marks (`raw_order_matches_icu4c_random`
//! lists the cases); with normalization on, ICU4C's backward FCD check
//! reads a trail surrogate's tccc as 0, and where a failed discontiguous
//! contraction backs up past a normalized segment it normalizes a
//! supplementary combining mark apart from the marks after it
//! (`fcd_segments_match_icu4c`); ICU4X's decompositions are Unicode 18's, which differ
//! from ICU 74's (Unicode 15.1) only for code points 15.1 leaves
//! unassigned; and ICU's unified cache, which makes some valid locales
//! depend on which collators the process opened before, is not modelled:
//! every result is the one a fresh process gets.
//!
//! One ICU4C quirk is reproduced: its `doCompare()` skips an identical
//! prefix and backs up only over the code units its unsafe-backward set
//! (and, with numeric ordering on, `isDigit()`) names, so where that set
//! misses one it compares from a point the whole strings would not, and
//! contradicts its own sort keys. The set is precomputed in ICU 56's
//! `collunsafe.h`, without the combining marks of Unicode 9 to 15.1;
//! `isDigit()` tests a supplementary digit's lead surrogate, and in a
//! tailoring knows only the digits it maps; and a variable character's
//! following ignorables (shifted) and a French secondary level are cut
//! apart too. So Swedish with numeric ordering puts `9１２` before `9n`, and
//! `·ﾞ` sorts after `·` in Thai. ICU4X's own prefix skip is exact;
//! [`Collator::strcoll`] compares from where ICU4C does
//! ([`super::coll_unsafe_data`], generated from ICU4C 74.2), except before
//! a code point with a prefix condition, which ICU4C matches back into the
//! prefix.

use std::borrow::Cow;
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
use super::coll_unsafe_data::{ROOT, ROOT_DIGITS, ROOT_PREFIXED, ROOT_PREFIXES, TAILORINGS};
use super::fastlatin;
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
    /// The tailoring's fast-Latin table, if it has one.
    fast_table: Option<fastlatin::Table>,
    /// `CollationSettings::fastLatinOptions` and `fastLatinPrimaries`, if
    /// they are not -1.
    fast: Option<fastlatin::Fast>,
}

/// What ICU4C's `CollationData::isUnsafeBackward()` reads for a
/// collator's data beyond root's set, and its code points with a prefix
/// condition.
#[derive(Debug, Clone, Copy)]
struct UnsafeBackward {
    /// Root's set, a bit per code unit.
    root: &'static [u64; 1024],
    /// Code units the tailoring's set adds to root's.
    extra: &'static [(u16, u16)],
    /// The digits from U+0660 the data tags as digits.
    digits: &'static [(u16, u16)],
    /// The code points with a prefix condition.
    prefixed: &'static [(u32, u32)],
    /// The prefix conditions: each prefix and the code point.
    prefixes: &'static [&'static [u16]],
}

/// Whether `x` falls in one of the sorted inclusive ranges `r`.
fn in_ranges<T: Ord + Copy>(r: &[(T, T)], x: T) -> bool {
    r.binary_search_by(|&(s, e)| {
        if e < x {
            Ordering::Less
        } else if s > x {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    })
    .is_ok()
}

/// Root's unsafe-backward set as a bit per code unit.
fn root_bits() -> &'static [u64; 1024] {
    static BITS: std::sync::OnceLock<[u64; 1024]> = std::sync::OnceLock::new();
    BITS.get_or_init(|| {
        let mut b = [0u64; 1024];
        for &(s, e) in ROOT {
            for u in s..=e {
                b[usize::from(u >> 6)] |= 1 << (u & 63);
            }
        }
        b
    })
}

impl UnsafeBackward {
    fn of(res: &Resolved) -> Self {
        let (b, t) = res
            .data
            .map_or(("root", "standard"), |(b, t)| (b.name, t.name));
        TAILORINGS
            .binary_search_by(|&(k, ..)| {
                let (kb, kt) = k.split_once('/').unwrap_or((k, ""));
                kb.cmp(b).then_with(|| kt.cmp(t))
            })
            .map_or(
                Self {
                    root: root_bits(),
                    extra: &[],
                    digits: ROOT_DIGITS,
                    prefixed: ROOT_PREFIXED,
                    prefixes: ROOT_PREFIXES,
                },
                |i| Self {
                    root: root_bits(),
                    extra: TAILORINGS[i].1,
                    digits: TAILORINGS[i].2,
                    prefixed: TAILORINGS[i].3,
                    prefixes: TAILORINGS[i].4,
                },
            )
    }

    /// `isUnsafeBackward(u, numeric)`.
    fn contains(self, u: u16, numeric: bool) -> bool {
        self.root[usize::from(u >> 6)] >> (u & 63) & 1 != 0
            || (!self.extra.is_empty() && in_ranges(self.extra, u))
            || (numeric
                && ((0x30..=0x39).contains(&u) || (u >= 0x660 && in_ranges(self.digits, u))))
    }
}

/// Where ICU4C's `doCompare()` starts comparing `a` and `b`: past their
/// identical prefix, backed up while the code unit there is unsafe (0 when
/// there is no such prefix). A code point there with a prefix condition
/// has its mapping looked up back into the identical prefix; the start then
/// moves back over the longest prefix that matches, which adds the same
/// weights to both strings, except with French secondaries, which read
/// them last: there the whole strings are compared. Returns ICU4C's
/// `equalPrefixLength` and that start, or `None` for equal strings.
fn c_cut(
    set: UnsafeBackward,
    numeric: bool,
    french: bool,
    a: &[u16],
    b: &[u16],
) -> Option<(usize, usize)> {
    let eq = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    if eq == a.len() && eq == b.len() {
        return None;
    }
    if eq == 0 {
        return Some((0, 0));
    }
    let mut p = eq;
    if a.get(eq).is_some_and(|&c| set.contains(c, numeric))
        || b.get(eq).is_some_and(|&c| set.contains(c, numeric))
    {
        loop {
            p -= 1;
            if p == 0 || !set.contains(a[p], numeric) {
                break;
            }
        }
    }
    if p == 0 {
        return Some((0, 0));
    }
    // The longest prefix condition of the code point at p that the text
    // before p (the same in both strings) ends with.
    let context = |s: &[u16]| -> usize {
        let Some(Ok(c)) = char::decode_utf16(s[p..].iter().copied()).next() else {
            return 0;
        };
        if !in_ranges(set.prefixed, u32::from(c)) {
            return 0;
        }
        let at = &s[p..p + c.len_utf16()];
        set.prefixes
            .iter()
            .filter(|pc| pc.len() > at.len() && pc.ends_with(at))
            .map(|pc| &pc[..pc.len() - at.len()])
            .filter(|pre| a[..p].ends_with(pre))
            .map(<[u16]>::len)
            .max()
            .unwrap_or(0)
    };
    let back = context(a).max(context(b));
    Some(if back == 0 {
        (p, p)
    } else if french {
        (p, 0)
    } else {
        (p, p - back)
    })
}

/// The canonical combining class of the first (`lead`) or last code point
/// of `c`'s canonical decomposition (ICU's lccc and tccc).
fn lead_trail_ccc(c: u32, lead: bool) -> u8 {
    match crate::norm::raw_decomposition(crate::norm::Form::Nfd, c) {
        None => crate::norm::combining_class(c),
        Some(d) => {
            let mut cps = char::decode_utf16(d.iter().copied()).map(|r| r.map_or(0, u32::from));
            let next = if lead { cps.next() } else { cps.last() };
            next.map_or(0, |n| lead_trail_ccc(n, lead))
        }
    }
}

/// Where an identical-strength sort key's identical level starts: after
/// its last level separator (the level's own bytes are 02 and up).
fn levels_end(k: &[u8]) -> usize {
    k.iter().rposition(|&b| b == 1).map_or(k.len(), |i| i + 1)
}

/// The code points `compareNFDIter()` compares at the identical level
/// with normalization off: each one's full decomposition, not reordered,
/// U+FFFE (the merge separator) as -1; the end, lower still, is the end.
fn decomposed(s: &[u16]) -> Vec<i32> {
    fn push(out: &mut Vec<i32>, c: u32) {
        match crate::norm::raw_decomposition(crate::norm::Form::Nfd, c) {
            Some(d) => {
                for r in char::decode_utf16(d.iter().copied()) {
                    push(out, r.map_or(0xFFFD, u32::from));
                }
            }
            None if c == 0xFFFE => out.push(-1),
            None => out.push(i32::try_from(c).unwrap_or(i32::MAX)),
        }
    }
    let mut out = Vec::with_capacity(s.len());
    for r in char::decode_utf16(s.iter().copied()) {
        push(
            &mut out,
            r.map_or_else(|e| u32::from(e.unpaired_surrogate()), u32::from),
        );
    }
    out
}

/// Result of attempting ICU4C's [`c_cut`] directly on UTF-8 slices.
enum CutUtf8 {
    /// Strings are byte-for-byte identical.
    Equal,
    /// Compare suffixes starting at UTF-8 byte offset `p` (where `eq == p`).
    Cut(usize),
    /// Supplementary char or prefix condition at/before the cut: fall back to
    /// exact UTF-16 [`c_cut`].
    Fallback,
}

/// Mirrors [`c_cut`] directly on valid UTF-8 `a` and `b` without UTF-16
/// conversion.
fn c_cut_utf8(set: UnsafeBackward, numeric: bool, a: &str, b: &str) -> CutUtf8 {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut byte_eq = ab.iter().zip(bb).take_while(|(x, y)| x == y).count();
    if byte_eq == ab.len() && byte_eq == bb.len() {
        return CutUtf8::Equal;
    }
    while byte_eq > 0 && !a.is_char_boundary(byte_eq) {
        byte_eq -= 1;
    }
    let next_a = a[byte_eq..].chars().next();
    let next_b = b[byte_eq..].chars().next();
    // Two distinct supplementary code points may share a UTF-16 lead surrogate,
    // shifting ICU4C's UTF-16 `eq` by 1 code unit; fall back to UTF-16.
    if next_a.is_some_and(|c| u32::from(c) > 0xFFFF)
        || next_b.is_some_and(|c| u32::from(c) > 0xFFFF)
    {
        return CutUtf8::Fallback;
    }
    if byte_eq == 0 {
        return CutUtf8::Cut(0);
    }
    let next_a_u16 = next_a.and_then(|c| u16::try_from(u32::from(c)).ok());
    let next_b_u16 = next_b.and_then(|c| u16::try_from(u32::from(c)).ok());
    let mut p = byte_eq;
    if next_a_u16.is_some_and(|u| set.contains(u, numeric))
        || next_b_u16.is_some_and(|u| set.contains(u, numeric))
    {
        for (idx, ch) in a[..byte_eq].char_indices().rev() {
            let Ok(u) = u16::try_from(u32::from(ch)) else {
                return CutUtf8::Fallback;
            };
            p = idx;
            if p == 0 || !set.contains(u, numeric) {
                break;
            }
        }
    }
    if p == 0 {
        return CutUtf8::Cut(0);
    }
    if a[p..]
        .chars()
        .next()
        .is_some_and(|c| in_ranges(set.prefixed, u32::from(c)))
        || b[p..]
            .chars()
            .next()
            .is_some_and(|c| in_ranges(set.prefixed, u32::from(c)))
    {
        return CutUtf8::Fallback;
    }
    CutUtf8::Cut(p)
}

/// Encodes `s` into stack scratch `buf`, returning `Some(&buf[..n])` if `s`
/// fits within `buf.len()` UTF-16 code units.
#[inline]
fn encode_utf16_stack<'a>(s: &str, buf: &'a mut [u16; 128]) -> Option<&'a [u16]> {
    if s.len() > buf.len() {
        return None;
    }
    let mut n = 0usize;
    for u in s.encode_utf16() {
        buf[n] = u;
        n += 1;
    }
    Some(&buf[..n])
}

/// Whether UTF-16 code unit `u` lies in a BMP block verified to have `lccc == 0`
/// against `norm::data::CCC` and `NFC_RAW` (never matches any combining mark,
/// UTF-16 surrogate `0xD800..=0xDFFF`, or Tibetan composite vowel
/// `U+0F73`/`U+0F75`/`U+0F81`).
#[inline]
const fn is_zero_lccc_u16(u: u16) -> bool {
    matches!(
        u,
        0x0000..=0x02FF
            | 0x0370..=0x0482
            | 0x0488..=0x0590
            | 0x1E00..=0x20CF
            | 0x309B..=0xA66E
            | 0xAC00..=0xD7A3
    )
}

/// Whether every character in valid UTF-8 `s` lies in a verified zero-LCCC
/// BMP block (so `raw_order` is guaranteed to leave `s` untouched).
#[inline]
fn is_all_zero_lccc_utf8(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b0 = bytes[i];
        if b0 < 0x80 {
            i += 1;
        } else if (0xC2..=0xDF).contains(&b0) {
            let b1 = bytes[i + 1];
            let ok = match b0 {
                0xC2..=0xCB | 0xCE..=0xD1 | 0xD3..=0xD5 => true,
                0xCD => b1 >= 0xB0,
                0xD2 => !(0x83..=0x87).contains(&b1),
                0xD6 => b1 <= 0x90,
                _ => false,
            };
            if !ok {
                return false;
            }
            i += 2;
        } else if (0xE0..=0xEF).contains(&b0) {
            let b1 = bytes[i + 1];
            let b2 = bytes[i + 2];
            let cp =
                (u16::from(b0 & 0x0F) << 12) | (u16::from(b1 & 0x3F) << 6) | u16::from(b2 & 0x3F);
            if !is_zero_lccc_u16(cp) {
                return false;
            }
            i += 3;
        } else {
            return false;
        }
    }
    true
}

/// `s` as ICU4C collates it with normalization off, in its raw order, for
/// ICU4X, which brings its input to NFD: U+034F COMBINING GRAPHEME JOINER
/// (a starter, completely ignorable) goes between each two code points
/// that canonical reordering would swap (the first one's tccc above the
/// second one's lccc, which is not 0), so each run between them is FCD,
/// which ICU4C collates the same with or without normalization; and before
/// a Tibetan composite vowel (U+0F73, U+0F75, U+0F81) after a non-starter.
#[inline]
fn raw_order(text: &[u16]) -> Cow<'_, [u16]> {
    // Skip `raw_order_marks` when every code unit lies in a verified
    // zero-LCCC BMP block (ASCII, Latin, Greek, Cyrillic, Armenian, CJK, Hangul).
    if text.iter().all(|&u| is_zero_lccc_u16(u)) {
        Cow::Borrowed(text)
    } else {
        raw_order_marks(text)
    }
}

/// [`raw_order`] of text with a code unit outside the verified zero-LCCC blocks.
#[inline(never)]
fn raw_order_marks(text: &[u16]) -> Cow<'_, [u16]> {
    let mut out: Option<Vec<u16>> = None;
    let mut prev = 0u32;
    let mut at = 0;
    while at < text.len() {
        let u0 = text[at];
        if is_zero_lccc_u16(u0) {
            if let Some(o) = out.as_mut() {
                o.push(u0);
            }
            prev = u32::from(u0);
            at += 1;
            continue;
        }
        let (cp, len) = match char::decode_utf16(text[at..].iter().copied()).next() {
            Some(Ok(c)) => (u32::from(c), c.len_utf16()),
            _ => (u32::from(u0), 1),
        };
        // Only U+0F73, U+0F75 and U+0F81 have an lccc other than their ccc.
        let lccc = match cp {
            0..0x300 => 0,
            0xF73 | 0xF75 | 0xF81 => 129,
            _ => crate::norm::combining_class(cp),
        };
        // A Tibetan composite vowel is one code point to ICU4C, two to ICU4X,
        // whose first can complete a discontiguous contraction before it.
        let tccc = || {
            if prev < 0xC0 {
                0
            } else {
                lead_trail_ccc(prev, false)
            }
        };
        if lccc != 0 && (tccc() > lccc || (matches!(cp, 0xF73 | 0xF75 | 0xF81) && tccc() != 0)) {
            out.get_or_insert_with(|| {
                let mut v = Vec::with_capacity(text.len() + 4);
                v.extend_from_slice(&text[..at]);
                v
            })
            .push(0x34F);
        }
        if let Some(o) = out.as_mut() {
            o.extend_from_slice(&text[at..at + len]);
        }
        prev = cp;
        at += len;
    }
    out.map_or(Cow::Borrowed(text), Cow::Owned)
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

/// The `CollationSettings::options` bits `CollationFastLatin` reads (its
/// maxVariable bits are the tailoring's, which [`fastlatin::Table`] adds).
fn fast_options(d: Defaults, e: &Explicit) -> u32 {
    // UCOL_PRIMARY..UCOL_IDENTICAL are 0..=15.
    let mut o =
        u32::try_from(e.strength.unwrap_or(TERTIARY)).unwrap_or(2) << fastlatin::STRENGTH_SHIFT;
    if e.shifted.unwrap_or(d.shifted) {
        o |= fastlatin::SHIFTED;
    }
    match e.case_first.unwrap_or(d.case_first) {
        LOWER_FIRST => o |= fastlatin::CASE_FIRST,
        UPPER_FIRST => o |= fastlatin::CASE_FIRST | fastlatin::UPPER_FIRST,
        _ => {}
    }
    if e.case_level.unwrap_or(false) {
        o |= fastlatin::CASE_LEVEL;
    }
    if e.french.unwrap_or(d.french) {
        o |= fastlatin::BACKWARD_SECONDARY;
    }
    if e.numeric.unwrap_or(false) {
        o |= fastlatin::NUMERIC;
    }
    o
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
        // `Collator::createInstance()` refuses a bogus `Locale(loc)` (a
        // language of 12 characters or more, or a name `uloc_getName()`
        // rejects).
        if crate::uloc::locale_init(locale.as_bytes()).is_none() {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        // `Locale(loc)` reads a BCP 47 tag with an extension as
        // `uloc_forLanguageTag()` does (`ulocimp_getName`), so
        // `en-u-ks-level1` is `en@colstrength=primary`.
        let tag;
        let locale = if crate::uloc::has_bcp47_extension(locale.as_bytes()) {
            tag = crate::uloc::name(locale.as_bytes())
                .map(|v| String::from_utf8_lossy(&v).into_owned())?;
            tag.as_str()
        } else {
            locale
        };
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
        let (b, t) = resolved
            .data
            .map_or(("root", "standard"), |(b, t)| (b.name, t.name));
        let fast_table = fastlatin::Table::of(b, t);
        let fast = fast_table.and_then(|f| f.options(fast_options(defaults, &set)));
        Ok((
            Self {
                coll,
                resolved,
                defaults,
                set,
                unsafe_backward,
                fast_table,
                fast,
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
            fast_table: self.fast_table,
            fast: self.fast.clone(),
        })
    }

    /// Cold UTF-16 fallback for [`Self::strcoll_utf8`], using stack `[u16; 128]`
    /// scratch buffers before falling back to heap `Vec<u16>`.
    #[cold]
    #[inline(never)]
    fn strcoll_utf8_via_utf16(&self, a: &str, b: &str) -> i32 {
        let mut ba = [0u16; 128];
        let mut bb = [0u16; 128];
        match (
            encode_utf16_stack(a, &mut ba),
            encode_utf16_stack(b, &mut bb),
        ) {
            (Some(ua), Some(ub)) => self.strcoll(ua, ub),
            (Some(ua), None) => {
                let ub = crate::ustr::str_u16(b);
                self.strcoll(ua, &ub)
            }
            (None, Some(ub)) => {
                let ua = crate::ustr::str_u16(a);
                self.strcoll(&ua, ub)
            }
            (None, None) => {
                let ua = crate::ustr::str_u16(a);
                let ub = crate::ustr::str_u16(b);
                self.strcoll(&ua, &ub)
            }
        }
    }

    /// `ucol_strcoll()` directly on validated UTF-8 strings (`-1`/`0`/`1`),
    /// avoiding `Vec<u16>` heap allocations and skipping `raw_order_marks` when
    /// all code points lie in verified zero-LCCC blocks.
    ///
    /// # Observability invariants
    /// - Produces identical results to `self.strcoll(&ustr::str_u16(a), &ustr::str_u16(b))`
    ///   for every valid UTF-8 `(a, b)`, locale, and `UCOL_*` setting:
    ///   - Exact ICU4C `c_cut` prefix-cut (falls back to UTF-16 on supplementary
    ///     code points or prefix-conditioned characters at the cut).
    ///   - Exact `CollationFastLatin` fast path via stack `[u16; 128]` buffers,
    ///     preserving `UCOL_IDENTICAL` tie-breaking.
    ///   - Exact `raw_order` CGJ insertion and `UCOL_IDENTICAL` non-FCD
    ///     `decomposed()` tie-breaking when any code point falls outside the
    ///     verified zero-LCCC blocks.
    pub fn strcoll_utf8(&self, a: &str, b: &str) -> i32 {
        if a.as_bytes() == b.as_bytes() {
            return 0;
        }
        let p = match c_cut_utf8(self.unsafe_backward, self.set.numeric == Some(true), a, b) {
            CutUtf8::Equal => return 0,
            CutUtf8::Cut(p) => p,
            CutUtf8::Fallback => return self.strcoll_utf8_via_utf16(a, b),
        };
        let (sa, sb) = (&a[p..], &b[p..]);
        if let Some(fast) = &self.fast {
            let is_latin_start = |s: &str| {
                s.as_bytes()
                    .first()
                    .is_none_or(|&b| b < 0x80 || (0xC2..=0xC5).contains(&b))
            };
            if is_latin_start(sa) && is_latin_start(sb) {
                let mut ba = [0u16; 128];
                let mut bb = [0u16; 128];
                if let (Some(ua), Some(ub)) = (
                    encode_utf16_stack(sa, &mut ba),
                    encode_utf16_stack(sb, &mut bb),
                ) {
                    if let Some(r) = fast.compare(ua, ub) {
                        if r != 0 || self.strength() != IDENTICAL {
                            return r;
                        }
                    }
                }
            }
        }
        if self.raw_order() && !(is_all_zero_lccc_utf8(sa) && is_all_zero_lccc_utf8(sb)) {
            return self.strcoll_utf8_via_utf16(a, b);
        }
        match self.coll.as_borrowed().compare(sa, sb) {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        }
    }

    /// `ucol_strcoll()` → -1/0/1.
    pub fn strcoll(&self, a: &[u16], b: &[u16]) -> i32 {
        // ICU4C's start, which differs from ICU4X's exact one where its
        // unsafe-backward set misses a code unit (see the module doc).
        let Some((eq, p)) = c_cut(
            self.unsafe_backward,
            self.set.numeric == Some(true),
            self.set.french.unwrap_or(self.defaults.french),
            a,
            b,
        ) else {
            return 0;
        };
        // `CollationFastLatin::compareUTF16()`, where ICU4C takes it.
        if let Some(fast) = &self.fast {
            let (fa, fb) = (&a[eq..], &b[eq..]);
            if fa.first().is_none_or(|&c| c <= fastlatin::LATIN_MAX)
                && fb.first().is_none_or(|&c| c <= fastlatin::LATIN_MAX)
            {
                if let Some(r) = fast.compare(fa, fb) {
                    if r != 0 || self.strength() != IDENTICAL {
                        return r;
                    }
                }
            }
        }
        let (a, b) = (&a[p..], &b[p..]);
        let coll = self.coll.as_borrowed();
        let cmp = if self.raw_order() {
            let (ra, rb) = (raw_order(a), raw_order(b));
            if self.strength() == IDENTICAL
                && (matches!(ra, Cow::Owned(_)) || matches!(rb, Cow::Owned(_)))
            {
                // The levels in the raw order, then `compareNFDIter()`.
                let (ka, kb) = (self.key(&ra), self.key(&rb));
                ka[..levels_end(&ka)]
                    .cmp(&kb[..levels_end(&kb)])
                    .then_with(|| decomposed(a).cmp(&decomposed(b)))
            } else {
                coll.compare_utf16(&ra, &rb)
            }
        } else {
            coll.compare_utf16(a, b)
        };
        match cmp {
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
        self.fast = self
            .fast_table
            .and_then(|f| f.options(fast_options(self.defaults, &e)));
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

    /// `ucol_getSortKey()` directly on validated UTF-8 `s` without trailing NUL.
    pub fn sort_key_utf8(&self, s: &str) -> Option<Vec<u8>> {
        if !self.raw_order() || is_all_zero_lccc_utf8(s) {
            let mut k = Vec::new();
            let Ok(()) = self.coll.as_borrowed().write_sort_key_to(s, &mut k);
            return Some(k);
        }
        self.sort_key(&crate::ustr::str_u16(s))
    }

    /// `ucol_getSortKey()` without the trailing NUL.
    pub fn sort_key(&self, s: &[u16]) -> Option<Vec<u8>> {
        if !self.raw_order() {
            return Some(self.key(s));
        }
        let Cow::Owned(r) = raw_order(s) else {
            return Some(self.key(s));
        };
        let k = self.key(&r);
        if self.strength() != IDENTICAL {
            return Some(k);
        }
        // `writeIdenticalLevel()` writes the NFD of the text itself.
        let id = self.key(s);
        Some([&k[..levels_end(&k)], &id[levels_end(&id)..]].concat())
    }

    /// The primary weights of `s`, as its sort key has them.
    fn primaries(&self, s: &[u16]) -> Vec<u8> {
        let mut k = self.key(s);
        k.truncate(k.iter().position(|&b| b == 1).unwrap_or(k.len()));
        k
    }

    fn key(&self, s: &[u16]) -> Vec<u8> {
        let mut k = Vec::new();
        let Ok(()) = self.coll.as_borrowed().write_sort_key_utf16_to(s, &mut k);
        k
    }

    /// Whether text goes to ICU4X in ICU4C's raw order ([`raw_order`]):
    /// with normalization off.
    fn raw_order(&self) -> bool {
        !self
            .set
            .normalization
            .unwrap_or(self.defaults.normalization)
    }
}

/// Which texts can be equal to a needle, by the character they begin with.
#[derive(Debug)]
pub struct Beginnings<'a> {
    coll: &'a Collator,
    needle: &'a [u16],
    /// The primary weights of the needle, once asked for.
    weights: Option<Vec<u8>>,
    /// The answers so far, by the character.
    known: Vec<(char, bool)>,
}

impl<'a> Beginnings<'a> {
    pub fn new(coll: &'a Collator, needle: &'a [u16]) -> Self {
        Self {
            coll,
            needle,
            weights: None,
            known: Vec::new(),
        }
    }

    /// False if [`Collator::strcoll`] finds no text that begins as `s` does
    /// equal to the needle.
    pub fn may_be(&mut self, s: &[u16]) -> bool {
        let (Some(&a), Some(&b)) = (s.first(), self.needle.first()) else {
            return true;
        };
        let fast = self.coll.fast.as_ref();
        if fast.is_some_and(|fast| fast.begin_apart(a, b)) {
            return false;
        }
        let Some(Ok(c)) = char::decode_utf16(s.iter().copied()).next() else {
            return true;
        };
        // What follows may change the weights of `c`.
        let unsafe_backward = self.coll.unsafe_backward;
        let numeric = self.coll.set.numeric == Some(true);
        if s.get(c.len_utf16())
            .is_some_and(|&u| matches!(u, 0xD800..=0xDFFF) || unsafe_backward.contains(u, numeric))
        {
            return true;
        }
        match self.known.binary_search_by_key(&c, |&(c, _)| c) {
            Ok(i) => self.known[i].1,
            Err(i) => {
                let own = self.coll.primaries(c.encode_utf16(&mut [0; 2]));
                let (coll, needle) = (self.coll, self.needle);
                let weights = self.weights.get_or_insert_with(|| coll.primaries(needle));
                let may = weights.starts_with(&own);
                self.known.insert(i, (c, may));
                may
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where [`Beginnings`] says no, the comparison does too, at every
    /// length of the text.
    #[test]
    fn beginnings_leave_out_only_what_differs() {
        // Letters with their marks apart and together, contractions of
        // Czech, Danish, Hungarian and Spanish, digits, characters without
        // weights, Greek, Cyrillic with a breve apart, Thai vowels, jamo,
        // syllables, kana with the length mark, ideographs, emoji.
        const PARTS: &[&str] = &[
            "a",
            "A",
            "b",
            "c",
            "h",
            "ch",
            "Ch",
            "l",
            "ll",
            "aa",
            "å",
            "a\u{30A}",
            "ä",
            "e",
            "é",
            "e\u{301}",
            "\u{301}",
            "\u{327}\u{301}",
            "ß",
            "ss",
            "s",
            "z",
            "dzs",
            "æ",
            "ﬁ",
            "ı",
            "0",
            "1",
            "10",
            "٣",
            " ",
            "-",
            "’",
            "'",
            "\u{AD}",
            "\u{0}",
            "\u{200D}",
            "\u{34F}",
            "α",
            "ά",
            "σ",
            "ς",
            "и",
            "й",
            "и\u{306}",
            "ж",
            "เ",
            "ก",
            "เก",
            "ᄀ",
            "ᅡ",
            "각",
            "가",
            "か",
            "が",
            "カ",
            "ー",
            "ｶ",
            "日",
            "本",
            "語",
            "\u{20000}",
            "😀",
            "👍🏽",
            "א",
            "ب",
            "क्ष",
            "\u{FFFE}",
        ];
        let locales = [
            "",
            "da",
            "sv",
            "de@collation=phonebook",
            "cs",
            "hu",
            "es@collation=traditional",
            "fr_CA",
            "th",
            "ja",
            "zh",
            "ko",
            "ru",
            "ar",
            "vi",
            "en-u-ka-shifted",
            "en-u-kn-true",
            "en-u-kk-true",
            "en-u-ks-level1",
        ];
        let mut x = 7u32;
        let mut random = |n: usize| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as usize % n
        };
        let mut left_out = 0;
        for l in locales {
            let (mut coll, _) = Collator::open(l).unwrap();
            for round in 0..240 {
                if round == 120 {
                    coll.set_strength(SECONDARY);
                }
                let mut text = |most: usize| -> Vec<u16> {
                    let parts = (0..=random(most)).map(|_| PARTS[random(PARTS.len())]);
                    parts.flat_map(str::encode_utf16).collect()
                };
                let (needle, s) = (text(2), text(8));
                let mut beginnings = Beginnings::new(&coll, &needle);
                for p in 0..s.len() {
                    if !beginnings.may_be(&s[p..]) {
                        left_out += 1;
                        for q in p + 1..=s.len() {
                            assert_ne!(coll.strcoll(&s[p..q], &needle), 0, "{l} {s:x?} {p} {q}");
                        }
                    }
                }
            }
        }
        assert!(left_out > 10_000, "{left_out}");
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

    #[test]
    fn zero_lccc_blocks_are_exact() {
        // Exhaustively verify every BMP code unit accepted by `is_zero_lccc_u16`
        // has zero CCC, zero LCCC, and is not a surrogate.
        for u in 0..=0xFFFFu16 {
            if is_zero_lccc_u16(u) {
                assert!(!crate::ustr::is_surrogate(u), "surrogate U+{u:04X}");
                assert_eq!(
                    crate::norm::combining_class(u32::from(u)),
                    0,
                    "non-zero ccc U+{u:04X}"
                );
                assert_eq!(
                    lead_trail_ccc(u32::from(u), true),
                    0,
                    "non-zero lccc U+{u:04X}"
                );
            }
        }
        // Verify Cyrillic base (0x0400..=0x0482, 0x0488..=0x04FF) and Greek base
        // (0x0370..=0x03FF) are covered, while combining marks are never skipped.
        for u in (0x0370..=0x0482u16).chain(0x0488..=0x04FFu16) {
            assert!(is_zero_lccc_u16(u), "missed base U+{u:04X}");
            let mut buf = [0u8; 4];
            let s = char::from_u32(u32::from(u)).unwrap().encode_utf8(&mut buf);
            assert!(is_all_zero_lccc_utf8(s), "missed utf8 base U+{u:04X}");
        }
        for u in (0x0300..=0x036Fu16)
            .chain(0x0483..=0x0487u16)
            .chain([0x0F73u16, 0x0F75, 0x0F81])
        {
            assert!(!is_zero_lccc_u16(u), "skipped combining/tibetan U+{u:04X}");
            let mut buf = [0u8; 4];
            let s = char::from_u32(u32::from(u)).unwrap().encode_utf8(&mut buf);
            assert!(!is_all_zero_lccc_utf8(s), "skipped utf8 mark U+{u:04X}");
        }
        // Exhaustively verify `is_all_zero_lccc_utf8` has zero false positives
        // across all Unicode scalar values.
        let mut buf = [0u8; 4];
        for cp in 0..=0x10_FFFFu32 {
            let Some(ch) = char::from_u32(cp) else {
                continue;
            };
            let s = ch.encode_utf8(&mut buf);
            if is_all_zero_lccc_utf8(s) {
                assert_eq!(crate::norm::combining_class(cp), 0, "utf8 ccc U+{cp:04X}");
                assert_eq!(lead_trail_ccc(cp, true), 0, "utf8 lccc U+{cp:04X}");
            }
        }
    }

    #[test]
    fn strcoll_utf8_and_sort_key_utf8_match_utf16_parity() {
        let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let long_cyr_a = "Москва Санкт-Петербург ".repeat(8);
        let long_cyr_b = "Москва Самара ".repeat(8);
        let samples: Vec<&str> = vec![
            "",
            "a",
            "A",
            "abc",
            "abd",
            "côte",
            "coté",
            "cote",
            "Москва",
            "Минск",
            "Ёлка",
            "Елка",
            "й",
            "и\u{0306}",
            "а\u{0483}\u{0484}",
            "Αθήνα",
            "αθήνα",
            "Άλφα",
            "άλφα",
            "σ",
            "ς",
            "e\u{0301}",
            "é",
            "a\u{0300}\u{0316}",
            "a\u{0316}\u{0300}",
            "ä\u{10EFD}\u{0316}",
            "ä\u{1DF9}",
            "a\u{0301}\u{0F73}",
            "a\u{0F73}",
            "l·a",
            "l·b",
            "L·a",
            "カー",
            "キー",
            "a2",
            "a10",
            "9１２",
            "9n",
            "한글",
            "日本語",
            "😀a",
            "😁a",
            "a😀",
            "a😁",
            long_cyr_a.as_str(),
            long_cyr_b.as_str(),
        ];
        let configs = [
            ("root", false, TERTIARY),
            ("root", false, IDENTICAL),
            ("root", true, IDENTICAL),
            ("ru_RU", false, TERTIARY),
            ("ru_RU", false, IDENTICAL),
            ("el", false, TERTIARY),
            ("fr_CA", false, TERTIARY),
            ("da", false, TERTIARY),
            ("ja", false, TERTIARY),
            ("en-u-kn-true", false, TERTIARY),
            ("en-u-ka-shifted", false, SECONDARY),
        ];
        for (loc, norm, strength) in configs {
            let (mut c, _) = Collator::open(loc).unwrap();
            c.set_attribute(NORMALIZATION, if norm { ON } else { OFF })
                .unwrap();
            c.set_strength(strength);
            for &a in &samples {
                let ua = u(a);
                assert_eq!(
                    c.sort_key_utf8(a),
                    c.sort_key(&ua),
                    "sort_key_utf8 mismatch {loc} norm={norm} st={strength} a={a:?}"
                );
                for &b in &samples {
                    let ub = u(b);
                    assert_eq!(
                        c.strcoll_utf8(a, b),
                        c.strcoll(&ua, &ub),
                        "strcoll_utf8 mismatch {loc} norm={norm} st={strength} a={a:?} b={b:?}"
                    );
                }
            }
        }
    }

    /// `(locale, normalization, identical strength, a, b, compare(a, b),
    /// getSortKey(a), getSortKey(b))` from php8.5.
    type Case = (
        &'static str,
        bool,
        bool,
        &'static str,
        &'static str,
        i32,
        &'static str,
        &'static str,
    );

    /// The cases where this collator differs from ICU4C 74.2, listed.
    fn differences(cases: &[Case]) -> Vec<String> {
        let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let hex = |k: Vec<u8>| {
            k.iter().fold(String::new(), |mut h, b| {
                use std::fmt::Write as _;
                let _ = write!(h, "{b:02x}");
                h
            })
        };
        let mut bad = Vec::new();
        for &(loc, norm, identical, a, b, cmp, ka, kb) in cases {
            let (mut c, _) = Collator::open(loc).unwrap();
            c.set_attribute(NORMALIZATION, if norm { ON } else { OFF })
                .unwrap();
            if identical {
                c.set_strength(IDENTICAL);
            }
            let got = (
                c.strcoll(&u(a), &u(b)),
                hex(c.sort_key(&u(a)).unwrap()),
                hex(c.sort_key(&u(b)).unwrap()),
            );
            if got != (cmp, ka.to_owned(), kb.to_owned()) {
                bad.push(format!("{loc} n{} {a:?} {b:?}: {got:?}", u8::from(norm)));
            }
        }
        bad
    }

    /// Text not in canonical order (not FCD) with normalization off (the
    /// default in most locales), which ICU4C collates in its raw order; at
    /// the identical level its compare decomposes each code point without
    /// reordering and its sort key writes the NFD.
    #[test]
    #[allow(clippy::too_many_lines)]
    fn raw_order_matches_icu4c() {
        let cases: &[Case] = &[
            (
                "zh",
                false,
                false,
                "ä\u{10EFD}\u{316}",
                "ä\u{1DF9}",
                0,
                "a8014596a80107",
                "a8014596a80107",
            ),
            (
                "root",
                false,
                false,
                "ä\u{10EFD}\u{316}",
                "ä\u{1DF9}",
                0,
                "2a014596a80107",
                "2a014596a80107",
            ),
            (
                "root",
                true,
                false,
                "ä\u{10EFD}\u{316}",
                "ä\u{1DF9}",
                0,
                "2a0145a8960107",
                "2a0145a8960107",
            ),
            (
                "es@collation=traditional",
                false,
                false,
                "Cǅ\u{300}\u{1DF9}",
                "Cǅ\u{1AC1}",
                -1,
                "2e305c0143908aa801dce2d3e006",
                "2e305c014390a601dce2d3e005",
            ),
            (
                "cs",
                false,
                false,
                "ě",
                "é\u{1DFA}",
                1,
                "320145900106",
                "32014588a80107",
            ),
            (
                "ca",
                false,
                false,
                "å\u{308}\u{316}\u{300}",
                "å\u{327}",
                -1,
                "2a01459296a88a0109",
                "2a014592a00107",
            ),
            (
                "root",
                false,
                false,
                "a\u{308}\u{316}",
                "a\u{316}\u{308}",
                -1,
                "2a014596a80107",
                "2a0145a8960107",
            ),
            (
                "root",
                false,
                false,
                "ä\u{316}",
                "a\u{316}\u{308}",
                -1,
                "2a014596a80107",
                "2a0145a8960107",
            ),
            (
                "root",
                false,
                true,
                "a\u{308}\u{316}",
                "a\u{316}\u{308}",
                -1,
                "2a014596a80107010192d4cf39",
                "2a0145a8960107010192d4cf39",
            ),
            (
                "root",
                false,
                true,
                "ä\u{316}",
                "a\u{308}\u{316}",
                0,
                "2a014596a80107010192d4cf39",
                "2a014596a80107010192d4cf39",
            ),
        ];
        let bad = differences(cases);
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// [`raw_order`]'s shortcuts: nothing below U+00C0 has a tccc, nothing
    /// below U+0300 an lccc, and only three Tibetan vowels an lccc other
    /// than their ccc.
    #[test]
    fn raw_order_shortcuts_hold() {
        for c in (0..=0x10_FFFF).filter(|c| !(0xD800..0xE000).contains(c)) {
            let lccc = lead_trail_ccc(c, true);
            let short = match c {
                0..0x300 => 0,
                0xF73 | 0xF75 | 0xF81 => 129,
                _ => crate::norm::combining_class(c),
            };
            assert_eq!(lccc, short, "U+{c:04X}");
            if c < 0xC0 {
                assert_eq!(lead_trail_ccc(c, false), 0, "U+{c:04X}");
            }
        }
        let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert!(matches!(raw_order(&u("abc äé")), Cow::Borrowed(_)));
        assert!(matches!(raw_order(&u("a\u{316}\u{308}")), Cow::Borrowed(_)));
        assert_eq!(raw_order(&u("xä\u{316}")).as_ref(), u("xä\u{34F}\u{316}"));
        assert_eq!(
            raw_order(&u("a\u{308}\u{10EFD}\u{316}")).as_ref(),
            u("a\u{308}\u{34F}\u{10EFD}\u{316}")
        );
    }

    /// With normalization on, ICU4C's backward FCD check reads a trail
    /// surrogate's tccc as 0: a failed discontiguous contraction from a
    /// starter with contractions (zh's tailored `a` and `o`) backs up past
    /// the normalized segment into the raw text and normalizes `ä` and
    /// U+10EFD (or U+1D167) apart from the U+0316 after them.
    #[test]
    #[ignore = "ICU4X normalizes the whole segment; ICU4C's backward-FCD-segment results need its \
                collation iterator (TODO.md section F row 14)"]
    fn fcd_segments_match_icu4c() {
        let cases: &[Case] = &[
            (
                "zh",
                true,
                false,
                "ä\u{10EFD}\u{316}",
                "ä\u{1DF9}",
                -1,
                "a8014596a80107",
                "a80145a8960107",
            ),
            (
                "zh",
                true,
                false,
                "ä\u{1D167}\u{316}",
                "ä\u{316}",
                -1,
                "a8014596a80107",
                "a80145a8960107",
            ),
            (
                "zh",
                true,
                false,
                "ö\u{10EFD}\u{316}",
                "ö\u{316}",
                -1,
                "c4014596a80107",
                "c40145a8960107",
            ),
            (
                "zh",
                true,
                false,
                "·ä\u{10EFD}\u{316}",
                "·ä\u{1DF9}",
                -1,
                "091aa8014496a80108",
                "091aa80144a8960108",
            ),
        ];
        let bad = differences(cases);
        assert!(bad.is_empty(), "{bad:#?}");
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

    /// A BCP 47 tag with an extension is read as `uloc_forLanguageTag()`
    /// reads it, as C PHP 8.5 shows: `new Collator("en-u-ks-level1")`
    /// has strength 0 and compares `ABC` equal to `abc`.
    #[test]
    fn bcp47_extension_keywords() {
        let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let (c, _) = Collator::open("en-u-ks-level1").unwrap();
        assert_eq!(c.attribute(5).unwrap(), PRIMARY);
        assert_eq!(c.strcoll(&u("ABC"), &u("abc")), 0);
        let (c, _) = Collator::open("en-u-kn-true").unwrap();
        assert_eq!(c.strcoll(&u("a10"), &u("a9")), 1);
    }

    /// A bogus locale fails as `Collator::createInstance()` fails it, as
    /// C PHP 8.5 shows: an 11-letter language opens, a 12-letter one does
    /// not.
    #[test]
    fn bogus_locales() {
        assert!(Collator::open("defaaaaaaaa").is_ok());
        assert!(Collator::open("en_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx").is_ok());
        for l in ["defaaaaaaaaa", "defaaaaaaaaaaaaaaaaaaaaaaaaaaaa"] {
            assert_eq!(
                Collator::open(l).err(),
                Some(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
                "{l}"
            );
        }
    }
}
