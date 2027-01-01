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

use super::format::{Level, Segment, Structure, STRUCTURE};
use super::segment::{Reader, Words, Writer};
use super::{damaged, Result, Store};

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
}

impl Default for Config {
    fn default() -> Self {
        Self {
            page_size: 4050,
            hash_size: 1024 * 1024,
            automerge: 4,
            usermerge: 4,
            crisismerge: 16,
        }
    }
}

fn read(store: &mut dyn Store) -> Result<Structure> {
    match store.block(STRUCTURE)? {
        Some(data) => Structure::read(&data),
        None => damaged(),
    }
}

/// Adds the segment of `words`. (`fts5FlushOneHash()`)
pub(crate) fn add(store: &mut dyn Store, config: &Config, words: Words) -> Result<()> {
    if words.is_empty() {
        return Ok(());
    }
    let mut all = read(store)?;
    let id = all.free_id()?;
    let last = words.write(store, id, config.page_size)?;
    if all.levels.is_empty() {
        all.levels.push(Level::default());
    }
    all.levels[0].segments.push(Segment { id, first: 1, last });
    all.promote(0);
    if config.automerge > 0 {
        let before = all.written;
        all.written += u64::from(last);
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
        let Some(level) = best else {
            return Ok(());
        };
        merge_level(store, config, all, level)?;
        all.promote(level + 1);
    }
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
        let made = Segment {
            id,
            first: 1,
            last: 0,
        };
        let count = all.levels[level].segments.len();
        (count, Writer::new(id, config.page_size), made)
    };
    let is_oldest = all.levels[level + 1].segments.is_empty() && all.levels.len() == level + 2;
    let old: Vec<Segment> = all.levels[level].segments.drain(..count).collect();
    all.levels[level].merging = 0;
    // The newest one first.
    let mut readers: Vec<Reader> = old.iter().rev().map(|s| Reader::new(*s)).collect();
    let mut word: Option<Vec<u8>> = None;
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
        if entry.places.is_empty() && (is_oldest || !entry.is_deleted) {
            continue;
        }
        if word.as_ref() != Some(&next) {
            writer.word(store, &next)?;
            word = Some(next);
        }
        let size = 2 * entry.places.len() as u64 + u64::from(entry.is_deleted);
        writer.row(store, rowid, size)?;
        writer.places(store, &entry.places)?;
    }
    made.last = writer.finish(store)?;
    for segment in &old {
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
    }
    store.set_block(STRUCTURE, &all.write())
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
    mut each: impl FnMut(&super::segment::Entry),
) -> Result<()> {
    let all = read(store)?;
    // The newest one first.
    let segments = all.levels.iter().flat_map(|l| l.segments.iter().rev());
    let mut readers: Vec<Reader> = segments.map(|s| Reader::new(*s)).collect();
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
        let Some((newest, word, rowid)) = first else {
            return Ok(());
        };
        for reader in &mut readers[newest + 1..] {
            if reader
                .next(store)?
                .is_some_and(|e| e.word == word && e.rowid == rowid)
            {
                reader.take();
            }
        }
        if let Some(entry) = readers[newest].take().filter(|e| !e.places.is_empty()) {
            each(&entry);
        }
    }
}
