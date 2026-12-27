// Derived from ICU 74.2 icu4c/source/common/dictbe.cpp (ThaiBreakEngine,
// LaoBreakEngine, BurmeseBreakEngine, KhmerBreakEngine, CjkBreakEngine,
// PossibleWord), dictionarydata.cpp (UCharsDictionaryMatcher,
// BytesDictionaryMatcher), brkeng.cpp (UnhandledEngine,
// ICULanguageBreakFactory) and rbbi.cpp (getLanguageBreakEngine).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 2006-2016, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (C) 2014-2016, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (C) 2006,2012-2013, International Business Machines
//   Corporation and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's dictionary break engines, over ICU 74.2's dictionaries
//! (`data/*.dict`, copied out of `libicudata`), and how a break iterator
//! picks one: its own engines first (most recent first, the unhandled
//! engine last), then the engines ICU's break engine factory has made in
//! this process, then a new engine for the character's script.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use super::cache::SENTINEL;
use super::tries::{BytesTrie, TrieResult, UCharsTrie};
use super::Text;
use crate::norm::{self, Form};
use crate::uprops;

mod script {
    pub const HAN: u8 = 17;
    pub const HIRAGANA: u8 = 20;
    pub const KATAKANA: u8 = 22;
    pub const KHMER: u8 = 23;
    pub const LAO: u8 = 24;
    pub const MYANMAR: u8 = 28;
    pub const THAI: u8 = 38;
}

/// `UCHAR_LINE_BREAK`.
const LINE_BREAK: i32 = 0x1008;
/// `U_LB_COMPLEX_CONTEXT` (SA).
const LB_SA: i32 = 24;
/// `UCHAR_ALPHABETIC`.
const ALPHABETIC: i32 = 0;

/// A dictionary engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Thai,
    Lao,
    Burmese,
    Khmer,
    /// `CjkBreakEngine(kChineseJapanese)`.
    Cjk,
}

fn is_sa(c: u32, script: u8) -> bool {
    uprops::script(c) == script && uprops::int_property_value(c, LINE_BREAK) == LB_SA
}

impl Kind {
    /// `handles(c)`: whether `c` is in the engine's set.
    fn handles(self, c: i32) -> bool {
        let Ok(c) = u32::try_from(c) else {
            return false;
        };
        match self {
            Self::Thai => is_sa(c, script::THAI),
            Self::Lao => is_sa(c, script::LAO),
            Self::Burmese => is_sa(c, script::MYANMAR),
            Self::Khmer => is_sa(c, script::KHMER),
            Self::Cjk => {
                matches!(
                    uprops::script(c),
                    script::HAN | script::HIRAGANA | script::KATAKANA
                ) || matches!(c, 0x30FC | 0xFF70 | 0xFF9E | 0xFF9F)
            }
        }
    }

    /// `ICULanguageBreakFactory::loadEngineFor()`: the engine of the
    /// script of `c`, if ICU's data has a dictionary for it.
    fn load_for(c: i32) -> Option<Self> {
        match uprops::script(u32::try_from(c).ok()?) {
            script::THAI => Some(Self::Thai),
            script::LAO => Some(Self::Lao),
            script::MYANMAR => Some(Self::Burmese),
            script::KHMER => Some(Self::Khmer),
            script::HIRAGANA | script::KATAKANA | script::HAN => Some(Self::Cjk),
            _ => None,
        }
    }

    fn dictionary(self) -> &'static Dictionary {
        static THAI: OnceLock<Dictionary> = OnceLock::new();
        static LAO: OnceLock<Dictionary> = OnceLock::new();
        static BURMESE: OnceLock<Dictionary> = OnceLock::new();
        static KHMER: OnceLock<Dictionary> = OnceLock::new();
        static CJ: OnceLock<Dictionary> = OnceLock::new();
        match self {
            Self::Thai => {
                THAI.get_or_init(|| Dictionary::load(include_bytes!("data/thaidict.dict")))
            }
            Self::Lao => LAO.get_or_init(|| Dictionary::load(include_bytes!("data/laodict.dict"))),
            Self::Burmese => {
                BURMESE.get_or_init(|| Dictionary::load(include_bytes!("data/burmesedict.dict")))
            }
            Self::Khmer => {
                KHMER.get_or_init(|| Dictionary::load(include_bytes!("data/khmerdict.dict")))
            }
            Self::Cjk => CJ.get_or_init(|| Dictionary::load(include_bytes!("data/cjdict.dict"))),
        }
    }
}

/// The engines `ICULanguageBreakFactory` has made, in order: one factory
/// serves the whole process.
static FACTORY_ENGINES: Mutex<Vec<Kind>> = Mutex::new(Vec::new());

/// `ICULanguageBreakFactory::getEngineFor()`.
fn factory_engine_for(c: i32) -> Option<Kind> {
    let mut engines = FACTORY_ENGINES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(&k) = engines.iter().rev().find(|k| k.handles(c)) {
        return Some(k);
    }
    let k = Kind::load_for(c)?;
    engines.push(k);
    Some(k)
}

/// A break iterator's engines: `fLanguageBreakEngines` and
/// `fUnhandledBreakEngine`.
#[derive(Debug, Clone, Default)]
pub struct Engines {
    /// The dictionary engines, in the order they were found.
    stack: Vec<Kind>,
    /// The script whose characters the unhandled engine takes
    /// (`fHandled`, which each new script replaces); `None` while it
    /// takes none.
    unhandled: Option<u8>,
}

#[derive(Debug, Clone, Copy)]
enum Engine {
    Dict(Kind),
    Unhandled(Option<u8>),
}

impl Engines {
    /// `getLanguageBreakEngine(c)`.
    fn for_char(&mut self, c: i32) -> Engine {
        if let Some(&k) = self.stack.iter().rev().find(|k| k.handles(c)) {
            return Engine::Dict(k);
        }
        if let Some(s) = self.unhandled {
            if script_of(c) == Some(s) {
                return Engine::Unhandled(Some(s));
            }
        }
        if let Some(k) = factory_engine_for(c) {
            self.stack.push(k);
            return Engine::Dict(k);
        }
        // UnhandledEngine::handleCharacter(): its set becomes the
        // character's script (applyIntPropertyValue replaces the set).
        self.unhandled = script_of(c);
        Engine::Unhandled(self.unhandled)
    }

    /// `findBreaks()` of the engine for `c`, from `start` (where `ut` is)
    /// to at most `end`; `ut` is left after the engine's range.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn find_breaks(
        &mut self,
        c: i32,
        text: &Text,
        ut: &mut usize,
        start: i32,
        end: i32,
        breaks: &mut Vec<i32>,
        phrase_breaking: bool,
    ) -> i32 {
        match self.for_char(c) {
            Engine::Unhandled(s) => {
                *ut = text.index(start);
                let mut c = text.current32(*ut);
                while text.native_at(*ut) < end && s.is_some() && script_of(c) == s {
                    text.next32(ut);
                    c = text.current32(*ut);
                }
                0
            }
            Engine::Dict(k) => {
                // DictionaryBreakEngine::findBreaks().
                *ut = text.index(start);
                let range_start = text.native_at(*ut);
                let mut c = text.current32(*ut);
                let mut current;
                loop {
                    current = text.native_at(*ut);
                    if current >= end || !k.handles(c) {
                        break;
                    }
                    text.next32(ut);
                    c = text.current32(*ut);
                }
                let result = match k {
                    Kind::Cjk => cjk_divide(text, range_start, current, breaks, phrase_breaking),
                    _ => sa_divide(k, text, range_start, current, breaks),
                };
                *ut = text.index(current);
                result
            }
        }
    }
}

fn script_of(c: i32) -> Option<u8> {
    u32::try_from(c).ok().map(uprops::script)
}

// ---- dictionaries (dictionarydata.cpp) ----

/// `DictionaryData::IX_*` and trie types.
const TRIE_TYPE_BYTES: i32 = 0;
const TRIE_TYPE_UCHARS: i32 = 1;
const TRIE_TYPE_MASK: i32 = 7;
const TRANSFORM_TYPE_OFFSET: i32 = 0x0100_0000;
const TRANSFORM_TYPE_MASK: i32 = 0x7f00_0000;
const TRANSFORM_OFFSET_MASK: i32 = 0x001f_ffff;

#[derive(Debug)]
enum Dictionary {
    Bytes { trie: &'static [u8], transform: i32 },
    UChars { trie: Vec<u16> },
    Empty,
}

fn i32_at(b: &[u8], o: usize) -> i32 {
    b.get(o..o + 4)
        .and_then(|s| s.try_into().ok())
        .map_or(0, i32::from_le_bytes)
}

impl Dictionary {
    /// A `.dict` file: its `MappedData` header, then `indexes[]`, then
    /// the trie.
    fn load(file: &'static [u8]) -> Self {
        let header = file
            .get(..2)
            .map_or(0, |h| usize::from(u16::from_le_bytes([h[0], h[1]])));
        let Some(data) = file.get(header..) else {
            return Self::Empty;
        };
        let offset = usize::try_from(i32_at(data, 0)).unwrap_or(0);
        let reserved1 = usize::try_from(i32_at(data, 4)).unwrap_or(0);
        let trie_type = i32_at(data, 16) & TRIE_TYPE_MASK;
        let transform = i32_at(data, 20);
        match trie_type {
            TRIE_TYPE_BYTES => data
                .get(offset..)
                .map_or(Self::Empty, |trie| Self::Bytes { trie, transform }),
            TRIE_TYPE_UCHARS => {
                let units = data.get(offset..reserved1.max(offset)).unwrap_or(&[]);
                Self::UChars {
                    trie: units
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|u| u16::from_le_bytes(*u))
                        .collect(),
                }
            }
            _ => Self::Empty,
        }
    }

    /// `BytesDictionaryMatcher::transform()`.
    fn transform(transform: i32, c: i32) -> i32 {
        if transform & TRANSFORM_TYPE_MASK == TRANSFORM_TYPE_OFFSET {
            if c == 0x200D {
                return 0xFF;
            } else if c == 0x200C {
                return 0xFE;
            }
            let delta = c - (transform & TRANSFORM_OFFSET_MASK);
            if !(0..=0xFD).contains(&delta) {
                return SENTINEL;
            }
            return delta;
        }
        c
    }

    /// `matches()`: the dictionary words that start the code points
    /// `chars` yields (each with the native index after it), up to
    /// `max_length` native units and `limit` words.  Returns the number of
    /// words and the number of code points looked at (`prefix`).
    fn matches(
        &self,
        start: i32,
        mut chars: impl FnMut() -> Option<(i32, i32)>,
        max_length: i32,
        limit: usize,
        out: &mut Matches,
    ) -> (usize, i32) {
        out.clear();
        let mut word_count = 0;
        let mut code_points_matched = 0;
        let mut bytes = match self {
            Self::Bytes { trie, .. } => Some(BytesTrie::new(trie)),
            _ => None,
        };
        let mut uchars = match self {
            Self::UChars { trie } => Some(UCharsTrie::new(trie)),
            _ => None,
        };
        if bytes.is_none() && uchars.is_none() {
            return (0, 0);
        }
        while let Some((c, after)) = chars() {
            let result = if let Some(bt) = bytes.as_mut() {
                let t = match self {
                    Self::Bytes { transform, .. } => Self::transform(*transform, c),
                    _ => c,
                };
                if code_points_matched == 0 {
                    bt.first(t)
                } else {
                    bt.next(t)
                }
            } else if let Some(uct) = uchars.as_mut() {
                if code_points_matched == 0 {
                    uct.first(c)
                } else {
                    uct.next(c)
                }
            } else {
                TrieResult::NoMatch
            };
            let length_matched = after - start;
            code_points_matched += 1;
            if result.has_value() {
                if word_count < limit {
                    let value = bytes
                        .as_ref()
                        .map(BytesTrie::value)
                        .or_else(|| uchars.as_ref().map(UCharsTrie::value))
                        .unwrap_or(0);
                    out.values.push(value);
                    out.lengths.push(length_matched);
                    out.cp_lengths.push(code_points_matched);
                    word_count += 1;
                }
                if result == TrieResult::FinalValue {
                    break;
                }
            } else if result == TrieResult::NoMatch {
                break;
            }
            if length_matched >= max_length {
                break;
            }
        }
        (word_count, code_points_matched)
    }
}

/// The words `matches()` found: native and code point lengths, values.
#[derive(Debug, Default, Clone)]
struct Matches {
    lengths: Vec<i32>,
    cp_lengths: Vec<i32>,
    values: Vec<i32>,
}

impl Matches {
    fn clear(&mut self) {
        self.lengths.clear();
        self.cp_lengths.clear();
        self.values.clear();
    }
}

/// The code points of UTF-8 text from `ut`, with the native index after
/// each.
fn utf8_chars(text: &Text, mut ut: usize) -> impl FnMut() -> Option<(i32, i32)> + '_ {
    move || {
        let c = text.next32(&mut ut);
        (c != SENTINEL).then(|| (c, text.native_at(ut)))
    }
}

// ---- PossibleWord and the SA engines (dictbe.cpp) ----

const POSSIBLE_WORD_LIST_MAX: usize = 20;

/// `PossibleWord`: the dictionary words at one position.
#[derive(Debug, Clone)]
struct PossibleWord {
    count: i32,
    prefix: i32,
    offset: i32,
    mark: i32,
    current: i32,
    words: Matches,
}

impl PossibleWord {
    fn new() -> Self {
        Self {
            count: 0,
            prefix: 0,
            offset: -1,
            mark: 0,
            current: 0,
            words: Matches::default(),
        }
    }

    fn cu_length(&self, i: i32) -> i32 {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.words.lengths.get(i))
            .copied()
            .unwrap_or(0)
    }

    fn candidates(
        &mut self,
        text: &Text,
        ut: &mut usize,
        dict: &Dictionary,
        range_end: i32,
    ) -> i32 {
        let start = text.native_at(*ut);
        if start != self.offset {
            self.offset = start;
            let (count, prefix) = dict.matches(
                start,
                utf8_chars(text, *ut),
                range_end - start,
                POSSIBLE_WORD_LIST_MAX,
                &mut self.words,
            );
            self.count = i32::try_from(count).unwrap_or(0);
            self.prefix = prefix;
            if self.count <= 0 {
                *ut = text.index(start);
            }
        }
        if self.count > 0 {
            *ut = text.index(start + self.cu_length(self.count - 1));
        }
        self.current = self.count - 1;
        self.mark = self.current;
        self.count
    }

    fn accept_marked(&self, text: &Text, ut: &mut usize) -> i32 {
        *ut = text.index(self.offset + self.cu_length(self.mark));
        self.cu_length(self.mark)
    }

    fn back_up(&mut self, text: &Text, ut: &mut usize) -> bool {
        if self.current > 0 {
            self.current -= 1;
            *ut = text.index(self.offset + self.cu_length(self.current));
            return true;
        }
        false
    }

    fn mark_current(&mut self) {
        self.mark = self.current;
    }

    fn marked_cp_length(&self) -> i32 {
        usize::try_from(self.mark)
            .ok()
            .and_then(|i| self.words.cp_lengths.get(i))
            .copied()
            .unwrap_or(0)
    }
}

const LOOKAHEAD: u32 = 3;
const ROOT_COMBINE_THRESHOLD: i32 = 3;
const PREFIX_COMBINE_THRESHOLD: i32 = 3;
const MIN_WORD_SPAN: i32 = 4;
const THAI_PAIYANNOI: i32 = 0x0E2F;
const THAI_MAIYAMOK: i32 = 0x0E46;

impl Kind {
    /// `fMarkSet`.
    fn mark_set(self, c: i32) -> bool {
        c == 0x20 || (self.handles(c) && u32::try_from(c).is_ok_and(uprops::is_mark))
    }

    /// `fEndWordSet`.
    fn end_word_set(self, c: i32) -> bool {
        self.handles(c)
            && match self {
                Self::Thai => c != 0x0E31 && !(0x0E40..=0x0E44).contains(&c),
                Self::Lao => !(0x0EC0..=0x0EC4).contains(&c),
                Self::Khmer => c != 0x17D2,
                Self::Burmese | Self::Cjk => true,
            }
    }

    /// `fBeginWordSet`.
    fn begin_word_set(self, c: i32) -> bool {
        match self {
            Self::Thai => (0x0E01..=0x0E2E).contains(&c) || (0x0E40..=0x0E44).contains(&c),
            Self::Lao => {
                (0x0E81..=0x0EAE).contains(&c)
                    || (0x0EDC..=0x0EDD).contains(&c)
                    || (0x0EC0..=0x0EC4).contains(&c)
            }
            Self::Burmese => (0x1000..=0x102A).contains(&c),
            Self::Khmer => (0x1780..=0x17B3).contains(&c),
            Self::Cjk => false,
        }
    }
}

/// `divideUpDictionaryRange()` of the Thai, Lao, Burmese and Khmer
/// engines (one algorithm; Thai alone checks its span in code points and
/// keeps PAIYANNOI and MAIYAMOK with the word before).
#[allow(clippy::too_many_lines)]
fn sa_divide(
    k: Kind,
    text: &Text,
    range_start: i32,
    range_end: i32,
    found_breaks: &mut Vec<i32>,
) -> i32 {
    let dict = k.dictionary();
    let thai = k == Kind::Thai;
    let mut ut = text.index(range_start);
    if thai {
        ut = text.move_index32(ut, 4);
        if text.native_at(ut) >= range_end {
            return 0;
        }
    } else if range_end - range_start < MIN_WORD_SPAN {
        return 0;
    }
    let mut words_found: u32 = 0;
    let mut words = [
        PossibleWord::new(),
        PossibleWord::new(),
        PossibleWord::new(),
    ];
    let w = |n: u32| usize::try_from(n % LOOKAHEAD).unwrap_or(0);
    ut = text.index(range_start);
    loop {
        let current = text.native_at(ut);
        if current >= range_end {
            break;
        }
        let mut cp_word_length = 0;
        let mut unit_word_length = 0;
        let candidates = words[w(words_found)].candidates(text, &mut ut, dict, range_end);
        if candidates == 1 {
            unit_word_length = words[w(words_found)].accept_marked(text, &mut ut);
            cp_word_length = words[w(words_found)].marked_cp_length();
            words_found += 1;
        } else if candidates > 1 {
            'found_best: {
                if text.native_at(ut) >= range_end {
                    break 'found_best;
                }
                loop {
                    if words[w(words_found + 1)].candidates(text, &mut ut, dict, range_end) > 0 {
                        words[w(words_found)].mark_current();
                        if text.native_at(ut) >= range_end {
                            break 'found_best;
                        }
                        loop {
                            if words[w(words_found + 2)].candidates(text, &mut ut, dict, range_end)
                                != 0
                            {
                                words[w(words_found)].mark_current();
                                break 'found_best;
                            }
                            if !words[w(words_found + 1)].back_up(text, &mut ut) {
                                break;
                            }
                        }
                    }
                    if !words[w(words_found)].back_up(text, &mut ut) {
                        break;
                    }
                }
            }
            unit_word_length = words[w(words_found)].accept_marked(text, &mut ut);
            cp_word_length = words[w(words_found)].marked_cp_length();
            words_found += 1;
        }
        // Not a dictionary word, or a short one: join characters up to a
        // place where a word can start.
        if text.native_at(ut) < range_end && cp_word_length < ROOT_COMBINE_THRESHOLD {
            if words[w(words_found)].candidates(text, &mut ut, dict, range_end) <= 0
                && (unit_word_length == 0
                    || words[w(words_found)].prefix < PREFIX_COMBINE_THRESHOLD)
            {
                let mut remaining = range_end - (current + unit_word_length);
                let mut chars = 0;
                loop {
                    let pc_index = text.native_at(ut);
                    let pc = text.next32(&mut ut);
                    let pc_size = text.native_at(ut) - pc_index;
                    chars += pc_size;
                    remaining -= pc_size;
                    if remaining <= 0 {
                        break;
                    }
                    let uc = text.current32(ut);
                    if k.end_word_set(pc) && k.begin_word_set(uc) {
                        let num_candidates =
                            words[w(words_found + 1)].candidates(text, &mut ut, dict, range_end);
                        ut = text.index(current + unit_word_length + chars);
                        if num_candidates > 0 {
                            break;
                        }
                    }
                }
                if unit_word_length <= 0 {
                    words_found += 1;
                }
                unit_word_length += chars;
            } else {
                ut = text.index(current + unit_word_length);
            }
        }
        // Combining marks stay with the word before.
        loop {
            let curr_pos = text.native_at(ut);
            if curr_pos >= range_end || !k.mark_set(text.current32(ut)) {
                break;
            }
            text.next32(&mut ut);
            unit_word_length += text.native_at(ut) - curr_pos;
        }
        if thai && text.native_at(ut) < range_end && unit_word_length > 0 {
            let mut uc;
            if words[w(words_found)].candidates(text, &mut ut, dict, range_end) <= 0 && {
                uc = text.current32(ut);
                uc == THAI_PAIYANNOI || uc == THAI_MAIYAMOK
            } {
                if uc == THAI_PAIYANNOI {
                    let p = text.previous32(&mut ut);
                    if p != THAI_PAIYANNOI && p != THAI_MAIYAMOK {
                        text.next32(&mut ut);
                        let paiyannoi_index = text.native_at(ut);
                        text.next32(&mut ut);
                        unit_word_length += text.native_at(ut) - paiyannoi_index;
                        uc = text.current32(ut);
                    } else {
                        text.next32(&mut ut);
                    }
                }
                if uc == THAI_MAIYAMOK {
                    if text.previous32(&mut ut) == THAI_MAIYAMOK {
                        text.next32(&mut ut);
                    } else {
                        text.next32(&mut ut);
                        let maiyamok_index = text.native_at(ut);
                        text.next32(&mut ut);
                        unit_word_length += text.native_at(ut) - maiyamok_index;
                    }
                }
            } else {
                ut = text.index(current + unit_word_length);
            }
        }
        if unit_word_length > 0 {
            found_breaks.push(current + unit_word_length);
        }
    }
    // The last break is the range end, which the rules already have.
    if found_breaks.last().copied().unwrap_or(0) >= range_end {
        found_breaks.pop();
        words_found = words_found.wrapping_sub(1);
    }
    words_found.cast_signed()
}

// ---- CjkBreakEngine (dictbe.cpp) ----

const MAX_KATAKANA_LENGTH: usize = 8;
const MAX_KATAKANA_GROUP_LENGTH: i32 = 20;
const MAX_SNLP: u32 = 255;

fn katakana_cost(word_length: i32) -> u32 {
    const COST: [u32; MAX_KATAKANA_LENGTH + 1] = [8192, 984, 408, 240, 204, 252, 300, 372, 480];
    usize::try_from(word_length)
        .ok()
        .and_then(|l| COST.get(l))
        .copied()
        .unwrap_or(8192)
}

fn is_katakana(value: i32) -> bool {
    ((0x30A1..=0x30FE).contains(&value) && value != 0x30FB) || (0xFF66..=0xFF9F).contains(&value)
}

fn is_hangul_word(c: i32) -> bool {
    (0xAC00..=0xD7A3).contains(&c)
}

/// `fDigitOrOpenPunctuationOrAlphabetSet`: `[[:Nd:][:Pi:][:Ps:][:Alphabetic:]]`.
fn digit_or_open_punctuation_or_alphabet(c: i32) -> bool {
    u32::try_from(c).is_ok_and(|c| {
        matches!(uprops::char_type(c), 9 | 28 | 20) || uprops::has_binary_property(c, ALPHABETIC)
    })
}

/// `fClosePunctuationSet`: `[[:Pc:][:Pd:][:Pe:][:Pf:][:Po:]]`.
fn close_punctuation(c: i32) -> bool {
    u32::try_from(c).is_ok_and(|c| matches!(uprops::char_type(c), 22 | 19 | 21 | 29 | 23))
}

/// `fSkipSet`: ja.res's `extensions`, and each `[:Hiragana:]` character.
fn skip_set_contains(s: &[u16]) -> bool {
    static EXTENSIONS: OnceLock<HashSet<Vec<u16>>> = OnceLock::new();
    let ext = EXTENSIONS.get_or_init(|| {
        include_str!("data/ja_extensions.txt")
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| l.encode_utf16().collect())
            .collect()
    });
    if ext.contains(s) {
        return true;
    }
    let mut i = 0;
    let c = u16_next32(s, &mut i);
    i == s.len() && u32::try_from(c).is_ok_and(|c| uprops::script(c) == script::HIRAGANA)
}

/// `UnicodeString::char32At()`.
fn u16_char32_at(s: &[u16], i: usize) -> i32 {
    let Some(&u) = s.get(i) else {
        return 0xFFFF;
    };
    let u32_ = i32::from(u);
    if (0xD800..0xDC00).contains(&u) {
        if let Some(&t) = s.get(i + 1) {
            if (0xDC00..0xE000).contains(&t) {
                return ((u32_ - 0xD800) << 10) + (i32::from(t) - 0xDC00) + 0x10000;
            }
        }
    } else if (0xDC00..0xE000).contains(&u) && i > 0 {
        let l = s[i - 1];
        if (0xD800..0xDC00).contains(&l) {
            return ((i32::from(l) - 0xD800) << 10) + (u32_ - 0xDC00) + 0x10000;
        }
    }
    u32_
}

/// `UnicodeString::moveIndex32()`, forward or back, pinned to the string.
fn u16_move_index32(s: &[u16], mut i: usize, delta: i32) -> usize {
    i = i.min(s.len());
    if delta > 0 {
        for _ in 0..delta {
            if i >= s.len() {
                break;
            }
            let lead = (0xD800..0xDC00).contains(&s[i]);
            i += 1;
            if lead && s.get(i).is_some_and(|t| (0xDC00..0xE000).contains(t)) {
                i += 1;
            }
        }
    } else {
        for _ in 0..delta.unsigned_abs() {
            if i == 0 {
                break;
            }
            i -= 1;
            if (0xDC00..0xE000).contains(&s[i]) && i > 0 && (0xD800..0xDC00).contains(&s[i - 1]) {
                i -= 1;
            }
        }
    }
    i
}

/// `utext_next32()` on a UTF-16 `UText`.
fn u16_next32(s: &[u16], i: &mut usize) -> i32 {
    if *i >= s.len() {
        return SENTINEL;
    }
    let c = u16_char32_at(s, *i);
    if (0xDC00..0xE000).contains(&s[*i]) && c > 0xFFFF {
        // On a trail unit of a pair: utext_next32 reads the unit alone.
        *i += 1;
        return i32::from(s[*i - 1]);
    }
    *i = u16_move_index32(s, *i, 1);
    c
}

fn append_cp(s: &mut Vec<u16>, c: i32) {
    match u32::try_from(c).ok().and_then(char::from_u32) {
        Some(ch) => s.extend_from_slice(ch.encode_utf16(&mut [0; 2])),
        None => s.push(u16::try_from(c).unwrap_or(0xFFFD)),
    }
}

/// `Normalizer2::hasBoundaryBefore()` for NFKC: the character's
/// decomposition starts with a starter that does not combine backward.
fn nfkc_has_boundary_before(c: i32) -> bool {
    let Some(c) = u32::try_from(c).ok() else {
        return true;
    };
    let mut buf = Vec::new();
    append_cp(&mut buf, c.cast_signed());
    let d = norm::normalize(Form::Nfkd, &buf);
    let mut i = 0;
    let first = u16_next32(&d, &mut i);
    let Ok(first) = u32::try_from(first) else {
        return false;
    };
    norm::combining_class(first) == 0 && !norm::combines_backward(Form::Nfkc, first)
}

/// `maxWordSize` of `CjkBreakEngine::divideUpDictionaryRange()`.
const MAX_WORD_SIZE: i32 = 20;

/// `CjkBreakEngine::divideUpDictionaryRange()` for Chinese and Japanese.
#[allow(clippy::too_many_lines)]
fn cjk_divide(
    text: &Text,
    range_start: i32,
    range_end: i32,
    found_breaks: &mut Vec<i32>,
    phrase: bool,
) -> i32 {
    if range_start >= range_end {
        return 0;
    }
    // The range as UTF-16, with the native index of each unit.
    let mut in_string: Vec<u16> = Vec::new();
    let mut input_map: Vec<i32> = Vec::new();
    let mut ut = text.index(range_start);
    let limit = range_end.min(text.native_length());
    while text.native_at(ut) < limit {
        let native_position = text.native_at(ut);
        let c = text.next32(&mut ut);
        append_cp(&mut in_string, c);
        while input_map.len() < in_string.len() {
            input_map.push(native_position);
        }
    }
    input_map.push(limit);
    // NFKC, keeping the map: each normalized fragment maps to its source.
    if !norm::is_normalized(Form::Nfkc, &in_string) {
        let mut normalized_input: Vec<u16> = Vec::new();
        let mut normalized_map: Vec<i32> = Vec::new();
        let mut src_i = 0;
        while src_i < in_string.len() {
            let mut fragment: Vec<u16> = Vec::new();
            let fragment_start_i = src_i;
            let mut c = u16_char32_at(&in_string, src_i);
            loop {
                append_cp(&mut fragment, c);
                src_i = u16_move_index32(&in_string, src_i, 1);
                if src_i == in_string.len() {
                    break;
                }
                c = u16_char32_at(&in_string, src_i);
                if nfkc_has_boundary_before(c) {
                    break;
                }
            }
            normalized_input.extend(norm::normalize(Form::Nfkc, &fragment));
            let fragment_original_start = input_map.get(fragment_start_i).copied().unwrap_or(0);
            while normalized_map.len() < normalized_input.len() {
                normalized_map.push(fragment_original_start);
            }
        }
        let native_end = input_map.get(in_string.len()).copied().unwrap_or(limit);
        normalized_map.push(native_end);
        input_map = normalized_map;
        in_string = normalized_input;
    }
    // Map by code point instead of by unit.
    let mut num_code_pts = 0usize;
    {
        let mut i = 0;
        while i < in_string.len() {
            i = u16_move_index32(&in_string, i, 1);
            num_code_pts += 1;
        }
    }
    if num_code_pts != in_string.len() {
        let mut cp_idx = 0;
        let mut unit_idx = 0;
        loop {
            let v = input_map.get(unit_idx).copied().unwrap_or(0);
            if let Some(slot) = input_map.get_mut(cp_idx) {
                *slot = v;
            }
            cp_idx += 1;
            if unit_idx == in_string.len() {
                break;
            }
            unit_idx = u16_move_index32(&in_string, unit_idx, 1);
        }
    }
    let n = num_code_pts;
    let mut best_snlp: Vec<u32> = vec![u32::MAX; n + 1];
    best_snlp[0] = 0;
    let mut prev: Vec<i32> = vec![-1; n + 1];
    let dict = Kind::Cjk.dictionary();
    let mut m = Matches::default();
    let mut ix = 0usize;
    let mut is_prev_katakana = false;
    for i in 0..n {
        if best_snlp[i] != u32::MAX {
            let mut pos = ix;
            let (count, _) = dict.matches(
                i32::try_from(ix).unwrap_or(0),
                || {
                    let c = u16_next32(&in_string, &mut pos);
                    (c != SENTINEL).then(|| (c, i32::try_from(pos).unwrap_or(0)))
                },
                MAX_WORD_SIZE,
                n,
                &mut m,
            );
            let mut cands: Vec<(i32, u32)> = m
                .cp_lengths
                .iter()
                .zip(&m.values)
                .take(count)
                .map(|(&l, &v)| (l, v.cast_unsigned()))
                .collect();
            if (count == 0 || m.cp_lengths.first() != Some(&1))
                && !is_hangul_word(u16_char32_at(&in_string, ix))
            {
                cands.push((1, MAX_SNLP));
            }
            for &(len, value) in &cands {
                let new_snlp = best_snlp[i].wrapping_add(value);
                let ln_j_i = usize::try_from(len).unwrap_or(0) + i;
                if ln_j_i < best_snlp.len() && new_snlp < best_snlp[ln_j_i] {
                    best_snlp[ln_j_i] = new_snlp;
                    prev[ln_j_i] = i32::try_from(i).unwrap_or(0);
                }
            }
            let is_kata = is_katakana(u16_char32_at(&in_string, ix));
            let mut katakana_run_length: i32 = 1;
            if !is_prev_katakana && is_kata {
                let mut j = u16_move_index32(&in_string, ix, 1);
                while j < in_string.len()
                    && katakana_run_length < MAX_KATAKANA_GROUP_LENGTH
                    && is_katakana(u16_char32_at(&in_string, j))
                {
                    j = u16_move_index32(&in_string, j, 1);
                    katakana_run_length += 1;
                }
                if katakana_run_length < MAX_KATAKANA_GROUP_LENGTH {
                    let new_snlp = best_snlp[i].wrapping_add(katakana_cost(katakana_run_length));
                    let to = i + usize::try_from(katakana_run_length).unwrap_or(0);
                    if to < best_snlp.len() && new_snlp < best_snlp[to] {
                        best_snlp[to] = new_snlp;
                        prev[to] = i32::try_from(i).unwrap_or(0);
                    }
                }
            }
            is_prev_katakana = is_kata;
        }
        ix = u16_move_index32(&in_string, ix, 1);
    }
    // The boundaries, last first, as code point indices.
    let n_i32 = i32::try_from(n).unwrap_or(0);
    let prev_of = |i: i32| {
        usize::try_from(i)
            .ok()
            .and_then(|i| prev.get(i))
            .copied()
            .unwrap_or(-1)
    };
    let mut t_boundary: Vec<i32> = Vec::new();
    if best_snlp[n] == u32::MAX {
        t_boundary.push(n_i32);
    } else if phrase {
        t_boundary.push(n_i32);
        let mut prev_idx = n_i32;
        let mut i = prev_of(n_i32);
        while i > 0 {
            let cu = |k: i32| u16_move_index32(&in_string, 0, k);
            let code_unit_idx = cu(i);
            let prev_code_unit_idx = cu(prev_idx);
            prev_idx = i;
            let word = in_string
                .get(code_unit_idx..prev_code_unit_idx)
                .unwrap_or(&[]);
            if !skip_set_contains(word)
                && (!is_katakana(u16_char32_at(
                    &in_string,
                    u16_move_index32(&in_string, code_unit_idx, -1),
                )) || !is_katakana(u16_char32_at(&in_string, code_unit_idx)))
            {
                t_boundary.push(i);
            }
            i = prev_of(i);
        }
    } else {
        let mut i = n_i32;
        while i > 0 {
            t_boundary.push(i);
            i = prev_of(i);
        }
    }
    if found_breaks.last().is_none_or(|&b| b < range_start) {
        t_boundary.push(0);
    }
    let mut prev_utext_pos = -1;
    let mut corrected_num_breaks = 0;
    for &cp_pos in t_boundary.iter().rev() {
        let utext_pos = usize::try_from(cp_pos)
            .ok()
            .and_then(|p| input_map.get(p))
            .copied()
            .unwrap_or(0);
        if utext_pos > prev_utext_pos
            && (utext_pos != range_start
                || (phrase
                    && utext_pos > 0
                    && close_punctuation(text.current32(text.index(utext_pos - 1)))))
        {
            found_breaks.push(utext_pos);
            corrected_num_breaks += 1;
        }
        prev_utext_pos = utext_pos;
    }
    // The range end is the rules' boundary already (in phrase breaking,
    // unless a digit, opening punctuation or letter follows).
    let next_char = text.current32(text.index(range_end));
    if found_breaks.last() == Some(&range_end)
        && (!phrase || !digit_or_open_punctuation_or_alphabet(next_char))
    {
        found_breaks.pop();
        corrected_num_breaks -= 1;
    }
    corrected_num_breaks
}
