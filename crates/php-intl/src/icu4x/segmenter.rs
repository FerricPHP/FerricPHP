// Derived from ICU 74.2 icu4c/source/common/brkiter.cpp (makeInstance,
// buildInstance), rbbi.cpp and rbbi_cache.cpp (first, last, next,
// previous, following, preceding, isBoundary, getRuleStatus), and the
// rule status values of data/brkitr/rules/word.txt, line.txt and sent.txt.
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2015, International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (C) 1999-2016 International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! `ubrk_open(UBRK_CHARACTER | UBRK_WORD | UBRK_LINE | UBRK_SENTENCE, …)`
//! on ICU4X's segmenters.
//!
//! ICU4X segments forward only, so the boundaries of the whole text are
//! found when it is set, and ICU's `RuleBasedBreakIterator` navigation is
//! rebuilt over that list.  ICU4X's word types are None, Number and
//! Letter; ICU's rule status values (word: 0, 100 number, 200 letter, 400
//! kana or ideographic; line: 0 soft, 100 hard; sentence: 0 terminated,
//! 100 separated) are derived from them and from the characters before
//! the boundary.  Grapheme clusters are ours ([`crate::brk`]).
//!
//! Which rules apply, and the valid and actual locales, come from ICU
//! 74.2's `brkitr` bundles.

use icu_locale_core::{langid, LanguageIdentifier};
use icu_segmenter::options::{
    LineBreakOptions, LineBreakStrictness, SentenceBreakInvariantOptions, SentenceBreakOptions,
    WordBreakInvariantOptions, WordBreakOptions, WordType,
};
use icu_segmenter::{LineSegmenter, SentenceSegmenter, WordSegmenter};

use super::locale_fallback;
use crate::brk::{self, Graphemes};
use crate::uprops;

/// `UBRK_DONE`.
pub const DONE: i32 = -1;

/// The rules a `brkitr` bundle names, as ICU4X can run them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Engine {
    Grapheme,
    Word {
        fi_sv: bool,
    },
    Line {
        strictness: LineBreakStrictness,
        ja_zh: bool,
    },
    Sentence {
        el: bool,
    },
}

/// ICU 74.2's `brkitr` bundles: each one's `boundaries` entries, with the
/// rule file each names.
static BUNDLES: &[(&str, &[(&str, &str)])] = &[
    ("el", &[("sentence", "sent_el")]),
    ("en_US_POSIX", &[("word", "word_POSIX")]),
    ("fi", &[("word", "word_fi_sv")]),
    ("ja", CJ_PHRASE),
    ("ko", CJ_PHRASE),
    (
        "root",
        &[
            ("grapheme", "char"),
            ("line", "line"),
            ("line_loose", "line_loose"),
            ("line_normal", "line_normal"),
            ("line_strict", "line"),
            ("sentence", "sent"),
            ("title", "title"),
            ("word", "word"),
        ],
    ),
    ("sv", &[("word", "word_fi_sv")]),
    ("zh", CJ),
    ("zh_Hant", CJ),
];

/// The other bundles: they exist (so they are the valid locale) but add
/// no `boundaries` entries.
static EMPTY_BUNDLES: &[&str] = &["de", "en", "en_US", "es", "fr", "it", "pt", "ru"];

const CJ: &[(&str, &str)] = &[
    ("line", "line_cj"),
    ("line_loose", "line_loose_cj"),
    ("line_normal", "line_normal_cj"),
    ("line_strict", "line_cj"),
];

const CJ_PHRASE: &[(&str, &str)] = &[
    ("line", "line_normal"),
    ("line_loose", "line_loose_cj"),
    ("line_loose_phrase", "line_loose_phrase_cj"),
    ("line_normal", "line_normal_cj"),
    ("line_normal_phrase", "line_normal_phrase_cj"),
    ("line_phrase", "line_phrase_cj"),
    ("line_strict", "line_cj"),
    ("line_strict_phrase", "line_phrase_cj"),
];

fn entries(bundle: &str) -> Option<&'static [(&'static str, &'static str)]> {
    BUNDLES
        .iter()
        .find(|(b, _)| *b == bundle)
        .map(|(_, e)| *e)
        .or_else(|| EMPTY_BUNDLES.contains(&bundle).then_some(&[][..]))
}

/// The rules of a `brkitr` rule file on ICU4X, or `None` where ICU4X has
/// no counterpart (`title`).  ICU4X has no `word_POSIX` tailoring and no
/// phrase-based (`lw=phrase`) line breaking: those run the plain rules.
fn engine(file: &str) -> Option<Engine> {
    let line = |strictness, ja_zh| Engine::Line { strictness, ja_zh };
    Some(match file {
        "char" => Engine::Grapheme,
        "word" | "word_POSIX" => Engine::Word { fi_sv: false },
        "word_fi_sv" => Engine::Word { fi_sv: true },
        "line" => line(LineBreakStrictness::Strict, false),
        "line_loose" => line(LineBreakStrictness::Loose, false),
        "line_normal" => line(LineBreakStrictness::Normal, false),
        "line_cj" | "line_phrase_cj" => line(LineBreakStrictness::Strict, true),
        "line_loose_cj" | "line_loose_phrase_cj" => line(LineBreakStrictness::Loose, true),
        "line_normal_cj" | "line_normal_phrase_cj" => line(LineBreakStrictness::Normal, true),
        "sent" => Engine::Sentence { el: false },
        "sent_el" => Engine::Sentence { el: true },
        _ => return None,
    })
}

/// A locale ID split as ICU's `Locale` holds it: the base name and the
/// keywords (lower-cased keys).
fn split_keywords(id: &str) -> (String, Vec<(String, String)>) {
    let (base, kw) = id.split_once('@').unwrap_or((id, ""));
    let mut base = base.replace('-', "_");
    // Case of each subtag, as uloc_getName() leaves it.
    let mut out = Vec::new();
    for (i, s) in base.split('_').enumerate() {
        out.push(match (i, s.len()) {
            (0, _) => s.to_ascii_lowercase(),
            (1, 4) => {
                let mut t = s.to_ascii_lowercase();
                t[..1].make_ascii_uppercase();
                t
            }
            _ => s.to_ascii_uppercase(),
        });
    }
    base = out.join("_");
    while base.ends_with('_') {
        base.pop();
    }
    let keywords = kw
        .split(';')
        .filter_map(|item| {
            let (k, v) = item.split_once('=')?;
            Some((k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        })
        .collect();
    (base, keywords)
}

/// What `BreakIterator::makeInstance()` resolves a kind and locale to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    engine: Option<Engine>,
    valid: String,
    actual: String,
}

impl Resolved {
    /// Whether ICU4X can run these rules (`false`: title instances and
    /// filtered sentence instances, `@ss=standard`).
    #[must_use]
    pub fn supported(&self) -> bool {
        self.engine.is_some()
    }
}

/// The `brkitr` type `makeInstance()` looks up for a kind, or `None` for
/// a kind it rejects.
fn type_name(kind: i32, language: &str, keywords: &[(String, String)]) -> Option<String> {
    let kw = |k: &str| {
        keywords
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    };
    Some(match kind {
        0 => "grapheme".to_owned(),
        1 => "word".to_owned(),
        2 => {
            let mut t = "line".to_owned();
            if let Some(v @ ("strict" | "normal" | "loose")) = kw("lb") {
                t.push('_');
                t.push_str(v);
            }
            if (language == "ja" || language == "ko") && kw("lw") == Some("phrase") {
                t.push_str("_phrase");
            }
            t
        }
        3 => "sentence".to_owned(),
        4 => "title".to_owned(),
        _ => return None,
    })
}

/// Resolve `ubrk_open(kind, locale)`.  Locales print as ICU's do, root
/// as the empty string.
#[must_use]
pub fn resolve(kind: i32, locale: &str) -> Option<Resolved> {
    let (base, keywords) = split_keywords(locale);
    let language = base.split('_').next().unwrap_or("");
    let ty = type_name(kind, language, &keywords)?;
    let valid = locale_fallback::first_existing(&base, |n| entries(n).is_some());
    // The bundle chain from the valid locale: truncation, then root.
    let mut chain = Vec::new();
    if let Some(v) = &valid {
        let mut cur = v.clone();
        loop {
            if entries(&cur).is_some() {
                chain.push(cur.clone());
            }
            match cur.rfind('_') {
                Some(i) => cur.truncate(i),
                None => break,
            }
        }
    }
    chain.push("root".to_owned());
    let (actual, file) = chain.iter().find_map(|b| {
        entries(b)?
            .iter()
            .find(|(t, _)| *t == ty)
            .map(|(_, f)| (b.clone(), *f))
    })?;
    let filtered = kind == 3 && keywords.iter().any(|(k, v)| k == "ss" && v == "standard");
    let root_empty = |s: String| if s == "root" { String::new() } else { s };
    Some(Resolved {
        engine: if filtered { None } else { engine(file) },
        valid: root_empty(valid.unwrap_or_default()),
        actual: root_empty(actual),
    })
}

/// Where UTF-8 text `s` puts a code point start at or before `i`, as
/// `utext_setNativeIndex()` moves an index (`i` clamped to the text).
fn cp_start(s: &[u8], i: usize) -> usize {
    let i = i.min(s.len());
    if i == s.len() || s[i] & 0xC0 != 0x80 {
        return i;
    }
    for back in 1..=3 {
        let Some(p) = i.checked_sub(back) else { break };
        let lead = s[p];
        if lead & 0xC0 == 0x80 {
            continue;
        }
        let len = match lead {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => return i,
        };
        if back >= len {
            return i;
        }
        // The bytes from the lead to `i` must be a valid prefix.
        let ok = s[p + 1..=i].iter().enumerate().all(|(k, &b)| {
            let (lo, hi) = match (k, lead) {
                (0, 0xE0) => (0xA0, 0xBF),
                (0, 0xED) => (0x80, 0x9F),
                (0, 0xF0) => (0x90, 0xBF),
                (0, 0xF4) => (0x80, 0x8F),
                _ => (0x80, 0xBF),
            };
            (lo..=hi).contains(&b)
        });
        return if ok { p } else { i };
    }
    i
}

/// Decode the code points of `s[from..to]` as ICU's UTF-8 `UText` does
/// (each ill-formed sequence one U+FFFD).
fn chars(s: &[u8], from: usize, to: usize) -> Vec<u32> {
    String::from_utf8_lossy(&s[from..to])
        .chars()
        .map(u32::from)
        .collect()
}

/// `u_getIntPropertyValue()` of ICU 74.2, for the statuses.
fn prop(c: u32, which: i32) -> i32 {
    uprops::int_property_value(c, which)
}

const UCHAR_IDEOGRAPHIC: i32 = 17;
const UCHAR_LINE_BREAK: i32 = 0x1008;
const UCHAR_SCRIPT: i32 = 0x100A;
const UCHAR_SENTENCE_BREAK: i32 = 0x1013;
const UCHAR_WORD_BREAK: i32 = 0x1014;

/// word.txt's {400}: a word with Katakana, Hiragana or Ideographic
/// characters.
fn kana_or_ideo(c: u32) -> bool {
    const HIRAGANA: i32 = 20;
    const KATAKANA: i32 = 22;
    const WB_KATAKANA: i32 = 3;
    let sc = prop(c, UCHAR_SCRIPT);
    sc == HIRAGANA
        || sc == KATAKANA
        || prop(c, UCHAR_WORD_BREAK) == WB_KATAKANA
        || prop(c, UCHAR_IDEOGRAPHIC) != 0
}

fn word_status(s: &[u8], from: usize, to: usize, ty: WordType) -> i32 {
    match ty {
        WordType::Number => 100,
        WordType::Letter => {
            if chars(s, from, to).into_iter().any(kana_or_ideo) {
                400
            } else {
                200
            }
        }
        _ => 0,
    }
}

/// line.txt's {100}: a break after BK, CR, LF or NL.
fn line_status(s: &[u8], to: usize) -> i32 {
    const BK: i32 = 6;
    const CR: i32 = 10;
    const LF: i32 = 17;
    const NL: i32 = 29;
    let from = to.saturating_sub(4);
    match chars(s, cp_start(s, from), to).last() {
        Some(&c) if matches!(prop(c, UCHAR_LINE_BREAK), BK | CR | LF | NL) => 100,
        _ => 0,
    }
}

/// sent.txt's {100}: a sentence that ends at a separator or the end of
/// the text without terminal punctuation.
fn sentence_status(s: &[u8], from: usize, to: usize, el: bool) -> i32 {
    const ATERM: i32 = 1;
    const CLOSE: i32 = 2;
    const FORMAT: i32 = 3;
    const SEP: i32 = 7;
    const SP: i32 = 8;
    const STERM: i32 = 9;
    const CR: i32 = 11;
    const EXTEND: i32 = 12;
    const LF: i32 = 13;
    let cs = chars(s, from, to);
    let sb = |c: u32| {
        if el && (c == 0x3B || c == 0x37E) {
            STERM
        } else {
            prop(c, UCHAR_SENTENCE_BREAK)
        }
    };
    let mut j = cs.len();
    if j > 0 && sb(cs[j - 1]) == LF {
        j -= 1;
        if j > 0 && sb(cs[j - 1]) == CR {
            j -= 1;
        }
    } else if j > 0 && matches!(sb(cs[j - 1]), SEP | CR) {
        j -= 1;
    }
    while j > 0 && matches!(sb(cs[j - 1]), SP | CLOSE | EXTEND | FORMAT) {
        j -= 1;
    }
    if j > 0 && matches!(sb(cs[j - 1]), STERM | ATERM) {
        0
    } else {
        100
    }
}

static FI: LanguageIdentifier = langid!("fi");
static EL: LanguageIdentifier = langid!("el");
static JA: LanguageIdentifier = langid!("ja");

/// The boundaries of `s` and the rule status of each.
fn segment(engine: Engine, s: &[u8]) -> (Vec<i32>, Vec<i32>) {
    let to_i32 = |b: usize| i32::try_from(b).unwrap_or(i32::MAX);
    let mut bounds = vec![0];
    let mut statuses = vec![0];
    match engine {
        Engine::Grapheme => {
            let mut g = Graphemes::new_utf8(s);
            g.first();
            loop {
                let b = g.next_boundary();
                if b == brk::DONE {
                    break;
                }
                bounds.push(b);
                statuses.push(0);
            }
        }
        Engine::Word { fi_sv } => {
            let owned;
            let seg = if fi_sv {
                let mut o = WordBreakOptions::default();
                o.content_locale = Some(&FI);
                owned = WordSegmenter::try_new_dictionary(o).ok();
                owned.as_ref().map(WordSegmenter::as_borrowed)
            } else {
                None
            }
            .unwrap_or_else(|| WordSegmenter::new_dictionary(WordBreakInvariantOptions::default()));
            let mut it = seg.segment_utf8(s);
            let mut prev = 0;
            while let Some(b) = it.next() {
                if b == 0 {
                    continue;
                }
                statuses.push(word_status(s, prev, b, it.word_type()));
                bounds.push(to_i32(b));
                prev = b;
            }
        }
        Engine::Line { strictness, ja_zh } => {
            let mut o = LineBreakOptions::default();
            o.strictness = Some(strictness);
            o.content_locale = ja_zh.then_some(&JA);
            let seg = LineSegmenter::new_dictionary(o);
            for b in seg.segment_utf8(s) {
                if b == 0 {
                    continue;
                }
                statuses.push(line_status(s, b));
                bounds.push(to_i32(b));
            }
        }
        Engine::Sentence { el } => {
            let owned;
            let seg = if el {
                let mut o = SentenceBreakOptions::default();
                o.content_locale = Some(&EL);
                owned = SentenceSegmenter::try_new(o).ok();
                owned.as_ref().map(SentenceSegmenter::as_borrowed)
            } else {
                None
            }
            .unwrap_or_else(|| SentenceSegmenter::new(SentenceBreakInvariantOptions::default()));
            let mut prev = 0;
            for b in seg.segment_utf8(s) {
                if b == 0 {
                    continue;
                }
                statuses.push(sentence_status(s, prev, b, el));
                bounds.push(to_i32(b));
                prev = b;
            }
        }
    }
    (bounds, statuses)
}

/// A break iterator over UTF-8 text, with ICU's navigation.
#[derive(Debug, Clone)]
pub struct BreakIterator {
    engine: Engine,
    valid: String,
    actual: String,
    text: std::sync::Arc<[u8]>,
    bounds: Vec<i32>,
    statuses: Vec<i32>,
    /// Index of the current boundary in `bounds`.
    idx: usize,
}

impl BreakIterator {
    /// Open a resolved instance (`None` when ICU4X cannot run it).
    #[must_use]
    pub fn open(r: &Resolved) -> Option<Self> {
        Some(Self {
            engine: r.engine?,
            valid: r.valid.clone(),
            actual: r.actual.clone(),
            text: std::sync::Arc::from(&[][..]),
            bounds: vec![0],
            statuses: vec![0],
            idx: 0,
        })
    }

    /// `ubrk_setUText()`: segment the text, and go to its start.
    pub fn set_text(&mut self, text: std::sync::Arc<[u8]>) {
        let (b, s) = segment(self.engine, &text);
        self.text = text;
        self.bounds = b;
        self.statuses = s;
        self.idx = 0;
    }

    fn len(&self) -> usize {
        self.text.len()
    }

    fn at(&mut self, idx: usize) -> i32 {
        self.idx = idx;
        self.bounds[idx]
    }

    /// `ubrk_first()`.
    pub fn first(&mut self) -> i32 {
        self.at(0)
    }

    /// `ubrk_last()`.
    pub fn last(&mut self) -> i32 {
        self.at(self.bounds.len() - 1)
    }

    /// `ubrk_next()`: `DONE` at the end, where the position stays.
    pub fn next_boundary(&mut self) -> i32 {
        if self.idx + 1 < self.bounds.len() {
            self.at(self.idx + 1)
        } else {
            DONE
        }
    }

    /// `ubrk_previous()`: `DONE` at the start.
    pub fn previous(&mut self) -> i32 {
        if self.idx > 0 {
            self.at(self.idx - 1)
        } else {
            DONE
        }
    }

    /// `ubrk_current()`.
    #[must_use]
    pub fn current(&self) -> i32 {
        self.bounds[self.idx]
    }

    fn adjust(&self, offset: i32) -> i32 {
        let o = usize::try_from(offset.max(0)).unwrap_or(0);
        i32::try_from(cp_start(&self.text, o)).unwrap_or(i32::MAX)
    }

    /// `ubrk_following()`: the first boundary after the offset.
    pub fn following(&mut self, offset: i32) -> i32 {
        if offset < 0 {
            return self.first();
        }
        let o = self.adjust(offset);
        let i = self.bounds.partition_point(|&b| b <= o);
        if i < self.bounds.len() {
            self.at(i)
        } else {
            self.at(self.bounds.len() - 1);
            DONE
        }
    }

    /// `ubrk_preceding()`: the last boundary before the offset.
    pub fn preceding(&mut self, offset: i32) -> i32 {
        if usize::try_from(offset).is_ok_and(|o| o > self.len()) {
            return self.last();
        }
        let o = self.adjust(offset);
        let i = self.bounds.partition_point(|&b| b < o);
        if i == 0 {
            self.at(0);
            DONE
        } else {
            self.at(i - 1)
        }
    }

    /// `ubrk_isBoundary()`: whether the offset is a boundary; if not, the
    /// iterator moves to the following one.
    pub fn is_boundary(&mut self, offset: i32) -> bool {
        if offset < 0 {
            self.first();
            return false;
        }
        let o = self.adjust(offset);
        let i = self.bounds.partition_point(|&b| b <= o) - 1;
        self.at(i);
        let result = self.bounds[i] == offset;
        if !result {
            self.next_boundary();
        }
        result
    }

    /// `ubrk_getRuleStatus()`.
    #[must_use]
    pub fn rule_status(&self) -> i32 {
        self.statuses[self.idx]
    }

    /// `ubrk_getRuleStatusVec()`: ICU's rules give one status each.
    #[must_use]
    pub fn rule_status_vec(&self) -> Vec<i32> {
        vec![self.rule_status()]
    }

    /// `ubrk_getLocaleByType()`: 0 actual, 1 valid.
    #[must_use]
    pub fn locale_by_type(&self, ty: i32) -> &str {
        if ty == 0 {
            &self.actual
        } else {
            &self.valid
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(kind: i32, loc: &str, text: &str) -> BreakIterator {
        let mut b = BreakIterator::open(&resolve(kind, loc).unwrap()).unwrap();
        b.set_text(std::sync::Arc::from(text.as_bytes()));
        b
    }

    fn all(b: &mut BreakIterator) -> Vec<(i32, i32)> {
        let mut v = vec![(b.first(), b.rule_status())];
        loop {
            let p = b.next_boundary();
            if p == DONE {
                return v;
            }
            v.push((p, b.rule_status()));
        }
    }

    /// Locales as `/usr/bin/php8.5` (ICU 74.2) reports them.
    #[test]
    fn locales_match_icu74() {
        let loc = |k, l: &str| {
            let r = resolve(k, l).unwrap();
            format!("{} / {}", r.actual, r.valid)
        };
        assert_eq!(loc(1, "pt"), " / pt");
        assert_eq!(loc(1, "en_US_POSIX"), "en_US_POSIX / en_US_POSIX");
        assert_eq!(loc(1, "xx"), " / ");
        assert_eq!(loc(1, "de_DE"), " / de");
        assert_eq!(loc(1, "ja_JP"), " / ja");
        assert_eq!(loc(1, "zh_TW"), " / zh_Hant");
        assert_eq!(loc(1, "fi"), "fi / fi");
        assert_eq!(loc(1, "sr_Latn"), " / ");
        assert_eq!(loc(1, "fr_CA"), " / fr");
        assert_eq!(loc(2, "ja"), "ja / ja");
        assert_eq!(loc(2, "zh_Hant_TW"), "zh_Hant / zh_Hant");
        assert_eq!(loc(2, "en_US_POSIX"), " / en_US_POSIX");
        assert_eq!(loc(2, "en@lb=loose"), " / en");
        assert_eq!(loc(2, "ja@lb=strict"), "ja / ja");
        assert_eq!(loc(3, "el"), "el / el");
        assert_eq!(loc(3, "pt"), " / pt");
        assert_eq!(loc(0, "zh_TW"), " / zh_Hant");
        assert!(!resolve(4, "en").unwrap().supported());
        assert!(!resolve(3, "en_US@ss=standard").unwrap().supported());
    }

    /// Boundaries and statuses as `/usr/bin/php8.5` reports them.
    #[test]
    fn navigation_matches_icu74() {
        let mut w = open(1, "en", "Hello, world 42 カタカナ 中文!");
        assert_eq!(
            all(&mut w),
            [
                (0, 0),
                (5, 200),
                (6, 0),
                (7, 0),
                (12, 200),
                (13, 0),
                (15, 100),
                (16, 0),
                (28, 400),
                (29, 0),
                (35, 400),
                (36, 0)
            ]
        );
        assert_eq!(w.following(3), 5);
        assert_eq!(w.preceding(5), 0);
        assert_eq!(w.preceding(0), DONE);
        assert_eq!(w.current(), 0);
        assert!(!w.is_boundary(3));
        assert_eq!(w.current(), 5);
        assert!(w.is_boundary(6));
        assert_eq!(w.following(36), DONE);
        assert_eq!(w.current(), 36);
        assert_eq!(w.last(), 36);
        assert_eq!(w.next_boundary(), DONE);
        assert_eq!(w.preceding(100), 36);
        // mid-character offsets move to the character's start
        assert_eq!(w.following(17), 28);
        let mut l = open(2, "en", "ab cd\nef");
        assert_eq!(all(&mut l), [(0, 0), (3, 0), (6, 100), (8, 0)]);
        let mut s = open(3, "en", "One. Two?\nThree");
        assert_eq!(all(&mut s), [(0, 0), (5, 0), (10, 0), (15, 100)]);
        let mut c = open(0, "en", "ae\u{301}");
        assert_eq!(all(&mut c), [(0, 0), (1, 0), (4, 0)]);
    }
}
