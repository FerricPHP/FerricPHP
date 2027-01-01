// Derived from SQLite 3.45.1 ext/fts5/fts5_expr.c, which is in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Goes from row to row of a search, as `SQLite` does it: each part of the search stands on a
//! row, and the functions see of a phrase what its part has met there last, whether or not that
//! part is why the row is found.

use super::expr::{near_places, places_of_phrase, Near, Node, Places, Search, Term};
use super::{damaged, Result};
use std::rc::Rc;

/// The rows of a word, and where it is read.
struct Reading {
    places: Rc<Places>,
    /// How many rows have been read before the one it stands on.
    count: usize,
    rowid: i64,
    is_over: bool,
}

/// What the functions see of a phrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Nothing,
    /// All places of this row of the phrase.
    Row(usize),
    /// Places that are near those of other phrases: the first and how many.
    Near(usize, usize),
}

struct Phrase {
    words: Vec<Reading>,
    /// Where the words follow each other.
    places: Rc<Places>,
    seen: Seen,
    part: usize,
}

enum Kind {
    Nothing,
    /// A single word. (`FTS5_TERM`)
    Word(usize),
    /// (`FTS5_STRING`)
    Near(Near),
    And,
    Or,
    Not,
}

/// A part of the search. (`Fts5ExprNode`)
struct Part {
    kind: Rc<Kind>,
    below: Rc<[usize]>,
    rowid: i64,
    is_over: bool,
    /// Whether it stands on a row that doesn't match.
    is_no_match: bool,
}

struct Walk<'a> {
    search: &'a Search,
    phrases: Vec<Phrase>,
    parts: Vec<Part>,
    /// The places of [`Seen::Near`].
    near: Vec<i64>,
    descends: bool,
}

/// What a search has found.
#[derive(Debug, Clone, Default)]
pub(crate) struct Matches {
    /// The rowids in the order they were found.
    pub rows: Vec<i64>,
    descends: bool,
    /// The places of each phrase.
    places: Vec<Rc<Places>>,
    near: Vec<i64>,
    /// What is seen of each phrase in each row. Nothing if the search is a single phrase,
    /// which has the same rows.
    seen: Vec<Seen>,
}

impl Matches {
    /// The one row, which isn't there, of a query for a number of the table.
    pub fn special() -> Self {
        Self {
            rows: vec![0],
            ..Self::default()
        }
    }

    /// The phrases that are seen in the row, each with its places. (`fts5CsrPoslist()`)
    pub fn phrases_in(&self, rowid: i64) -> Vec<(usize, &[i64])> {
        let order = |row: &i64| {
            let order = row.cmp(&rowid);
            if self.descends {
                order.reverse()
            } else {
                order
            }
        };
        let Ok(at) = self.rows.binary_search_by(order) else {
            return Vec::new();
        };
        let count = self.places.len();
        if self.seen.is_empty() {
            let mut all = Vec::with_capacity(count);
            for (number, list) in self.places.iter().enumerate() {
                if let Some(row) = list.find(rowid) {
                    all.push((number, list.row(row).1));
                }
            }
            return all;
        }
        let all = self.seen[at * count..(at + 1) * count].iter().enumerate();
        let of = |(number, seen): (usize, &Seen)| match *seen {
            Seen::Nothing => None,
            Seen::Row(row) => Some((number, self.places[number].row(row).1)),
            Seen::Near(start, count) => Some((number, &self.near[start..start + count])),
        };
        all.filter_map(of).collect()
    }
}

impl Reading {
    /// Goes to the next row, or to the first one from `from` on.
    fn next(&mut self, from: Option<i64>, descends: bool) {
        let size = self.places.len();
        loop {
            self.count += 1;
            self.stand(descends);
            if self.count >= size {
                return;
            }
            let is_before = |from: i64| {
                if descends {
                    self.rowid > from
                } else {
                    self.rowid < from
                }
            };
            if !from.is_some_and(is_before) {
                return;
            }
        }
    }

    /// The number of the row it stands on.
    fn row(&self, descends: bool) -> usize {
        if descends {
            self.places.len() - 1 - self.count
        } else {
            self.count
        }
    }

    fn stand(&mut self, descends: bool) {
        if self.count < self.places.len() {
            self.rowid = self.places.row(self.row(descends)).0;
        } else {
            self.is_over = true;
        }
    }
}

/// Runs the search from the last row to the first if it `descends`. `places` gives the rows of a
/// word in the index, and whether they are those of several words. `counts` gets the number of
/// rows that have each phrase.
pub(crate) fn run(
    search: &Search,
    descends: bool,
    places: &mut dyn FnMut(&Term) -> Result<(Places, bool)>,
    counts: &mut Vec<usize>,
) -> Result<Matches> {
    counts.clear();
    counts.resize(search.phrases.len(), 0);
    let mut walk = Walk {
        search,
        phrases: Vec::with_capacity(search.phrases.len()),
        parts: Vec::new(),
        near: Vec::new(),
        descends,
    };
    for _ in &search.phrases {
        walk.phrases.push(Phrase {
            words: Vec::new(),
            places: Rc::default(),
            seen: Seen::Nothing,
            part: 0,
        });
    }
    walk.add(&search.root, places)?;
    for (count, phrase) in counts.iter_mut().zip(&walk.phrases) {
        *count = phrase.places.filled();
    }
    let is_single = matches!(*walk.parts[0].kind, Kind::Word(_)) && search.phrases.len() == 1;
    let mut found = Matches {
        descends,
        ..Matches::default()
    };
    if is_single {
        found.rows = walk.phrases[0].places.filled_rows();
        if descends {
            found.rows.reverse();
        }
    } else {
        walk.first(0);
        loop {
            while walk.parts[0].is_no_match {
                walk.next(0, None);
            }
            if walk.parts[0].is_over {
                break;
            }
            let rowid = walk.parts[0].rowid;
            found.rows.push(rowid);
            for phrase in &walk.phrases {
                let part = &walk.parts[phrase.part];
                let is_seen = !part.is_over && part.rowid == rowid;
                found
                    .seen
                    .push(if is_seen { phrase.seen } else { Seen::Nothing });
            }
            walk.next(0, None);
        }
    }
    found.places = walk.phrases.into_iter().map(|p| p.places).collect();
    found.near = walk.near;
    Ok(found)
}

impl Walk<'_> {
    fn add(
        &mut self,
        node: &Node,
        places: &mut dyn FnMut(&Term) -> Result<(Places, bool)>,
    ) -> Result<usize> {
        let at = self.parts.len();
        self.parts.push(Part {
            kind: Rc::new(Kind::Nothing),
            below: Rc::new([]),
            rowid: 0,
            is_over: false,
            is_no_match: false,
        });
        let (kind, below) = match node {
            Node::Nothing(near) => {
                for &number in &near.phrases {
                    self.phrases[number].part = at;
                }
                (Kind::Nothing, &[][..])
            }
            Node::Near(near) => {
                for &number in &near.phrases {
                    self.phrases[number].part = at;
                    self.read(number, near, places)?;
                }
                let first = &self.search.phrases[near.phrases[0]];
                let is_word = near.phrases.len() == 1 && first.terms.len() == 1 && !first.is_first;
                let kind = if is_word {
                    Kind::Word(near.phrases[0])
                } else {
                    Kind::Near(near.clone())
                };
                (kind, &[][..])
            }
            Node::And(all) => (Kind::And, &all[..]),
            Node::Or(all) => (Kind::Or, &all[..]),
            Node::Not(two) => (Kind::Not, &two[..]),
        };
        let below = below.iter().map(|node| self.add(node, places));
        let below = below.collect::<Result<Vec<usize>>>()?;
        if below.is_empty() && matches!(kind, Kind::And | Kind::Or | Kind::Not) {
            return damaged();
        }
        self.parts[at].kind = Rc::new(kind);
        self.parts[at].below = below.into();
        Ok(at)
    }

    /// Gets the rows of the words of a phrase.
    fn read(
        &mut self,
        number: usize,
        near: &Near,
        places: &mut dyn FnMut(&Term) -> Result<(Places, bool)>,
    ) -> Result<()> {
        let phrase = &self.search.phrases[number];
        let mut words = Vec::with_capacity(phrase.terms.len());
        for term in &phrase.terms {
            let (mut rows, is_merged) = places(term)?;
            if let Some(columns) = &near.columns {
                // (Rows of a single word are met also if it is in other columns only.)
                rows = rows.in_columns(columns, !is_merged);
            }
            words.push(Rc::new(rows));
        }
        let is_plain = words.len() == 1 && !phrase.is_first;
        self.phrases[number].places = if is_plain {
            Rc::clone(&words[0])
        } else {
            Rc::new(places_of_phrase(&words, phrase.is_first))
        };
        let reading = |places| Reading {
            places,
            count: 0,
            rowid: 0,
            is_over: false,
        };
        self.phrases[number].words = words.into_iter().map(reading).collect();
        Ok(())
    }

    fn is_before(&self, a: i64, b: i64) -> bool {
        if self.descends {
            a > b
        } else {
            a < b
        }
    }

    /// (`fts5ExprSetEof()`)
    fn end(&mut self, at: usize) {
        (self.parts[at].is_over, self.parts[at].is_no_match) = (true, false);
        for &below in &*Rc::clone(&self.parts[at].below) {
            self.end(below);
        }
    }

    /// (`fts5ExprNodeZeroPoslist()`)
    fn see_nothing(&mut self, at: usize) {
        for phrase in self.phrases_of(at) {
            self.phrases[phrase].seen = Seen::Nothing;
        }
    }

    fn phrases_of(&self, at: usize) -> Vec<usize> {
        match &*self.parts[at].kind {
            Kind::Nothing => Vec::new(),
            Kind::Word(phrase) => vec![*phrase],
            Kind::Near(near) => near.phrases.clone(),
            _ => {
                let below = self.parts[at].below.iter();
                below.flat_map(|part| self.phrases_of(*part)).collect()
            }
        }
    }

    /// Whether `a` stands before `b`, or both on the same row. (`fts5NodeCompare()`)
    fn compare(&self, a: usize, b: usize) -> std::cmp::Ordering {
        let (a, b) = (&self.parts[a], &self.parts[b]);
        if b.is_over {
            std::cmp::Ordering::Less
        } else if a.is_over {
            std::cmp::Ordering::Greater
        } else if self.descends {
            b.rowid.cmp(&a.rowid)
        } else {
            a.rowid.cmp(&b.rowid)
        }
    }

    /// (`fts5ExprNodeFirst()`)
    fn first(&mut self, at: usize) {
        let kind = Rc::clone(&self.parts[at].kind);
        let below = Rc::clone(&self.parts[at].below);
        match &*kind {
            Kind::Nothing => self.parts[at].is_over = true,
            Kind::Word(_) | Kind::Near(_) => {
                // (`fts5ExprNearInitAll()`)
                let descends = self.descends;
                for phrase in self.phrases_of(at) {
                    for word in &mut self.phrases[phrase].words {
                        word.stand(descends);
                        if word.is_over {
                            self.parts[at].is_over = true;
                            return;
                        }
                    }
                }
            }
            _ => {
                below.iter().for_each(|part| self.first(*part));
                let is_over = |part: &usize| self.parts[*part].is_over;
                let (is_any, is_all) = (below.iter().any(is_over), below.iter().all(is_over));
                let is_first = is_over(&below[0]);
                self.parts[at].rowid = self.parts[below[0]].rowid;
                match &*kind {
                    Kind::And if is_any => self.end(at),
                    Kind::Or if is_all => self.end(at),
                    Kind::Not => self.parts[at].is_over = is_first,
                    _ => {}
                }
            }
        }
        if !self.parts[at].is_over {
            self.test(at);
        }
    }

    /// Goes to the next row, or the first one from `from` on. (`fts5ExprNodeNext()`)
    fn next(&mut self, at: usize, from: Option<i64>) {
        let descends = self.descends;
        let below = Rc::clone(&self.parts[at].below);
        match &*Rc::clone(&self.parts[at].kind) {
            Kind::Nothing => return,
            Kind::Word(phrase) => {
                let word = &mut self.phrases[*phrase].words[0];
                word.next(from, descends);
                if word.is_over {
                    (self.parts[at].is_over, self.parts[at].is_no_match) = (true, false);
                    return;
                }
            }
            Kind::Near(near) => {
                self.parts[at].is_no_match = false;
                let word = &mut self.phrases[near.phrases[0]].words[0];
                word.next(from, descends);
                self.parts[at].is_over = word.is_over;
                if word.is_over {
                    return;
                }
            }
            Kind::Or => {
                let last = self.parts[at].rowid;
                for &part in &*below {
                    let (rowid, is_over) = (self.parts[part].rowid, self.parts[part].is_over);
                    let is_left = from.is_some_and(|from| self.is_before(rowid, from));
                    if !is_over && (rowid == last || is_left) {
                        self.next(part, from);
                    }
                }
            }
            Kind::And | Kind::Not => self.next(below[0], from),
        }
        self.test(at);
    }

    /// Goes on until the part stands on a row that can be one. (`fts5ExprNodeTest()`)
    fn test(&mut self, at: usize) {
        let below = Rc::clone(&self.parts[at].below);
        match &*Rc::clone(&self.parts[at].kind) {
            Kind::Nothing => {}
            Kind::Word(number) => {
                let phrase = &mut self.phrases[*number];
                let word = &phrase.words[0];
                let row = word.row(self.descends);
                let is_there = !word.places.row(row).1.is_empty();
                phrase.seen = if is_there {
                    Seen::Row(row)
                } else {
                    Seen::Nothing
                };
                self.parts[at].rowid = word.rowid;
                self.parts[at].is_no_match = !is_there;
            }
            Kind::Near(near) => self.test_near(at, near),
            Kind::And => self.test_and(at, &below),
            Kind::Or => {
                let mut next = below[0];
                for &part in &below[1..] {
                    let order = self.compare(next, part);
                    if order.is_gt() || (order.is_eq() && !self.parts[part].is_no_match) {
                        next = part;
                    }
                }
                self.take(at, next);
            }
            Kind::Not => {
                let (left, right) = (below[0], below[1]);
                while !self.parts[left].is_over {
                    let mut order = self.compare(left, right);
                    if order.is_gt() {
                        self.next(right, Some(self.parts[left].rowid));
                        order = self.compare(left, right);
                    }
                    if order.is_ne() || self.parts[right].is_no_match {
                        break;
                    }
                    self.next(left, None);
                }
                self.take(at, left);
                if self.parts[left].is_over {
                    self.see_nothing(right);
                }
            }
        }
    }

    /// Lets the part `at` stand where `of` does.
    fn take(&mut self, at: usize, of: usize) {
        let of = &self.parts[of];
        let (rowid, is_over, is_no_match) = (of.rowid, of.is_over, of.is_no_match);
        let part = &mut self.parts[at];
        (part.rowid, part.is_over, part.is_no_match) = (rowid, is_over, is_no_match);
    }

    /// (`fts5ExprNodeTest_AND()`)
    fn test_and(&mut self, at: usize, below: &[usize]) {
        let mut last = self.parts[at].rowid;
        loop {
            self.parts[at].is_no_match = false;
            let mut is_match = true;
            for &part in below {
                if self.is_before(self.parts[part].rowid, last) {
                    self.next(part, Some(last));
                }
                if self.parts[part].is_over {
                    self.end(at);
                    is_match = true;
                    break;
                }
                if last != self.parts[part].rowid {
                    is_match = false;
                    last = self.parts[part].rowid;
                }
                if self.parts[part].is_no_match {
                    self.parts[at].is_no_match = true;
                }
            }
            if is_match {
                break;
            }
        }
        if self.parts[at].is_no_match && at != 0 {
            self.see_nothing(at);
        }
        self.parts[at].rowid = last;
    }

    /// (`fts5ExprNodeTest_STRING()`)
    fn test_near(&mut self, at: usize, near: &Near) {
        let descends = self.descends;
        let mut last = self.phrases[near.phrases[0]].words[0].rowid;
        loop {
            let mut is_match = true;
            for &number in &near.phrases {
                for word in &mut self.phrases[number].words {
                    if word.rowid == last || word.is_over {
                        continue;
                    }
                    is_match = false;
                    // (`fts5ExprAdvanceto()`)
                    let is_before = if descends {
                        word.rowid > last
                    } else {
                        word.rowid < last
                    };
                    if is_before {
                        word.next(Some(last), descends);
                        if word.is_over {
                            self.parts[at].is_over = true;
                            return;
                        }
                    }
                    last = word.rowid;
                }
            }
            if is_match {
                break;
            }
        }
        self.parts[at].rowid = last;
        self.parts[at].is_no_match = !self.is_near(near, last);
    }

    /// Whether the phrases are in the row and near each other. Those after one that isn't there
    /// are seen as they were. (`fts5ExprNearTest()`)
    fn is_near(&mut self, near: &Near, rowid: i64) -> bool {
        for &number in &near.phrases {
            let phrase = &mut self.phrases[number];
            let row = phrase.places.find(rowid);
            let row = row.filter(|row| !phrase.places.row(*row).1.is_empty());
            phrase.seen = row.map_or(Seen::Nothing, Seen::Row);
            let is_plain = phrase.words.len() == 1
                && near.columns.is_none()
                && !self.search.phrases[number].is_first;
            if row.is_none() && !is_plain {
                return false;
            }
        }
        if near.phrases.len() == 1 {
            return true;
        }
        let mut lists = Vec::with_capacity(near.phrases.len());
        for &number in &near.phrases {
            let phrase = &self.phrases[number];
            let Seen::Row(row) = phrase.seen else {
                return false;
            };
            lists.push(phrase.places.row(row).1);
        }
        let sizes: Vec<usize> = near
            .phrases
            .iter()
            .map(|number| self.search.phrases[*number].terms.len())
            .collect();
        let found = near_places(&lists, &sizes, near.distance);
        let is_found = !found[0].is_empty();
        for (&number, places) in near.phrases.iter().zip(found) {
            self.phrases[number].seen = if places.is_empty() {
                Seen::Nothing
            } else {
                Seen::Near(self.near.len(), places.len())
            };
            self.near.extend(places);
        }
        is_found
    }
}
