// Derived from ICU 74.2 icu4c/source/common/loclikely.cpp
// (createTagStringWithAlternates, parseTagString, _uloc_addLikelySubtags,
// _uloc_minimizeSubtags, uloc_addLikelySubtags, uloc_minimizeSubtags,
// uloc_isRightToLeft), common/loclikelysubtags.cpp (XLikelySubtagsData,
// XLikelySubtags, loadMacroregions), common/lsr.cpp (LSR) and
// common/uscript_props.cpp (uscript_isRightToLeft).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved. (loclikely.cpp; uscript_props.cpp: 2013-2016)
//   © 2019 and later: Unicode, Inc. and others. (loclikelysubtags.cpp,
//   lsr.cpp; created 2019may08 by Markus W. Scherer)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! Likely subtags: `uloc_addLikelySubtags`, `uloc_minimizeSubtags` and
//! `uloc_isRightToLeft`, on the `likely` data of ICU 74.2's `langInfo`
//! (CLDR 44.1), walked with ICU's `BytesTrie` as `XLikelySubtags` walks it.

use std::sync::OnceLock;

use super::likely_data::{LANGUAGE_ALIASES, LSRNUM, M49, MACROREGIONS, REGION_ALIASES, TRIE};
use super::{
    at, canonicalize, get_country, get_language, get_script, is_sep, language, locale_parts,
    script, LocaleParts,
};
use crate::error::UErrorCode;
use crate::rbbi::tries::{BytesTrie, TrieResult, TrieState};
use crate::uprops::{property_value_enum, property_value_name};

/// `UCHAR_SCRIPT`.
const UCHAR_SCRIPT: i32 = 0x100A;
/// `ULOC_LANG_CAPACITY`, `ULOC_SCRIPT_CAPACITY`, `ULOC_COUNTRY_CAPACITY`.
const LANG_CAPACITY: usize = 12;
const SCRIPT_CAPACITY: usize = 6;
const COUNTRY_CAPACITY: usize = 4;
/// `XLikelySubtags::SKIP_SCRIPT`.
const SKIP_SCRIPT: i32 = 1;

/// `PSEUDO_ACCENTS_PREFIX`, `PSEUDO_BIDI_PREFIX`, `PSEUDO_CRACKED_PREFIX`.
const PSEUDO_ACCENTS_PREFIX: u8 = b'\'';
const PSEUDO_BIDI_PREFIX: u8 = b'+';
const PSEUDO_CRACKED_PREFIX: u8 = b',';

/// `LSR::EXPLICIT_LSR`, `EXPLICIT_LANGUAGE`, `EXPLICIT_SCRIPT`,
/// `IMPLICIT_LSR` (also `DONT_CARE_FLAGS`).
pub(super) const EXPLICIT_LSR: i32 = 7;
const EXPLICIT_LANGUAGE: i32 = 4;
const EXPLICIT_SCRIPT: i32 = 2;
const IMPLICIT_LSR: i32 = 0;
/// `LSR::REGION_INDEX_LIMIT`.
pub(super) const REGION_INDEX_LIMIT: usize = 1001 + 26 * 26;

/// An `LSR`: language, script, region and the flags of the subtags that
/// were given rather than added.  `==` is `isEquivalentTo`, which
/// ignores the flags; `operator==` compares them too (`locmatch::lsr_key`).
#[derive(Debug, Clone)]
pub(super) struct Lsr {
    pub(super) language: Vec<u8>,
    pub(super) script: Vec<u8>,
    pub(super) region: Vec<u8>,
    pub(super) flags: i32,
}

impl PartialEq for Lsr {
    fn eq(&self, other: &Self) -> bool {
        self.is_equivalent_to(other)
    }
}

impl Lsr {
    pub(super) fn new(language: &[u8], script: &[u8], region: &[u8]) -> Self {
        Self::with_flags(language, script, region, EXPLICIT_LSR)
    }

    pub(super) fn with_flags(language: &[u8], script: &[u8], region: &[u8], flags: i32) -> Self {
        Self {
            language: language.to_vec(),
            script: script.to_vec(),
            region: region.to_vec(),
            flags,
        }
    }

    /// `LSR(prefix, lang, scr, r, f)`: a pseudo-locale's, its language and
    /// script prefixed.
    fn pseudo(prefix: u8, language: &[u8], script: &[u8], region: &[u8], flags: i32) -> Self {
        let prefixed = |s: &[u8]| {
            let mut v = Vec::with_capacity(s.len() + 1);
            v.push(prefix);
            v.extend_from_slice(s);
            v
        };
        Self {
            language: prefixed(language),
            script: prefixed(script),
            region: region.to_vec(),
            flags,
        }
    }

    fn is_empty(&self) -> bool {
        self.language.is_empty() && self.script.is_empty() && self.region.is_empty()
    }

    /// `LSR::indexForRegion`: 1-1000 for three digits, 1001 on for two
    /// letters (either case), 0 for anything else.
    pub(super) fn region_index(&self) -> usize {
        let r = &self.region;
        let at = |i: usize| r.get(i).copied().unwrap_or(0);
        let c = at(0);
        if c.is_ascii_digit() {
            let (b, d) = (at(1), at(2));
            if !b.is_ascii_digit() || !d.is_ascii_digit() || at(3) != 0 {
                return 0;
            }
            return (usize::from(c - b'0') * 10 + usize::from(b - b'0')) * 10
                + usize::from(d - b'0')
                + 1;
        }
        let upper = |x: u8| {
            x.is_ascii_alphabetic()
                .then(|| usize::from(x.to_ascii_uppercase() - b'A'))
        };
        match (upper(c), upper(at(1))) {
            (Some(a), Some(b)) if at(2) == 0 => 26 * a + b + 1001,
            _ => 0,
        }
    }

    /// `LSR::isEquivalentTo`.
    pub(super) fn is_equivalent_to(&self, other: &Self) -> bool {
        let index = self.region_index();
        self.language == other.language
            && self.script == other.script
            && index == other.region_index()
            && (index > 0 || self.region == other.region)
    }
}

/// `XLikelySubtags`, loaded once.
struct Likely {
    trie_und_state: TrieState,
    trie_und_zzzz_state: TrieState,
    default_lsr_index: i32,
    trie_first_letter_states: [Option<TrieState>; 26],
}

/// `XLikelySubtagsData::toLanguage`.
fn to_language(encoded: i32) -> Vec<u8> {
    match encoded {
        0 => return Vec::new(),
        1 => return b"skip".to_vec(),
        _ => {}
    }
    let encoded = (encoded & 0x00ff_ffff) % (27 * 27 * 27);
    let letter = |n: i32| b'a'.wrapping_add_signed(i8::try_from(n - 1).unwrap_or(0));
    let mut lang = vec![letter(encoded % 27), letter((encoded / 27) % 27)];
    if encoded / (27 * 27) != 0 {
        lang.push(letter(encoded / (27 * 27)));
    }
    lang
}

/// `XLikelySubtagsData::toScript`: `uscript_getShortName` of the top byte.
fn to_script(encoded: i32) -> Vec<u8> {
    match encoded {
        0 => Vec::new(),
        1 => b"script".to_vec(),
        _ => property_value_name(UCHAR_SCRIPT, (encoded >> 24) & 0xff, 0)
            .map_or_else(Vec::new, |s| s.as_bytes().to_vec()),
    }
}

/// `XLikelySubtagsData::toRegion`: two letters, or an `m49` code.
fn to_region(encoded: i32) -> Vec<u8> {
    if encoded == 0 || encoded == 1 {
        return Vec::new();
    }
    let encoded = ((encoded & 0x00ff_ffff) / (27 * 27 * 27)) % (27 * 27);
    if encoded < 27 {
        return usize::try_from(encoded)
            .ok()
            .and_then(|i| M49.get(i))
            .map_or_else(Vec::new, |s| s.as_bytes().to_vec());
    }
    let letter = |n: i32| b'A'.wrapping_add_signed(i8::try_from(n - 1).unwrap_or(0));
    vec![letter(encoded % 27), letter((encoded / 27) % 27)]
}

impl Likely {
    fn get() -> &'static Self {
        static LIKELY: OnceLock<Likely> = OnceLock::new();
        LIKELY.get_or_init(Self::load)
    }

    /// `XLikelySubtagsData::load` and the `XLikelySubtags` constructor.
    fn load() -> Self {
        let mut trie = BytesTrie::new(TRIE);
        trie.next(i32::from(b'*'));
        let trie_und_state = trie.state();
        trie.next(i32::from(b'*'));
        let trie_und_zzzz_state = trie.state();
        trie.next(i32::from(b'*'));
        let default_lsr_index = trie.value();
        trie.reset();
        let mut trie_first_letter_states = [None; 26];
        for (c, state) in (b'a'..=b'z').zip(trie_first_letter_states.iter_mut()) {
            if trie.next(i32::from(c)) == TrieResult::NoValue {
                *state = Some(trie.state());
            }
            trie.reset();
        }
        Self {
            trie_und_state,
            trie_und_zzzz_state,
            default_lsr_index,
            trie_first_letter_states,
        }
    }

    /// `lsrs[index]`, decoded when it is asked for: all of them would be
    /// 700 KB in every process.
    fn lsr(index: i32) -> Lsr {
        usize::try_from(index)
            .ok()
            .and_then(|i| LSRNUM.get(i))
            .map_or_else(
                || Lsr::with_flags(b"", b"", b"", IMPLICIT_LSR),
                |&v| decode_lsr(v),
            )
    }

    /// `XLikelySubtags::trieNext(iter, StringPiece s, i)`.
    fn trie_next(iter: &mut BytesTrie<'_>, s: &[u8], mut i: usize) -> i32 {
        let result = if s.len() == i {
            iter.next(i32::from(b'*'))
        } else {
            let mut c = s[i];
            loop {
                if i + 1 == s.len() {
                    break iter.next(i32::from(c | 0x80));
                }
                if !iter.next(i32::from(c)).has_next() {
                    return -1;
                }
                i += 1;
                c = s[i];
            }
        };
        match result {
            TrieResult::NoMatch => -1,
            TrieResult::NoValue => 0,
            TrieResult::IntermediateValue => SKIP_SCRIPT,
            TrieResult::FinalValue => iter.value(),
        }
    }

    /// `XLikelySubtags::isMacroregion`.
    fn is_macroregion(region: &[u8]) -> bool {
        MACROREGIONS
            .binary_search_by(|m| m.as_bytes().cmp(region))
            .is_ok()
    }

    /// `XLikelySubtags::maximize(StringPiece...)`.
    #[allow(clippy::too_many_lines)]
    fn maximize(
        &self,
        language: &[u8],
        script: &[u8],
        region: &[u8],
        return_input_if_unmatch: bool,
    ) -> Lsr {
        let mut language = if language == b"und" {
            &b""[..]
        } else {
            language
        };
        let mut script = if script == b"Zzzz" { &b""[..] } else { script };
        let mut region = if region == b"ZZ" { &b""[..] } else { region };
        if !script.is_empty() && !region.is_empty() && !language.is_empty() {
            return Lsr::new(language, script, region);
        }
        let mut iter = BytesTrie::new(TRIE);
        let mut state: Option<TrieState>;
        // `uprv_lowerOrdinal(language.data()[0])`: an empty piece reads a NUL.
        let c0 = language
            .first()
            .map_or(-1, |&b| i32::from(b) - i32::from(b'a'));
        let first = usize::try_from(c0)
            .ok()
            .filter(|_| language.len() >= 2)
            .and_then(|c| self.trie_first_letter_states.get(c).copied().flatten());
        let mut value = match first {
            Some(s) => Self::trie_next(iter.reset_to_state(s), language, 1),
            None => Self::trie_next(&mut iter, language, 0),
        };
        let match_language = value >= 0;
        let mut match_script = false;
        let retain_language;
        if value >= 0 {
            retain_language = !language.is_empty();
            state = Some(iter.state());
        } else {
            retain_language = true;
            iter.reset_to_state(self.trie_und_state);
            state = None;
        }

        if value >= 0 && !script.is_empty() {
            match_script = true;
        }
        let retain_script;
        if value > 0 {
            if value == SKIP_SCRIPT {
                value = 0;
            }
            retain_script = !script.is_empty();
        } else {
            value = Self::trie_next(&mut iter, script, 0);
            if value >= 0 {
                retain_script = !script.is_empty();
                state = Some(iter.state());
            } else {
                retain_script = true;
                match state {
                    None => {
                        iter.reset_to_state(self.trie_und_zzzz_state);
                    }
                    Some(s) => {
                        iter.reset_to_state(s);
                        value = Self::trie_next(&mut iter, b"", 0);
                        state = Some(iter.state());
                    }
                }
            }
        }

        let mut match_region = false;
        let retain_region;
        if value > 0 {
            retain_region = !region.is_empty();
        } else {
            value = Self::trie_next(&mut iter, region, 0);
            if value >= 0 {
                if !region.is_empty() && !Self::is_macroregion(region) {
                    retain_region = true;
                    match_region = true;
                } else {
                    retain_region = false;
                }
            } else {
                retain_region = true;
                match state {
                    None => value = self.default_lsr_index,
                    Some(s) => {
                        iter.reset_to_state(s);
                        value = Self::trie_next(&mut iter, b"", 0);
                    }
                }
            }
        }
        let matched = Self::lsr(value);

        if return_input_if_unmatch
            && !(match_language || match_script || (match_region && language.is_empty()))
        {
            return Lsr::new(b"", b"", b"");
        }
        if language.is_empty() {
            language = b"und";
        }
        if !(retain_language || retain_script || retain_region) {
            return matched;
        }
        if !retain_language {
            language = &matched.language;
        }
        if !retain_script {
            script = &matched.script;
        }
        if !retain_region {
            region = &matched.region;
        }
        let retain_mask = (if retain_language { 4 } else { 0 })
            + (if retain_script { 2 } else { 0 })
            + i32::from(retain_region);
        Lsr::with_flags(language, script, region, retain_mask)
    }

    /// `XLikelySubtags::makeMaximizedLsr`.
    fn make_maximized_lsr(
        &self,
        language: &[u8],
        script: &[u8],
        region: &[u8],
        variant: &[u8],
        return_input_if_unmatch: bool,
    ) -> Lsr {
        if region.len() == 2 && region[0] == b'X' {
            match region[1] {
                b'A' => {
                    return Lsr::pseudo(
                        PSEUDO_ACCENTS_PREFIX,
                        language,
                        script,
                        region,
                        EXPLICIT_LSR,
                    );
                }
                b'B' => {
                    return Lsr::pseudo(PSEUDO_BIDI_PREFIX, language, script, region, EXPLICIT_LSR);
                }
                b'C' => {
                    return Lsr::pseudo(
                        PSEUDO_CRACKED_PREFIX,
                        language,
                        script,
                        region,
                        EXPLICIT_LSR,
                    );
                }
                _ => {}
            }
        }
        if variant.starts_with(b"PS") {
            let or = |default: &'static [u8]| if region.is_empty() { default } else { region };
            let flags = if region.is_empty() {
                EXPLICIT_LANGUAGE | EXPLICIT_SCRIPT
            } else {
                EXPLICIT_LSR
            };
            let prefix = match variant {
                b"PSACCENT" => Some((PSEUDO_ACCENTS_PREFIX, b"XA")),
                b"PSBIDI" => Some((PSEUDO_BIDI_PREFIX, b"XB")),
                b"PSCRACK" => Some((PSEUDO_CRACKED_PREFIX, b"XC")),
                _ => None,
            };
            if let Some((prefix, default)) = prefix {
                return Lsr::pseudo(prefix, language, script, or(default), flags);
            }
        }
        let language = canonical(LANGUAGE_ALIASES, language);
        let region = canonical(REGION_ALIASES, region);
        self.maximize(language, script, region, return_input_if_unmatch)
    }

    /// `XLikelySubtags::makeMaximizedLsrFrom(Locale(id), true)`, or `None`
    /// for a bogus locale.
    fn make_maximized_lsr_from(&self, id: &[u8]) -> Option<Lsr> {
        Some(self.make_maximized_lsr_from_parts(&locale_parts(id)?, true))
    }

    /// `XLikelySubtags::makeMaximizedLsrFrom` for a locale that is not bogus.
    fn make_maximized_lsr_from_parts(
        &self,
        parts: &LocaleParts,
        return_input_if_unmatch: bool,
    ) -> Lsr {
        if parts.full.starts_with(b"@x=") {
            return Lsr::new(&parts.full, b"", b"");
        }
        let max = self.make_maximized_lsr(
            &parts.language,
            &parts.script,
            &parts.country,
            &parts.variant,
            return_input_if_unmatch,
        );
        if max.is_empty() {
            return Lsr::new(&parts.language, &parts.script, &parts.country);
        }
        max
    }

    /// `XLikelySubtags::getLikelyIndex`, a subset of `maximize`.
    fn likely_index(&self, language: &[u8], script: &[u8]) -> i32 {
        let language = if language == b"und" {
            &b""[..]
        } else {
            language
        };
        let script = if script == b"Zzzz" { &b""[..] } else { script };
        let mut iter = BytesTrie::new(TRIE);
        let first = language
            .first()
            .and_then(|&b| b.is_ascii_lowercase().then(|| usize::from(b - b'a')))
            .filter(|_| language.len() >= 2)
            .and_then(|c| self.trie_first_letter_states[c]);
        let mut value = match first {
            Some(s) => Self::trie_next(iter.reset_to_state(s), language, 1),
            None => Self::trie_next(&mut iter, language, 0),
        };
        let state = if value >= 0 {
            Some(iter.state())
        } else {
            iter.reset_to_state(self.trie_und_state);
            None
        };
        if value > 0 {
            if value == SKIP_SCRIPT {
                value = 0;
            }
        } else {
            value = Self::trie_next(&mut iter, script, 0);
            if value < 0 {
                match state {
                    None => {
                        iter.reset_to_state(self.trie_und_zzzz_state);
                    }
                    Some(s) => {
                        iter.reset_to_state(s);
                        value = Self::trie_next(&mut iter, b"", 0);
                    }
                }
            }
        }
        if value <= 0 {
            value = Self::trie_next(&mut iter, b"", 0);
        }
        value
    }

    /// `XLikelySubtags::compareLikely`.
    fn compare_likely(&self, lsr: &Lsr, other: &Lsr, mut likely_info: i32) -> i32 {
        if lsr.language != other.language {
            return -4; // 0xfffffffc
        }
        if lsr.script != other.script {
            let index = if likely_info >= 0 && (likely_info & 2) == 0 {
                likely_info >> 2
            } else {
                let index = self.likely_index(&lsr.language, b"");
                likely_info = index << 2;
                index
            };
            return if lsr.script == Self::lsr(index).script {
                likely_info | 1
            } else {
                likely_info & !1
            };
        }
        if lsr.region != other.region {
            let index = if likely_info >= 0 && (likely_info & 2) != 0 {
                likely_info >> 2
            } else {
                // ICU passes the region as the script argument here.
                let index = self.likely_index(&lsr.language, &lsr.region);
                likely_info = (index << 2) | 2;
                index
            };
            return if lsr.region == Self::lsr(index).region {
                likely_info | 1
            } else {
                likely_info & !1
            };
        }
        likely_info & !1
    }

    /// `XLikelySubtags::minimizeSubtags`.
    fn minimize_subtags(
        &self,
        language: &[u8],
        script: &[u8],
        region: &[u8],
        favor_script: bool,
    ) -> Lsr {
        let max = self.maximize(language, script, region, true);
        if max.is_empty() {
            return Lsr::new(language, script, region);
        }
        let test = self.maximize(&max.language, b"", b"", true);
        if test == max {
            return Lsr::new(&max.language, b"", b"");
        }
        if !favor_script {
            let test = self.maximize(&max.language, b"", &max.region, true);
            if test == max {
                return Lsr::new(&max.language, b"", &max.region);
            }
        }
        let test = self.maximize(&max.language, &max.script, b"", true);
        if test == max {
            return Lsr::new(&max.language, &max.script, b"");
        }
        if favor_script {
            let test = self.maximize(&max.language, b"", &max.region, true);
            if test == max {
                return Lsr::new(&max.language, b"", &max.region);
            }
        }
        max
    }
}

/// `getCanonical(aliases, alias)`.
fn canonical<'a>(aliases: &[(&'static str, &'static str)], alias: &'a [u8]) -> &'a [u8] {
    aliases
        .binary_search_by(|(a, _)| a.as_bytes().cmp(alias))
        .map_or(alias, |i| aliases[i].1.as_bytes())
}

/// What `parseTagString` reads: the language, script and region, and
/// where the rest (variants, keywords) starts.
struct Tags {
    language: Vec<u8>,
    script: Vec<u8>,
    region: Vec<u8>,
    trailing: usize,
}

/// `parseTagString`.  A language longer than `ULOC_LANG_CAPACITY` is
/// `U_BUFFER_OVERFLOW_ERROR`; one exactly that long leaves
/// `U_STRING_NOT_TERMINATED_WARNING` in `status`.
fn parse_tag_string(id: &[u8], status: &mut UErrorCode) -> Result<Tags, UErrorCode> {
    let (language, mut p) = get_language(id, 0);
    if language.len() > LANG_CAPACITY {
        return Err(UErrorCode::BUFFER_OVERFLOW_ERROR);
    }
    if language.len() == LANG_CAPACITY {
        *status = UErrorCode::STRING_NOT_TERMINATED_WARNING;
    }
    if is_sep(at(id, p)) {
        p += 1;
    }
    let (script, q) = get_script(id, p);
    p = q;
    if !script.is_empty() && is_sep(at(id, p)) {
        p += 1;
    }
    let (region, q) = get_country(id, p);
    p = q;
    if region.is_empty() && at(id, p) != 0 && at(id, p) != b'@' {
        // Back up over the consumed trailing separator.
        p = p.saturating_sub(1);
    }
    while is_sep(at(id, p)) {
        p += 1;
    }
    Ok(Tags {
        language,
        script,
        region,
        trailing: p,
    })
}

/// `CHECK_TRAILING_VARIANT_SIZE`: a subtag of ten or more characters
/// before the keywords is an error.
fn trailing_variant_size_ok(trailing: &[u8]) -> bool {
    let mut count = 0;
    for &c in trailing {
        if c == b'-' || c == b'_' {
            count = 0;
        } else if c == b'@' {
            break;
        } else if count > 8 {
            return false;
        } else {
            count += 1;
        }
    }
    true
}

/// `createTagStringWithAlternates(..., alternateTags = nullptr, ...)`.
fn create_tag_string(lsr: &Lsr, trailing: &[u8]) -> Result<Vec<u8>, UErrorCode> {
    let language: &[u8] = if lsr.language == b"und" {
        b""
    } else {
        &lsr.language
    };
    if language.len() >= LANG_CAPACITY
        || lsr.script.len() >= SCRIPT_CAPACITY
        || lsr.region.len() >= COUNTRY_CAPACITY
    {
        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    let mut out = language.to_vec();
    if !lsr.script.is_empty() {
        out.push(b'_');
        out.extend_from_slice(&lsr.script);
    }
    let region_appended = !lsr.region.is_empty();
    if region_appended {
        out.push(b'_');
        out.extend_from_slice(&lsr.region);
    }
    if !trailing.is_empty() {
        if trailing[0] != b'@' {
            out.push(b'_');
            if !region_appended {
                out.push(b'_');
            }
        }
        out.extend_from_slice(trailing);
    }
    Ok(out)
}

/// The status a failed `goto error` leaves: a success (warnings
/// included) becomes `U_ILLEGAL_ARGUMENT_ERROR`.
fn illegal(status: UErrorCode) -> UErrorCode {
    if status.is_failure() {
        status
    } else {
        UErrorCode::ILLEGAL_ARGUMENT_ERROR
    }
}

/// `getMaximalLsrOrUnd` of localematcher.cpp: `None` is a bogus locale.
pub(super) fn maximal_lsr_or_und(parts: Option<&LocaleParts>) -> Lsr {
    match parts {
        Some(p) if !p.full.is_empty() => Likely::get().make_maximized_lsr_from_parts(p, false),
        _ => Lsr::new(b"und", b"", b""),
    }
}

/// `XLikelySubtags::compareLikely`.
pub(super) fn compare_likely(lsr: &Lsr, other: &Lsr, likely_info: i32) -> i32 {
    Likely::get().compare_likely(lsr, other, likely_info)
}

/// One LSR of an `lsrnum`-encoded vector (`readLSREncodedStrings`).
pub(super) fn decode_lsr(encoded: i32) -> Lsr {
    Lsr {
        language: to_language(encoded),
        script: to_script(encoded),
        region: to_region(encoded),
        flags: IMPLICIT_LSR,
    }
}

/// `ulocimp_addLikelySubtags(id, sink, status)`: the maximized ID.
pub fn add_likely_subtags(id: &[u8]) -> Result<Vec<u8>, UErrorCode> {
    let id = canonicalize(id)?;
    let mut status = UErrorCode::ZERO;
    let tags = match parse_tag_string(&id, &mut status) {
        Ok(t) => t,
        Err(UErrorCode::BUFFER_OVERFLOW_ERROR) => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        Err(e) => return Err(e),
    };
    if tags.language.len() > 3 {
        return Err(illegal(status));
    }
    let trailing = &id[tags.trailing..];
    if !trailing_variant_size_ok(trailing) {
        return Err(illegal(status));
    }
    let Some(lsr) = Likely::get().make_maximized_lsr_from(&id) else {
        return Err(illegal(status));
    };
    create_tag_string(&lsr, trailing).map_err(|_| illegal(status))
}

/// `ulocimp_minimizeSubtags(id, sink, favorScript, status)`: the
/// minimized ID.
pub fn minimize_subtags(id: &[u8], favor_script: bool) -> Result<Vec<u8>, UErrorCode> {
    let id = canonicalize(id)?;
    let mut status = UErrorCode::ZERO;
    let tags = match parse_tag_string(&id, &mut status) {
        Ok(t) => t,
        Err(UErrorCode::BUFFER_OVERFLOW_ERROR) => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        Err(e) => return Err(e),
    };
    let trailing = &id[tags.trailing..];
    if !trailing_variant_size_ok(trailing) {
        return Err(illegal(status));
    }
    let lsr =
        Likely::get().minimize_subtags(&tags.language, &tags.script, &tags.region, favor_script);
    create_tag_string(&lsr, trailing).map_err(|_| illegal(status))
}

/// `LANG_DIR_STRING`: the direction of some common languages' likely
/// scripts, `+` for right to left.
const LANG_DIR_STRING: &[u8] = b"root-en-es-pt-zh-ja-ko-de-fr-it-ar+he+fa+ru-nl-pl-th-tr-";

/// The scripts `uscript_props.cpp` marks `RTL`.
const RTL_SCRIPTS: &[&str] = &[
    "Arab", "Hebr", "Syrc", "Thaa", "Cprt", "Khar", "Hung", "Mand", "Mero", "Nkoo", "Orkh", "Phnx",
    "Lydi", "Armi", "Avst", "Mani", "Phli", "Phlp", "Prti", "Samr", "Sarb", "Mend", "Merc", "Narb",
    "Nbat", "Palm", "Hatr", "Adlm", "Rohg", "Sogd", "Sogo", "Elym", "Chrs", "Yezi", "Ougr",
];

/// `uscript_isRightToLeft(script)`.
pub fn script_is_right_to_left(code: i32) -> bool {
    property_value_name(UCHAR_SCRIPT, code, 0).is_some_and(|name| RTL_SCRIPTS.contains(&name))
}

/// `uloc_isRightToLeft(locale)`.
pub fn is_right_to_left(locale: &[u8]) -> bool {
    let mut scr = script(locale);
    if scr.is_empty() {
        // `uloc_getLanguage` into `char lang[8]`.
        let lang = language(locale);
        if lang.len() >= 8 {
            return false;
        }
        if !lang.is_empty() {
            if let Some(i) = LANG_DIR_STRING
                .windows(lang.len())
                .position(|w| w == &lang[..])
            {
                match LANG_DIR_STRING.get(i + lang.len()) {
                    Some(b'-') => return false,
                    Some(b'+') => return true,
                    _ => {}
                }
            }
        }
        let Ok(likely) = add_likely_subtags(locale) else {
            return false;
        };
        scr = script(&likely);
        if scr.is_empty() {
            return false;
        }
    }
    script_is_right_to_left(property_value_enum(UCHAR_SCRIPT, &scr))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(id: &str) -> String {
        add_likely_subtags(id.as_bytes()).map_or_else(
            |e| format!("{e:?}"),
            |v| String::from_utf8_lossy(&v).into_owned(),
        )
    }

    fn min(id: &str) -> String {
        minimize_subtags(id.as_bytes(), false).map_or_else(
            |e| format!("{e:?}"),
            |v| String::from_utf8_lossy(&v).into_owned(),
        )
    }

    #[test]
    fn data_decodes() {
        let l = Likely::get();
        assert_eq!(Likely::lsr(0), Lsr::new(b"", b"", b""));
        assert_eq!(Likely::lsr(1), Lsr::new(b"skip", b"script", b""));
        assert_eq!(
            Likely::lsr(l.default_lsr_index),
            Lsr::new(b"en", b"Latn", b"US")
        );
        assert_eq!(Likely::lsr(-1), Lsr::new(b"", b"", b""));
        assert_eq!(Likely::lsr(i32::MAX), Lsr::new(b"", b"", b""));
        assert!(Likely::is_macroregion(b"419"));
        assert!(Likely::is_macroregion(b"002"));
        assert!(!Likely::is_macroregion(b"004"));
    }

    #[test]
    fn maximize_and_minimize() {
        // Expected values from php8.5 (ICU 74.2).
        assert_eq!(add("en"), "en_Latn_US");
        assert_eq!(add("zh_TW"), "zh_Hant_TW");
        assert_eq!(add("und"), "en_Latn_US");
        assert_eq!(add("sr"), "sr_Cyrl_RS");
        assert_eq!(add("de_POSIX"), "de_Latn_DE_POSIX");
        assert_eq!(add("en@calendar=x"), "en_Latn_US@calendar=x");
        assert_eq!(min("en_Latn_US"), "en");
        assert_eq!(min("zh_Hant_TW"), "zh_TW");
        assert_eq!(min("sr_Latn_RS"), "sr_Latn");
    }

    #[test]
    fn right_to_left() {
        assert!(is_right_to_left(b"ar"));
        assert!(is_right_to_left(b"ps"));
        assert!(!is_right_to_left(b"en"));
        assert!(!is_right_to_left(b"ar_Latn"));
        assert!(is_right_to_left(b"ur_PK"));
    }
}
