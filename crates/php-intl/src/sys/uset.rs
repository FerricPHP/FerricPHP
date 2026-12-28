// Derived from ICU 74.2 icu4c/source/common/uniset_props.cpp
// (UnicodeSet::applyPattern, resemblesPattern, applyPropertyPattern,
// applyPropertyAlias, mungeCharName), common/uniset.cpp (the set
// operations), common/ruleiter.cpp (RuleCharacterIterator) and
// common/ustring.cpp (u_unescapeAt).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1999-2014, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (C) 1999-2015, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (c) 2003-2011, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (C) 1998-2016, International Business Machines Corporation
//   and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's `UnicodeSet` patterns (`[a-z]`, `[[:L:]-[a]]`, `\p{Lu}`) over ICU
//! 74.2's property data: what `Spoofchecker::setAllowedChars()` takes and
//! what filters the parts of a transliterator's id. A set is parsed where
//! it stands in a longer text, as ICU's id parser needs it, and it is the
//! parser that says what is a set at all (`[a&b]` and `[z-a]` are not).

use icu_casemap::{CaseMapCloser, CaseMapper, ClosureSink};
use icu_collections::codepointinvlist::{CodePointInversionList, CodePointInversionListBuilder};

use super::tridpars::parse_identifier;
use crate::error::UErrorCode;
use crate::uprops;

/// `USET_IGNORE_SPACE`.
pub const IGNORE_SPACE: u32 = 1;
/// `USET_CASE_INSENSITIVE`.
const CASE_INSENSITIVE: u32 = 2;
/// `USET_ADD_CASE_MAPPINGS`.
const ADD_CASE_MAPPINGS: u32 = 4;
/// `USET_CASE_MASK`: both bits are `USET_SIMPLE_CASE_INSENSITIVE`.
const CASE_MASK: u32 = CASE_INSENSITIVE | ADD_CASE_MAPPINGS;

/// `U_MALFORMED_SET`.
const MALFORMED_SET: UErrorCode = UErrorCode(0x1_0002);
/// `U_MALFORMED_UNICODE_ESCAPE`.
const MALFORMED_UNICODE_ESCAPE: UErrorCode = UErrorCode(0x1_0004);
/// `U_UNDEFINED_VARIABLE`.
const UNDEFINED_VARIABLE: UErrorCode = UErrorCode(0x1_0012);

/// How deep sets nest (`MAX_DEPTH`).
const MAX_DEPTH: u32 = 100;
/// `U_ETHER`: what a `$` at the end of a set stands for, the place before
/// and after the text.
const ETHER: u32 = 0xFFFF;
/// The last code point.
const MAX: u32 = 0x10_FFFF;

/// A set: its code points, as sorted ranges that don't touch, and its
/// strings, sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnicodeSet {
    ranges: Vec<(u32, u32)>,
    strings: Vec<Vec<u16>>,
}

impl UnicodeSet {
    /// `uset_openEmpty()`.
    ///
    /// # Errors
    /// None; the `Result` keeps the shape of the ICU call.
    pub fn empty() -> Result<Self, UErrorCode> {
        Ok(Self::default())
    }

    /// `uset_applyPattern()`: the whole pattern must be one set, as
    /// `UnicodeSet::applyPattern()` requires (trailing white space is
    /// skipped under `USET_IGNORE_SPACE`).
    pub fn apply_pattern(&mut self, pattern: &[u16], options: u32, st: &mut UErrorCode) {
        if st.is_failure() {
            return;
        }
        let mut pos = 0;
        match Self::parse_at(pattern, &mut pos, options) {
            Ok(set) if pos == pattern.len() => *self = set,
            Ok(_) => *st = UErrorCode::ILLEGAL_ARGUMENT_ERROR,
            Err(e) => *st = e,
        }
    }

    /// The set that starts at `text[*pos]`; `pos` moves past it, and past
    /// the white space after it under `USET_IGNORE_SPACE`.
    ///
    /// # Errors
    /// What ICU's parser reports; `pos` stays where it was.
    pub fn parse_at(text: &[u16], pos: &mut usize, options: u32) -> Result<Self, UErrorCode> {
        Self::parse(text, pos, options, None)
    }

    /// [`Self::parse_at`] for a set that may hold variables.
    ///
    /// # Errors
    /// What ICU's parser reports; `pos` stays where it was.
    pub fn parse_with(
        text: &[u16],
        pos: &mut usize,
        options: u32,
        variables: &Variables<'_>,
    ) -> Result<Self, UErrorCode> {
        Self::parse(text, pos, options, Some(variables))
    }

    fn parse(
        text: &[u16],
        pos: &mut usize,
        options: u32,
        variables: Option<&Variables<'_>>,
    ) -> Result<Self, UErrorCode> {
        let mut chars = Chars {
            text,
            at: Place {
                pos: *pos,
                value: None,
            },
            skip_space: options & IGNORE_SPACE != 0,
            variables,
            values: Vec::new(),
            found: None,
        };
        let set = parse_set(&mut chars, options, 0)?;
        if chars.at.value.is_some() {
            return Err(MALFORMED_SET); // it ends within a variable's value
        }
        *pos = chars.at.pos;
        Ok(set)
    }

    /// `uset_compact()`: nothing to do.
    pub fn compact(&mut self) {}

    /// The set's ranges and strings, as the Rust spoof checker holds them.
    pub fn items(&self) -> crate::spoof::CharSet {
        crate::spoof::CharSet::from_items(self.ranges.clone(), self.strings.clone())
    }

    /// The set's sorted inclusive code-point ranges `(start, end)`.
    pub(crate) fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }

    /// The set's code points; a filter has no use for its strings.
    #[must_use]
    pub fn points(&self) -> Points {
        Points::new(self.ranges.as_slice().into())
    }

    /// The set written with nothing but ranges and strings of
    /// `\u{…}` escapes, which every parser of sets reads alike. Surrogates
    /// are left out: no Rust string has them.
    #[must_use]
    pub fn explicit_pattern(&self) -> String {
        use std::fmt::Write;
        let mut out = String::from("[");
        for &(lo, hi) in &self.ranges {
            for (a, z) in [(lo, hi.min(0xD7FF)), (lo.max(0xE000), hi)] {
                if a < z {
                    let _ = write!(out, "\\u{{{a:X}}}-\\u{{{z:X}}}");
                } else if a == z {
                    let _ = write!(out, "\\u{{{a:X}}}");
                }
            }
        }
        for s in &self.strings {
            if let Ok(s) = String::from_utf16(s) {
                out.push('{');
                for c in s.chars() {
                    let _ = write!(out, "\\u{{{:X}}}", u32::from(c));
                }
                out.push('}');
            }
        }
        out.push(']');
        out
    }

    /// The set of some sorted ranges.
    pub(crate) fn of(ranges: Vec<(u32, u32)>) -> Self {
        Self {
            ranges,
            strings: Vec::new(),
        }
    }

    fn add(&mut self, lo: u32, hi: u32) {
        let i = self.ranges.partition_point(|r| r.1.saturating_add(1) < lo);
        let j = self.ranges.partition_point(|r| r.0 <= hi.saturating_add(1));
        let all = if i < j {
            (lo.min(self.ranges[i].0), hi.max(self.ranges[j - 1].1))
        } else {
            (lo, hi)
        };
        self.ranges.splice(i..j.max(i), [all]);
    }

    /// Adds a string; one of a single code point is that code point.
    fn add_string(&mut self, s: Vec<u16>) {
        if let Some((c, n)) = code_point(&s, 0) {
            if n == s.len() {
                self.add(c, c);
                return;
            }
        }
        if let Err(i) = self.strings.binary_search(&s) {
            self.strings.insert(i, s);
        }
    }

    fn add_all(&mut self, other: &Self) {
        for &(lo, hi) in &other.ranges {
            self.add(lo, hi);
        }
        for s in &other.strings {
            self.add_string(s.clone());
        }
    }

    fn remove_all(&mut self, other: &Self) {
        self.ranges = intersection(&self.ranges, &complement(&other.ranges));
        self.strings.retain(|s| !other.strings.contains(s));
    }

    fn retain_all(&mut self, other: &Self) {
        self.ranges = intersection(&self.ranges, &other.ranges);
        self.strings.retain(|s| other.strings.contains(s));
    }

    /// `complement().removeAllStrings()`.
    fn invert(&mut self) {
        self.ranges = complement(&self.ranges);
        self.strings.clear();
    }

    /// `closeOver(options)`.
    fn close_over(&mut self, options: u32) {
        let (mut other, mut strings) = (Vec::new(), Vec::new());
        for s in std::mem::take(&mut self.strings) {
            match String::from_utf16(&s) {
                Ok(s) => strings.push(s),
                // With a surrogate: no case.
                Err(_) => other.push(s),
            }
        }
        let (ranges, strings) = close_over(std::mem::take(&mut self.ranges), strings, options);
        self.ranges = ranges;
        for s in strings {
            self.add_string(s.encode_utf16().collect());
        }
        for s in other {
            self.add_string(s);
        }
    }
}

/// The code points of a set, for a set that is asked often.
#[derive(Debug)]
pub struct Points {
    /// Those below U+0100, a bit for each.
    latin: [u64; 4],
    ranges: Box<[(u32, u32)]>,
}

impl Points {
    fn new(ranges: Box<[(u32, u32)]>) -> Self {
        let mut latin = [0; 4];
        for &(lo, hi) in &ranges {
            for c in lo..=hi.min(0xFF) {
                latin[(c >> 6) as usize] |= 1 << (c & 63);
            }
        }
        Self { latin, ranges }
    }

    /// Those of one of ICU4X's sets, or `None` for the set of all.
    pub fn of(set: &CodePointInversionList<'_>) -> Option<Self> {
        let ranges = set.iter_ranges().map(|r| (*r.start(), *r.end()));
        let ranges: Box<[_]> = ranges.collect();
        (*ranges != [(0, MAX)]).then(|| Self::new(ranges))
    }

    pub fn contains(&self, c: u32) -> bool {
        if c < 0x100 {
            return self.latin[(c >> 6) as usize] >> (c & 63) & 1 != 0;
        }
        let i = self.ranges.partition_point(|r| r.1 < c);
        self.ranges.get(i).is_some_and(|r| r.0 <= c)
    }

    /// How much memory it takes.
    pub fn bytes(&self) -> usize {
        size_of::<Self>() + size_of_val(&*self.ranges)
    }
}

/// The code point at `text[i]` and its length in code units; an unpaired
/// surrogate is a code point of its own.
pub fn code_point(text: &[u16], i: usize) -> Option<(u32, usize)> {
    let u = u32::from(*text.get(i)?);
    if (0xD800..0xDC00).contains(&u) {
        if let Some(t @ 0xDC00..=0xDFFF) = text.get(i + 1).map(|&t| u32::from(t)) {
            return Some((0x1_0000 + ((u - 0xD800) << 10) + (t - 0xDC00), 2));
        }
    }
    Some((u, 1))
}

/// Appends the code point `c`.
pub fn push_code_point(out: &mut Vec<u16>, c: u32) {
    #[allow(clippy::cast_possible_truncation)] // both halves fit
    if c >= 0x1_0000 {
        out.push((0xD7C0 + (c >> 10)) as u16);
        out.push((0xDC00 + (c & 0x3FF)) as u16);
    } else {
        out.push(c as u16);
    }
}

/// `PatternProps::isWhiteSpace()`.
pub fn is_white_space(u: u16) -> bool {
    matches!(u, 9..=0xD | 0x20 | 0x85 | 0x200E | 0x200F | 0x2028 | 0x2029)
}

/// `ICU_Utility::skipWhitespace()`.
pub fn skip_white_space(text: &[u16], pos: &mut usize) {
    while text.get(*pos).is_some_and(|&u| is_white_space(u)) {
        *pos += 1;
    }
}

/// `UnicodeSet::resemblesPattern()`: whether a set may start at
/// `text[pos]`.
pub fn resembles_pattern(text: &[u16], pos: usize) -> bool {
    (pos + 1 < text.len() && text[pos] == u16::from(b'['))
        || (pos + 5 <= text.len() && property_starts(text, pos))
}

/// Whether `[:`, `\p`, `\P` or `\N` is at `text[pos]`.
fn property_starts(text: &[u16], pos: usize) -> bool {
    let at = |i: usize| text.get(i).and_then(|&u| u8::try_from(u).ok());
    matches!(
        (at(pos), at(pos + 1)),
        (Some(b'['), Some(b':')) | (Some(b'\\'), Some(b'p' | b'P' | b'N'))
    )
}

/// What a variable in a set stands for.
#[derive(Debug, Clone)]
pub enum Variable {
    Set(UnicodeSet),
    /// Anything else: its text, in which no variable is read.
    Text(Vec<u16>),
}

/// `SymbolTable`: the variables that are known, by name.
pub type Variables<'a> = dyn Fn(&[u16]) -> Option<Variable> + 'a;

/// What is read for a variable that is a set.
const STAND_IN: u32 = 0xFFFF;

/// A place in the text, and the one in the value of the variable before it,
/// while that is read: which value, and how far.
#[derive(Clone, Copy)]
struct Place {
    pos: usize,
    value: Option<(usize, usize)>,
}

/// `RuleCharacterIterator`.
struct Chars<'a> {
    text: &'a [u16],
    at: Place,
    skip_space: bool,
    variables: Option<&'a Variables<'a>>,
    /// The values read so far.
    values: Vec<Vec<u16>>,
    /// The set that the last [`STAND_IN`] stands for.
    found: Option<UnicodeSet>,
}

impl Chars<'_> {
    fn at_end(&self) -> bool {
        self.at.value.is_none() && self.at.pos >= self.text.len()
    }

    /// What is left of the value that is read, or of the text.
    fn rest(&self) -> &[u16] {
        match self.at.value {
            Some((value, at)) => &self.values[value][at..],
            None => &self.text[self.at.pos..],
        }
    }

    fn advance(&mut self, n: usize) {
        match &mut self.at.value {
            Some((value, at)) => {
                *at += n;
                if *at >= self.values[*value].len() {
                    self.at.value = None;
                }
            }
            None => self.at.pos += n,
        }
    }

    fn skip_ignored(&mut self) {
        while self.skip_space && self.rest().first().is_some_and(|&u| is_white_space(u)) {
            self.advance(1);
        }
    }

    /// `resemblesPropertyPattern()` at the next character.
    fn at_property(&mut self) -> bool {
        let before = self.at;
        self.skip_ignored();
        let first = self.read().unwrap_or(None);
        let second = match first.and_then(|c| u8::try_from(c).ok()) {
            Some(b'[') => &b":"[..],
            Some(b'\\') => b"pPN",
            _ => b"",
        };
        let found = !second.is_empty()
            && matches!(self.read(), Ok(Some(c)) if second.iter().any(|&b| u32::from(b) == c));
        self.at = before;
        found
    }

    /// The next character, as it is; none at the end.
    fn read(&mut self) -> Result<Option<u32>, UErrorCode> {
        loop {
            let Some((c, n)) = code_point(self.rest(), 0) else {
                return Ok(None);
            };
            self.advance(n);
            let variables = self.variables.filter(|_| self.at.value.is_none());
            let Some(variables) = variables.filter(|_| c == u32::from(b'$')) else {
                return Ok(Some(c));
            };
            let name = parse_identifier(self.text, &mut self.at.pos);
            if name.is_empty() {
                return Ok(Some(c));
            }
            match variables(&name).ok_or(UNDEFINED_VARIABLE)? {
                Variable::Set(set) => {
                    self.found = Some(set);
                    return Ok(Some(STAND_IN));
                }
                Variable::Text(text) if text.is_empty() => {}
                Variable::Text(text) => {
                    self.at.value = Some((self.values.len(), 0));
                    self.values.push(text);
                }
            }
        }
    }

    /// The next character and whether it was escaped; none at the end.
    fn next(&mut self) -> Result<(Option<u32>, bool), UErrorCode> {
        let mut c = self.read()?;
        while self.skip_space
            && c.and_then(|c| u16::try_from(c).ok())
                .is_some_and(is_white_space)
        {
            c = self.read()?;
        }
        if c != Some(u32::from(b'\\')) {
            return Ok((c, false));
        }
        // ICU looks at most 12 units ahead (`MAX_U_NOTATION_LEN`).
        let ahead = self.rest();
        let ahead = &ahead[..ahead.len().min(12)];
        let (c, n) = unescape(ahead).ok_or(MALFORMED_UNICODE_ESCAPE)?;
        self.advance(n);
        Ok((Some(c), true))
    }
}

/// `u_unescapeAt()`: the character the text after a backslash stands for,
/// and how much of the text that took.
#[allow(clippy::many_single_char_names)] // bounds of ranges
pub fn unescape(s: &[u16]) -> Option<(u32, usize)> {
    let (c, len) = code_point(s, 0)?;
    let mut i = 1;
    let digit = |i: usize, radix: u32| {
        s.get(i)
            .and_then(|&u| char::from_u32(u32::from(u)))
            .and_then(|c| c.to_digit(radix))
    };
    let byte = u8::try_from(c).unwrap_or(0);
    let (min, max, radix, braces) = match byte {
        b'u' => (4, 4, 16, false),
        b'U' => (8, 8, 16, false),
        b'x' if s.get(1) == Some(&u16::from(b'{')) => {
            i = 2;
            (1, 8, 16, true)
        }
        b'x' => (1, 2, 16, false),
        b'0'..=b'7' => {
            i = 0;
            (1, 3, 8, false)
        }
        b'a' => return Some((7, 1)),
        b'b' => return Some((8, 1)),
        b'e' => return Some((0x1B, 1)),
        b'f' => return Some((0xC, 1)),
        b'n' => return Some((0xA, 1)),
        b'r' => return Some((0xD, 1)),
        b't' => return Some((9, 1)),
        b'v' => return Some((0xB, 1)),
        b'c' if s.len() > 1 => {
            let (x, n) = code_point(s, 1)?;
            return Some((x & 0x1F, 1 + n));
        }
        // Any other character stands for itself.
        _ => return Some((c, len)),
    };
    let (mut v, mut n) = (0u32, 0);
    while n < max {
        let Some(d) = digit(i, radix) else { break };
        v = v.checked_mul(radix)? + d;
        i += 1;
        n += 1;
    }
    if n < min {
        return None;
    }
    if braces {
        if s.get(i) != Some(&u16::from(b'}')) {
            return None;
        }
        i += 1;
    }
    if v > MAX {
        return None;
    }
    // A lead surrogate takes the trail surrogate after it, written as an
    // escape or as itself.
    if (0xD800..0xDC00).contains(&v) {
        let trail = match s.get(i) {
            Some(&u) if u == u16::from(b'\\') => {
                unescape(&s[i + 1..s.len().min(i + 12)]).map(|(t, n)| (t, n + 1))
            }
            Some(&u) => Some((u32::from(u), 1)),
            None => None,
        };
        if let Some((t @ 0xDC00..=0xDFFF, n)) = trail {
            return Some((0x1_0000 + ((v - 0xD800) << 10) + (t - 0xDC00), i + n));
        }
    }
    Some((v, i))
}

/// The last thing read inside the brackets.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    None,
    /// A character not added yet: it may start a range.
    Char(u32),
    Set,
}

/// A set within the brackets, or in place of them.
enum Nested {
    Property,
    Inline,
    Variable(UnicodeSet),
}

/// `UnicodeSet::applyPattern()`: one set, a nested one by a call of its
/// own.
#[allow(clippy::too_many_lines)] // one function of ICU's
fn parse_set(chars: &mut Chars<'_>, options: u32, depth: u32) -> Result<UnicodeSet, UErrorCode> {
    /// The character of an ASCII letter or sign.
    #[allow(clippy::unnecessary_wraps)] // compared with the next character, if any
    const fn ch(b: u8) -> Option<u32> {
        Some(b as u32)
    }
    if depth > MAX_DEPTH {
        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    let mut set = UnicodeSet::default();
    let (mut item, mut op) = (Item::None, None::<u8>);
    let (mut open, mut closed, mut invert) = (false, false, false);
    while !closed && !chars.at_end() {
        let (mut c, mut literal) = (None, false);
        let mut nested = chars.at_property().then_some(Nested::Property);
        if nested.is_none() {
            let before = chars.at;
            (c, literal) = chars.next()?;
            if c == ch(b'[') && !literal {
                if open {
                    chars.at = before;
                    nested = Some(Nested::Inline);
                } else {
                    // The opening `[`, `[^`, `[-` or `[^-`.
                    open = true;
                    let mut before = chars.at;
                    (c, literal) = chars.next()?;
                    if c == ch(b'^') && !literal {
                        invert = true;
                        before = chars.at;
                        (c, _) = chars.next()?;
                    }
                    if c != ch(b'-') {
                        chars.at = before;
                        continue;
                    }
                    literal = true;
                }
            } else if c == Some(STAND_IN) {
                nested = chars.found.take().map(Nested::Variable);
            }
        }
        if let Some(nested) = nested {
            if let Item::Char(last) = item {
                if op.is_some() {
                    return Err(MALFORMED_SET); // a character expected after `-`
                }
                set.add(last, last);
            }
            let other = match nested {
                Nested::Property => {
                    chars.skip_ignored();
                    let (set, n) = property_pattern(chars.rest())?;
                    chars.advance(n);
                    set
                }
                Nested::Inline => parse_set(chars, options, depth + 1)?,
                Nested::Variable(set) => set,
            };
            if !open {
                // The whole pattern is a property.
                set = other;
                closed = true;
                break;
            }
            match op {
                Some(b'-') => set.remove_all(&other),
                Some(_) => set.retain_all(&other),
                None => set.add_all(&other),
            }
            (item, op) = (Item::Set, None);
            continue;
        }
        let Some(c) = c.filter(|_| open) else {
            return Err(MALFORMED_SET); // no `[`, or no `]`
        };
        match u8::try_from(c) {
            Ok(b']') if !literal => {
                if let Item::Char(last) = item {
                    set.add(last, last);
                }
                match op {
                    // A `-` at the end is itself.
                    Some(b'-') => set.add(u32::from(b'-'), u32::from(b'-')),
                    Some(_) => return Err(MALFORMED_SET),
                    None => {}
                }
                closed = true;
                continue;
            }
            Ok(b'-') if !literal => {
                if op.is_none() {
                    if item != Item::None {
                        op = Some(b'-');
                        continue;
                    }
                    set.add(c, c);
                    if chars.next()? == (ch(b']'), false) {
                        closed = true;
                        continue;
                    }
                }
                return Err(MALFORMED_SET);
            }
            Ok(b'&') if !literal => {
                if item == Item::Set && op.is_none() {
                    op = Some(b'&');
                    continue;
                }
                return Err(MALFORMED_SET);
            }
            Ok(b'^') if !literal => return Err(MALFORMED_SET),
            Ok(b'{') if !literal => {
                if op.is_some() {
                    return Err(MALFORMED_SET);
                }
                if let Item::Char(last) = item {
                    set.add(last, last);
                }
                item = Item::None;
                let mut s = Vec::new();
                loop {
                    match chars.next()? {
                        (None, _) => return Err(MALFORMED_SET),
                        (c, false) if c == ch(b'}') => break,
                        (Some(c), _) => push_code_point(&mut s, c),
                    }
                }
                set.add_string(s);
                continue;
            }
            Ok(b'$') if !literal => {
                let before = chars.at;
                if chars.next()? == (ch(b']'), false) {
                    // `[a$]`: the edge of the text.
                    if op.is_some() {
                        return Err(MALFORMED_SET);
                    }
                    if let Item::Char(last) = item {
                        set.add(last, last);
                    }
                    set.add(ETHER, ETHER);
                    closed = true;
                    continue;
                }
                if chars.variables.is_some() {
                    return Err(MALFORMED_SET);
                }
                chars.at = before;
            }
            _ => {}
        }
        item = match (item, op) {
            (Item::Char(last), Some(_)) => {
                if last >= c {
                    return Err(MALFORMED_SET); // `z-a`, `a-a`
                }
                set.add(last, c);
                op = None;
                Item::None
            }
            (Item::Set, Some(_)) => return Err(MALFORMED_SET),
            (Item::Char(last), None) => {
                set.add(last, last);
                Item::Char(c)
            }
            (Item::None | Item::Set, _) => Item::Char(c),
        };
    }
    if !closed {
        return Err(MALFORMED_SET);
    }
    chars.skip_ignored();
    if options & CASE_MASK != 0 {
        set.close_over(options);
    }
    if invert {
        set.invert();
    }
    Ok(set)
}

/// `UnicodeSet::applyPropertyPattern()`: `[:name:]`, `[:^name:]`,
/// `\p{name}`, `\P{name}` (each with `=value` or without) and
/// `\N{character name}`, at the start of `text`; and how much of it that is.
fn property_pattern(text: &[u16]) -> Result<(UnicodeSet, usize), UErrorCode> {
    const FAIL: UErrorCode = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
    if text.len() < 5 {
        return Err(FAIL);
    }
    let posix = text[0] == u16::from(b'[');
    let kind = text[1];
    let mut invert = kind == u16::from(b'P');
    let mut pos = 2;
    skip_white_space(text, &mut pos);
    if posix {
        if text.get(pos) == Some(&u16::from(b'^')) {
            pos += 1;
            invert = true;
        }
    } else {
        if text.get(pos) != Some(&u16::from(b'{')) {
            return Err(FAIL);
        }
        pos += 1;
    }
    let rest = &text[pos..];
    let close = if posix {
        rest.windows(2)
            .position(|w| w == [u16::from(b':'), u16::from(b']')])
    } else {
        rest.iter().position(|&u| u == u16::from(b'}'))
    }
    .ok_or(FAIL)?;
    let body = &rest[..close];
    let (name, value) = if kind == u16::from(b'N') {
        (b"na".to_vec(), invariant(body)?)
    } else if let Some(eq) = body.iter().position(|&u| u == u16::from(b'=')) {
        (invariant(&body[..eq])?, invariant(&body[eq + 1..])?)
    } else {
        (invariant(body)?, Vec::new())
    };
    let mut set = UnicodeSet::of(property_set(&name, &value).ok_or(FAIL)?);
    if invert {
        set.invert();
    }
    Ok((set, pos + close + if posix { 2 } else { 1 }))
}

/// The text in ICU's invariant characters (`appendInvariantChars`); with
/// others the property is unknown, as ICU 78 says (74 has an error of its
/// own for them).
fn invariant(s: &[u16]) -> Result<Vec<u8>, UErrorCode> {
    s.iter()
        .map(|&u| match u8::try_from(u) {
            Ok(b) if b < 0x80 && !b"!#$@[\\]^`{|}~".contains(&b) => Ok(b),
            _ => Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
        })
        .collect()
}

/// `UCHAR_LEAD_CANONICAL_COMBINING_CLASS` and
/// `UCHAR_TRAIL_CANONICAL_COMBINING_CLASS`.
const LEAD_CCC: i32 = 0x1010;
const TRAIL_CCC: i32 = 0x1011;
/// `UCHAR_NUMERIC_VALUE`, `UCHAR_AGE`, `UCHAR_NAME` and
/// `UCHAR_SCRIPT_EXTENSIONS`.
const NUMERIC_VALUE: i32 = 0x3000;
const AGE: i32 = 0x4000;
const NAME: i32 = 0x4005;
const SCRIPT_EXTENSIONS: i32 = 0x7000;
/// `U_EXTENDED_CHAR_NAME`.
const EXTENDED_CHAR_NAME: i32 = 2;

/// `UnicodeSet::applyPropertyAlias()`: the code points of a property with
/// a value, or, for a name alone, of a general category (or group of
/// them), a script, a binary property, `ANY`, `ASCII` or `Assigned`. Names
/// match loosely, as in `u_getPropertyEnum()`. (The strings of the emoji
/// sequence properties are left out.)
#[allow(clippy::float_cmp)] // ICU's comparison
fn property_set(name: &[u8], value: &[u8]) -> Option<Vec<(u32, u32)>> {
    use uprops::prop::{
        CANONICAL_COMBINING_CLASS, GENERAL_CATEGORY, GENERAL_CATEGORY_MASK, SCRIPT,
    };
    use uprops::{property_ranges, property_value_enum};
    if value.is_empty() {
        let gc = property_value_enum(GENERAL_CATEGORY_MASK, name);
        if gc >= 0 {
            return property_ranges(GENERAL_CATEGORY_MASK, gc);
        }
        let sc = property_value_enum(SCRIPT, name);
        if sc >= 0 {
            return property_ranges(SCRIPT, sc);
        }
        let p = uprops::property_enum(name);
        if (0..0x1000).contains(&p) {
            return property_ranges(p, 1);
        }
        let folded: Vec<u8> = name
            .iter()
            .filter(|b| !matches!(b, b' ' | b'_' | b'-' | 9..=0xD))
            .map(u8::to_ascii_lowercase)
            .collect();
        return match &folded[..] {
            b"any" => Some(vec![(0, MAX)]),
            b"ascii" => Some(vec![(0, 0x7F)]),
            // [:Assigned:] is [:^Cn:]
            b"assigned" => Some(complement(&property_ranges(GENERAL_CATEGORY_MASK, 1)?)),
            _ => None,
        };
    }
    let p = match uprops::property_enum(name) {
        GENERAL_CATEGORY => GENERAL_CATEGORY_MASK,
        p => p,
    };
    let text = || std::str::from_utf8(value).ok();
    match p {
        0..=0x2FFF => {
            let mut v = property_value_enum(p, value);
            if v < 0 && matches!(p, CANONICAL_COMBINING_CLASS | LEAD_CCC | TRAIL_CCC) {
                // A class by its number.
                let n: f64 = text()?.trim_start().parse().ok()?;
                v = (0..=255).find(|&i| f64::from(i) == n)?;
            }
            (v >= 0).then(|| property_ranges(p, v)).flatten()
        }
        NUMERIC_VALUE => {
            let v: f64 = text()?.trim_start().parse().ok()?;
            Some(uprops::numeric_value_ranges(v))
        }
        NAME => {
            let c = uprops::char_from_name(EXTENDED_CHAR_NAME, &munge(value)).ok()?;
            let c = u32::try_from(c).ok()?;
            Some(vec![(c, c)])
        }
        AGE => {
            // `u_versionFromString()`: up to four numbers.
            let mut version = [0u8; 4];
            let v = munge(value);
            for (to, part) in version.iter_mut().zip(v.split(|&b| b == b'.')) {
                let digits = part.iter().take_while(|b| b.is_ascii_digit()).count();
                for d in &part[..digits] {
                    *to = to.wrapping_mul(10).wrapping_add(d - b'0');
                }
                if digits < part.len() || digits == 0 {
                    break;
                }
            }
            Some(uprops::age_ranges(version))
        }
        SCRIPT_EXTENSIONS => {
            let sc = property_value_enum(SCRIPT, value);
            Some(crate::spoof::script_extensions_ranges(
                u8::try_from(sc).ok()?,
            ))
        }
        _ => None,
    }
}

/// `mungeCharName()`: without spaces at the ends, one between words.
fn munge(name: &[u8]) -> Vec<u8> {
    let words: Vec<&[u8]> = name
        .split(|&b| b == b' ')
        .filter(|w| !w.is_empty())
        .collect();
    words.join(&b' ')
}

/// The code points in both lists of ranges.
fn intersection(a: &[(u32, u32)], b: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        let (lo, hi) = (x.0.max(y.0), x.1.min(y.1));
        if lo <= hi {
            out.push((lo, hi));
        }
        if x.1 < y.1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// The code points `ranges` leaves out.
fn complement(ranges: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut next = 0u32;
    for &(lo, hi) in ranges {
        if lo > next {
            out.push((next, lo - 1));
        }
        next = hi + 1;
    }
    if next <= 0x10_FFFF {
        out.push((next, 0x10_FFFF));
    }
    out
}

/// The code points and strings a case closure adds.
struct Sink {
    points: CodePointInversionListBuilder,
    strings: Vec<String>,
}

impl ClosureSink for Sink {
    fn add_char(&mut self, c: char) {
        self.points.add_char(c);
    }

    fn add_string(&mut self, string: &str) {
        self.strings.push(string.to_owned());
    }
}

impl Sink {
    /// A full case mapping of a code point: one code point, or a string.
    fn add_mapping(&mut self, s: &str) {
        let mut it = s.chars();
        match (it.next(), it.next()) {
            (Some(c), None) => self.points.add_char(c),
            (Some(_), Some(_)) => self.strings.push(s.to_owned()),
            _ => {}
        }
    }
}

/// `UnicodeSet::closeOver(options & USET_CASE_MASK)`, which ICU
/// applies to each bracketed set as it closes:
/// `USET_CASE_INSENSITIVE` adds each code point's case closure and each
/// string's (or, when it has none, its full case folding);
/// `USET_ADD_CASE_MAPPINGS` adds the full lowercase, titlecase, uppercase
/// and case folding of each code point and string; both together
/// (`USET_SIMPLE_CASE_INSENSITIVE`) add the simple mappings of each code
/// point.
fn close_over(
    ranges: Vec<(u32, u32)>,
    strings: Vec<String>,
    options: u32,
) -> (Vec<(u32, u32)>, Vec<String>) {
    let mode = options & CASE_MASK;
    if mode == 0 {
        return (ranges, strings);
    }
    let closer = CaseMapCloser::new();
    let mapper = CaseMapper::new();
    let root = icu_locale_core::LanguageIdentifier::UNKNOWN;
    let mut sink = Sink {
        points: CodePointInversionListBuilder::new(),
        strings: Vec::new(),
    };
    for &(a, b) in &ranges {
        sink.points.add_range32(a..=b);
        for c in (a..=b).filter_map(char::from_u32) {
            let mut buf = [0u8; 4];
            let one: &str = c.encode_utf8(&mut buf);
            match mode {
                CASE_INSENSITIVE => closer.add_case_closure_to(c, &mut sink),
                ADD_CASE_MAPPINGS => {
                    sink.add_mapping(&mapper.lowercase_to_string(one, &root));
                    sink.add_mapping(&mapper.titlecase_segment_with_only_case_data_to_string(
                        one,
                        &root,
                        icu_casemap::options::TitlecaseOptions::default(),
                    ));
                    sink.add_mapping(&mapper.uppercase_to_string(one, &root));
                    sink.add_mapping(&mapper.fold_string(one));
                }
                _ => {
                    for m in [
                        mapper.simple_lowercase(c),
                        mapper.simple_titlecase(c),
                        mapper.simple_uppercase(c),
                        mapper.simple_fold(c),
                    ] {
                        sink.points.add_char(m);
                    }
                }
            }
        }
    }
    let mut out_strings = strings.clone();
    for s in &strings {
        match mode {
            CASE_INSENSITIVE => {
                let folded = mapper.fold_string(s).into_owned();
                if !closer.add_string_case_closure_to(&folded, &mut sink) {
                    sink.strings.push(folded);
                }
            }
            ADD_CASE_MAPPINGS => {
                sink.add_mapping(&mapper.lowercase_to_string(s, &root));
                sink.add_mapping(&mapper.titlecase_segment_with_only_case_data_to_string(
                    s,
                    &root,
                    icu_casemap::options::TitlecaseOptions::default(),
                ));
                sink.add_mapping(&mapper.uppercase_to_string(s, &root));
                sink.add_mapping(&mapper.fold_string(s));
            }
            _ => {}
        }
    }
    out_strings.append(&mut sink.strings);
    out_strings.sort();
    out_strings.dedup();
    let ranges = sink
        .points
        .build()
        .iter_ranges()
        .map(|r| (*r.start(), *r.end()))
        .collect();
    (ranges, out_strings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(pattern: &str, options: u32) -> Result<UnicodeSet, UErrorCode> {
        let mut s = UnicodeSet::default();
        let mut st = UErrorCode::ZERO;
        let p: Vec<u16> = pattern.encode_utf16().collect();
        s.apply_pattern(&p, options, &mut st);
        if st.is_failure() {
            Err(st)
        } else {
            Ok(s)
        }
    }

    /// Escaped surrogates are code points, as in ICU's `UnicodeSet`
    /// (master's `spoofchecker_get_allowed_chars.phpt` reads `[\uD800]`
    /// back), and an escaped pair is one supplementary code point.
    #[test]
    fn surrogate_escapes() {
        assert_eq!(set(r"[\uD800]", 0).unwrap().ranges, [(0xD800, 0xD800)]);
        assert_eq!(
            set(r"[a\x{DFFF}]", 0).unwrap().ranges,
            [(0x61, 0x61), (0xDFFF, 0xDFFF)]
        );
        assert_eq!(set(r"[𐀀]", 0).unwrap().ranges, [(0x1_0000, 0x1_0000)]);
        assert_eq!(
            set(r"[\uD800-\uDBFF]", 0).unwrap().ranges,
            [(0xD800, 0xDBFF)]
        );
        assert_eq!(
            set(r"[\\u]", 0).unwrap().ranges,
            [(0x5C, 0x5C), (0x75, 0x75)]
        );
    }

    /// Property names match as loosely as in ICU, over ICU 74.2's data
    /// (`spoofchecker_get_allowed_chars.phpt`: `[[A-C]&[:upper:]]`).
    #[test]
    fn properties_match_loosely() {
        let upper = set("[:upper:]", 0).unwrap().ranges;
        assert_eq!(set(r"\p{Uppercase}", 0).unwrap().ranges, upper);
        assert_eq!(set("[:Upper Case:]", 0).unwrap().ranges, upper);
        assert_eq!(set("[[A-C]&[:upper:]]", 0).unwrap().ranges, [(0x41, 0x43)]);
        assert_eq!(set("[:^ascii:]", 0).unwrap().ranges, [(0x80, 0x10_FFFF)]);
        assert_eq!(set("[:gc=Cs:]", 0).unwrap().ranges, [(0xD800, 0xDFFF)]);
        assert_eq!(
            set(r"[\p{sc=Grek}&[α-γ]]", 0).unwrap().ranges,
            [(0x3B1, 0x3B3)]
        );
        assert!(set("[:nosuchproperty:]", 0).is_err());
    }

    /// `USET_CASE_INSENSITIVE` closes the set over case (`spoofchecker_008.phpt`:
    /// `[a-z]` allows `ABC`); `USET_ADD_CASE_MAPPINGS` adds the mappings.
    #[test]
    fn case_options() {
        assert_eq!(set("[a-c]", 0).unwrap().ranges, [(0x61, 0x63)]);
        assert_eq!(
            set("[a-c]", CASE_INSENSITIVE).unwrap().ranges,
            [(0x41, 0x43), (0x61, 0x63)]
        );
        assert_eq!(
            set("[a-c]", ADD_CASE_MAPPINGS).unwrap().ranges,
            [(0x41, 0x43), (0x61, 0x63)]
        );
        let ss = set("[ß]", ADD_CASE_MAPPINGS).unwrap();
        assert!(ss.strings.contains(&"SS".encode_utf16().collect()));
        assert!(set("[a-z", 0).is_err());
        assert_eq!(set("A-Z]", 0).err(), Some(MALFORMED_SET));
    }

    /// What `php8.5` takes and refuses as a filter of a transliterator.
    #[test]
    fn what_is_a_set() {
        let ok = |p: &str| set(p, IGNORE_SPACE).unwrap().ranges;
        assert_eq!(ok("[]"), []);
        assert_eq!(ok("[a - c]"), [(0x61, 0x63)]);
        assert_eq!(ok("[a-c-]"), [(0x2D, 0x2D), (0x61, 0x63)]);
        assert_eq!(ok("[--]"), [(0x2D, 0x2D)]);
        assert_eq!(ok("[a$]"), [(0x61, 0x61), (0xFFFF, 0xFFFF)]);
        assert_eq!(ok("[a$b]"), [(0x24, 0x24), (0x61, 0x62)]);
        assert_eq!(ok("[$-a]"), [(0x24, 0x61)]);
        assert_eq!(
            ok("[[a-c][x]-[b]]"),
            [(0x61, 0x61), (0x63, 0x63), (0x78, 0x78)]
        );
        assert_eq!(ok(r"[\x61-\x{63}\u0065\146]"), [(0x61, 0x63), (0x65, 0x66)]);
        assert_eq!(ok(r"[\cA\e\n]"), [(1, 1), (0xA, 0xA), (0x1B, 0x1B)]);
        assert_eq!(ok(r"\N{latin  small letter a}"), [(0x61, 0x61)]);
        assert_eq!(ok("[:nv=0.5:]")[0], (0xBD, 0xBD));
        assert_eq!(ok("[:ccc=1.0:]")[0], (0x334, 0x338));
        assert_eq!(ok("[{ab}{c}]"), [(0x63, 0x63)]);
        assert_eq!(set("[{ab}{c}]", 0).unwrap().strings, [vec![0x61, 0x62]]);
        for bad in [
            "[z-a]",
            "[a-a]",
            "[a--]",
            "[a-b-c]",
            "[a&b]",
            "[&a]",
            "[[a]&]",
            "[[a]-b]",
            "[a^]",
            "[a-$]",
            "[a",
            "[{a]",
            "[a-{b}]",
            "[a-[b]]",
            r"[\x]",
            r"[\u61]",
            r"[\x{110000}]",
            r"[\p]",
            r"[\pL]",
            "[:Foo:]",
            "[::]",
            "[:L",
            "[:nv=x:]",
            "[:Alphabetic=x:]",
            "a",
        ] {
            assert!(set(bad, IGNORE_SPACE).is_err(), "{bad}");
        }
    }

    /// A set is parsed where it stands, with the white space after it.
    #[test]
    fn position() {
        let text: Vec<u16> = r"x[a\]] y".encode_utf16().collect();
        let mut pos = 1;
        let s = UnicodeSet::parse_at(&text, &mut pos, IGNORE_SPACE).unwrap();
        assert_eq!((s.ranges, pos), (vec![(0x5D, 0x5D), (0x61, 0x61)], 7));
        assert_eq!(
            set(r"[a-c{de}\uD800]", 0).unwrap().explicit_pattern(),
            r"[\u{61}-\u{63}{\u{64}\u{65}}]"
        );
    }
}
