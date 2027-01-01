// Derived from SQLite 3.45.1 ext/fts5/fts5_index.c, which is in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! What a write does to the index: each time the words of the new rows become a segment, and when
//! there are many segments, those of one level become one of the next.
//!
//! `SQLite` merges in pieces, a few pages with each write. Here a merge that begins goes to its
//! end, also one that `SQLite` has begun.

use super::expr::{Gathered, Places, Term};
use super::format::{get, Level, Segment, Structure, STRUCTURE};
use super::segment::{self, Entry, Reader, Words, Writer};
use super::tombstone::{self, Tombstones};
use super::{damaged, Result, Store};
use crate::fts::definition::Detail;

/// The pages between two looks at what can be merged. (`FTS5_WORK_UNIT`)
const WORK_UNIT: u64 = 64;

/// The settings in `v_config`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Config {
    pub page_size: usize,
    pub hash_size: usize,
    pub automerge: usize,
    pub usermerge: usize,
    pub crisismerge: usize,
    /// Of how many of 100 rows that are gone a level is merged. 0 for never.
    pub deletemerge: u64,
    /// What the index has of a word. (It is no setting, but all that write need it.)
    pub detail: Detail,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            page_size: 4050,
            hash_size: 1024 * 1024,
            automerge: 4,
            usermerge: 4,
            crisismerge: 16,
            deletemerge: 10,
            detail: Detail::Full,
        }
    }
}

fn read(store: &mut dyn Store) -> Result<Structure> {
    match store.block(STRUCTURE)? {
        Some(data) => Structure::read(&data),
        None => damaged(),
    }
}

/// Adds the segment of `words`. In a table with `contentless_delete=1` they are those of so many
/// `rows`, and so many rows have gone. (`fts5FlushOneHash()`)
pub(crate) fn add(
    store: &mut dyn Store,
    config: &Config,
    words: Words,
    (rows, deletes): (u64, u64),
) -> Result<()> {
    if words.is_empty() && deletes == 0 {
        return Ok(());
    }
    let mut all = read(store)?;
    let mut last = 0;
    if !words.is_empty() {
        let id = all.free_id()?;
        last = words.write(store, id, config.page_size)?;
        if all.levels.is_empty() {
            all.levels.push(Level::default());
        }
        let mut made = Segment {
            id,
            first: 1,
            last,
            ..Segment::default()
        };
        if all.next_origin > 0 {
            (made.first_origin, made.last_origin) = (all.next_origin, all.next_origin);
            made.entries = rows;
            all.next_origin += 1;
        }
        all.levels[0].segments.push(made);
        all.promote(0);
    }
    if config.automerge > 0 {
        let before = all.written;
        all.written += u64::from(last) + deletes;
        if all.written / WORK_UNIT > before / WORK_UNIT {
            merge_best(store, config, &mut all, config.automerge)?;
        }
    }
    let mut level = 0;
    while all
        .levels
        .get(level)
        .is_some_and(|l| l.segments.len() >= config.crisismerge)
    {
        merge_level(store, config, &mut all, level)?;
        all.promote(level + 1);
        level += 1;
    }
    store.set_block(STRUCTURE, &all.write())
}

/// Merges levels as long as one has `least` segments, or a merge that was begun.
/// (`fts5IndexMerge()`)
fn merge_best(
    store: &mut dyn Store,
    config: &Config,
    all: &mut Structure,
    least: usize,
) -> Result<()> {
    loop {
        let begun = all.levels.iter().position(|level| level.merging > 0);
        let best = begun.or_else(|| {
            let count = |i: &usize| all.levels[*i].segments.len();
            // (Of those with the same number it is the first one.)
            let best = (0..all.levels.len()).rev().max_by_key(count)?;
            (count(&best) >= least.max(2)).then_some(best)
        });
        let best = best.or_else(|| with_tombstones(config, all));
        let Some(level) = best else {
            return Ok(());
        };
        merge_level(store, config, all, level)?;
        all.promote(level + 1);
    }
}

/// The level of which the most rows are gone, if they are so many that it has to be merged.
/// (`fts5IndexFindDeleteMerge()`)
fn with_tombstones(config: &Config, all: &Structure) -> Option<usize> {
    if all.next_origin == 0 || config.deletemerge == 0 {
        return None;
    }
    let (mut found, mut most) = (None, 0);
    for (i, level) in all.levels.iter().enumerate() {
        let entries: u64 = level.segments.iter().map(|s| s.entries).sum();
        let gone: u64 = level.segments.iter().map(|s| s.tombstones).sum();
        let percent = (gone * 100).checked_div(entries).unwrap_or(0);
        if percent >= config.deletemerge && percent > most {
            (found, most) = (Some(i), percent);
        }
    }
    found
}

/// Makes one segment of those of a level. (`fts5IndexMergeLevel()`)
fn merge_level(
    store: &mut dyn Store,
    config: &Config,
    all: &mut Structure,
    level: usize,
) -> Result<()> {
    if level + 1 == all.levels.len() {
        all.levels.push(Level::default());
    }
    let merging = all.levels[level].merging;
    let (count, mut writer, mut made) = if merging > 0 {
        let Some(made) = all.levels[level + 1].segments.pop() else {
            return damaged();
        };
        let writer = Writer::after(made.id, config.page_size, made.last);
        (merging, writer, made)
    } else {
        let id = all.free_id()?;
        let old = &all.levels[level].segments;
        let made = Segment {
            id,
            first: 1,
            last: 0,
            first_origin: old.first().map_or(0, |s| s.first_origin),
            last_origin: old.last().map_or(0, |s| s.last_origin),
            ..Segment::default()
        };
        let count = old.len();
        (count, Writer::new(id, config.page_size), made)
    };
    let is_oldest = all.levels[level + 1].segments.is_empty() && all.levels.len() == level + 2;
    let old: Vec<Segment> = all.levels[level].segments.drain(..count).collect();
    all.levels[level].merging = 0;
    // The newest one first.
    let mut readers: Vec<Reader> = old
        .iter()
        .rev()
        .map(|s| Reader::new(*s, config.detail))
        .collect();
    let mut word: Option<Vec<u8>> = None;
    let mut gone = Tombstones::default();
    loop {
        let mut first: Option<(usize, Vec<u8>, i64)> = None;
        for (i, reader) in readers.iter_mut().enumerate() {
            let Some(next) = reader.next(store)? else {
                continue;
            };
            let is_before = first.as_ref().is_none_or(|(_, word, rowid)| {
                (next.word.as_slice(), next.rowid) < (word.as_slice(), *rowid)
            });
            if is_before {
                first = Some((i, next.word.clone(), next.rowid));
            }
        }
        let Some((newest, next, rowid)) = first else {
            break;
        };
        // What older segments say of the same row doesn't count any more.
        for reader in &mut readers[newest + 1..] {
            while reader
                .next(store)?
                .is_some_and(|e| e.word == next && e.rowid == rowid)
            {
                reader.take();
            }
        }
        let Some(entry) = readers[newest].take() else {
            break;
        };
        // (The newest one is the last of `old`.)
        if gone.has(store, &old[old.len() - 1 - newest], rowid)? {
            continue;
        }
        if entry.places.is_empty() && (is_oldest || !entry.is_deleted) {
            continue;
        }
        if word.as_ref() != Some(&next) {
            writer.word(store, &next)?;
            word = Some(next);
        }
        writer.entry(store, &entry, config.detail)?;
    }
    made.last = writer.finish(store)?;
    for segment in &old {
        made.entries += segment.entries.saturating_sub(segment.tombstones);
        remove(store, segment)?;
    }
    if made.last > 0 {
        all.levels[level + 1].segments.push(made);
    }
    Ok(())
}

/// `fts5DataRemoveSegment()`
fn remove(store: &mut dyn Store, segment: &Segment) -> Result<()> {
    let of = |segment| super::format::leaf_id(segment, 0);
    store.delete_blocks(of(segment.id), of(segment.id + 1) - 1)?;
    if segment.tombstone_pages > 0 {
        let (first, last) = tombstone::page_ids(segment.id);
        store.delete_blocks(first, last)?;
    }
    store.delete_pages(segment.id)
}

/// Makes one segment of all. (`sqlite3Fts5IndexOptimize()`)
pub(crate) fn optimize(store: &mut dyn Store, config: &Config) -> Result<()> {
    let mut all = read(store)?;
    // First what was begun.
    while let Some(level) = all.levels.iter().position(|level| level.merging > 0) {
        merge_level(store, config, &mut all, level)?;
    }
    if all.segments() > 1 {
        let levels = (all.levels.len() + 1).min(64);
        let mut segments = Vec::new();
        for level in all.levels.iter_mut().rev() {
            segments.append(&mut level.segments);
        }
        all.levels.resize_with(levels, Level::default);
        all.levels[levels - 1].segments = segments;
        merge_level(store, config, &mut all, levels - 1)?;
    } else {
        let is_left = |level: &Level| level.segments.iter().any(|s| s.tombstone_pages > 0);
        if let Some(level) = all.levels.iter().position(is_left) {
            merge_level(store, config, &mut all, level)?;
        }
    }
    store.set_block(STRUCTURE, &all.write())
}

/// The number of the write that the next segment is from. (`sqlite3Fts5IndexGetOrigin()`)
pub(crate) fn next_origin(store: &mut dyn Store) -> Result<u64> {
    Ok(read(store)?.next_origin)
}

/// Notes that a row of the write `origin` is gone, and says in how many segments its words are, and
/// which block `SQLite` writes last.
/// (`sqlite3Fts5IndexContentlessDelete()`)
pub(crate) fn delete(
    store: &mut dyn Store,
    config: &Config,
    origin: u64,
    rowid: i64,
) -> Result<(u64, Option<i64>)> {
    let mut all = read(store)?;
    let (mut count, mut last) = (0, None);
    let segments = all.levels.iter_mut().rev();
    for segment in segments.flat_map(|level| level.segments.iter_mut().rev()) {
        if (segment.first_origin..=segment.last_origin).contains(&origin) {
            if count == 0 {
                segment.tombstones += 1;
            }
            last = tombstone::add(store, config.page_size, segment, rowid)?.or(Some(STRUCTURE));
            count += 1;
        }
    }
    store.set_block(STRUCTURE, &all.write())?;
    Ok((count, last))
}

/// The command `merge`. (`sqlite3Fts5IndexMerge()`)
pub(crate) fn merge(store: &mut dyn Store, config: &Config, pages: i64) -> Result<()> {
    if pages < 0 {
        return optimize(store, config);
    }
    if pages == 0 {
        return Ok(());
    }
    let mut all = read(store)?;
    merge_best(store, config, &mut all, config.usermerge)?;
    store.set_block(STRUCTURE, &all.write())
}

/// All entries of the index, the same row of a word only once, for a check of it.
pub(crate) fn entries(
    store: &mut dyn Store,
    detail: Detail,
    mut each: impl FnMut(&Entry),
) -> Result<()> {
    let mut all = Entries::from(store, detail, b"")?;
    while let Some(entry) = all.next(store)? {
        each(&entry);
    }
    Ok(())
}

/// Reads all entries of the index in the order of the words and the rowids, the same row of a word
/// only once. (`FTS5INDEX_QUERY_SCAN`)
pub(crate) struct Entries {
    /// The newest one first.
    readers: Vec<(Segment, Reader)>,
    gone: Tombstones,
}

impl Entries {
    /// Begins with the first word that isn't before `word`, which has the number of its index in
    /// front.
    pub fn from(store: &mut dyn Store, detail: Detail, word: &[u8]) -> Result<Self> {
        let all = read(store)?;
        let mut readers = Vec::new();
        for segment in all.levels.iter().flat_map(|l| l.segments.iter().rev()) {
            let mut reader = Reader::new(*segment, detail);
            if !word.is_empty() {
                reader = Reader::inside(*segment, detail, store.page_of(segment.id, word)?);
                while reader
                    .next(store)?
                    .is_some_and(|e| e.word.as_slice() < word)
                {
                    reader.take();
                }
            }
            readers.push((*segment, reader));
        }
        Ok(Self {
            readers,
            gone: Tombstones::default(),
        })
    }

    pub fn next(&mut self, store: &mut dyn Store) -> Result<Option<Entry>> {
        loop {
            let mut first: Option<(usize, Vec<u8>, i64)> = None;
            for (i, (_, reader)) in self.readers.iter_mut().enumerate() {
                let Some(next) = reader.next(store)? else {
                    continue;
                };
                let is_before = first.as_ref().is_none_or(|(_, word, rowid)| {
                    (next.word.as_slice(), next.rowid) < (word.as_slice(), *rowid)
                });
                if is_before {
                    first = Some((i, next.word.clone(), next.rowid));
                }
            }
            let Some((newest, word, rowid)) = first else {
                return Ok(None);
            };
            for (_, reader) in &mut self.readers[newest + 1..] {
                let same = |e: &Entry| e.word == word && e.rowid == rowid;
                if reader.next(store)?.is_some_and(same) {
                    reader.take();
                }
            }
            let (segment, reader) = &mut self.readers[newest];
            let entry = reader.take().filter(|e| !e.places.is_empty());
            if let Some(entry) = entry {
                if !self.gone.has(store, segment, rowid)? {
                    return Ok(Some(entry));
                }
            }
        }
    }
}

/// Adds the places that the bytes `list` have to `to`. (`sqlite3Fts5PoslistNext64()`)
pub(crate) fn read_places(list: &[u8], to: &mut Places) -> Result<()> {
    let (mut at, mut place) = (0, 0i64);
    while at < list.len() {
        let mut number = get(list, &mut at)?;
        if number == 1 {
            place = (get(list, &mut at)? as i64) << 32;
            number = get(list, &mut at)?;
        }
        place += number as i64 - 2;
        to.push(place);
    }
    Ok(())
}

/// Adds the first place of each column that the bytes `list` name.
pub(crate) fn read_columns(list: &[u8], to: &mut Places) -> Result<()> {
    let (mut at, mut column) = (0, 0i64);
    while at < list.len() {
        column += get(list, &mut at)? as i64 - 2;
        to.push(column << 32);
    }
    Ok(())
}

/// The rows that have a word, which has the number of its index in front, and where it is in
/// them. (`sqlite3Fts5IndexQuery()`)
pub(crate) fn places(store: &mut dyn Store, detail: Detail, term: &Term) -> Result<Places> {
    let all = read(store)?;
    // The newest segment first: of a row only the first answer for a word counts.
    let segments = all.levels.iter().flat_map(|l| l.segments.iter().rev());
    let mut gathered = Gathered::new();
    let mut gone = Tombstones::default();
    for (age, segment) in segments.enumerate() {
        let page = store.page_of(segment.id, &term.word)?;
        let what = (&term.word[..], term.is_prefix);
        if segment.tombstone_pages > 0 {
            let mut found = Vec::new();
            let each = &mut |word: &[u8], rowid, _, list: &[u8]| {
                found.push((word.to_vec(), rowid, list.to_vec()));
                Ok(())
            };
            segment::find(store, (*segment, detail), page, what, each)?;
            for (word, rowid, list) in found {
                if !gone.has(store, segment, rowid)? {
                    let word = if term.is_prefix { &word[..] } else { &[] };
                    gathered.add(rowid, word, age, &list);
                }
            }
            continue;
        }
        segment::find(
            store,
            (*segment, detail),
            page,
            what,
            &mut |word, rowid, _, list| {
                let word = if term.is_prefix { word } else { &[] };
                gathered.add(rowid, word, age, list);
                Ok(())
            },
        )?;
    }
    match detail {
        Detail::Columns => gathered.places(read_columns),
        Detail::Full | Detail::None => gathered.places(read_places),
    }
}
