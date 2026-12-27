// Derived from ICU 74.2 icu4c/source/common/rbbi.cpp (setText, first, last,
// next, previous, following, preceding, isBoundary, getRuleStatus,
// getRuleStatusVec, handleNext, handleSafePrevious, operator=) and
// rbbi_cache.cpp and rbbi_cache.h (BreakCache, DictionaryCache).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1999-2016 International Business Machines Corporation and
//   others. All rights reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's `RuleBasedBreakIterator` over UTF-8 text: the state machines of
//! the compiled rules, and the boundary caches that navigation runs on.
//!
//! The caches are ICU's own, ring buffer size and refill policy included,
//! because their contents are visible: ICU's `next()` does not clear the
//! done flag when the next boundary is already cached, so after
//! `previous()` or `preceding()` has returned `DONE` at the start, `next()`
//! moves but returns `DONE` for as long as it reads from the cache.

use super::dictbe::Engines;
use super::{Rules, Text, ACCEPTING_UNCONDITIONAL, RBBI_BOF_REQUIRED, START_STATE, STOP_STATE};

/// `UBRK_DONE`.
pub const DONE: i32 = -1;
/// `U_SENTINEL`.
pub(super) const SENTINEL: i32 = -1;

/// `BreakCache::CACHE_SIZE`.
const CACHE_SIZE: usize = 128;

const fn mod_chunk_size(index: usize) -> usize {
    index & (CACHE_SIZE - 1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Update {
    UpdateCachePosition,
    RetainCachePosition,
}

/// `RuleBasedBreakIterator::BreakCache`: a ring buffer of boundaries.
#[derive(Debug, Clone)]
struct BreakCache {
    start_buf_idx: usize,
    end_buf_idx: usize,
    text_idx: i32,
    buf_idx: usize,
    boundaries: [i32; CACHE_SIZE],
    statuses: [u16; CACHE_SIZE],
    side_buffer: Vec<i32>,
}

impl BreakCache {
    fn new() -> Self {
        let mut c = Self {
            start_buf_idx: 0,
            end_buf_idx: 0,
            text_idx: 0,
            buf_idx: 0,
            boundaries: [0; CACHE_SIZE],
            statuses: [0; CACHE_SIZE],
            side_buffer: Vec::new(),
        };
        c.reset(0, 0);
        c
    }

    fn reset(&mut self, pos: i32, rule_status: usize) {
        self.start_buf_idx = 0;
        self.end_buf_idx = 0;
        self.text_idx = pos;
        self.buf_idx = 0;
        self.boundaries[0] = pos;
        self.statuses[0] = u16::try_from(rule_status).unwrap_or(u16::MAX);
    }
}

/// `RuleBasedBreakIterator::DictionaryCache`: the boundaries the
/// dictionary engines found in one rule-based segment.
#[derive(Debug, Clone)]
struct DictionaryCache {
    breaks: Vec<i32>,
    position_in_cache: i32,
    start: i32,
    limit: i32,
    first_rule_status_index: usize,
    other_rule_status_index: usize,
}

impl DictionaryCache {
    fn new() -> Self {
        Self {
            breaks: Vec::new(),
            position_in_cache: -1,
            start: 0,
            limit: 0,
            first_rule_status_index: 0,
            other_rule_status_index: 0,
        }
    }

    fn reset(&mut self) {
        self.position_in_cache = -1;
        self.start = 0;
        self.limit = 0;
        self.first_rule_status_index = 0;
        self.other_rule_status_index = 0;
        self.breaks.clear();
    }

    fn at(&self, i: i32) -> i32 {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.breaks.get(i))
            .copied()
            .unwrap_or(0)
    }

    fn size(&self) -> i32 {
        i32::try_from(self.breaks.len()).unwrap_or(i32::MAX)
    }

    fn following(&mut self, from_pos: i32) -> Option<(i32, usize)> {
        if from_pos >= self.limit || from_pos < self.start {
            self.position_in_cache = -1;
            return None;
        }
        // Sequential iteration: move from the previous boundary to the
        // following.
        if self.position_in_cache >= 0
            && self.position_in_cache < self.size()
            && self.at(self.position_in_cache) == from_pos
        {
            self.position_in_cache += 1;
            if self.position_in_cache >= self.size() {
                self.position_in_cache = -1;
                return None;
            }
            let r = self.at(self.position_in_cache);
            return Some((r, self.other_rule_status_index));
        }
        // Random indexing.
        self.position_in_cache = 0;
        while self.position_in_cache < self.size() {
            let r = self.at(self.position_in_cache);
            if r > from_pos {
                return Some((r, self.other_rule_status_index));
            }
            self.position_in_cache += 1;
        }
        self.position_in_cache = -1;
        None
    }

    fn preceding(&mut self, from_pos: i32) -> Option<(i32, usize)> {
        if from_pos <= self.start || from_pos > self.limit {
            self.position_in_cache = -1;
            return None;
        }
        if from_pos == self.limit {
            self.position_in_cache = self.size() - 1;
        }
        let status = |s: &Self, r: i32| {
            if r == s.start {
                s.first_rule_status_index
            } else {
                s.other_rule_status_index
            }
        };
        if self.position_in_cache > 0
            && self.position_in_cache < self.size()
            && self.at(self.position_in_cache) == from_pos
        {
            self.position_in_cache -= 1;
            let r = self.at(self.position_in_cache);
            return Some((r, status(self, r)));
        }
        if self.position_in_cache == 0 {
            self.position_in_cache = -1;
            return None;
        }
        self.position_in_cache = self.size() - 1;
        while self.position_in_cache >= 0 {
            let r = self.at(self.position_in_cache);
            if r < from_pos {
                return Some((r, status(self, r)));
            }
            self.position_in_cache -= 1;
        }
        self.position_in_cache = -1;
        None
    }
}

/// ICU's `RuleBasedBreakIterator`, positions in UTF-8 bytes.
#[derive(Debug)]
pub struct RuleBased {
    rules: Rules,
    text: Text,
    /// `fText`'s native index: where ICU's engine last left its `UText`
    /// (part of `operator==`).
    utext_index: i32,
    position: i32,
    rule_status_index: usize,
    done: bool,
    dictionary_char_count: usize,
    lookahead_matches: Vec<i32>,
    cache: BreakCache,
    dictionary_cache: DictionaryCache,
    /// `fLanguageBreakEngines` and `fUnhandledBreakEngine`.
    engines: Engines,
    /// `fIsPhraseBreaking` (`@lw=phrase` line instances).
    phrase_breaking: bool,
}

impl RuleBased {
    /// An iterator on `rules` over the empty text.
    #[must_use]
    pub fn new(rules: Rules, phrase_breaking: bool) -> Self {
        let lookahead = vec![-1; rules.forward.lookahead_size];
        Self {
            rules,
            text: Text::default(),
            utext_index: 0,
            position: 0,
            rule_status_index: 0,
            done: false,
            dictionary_char_count: 0,
            lookahead_matches: lookahead,
            cache: BreakCache::new(),
            dictionary_cache: DictionaryCache::new(),
            engines: Engines::default(),
            phrase_breaking,
        }
    }

    /// The compiled rules.
    #[must_use]
    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    /// The text (`getUText()`).
    pub(super) fn text(&self) -> &Text {
        &self.text
    }

    /// `clone()` (`operator=`): the text, position, status and done flag,
    /// with fresh caches that start at the position, and no break engines.
    /// `fIsPhraseBreaking` is not copied: a clone of an `@lw=phrase`
    /// instance breaks as a plain one.
    #[must_use]
    pub fn clone_icu(&self) -> Self {
        let mut c = Self::new(self.rules.clone(), false);
        c.text = self.text.clone();
        c.utext_index = self.utext_index;
        c.position = self.position;
        c.rule_status_index = self.rule_status_index;
        c.done = self.done;
        c.cache.reset(c.position, c.rule_status_index);
        c
    }

    /// `setText()`.
    pub fn set_text(&mut self, text: Text) {
        self.cache.reset(0, 0);
        self.dictionary_cache.reset();
        self.text = text;
        self.utext_index = 0;
        self.first();
    }

    /// `operator==` past the type and text-source checks: the `UText`'s
    /// position, the iterator's, its status and done flag, and the rules.
    #[must_use]
    pub fn equals(&self, other: &Self) -> bool {
        self.utext_index == other.utext_index
            && self.position == other.position
            && self.rule_status_index == other.rule_status_index
            && self.done == other.done
            && self.rules.binary() == other.rules.binary()
    }

    /// `utext_setNativeIndex(&fText, native)`: the code point index there.
    fn set_utext(&mut self, native: i32) -> usize {
        let k = self.text.index(native);
        self.utext_index = self.text.native_at(k);
        k
    }

    fn native_length(&self) -> i32 {
        self.text.native_length()
    }

    // ---- the state machines (rbbi.cpp) ----

    /// `handleNext()`: the next boundary after `position`, by the forward
    /// rules.
    fn handle_next(&mut self) -> i32 {
        #[derive(PartialEq)]
        enum Mode {
            Start,
            Run,
            End,
        }
        let t = self.rules.forward;
        let rows = &self.rules.forward_cells;
        let dict_start = t.dict_start;
        self.rule_status_index = 0;
        self.dictionary_char_count = 0;
        let initial_position = self.position;
        let mut ut = self.text.index(initial_position);
        let mut result = initial_position;
        let mut c = self.text.next32(&mut ut);
        if c == SENTINEL {
            self.utext_index = self.text.native_at(ut);
            self.done = true;
            return DONE;
        }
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
                category = self.rules.category(c.cast_unsigned());
                self.dictionary_char_count += usize::from(category >= dict_start);
            }
            if category >= self.rules.cat_count {
                category = 0;
            }
            state = usize::from(rows.get(state, 3 + usize::from(category)));
            let accepting = rows.get(state, 0);
            if accepting == ACCEPTING_UNCONDITIONAL {
                if mode != Mode::Start {
                    result = self.text.native_at(ut);
                }
                self.rule_status_index = usize::from(rows.get(state, 2));
            } else if accepting > ACCEPTING_UNCONDITIONAL {
                let la = self
                    .lookahead_matches
                    .get(usize::from(accepting))
                    .copied()
                    .unwrap_or(-1);
                if la >= 0 {
                    self.rule_status_index = usize::from(rows.get(state, 2));
                    self.utext_index = self.text.native_at(ut);
                    self.position = la;
                    return la;
                }
            }
            let rule = rows.get(state, 1);
            if rule > ACCEPTING_UNCONDITIONAL {
                let pos = self.text.native_at(ut);
                if let Some(slot) = self.lookahead_matches.get_mut(usize::from(rule)) {
                    *slot = pos;
                }
            }
            if state == STOP_STATE {
                break;
            }
            if mode == Mode::Run {
                c = self.text.next32(&mut ut);
            } else if mode == Mode::Start {
                mode = Mode::Run;
            }
        }
        self.utext_index = self.text.native_at(ut);
        // Rules that match nothing advance by one character.
        if result == initial_position {
            let mut ut = self.set_utext(initial_position);
            self.text.next32(&mut ut);
            result = self.text.native_at(ut);
            self.utext_index = result;
            self.rule_status_index = 0;
        }
        self.position = result;
        result
    }

    /// `handleSafePrevious()`: a safe position before `from_position`, by
    /// the reverse rules.
    fn handle_safe_previous(&mut self, from_position: i32) -> i32 {
        let mut ut = self.set_utext(from_position);
        if self.text.native_at(ut) == 0 {
            return DONE;
        }
        if self.rules.reverse.is_none() {
            return 0;
        }
        let rows = &self.rules.reverse_cells;
        let mut c = self.text.previous32(&mut ut);
        let mut state = START_STATE;
        while c != SENTINEL {
            let mut category = self.rules.category(c.cast_unsigned());
            if category >= self.rules.cat_count {
                category = 0;
            }
            state = usize::from(rows.get(state, 3 + usize::from(category)));
            if state == STOP_STATE {
                break;
            }
            c = self.text.previous32(&mut ut);
        }
        self.utext_index = self.text.native_at(ut);
        self.utext_index
    }

    // ---- BreakCache (rbbi_cache.cpp) ----

    fn current_boundary(&mut self) -> i32 {
        self.position = self.cache.text_idx;
        self.rule_status_index = usize::from(self.cache.statuses[self.cache.buf_idx]);
        self.done = false;
        self.cache.text_idx
    }

    fn cache_following(&mut self, start_pos: i32) {
        if start_pos == self.cache.text_idx || self.seek(start_pos) || self.populate_near(start_pos)
        {
            self.done = false;
            self.cache_next();
        }
    }

    fn cache_preceding(&mut self, start_pos: i32) {
        if start_pos == self.cache.text_idx || self.seek(start_pos) || self.populate_near(start_pos)
        {
            if start_pos == self.cache.text_idx {
                self.cache_previous();
            } else {
                self.current_boundary();
            }
        }
    }

    fn cache_next(&mut self) {
        let c = &mut self.cache;
        if c.buf_idx == c.end_buf_idx {
            self.next_ol();
        } else {
            c.buf_idx = mod_chunk_size(c.buf_idx + 1);
            c.text_idx = c.boundaries[c.buf_idx];
            self.position = c.text_idx;
            self.rule_status_index = usize::from(c.statuses[c.buf_idx]);
        }
    }

    fn next_ol(&mut self) {
        self.done = !self.populate_following();
        self.position = self.cache.text_idx;
        self.rule_status_index = usize::from(self.cache.statuses[self.cache.buf_idx]);
    }

    fn cache_previous(&mut self) {
        let initial_buf_idx = self.cache.buf_idx;
        if self.cache.buf_idx == self.cache.start_buf_idx {
            self.populate_preceding();
        } else {
            let c = &mut self.cache;
            c.buf_idx = mod_chunk_size(c.buf_idx.wrapping_sub(1));
            c.text_idx = c.boundaries[c.buf_idx];
        }
        let c = &self.cache;
        self.done = c.buf_idx == initial_buf_idx;
        self.position = c.text_idx;
        self.rule_status_index = usize::from(c.statuses[c.buf_idx]);
    }

    fn seek(&mut self, pos: i32) -> bool {
        let c = &mut self.cache;
        if pos < c.boundaries[c.start_buf_idx] || pos > c.boundaries[c.end_buf_idx] {
            return false;
        }
        if pos == c.boundaries[c.start_buf_idx] {
            c.buf_idx = c.start_buf_idx;
            c.text_idx = c.boundaries[c.buf_idx];
            return true;
        }
        if pos == c.boundaries[c.end_buf_idx] {
            c.buf_idx = c.end_buf_idx;
            c.text_idx = c.boundaries[c.buf_idx];
            return true;
        }
        let mut min = c.start_buf_idx;
        let mut max = c.end_buf_idx;
        while min != max {
            let probe = mod_chunk_size((min + max + if min > max { CACHE_SIZE } else { 0 }) / 2);
            if c.boundaries[probe] > pos {
                max = probe;
            } else {
                min = mod_chunk_size(probe + 1);
            }
        }
        c.buf_idx = mod_chunk_size(max.wrapping_sub(1));
        c.text_idx = c.boundaries[c.buf_idx];
        true
    }

    fn populate_near(&mut self, position: i32) -> bool {
        const CACHE_NEAR: i32 = 15;
        let mut a_boundary = -1;
        let mut rule_status_index = 0;
        let retain_cache;
        let (first, last) = (
            self.cache.boundaries[self.cache.start_buf_idx],
            self.cache.boundaries[self.cache.end_buf_idx],
        );
        if position > first - CACHE_NEAR && position < last + CACHE_NEAR {
            retain_cache = true;
        } else if position <= CACHE_NEAR {
            retain_cache = false;
            a_boundary = 0;
        } else {
            let backup_pos = self.handle_safe_previous(position);
            if last < position && last >= backup_pos - CACHE_NEAR {
                retain_cache = true;
            } else if backup_pos < CACHE_NEAR {
                a_boundary = 0;
                retain_cache = first <= position + CACHE_NEAR;
            } else {
                retain_cache = false;
                self.position = backup_pos;
                a_boundary = self.handle_next();
                if a_boundary != DONE && a_boundary <= backup_pos + 4 {
                    let ut = self.set_utext(a_boundary);
                    if backup_pos == self.text.previous_native(ut) {
                        a_boundary = self.handle_next();
                    }
                }
                if a_boundary == DONE {
                    a_boundary = self.native_length();
                }
                rule_status_index = self.rule_status_index;
            }
        }
        if !retain_cache {
            self.cache.reset(a_boundary, rule_status_index);
        }
        if self.cache.boundaries[self.cache.end_buf_idx] < position {
            while self.cache.boundaries[self.cache.end_buf_idx] < position {
                if !self.populate_following() {
                    break;
                }
            }
            self.cache.buf_idx = self.cache.end_buf_idx;
            self.cache.text_idx = self.cache.boundaries[self.cache.buf_idx];
            while self.cache.text_idx > position {
                self.cache_previous();
            }
            return true;
        }
        if self.cache.boundaries[self.cache.start_buf_idx] > position {
            while self.cache.boundaries[self.cache.start_buf_idx] > position {
                if !self.populate_preceding() {
                    break;
                }
            }
            self.cache.buf_idx = self.cache.start_buf_idx;
            self.cache.text_idx = self.cache.boundaries[self.cache.buf_idx];
            while self.cache.text_idx < position {
                self.cache_next();
            }
            if self.cache.text_idx > position {
                self.cache_previous();
            }
            return true;
        }
        true
    }

    fn populate_following(&mut self) -> bool {
        let from_position = self.cache.boundaries[self.cache.end_buf_idx];
        let from_rule_status_idx = usize::from(self.cache.statuses[self.cache.end_buf_idx]);
        if let Some((pos, st)) = self.dictionary_cache.following(from_position) {
            self.add_following(pos, st, Update::UpdateCachePosition);
            return true;
        }
        self.position = from_position;
        let pos = self.handle_next();
        if pos == DONE {
            return false;
        }
        let rule_status_idx = self.rule_status_index;
        if self.dictionary_char_count > 0 {
            self.populate_dictionary(from_position, pos, from_rule_status_idx, rule_status_idx);
            if let Some((pos, st)) = self.dictionary_cache.following(from_position) {
                self.add_following(pos, st, Update::UpdateCachePosition);
                return true;
            }
        }
        self.add_following(pos, rule_status_idx, Update::UpdateCachePosition);
        // A few more, for straight forward iteration.
        for _ in 0..6 {
            let pos = self.handle_next();
            if pos == DONE || self.dictionary_char_count > 0 {
                break;
            }
            self.add_following(pos, self.rule_status_index, Update::RetainCachePosition);
        }
        true
    }

    fn populate_preceding(&mut self) -> bool {
        let from_position = self.cache.boundaries[self.cache.start_buf_idx];
        if from_position == 0 {
            return false;
        }
        if let Some((pos, st)) = self.dictionary_cache.preceding(from_position) {
            self.add_preceding(pos, st, Update::UpdateCachePosition);
            return true;
        }
        let mut position;
        let mut position_status_idx;
        let mut backup_position = from_position;
        // Back up to a boundary before from_position.
        loop {
            backup_position -= 30;
            if backup_position <= 0 {
                backup_position = 0;
            } else {
                backup_position = self.handle_safe_previous(backup_position);
            }
            if backup_position == DONE || backup_position == 0 {
                position = 0;
                position_status_idx = 0;
            } else {
                self.position = backup_position;
                position = self.handle_next();
                if position <= backup_position + 4 {
                    let ut = self.set_utext(position);
                    if backup_position == self.text.previous_native(ut) {
                        position = self.handle_next();
                    }
                }
                position_status_idx = self.rule_status_index;
            }
            if position < from_position {
                break;
            }
        }
        // Run forward to from_position, keeping the boundaries.
        let mut side = std::mem::take(&mut self.cache.side_buffer);
        side.clear();
        side.push(position);
        side.push(i32::try_from(position_status_idx).unwrap_or(0));
        loop {
            let mut prev_position = position;
            self.position = position;
            let prev_status_idx = position_status_idx;
            position = self.handle_next();
            position_status_idx = self.rule_status_index;
            if position == DONE {
                break;
            }
            let mut segment_handled_by_dictionary = false;
            if self.dictionary_char_count != 0 {
                self.populate_dictionary(
                    prev_position,
                    position,
                    prev_status_idx,
                    position_status_idx,
                );
                while let Some((p, st)) = self.dictionary_cache.following(prev_position) {
                    position = p;
                    position_status_idx = st;
                    segment_handled_by_dictionary = true;
                    if position >= from_position {
                        break;
                    }
                    side.push(position);
                    side.push(i32::try_from(position_status_idx).unwrap_or(0));
                    prev_position = position;
                }
            }
            if !segment_handled_by_dictionary && position < from_position {
                side.push(position);
                side.push(i32::try_from(position_status_idx).unwrap_or(0));
            }
            if position >= from_position {
                break;
            }
        }
        let mut success = false;
        let pop2 = |side: &mut Vec<i32>| {
            let st = side.pop().unwrap_or(0);
            let p = side.pop().unwrap_or(0);
            (p, usize::try_from(st).unwrap_or(0))
        };
        if !side.is_empty() {
            let (p, st) = pop2(&mut side);
            self.add_preceding(p, st, Update::UpdateCachePosition);
            success = true;
        }
        while !side.is_empty() {
            let (p, st) = pop2(&mut side);
            if !self.add_preceding(p, st, Update::RetainCachePosition) {
                break;
            }
        }
        self.cache.side_buffer = side;
        success
    }

    fn add_following(&mut self, position: i32, rule_status_idx: usize, update: Update) {
        let c = &mut self.cache;
        let next_idx = mod_chunk_size(c.end_buf_idx + 1);
        if next_idx == c.start_buf_idx {
            c.start_buf_idx = mod_chunk_size(c.start_buf_idx + 6);
        }
        c.boundaries[next_idx] = position;
        c.statuses[next_idx] = u16::try_from(rule_status_idx).unwrap_or(u16::MAX);
        c.end_buf_idx = next_idx;
        if update == Update::UpdateCachePosition {
            c.buf_idx = next_idx;
            c.text_idx = position;
        }
    }

    fn add_preceding(&mut self, position: i32, rule_status_idx: usize, update: Update) -> bool {
        let c = &mut self.cache;
        let next_idx = mod_chunk_size(c.start_buf_idx.wrapping_sub(1));
        if next_idx == c.end_buf_idx {
            if c.buf_idx == c.end_buf_idx && update == Update::RetainCachePosition {
                return false;
            }
            c.end_buf_idx = mod_chunk_size(c.end_buf_idx.wrapping_sub(1));
        }
        c.boundaries[next_idx] = position;
        c.statuses[next_idx] = u16::try_from(rule_status_idx).unwrap_or(u16::MAX);
        c.start_buf_idx = next_idx;
        if update == Update::UpdateCachePosition {
            c.buf_idx = next_idx;
            c.text_idx = position;
        }
        true
    }

    // ---- DictionaryCache::populateDictionary ----

    fn populate_dictionary(
        &mut self,
        start_pos: i32,
        end_pos: i32,
        first_rule_status: usize,
        other_rule_status: usize,
    ) {
        if end_pos - start_pos <= 1 {
            return;
        }
        self.dictionary_cache.reset();
        self.dictionary_cache.first_rule_status_index = first_rule_status;
        self.dictionary_cache.other_rule_status_index = other_rule_status;
        let range_end = end_pos;
        let dict_start = self.rules.forward.dict_start;
        let mut breaks = std::mem::take(&mut self.dictionary_cache.breaks);
        let mut found_break_count: i32 = 0;
        let mut ut = self.set_utext(start_pos);
        let mut c = self.text.current32(ut);
        let mut category = self.rules.category(c.cast_unsigned());
        loop {
            let mut current;
            loop {
                current = self.text.native_at(ut);
                if current >= range_end || category >= dict_start {
                    break;
                }
                self.text.next32(&mut ut);
                c = self.text.current32(ut);
                category = self.rules.category(c.cast_unsigned());
            }
            if current >= range_end {
                break;
            }
            // A dictionary character: the engine for it finds the breaks
            // and leaves the text after its range.
            found_break_count = found_break_count.wrapping_add(self.engines.find_breaks(
                c,
                &self.text,
                &mut ut,
                current,
                range_end,
                &mut breaks,
                self.phrase_breaking,
            ));
            c = self.text.current32(ut);
            category = self.rules.category(c.cast_unsigned());
        }
        self.utext_index = self.text.native_at(ut);
        if found_break_count > 0 {
            if start_pos < breaks.first().copied().unwrap_or(0) {
                breaks.insert(0, start_pos);
            }
            if end_pos > breaks.last().copied().unwrap_or(0) {
                breaks.push(end_pos);
            }
            self.dictionary_cache.position_in_cache = 0;
            self.dictionary_cache.start = breaks.first().copied().unwrap_or(0);
            self.dictionary_cache.limit = breaks.last().copied().unwrap_or(0);
        }
        self.dictionary_cache.breaks = breaks;
    }

    // ---- navigation (rbbi.cpp) ----

    /// `first()`.
    pub fn first(&mut self) -> i32 {
        if !self.seek(0) {
            self.populate_near(0);
        }
        self.current_boundary();
        0
    }

    /// `last()`.
    pub fn last(&mut self) -> i32 {
        let end_pos = self.native_length();
        self.is_boundary(end_pos);
        end_pos
    }

    /// `next()`.
    pub fn next_boundary(&mut self) -> i32 {
        self.cache_next();
        if self.done {
            DONE
        } else {
            self.position
        }
    }

    /// `next(n)`.
    pub fn next_n(&mut self, mut n: i32) -> i32 {
        let mut result = 0;
        match n.cmp(&0) {
            std::cmp::Ordering::Greater => {
                while n > 0 && result != DONE {
                    result = self.next_boundary();
                    n -= 1;
                }
            }
            std::cmp::Ordering::Less => {
                while n < 0 && result != DONE {
                    result = self.previous();
                    n += 1;
                }
            }
            std::cmp::Ordering::Equal => result = self.current(),
        }
        result
    }

    /// `previous()`.
    pub fn previous(&mut self) -> i32 {
        self.cache_previous();
        if self.done {
            DONE
        } else {
            self.position
        }
    }

    /// `following(offset)`.
    pub fn following(&mut self, start_pos: i32) -> i32 {
        if start_pos < 0 {
            return self.first();
        }
        let k = self.set_utext(start_pos);
        let start_pos = self.text.native_at(k);
        self.cache_following(start_pos);
        if self.done {
            DONE
        } else {
            self.position
        }
    }

    /// `preceding(offset)`.
    pub fn preceding(&mut self, offset: i32) -> i32 {
        if offset > self.native_length() {
            return self.last();
        }
        let k = self.set_utext(offset);
        let adjusted = self.text.native_at(k);
        self.cache_preceding(adjusted);
        if self.done {
            DONE
        } else {
            self.position
        }
    }

    /// `isBoundary(offset)`.
    pub fn is_boundary(&mut self, offset: i32) -> bool {
        if offset < 0 {
            self.first();
            return false;
        }
        let k = self.set_utext(offset);
        let adjusted = self.text.native_at(k);
        let mut result = false;
        if self.seek(adjusted) || self.populate_near(adjusted) {
            result = self.current_boundary() == offset;
        }
        // utext_char32At() moves the UText too.
        if result && adjusted < offset {
            let k = self.set_utext(offset);
            if self.text.current32(k) == SENTINEL {
                return false;
            }
        }
        if !result {
            self.next_boundary();
        }
        result
    }

    /// `current()`.
    #[must_use]
    pub fn current(&self) -> i32 {
        self.position
    }

    /// `getRuleStatus()`.
    #[must_use]
    pub fn rule_status(&self) -> i32 {
        self.rules.status(self.rule_status_index)
    }

    /// `getRuleStatusVec()`.
    #[must_use]
    pub fn rule_status_vec(&self) -> Vec<i32> {
        self.rules.status_vec(self.rule_status_index)
    }
}
