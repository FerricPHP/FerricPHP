// Derived from ICU 74.2 icu4c/source/i18n/collationfastlatin.cpp and collationfastlatin.h (getOptions, compareUTF16, lookup, nextPair and the weight getters).
//   © 2016 and later: Unicode, Inc. and others. License & terms of use: http://www.unicode.org/copyright.html
//   Copyright (C) 2013-2015, International Business Machines Corporation and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0

//! ICU4C's fast path for comparing Latin text (`CollationFastLatin`),
//! over the tables ICU4C 74.2 builds with its collation data
//! ([`super::coll_fastlatin_data`], dumped by
//! `crates/php-intl/gen/gen_coll_fastlatin.cpp`). `doCompare()` takes it
//! when both strings continue in Latin-1, Latin Extended-A or General
//! Punctuation from where its identical-prefix skip starts, and falls back
//! to the full comparison wherever it bails out.

use super::coll_fastlatin_data::{FAST_LATIN, TABLES};

pub(super) const LATIN_MAX: u16 = 0x17f;
const LATIN_LIMIT: usize = LATIN_MAX as usize + 1;
const PUNCT_START: u16 = 0x2000;
const PUNCT_LIMIT: u16 = 0x2040;
const NUM_FAST_CHARS: usize = LATIN_LIMIT + (PUNCT_LIMIT - PUNCT_START) as usize;

const SHORT_PRIMARY_MASK: u32 = 0xfc00;
const INDEX_MASK: u32 = 0x3ff;
const SECONDARY_MASK: u32 = 0x3e0;
const CASE_MASK: u32 = 0x18;
const LONG_PRIMARY_MASK: u32 = 0xfff8;
const TERTIARY_MASK: u32 = 7;
const CASE_AND_TERTIARY_MASK: u32 = CASE_MASK | TERTIARY_MASK;
const TWO_SHORT_PRIMARIES_MASK: u32 = (SHORT_PRIMARY_MASK << 16) | SHORT_PRIMARY_MASK;
const TWO_LONG_PRIMARIES_MASK: u32 = (LONG_PRIMARY_MASK << 16) | LONG_PRIMARY_MASK;
const TWO_SECONDARIES_MASK: u32 = (SECONDARY_MASK << 16) | SECONDARY_MASK;
const TWO_CASES_MASK: u32 = (CASE_MASK << 16) | CASE_MASK;
const TWO_TERTIARIES_MASK: u32 = (TERTIARY_MASK << 16) | TERTIARY_MASK;
const CONTRACTION: u32 = 0x400;
const EXPANSION: u32 = 0x800;
const MIN_LONG: u32 = 0xc00;
const MIN_SHORT: u32 = 0x1000;
const MAX_SHORT: u32 = SHORT_PRIMARY_MASK;
const SEC_INC: u32 = 0x20;
const MAX_SEC_BEFORE: u32 = 4 * SEC_INC;
const COMMON_SEC: u32 = MAX_SEC_BEFORE + SEC_INC;
const MIN_SEC_AFTER: u32 = COMMON_SEC + SEC_INC;
const MAX_SEC_AFTER: u32 = MIN_SEC_AFTER + 5 * SEC_INC;
const MIN_SEC_HIGH: u32 = MAX_SEC_AFTER + SEC_INC;
const SEC_OFFSET: u32 = SEC_INC;
const COMMON_SEC_PLUS_OFFSET: u32 = COMMON_SEC + SEC_OFFSET;
const TWO_SEC_OFFSETS: u32 = (SEC_OFFSET << 16) | SEC_OFFSET;
const TWO_COMMON_SEC_PLUS_OFFSET: u32 = (COMMON_SEC_PLUS_OFFSET << 16) | COMMON_SEC_PLUS_OFFSET;
const LOWER_CASE: u32 = 8;
const TWO_LOWER_CASES: u32 = (LOWER_CASE << 16) | LOWER_CASE;
const COMMON_TER: u32 = 0;
const TER_OFFSET: u32 = SEC_OFFSET;
const COMMON_TER_PLUS_OFFSET: u32 = COMMON_TER + TER_OFFSET;
const TWO_TER_OFFSETS: u32 = (TER_OFFSET << 16) | TER_OFFSET;
const MERGE_WEIGHT: u32 = 3;
const EOS: u32 = 2;
const BAIL_OUT: u32 = 1;
const CONTR_CHAR_MASK: u16 = 0x1ff;
const CONTR_LENGTH_SHIFT: u16 = 9;

// CollationSettings option bits.
pub(super) const NUMERIC: u32 = 2;
pub(super) const SHIFTED: u32 = 4;
pub(super) const MAX_VARIABLE_SHIFT: u32 = 4;
pub(super) const UPPER_FIRST: u32 = 0x100;
pub(super) const CASE_FIRST: u32 = 0x200;
const CASE_FIRST_AND_UPPER_MASK: u32 = CASE_FIRST | UPPER_FIRST;
pub(super) const CASE_LEVEL: u32 = 0x400;
pub(super) const BACKWARD_SECONDARY: u32 = 0x800;
pub(super) const STRENGTH_SHIFT: u32 = 12;

const PRIMARY: u32 = 0;
const SECONDARY: u32 = 1;
const TERTIARY: u32 = 2;

/// A tailoring's fast-Latin table and the facts about its fixed settings.
#[derive(Debug, Clone, Copy)]
pub(super) struct Table {
    data: &'static [u16],
    max_variable: u8,
    digits_reordered: bool,
}

/// What `getOptions()` computed for a collator's settings.
#[derive(Debug, Clone)]
pub(super) struct Fast {
    /// The table past its header.
    body: &'static [u16],
    primaries: Box<[u16; LATIN_LIMIT]>,
    options: u32,
}

impl Table {
    /// The table of the tailoring `bundle/type` (`None` when its data has
    /// none or its reordering turns the fast path off).
    pub(super) fn of(bundle: &str, ty: &str) -> Option<Self> {
        let key = bundle.bytes().chain(*b"/").chain(ty.bytes());
        let i = FAST_LATIN
            .binary_search_by(|&(k, ..)| k.bytes().cmp(key.clone()))
            .ok()?;
        let (_, table, max_variable, digits_reordered) = FAST_LATIN[i];
        Some(Self {
            data: TABLES[usize::from(table?)],
            max_variable,
            digits_reordered,
        })
    }

    /// `CollationFastLatin::getOptions()` for the `CollationSettings`
    /// `options` (without the maxVariable bits, which are the
    /// tailoring's), or `None` where it returns -1.
    pub(super) fn options(self, options: u32) -> Option<Fast> {
        let table = self.data;
        let header = usize::from(table[0] & 0xff);
        let mini_var_top = if options & SHIFTED == 0 {
            MIN_LONG - 1
        } else {
            let i = 1 + usize::from(self.max_variable);
            if i >= header {
                return None;
            }
            u32::from(table[i])
        };
        let body = &table[header..];
        let mut primaries = Box::new([0u16; LATIN_LIMIT]);
        for (c, p) in primaries.iter_mut().enumerate() {
            let mut q = u32::from(body[c]);
            if q >= MIN_SHORT {
                q &= SHORT_PRIMARY_MASK;
            } else if q > mini_var_top {
                q &= LONG_PRIMARY_MASK;
            } else {
                q = 0;
            }
            // Masked to at most 16 bits above.
            *p = u16::try_from(q).unwrap_or(0);
        }
        if self.digits_reordered || options & NUMERIC != 0 {
            primaries[0x30..=0x39].fill(0);
        }
        let options = options | (u32::from(self.max_variable) << MAX_VARIABLE_SHIFT);
        Some(Fast {
            body,
            primaries,
            options: (mini_var_top << 16) | options,
        })
    }
}

fn lookup(table: &[u16], c: u16) -> u32 {
    if (PUNCT_START..PUNCT_LIMIT).contains(&c) {
        u32::from(table[usize::from(c - PUNCT_START) + LATIN_LIMIT])
    } else if c == 0xfffe {
        MERGE_WEIGHT
    } else if c == 0xffff {
        MAX_SHORT | COMMON_SEC | LOWER_CASE | COMMON_TER
    } else {
        BAIL_OUT
    }
}

fn next_pair(table: &[u16], ce: u32, s: &[u16], index: &mut usize) -> u32 {
    // A simple or special mini CE.
    if !(CONTRACTION..MIN_LONG).contains(&ce) {
        return ce;
    }
    let mut i = NUM_FAST_CHARS + (ce & INDEX_MASK) as usize;
    if ce >= EXPANSION {
        return (u32::from(table[i + 1]) << 16) | u32::from(table[i]);
    }
    if let Some(&c2) = s.get(*index) {
        // `None`: U+FFFE and U+FFFF, which no contraction suffix matches.
        let c2 = if c2 <= LATIN_MAX {
            Some(c2)
        } else if (PUNCT_START..PUNCT_LIMIT).contains(&c2) {
            // U+2000..U+203F → 0x180..0x1BF
            Some(c2 - (PUNCT_START - LATIN_MAX - 1))
        } else if c2 == 0xfffe || c2 == 0xffff {
            None
        } else {
            return BAIL_OUT;
        };
        if let Some(c2) = c2 {
            // The suffixes follow the default mapping in ascending order.
            let mut j = i;
            let mut head = table[j];
            loop {
                j += usize::from(head >> CONTR_LENGTH_SHIFT);
                head = table[j];
                let x = head & CONTR_CHAR_MASK;
                if x >= c2 {
                    if x == c2 {
                        i = j;
                        *index += 1;
                    }
                    break;
                }
            }
        }
    }
    let length = table[i] >> CONTR_LENGTH_SHIFT;
    if length == 1 {
        return BAIL_OUT;
    }
    let ce = u32::from(table[i + 1]);
    if length == 2 {
        ce
    } else {
        (u32::from(table[i + 2]) << 16) | ce
    }
}

fn get_primaries(variable_top: u32, pair: u32) -> u32 {
    let ce = pair & 0xffff;
    if ce >= MIN_SHORT {
        pair & TWO_SHORT_PRIMARIES_MASK
    } else if ce > variable_top {
        pair & TWO_LONG_PRIMARIES_MASK
    } else if ce >= MIN_LONG {
        0
    } else {
        pair
    }
}

fn get_secondaries_from_one_short_ce(ce: u32) -> u32 {
    let ce = ce & SECONDARY_MASK;
    if ce < MIN_SEC_HIGH {
        ce + SEC_OFFSET
    } else {
        ((ce + SEC_OFFSET) << 16) | COMMON_SEC_PLUS_OFFSET
    }
}

fn get_secondaries(variable_top: u32, pair: u32) -> u32 {
    if pair <= 0xffff {
        if pair >= MIN_SHORT {
            get_secondaries_from_one_short_ce(pair)
        } else if pair > variable_top {
            COMMON_SEC_PLUS_OFFSET
        } else if pair >= MIN_LONG {
            0
        } else {
            pair
        }
    } else {
        let ce = pair & 0xffff;
        if ce >= MIN_SHORT {
            (pair & TWO_SECONDARIES_MASK) + TWO_SEC_OFFSETS
        } else if ce > variable_top {
            TWO_COMMON_SEC_PLUS_OFFSET
        } else {
            0
        }
    }
}

fn get_cases(variable_top: u32, strength_is_primary: bool, pair: u32) -> u32 {
    if pair <= 0xffff {
        if pair >= MIN_SHORT {
            let mut p = pair & CASE_MASK;
            if !strength_is_primary && (pair & SECONDARY_MASK) >= MIN_SEC_HIGH {
                p |= LOWER_CASE << 16;
            }
            p
        } else if pair > variable_top {
            LOWER_CASE
        } else if pair >= MIN_LONG {
            0
        } else {
            pair
        }
    } else {
        let ce = pair & 0xffff;
        if ce >= MIN_SHORT {
            if strength_is_primary && (pair & (SHORT_PRIMARY_MASK << 16)) == 0 {
                pair & CASE_MASK
            } else {
                pair & TWO_CASES_MASK
            }
        } else if ce > variable_top {
            TWO_LOWER_CASES
        } else {
            0
        }
    }
}

fn get_tertiaries(variable_top: u32, with_case_bits: bool, pair: u32) -> u32 {
    if pair <= 0xffff {
        if pair >= MIN_SHORT {
            if with_case_bits {
                let mut p = (pair & CASE_AND_TERTIARY_MASK) + TER_OFFSET;
                if (pair & SECONDARY_MASK) >= MIN_SEC_HIGH {
                    p |= (LOWER_CASE | COMMON_TER_PLUS_OFFSET) << 16;
                }
                p
            } else {
                let mut p = (pair & TERTIARY_MASK) + TER_OFFSET;
                if (pair & SECONDARY_MASK) >= MIN_SEC_HIGH {
                    p |= COMMON_TER_PLUS_OFFSET << 16;
                }
                p
            }
        } else if pair > variable_top {
            let mut p = (pair & TERTIARY_MASK) + TER_OFFSET;
            if with_case_bits {
                p |= LOWER_CASE;
            }
            p
        } else if pair >= MIN_LONG {
            0
        } else {
            pair
        }
    } else {
        let ce = pair & 0xffff;
        if ce >= MIN_SHORT {
            let p = if with_case_bits {
                pair & (TWO_CASES_MASK | TWO_TERTIARIES_MASK)
            } else {
                pair & TWO_TERTIARIES_MASK
            };
            p + TWO_TER_OFFSETS
        } else if ce > variable_top {
            let mut p = (pair & TWO_TERTIARIES_MASK) + TWO_TER_OFFSETS;
            if with_case_bits {
                p |= TWO_LOWER_CASES;
            }
            p
        } else {
            0
        }
    }
}

fn get_quaternaries(variable_top: u32, pair: u32) -> u32 {
    if pair <= 0xffff {
        if pair >= MIN_SHORT {
            if (pair & SECONDARY_MASK) >= MIN_SEC_HIGH {
                TWO_SHORT_PRIMARIES_MASK
            } else {
                SHORT_PRIMARY_MASK
            }
        } else if pair > variable_top {
            SHORT_PRIMARY_MASK
        } else if pair >= MIN_LONG {
            pair & LONG_PRIMARY_MASK
        } else {
            pair
        }
    } else {
        let ce = pair & 0xffff;
        if ce > variable_top {
            TWO_SHORT_PRIMARIES_MASK
        } else {
            pair & TWO_LONG_PRIMARIES_MASK
        }
    }
}

/// The level being compared after the primaries.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Secondary,
    Case { strength_is_primary: bool },
    Tertiary { with_case_bits: bool },
    Quaternary,
}

impl Fast {
    /// Whether [`Self::compare`] finds different primary weights at once in
    /// texts that begin with `a` and with `b`.
    pub(super) fn begin_apart(&self, a: u16, b: u16) -> bool {
        let primary = |c: u16| self.primaries.get(usize::from(c)).copied().unwrap_or(0);
        let (a, b) = (primary(a), primary(b));
        a != 0 && b != 0 && a != b
    }

    /// `CollationFastLatin::compareUTF16()`: -1, 0 or 1, or `None` where
    /// it bails out (`BAIL_OUT_RESULT`).
    #[allow(clippy::too_many_lines)]
    pub(super) fn compare(&self, left: &[u16], right: &[u16]) -> Option<i32> {
        let table = self.body;
        let variable_top = self.options >> 16;
        let options = self.options & 0xffff;
        let strength = options >> STRENGTH_SHIFT;

        // The primaries.
        let primary = |s: &[u16], index: &mut usize| -> Option<u32> {
            loop {
                let Some(&c) = s.get(*index) else {
                    return Some(EOS);
                };
                *index += 1;
                let mut pair = if c <= LATIN_MAX {
                    let p = u32::from(self.primaries[usize::from(c)]);
                    if p != 0 {
                        return Some(p);
                    }
                    if (0x30..=0x39).contains(&c) && options & NUMERIC != 0 {
                        return None;
                    }
                    u32::from(table[usize::from(c)])
                } else if (PUNCT_START..PUNCT_LIMIT).contains(&c) {
                    u32::from(table[usize::from(c - PUNCT_START) + LATIN_LIMIT])
                } else {
                    lookup(table, c)
                };
                if pair >= MIN_SHORT {
                    return Some(pair & SHORT_PRIMARY_MASK);
                } else if pair > variable_top {
                    return Some(pair & LONG_PRIMARY_MASK);
                }
                pair = next_pair(table, pair, s, index);
                if pair == BAIL_OUT {
                    return None;
                }
                pair = get_primaries(variable_top, pair);
                if pair != 0 {
                    return Some(pair);
                }
            }
        };
        let (mut li, mut ri) = (0, 0);
        let (mut lp, mut rp) = (0u32, 0u32);
        loop {
            if lp == 0 {
                lp = primary(left, &mut li)?;
            }
            if rp == 0 {
                rp = primary(right, &mut ri)?;
            }
            if lp == rp {
                if lp == EOS {
                    break;
                }
                lp = 0;
                rp = 0;
                continue;
            }
            let (l, r) = (lp & 0xffff, rp & 0xffff);
            if l != r {
                return Some(if l < r { -1 } else { 1 });
            }
            if lp == EOS {
                break;
            }
            lp >>= 16;
            rp >>= 16;
        }

        if strength >= SECONDARY {
            if let Some(r) = self.level(Level::Secondary, left, right) {
                if options & BACKWARD_SECONDARY != 0 {
                    return None;
                }
                return Some(r);
            }
        }
        if options & CASE_LEVEL != 0 {
            let strength_is_primary = strength == PRIMARY;
            if let Some(r) = self.level(
                Level::Case {
                    strength_is_primary,
                },
                left,
                right,
            ) {
                return Some(if options & UPPER_FIRST == 0 { r } else { -r });
            }
        }
        if strength <= SECONDARY {
            return Some(0);
        }
        let with_case_bits = options & (CASE_LEVEL | CASE_FIRST) == CASE_FIRST;
        let upper_first =
            options & (CASE_LEVEL | CASE_FIRST_AND_UPPER_MASK) == CASE_FIRST_AND_UPPER_MASK;
        if let Some(r) = self.level_with(
            Level::Tertiary { with_case_bits },
            left,
            right,
            |mut l, mut r| {
                if upper_first {
                    if l > MERGE_WEIGHT {
                        l ^= CASE_MASK;
                    }
                    if r > MERGE_WEIGHT {
                        r ^= CASE_MASK;
                    }
                }
                if l < r {
                    -1
                } else {
                    1
                }
            },
        ) {
            return Some(r);
        }
        if strength <= TERTIARY {
            return Some(0);
        }
        Some(self.level(Level::Quaternary, left, right).unwrap_or(0))
    }

    /// The first difference at `level`, compared as unsigned weights.
    fn level(&self, level: Level, left: &[u16], right: &[u16]) -> Option<i32> {
        self.level_with(level, left, right, |l, r| if l < r { -1 } else { 1 })
    }

    /// The first difference at `level` (`None` when there is none), as
    /// `order` ranks the two differing weights.
    #[inline]
    fn level_with(
        &self,
        level: Level,
        left: &[u16],
        right: &[u16],
        order: impl Fn(u32, u32) -> i32,
    ) -> Option<i32> {
        let table = self.body;
        let variable_top = self.options >> 16;
        // The strings are known to be well-formed and fast-Latin here.
        let next = |s: &[u16], index: &mut usize| -> u32 {
            loop {
                let Some(&c) = s.get(*index) else {
                    return EOS;
                };
                *index += 1;
                let pair = if level == Level::Secondary {
                    let pair = if c <= LATIN_MAX {
                        u32::from(table[usize::from(c)])
                    } else if (PUNCT_START..PUNCT_LIMIT).contains(&c) {
                        u32::from(table[usize::from(c - PUNCT_START) + LATIN_LIMIT])
                    } else {
                        lookup(table, c)
                    };
                    if pair >= MIN_SHORT {
                        return get_secondaries_from_one_short_ce(pair);
                    } else if pair > variable_top {
                        return COMMON_SEC_PLUS_OFFSET;
                    }
                    get_secondaries(variable_top, next_pair(table, pair, s, index))
                } else {
                    let mut pair = if c <= LATIN_MAX {
                        u32::from(table[usize::from(c)])
                    } else {
                        lookup(table, c)
                    };
                    if pair < MIN_LONG {
                        pair = next_pair(table, pair, s, index);
                    }
                    match level {
                        Level::Case {
                            strength_is_primary,
                        } => get_cases(variable_top, strength_is_primary, pair),
                        Level::Tertiary { with_case_bits } => {
                            get_tertiaries(variable_top, with_case_bits, pair)
                        }
                        _ => get_quaternaries(variable_top, pair),
                    }
                };
                if pair != 0 {
                    return pair;
                }
            }
        };
        let (mut li, mut ri) = (0, 0);
        let (mut lp, mut rp) = (0u32, 0u32);
        loop {
            if lp == 0 {
                lp = next(left, &mut li);
            }
            if rp == 0 {
                rp = next(right, &mut ri);
            }
            if lp == rp {
                if lp == EOS {
                    return None;
                }
                lp = 0;
                rp = 0;
                continue;
            }
            let (l, r) = (lp & 0xffff, rp & 0xffff);
            if l != r {
                return Some(order(l, r));
            }
            if lp == EOS {
                return None;
            }
            lp >>= 16;
            rp >>= 16;
        }
    }
}
