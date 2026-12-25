// Derived from ICU 74.2 icu4c/source/common/rbbi.cpp (handleNext,
// getRuleStatus, getRuleStatusVec, the compiled-rules constructor),
// rbbidata.cpp and rbbidata.h (RBBIDataWrapper::init, the data layout),
// rbbi_cache.cpp (BreakCache::populateFollowing,
// DictionaryCache::populateDictionary) and ucptrie.cpp
// (ucptrie_openFromBinary, ucptrie_get).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1999-2016 International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (C) 1999-2014 International Business Machines Corporation and
//   others. All Rights Reserved.
//   © 2017 and later: Unicode, Inc. and others.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's rule-based break iterator engine in safe Rust: the forward state
//! machine of `RuleBasedBreakIterator` over ICU's compiled rules (the
//! `.brk` format, version 6), so that boundaries and rule statuses are
//! ICU's own.  The compiled rules of ICU 74.2's `brkitr` data are built in
//! (`data/`, copied out of `libicudata` by `tools/extract_icu_brkitr.py`);
//! compiled rules from `getBinaryRules()` load too.
//!
//! Text is UTF-8, decoded as ICU's UTF-8 `UText` decodes it (each
//! ill-formed sequence one U+FFFD), with boundaries at byte offsets.
//! Ranges with dictionary characters (Thai, Lao, Khmer, Myanmar, Han,
//! kana) need ICU's dictionary break engines, which are not ported:
//! [`Text::boundaries`] says so instead of breaking them.

use std::borrow::Cow;

pub mod brkiter;

use crate::error::UErrorCode;

/// `RBBIDataHeader::fMagic`.
const MAGIC: u32 = 0xB1A0;
/// `sizeof(RBBIDataHeader)`.
const HEADER_LEN: usize = 80;
/// `sizeof(RBBIStateTable)` before `fTableData`.
const TABLE_HEADER_LEN: usize = 20;
const ACCEPTING_UNCONDITIONAL: u16 = 1;
const RBBI_BOF_REQUIRED: u32 = 2;
const RBBI_8BITS_ROWS: u32 = 4;
const START_STATE: usize = 1;
const STOP_STATE: usize = 0;

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

fn usize_at(b: &[u8], o: usize) -> Option<usize> {
    usize::try_from(u32_at(b, o)?).ok()
}

/// A state table (`RBBIStateTable`).
#[derive(Debug, Clone, Copy)]
struct Table {
    /// Offset of the first row.
    rows: usize,
    num_states: usize,
    row_len: usize,
    dict_start: u16,
    lookahead_size: usize,
    flags: u32,
}

impl Table {
    fn parse(b: &[u8], off: usize, len: usize) -> Option<Self> {
        if len < TABLE_HEADER_LEN || off.checked_add(len)? > b.len() {
            return None;
        }
        let t = Self {
            rows: off + TABLE_HEADER_LEN,
            num_states: usize_at(b, off)?,
            row_len: usize_at(b, off + 4)?,
            dict_start: u16::try_from(u32_at(b, off + 8)?).unwrap_or(u16::MAX),
            lookahead_size: usize_at(b, off + 12)?,
            flags: u32_at(b, off + 16)?,
        };
        let need = t.num_states.checked_mul(t.row_len)?;
        (TABLE_HEADER_LEN + need <= len).then_some(t)
    }

    /// Field `k` of row `state` (0 accepting, 1 look-ahead, 2 tags,
    /// 3.. next state by category).
    fn field(&self, b: &[u8], state: usize, k: usize) -> u16 {
        if state >= self.num_states {
            return 0;
        }
        let row = self.rows + state * self.row_len;
        if self.flags & RBBI_8BITS_ROWS != 0 {
            b.get(row + k).map_or(0, |&v| u16::from(v))
        } else {
            u16_at(b, row + 2 * k).unwrap_or(0)
        }
    }
}

/// A serialized `UCPTrie` of type fast with 8- or 16-bit values.
#[derive(Debug, Clone, Copy)]
struct Trie {
    index: usize,
    index_len: usize,
    data: usize,
    data_len: usize,
    wide: bool,
    high_start: u32,
    small: bool,
}

const FAST_SHIFT: u32 = 6;
const FAST_DATA_MASK: u32 = (1 << FAST_SHIFT) - 1;
const SHIFT_3: u32 = 4;
const SHIFT_2: u32 = 5 + SHIFT_3;
const SHIFT_1: u32 = 5 + SHIFT_2;
const BMP_INDEX_LENGTH: u32 = 0x10000 >> FAST_SHIFT;
const OMITTED_BMP_INDEX_1_LENGTH: u32 = 0x10000 >> SHIFT_1;
const SMALL_INDEX_LENGTH: u32 = 0x1000 >> FAST_SHIFT;
const INDEX_2_MASK: u32 = (1 << (SHIFT_1 - SHIFT_2)) - 1;
const INDEX_3_MASK: u32 = (1 << (SHIFT_2 - SHIFT_3)) - 1;
const SMALL_DATA_MASK: u32 = (1 << SHIFT_3) - 1;
const SMALL_MAX: u32 = 0xFFF;
const ERROR_VALUE_NEG_DATA_OFFSET: usize = 1;
const HIGH_VALUE_NEG_DATA_OFFSET: usize = 2;

impl Trie {
    /// `ucptrie_openFromBinary(UCPTRIE_TYPE_FAST, UCPTRIE_VALUE_BITS_ANY, …)`.
    fn parse(b: &[u8], off: usize, len: usize) -> Option<Self> {
        if len < 16 || off.checked_add(len)? > b.len() || u32_at(b, off)? != 0x5472_6933 {
            return None;
        }
        let options = u32::from(u16_at(b, off + 4)?);
        let kind = (options >> 6) & 3;
        let width = options & 7;
        if kind > 1 || options & 0x38 != 0 || !(width == 0 || width == 2) {
            return None;
        }
        let index_len = usize::from(u16_at(b, off + 6)?);
        let data_len =
            usize::try_from(((options & 0xF000) << 4) | u32::from(u16_at(b, off + 8)?)).ok()?;
        let high_start = u32::from(u16_at(b, off + 14)?) << SHIFT_2;
        let wide = width == 0;
        let index = off + 16;
        let data = index + index_len * 2;
        let end = data + data_len * if wide { 2 } else { 1 };
        if end > off + len || data_len < HIGH_VALUE_NEG_DATA_OFFSET {
            return None;
        }
        Some(Self {
            index,
            index_len,
            data,
            data_len,
            wide,
            high_start,
            small: kind == 1,
        })
    }

    fn ix(&self, b: &[u8], i: u32) -> u32 {
        usize::try_from(i)
            .ok()
            .filter(|&i| i < self.index_len)
            .and_then(|i| u16_at(b, self.index + 2 * i))
            .map_or(0, u32::from)
    }

    /// `ucptrie_internalSmallIndex()`.
    fn small_index(&self, b: &[u8], c: u32) -> usize {
        let mut i1 = c >> SHIFT_1;
        i1 += if self.small {
            SMALL_INDEX_LENGTH
        } else {
            BMP_INDEX_LENGTH - OMITTED_BMP_INDEX_1_LENGTH
        };
        let mut i3_block = self.ix(b, self.ix(b, i1) + ((c >> SHIFT_2) & INDEX_2_MASK));
        let mut i3 = (c >> SHIFT_3) & INDEX_3_MASK;
        let data_block = if i3_block & 0x8000 == 0 {
            self.ix(b, i3_block + i3)
        } else {
            i3_block = (i3_block & 0x7FFF) + (i3 & !7) + (i3 >> 3);
            i3 &= 7;
            let hi = (self.ix(b, i3_block) << (2 + 2 * i3)) & 0x30000;
            hi | self.ix(b, i3_block + 1 + i3)
        };
        usize::try_from(data_block + (c & SMALL_DATA_MASK)).unwrap_or(0)
    }

    /// `ucptrie_get()`.
    fn get(&self, b: &[u8], c: u32) -> u16 {
        let fast_max = if self.small { SMALL_MAX } else { 0xFFFF };
        let i = if c <= 0x7F {
            c as usize
        } else if c <= fast_max {
            usize::try_from(self.ix(b, c >> FAST_SHIFT) + (c & FAST_DATA_MASK)).unwrap_or(0)
        } else if c <= 0x10_FFFF {
            if c >= self.high_start {
                self.data_len - HIGH_VALUE_NEG_DATA_OFFSET
            } else {
                self.small_index(b, c)
            }
        } else {
            self.data_len - ERROR_VALUE_NEG_DATA_OFFSET
        };
        if i >= self.data_len {
            return 0;
        }
        if self.wide {
            u16_at(b, self.data + 2 * i).unwrap_or(0)
        } else {
            b.get(self.data + i).map_or(0, |&v| u16::from(v))
        }
    }
}

/// Compiled break rules (`RBBIDataWrapper`).
#[derive(Debug, Clone)]
pub struct Rules {
    bytes: Cow<'static, [u8]>,
    cat_count: u16,
    forward: Table,
    trie: Trie,
    rule_source: (usize, usize),
    status: (usize, usize),
}

impl Rules {
    /// Load compiled rules: `RBBIDataHeader` first, as `getBinaryRules()`
    /// returns them.  `U_ILLEGAL_ARGUMENT_ERROR` for data shorter than the
    /// header or than its `fLength`, `U_INVALID_FORMAT_ERROR` for a bad
    /// magic number, format version or tables, as ICU's constructor and
    /// `RBBIDataWrapper::init()` have it.
    pub fn from_binary(bytes: Cow<'static, [u8]>) -> Result<Self, UErrorCode> {
        let b = &*bytes;
        if b.len() < HEADER_LEN {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let length = usize_at(b, 8).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        if length > b.len() {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let bad = UErrorCode::INVALID_FORMAT_ERROR;
        // isDataVersionAcceptable(): format version 6.
        if u32_at(b, 0) != Some(MAGIC) || b.get(4) != Some(&6) {
            return Err(bad);
        }
        let field = |k: usize| usize_at(b, 16 + 4 * k).ok_or(bad);
        let cat_count = u16::try_from(u32_at(b, 12).ok_or(bad)?).map_err(|_| bad)?;
        let (ft, ft_len) = (field(0)?, field(1)?);
        let forward = Table::parse(b, ft, ft_len).ok_or(bad)?;
        let trie = Trie::parse(b, field(4)?, field(5)?).ok_or(bad)?;
        let rule_source = (field(6)?, field(7)?);
        let status = (field(8)?, field(9)?);
        if rule_source
            .0
            .checked_add(rule_source.1)
            .is_none_or(|e| e > b.len())
            || status.0.checked_add(status.1).is_none_or(|e| e > b.len())
        {
            return Err(bad);
        }
        Ok(Self {
            bytes,
            cat_count,
            forward,
            trie,
            rule_source,
            status,
        })
    }

    /// The built-in rules of an ICU 74.2 `brkitr` rule file (`word`,
    /// `line_loose_cj`, …).
    #[must_use]
    pub fn builtin(name: &str) -> Option<Self> {
        let file: &'static [u8] = match name {
            "char" => include_bytes!("data/char.brk"),
            "word" => include_bytes!("data/word.brk"),
            "word_POSIX" => include_bytes!("data/word_POSIX.brk"),
            "word_fi_sv" => include_bytes!("data/word_fi_sv.brk"),
            "line" => include_bytes!("data/line.brk"),
            "line_cj" => include_bytes!("data/line_cj.brk"),
            "line_loose" => include_bytes!("data/line_loose.brk"),
            "line_loose_cj" => include_bytes!("data/line_loose_cj.brk"),
            "line_loose_phrase_cj" => include_bytes!("data/line_loose_phrase_cj.brk"),
            "line_normal" => include_bytes!("data/line_normal.brk"),
            "line_normal_cj" => include_bytes!("data/line_normal_cj.brk"),
            "line_normal_phrase_cj" => include_bytes!("data/line_normal_phrase_cj.brk"),
            "line_phrase_cj" => include_bytes!("data/line_phrase_cj.brk"),
            "sent" => include_bytes!("data/sent.brk"),
            "sent_el" => include_bytes!("data/sent_el.brk"),
            "title" => include_bytes!("data/title.brk"),
            _ => return None,
        };
        // The ICU data header (`MappedData`) comes first.
        let header = usize::from(u16_at(file, 0)?);
        Self::from_binary(Cow::Borrowed(file.get(header..)?)).ok()
    }

    /// `getBinaryRules()`: the compiled rules, `fLength` bytes.
    #[must_use]
    pub fn binary(&self) -> &[u8] {
        let len = usize_at(&self.bytes, 8).unwrap_or(0);
        self.bytes.get(..len).unwrap_or(&self.bytes)
    }

    /// The rule source stored in the rules (UTF-8, as ICU stores it).
    #[must_use]
    pub fn source(&self) -> &[u8] {
        let (o, l) = self.rule_source;
        self.bytes.get(o..o + l).unwrap_or(&[])
    }

    fn category(&self, c: u32) -> u16 {
        self.trie.get(&self.bytes, c)
    }

    /// The status values at a `fRuleStatusIndex`.
    fn statuses(&self, idx: usize) -> Vec<i32> {
        let (o, l) = self.status;
        let at = |k: usize| -> Option<i32> {
            let off = k.checked_mul(4)?;
            if off + 4 > l {
                return None;
            }
            u32_at(&self.bytes, o + off).map(u32::cast_signed)
        };
        let n = at(idx).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        (1..=n).filter_map(|k| at(idx + k)).collect()
    }

    /// `getRuleStatus()`: the largest (last) status value of an index.
    #[must_use]
    pub fn status(&self, idx: usize) -> i32 {
        self.statuses(idx).last().copied().unwrap_or(0)
    }

    /// `getRuleStatusVec()`.
    #[must_use]
    pub fn status_vec(&self, idx: usize) -> Vec<i32> {
        self.statuses(idx)
    }

    /// `handleNext()` from code point `from` of `cps`: the next boundary
    /// (a code point index), its rule status index, and how many
    /// dictionary characters the match read.  `None` at the end.
    fn handle_next(
        &self,
        cps: &[u32],
        from: usize,
        lookahead: &mut [usize],
    ) -> Option<(usize, usize, usize)> {
        const SENTINEL: u32 = u32::MAX;
        #[derive(PartialEq)]
        enum Mode {
            Start,
            Run,
            End,
        }
        let b = &*self.bytes;
        let t = &self.forward;
        let n = cps.len();
        if from >= n {
            return None;
        }
        lookahead.fill(usize::MAX);
        let mut status_idx = 0;
        let mut dict_count = 0;
        let mut result = from;
        let mut pos = from + 1;
        let mut c = cps[from];
        let mut state = START_STATE;
        let mut mode = Mode::Run;
        let mut category: u16 = 0;
        if t.flags & RBBI_BOF_REQUIRED != 0 {
            category = 2;
            mode = Mode::Start;
        }
        loop {
            if c == SENTINEL {
                if mode == Mode::End {
                    break;
                }
                mode = Mode::End;
                category = 1;
            }
            if mode == Mode::Run {
                category = self.category(c);
                dict_count += usize::from(category >= t.dict_start);
            }
            if category >= self.cat_count {
                category = 0;
            }
            state = usize::from(t.field(b, state, 3 + usize::from(category)));
            let accepting = t.field(b, state, 0);
            if accepting == ACCEPTING_UNCONDITIONAL {
                if mode != Mode::Start {
                    result = pos;
                }
                status_idx = usize::from(t.field(b, state, 2));
            } else if accepting > ACCEPTING_UNCONDITIONAL {
                let la = lookahead
                    .get(usize::from(accepting))
                    .copied()
                    .unwrap_or(usize::MAX);
                if la != usize::MAX {
                    return Some((la, usize::from(t.field(b, state, 2)), dict_count));
                }
            }
            let rule = t.field(b, state, 1);
            if rule > ACCEPTING_UNCONDITIONAL {
                if let Some(slot) = lookahead.get_mut(usize::from(rule)) {
                    *slot = pos;
                }
            }
            if state == STOP_STATE {
                break;
            }
            if mode == Mode::Run {
                if pos < n {
                    c = cps[pos];
                    pos += 1;
                } else {
                    c = SENTINEL;
                }
            } else if mode == Mode::Start {
                mode = Mode::Run;
            }
        }
        if result == from {
            result = from + 1;
            status_idx = 0;
        }
        Some((result, status_idx, dict_count))
    }
}

/// UTF-8 text decoded for the state machine.
#[derive(Debug, Clone, Default)]
pub struct Text {
    /// Byte offset of each code point.
    starts: Vec<usize>,
    cps: Vec<u32>,
    len: usize,
}

impl Text {
    /// Decode UTF-8 as ICU's UTF-8 `UText` does: each maximal ill-formed
    /// subpart is one U+FFFD.
    #[must_use]
    pub fn new(s: &[u8]) -> Self {
        let mut starts = Vec::with_capacity(s.len());
        let mut cps = Vec::with_capacity(s.len());
        let mut off = 0;
        for chunk in s.utf8_chunks() {
            for (i, ch) in chunk.valid().char_indices() {
                starts.push(off + i);
                cps.push(u32::from(ch));
            }
            off += chunk.valid().len();
            if !chunk.invalid().is_empty() {
                starts.push(off);
                cps.push(0xFFFD);
                off += chunk.invalid().len();
            }
        }
        Self {
            starts,
            cps,
            len: s.len(),
        }
    }

    fn native(&self, i: usize) -> usize {
        self.starts.get(i).copied().unwrap_or(self.len)
    }

    /// `utext_setNativeIndex()`: the start of the code point holding byte
    /// offset `i` (clamped to the text).
    #[must_use]
    pub fn cp_start(&self, i: usize) -> usize {
        if i >= self.len {
            return self.len;
        }
        let k = self.starts.partition_point(|&s| s <= i);
        self.starts.get(k.wrapping_sub(1)).copied().unwrap_or(0)
    }

    /// The text's length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the text is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The boundaries (byte offsets, 0 first) and the rule status index of
    /// each, as forward iteration from the start finds them; `None` if a
    /// range needs a dictionary break engine.
    #[must_use]
    pub fn boundaries(&self, rules: &Rules) -> Option<(Vec<usize>, Vec<usize>)> {
        let mut bounds = vec![0];
        let mut statuses = vec![0];
        let mut lookahead = vec![usize::MAX; rules.forward.lookahead_size.max(1)];
        let mut pos = 0;
        while let Some((next, st, dict)) = rules.handle_next(&self.cps, pos, &mut lookahead) {
            // populateDictionary() leaves ranges of one code unit alone.
            if dict > 0 && self.native(next) - self.native(pos) > 1 {
                return None;
            }
            bounds.push(self.native(next));
            statuses.push(st);
            pos = next;
        }
        Some((bounds, statuses))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn breaks(rules: &str, s: &str) -> Vec<(usize, i32)> {
        let r = Rules::builtin(rules).unwrap();
        let (b, st) = Text::new(s.as_bytes()).boundaries(&r).unwrap();
        b.into_iter()
            .zip(st.into_iter().map(|i| r.status(i)))
            .collect()
    }

    /// Boundaries and statuses as `/usr/bin/php8.5` (ICU 74.2) gives them.
    #[test]
    fn rules_match_icu74() {
        assert_eq!(
            breaks("word", "Hello, world 42 ab:cd a_ __"),
            [
                (0, 0),
                (5, 200),
                (6, 0),
                (7, 0),
                (12, 200),
                (13, 0),
                (15, 100),
                (16, 0),
                (18, 200),
                (19, 0),
                (21, 200),
                (22, 0),
                (24, 200),
                (25, 0),
                (27, 200)
            ]
        );
        assert_eq!(breaks("word_fi_sv", "ab:cd"), [(0, 0), (5, 200)]);
        assert_eq!(
            breaks("line", "ab cd\nef"),
            [(0, 0), (3, 0), (6, 100), (8, 0)]
        );
        assert_eq!(
            breaks("sent", "One. Two?\nThree"),
            [(0, 0), (5, 0), (10, 0), (15, 100)]
        );
        assert_eq!(breaks("char", "ae\u{301}"), [(0, 0), (1, 0), (4, 0)]);
        // Dictionary text needs a break engine.
        let r = Rules::builtin("word").unwrap();
        assert!(Text::new("日本語".as_bytes()).boundaries(&r).is_none());
        assert!(Text::new("abc".as_bytes()).boundaries(&r).is_some());
    }

    #[test]
    fn binary_rules_round_trip() {
        let r = Rules::builtin("word").unwrap();
        assert_eq!(r.binary().len(), 22544);
        assert!(String::from_utf8_lossy(r.source()).contains("$ALetterPlus"));
        let again = Rules::from_binary(Cow::Owned(r.binary().to_vec())).unwrap();
        assert_eq!(again.binary(), r.binary());
        assert_eq!(
            Rules::from_binary(Cow::Borrowed(b"short")).unwrap_err(),
            UErrorCode::ILLEGAL_ARGUMENT_ERROR
        );
        let mut bad = r.binary().to_vec();
        bad[0] = 0;
        assert_eq!(
            Rules::from_binary(Cow::Owned(bad)).unwrap_err(),
            UErrorCode::INVALID_FORMAT_ERROR
        );
    }

    #[test]
    fn utext_offsets() {
        let t = Text::new(b"a\xC3\xA9\xE2\x82x");
        assert_eq!(t.cps, [0x61, 0xE9, 0xFFFD, 0x78]);
        assert_eq!(t.cp_start(2), 1);
        assert_eq!(t.cp_start(4), 3);
        assert_eq!(t.cp_start(9), 6);
    }
}
