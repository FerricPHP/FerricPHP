// Derived from SQLite 3.45.1 ext/fts3/fts3_write.c and ext/fts3/fts3.c, which are in the public
// domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Writes the index of an FTS3 or FTS4 table as `SQLite` does: `v_segdir` has the roots of the
//! segments, `v_segments` their other nodes, and for FTS4 `v_docsize` how many words each row has
//! and `v_stat` how many all rows have.
//!
//! The segments of a level become one of the next when there are 16. `SQLite` can also merge them
//! in pieces, for the commands `merge` and `automerge`; here a merge goes to its end.

mod expr;
mod hits;
mod segment;
mod snippet;
mod walk;

use crate::fts::definition::{Content, Definition};
use crate::fts::search::{integer_of, text_value, Hits, Order, Query};
use crate::fts::tokenize::Tokenizer;
use crate::fts::{FtsIndex, Op, Shadow};
use segment::{get, put, Root, Words, Writer};
use std::collections::BTreeMap;
use std::rc::Rc;
use turso_core::Value;

use crate::fts::Result;

/// How many segments a level can have, before they become one. (`FTS3_MERGE_COUNT`)
const MOST_SEGMENTS: i64 = 16;
/// How many levels each index has. (`FTS3_SEGDIR_MAXLEVEL`)
const LEVELS: i64 = 1024;
/// `FTS3_MAX_PENDING_DATA`
const MOST_WAITING: usize = 1024 * 1024;

fn damaged<T>() -> Result<T> {
    Err("database disk image is malformed".to_string())
}

/// Where the nodes of an index are.
trait Store {
    fn block(&mut self, id: i64) -> Result<Option<Vec<u8>>>;
    fn set_block(&mut self, id: i64, data: &[u8]) -> Result<()>;
    /// The id after the last one.
    fn free_block(&mut self) -> Result<i64>;
}

impl Store for &Shadow {
    fn block(&mut self, id: i64) -> Result<Option<Vec<u8>>> {
        let sql = "SELECT block FROM {segments} WHERE blockid=?1";
        let row = self.run(sql, &[Value::from_i64(id)])?;
        Ok(row.and_then(|row| match row.into_iter().next() {
            Some(Value::Blob(data)) => Some(data),
            _ => None,
        }))
    }

    fn set_block(&mut self, id: i64, data: &[u8]) -> Result<()> {
        let sql = "REPLACE INTO {segments}(blockid, block) VALUES(?1, ?2)";
        self.run(sql, &[Value::from_i64(id), Value::Blob(data.to_vec())])?;
        Ok(())
    }

    fn free_block(&mut self) -> Result<i64> {
        let sql = "SELECT coalesce((SELECT max(blockid) FROM {segments}) + 1, 1)";
        Ok(number(self.run(sql, &[])?).unwrap_or(1))
    }
}

fn number(row: Option<Vec<Value>>) -> Option<i64> {
    row?.first()?.as_int()
}

/// An FTS3 or FTS4 table as its `CREATE VIRTUAL TABLE` has it.
#[derive(Debug, Clone)]
pub(crate) struct Table {
    columns: Vec<String>,
    /// Of each column whether its words are in the index.
    is_indexed: Vec<bool>,
    /// How many bytes the words of each index have: 0 for the one with all words.
    prefixes: Vec<usize>,
    tokenizer: Tokenizer,
    is_fts4: bool,
    has_sizes: bool,
    descends: bool,
    has_languages: bool,
    /// Whether the texts are in a table of the application, or nowhere.
    is_external: bool,
    is_contentless: bool,
}

impl Table {
    pub fn new(made: &Definition, is_fts4: bool) -> Option<Self> {
        let prefixes = std::iter::once(0).chain(made.prefixes.iter().copied());
        Some(Table {
            columns: made.columns.clone(),
            is_indexed: made.is_indexed.clone(),
            prefixes: prefixes.collect(),
            tokenizer: Tokenizer::of_fts3(&made.tokenizer)?,
            is_fts4,
            has_sizes: made.has_sizes,
            descends: made.descends,
            has_languages: made.language.is_some(),
            is_external: made.content != Content::Own,
            is_contentless: made.content == Content::None,
        })
    }

    fn node_size(shadow: &Shadow) -> Result<usize> {
        Ok(shadow.page_size()?.saturating_sub(35))
    }

    /// The segments of the levels from `first` to `last`, the newest one first.
    fn segments(shadow: &Shadow, first: i64, last: i64) -> Result<Vec<Root>> {
        let sql = "SELECT start_block, leaves_end_block, end_block, root FROM {segdir} \
                   WHERE level BETWEEN ?1 AND ?2 ORDER BY level ASC, idx DESC";
        let rows = shadow.rows_with(sql, &[Value::from_i64(first), Value::from_i64(last)])?;
        let root = |row: Vec<Value>| {
            let [start, last_leaf, end, root] = &row[..] else {
                return damaged();
            };
            let (end, size) = end_of(end);
            Ok(Root {
                start: start.as_int().unwrap_or(0),
                last_leaf: last_leaf.as_int().unwrap_or(0),
                end,
                size,
                root: match root {
                    Value::Blob(root) => root.clone(),
                    _ => return damaged(),
                },
            })
        };
        rows.into_iter().map(root).collect()
    }

    fn write_root(shadow: &Shadow, level: i64, at: i64, root: Root) -> Result<()> {
        let sql = "REPLACE INTO {segdir} VALUES(?1,?2,?3,?4,?5,?6)";
        let end = if root.size == 0 {
            Value::from_i64(root.end)
        } else {
            Value::build_text(format!("{} {}", root.end, root.size))
        };
        let values = [
            Value::from_i64(level),
            Value::from_i64(at),
            Value::from_i64(root.start),
            Value::from_i64(root.last_leaf),
            end,
            Value::Blob(root.root),
        ];
        shadow.run(sql, &values)?;
        Ok(())
    }

    /// The place for a new segment in a level, whose segments become one of the next level if there
    /// are too many. (`fts3AllocateSegdirIdx()`)
    fn free_place(&self, shadow: &Shadow, level: i64) -> Result<i64> {
        let sql = "SELECT (SELECT max(idx) FROM {segdir} WHERE level = ?1) + 1";
        let next = number(shadow.run(sql, &[Value::from_i64(level)])?).unwrap_or(0);
        if next < MOST_SEGMENTS {
            return Ok(next);
        }
        self.merge_level(shadow, level)?;
        Ok(0)
    }

    /// The highest level of the index that `level` belongs to.
    fn highest(shadow: &Shadow, level: i64) -> Result<i64> {
        let first = level / LEVELS * LEVELS;
        let sql = "SELECT max(level) FROM {segdir} WHERE level BETWEEN ?1 AND ?2";
        let values = [Value::from_i64(first), Value::from_i64(first + LEVELS - 1)];
        Ok(number(shadow.run(sql, &values)?).unwrap_or(0))
    }

    /// Makes one segment of those of a level. (`fts3SegmentMerge()`)
    fn merge_level(&self, shadow: &Shadow, level: i64) -> Result<()> {
        let old = Self::segments(shadow, level, level)?;
        if old.is_empty() {
            return Ok(());
        }
        let highest = Self::highest(shadow, level)?;
        let at = self.free_place(shadow, level + 1)?;
        self.replace(
            shadow,
            &old,
            (level, level),
            (level + 1, at),
            level + 1 > highest,
        )?;
        Ok(())
    }

    /// Writes one segment to `to`, a level and a place in it, in place of `old`, which are all that
    /// the levels `of` have.
    fn replace(
        &self,
        shadow: &Shadow,
        old: &[Root],
        of: (i64, i64),
        to: (i64, i64),
        leaves_out_deleted: bool,
    ) -> Result<()> {
        let node_size = Self::node_size(shadow)?;
        let highest = Self::highest(shadow, of.0)?;
        let mut writer = None;
        let mut store = shadow;
        segment::merge(
            &mut store,
            old,
            self.descends,
            leaves_out_deleted,
            |store, word, list| {
                if writer.is_none() {
                    writer = Some(Writer::new(store, node_size)?);
                }
                match &mut writer {
                    Some(writer) => writer.add(store, word, list),
                    None => Ok(()),
                }
            },
        )?;
        for root in old.iter().filter(|root| root.start != 0) {
            let sql = "DELETE FROM {segments} WHERE blockid BETWEEN ?1 AND ?2";
            shadow.run(
                sql,
                &[Value::from_i64(root.start), Value::from_i64(root.end)],
            )?;
        }
        let sql = "DELETE FROM {segdir} WHERE level BETWEEN ?1 AND ?2";
        shadow.run(sql, &[Value::from_i64(of.0), Value::from_i64(of.1)])?;
        if self.is_fts4 {
            // What `SQLite` noted of a merge that it does in pieces.
            shadow.run("DELETE FROM {stat} WHERE id=1", &[])?;
        }
        if let Some(writer) = writer {
            let root = writer.finish(&mut store)?;
            let size = root.size;
            Self::write_root(shadow, to.0, to.1, root)?;
            if to.0 < highest {
                Self::promote(shadow, to.0, size)?;
            }
        }
        Ok(())
    }

    /// Moves the segments of higher levels to `level`, which has a new one of `size` bytes, if they
    /// are all small. (`fts3PromoteSegments()`)
    fn promote(shadow: &Shadow, level: i64, size: i64) -> Result<()> {
        let sql = "SELECT level, idx, end_block FROM {segdir} WHERE level BETWEEN ?1 AND ?2 \
                   ORDER BY level DESC, idx ASC";
        let last = (level / LEVELS + 1) * LEVELS - 1;
        let higher = [Value::from_i64(level + 1), Value::from_i64(last)];
        let higher = shadow.rows_with(sql, &higher)?;
        let is_small = |row: &Vec<Value>| {
            let size_of = row.get(2).map_or(0, |end| end_of(end).1);
            size_of > 0 && size_of <= size * 3 / 2
        };
        if higher.is_empty() || !higher.iter().all(is_small) {
            return Ok(());
        }
        let all = shadow.rows_with(sql, &[Value::from_i64(level), Value::from_i64(last)])?;
        for (at, row) in all.into_iter().enumerate() {
            let [of, place, _] = &row[..] else {
                continue;
            };
            let sql = "UPDATE {segdir} SET level=-1,idx=?1 WHERE level=?2 AND idx=?3";
            shadow.run(
                sql,
                &[Value::from_i64(at as i64), of.clone(), place.clone()],
            )?;
        }
        let sql = "UPDATE {segdir} SET level=?1 WHERE level=-1";
        shadow.run(sql, &[Value::from_i64(level)])?;
        Ok(())
    }

    /// The first level of an index. Each language has its own ones. (`getAbsLevel()`)
    fn level(&self, language: i64, index: usize) -> i64 {
        (language * self.prefixes.len() as i64 + index as i64) * LEVELS
    }

    /// (`langidFromSelect()`)
    fn language_of(&self, op: &Op) -> i64 {
        let value = op.texts.get(self.columns.len());
        let value = value.filter(|_| self.has_languages);
        value.map_or(0, |text| {
            i64::from(integer_of(&text_value(Some(text.clone()))) as i32)
        })
    }

    /// The first levels of all indexes of all languages. (`SQL_SELECT_ALL_LANGID`)
    fn levels(&self, shadow: &Shadow) -> Result<Vec<i64>> {
        let sql = "SELECT 0 UNION SELECT level / (1024 * ?1) FROM {segdir}";
        let count = self.prefixes.len();
        let rows = shadow.rows_with(sql, &[Value::from_i64(count as i64)])?;
        let languages = rows.iter().filter_map(|row| row.first()?.as_int());
        let of = |language| (0..count).map(move |index| self.level(language, index));
        Ok(languages.flat_map(of).collect())
    }

    /// Writes the words of each index as a segment of level 0. (`sqlite3Fts3PendingTermsFlush()`)
    fn flush(&self, shadow: &Shadow, words: &mut [Words], language: i64) -> Result<()> {
        for (i, words) in words.iter_mut().enumerate() {
            let words = std::mem::take(words);
            if words.is_empty() {
                continue;
            }
            let level = self.level(language, i);
            let at = self.free_place(shadow, level)?;
            let mut store = shadow;
            let mut writer = Writer::new(&mut store, Self::node_size(shadow)?)?;
            for (word, list) in words.lists(self.descends) {
                writer.add(&mut store, &word, &list)?;
            }
            let root = writer.finish(&mut store)?;
            let size = root.size;
            Self::write_root(shadow, level, at, root)?;
            Self::promote(shadow, level, size)?;
        }
        Ok(())
    }

    /// The words of a row go to `words`, or those that were in it. Returns how many words each
    /// column has, and at the end the bytes of all.
    fn add(&self, op: &Op, words: &mut [Words]) -> Vec<u32> {
        let mut sizes = vec![0u32; self.columns.len() + 1];
        for (column, is_indexed) in self.is_indexed.iter().enumerate() {
            let Some(text) = op.texts.get(column).filter(|_| *is_indexed) else {
                continue;
            };
            let mut position = 0;
            self.tokenizer.words(text, &mut |word, _, _| {
                let place = (!op.is_deleted).then_some((column as u32, position));
                position += 1;
                if word.is_empty() {
                    return;
                }
                for (words, &length) in words.iter_mut().zip(&self.prefixes) {
                    if length == 0 {
                        words.add(word, op.rowid, place);
                    } else if word.len() >= length {
                        words.add(&word[..length], op.rowid, place);
                    }
                }
            });
            sizes[column] = position;
            sizes[self.columns.len()] += text.len() as u32;
        }
        sizes
    }

    fn no_words(&self) -> Vec<Words> {
        self.prefixes.iter().map(|_| Words::default()).collect()
    }

    /// `fts3DeleteAll()`, but for the rows.
    fn clear(&self, shadow: &Shadow) -> Result<()> {
        shadow.run("DELETE FROM {segments}", &[])?;
        shadow.run("DELETE FROM {segdir}", &[])?;
        if self.has_sizes {
            shadow.run("DELETE FROM {docsize}", &[])?;
        }
        if self.is_fts4 {
            shadow.run("DELETE FROM {stat}", &[])?;
        }
        Ok(())
    }

    /// The number of rows, of each column the number of words, and the bytes of all texts.
    fn totals(&self, shadow: &Shadow) -> Result<Vec<u32>> {
        let mut totals = vec![0; self.columns.len() + 2];
        let row = shadow.run("SELECT value FROM {stat} WHERE id=0", &[])?;
        if let Some([Value::Blob(data)]) = row.as_deref() {
            let mut at = 0;
            for total in &mut totals {
                if at < data.len() {
                    *total = get(data, &mut at)? as u32;
                }
            }
        }
        Ok(totals)
    }

    /// `fts3DoIntegrityCheck()`
    fn check(&self, shadow: &Shadow) -> Result<()> {
        let mut all: BTreeMap<i64, Words> = BTreeMap::new();
        let levels = self.levels(shadow)?;
        all.extend(levels.into_iter().map(|level| (level, Words::default())));
        let mut words: BTreeMap<i64, Vec<Words>> = BTreeMap::new();
        for op in shadow.content()? {
            let of = words.entry(self.language_of(&op));
            self.add(&op, of.or_insert_with(|| self.no_words()));
        }
        for (language, words) in words {
            let of = words.into_iter().enumerate();
            all.extend(of.map(|(i, words)| (self.level(language, i), words)));
        }
        for (first, words) in all {
            let expected: BTreeMap<_, _> = words.lists(self.descends).collect();
            let mut found = BTreeMap::new();
            let all = Self::segments(shadow, first, first + LEVELS - 1)?;
            let mut store = shadow;
            segment::merge(&mut store, &all, self.descends, true, |_, word, list| {
                found.insert(word.to_vec(), list.to_vec());
                Ok(())
            })?;
            if found != expected {
                return damaged();
            }
        }
        Ok(())
    }

    /// Whether an index has more than one segment.
    fn can_be_optimized(&self, shadow: &Shadow) -> Result<bool> {
        for first in self.levels(shadow)? {
            if Self::segments(shadow, first, first + LEVELS - 1)?.len() > 1 {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Makes one segment of all that an index has. (`fts3DoOptimize()`)
    fn optimize(&self, shadow: &Shadow) -> Result<()> {
        for first in self.levels(shadow)? {
            let all = Self::segments(shadow, first, first + LEVELS - 1)?;
            if all.len() > 1 {
                let highest = Self::highest(shadow, first)?;
                let of = (first, first + LEVELS - 1);
                self.replace(shadow, &all, of, (highest, 0), true)?;
            }
        }
        Ok(())
    }
}

/// Counts for each word how many rows have it, and how often, for `fts4aux`.
pub(crate) struct Counts {
    shadow: Shadow,
    merged: segment::Merged,
}

/// A word, and of all columns and then of each one how many rows have it and how often.
type Counted = (Vec<u8>, Vec<(i64, i64)>);

impl Counts {
    /// Begins with the first word that isn't before `word`. (`fts4aux` doesn't know how many
    /// indexes the table has, and which way its lists go, and `SQLite` finds other words where that
    /// counts.)
    pub fn new(shadow: Shadow, language: i64, word: &[u8]) -> Result<Self> {
        let first = language * LEVELS;
        let all = Table::segments(&shadow, first, first + LEVELS - 1)?;
        let merged = segment::Merged::from(&mut &shadow, &all, false, word)?;
        Ok(Self { shadow, merged })
    }

    /// (`fts3auxNextMethod()`)
    pub fn next(&mut self) -> Result<Option<Counted>> {
        while let Some((word, rows)) = self.merged.next(&mut &self.shadow)? {
            let rows = rows.iter().filter(|(_, places)| !places.is_empty());
            let mut counts = vec![(0, 0); 2];
            let mut is_there = false;
            for (_, places) in rows {
                is_there = true;
                counts[0].0 += 1;
                let (mut at, mut column, mut is_first) = (0, 1, true);
                while at < places.len() {
                    let number = get(places, &mut at)?;
                    if std::mem::take(&mut is_first) && number > 1 {
                        counts[1].0 += 1;
                    }
                    if number != 1 {
                        counts[column].1 += 1;
                        counts[0].1 += 1;
                        continue;
                    }
                    column = match usize::try_from(get(places, &mut at)? as i32) {
                        Ok(column @ 1..) => column + 1,
                        _ => return damaged(),
                    };
                    if counts.len() <= column {
                        counts.resize(column + 1, (0, 0));
                    }
                    counts[column].0 += 1;
                }
            }
            if is_there {
                return Ok(Some((word, counts)));
            }
        }
        Ok(None)
    }
}

/// `end_block`: the number of the last block, and after it how many bytes the leaves have.
/// (`fts3ReadEndBlockField()`)
fn end_of(value: &Value) -> (i64, i64) {
    let text = value.to_string();
    let mut numbers = text.split(' ').filter(|n| !n.is_empty());
    let mut next = || numbers.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    (next(), next())
}

fn blob(numbers: &[u32]) -> Value {
    let mut data = Vec::new();
    numbers.iter().for_each(|n| put(&mut data, i64::from(*n)));
    Value::Blob(data)
}

impl FtsIndex for Table {
    fn create(&self) -> Vec<String> {
        let names = self.columns.iter().enumerate();
        let names = names.map(|(i, name)| format!(", 'c{i}{}'", name.replace('\'', "''")));
        let names: String = names.collect();
        let language = if self.has_languages { ", langid" } else { "" };
        let mut all = vec![
            format!("CREATE TABLE {{content}}(docid INTEGER PRIMARY KEY{names}{language})"),
            "CREATE TABLE {segments}(blockid INTEGER PRIMARY KEY, block BLOB)".to_string(),
            "CREATE TABLE {segdir}(level INTEGER,idx INTEGER,start_block INTEGER,\
             leaves_end_block INTEGER,end_block INTEGER,root BLOB,PRIMARY KEY(level, idx))"
                .to_string(),
        ];
        if self.is_external {
            all.remove(0);
        }
        if self.has_sizes {
            all.push("CREATE TABLE {docsize}(docid INTEGER PRIMARY KEY, size BLOB)".to_string());
        }
        if self.is_fts4 {
            all.push("CREATE TABLE {stat}(id INTEGER PRIMARY KEY, value BLOB)".to_string());
        }
        all
    }

    fn new_id(&self, _: &Shadow, _: i64) -> Result<i64> {
        Err(crate::fts::CONSTRAINT.to_string())
    }

    fn begin(&self, _: &Shadow) -> Result<bool> {
        Ok(false)
    }

    fn last_id(&self, updated: Option<i64>) -> Option<i64> {
        // `v_stat` has the totals at 0.
        if self.is_fts4 {
            Some(0)
        } else {
            updated
        }
    }

    fn apply(&self, shadow: &Shadow, ops: &[Op]) -> Result<()> {
        // How many rows there were before the first one, if it can have been so few that there were
        // none at some time.
        let added = ops.iter().filter(|op| !op.is_deleted).count() as i64;
        let sql = "SELECT count(*) FROM (SELECT 1 FROM {content} LIMIT ?1)";
        let now = if self.is_external {
            0
        } else {
            number(shadow.run(sql, &[Value::from_i64(added + 1)])?).unwrap_or(0)
        };
        let mut rows = now - added + (ops.len() as i64 - added);
        // (One whose texts are elsewhere never counts as empty.)
        let counts = now <= added && !self.is_external;

        let mut totals = if self.is_fts4 {
            self.totals(shadow)?
        } else {
            vec![0; self.columns.len() + 2]
        };
        let mut words = self.no_words();
        let mut last: Option<(i64, bool)> = None;
        let mut language = 0;
        for op in ops {
            // (fts3PendingTermsDocid())
            let is_behind = last
                .is_some_and(|(id, was_deleted)| op.rowid < id || (op.rowid == id && !was_deleted));
            let of_row = self.language_of(op);
            if is_behind
                || of_row != language
                || words.iter().map(|w| w.bytes).sum::<usize>() > MOST_WAITING
            {
                self.flush(shadow, &mut words, language)?;
            }
            language = of_row;
            last = Some((op.rowid, op.is_deleted));
            let sizes = self.add(op, &mut words);
            rows += if op.is_deleted { -1 } else { 1 };
            let id = Value::from_i64(op.rowid);
            if op.is_deleted && counts && rows == 0 {
                // Without rows there is nothing else.
                self.clear(shadow)?;
                words = self.no_words();
                totals.fill(0);
                continue;
            }
            let change = |total: u32, size: u32| {
                if op.is_deleted {
                    total.saturating_sub(size)
                } else {
                    total.wrapping_add(size)
                }
            };
            totals[0] = change(totals[0], 1);
            for (total, size) in totals[1..].iter_mut().zip(&sizes) {
                *total = change(*total, *size);
            }
            if self.has_sizes {
                if op.is_deleted {
                    shadow.run("DELETE FROM {docsize} WHERE docid=?1", &[id])?;
                } else {
                    let sizes = blob(&sizes[..self.columns.len()]);
                    shadow.run("REPLACE INTO {docsize} VALUES(?1,?2)", &[id, sizes])?;
                }
            }
        }
        if self.is_fts4 {
            shadow.run("REPLACE INTO {stat} VALUES(0,?1)", &[blob(&totals)])?;
        }
        self.flush(shadow, &mut words, language)
    }

    fn search(
        &self,
        shadow: &Shadow,
        has_index: bool,
        queries: &[Query],
        order: &Order,
        language: i64,
    ) -> Result<Rc<dyn Hits>> {
        Ok(Rc::new(hits::Answer::new(
            self,
            shadow,
            has_index,
            queries,
            (order.descends(), language),
        )?))
    }

    fn command(&self, shadow: &Shadow, command: &str, _: &Value) -> Result<bool> {
        let command = command.to_ascii_lowercase();
        match command.as_str() {
            "rebuild" | "integrity-check" if self.is_contentless => return Ok(false),
            "optimize" => self.optimize(shadow)?,
            "rebuild" => {
                self.clear(shadow)?;
                let rows = shadow.content()?;
                self.apply(shadow, &rows)?;
            }
            "integrity-check" => self.check(shadow)?,
            "flush" => {}
            _ => {
                if let Some(value) = command.strip_prefix("merge=") {
                    // How many pages, and how many segments a level needs at least.
                    let least = value.split_once(',').map_or("8", |(_, least)| least);
                    let least: i64 = least.trim().parse().unwrap_or(8);
                    if least < 2 {
                        return Ok(false);
                    }
                    let sql = "SELECT level FROM {segdir} GROUP BY level HAVING count(*)>=?1 \
                               ORDER BY (level % 1024) ASC, 1 ASC LIMIT 1";
                    while let Some(level) = number(shadow.run(sql, &[Value::from_i64(least)])?) {
                        self.merge_level(shadow, level)?;
                    }
                } else if let Some(value) = command.strip_prefix("automerge=") {
                    if !self.is_fts4 {
                        return Ok(false);
                    }
                    let value = match value.trim().parse().unwrap_or(0) {
                        1 => 8,
                        n if (0..=16).contains(&n) => n,
                        _ => 8,
                    };
                    let sql = "REPLACE INTO {stat} VALUES(2,?1)";
                    shadow.run(sql, &[Value::from_i64(value)])?;
                } else {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}
