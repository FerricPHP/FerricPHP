// Derived from ICU 74.2 icu4c/source/common/filteredbrk.cpp
// (SimpleFilteredSentenceBreakIterator, SimpleFilteredBreakIteratorBuilder)
// and unicode/ucharstrie.h (nextForCodePoint).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 2014-2015, International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (C) 2010-2012, International Business Machines Corporation
//   and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's `SimpleFilteredSentenceBreakIterator`: the sentence instance of
//! an `@ss=standard` locale, which does not break after the
//! abbreviations of the locale's `exceptions/SentenceBreak` bundle array
//! ("Mr.", "e.g.", "Ph.D.").
//!
//! The builder files each abbreviation as ICU's does: reversed into the
//! backwards trie ("Mr." as ".rM"), or, for one with a full stop before
//! its end ("Ph.D."), its part up to the first full stop reversed into
//! the backwards trie as a partial match, and the whole into the
//! forwards trie.  The tries are only walked here, so they are sorted
//! string tables that answer as `UCharsTrie` does; the layout of ICU's
//! serialized tries is not observable.

use std::sync::{Arc, OnceLock};

use super::cache::{RuleBased, DONE, SENTINEL};
use super::tries::TrieResult;
use super::Text;

/// `kPARTIAL`: the backwards match needs the forwards trie.
const PARTIAL: i32 = 1;
/// `kMATCH`: an exact match, so no break.
const MATCH: i32 = 2;
/// `kSuppressInReverse`.
const SUPPRESS_IN_REVERSE: i32 = 1;
/// `kAddToForward`.
const ADD_TO_FORWARD: i32 = 2;
/// `kFULLSTOP`.
const FULLSTOP: u16 = 0x2E;

/// ICU 74.2's `exceptions/SentenceBreak` arrays, as `bundle<TAB>string`
/// lines (`tools/extract_icu_brkitr.py`).
const SENT_EXCEPTIONS: &str = include_str!("data/sent_exceptions.txt");

/// The bundles with an `exceptions/SentenceBreak` array.
pub(super) const BUNDLES: &[&str] = &["de", "en", "es", "fr", "it", "pt", "ru"];

/// A string trie as `UCharsTrieBuilder` builds it: the strings (UTF-16)
/// with their values, sorted in code unit order.
#[derive(Debug)]
struct StringTrie {
    entries: Vec<(Vec<u16>, i32)>,
}

impl StringTrie {
    fn new(mut entries: Vec<(Vec<u16>, i32)>) -> Option<Self> {
        if entries.is_empty() {
            return None;
        }
        entries.sort();
        Some(Self { entries })
    }

    fn walk(&self) -> TrieIter<'_> {
        TrieIter {
            trie: self,
            prefix: Vec::new(),
            dead: false,
            value: 0,
        }
    }
}

/// A `UCharsTrie` walk: the units read so far.
struct TrieIter<'a> {
    trie: &'a StringTrie,
    prefix: Vec<u16>,
    dead: bool,
    value: i32,
}

impl TrieIter<'_> {
    /// `next(uchar)`.
    fn next(&mut self, unit: u16) -> TrieResult {
        if self.dead {
            return TrieResult::NoMatch;
        }
        self.prefix.push(unit);
        let e = &self.trie.entries;
        let i = e.partition_point(|(s, _)| s.as_slice() < self.prefix.as_slice());
        match e.get(i) {
            Some((s, v)) if s.starts_with(&self.prefix) => {
                if s.len() > self.prefix.len() {
                    return TrieResult::NoValue;
                }
                self.value = *v;
                if e.get(i + 1)
                    .is_some_and(|(t, _)| t.starts_with(&self.prefix))
                {
                    TrieResult::IntermediateValue
                } else {
                    TrieResult::FinalValue
                }
            }
            _ => {
                self.dead = true;
                TrieResult::NoMatch
            }
        }
    }

    /// `nextForCodePoint(cp)`.
    fn next_for_code_point(&mut self, cp: i32) -> TrieResult {
        let Ok(cp) = u32::try_from(cp) else {
            return TrieResult::NoMatch;
        };
        if let Ok(unit) = u16::try_from(cp) {
            return self.next(unit);
        }
        let lead = u16::try_from((cp >> 10) + 0xD7C0).unwrap_or(0);
        let trail = u16::try_from((cp & 0x3FF) | 0xDC00).unwrap_or(0);
        if self.next(lead).has_next() {
            self.next(trail)
        } else {
            TrieResult::NoMatch
        }
    }

    /// `getValue()`.
    fn value(&self) -> i32 {
        self.value
    }
}

/// `UnicodeString::reverse()`: code units reversed, surrogate pairs kept.
fn reversed(s: &[u16]) -> Vec<u16> {
    let mut out: Vec<u16> = s.iter().rev().copied().collect();
    let mut i = 0;
    while i + 1 < out.len() {
        if (0xDC00..0xE000).contains(&out[i]) && (0xD800..0xDC00).contains(&out[i + 1]) {
            out.swap(i, i + 1);
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

/// The tries `SimpleFilteredBreakIteratorBuilder::build()` makes
/// (`SimpleFilteredSentenceBreakData`), shared by an iterator's clones.
#[derive(Debug, Default)]
pub struct Exceptions {
    /// `fForwardsPartialTrie`: has "Ph.D." for "Ph.".
    forwards: Option<StringTrie>,
    /// `fBackwardsTrie`: ".rM" for "Mr.".
    backwards: Option<StringTrie>,
}

impl Exceptions {
    /// `build()` over the builder's set of `strings`.
    fn build<'a>(strings: impl Iterator<Item = &'a str>) -> Self {
        // UStringSet: sorted in code unit order, without duplicates.
        let mut ustrs: Vec<Vec<u16>> = strings.map(|s| s.encode_utf16().collect()).collect();
        ustrs.sort();
        ustrs.dedup();
        let sub_count = ustrs.len();
        let mut partials = vec![0; sub_count];
        let mut rev = Vec::new();
        let mut fwd = Vec::new();
        // First pass: find the partials.
        for i in 0..sub_count {
            let Some(nn) = ustrs[i].iter().position(|&u| u == FULLSTOP) else {
                continue;
            };
            if nn + 1 == ustrs[i].len() {
                continue;
            }
            let prefix = &ustrs[i][..=nn];
            let mut same_as = None;
            for j in 0..sub_count {
                if j == i || ustrs[j].get(..=nn) != Some(prefix) {
                    continue;
                }
                if partials[j] == 0 {
                    partials[j] = SUPPRESS_IN_REVERSE | ADD_TO_FORWARD;
                } else if partials[j] & SUPPRESS_IN_REVERSE != 0 {
                    same_as = Some(j);
                }
            }
            if same_as.is_none() && partials[i] == 0 {
                rev.push((reversed(prefix), PARTIAL));
                partials[i] = SUPPRESS_IN_REVERSE | ADD_TO_FORWARD;
            }
        }
        for (s, &p) in ustrs.iter().zip(&partials) {
            if p == 0 {
                rev.push((reversed(s), MATCH));
            } else {
                fwd.push((s.clone(), MATCH));
            }
        }
        Self {
            forwards: StringTrie::new(fwd),
            backwards: StringTrie::new(rev),
        }
    }

    /// The exceptions of an `@ss=standard` sentence instance: those of
    /// `bundle`, or none (the builder ICU leaves empty when the locale
    /// falls back to the root bundle).
    #[must_use]
    pub fn for_bundle(bundle: Option<&str>) -> Arc<Self> {
        static ALL: OnceLock<Vec<(&'static str, Arc<Exceptions>)>> = OnceLock::new();
        static EMPTY: OnceLock<Arc<Exceptions>> = OnceLock::new();
        let all = ALL.get_or_init(|| {
            BUNDLES
                .iter()
                .map(|&b| {
                    let strings = SENT_EXCEPTIONS.lines().filter_map(|l| {
                        let (k, s) = l.split_once('\t')?;
                        (k == b).then_some(s)
                    });
                    (b, Arc::new(Self::build(strings)))
                })
                .collect()
        });
        bundle
            .and_then(|b| all.iter().find(|(k, _)| *k == b))
            .map_or_else(
                || Arc::clone(EMPTY.get_or_init(Arc::default)),
                |(_, e)| Arc::clone(e),
            )
    }

    /// `breakExceptionAt(n)`: whether the delegate's break at `n` follows
    /// an abbreviation.
    fn exception_at(&self, t: &Text, n: i32) -> bool {
        let Some(backwards) = &self.backwards else {
            return false;
        };
        let mut k = t.index(n);
        // Assume a space follows the '.' ("Mr. /Brown").
        if t.previous32(&mut k) != i32::from(b' ') {
            t.next32(&mut k);
        }
        let mut best_posn = -1;
        let mut best_value = -1;
        let mut iter = backwards.walk();
        loop {
            let uch = t.previous32(&mut k);
            if uch == SENTINEL {
                break;
            }
            let r = iter.next_for_code_point(uch);
            if r.has_value() {
                best_posn = t.native_at(k);
                best_value = iter.value();
            }
            if !r.has_next() {
                break;
            }
        }
        if best_posn < 0 {
            return false;
        }
        if best_value == MATCH {
            return true;
        }
        let (PARTIAL, Some(forwards)) = (best_value, &self.forwards) else {
            return false;
        };
        // "Ph." matched: the forwards trie decides on "Ph.D.".
        let mut rfwd = TrieResult::IntermediateValue;
        let mut k = t.index(best_posn);
        let mut iter = forwards.walk();
        loop {
            let uch = t.next32(&mut k);
            if uch == SENTINEL {
                break;
            }
            rfwd = iter.next_for_code_point(uch);
            if !rfwd.has_next() {
                break;
            }
        }
        rfwd.matches()
    }

    /// `internalNext(n)`.
    fn internal_next(&self, rb: &mut RuleBased, mut n: i32) -> i32 {
        if n == DONE || self.backwards.is_none() {
            return n;
        }
        let len = rb.text().native_length();
        while n != DONE && n != len {
            if !self.exception_at(rb.text(), n) {
                return n;
            }
            n = rb.next_boundary();
        }
        n
    }

    /// `internalPrev(n)`.
    fn internal_prev(&self, rb: &mut RuleBased, mut n: i32) -> i32 {
        if n == 0 || n == DONE || self.backwards.is_none() {
            return n;
        }
        while n != DONE && n != 0 {
            if !self.exception_at(rb.text(), n) {
                return n;
            }
            n = rb.previous();
        }
        n
    }

    /// `next()`.
    pub fn next(&self, rb: &mut RuleBased) -> i32 {
        let n = rb.next_boundary();
        self.internal_next(rb, n)
    }

    /// `next(n)`.
    pub fn next_n(&self, rb: &mut RuleBased, offset: i32) -> i32 {
        let n = rb.next_n(offset);
        self.internal_next(rb, n)
    }

    /// `following(offset)`.
    pub fn following(&self, rb: &mut RuleBased, offset: i32) -> i32 {
        let n = rb.following(offset);
        self.internal_next(rb, n)
    }

    /// `previous()`.
    pub fn previous(&self, rb: &mut RuleBased) -> i32 {
        let n = rb.previous();
        self.internal_prev(rb, n)
    }

    /// `preceding(offset)`.
    pub fn preceding(&self, rb: &mut RuleBased, offset: i32) -> i32 {
        let n = rb.preceding(offset);
        self.internal_prev(rb, n)
    }

    /// `isBoundary(offset)`.
    pub fn is_boundary(&self, rb: &mut RuleBased, offset: i32) -> bool {
        if !rb.is_boundary(offset) {
            return false;
        }
        self.backwards.is_none() || !self.exception_at(rb.text(), offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn builder_files_partials_as_icu74() {
        let e = Exceptions::build(["Ph.D.", "Ph.", "Mr.", "e.g.", "i.e.", "U.S."].into_iter());
        let back: Vec<_> = e.backwards.as_ref().unwrap().entries.clone();
        let fwd: Vec<_> = e.forwards.as_ref().unwrap().entries.clone();
        assert_eq!(
            back,
            vec![
                (u(".U"), PARTIAL),
                (u(".e"), PARTIAL),
                (u(".hP"), PARTIAL),
                (u(".i"), PARTIAL),
                (u(".rM"), MATCH),
            ]
        );
        let fwd_strings = ["Ph.", "Ph.D.", "U.S.", "e.g.", "i.e."];
        assert_eq!(fwd, fwd_strings.map(|s| (u(s), MATCH)).to_vec());
    }

    #[test]
    fn bundle_tries_have_no_duplicates() {
        for b in BUNDLES {
            let e = Exceptions::for_bundle(Some(b));
            for t in [&e.backwards, &e.forwards].into_iter().flatten() {
                assert!(t.entries.windows(2).all(|w| w[0].0 != w[1].0), "{b}");
            }
            assert!(e.backwards.is_some(), "{b}");
        }
        assert!(Exceptions::for_bundle(None).backwards.is_none());
    }

    #[test]
    fn trie_walk_results() {
        let t = StringTrie::new(vec![(u("ab"), 1), (u("abc"), 2), (u("b"), 3)]).unwrap();
        let mut i = t.walk();
        assert_eq!(i.next(u16::from(b'a')), TrieResult::NoValue);
        assert_eq!(i.next(u16::from(b'b')), TrieResult::IntermediateValue);
        assert_eq!(i.value(), 1);
        assert_eq!(i.next(u16::from(b'c')), TrieResult::FinalValue);
        assert_eq!(i.value(), 2);
        assert_eq!(i.next(u16::from(b'c')), TrieResult::NoMatch);
        assert_eq!(i.next(u16::from(b'a')), TrieResult::NoMatch);
        let mut i = t.walk();
        assert_eq!(i.next_for_code_point(0x1F600), TrieResult::NoMatch);
        assert_eq!(reversed(&u("a\u{1F600}b")), u("b\u{1F600}a"));
    }
}
