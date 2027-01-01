// Derived from SQLite 3.45.1 ext/fts5/fts5_storage.c and fts5_config.c, which are in the public
// domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Writes the index of an FTS5 table as `SQLite` does: `v_data` has the words, `v_idx` with which
//! word each page begins, `v_docsize` how many words each row has, and `v_config` the settings.

pub(crate) mod auxiliary;
pub(crate) mod expr;
mod format;
mod hits;
mod index;
mod segment;
mod tombstone;
mod walk;

use crate::fts::definition::{Content, Definition, Detail};
use crate::fts::search::{Hits, Order, Query};
use crate::fts::tokenize::Tokenizer;
use crate::fts::{FtsIndex, Op, Shadow};
use format::{get, put, Structure, AVERAGES};
use index::Config;
use segment::Words;
use std::rc::Rc;
use turso_core::Value;

pub(crate) use crate::fts::Result;
pub(crate) use format::STRUCTURE;
pub(crate) use index::{read_columns, read_places, Entries};
pub(crate) use segment::Entry;

/// The version of the format that `v_config` has.
const VERSION: i64 = 4;
/// `FTS5_MAX_TOKEN_SIZE`
const LONGEST_WORD: usize = 32768;

pub(crate) fn damaged<T>() -> Result<T> {
    Err("database disk image is malformed".to_string())
}

/// Where the pages of an index are.
pub(crate) trait Store {
    fn block(&mut self, id: i64) -> Result<Option<Vec<u8>>>;
    fn set_block(&mut self, id: i64, data: &[u8]) -> Result<()>;
    fn delete_blocks(&mut self, first: i64, last: i64) -> Result<()>;
    /// Notes the word that `page` of a segment begins with. The number of the page is twice what it
    /// is, and one more if it has an index of a long list.
    fn add_page(&mut self, segment: u32, word: &[u8], page: i64) -> Result<()>;
    fn delete_pages(&mut self, segment: u32) -> Result<()>;
    /// The page of a segment where a word can begin.
    fn page_of(&mut self, segment: u32, word: &[u8]) -> Result<u32>;
}

impl Store for &Shadow {
    fn block(&mut self, id: i64) -> Result<Option<Vec<u8>>> {
        let sql = "SELECT block FROM {data} WHERE id=?1";
        let row = self.run(sql, &[Value::from_i64(id)])?;
        Ok(row.and_then(|row| match row.into_iter().next() {
            Some(Value::Blob(data)) => Some(data),
            Some(Value::Text(data)) => Some(data.as_str().as_bytes().to_vec()),
            _ => None,
        }))
    }

    fn set_block(&mut self, id: i64, data: &[u8]) -> Result<()> {
        let sql = "REPLACE INTO {data}(id, block) VALUES(?1,?2)";
        self.run(sql, &[Value::from_i64(id), Value::Blob(data.to_vec())])?;
        Ok(())
    }

    fn delete_blocks(&mut self, first: i64, last: i64) -> Result<()> {
        let sql = "DELETE FROM {data} WHERE id>=?1 AND id<=?2";
        self.run(sql, &[Value::from_i64(first), Value::from_i64(last)])?;
        Ok(())
    }

    fn add_page(&mut self, segment: u32, word: &[u8], page: i64) -> Result<()> {
        let sql = "INSERT INTO {idx}(segid,term,pgno) VALUES(?1,?2,?3)";
        let word = Value::Blob(word.to_vec());
        let values = [Value::from_i64(segment.into()), word, Value::from_i64(page)];
        self.run(sql, &values)?;
        Ok(())
    }

    fn delete_pages(&mut self, segment: u32) -> Result<()> {
        let sql = "DELETE FROM {idx} WHERE segid=?1";
        self.run(sql, &[Value::from_i64(segment.into())])?;
        Ok(())
    }

    fn page_of(&mut self, segment: u32, word: &[u8]) -> Result<u32> {
        let sql = "SELECT pgno FROM {idx} WHERE segid=?1 AND term<=?2 ORDER BY term DESC LIMIT 1";
        let values = [Value::from_i64(segment.into()), Value::Blob(word.to_vec())];
        let row = self.run(sql, &values)?;
        let page = row.and_then(|row| row.first()?.as_int()).unwrap_or(0);
        Ok(u32::try_from(page >> 1).unwrap_or(0))
    }
}

/// An FTS5 table as its `CREATE VIRTUAL TABLE` has it.
#[derive(Debug, Clone)]
pub(crate) struct Table {
    pub columns: Vec<String>,
    /// Of each column whether its words are in the index.
    is_indexed: Vec<bool>,
    /// How many characters the words of the other indexes have.
    prefixes: Vec<usize>,
    tokenizer: Tokenizer,
    has_sizes: bool,
    pub detail: Detail,
    /// Whether the texts are in a table of the application, or nowhere.
    is_external: bool,
    is_contentless: bool,
    /// Whether rows can go though their texts are nowhere.
    deletes: bool,
}

impl Table {
    pub fn new(made: &Definition) -> Option<Self> {
        Some(Table {
            columns: made.columns.clone(),
            is_indexed: made.is_indexed.clone(),
            prefixes: made.prefixes.clone(),
            tokenizer: Tokenizer::of_fts5(&made.tokenizer)?,
            has_sizes: made.has_sizes,
            detail: made.detail,
            is_external: made.content != Content::Own,
            is_contentless: made.content == Content::None,
            deletes: made.deletes,
        })
    }

    fn config(&self, shadow: &Shadow) -> Result<Config> {
        let mut config = Config {
            detail: self.detail,
            ..Config::default()
        };
        for row in shadow.rows("SELECT k, v FROM {config}")? {
            let [key, value] = &row[..] else {
                continue;
            };
            let number = value.as_int();
            let within = |range: std::ops::RangeInclusive<i64>| {
                number
                    .filter(|n| range.contains(n))
                    .and_then(|n| usize::try_from(n).ok())
            };
            match key.to_string().as_str() {
                "pgsz" => {
                    config.page_size = within(32..=65536).unwrap_or(config.page_size);
                }
                "hashsize" => {
                    config.hash_size = within(1..=i64::MAX).unwrap_or(config.hash_size);
                }
                "automerge" => match number {
                    Some(1) => config.automerge = 4,
                    _ => config.automerge = within(0..=64).unwrap_or(config.automerge),
                },
                "usermerge" => {
                    config.usermerge = within(2..=16).unwrap_or(config.usermerge);
                }
                "deletemerge" => match number {
                    Some(n @ 0..=100) => config.deletemerge = n as u64,
                    Some(101..) => config.deletemerge = 0,
                    _ => {}
                },
                "crisismerge" => match number {
                    None => {}
                    Some(..=1) => config.crisismerge = 16,
                    Some(_) => config.crisismerge = within(2..=1999).unwrap_or(1999),
                },
                "version" if !matches!(number, Some(VERSION | 5)) => {
                    return Err(format!("its index has the format {value}"));
                }
                _ => {}
            }
        }
        Ok(config)
    }

    /// The number of rows, and of each column the number of words.
    fn totals(&self, shadow: &Shadow) -> Result<Vec<i64>> {
        let mut store = shadow;
        let data = store.block(AVERAGES)?.unwrap_or_default();
        let mut totals = vec![0; self.is_indexed.len() + 1];
        let mut at = 0;
        for total in &mut totals {
            if at < data.len() {
                *total = get(&data, &mut at)? as i64;
            }
        }
        Ok(totals)
    }

    /// The words of a row go to `words`, or those that were in it, and `totals` changes with them.
    /// Returns what `v_docsize` has of the row.
    fn add(&self, op: &Op, words: &mut Words, totals: &mut [i64]) -> Result<Vec<u8>> {
        let mut sizes = Vec::new();
        let sign = if op.is_deleted { -1 } else { 1 };
        totals[0] += sign;
        for (column, is_indexed) in self.is_indexed.iter().enumerate() {
            let mut size = 0u32;
            if *is_indexed {
                let text = op.texts.get(column).map_or(&[][..], Vec::as_slice);
                self.tokenizer.words(text, &mut |word, _, _| {
                    let word = &word[..word.len().min(LONGEST_WORD)];
                    let place = (!op.is_deleted).then_some((column as u32, size));
                    size += 1;
                    let mut add = |index: usize, word: &[u8]| {
                        let mut key = Vec::with_capacity(word.len() + 1);
                        key.push(b'0' + index as u8);
                        key.extend_from_slice(word);
                        words.add(&key, op.rowid, place);
                    };
                    add(0, word);
                    for (i, &length) in self.prefixes.iter().enumerate() {
                        if let Some(end) = end_of_chars(word, length) {
                            add(i + 1, &word[..end]);
                        }
                    }
                });
            }
            put(&mut sizes, u64::from(size));
            totals[column + 1] += sign * i64::from(size);
        }
        // (The words of a row that wasn't there.)
        if op.is_deleted && totals.iter().any(|total| *total < 0) {
            return damaged();
        }
        Ok(sizes)
    }

    fn save_totals(shadow: &Shadow, totals: &[i64]) -> Result<()> {
        let mut data = Vec::new();
        totals.iter().for_each(|n| put(&mut data, *n as u64));
        let mut store = shadow;
        store.set_block(AVERAGES, &data)
    }

    /// An index without words. (`sqlite3Fts5StorageDeleteAll()`)
    fn clear(&self, shadow: &Shadow) -> Result<()> {
        let mut store = shadow;
        let old = store.block(STRUCTURE)?;
        let old = old.as_ref().and_then(|data| data.first_chunk::<4>());
        let cookie = old.map_or(0, |bytes| u32::from_be_bytes(*bytes));
        shadow.run("DELETE FROM {data}", &[])?;
        shadow.run("DELETE FROM {idx}", &[])?;
        if self.has_sizes {
            shadow.run("DELETE FROM {docsize}", &[])?;
        }
        store.set_block(AVERAGES, &[])?;
        // The settings stay, and so does their number.
        let empty = Structure {
            cookie,
            next_origin: u64::from(self.deletes),
            ..Structure::default()
        };
        store.set_block(STRUCTURE, &empty.write())?;
        let version = Value::from_i64(VERSION);
        shadow.run("REPLACE INTO {config} VALUES('version',?1)", &[version])?;
        Ok(())
    }

    /// `PRAGMA integrity_check` of it. (`sqlite3Fts5StorageIntegrity()`)
    fn check(&self, shadow: &Shadow) -> Result<()> {
        let mut words = Words::new(self.detail);
        let mut totals = vec![0; self.is_indexed.len() + 1];
        let mut expected = std::collections::BTreeSet::new();
        for op in shadow.content()? {
            let sizes = self.add(&op, &mut words, &mut totals)?;
            if self.has_sizes {
                let sql = "SELECT sz FROM {docsize} WHERE id=?1";
                let row = shadow.run(sql, &[Value::from_i64(op.rowid)])?;
                if !matches!(row.as_deref(), Some([Value::Blob(size)]) if *size == sizes) {
                    return damaged();
                }
            }
        }
        if totals != self.totals(shadow)? {
            return damaged();
        }
        // A segment of what has to be there has the same entries as the whole index.
        let mut made = Memory::default();
        if !words.is_empty() {
            let last = words.write(&mut made, 1, 4050)?;
            let segment = format::Segment {
                id: 1,
                first: 1,
                last,
                ..format::Segment::default()
            };
            let mut reader = segment::Reader::new(segment, self.detail);
            while reader.next(&mut made)?.is_some() {
                let entry = reader.take().unwrap_or_default();
                expected.insert((entry.word, entry.rowid, entry.places));
            }
        }
        let mut is_right = true;
        let mut store = shadow;
        index::entries(&mut store, self.detail, |entry| {
            let key = (entry.word.clone(), entry.rowid, entry.places.clone());
            is_right &= expected.remove(&key);
        })?;
        if is_right && expected.is_empty() {
            Ok(())
        } else {
            damaged()
        }
    }
}

/// Where the first `count` characters of `word` end, if it has so many.
/// (`sqlite3Fts5IndexCharlenToBytelen()`)
fn end_of_chars(word: &[u8], count: usize) -> Option<usize> {
    let mut at = 0;
    for _ in 0..count {
        let first = *word.get(at)?;
        at += 1;
        if first >= 0xc0 {
            at += word[at..].iter().take_while(|b| **b & 0xc0 == 0x80).count();
        }
    }
    Some(at)
}

impl FtsIndex for Table {
    fn create(&self) -> Vec<String> {
        let names = (0..self.is_indexed.len()).map(|i| format!(", c{i}"));
        let names: String = names.collect();
        let mut all = vec![
            "CREATE TABLE {data}(id INTEGER PRIMARY KEY, block BLOB)".to_string(),
            "CREATE TABLE {idx}(segid, term, pgno, PRIMARY KEY(segid, term)) WITHOUT ROWID"
                .to_string(),
        ];
        if !self.is_external {
            all.push(format!(
                "CREATE TABLE {{content}}(id INTEGER PRIMARY KEY{names})"
            ));
        }
        if self.has_sizes {
            let origin = if self.deletes { ", origin INTEGER" } else { "" };
            all.push(format!(
                "CREATE TABLE {{docsize}}(id INTEGER PRIMARY KEY, sz BLOB{origin})"
            ));
        }
        all.push("CREATE TABLE {config}(k PRIMARY KEY, v) WITHOUT ROWID".to_string());
        all
    }

    fn begin(&self, shadow: &Shadow) -> Result<bool> {
        self.clear(shadow)?;
        Ok(true)
    }

    /// (`fts5StorageNewRowid()`)
    fn new_id(&self, shadow: &Shadow, highest: i64) -> Result<i64> {
        if !self.has_sizes {
            return Err(crate::fts::MISMATCH.to_string());
        }
        let row = shadow.run("SELECT max(id) FROM {docsize}", &[])?;
        let last = row.and_then(|row| row.first()?.as_int()).unwrap_or(0);
        Ok(last.max(highest).saturating_add(1))
    }

    fn search(
        &self,
        shadow: &Shadow,
        has_index: bool,
        queries: &[Query],
        order: &Order,
        _language: i64,
    ) -> Result<Rc<dyn Hits>> {
        Ok(Rc::new(hits::Found::new(
            self, shadow, has_index, queries, order,
        )?))
    }

    fn refuses(&self, name: &str, is_update: bool) -> Option<String> {
        let what = if is_update { "UPDATE" } else { "DELETE from" };
        let is_refused = self.is_contentless && !self.deletes;
        is_refused.then(|| format!("cannot {what} contentless fts5 table: {name}"))
    }

    fn deletes_at_once(&self) -> bool {
        self.deletes
    }

    fn can_delete(&self) -> bool {
        self.is_external && !self.deletes
    }

    fn apply(&self, shadow: &Shadow, ops: &[Op]) -> Result<()> {
        let config = self.config(shadow)?;
        let mut totals = self.totals(shadow)?;
        let mut words = Words::new(self.detail);
        let mut last: Option<(i64, bool)> = None;
        let (mut rows, mut deletes) = (0, 0);
        let mut store = shadow;
        for op in ops {
            // (sqlite3Fts5IndexBeginWrite())
            let is_behind = last.is_some_and(|(rowid, was_deleted)| {
                op.rowid < rowid || (op.rowid == rowid && !was_deleted)
            });
            if is_behind || words.bytes > config.hash_size {
                index::add(&mut store, &config, words.take(), (rows, deletes))?;
                (rows, deletes) = (0, 0);
            }
            last = Some((op.rowid, op.is_deleted));
            let id = Value::from_i64(op.rowid);
            if self.deletes && op.is_deleted {
                let sql = "SELECT origin FROM {docsize} WHERE id=?1";
                let row = shadow.run(sql, std::slice::from_ref(&id))?;
                let origin = row.and_then(|row| row.first()?.as_int()).unwrap_or(0);
                if origin != 0 {
                    let (count, last) =
                        index::delete(&mut store, &config, origin as u64, op.rowid)?;
                    deletes += count;
                    shadow.last_block.set(last);
                }
                shadow.run("DELETE FROM {docsize} WHERE id=?1", &[id])?;
                continue;
            }
            let sizes = self.add(op, &mut words, &mut totals)?;
            rows += u64::from(!op.is_deleted);
            if self.deletes {
                let origin = index::next_origin(&mut store)? as i64;
                let values = [id, Value::Blob(sizes), Value::from_i64(origin)];
                shadow.run("REPLACE INTO {docsize} VALUES(?1,?2,?3)", &values)?;
                continue;
            }
            if self.has_sizes {
                if op.is_deleted {
                    shadow.run("DELETE FROM {docsize} WHERE id=?1", &[id])?;
                } else {
                    let sql = "REPLACE INTO {docsize} VALUES(?1,?2)";
                    shadow.run(sql, &[id, Value::Blob(sizes)])?;
                }
            }
        }
        if totals.iter().any(|n| *n < 0) {
            return damaged();
        }
        Self::save_totals(shadow, &totals)?;
        index::add(&mut store, &config, words, (rows, deletes))
    }

    fn command(&self, shadow: &Shadow, command: &str, value: &Value) -> Result<bool> {
        let mut store = shadow;
        let is = |name: &str| command.eq_ignore_ascii_case(name);
        if is("rebuild") && self.is_contentless {
            let why = "'rebuild' may not be used with a contentless fts5 table";
            return Err(why.to_string());
        }
        if is("delete") && self.deletes {
            let why = "'delete' may not be used with a contentless_delete=1 table";
            return Err(why.to_string());
        }
        if is("rebuild") {
            self.clear(shadow)?;
            self.apply(shadow, &shadow.content()?)?;
        } else if is("optimize") {
            index::optimize(&mut store, &self.config(shadow)?)?;
        } else if is("merge") {
            index::merge(
                &mut store,
                &self.config(shadow)?,
                value.as_int().unwrap_or(0),
            )?;
        } else if is("integrity-check") {
            // The texts of another table are compared only if the statement asks for it.
            let is_asked = value.as_int().is_some_and(|n| n != 0);
            if !self.is_external || (is_asked && !self.is_contentless) {
                self.check(shadow)?;
            } else {
                index::entries(&mut store, self.detail, |_| {})?;
            }
        } else if is("flush") {
            // What waits is written before each command.
        } else if is("delete-all") && self.is_external {
            self.clear(shadow)?;
        } else if is("delete-all") {
            let why =
                "'delete-all' may only be used with a contentless or external content fts5 table";
            return Err(why.to_string());
        } else {
            return self.set(shadow, command, value);
        }
        Ok(true)
    }
}

impl Table {
    /// Sets an option of the table. False if there is none of this name.
    /// (`sqlite3Fts5ConfigSetValue()`)
    fn set(&self, shadow: &Shadow, name: &str, value: &Value) -> Result<bool> {
        let number = match value {
            Value::Numeric(_) => value.as_int(),
            _ => None,
        };
        let is_right = match name.to_ascii_lowercase().as_str() {
            "pgsz" => number.is_some_and(|n| (32..=65536).contains(&n)),
            "hashsize" => number.is_some_and(|n| n > 0),
            "automerge" => number.is_some_and(|n| (0..=64).contains(&n)),
            "usermerge" => number.is_some_and(|n| (2..=16).contains(&n)),
            "crisismerge" => number.is_some_and(|n| n >= 0),
            "deletemerge" => number.is_some(),
            "secure-delete" => number.is_some_and(|n| n >= 0),
            "rank" => !matches!(value, Value::Null),
            _ => false,
        };
        if !is_right {
            return Ok(false);
        }
        let key = Value::build_text(name.to_string());
        shadow.run("REPLACE INTO {config} VALUES(?1,?2)", &[key, value.clone()])?;
        let mut store = shadow;
        let Some(data) = store.block(STRUCTURE)? else {
            return damaged();
        };
        let mut structure = Structure::read(&data)?;
        structure.cookie += 1;
        store.set_block(STRUCTURE, &structure.write())?;
        Ok(true)
    }
}

/// An index that isn't in a database.
#[derive(Debug, Default)]
pub(crate) struct Memory {
    blocks: std::collections::BTreeMap<i64, Vec<u8>>,
    pages: Vec<(u32, Vec<u8>, i64)>,
}

impl Store for Memory {
    fn block(&mut self, id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self.blocks.get(&id).cloned())
    }

    fn set_block(&mut self, id: i64, data: &[u8]) -> Result<()> {
        self.blocks.insert(id, data.to_vec());
        Ok(())
    }

    fn delete_blocks(&mut self, first: i64, last: i64) -> Result<()> {
        self.blocks.retain(|id, _| !(first..=last).contains(id));
        Ok(())
    }

    fn add_page(&mut self, segment: u32, word: &[u8], page: i64) -> Result<()> {
        self.pages.push((segment, word.to_vec(), page));
        Ok(())
    }

    fn delete_pages(&mut self, segment: u32) -> Result<()> {
        self.pages.retain(|(of, ..)| *of != segment);
        Ok(())
    }

    fn page_of(&mut self, segment: u32, word: &[u8]) -> Result<u32> {
        let pages = self.pages.iter().filter(|(of, ..)| *of == segment);
        let page = pages.take_while(|(_, first, _)| first.as_slice() <= word);
        Ok(page.last().map_or(0, |(.., page)| (page >> 1) as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use format::Segment;
    use segment::{Entry, Reader};
    use std::collections::BTreeMap;

    type Expected = BTreeMap<(Vec<u8>, i64), Vec<u32>>;

    fn all(store: &mut Memory) -> Expected {
        let mut found = Expected::new();
        index::entries(store, Detail::Full, |entry: &Entry| {
            let (mut at, mut position, mut places) = (0, 0, Vec::new());
            while at < entry.places.len() {
                position += get(&entry.places, &mut at).expect("sound") as u32 - 2;
                places.push(position);
            }
            found.insert((entry.word.clone(), entry.rowid), places);
        })
        .expect("sound");
        found
    }

    /// Rows come and go in many small steps, on pages of a small size: after each step the index
    /// has exactly their words.
    #[test]
    fn an_index_has_the_words_of_its_rows() {
        let config = Config {
            page_size: 64,
            ..Config::default()
        };
        let mut store = Memory::default();
        let empty = Structure::default().write();
        store.set_block(STRUCTURE, &empty).expect("stored");
        let mut expected = Expected::new();
        let mut random = 1u32;
        let mut next = |most: u32| {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (random >> 16) % most
        };
        for step in 0..200 {
            let mut words = Words::default();
            for rowid in step..step + 3 {
                let rowid = i64::from(rowid % 50);
                let old: Vec<_> = expected.keys().filter(|k| k.1 == rowid).cloned().collect();
                for key in old {
                    words.add(&key.0, rowid, None);
                    expected.remove(&key);
                }
                for position in 0..next(40) {
                    let word = format!("0w{}", "x".repeat(next(9) as usize));
                    words.add(word.as_bytes(), rowid, Some((0, position)));
                    let places = expected.entry((word.into_bytes(), rowid)).or_default();
                    places.push(position);
                }
                if rowid == 49 {
                    break;
                }
            }
            index::add(&mut store, &config, words, (0, 0)).expect("added");
            assert_eq!(all(&mut store), expected, "step {step}");
        }
        index::optimize(&mut store, &config).expect("optimized");
        assert_eq!(all(&mut store), expected);
        let data = store.block(STRUCTURE).expect("read").expect("there");
        assert_eq!(Structure::read(&data).expect("sound").segments(), 1);
    }

    /// A word with many rows, whose list has an index of its pages.
    #[test]
    fn long_lists_go_over_many_pages() {
        let mut words = Words::default();
        for rowid in 1..5000 {
            words.add(b"0a", rowid * 3, Some((0, 1)));
        }
        words.add(b"0b", 1, Some((0, 2)));
        let mut store = Memory::default();
        let last = words.write(&mut store, 7, 200).expect("written");
        assert!(store.pages[0].2 & 1 == 1 && store.pages.len() == 2);
        let segment = Segment {
            id: 7,
            first: 1,
            last,
            ..Segment::default()
        };
        let mut reader = Reader::new(segment, Detail::Full);
        let mut count = 0;
        while let Some(entry) = reader.next(&mut store).expect("sound") {
            count += 1;
            assert!(entry.word == b"0b" || entry.rowid == count * 3);
            reader.take();
        }
        assert_eq!(count, 5000);
    }
}
