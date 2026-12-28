// Derived from ICU 74.2 icu4c/source/i18n/rbt_pars.cpp
// (TransliteratorParser, RuleHalf, ParseData) and common/util.cpp
// (ICU_Utility::parsePattern, parseNumber).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1999-2016, International Business Machines
//   Corporation and others.  All Rights Reserved.
//   Copyright (c) 2001-2011, International Business Machines
//   Corporation and others.  All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's parser of transliterator rules, as far as it says what is wrong
//! with them, and where. What is right goes on to ICU4X's parser, which
//! makes the tables for [`super::rbt`] but has no places for its errors.
//!
//! ICU 78, which `php8.5` has, differs from ICU 74 in one thing, and it is
//! followed: an error in a segment comes out as `U_MEMORY_ALLOCATION_ERROR`.

use std::borrow::Cow;

use super::transreg;
use super::tridpars::{
    parse_char, parse_function, parse_global_filter, parse_identifier, parse_single_id, SingleId,
    FORWARD,
};
use super::uset::{
    code_point, is_white_space, push_code_point, resembles_pattern, skip_white_space, unescape,
    UnicodeSet, IGNORE_SPACE,
};
use crate::error::UErrorCode;
use crate::ffi::UParseError;

const ILLEGAL_ARGUMENT_ERROR: UErrorCode = UErrorCode(1);
const MEMORY_ALLOCATION_ERROR: UErrorCode = UErrorCode(7);
const BAD_VARIABLE_DEFINITION: UErrorCode = UErrorCode(65536);
const MALFORMED_RULE: UErrorCode = UErrorCode(65537);
const MALFORMED_SET: UErrorCode = UErrorCode(65538);
const MALFORMED_UNICODE_ESCAPE: UErrorCode = UErrorCode(65540);
const MALFORMED_VARIABLE_DEFINITION: UErrorCode = UErrorCode(65541);
const MALFORMED_VARIABLE_REFERENCE: UErrorCode = UErrorCode(65542);
const MISPLACED_ANCHOR_START: UErrorCode = UErrorCode(65544);
const MISPLACED_CURSOR_OFFSET: UErrorCode = UErrorCode(65545);
const MISPLACED_QUANTIFIER: UErrorCode = UErrorCode(65546);
const MISSING_OPERATOR: UErrorCode = UErrorCode(65547);
const MULTIPLE_ANTE_CONTEXTS: UErrorCode = UErrorCode(65549);
const MULTIPLE_CURSORS: UErrorCode = UErrorCode(65550);
const MULTIPLE_POST_CONTEXTS: UErrorCode = UErrorCode(65551);
const TRAILING_BACKSLASH: UErrorCode = UErrorCode(65552);
const UNDEFINED_SEGMENT_REFERENCE: UErrorCode = UErrorCode(65553);
const UNDEFINED_VARIABLE: UErrorCode = UErrorCode(65554);
const UNQUOTED_SPECIAL: UErrorCode = UErrorCode(65555);
const UNTERMINATED_QUOTE: UErrorCode = UErrorCode(65556);
const MISPLACED_COMPOUND_FILTER: UErrorCode = UErrorCode(65558);
const MULTIPLE_COMPOUND_FILTERS: UErrorCode = UErrorCode(65559);
const MALFORMED_PRAGMA: UErrorCode = UErrorCode(65562);
const UNCLOSED_SEGMENT: UErrorCode = UErrorCode(65563);
const VARIABLE_RANGE_OVERLAP: UErrorCode = UErrorCode(65566);
const ILLEGAL_CHARACTER: UErrorCode = UErrorCode(65567);
const INTERNAL_TRANSLITERATOR_ERROR: UErrorCode = UErrorCode(65568);
const INVALID_FUNCTION: UErrorCode = UErrorCode(65570);

/// How deep segments nest; ICU has no limit but its stack.
const MAX_DEPTH: usize = 200;

/// What the names begin with that ids get for ICU4X, which knows fewer of
/// them than ICU, and what it makes of it.
const NAME: &str = "x";
const NAME_READ: &str = "x-any-x";

/// The number of the id that ICU4X calls `name`.
pub fn named_id(name: &str) -> Option<usize> {
    name.strip_prefix(NAME_READ)?.parse().ok()
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// The place of an error, with up to 15 units before and after it; an
/// `offset` of -1 is none.
pub fn place(
    offset: i32,
    before: impl IntoIterator<Item = u16>,
    after: impl IntoIterator<Item = u16>,
) -> UParseError {
    let mut error = UParseError {
        line: offset.min(0),
        offset,
        preContext: [0; 16],
        postContext: [0; 16],
    };
    for (unit, u) in error.preContext[..15].iter_mut().zip(before) {
        *unit = u;
    }
    for (unit, u) in error.postContext[..15].iter_mut().zip(after) {
        *unit = u;
    }
    error
}

/// An error that has no place.
pub fn nowhere() -> UParseError {
    place(-1, [], [])
}

/// What rules come to.
#[derive(Debug, PartialEq, Eq)]
pub enum Rules {
    /// Nothing that does anything.
    Nothing,
    /// `::id;` statements only: one id of them all.
    Ids(Vec<u16>),
    /// Others too: the statements that count in the direction asked for, as
    /// ICU4X reads them. In place of an id it finds [`NAME`] and a number,
    /// that of the id in the list.
    Mixed(String, Vec<String>),
}

/// What a unit of a pattern or an output stands for: `UnicodeFunctor`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Itself,
    /// Only in a pattern.
    Set,
    Quantifier,
    /// `&id(...)`: only in an output.
    Function,
    Segment,
    /// The one variable that isn't defined.
    Unknown,
}

/// `RuleHalf`: one side of a rule.
#[derive(Default)]
struct Half {
    text: Vec<Unit>,
    /// Where `{`, `}` and `|` are.
    ante: Option<usize>,
    post: Option<usize>,
    cursor: Option<usize>,
    /// How many `@` there are, less than 0 for those before the output, and
    /// where they are.
    cursor_offset: i32,
    cursor_offset_at: usize,
    anchor_start: bool,
    anchor_end: bool,
    segments: usize,
}

impl Half {
    /// `RuleHalf::removeContext()`.
    fn remove_context(&mut self) {
        self.text.truncate(self.post.take().unwrap_or(usize::MAX));
        self.text
            .drain(..self.ante.take().unwrap_or(0).min(self.text.len()));
        self.anchor_start = false;
        self.anchor_end = false;
    }
}

/// Where a section is: at the top, in a segment, or in a function's
/// argument.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Top,
    Segment,
    Argument,
}

struct Parser<'a> {
    text: &'a [u16],
    dir: i32,
    variables: Vec<(Vec<u16>, Vec<Unit>)>,
    /// The variable of the rule that isn't defined.
    unknown: Option<Vec<u16>>,
    /// The characters that ICU uses for its own ends: first, and one after
    /// the last.
    reserved: (u32, u32),
    /// The segments referred to, and those there are.
    asked: usize,
    segments: usize,
    /// How many of them the left half has, when the right one is read.
    taken: usize,
    /// The ids so far.
    names: Vec<String>,
    /// The last error, which needn't end a rule at once, and its place.
    error: Option<(UErrorCode, Option<usize>)>,
    /// Whether the last rule ends in an operator too many, and whether it is
    /// one for the other direction.
    operator_at_end: bool,
    passed_over: bool,
    /// What ICU4X would read otherwise in the last rule: from, to, and how it
    /// is to be written.
    changes: Vec<(usize, usize, String)>,
}

impl Parser<'_> {
    /// `TransliteratorParser::syntaxError()`.
    fn fail(&mut self, code: UErrorCode, at: usize) -> usize {
        self.error = Some((code, Some(at)));
        at
    }

    /// An id with its filter, as ICU4X is to read it.
    fn name(&mut self, id: SingleId) -> String {
        let set = id.filter.map(|f| f.explicit_pattern()).unwrap_or_default();
        let nothing = id.basic.is_empty();
        self.names
            .push(if nothing { "Any-Null".into() } else { id.basic });
        format!("{set} {NAME}{}", self.names.len() - 1)
    }

    /// `checkVariableRange()`: whether a character is free to use.
    fn free(&self, c: u32) -> bool {
        !(self.reserved.0..self.reserved.1).contains(&c)
    }

    /// Where the set at `pos` ends.
    fn set(&self, pos: usize) -> Option<usize> {
        let mut end = pos;
        let read = UnicodeSet::parse_at(self.text, &mut end, IGNORE_SPACE);
        if read.is_ok() && !self.text[pos..end].contains(&u16::from(b'$')) {
            return Some(end);
        }
        // With variables, whose values may be sets: they have to be known.
        let (mut i, mut depth) = (pos, 0usize);
        while let Some(&u) = self.text.get(i) {
            i += 1;
            match u8::try_from(u) {
                Ok(b'\\') => i += 1,
                Ok(b'[') => depth += 1,
                Ok(b']') => depth -= 1,
                Ok(b'$') => {
                    let name = parse_identifier(self.text, &mut i);
                    let fits = match self.variables.iter().find(|v| v.0 == name) {
                        Some((_, value)) => {
                            let mut value = value.iter();
                            value.all(|u| matches!(u, Unit::Itself | Unit::Set))
                        }
                        // An anchor.
                        None => name.is_empty() && parse_char(self.text, &mut i.clone(), 0x5D),
                    };
                    if !fits {
                        return None;
                    }
                }
                _ => {}
            }
            if depth == 0 {
                return (read.is_ok() || self.text[pos..i].contains(&u16::from(b'$'))).then_some(i);
            }
        }
        None
    }

    /// `RuleHalf::parse()`.
    fn half(&mut self, start: usize) -> (Half, usize) {
        let mut half = Half::default();
        let pos = self.section(&mut half, start, Section::Top, 0);
        if half.cursor_offset > 0 && half.cursor != Some(half.cursor_offset_at) {
            self.fail(MISPLACED_CURSOR_OFFSET, start);
        }
        (half, pos)
    }

    /// `RuleHalf::parseSection()`: goes past the character that ends the
    /// section.
    #[allow(clippy::too_many_lines)] // one arm for each character, as in ICU
    fn section(&mut self, half: &mut Half, start: usize, here: Section, depth: usize) -> usize {
        let text = self.text;
        let begin = half.text.len();
        // The last quoted text and the last variable; the last character
        // that stands for itself: how much there is with it, and its place.
        let (mut quote, mut variable, mut literal) = (None, None, None);
        let mut pos = start;
        while let Some(&u) = text.get(pos) {
            pos += 1;
            if is_white_space(u) {
                continue;
            }
            let c = char::from_u32(u32::from(u)).unwrap_or('\u{FFFD}');
            if is_end_of_half(c) {
                if here != Section::Top {
                    return self.fail(UNCLOSED_SEGMENT, start);
                }
                break;
            }
            if half.anchor_end {
                return self.fail(MALFORMED_VARIABLE_REFERENCE, start);
            }
            if resembles_pattern(text, pos - 1) {
                let end = self.set(pos - 1).filter(|_| self.error.is_none());
                let Some(end) = end else {
                    return self.fail(MALFORMED_SET, start);
                };
                half.text.push(Unit::Set);
                pos = end;
                continue;
            }
            if c == '\\' {
                if pos == text.len() {
                    return self.fail(TRAILING_BACKSLASH, start);
                }
                let Some((c, n)) = unescape(&text[pos..]) else {
                    return self.fail(MALFORMED_UNICODE_ESCAPE, start);
                };
                if !self.free(c) {
                    return self.fail(VARIABLE_RANGE_OVERLAP, start);
                }
                let units = if c > 0xFFFF { 2 } else { 1 };
                half.text.extend([Unit::Itself; 2].iter().take(units));
                if code_point(text, pos) != Some((c, n)) {
                    let change = (pos - 1, pos + n, format!("\\u{{{c:X}}}"));
                    self.changes.push(change);
                }
                literal = Some((half.text.len(), pos - 1));
                pos += n;
                continue;
            }
            if c == '\'' {
                if text.get(pos) == Some(&u) {
                    half.text.push(Unit::Itself);
                    pos += 1;
                    continue;
                }
                let from = half.text.len();
                loop {
                    // From the second time on it starts with a quote.
                    let skip = usize::from(text.get(pos) == Some(&u));
                    let rest = text.get(pos + skip..).unwrap_or_default();
                    let Some(n) = rest.iter().position(|q| *q == u) else {
                        return self.fail(UNTERMINATED_QUOTE, start);
                    };
                    let end = pos + skip + n;
                    if text[pos..end].iter().any(|&u| !self.free(u.into())) {
                        return self.fail(VARIABLE_RANGE_OVERLAP, start);
                    }
                    half.text.extend(vec![Unit::Itself; end - pos]);
                    pos = end + 1;
                    if text.get(pos) != Some(&u) {
                        break;
                    }
                }
                quote = Some((from, half.text.len()));
                continue;
            }
            if !self.free(u.into()) {
                return self.fail(VARIABLE_RANGE_OVERLAP, start);
            }
            let illegal = match here {
                Section::Top => c == ')',
                Section::Segment => "{}|@".contains(c),
                Section::Argument => "^(.*+?{}|@".contains(c),
            };
            if illegal {
                self.fail(ILLEGAL_CHARACTER, start);
            }
            match c {
                '^' if half.text.is_empty() && !half.anchor_start => half.anchor_start = true,
                '^' => return self.fail(MISPLACED_ANCHOR_START, start),
                '(' | '&' | '\u{2206}' => {
                    let (from, mut taken) = (half.text.len(), false);
                    let (unit, inside) = if c == '(' {
                        half.segments += 1;
                        self.segments = self.segments.max(half.segments);
                        taken = half.segments <= self.taken;
                        (Unit::Segment, Section::Segment)
                    } else {
                        let at = pos - 1;
                        let id = parse_function(text, &mut pos)
                            .filter(|id| transreg::find(&id.basic).is_some())
                            .filter(|_| parse_char(text, &mut pos, u16::from(b'(')));
                        let Some(id) = id else {
                            return self.fail(INVALID_FUNCTION, start);
                        };
                        let name = self.name(id);
                        self.changes.push((at, pos - 1, format!("&{name}")));
                        (Unit::Function, Section::Argument)
                    };
                    if depth < MAX_DEPTH {
                        pos = self.section(half, pos, inside, depth + 1);
                    } else {
                        self.fail(MEMORY_ALLOCATION_ERROR, start);
                    }
                    if self.error.is_some() {
                        return self.fail(MEMORY_ALLOCATION_ERROR, start);
                    }
                    if taken {
                        self.error = Some((INTERNAL_TRANSLITERATOR_ERROR, None));
                    }
                    half.text.truncate(from);
                    half.text.push(unit);
                }
                '$' => {
                    if let Some(n) = segment_number(text, &mut pos) {
                        self.asked = self.asked.max(n);
                        half.text.push(Unit::Segment);
                        continue;
                    }
                    let name = parse_identifier(text, &mut pos);
                    if name.is_empty() {
                        half.anchor_end = true;
                        continue;
                    }
                    let from = half.text.len();
                    if let Some((_, value)) = self.variables.iter().find(|v| v.0 == name) {
                        half.text.extend(value);
                    } else if self.unknown.is_none() {
                        // The one a definition defines.
                        self.unknown = Some(name);
                        half.text.push(Unit::Unknown);
                    } else {
                        let at = self.error.and_then(|e| e.1);
                        self.error = Some((ILLEGAL_ARGUMENT_ERROR, at));
                    }
                    variable = Some((from, half.text.len()));
                }
                '.' => half.text.push(Unit::Set),
                '*' | '+' | '?' => {
                    let end = half.text.len();
                    if here != Section::Top && end == begin {
                        return self.fail(MISPLACED_QUANTIFIER, start);
                    }
                    let from = [quote, variable].into_iter().flatten();
                    let from = from.filter(|r| r.1 == end).map(|r| r.0).next();
                    // ICU4X would repeat all characters that stand together.
                    if let (None, Some((_, at))) = (from, literal.filter(|l| l.0 == end)) {
                        self.changes.push((at, at, " ".into()));
                    }
                    half.text.truncate(from.unwrap_or(end.saturating_sub(1)));
                    half.text.push(Unit::Quantifier);
                }
                ')' => break,
                '{' if half.ante.is_some() => return self.fail(MULTIPLE_ANTE_CONTEXTS, start),
                '{' => half.ante = Some(half.text.len()),
                '}' if half.post.is_some() => return self.fail(MULTIPLE_POST_CONTEXTS, start),
                '}' => half.post = Some(half.text.len()),
                '|' if half.cursor.is_some() => return self.fail(MULTIPLE_CURSORS, start),
                '|' => half.cursor = Some(half.text.len()),
                '@' => {
                    let at = half.text.len();
                    match (half.cursor_offset, half.cursor) {
                        (..0, _) if at == 0 => half.cursor_offset -= 1,
                        (1.., None) if at == half.cursor_offset_at => half.cursor_offset += 1,
                        (0, Some(0)) if at == 0 => half.cursor_offset = -1,
                        (0, None) => {
                            half.cursor_offset_at = at;
                            half.cursor_offset = 1;
                        }
                        _ => return self.fail(MISPLACED_CURSOR_OFFSET, start),
                    }
                }
                '!'..='~' if !c.is_ascii_alphanumeric() => {
                    return self.fail(UNQUOTED_SPECIAL, start)
                }
                _ => {
                    half.text.push(Unit::Itself);
                    let second = (0xDC00..0xE000).contains(&u);
                    literal = Some((half.text.len(), pos - 1 - usize::from(second)));
                }
            }
        }
        pos
    }

    /// `TransliteratorParser::parseRule()`: goes past the `;`.
    fn rule(&mut self, start: usize) -> usize {
        let text = self.text;
        let unit = |i: usize| char::from_u32(text[i].into()).unwrap_or('\u{FFFD}');
        (self.asked, self.segments, self.taken) = (0, 0, 0);
        self.unknown = None;
        (self.operator_at_end, self.passed_over) = (false, false);
        self.changes.clear();
        let (mut left, mut pos) = self.half(start);
        if self.error.is_some() {
            return start;
        }
        if pos == text.len() || unit(pos - 1) == ';' {
            return self.fail(MISSING_OPERATOR, start);
        }
        let (forward, reverse) = match unit(pos - 1) {
            '=' => (false, false),
            '>' | '\u{2192}' => (true, false),
            '<' if unit(pos) == '>' => {
                pos += 1;
                (true, true)
            }
            '<' | '\u{2190}' => (false, true),
            _ => (true, true),
        };
        let from = pos;
        self.taken = left.segments;
        let (mut right, end) = self.half(pos);
        pos = end;
        if self.error.is_some() {
            return start;
        }
        let more = pos > from && matches!(unit(pos - 1), c if is_end_of_half(c) && c != ';');
        // At the end of the rules ICU passes over it.
        self.operator_at_end = more && pos == text.len() && !is_escaped(text, pos - 1);
        if more && pos < text.len() {
            return self.fail(UNQUOTED_SPECIAL, start);
        }
        if !forward && !reverse {
            let anchors = [&left, &right].map(|h| h.anchor_start || h.anchor_end);
            let Some(name) = self.unknown.take() else {
                return self.fail(BAD_VARIABLE_DEFINITION, start);
            };
            if left.text != [Unit::Unknown] || anchors != [false; 2] {
                return self.fail(MALFORMED_VARIABLE_DEFINITION, start);
            }
            self.variables.push((name, right.text));
            return pos;
        }
        if self.unknown.is_some() {
            return self.fail(UNDEFINED_VARIABLE, start);
        }
        if self.asked > self.segments {
            self.fail(UNDEFINED_SEGMENT_REFERENCE, start);
        }
        if (self.dir == FORWARD && !forward) || (self.dir != FORWARD && !reverse) {
            self.passed_over = true;
            return pos;
        }
        if self.dir != FORWARD {
            std::mem::swap(&mut left, &mut right);
        }
        if forward && reverse {
            right.remove_context();
            (left.cursor, left.cursor_offset) = (None, 0);
        }
        let input = [Unit::Itself, Unit::Set, Unit::Quantifier, Unit::Segment];
        let output = [Unit::Itself, Unit::Function, Unit::Segment];
        if right.ante.is_some()
            || right.post.is_some()
            || left.cursor.is_some()
            || (right.cursor_offset != 0 && right.cursor.is_none())
            || right.anchor_start
            || right.anchor_end
            || left.text.iter().any(|u| !input.contains(u))
            || right.text.iter().any(|u| !output.contains(u))
            || left.ante.unwrap_or(0) > left.post.unwrap_or(left.text.len())
            || self.asked > self.segments
        {
            return self.fail(MALFORMED_RULE, start);
        }
        pos
    }

    /// `parsePragma()`: `None` when it is none that ICU knows.
    fn pragma(&mut self, pos: usize, first: bool) -> Option<usize> {
        let mut numbers = Vec::new();
        for form in [
            "~variable range # #~;",
            "~maximum backup #~;",
            "~nfd rules~;",
            "~nfc rules~;",
        ] {
            numbers.clear();
            let Some(end) = matches_form(self.text, pos + 4, form, &mut numbers) else {
                continue;
            };
            if let [from, to] = numbers[..] {
                if from > to || to > 0xFFFF {
                    self.error = Some((MALFORMED_PRAGMA, None));
                } else {
                    self.reserved.0 = from;
                    if first {
                        self.reserved.1 = to + 1;
                    }
                }
            }
            return Some(end);
        }
        None
    }
}

/// Whether the unit before `text[at]` is an escape, itself not escaped.
fn is_escaped(text: &[u16], at: usize) -> bool {
    let before = text[..at].iter().rev();
    before.take_while(|&&u| u == u16::from(b'\\')).count() % 2 == 1
}

/// `HALF_ENDERS`: the operators, and the end of a rule.
fn is_end_of_half(c: char) -> bool {
    matches!(
        c,
        '=' | '>' | '<' | ';' | '\u{2190}' | '\u{2192}' | '\u{2194}'
    )
}

/// The number of a segment, `1` or more, at `text[pos]`.
fn segment_number(text: &[u16], pos: &mut usize) -> Option<usize> {
    let digit = |i: usize| {
        let c = char::from_u32(u32::from(*text.get(i)?))?;
        c.to_digit(10).map(|d| d as usize)
    };
    let mut n = digit(*pos).filter(|&d| d > 0)?;
    *pos += 1;
    while let Some(d) = digit(*pos) {
        n = n.saturating_mul(10).saturating_add(d);
        *pos += 1;
    }
    Some(n)
}

/// `ICU_Utility::parsePattern()`: `~` in a form is any white space, a space
/// some of it, and `#` a number.
fn matches_form(text: &[u16], mut pos: usize, form: &str, numbers: &mut Vec<u32>) -> Option<usize> {
    for c in form.chars() {
        let start = pos;
        match c {
            '~' | ' ' => {
                skip_white_space(text, &mut pos);
                if c == ' ' && pos == start {
                    return None;
                }
            }
            '#' => {
                let rest = &text[pos..];
                let end = rest
                    .iter()
                    .position(|&u| u8::try_from(u).map_or(true, |b| !b.is_ascii_alphanumeric()));
                let word = String::from_utf16_lossy(&rest[..end.unwrap_or(rest.len())]);
                let (word, radix) = match word.strip_prefix("0x").or(word.strip_prefix("0X")) {
                    Some(hex) => (hex.to_owned(), 16),
                    None if word.starts_with('0') => (word, 8),
                    None => (word, 10),
                };
                numbers.push(u32::from_str_radix(&word, radix).ok()?);
                pos += end.unwrap_or(rest.len());
            }
            c => {
                let u = char::from_u32(u32::from(*text.get(pos)?))?;
                if u.to_ascii_lowercase() != c {
                    return None;
                }
                pos += 1;
            }
        }
    }
    Some(pos)
}

/// `TransliteratorParser::parseRules()`.
///
/// # Errors
/// The rules are refused, with ICU's error and its place.
#[allow(clippy::too_many_lines)] // one loop over the statements, as in ICU
pub fn read_rules(rules: &str, dir: i32) -> Result<Rules, (UErrorCode, UParseError)> {
    let text = utf16(rules);
    let mut parser = Parser {
        text: &text,
        dir,
        variables: Vec::new(),
        unknown: None,
        reserved: (0xF000, 0xF900),
        asked: 0,
        segments: 0,
        taken: 0,
        names: Vec::new(),
        error: None,
        operator_at_end: false,
        passed_over: false,
        changes: Vec::new(),
    };
    let (delimiter, open) = (u16::from(b';'), u16::from(b'('));
    let (mut pos, mut count, mut mixed) = (0, 0, false);
    // The ids, and all as ICU4X reads it: ids and the rules after them.
    let (mut ids, mut blocks) = (Vec::new(), vec![[Vec::new(), Vec::new()]]);
    let mut filter: Option<(i32, Vec<u16>)> = None;
    // Whether the last statement was an id.
    let mut in_ids = true;
    while parser.error.is_none() {
        skip_white_space(&text, &mut pos);
        match text.get(pos) {
            None => break,
            Some(&u) if u == u16::from(b'#') => {
                let end = text[pos..].iter().position(|&u| u == 0xA);
                pos = end.map_or(text.len(), |n| pos + n);
                continue;
            }
            Some(_) => {}
        }
        if parse_char(&text, &mut pos, delimiter) {
            continue;
        }
        count += 1;
        let start = pos;
        if !text[pos..].starts_with(&[u16::from(b':'); 2]) || pos + 3 > text.len() {
            mixed = true;
            if in_ids {
                in_ids = false;
                parser.reserved.0 = 0xF000;
            }
            if matches_form(&text, pos, "use ", &mut Vec::new()).is_some() {
                match parser.pragma(pos, blocks.len() == 1) {
                    Some(end) => pos = end,
                    None => pos = parser.fail(MALFORMED_PRAGMA, pos),
                }
                continue;
            }
            pos = parser.rule(pos);
            if parser.passed_over || parser.error.is_some() {
                continue;
            }
            let (mut from, mut end) = (start, pos);
            if text[start..end].ends_with(&[delimiter]) || parser.operator_at_end {
                end -= 1;
            }
            let [_, out] = blocks.last_mut().unwrap_or_else(|| unreachable!());
            parser.changes.sort_by_key(|c| (c.0, c.1));
            for (at, to, new) in parser.changes.drain(..) {
                out.extend(&text[from..at]);
                out.extend(new.encode_utf16());
                from = to;
            }
            out.extend(&text[from..end]);
            out.push(delimiter);
            continue;
        }
        if !in_ids {
            blocks.push([Vec::new(), Vec::new()]);
            in_ids = true;
        }
        pos += 2;
        skip_white_space(&text, &mut pos);
        let start = pos;
        if let Some(single) = parse_single_id(&text, &mut pos, dir) {
            let end = pos;
            if parse_char(&text, &mut pos, delimiter) {
                if !ids.is_empty() {
                    ids.push(delimiter);
                }
                ids.extend(&text[start..end]);
                let name = parser.name(single);
                let [out, _] = blocks.last_mut().unwrap_or_else(|| unreachable!());
                out.extend(utf16(&if dir == FORWARD {
                    format!("::{name};")
                } else {
                    format!("::Null ({name});")
                }));
                continue;
            }
        }
        pos = start;
        let parens = parse_char(&text, &mut pos.clone(), open);
        if parse_global_filter(&text, &mut pos, FORWARD, parens, &mut Vec::new()).is_none() {
            parser.fail(UErrorCode::INVALID_ID, start);
            break;
        }
        let end = pos;
        // The filter of the other direction is passed over.
        if parse_char(&text, &mut pos, delimiter) && (dir == FORWARD) != parens {
            if filter.is_some() {
                parser.fail(MULTIPLE_COMPOUND_FILTERS, start);
            }
            filter = Some((count, text[start..end].to_vec()));
        }
    }
    if let Some((code, at)) = parser.error {
        let at = at.map_or_else(nowhere, |at| {
            let before = text[at.saturating_sub(15)..at].iter().copied();
            let offset = i32::try_from(at).unwrap_or(i32::MAX);
            place(offset, before, text[at..].iter().copied())
        });
        return Err((code, at));
    }
    // It comes first, in reverse last.
    let first = if dir == FORWARD { 1 } else { count };
    if filter.as_ref().is_some_and(|f| f.0 != first) {
        return Err((MISPLACED_COMPOUND_FILTER, nowhere()));
    }
    if !mixed && ids.is_empty() {
        return Ok(Rules::Nothing);
    }
    // In reverse ICU puts ids before the rules that follow them, unless the
    // last statement is an id.
    let last = blocks.last().is_some_and(|b| !b[0].is_empty()) && in_ids;
    let mut out = Vec::new();
    for [ids, rules] in blocks {
        out.extend(if dir == FORWARD || last {
            [ids, rules].concat()
        } else {
            [rules, ids].concat()
        });
    }
    // Without an id among the rules ICU forgets the filter.
    if let Some((_, filter)) = filter.filter(|_| !ids.is_empty()) {
        let sign = if mixed { utf16("::") } else { Vec::new() };
        let all = if mixed { &mut out } else { &mut ids };
        if dir == FORWARD {
            all.splice(..0, [sign, filter, vec![delimiter]].concat());
        } else {
            if !mixed {
                all.push(delimiter);
            }
            all.extend([sign, filter, vec![delimiter]].concat());
        }
    }
    Ok(if mixed {
        Rules::Mixed(String::from_utf16_lossy(&out), parser.names)
    } else {
        Rules::Ids(ids)
    })
}

/// `rules` with each set written out as ranges, for a parser that takes
/// fewer ways to write one than ICU's. Sets with a variable stay, but not
/// the sets inside them.
pub fn with_explicit_sets(rules: &str) -> String {
    let text = utf16(rules);
    let mut out = Vec::with_capacity(text.len());
    let (mut i, mut depth, mut quoted) = (0, 0usize, false);
    while i < text.len() {
        if !quoted && resembles_pattern(&text, i) {
            let mut end = i;
            if let Ok(set) = UnicodeSet::parse_at(&text, &mut end, IGNORE_SPACE) {
                if !text[i..end].contains(&u16::from(b'$')) {
                    out.extend(set.explicit_pattern().encode_utf16());
                    i = end;
                    continue;
                }
            }
        }
        let Some((c, n)) = code_point(&text, i) else {
            break;
        };
        match u8::try_from(c) {
            Ok(b'\\') => {
                out.push(text[i]);
                i += 1;
                if let Some((c, n)) = code_point(&text, i) {
                    push_code_point(&mut out, c);
                    i += n;
                }
                continue;
            }
            Ok(b'\'') if depth == 0 => quoted = !quoted,
            Ok(b'[') if !quoted => depth += 1,
            Ok(b']') if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
        push_code_point(&mut out, c);
        i += n;
    }
    String::from_utf16_lossy(&out)
}

/// Rules with each `''` between quotes as `'\''`, as ICU4X's parser loses
/// that apostrophe. Sets and comments stay as they are.
pub fn with_apostrophes(rules: &str) -> Cow<'_, str> {
    if !rules.contains("''") {
        return rules.into();
    }
    let mut out = String::with_capacity(rules.len() + 8);
    let mut chars = rules.chars().peekable();
    let (mut sets, mut quoted, mut start) = (0usize, false, true);
    while let Some(c) = chars.next() {
        out.push(c);
        match c {
            '\'' if quoted => {
                // Closes the quotes, writes each pair, and goes on.
                let mut n = 1;
                while chars.next_if_eq(&'\'').is_some() {
                    n += 1;
                }
                out.push_str(&"\\'".repeat(n / 2));
                quoted = n % 2 == 0;
                out.extend(quoted.then_some('\''));
            }
            '\'' if sets == 0 => {
                if !quoted && chars.next_if_eq(&'\'').is_some() {
                    out.push('\'');
                } else {
                    quoted = !quoted;
                }
            }
            _ if quoted => {}
            '\\' => out.extend(chars.next()),
            '[' => sets += 1,
            ']' => sets = sets.saturating_sub(1),
            '#' if start => {
                while let Some(c) = chars.next_if(|c| !matches!(c, '\n' | '\r')) {
                    out.push(c);
                }
            }
            _ => {}
        }
        start = c == ';' || (start && (c.is_whitespace() || c == '#'));
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::super::tridpars::REVERSE;
    use super::*;

    #[test]
    fn rules() {
        let read = |r: &str, dir| match read_rules(r, dir) {
            Err(_) => "refused".to_owned(),
            Ok(Rules::Nothing) => "nothing".to_owned(),
            Ok(Rules::Ids(ids)) => String::from_utf16_lossy(&ids),
            Ok(Rules::Mixed(rules, _)) => format!("rules {rules}"),
        };
        for (rules, forward, reverse) in [
            (
                "# c;\n ::[;a] Upper; ::NFD ;",
                "[;a] Upper;NFD ",
                "[;a] Upper;NFD ",
            ),
            ("::[a-z]; ::Upper; ::([b]);", "[a-z];Upper", "Upper;([b]);"),
            ("", "nothing", "nothing"),
            ("::[a]; b > c;", "rules b > c;", "rules "),
            ("; ;", "nothing", "nothing"),
            ("::[a];::[b];", "refused", "nothing"),
            ("::Upper; ::[a];", "refused", "Upper"),
            ("::Upper", "refused", "refused"),
            (
                "a > ';'; ::[a-b] Any-Latin; [;] > b",
                "rules a > ';';::[\\u{61}-\\u{62}] x0;[;] > b;",
                "rules ::Null ([\\u{61}-\\u{62}] x0);",
            ),
            (
                "\\141b* > \u{2206}[c]Lower\\/BGN(x) \\n;",
                "refused",
                "refused",
            ),
            (
                "::Hex/C; \\141b* > \u{2206}[c] Lower(x) \\n;",
                "rules :: x0;\\u{61} b* > &[\\u{63}] x1(x) \\u{A};",
                "rules ::Null ( x0);",
            ),
            (
                "::Lower; a < b;",
                "rules :: x0;",
                "rules a < b;::Null ( x0);",
            ),
            ("::Lower; a < b; ::NFD", "refused", "refused"),
            (
                "::Lower; a < b; ::NFD;",
                "rules :: x0;:: x1;",
                "rules ::Null ( x0);a < b;::Null ( x1);",
            ),
        ] {
            assert_eq!(read(rules, FORWARD), forward, "{rules}");
            assert_eq!(read(rules, REVERSE), reverse, "{rules}");
        }
        assert_eq!(
            with_explicit_sets(r"$x = [\141-c]; '[' [$x [:ASCII:]] > \[;"),
            r"$x = [\u{61}-\u{63}]; '[' [$x [\u{0}-\u{7F}]] > \[;"
        );
    }
}
