// Derived from SQLite 3.45.1 ext/fts3/fts3_expr.c and ext/fts3/fts3.c, which are in the public
// domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The language of the searches of FTS3 and FTS4.
//!
//! The rows are found by [`super::walk`].

use super::Result;
use crate::fts::tokenize::Tokenizer;
use crate::fts5::expr::{common_rows, Places};

/// `SQLITE_FTS3_DEFAULT_NEAR_PARAM`
const DEFAULT_DISTANCE: i64 = 10;
/// `SQLITE_FTS3_MAX_EXPR_DEPTH`
const MOST_DEPTH: u32 = 12;
/// `SQLITE_MAX_EXPR_DEPTH`
const MOST_NESTED: i32 = 1000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Token {
    pub word: Vec<u8>,
    pub is_prefix: bool,
    /// Whether it has to be the first word of a column.
    pub is_first: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Phrase {
    pub tokens: Vec<Token>,
    /// The column it has to be in; None for all.
    pub column: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    /// The number of a phrase.
    Phrase(usize),
    /// A phrase or a `Near`, the phrase after it, and how far they can be from each other.
    Near(Box<Node>, usize, i64),
    Not(Box<[Node; 2]>),
    And(Vec<Node>),
    Or(Vec<Node>),
}

/// The operators, the one that binds most first. (`FTSQUERY_NEAR` and its like)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Operator {
    Near(i64),
    Not,
    And,
    Or,
}

impl Operator {
    fn rank(self) -> u8 {
        match self {
            Self::Near(_) => 1,
            Self::Not => 2,
            Self::And => 3,
            Self::Or => 4,
        }
    }
}

/// What a search has to know of its table.
pub(super) struct Language<'a> {
    pub columns: &'a [String],
    pub tokenizer: &'a Tokenizer,
    pub is_fts4: bool,
    /// The column that is searched if the search names none.
    pub column: Option<usize>,
}

/// Why a search can't be read.
enum Mistake {
    Malformed,
    TooDeep,
}

enum Next {
    Operator(Operator),
    /// A phrase, or what stood in parentheses.
    Part(Node),
    /// Nothing that counts.
    Nothing,
    End,
}

struct Parser<'a> {
    language: &'a Language<'a>,
    text: &'a [u8],
    phrases: Vec<Phrase>,
    nested: i32,
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

impl Parser<'_> {
    fn byte(&self, at: usize) -> u8 {
        self.text.get(at).copied().unwrap_or(0)
    }

    /// `getNextNode()`
    fn next(&mut self, at: &mut usize) -> std::result::Result<Next, Mistake> {
        while *at < self.text.len() && is_space(self.text[*at]) {
            *at += 1;
        }
        if *at >= self.text.len() {
            return Ok(Next::End);
        }
        let rest = &self.text[*at..];
        let keywords: [(&[u8], Operator); 4] = [
            (b"OR", Operator::Or),
            (b"AND", Operator::And),
            (b"NOT", Operator::Not),
            (b"NEAR", Operator::Near(DEFAULT_DISTANCE)),
        ];
        for (word, mut operator) in keywords {
            if !rest.starts_with(word) {
                continue;
            }
            let mut end = word.len();
            if matches!(operator, Operator::Near(_)) && rest.get(4) == Some(&b'/') {
                let digits = rest[5..].iter().take_while(|b| b.is_ascii_digit());
                let digits: Vec<u8> = digits.copied().collect();
                if !digits.is_empty() {
                    end += 1 + digits.len();
                    let add = |n: i64, d: &u8| (n * 10 + i64::from(d - b'0')).min(0x7fff_ffff);
                    operator = Operator::Near(digits.iter().fold(0, add));
                }
            }
            let after = self.byte(*at + end);
            if is_space(after) || matches!(after, b'"' | b'(' | b')' | 0) {
                *at += end;
                return Ok(Next::Operator(operator));
            }
        }
        match rest[0] {
            b'"' => {
                let Some(size) = rest[1..].iter().position(|b| *b == b'"') else {
                    return Err(Mistake::Malformed);
                };
                let inside = &rest[1..=size];
                let mut phrase = Phrase {
                    tokens: Vec::new(),
                    column: self.language.column,
                };
                let tokenizer = self.language.tokenizer;
                tokenizer.words(inside, &mut |word, start, end| {
                    phrase.tokens.push(Token {
                        word: word.to_vec(),
                        is_prefix: inside.get(end) == Some(&b'*'),
                        is_first: start > 0 && inside[start - 1] == b'^',
                    });
                });
                *at += size + 2;
                Ok(Next::Part(self.add(phrase)))
            }
            b'(' => {
                self.nested += 1;
                if self.nested > MOST_NESTED {
                    return Err(Mistake::Malformed);
                }
                *at += 1;
                Ok(self.parse(at)?.map_or(Next::Nothing, Next::Part))
            }
            b')' => {
                self.nested -= 1;
                *at += 1;
                Ok(Next::End)
            }
            _ => Ok(self.word(at)),
        }
    }

    fn add(&mut self, phrase: Phrase) -> Node {
        self.phrases.push(phrase);
        Node::Phrase(self.phrases.len() - 1)
    }

    /// A word, which can have a column before it. (`getNextToken()`)
    fn word(&mut self, at: &mut usize) -> Next {
        let rest = &self.text[*at..];
        let mut column = self.language.column;
        for (number, name) in self.language.columns.iter().enumerate() {
            let is_it = rest.get(name.len()) == Some(&b':')
                && rest[..name.len()].eq_ignore_ascii_case(name.as_bytes());
            if is_it {
                column = Some(number);
                *at += name.len() + 1;
                break;
            }
        }
        let rest = &self.text[*at..];
        let ends = |b: &u8| matches!(b, b'(' | b')' | b'"');
        let size = rest.iter().position(ends).unwrap_or(rest.len());
        let mut first: Option<(Token, usize)> = None;
        self.language
            .tokenizer
            .words(&rest[..size], &mut |word, start, end| {
                if first.is_some() {
                    return;
                }
                let is_prefix = rest.get(end) == Some(&b'*');
                let token = Token {
                    word: word.to_vec(),
                    is_prefix,
                    is_first: self.language.is_fts4 && start > 0 && rest[start - 1] == b'^',
                };
                first = Some((token, end + usize::from(is_prefix)));
            });
        match first {
            Some((token, end)) => {
                *at += end;
                let tokens = vec![token];
                Next::Part(self.add(Phrase { tokens, column }))
            }
            // (Nothing at all ends the search, as in `a:"b"`.)
            None if size == 0 => Next::End,
            None => {
                *at += size;
                Next::Nothing
            }
        }
    }

    /// `fts3ExprParse()`
    fn parse(&mut self, at: &mut usize) -> std::result::Result<Option<Node>, Mistake> {
        let mut parts: Vec<Node> = Vec::new();
        let mut operators: Vec<Operator> = Vec::new();
        let mut needs_part = true;
        loop {
            match self.next(at)? {
                Next::End => break,
                Next::Nothing => {}
                Next::Operator(operator) => {
                    let is_near = matches!(operator, Operator::Near(_));
                    if needs_part || (is_near && !matches!(parts.last(), Some(Node::Phrase(_)))) {
                        return Err(Mistake::Malformed);
                    }
                    push_operator(&mut parts, &mut operators, operator);
                    needs_part = true;
                }
                Next::Part(part) => {
                    if !needs_part {
                        push_operator(&mut parts, &mut operators, Operator::And);
                    }
                    let is_near = matches!(operators.last(), Some(Operator::Near(_)));
                    if is_near && !matches!(part, Node::Phrase(_)) {
                        return Err(Mistake::Malformed);
                    }
                    parts.push(part);
                    needs_part = false;
                }
            }
        }
        if needs_part && !parts.is_empty() {
            return Err(Mistake::Malformed);
        }
        while let Some(operator) = operators.pop() {
            join(&mut parts, operator);
        }
        Ok(parts.pop())
    }
}

/// `insertBinaryOperator()`
fn push_operator(parts: &mut Vec<Node>, operators: &mut Vec<Operator>, operator: Operator) {
    while let Some(last) = operators.last().copied() {
        if last.rank() > operator.rank() {
            break;
        }
        operators.pop();
        join(parts, last);
    }
    operators.push(operator);
}

fn join(parts: &mut Vec<Node>, operator: Operator) {
    let (Some(right), Some(left)) = (parts.pop(), parts.pop()) else {
        return;
    };
    parts.push(match operator {
        Operator::Near(distance) => match right {
            Node::Phrase(number) => Node::Near(Box::new(left), number, distance),
            right => right,
        },
        Operator::Not => Node::Not(Box::new([left, right])),
        Operator::And => {
            let mut all = Vec::new();
            for part in [left, right] {
                match part {
                    Node::And(more) => all.extend(more),
                    part => all.push(part),
                }
            }
            Node::And(all)
        }
        Operator::Or => {
            let mut all = Vec::new();
            for part in [left, right] {
                match part {
                    Node::Or(more) => all.extend(more),
                    part => all.push(part),
                }
            }
            Node::Or(all)
        }
    });
}

/// The tree of a search with two parts below each operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Tree {
    Phrase(usize),
    Near(Box<[Tree; 2]>, i64),
    Not(Box<[Tree; 2]>),
    And(Box<[Tree; 2]>),
    Or(Box<[Tree; 2]>),
}

impl Tree {
    fn height(&self) -> u32 {
        match self {
            Self::Phrase(_) => 0,
            Self::Near(two, _) | Self::Not(two) | Self::And(two) | Self::Or(two) => {
                1 + two[0].height().max(two[1].height())
            }
        }
    }
}

/// Makes the tree as low as it can be. `most` levels can be there. (`fts3ExprBalance()`)
fn balanced(node: Node, most: u32) -> std::result::Result<Tree, Mistake> {
    if most == 0 {
        return Err(Mistake::Malformed);
    }
    let (parts, join): (_, fn(Box<[Tree; 2]>) -> Tree) = match node {
        Node::Phrase(number) => return Ok(Tree::Phrase(number)),
        Node::Near(left, number, distance) => {
            let mut chain = vec![(number, distance)];
            let mut left = *left;
            while let Node::Near(next, number, distance) = left {
                chain.push((number, distance));
                left = *next;
            }
            let Node::Phrase(first) = left else {
                return Err(Mistake::Malformed);
            };
            let add = |left: Tree, (number, distance): (usize, i64)| {
                Tree::Near(Box::new([left, Tree::Phrase(number)]), distance)
            };
            return Ok(chain.into_iter().rev().fold(Tree::Phrase(first), add));
        }
        Node::Not(two) => {
            let [left, right] = *two;
            let two = [balanced(left, most - 1)?, balanced(right, most - 1)?];
            return Ok(Tree::Not(Box::new(two)));
        }
        Node::And(parts) => (parts, Tree::And),
        Node::Or(parts) => (parts, Tree::Or),
    };
    let mut levels: Vec<Option<Tree>> = (0..most).map(|_| None).collect();
    for part in parts {
        let mut tree = Some(balanced(part, most - 1)?);
        for level in &mut levels {
            let Some(right) = tree.take() else {
                break;
            };
            match level.take() {
                None => *level = Some(right),
                Some(left) => tree = Some(join(Box::new([left, right]))),
            }
        }
        if tree.is_some() {
            return Err(Mistake::TooDeep);
        }
    }
    let whole = levels
        .into_iter()
        .flatten()
        .reduce(|right, left| join(Box::new([left, right])));
    whole.ok_or(Mistake::Malformed)
}

/// A search as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Search {
    pub phrases: Vec<Phrase>,
    /// None finds nothing.
    pub root: Option<Tree>,
}

impl Search {
    /// `sqlite3Fts3ExprParse()`
    pub fn read(language: &Language<'_>, text: &[u8]) -> Result<Self> {
        let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
        let text = &text[..end];
        let mut parser = Parser {
            language,
            text,
            phrases: Vec::new(),
            nested: 0,
        };
        let read = parser.parse(&mut 0).and_then(|root| {
            if parser.nested != 0 {
                return Err(Mistake::Malformed);
            }
            let root = root.map(|root| balanced(root, MOST_DEPTH)).transpose()?;
            if root.as_ref().is_some_and(|root| root.height() > MOST_DEPTH) {
                return Err(Mistake::TooDeep);
            }
            Ok(root)
        });
        match read {
            Ok(root) => Ok(Self {
                phrases: parser.phrases,
                root,
            }),
            Err(Mistake::Malformed) => {
                let text = String::from_utf8_lossy(text);
                Err(format!("malformed MATCH expression: [{text}]"))
            }
            Err(Mistake::TooDeep) => Err(format!(
                "FTS expression tree is too large (maximum depth {MOST_DEPTH})"
            )),
        }
    }

    /// Where the last word of each phrase is. `places` gives the places of a token in the index, in
    /// a column or in all.
    pub fn places(
        &self,
        places: &mut dyn FnMut(&Token, Option<usize>) -> Result<Places>,
    ) -> Result<Vec<Places>> {
        let phrases = self.phrases.iter().map(|phrase| {
            let tokens = phrase.tokens.iter();
            let mut words = tokens
                .map(|token| places(token, phrase.column))
                .collect::<Result<Vec<Places>>>()?;
            Ok(if words.len() == 1 {
                words.remove(0)
            } else {
                places_of_phrase(&words)
            })
        });
        phrases.collect()
    }
}

/// Where the last word of a phrase is, of whose words `words` has the places.
/// (`fts3PoslistPhraseMerge()`)
fn places_of_phrase(words: &[Places]) -> Places {
    let mut out = Places::default();
    let lists: Vec<&Places> = words.iter().collect();
    common_rows(&lists, |rowid, at| {
        let of_row: Vec<&[i64]> = lists.iter().zip(at).map(|(l, a)| l.row(*a).1).collect();
        for &place in of_row[0] {
            let follows =
                |(i, list): (usize, &&[i64])| list.binary_search(&(place + i as i64)).is_ok();
            if of_row.iter().enumerate().all(follows) {
                out.push(place + of_row.len() as i64 - 1);
            }
        }
        out.end_row(rowid);
    });
    out
}
