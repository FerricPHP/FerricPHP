// Derived from SQLite 3.45.1 ext/fts3/fts3_write.c, which is in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! A segment of FTS3 and FTS4: a b-tree whose leaves have the words in their order, each with its
//! rows, and of each row where the word is in it. The root is in `v_segdir`, all other nodes in
//! `v_segments`.

use super::{damaged, Result, Store};
use std::collections::BTreeMap;

/// What the header of an inner node can take. (`1 + FTS3_VARINT_MAX`)
const HEADER: usize = 11;
/// The bytes that a word takes in C's memory besides its rows: when they are too many, they are
/// written. (`sizeof(Fts3HashElem)`)
const SIZE_OF_ENTRY: usize = 40;

/// `sqlite3Fts3PutVarint()`: the last bits come first.
pub(super) fn put(to: &mut Vec<u8>, value: i64) {
    let mut value = value as u64;
    while value > 0x7f {
        to.push(value as u8 | 0x80);
        value >>= 7;
    }
    to.push(value as u8);
}

pub(super) fn get(from: &[u8], at: &mut usize) -> Result<i64> {
    let mut value = 0u64;
    for shift in (0..70).step_by(7) {
        let Some(&byte) = from.get(*at) else {
            return damaged();
        };
        *at += 1;
        if shift < 64 {
            value |= u64::from(byte & 0x7f) << shift;
        }
        if byte < 0x80 {
            break;
        }
    }
    Ok(value as i64)
}

fn size_of(value: usize) -> usize {
    let bits = usize::BITS - value.leading_zeros();
    bits.div_ceil(7).max(1) as usize
}

/// A row of a word, and where the word is in it. Without a place, it isn't there any more.
pub(super) type Row = (i64, Vec<u8>);

/// The rows of a list. Those of a table with `order=desc` come in the other order.
pub(super) fn rows_of(list: &[u8], descends: bool) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    let (mut at, mut id) = (0, 0i64);
    while at < list.len() {
        let more = get(list, &mut at)?;
        id = if descends && !rows.is_empty() {
            id.wrapping_sub(more)
        } else {
            id.wrapping_add(more)
        };
        // A list ends with a zero, which isn't a part of a number.
        let start = at;
        let mut is_in_number = false;
        loop {
            let Some(&byte) = list.get(at) else {
                return damaged();
            };
            if byte == 0 && !is_in_number {
                break;
            }
            is_in_number = byte >= 0x80;
            at += 1;
        }
        rows.push((id, list[start..at].to_vec()));
        at += 1;
    }
    Ok(rows)
}

fn list_of(rows: &[Row], descends: bool) -> Vec<u8> {
    let mut list = Vec::new();
    let mut before: Option<i64> = None;
    for (id, places) in rows {
        let delta = match before {
            Some(before) if descends => before.wrapping_sub(*id),
            before => id.wrapping_sub(before.unwrap_or(0)),
        };
        put(&mut list, delta);
        list.extend_from_slice(places);
        list.push(0);
        before = Some(*id);
    }
    list
}

/// The rows of a word that aren't written yet. (`PendingList`)
#[derive(Debug, Default)]
struct Pending {
    rows: Vec<Row>,
    bytes: usize,
    column: u32,
    position: u32,
}

/// The words of the rows that come or go, which make the next segment.
#[derive(Debug, Default)]
pub(super) struct Words {
    all: BTreeMap<Vec<u8>, Pending>,
    /// (As `C` counts them.)
    pub bytes: usize,
}

impl Words {
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Adds a word at a `place` (column and position) of a row, or notes that it isn't in the row
    /// any more. (`fts3PendingListAppend()`)
    pub fn add(&mut self, word: &[u8], id: i64, place: Option<(u32, u32)>) {
        if !self.all.contains_key(word) {
            self.bytes += SIZE_OF_ENTRY + word.len();
            self.all.insert(word.to_vec(), Pending::default());
        }
        let Some(pending) = self.all.get_mut(word) else {
            return;
        };
        let before = pending.bytes;
        if pending.rows.last().is_none_or(|(last, _)| *last != id) {
            let last = pending.rows.last().map_or(0, |(last, _)| *last);
            let mut delta = Vec::new();
            put(&mut delta, id.wrapping_sub(last));
            pending.bytes += delta.len() + usize::from(!pending.rows.is_empty());
            pending.rows.push((id, Vec::new()));
            (pending.column, pending.position) = (0, 0);
        }
        if let (Some((column, position)), Some((_, places))) = (place, pending.rows.last_mut()) {
            let size = places.len();
            if column != pending.column {
                places.push(1);
                put(places, column.into());
                (pending.column, pending.position) = (column, 0);
            }
            put(places, i64::from(position - pending.position) + 2);
            pending.position = position;
            pending.bytes += places.len() - size;
        }
        self.bytes += pending.bytes - before;
    }

    /// Their lists, in the order of the words.
    pub fn lists(self, descends: bool) -> impl Iterator<Item = (Vec<u8>, Vec<u8>)> {
        self.all.into_iter().map(move |(word, mut pending)| {
            if descends {
                pending.rows.reverse();
            }
            (word, list_of(&pending.rows, descends))
        })
    }
}

/// An inner node that is being made. (`SegmentNode`)
#[derive(Debug, Default)]
struct Node {
    data: Vec<u8>,
    entries: i64,
}

/// The nodes of one height.
#[derive(Debug, Default)]
struct Height {
    nodes: Vec<Node>,
    /// The last word of the last node.
    word: Option<Vec<u8>>,
}

/// What `v_segdir` has of a segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Root {
    pub start: i64,
    pub last_leaf: i64,
    pub end: i64,
    /// How many bytes the leaves have. 0 if that isn't known.
    pub size: i64,
    pub root: Vec<u8>,
}

/// Writes a segment. (`SegmentWriter`)
pub(super) struct Writer {
    node_size: usize,
    heights: Vec<Height>,
    first: i64,
    free: i64,
    size: i64,
    leaf: Vec<u8>,
    word: Vec<u8>,
}

fn same(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

impl Writer {
    pub fn new(store: &mut dyn Store, node_size: usize) -> Result<Self> {
        let free = store.free_block()?;
        Ok(Self {
            node_size,
            heights: Vec::new(),
            first: free,
            free,
            size: 0,
            leaf: Vec::new(),
            word: Vec::new(),
        })
    }

    /// `fts3SegWriterAdd()`
    pub fn add(&mut self, store: &mut dyn Store, word: &[u8], list: &[u8]) -> Result<()> {
        let mut prefix = same(&self.word, word);
        if prefix >= word.len() {
            return damaged();
        }
        let need = |prefix: usize| {
            let rest = word.len() - prefix;
            size_of(prefix) + size_of(rest) + rest + size_of(list.len()) + list.len()
        };
        if !self.leaf.is_empty() && self.leaf.len() + need(prefix) > self.node_size {
            store.set_block(self.free, &self.leaf)?;
            self.free += 1;
            self.add_to_nodes(0, &word[..=prefix])?;
            self.leaf.clear();
            prefix = 0;
        }
        self.size += need(prefix) as i64;
        put(&mut self.leaf, prefix as i64);
        put(&mut self.leaf, (word.len() - prefix) as i64);
        self.leaf.extend_from_slice(&word[prefix..]);
        put(&mut self.leaf, list.len() as i64);
        self.leaf.extend_from_slice(list);
        self.word.clear();
        self.word.extend_from_slice(word);
        Ok(())
    }

    /// `fts3NodeAddTerm()`
    fn add_to_nodes(&mut self, height: usize, word: &[u8]) -> Result<()> {
        if self.heights.len() == height {
            self.heights.push(Height {
                nodes: vec![Node::default()],
                word: None,
            });
        }
        let of = &mut self.heights[height];
        let prefix = same(of.word.as_deref().unwrap_or_default(), word);
        let rest = word.len() - prefix;
        if rest == 0 {
            return damaged();
        }
        let Some(node) = of.nodes.last_mut() else {
            return damaged();
        };
        let need = HEADER + node.data.len() + size_of(prefix) + size_of(rest) + rest;
        if need <= self.node_size || of.word.is_none() {
            if of.word.is_some() {
                put(&mut node.data, prefix as i64);
            }
            put(&mut node.data, rest as i64);
            node.data.extend_from_slice(&word[prefix..]);
            node.entries += 1;
            of.word = Some(word.to_vec());
            return Ok(());
        }
        // The word goes between this node and the next one, in the one above.
        of.nodes.push(Node::default());
        of.word = None;
        self.add_to_nodes(height + 1, word)
    }

    /// `fts3SegWriterFlush()`
    pub fn finish(mut self, store: &mut dyn Store) -> Result<Root> {
        if self.heights.is_empty() {
            return Ok(Root {
                start: 0,
                last_leaf: 0,
                end: 0,
                size: self.size,
                root: self.leaf,
            });
        }
        let last_leaf = self.free;
        store.set_block(last_leaf, &self.leaf)?;
        self.free += 1;
        // (fts3NodeWrite())
        let (mut child, count) = (self.first, self.heights.len());
        let mut root = Vec::new();
        for (i, height) in self.heights.iter().enumerate() {
            let first = self.free;
            for node in &height.nodes {
                let mut data = vec![i as u8 + 1];
                put(&mut data, child);
                data.extend_from_slice(&node.data);
                child += node.entries + 1;
                if i + 1 == count {
                    root = data;
                } else {
                    store.set_block(self.free, &data)?;
                    self.free += 1;
                }
            }
            child = first;
        }
        Ok(Root {
            start: self.first,
            last_leaf,
            end: self.free - 1,
            size: self.size,
            root,
        })
    }
}

/// Reads the words of a segment in their order, each with its list. (`Fts3SegReader`)
pub(super) struct Reader {
    leaf: Vec<u8>,
    at: usize,
    next: i64,
    last: i64,
    /// The current word, until the end.
    pub word: Option<Vec<u8>>,
    pub list: Vec<u8>,
}

impl Reader {
    pub fn new(store: &mut dyn Store, root: &Root) -> Result<Self> {
        Self::at(store, root, root.start)
    }

    /// Begins with a leaf.
    fn at(store: &mut dyn Store, root: &Root, first: i64) -> Result<Self> {
        let mut reader = Self {
            leaf: Vec::new(),
            at: 0,
            next: first,
            last: root.last_leaf,
            word: Some(Vec::new()),
            list: Vec::new(),
        };
        if root.start == 0 {
            reader.leaf.clone_from(&root.root);
            reader.last = -1;
        }
        reader.advance(store)?;
        Ok(reader)
    }

    pub fn advance(&mut self, store: &mut dyn Store) -> Result<()> {
        let Some(mut word) = self.word.take() else {
            return Ok(());
        };
        if self.at >= self.leaf.len() {
            if self.next > self.last {
                return Ok(());
            }
            self.leaf = match store.block(self.next)? {
                Some(leaf) => leaf,
                None => return damaged(),
            };
            (self.at, self.next) = (0, self.next + 1);
        }
        let mut size = || -> Result<usize> {
            let size = get(&self.leaf, &mut self.at)?;
            usize::try_from(size).or_else(|_| damaged())
        };
        let (prefix, rest) = (size()?, size()?);
        let end = self.at.checked_add(rest);
        let Some(new) = end.and_then(|end| self.leaf.get(self.at..end)) else {
            return damaged();
        };
        if rest == 0 || prefix > word.len() {
            return damaged();
        }
        word.truncate(prefix);
        word.extend_from_slice(new);
        self.at += rest;
        let size = usize::try_from(get(&self.leaf, &mut self.at)?).or_else(|_| damaged())?;
        let end = self.at.checked_add(size);
        let Some(list) = end.and_then(|end| self.leaf.get(self.at..end)) else {
            return damaged();
        };
        if list.last() != Some(&0) {
            return damaged();
        }
        self.list = list.to_vec();
        self.at += size;
        self.word = Some(word);
        Ok(())
    }
}

/// Calls `each` with every word of the segments, of which the newest is the first, and with its
/// list.
pub(super) fn merge(
    store: &mut dyn Store,
    newest_first: &[Root],
    descends: bool,
    leaves_out_deleted: bool,
    mut each: impl FnMut(&mut dyn Store, &[u8], &[u8]) -> Result<()>,
) -> Result<()> {
    let mut merged = Merged::from(store, newest_first, descends, b"")?;
    while let Some((word, mut rows)) = merged.next(store)? {
        rows.retain(|(_, places)| !leaves_out_deleted || !places.is_empty());
        if !rows.is_empty() {
            each(store, &word, &list_of(&rows, descends))?;
        }
    }
    Ok(())
}

/// Reads the words of several segments: of a row that is in several of them it has what the newest
/// one says. (`sqlite3Fts3SegReaderStep()`)
pub(super) struct Merged {
    readers: Vec<Reader>,
    descends: bool,
}

impl Merged {
    /// Begins with the first word that isn't before `word`.
    pub fn from(
        store: &mut dyn Store,
        newest_first: &[Root],
        descends: bool,
        word: &[u8],
    ) -> Result<Self> {
        let mut readers = Vec::new();
        for root in newest_first {
            let mut reader = if word.is_empty() || root.start == 0 {
                Reader::new(store, root)?
            } else {
                let leaf = leaf_of(store, root, word)?;
                Reader::at(store, root, leaf)?
            };
            while reader.word.as_ref().is_some_and(|here| &here[..] < word) {
                reader.advance(store)?;
            }
            readers.push(reader);
        }
        Ok(Self { readers, descends })
    }

    /// The next word with its rows, also those that it is no longer in.
    pub fn next(&mut self, store: &mut dyn Store) -> Result<Option<(Vec<u8>, Vec<Row>)>> {
        let Some(word) = self.readers.iter().filter_map(|r| r.word.clone()).min() else {
            return Ok(None);
        };
        let mut rows: BTreeMap<i64, Vec<u8>> = BTreeMap::new();
        for reader in &mut self.readers {
            if reader.word.as_ref() != Some(&word) {
                continue;
            }
            for (id, places) in rows_of(&reader.list, self.descends)? {
                rows.entry(id).or_insert(places);
            }
            reader.advance(store)?;
        }
        let mut rows: Vec<Row> = rows.into_iter().collect();
        if self.descends {
            rows.reverse();
        }
        Ok(Some((word, rows)))
    }
}

/// The leaf where `word` is, if it is in the segment. (`fts3SelectLeaf()`)
fn leaf_of(store: &mut dyn Store, root: &Root, word: &[u8]) -> Result<i64> {
    let mut node = root.root.clone();
    loop {
        let mut at = 0;
        let height = get(&node, &mut at)?;
        if height == 0 {
            return Ok(root.start);
        }
        let mut child = get(&node, &mut at)?;
        let mut here: Vec<u8> = Vec::new();
        let mut is_first = true;
        while at < node.len() {
            let mut size = || usize::try_from(get(&node, &mut at)?).or_else(|_| damaged());
            let same = if is_first { 0 } else { size()? };
            let rest = size()?;
            is_first = false;
            let new = at.checked_add(rest).and_then(|end| node.get(at..end));
            let Some(new) = new.filter(|_| same <= here.len()) else {
                return damaged();
            };
            here.truncate(same);
            here.extend_from_slice(new);
            at += rest;
            if here.as_slice() > word {
                break;
            }
            child += 1;
        }
        if height == 1 {
            return Ok(child);
        }
        node = match store.block(child)? {
            Some(node) => node,
            None => return damaged(),
        };
    }
}

/// Calls `each` with the lists of the words that are `word`, or that begin with it if
/// `is_prefix`.
pub(super) fn find(
    store: &mut dyn Store,
    root: &Root,
    (word, is_prefix): (&[u8], bool),
    each: &mut dyn FnMut(&[u8], &[u8]) -> Result<()>,
) -> Result<()> {
    let leaf = if root.start == 0 {
        0
    } else {
        leaf_of(store, root, word)?
    };
    let mut reader = Reader::at(store, root, leaf)?;
    while let Some(here) = &reader.word {
        let is_it = if is_prefix {
            here.starts_with(word)
        } else {
            here == word
        };
        if is_it {
            each(here, &reader.list)?;
        } else if here.as_slice() > word {
            return Ok(());
        }
        reader.advance(store)?;
    }
    Ok(())
}
