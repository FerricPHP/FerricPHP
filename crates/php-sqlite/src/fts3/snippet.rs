// Derived from SQLite 3.45.1 ext/fts3/fts3_snippet.c, which is in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `snippet()`, `offsets()` and `matchinfo()` of FTS3 and FTS4.

use super::walk::Walk;
use super::{damaged, Result};
use crate::fts::tokenize::Tokenizer;
use std::cell::RefCell;

/// A row that a search has found, and what its table is like.
pub(super) struct Row<'a> {
    /// The search, which stands on the row.
    pub walk: &'a RefCell<Walk>,
    pub tokenizer: &'a Tokenizer,
    pub columns: usize,
    /// The text of a column; None for NULL.
    pub text: &'a dyn Fn(usize) -> Option<Vec<u8>>,
}

impl Row<'_> {
    /// Where the last word of a phrase is in a column.
    fn places(&self, phrase: usize, column: usize) -> Vec<i64> {
        self.walk.borrow_mut().seen(phrase, column)
    }

    /// The phrases that count, each with the number of its words.
    fn phrases(&self) -> Vec<(usize, usize)> {
        let walk = self.walk.borrow();
        let all = walk.counted().into_iter();
        all.map(|number| (number, walk.phrases[number].tokens.len()))
            .collect()
    }
}

/// A part of a text for a snippet. (`SnippetFragment`)
#[derive(Debug, Clone, Copy, Default)]
struct Fragment {
    column: usize,
    /// Its first word.
    position: i64,
    /// Which phrases are in it.
    covered: u64,
    /// Which of its words are marked.
    marked: u64,
}

/// The best part of a column with `count` words, and how good it is. `seen` gets the phrases
/// of the column. (`fts3BestSnippet()`)
fn best(row: &Row<'_>, count: i64, column: usize, covered: u64, seen: &mut u64) -> (Fragment, i64) {
    struct Phrase {
        places: Vec<i64>,
        size: i64,
        head: usize,
        tail: usize,
    }
    let phrases = row.phrases().into_iter();
    let mut phrases: Vec<Phrase> = phrases
        .map(|(number, size)| Phrase {
            places: row.places(number, column),
            size: size as i64,
            head: 0,
            tail: 0,
        })
        .collect();
    for (i, phrase) in phrases.iter().enumerate() {
        if !phrase.places.is_empty() {
            *seen |= 1 << (i % 64);
        }
    }
    let (mut out, mut best_score) = (Fragment::default(), -1);
    out.column = column;
    let mut start = 0;
    let advance = |places: &[i64], at: &mut usize, to: i64| {
        while places.get(*at).is_some_and(|place| *place < to) {
            *at += 1;
        }
    };
    for phrase in &mut phrases {
        advance(&phrase.places, &mut phrase.head, count);
    }
    loop {
        let (mut score, mut is_in, mut marked) = (0, 0u64, 0u64);
        for (i, phrase) in phrases.iter().enumerate() {
            let places = phrase.places.get(phrase.tail..).unwrap_or_default();
            let here = places
                .iter()
                .take_while(|p| (start..start + count).contains(*p));
            for place in here {
                let of_phrase = 1u64 << (i % 64);
                score += if (is_in | covered) & of_phrase != 0 {
                    1
                } else {
                    1000
                };
                is_in |= of_phrase;
                let at = 1u64.wrapping_shl((place - start) as u32);
                for j in 0..phrase.size {
                    marked |= at.checked_shr(j as u32).unwrap_or(0);
                }
            }
        }
        if score > best_score {
            best_score = score;
            (out.position, out.covered, out.marked) = (start, is_in, marked);
        }
        // `fts3SnippetNextCandidate()`
        let heads = phrases.iter().filter_map(|p| p.places.get(p.head));
        let Some(end) = heads.copied().min() else {
            return (out, best_score);
        };
        start = end - count + 1;
        for phrase in &mut phrases {
            advance(&phrase.places, &mut phrase.head, end + 1);
            advance(&phrase.places, &mut phrase.tail, start);
        }
    }
}

/// Moves a part so that its marks are in the middle, as far as the text has words for that.
/// (`fts3SnippetShift()`)
fn shift(row: &Row<'_>, count: i64, text: &[u8], part: &mut Fragment) {
    if part.marked == 0 {
        return;
    }
    let left = i64::from(part.marked.trailing_zeros());
    let right = i64::from(part.marked.leading_zeros()) - (64 - count);
    let wanted = (left - right) / 2;
    if wanted <= 0 {
        return;
    }
    let mut words = 0;
    row.tokenizer.words(text, &mut |_, _, _| words += 1);
    // (The last word that is looked at is the one at `count + wanted`.)
    let by = words.min(count + wanted) - count;
    if by > 0 {
        part.position += by;
        part.marked >>= by;
    }
}

/// `fts3SnippetText()`
fn write(
    row: &Row<'_>,
    part: &Fragment,
    (number, is_last): (usize, bool),
    count: i64,
    [open, close, ellipsis]: [&[u8]; 3],
    out: &mut Option<Vec<u8>>,
) {
    let Some(text) = (row.text)(part.column) else {
        return;
    };
    // (The functions of C stop at a zero.)
    let text = &text[..text.iter().position(|b| *b == 0).unwrap_or(text.len())];
    let out = out.get_or_insert_with(Vec::new);
    let mut words = Vec::new();
    row.tokenizer
        .words(text, &mut |_, start, end| words.push((start, end)));
    let mut part = *part;
    let (mut done, mut is_shifted) = (0, false);
    for (current, &(start, end)) in (0i64..).zip(&words) {
        if current < part.position {
            continue;
        }
        if !is_shifted {
            shift(row, count, &text[start..], &mut part);
            is_shifted = true;
            if part.position > 0 || number > 0 {
                out.extend(ellipsis);
            } else {
                out.extend(&text[..start]);
            }
            if current < part.position {
                continue;
            }
        }
        if current >= part.position + count {
            if is_last {
                out.extend(ellipsis);
            }
            return;
        }
        let is_marked = part.marked & (1 << (current - part.position)) != 0;
        if current > part.position {
            out.extend(&text[done..start]);
        }
        if is_marked {
            out.extend(open);
        }
        out.extend(&text[start..end]);
        if is_marked {
            out.extend(close);
        }
        done = end;
    }
    out.extend(&text[done..]);
}

/// `snippet(t, open, close, ellipsis, column, count)`; None for NULL. (`sqlite3Fts3Snippet()`)
pub(super) fn snippet(
    row: &Row<'_>,
    marks: [&[u8]; 3],
    column: i64,
    count: i64,
) -> Option<Vec<u8>> {
    let count = count.clamp(-64, 64);
    let mut parts: Vec<Fragment> = Vec::new();
    let mut size = 0;
    for number in 1..=4i64 {
        size = if count >= 0 {
            (count + number - 1) / number
        } else {
            -count
        };
        let (mut covered, mut seen) = (0u64, 0u64);
        parts.clear();
        for _ in 0..number {
            let (mut best_part, mut best_score) = (Fragment::default(), -1);
            for i in (0..row.columns).filter(|i| column < 0 || *i as i64 == column) {
                let (part, score) = best(row, size, i, covered, &mut seen);
                if score > best_score {
                    (best_part, best_score) = (part, score);
                }
            }
            covered |= best_part.covered;
            parts.push(best_part);
        }
        if seen == covered {
            break;
        }
    }
    let mut out = None;
    for (number, part) in parts.iter().enumerate() {
        let is_last = number == parts.len() - 1;
        write(row, part, (number, is_last), size, marks, &mut out);
    }
    out
}

/// `offsets(t)`; None for NULL. (`sqlite3Fts3Offsets()`)
pub(super) fn offsets(row: &Row<'_>, is_external: bool) -> Result<Option<Vec<u8>>> {
    struct Word {
        places: Vec<i64>,
        at: usize,
        /// How far it is from the last word of its phrase.
        offset: i64,
    }
    let mut out = String::new();
    for column in 0..row.columns {
        let mut all: Vec<Word> = Vec::new();
        for (number, size) in row.phrases() {
            let places = row.places(number, column);
            all.extend((0..size).map(|i| Word {
                places: places.clone(),
                at: 0,
                offset: (size - i - 1) as i64,
            }));
        }
        let Some(text) = (row.text)(column) else {
            continue;
        };
        let mut words = Vec::new();
        row.tokenizer
            .words(&text, &mut |_, start, end| words.push((start, end)));
        if words.is_empty() {
            continue;
        }
        loop {
            let mut first: Option<(i64, usize)> = None;
            for (number, word) in all.iter().enumerate() {
                let place = word.places.get(word.at).map(|place| place - word.offset);
                if let Some(place) = place {
                    if first.is_none_or(|(least, _)| place < least) {
                        first = Some((place, number));
                    }
                }
            }
            let Some((place, number)) = first else {
                break;
            };
            all[number].at += 1;
            match usize::try_from(place).ok().and_then(|at| words.get(at)) {
                Some((start, end)) => {
                    out.push_str(&format!("{column} {number} {start} {} ", end - start));
                }
                None if !is_external => return damaged(),
                None => break,
            }
        }
    }
    out.pop();
    Ok((!out.is_empty()).then(|| out.into_bytes()))
}

/// What `matchinfo()` has to know of the table besides the search.
pub(super) struct Sizes<'a> {
    pub is_fts4: bool,
    pub has_sizes: bool,
    /// The number of rows, and of each column the number of words.
    pub totals: &'a dyn Fn() -> Result<Vec<u32>>,
    /// How many words each column of the row has.
    pub of_row: &'a dyn Fn() -> Result<Vec<u32>>,
}

/// The longest run of phrases that follow each other in a column as in the search.
/// (`fts3MatchinfoLcs()`)
fn longest_run(row: &Row<'_>, column: usize) -> u32 {
    struct Phrase {
        places: Vec<i64>,
        at: usize,
        offset: i64,
    }
    let mut offset = 0;
    let phrases = row.phrases().into_iter().map(|(number, size)| {
        offset -= size as i64;
        Phrase {
            places: row.places(number, column),
            at: 0,
            offset,
        }
    });
    let mut phrases: Vec<Phrase> = phrases.collect();
    let mut longest = 0;
    loop {
        let (mut first, mut run): (Option<(i64, usize)>, u32) = (None, 0);
        let mut before = None;
        for (number, phrase) in phrases.iter().enumerate() {
            let place = phrase.places.get(phrase.at).map(|p| p + phrase.offset);
            match place {
                None => run = 0,
                Some(place) => {
                    if first.is_none_or(|(least, _)| place < least) {
                        first = Some((place, number));
                    }
                    run = if run == 0 || before == Some(place) {
                        run + 1
                    } else {
                        1
                    };
                    longest = longest.max(run);
                }
            }
            before = place;
        }
        let Some((_, number)) = first else {
            return longest;
        };
        phrases[number].at += 1;
    }
}

/// `matchinfo(t, format)` (`fts3GetMatchinfo()`)
pub(super) fn matchinfo(row: &Row<'_>, sizes: &Sizes<'_>, format: &[u8]) -> Result<Vec<u8>> {
    let phrases = row.walk.borrow().counted();
    let (columns, count) = (row.columns, phrases.len());
    for &letter in format {
        let is_known = match letter {
            b'p' | b'c' | b's' | b'x' | b'y' | b'b' => true,
            b'n' | b'a' => sizes.is_fts4,
            b'l' => sizes.has_sizes,
            _ => false,
        };
        if !is_known {
            let letter = String::from_utf8_lossy(&[letter]).into_owned();
            return Err(format!("unrecognized matchinfo request: {letter}"));
        }
    }
    let mut out: Vec<u32> = Vec::new();
    for &letter in format {
        match letter {
            b'p' => out.push(count as u32),
            b'c' => out.push(columns as u32),
            b'n' | b'a' => {
                let totals = (sizes.totals)()?;
                let rows = totals.first().copied().unwrap_or(0);
                if rows == 0 {
                    return damaged();
                }
                if letter == b'n' {
                    out.push(rows);
                    continue;
                }
                let average = |words: &u32| {
                    ((u64::from(*words) + u64::from(rows) / 2) / u64::from(rows)) as u32
                };
                out.extend(totals[1..=columns].iter().map(average));
            }
            b'l' => out.extend((sizes.of_row)()?.into_iter().take(columns)),
            b's' => out.extend((0..columns).map(|column| longest_run(row, column))),
            b'x' => {
                let mut counts = Vec::with_capacity(count);
                for &number in &phrases {
                    counts.push(row.walk.borrow_mut().counts(number, columns));
                }
                if row.walk.borrow_mut().take_first() {
                    row.walk.borrow_mut().test_again();
                }
                for (&number, counts) in phrases.iter().zip(counts) {
                    for (column, [times, rows]) in counts.into_iter().enumerate() {
                        out.extend([row.places(number, column).len() as u32, times, rows]);
                    }
                }
            }
            b'y' => {
                let start = out.len();
                out.resize(start + count * columns, 0);
                let each = &mut |number, column, times| {
                    if let Some(out) = out.get_mut(start + number * columns + column) {
                        *out = times;
                    }
                };
                row.walk.borrow().each_here(columns, each);
            }
            _ => {
                let start = out.len();
                let of_phrase = columns.div_ceil(32);
                out.resize(start + count * of_phrase, 0);
                let each = &mut |number: usize, column: usize, times| {
                    // (So it is in `SQLite`.)
                    let at = start + number * of_phrase + (column + 1) / 32;
                    if let Some(out) = out.get_mut(at).filter(|_| times > 0) {
                        *out |= 1 << (column & 31);
                    }
                };
                row.walk.borrow().each_here(columns, each);
            }
        }
    }
    Ok(out.into_iter().flat_map(u32::to_ne_bytes).collect())
}
