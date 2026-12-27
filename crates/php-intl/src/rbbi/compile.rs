// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Compiler from ICU RBBI rule source (`new IntlRuleBasedBreakIterator($rules)`)
//! to ICU `.brk` version 6 binary rules runnable by [`super::Rules`].

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::error::UErrorCode;
use crate::ffi::UParseError;
use crate::sys::uspoof::UnicodeSet;

use super::{HEADER_LEN, MAGIC, RBBI_BOF_REQUIRED, TABLE_HEADER_LEN};

const U_MALFORMED_SET: UErrorCode = UErrorCode(65538);
const U_BRK_HEX_DIGITS_EXPECTED: UErrorCode = UErrorCode(66049);
const U_BRK_SEMICOLON_EXPECTED: UErrorCode = UErrorCode(66050);
const U_BRK_RULE_SYNTAX: UErrorCode = UErrorCode(66051);
const U_BRK_MISMATCHED_PAREN: UErrorCode = UErrorCode(66055);
const U_BRK_UNDEFINED_VARIABLE: UErrorCode = UErrorCode(66057);
const U_BRK_MALFORMED_RULE_TAG: UErrorCode = UErrorCode(66061);

const MAX_CP: u32 = 0x10_FFFF;

fn parse_err(code: UErrorCode, line: i32, offset: i32) -> (UErrorCode, UParseError) {
    (
        code,
        UParseError {
            line,
            offset,
            preContext: [0; 16],
            postContext: [0; 16],
        },
    )
}

/// Strips comments (`#...\n`) and unquoted/unescaped whitespace from RBBI rule
/// source, matching ICU `RBBIRuleScanner::stripRules()`.
fn strip_rules(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    let mut in_quote = false;
    let mut escaped = false;
    while let Some(c) = chars.next() {
        if escaped {
            out.push(c);
            escaped = false;
            continue;
        }
        if in_quote {
            out.push(c);
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    out.push(chars.next().unwrap());
                } else {
                    in_quote = false;
                }
            }
            continue;
        }
        if c == '#' {
            for ch in chars.by_ref() {
                if ch == '\n' {
                    break;
                }
            }
            continue;
        }
        if c == '\\' {
            out.push(c);
            escaped = true;
            continue;
        }
        if c == '\'' {
            out.push(c);
            in_quote = true;
            continue;
        }
        if c.is_ascii_whitespace() {
            continue;
        }
        out.push(c);
    }
    out
}

/// Inclusive sorted disjoint code-point ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CharClass(Vec<(u32, u32)>);

impl CharClass {
    fn from_ranges(mut ranges: Vec<(u32, u32)>) -> Self {
        ranges.retain(|&(a, b)| a <= b && a <= MAX_CP);
        for (_, b) in &mut ranges {
            if *b > MAX_CP {
                *b = MAX_CP;
            }
        }
        ranges.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
        for (a, b) in ranges {
            if let Some(last) = merged.last_mut() {
                if a <= last.1.saturating_add(1) {
                    last.1 = last.1.max(b);
                    continue;
                }
            }
            merged.push((a, b));
        }
        Self(merged)
    }

    fn single(cp: u32) -> Self {
        Self(vec![(cp, cp)])
    }

    fn any_except_newlines() -> Self {
        // ICU RBBI `.` matches any character except CR, LF, VT, FF, NEL, LS, PS.
        let excluded = [0x000A, 0x000B, 0x000C, 0x000D, 0x0085, 0x2028, 0x2029];
        let mut ranges = Vec::new();
        let mut cur = 0u32;
        for ex in excluded {
            if cur < ex {
                ranges.push((cur, ex - 1));
            }
            cur = ex + 1;
        }
        if cur <= MAX_CP {
            ranges.push((cur, MAX_CP));
        }
        Self(ranges)
    }
}

#[derive(Debug, Clone)]
enum Expr {
    Set(CharClass),
    Seq(Vec<Expr>),
    Alt(Vec<Expr>),
    Repeat {
        inner: Box<Expr>,
        min: usize,
        max: Option<usize>,
    },
    Bof,
    Eof,
}

#[derive(Debug, Clone)]
struct ForwardRule {
    expr: Expr,
    tag: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Forward,
    Reverse,
    SafeForward,
    SafeReverse,
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    line: i32,
    col: i32,
    vars: HashMap<String, Expr>,
    section: Section,
    forward_rules: Vec<ForwardRule>,
    uses_bof: bool,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            pos: 0,
            line: 1,
            col: 0,
            vars: HashMap::new(),
            section: Section::Forward,
            forward_rules: Vec::new(),
            uses_bof: false,
        }
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.col = 0;
        } else {
            self.col += i32::try_from(ch.len_utf16()).unwrap_or(1);
        }
        Some(ch)
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while let Some(c) = self.peek() {
                if c.is_ascii_whitespace() {
                    self.bump();
                } else {
                    break;
                }
            }
            if self.peek() == Some('#') {
                while let Some(c) = self.bump() {
                    if c == '\n' {
                        break;
                    }
                }
                continue;
            }
            break;
        }
    }

    fn current_offset(&self) -> (i32, i32) {
        (self.line, self.col.max(1))
    }

    fn next_offset(&self) -> (i32, i32) {
        (self.line, self.col + 1)
    }

    fn parse_all(&mut self) -> Result<(), (UErrorCode, UParseError)> {
        loop {
            self.skip_ws_and_comments();
            let Some(ch) = self.peek() else {
                break;
            };
            if ch == ';' {
                self.bump();
                continue;
            }
            // Directive `!!...;`
            if self.src[self.pos..].starts_with("!!") {
                self.bump();
                self.bump();
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_ascii_alphanumeric() || c == '_' {
                        self.bump();
                    } else {
                        break;
                    }
                }
                let kw = &self.src[start..self.pos];
                self.skip_ws_and_comments();
                if self.peek() != Some(';') {
                    let (l, o) = self.current_offset();
                    return Err(parse_err(U_BRK_SEMICOLON_EXPECTED, l, o));
                }
                self.bump();
                match kw {
                    "forward" => self.section = Section::Forward,
                    "reverse" => self.section = Section::Reverse,
                    "safe_forward" => self.section = Section::SafeForward,
                    "safe_reverse" => self.section = Section::SafeReverse,
                    "chain" | "LBCMNoChain" | "quoted_right" | "lookAheadHardBreak" => {}
                    _ => {
                        let (l, o) = self.current_offset();
                        return Err(parse_err(UErrorCode(66060), l, o));
                    }
                }
                continue;
            }
            // Check for variable definition `$Name = expr;`
            if ch == '$' {
                let save_pos = self.pos;
                let save_line = self.line;
                let save_col = self.col;
                self.bump();
                let name = self.read_ident();
                self.skip_ws_and_comments();
                if !name.is_empty() && self.peek() == Some('=') {
                    self.bump();
                    self.skip_ws_and_comments();
                    let expr = self.parse_expr()?;
                    self.skip_ws_and_comments();
                    if self.peek() != Some(';') {
                        let (l, o) = self.current_offset();
                        return Err(parse_err(U_BRK_SEMICOLON_EXPECTED, l, o));
                    }
                    self.bump();
                    self.vars.insert(name, expr);
                    continue;
                }
                self.pos = save_pos;
                self.line = save_line;
                self.col = save_col;
            }
            // Optional leading `!` marks a reverse rule.
            let mut is_rev_bang = false;
            if ch == '!' {
                self.bump();
                is_rev_bang = true;
                self.skip_ws_and_comments();
            }
            let expr = self.parse_expr()?;
            self.skip_ws_and_comments();
            // Optional rule status tag `{N}`
            let mut tag = 0i32;
            if self.peek() == Some('{') {
                tag = self.parse_tag()?;
                self.skip_ws_and_comments();
            }
            if self.peek() != Some(';') {
                let (l, o) = self.current_offset();
                return Err(parse_err(U_BRK_SEMICOLON_EXPECTED, l, o));
            }
            self.bump();
            if !is_rev_bang && self.section == Section::Forward {
                self.forward_rules.push(ForwardRule { expr, tag });
            }
        }
        Ok(())
    }

    fn read_ident(&mut self) -> String {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_alphanumeric() || c == '_' {
                self.bump();
            } else {
                break;
            }
        }
        self.src[start..self.pos].to_owned()
    }

    fn parse_tag(&mut self) -> Result<i32, (UErrorCode, UParseError)> {
        let (sl, so) = self.next_offset();
        self.bump(); // `{`
        self.skip_ws_and_comments();
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                self.bump();
            } else {
                break;
            }
        }
        let digits = &self.src[start..self.pos];
        self.skip_ws_and_comments();
        if digits.is_empty() || self.peek() != Some('}') {
            return Err(parse_err(U_BRK_MALFORMED_RULE_TAG, sl, so));
        }
        self.bump(); // `}`
        digits
            .parse::<i32>()
            .map_err(|_| parse_err(U_BRK_MALFORMED_RULE_TAG, sl, so))
    }

    fn parse_expr(&mut self) -> Result<Expr, (UErrorCode, UParseError)> {
        let mut alts = vec![self.parse_seq()?];
        loop {
            self.skip_ws_and_comments();
            if self.peek() == Some('|') {
                self.bump();
                self.skip_ws_and_comments();
                alts.push(self.parse_seq()?);
            } else {
                break;
            }
        }
        if alts.len() == 1 {
            Ok(alts.pop().unwrap())
        } else {
            Ok(Expr::Alt(alts))
        }
    }

    fn parse_seq(&mut self) -> Result<Expr, (UErrorCode, UParseError)> {
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments();
            let Some(ch) = self.peek() else {
                break;
            };
            if matches!(ch, ';' | ')' | '|' | '{') {
                break;
            }
            if ch == '/' {
                // Lookahead boundary separator (for basic rules, treat as sequence).
                self.bump();
                continue;
            }
            let mut atom = self.parse_atom()?;
            loop {
                self.skip_ws_and_comments();
                match self.peek() {
                    Some('*') => {
                        self.bump();
                        atom = Expr::Repeat {
                            inner: Box::new(atom),
                            min: 0,
                            max: None,
                        };
                    }
                    Some('+') => {
                        self.bump();
                        atom = Expr::Repeat {
                            inner: Box::new(atom),
                            min: 1,
                            max: None,
                        };
                    }
                    Some('?') => {
                        self.bump();
                        atom = Expr::Repeat {
                            inner: Box::new(atom),
                            min: 0,
                            max: Some(1),
                        };
                    }
                    _ => break,
                }
            }
            items.push(atom);
        }
        if items.is_empty() {
            let (l, o) = self.current_offset();
            return Err(parse_err(U_BRK_RULE_SYNTAX, l, o));
        }
        if items.len() == 1 {
            Ok(items.pop().unwrap())
        } else {
            Ok(Expr::Seq(items))
        }
    }

    fn parse_atom(&mut self) -> Result<Expr, (UErrorCode, UParseError)> {
        let (sl, so) = self.next_offset();
        let ch = self
            .peek()
            .ok_or_else(|| parse_err(U_BRK_RULE_SYNTAX, sl, so))?;
        match ch {
            '[' => self.parse_unicode_set(),
            '(' => {
                self.bump();
                let inner = self.parse_expr()?;
                self.skip_ws_and_comments();
                if self.peek() != Some(')') {
                    let (l, o) = self.current_offset();
                    return Err(parse_err(U_BRK_MISMATCHED_PAREN, l, o));
                }
                self.bump();
                Ok(inner)
            }
            '$' => {
                self.bump();
                let name = self.read_ident();
                if name.is_empty() {
                    return Ok(Expr::Eof);
                }
                self.vars
                    .get(&name)
                    .cloned()
                    .ok_or_else(|| parse_err(U_BRK_UNDEFINED_VARIABLE, sl, so))
            }
            '^' => {
                self.bump();
                self.uses_bof = true;
                Ok(Expr::Bof)
            }
            '.' => {
                self.bump();
                Ok(Expr::Set(CharClass::any_except_newlines()))
            }
            '\'' => {
                self.bump();
                let mut seq = Vec::new();
                while let Some(c) = self.bump() {
                    if c == '\'' {
                        if self.peek() == Some('\'') {
                            self.bump();
                            seq.push(Expr::Set(CharClass::single(u32::from('\''))));
                        } else {
                            break;
                        }
                    } else {
                        seq.push(Expr::Set(CharClass::single(u32::from(c))));
                    }
                }
                if seq.is_empty() {
                    return Err(parse_err(U_BRK_RULE_SYNTAX, sl, so));
                }
                if seq.len() == 1 {
                    Ok(seq.pop().unwrap())
                } else {
                    Ok(Expr::Seq(seq))
                }
            }
            '\\' => {
                if self.src[self.pos..].starts_with("\\p{")
                    || self.src[self.pos..].starts_with("\\P{")
                {
                    return self.parse_unicode_set();
                }
                let cp = self.parse_escape()?;
                Ok(Expr::Set(CharClass::single(cp)))
            }
            _ => {
                self.bump();
                Ok(Expr::Set(CharClass::single(u32::from(ch))))
            }
        }
    }

    fn parse_escape(&mut self) -> Result<u32, (UErrorCode, UParseError)> {
        let (sl, so) = self.next_offset();
        self.bump(); // `\`
        let c = self
            .bump()
            .ok_or_else(|| parse_err(U_BRK_RULE_SYNTAX, sl, so))?;
        match c {
            'u' => self.read_hex(4, sl, so),
            'U' => self.read_hex(8, sl, so),
            'n' => Ok(0x0A),
            'r' => Ok(0x0D),
            't' => Ok(0x09),
            'f' => Ok(0x0C),
            other => Ok(u32::from(other)),
        }
    }

    fn read_hex(&mut self, n: usize, sl: i32, so: i32) -> Result<u32, (UErrorCode, UParseError)> {
        let mut val = 0u32;
        for _ in 0..n {
            let c = self
                .bump()
                .ok_or_else(|| parse_err(U_BRK_HEX_DIGITS_EXPECTED, sl, so))?;
            let d = c
                .to_digit(16)
                .ok_or_else(|| parse_err(U_BRK_HEX_DIGITS_EXPECTED, sl, so))?;
            val = (val << 4) | d;
        }
        Ok(val)
    }

    fn parse_unicode_set(&mut self) -> Result<Expr, (UErrorCode, UParseError)> {
        let (sl, so) = self.next_offset();
        let start = self.pos;
        if self.src[self.pos..].starts_with("\\p{") || self.src[self.pos..].starts_with("\\P{") {
            while let Some(c) = self.bump() {
                if c == '}' {
                    break;
                }
            }
        } else {
            // Find matching closing `]` of the UnicodeSet, respecting nested `[...]`,
            // `[:...:]`, escapes `\x`, and single-quoted `'...'`.
            let mut depth = 0usize;
            let mut in_quote = false;
            let mut escaped = false;
            while let Some(c) = self.bump() {
                if escaped {
                    escaped = false;
                    continue;
                }
                if in_quote {
                    if c == '\'' {
                        in_quote = false;
                    }
                    continue;
                }
                match c {
                    '\\' => escaped = true,
                    '\'' => in_quote = true,
                    '[' => depth += 1,
                    ']' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if depth != 0 {
                return Err(parse_err(U_MALFORMED_SET, sl, so));
            }
        }
        let raw_slice = &self.src[start..self.pos];
        let u16_pat: Vec<u16> = raw_slice.encode_utf16().collect();
        let mut set = UnicodeSet::empty().map_err(|c| parse_err(c, sl, so))?;
        let mut st = UErrorCode::ZERO;
        // USET_IGNORE_SPACE = 1
        set.apply_pattern(&u16_pat, 1, &mut st);
        if st.is_failure() {
            // Escape lone `:` before `]` (e.g. `[.;,:]`) if unicodeset_parse mistook it
            // for a POSIX property delimiter.
            let fixed = escape_literal_colons_in_set(raw_slice);
            if fixed != raw_slice {
                let u16_fixed: Vec<u16> = fixed.encode_utf16().collect();
                st = UErrorCode::ZERO;
                set.apply_pattern(&u16_fixed, 1, &mut st);
            }
        }
        if st.is_failure() {
            return Err(parse_err(U_MALFORMED_SET, sl, so));
        }
        Ok(Expr::Set(CharClass::from_ranges(set.ranges().to_vec())))
    }
}

/// Escapes bare `:` inside a `[...]` character class when not part of `[:...:]`
/// so `unicodeset_parse` parses sets like `[.;,:]` identically to ICU4C.
fn escape_literal_colons_in_set(raw: &str) -> String {
    let bytes = raw.as_bytes();
    if !bytes.starts_with(b"[") || bytes.starts_with(b"[:") {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len() + 4);
    let mut i = 0;
    let mut in_posix = false;
    while i < bytes.len() {
        if !in_posix && i + 1 < bytes.len() && bytes[i] == b'[' && bytes[i + 1] == b':' {
            in_posix = true;
            out.push_str("[:");
            i += 2;
            continue;
        }
        if in_posix && i + 1 < bytes.len() && bytes[i] == b':' && bytes[i + 1] == b']' {
            in_posix = false;
            out.push_str(":]");
            i += 2;
            continue;
        }
        if !in_posix && bytes[i] == b':' && (i == 0 || bytes[i - 1] != b'\\') {
            out.push_str("\\:");
            i += 1;
            continue;
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

// ---------------------------------------------------------------------------
// Character equivalence classes (disjoint partition of 0..=0x10_FFFF)
// ---------------------------------------------------------------------------

fn collect_sets(expr: &Expr, out: &mut Vec<CharClass>) {
    match expr {
        Expr::Set(cc) => out.push(cc.clone()),
        Expr::Seq(v) | Expr::Alt(v) => {
            for e in v {
                collect_sets(e, out);
            }
        }
        Expr::Repeat { inner, .. } => collect_sets(inner, out),
        Expr::Bof | Expr::Eof => {}
    }
}

/// Disjoint partition of `0..=MAX_CP` into categories `0` (unmatched) and
/// `3..cat_count`. Returns `(cat_count, range_to_cat)` where `range_to_cat`
/// is sorted non-overlapping `(start, end, category)`.
fn build_categories(sets: &[CharClass]) -> (u16, Vec<(u32, u32, u16)>) {
    // Collect split points: for every [a, b], split at a and b+1.
    let mut cuts: Vec<u32> = Vec::with_capacity(sets.len() * 4 + 2);
    cuts.push(0);
    cuts.push(MAX_CP + 1);
    for cc in sets {
        for &(a, b) in &cc.0 {
            cuts.push(a);
            cuts.push(b + 1);
        }
    }
    cuts.sort_unstable();
    cuts.dedup();

    // Signature for each elementary interval: which sets contain its start point.
    let mut sig_to_cat: HashMap<Vec<usize>, u16> = HashMap::new();
    let mut next_cat: u16 = 3; // 0 = other, 1 = EOF, 2 = BOF
    let mut spans: Vec<(u32, u32, u16)> = Vec::new();
    for win in cuts.windows(2) {
        let lo = win[0];
        let hi_excl = win[1];
        if lo >= hi_excl || lo > MAX_CP {
            continue;
        }
        let hi = (hi_excl - 1).min(MAX_CP);
        let mut sig = Vec::new();
        for (idx, cc) in sets.iter().enumerate() {
            if cc.0.binary_search_by(|&(a, b)| {
                if lo < a {
                    std::cmp::Ordering::Greater
                } else if lo > b {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
            {
                sig.push(idx);
            }
        }
        let cat = if sig.is_empty() {
            0
        } else if let Some(&c) = sig_to_cat.get(&sig) {
            c
        } else {
            let c = next_cat;
            next_cat = next_cat.saturating_add(1);
            sig_to_cat.insert(sig, c);
            c
        };
        if let Some(last) = spans.last_mut() {
            if last.2 == cat && last.1 + 1 == lo {
                last.1 = hi;
                continue;
            }
        }
        spans.push((lo, hi, cat));
    }
    (next_cat, spans)
}

fn cats_for_class(cc: &CharClass, spans: &[(u32, u32, u16)]) -> Vec<u16> {
    let mut cats = BTreeSet::new();
    for &(a, b) in &cc.0 {
        // Binary search first span whose end >= a.
        let mut idx = spans.partition_point(|&(_, se, _)| se < a);
        while idx < spans.len() && spans[idx].0 <= b {
            cats.insert(spans[idx].2);
            idx += 1;
        }
    }
    cats.into_iter().collect()
}

// ---------------------------------------------------------------------------
// Thompson NFA -> Subset-construction DFA
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum NfaEdge {
    Eps(usize),
    Cat(u16, usize),
}

#[derive(Debug, Default)]
struct Nfa {
    edges: Vec<Vec<NfaEdge>>,
    accept: HashMap<usize, i32>,
}

impl Nfa {
    fn new_state(&mut self) -> usize {
        let id = self.edges.len();
        self.edges.push(Vec::new());
        id
    }

    fn add_eps(&mut self, from: usize, to: usize) {
        self.edges[from].push(NfaEdge::Eps(to));
    }

    fn add_cat(&mut self, from: usize, cat: u16, to: usize) {
        self.edges[from].push(NfaEdge::Cat(cat, to));
    }

    fn build_expr(&mut self, expr: &Expr, spans: &[(u32, u32, u16)]) -> (usize, usize) {
        match expr {
            Expr::Set(cc) => {
                let s = self.new_state();
                let e = self.new_state();
                for cat in cats_for_class(cc, spans) {
                    self.add_cat(s, cat, e);
                }
                (s, e)
            }
            Expr::Bof => {
                let s = self.new_state();
                let e = self.new_state();
                self.add_cat(s, 2, e);
                (s, e)
            }
            Expr::Eof => {
                let s = self.new_state();
                let e = self.new_state();
                self.add_cat(s, 1, e);
                (s, e)
            }
            Expr::Seq(v) => {
                let mut iter = v.iter();
                let first = iter.next().unwrap();
                let (s, mut cur_end) = self.build_expr(first, spans);
                for item in iter {
                    let (is, ie) = self.build_expr(item, spans);
                    self.add_eps(cur_end, is);
                    cur_end = ie;
                }
                (s, cur_end)
            }
            Expr::Alt(v) => {
                let s = self.new_state();
                let e = self.new_state();
                for item in v {
                    let (is, ie) = self.build_expr(item, spans);
                    self.add_eps(s, is);
                    self.add_eps(ie, e);
                }
                (s, e)
            }
            Expr::Repeat { inner, min, max } => {
                let s = self.new_state();
                let mut cur = s;
                for _ in 0..*min {
                    let (is, ie) = self.build_expr(inner, spans);
                    self.add_eps(cur, is);
                    cur = ie;
                }
                match *max {
                    None => {
                        let (is, ie) = self.build_expr(inner, spans);
                        let e = self.new_state();
                        self.add_eps(cur, is);
                        self.add_eps(cur, e);
                        self.add_eps(ie, is);
                        self.add_eps(ie, e);
                        (s, e)
                    }
                    Some(m) => {
                        let e = self.new_state();
                        self.add_eps(cur, e);
                        for _ in *min..m {
                            let (is, ie) = self.build_expr(inner, spans);
                            self.add_eps(cur, is);
                            self.add_eps(ie, e);
                            cur = ie;
                        }
                        (s, e)
                    }
                }
            }
        }
    }

    fn eps_closure(&self, seeds: &[usize]) -> Vec<usize> {
        let mut visited = BTreeSet::new();
        let mut stack: Vec<usize> = Vec::new();
        for &s in seeds {
            if visited.insert(s) {
                stack.push(s);
            }
        }
        while let Some(u) = stack.pop() {
            for edge in &self.edges[u] {
                if let NfaEdge::Eps(v) = *edge {
                    if visited.insert(v) {
                        stack.push(v);
                    }
                }
            }
        }
        visited.into_iter().collect()
    }
}

struct DfaState {
    accepting: bool,
    tags: Vec<i32>,
    trans: Vec<u16>,
}

fn build_dfa(rules: &[ForwardRule], spans: &[(u32, u32, u16)], cat_count: u16, uses_bof: bool) -> Vec<DfaState> {
    let mut nfa = Nfa::default();
    let root = nfa.new_state();
    for rule in rules {
        let (rs, re) = nfa.build_expr(&rule.expr, spans);
        if uses_bof && !starts_with_bof(&rule.expr) {
            // When BOF mode is active, rules without `^` must skip the BOF token (cat 2).
            let skip = nfa.new_state();
            nfa.add_cat(root, 2, skip);
            nfa.add_eps(skip, rs);
            nfa.add_eps(root, rs);
        } else {
            nfa.add_eps(root, rs);
        }
        nfa.accept.insert(re, rule.tag);
    }

    let cc = usize::from(cat_count);
    // State 0 = STOP_STATE (dead), State 1 = START_STATE.
    let mut dfa: Vec<DfaState> = vec![DfaState {
        accepting: false,
        tags: Vec::new(),
        trans: vec![0; cc],
    }];

    let start_set = nfa.eps_closure(&[root]);
    let mut set_to_id: BTreeMap<Vec<usize>, u16> = BTreeMap::new();
    set_to_id.insert(start_set.clone(), 1);
    dfa.push(make_dfa_state(&nfa, &start_set, cc));

    let mut queue: Vec<(u16, Vec<usize>)> = vec![(1, start_set)];
    let mut q_idx = 0;
    while q_idx < queue.len() {
        let (state_id, nfa_set) = queue[q_idx].clone();
        q_idx += 1;
        for cat in 0..cat_count {
            let mut next_seeds = Vec::new();
            for &u in &nfa_set {
                for edge in &nfa.edges[u] {
                    if let NfaEdge::Cat(ec, v) = *edge {
                        if ec == cat {
                            next_seeds.push(v);
                        }
                    }
                }
            }
            if next_seeds.is_empty() {
                continue;
            }
            let closed = nfa.eps_closure(&next_seeds);
            let next_id = if let Some(&id) = set_to_id.get(&closed) {
                id
            } else {
                let id = u16::try_from(dfa.len()).unwrap_or(u16::MAX);
                set_to_id.insert(closed.clone(), id);
                dfa.push(make_dfa_state(&nfa, &closed, cc));
                queue.push((id, closed));
                id
            };
            dfa[usize::from(state_id)].trans[usize::from(cat)] = next_id;
        }
    }
    dfa
}

fn starts_with_bof(expr: &Expr) -> bool {
    match expr {
        Expr::Bof => true,
        Expr::Seq(v) => v.first().is_some_and(starts_with_bof),
        _ => false,
    }
}

fn make_dfa_state(nfa: &Nfa, set: &[usize], cc: usize) -> DfaState {
    let mut accepting = false;
    let mut tag_set = BTreeSet::new();
    for &u in set {
        if let Some(&t) = nfa.accept.get(&u) {
            accepting = true;
            tag_set.insert(t);
        }
    }
    let tags = if !accepting {
        Vec::new()
    } else if tag_set.len() > 1 {
        // When both tagged and untagged rules match, ICU keeps the explicit non-zero tags
        // unless only 0 is present.
        let non_zero: Vec<i32> = tag_set.iter().copied().filter(|&t| t != 0).collect();
        if non_zero.is_empty() {
            vec![0]
        } else {
            non_zero
        }
    } else {
        tag_set.into_iter().collect()
    };
    DfaState {
        accepting,
        tags,
        trans: vec![0; cc],
    }
}

// ---------------------------------------------------------------------------
// UCPTrie fast 16-bit serializer (compatible with `super::Trie::parse`)
// ---------------------------------------------------------------------------

fn cat_at(spans: &[(u32, u32, u16)], cp: u32) -> u16 {
    let idx = spans.partition_point(|&(_, e, _)| e < cp);
    if idx < spans.len() && spans[idx].0 <= cp {
        spans[idx].2
    } else {
        0
    }
}

fn serialize_ucptrie(spans: &[(u32, u32, u16)]) -> Vec<u8> {
    let high_val = cat_at(spans, MAX_CP);
    // Smallest multiple of 512 in [0x10000, 0x110000] above any differing supplementary cp.
    let mut max_diff = 0x10000u32;
    for &(a, b, cat) in spans {
        if b >= 0x10000 && cat != high_val {
            let end = b + 1;
            if end > max_diff {
                max_diff = end;
            }
        }
        let _ = a;
    }
    let high_start = ((max_diff + 511) & !511).min(0x11_0000);

    // Data array: starts with ASCII 0..128 (two 64-entry blocks).
    let mut data: Vec<u16> = Vec::with_capacity(4096);
    for cp in 0u32..128 {
        data.push(cat_at(spans, cp));
    }

    // Deduplicated 64-entry BMP blocks (1024 entries in index[0..1024]).
    let mut bmp_blocks: HashMap<[u16; 64], u16> = HashMap::new();
    let mut block0 = [0u16; 64];
    block0.copy_from_slice(&data[0..64]);
    bmp_blocks.insert(block0, 0);
    let mut block1 = [0u16; 64];
    block1.copy_from_slice(&data[64..128]);
    bmp_blocks.insert(block1, 64);

    let mut index: Vec<u16> = vec![0; 1024];
    index[0] = 0;
    index[1] = 64;
    for b in 2usize..1024 {
        let base = (b as u32) << 6;
        let mut blk = [0u16; 64];
        for (k, slot) in blk.iter_mut().enumerate() {
            *slot = cat_at(spans, base + (k as u32));
        }
        let off = if let Some(&existing) = bmp_blocks.get(&blk) {
            existing
        } else {
            let off = u16::try_from(data.len()).unwrap_or(u16::MAX);
            data.extend_from_slice(&blk);
            bmp_blocks.insert(blk, off);
            off
        };
        index[b] = off;
    }

    // Supplementary planes 0x10000..high_start (small_index: i1 -> i2 -> i3 -> 16-entry data block).
    if high_start > 0x10000 {
        let num_i1 = (((high_start - 1) >> 14) - 4 + 1) as usize;
        // Reserve i1 slots at index[1024 .. 1024 + num_i1].
        let i1_base = 1024usize;
        index.resize(i1_base + num_i1, 0);

        let mut supp_data_blocks: HashMap<[u16; 16], u16> = HashMap::new();
        let mut i3_blocks: HashMap<[u16; 32], u16> = HashMap::new();
        let mut i2_blocks: HashMap<[u16; 32], u16> = HashMap::new();

        for p1 in 0..num_i1 {
            let c1 = ((p1 + 4) as u32) << 14;
            let mut i2 = [0u16; 32];
            for (p2, i2_slot) in i2.iter_mut().enumerate() {
                let c2 = c1 + ((p2 as u32) << 9);
                let mut i3 = [0u16; 32];
                for (p3, i3_slot) in i3.iter_mut().enumerate() {
                    let c3 = c2 + ((p3 as u32) << 4);
                    let mut dblk = [0u16; 16];
                    for (k, slot) in dblk.iter_mut().enumerate() {
                        let cp = c3 + (k as u32);
                        *slot = if cp < high_start {
                            cat_at(spans, cp)
                        } else {
                            high_val
                        };
                    }
                    let doff = if let Some(&ex) = supp_data_blocks.get(&dblk) {
                        ex
                    } else {
                        let off = u16::try_from(data.len()).unwrap_or(u16::MAX);
                        data.extend_from_slice(&dblk);
                        supp_data_blocks.insert(dblk, off);
                        off
                    };
                    *i3_slot = doff;
                }
                let i3_off = if let Some(&ex) = i3_blocks.get(&i3) {
                    ex
                } else {
                    let off = u16::try_from(index.len()).unwrap_or(u16::MAX);
                    index.extend_from_slice(&i3);
                    i3_blocks.insert(i3, off);
                    off
                };
                *i2_slot = i3_off;
            }
            let i2_off = if let Some(&ex) = i2_blocks.get(&i2) {
                ex
            } else {
                let off = u16::try_from(index.len()).unwrap_or(u16::MAX);
                index.extend_from_slice(&i2);
                i2_blocks.insert(i2, off);
                off
            };
            index[i1_base + p1] = i2_off;
        }
    }

    // Trailing HIGH_VALUE (-2) and ERROR_VALUE (-1).
    data.push(high_val);
    data.push(0);

    let data_len = data.len();
    let index_len = index.len();
    #[allow(clippy::cast_possible_truncation)]
    let options: u16 = (((data_len >> 16) & 0xF) << 12) as u16; // FAST (kind=0), 16-bit (width=0)
    #[allow(clippy::cast_possible_truncation)]
    let data_len_lo = (data_len & 0xFFFF) as u16;
    #[allow(clippy::cast_possible_truncation)]
    let shifted_high_start = (high_start >> 9) as u16;

    let mut out = Vec::with_capacity(16 + index_len * 2 + data_len * 2);
    out.extend_from_slice(&0x5472_6933u32.to_le_bytes()); // "3irT"
    out.extend_from_slice(&options.to_le_bytes());
    #[allow(clippy::cast_possible_truncation)]
    out.extend_from_slice(&(index_len as u16).to_le_bytes());
    out.extend_from_slice(&data_len_lo.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // index3_null_offset
    out.extend_from_slice(&0u16.to_le_bytes()); // data_null_offset
    out.extend_from_slice(&shifted_high_start.to_le_bytes());
    for u in index {
        out.extend_from_slice(&u.to_le_bytes());
    }
    for u in data {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn pad8(buf: &mut Vec<u8>) {
    while buf.len() % 8 != 0 {
        buf.push(0);
    }
}

/// Compiles UTF-16 ICU RBBI rules into ICU `.brk` format version 6 binary bytes.
pub fn compile_rules(rules_u16: &[u16]) -> Result<Vec<u8>, (UErrorCode, UParseError)> {
    let src = String::from_utf16(rules_u16)
        .map_err(|_| parse_err(UErrorCode::ILLEGAL_ARGUMENT_ERROR, 1, 1))?;
    let mut parser = Parser::new(&src);
    parser.parse_all()?;

    let stripped = strip_rules(&src);

    // Collect all CharClasses in forward rules and partition Unicode into categories.
    let mut sets = Vec::new();
    for r in &parser.forward_rules {
        collect_sets(&r.expr, &mut sets);
    }
    let (cat_count, spans) = build_categories(&sets);
    let dfa = build_dfa(&parser.forward_rules, &spans, cat_count, parser.uses_bof);

    // Build status table: index 0 is `[1, 0]` (default rule status `[0]`).
    let mut status_words: Vec<u32> = vec![1, 0];
    let mut status_map: HashMap<Vec<i32>, u16> = HashMap::new();
    status_map.insert(vec![0], 0);
    let mut state_status_idx: Vec<u16> = Vec::with_capacity(dfa.len());
    for st in &dfa {
        if !st.accepting || st.tags.is_empty() {
            state_status_idx.push(0);
        } else if let Some(&idx) = status_map.get(&st.tags) {
            state_status_idx.push(idx);
        } else {
            #[allow(clippy::cast_possible_truncation)]
            let idx = status_words.len() as u16;
            #[allow(clippy::cast_possible_truncation)]
            status_words.push(st.tags.len() as u32);
            for &t in &st.tags {
                status_words.push(t.cast_unsigned());
            }
            status_map.insert(st.tags.clone(), idx);
            state_status_idx.push(idx);
        }
    }

    // Serialize forward state table (`RBBIStateTable`, 16-bit cells).
    let width = 3 + usize::from(cat_count);
    let row_len = width * 2;
    let num_states = dfa.len();
    let ftable_flags = if parser.uses_bof { RBBI_BOF_REQUIRED } else { 0 };
    let mut ftable = Vec::with_capacity(TABLE_HEADER_LEN + num_states * row_len);
    #[allow(clippy::cast_possible_truncation)]
    {
        ftable.extend_from_slice(&(num_states as u32).to_le_bytes());
        ftable.extend_from_slice(&(row_len as u32).to_le_bytes());
        ftable.extend_from_slice(&(u32::from(cat_count)).to_le_bytes()); // dict_start = cat_count (no dict)
        ftable.extend_from_slice(&0u32.to_le_bytes()); // lookahead_size = 0
        ftable.extend_from_slice(&ftable_flags.to_le_bytes());
    }
    for (i, st) in dfa.iter().enumerate() {
        let accepting: u16 = u16::from(st.accepting);
        let lookahead: u16 = 0;
        let tags: u16 = state_status_idx[i];
        ftable.extend_from_slice(&accepting.to_le_bytes());
        ftable.extend_from_slice(&lookahead.to_le_bytes());
        ftable.extend_from_slice(&tags.to_le_bytes());
        for &nxt in &st.trans {
            ftable.extend_from_slice(&nxt.to_le_bytes());
        }
    }

    let trie_bytes = serialize_ucptrie(&spans);
    let source_bytes = stripped.as_bytes();
    let mut status_bytes = Vec::with_capacity(status_words.len() * 4);
    for w in status_words {
        status_bytes.extend_from_slice(&w.to_le_bytes());
    }

    // Assemble `.brk` version 6 image with 8-byte aligned sections.
    let mut out = vec![0u8; HEADER_LEN];

    let ftable_off = out.len();
    let ftable_len = ftable.len();
    out.extend_from_slice(&ftable);
    pad8(&mut out);

    let trie_off = out.len();
    let trie_len = trie_bytes.len();
    out.extend_from_slice(&trie_bytes);
    pad8(&mut out);

    let status_off = out.len();
    let status_len = status_bytes.len();
    out.extend_from_slice(&status_bytes);
    pad8(&mut out);

    let source_off = out.len();
    let source_len = source_bytes.len();
    out.extend_from_slice(source_bytes);
    pad8(&mut out);

    let total_len = out.len();

    // Write `RBBIDataHeader`.
    let write_u32 = |buf: &mut [u8], off: usize, val: usize| {
        #[allow(clippy::cast_possible_truncation)]
        buf[off..off + 4].copy_from_slice(&(val as u32).to_le_bytes());
    };
    out[0..4].copy_from_slice(&MAGIC.to_le_bytes());
    out[4..8].copy_from_slice(&[6, 0, 0, 0]);
    write_u32(&mut out, 8, total_len);
    write_u32(&mut out, 12, usize::from(cat_count));
    write_u32(&mut out, 16, ftable_off);
    write_u32(&mut out, 20, ftable_len);
    write_u32(&mut out, 24, 0); // rtable_off = 0 (none)
    write_u32(&mut out, 28, 0); // rtable_len = 0
    write_u32(&mut out, 32, trie_off);
    write_u32(&mut out, 36, trie_len);
    write_u32(&mut out, 40, source_off);
    write_u32(&mut out, 44, source_len);
    write_u32(&mut out, 48, status_off);
    write_u32(&mut out, 52, status_len);

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rbbi::{cache, Rules, Text};
    use std::borrow::Cow;

    #[test]
    fn compiles_and_runs_status_rules() {
        let src = r"
$LN = [[:letter:] [:number:]];
$S = [.;,:];

!!forward;
$LN+ {1};
[^.]+ {4};
$S+ {42};
!!reverse;
$LN+ {1};
[^.]+ {4};
$S+ {42};
!!safe_forward;
!!safe_reverse;
";
        let u16s: Vec<u16> = src.encode_utf16().collect();
        let bin = compile_rules(&u16s).expect("compile");
        let rules = Rules::from_binary(Cow::Owned(bin)).expect("load");
        let mut rb = cache::RuleBased::new(rules, false);
        rb.set_text(Text::new("sdfkjsdf88á.... ,;".as_bytes()));
        let mut got = vec![(rb.current(), rb.rule_status_vec())];
        while rb.next_boundary() != cache::DONE {
            got.push((rb.current(), rb.rule_status_vec()));
        }
        assert_eq!(
            got,
            vec![
                (0, vec![0]),
                (12, vec![1, 4]),
                (16, vec![42]),
                (19, vec![4]),
            ]
        );
    }

    #[test]
    fn reports_missing_semicolon_and_malformed_set() {
        let u1: Vec<u16> = r"[\p{Letter}\uFFFD]+;[:number:]+".encode_utf16().collect();
        let (code, pe) = compile_rules(&u1).unwrap_err();
        assert_eq!(code, U_BRK_SEMICOLON_EXPECTED);
        assert_eq!((pe.line, pe.offset), (1, 31));

        let u2: Vec<u16> = "[[".encode_utf16().collect();
        let (code, pe) = compile_rules(&u2).unwrap_err();
        assert_eq!(code, U_MALFORMED_SET);
        assert_eq!((pe.line, pe.offset), (1, 1));
    }
}
