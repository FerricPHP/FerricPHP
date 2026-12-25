// Derived from ICU 74.2 icu4c/source/common/localematcher.cpp (the
// LocaleMatcher constructor, getBestMatchResult, getBestSuppIndex,
// acceptLanguage, uloc_acceptLanguageFromHTTP), common/locdistance.cpp
// (LocaleDistance) and common/localeprioritylist.cpp (LocalePriorityList).
//   © 2019 and later: Unicode, Inc. and others. (localematcher.cpp and
//   locdistance.cpp created 2019may08, localeprioritylist.cpp created
//   2019jul11, by Markus W. Scherer)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! `uloc_acceptLanguageFromHTTP`: the HTTP `Accept-Language` list parsed
//! as `LocalePriorityList` parses it, matched against the available
//! locales by ICU's `LocaleMatcher` with its default settings, over the
//! locale distance data of ICU 74.2's `langInfo` (CLDR 44.1).

use std::collections::HashMap;
use std::sync::OnceLock;

use super::likely::{compare_likely, decode_lsr, maximal_lsr_or_und, Lsr, REGION_INDEX_LIMIT};
use super::locmatch_data::{
    DISTANCES, INSTALLED_LOCALES, PARADIGMNUM, PARTITIONS, REGION_TO_PARTITIONS, TRIE,
};
use super::{locale_parts, LocaleParts};
use crate::error::UErrorCode;
use crate::rbbi::tries::{BytesTrie, TrieResult, TrieState};

/// Bit flag on the last character of a subtag in the distance trie.
const END_OF_SUBTAG: u8 = 0x80;
/// Distance value bit flag, set by the builder.
const DISTANCE_SKIP_SCRIPT: i32 = 0x80;
/// Distance value bit flag, set by `trieNext()`.
const DISTANCE_IS_FINAL: i32 = 0x100;
const DISTANCE_IS_FINAL_OR_SKIP_SCRIPT: i32 = DISTANCE_IS_FINAL | DISTANCE_SKIP_SCRIPT;
const ABOVE_THRESHOLD: i32 = 100;
const DISTANCE_SHIFT: i32 = 3;
const DISTANCE_FRACTION_MASK: i32 = 7;
const INDEX_SHIFT: i32 = 7 + DISTANCE_SHIFT;
const DISTANCE_MASK: i32 = 0x3ff;
/// `0xfffffc00`.
const INDEX_NEG_1: i32 = -1024;

/// `UAcceptResult`.
pub const ULOC_ACCEPT_FAILED: i32 = 0;
pub const ULOC_ACCEPT_VALID: i32 = 1;
pub const ULOC_ACCEPT_FALLBACK: i32 = 2;

fn shift_distance(distance: i32) -> i32 {
    distance << DISTANCE_SHIFT
}

/// `LocaleDistance`, with the matcher's defaults: favor the language,
/// match one way.
struct Distance {
    paradigms: Vec<Lsr>,
    default_language: i32,
    default_script: i32,
    default_region: i32,
    min_region: i32,
    default_demotion: i32,
}

impl Distance {
    fn get() -> &'static Self {
        static DISTANCE: OnceLock<Distance> = OnceLock::new();
        DISTANCE.get_or_init(Self::load)
    }

    fn load() -> Self {
        let mut d = Self {
            paradigms: PARADIGMNUM.iter().map(|&v| decode_lsr(v)).collect(),
            default_language: DISTANCES[0],
            default_script: DISTANCES[1],
            default_region: DISTANCES[2],
            min_region: DISTANCES[3],
            default_demotion: 0,
        };
        // The default region distance between unrelated Englishes.
        let en = Lsr::new(b"en", b"Latn", b"US");
        let en_gb = Lsr::new(b"en", b"Latn", b"GB");
        let index_and_distance = d.best_index_and_distance(&en, &[&en_gb], shift_distance(50));
        d.default_demotion = (index_and_distance & DISTANCE_MASK) >> DISTANCE_SHIFT;
        d
    }

    /// `LocaleDistance::trieNext`.
    fn trie_next(iter: &mut BytesTrie<'_>, s: &[u8], want_value: bool) -> i32 {
        let Some((&last, init)) = s.split_last() else {
            return -1; // no empty subtags in the distance data
        };
        for &c in init {
            if !iter.next(i32::from(c)).has_next() {
                return -1;
            }
        }
        let result = iter.next(i32::from(last | END_OF_SUBTAG));
        if want_value {
            if result.has_value() {
                let mut value = iter.value();
                if result == TrieResult::FinalValue {
                    value |= DISTANCE_IS_FINAL;
                }
                return value;
            }
        } else if result.has_next() {
            return 0;
        }
        -1
    }

    /// `LocaleDistance::getDesSuppScriptDistance`.
    fn des_supp_script_distance(
        iter: &mut BytesTrie<'_>,
        start: TrieState,
        desired: &[u8],
        supported: &[u8],
    ) -> i32 {
        let mut distance = Self::trie_next(iter, desired, false);
        if distance >= 0 {
            distance = Self::trie_next(iter, supported, true);
        }
        if distance < 0 {
            let result = iter.reset_to_state(start).next(i32::from(b'*')); // <*, *>
            distance = if desired == supported {
                0 // same script
            } else {
                iter.value()
            };
            if result == TrieResult::FinalValue {
                distance |= DISTANCE_IS_FINAL;
            }
        }
        distance
    }

    /// `LocaleDistance::getFallbackRegionDistance`.
    fn fallback_region_distance(iter: &mut BytesTrie<'_>, start: TrieState) -> i32 {
        iter.reset_to_state(start).next(i32::from(b'*')); // <*, *>
        iter.value()
    }

    /// `LocaleDistance::getRegionPartitionsDistance`.
    fn region_partitions_distance(
        iter: &mut BytesTrie<'_>,
        start: TrieState,
        desired: &[u8],
        supported: &[u8],
        threshold: i32,
    ) -> i32 {
        let key = |c: u8| i32::from(c | END_OF_SUBTAG);
        if desired.len() == 1 && supported.len() == 1 {
            // Fast path for single desired/supported partitions.
            if iter.next(key(desired[0])).has_next() && iter.next(key(supported[0])).has_value() {
                return iter.value();
            }
            return Self::fallback_region_distance(iter, start);
        }
        let mut region_distance = 0;
        // Fall back to * only once, not for each pair of partition strings.
        let mut star = false;
        for (di, &des) in desired.iter().enumerate() {
            if di != 0 {
                iter.reset_to_state(start);
            }
            if iter.next(key(des)).has_next() {
                let des_state = iter.state();
                for (si, &supp) in supported.iter().enumerate() {
                    if si != 0 {
                        iter.reset_to_state(des_state);
                    }
                    let d = if iter.next(key(supp)).has_value() {
                        iter.value()
                    } else if star {
                        0
                    } else {
                        star = true;
                        Self::fallback_region_distance(iter, start)
                    };
                    if d > threshold {
                        return d;
                    }
                    region_distance = region_distance.max(d);
                }
            } else if !star {
                let d = Self::fallback_region_distance(iter, start);
                if d > threshold {
                    return d;
                }
                region_distance = region_distance.max(d);
                star = true;
            }
        }
        region_distance
    }

    /// `partitionsForRegion`: an ill-formed region is one non-matching
    /// partition.
    fn partitions_for_region(lsr: &Lsr) -> &'static [u8] {
        let index = lsr.region_index().min(REGION_INDEX_LIMIT - 1);
        let p = REGION_TO_PARTITIONS.get(index).copied().unwrap_or(0);
        PARTITIONS
            .get(usize::from(p))
            .map_or(b".", |s| s.as_bytes())
    }

    /// `LocaleDistance::getBestIndexAndDistance` with
    /// `ULOCMATCH_FAVOR_LANGUAGE` and `ULOCMATCH_DIRECTION_WITH_ONE_WAY`.
    fn best_index_and_distance(
        &self,
        desired: &Lsr,
        supported: &[&Lsr],
        mut shifted_threshold: i32,
    ) -> i32 {
        let mut iter = BytesTrie::new(TRIE);
        // Look up the desired language only once for all supported LSRs.
        let des_lang_distance = Self::trie_next(&mut iter, &desired.language, false);
        let des_lang_state = iter.state();
        let mut best_index: Option<usize> = None;
        // Cached lookup info from compareLikely().
        let mut best_likely_info = -1;
        for (sl_index, supp) in supported.iter().enumerate() {
            let mut star = false;
            let mut distance = des_lang_distance;
            if distance >= 0 {
                if sl_index != 0 {
                    iter.reset_to_state(des_lang_state);
                }
                distance = Self::trie_next(&mut iter, &supp.language, true);
            }
            let mut flags;
            if distance >= 0 {
                flags = distance & DISTANCE_IS_FINAL_OR_SKIP_SCRIPT;
                distance &= !DISTANCE_IS_FINAL_OR_SKIP_SCRIPT;
            } else {
                // <*, *>
                distance = if desired.language == supp.language {
                    0
                } else {
                    self.default_language
                };
                flags = 0;
                star = true;
            }
            let rounded_threshold = (shifted_threshold + DISTANCE_FRACTION_MASK) >> DISTANCE_SHIFT;
            if distance > rounded_threshold {
                continue;
            }
            let script_distance = if star || flags != 0 {
                if desired.script == supp.script {
                    0
                } else {
                    self.default_script
                }
            } else {
                let start = iter.state();
                let d =
                    Self::des_supp_script_distance(&mut iter, start, &desired.script, &supp.script);
                flags = d & DISTANCE_IS_FINAL;
                d & !DISTANCE_IS_FINAL
            };
            distance += script_distance;
            if distance > rounded_threshold {
                continue;
            }
            if desired.region == supp.region {
                // regionDistance = 0
            } else if star || (flags & DISTANCE_IS_FINAL) != 0 {
                distance += self.default_region;
            } else {
                let remaining = rounded_threshold - distance;
                if self.min_region > remaining {
                    continue;
                }
                let start = iter.state();
                distance += Self::region_partitions_distance(
                    &mut iter,
                    start,
                    Self::partitions_for_region(desired),
                    Self::partitions_for_region(supp),
                    remaining,
                );
            }
            let mut shifted = shift_distance(distance);
            let index = i32::try_from(sl_index).unwrap_or(i32::MAX >> INDEX_SHIFT);
            if shifted == 0 {
                // An additional micro distance between equivalent but
                // originally unequal locales.
                shifted |= desired.flags ^ supp.flags;
                if shifted < shifted_threshold {
                    if shifted == 0 {
                        return index << INDEX_SHIFT;
                    }
                    best_index = Some(sl_index);
                    shifted_threshold = shifted;
                    best_likely_info = -1;
                }
            } else if shifted < shifted_threshold {
                best_index = Some(sl_index);
                shifted_threshold = shifted;
                best_likely_info = -1;
            } else if shifted == shifted_threshold {
                if let Some(best) = best_index {
                    best_likely_info = compare_likely(supp, supported[best], best_likely_info);
                    if (best_likely_info & 1) != 0 {
                        // As good as the best so far, neither perfect, but
                        // this one has more default subtags.
                        best_index = Some(sl_index);
                    }
                }
            }
        }
        match best_index {
            Some(best) => {
                (i32::try_from(best).unwrap_or(i32::MAX >> INDEX_SHIFT) << INDEX_SHIFT)
                    | shifted_threshold
            }
            None => INDEX_NEG_1 | shift_distance(ABOVE_THRESHOLD),
        }
    }

    /// `LocaleDistance::isParadigmLSR`.
    fn is_paradigm(&self, lsr: &Lsr) -> bool {
        self.paradigms.iter().any(|p| lsr.is_equivalent_to(p))
    }
}

/// The hash key of an LSR under `LSR::operator==`.
type LsrKey = (Vec<u8>, Vec<u8>, usize, Vec<u8>, i32);

fn lsr_key(lsr: &Lsr) -> LsrKey {
    let index = lsr.region_index();
    let region = if index > 0 {
        Vec::new()
    } else {
        lsr.region.clone()
    };
    (
        lsr.language.clone(),
        lsr.script.clone(),
        index,
        region,
        lsr.flags,
    )
}

/// A `LocaleMatcher` built with the default `Builder` settings over the
/// supported locales.
struct Matcher {
    supported: Vec<LocaleParts>,
    lsrs: Vec<Lsr>,
    /// `supportedLSRs`: indexes into `lsrs`, default first, then the
    /// paradigm locales, then the rest.
    order: Vec<usize>,
    /// `supportedLsrToIndex`.
    lsr_to_index: HashMap<LsrKey, usize>,
    threshold: i32,
    demotion: i32,
}

impl Matcher {
    fn new(supported: Vec<LocaleParts>) -> Self {
        let distance = Distance::get();
        let lsrs: Vec<Lsr> = supported
            .iter()
            .map(|p| maximal_lsr_or_und(Some(p)))
            .collect();
        let mut m = Self {
            supported,
            lsrs,
            order: Vec::new(),
            lsr_to_index: HashMap::new(),
            threshold: distance.default_script,
            demotion: distance.default_demotion,
        };
        // 1 = the default locale (the first) and its equivalents,
        // 2 = paradigm locales, 3 = the rest.
        let rank: Vec<u8> = m
            .lsrs
            .iter()
            .enumerate()
            .map(|(i, lsr)| {
                if i == 0 || lsr.is_equivalent_to(&m.lsrs[0]) {
                    1
                } else if distance.is_paradigm(lsr) {
                    2
                } else {
                    3
                }
            })
            .collect();
        for wanted in [1, 2, 3] {
            for (i, &r) in rank.iter().enumerate() {
                if r == wanted {
                    m.put_if_absent(i);
                }
            }
        }
        m
    }

    /// `LocaleMatcher::putIfAbsent`.
    fn put_if_absent(&mut self, i: usize) {
        let key = lsr_key(&self.lsrs[i]);
        if let std::collections::hash_map::Entry::Vacant(e) = self.lsr_to_index.entry(key) {
            e.insert(i);
            self.order.push(i);
        }
    }

    /// `getBestMatchResult(desiredLocales)`: the supported index and the
    /// index of the desired locale it matched.
    fn best_match(&self, desired: &[LocaleParts]) -> Option<(usize, usize)> {
        let distance = Distance::get();
        let supported: Vec<&Lsr> = self.order.iter().map(|&i| &self.lsrs[i]).collect();
        let mut best_desired = None;
        let mut best_supported = None;
        let mut best_shifted = shift_distance(self.threshold);
        for (desired_index, locale) in desired.iter().enumerate() {
            let desired_lsr = maximal_lsr_or_und(Some(locale));
            // Quick check for an exact maximized LSR.
            if let Some(&i) = self.lsr_to_index.get(&lsr_key(&desired_lsr)) {
                return Some((i, desired_index));
            }
            let index_and_distance =
                distance.best_index_and_distance(&desired_lsr, &supported, best_shifted);
            if index_and_distance >= 0 {
                best_shifted = index_and_distance & DISTANCE_MASK;
                best_desired = Some(desired_index);
                best_supported = usize::try_from(index_and_distance >> INDEX_SHIFT).ok();
            }
            best_shifted -= shift_distance(self.demotion);
            if best_shifted <= 0 {
                break;
            }
        }
        let supported_index = *self.order.get(best_supported?)?;
        Some((supported_index, best_desired?))
    }
}

/// `LocalePriorityList(s)`: the locales in priority order (by `q`
/// weight, then position), each locale once, `q=0` ones left out.
fn priority_list(s: &[u8]) -> Result<Vec<LocaleParts>, UErrorCode> {
    struct Entry {
        locale: Option<LocaleParts>,
        weight: i32,
    }
    let skip_spaces = |mut p: usize| {
        while s.get(p) == Some(&b' ') {
            p += 1;
        }
        p
    };
    let mut list: Vec<Entry> = Vec::new();
    let mut map: Option<HashMap<Vec<u8>, usize>> = None;
    let mut has_weights = false;
    let mut p = 0;
    loop {
        p = skip_spaces(p);
        if p == s.len() {
            break;
        }
        if s[p] == b',' {
            // empty range field
            p += 1;
            continue;
        }
        let tag_length = s[p..]
            .iter()
            .position(|&c| matches!(c, b' ' | b',' | b';'))
            .unwrap_or(s.len() - p);
        if tag_length == 0 {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let locale =
            locale_parts(&s[p..p + tag_length]).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        let mut weight = WEIGHT_ONE;
        p = skip_spaces(p + tag_length);
        if s.get(p) == Some(&b';') {
            p = skip_spaces(p + 1);
            if s.get(p) != Some(&b'q') {
                return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
            }
            p = skip_spaces(p + 1);
            if s.get(p) != Some(&b'=') {
                return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
            }
            p += 1;
            weight = parse_weight(s, &mut p).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
            p = skip_spaces(p);
        }
        if p != s.len() && s[p] != b',' {
            // trailing junk
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        // `LocalePriorityList::add`.
        if map.is_some() || weight > 0 {
            let map = map.get_or_insert_with(HashMap::new);
            let found = map.get(&locale.full).copied();
            let mut previous = None;
            if let Some(index) = found {
                previous = list[index].locale.take();
                list[index].weight = 0;
            }
            if weight <= 0 {
                if found.is_some() {
                    map.remove(&locale.full);
                }
            } else {
                let locale = previous.unwrap_or(locale);
                map.insert(locale.full.clone(), list.len());
                list.push(Entry {
                    locale: Some(locale),
                    weight,
                });
                if weight < WEIGHT_ONE {
                    has_weights = true;
                }
            }
        }
        if p == s.len() {
            break;
        }
        p += 1;
    }
    let live = list.iter().filter(|e| e.locale.is_some()).count();
    if live > 1 && has_weights {
        // Descending weight; a stable sort keeps the input order of ties.
        list.sort_by_key(|e| std::cmp::Reverse(e.weight));
    }
    Ok(list.into_iter().filter_map(|e| e.locale).collect())
}

/// `WEIGHT_ONE`: q=1.0 in millis.
const WEIGHT_ONE: i32 = 1000;

/// `parseWeight`: a qvalue in millis, `p` advanced past it.
fn parse_weight(s: &[u8], p: &mut usize) -> Option<i32> {
    while s.get(*p) == Some(&b' ') {
        *p += 1;
    }
    let c = *s.get(*p).filter(|&&c| c == b'0' || c == b'1')?;
    let mut weight = i32::from(c - b'0') * 1000;
    *p += 1;
    if s.get(*p) != Some(&b'.') {
        return Some(weight);
    }
    let mut multiplier = 100;
    loop {
        *p += 1;
        let Some(&c) = s.get(*p).filter(|c| c.is_ascii_digit()) else {
            break;
        };
        let c = i32::from(c - b'0');
        if multiplier > 0 {
            weight += c * multiplier;
            multiplier /= 10;
        } else if multiplier == 0 {
            if c >= 5 {
                weight += 1;
            }
            multiplier = -1;
        } // else ignore further fraction digits
    }
    (weight <= WEIGHT_ONE).then_some(weight)
}

/// The matcher over `ures_openAvailableLocales(NULL)`, built once.
fn installed_matcher() -> &'static Matcher {
    static MATCHER: OnceLock<Matcher> = OnceLock::new();
    MATCHER.get_or_init(|| {
        Matcher::new(
            INSTALLED_LOCALES
                .iter()
                .filter_map(|l| locale_parts(l.as_bytes()))
                .collect(),
        )
    })
}

/// `uloc_acceptLanguageFromHTTP(result, capacity, &outResult, header,
/// available, &status)`, `available` being the given locales or, for
/// `None`, `ures_openAvailableLocales(NULL)`.  Returns the result (cut to
/// `capacity`), the `UAcceptResult` and the status; on a failure the
/// `UAcceptResult` is `ULOC_ACCEPT_FAILED`.
pub fn accept_language_from_http(
    header: &[u8],
    available: Option<&[&[u8]]>,
    capacity: usize,
) -> (Vec<u8>, i32, UErrorCode) {
    // The header is a C string.
    let header = header.split(|&b| b == 0).next().unwrap_or_default();
    let desired = match priority_list(header) {
        Ok(d) => d,
        Err(e) => return (Vec::new(), ULOC_ACCEPT_FAILED, e),
    };
    let owned;
    let matcher = match available {
        None => installed_matcher(),
        Some(list) => {
            let mut supported = Vec::with_capacity(list.len());
            for l in list {
                let c = l.split(|&b| b == 0).next().unwrap_or_default();
                match locale_parts(c) {
                    Some(p) => supported.push(p),
                    None => {
                        return (
                            Vec::new(),
                            ULOC_ACCEPT_FAILED,
                            UErrorCode::ILLEGAL_ARGUMENT_ERROR,
                        );
                    }
                }
            }
            owned = Matcher::new(supported);
            &owned
        }
    };
    let Some((supported_index, desired_index)) = matcher.best_match(&desired) else {
        return (Vec::new(), ULOC_ACCEPT_FAILED, UErrorCode::ZERO);
    };
    let best = &matcher.supported[supported_index].full;
    let accept = if desired[desired_index].full == *best {
        ULOC_ACCEPT_VALID
    } else {
        ULOC_ACCEPT_FALLBACK
    };
    // `u_terminateChars`.
    let status = match best.len().cmp(&capacity) {
        std::cmp::Ordering::Less => UErrorCode::ZERO,
        std::cmp::Ordering::Equal => UErrorCode::STRING_NOT_TERMINATED_WARNING,
        std::cmp::Ordering::Greater => UErrorCode::BUFFER_OVERFLOW_ERROR,
    };
    let result = if best.len() <= capacity {
        best.clone()
    } else {
        Vec::new()
    };
    (result, accept, status)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accept(header: &str, available: Option<&[&str]>) -> (String, i32, i32) {
        let bytes: Option<Vec<&[u8]>> = available.map(|a| a.iter().map(|s| s.as_bytes()).collect());
        let (r, a, st) = accept_language_from_http(header.as_bytes(), bytes.as_deref(), 156);
        (String::from_utf8_lossy(&r).into_owned(), a, st.0)
    }

    #[test]
    fn data_loads() {
        let d = Distance::get();
        assert_eq!(d.paradigms.len(), 6);
        assert_eq!(d.default_demotion, 5);
        assert_eq!(INSTALLED_LOCALES.len(), 851);
        assert_eq!(REGION_TO_PARTITIONS.len(), REGION_INDEX_LIMIT);
    }

    #[test]
    fn installed_locales_match_icu4c() {
        let ours: Vec<String> = INSTALLED_LOCALES.iter().map(|&l| l.to_owned()).collect();
        assert_eq!(ours, crate::sys::loc::available());
        assert_eq!(ours, crate::sys::ucal::available_locales());
        assert_eq!(Ok(ours), crate::sys::ures::available_locales(None));
    }

    #[test]
    fn priority_lists() {
        let names = |s: &str| -> Result<Vec<String>, UErrorCode> {
            priority_list(s.as_bytes()).map(|v| {
                v.iter()
                    .map(|p| String::from_utf8_lossy(&p.full).into_owned())
                    .collect()
            })
        };
        assert_eq!(
            names("de;q=0.5, en-US , fr;q=0.8").unwrap(),
            ["en_US", "fr", "de"]
        );
        assert_eq!(names("en, de, en").unwrap(), ["de", "en"]);
        assert_eq!(names("en;q=0, de").unwrap(), ["de"]);
        assert_eq!(names(",, en ,").unwrap(), ["en"]);
        assert_eq!(names("en;q=1.0001").unwrap(), ["en"]);
        assert!(names("en;q=2").is_err());
        assert!(names("en;Q=0.5").is_err());
        assert!(names(";en").is_err());
        assert!(names("en x").is_err());
    }

    #[test]
    fn matches_icu4c() {
        let headers = [
            "en-US,en;q=0.5",
            "de-CH",
            "zh-TW, zh;q=0.8",
            "sr-Latn",
            "pt",
            "nb",
            "no",
            "iw",
            "en-GB;q=0.9, fr-CA;q=0.95",
            "xx",
            "",
            "ja-JP-u-ca-japanese",
            "es-419",
            "en-XA",
            "ar-XB, en",
            "tlh",
            "und",
            "x-klingon",
            "fil",
            "zh-Hant-HK",
            "zh-Hans-SG",
        ];
        let lists: [Option<&[&str]>; 4] = [
            None,
            Some(&["en_US", "de", "fr_CA", "zh_Hant"]),
            Some(&["de-DE", "en", "pt_BR", "sr_Cyrl"]),
            Some(&["es", "es_MX", "en_GB", "nn", "he"]),
        ];
        for h in headers {
            for l in lists {
                let ours = accept(h, l);
                let theirs = crate::sys::loc::icu4c_accept_language_from_http(h, l, 156);
                assert_eq!(
                    (ours.0.as_str(), ours.1, ours.2),
                    (theirs.0.as_str(), theirs.1, theirs.2 .0),
                    "{h:?} {l:?}"
                );
            }
        }
    }
}
