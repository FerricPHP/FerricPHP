// Derived from ICU 74.2 icu4c/source/common/bytestrie.cpp,
// unicode/bytestrie.h, ucharstrie.cpp and unicode/ucharstrie.h.
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 2010-2011, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (C) 2010-2012, International Business Machines Corporation
//   and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's string tries, read only: `BytesTrie` and `UCharsTrie` as the
//! dictionary matchers walk them (`first`, `next`, `getValue`), and the
//! saved states (`getState64`, `resetToState64`) likely subtags use.

/// `UStringTrieResult`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrieResult {
    NoMatch = 0,
    NoValue = 1,
    FinalValue = 2,
    IntermediateValue = 3,
}

impl TrieResult {
    /// `USTRINGTRIE_HAS_VALUE`.
    pub fn has_value(self) -> bool {
        self as i32 >= Self::FinalValue as i32
    }

    /// `USTRINGTRIE_HAS_NEXT`.
    pub fn has_next(self) -> bool {
        self as i32 & 1 != 0
    }

    /// `USTRINGTRIE_MATCHES`.
    pub fn matches(self) -> bool {
        self != Self::NoMatch
    }

    fn value_result(is_final: bool) -> Self {
        if is_final {
            Self::FinalValue
        } else {
            Self::IntermediateValue
        }
    }
}

/// A `BytesTrie` over serialized trie bytes.
#[derive(Debug, Clone)]
pub struct BytesTrie<'a> {
    bytes: &'a [u8],
    /// `pos_`, `None` after a mismatch.
    pos: Option<usize>,
    remaining_match_length: i32,
}

mod bt {
    pub const MAX_BRANCH_LINEAR_SUB_NODE_LENGTH: i32 = 5;
    pub const MIN_LINEAR_MATCH: i32 = 0x10;
    pub const MAX_LINEAR_MATCH_LENGTH: i32 = 0x10;
    pub const MIN_VALUE_LEAD: i32 = MIN_LINEAR_MATCH + MAX_LINEAR_MATCH_LENGTH;
    pub const VALUE_IS_FINAL: i32 = 1;
    pub const MIN_ONE_BYTE_VALUE_LEAD: i32 = MIN_VALUE_LEAD / 2;
    pub const MAX_ONE_BYTE_VALUE: i32 = 0x40;
    pub const MIN_TWO_BYTE_VALUE_LEAD: i32 = MIN_ONE_BYTE_VALUE_LEAD + MAX_ONE_BYTE_VALUE + 1;
    pub const MAX_TWO_BYTE_VALUE: i32 = 0x1aff;
    pub const MIN_THREE_BYTE_VALUE_LEAD: i32 =
        MIN_TWO_BYTE_VALUE_LEAD + (MAX_TWO_BYTE_VALUE >> 8) + 1;
    pub const FOUR_BYTE_VALUE_LEAD: i32 = 0x7e;
    pub const MAX_ONE_BYTE_DELTA: i32 = 0xbf;
    pub const MIN_TWO_BYTE_DELTA_LEAD: i32 = MAX_ONE_BYTE_DELTA + 1;
    pub const MIN_THREE_BYTE_DELTA_LEAD: i32 = 0xf0;
    pub const FOUR_BYTE_DELTA_LEAD: i32 = 0xfe;
}

impl<'a> BytesTrie<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            pos: Some(0),
            remaining_match_length: -1,
        }
    }

    fn at(&self, pos: usize) -> i32 {
        self.bytes.get(pos).map_or(0, |&b| i32::from(b))
    }

    fn stop(&mut self) {
        self.pos = None;
    }

    fn read_value(&self, pos: usize, lead_byte: i32) -> i32 {
        use bt::{
            FOUR_BYTE_VALUE_LEAD, MIN_ONE_BYTE_VALUE_LEAD, MIN_THREE_BYTE_VALUE_LEAD,
            MIN_TWO_BYTE_VALUE_LEAD,
        };
        let b = |k: usize| self.at(pos + k);
        if lead_byte < MIN_TWO_BYTE_VALUE_LEAD {
            lead_byte - MIN_ONE_BYTE_VALUE_LEAD
        } else if lead_byte < MIN_THREE_BYTE_VALUE_LEAD {
            ((lead_byte - MIN_TWO_BYTE_VALUE_LEAD) << 8) | b(0)
        } else if lead_byte < FOUR_BYTE_VALUE_LEAD {
            ((lead_byte - MIN_THREE_BYTE_VALUE_LEAD) << 16) | (b(0) << 8) | b(1)
        } else if lead_byte == FOUR_BYTE_VALUE_LEAD {
            (b(0) << 16) | (b(1) << 8) | b(2)
        } else {
            (b(0) << 24) | (b(1) << 16) | (b(2) << 8) | b(3)
        }
    }

    fn skip_value_lead(pos: usize, lead_byte: i32) -> usize {
        use bt::{FOUR_BYTE_VALUE_LEAD, MIN_THREE_BYTE_VALUE_LEAD, MIN_TWO_BYTE_VALUE_LEAD};
        if lead_byte >= (MIN_TWO_BYTE_VALUE_LEAD << 1) {
            if lead_byte < (MIN_THREE_BYTE_VALUE_LEAD << 1) {
                return pos + 1;
            } else if lead_byte < (FOUR_BYTE_VALUE_LEAD << 1) {
                return pos + 2;
            }
            return pos + 3 + usize::from((lead_byte >> 1) & 1 != 0);
        }
        pos
    }

    fn skip_value(&self, pos: usize) -> usize {
        Self::skip_value_lead(pos + 1, self.at(pos))
    }

    fn jump_by_delta(&self, mut pos: usize) -> usize {
        use bt::{FOUR_BYTE_DELTA_LEAD, MIN_THREE_BYTE_DELTA_LEAD, MIN_TWO_BYTE_DELTA_LEAD};
        let mut delta = self.at(pos);
        pos += 1;
        if delta < MIN_TWO_BYTE_DELTA_LEAD {
            // nothing to do
        } else if delta < MIN_THREE_BYTE_DELTA_LEAD {
            delta = ((delta - MIN_TWO_BYTE_DELTA_LEAD) << 8) | self.at(pos);
            pos += 1;
        } else if delta < FOUR_BYTE_DELTA_LEAD {
            delta = ((delta - MIN_THREE_BYTE_DELTA_LEAD) << 16)
                | (self.at(pos) << 8)
                | self.at(pos + 1);
            pos += 2;
        } else if delta == FOUR_BYTE_DELTA_LEAD {
            delta = (self.at(pos) << 16) | (self.at(pos + 1) << 8) | self.at(pos + 2);
            pos += 3;
        } else {
            delta = (self.at(pos) << 24)
                | (self.at(pos + 1) << 16)
                | (self.at(pos + 2) << 8)
                | self.at(pos + 3);
            pos += 4;
        }
        pos + usize::try_from(delta).unwrap_or(0)
    }

    fn skip_delta(&self, pos: usize) -> usize {
        use bt::{FOUR_BYTE_DELTA_LEAD, MIN_THREE_BYTE_DELTA_LEAD, MIN_TWO_BYTE_DELTA_LEAD};
        let delta = self.at(pos);
        let pos = pos + 1;
        if delta >= MIN_TWO_BYTE_DELTA_LEAD {
            if delta < MIN_THREE_BYTE_DELTA_LEAD {
                return pos + 1;
            } else if delta < FOUR_BYTE_DELTA_LEAD {
                return pos + 2;
            }
            return pos + 3 + usize::from(delta & 1 != 0);
        }
        pos
    }

    fn node_result(&self, pos: usize) -> TrieResult {
        let node = self.at(pos);
        if node >= bt::MIN_VALUE_LEAD {
            TrieResult::value_result(node & bt::VALUE_IS_FINAL != 0)
        } else {
            TrieResult::NoValue
        }
    }

    fn branch_next(&mut self, mut pos: usize, mut length: i32, in_byte: i32) -> TrieResult {
        use bt::{
            FOUR_BYTE_VALUE_LEAD, MIN_ONE_BYTE_VALUE_LEAD, MIN_THREE_BYTE_VALUE_LEAD,
            MIN_TWO_BYTE_VALUE_LEAD,
        };
        if length == 0 {
            length = self.at(pos);
            pos += 1;
        }
        length += 1;
        while length > bt::MAX_BRANCH_LINEAR_SUB_NODE_LENGTH {
            let b = self.at(pos);
            pos += 1;
            if in_byte < b {
                length >>= 1;
                pos = self.jump_by_delta(pos);
            } else {
                length -= length >> 1;
                pos = self.skip_delta(pos);
            }
        }
        loop {
            let b = self.at(pos);
            pos += 1;
            if in_byte == b {
                let mut node = self.at(pos);
                let result = if node & bt::VALUE_IS_FINAL != 0 {
                    TrieResult::FinalValue
                } else {
                    pos += 1;
                    node >>= 1;
                    let delta;
                    if node < MIN_TWO_BYTE_VALUE_LEAD {
                        delta = node - MIN_ONE_BYTE_VALUE_LEAD;
                    } else if node < MIN_THREE_BYTE_VALUE_LEAD {
                        delta = ((node - MIN_TWO_BYTE_VALUE_LEAD) << 8) | self.at(pos);
                        pos += 1;
                    } else if node < FOUR_BYTE_VALUE_LEAD {
                        delta = ((node - MIN_THREE_BYTE_VALUE_LEAD) << 16)
                            | (self.at(pos) << 8)
                            | self.at(pos + 1);
                        pos += 2;
                    } else if node == FOUR_BYTE_VALUE_LEAD {
                        delta = (self.at(pos) << 16) | (self.at(pos + 1) << 8) | self.at(pos + 2);
                        pos += 3;
                    } else {
                        delta = (self.at(pos) << 24)
                            | (self.at(pos + 1) << 16)
                            | (self.at(pos + 2) << 8)
                            | self.at(pos + 3);
                        pos += 4;
                    }
                    pos += usize::try_from(delta).unwrap_or(0);
                    self.node_result(pos)
                };
                self.pos = Some(pos);
                return result;
            }
            length -= 1;
            pos = self.skip_value(pos);
            if length <= 1 {
                break;
            }
        }
        let b = self.at(pos);
        pos += 1;
        if in_byte == b {
            self.pos = Some(pos);
            self.node_result(pos)
        } else {
            self.stop();
            TrieResult::NoMatch
        }
    }

    fn next_impl(&mut self, mut pos: usize, in_byte: i32) -> TrieResult {
        loop {
            let node = self.at(pos);
            pos += 1;
            if node < bt::MIN_LINEAR_MATCH {
                return self.branch_next(pos, node, in_byte);
            } else if node < bt::MIN_VALUE_LEAD {
                let length = node - bt::MIN_LINEAR_MATCH;
                let b = self.at(pos);
                pos += 1;
                if in_byte == b {
                    self.remaining_match_length = length - 1;
                    self.pos = Some(pos);
                    return if length - 1 < 0 {
                        self.node_result(pos)
                    } else {
                        TrieResult::NoValue
                    };
                }
                break;
            } else if node & bt::VALUE_IS_FINAL != 0 {
                break;
            }
            pos = Self::skip_value_lead(pos, node);
        }
        self.stop();
        TrieResult::NoMatch
    }

    /// `first(inByte)`.
    pub fn first(&mut self, mut in_byte: i32) -> TrieResult {
        self.remaining_match_length = -1;
        if in_byte < 0 {
            in_byte += 0x100;
        }
        self.next_impl(0, in_byte)
    }

    /// `next(inByte)`.
    pub fn next(&mut self, mut in_byte: i32) -> TrieResult {
        let Some(mut pos) = self.pos else {
            return TrieResult::NoMatch;
        };
        if in_byte < 0 {
            in_byte += 0x100;
        }
        let length = self.remaining_match_length;
        if length >= 0 {
            let b = self.at(pos);
            pos += 1;
            if in_byte == b {
                self.remaining_match_length = length - 1;
                self.pos = Some(pos);
                return if length - 1 < 0 {
                    self.node_result(pos)
                } else {
                    TrieResult::NoValue
                };
            }
            self.stop();
            return TrieResult::NoMatch;
        }
        self.next_impl(pos, in_byte)
    }

    /// `getValue()`, after a result with a value.
    pub fn value(&self) -> i32 {
        let pos = self.pos.unwrap_or(0);
        self.read_value(pos + 1, self.at(pos) >> 1)
    }

    /// `getState64()`.
    pub fn state(&self) -> TrieState {
        TrieState {
            pos: self.pos,
            remaining_match_length: self.remaining_match_length,
        }
    }

    /// `resetToState64(state)`.
    pub fn reset_to_state(&mut self, state: TrieState) -> &mut Self {
        self.pos = state.pos;
        self.remaining_match_length = state.remaining_match_length;
        self
    }

    /// `reset()`.
    pub fn reset(&mut self) -> &mut Self {
        self.pos = Some(0);
        self.remaining_match_length = -1;
        self
    }
}

/// A saved `BytesTrie` position (`getState64()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrieState {
    pos: Option<usize>,
    remaining_match_length: i32,
}

/// A `UCharsTrie` over serialized trie units.
#[derive(Debug, Clone)]
pub struct UCharsTrie<'a> {
    units: &'a [u16],
    pos: Option<usize>,
    remaining_match_length: i32,
}

mod ut {
    pub const MAX_BRANCH_LINEAR_SUB_NODE_LENGTH: i32 = 5;
    pub const MIN_LINEAR_MATCH: i32 = 0x30;
    pub const MAX_LINEAR_MATCH_LENGTH: i32 = 0x10;
    pub const MIN_VALUE_LEAD: i32 = MIN_LINEAR_MATCH + MAX_LINEAR_MATCH_LENGTH;
    pub const NODE_TYPE_MASK: i32 = MIN_VALUE_LEAD - 1;
    pub const VALUE_IS_FINAL: i32 = 0x8000;
    pub const MAX_ONE_UNIT_VALUE: i32 = 0x3fff;
    pub const MIN_TWO_UNIT_VALUE_LEAD: i32 = MAX_ONE_UNIT_VALUE + 1;
    pub const THREE_UNIT_VALUE_LEAD: i32 = 0x7fff;
    pub const MAX_ONE_UNIT_NODE_VALUE: i32 = 0xff;
    pub const MIN_TWO_UNIT_NODE_VALUE_LEAD: i32 =
        MIN_VALUE_LEAD + ((MAX_ONE_UNIT_NODE_VALUE + 1) << 6);
    pub const THREE_UNIT_NODE_VALUE_LEAD: i32 = 0x7fc0;
    pub const MAX_ONE_UNIT_DELTA: i32 = 0xfbff;
    pub const MIN_TWO_UNIT_DELTA_LEAD: i32 = MAX_ONE_UNIT_DELTA + 1;
    pub const THREE_UNIT_DELTA_LEAD: i32 = 0xffff;
}

impl<'a> UCharsTrie<'a> {
    pub fn new(units: &'a [u16]) -> Self {
        Self {
            units,
            pos: Some(0),
            remaining_match_length: -1,
        }
    }

    fn at(&self, pos: usize) -> i32 {
        self.units.get(pos).map_or(0, |&u| i32::from(u))
    }

    fn stop(&mut self) {
        self.pos = None;
    }

    fn read_value(&self, pos: usize, lead_unit: i32) -> i32 {
        if lead_unit < ut::MIN_TWO_UNIT_VALUE_LEAD {
            lead_unit
        } else if lead_unit < ut::THREE_UNIT_VALUE_LEAD {
            ((lead_unit - ut::MIN_TWO_UNIT_VALUE_LEAD) << 16) | self.at(pos)
        } else {
            (self.at(pos) << 16) | self.at(pos + 1)
        }
    }

    fn skip_value_lead(pos: usize, lead_unit: i32) -> usize {
        if lead_unit >= ut::MIN_TWO_UNIT_VALUE_LEAD {
            if lead_unit < ut::THREE_UNIT_VALUE_LEAD {
                return pos + 1;
            }
            return pos + 2;
        }
        pos
    }

    fn skip_value(&self, pos: usize) -> usize {
        Self::skip_value_lead(pos + 1, self.at(pos) & 0x7fff)
    }

    fn read_node_value(&self, pos: usize, lead_unit: i32) -> i32 {
        if lead_unit < ut::MIN_TWO_UNIT_NODE_VALUE_LEAD {
            (lead_unit >> 6) - 1
        } else if lead_unit < ut::THREE_UNIT_NODE_VALUE_LEAD {
            (((lead_unit & 0x7fc0) - ut::MIN_TWO_UNIT_NODE_VALUE_LEAD) << 10) | self.at(pos)
        } else {
            (self.at(pos) << 16) | self.at(pos + 1)
        }
    }

    fn skip_node_value(pos: usize, lead_unit: i32) -> usize {
        if lead_unit >= ut::MIN_TWO_UNIT_NODE_VALUE_LEAD {
            if lead_unit < ut::THREE_UNIT_NODE_VALUE_LEAD {
                return pos + 1;
            }
            return pos + 2;
        }
        pos
    }

    fn jump_by_delta(&self, mut pos: usize) -> usize {
        let mut delta = self.at(pos);
        pos += 1;
        if delta >= ut::MIN_TWO_UNIT_DELTA_LEAD {
            if delta == ut::THREE_UNIT_DELTA_LEAD {
                delta = (self.at(pos) << 16) | self.at(pos + 1);
                pos += 2;
            } else {
                delta = ((delta - ut::MIN_TWO_UNIT_DELTA_LEAD) << 16) | self.at(pos);
                pos += 1;
            }
        }
        pos + usize::try_from(delta).unwrap_or(0)
    }

    fn skip_delta(&self, pos: usize) -> usize {
        let delta = self.at(pos);
        let pos = pos + 1;
        if delta >= ut::MIN_TWO_UNIT_DELTA_LEAD {
            if delta == ut::THREE_UNIT_DELTA_LEAD {
                return pos + 2;
            }
            return pos + 1;
        }
        pos
    }

    fn node_result(&self, pos: usize) -> TrieResult {
        let node = self.at(pos);
        if node >= ut::MIN_VALUE_LEAD {
            TrieResult::value_result(node & ut::VALUE_IS_FINAL != 0)
        } else {
            TrieResult::NoValue
        }
    }

    fn branch_next(&mut self, mut pos: usize, mut length: i32, uchar: i32) -> TrieResult {
        if length == 0 {
            length = self.at(pos);
            pos += 1;
        }
        length += 1;
        while length > ut::MAX_BRANCH_LINEAR_SUB_NODE_LENGTH {
            let u = self.at(pos);
            pos += 1;
            if uchar < u {
                length >>= 1;
                pos = self.jump_by_delta(pos);
            } else {
                length -= length >> 1;
                pos = self.skip_delta(pos);
            }
        }
        loop {
            let u = self.at(pos);
            pos += 1;
            if uchar == u {
                let node = self.at(pos);
                let result = if node & ut::VALUE_IS_FINAL != 0 {
                    TrieResult::FinalValue
                } else {
                    pos += 1;
                    let delta;
                    if node < ut::MIN_TWO_UNIT_VALUE_LEAD {
                        delta = node;
                    } else if node < ut::THREE_UNIT_VALUE_LEAD {
                        delta = ((node - ut::MIN_TWO_UNIT_VALUE_LEAD) << 16) | self.at(pos);
                        pos += 1;
                    } else {
                        delta = (self.at(pos) << 16) | self.at(pos + 1);
                        pos += 2;
                    }
                    pos += usize::try_from(delta).unwrap_or(0);
                    self.node_result(pos)
                };
                self.pos = Some(pos);
                return result;
            }
            length -= 1;
            pos = self.skip_value(pos);
            if length <= 1 {
                break;
            }
        }
        let u = self.at(pos);
        pos += 1;
        if uchar == u {
            self.pos = Some(pos);
            self.node_result(pos)
        } else {
            self.stop();
            TrieResult::NoMatch
        }
    }

    fn next_impl(&mut self, mut pos: usize, uchar: i32) -> TrieResult {
        let mut node = self.at(pos);
        pos += 1;
        loop {
            if node < ut::MIN_LINEAR_MATCH {
                return self.branch_next(pos, node, uchar);
            } else if node < ut::MIN_VALUE_LEAD {
                let length = node - ut::MIN_LINEAR_MATCH;
                let u = self.at(pos);
                pos += 1;
                if uchar == u {
                    self.remaining_match_length = length - 1;
                    self.pos = Some(pos);
                    return if length - 1 < 0 {
                        self.node_result(pos)
                    } else {
                        TrieResult::NoValue
                    };
                }
                break;
            } else if node & ut::VALUE_IS_FINAL != 0 {
                break;
            }
            pos = Self::skip_node_value(pos, node);
            node &= ut::NODE_TYPE_MASK;
        }
        self.stop();
        TrieResult::NoMatch
    }

    /// `first(uchar)`: one UTF-16 unit (a supplementary code point never
    /// matches, as in ICU).
    pub fn first(&mut self, uchar: i32) -> TrieResult {
        self.remaining_match_length = -1;
        self.next_impl(0, uchar)
    }

    /// `next(uchar)`.
    pub fn next(&mut self, uchar: i32) -> TrieResult {
        let Some(mut pos) = self.pos else {
            return TrieResult::NoMatch;
        };
        let length = self.remaining_match_length;
        if length >= 0 {
            let u = self.at(pos);
            pos += 1;
            if uchar == u {
                self.remaining_match_length = length - 1;
                self.pos = Some(pos);
                return if length - 1 < 0 {
                    self.node_result(pos)
                } else {
                    TrieResult::NoValue
                };
            }
            self.stop();
            return TrieResult::NoMatch;
        }
        self.next_impl(pos, uchar)
    }

    /// `getValue()`, after a result with a value.
    pub fn value(&self) -> i32 {
        let pos = self.pos.unwrap_or(0);
        let lead_unit = self.at(pos);
        if lead_unit & ut::VALUE_IS_FINAL != 0 {
            self.read_value(pos + 1, lead_unit & 0x7fff)
        } else {
            self.read_node_value(pos + 1, lead_unit)
        }
    }
}
