// Derived from SQLite 3.45.1 ext/fts5/fts5_aux.c, which is in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `highlight()`, `snippet()` and `bm25()` of FTS5.

use crate::fts::tokenize::Tokenizer;

/// `SQLITE_RANGE`
pub(crate) const OUT_OF_RANGE: &str = "column index out of range";

/// Where a phrase is in a row. (`xInst`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Instance {
    pub phrase: usize,
    pub column: usize,
    pub position: i64,
}

/// The places of the phrases in a row, in their order.
pub(crate) fn instances(phrases: &[(usize, &[i64])]) -> Vec<Instance> {
    let places = phrases
        .iter()
        .flat_map(|(number, places)| places.iter().map(move |place| (*place, *number)));
    let mut all: Vec<(i64, usize)> = places.collect();
    all.sort_unstable();
    all.into_iter()
        .map(|(place, phrase)| Instance {
            phrase,
            column: (place >> 32) as usize,
            position: place & 0xffff_ffff,
        })
        .collect()
}

/// A row that a search has found, and what its table is like.
pub(crate) struct Row<'a> {
    pub instances: &'a [Instance],
    /// How many words each phrase has.
    pub sizes: &'a [usize],
    pub tokenizer: &'a Tokenizer,
    pub columns: usize,
    /// The text of a column; None for NULL.
    pub text: &'a dyn Fn(usize) -> Option<Vec<u8>>,
    /// How many words a column has.
    pub size: &'a dyn Fn(usize) -> Result<i64, String>,
}

/// The phrases in a column, those that overlap as one: its first and its last word.
/// (`fts5CInstIterNext()`)
struct Joined<'a> {
    row: &'a Row<'a>,
    column: usize,
    at: usize,
    /// -1 when there is none any more.
    start: i64,
    end: i64,
}

impl<'a> Joined<'a> {
    fn new(row: &'a Row<'a>, column: usize) -> Self {
        let mut all = Self {
            row,
            column,
            at: 0,
            start: -1,
            end: -1,
        };
        all.advance();
        all
    }

    fn advance(&mut self) {
        (self.start, self.end) = (-1, -1);
        while let Some(next) = self.row.instances.get(self.at) {
            if next.column == self.column {
                let end = next.position - 1 + self.row.sizes[next.phrase] as i64;
                if self.start < 0 {
                    (self.start, self.end) = (next.position, end);
                } else if next.position <= self.end {
                    self.end = self.end.max(end);
                } else {
                    return;
                }
            }
            self.at += 1;
        }
    }
}

/// Writes a text with marks at its phrases. (`HighlightContext`)
struct Marker<'a> {
    /// The first word to write, and the last one if it is not below 0.
    first: i64,
    last: i64,
    open: &'a [u8],
    close: &'a [u8],
    text: &'a [u8],
    joined: Joined<'a>,
    position: i64,
    /// Up to where the text has been written.
    done: usize,
    is_open: bool,
    out: Vec<u8>,
}

impl Marker<'_> {
    fn copy_to(&mut self, end: usize) {
        self.out
            .extend(self.text.get(self.done..end).unwrap_or(&[]));
        self.done = end;
    }

    /// `fts5HighlightCb()`
    fn word(&mut self, start: usize, end: usize) {
        let position = self.position;
        self.position += 1;
        if self.last >= 0 {
            if position < self.first || position > self.last {
                return;
            }
            if self.first != 0 && position == self.first {
                self.done = start;
            }
        }
        let is_before = position <= self.joined.start || self.joined.start < 0;
        if self.is_open && is_before && start > self.done {
            self.out.extend(self.close);
            self.is_open = false;
        }
        if position == self.joined.start && !self.is_open {
            self.copy_to(start);
            self.out.extend(self.open);
            self.is_open = true;
        }
        if position == self.joined.end {
            if !self.is_open {
                self.out.extend(self.open);
                self.is_open = true;
            }
            self.copy_to(end);
            self.joined.advance();
        }
        if position == self.last {
            if self.is_open {
                if self.joined.start >= 0 && position >= self.joined.start {
                    self.copy_to(end);
                }
                self.out.extend(self.close);
                self.is_open = false;
            }
            self.copy_to(end);
        }
    }
}

/// `highlight(t, column, open, close)`; None for NULL.
pub(crate) fn highlight(row: &Row<'_>, column: i64, open: &[u8], close: &[u8]) -> Option<Vec<u8>> {
    let Some(column) = usize::try_from(column).ok().filter(|c| *c < row.columns) else {
        return Some(Vec::new());
    };
    let text = (row.text)(column)?;
    let mut marker = Marker {
        first: 0,
        last: -1,
        open,
        close,
        text: &text,
        joined: Joined::new(row, column),
        position: 0,
        done: 0,
        is_open: false,
        out: Vec::new(),
    };
    let words = &mut |_: &[u8], start, end| marker.word(start, end);
    row.tokenizer.words(&text, words);
    if marker.is_open {
        marker.out.extend(close);
    }
    marker.copy_to(text.len());
    Some(marker.out)
}

/// How good it is to begin at `first`, and where to begin so that the phrases are in the
/// middle. (`fts5SnippetScore()`)
fn score(row: &Row<'_>, size: i64, column: usize, first: i64, count: i64) -> (i64, i64) {
    let mut seen = vec![false; row.sizes.len()];
    let (mut score, mut start, mut end) = (0, -1, 0);
    for next in row.instances {
        let is_in = next.column == column && (first..first + count).contains(&next.position);
        if is_in {
            score += if seen[next.phrase] { 1 } else { 1000 };
            seen[next.phrase] = true;
            if start < 0 {
                start = next.position;
            }
            end = next.position + row.sizes[next.phrase] as i64;
        }
    }
    let mut begin = start - (count - (end - start)) / 2;
    if begin + count > size {
        begin = size - count;
    }
    (score, begin.max(0))
}

/// The words that begin sentences. (`fts5SentenceFinderCb()`)
fn sentences(tokenizer: &Tokenizer, text: &[u8]) -> Vec<i64> {
    let (mut first, mut position) = (Vec::new(), 0);
    tokenizer.words(text, &mut |_, start, _| {
        if position == 0 {
            first.push(0);
        } else {
            let is_space = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r');
            let before = text[..start].iter().rposition(|b| !is_space(b));
            let ends = before.is_some_and(|at| matches!(text[at], b'.' | b':'));
            if ends && before != start.checked_sub(1) {
                first.push(position);
            }
        }
        position += 1;
    });
    first
}

/// `snippet(t, column, open, close, ellipsis, count)`; None for NULL. (`fts5SnippetFunction()`)
pub(crate) fn snippet(
    row: &Row<'_>,
    column: i64,
    [open, close, ellipsis]: [&[u8]; 3],
    count: i64,
) -> Result<Option<Vec<u8>>, String> {
    let wanted = usize::try_from(column).ok();
    let (mut best_column, mut best_start) = (wanted.unwrap_or(0), 0);
    let (mut best_score, mut best_size) = (0, 0);
    let mut is_damaged = false;
    for i in (0..row.columns).filter(|i| wanted.is_none_or(|wanted| wanted == *i)) {
        let text = (row.text)(i).unwrap_or_default();
        let sentences = sentences(row.tokenizer, &text);
        let size = (row.size)(i)?;
        is_damaged = false;
        for here in row.instances.iter().filter(|next| next.column == i) {
            // (As in `SQLite`, the next column forgets it.)
            is_damaged = here.position > size;
            if is_damaged {
                break;
            }
            let (found, start) = score(row, size, i, here.position, count);
            if found > best_score {
                (best_score, best_column, best_start, best_size) = (found, i, start, size);
            }
            if sentences.is_empty() || size <= count {
                continue;
            }
            let of_word = sentences[1..].iter().position(|next| *next > here.position);
            let start = sentences[of_word.unwrap_or(sentences.len() - 1)];
            if start < here.position {
                let (found, _) = score(row, size, i, start, count);
                let found = found + if start == 0 { 120 } else { 100 };
                if found > best_score {
                    (best_score, best_column, best_start, best_size) = (found, i, start, size);
                }
            }
        }
    }
    if is_damaged {
        return Err("database disk image is malformed".to_string());
    }
    if best_column >= row.columns {
        return Err(OUT_OF_RANGE.to_string());
    }
    let text = (row.text)(best_column);
    if best_size == 0 {
        best_size = (row.size)(best_column)?;
    }
    let Some(text) = text else {
        return Ok(None);
    };
    let mut marker = Marker {
        first: best_start,
        last: best_start + count - 1,
        open,
        close,
        text: &text,
        joined: Joined::new(row, best_column),
        position: 0,
        done: 0,
        is_open: false,
        out: Vec::new(),
    };
    if best_start > 0 {
        marker.out.extend(ellipsis);
    }
    while marker.joined.start >= 0 && marker.joined.start < best_start {
        marker.joined.advance();
    }
    let words = &mut |_: &[u8], start, end| marker.word(start, end);
    row.tokenizer.words(&text, words);
    if marker.is_open {
        marker.out.extend(close);
    }
    if marker.last >= best_size - 1 {
        marker.copy_to(text.len());
    } else {
        marker.out.extend(ellipsis);
    }
    Ok(Some(marker.out))
}

/// What `bm25()` has to know of the whole table. (`Fts5Bm25Data`)
#[derive(Debug, Clone)]
pub(crate) struct Ranking {
    average: f64,
    /// How rare each phrase is.
    weights: Vec<f64>,
}

impl Ranking {
    /// `counts` has the number of rows with each phrase.
    pub fn new(rows: i64, words: i64, counts: &[usize]) -> Self {
        let weight = |count: &usize| {
            let count = *count as i64;
            let weight = (((rows - count) as f64 + 0.5) / (count as f64 + 0.5)).ln();
            if weight <= 0.0 {
                1e-6
            } else {
                weight
            }
        };
        Self {
            average: words as f64 / rows as f64,
            weights: counts.iter().map(weight).collect(),
        }
    }

    /// `bm25(t, weight, ..)` of a row that has `size` words. (`fts5Bm25Function()`)
    pub fn bm25(&self, instances: &[Instance], of_columns: &[f64], size: i64) -> f64 {
        const K1: f64 = 1.2;
        const B: f64 = 0.75;
        let mut counts = vec![0.0; self.weights.len()];
        for next in instances {
            counts[next.phrase] += of_columns.get(next.column).copied().unwrap_or(1.0);
        }
        let score: f64 = counts.iter().zip(&self.weights).fold(0.0, |sum, (n, w)| {
            sum + w * ((n * (K1 + 1.0)) / (n + K1 * (1.0 - B + B * size as f64 / self.average)))
        });
        -score
    }
}
