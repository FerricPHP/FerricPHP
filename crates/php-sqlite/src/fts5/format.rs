// Derived from SQLite 3.45.1 ext/fts5/fts5_index.c and fts5_varint.c, which are in the public
// domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The records of `v_data`: numbers in 1 to 9 bytes, the structure of the index,
//! and the ids of the pages.

use super::{damaged, Result};

/// The id of the record with the number of rows and of words.
pub(crate) const AVERAGES: i64 = 1;
/// The id of the record with the [`Structure`].
pub(crate) const STRUCTURE: i64 = 10;
/// `FTS5_MAX_SEGMENT`
pub(crate) const MOST_SEGMENTS: usize = 2000;

/// The id of a leaf page. (`FTS5_SEGMENT_ROWID`)
pub(crate) fn leaf_id(segment: u32, page: u32) -> i64 {
    (i64::from(segment) << 37) + i64::from(page)
}

/// The id of a page of the index of a long list of rows. (`FTS5_DLIDX_ROWID`)
pub(crate) fn list_index_id(segment: u32, height: usize, page: u32) -> i64 {
    leaf_id(segment, page) + (1 << 36) + ((height as i64) << 31)
}

pub(crate) fn put(to: &mut Vec<u8>, value: u64) {
    let mut bytes = [0; 9];
    let n = turso_core::storage::sqlite3_ondisk::write_varint(&mut bytes, value);
    to.extend_from_slice(&bytes[..n]);
}

/// The number at `at`, which moves behind it.
pub(crate) fn get(from: &[u8], at: &mut usize) -> Result<u64> {
    let mut value = 0u64;
    for i in 0..9 {
        let Some(&byte) = from.get(*at) else {
            return damaged();
        };
        *at += 1;
        if i == 8 {
            return Ok(value << 8 | u64::from(byte));
        }
        value = value << 7 | u64::from(byte & 0x7f);
        if byte < 0x80 {
            break;
        }
    }
    Ok(value)
}

pub(crate) fn get_u32(from: &[u8], at: &mut usize) -> Result<u32> {
    u32::try_from(get(from, at)?).or_else(|_| damaged())
}

/// What the structure of a table with `contentless_delete=1` has after its first four bytes.
/// (`FTS5_STRUCTURE_V2`)
const VERSION_2: [u8; 4] = [0xff, 0, 0, 1];

/// A b-tree of words: the pages `first` to `last`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Segment {
    pub id: u32,
    pub first: u32,
    pub last: u32,
    /// Which writes the words come from, in a table with `contentless_delete=1`: `v_docsize` has
    /// the number of the write of each row.
    pub first_origin: u64,
    pub last_origin: u64,
    /// How many pages the hash table of the rows that are gone has.
    pub tombstone_pages: u32,
    pub tombstones: u64,
    /// How many rows were written.
    pub entries: u64,
}

impl Segment {
    pub fn pages(&self) -> u32 {
        1 + self.last - self.first
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Level {
    /// How many of the segments are being merged. What was made of them by now is the last segment
    /// of the next level.
    pub merging: usize,
    /// The oldest one first.
    pub segments: Vec<Segment>,
}

/// The segments of an index: those of level 0 are the newest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Structure {
    pub cookie: u32,
    /// How many pages were written.
    pub written: u64,
    pub levels: Vec<Level>,
    /// The number of the next write, or 0 in a table without `contentless_delete=1`.
    pub next_origin: u64,
}

impl Structure {
    /// `fts5StructureDecode()`
    pub fn read(data: &[u8]) -> Result<Self> {
        let Some((cookie, rest)) = data.split_first_chunk::<4>() else {
            return damaged();
        };
        let has_origins = rest.starts_with(&VERSION_2);
        let at = &mut if has_origins { 8 } else { 4 };
        let (levels, mut segments) = (get(data, at)?, get(data, at)?);
        if levels > MOST_SEGMENTS as u64 || segments > MOST_SEGMENTS as u64 {
            return damaged();
        }
        let mut structure = Structure {
            cookie: u32::from_be_bytes(*cookie),
            written: get(data, at)?,
            levels: Vec::new(),
            next_origin: u64::from(has_origins),
        };
        for _ in 0..levels {
            let (merging, count) = (get(data, at)?, get(data, at)?);
            if merging > count || count > segments {
                return damaged();
            }
            segments -= count;
            let was_merging = structure.levels.last().is_some_and(|l| l.merging > 0);
            if was_merging && count == 0 {
                return damaged();
            }
            let mut level = Level {
                merging: merging as usize,
                segments: Vec::new(),
            };
            for _ in 0..count {
                let mut segment = Segment {
                    id: get_u32(data, at)?,
                    first: get_u32(data, at)?,
                    last: get_u32(data, at)?,
                    ..Segment::default()
                };
                if has_origins {
                    segment.first_origin = get(data, at)?;
                    segment.last_origin = get(data, at)?;
                    segment.tombstone_pages = get_u32(data, at)?;
                    segment.tombstones = get(data, at)?;
                    segment.entries = get(data, at)?;
                    let next = segment.last_origin.saturating_add(1);
                    structure.next_origin = structure.next_origin.max(next);
                }
                if segment.last < segment.first || segment.last > i32::MAX as u32 {
                    return damaged();
                }
                level.segments.push(segment);
            }
            structure.levels.push(level);
        }
        if segments != 0 || structure.levels.last().is_some_and(|l| l.merging > 0) {
            return damaged();
        }
        Ok(structure)
    }

    /// `fts5StructureWrite()`
    pub fn write(&self) -> Vec<u8> {
        let mut to = self.cookie.to_be_bytes().to_vec();
        if self.next_origin > 0 {
            to.extend(VERSION_2);
        }
        put(&mut to, self.levels.len() as u64);
        put(&mut to, self.segments() as u64);
        put(&mut to, self.written);
        for level in &self.levels {
            put(&mut to, level.merging as u64);
            put(&mut to, level.segments.len() as u64);
            for segment in &level.segments {
                for n in [segment.id, segment.first, segment.last] {
                    put(&mut to, u64::from(n));
                }
                if self.next_origin > 0 {
                    for n in [
                        segment.first_origin,
                        segment.last_origin,
                        u64::from(segment.tombstone_pages),
                        segment.tombstones,
                        segment.entries,
                    ] {
                        put(&mut to, n);
                    }
                }
            }
        }
        to
    }

    pub fn segments(&self) -> usize {
        self.levels.iter().map(|level| level.segments.len()).sum()
    }

    /// The smallest number that no segment has. (`fts5AllocateSegid()`)
    pub fn free_id(&self) -> Result<u32> {
        if self.segments() >= MOST_SEGMENTS {
            return Err("database or disk is full".to_string());
        }
        let all = self.levels.iter().flat_map(|level| &level.segments);
        let mut used = vec![false; MOST_SEGMENTS + 2];
        for segment in all {
            if let Some(used) = used.get_mut(segment.id as usize) {
                *used = true;
            }
        }
        let free = (1..).find(|&id: &usize| !used.get(id).copied().unwrap_or(false));
        Ok(free.unwrap_or(1) as u32)
    }

    /// Moves segments to newer levels when they are small. `level` has a new one.
    /// (`fts5StructurePromote()`)
    pub fn promote(&mut self, level: usize) {
        let Some(new) = self.levels[level].segments.last() else {
            return;
        };
        let size = new.pages();
        let newer = (0..level)
            .rev()
            .find(|&i| !self.levels[i].segments.is_empty());
        let larger = newer.and_then(|i| {
            let largest = self.levels[i].segments.iter().map(Segment::pages).max()?;
            (largest >= size).then_some((i, largest))
        });
        let (to, most) = larger.unwrap_or((level, size));
        if self.levels[to].merging > 0 {
            return;
        }
        for from in to + 1..self.levels.len() {
            if self.levels[from].merging > 0 {
                return;
            }
            while let Some(segment) = self.levels[from].segments.pop() {
                if segment.pages() > most {
                    self.levels[from].segments.push(segment);
                    return;
                }
                self.levels[to].segments.insert(0, segment);
            }
        }
    }
}
