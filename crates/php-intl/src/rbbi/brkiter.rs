// Derived from ICU 74.2 icu4c/source/common/brkiter.cpp (makeInstance,
// buildInstance) and rbbi.cpp and rbbi_cache.cpp (first, last, next,
// previous, following, preceding, isBoundary, getRuleStatus).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2015, International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (C) 1999-2016 International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! `ubrk_open()` for the character, word, line, sentence and title
//! kinds, on ICU 74.2's own compiled rules ([`super::Rules`]).
//!
//! Which rules a locale selects, and the valid and actual locales, come
//! from ICU 74.2's `brkitr` bundles; the iterator is
//! [`super::cache::RuleBased`].

use std::borrow::Cow;

use std::sync::Arc;

use super::cache::RuleBased;
pub use super::cache::DONE;
use super::filtered::{self, Exceptions};
use super::{Rules, Text};
use crate::icu4x::locale_fallback;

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

/// A locale ID split as ICU's `Locale` holds it: the base name and the
/// keywords (lower-cased keys).  After one separator just before the
/// `@` ("en_@ss=standard"), ICU reads the keywords as a variant, so
/// there are none.
fn split_keywords(id: &str) -> (String, Vec<(String, String)>) {
    let (base, mut kw) = id.split_once('@').unwrap_or((id, ""));
    let sep = |c: char| c == '_' || c == '-';
    let mut tail = base.chars().rev();
    if tail.next().is_some_and(sep) && !tail.next().is_some_and(sep) {
        kw = "";
    }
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
    /// The rule file.
    file: &'static str,
    /// `@ss=standard` on a sentence instance, when
    /// `FilteredBreakIteratorBuilder::createInstance()` succeeds: the
    /// iterator is ICU's filtered one ([`Exceptions`]).
    filtered: bool,
    /// The bundle whose `exceptions/SentenceBreak` it suppresses breaks
    /// after (`None`: the builder ICU leaves empty for a locale that
    /// falls back to root).
    exceptions: Option<&'static str>,
    /// `fIsPhraseBreaking`: the type is a `_phrase` one.
    phrase: bool,
    valid: String,
    actual: String,
}

impl Resolved {
    /// Whether the instance is ICU's `SimpleFilteredSentenceBreakIterator`
    /// (PHP's plain `IntlBreakIterator` class), not a rule-based one.
    #[must_use]
    pub fn is_filtered(&self) -> bool {
        self.filtered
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
    // makeInstance(): FilteredBreakIteratorBuilder::createInstance()
    // opens the brkitr bundle of the base name.  When that falls back to
    // root (U_USING_DEFAULT_WARNING), the builder stays empty; otherwise
    // it needs exceptions/SentenceBreak in the bundle chain, and fails
    // (no filtering) without one, as it does for root itself.
    let ss_standard = kind == 3 && keywords.iter().any(|(k, v)| k == "ss" && v == "standard");
    let requested_root = matches!(base.as_str(), "" | "root" | "und");
    let (filtered, exceptions) = match &valid {
        _ if !ss_standard || requested_root => (false, None),
        None => (true, None),
        Some(_) => match chain
            .iter()
            .find_map(|b| filtered::BUNDLES.iter().copied().find(|e| *e == b.as_str()))
        {
            Some(e) => (true, Some(e)),
            None => (false, None),
        },
    };
    let root_empty = |s: String| if s == "root" { String::new() } else { s };
    Some(Resolved {
        file,
        filtered,
        exceptions,
        phrase: ty.contains("phrase"),
        valid: root_empty(valid.unwrap_or_default()),
        actual: root_empty(actual),
    })
}

/// A break iterator over UTF-8 text: ICU's `RuleBasedBreakIterator`,
/// or for `@ss=standard` its `SimpleFilteredSentenceBreakIterator` over
/// one, with the locales `makeInstance()` gave it.
#[derive(Debug)]
pub struct BreakIterator {
    rb: RuleBased,
    /// The filtered iterator's exceptions, shared by its clones.
    filter: Option<Arc<Exceptions>>,
    valid: String,
    actual: String,
}

impl Clone for BreakIterator {
    /// `clone()`: see [`RuleBased::clone_icu`].
    fn clone(&self) -> Self {
        Self {
            rb: self.rb.clone_icu(),
            filter: self.filter.clone(),
            valid: self.valid.clone(),
            actual: self.actual.clone(),
        }
    }
}

impl BreakIterator {
    /// Open a resolved instance.
    #[must_use]
    pub fn open(r: &Resolved) -> Option<Self> {
        let rules = Rules::builtin(r.file)?;
        Some(Self {
            rb: RuleBased::new(rules, r.phrase),
            filter: r.filtered.then(|| Exceptions::for_bundle(r.exceptions)),
            valid: r.valid.clone(),
            actual: r.actual.clone(),
        })
    }

    /// Whether this is ICU's `SimpleFilteredSentenceBreakIterator`.
    #[must_use]
    pub fn is_filtered(&self) -> bool {
        self.filter.is_some()
    }

    /// `operator==` once the texts are known to be the same source: a
    /// filtered iterator equals only itself (never another object), a
    /// rule-based one another on the same rules in the same state.
    #[must_use]
    pub fn equals(&self, other: &Self) -> bool {
        self.filter.is_none() && other.filter.is_none() && self.rb.equals(&other.rb)
    }

    /// `new RuleBasedBreakIterator(compiledRules, length, status)`.
    ///
    /// # Errors
    /// ICU's error for compiled rules it refuses.
    pub fn from_binary(rules: &[u8]) -> Result<Self, crate::error::UErrorCode> {
        let rules = Rules::from_binary(Cow::Owned(rules.to_vec()))?;
        Ok(Self {
            rb: RuleBased::new(rules, false),
            filter: None,
            valid: String::new(),
            actual: String::new(),
        })
    }

    /// The compiled rules (`getBinaryRules()`).
    #[must_use]
    pub fn binary_rules(&self) -> &[u8] {
        self.rb.rules().binary()
    }

    /// `setText()`: the text, and the iterator at its start.
    pub fn set_text(&mut self, text: &[u8]) {
        self.rb.set_text(Text::new(text));
    }

    /// `first()`.
    pub fn first(&mut self) -> i32 {
        self.rb.first()
    }

    /// `last()`.
    pub fn last(&mut self) -> i32 {
        self.rb.last()
    }

    /// `next()`: `DONE` at the end.
    pub fn next_boundary(&mut self) -> i32 {
        match &self.filter {
            Some(f) => f.next(&mut self.rb),
            None => self.rb.next_boundary(),
        }
    }

    /// `next(n)`.
    pub fn next_n(&mut self, n: i32) -> i32 {
        match &self.filter {
            Some(f) => f.next_n(&mut self.rb, n),
            None => self.rb.next_n(n),
        }
    }

    /// `previous()`: `DONE` at the start.
    pub fn previous(&mut self) -> i32 {
        match &self.filter {
            Some(f) => f.previous(&mut self.rb),
            None => self.rb.previous(),
        }
    }

    /// `current()`.
    #[must_use]
    pub fn current(&self) -> i32 {
        self.rb.current()
    }

    /// `following(offset)`.
    pub fn following(&mut self, offset: i32) -> i32 {
        match &self.filter {
            Some(f) => f.following(&mut self.rb, offset),
            None => self.rb.following(offset),
        }
    }

    /// `preceding(offset)`.
    pub fn preceding(&mut self, offset: i32) -> i32 {
        match &self.filter {
            Some(f) => f.preceding(&mut self.rb, offset),
            None => self.rb.preceding(offset),
        }
    }

    /// `isBoundary(offset)`.
    pub fn is_boundary(&mut self, offset: i32) -> bool {
        match &self.filter {
            Some(f) => f.is_boundary(&mut self.rb, offset),
            None => self.rb.is_boundary(offset),
        }
    }

    /// `getRuleStatus()`.
    #[must_use]
    pub fn rule_status(&self) -> i32 {
        self.rb.rule_status()
    }

    /// `getRuleStatusVec()`.
    #[must_use]
    pub fn rule_status_vec(&self) -> Vec<i32> {
        self.rb.rule_status_vec()
    }

    /// `getLocaleID()`: 0 actual, 1 valid.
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
        b.set_text(text.as_bytes());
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
        assert_eq!(loc(4, "en"), " / en");
        // @ss=standard: filtered when the builder succeeds
        // (/usr/bin/php8.5: the class is IntlBreakIterator).
        let filtered = |l: &str| {
            let r = resolve(3, l).unwrap();
            (r.is_filtered(), r.exceptions)
        };
        assert_eq!(filtered("en_US@ss=standard"), (true, Some("en")));
        assert_eq!(filtered("en_US_POSIX@ss=standard"), (true, Some("en")));
        assert_eq!(filtered("de_CH@SS=standard"), (true, Some("de")));
        assert_eq!(filtered("pt_BR@ss=standard"), (true, Some("pt")));
        assert_eq!(filtered("xx@ss=standard"), (true, None));
        assert_eq!(filtered("und_US@ss=standard"), (true, None));
        assert_eq!(filtered("en__@ss=standard"), (true, Some("en")));
        for l in [
            "en@ss=STANDARD",
            "el@ss=standard",
            "fi@ss=standard",
            "zh_Hant_TW@ss=standard",
            "root@ss=standard",
            "@ss=standard",
            "und@ss=standard",
            "en_@ss=standard",
            "en-@ss=standard",
            "en_US_@ss=standard",
        ] {
            assert_eq!(filtered(l), (false, None), "{l}");
        }
        assert!(!resolve(1, "en@ss=standard").unwrap().is_filtered());
        // One separator before '@' drops lw too.
        assert!(resolve(2, "ja@lw=phrase").unwrap().phrase);
        assert!(!resolve(2, "ja_@lw=phrase").unwrap().phrase);
        assert!(resolve(2, "ja__@lw=phrase").unwrap().phrase);
    }

    /// Boundaries, statuses and navigation as `/usr/bin/php8.5` gives them.
    #[test]
    fn navigation_matches_icu74() {
        let mut word = open(1, "en", "Hello, world 42 \u{e9}t\u{e9}!");
        assert_eq!(
            all(&mut word),
            [
                (0, 0),
                (5, 200),
                (6, 0),
                (7, 0),
                (12, 200),
                (13, 0),
                (15, 100),
                (16, 0),
                (21, 200),
                (22, 0)
            ]
        );
        assert_eq!(word.following(3), 5);
        assert_eq!(word.preceding(5), 0);
        assert_eq!(word.preceding(0), DONE);
        assert_eq!(word.current(), 0);
        assert!(!word.is_boundary(3));
        assert_eq!(word.current(), 5);
        assert!(word.is_boundary(6));
        assert_eq!(word.following(22), DONE);
        assert_eq!(word.current(), 22);
        assert_eq!(word.last(), 22);
        assert_eq!(word.next_boundary(), DONE);
        assert_eq!(word.preceding(100), 22);
        // mid-character offsets move to the character's start
        assert_eq!(word.following(17), 21);
        assert!(!word.is_boundary(17));
        assert_eq!(word.current(), 21);
        let mut line = open(2, "en", "ab cd\nef");
        assert_eq!(all(&mut line), [(0, 0), (3, 0), (6, 100), (8, 0)]);
        let mut sent = open(3, "en", "One. Two?\nThree");
        assert_eq!(all(&mut sent), [(0, 0), (5, 0), (10, 0), (15, 100)]);
        let mut chr = open(0, "en", "ae\u{301}");
        assert_eq!(all(&mut chr), [(0, 0), (1, 0), (4, 0)]);
        let mut title = open(4, "en", "hello wORLD");
        assert_eq!(all(&mut title), [(0, 0), (6, 0), (11, 0)]);
        // After DONE at the start, next() reads the cache without clearing
        // the done flag.
        // (/usr/bin/php8.5: done.php)
        let mut chr = open(0, "en", "abc");
        assert_eq!((chr.previous(), chr.next_n(2), chr.current()), (DONE, 2, 2));
        chr.set_text(b"abc");
        chr.next_boundary();
        assert_eq!((chr.previous(), chr.previous()), (0, DONE));
        assert_eq!((chr.next_n(2), chr.current()), (DONE, 1));
        assert_eq!((chr.next_boundary(), chr.current()), (DONE, 2));
        assert_eq!((chr.next_boundary(), chr.current()), (DONE, 3));
        assert_eq!((chr.next_boundary(), chr.current()), (DONE, 3));
        let mut copy = chr.clone();
        assert_eq!(copy.current(), 3);
        assert_eq!(
            (copy.next_boundary(), copy.previous(), copy.previous()),
            (DONE, 2, 1)
        );
    }

    /// `operator==` over one source text, and what a clone keeps, as
    /// `/usr/bin/php8.5` gives them (beq.php, la.php).
    #[test]
    fn equality_and_clones_match_icu74() {
        let mut orig = open(1, "en", "xxx def");
        let mut other = open(1, "en", "xxx def");
        assert!(orig.equals(&other));
        orig.next_boundary();
        assert!(!orig.equals(&other));
        other.next_boundary();
        assert!(orig.equals(&other));
        let mut copy = orig.clone();
        assert!(copy.equals(&orig));
        // Same position, but ICU's UText was left elsewhere.
        copy.first();
        copy.next_boundary();
        assert!(!copy.equals(&orig));
        orig.following(1);
        copy.following(1);
        assert!(copy.equals(&orig));
        orig.is_boundary(5);
        copy.is_boundary(5);
        assert!(!copy.equals(&orig));
        orig.last();
        copy.first();
        copy.last();
        assert!(copy.equals(&orig));
        assert!(open(1, "de", "xxx def").equals(&open(1, "en", "xxx def")));
        // A filtered iterator equals only itself.
        let filt = open(3, "en@ss=standard", "Mr. Smith. Hi");
        assert!(!filt.clone().equals(&filt));
        // A clone does not keep fIsPhraseBreaking.
        let mut phrase = open(2, "ja@lw=phrase", "สวัสดี中文((42a?!42テキストé'é😀");
        let mut phrase_copy = phrase.clone();
        assert_eq!(
            (phrase_copy.next_boundary(), phrase.next_boundary()),
            (31, 24)
        );
    }
}
