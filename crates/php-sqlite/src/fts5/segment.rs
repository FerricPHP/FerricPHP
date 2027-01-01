// Derived from SQLite 3.45.1 ext/fts5/fts5_index.c and fts5_hash.c, which are in the public
// domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! A segment: the words in their order, each with its rows, and of each row where the word is in
//! it. They are on pages of a size that the table chooses, one after the other.

use super::format::{get, leaf_id, list_index_id, put, Segment};
use super::{damaged, Result, Store};
use crate::fts::definition::Detail;
use std::collections::{BTreeMap, VecDeque};

/// What is bytes of a page that isn't the words: where the first row is, and where the list of
/// the words' places begins.
const HEADER: usize = 4;
/// So many pages without a word have an index. (`FTS5_MIN_DLIDX_SIZE`)
const MIN_PAGES_OF_INDEX: usize = 4;
/// The bytes that an entry takes in C's memory besides its word: when they are too many, they are
/// written.
const SIZE_OF_ENTRY: usize = 48;

/// The rows of a word that aren't written yet. (`Fts5HashEntry`)
#[derive(Debug, Default)]
struct Rows {
    /// As on a page, but for the size of the last list.
    data: Vec<u8>,
    /// Where the last row's list begins.
    list: usize,
    rowid: i64,
    is_deleted: bool,
    /// Whether the word is in the row now, if the index says no more than that.
    is_there: bool,
    column: Option<u32>,
    position: u32,
}

impl Rows {
    /// Puts the size of the last list in front of it. (`fts5HashAddPoslistSize()`)
    fn end_list(&mut self, detail: Detail) {
        if detail == Detail::None {
            if self.is_deleted {
                self.data.push(0);
                if self.is_there {
                    self.data.push(0);
                }
            }
            (self.is_deleted, self.is_there) = (false, false);
            return;
        }
        let size = self.data.len() - self.list;
        let mut number = Vec::with_capacity(4);
        put(&mut number, 2 * size as u64 + u64::from(self.is_deleted));
        self.data.splice(self.list..self.list, number);
        self.is_deleted = false;
    }
}

/// The words of the rows that come or go, which make the next segment. (`Fts5Hash`)
#[derive(Debug, Default)]
pub(crate) struct Words {
    all: BTreeMap<Vec<u8>, Rows>,
    detail: Detail,
    /// (As `C` counts them.)
    pub bytes: usize,
}

impl Words {
    pub fn new(detail: Detail) -> Self {
        Self {
            detail,
            ..Self::default()
        }
    }

    /// Takes the words out.
    pub fn take(&mut self) -> Self {
        let detail = self.detail;
        std::mem::replace(self, Self::new(detail))
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Adds a word, which has the number of its index in front of it, at a `place` (column and
    /// position) of a row, or notes that it isn't in the row any more. The rows come in their
    /// order, and of one row first what goes. (`sqlite3Fts5HashWrite()`)
    pub fn add(&mut self, word: &[u8], rowid: i64, place: Option<(u32, u32)>) {
        let detail = self.detail;
        let first_column = (detail == Detail::Full).then_some(0);
        let Some(rows) = self.all.get_mut(word) else {
            let mut rows = Rows {
                rowid,
                column: first_column,
                ..Rows::default()
            };
            put(&mut rows.data, rowid as u64);
            rows.list = rows.data.len();
            self.bytes += SIZE_OF_ENTRY + word.len() + 1;
            self.bytes += Self::put_place(&mut rows, place, detail) + rows.list;
            self.all.insert(word.to_vec(), rows);
            return;
        };
        let before = rows.data.len();
        if rows.rowid != rowid {
            rows.end_list(detail);
            put(
                &mut rows.data,
                (rowid as u64).wrapping_sub(rows.rowid as u64),
            );
            (rows.rowid, rows.column, rows.position) = (rowid, first_column, 0);
            rows.list = rows.data.len();
            self.bytes += 1;
        }
        Self::put_place(rows, place, detail);
        self.bytes += rows.data.len() - before;
    }

    fn put_place(rows: &mut Rows, place: Option<(u32, u32)>, detail: Detail) -> usize {
        let Some((column, position)) = place else {
            rows.is_deleted = true;
            return 0;
        };
        let before = rows.data.len();
        let is_new = rows.column != Some(column);
        rows.column = Some(column);
        if detail == Detail::None {
            rows.is_there = true;
            return 0;
        }
        if detail == Detail::Columns {
            if is_new {
                put(&mut rows.data, u64::from(column - rows.position) + 2);
                rows.position = column;
            }
            return rows.data.len() - before;
        }
        if is_new {
            rows.data.push(1);
            put(&mut rows.data, u64::from(column));
            rows.position = 0;
        }
        put(&mut rows.data, u64::from(position - rows.position) + 2);
        rows.position = position;
        rows.data.len() - before
    }

    /// Writes them as the segment `id`, and says how many pages it has. (`fts5FlushOneHash()`)
    pub fn write(self, store: &mut dyn Store, id: u32, page_size: usize) -> Result<u32> {
        let mut writer = Writer::new(id, page_size);
        for (word, mut rows) in self.all {
            rows.end_list(self.detail);
            writer.word(store, &word)?;
            let data = &rows.data;
            if page_size > writer.used() + data.len() {
                writer.page.extend_from_slice(data);
                continue;
            }
            let (mut at, mut rowid) = (0, 0i64);
            while at < data.len() {
                let more = get(data, &mut at)? as i64;
                let before = rowid;
                rowid = rowid.wrapping_add(more);
                if writer.has_no_row {
                    writer.first_row(store, rowid)?;
                    put(&mut writer.page, rowid as u64);
                } else {
                    put(&mut writer.page, (rowid as u64).wrapping_sub(before as u64));
                }
                if self.detail == Detail::None {
                    let zeros = data[at..].iter().take(2).take_while(|b| **b == 0).count();
                    writer.page.extend_from_slice(&data[at..at + zeros]);
                    at += zeros;
                    if writer.used() >= page_size {
                        writer.end_page(store)?;
                    }
                    continue;
                }
                let start = at;
                let size = get(data, &mut at)? as usize / 2;
                let list = &data[start..at + size];
                at += size;
                if writer.used() + list.len() <= page_size {
                    writer.page.extend_from_slice(list);
                    continue;
                }
                let mut from = 0;
                while from < list.len() {
                    let room = page_size.saturating_sub(writer.used());
                    let n = if list.len() - from <= room {
                        list.len() - from
                    } else {
                        whole_numbers(&list[from..], room)
                    };
                    writer.page.extend_from_slice(&list[from..from + n]);
                    from += n;
                    if writer.used() >= page_size {
                        writer.end_page(store)?;
                    }
                }
            }
        }
        writer.finish(store)
    }
}

/// How many of the first `most` bytes are whole numbers, but one number at least.
/// (`fts5PoslistPrefix()`)
fn whole_numbers(list: &[u8], most: usize) -> usize {
    let end_of_one = |from: usize| {
        let end = list[from..].iter().position(|b| *b < 0x80);
        from + end.map_or(list.len() - from, |n| n + 1)
    };
    let mut end = end_of_one(0);
    while end < list.len() {
        let next = end_of_one(end);
        if next > most {
            break;
        }
        end = next;
    }
    end
}

/// A page of the index of a long list that is being made. (`Fts5DlidxWriter`)
#[derive(Debug, Default)]
struct ListIndex {
    page: u32,
    before: Option<i64>,
    data: Vec<u8>,
}

/// Writes a segment. (`Fts5SegWriter`)
pub(crate) struct Writer {
    id: u32,
    page_size: usize,
    number: u32,
    page: Vec<u8>,
    /// Where the words of the page are, each from the one before.
    words: Vec<u8>,
    /// Where the last one is.
    last_word: usize,
    /// The word that came last.
    word: Vec<u8>,
    has_no_word: bool,
    has_no_row: bool,
    /// Whether the next row is the first one of its word.
    begins_list: bool,
    rowid: i64,
    /// The page that `v_idx` gets next, and what its words begin with.
    noted: Option<u32>,
    noted_word: Vec<u8>,
    /// How many pages without a word came after it.
    empty: usize,
    list_index: Vec<ListIndex>,
    pub pages_written: u32,
}

impl Writer {
    pub fn new(id: u32, page_size: usize) -> Self {
        Self {
            id,
            page_size,
            number: 1,
            page: vec![0; HEADER],
            words: Vec::new(),
            last_word: 0,
            word: Vec::new(),
            has_no_word: true,
            has_no_row: true,
            begins_list: false,
            rowid: 0,
            noted: Some(1),
            noted_word: Vec::new(),
            empty: 0,
            list_index: vec![ListIndex::default()],
            pages_written: 0,
        }
    }

    /// Goes on with a segment whose last page is `last`.
    pub fn after(id: u32, page_size: usize, last: u32) -> Self {
        Self {
            number: last + 1,
            noted: None,
            ..Self::new(id, page_size)
        }
    }

    fn used(&self) -> usize {
        self.page.len() + self.words.len()
    }

    /// `fts5WriteAppendTerm()`
    pub fn word(&mut self, store: &mut dyn Store, word: &[u8]) -> Result<()> {
        if self.used() + word.len() + 2 >= self.page_size && self.page.len() > HEADER {
            self.end_page(store)?;
        }
        let same = self.word.iter().zip(word).take_while(|(a, b)| a == b);
        let same = same.count();
        put(&mut self.words, (self.page.len() - self.last_word) as u64);
        self.last_word = self.page.len();
        let mut from = 0;
        if self.has_no_word {
            if self.number != 1 {
                let n = if self.word.is_empty() {
                    word.len()
                } else {
                    (same + 1).min(word.len())
                };
                self.note_page(store)?;
                self.noted_word = word[..n].to_vec();
                self.noted = Some(self.number);
            }
        } else {
            from = same;
            put(&mut self.page, same as u64);
        }
        put(&mut self.page, (word.len() - from) as u64);
        self.page.extend_from_slice(&word[from..]);
        self.word.clear();
        self.word.extend_from_slice(word);
        (self.has_no_word, self.has_no_row) = (false, false);
        self.begins_list = true;
        self.list_index[0].page = self.number;
        Ok(())
    }

    /// Notes the first row of a page, which doesn't begin with a word.
    fn first_row(&mut self, store: &mut dyn Store, rowid: i64) -> Result<()> {
        let at = (self.page.len() as u16).to_be_bytes();
        self.page[..2].copy_from_slice(&at);
        self.has_no_row = false;
        self.add_to_list_index(store, rowid)
    }

    /// `fts5WriteAppendRowid()`, and the places of an entry.
    pub fn entry(&mut self, store: &mut dyn Store, entry: &Entry, detail: Detail) -> Result<()> {
        self.row(store, entry.rowid)?;
        if detail == Detail::None {
            if entry.is_deleted {
                self.page.push(0);
                if !entry.places.is_empty() {
                    self.page.push(0);
                }
            }
            return Ok(());
        }
        let size = 2 * entry.places.len() as u64 + u64::from(entry.is_deleted);
        put(&mut self.page, size);
        self.places(store, &entry.places)
    }

    fn row(&mut self, store: &mut dyn Store, rowid: i64) -> Result<()> {
        if self.used() >= self.page_size {
            self.end_page(store)?;
        }
        let is_first = self.has_no_row;
        if is_first {
            self.first_row(store, rowid)?;
        }
        let number = if is_first || self.begins_list {
            rowid as u64
        } else {
            (rowid as u64).wrapping_sub(self.rowid as u64)
        };
        put(&mut self.page, number);
        self.rowid = rowid;
        self.begins_list = false;
        Ok(())
    }

    /// `fts5WriteAppendPoslistData()`
    fn places(&mut self, store: &mut dyn Store, mut list: &[u8]) -> Result<()> {
        while self.used() + list.len() >= self.page_size {
            let need = self.page_size.saturating_sub(self.used());
            let mut n = 0;
            while n < need {
                n += whole_numbers(&list[n..], 0);
            }
            self.page.extend_from_slice(&list[..n]);
            list = &list[n..];
            self.end_page(store)?;
        }
        self.page.extend_from_slice(list);
        Ok(())
    }

    /// `fts5WriteFlushLeaf()`
    fn end_page(&mut self, store: &mut dyn Store) -> Result<()> {
        let end = (self.page.len() as u16).to_be_bytes();
        self.page[2..4].copy_from_slice(&end);
        if self.has_no_word {
            if self.has_no_row && !self.list_index[0].data.is_empty() {
                self.list_index[0].data.push(0);
            }
            self.empty += 1;
        } else {
            self.page.append(&mut self.words);
        }
        store.set_block(leaf_id(self.id, self.number), &self.page)?;
        self.page.clear();
        self.page.resize(HEADER, 0);
        self.last_word = 0;
        self.number += 1;
        self.pages_written += 1;
        (self.has_no_word, self.has_no_row) = (true, true);
        Ok(())
    }

    /// `fts5WriteFlushBtree()`
    fn note_page(&mut self, store: &mut dyn Store) -> Result<()> {
        let Some(page) = self.noted.take() else {
            return Ok(());
        };
        let has_index = !self.list_index[0].data.is_empty() && self.empty >= MIN_PAGES_OF_INDEX;
        for (height, index) in self.list_index.iter_mut().enumerate() {
            if index.data.is_empty() {
                break;
            }
            if has_index {
                store.set_block(list_index_id(self.id, height, index.page), &index.data)?;
            }
            index.data.clear();
            index.before = None;
        }
        self.empty = 0;
        let number = i64::from(page) * 2 + i64::from(has_index);
        store.add_page(self.id, &self.noted_word, number)
    }

    /// `fts5WriteDlidxAppend()`
    fn add_to_list_index(&mut self, store: &mut dyn Store, rowid: i64) -> Result<()> {
        let mut i = 0;
        loop {
            let is_full = self.list_index[i].data.len() >= self.page_size;
            if is_full {
                let index = &mut self.list_index[i];
                index.data[0] = 1;
                let (page, data) = (index.page, std::mem::take(&mut index.data));
                index.before = None;
                index.page += 1;
                store.set_block(list_index_id(self.id, i, page), &data)?;
                if self.list_index.len() == i + 1 {
                    self.list_index.push(ListIndex::default());
                }
                let above = &mut self.list_index[i + 1];
                if above.data.is_empty() {
                    let at = &mut 1;
                    get(&data, at)?;
                    let first = get(&data, at)?;
                    above.page = page;
                    above.data.push(0);
                    put(&mut above.data, u64::from(page));
                    put(&mut above.data, first);
                    above.before = Some(first as i64);
                }
            }
            let below = match i {
                0 => self.number,
                _ => self.list_index[i - 1].page,
            };
            let index = &mut self.list_index[i];
            let value = match index.before {
                Some(before) => (rowid as u64).wrapping_sub(before as u64),
                None => {
                    index.data.push(u8::from(is_full));
                    put(&mut index.data, u64::from(below));
                    rowid as u64
                }
            };
            put(&mut index.data, value);
            index.before = Some(rowid);
            if !is_full {
                return Ok(());
            }
            i += 1;
        }
    }

    /// Writes what is left, and says what the last page is. (`fts5WriteFinish()`)
    pub fn finish(mut self, store: &mut dyn Store) -> Result<u32> {
        if self.page.len() > HEADER {
            self.end_page(store)?;
        }
        if self.number > 1 {
            self.note_page(store)?;
        }
        Ok(self.number - 1)
    }
}

/// A word in a row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    pub word: Vec<u8>,
    pub rowid: i64,
    /// Whether the row had the word before, and older segments say so.
    pub is_deleted: bool,
    /// The places of the word in the row. Where the index has none, a 2 says that it is there.
    pub places: Vec<u8>,
}

/// Reads a segment from its first to its last entry.
pub(crate) struct Reader {
    segment: Segment,
    detail: Detail,
    /// The next page to read.
    page: u32,
    /// Whether it may begin in the middle of a word.
    is_inside: bool,
    ready: VecDeque<Entry>,
    /// The entry whose places go on on the next page, and how many bytes are missing.
    open: Option<(Entry, usize)>,
    word: Vec<u8>,
    rowid: i64,
}

impl Reader {
    pub fn new(segment: Segment, detail: Detail) -> Self {
        Self {
            segment,
            detail,
            page: segment.first,
            is_inside: false,
            ready: VecDeque::new(),
            open: None,
            word: Vec::new(),
            rowid: 0,
        }
    }

    /// Begins with the first word of a page.
    pub fn inside(segment: Segment, detail: Detail, page: u32) -> Self {
        Self {
            page: page.clamp(segment.first, segment.last),
            is_inside: true,
            ..Self::new(segment, detail)
        }
    }

    /// The entry that [`Self::take`] gives next.
    pub fn next(&mut self, store: &mut dyn Store) -> Result<Option<&Entry>> {
        while self.ready.is_empty() {
            if self.page > self.segment.last {
                return if self.open.is_some() {
                    damaged()
                } else {
                    Ok(None)
                };
            }
            let Some(page) = store.block(leaf_id(self.segment.id, self.page))? else {
                return damaged();
            };
            self.page += 1;
            self.read(&page)?;
        }
        Ok(self.ready.front())
    }

    pub fn take(&mut self) -> Option<Entry> {
        self.ready.pop_front()
    }

    fn read(&mut self, page: &[u8]) -> Result<()> {
        let &[a, b, c, d, ..] = page else {
            return damaged();
        };
        let first_row = usize::from(u16::from_be_bytes([a, b]));
        let end = usize::from(u16::from_be_bytes([c, d]));
        if end < HEADER || end > page.len() {
            return damaged();
        }
        let mut words = Vec::new();
        let (mut at, mut place) = (end, 0);
        while at < page.len() {
            place += get(page, &mut at)? as usize;
            words.push(place);
        }
        let all = &page[..end];
        let stop = words.first().copied().unwrap_or(end);
        if stop < HEADER || stop > end || words.windows(2).any(|w| w[0] >= w[1] || w[1] > end) {
            return damaged();
        }
        if !self.is_inside {
            self.rows(&all[..stop], HEADER, (first_row > 0).then_some(first_row))?;
        }
        self.is_inside &= words.is_empty();
        for (i, &start) in words.iter().enumerate() {
            let mut at = start;
            let same = if i == 0 {
                0
            } else {
                get(all, &mut at)? as usize
            };
            let size = get(all, &mut at)? as usize;
            let Some(new) = at.checked_add(size).and_then(|end| all.get(at..end)) else {
                return damaged();
            };
            if same > self.word.len() || self.open.is_some() {
                return damaged();
            }
            self.word.truncate(same);
            self.word.extend_from_slice(new);
            at += size;
            let stop = words.get(i + 1).copied().unwrap_or(end);
            if at > stop {
                return damaged();
            }
            self.rows(&all[..stop], at, Some(at))?;
        }
        Ok(())
    }

    /// Reads rows from `at` on. The one at `whole` has its full rowid.
    fn rows(&mut self, page: &[u8], mut at: usize, whole: Option<usize>) -> Result<()> {
        loop {
            if let Some((mut entry, missing)) = self.open.take() {
                let n = missing.min(page.len() - at);
                entry.places.extend_from_slice(&page[at..at + n]);
                at += n;
                if n < missing {
                    self.open = Some((entry, missing - n));
                    return Ok(());
                }
                self.ready.push_back(entry);
            }
            if at >= page.len() {
                return Ok(());
            }
            let is_whole = whole == Some(at);
            let number = get(page, &mut at)? as i64;
            self.rowid = if is_whole {
                number
            } else {
                self.rowid.wrapping_add(number)
            };
            if self.detail == Detail::None {
                let (is_deleted, is_there) = flags(page, &mut at);
                self.ready.push_back(Entry {
                    word: self.word.clone(),
                    rowid: self.rowid,
                    is_deleted,
                    places: IS_THERE[..usize::from(is_there)].to_vec(),
                });
                continue;
            }
            let size = get(page, &mut at)?;
            let entry = Entry {
                word: self.word.clone(),
                rowid: self.rowid,
                is_deleted: size & 1 != 0,
                places: Vec::new(),
            };
            self.open = Some((entry, size as usize / 2));
        }
    }
}

/// The places of a word in a row of an index that has none.
const IS_THERE: [u8; 1] = [2];

/// What an index without places has after a rowid: whether the row had the word before, and whether
/// it has it now. (`fts5SegIterLoadNPos()`)
fn flags(page: &[u8], at: &mut usize) -> (bool, bool) {
    let zeros = page[*at..].iter().take(2).take_while(|b| **b == 0).count();
    *at += zeros;
    (zeros > 0, zeros != 1)
}

/// Gives the rows of the words that are `word`, or begin with it if `is_prefix`, in a segment:
/// the word, the rowid, whether the row is gone, and the places. `page` is where they can begin.
/// (`fts5SegIterSeekInit()`)
pub(crate) fn find(
    store: &mut dyn Store,
    (segment, detail): (Segment, Detail),
    page: u32,
    (word, is_prefix): (&[u8], bool),
    each: &mut dyn FnMut(&[u8], i64, bool, &[u8]) -> Result<()>,
) -> Result<()> {
    let mut number = page.clamp(segment.first, segment.last);
    let mut here: Vec<u8> = Vec::new();
    let (mut knows_word, mut is_found) = (false, false);
    let mut rowid = 0i64;
    // What is there of places that go on on the next page, how many bytes are missing, and
    // whether the row is gone.
    let mut open: Option<(Vec<u8>, usize, bool)> = None;
    while number <= segment.last {
        let Some(page) = store.block(leaf_id(segment.id, number))? else {
            return damaged();
        };
        number += 1;
        let &[a, b, c, d, ..] = &page[..] else {
            return damaged();
        };
        let first_row = usize::from(u16::from_be_bytes([a, b]));
        let end = usize::from(u16::from_be_bytes([c, d]));
        if end < HEADER || end > page.len() || first_row > end {
            return damaged();
        }
        let all = &page[..end];
        let (mut next, mut start) = (end, 0);
        let word_at = |next: &mut usize, start: &mut usize| -> Result<Option<usize>> {
            if *next >= page.len() {
                return Ok(None);
            }
            let more = get(&page, next)? as usize;
            *start += more;
            if more == 0 || *start < HEADER || *start > end {
                return damaged();
            }
            Ok(Some(*start))
        };
        let mut upcoming = word_at(&mut next, &mut start)?;
        // First the rest of the word of the page before.
        let (mut at, mut whole) = (HEADER, (first_row > 0).then_some(first_row));
        if !is_found {
            at = upcoming.unwrap_or(end);
        }
        loop {
            let stop = upcoming.unwrap_or(end);
            while is_found && at < stop {
                if let Some((mut places, missing, is_deleted)) = open.take() {
                    let n = missing.min(stop - at);
                    places.extend_from_slice(&all[at..at + n]);
                    at += n;
                    if n < missing {
                        open = Some((places, missing - n, is_deleted));
                    } else {
                        each(&here, rowid, is_deleted, &places)?;
                    }
                    continue;
                }
                let is_whole = whole == Some(at);
                let more = get(all, &mut at)? as i64;
                rowid = if is_whole {
                    more
                } else {
                    rowid.wrapping_add(more)
                };
                if detail == Detail::None {
                    let (is_deleted, is_there) = flags(&all[..stop], &mut at);
                    each(&here, rowid, is_deleted, &IS_THERE[..usize::from(is_there)])?;
                    continue;
                }
                let size = get(all, &mut at)?;
                let (bytes, is_deleted) = (size as usize / 2, size & 1 != 0);
                if at + bytes <= stop {
                    each(&here, rowid, is_deleted, &all[at..at + bytes])?;
                    at += bytes;
                } else {
                    open = Some((all[at..stop].to_vec(), at + bytes - stop, is_deleted));
                    at = stop;
                }
            }
            let Some(place) = upcoming else {
                break;
            };
            if open.is_some() {
                return damaged();
            }
            let is_first = next_is_first(&page, end, next);
            at = place;
            let same = if is_first {
                0
            } else {
                get(all, &mut at)? as usize
            };
            let size = get(all, &mut at)? as usize;
            let Some(new) = at.checked_add(size).and_then(|end| all.get(at..end)) else {
                return damaged();
            };
            if same > here.len() || (!is_first && !knows_word) {
                return damaged();
            }
            here.truncate(same);
            here.extend_from_slice(new);
            knows_word = true;
            at += size;
            whole = Some(at);
            is_found = if is_prefix {
                here.starts_with(word)
            } else {
                here == word
            };
            if !is_found && here.as_slice() > word {
                return Ok(());
            }
            upcoming = word_at(&mut next, &mut start)?;
            if !is_found {
                at = upcoming.unwrap_or(end);
            }
        }
    }
    if open.is_some() {
        return damaged();
    }
    Ok(())
}

/// Whether the word whose place was read last, up to `next`, is the first one of the page.
fn next_is_first(page: &[u8], end: usize, next: usize) -> bool {
    let numbers = page[end..next].iter().filter(|b| **b < 0x80).count();
    numbers == 1
}
