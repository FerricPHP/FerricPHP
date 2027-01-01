// Derived from SQLite 3.45.1 ext/fts5/fts5parse.y and fts5_expr.c, which are in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The language of FTS5's searches. The rows are found by [`super::walk`].

use super::{Result, LONGEST_WORD};
pub(crate) use crate::fts::definition::Detail;
use crate::fts::tokenize::Tokenizer;
use std::rc::Rc;

/// `FTS5_DEFAULT_NEARDIST`
const DEFAULT_DISTANCE: i64 = 10;
/// `SQLITE_FTS5_MAX_EXPR_DEPTH`
const MOST_DEPTH: usize = 256;
/// What the parser of `SQLite` can have open at a time. (`fts5YYSTACKDEPTH`)
const MOST_OPEN: usize = 99;

/// What a search has to know of its table.
pub(crate) struct Language<'a> {
    pub columns: &'a [String],
    pub tokenizer: &'a Tokenizer,
    /// Whether the index has the places of the words, or their columns only, or neither.
    pub detail: Detail,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Term {
    pub word: Vec<u8>,
    pub is_prefix: bool,
}

/// Words that follow each other.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Phrase {
    pub terms: Vec<Term>,
    /// Whether a column has to begin with them: `^`.
    pub is_first: bool,
}

/// Phrases that are near each other, or a single one. The phrases have their numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Near {
    pub phrases: Vec<usize>,
    pub distance: i64,
    /// The columns they can be in, in their order. None for all.
    pub columns: Option<Vec<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    /// Without a word nothing is found.
    Nothing(Near),
    Near(Near),
    And(Vec<Node>),
    Or(Vec<Node>),
    Not(Box<[Node; 2]>),
}

/// A search as it was read. (`Fts5Expr`)
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Search {
    pub phrases: Vec<Phrase>,
    pub root: Node,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    End,
    Or,
    And,
    Not,
    Text,
    Open,
    Close,
    OpenColumns,
    CloseColumns,
    Colon,
    Comma,
    Plus,
    Star,
    Minus,
    Caret,
}

struct Parser<'a> {
    language: &'a Language<'a>,
    text: &'a [u8],
    at: usize,
    /// The next token and its text.
    kind: Kind,
    token: &'a [u8],
    /// How many tokens and parts wait for what comes.
    open: usize,
    /// The phrases that count, in their order (`apPhrase`).
    phrases: Vec<Phrase>,
}

fn utf8(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn near_token(token: &[u8]) -> String {
    format!("fts5: syntax error near \"{}\"", utf8(token))
}

/// `sqlite3Fts5IsBareword()`
fn is_in_word(byte: u8) -> bool {
    byte >= 0x80 || byte.is_ascii_alphanumeric() || byte == b'_' || byte == 0x1a
}

/// `sqlite3Fts5Dequote()` of a token.
fn dequoted(token: &[u8]) -> Vec<u8> {
    let Some(inside) = token.strip_prefix(b"\"") else {
        return token.to_vec();
    };
    let mut out = Vec::with_capacity(inside.len());
    let mut bytes = inside.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        if byte == b'"' && bytes.next_if_eq(&b'"').is_none() {
            break;
        }
        out.push(byte);
    }
    out
}

/// How high the tree is. (`iHeight`)
fn height(node: &Node) -> usize {
    match node {
        Node::Nothing(_) | Node::Near(_) => 0,
        Node::And(all) | Node::Or(all) => 1 + all.iter().map(height).max().unwrap_or(0),
        Node::Not(two) => 1 + height(&two[0]).max(height(&two[1])),
    }
}

/// `sqlite3Fts5ParseNode()` for two parts.
fn join(kind: Kind, left: Node, right: Node) -> Result<Node> {
    let node = match (kind, left, right) {
        (Kind::Not, left, right) => Node::Not(Box::new([left, right])),
        (Kind::And, left, right) => {
            let mut all = match left {
                Node::And(all) => all,
                left => vec![left],
            };
            match right {
                Node::And(more) => all.extend(more),
                right => all.push(right),
            }
            Node::And(all)
        }
        (_, left, right) => {
            let mut all = match left {
                Node::Or(all) => all,
                left => vec![left],
            };
            match right {
                Node::Or(more) => all.extend(more),
                right => all.push(right),
            }
            Node::Or(all)
        }
    };
    if height(&node) > MOST_DEPTH {
        let why = format!("fts5 expression tree is too large (maximum depth {MOST_DEPTH})");
        return Err(why);
    }
    Ok(node)
}

/// `fts5ParseSetColset()`
fn limit_columns(node: &mut Node, columns: &[usize]) {
    match node {
        Node::Near(near) => {
            let Some(own) = &mut near.columns else {
                near.columns = Some(columns.to_vec());
                return;
            };
            own.retain(|column| columns.contains(column));
            if own.is_empty() {
                *node = Node::Nothing(std::mem::take(near));
            }
        }
        Node::Nothing(_) => {}
        Node::And(all) | Node::Or(all) => {
            all.iter_mut().for_each(|node| limit_columns(node, columns));
        }
        Node::Not(two) => two.iter_mut().for_each(|node| limit_columns(node, columns)),
    }
}

impl<'a> Parser<'a> {
    /// Does `inside` while `count` tokens and parts before it wait.
    fn within<T>(
        &mut self,
        count: usize,
        inside: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        self.open += count;
        if self.open >= MOST_OPEN {
            return Err("fts5: parser stack overflow".to_string());
        }
        let out = inside(self);
        self.open -= count;
        out
    }

    /// Reads the next token. (`fts5ExprGetToken()`)
    fn advance(&mut self) -> Result<()> {
        let text = self.text;
        let is_space = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r');
        self.at += text[self.at..].iter().take_while(|b| is_space(b)).count();
        let rest = &text[self.at..];
        let Some(&first) = rest.first() else {
            (self.kind, self.token) = (Kind::End, b"");
            return Ok(());
        };
        let single = match first {
            b'(' => Some(Kind::Open),
            b')' => Some(Kind::Close),
            b'{' => Some(Kind::OpenColumns),
            b'}' => Some(Kind::CloseColumns),
            b':' => Some(Kind::Colon),
            b',' => Some(Kind::Comma),
            b'+' => Some(Kind::Plus),
            b'*' => Some(Kind::Star),
            b'-' => Some(Kind::Minus),
            b'^' => Some(Kind::Caret),
            _ => None,
        };
        let size = if single.is_some() {
            1
        } else if first == b'"' {
            let mut end = 1;
            loop {
                match rest.get(end) {
                    None => return Err("unterminated string".to_string()),
                    Some(b'"') if rest.get(end + 1) != Some(&b'"') => break end + 1,
                    Some(b'"') => end += 2,
                    Some(_) => end += 1,
                }
            }
        } else {
            rest.iter().take_while(|b| is_in_word(**b)).count()
        };
        if size == 0 {
            return Err(near_token(&rest[..1]));
        }
        self.token = &rest[..size];
        self.at += size;
        self.kind = single.unwrap_or(match self.token {
            b"OR" => Kind::Or,
            b"NOT" => Kind::Not,
            b"AND" => Kind::And,
            _ => Kind::Text,
        });
        Ok(())
    }

    /// Takes the token if it is of `kind`.
    fn take(&mut self, kind: Kind) -> Result<&'a [u8]> {
        let token = self.token;
        if self.kind != kind {
            return Err(near_token(token));
        }
        self.advance()?;
        Ok(token)
    }

    fn expression(&mut self, above: u8) -> Result<Node> {
        let mut left = self.part()?;
        loop {
            let binds = match self.kind {
                Kind::Or => 1,
                Kind::And => 2,
                Kind::Not => 3,
                _ => return Ok(left),
            };
            if binds <= above {
                return Ok(left);
            }
            let kind = self.kind;
            self.advance()?;
            let right = self.within(2, |p| p.expression(binds))?;
            left = join(kind, left, right)?;
        }
    }

    /// What stands between `AND`, `OR` and `NOT`.
    fn part(&mut self) -> Result<Node> {
        if self.kind == Kind::Open {
            self.advance()?;
            let inside = self.within(1, |p| p.expression(0))?;
            self.take(Kind::Close)?;
            return Ok(inside);
        }
        let (first, is_group) = self.near(true)?;
        let mut list = first;
        if is_group {
            return Ok(list);
        }
        while let Kind::Minus | Kind::OpenColumns | Kind::Text | Kind::Caret = self.kind {
            let next = self.within(1, |p| p.near(false))?.0;
            list = self.follow(list, next)?;
        }
        Ok(list)
    }

    /// Phrases without a word between them: all have to be there, but those that are empty.
    /// (`sqlite3Fts5ParseImplicitAnd()`)
    fn follow(&mut self, left: Node, right: Node) -> Result<Node> {
        if let Node::Nothing(near) = &right {
            self.forget(near);
            return Ok(left);
        }
        let (mut others, last) = match left {
            Node::And(mut all) => {
                let last = all.pop();
                (all, last)
            }
            left => (Vec::new(), Some(left)),
        };
        match last {
            Some(Node::Nothing(near)) => {
                let (gone, mut right) = (near.phrases.first().copied(), right);
                self.forget(&near);
                if let (Some(gone), Node::Near(near)) = (gone, &mut right) {
                    let behind = near.phrases.iter_mut().filter(|n| **n > gone);
                    behind.for_each(|number| *number -= 1);
                }
                if others.is_empty() {
                    return Ok(right);
                }
                others.push(right);
                Ok(Node::And(others))
            }
            Some(last) if others.is_empty() => join(Kind::And, last, right),
            last => {
                others.extend(last);
                join(Kind::And, Node::And(others), right)
            }
        }
    }

    /// Takes the one empty phrase of `near` away.
    fn forget(&mut self, near: &Near) {
        if let Some(number) = near.phrases.first() {
            self.phrases.remove(*number);
        }
    }

    /// Phrases, with the columns they are to be in. Where `can_group`, an expression in
    /// parentheses can follow the columns, which the second value says.
    fn near(&mut self, can_group: bool) -> Result<(Node, bool)> {
        let columns = match self.kind {
            Kind::Minus | Kind::OpenColumns => Some(self.columns()?),
            Kind::Text => {
                let token = self.token;
                self.advance()?;
                if self.kind != Kind::Colon {
                    return Ok((self.phrases_from(token)?, false));
                }
                Some(vec![self.column(token)?])
            }
            _ => None,
        };
        let Some(columns) = columns else {
            return Ok((self.phrases()?, false));
        };
        self.take(Kind::Colon)?;
        if can_group && self.kind == Kind::Open {
            self.advance()?;
            let mut inside = self.within(3, |p| p.expression(0))?;
            self.take(Kind::Close)?;
            self.limit(&mut inside, &columns)?;
            return Ok((inside, true));
        }
        let mut node = self.phrases()?;
        self.limit(&mut node, &columns)?;
        Ok((node, false))
    }

    fn limit(&self, node: &mut Node, columns: &[usize]) -> Result<()> {
        if self.language.detail == Detail::None {
            return Err("fts5: column queries are not supported (detail=none)".to_string());
        }
        limit_columns(node, columns);
        Ok(())
    }

    /// The column that a token names. (`sqlite3Fts5ParseColset()`)
    fn column(&self, token: &[u8]) -> Result<usize> {
        let name = utf8(&dequoted(token));
        let mut all = self.language.columns.iter();
        let found = all.position(|column| column.eq_ignore_ascii_case(&name));
        found.ok_or_else(|| format!("no such column: {name}"))
    }

    /// `{a b}`, `-{a b}` and `-a`.
    fn columns(&mut self) -> Result<Vec<usize>> {
        let is_other = self.kind == Kind::Minus;
        if is_other {
            self.advance()?;
        }
        let mut all = Vec::new();
        if is_other && self.kind == Kind::Text {
            let token = self.token;
            self.advance()?;
            all.push(self.column(token)?);
        } else {
            self.take(Kind::OpenColumns)?;
            loop {
                let token = self.take(Kind::Text)?;
                all.push(self.column(token)?);
                if self.kind != Kind::Text {
                    break;
                }
            }
            self.take(Kind::CloseColumns)?;
        }
        if is_other {
            return Ok((0..self.language.columns.len())
                .filter(|column| !all.contains(column))
                .collect());
        }
        all.sort_unstable();
        all.dedup();
        Ok(all)
    }

    fn phrases(&mut self) -> Result<Node> {
        if self.kind == Kind::Caret {
            self.advance()?;
            let token = self.take(Kind::Text)?;
            let number = self.phrase(token)?;
            self.phrases[number].is_first = !self.phrases[number].terms.is_empty();
            return self.whole(Near {
                phrases: vec![number],
                ..Near::default()
            });
        }
        let token = self.take(Kind::Text)?;
        self.phrases_from(token)
    }

    /// The phrases that begin with `token`, which has been taken: `NEAR(a b, 3)` or one.
    fn phrases_from(&mut self, token: &[u8]) -> Result<Node> {
        let mut near = Near::default();
        if self.kind != Kind::Open {
            near.phrases.push(self.phrase(token)?);
            return self.whole(near);
        }
        self.advance()?;
        loop {
            let first = self.take(Kind::Text)?;
            let number = self.phrase(first)?;
            // (`sqlite3Fts5ParseNearset()`: of empty ones at most one stays.)
            match near.phrases.last() {
                Some(_) if self.phrases[number].terms.is_empty() => {
                    self.phrases.pop();
                }
                Some(&last) if self.phrases[last].terms.is_empty() => {
                    self.phrases.remove(last);
                }
                _ => near.phrases.push(number),
            }
            if self.kind != Kind::Text {
                break;
            }
        }
        let mut distance: &[u8] = b"";
        if self.kind == Kind::Comma {
            self.advance()?;
            distance = self.take(Kind::Text)?;
        }
        self.take(Kind::Close)?;
        if token != b"NEAR" {
            return Err(near_token(token));
        }
        near.distance = DEFAULT_DISTANCE;
        if !distance.is_empty() {
            let digits = distance.iter().all(u8::is_ascii_digit);
            if !digits {
                return Err(format!("expected integer, got \"{}\"", utf8(distance)));
            }
            // (As an `int` counts.)
            let add = |n: i32, digit: &u8| n.wrapping_mul(10).wrapping_add(i32::from(digit - b'0'));
            near.distance = distance.iter().fold(0i32, add).into();
        }
        self.whole(near)
    }

    /// A node of `near`. (`sqlite3Fts5ParseNode()`)
    fn whole(&mut self, near: Near) -> Result<Node> {
        let is_empty = |number: &usize| self.phrases[*number].terms.is_empty();
        let nothing = near.phrases.iter().any(is_empty);
        let first = &self.phrases[near.phrases[0]];
        let is_single = near.phrases.len() == 1;
        if self.language.detail != Detail::Full
            && (!is_single || first.terms.len() > 1 || first.is_first)
        {
            let what = if is_single { "phrase" } else { "NEAR" };
            return Err(format!(
                "fts5: {what} queries are not supported (detail!=full)"
            ));
        }
        Ok(if nothing {
            Node::Nothing(near)
        } else {
            Node::Near(near)
        })
    }

    /// Words with `+` between them, of which `token` has been taken; its number.
    /// (`sqlite3Fts5ParseTerm()`)
    fn phrase(&mut self, token: &[u8]) -> Result<usize> {
        let mut phrase = Phrase::default();
        let mut token = token;
        loop {
            let is_prefix = self.kind == Kind::Star;
            if is_prefix {
                self.advance()?;
            }
            let text = dequoted(token);
            let of_query = self.language.tokenizer;
            of_query.words(&text, &mut |word, _, _| {
                phrase.terms.push(Term {
                    word: word[..word.len().min(LONGEST_WORD)].to_vec(),
                    is_prefix: false,
                });
            });
            if let Some(last) = phrase.terms.last_mut() {
                last.is_prefix = is_prefix;
            }
            if self.kind != Kind::Plus {
                break;
            }
            self.advance()?;
            token = self.take(Kind::Text)?;
        }
        self.phrases.push(phrase);
        Ok(self.phrases.len() - 1)
    }
}

impl Search {
    /// Reads `text`, a search in `column` or, if it is None, in all.
    /// (`sqlite3Fts5ExprNew()`)
    pub fn read(language: &Language<'_>, column: Option<usize>, text: &[u8]) -> Result<Self> {
        let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
        let mut parser = Parser {
            language,
            text: &text[..end],
            at: 0,
            kind: Kind::End,
            token: b"",
            open: 0,
            phrases: Vec::new(),
        };
        parser.advance()?;
        let mut root = parser.expression(0)?;
        if parser.kind != Kind::End {
            return Err(near_token(parser.token));
        }
        if let Some(column) = column {
            parser.limit(&mut root, &[column])?;
        }
        let phrases = parser.phrases;
        Ok(Self { phrases, root })
    }

    /// Whether `word` is that of the phrase, which has no other one, in a column where the phrase
    /// can be.
    pub(super) fn is_word(&self, phrase: usize, word: &[u8], column: usize) -> bool {
        let [term] = &self.phrases[phrase].terms[..] else {
            return false;
        };
        let is_it = if term.is_prefix {
            word.starts_with(&term.word)
        } else {
            word == term.word
        };
        is_it
            && self.near_of(&self.root, phrase).is_some_and(|near| {
                let columns = near.columns.as_ref();
                columns.is_none_or(|columns| columns.contains(&column))
            })
    }

    fn near_of<'a>(&'a self, node: &'a Node, phrase: usize) -> Option<&'a Near> {
        match node {
            Node::Near(near) | Node::Nothing(near) => {
                near.phrases.contains(&phrase).then_some(near)
            }
            Node::And(all) | Node::Or(all) => all.iter().find_map(|n| self.near_of(n, phrase)),
            Node::Not(two) => two.iter().find_map(|n| self.near_of(n, phrase)),
        }
    }

    /// The phrases that count for a row of which only the texts are known. `places` gives where
    /// phrases are in them. (`sqlite3Fts5ExprCheckPoslists()`)
    pub(super) fn phrases_of_text(&self, places: &dyn Fn(&[usize]) -> Vec<Vec<i64>>) -> Vec<usize> {
        fn visit(
            node: &Node,
            places: &dyn Fn(&[usize]) -> Vec<Vec<i64>>,
            seen: &mut Vec<usize>,
        ) -> bool {
            let before = seen.len();
            let is_found = match node {
                Node::Nothing(near) | Node::Near(near) => {
                    seen.extend(&near.phrases);
                    let first = near.phrases.first();
                    first.is_some_and(|first| !places(&[*first])[0].is_empty())
                }
                Node::And(all) => all.iter().all(|node| visit(node, places, seen)),
                Node::Or(all) => all
                    .iter()
                    .fold(false, |found, node| visit(node, places, seen) | found),
                Node::Not(two) => visit(&two[0], places, seen) && !visit(&two[1], places, seen),
            };
            if !is_found && matches!(node, Node::And(_) | Node::Not(_)) {
                seen.truncate(before);
            }
            is_found
        }
        let mut seen = Vec::new();
        visit(&self.root, places, &mut seen);
        seen
    }

    /// Both searches have to find a row. (`sqlite3Fts5ExprAnd()`)
    pub fn and(mut self, other: Self) -> Result<Self> {
        fn shift(node: &mut Node, by: usize) {
            match node {
                Node::Near(near) | Node::Nothing(near) => {
                    near.phrases.iter_mut().for_each(|number| *number += by);
                }
                Node::And(all) | Node::Or(all) => all.iter_mut().for_each(|n| shift(n, by)),
                Node::Not(two) => two.iter_mut().for_each(|n| shift(n, by)),
            }
        }
        let mut right = other.root;
        shift(&mut right, self.phrases.len());
        self.phrases.extend(other.phrases);
        self.root = join(Kind::And, self.root, right)?;
        Ok(self)
    }
}

/// The places of a word or a phrase, row by row. A place is its column times 2^32 and its
/// position.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Places {
    /// The rowids in their order, and where the places of each begin and end.
    rows: Vec<(i64, usize, usize)>,
    all: Vec<i64>,
}

impl Places {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Adds a place to the last row.
    pub fn push(&mut self, place: i64) {
        self.all.push(place);
    }

    fn end(&self) -> usize {
        self.rows.last().map_or(0, |row| row.2)
    }

    /// Ends the row, whose places were added. One without any is left out.
    pub fn end_row(&mut self, rowid: i64) {
        let start = self.end();
        if self.all.len() > start {
            self.rows.push((rowid, start, self.all.len()));
        }
    }

    /// Puts the places that were added since the last row in their order.
    pub fn sort_row(&mut self) {
        let start = self.end();
        self.all[start..].sort_unstable();
    }

    pub fn row(&self, number: usize) -> (i64, &[i64]) {
        let (rowid, start, end) = self.rows[number];
        (rowid, &self.all[start..end])
    }

    /// Leaves of the places of a row those that `places` has.
    pub fn keep(&mut self, number: usize, places: &[i64]) {
        let (_, start, end) = &mut self.rows[number];
        *end = *start + places.len();
        self.all[*start..*end].copy_from_slice(places);
    }

    /// The number of the row `rowid`.
    pub fn find(&self, rowid: i64) -> Option<usize> {
        self.rows.binary_search_by_key(&rowid, |row| row.0).ok()
    }

    pub fn of(&self, rowid: i64) -> Option<&[i64]> {
        Some(self.row(self.find(rowid)?).1)
    }

    /// The same in `columns` only. Rows with none of them stay if `keeps_empty`.
    pub fn in_columns(&self, columns: &[usize], keeps_empty: bool) -> Self {
        let mut out = Self::default();
        for (rowid, start, end) in &self.rows {
            let first = out.all.len();
            let places = self.all[*start..*end].iter();
            let is_in = |place: &&i64| columns.contains(&((**place >> 32) as usize));
            out.all.extend(places.filter(is_in));
            if keeps_empty || out.all.len() > first {
                out.rows.push((*rowid, first, out.all.len()));
            }
        }
        out
    }

    /// The rows that have a place.
    pub fn filled_rows(&self) -> Vec<i64> {
        let rows = self.rows.iter().filter(|(_, start, end)| end > start);
        rows.map(|row| row.0).collect()
    }

    /// How many rows have a place.
    pub fn filled(&self) -> usize {
        let rows = self.rows.iter();
        rows.filter(|(_, start, end)| end > start).count()
    }
}

/// Rows of a word, or of several, from all segments of an index.
pub(crate) struct Gathered {
    /// The rowid, the word, the age of the segment, and the bytes of the places.
    rows: Vec<(i64, Vec<u8>, usize, std::ops::Range<usize>)>,
    bytes: Vec<u8>,
    is_sorted: bool,
}

impl Gathered {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            bytes: Vec::new(),
            is_sorted: true,
        }
    }

    /// Adds a row of a segment; 0 is the age of the newest. The word is only needed where there
    /// are several. Without places the row is gone.
    pub fn add(&mut self, rowid: i64, word: &[u8], age: usize, places: &[u8]) {
        let start = self.bytes.len();
        self.bytes.extend_from_slice(places);
        self.is_sorted &= self.rows.last().is_none_or(|(last, ..)| *last < rowid);
        let places = start..self.bytes.len();
        self.rows.push((rowid, word.to_vec(), age, places));
    }

    /// The places that `read` gives for the bytes. Of a row and a word only the newest segment
    /// counts.
    pub fn places(mut self, read: impl Fn(&[u8], &mut Places) -> Result<()>) -> Result<Places> {
        if !self.is_sorted {
            let rows = &mut self.rows;
            rows.sort_by(|a, b| (a.0, &a.1, a.2).cmp(&(b.0, &b.1, b.2)));
            rows.dedup_by(|b, a| (a.0, &a.1) == (b.0, &b.1));
        }
        let mut out = Places::default();
        let rows = self.rows.into_iter().filter(|row| !row.3.is_empty());
        let mut rows = rows.peekable();
        while let Some((rowid, _, _, places)) = rows.next() {
            read(&self.bytes[places], &mut out)?;
            let mut is_merged = false;
            while let Some((_, _, _, places)) = rows.next_if(|next| next.0 == rowid) {
                read(&self.bytes[places], &mut out)?;
                is_merged = true;
            }
            if is_merged {
                out.sort_row();
            }
            out.end_row(rowid);
        }
        Ok(out)
    }
}

/// The numbers of the rows that all of `lists` have, each once.
pub(crate) fn common_rows(lists: &[&Places], mut each: impl FnMut(i64, &[usize])) {
    let mut at = vec![0; lists.len()];
    let Some(first) = lists.first() else {
        return;
    };
    'rows: while at[0] < first.len() {
        let mut rowid = first.rows[at[0]].0;
        let mut same = 1;
        let mut i = 1 % lists.len();
        while same < lists.len() {
            let (list, place) = (lists[i], &mut at[i]);
            // (Most rows are the next one.)
            while *place < list.len() && list.rows[*place].0 < rowid {
                *place += 1;
            }
            let Some((next, ..)) = list.rows.get(*place) else {
                break 'rows;
            };
            if *next == rowid {
                same += 1;
            } else {
                (rowid, same) = (*next, 1);
            }
            i = (i + 1) % lists.len();
        }
        each(rowid, &at);
        at[0] += 1;
    }
}

/// The places where the words of a phrase follow each other. If it `is_first`, only those where a
/// column begins. (`fts5ExprPhraseIsMatch()`)
pub(super) fn places_of_phrase(words: &[Rc<Places>], is_first: bool) -> Places {
    let mut out = Places::default();
    let lists: Vec<&Places> = words.iter().map(|places| &**places).collect();
    common_rows(&lists, |rowid, at| {
        let (_, first) = lists[0].row(at[0]);
        let others: Vec<&[i64]> = (1..lists.len()).map(|i| lists[i].row(at[i]).1).collect();
        for &place in first {
            let follows =
                |(i, list): (usize, &&[i64])| list.binary_search(&(place + i as i64 + 1)).is_ok();
            if (!is_first || place as u32 == 0) && others.iter().enumerate().all(follows) {
                out.push(place);
            }
        }
        out.end_row(rowid);
    });
    out
}

/// What of the places of phrases in one row is near each other; empty if none is.
/// (`fts5ExprNearIsMatch()`)
pub(super) fn near_places(lists: &[&[i64]], sizes: &[usize], distance: i64) -> Vec<Vec<i64>> {
    let mut out = vec![Vec::new(); lists.len()];
    let mut at = vec![0usize; lists.len()];
    loop {
        let mut most = lists[0][at[0]];
        loop {
            let mut is_match = true;
            for (i, list) in lists.iter().enumerate() {
                let least = most - sizes[i] as i64 - distance;
                let here = list[at[i]];
                if here < least || here > most {
                    is_match = false;
                    while list[at[i]] < least {
                        at[i] += 1;
                        if at[i] == list.len() {
                            return out;
                        }
                    }
                    most = most.max(list[at[i]]);
                }
            }
            if is_match {
                break;
            }
        }
        for (i, list) in lists.iter().enumerate() {
            if out[i].last() != Some(&list[at[i]]) {
                out[i].push(list[at[i]]);
            }
        }
        // The one whose next place is the first goes on.
        let next = |i: usize| lists[i].get(at[i] + 1).copied().unwrap_or(1 << 62);
        let mut first = 0;
        for i in 1..lists.len() {
            if next(i) < next(first) {
                first = i;
            }
        }
        at[first] += 1;
        if at[first] == lists[first].len() {
            return out;
        }
    }
}
