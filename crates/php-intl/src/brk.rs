// Derived from ICU 74.2 icu4c/source/common/rbbi.cpp, rbbi_cache.cpp and
// icu4c/source/data/brkitr/rules/char.txt
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1999-2016 International Business Machines Corporation and others.
//   All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! Grapheme cluster boundaries in safe Rust: ICU 74.2's character break
//! iterator (`ubrk_open(UBRK_CHARACTER, …)`), with the navigation
//! (`first`, `next`, `following`, `isBoundary`, …) of ICU's
//! `RuleBasedBreakIterator` and the boundaries of its `char.txt` rules.
//!
//! `char.txt` is a set of chained rules: a match may begin with the last
//! character of the previous one, except for the `^` rules, which only
//! begin a cluster. A cluster is the longest such chain, at least one
//! character, unless the look-ahead rule for a third regional indicator
//! matches, which breaks after the second one. The rules' character sets
//! are [`uprops::grapheme_class`], evaluated from the same patterns.
//!
//! `cluster_end` finds that by a look at neighbours; the tests hold it
//! against the rules as `char.txt` has them.

use crate::uprops;

/// `UBRK_DONE`.
pub const DONE: i32 = -1;

/// `Grapheme_Cluster_Break` sets of `char.txt` (the class's low bits).
mod gcb {
    pub const CR: u8 = 1;
    pub const LF: u8 = 2;
    pub const CONTROL: u8 = 3;
    pub const EXTEND: u8 = 4;
    pub const ZWJ: u8 = 5;
    pub const RI: u8 = 6;
    pub const PREPEND: u8 = 7;
    pub const SPACING_MARK: u8 = 8;
    pub const L: u8 = 9;
    pub const V: u8 = 10;
    pub const T: u8 = 11;
    pub const LV: u8 = 12;
    pub const LVT: u8 = 13;
}

const EXTENDED_PICT: u8 = 0x10;
const VIRAMA: u8 = 0x20;
const LINKING_CONSONANT: u8 = 0x40;
const EXT_CCC_ZWJ: u8 = 0x80;

fn is(c: u8, set: u8) -> bool {
    c & 0x0F == set
}

fn cr(c: u8) -> bool {
    is(c, gcb::CR)
}
fn l(c: u8) -> bool {
    is(c, gcb::L)
}
fn l_v_lv_lvt(c: u8) -> bool {
    matches!(c & 0x0F, gcb::L | gcb::V | gcb::LV | gcb::LVT)
}
fn lv_v(c: u8) -> bool {
    matches!(c & 0x0F, gcb::LV | gcb::V)
}
fn v_t(c: u8) -> bool {
    matches!(c & 0x0F, gcb::V | gcb::T)
}
fn lvt_t(c: u8) -> bool {
    matches!(c & 0x0F, gcb::LVT | gcb::T)
}
fn t(c: u8) -> bool {
    is(c, gcb::T)
}
/// `[^$Control $CR $LF]`
fn not_control(c: u8) -> bool {
    !matches!(c & 0x0F, gcb::CONTROL | gcb::CR | gcb::LF)
}
fn extend(c: u8) -> bool {
    is(c, gcb::EXTEND)
}
fn zwj(c: u8) -> bool {
    is(c, gcb::ZWJ)
}
fn prepend(c: u8) -> bool {
    is(c, gcb::PREPEND)
}
fn ri(c: u8) -> bool {
    is(c, gcb::RI)
}
fn linking_consonant(c: u8) -> bool {
    c & LINKING_CONSONANT != 0
}
fn virama(c: u8) -> bool {
    c & VIRAMA != 0
}
fn ext_ccc_zwj(c: u8) -> bool {
    c & EXT_CCC_ZWJ != 0
}
fn extended_pict(c: u8) -> bool {
    c & EXTENDED_PICT != 0
}

/// Whether a two-character rule joins `b` to `a`:
///
/// ```text
/// $CR $LF;
/// $L ($L | $V | $LV | $LVT);
/// ($LV | $V) ($V | $T);
/// ($LVT | $T) $T;
/// [^$Control $CR $LF] ($Extend | $ZWJ);
/// [^$Control $CR $LF] $SpacingMark;
/// $Prepend [^$Control $CR $LF];
/// ```
fn pair(a: u8, b: u8) -> bool {
    match b & 0x0F {
        gcb::EXTEND | gcb::ZWJ | gcb::SPACING_MARK if not_control(a) => return true,
        _ if prepend(a) => return not_control(b),
        gcb::LF => return cr(a),
        _ => {}
    }
    l(a) && l_v_lv_lvt(b) || lv_v(a) && v_t(b) || lvt_t(a) && t(b)
}

/// The end of the cluster that starts at code point `start`.
///
/// What a longer rule spans is joined by [`pair`] too, but for its last
/// character. So one look at each character does, with a note of where in
/// those rules it is:
///
/// ```text
/// $LinkingConsonant $ExtCccZwj* $Virama $ExtCccZwj* $LinkingConsonant;
/// $Extended_Pict $Extend* $ZWJ $Extended_Pict;
/// ^$Prepend* $Regional_Indicator $Regional_Indicator;
/// ^$Prepend* $Regional_Indicator $Regional_Indicator / $Regional_Indicator;
/// ```
fn cluster_end(cls: &[u8], start: usize) -> usize {
    // After the consonant, after the virama, after the pictograph; whether
    // only `$Prepend` came so far.
    let (mut consonant, mut linked, mut pict) = (false, false, false);
    let mut begins = true;
    for (i, two) in cls[start..].windows(2).enumerate() {
        let (a, b) = (two[0], two[1]);
        if a == 0 && b == 0 {
            return start + i + 1;
        }
        linked = consonant && virama(a) || linked && ext_ccc_zwj(a);
        consonant = linking_consonant(a) || consonant && ext_ccc_zwj(a);
        let joined = pict && zwj(a);
        pict = extended_pict(a) || pict && extend(a);
        let joins = pair(a, b)
            || linked && linking_consonant(b)
            || joined && extended_pict(b)
            || begins && ri(a) && ri(b);
        if !joins {
            return start + i + 1;
        }
        begins = begins && prepend(a);
    }
    cls.len()
}

fn is_lead(c: u16) -> bool {
    (0xD800..=0xDBFF).contains(&c)
}

fn is_trail(c: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&c)
}

/// A grapheme cluster break iterator over a text set once, with the moves
/// ext/intl's grapheme functions make: `first`, `last`, `next`, `previous`
/// and `current`.
///
/// One sequence is left out on purpose: `next()` straight after
/// `previous()` returned `DONE`. ICU answers that from its boundary cache
/// (`DONE` while the cache still holds the boundary after 0, the boundary
/// itself once `first()` has reset the cache), and ext/intl always calls
/// `ubrk_first()` there. Here it returns the boundary after 0.
#[derive(Debug, Clone)]
pub struct Graphemes {
    /// Every boundary, ascending, from 0 to the text's length.
    bounds: Vec<i32>,
    /// The index in `bounds` of the current position.
    at: usize,
}

/// Native offsets as `i32`, as ICU's are.
fn native(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

impl Graphemes {
    /// `ubrk_setText` with UTF-16 text; unpaired surrogates are code
    /// points of their own.
    #[must_use]
    pub fn new_utf16(s: &[u16]) -> Self {
        let mut starts = Vec::with_capacity(s.len() + 1);
        let mut cls = Vec::with_capacity(s.len());
        let mut i = 0;
        while i < s.len() {
            starts.push(native(i));
            let c = s[i];
            if is_lead(c) && s.get(i + 1).is_some_and(|&t| is_trail(t)) {
                let cp = 0x10000 + ((u32::from(c) - 0xD800) << 10) + (u32::from(s[i + 1]) - 0xDC00);
                cls.push(uprops::grapheme_class(cp));
                i += 2;
            } else {
                cls.push(uprops::grapheme_class(u32::from(c)));
                i += 1;
            }
        }
        starts.push(native(s.len()));
        Self::from_classes(&cls, &starts)
    }

    /// `ubrk_setUText` with UTF-8 text: each ill-formed sequence (each
    /// maximal subpart) is one U+FFFD.
    #[must_use]
    pub fn new_utf8(s: &[u8]) -> Self {
        let mut starts = Vec::with_capacity(s.len() + 1);
        let mut cls = Vec::with_capacity(s.len());
        let mut at = 0;
        for chunk in s.utf8_chunks() {
            for c in chunk.valid().chars() {
                starts.push(native(at));
                cls.push(uprops::grapheme_class(u32::from(c)));
                at += c.len_utf8();
            }
            if !chunk.invalid().is_empty() {
                starts.push(native(at));
                cls.push(uprops::grapheme_class(0xFFFD));
                at += chunk.invalid().len();
            }
        }
        starts.push(native(s.len()));
        Self::from_classes(&cls, &starts)
    }

    fn from_classes(cls: &[u8], starts: &[i32]) -> Self {
        let mut bounds = Vec::with_capacity(cls.len() + 1);
        bounds.push(0);
        let mut i = 0;
        while i < cls.len() {
            i = cluster_end(cls, i);
            bounds.push(starts[i]);
        }
        Self { bounds, at: 0 }
    }

    /// The number of grapheme clusters.
    #[must_use]
    pub fn count(&self) -> usize {
        self.bounds.len() - 1
    }

    /// `ubrk_first`
    pub fn first(&mut self) -> i32 {
        self.at = 0;
        0
    }

    /// `ubrk_last`
    pub fn last(&mut self) -> i32 {
        self.at = self.bounds.len() - 1;
        self.bounds[self.at]
    }

    /// `ubrk_next`
    pub fn next_boundary(&mut self) -> i32 {
        if self.at + 1 >= self.bounds.len() {
            return DONE;
        }
        self.at += 1;
        self.bounds[self.at]
    }

    /// `ubrk_previous`
    pub fn previous(&mut self) -> i32 {
        if self.at == 0 {
            return DONE;
        }
        self.at -= 1;
        self.bounds[self.at]
    }

    /// `ubrk_current`
    #[must_use]
    pub fn current(&self) -> i32 {
        self.bounds[self.at]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lf(c: u8) -> bool {
        is(c, gcb::LF)
    }

    fn extend_zwj(c: u8) -> bool {
        matches!(c & 0x0F, gcb::EXTEND | gcb::ZWJ)
    }

    fn spacing_mark(c: u8) -> bool {
        is(c, gcb::SPACING_MARK)
    }

    /// A rule item: the character set and whether it repeats (`*`).
    type Item = (fn(u8) -> bool, bool);

    /// The rules a chain can continue with (all but the `^` ones and `.`).
    const CHAIN_IN: &[&[Item]] = &[
        // $CR $LF;
        &[(cr, false), (lf, false)],
        // $L ($L | $V | $LV | $LVT);
        &[(l, false), (l_v_lv_lvt, false)],
        // ($LV | $V) ($V | $T);
        &[(lv_v, false), (v_t, false)],
        // ($LVT | $T) $T;
        &[(lvt_t, false), (t, false)],
        // [^$Control $CR $LF] ($Extend | $ZWJ);
        &[(not_control, false), (extend_zwj, false)],
        // [^$Control $CR $LF] $SpacingMark;
        &[(not_control, false), (spacing_mark, false)],
        // $Prepend [^$Control $CR $LF];
        &[(prepend, false), (not_control, false)],
        // $LinkingConsonant $ExtCccZwj* $Virama $ExtCccZwj* $LinkingConsonant;
        &[
            (linking_consonant, false),
            (ext_ccc_zwj, true),
            (virama, false),
            (ext_ccc_zwj, true),
            (linking_consonant, false),
        ],
        // $Extended_Pict $Extend* $ZWJ $Extended_Pict;
        &[
            (extended_pict, false),
            (extend, true),
            (zwj, false),
            (extended_pict, false),
        ],
    ];

    /// `^$Prepend* $Regional_Indicator $Regional_Indicator;`
    const RI_PAIR: &[Item] = &[(prepend, true), (ri, false), (ri, false)];

    /// Every end (exclusive) of a match of `rule` that starts at `start`.
    fn rule_ends(rule: &[Item], cls: &[u8], start: usize, out: &mut Vec<usize>) {
        // Bit k: the match may be at item k; bit rule.len() accepts.
        let n = rule.len();
        let closure = |mut states: u8| {
            for (k, &(_, star)) in rule.iter().enumerate() {
                if star && states & (1 << k) != 0 {
                    states |= 1 << (k + 1);
                }
            }
            states
        };
        let mut states = closure(1);
        for (p, &c) in cls[start..].iter().enumerate() {
            let mut next = 0u8;
            for (k, &(set, star)) in rule.iter().enumerate() {
                if states & (1 << k) != 0 && set(c) {
                    next |= 1 << if star { k } else { k + 1 };
                }
            }
            if next == 0 {
                return;
            }
            next = closure(next);
            if next & (1 << n) != 0 {
                out.push(start + p + 1);
            }
            states = next;
        }
    }

    /// The end of the cluster that starts at code point `start`.
    fn end_by_rules(cls: &[u8], start: usize) -> usize {
        // ^$Prepend* $Regional_Indicator $Regional_Indicator / $Regional_Indicator;
        // a look-ahead hard break.
        let mut i = start;
        while i < cls.len() && prepend(cls[i]) {
            i += 1;
        }
        if i + 2 < cls.len() && ri(cls[i]) && ri(cls[i + 1]) && ri(cls[i + 2]) {
            return i + 2;
        }
        // `.`: at least one character.
        let mut best = start + 1;
        let mut ends = Vec::new();
        rule_ends(RI_PAIR, cls, start, &mut ends);
        for rule in CHAIN_IN {
            rule_ends(rule, cls, start, &mut ends);
        }
        let mut seen = Vec::new();
        while let Some(e) = ends.pop() {
            if seen.contains(&e) {
                continue;
            }
            seen.push(e);
            best = best.max(e);
            // A match may begin with the last character of this one.
            for rule in CHAIN_IN {
                rule_ends(rule, cls, e - 1, &mut ends);
            }
        }
        best
    }

    /// Every sequence of up to five classes that characters have, and long
    /// ones at random.
    #[test]
    fn neighbours_tell_what_the_rules_do() {
        let mut classes: Vec<u8> = (0..=0x10_FFFF).map(uprops::grapheme_class).collect();
        classes.sort_unstable();
        classes.dedup();
        let n = classes.len();
        assert!((14..=24).contains(&n), "{classes:x?}");
        let check = |cls: &[u8]| {
            assert_eq!(cluster_end(cls, 0), end_by_rules(cls, 0), "{cls:x?}");
        };
        for len in 1..=4 {
            for mut i in 0..n.pow(len) {
                let cls: Vec<u8> = (0..len)
                    .map(|_| {
                        let c = classes[i % n];
                        i /= n;
                        c
                    })
                    .collect();
                check(&cls);
            }
        }
        // Those that join others, more often.
        let joining: Vec<u8> = classes.iter().copied().filter(|&c| c & 0xF0 != 0).collect();
        let mut x = 1u32;
        let mut random = |n: usize| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as usize % n
        };
        for _ in 0..200_000 {
            let cls: Vec<u8> = (0..5 + random(9))
                .map(|_| match random(3) {
                    0 => classes[random(n)],
                    _ => joining[random(joining.len())],
                })
                .collect();
            for start in 0..3 {
                assert_eq!(
                    cluster_end(&cls, start),
                    end_by_rules(&cls, start),
                    "{cls:x?} from {start}"
                );
            }
        }
    }
}
