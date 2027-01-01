// Derived from SQLite 3.45.1 ext/fts3/fts3.c, which is in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Goes from row to row of a search, as `SQLite` does it: each part of the search stands on a
//! row, and what `snippet()`, `offsets()` and `matchinfo()` see of a phrase depends on where it
//! stands, and on what was done with its places before.

use super::expr::{Phrase, Search, Tree};
use crate::fts5::expr::Places;
use std::rc::Rc;

/// `MAX_INCR_PHRASE_TOKENS`
const MOST_TOKENS_READ_SINGLY: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Phrase(usize),
    Near(i64),
    Not,
    And,
    Or,
}

/// A part of the search. (`Fts3Expr`)
#[derive(Debug, Clone)]
struct Part {
    kind: Kind,
    parent: Option<usize>,
    /// The parts below an operator; not of a phrase.
    below: [usize; 2],
    rowid: i64,
    is_over: bool,
    has_begun: bool,
}

/// Where a phrase is read. (`Fts3Doclist`)
struct Reading {
    all: Rc<Places>,
    /// The places as they are after some were taken away.
    now: Rc<Places>,
    /// Whether the rows are read one after the other, and the places of each anew.
    is_single: bool,
    /// How many rows have been read.
    count: usize,
    /// The row whose places can be seen.
    row: Option<usize>,
    rowid: i64,
}

pub(super) struct Walk {
    pub phrases: Vec<Phrase>,
    parts: Vec<Part>,
    /// The part of each phrase.
    of_phrase: Vec<usize>,
    readings: Vec<Reading>,
    descends: bool,
    /// Whether the index has its rows from the last to the first.
    index_descends: bool,
    /// The row (`iPrevId`), and whether there is none any more.
    rowid: i64,
    is_over: bool,
    /// Whether [`Self::counts`] has moved the parts.
    has_counted: bool,
    /// Of each phrase how often it is in each column, and in how many rows. (`aMI`)
    counts: Vec<Option<Vec<[u32; 2]>>>,
}

impl Walk {
    /// `is_looked_up` tells of a token whether the index has all rows of it in one list.
    pub fn new(
        search: Search,
        lists: Vec<Places>,
        descends: bool,
        index_descends: bool,
        is_looked_up: impl Fn(&super::expr::Token) -> bool,
    ) -> Self {
        let is_single = |phrase: &Phrase| {
            descends == index_descends
                && (1..=MOST_TOKENS_READ_SINGLY).contains(&phrase.tokens.len())
                && phrase.tokens.iter().all(|t| !t.is_first && is_looked_up(t))
        };
        let readings = lists
            .into_iter()
            .zip(&search.phrases)
            .map(|(list, phrase)| {
                let all = Rc::new(list);
                Reading {
                    now: Rc::clone(&all),
                    all,
                    is_single: is_single(phrase),
                    count: 0,
                    row: None,
                    rowid: 0,
                }
            });
        let mut walk = Self {
            readings: readings.collect(),
            parts: Vec::new(),
            of_phrase: vec![0; search.phrases.len()],
            counts: vec![None; search.phrases.len()],
            phrases: search.phrases,
            descends,
            index_descends,
            rowid: 0,
            is_over: false,
            has_counted: false,
        };
        if let Some(root) = &search.root {
            walk.add(root, None);
        }
        walk
    }

    /// The same search from its first row on.
    pub fn restarted(&self) -> Self {
        let readings = self.readings.iter().zip(&self.phrases);
        let single = |phrase: &Phrase| {
            self.descends == self.index_descends
                && (1..=MOST_TOKENS_READ_SINGLY).contains(&phrase.tokens.len())
                && phrase.tokens.iter().all(|t| !t.is_first && !t.is_prefix)
        };
        let readings = readings.map(|(reading, phrase)| Reading {
            all: Rc::clone(&reading.all),
            now: Rc::clone(&reading.all),
            is_single: single(phrase),
            count: 0,
            row: None,
            rowid: 0,
        });
        let fresh = |part: &Part| Part {
            rowid: 0,
            is_over: false,
            has_begun: false,
            ..part.clone()
        };
        Self {
            phrases: self.phrases.clone(),
            parts: self.parts.iter().map(fresh).collect(),
            of_phrase: self.of_phrase.clone(),
            readings: readings.collect(),
            descends: self.descends,
            index_descends: self.index_descends,
            rowid: 0,
            is_over: false,
            has_counted: false,
            counts: vec![None; self.phrases.len()],
        }
    }

    fn add(&mut self, tree: &Tree, parent: Option<usize>) -> usize {
        let (kind, below) = match tree {
            Tree::Phrase(number) => (Kind::Phrase(*number), None),
            Tree::Near(two, distance) => (Kind::Near(*distance), Some(two)),
            Tree::Not(two) => (Kind::Not, Some(two)),
            Tree::And(two) => (Kind::And, Some(two)),
            Tree::Or(two) => (Kind::Or, Some(two)),
        };
        let at = self.parts.len();
        self.parts.push(Part {
            kind,
            parent,
            below: [0; 2],
            rowid: 0,
            is_over: false,
            has_begun: false,
        });
        if let Kind::Phrase(number) = kind {
            self.of_phrase[number] = at;
        }
        if let Some(two) = below {
            self.parts[at].below = [self.add(&two[0], Some(at)), self.add(&two[1], Some(at))];
        }
        at
    }

    /// The phrases that the functions count: not those after `NOT`. (`sqlite3Fts3ExprIterate()`)
    pub fn counted(&self) -> Vec<usize> {
        let mut all = Vec::new();
        if !self.parts.is_empty() {
            self.add_counted(0, &mut all);
        }
        all
    }

    fn add_counted(&self, at: usize, all: &mut Vec<usize>) {
        let part = &self.parts[at];
        if let Kind::Phrase(number) = part.kind {
            all.push(number);
            return;
        }
        self.add_counted(part.below[0], all);
        if part.kind != Kind::Not {
            self.add_counted(part.below[1], all);
        }
    }

    /// Whether the row `a` comes before `b`. (`DOCID_CMP()`)
    fn is_before(&self, a: i64, b: i64) -> bool {
        if self.descends {
            a > b
        } else {
            a < b
        }
    }

    fn places(&self, phrase: usize) -> Option<&[i64]> {
        let reading = &self.readings[phrase];
        reading.row.map(|row| reading.now.row(row).1)
    }

    /// `fts3EvalPhraseNext()`
    fn next_of_phrase(&mut self, at: usize, phrase: usize) {
        let reading = &mut self.readings[phrase];
        let size = reading.now.len();
        reading.row = None;
        if reading.count < size {
            let row = if self.descends {
                size - 1 - reading.count
            } else {
                reading.count
            };
            reading.count += 1;
            reading.row = Some(row);
            reading.rowid = reading.now.row(row).0;
        } else {
            self.parts[at].is_over = true;
        }
        self.parts[at].rowid = reading.rowid;
    }

    /// Lets a phrase have no places in this row and those after it.
    fn empty_rest(&mut self, at: usize, phrase: usize) {
        if self.readings[phrase].is_single {
            return;
        }
        while !self.parts[at].is_over {
            let reading = &mut self.readings[phrase];
            if let Some(row) = reading.row {
                Rc::make_mut(&mut reading.now).keep(row, &[]);
            }
            self.next(at);
        }
    }

    /// Moves a part to its next row. (`fts3EvalNextRow()`)
    fn next(&mut self, at: usize) {
        if self.parts[at].is_over {
            return;
        }
        self.parts[at].has_begun = true;
        let [left, right] = self.parts[at].below;
        let kind = self.parts[at].kind;
        match kind {
            Kind::Phrase(phrase) => self.next_of_phrase(at, phrase),
            Kind::Near(_) | Kind::And => {
                self.next(left);
                self.next(right);
                while !self.parts[left].is_over && !self.parts[right].is_over {
                    let (a, b) = (self.parts[left].rowid, self.parts[right].rowid);
                    if a == b {
                        break;
                    }
                    self.next(if self.is_before(a, b) { left } else { right });
                }
                let is_over = self.parts[left].is_over || self.parts[right].is_over;
                self.parts[at].rowid = self.parts[left].rowid;
                self.parts[at].is_over = is_over;
                if is_over && matches!(kind, Kind::Near(_)) {
                    for below in [right, left] {
                        if let Kind::Phrase(phrase) = self.parts[below].kind {
                            self.empty_rest(below, phrase);
                        }
                    }
                    self.parts[left].is_over = true;
                    self.parts[right].is_over = true;
                }
            }
            Kind::Or => {
                let (a, b) = (self.parts[left].rowid, self.parts[right].rowid);
                let (a_over, b_over) = (self.parts[left].is_over, self.parts[right].is_over);
                if b_over || (!a_over && self.is_before(a, b)) {
                    self.next(left);
                } else if a_over || self.is_before(b, a) {
                    self.next(right);
                } else {
                    self.next(left);
                    self.next(right);
                }
                let (a, b) = (self.parts[left].rowid, self.parts[right].rowid);
                let (a_over, b_over) = (self.parts[left].is_over, self.parts[right].is_over);
                self.parts[at].is_over = a_over && b_over;
                self.parts[at].rowid = if b_over || (!a_over && self.is_before(a, b)) {
                    a
                } else {
                    b
                };
            }
            Kind::Not => {
                if !self.parts[right].has_begun {
                    self.next(right);
                }
                self.next(left);
                if !self.parts[left].is_over {
                    while !self.parts[right].is_over
                        && self.is_before(self.parts[right].rowid, self.parts[left].rowid)
                    {
                        self.next(right);
                    }
                }
                self.parts[at].rowid = self.parts[left].rowid;
                self.parts[at].is_over = self.parts[left].is_over;
            }
        }
    }

    /// Leaves of the places of `own` those that are near one of `other`. False if none is.
    /// (`fts3EvalNearTrim()`)
    fn trim(&mut self, other: usize, own: usize, distance: i64) -> bool {
        let size = |phrase: usize| self.phrases[phrase].tokens.len() as i64;
        let (after, before) = (distance + size(own), distance + size(other));
        let others = self.places(other).unwrap_or_default();
        let is_near = |place: &i64| {
            // (Both in the same column.)
            let is_in = |low: i64, high: i64| {
                let found = others.get(others.partition_point(|p| *p < low));
                found.is_some_and(|p| *p <= high && p >> 32 == place >> 32)
            };
            let column = *place & !0xffff_ffff;
            is_in((place - after).max(column), place - 1) || is_in(place + 1, place + before)
        };
        let all = self.places(own).unwrap_or_default();
        let kept: Vec<i64> = all.iter().copied().filter(is_near).collect();
        if kept.is_empty() {
            return false;
        }
        let reading = &mut self.readings[own];
        if let Some(row) = reading.row {
            Rc::make_mut(&mut reading.now).keep(row, &kept);
        }
        true
    }

    /// The phrases of a `Near`, and the distance before each but the first.
    fn chain(&self, at: usize) -> (Vec<usize>, Vec<i64>) {
        let (mut phrases, mut distances, mut at) = (Vec::new(), Vec::new(), at);
        loop {
            match self.parts[at].kind {
                Kind::Phrase(phrase) => {
                    phrases.push(phrase);
                    break;
                }
                Kind::Near(distance) => {
                    let [left, right] = self.parts[at].below;
                    if let Kind::Phrase(phrase) = self.parts[right].kind {
                        phrases.push(phrase);
                    }
                    distances.push(distance);
                    at = left;
                }
                _ => break,
            }
        }
        phrases.reverse();
        distances.reverse();
        (phrases, distances)
    }

    /// Whether the phrases of a `Near` are near each other. (`fts3EvalNearTest()`)
    fn is_near(&mut self, at: usize) -> bool {
        let (phrases, distances) = self.chain(at);
        let count = phrases.len();
        for i in 1..count {
            if !self.trim(phrases[i - 1], phrases[i], distances[i - 1]) {
                return false;
            }
        }
        for i in (0..count - 1).rev() {
            if !self.trim(phrases[i + 1], phrases[i], distances[i]) {
                return false;
            }
        }
        true
    }

    fn is_top_near(&self, at: usize) -> bool {
        let parent = self.parts[at].parent.map(|parent| self.parts[parent].kind);
        matches!(self.parts[at].kind, Kind::Near(_)) && !matches!(parent, Some(Kind::Near(_)))
    }

    /// Whether the row matches. (`fts3EvalTestExpr()`)
    fn test(&mut self, at: usize) -> bool {
        let [left, right] = self.parts[at].below;
        match self.parts[at].kind {
            Kind::Phrase(phrase) => {
                let part = &self.parts[at];
                !part.is_over && part.rowid == self.rowid && self.readings[phrase].row.is_some()
            }
            Kind::Near(_) | Kind::And => {
                let is_top = self.is_top_near(at);
                let is_hit = self.test(left) && self.test(right) && (!is_top || self.is_near(at));
                if !is_hit && is_top {
                    // (The phrases of what isn't near are not seen by the functions.)
                    for phrase in self.chain(at).0 {
                        if self.parts[self.of_phrase[phrase]].rowid == self.rowid {
                            self.readings[phrase].row = None;
                        }
                    }
                }
                is_hit
            }
            Kind::Or => {
                let (a, b) = (self.test(left), self.test(right));
                a || b
            }
            Kind::Not => self.test(left) && !self.test(right),
        }
    }

    /// Goes to the next row that the search finds. (`fts3EvalNext()`)
    pub fn advance(&mut self) -> Option<i64> {
        if self.parts.is_empty() {
            self.is_over = true;
        }
        while !self.is_over {
            self.next(0);
            self.is_over = self.parts[0].is_over;
            self.rowid = self.parts[0].rowid;
            if !self.is_over && self.test(0) {
                return Some(self.rowid);
            }
        }
        None
    }

    /// The row it stands on.
    pub fn rowid(&self) -> Option<i64> {
        let has_begun = self.parts.first().is_some_and(|root| root.has_begun);
        (has_begun && !self.is_over).then_some(self.rowid)
    }

    /// Goes back to where nothing was read. (`fts3EvalRestart()`)
    fn restart(&mut self, at: usize) {
        if let Kind::Phrase(phrase) = self.parts[at].kind {
            let reading = &mut self.readings[phrase];
            reading.row = None;
            if reading.is_single {
                reading.is_single = false;
                reading.now = Rc::clone(&reading.all);
            }
            (reading.count, reading.rowid) = (0, 0);
        } else {
            for below in self.parts[at].below {
                self.restart(below);
            }
        }
        let part = &mut self.parts[at];
        (part.rowid, part.is_over, part.has_begun) = (0, false, false);
    }

    /// The part that is read for the counts of a phrase: its whole `Near`.
    fn near_of(&self, phrase: usize) -> usize {
        let mut at = self.of_phrase[phrase];
        while let Some(parent) = self.parts[at].parent {
            if !matches!(self.parts[parent].kind, Kind::Near(_)) {
                break;
            }
            at = parent;
        }
        at
    }

    /// How often a phrase is in each column of all rows, and in how many rows. As in `SQLite`, a
    /// row counts for phrases with `NEAR` only if the whole search matches there while all other
    /// phrases stand where they are now. (`fts3EvalGatherStats()`)
    pub fn counts(&mut self, phrase: usize, columns: usize) -> Vec<[u32; 2]> {
        if let Some(counts) = &self.counts[phrase] {
            return counts.clone();
        }
        self.has_counted = true;
        let root = self.near_of(phrase);
        let (rowid, own, was_over) = (self.rowid, self.parts[root].rowid, self.parts[root].is_over);
        let phrases = self.chain(root).0;
        for phrase in &phrases {
            self.counts[*phrase] = Some(vec![[0; 2]; columns]);
        }
        self.restart(root);
        let is_near = matches!(self.parts[root].kind, Kind::Near(_));
        loop {
            self.next(root);
            self.rowid = self.parts[root].rowid;
            if self.parts[root].is_over {
                break;
            }
            if is_near && !self.test(0) {
                continue;
            }
            for &phrase in &phrases {
                let places: Vec<i64> = self.places(phrase).unwrap_or_default().to_vec();
                let Some(counts) = &mut self.counts[phrase] else {
                    continue;
                };
                let mut last = None;
                for place in places {
                    let column = (place >> 32) as usize;
                    if let Some([times, rows]) = counts.get_mut(column) {
                        *times += 1;
                        *rows += u32::from(last.replace(column) != Some(column));
                    }
                }
            }
        }
        self.rowid = rowid;
        if was_over {
            self.parts[root].is_over = true;
        } else {
            self.restart(root);
            loop {
                self.next(root);
                if self.parts[root].rowid == own || self.parts[root].is_over {
                    break;
                }
            }
        }
        self.counts[phrase].clone().unwrap_or_default()
    }

    /// Whether the parts were moved since this was asked last.
    pub fn take_first(&mut self) -> bool {
        std::mem::take(&mut self.has_counted)
    }

    /// Takes the places away again that are not near each other, after [`Self::counts`].
    /// (`sqlite3Fts3EvalTestDeferred()`)
    pub fn test_again(&mut self) {
        if !self.parts.is_empty() {
            self.test(0);
        }
    }

    /// Where the last word of a phrase is in a column of the row, as `snippet()` and its like
    /// see it. (`sqlite3Fts3EvalPhrasePoslist()`)
    pub fn seen(&mut self, phrase: usize, column: usize) -> Vec<i64> {
        let at = self.of_phrase[phrase];
        let is_column = |place: &&i64| (**place >> 32) as usize == column;
        let of_column = |places: &[i64]| {
            let places = places.iter().filter(is_column);
            places.map(|place| place & 0xffff_ffff).collect()
        };
        let part = &self.parts[at];
        if part.rowid == self.rowid && !part.is_over {
            return of_column(self.places(phrase).unwrap_or_default());
        }
        let (mut is_in_or, mut is_over, mut next) = (false, false, part.parent);
        while let Some(parent) = next {
            let parent = &self.parts[parent];
            is_in_or |= parent.kind == Kind::Or;
            is_over |= parent.is_over;
            next = parent.parent;
        }
        if !is_in_or {
            return Vec::new();
        }
        let near = self.near_of(phrase);
        let own = part.rowid;
        if self.readings[phrase].is_single {
            let was_over = self.parts[near].is_over;
            self.restart(near);
            while !self.parts[near].is_over {
                self.next(near);
                if !was_over && self.parts[near].rowid == own {
                    break;
                }
            }
        }
        if is_over {
            while !self.parts[near].is_over {
                self.next(near);
            }
        }
        // (All phrases of a `NEAR` have to be in the row. `SQLite` doesn't know that of one whose
        // rows it reads singly.)
        let all = self.chain(near).0;
        let in_row = |phrase: &usize| {
            let reading = &self.readings[*phrase];
            !reading.is_single && reading.now.find(self.rowid).is_some()
        };
        if !all.iter().all(in_row) {
            return Vec::new();
        }
        of_column(self.readings[phrase].now.of(self.rowid).unwrap_or_default())
    }

    /// Calls `each` with the number of each phrase that stands on the row, and how often it is in
    /// each column. Those after `NOT` have the number 0. (`fts3ExprLHitGather()`)
    pub fn each_here(&self, columns: usize, each: &mut dyn FnMut(usize, usize, u32)) {
        let counted = self.counted();
        let mut rest = vec![0];
        while let Some(at) = rest.pop() {
            let Some(part) = self.parts.get(at) else {
                return;
            };
            if part.is_over || part.rowid != self.rowid {
                continue;
            }
            let Kind::Phrase(phrase) = part.kind else {
                rest.extend([part.below[1], part.below[0]]);
                continue;
            };
            let Some(places) = self.places(phrase) else {
                continue;
            };
            let number = counted.iter().position(|n| *n == phrase).unwrap_or(0);
            // (Of each column that has the phrase, and of the first one.)
            for column in 0..columns {
                let count = places
                    .iter()
                    .filter(|p| (**p >> 32) as usize == column)
                    .count();
                let is_own = self.phrases[phrase].column.is_none_or(|own| own == column);
                if is_own && (count > 0 || column == 0) {
                    each(number, column, count as u32);
                }
            }
        }
    }
}
