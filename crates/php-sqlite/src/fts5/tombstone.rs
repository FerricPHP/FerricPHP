// Derived from SQLite 3.45.1 ext/fts5/fts5_index.c, which is in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The rows that are gone from a table with `contentless_delete=1`. Nobody knows their words any
//! more, so each segment with words of a row has the rowid in a hash table on pages of its own.

use super::format::{leaf_id, Segment};
use super::{Result, Store};
use std::collections::HashMap;

/// The slots of the first page of a hash table. (`MINSLOT`)
const LEAST_SLOTS: usize = 32;
const HEADER: usize = 8;

/// The id of a page of the hash table of a segment. (`FTS5_TOMBSTONE_ROWID`)
fn page_id(segment: u32, page: u32) -> i64 {
    leaf_id(segment + (1 << 16), page)
}

/// The first and the last id that a page of a segment's hash table can have.
pub(super) fn page_ids(segment: u32) -> (i64, i64) {
    (page_id(segment, 0), page_id(segment + 1, 0) - 1)
}

/// A page of a hash table: the size of its slots, whether rowid 0 is gone, how many slots are
/// taken, and the slots.
struct Page(Vec<u8>);

/// Why a rowid can't be added to a page.
#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Full,
    TooSmall,
}

impl Page {
    fn new(size: usize, slots: usize) -> Self {
        let mut data = vec![0; HEADER + slots * size];
        data[0] = size as u8;
        Self(data)
    }

    fn size(&self) -> usize {
        if self.0.first() == Some(&4) {
            4
        } else {
            8
        }
    }

    fn slots(&self) -> usize {
        if self.0.len() > 16 {
            (self.0.len() - HEADER) / self.size()
        } else {
            1
        }
    }

    fn slot(&self, number: usize) -> u64 {
        let at = HEADER + number * self.size();
        let bytes = self.0.get(at..at + self.size()).unwrap_or_default();
        bytes.iter().fold(0, |n, byte| n << 8 | u64::from(*byte))
    }

    fn taken(&self) -> usize {
        let count = self.0.get(4..8).unwrap_or_default();
        count.iter().fold(0, |n, byte| n << 8 | usize::from(*byte))
    }

    /// Where the search for `rowid` begins.
    fn first(&self, rowid: u64, pages: u32) -> usize {
        (rowid / u64::from(pages.max(1)) % self.slots() as u64) as usize
    }

    /// `fts5IndexTombstoneQuery()`
    fn has(&self, rowid: u64, pages: u32) -> bool {
        if rowid == 0 {
            return self.0.get(1).is_some_and(|flag| *flag != 0);
        }
        let slots = self.slots();
        let first = self.first(rowid, pages);
        let all = (first..first + slots).map(|slot| self.slot(slot % slots));
        all.take_while(|slot| *slot != 0).any(|slot| slot == rowid)
    }

    /// `fts5IndexTombstoneAddToPage()`
    fn add(&mut self, rowid: u64, pages: u32, is_forced: bool) -> std::result::Result<(), Refusal> {
        if self.size() == 4 && rowid > u64::from(u32::MAX) {
            return Err(Refusal::TooSmall);
        }
        if rowid == 0 {
            self.0[1] = 1;
            return Ok(());
        }
        let (slots, taken) = (self.slots(), self.taken());
        if !is_forced && taken >= slots / 2 {
            return Err(Refusal::Full);
        }
        self.0[4..8].copy_from_slice(&(taken as u32 + 1).to_be_bytes());
        let first = self.first(rowid, pages);
        let free = (first..first + slots).find(|slot| self.slot(slot % slots) == 0);
        if let Some(slot) = free {
            let (size, bytes) = (self.size(), rowid.to_be_bytes());
            let at = HEADER + slot % slots * size;
            self.0[at..at + size].copy_from_slice(&bytes[8 - size..]);
        }
        Ok(())
    }
}

/// The pages that were read by now, by segment and number.
#[derive(Default)]
pub(super) struct Tombstones(HashMap<(u32, u32), Option<Page>>);

impl Tombstones {
    /// Whether the words that a segment has of a row don't count. (`fts5MultiIterIsDeleted()`)
    pub fn has(&mut self, store: &mut dyn Store, segment: &Segment, rowid: i64) -> Result<bool> {
        if segment.tombstone_pages == 0 {
            return Ok(false);
        }
        let number = (rowid as u64 % u64::from(segment.tombstone_pages)) as u32;
        let key = (segment.id, number);
        if !self.0.contains_key(&key) {
            let page = store.block(page_id(segment.id, number))?.map(Page);
            self.0.insert(key, page);
        }
        let page = self.0.get(&key).and_then(Option::as_ref);
        Ok(page.is_some_and(|page| page.has(rowid as u64, segment.tombstone_pages)))
    }
}

/// Adds a rowid to the hash table of a segment. Returns the page where it was added, or None if
/// there is a new hash table. (`fts5IndexTombstoneAdd()`)
pub(super) fn add(
    store: &mut dyn Store,
    page_size: usize,
    segment: &mut Segment,
    rowid: i64,
) -> Result<Option<i64>> {
    let (rowid, pages) = (rowid as u64, segment.tombstone_pages);
    let mut size = 4;
    let mut known = None;
    if pages > 0 {
        let number = (rowid % u64::from(pages)) as u32;
        let id = page_id(segment.id, number);
        let Some(data) = store.block(id)? else {
            return super::damaged();
        };
        let mut page = Page(data);
        if page.add(rowid, pages, false).is_ok() {
            store.set_block(id, &page.0)?;
            return Ok(Some(id));
        }
        size = page.size();
        known = Some(page);
    }
    if rowid > u64::from(u32::MAX) {
        size = 8;
    }
    let mut all = rebuild(store, page_size, segment, known.as_ref(), size)?;
    let count = all.len() as u32;
    let at = (rowid % u64::from(count)) as usize;
    // (It is forced, and the slots have the size.)
    let _ = all[at].add(rowid, count, true);
    for (number, page) in all.iter().enumerate() {
        store.set_block(page_id(segment.id, number as u32), &page.0)?;
    }
    segment.tombstone_pages = count;
    Ok(None)
}

/// A larger hash table with what the one of the segment has. (`fts5IndexTombstoneRebuild()`)
fn rebuild(
    store: &mut dyn Store,
    page_size: usize,
    segment: &Segment,
    known: Option<&Page>,
    size: usize,
) -> Result<Vec<Page>> {
    let most_slots = (page_size.saturating_sub(HEADER) / size).max(LEAST_SLOTS);
    let (mut count, mut slots) = match (segment.tombstone_pages, known) {
        (0, _) => (1, LEAST_SLOTS),
        (1, Some(page)) => (1, (page.taken() * 4).max(LEAST_SLOTS)),
        _ => (0, 0),
    };
    if count == 0 || slots > most_slots {
        (count, slots) = (segment.tombstone_pages as usize * 2 + 1, most_slots);
    }
    loop {
        let mut all: Vec<Page> = (0..count).map(|_| Page::new(size, slots)).collect();
        if rehash(store, segment, &mut all)? {
            return Ok(all);
        }
        (count, slots) = (count * 2 + 1, most_slots);
    }
}

/// Puts what the hash table of a segment has into `to`. Returns false if there is no room.
/// (`fts5IndexTombstoneRehash()`)
fn rehash(store: &mut dyn Store, segment: &Segment, to: &mut [Page]) -> Result<bool> {
    let count = to.len() as u32;
    for number in 0..segment.tombstone_pages {
        let Some(page) = store.block(page_id(segment.id, number))?.map(Page) else {
            continue;
        };
        for slot in 0..page.slots() {
            let rowid = page.slot(slot);
            if rowid == 0 {
                continue;
            }
            let at = (rowid % u64::from(count)) as usize;
            if to[at].add(rowid, count, false).is_err() {
                return Ok(false);
            }
        }
        if number == 0 {
            to[0].0[1] = page.0.get(1).copied().unwrap_or(0);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::Memory;
    use super::{add, Segment, Tombstones};

    #[test]
    fn rows_that_are_gone_are_known() {
        let mut store = Memory::default();
        let mut segment = Segment {
            id: 3,
            first: 1,
            last: 1,
            ..Segment::default()
        };
        let gone = |i: i64| i * i * 7 - 21;
        for i in 0..2000 {
            add(&mut store, 64, &mut segment, gone(i)).expect("added");
        }
        add(&mut store, 64, &mut segment, i64::MAX).expect("added");
        assert!(segment.tombstone_pages > 1);
        let mut known = Tombstones::default();
        let mut has = |rowid| known.has(&mut store, &segment, rowid).expect("read");
        assert!((0..2000).all(|i| has(gone(i))));
        assert!(has(i64::MAX) && !has(1) && !has(8));
    }
}
