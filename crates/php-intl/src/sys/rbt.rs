// Derived from ICU 74.2 icu4c/source/i18n/rbt.cpp (handleTransliterate),
// i18n/rbt_set.cpp (TransliterationRuleSet), i18n/rbt_rule.cpp
// (TransliterationRule), i18n/strmatch.cpp (StringMatcher), i18n/quant.cpp
// (Quantifier), i18n/strrepl.cpp (StringReplacer), i18n/funcrepl.cpp
// (FunctionReplacer), common/uniset.cpp (UnicodeSet::matches) and
// common/util.cpp (ICU_Utility::appendToRule).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1999-2015, International Business Machines
//   Corporation and others.  All Rights Reserved.
//   Copyright (C) 1999-2011, International Business Machines
//   Corporation and others.  All Rights Reserved.
//   Copyright (c) 2001-2012, International Business Machines Corporation
//   and others.  All Rights Reserved.
//   Copyright (c) 2002-2012, International Business Machines Corporation
//   and others.  All Rights Reserved.
//   Copyright (c) 2001-2011, International Business Machines
//   Corporation and others.  All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! Rule sets of `Transliterator`: ICU's engine over the rules as ICU4X's
//! data and compiler hold them (`icu_experimental`'s own engine tries every
//! rule at every character, and never ends on a rule that matches nothing).
//!
//! The rules stay where they are, for CLDR's in the program's constant data.
//! What is made of them is an [`Index`], when a text first needs it: which
//! rules can match at a character.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::fmt;
use std::rc::Rc;

use icu_collections::codepointinvliststringlist::CodePointInversionListAndStringList;
use icu_experimental::transliterate::provider::{
    FunctionCall, Rule, RuleULE, Segment, SimpleId, TransliteratorRulesV1, VarTable,
};
use icu_provider::prelude::zerofrom::ZeroFrom;
use icu_provider::DataPayload;
use zerovec::{vecs::Index32, VarZeroSlice};

use super::uset::{code_point, is_white_space, push_code_point, Points};
use super::utrans::{self, Step};

/// `U_ETHER`, as ICU4X writes the `$` in a set: the places before and after
/// the text.
const ETHER: &str = "\u{FFFF}";

/// A text on its way through a step, which goes from the start of a run to
/// its end: what is before the place it is at, and what comes after. The
/// text around the run is there to be seen, not to be changed.
#[derive(Debug)]
pub struct Text<'a> {
    /// The text up to the place, with what the step has written.
    pub left: Vec<u16>,
    /// The rest starts at `right[at]`.
    pub right: Cow<'a, [u16]>,
    pub at: usize,
    /// How much of `right` is after the run.
    pub after: usize,
    /// How far back a step may go, in `left`.
    pub base: usize,
}

impl<'a> Text<'a> {
    /// All of `text`, as one run.
    pub fn new(text: &'a [u16]) -> Self {
        Self {
            left: Vec::with_capacity(text.len() + text.len() / 4 + 8),
            right: Cow::Borrowed(text),
            at: 0,
            after: 0,
            base: 0,
        }
    }

    /// Where the run ends in `right`.
    pub fn limit(&self) -> usize {
        self.right.len() - self.after
    }

    /// Goes on to `right[to]`, over text that stays.
    pub fn keep_to(&mut self, to: usize) {
        self.left.extend_from_slice(&self.right[self.at..to]);
        self.at = to;
    }

    /// Goes `n` units back.
    pub fn back(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        if n > self.at {
            // As much room again as there is text, so that it's seldom made.
            let room = n + self.right.len();
            let mut right = Vec::with_capacity(room + self.right.len() - self.at);
            right.resize(room, 0);
            right.extend_from_slice(&self.right[self.at..]);
            self.right = Cow::Owned(right);
            self.at = room;
        }
        let from = self.left.len() - n;
        let to = self.at - n;
        self.right.to_mut()[to..self.at].copy_from_slice(&self.left[from..]);
        self.left.truncate(from);
        self.at = to;
    }
}

/// The length of the character that ends `text`, in units.
pub fn last_len(text: &[u16]) -> usize {
    match text {
        [.., 0xD800..=0xDBFF, 0xDC00..=0xDFFF] => 2,
        [_, ..] => 1,
        [] => 0,
    }
}

/// What a private use character in a pattern or an output stands for.
enum Variable<'a> {
    /// Another piece of pattern or output.
    Text(&'a str),
    /// A pattern from `.0` to `.1` times.
    Repeat(usize, usize, &'a str),
    /// A pattern whose match the output may ask for.
    Segment(usize, &'a str),
    Set(usize),
    /// `&id(...)`.
    Call(usize),
    /// `$1`.
    Reference(usize),
    /// `|`, or `|` so many characters after or before the output.
    Cursor,
    CursorAfter(usize),
    CursorBefore(usize),
    Start,
    End,
}

/// The rules of a rule set.
struct Rules {
    data: DataPayload<TransliteratorRulesV1>,
    /// The number each kind of variable starts at, in the order of
    /// [`Rules::variable`].
    kinds: [usize; 9],
    /// The transliterators that outputs call.
    calls: Vec<Step>,
    /// Whether the rule set is one the thread keeps.
    kept: bool,
}

impl Rules {
    fn variable(&self, c: char) -> Option<Variable<'_>> {
        if !VarTable::ENCODE_RANGE.contains(&c) {
            return None;
        }
        match c {
            VarTable::RESERVED_PURE_CURSOR => return Some(Variable::Cursor),
            VarTable::RESERVED_ANCHOR_START => return Some(Variable::Start),
            VarTable::RESERVED_ANCHOR_END => return Some(Variable::End),
            _ => {}
        }
        let n = u32::from(c) as usize - VarTable::BASE as usize;
        let kind = self.kinds.partition_point(|&start| start <= n) - 1;
        let n = n - self.kinds[kind];
        let table = &self.data.get().variable_table;
        Some(match kind {
            0 => Variable::Text(table.compounds.get(n)?),
            1 => Variable::Repeat(0, 1, table.quantifiers_opt.get(n)?),
            2 => Variable::Repeat(0, usize::MAX, table.quantifiers_kleene.get(n)?),
            3 => Variable::Repeat(1, usize::MAX, table.quantifiers_kleene_plus.get(n)?),
            4 => {
                let segment = Segment::zero_from(table.segments.get(n)?);
                match segment.content {
                    Cow::Borrowed(s) => Variable::Segment(segment.idx.into(), s),
                    Cow::Owned(_) => return None,
                }
            }
            5 => Variable::Set(n),
            6 => Variable::Call(n),
            7 => Variable::CursorAfter(n + 1),
            8 if n < usize::from(table.max_right_placeholder_count) => {
                Variable::CursorBefore(n + 1)
            }
            _ => Variable::Reference(n - usize::from(table.max_right_placeholder_count)),
        })
    }

    fn set(&self, n: usize) -> Option<CodePointInversionListAndStringList<'_>> {
        let set = self.data.get().variable_table.unicode_sets.get(n)?;
        Some(CodePointInversionListAndStringList::zero_from(set))
    }

    /// What a text that matches `pattern` starts with.
    fn first(&self, pattern: &str) -> First {
        let Some(c) = pattern.chars().next() else {
            return First::Any;
        };
        match self.variable(c) {
            None => First::Char(u32::from(c)),
            Some(
                Variable::Text(s) | Variable::Segment(_, s) | Variable::Repeat(1, usize::MAX, s),
            ) => self.first(s),
            Some(Variable::Set(n)) => First::Set(n),
            Some(_) => First::Any,
        }
    }
}

/// What a match of a rule starts with.
#[derive(Clone, Copy)]
enum First {
    Char(u32),
    Set(usize),
    Any,
}

impl First {
    const SET: u32 = 0x8000_0000;
    const ANY: u32 = u32::MAX;

    /// As one number, of which there are as many as rules.
    fn pack(self) -> u32 {
        match self {
            Self::Char(c) => c,
            Self::Set(n) => u32::try_from(n).map_or(Self::ANY, |n| Self::SET | n),
            Self::Any => Self::ANY,
        }
    }

    fn unpack(n: u32) -> Self {
        match n {
            Self::ANY => Self::Any,
            n if n & Self::SET != 0 => Self::Set((n & !Self::SET) as usize),
            c => Self::Char(c),
        }
    }
}

/// `TransliterationRuleSet`'s index: for each value of a character's low
/// bits, the rules that can match there, in their order.
struct Index {
    first: Box<[u32]>,
    /// Where each bin starts in `rules`, and where the last one ends.
    bins: Box<[u32]>,
    rules: Box<[u16]>,
    /// The characters below U+0100 at which some rule can match.
    latin: [u64; 4],
}

/// From how many rules on the index has more bins: `Han-Latin` has one with
/// a set for each syllable, so that a bin of 256 holds a hundred of them.
const MANY_RULES: usize = 1200;

impl Index {
    fn new(rules: &Rules, group: &VarZeroSlice<RuleULE, Index32>) -> Self {
        let bins = if group.len() < MANY_RULES { 256 } else { 4096 };
        let first: Box<[u32]> = group
            .iter()
            .map(|rule| {
                let rule = Rule::zero_from(rule);
                let start = if rule.key.is_empty() {
                    &rule.post
                } else {
                    &rule.key
                };
                rules.first(start).pack()
            })
            .collect();
        let mut latin = [0; 4];
        let mut hits: Vec<(u16, u16)> = Vec::with_capacity(first.len());
        // The last rule put in each bin: it goes there once.
        let mut last = vec![usize::MAX; bins];
        #[allow(clippy::cast_possible_truncation)] // less than 2^16 bins and rules
        for (n, &start) in first.iter().enumerate() {
            let mut range = |lo: u32, hi: u32| {
                for c in lo..=hi.min(0xFF) {
                    latin[(c >> 6) as usize] |= 1 << (c & 63);
                }
                let hi = hi.min(lo.saturating_add(bins as u32 - 1));
                for bin in (lo..=hi).map(|c| c as usize & (bins - 1)) {
                    if last[bin] != n {
                        last[bin] = n;
                        hits.push((bin as u16, n as u16));
                    }
                }
            };
            match First::unpack(start) {
                First::Char(c) => range(c, c),
                First::Any => range(0, 0x10_FFFF),
                First::Set(set) => {
                    let Some(set) = rules.set(set) else {
                        continue;
                    };
                    for r in set.code_points().iter_ranges() {
                        range(*r.start(), *r.end());
                    }
                    for c in set.strings().iter().filter_map(|s| s.chars().next()) {
                        range(u32::from(c), u32::from(c));
                    }
                }
            }
        }
        // By bin, and in a bin in the order of the rules.
        hits.sort_by_key(|h| h.0);
        let mut starts = vec![0; bins + 1];
        for &(bin, _) in &hits {
            starts[usize::from(bin) + 1] += 1;
        }
        for bin in 0..bins {
            starts[bin + 1] += starts[bin];
        }
        Self {
            first,
            bins: starts.into(),
            rules: hits.iter().map(|h| h.1).collect(),
            latin,
        }
    }

    fn bytes(&self) -> usize {
        size_of::<Self>() + 4 * (self.first.len() + self.bins.len()) + 2 * self.rules.len()
    }

    /// Whether no rule can match at `u`; for a unit from U+0100 on, false.
    fn passes(&self, u: u16) -> bool {
        u < 0x100 && self.latin[usize::from(u >> 6)] >> (u & 63) & 1 == 0
    }

    fn rules_at(&self, c: u32) -> &[u16] {
        let bin = c as usize & (self.bins.len() - 2);
        &self.rules[self.bins[bin] as usize..self.bins[bin + 1] as usize]
    }
}

/// What a rule matches as one string, the text before it included.
#[derive(Default)]
struct Pattern {
    text: String,
    /// Where the text to replace starts and how long it is, in bytes.
    key: usize,
    len: usize,
    /// Whether it has a `^`, and a `$`.
    anchors: (bool, bool),
}

impl Pattern {
    fn new(rules: &Rules, rule: &Rule<'_>) -> Self {
        let mut it = Self::default();
        it.push(rules, &rule.ante);
        it.key = it.text.len();
        it.push(rules, &rule.key);
        it.len = it.text.len() - it.key;
        it.push(rules, &rule.post);
        it
    }

    fn push(&mut self, rules: &Rules, part: &str) {
        for c in part.chars() {
            match rules.variable(c) {
                Some(Variable::Text(s)) => self.push(rules, s),
                Some(Variable::Start) => self.anchors.0 = true,
                Some(Variable::End) => self.anchors.1 = true,
                _ => self.text.push(c),
            }
        }
    }

    /// Where the index of ICU has the rule, for one that starts with a
    /// character.
    fn bin(&self) -> u16 {
        let first = self.text[self.key..].encode_utf16().next();
        first.map_or(0, |u| u & 0xFF)
    }

    /// `TransliterationRule::masks()`: whether this rule matches wherever
    /// `other` does. As in ICU, two sets are different if written twice.
    fn hides(&self, other: &Self) -> bool {
        let (before, after) = self.text.as_bytes().split_at(self.key);
        let (before2, after2) = other.text.as_bytes().split_at(other.key);
        if !after2.starts_with(after) || !before2.ends_with(before) {
            return false;
        }
        if after.len() < after2.len() {
            return true;
        }
        self.len <= other.len
            && (before.len() < before2.len()
                || self.anchors == other.anchors
                || self.anchors == (false, false)
                || other.anchors == (true, true))
    }
}

/// A rule as text: `ICU_Utility::appendToRule()`.
#[derive(Default)]
struct Written {
    text: String,
    /// What goes between quotes.
    quoted: String,
}

impl Written {
    /// `TransliterationRule::toRule()`; `None` for what can't be told from
    /// the rule as ICU4X holds it: sets, calls and a `|` with `@`.
    fn rule(rules: &Rules, rule: &Rule<'_>, (start, end): (bool, bool)) -> Option<String> {
        let [ante, key, post] = [&rule.ante, &rule.key, &rule.post].map(|s| Self::part(rules, s));
        let (ante, post) = (ante?, post?);
        let braces = !ante.is_empty() || !post.is_empty();
        let mut it = Self::default();
        it.text.extend(start.then_some('^'));
        it.literal(&ante);
        it.text.extend(braces.then_some('{'));
        it.literal(&key?);
        it.text.extend(braces.then_some('}'));
        it.literal(&post);
        it.text.extend(end.then_some('$'));
        it.literal(" > ");
        it.literal(&Self::part(rules, &rule.replacer)?);
        it.literal(";");
        Some(it.text)
    }

    /// `StringMatcher::toPattern()`, `StringReplacer::toReplacerPattern()`.
    fn part(rules: &Rules, part: &str) -> Option<String> {
        let mut it = Self::default();
        it.push(rules, part)?;
        it.literal("");
        Some(it.text)
    }

    fn push(&mut self, rules: &Rules, part: &str) -> Option<()> {
        let mut chars = part.chars();
        while let Some(c) = chars.next() {
            let inner = |s| Self::part(rules, s);
            match rules.variable(c) {
                None => self.character(c),
                Some(Variable::Text(s)) => self.push(rules, s)?,
                Some(Variable::Repeat(0, 1, s)) => self.literal(&(inner(s)? + "?")),
                Some(Variable::Repeat(0, _, s)) => self.literal(&(inner(s)? + "*")),
                Some(Variable::Repeat(_, _, s)) => self.literal(&(inner(s)? + "+")),
                Some(Variable::Segment(_, s)) => self.literal(&format!("({})", inner(s)?)),
                Some(Variable::Reference(n)) => self.literal(&format!(" ${n} ")),
                // At the end, where it is anyway, ICU doesn't write it.
                Some(Variable::Cursor) if chars.as_str().is_empty() => {}
                Some(Variable::Cursor) => self.literal("|"),
                Some(Variable::Start | Variable::End) => {}
                Some(_) => return None,
            }
        }
        Some(())
    }

    /// Text that isn't to be quoted; what is waiting goes before it.
    fn literal(&mut self, s: &str) {
        let mut quoted = self.quoted.as_str();
        while let Some(rest) = quoted.strip_prefix("''") {
            self.text.push_str("\\'");
            quoted = rest;
        }
        let mut after = 0;
        while let Some(rest) = quoted.strip_suffix("''") {
            after += 1;
            quoted = rest;
        }
        if !quoted.is_empty() {
            self.text.extend(["'", quoted, "'"]);
        }
        self.text.push_str(&"\\'".repeat(after));
        self.quoted.clear();
        for c in s.chars() {
            if c != ' ' || !(self.text.is_empty() || self.text.ends_with(' ')) {
                self.text.push(c);
            }
        }
    }

    /// A character that stands for itself.
    fn character(&mut self, c: char) {
        let special = c.is_ascii_graphic() && !c.is_ascii_alphanumeric();
        let space = u16::try_from(u32::from(c)).is_ok_and(is_white_space);
        if self.quoted.is_empty() && matches!(c, '\'' | '\\') {
            self.text.extend(['\\', c]);
        } else if !self.quoted.is_empty() || special || space {
            self.quoted.push(c);
            self.quoted.extend((c == '\'').then_some(c));
        } else {
            self.text.push(c);
        }
    }
}

/// The most rules of a group that an [`Index`] holds.
pub const MAX_RULES: usize = 0xFFFF;

/// The rules of a rule set between two `::id;`: one pass over the text.
pub struct Group {
    rules: Rc<Rules>,
    number: usize,
    index: OnceCell<Index>,
}

/// The matches of a rule's segments: whether on the left, from, to.
type Segments = Vec<Option<(bool, usize, usize)>>;

/// Where a rule leaves the place, if not after its output.
enum Cursor {
    End,
    /// In the output.
    At(usize),
    After(usize),
    Before(usize),
}

impl fmt::Debug for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Group({})", self.number)
    }
}

impl Group {
    fn rules(&self) -> Option<&VarZeroSlice<RuleULE, Index32>> {
        self.rules.data.get().rule_group_list.get(self.number)
    }

    /// The check of `TransliterationRuleSet::freeze()`: whether a rule never
    /// gets its turn, as an earlier one matches wherever it does; both as
    /// ICU writes them, the earlier one first. ICU's own rule sets have
    /// none, and ICU refuses rules that do.
    pub fn hidden_rule(&self) -> Option<(String, String)> {
        let rules = self.rules().filter(|_| !self.rules.kept)?;
        let all: Vec<_> = rules
            .iter()
            .map(|rule| Pattern::new(&self.rules, &Rule::zero_from(rule)))
            .collect();
        let pairs = (0..all.len()).flat_map(|a| (a + 1..all.len()).map(move |b| (a, b)));
        // ICU looks through its bins one by one.
        let (a, b) = pairs
            .filter(|&(a, b)| all[a].hides(&all[b]))
            .min_by_key(|&(_, b)| all[b].bin())?;
        let write = |n: usize| {
            let rule = Rule::zero_from(rules.get(n)?);
            Written::rule(&self.rules, &rule, all[n].anchors)
        };
        Some(write(a).zip(write(b)).unwrap_or_default())
    }

    fn index(&self) -> &Index {
        self.index.get_or_init(|| {
            // As all of a transliterator, it isn't the script's memory.
            let index = php_memlimit::persistent(|| {
                self.rules()
                    .map_or_else(|| unreachable!(), |g| Index::new(&self.rules, g))
            });
            if self.rules.kept {
                utrans::keeps(index.bytes());
            }
            index
        })
    }

    /// Whether no rule can match in `run`; it may be false all the same.
    pub fn leaves(&self, run: &[u16]) -> bool {
        // An index isn't made for a text without a character.
        run.is_empty() || {
            let index = self.index();
            run.iter().all(|&u| index.passes(u))
        }
    }

    /// `RuleBasedTransliterator::handleTransliterate()`: at each place the
    /// first rule that matches, else on by a character, and no more often
    /// than 16 times the length of the run: a rule may match nothing, or
    /// what it writes.
    pub fn apply(&self, text: &mut Text<'_>) {
        let Some(rules) = self.rules() else {
            return;
        };
        let index = self.index();
        let most = (text.limit() - text.at).saturating_mul(16);
        let mut count = 0;
        let (mut segments, mut output) = (Segments::new(), Vec::new());
        while count <= most {
            let limit = text.limit();
            let same = text.right[text.at..limit]
                .iter()
                .take(most - count + 1)
                .take_while(|&&u| index.passes(u))
                .count();
            text.keep_to(text.at + same);
            count += same;
            if text.at >= limit || count > most {
                break;
            }
            let Some((c, n)) = code_point(&text.right, text.at) else {
                break;
            };
            if !self.replace(rules, index, c, text, &mut segments, &mut output) {
                text.keep_to((text.at + n).min(limit));
            }
            count += 1;
        }
        text.keep_to(text.limit());
    }

    /// `TransliterationRuleSet::transliterate()`, where the text goes on
    /// with `c`: whether a rule matched.
    fn replace(
        &self,
        rules: &VarZeroSlice<RuleULE, Index32>,
        index: &Index,
        c: u32,
        text: &mut Text<'_>,
        segments: &mut Segments,
        output: &mut Vec<u16>,
    ) -> bool {
        for &n in index.rules_at(c) {
            let n = usize::from(n);
            match First::unpack(index.first[n]) {
                First::Char(first) if first != c => continue,
                First::Set(set) => {
                    let set = self.rules.set(set);
                    if !set.is_some_and(|s| s.contains32(c) || s.has_strings()) {
                        continue;
                    }
                }
                _ => {}
            }
            let Some(rule) = rules.get(n) else {
                continue;
            };
            let rule = Rule::zero_from(rule);
            segments.clear();
            let around = Around {
                rules: &self.rules,
                left: &text.left,
                right: &text.right[text.at..],
            };
            let mut start = text.left.len();
            if !around.backward(&rule.ante, &mut start, segments) {
                continue;
            }
            let mut pos = 0;
            if !around.forward(&rule.key, &mut pos, text.limit() - text.at, segments) {
                continue;
            }
            let key = pos;
            if !around.forward(&rule.post, &mut pos, around.right.len(), segments) {
                continue;
            }
            output.clear();
            let mut cursor = Cursor::End;
            around.write(&rule.replacer, segments, output, &mut cursor);
            // The place may go no further back than the match, and no
            // further on.
            let first = start.max(text.base);
            let last = (text.at + pos).min(text.limit());
            text.left.extend_from_slice(output);
            text.at += key;
            match cursor {
                Cursor::End => {}
                Cursor::At(n) => text.back(output.len() - n),
                Cursor::After(n) => {
                    for _ in 0..n {
                        match code_point(&text.right, text.at) {
                            Some((_, n)) if text.at < last => text.keep_to(text.at + n),
                            _ => break,
                        }
                    }
                }
                Cursor::Before(n) => {
                    let mut to = text.left.len() - output.len();
                    for _ in 0..n {
                        to -= last_len(&text.left[..to]);
                        if to <= first {
                            break;
                        }
                    }
                    text.back(text.left.len() - to.max(first));
                }
            }
            return true;
        }
        false
    }
}

/// The text around the place where a rule is tried.
struct Around<'a> {
    rules: &'a Rules,
    left: &'a [u16],
    right: &'a [u16],
}

impl Around<'_> {
    /// Whether `pattern` matches the text from `right[pos]` on, which goes
    /// to `limit`; `pos` moves past it.
    fn forward(
        &self,
        pattern: &str,
        pos: &mut usize,
        limit: usize,
        segments: &mut Segments,
    ) -> bool {
        let mut at = *pos;
        for c in pattern.chars() {
            let matches = match self.rules.variable(c) {
                None => match code_point(&self.right[..limit], at) {
                    Some((t, n)) if t == u32::from(c) => {
                        at += n;
                        true
                    }
                    _ => false,
                },
                Some(Variable::Text(s)) => self.forward(s, &mut at, limit, segments),
                Some(Variable::Repeat(min, max, s)) => {
                    let mut count = 0;
                    while count < max {
                        let from = at;
                        if !self.forward(s, &mut at, limit, segments) {
                            break;
                        }
                        count += 1;
                        if at == from {
                            break;
                        }
                    }
                    count >= min
                }
                Some(Variable::Segment(n, s)) => {
                    let from = at;
                    self.forward(s, &mut at, limit, segments) && {
                        *segment(segments, n) = Some((false, from, at));
                        true
                    }
                }
                Some(Variable::Set(n)) => match self.set_at(n, &self.right[at..limit], false) {
                    Some(n) => {
                        at += n;
                        true
                    }
                    None => false,
                },
                Some(Variable::Start) => at == 0 && self.left.is_empty(),
                Some(Variable::End) => at == self.right.len(),
                Some(_) => false,
            };
            if !matches {
                return false;
            }
        }
        *pos = at;
        true
    }

    /// Whether `pattern` matches the text that ends before `left[pos]`;
    /// `pos` moves to its start.
    fn backward(&self, pattern: &str, pos: &mut usize, segments: &mut Segments) -> bool {
        let mut at = *pos;
        for c in pattern.chars().rev() {
            let matches = match self.rules.variable(c) {
                None => {
                    let from = at - last_len(&self.left[..at]);
                    match code_point(&self.left[..at], from) {
                        Some((t, _)) if t == u32::from(c) => {
                            at = from;
                            true
                        }
                        _ => false,
                    }
                }
                Some(Variable::Text(s)) => self.backward(s, &mut at, segments),
                Some(Variable::Repeat(min, max, s)) => {
                    let mut count = 0;
                    while count < max {
                        let from = at;
                        if !self.backward(s, &mut at, segments) {
                            break;
                        }
                        count += 1;
                        if at == from {
                            break;
                        }
                    }
                    count >= min
                }
                Some(Variable::Segment(n, s)) => {
                    let to = at;
                    self.backward(s, &mut at, segments) && {
                        // Of several matches the rightmost counts.
                        segment(segments, n).get_or_insert((true, at, to));
                        true
                    }
                }
                Some(Variable::Set(n)) => match self.set_at(n, &self.left[..at], true) {
                    Some(n) => {
                        at -= n;
                        true
                    }
                    None => false,
                },
                Some(Variable::Start) => at == 0,
                Some(Variable::End) => at == self.left.len() && self.right.is_empty(),
                Some(_) => false,
            };
            if !matches {
                return false;
            }
        }
        *pos = at;
        true
    }

    /// `UnicodeSet::matches()`: how much a set takes of the start of a
    /// text, or of its end: the longest of its strings, else a character.
    /// Where there is no text it takes the place as such, if it has a `$`.
    fn set_at(&self, n: usize, text: &[u16], end: bool) -> Option<usize> {
        let set = self.rules.set(n)?;
        if text.is_empty() {
            return set.contains_str(ETHER).then_some(0);
        }
        if set.has_strings() {
            let there = |s: &&str| {
                if end {
                    let mut units = text.iter().rev().copied();
                    let units = &mut units;
                    s.chars().rev().all(|c| {
                        let mut buf = [0; 2];
                        let c = c.encode_utf16(&mut buf);
                        c.iter().rev().all(|&u| units.next() == Some(u))
                    })
                } else {
                    let mut units = text.iter().copied();
                    s.encode_utf16().all(|u| units.next() == Some(u))
                }
            };
            let longest = set
                .strings()
                .iter()
                .filter(there)
                .map(|s| s.encode_utf16().count())
                .max();
            if let Some(n @ 1..) = longest {
                return Some(n);
            }
        }
        let from = if end { text.len() - last_len(text) } else { 0 };
        let (c, n) = code_point(text, from)?;
        set.contains32(c).then_some(n)
    }

    /// `StringReplacer::replace()`: appends an output.
    fn write(&self, output: &str, segments: &Segments, out: &mut Vec<u16>, cursor: &mut Cursor) {
        for c in output.chars() {
            match self.rules.variable(c) {
                None => push_code_point(out, u32::from(c)),
                Some(Variable::Text(s)) => self.write(s, segments, out, cursor),
                Some(Variable::Reference(n)) => {
                    if let Some(&Some((left, from, to))) = segments.get(n) {
                        let text = if left { self.left } else { self.right };
                        out.extend_from_slice(&text[from..to]);
                    }
                }
                Some(Variable::Call(n)) => {
                    // `FunctionReplacer::replace()`: it sees nothing around.
                    let Some(step) = self.rules.calls.get(n) else {
                        continue;
                    };
                    let calls = &self.rules.data.get().variable_table.function_calls;
                    let Some(call) = calls.get(n).map(FunctionCall::zero_from) else {
                        continue;
                    };
                    let mut argument = Vec::new();
                    self.write(&call.arg, segments, &mut argument, &mut Cursor::End);
                    let mut text = Text::new(&argument);
                    step.apply(&mut text);
                    out.extend_from_slice(&text.left);
                }
                Some(Variable::Cursor) => *cursor = Cursor::At(out.len()),
                Some(Variable::CursorAfter(n)) => *cursor = Cursor::After(n),
                Some(Variable::CursorBefore(n)) => *cursor = Cursor::Before(n),
                Some(_) => {}
            }
        }
    }
}

fn segment(segments: &mut Segments, n: usize) -> &mut Option<(bool, usize, usize)> {
    if segments.len() <= n {
        segments.resize(n + 1, None);
    }
    &mut segments[n]
}

/// The passes of a rule set, without the filter it brings along, which
/// comes apart; `None` when one it calls for doesn't exist. `names` are the
/// ids of [`super::rbt_pars::named_id`]; `kept` says that the thread keeps it.
pub fn steps(
    data: DataPayload<TransliteratorRulesV1>,
    names: &[String],
    kept: bool,
) -> Option<(Option<Points>, Step)> {
    let set = data.get();
    let filter = Points::of(&set.filter);
    let table = &set.variable_table;
    let mut kinds = [
        0,
        table.compounds.len(),
        table.quantifiers_opt.len(),
        table.quantifiers_kleene.len(),
        table.quantifiers_kleene_plus.len(),
        table.segments.len(),
        table.unicode_sets.len(),
        table.function_calls.len(),
        table.max_left_placeholder_count.into(),
    ];
    for i in 1..kinds.len() {
        kinds[i] += kinds[i - 1];
    }
    let calls = table
        .function_calls
        .iter()
        .map(|call| Step::called(&FunctionCall::zero_from(call).translit, names))
        .collect::<Option<Vec<_>>>()?;
    let rules = Rc::new(Rules {
        data,
        kinds,
        calls,
        kept,
    });
    let set = rules.data.get();
    let mut steps = Vec::new();
    for (number, ids) in set.id_group_list.iter().enumerate() {
        let called = ids.iter().map(|id| SimpleId::zero_from(id));
        let block = called.map(|id| Step::called(&id, names));
        let block = block.collect::<Option<Vec<_>>>()?;
        if !block.is_empty() {
            // ICU reads a block of ids as one compound id, in which a filter
            // before the first is that of all.
            let first = ids.iter().next().map(|id| SimpleId::zero_from(id));
            let filter = first.and_then(|id| Points::of(&id.filter));
            steps.push(Step::all(block).filtered(filter));
        }
        match set.rule_group_list.get(number).map(VarZeroSlice::len) {
            None | Some(0) => {}
            Some(1..=MAX_RULES) => steps.push(Step::Group(Rc::new(Group {
                rules: Rc::clone(&rules),
                number,
                index: OnceCell::new(),
            }))),
            Some(_) => return None,
        }
    }
    Some((filter, Step::all(steps)))
}
