// Derived from ICU 74.2 icu4c/source/i18n/uspoof.cpp (the check,
// confusable and skeleton functions), i18n/uspoof_impl.cpp (SpoofImpl,
// CheckResult, SpoofData::confusableLookup), i18n/scriptset.cpp
// (ScriptSet), common/uniset.cpp (UnicodeSet::_generatePattern,
// _appendToPat) and common/util.cpp (ICU_Utility::escape).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 2008-2015, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (C) 2008-2016, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (C) 2014, International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (C) 1999-2015, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (c) 2001-2011, International Business Machines Corporation
//   and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's spoof checker (`uspoof_*`, UTS 39) over ICU 74.2's
//! `confusables.cfu` and `Script_Extensions` data.
//!
//! The allowed-character set is a list of code point ranges plus strings,
//! as a `UnicodeSet` holds them; `getAllowedChars()` prints it as ICU's
//! `toPattern(escapeUnprintable)` would. Two parts stay on ICU4C: the
//! pattern parser of `setAllowedChars()` (`uset_applyPattern`, whose
//! result is read back as ranges and strings) and the bidi reordering of
//! the bidi skeletons (`ubidi_writeReordered`).

mod scx;

use std::cell::Cell;
use std::sync::{Arc, OnceLock};

use crate::error::UErrorCode;
use crate::norm::{self, Form};
use crate::uprops;

/// `USPOOF_SINGLE_SCRIPT_CONFUSABLE`
pub const SINGLE_SCRIPT_CONFUSABLE: i32 = 1;
/// `USPOOF_MIXED_SCRIPT_CONFUSABLE`
pub const MIXED_SCRIPT_CONFUSABLE: i32 = 2;
/// `USPOOF_WHOLE_SCRIPT_CONFUSABLE`
pub const WHOLE_SCRIPT_CONFUSABLE: i32 = 4;
/// `USPOOF_CONFUSABLE`
pub const CONFUSABLE: i32 = 7;
/// `USPOOF_RESTRICTION_LEVEL`
pub const RESTRICTION_LEVEL: i32 = 16;
/// `USPOOF_INVISIBLE`
pub const INVISIBLE: i32 = 32;
/// `USPOOF_CHAR_LIMIT`
pub const CHAR_LIMIT: i32 = 64;
/// `USPOOF_MIXED_NUMBERS`
pub const MIXED_NUMBERS: i32 = 128;
/// `USPOOF_HIDDEN_OVERLAY`
pub const HIDDEN_OVERLAY: i32 = 256;
/// `USPOOF_ALL_CHECKS`
pub const ALL_CHECKS: i32 = 0xFFFF;
/// `USPOOF_AUX_INFO`
pub const AUX_INFO: i32 = 0x4000_0000;

/// `USPOOF_ASCII`
pub const ASCII: i32 = 0x1000_0000;
/// `USPOOF_SINGLE_SCRIPT_RESTRICTIVE`
pub const SINGLE_SCRIPT_RESTRICTIVE: i32 = 0x2000_0000;
/// `USPOOF_HIGHLY_RESTRICTIVE`
pub const HIGHLY_RESTRICTIVE: i32 = 0x3000_0000;
/// `USPOOF_MODERATELY_RESTRICTIVE`
pub const MODERATELY_RESTRICTIVE: i32 = 0x4000_0000;
/// `USPOOF_MINIMALLY_RESTRICTIVE`
pub const MINIMALLY_RESTRICTIVE: i32 = 0x5000_0000;
/// `USPOOF_UNRESTRICTIVE`
pub const UNRESTRICTIVE: i32 = 0x6000_0000;
/// `USPOOF_UNDEFINED_RESTRICTIVE`
const UNDEFINED_RESTRICTIVE: i32 = -1;

/// `UScriptCode` values the checks name.
mod sc {
    pub const COMMON: u8 = 0;
    pub const INHERITED: u8 = 1;
    pub const BOPOMOFO: u8 = 5;
    pub const CHEROKEE: u8 = 6;
    pub const CYRILLIC: u8 = 8;
    pub const GREEK: u8 = 14;
    pub const HAN: u8 = 17;
    pub const HANGUL: u8 = 18;
    pub const HIRAGANA: u8 = 20;
    pub const KATAKANA: u8 = 22;
    pub const LATIN: u8 = 25;
    pub const JAPANESE: u8 = 105;
    pub const KOREAN: u8 = 119;
    pub const HAN_WITH_BOPOMOFO: u8 = 172;
}

/// `UCHAR_DEFAULT_IGNORABLE_CODE_POINT`
const DEFAULT_IGNORABLE_CODE_POINT: i32 = 5;
/// `UCHAR_SOFT_DOTTED`
const SOFT_DOTTED: i32 = 27;
/// `U_NON_SPACING_MARK`
const NON_SPACING_MARK: u8 = 6;
/// `U_DECIMAL_DIGIT_NUMBER`
const DECIMAL_DIGIT_NUMBER: u8 = 9;

// ---------------------------------------------------------------------
// SpoofData: the confusables table.

const CFU: &[u8] = include_bytes!("data/confusables.cfu");

/// `SpoofData`'s confusables: keys (code point in the low 24 bits, string
/// length minus one in the high 8), values (one unit, or an index into
/// the string table) and the string table.
struct Confusables {
    keys: Vec<u32>,
    values: Vec<u16>,
    strings: Vec<u16>,
}

fn read_u32(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

fn read_u16(d: &[u8], at: usize) -> u16 {
    d.get(at..at + 2)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u16::from_le_bytes)
}

fn confusables() -> &'static Confusables {
    static C: OnceLock<Confusables> = OnceLock::new();
    C.get_or_init(|| {
        // The udata header, then SpoofDataHeader: magic, format version,
        // length, then (offset, count) of the keys, values and strings.
        let base = usize::from(read_u16(CFU, 0));
        let field = |i: usize| read_u32(CFU, base + 12 + 4 * i) as usize;
        let (keys_at, keys_n) = (field(0), field(1));
        let (values_at, values_n) = (field(2), field(3));
        let (strings_at, strings_n) = (field(4), field(5));
        Confusables {
            keys: (0..keys_n)
                .map(|i| read_u32(CFU, base + keys_at + 4 * i))
                .collect(),
            values: (0..values_n)
                .map(|i| read_u16(CFU, base + values_at + 2 * i))
                .collect(),
            strings: (0..strings_n)
                .map(|i| read_u16(CFU, base + strings_at + 2 * i))
                .collect(),
        }
    })
}

fn push_cp(out: &mut Vec<u16>, c: u32) {
    match char::from_u32(c) {
        Some(ch) => {
            let mut b = [0u16; 2];
            out.extend_from_slice(ch.encode_utf16(&mut b));
        }
        // A lone surrogate.
        None => out.push(u16::try_from(c).unwrap_or(0xFFFD)),
    }
}

/// `SpoofData::confusableLookup()`: append the prototype of `c`.
fn confusable_lookup(c: u32, dest: &mut Vec<u16>) {
    let t = confusables();
    let code = |i: usize| t.keys.get(i).map_or(0, |&k| k & 0x00FF_FFFF);
    // Binary search, [lo, hi).
    let (mut lo, mut hi) = (0usize, t.keys.len());
    loop {
        let mid = usize::midpoint(lo, hi);
        match code(mid).cmp(&c) {
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Less => lo = mid,
            std::cmp::Ordering::Equal => {
                lo = mid;
                break;
            }
        }
        if hi - lo <= 1 {
            break;
        }
    }
    if code(lo) != c {
        push_cp(dest, c);
        return;
    }
    let len = (t.keys[lo] >> 24) as usize + 1;
    let value = t.values.get(lo).copied().unwrap_or(0);
    if len == 1 {
        dest.push(value);
    } else {
        let at = usize::from(value);
        dest.extend_from_slice(t.strings.get(at..at + len).unwrap_or(&[]));
    }
}

/// The code points of UTF-16 text, lone surrogates as themselves
/// (`char32At`).
fn code_points(s: &[u16]) -> impl Iterator<Item = u32> + '_ {
    char::decode_utf16(s.iter().copied())
        .map(|r| r.map_or_else(|e| u32::from(e.unpaired_surrogate()), u32::from))
}

/// The code points whose script extensions have `script`
/// (`uscript_hasScript()`), as inclusive ranges.
pub(crate) fn script_extensions_ranges(script: u8) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (i, &(start, k)) in scx::RUNS.iter().enumerate() {
        let end = scx::RUNS.get(i + 1).map_or(0x10_FFFF, |n| n.0 - 1);
        if scx::SETS
            .get(usize::from(k))
            .is_some_and(|set| set.iter().any(|&s| i32::from(s) == i32::from(script)))
        {
            match out.last_mut() {
                Some(last) if last.1 + 1 == start => last.1 = end,
                _ => out.push((start, end)),
            }
        }
    }
    out
}

/// `uspoof_getSkeletonUnicodeString()`.
fn skeleton(id: &[u16]) -> Vec<u16> {
    let nfd = norm::normalize(Form::Nfd, id);
    let mut skel = Vec::with_capacity(nfd.len());
    for c in code_points(&nfd) {
        if !uprops::has_binary_property(c, DEFAULT_IGNORABLE_CODE_POINT) {
            confusable_lookup(c, &mut skel);
        }
    }
    norm::normalize(Form::Nfd, &skel)
}

/// `UnicodeString::fromUTF8()`: each maximal ill-formed subpart becomes
/// U+FFFD.
fn from_utf8(s: &[u8]) -> Vec<u16> {
    String::from_utf8_lossy(s).encode_utf16().collect()
}

/// `u_strFromUTF8(NULL, 0, &len, s, len, st)`: the UTF-16 length
/// preflight (`U_BUFFER_OVERFLOW_ERROR` for non-empty input,
/// `U_INVALID_CHAR_FOUND` for ill-formed UTF-8).
pub fn utf16_preflight(s: &[u8], st: &mut UErrorCode) -> i32 {
    if st.is_failure() {
        return 0;
    }
    let Ok(t) = std::str::from_utf8(s) else {
        *st = UErrorCode::INVALID_CHAR_FOUND;
        return 0;
    };
    let n = t.encode_utf16().count();
    *st = if n > 0 {
        UErrorCode::BUFFER_OVERFLOW_ERROR
    } else {
        UErrorCode::STRING_NOT_TERMINATED_WARNING
    };
    i32::try_from(n).unwrap_or(i32::MAX)
}

/// `u_strToUTF8(dest, capacity, &len, src)` → the UTF-8 length.
fn to_utf8_into(src: &[u16], dest: &mut [u8], st: &mut UErrorCode) -> i32 {
    let Ok(s) = String::from_utf16(src) else {
        *st = UErrorCode::INVALID_CHAR_FOUND;
        return 0;
    };
    let b = s.as_bytes();
    let len = i32::try_from(b.len()).unwrap_or(i32::MAX);
    match b.len().cmp(&dest.len()) {
        std::cmp::Ordering::Greater => *st = UErrorCode::BUFFER_OVERFLOW_ERROR,
        std::cmp::Ordering::Equal => {
            dest.copy_from_slice(b);
            *st = UErrorCode::STRING_NOT_TERMINATED_WARNING;
        }
        std::cmp::Ordering::Less => {
            dest[..b.len()].copy_from_slice(b);
            dest[b.len()] = 0;
        }
    }
    len
}

// ---------------------------------------------------------------------
// ScriptSet.

/// `ScriptSet`: a bit per `UScriptCode`, `SCRIPT_LIMIT` 224 of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct ScriptSet([u32; 7]);

impl ScriptSet {
    fn all() -> Self {
        Self([u32::MAX; 7])
    }

    fn test(self, s: u8) -> bool {
        self.0
            .get(usize::from(s / 32))
            .is_some_and(|w| w & (1 << (s % 32)) != 0)
    }

    fn set(&mut self, s: u8) {
        if let Some(w) = self.0.get_mut(usize::from(s / 32)) {
            *w |= 1 << (s % 32);
        }
    }

    fn intersect(&mut self, o: Self) {
        for (a, b) in self.0.iter_mut().zip(o.0) {
            *a &= b;
        }
    }

    fn intersects(self, o: Self) -> bool {
        self.0.iter().zip(o.0).any(|(a, b)| a & b != 0)
    }

    fn is_empty(self) -> bool {
        self.0.iter().all(|&w| w == 0)
    }

    /// `setScriptExtensions(c)`.
    fn script_extensions(c: u32) -> Self {
        let i = scx::RUNS.partition_point(|&(start, _)| start <= c);
        let set = scx::RUNS
            .get(i.wrapping_sub(1))
            .and_then(|&(_, k)| scx::SETS.get(usize::from(k)))
            .copied()
            .unwrap_or(&[]);
        let mut r = Self::default();
        for &s in set {
            r.set(s);
        }
        r
    }

    /// `SpoofImpl::getAugmentedScriptSet()` (UTS 39 section 5.1).
    fn augmented(c: u32) -> Self {
        let mut r = Self::script_extensions(c);
        if r.test(sc::HAN) {
            r.set(sc::HAN_WITH_BOPOMOFO);
            r.set(sc::JAPANESE);
            r.set(sc::KOREAN);
        }
        if r.test(sc::HIRAGANA) || r.test(sc::KATAKANA) {
            r.set(sc::JAPANESE);
        }
        if r.test(sc::HANGUL) {
            r.set(sc::KOREAN);
        }
        if r.test(sc::BOPOMOFO) {
            r.set(sc::HAN_WITH_BOPOMOFO);
        }
        if r.test(sc::COMMON) || r.test(sc::INHERITED) {
            r = Self::all();
        }
        r
    }

    /// `getResolvedScriptSetWithout(input, script)`: `None` for
    /// `USCRIPT_CODE_LIMIT` (every character counts).
    fn resolved(input: &[u16], without: Option<u8>) -> Self {
        let mut r = Self::all();
        for c in code_points(input) {
            let t = Self::augmented(c);
            if without.is_none_or(|s| !t.test(s)) {
                r.intersect(t);
            }
        }
        r
    }
}

// ---------------------------------------------------------------------
// The allowed-character set.

/// A `UnicodeSet` as the spoof checker uses it: sorted, disjoint,
/// non-adjacent inclusive ranges, and strings in code unit order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharSet {
    ranges: Vec<(u32, u32)>,
    strings: Vec<Vec<u16>>,
}

impl CharSet {
    /// `UnicodeSet(0, 0x10ffff)`.
    fn all() -> Self {
        Self {
            ranges: vec![(0, 0x10_FFFF)],
            strings: Vec::new(),
        }
    }

    /// A set from ranges (any order) and strings (multi-unit only, as a
    /// `UnicodeSet` holds them).
    #[must_use]
    pub fn from_items(mut ranges: Vec<(u32, u32)>, mut strings: Vec<Vec<u16>>) -> Self {
        ranges.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
        for (s, e) in ranges {
            match merged.last_mut() {
                Some(last) if s <= last.1.saturating_add(1) => last.1 = last.1.max(e),
                _ => merged.push((s, e)),
            }
        }
        strings.sort();
        strings.dedup();
        Self {
            ranges: merged,
            strings,
        }
    }

    /// `applyIntPropertyValue(UCHAR_SCRIPT, s)` for each script, combined.
    fn of_scripts(scripts: &[u8]) -> Self {
        let ranges = uprops::script_runs()
            .filter(|&(_, _, s)| scripts.contains(&s))
            .map(|(start, limit, _)| (start, limit - 1))
            .collect();
        Self::from_items(ranges, Vec::new())
    }

    fn add_all(&mut self, o: &Self) {
        let mut ranges = std::mem::take(&mut self.ranges);
        ranges.extend_from_slice(&o.ranges);
        let mut strings = std::mem::take(&mut self.strings);
        strings.extend(o.strings.iter().cloned());
        *self = Self::from_items(ranges, strings);
    }

    fn contains(&self, c: u32) -> bool {
        let i = self.ranges.partition_point(|&(s, _)| s <= c);
        self.ranges
            .get(i.wrapping_sub(1))
            .is_some_and(|&(_, e)| c <= e)
    }

    /// `containsAll(s)`: `span(s, USET_SPAN_CONTAINED)` reaches the end,
    /// the text being a concatenation of the set's code points and
    /// strings.
    fn contains_all(&self, s: &[u16]) -> bool {
        if self.strings.is_empty() {
            return code_points(s).all(|c| self.contains(c));
        }
        let mut reach = vec![false; s.len() + 1];
        reach[0] = true;
        for i in 0..s.len() {
            if !reach[i] {
                continue;
            }
            let c = code_points(&s[i..]).next().unwrap_or(0);
            let n = if c > 0xFFFF { 2 } else { 1 };
            if self.contains(c) {
                reach[i + n] = true;
            }
            for t in &self.strings {
                if s[i..].starts_with(t) {
                    reach[i + t.len()] = true;
                }
            }
        }
        reach[s.len()]
    }

    /// `toPattern(escapeUnprintable = true)` of a set with no stored
    /// pattern (`_generatePattern`).
    #[must_use]
    pub fn to_pattern(&self) -> Vec<u16> {
        // The inversion list, its terminating 0x110000 shared with the
        // last range's limit when the set ends at U+10FFFF.
        let mut list: Vec<u32> = self.ranges.iter().flat_map(|&(s, e)| [s, e + 1]).collect();
        if list.last() != Some(&0x11_0000) {
            list.push(0x11_0000);
        }
        let len = list.len();
        let mut out = vec![u16::from(b'[')];
        let mut i = 0;
        let mut limit = len & !1;
        if len >= 4 && list[0] == 0 && limit == len && self.strings.is_empty() {
            out.push(u16::from(b'^'));
            i = 1;
            limit -= 1;
        }
        while i < limit {
            let start = list[i];
            let end = list[i + 1] - 1;
            if (0xD800..=0xDBFF).contains(&end) {
                // A range ending with a lead surrogate: write the ranges
                // starting with trail surrogates first.
                let first_lead = i;
                i += 2;
                while i < limit && list[i] <= 0xDBFF {
                    i += 2;
                }
                let first_after_lead = i;
                while i < limit && list[i] <= 0xDFFF {
                    append_range(&mut out, list[i], list[i + 1] - 1);
                    i += 2;
                }
                for j in (first_lead..first_after_lead).step_by(2) {
                    append_range(&mut out, list[j], list[j + 1] - 1);
                }
            } else {
                append_range(&mut out, start, end);
                i += 2;
            }
        }
        for s in &self.strings {
            out.push(u16::from(b'{'));
            for c in code_points(s) {
                append_char(&mut out, c);
            }
            out.push(u16::from(b'}'));
        }
        out.push(u16::from(b']'));
        out
    }
}

/// `_appendToPat(result, start, end, true)`.
fn append_range(out: &mut Vec<u16>, start: u32, end: u32) {
    append_char(out, start);
    if start != end {
        if start + 1 != end || start == 0xDBFF {
            out.push(u16::from(b'-'));
        }
        append_char(out, end);
    }
}

/// `_appendToPat(buf, c, true)`: `ICU_Utility::escape()` for anything
/// outside U+0020..U+007E, a backslash before syntax characters.
fn append_char(out: &mut Vec<u16>, c: u32) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    if !(0x20..=0x7E).contains(&c) {
        out.push(u16::from(b'\\'));
        let digits = if c & !0xFFFF != 0 {
            out.push(u16::from(b'U'));
            8
        } else {
            out.push(u16::from(b'u'));
            4
        };
        for k in (0..digits).rev() {
            out.push(u16::from(HEX[((c >> (4 * k)) & 0xF) as usize]));
        }
        return;
    }
    // Printable ASCII: its pattern white space is only U+0020.
    if matches!(
        u8::try_from(c).unwrap_or(0),
        b'[' | b']' | b'-' | b'^' | b'&' | b'\\' | b'{' | b'}' | b':' | b'$' | b' '
    ) {
        out.push(u16::from(b'\\'));
    }
    push_cp(out, c);
}

// ---------------------------------------------------------------------
// The checker.

/// `USpoofChecker` with the `USpoofCheckResult` PHP keeps beside it.
#[derive(Debug)]
pub struct SpoofChecker {
    checks: i32,
    restriction_level: i32,
    allowed: Arc<CharSet>,
    allowed_locales: String,
    /// The check result's `fChecks`, when the object has one.
    result: Option<Cell<i32>>,
}

impl SpoofChecker {
    /// `uspoof_open()`.
    #[allow(clippy::unnecessary_wraps)]
    pub fn open(_st: &mut UErrorCode) -> Option<Self> {
        Some(Self {
            checks: ALL_CHECKS,
            restriction_level: HIGHLY_RESTRICTIVE,
            allowed: Arc::new(CharSet::all()),
            allowed_locales: String::new(),
            result: None,
        })
    }

    /// `intl_icu_compat_uspoof_init_checker()`: highly restrictive level
    /// plus a freshly opened check result.
    pub fn init_default(&mut self, _st: &mut UErrorCode) {
        self.set_restriction_level(HIGHLY_RESTRICTIVE);
        self.result = Some(Cell::new(0));
    }

    /// `uspoof_clone()`; the copy has no check result (as in PHP's
    /// clone handler).
    ///
    /// # Errors
    /// None in practice: ICU's only failure is memory allocation.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        Ok(Self {
            checks: self.checks,
            restriction_level: self.restriction_level,
            allowed: Arc::clone(&self.allowed),
            allowed_locales: self.allowed_locales.clone(),
            result: None,
        })
    }

    /// `getRestrictionLevel(input)` (UTS 39 section 5.2).
    fn id_restriction_level(&self, input: &[u16]) -> i32 {
        if !self.allowed.contains_all(input) {
            return UNRESTRICTIVE;
        }
        if input.iter().all(|&u| u <= 0x7F) {
            return ASCII;
        }
        if !ScriptSet::resolved(input, None).is_empty() {
            return SINGLE_SCRIPT_RESTRICTIVE;
        }
        let no_latin = ScriptSet::resolved(input, Some(sc::LATIN));
        if no_latin.test(sc::HAN_WITH_BOPOMOFO)
            || no_latin.test(sc::JAPANESE)
            || no_latin.test(sc::KOREAN)
        {
            return HIGHLY_RESTRICTIVE;
        }
        if !no_latin.is_empty()
            && !no_latin.test(sc::CYRILLIC)
            && !no_latin.test(sc::GREEK)
            && !no_latin.test(sc::CHEROKEE)
        {
            return MODERATELY_RESTRICTIVE;
        }
        MINIMALLY_RESTRICTIVE
    }

    /// `checkImpl()` → (the result's `fChecks`, the combined bitmask).
    fn check_impl(&self, id: &[u16]) -> (i32, i32) {
        let mut result = 0;
        let mut level = UNDEFINED_RESTRICTIVE;
        if self.checks & RESTRICTION_LEVEL != 0 {
            level = self.id_restriction_level(id);
            if level > self.restriction_level {
                result |= RESTRICTION_LEVEL;
            }
        }
        if self.checks & MIXED_NUMBERS != 0 {
            // A zero for each kind of decimal digit.
            let mut zeros: Vec<u32> = code_points(id)
                .filter(|&c| uprops::char_type(c) == DECIMAL_DIGIT_NUMBER)
                .map(|c| {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let v = uprops::numeric_value(c) as i32 as u32;
                    c.wrapping_sub(v)
                })
                .collect();
            zeros.sort_unstable();
            zeros.dedup();
            if zeros.len() > 1 {
                result |= MIXED_NUMBERS;
            }
        }
        if self.checks & HIDDEN_OVERLAY != 0 && find_hidden_overlay(id) {
            result |= HIDDEN_OVERLAY;
        }
        if self.checks & CHAR_LIMIT != 0 && code_points(id).any(|c| !self.allowed.contains(c)) {
            result |= CHAR_LIMIT;
        }
        if self.checks & INVISIBLE != 0 && repeats_nonspacing_mark(id) {
            result |= INVISIBLE;
        }
        let combined = if self.checks & AUX_INFO != 0 && level != UNDEFINED_RESTRICTIVE {
            result | level
        } else {
            result
        };
        (result, combined)
    }

    /// `uspoof_check2UTF8()` (with the stored check result).
    pub fn check_utf8(&self, text: &[u8], st: &mut UErrorCode) -> i32 {
        if st.is_failure() {
            return 0;
        }
        let (checks, combined) = self.check_impl(&from_utf8(text));
        if let Some(r) = &self.result {
            r.set(checks);
        }
        combined
    }

    /// `uspoof_getCheckResultChecks()` on the stored result.
    pub fn result_checks(&self, st: &mut UErrorCode) -> i32 {
        if st.is_failure() {
            return 0;
        }
        if let Some(r) = &self.result {
            r.get()
        } else {
            *st = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
            0
        }
    }

    /// The confusable flags of two strings with equal skeletons (UTS 39
    /// section 4).
    fn confusable_flags(id1: &[u16], id2: &[u16]) -> i32 {
        let r1 = ScriptSet::resolved(id1, None);
        let r2 = ScriptSet::resolved(id2, None);
        if r1.intersects(r2) {
            SINGLE_SCRIPT_CONFUSABLE
        } else if !r1.is_empty() && !r2.is_empty() {
            MIXED_SCRIPT_CONFUSABLE | WHOLE_SCRIPT_CONFUSABLE
        } else {
            MIXED_SCRIPT_CONFUSABLE
        }
    }

    /// `uspoof_areConfusableUTF8()`.
    pub fn are_confusable(&self, a: &[u8], b: &[u8], st: &mut UErrorCode) -> i32 {
        if st.is_failure() {
            return 0;
        }
        if self.checks & CONFUSABLE == 0 {
            *st = UErrorCode::INVALID_STATE_ERROR;
            return 0;
        }
        let (a, b) = (from_utf8(a), from_utf8(b));
        if skeleton(&a) != skeleton(&b) {
            return 0;
        }
        Self::confusable_flags(&a, &b) & self.checks & CONFUSABLE
    }

    /// `uspoof_getBidiSkeletonUnicodeString()`.
    fn bidi_skeleton(dir: i32, id: &[u16], st: &mut UErrorCode) -> Vec<u16> {
        let Some(level) = u8::try_from(dir).ok().filter(|&d| d <= 1) else {
            *st = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
            return Vec::new();
        };
        match crate::sys::ubidi::reorder(id, level) {
            Ok(r) => skeleton(&r),
            Err(c) => {
                *st = c;
                Vec::new()
            }
        }
    }

    /// `uspoof_areBidiConfusableUTF8()`.
    pub fn are_bidi_confusable(&self, dir: i32, a: &[u8], b: &[u8], st: &mut UErrorCode) -> u32 {
        if st.is_failure() {
            return 0;
        }
        if self.checks & CONFUSABLE == 0 {
            *st = UErrorCode::INVALID_STATE_ERROR;
            return 0;
        }
        let (a, b) = (from_utf8(a), from_utf8(b));
        let (sa, sb) = (
            Self::bidi_skeleton(dir, &a, st),
            Self::bidi_skeleton(dir, &b, st),
        );
        if st.is_failure() || sa != sb {
            return 0;
        }
        u32::try_from(Self::confusable_flags(&a, &b) & self.checks).unwrap_or(0)
    }

    /// `uspoof_setAllowedLocales()`.
    pub fn set_allowed_locales(&mut self, locales: &[u8], st: &mut UErrorCode) {
        // Like ZSTR_VAL, the string ends at its first NUL.
        let end = locales
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(locales.len());
        let list = &locales[..end];
        let mut allowed = CharSet::from_items(Vec::new(), Vec::new());
        let mut count = 0;
        let mut start = 0;
        loop {
            let loc_end = list[start..]
                .iter()
                .position(|&b| b == b',')
                .map_or(list.len(), |p| start + p);
            while list.get(start) == Some(&b' ') {
                start += 1;
            }
            // ICU's trimmed end is inclusive and must lie past the start,
            // so a one-character entry ends the list.
            let mut trimmed = loc_end;
            while trimmed > start + 1 && list[trimmed - 1] == b' ' {
                trimmed -= 1;
            }
            if trimmed <= start + 1 {
                break;
            }
            count += 1;
            allowed.add_all(&CharSet::of_scripts(&script_codes(&list[start..trimmed])));
            start = loc_end + 1;
            if start >= list.len() {
                break;
            }
        }
        if count == 0 {
            self.allowed_locales.clear();
            self.allowed = Arc::new(CharSet::all());
            self.checks &= !CHAR_LIMIT;
            return;
        }
        if st.is_failure() {
            return;
        }
        allowed.add_all(&CharSet::of_scripts(&[sc::COMMON, sc::INHERITED]));
        self.allowed_locales = String::from_utf8_lossy(list).into_owned();
        self.allowed = Arc::new(allowed);
        self.checks |= CHAR_LIMIT;
    }

    /// `uspoof_getAllowedLocales()`.
    pub fn allowed_locales(&mut self, _st: &mut UErrorCode) -> Option<String> {
        Some(self.allowed_locales.clone())
    }

    /// `uspoof_setChecks()`.
    pub fn set_checks(&mut self, checks: i32, st: &mut UErrorCode) {
        if st.is_failure() {
            return;
        }
        if checks & !(ALL_CHECKS | AUX_INFO) != 0 {
            *st = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
            return;
        }
        self.checks = checks;
    }

    /// `uspoof_getChecks()`.
    #[must_use]
    pub fn checks(&self, st: &mut UErrorCode) -> i32 {
        if st.is_failure() {
            return 0;
        }
        self.checks
    }

    /// `uspoof_setRestrictionLevel()`.
    pub fn set_restriction_level(&mut self, level: i32) {
        self.restriction_level = level;
        self.checks |= RESTRICTION_LEVEL;
    }

    /// `uspoof_getRestrictionLevel()`.
    #[must_use]
    pub fn restriction_level(&self) -> i32 {
        self.restriction_level
    }

    /// `uspoof_setAllowedUnicodeSet()`.
    pub fn set_allowed_chars(&mut self, set: CharSet, st: &mut UErrorCode) {
        if st.is_failure() {
            return;
        }
        self.allowed = Arc::new(set);
        self.checks |= CHAR_LIMIT;
    }

    /// The allowed characters as an escaped UTF-16 `UnicodeSet` pattern.
    #[allow(clippy::unnecessary_wraps)]
    #[must_use]
    pub fn allowed_chars_pattern(&self, _st: &mut UErrorCode) -> Option<Vec<u16>> {
        Some(self.allowed.to_pattern())
    }

    /// `uspoof_getSkeletonUTF8(sc, 0, …)` into `dest` (empty to
    /// preflight).
    pub fn skeleton_into(&self, text: &[u8], dest: &mut [u8], st: &mut UErrorCode) -> i32 {
        if st.is_failure() {
            return 0;
        }
        to_utf8_into(&skeleton(&from_utf8(text)), dest, st)
    }

    /// `uspoof_getBidiSkeletonUTF8()` into `dest`.
    pub fn bidi_skeleton_into(
        &self,
        dir: i32,
        text: &[u8],
        dest: &mut [u8],
        st: &mut UErrorCode,
    ) -> i32 {
        if st.is_failure() {
            return 0;
        }
        let s = Self::bidi_skeleton(dir, &from_utf8(text), st);
        if st.is_failure() {
            return 0;
        }
        to_utf8_into(&s, dest, st)
    }
}

/// `uscript_getCode(locale, scripts[30], 30, &status)` as
/// `addScriptChars()` reads it.  With room for 30 codes it neither fails
/// nor warns (a locale yields at most three), so the status checks after
/// it never fire.
fn script_codes(locale: &[u8]) -> Vec<u8> {
    crate::uloc::script_codes(locale)
        .into_iter()
        .filter_map(|c| u8::try_from(c).ok())
        .collect()
}

/// The `USPOOF_INVISIBLE` test: a non-spacing mark repeated within one
/// sequence of non-spacing marks, in NFD.
fn repeats_nonspacing_mark(id: &[u16]) -> bool {
    let nfd = norm::normalize(Form::Nfd, id);
    let mut first = 0u32;
    let mut seen: Vec<u32> = Vec::new();
    let mut multiple = false;
    for c in code_points(&nfd) {
        if uprops::char_type(c) != NON_SPACING_MARK {
            first = 0;
            if multiple {
                seen.clear();
                multiple = false;
            }
            continue;
        }
        if first == 0 {
            first = c;
            continue;
        }
        if !multiple {
            seen.push(first);
            multiple = true;
        }
        if seen.contains(&c) {
            return true;
        }
        seen.push(c);
    }
    false
}

/// `isIllegalCombiningDotLeadCharacterNoLookup()`.
fn dot_lead_no_lookup(c: u32) -> bool {
    matches!(c, 0x69 | 0x6A | 0x131 | 0x237 | 0x6C) || uprops::has_binary_property(c, SOFT_DOTTED)
}

/// `isIllegalCombiningDotLeadCharacter()`: also when the prototype ends
/// with such a character.
fn dot_lead(c: u32) -> bool {
    if dot_lead_no_lookup(c) {
        return true;
    }
    let mut skel = Vec::new();
    confusable_lookup(c, &mut skel);
    let last = code_points(&skel).last().unwrap_or(0);
    last != c && dot_lead_no_lookup(last)
}

/// `findHiddenOverlay()` found a U+0307 after a dotted lead character.
fn find_hidden_overlay(id: &[u16]) -> bool {
    let mut saw_lead = false;
    for c in code_points(id) {
        if saw_lead && c == 0x307 {
            return true;
        }
        let cc = norm::combining_class(c);
        if cc == 0 || cc == 230 {
            saw_lead = dot_lead(c);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn skel(s: &str) -> String {
        String::from_utf16(&skeleton(&u(s))).unwrap()
    }

    /// Values from `/usr/bin/php8.5` (ICU 74.2).
    #[test]
    fn skeletons_match_icu74() {
        assert_eq!(skel("paypal"), "paypal");
        assert_eq!(skel("pаypаl"), "paypal");
        assert_eq!(skel("he11o"), "hello");
        assert_eq!(skel("ǉ"), "lj");
    }

    #[test]
    fn checks_match_icu74() {
        let mut st = UErrorCode::ZERO;
        let mut x = SpoofChecker::open(&mut st).unwrap();
        x.init_default(&mut st);
        assert_eq!(x.check_utf8(b"paypal", &mut st), 0);
        assert_eq!(
            x.check_utf8("pаypal".as_bytes(), &mut st),
            RESTRICTION_LEVEL
        );
        assert_eq!(x.check_utf8("1٢".as_bytes(), &mut st), MIXED_NUMBERS);
        assert_eq!(x.check_utf8("i\u{307}".as_bytes(), &mut st), HIDDEN_OVERLAY);
        assert_eq!(
            x.check_utf8("a\u{301}\u{301}".as_bytes(), &mut st),
            INVISIBLE
        );
        assert_eq!(
            x.are_confusable(b"hello", b"he11o", &mut st),
            SINGLE_SCRIPT_CONFUSABLE
        );
        assert_eq!(
            x.are_confusable("scope".as_bytes(), "ѕсоре".as_bytes(), &mut st),
            MIXED_SCRIPT_CONFUSABLE | WHOLE_SCRIPT_CONFUSABLE
        );
        assert!(st.is_success());
    }

    #[test]
    fn patterns_match_icu74() {
        let p = |r: Vec<(u32, u32)>, s: Vec<&str>| {
            String::from_utf16(&CharSet::from_items(r, s.into_iter().map(u).collect()).to_pattern())
                .unwrap()
        };
        assert_eq!(p(vec![(0, 0x10_FFFF)], vec![]), "[\\u0000-\\U0010FFFF]");
        assert_eq!(p(vec![(0x61, 0x7A), (0x20, 0x20)], vec![]), "[\\ a-z]");
        assert_eq!(p(vec![(0, 0x40), (0x5B, 0x10_FFFF)], vec![]), "[^A-Z]");
        assert_eq!(
            p(vec![(0x61, 0x62), (0x2D, 0x2D)], vec!["xy"]),
            "[\\-ab{xy}]"
        );
    }
}
