// Derived from php-src Zend/zend_list.c, Zend/zend_hash.c. Similarity metric to original: 0%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   (Zend/zend_list.c) Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>
//   (Zend/zend_hash.c) Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `EG(regular_list)`: the request's live resources by number
//! (`zend_list_insert()`, `zend_list_free()`, `get_resources()`).
//!
//! The list holds, for each number, its block's address (never 0), and
//! takes the entry out before the block is freed. Its table is
//! `zend_hash`'s integer-key subset with C's rules and C's blocks, because
//! the blocks are the request's memory and `memory_get_usage()` shows them:
//! packed by number (`8 + 16·n` bytes) with the holes kept, doubled while
//! the numbers stay dense, a hash (`40·n` bytes) once they thin out, which
//! is compacted in place when it fills with deleted buckets and doubled
//! otherwise. What a bucket holds inside the block is this file's own.

/// Entry of an empty slot or deleted bucket (`IS_UNDEF`).
const UNDEF: u64 = 0;
/// End of a hash chain (`HT_INVALID_IDX`).
const INVALID: u64 = u64::MAX;
/// `HT_MIN_SIZE`, the size of a list's first table.
const MIN_SIZE: u32 = 8;
/// `u64` words per hash bucket: entry, number, next.
const BUCKET: usize = 4;

/// `HT_PACKED_SIZE_EX(n, HT_MIN_MASK)` in words: a 16-byte `zval` per slot
/// and the two-slot minimal hash.
fn packed_words(n: u32) -> usize {
    2 * n as usize + 1
}

/// `HT_SIZE_EX(n, HT_SIZE_TO_MASK(n))` in words: a 32-byte `Bucket` per
/// element and two 4-byte hash slots per element.
fn hash_words(n: u32) -> usize {
    5 * n as usize
}

/// The chain head slot of number `h` in a hash of `size` buckets (a power
/// of two).
#[allow(clippy::cast_possible_truncation)] // masked to below `size`
fn head_of(h: u64, size: u32) -> usize {
    (h & u64::from(size - 1)) as usize
}

/// Index `i` of a slot or bucket (below `size`, at most `u32::MAX`).
#[allow(clippy::cast_possible_truncation)] // below `size`
fn ix(i: u64) -> usize {
    i as usize
}

/// Bucket `i` of a hash's buckets.
#[allow(clippy::inline_always)] // in every lookup of the resource list
#[inline(always)]
fn bucket(buckets: &[u64], i: u64) -> Option<&[u64; BUCKET]> {
    buckets.get(ix(i) * BUCKET..)?.first_chunk()
}

/// Bucket `i` of a hash's buckets, writable.
#[allow(clippy::inline_always)] // in every lookup of the resource list
#[inline(always)]
fn bucket_mut(buckets: &mut [u64], i: u64) -> Option<&mut [u64; BUCKET]> {
    buckets.get_mut(ix(i) * BUCKET..)?.first_chunk_mut()
}

/// A hash block's buckets and chain heads.
#[allow(clippy::inline_always)] // in every lookup of the resource list
#[inline(always)]
fn parts(data: &[u64], size: u32) -> (&[u64], &[u64]) {
    data.split_at(size as usize * BUCKET)
}

/// [`parts`], writable.
#[allow(clippy::inline_always)] // in every lookup of the resource list
#[inline(always)]
fn parts_mut(data: &mut [u64], size: u32) -> (&mut [u64], &mut [u64]) {
    data.split_at_mut(size as usize * BUCKET)
}

/// A `zend_hash` of integer keys and nonzero `u64` values: packed, the
/// values at their keys, or hash, `[entry, key, next, -]` buckets and the
/// chain heads after them. `size` is `nTableSize`, `used` `nNumUsed`,
/// `count` `nNumOfElements` and `next_free` `nNextFreeElement`; an empty
/// `data` is an uninitialised table.
#[derive(Debug)]
pub(crate) struct Table {
    data: Vec<u64>,
    size: u32,
    used: u32,
    count: u32,
    next_free: i64,
    packed: bool,
}

impl Table {
    pub(crate) const fn new() -> Table {
        Table {
            data: Vec::new(),
            size: MIN_SIZE,
            used: 0,
            count: 0,
            next_free: 0,
            packed: false,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The bytes of the table's block.
    #[cfg(test)]
    fn block_bytes(&self) -> usize {
        self.data.capacity() * 8
    }

    /// `zend_hash_index_find()`.
    #[inline]
    pub(crate) fn get(&self, h: i64) -> Option<u64> {
        if self.data.is_empty() {
            return None;
        }
        let k = h.cast_unsigned();
        if self.packed {
            let e = *self.data[..self.used as usize].get(ix(k))?;
            return (e != UNDEF).then_some(e);
        }
        let (buckets, heads) = parts(&self.data, self.size);
        let mut i = *heads.get(head_of(k, self.size))?;
        while i != INVALID {
            let b = bucket(buckets, i)?;
            if b[1] == k {
                return Some(b[0]);
            }
            i = b[2];
        }
        None
    }

    /// `zend_hash_index_add()`: lists `e` under `h` unless `h` is listed.
    /// A number at or past `nNextFreeElement`, as every new resource's is,
    /// cannot be: it is added without a search, as `zend_list_insert()`'s
    /// `zend_hash_index_add_new()` adds it, and when the table has room
    /// there, here.
    #[inline]
    pub(crate) fn insert(&mut self, h: i64, e: u64) {
        if h >= self.next_free {
            let k = h.cast_unsigned();
            if !self.data.is_empty() {
                if !self.packed && self.used < self.size {
                    self.append(k, e);
                    self.next_free = h.saturating_add(1);
                    return;
                }
                if self.packed && k < u64::from(self.size) {
                    return self.add_packed(k, e);
                }
            }
        } else if self.get(h).is_some() {
            return;
        }
        self.add_new(h, e);
    }

    /// `_zend_hash_index_add_or_update_i()` with `HASH_ADD_NEW`: `h` is
    /// not in the table.
    #[inline(never)]
    fn add_new(&mut self, h: i64, e: u64) {
        let k = h.cast_unsigned();
        if self.data.is_empty() {
            if k < u64::from(self.size) {
                self.data = vec![UNDEF; packed_words(self.size)];
                self.packed = true;
                return self.add_packed(k, e);
            }
            self.data = vec![UNDEF; hash_words(self.size)];
            self.packed = false;
            self.reset_heads();
        } else if self.packed {
            if k < u64::from(self.used) {
                // A hole: the order has to be kept.
                self.packed_to_hash();
            } else if k < u64::from(self.size) {
                return self.add_packed(k, e);
            } else if (k >> 1) < u64::from(self.size) && (self.size >> 1) < self.count {
                // `zend_hash_packed_grow()`: a realloc to twice the slots.
                let n = self.size * 2;
                self.data.reserve_exact(packed_words(n) - self.data.len());
                self.data.resize(packed_words(n), UNDEF);
                self.size = n;
                return self.add_packed(k, e);
            } else {
                if self.used >= self.size {
                    self.size += self.size;
                }
                self.packed_to_hash();
            }
        } else if self.used >= self.size {
            self.do_resize();
        }
        self.append(k, e);
        if h >= self.next_free {
            self.next_free = h.saturating_add(1);
        }
    }

    /// The packed table's `add_to_packed`: slot `k`, at or past `used` and
    /// below `size`; the slots between stay empty.
    #[inline]
    fn add_packed(&mut self, k: u64, e: u64) {
        if let Some(slot) = self.data.get_mut(ix(k)) {
            *slot = e;
            #[allow(clippy::cast_possible_truncation)] // below `size`
            let k = k as u32;
            self.used = k + 1;
            self.count += 1;
            self.next_free = i64::from(k) + 1;
        }
    }

    /// Writes a bucket at `used` and chains it (room is there).
    #[inline]
    fn append(&mut self, k: u64, e: u64) {
        let i = self.used;
        let (buckets, heads) = parts_mut(&mut self.data, self.size);
        let (Some(head), Some(b)) = (
            heads.get_mut(head_of(k, self.size)),
            bucket_mut(buckets, u64::from(i)),
        ) else {
            return;
        };
        *b = [e, k, *head, 0];
        *head = u64::from(i);
        self.used = i + 1;
        self.count += 1;
    }

    fn reset_heads(&mut self) {
        parts_mut(&mut self.data, self.size).1.fill(INVALID);
    }

    /// `zend_hash_packed_to_hash()`: a hash block of `size` is made before
    /// the packed one is freed, and the elements move in order, the holes
    /// left out (`zend_hash_rehash()`).
    fn packed_to_hash(&mut self) {
        let old = std::mem::replace(&mut self.data, vec![UNDEF; hash_words(self.size)]);
        self.packed = false;
        self.reset_heads();
        let old_used = self.used as usize;
        self.used = 0;
        self.count = 0;
        for (i, &e) in old.iter().take(old_used).enumerate() {
            if e != UNDEF {
                self.append(i as u64, e);
            }
        }
    }

    /// `zend_hash_do_resize()`: a hash with many deleted buckets is
    /// compacted in place (`zend_hash_rehash()`); otherwise it doubles, the
    /// new block made before the old one is freed.
    fn do_resize(&mut self) {
        if self.used > self.count + (self.count >> 5) {
            self.rehash();
            return;
        }
        let n = self.size * 2;
        let old = std::mem::replace(&mut self.data, vec![UNDEF; hash_words(n)]);
        let old_used = self.used as usize;
        self.size = n;
        self.reset_heads();
        self.used = 0;
        self.count = 0;
        for b in old.as_chunks::<BUCKET>().0.iter().take(old_used) {
            if b[0] != UNDEF {
                self.append(b[1], b[0]);
            }
        }
    }

    /// `zend_hash_rehash()`: the live buckets move down over the deleted
    /// ones, in order, and are chained again.
    fn rehash(&mut self) {
        let old_used = self.used as usize;
        self.reset_heads();
        self.used = 0;
        self.count = 0;
        for i in 0..old_used as u64 {
            let Some(b) = bucket_mut(&mut self.data, i) else {
                break;
            };
            let (e, k) = (b[0], b[1]);
            b[0] = UNDEF;
            if e != UNDEF {
                self.append(k, e);
            }
        }
    }

    /// `zend_hash_index_del()`, when `h` lists `e`: returns whether it did.
    #[inline]
    pub(crate) fn remove(&mut self, h: i64, e: u64) -> bool {
        if self.data.is_empty() {
            return false;
        }
        let key = h.cast_unsigned();
        if self.packed {
            let slots = &mut self.data[..self.used as usize];
            let Some(slot) = slots.get_mut(ix(key)) else {
                return false;
            };
            if *slot != e {
                return false;
            }
            *slot = UNDEF;
            self.count -= 1;
            // `_zend_hash_packed_del_val()`: the trailing holes go.
            if ix(key) + 1 == slots.len() {
                let kept = slots
                    .iter()
                    .rposition(|&x| x != UNDEF)
                    .map_or(0, |at| at + 1);
                #[allow(clippy::cast_possible_truncation)] // below `used`
                let kept = kept as u32;
                self.used = kept;
            }
            return true;
        }
        let (buckets, heads) = parts_mut(&mut self.data, self.size);
        let hi = head_of(key, self.size);
        let Some(&first) = heads.get(hi) else {
            return false;
        };
        let (mut prev, mut i) = (INVALID, first);
        loop {
            if i == INVALID {
                return false;
            }
            let Some(bkt) = bucket(buckets, i) else {
                return false;
            };
            if bkt[1] == key {
                break;
            }
            (prev, i) = (i, bkt[2]);
        }
        // `_zend_hash_del_el_ex()`.
        let Some(bkt) = bucket_mut(buckets, i) else {
            return false;
        };
        if bkt[0] != e {
            return false;
        }
        bkt[0] = UNDEF;
        let next = bkt[2];
        if prev == INVALID {
            heads[hi] = next;
        } else if let Some(pb) = bucket_mut(buckets, prev) {
            pb[2] = next;
        }
        self.count -= 1;
        if i + 1 == u64::from(self.used) {
            let mut used = self.used;
            while used > 0
                && bucket(buckets, u64::from(used - 1)).is_some_and(|bkt| bkt[0] == UNDEF)
            {
                used -= 1;
            }
            self.used = used;
        }
        true
    }

    /// The (number, entry) pairs in the table's order.
    pub(crate) fn entries(&self) -> Vec<(i64, u64)> {
        if self.data.is_empty() {
            return Vec::new();
        }
        if self.packed {
            return self.data[..self.used as usize]
                .iter()
                .enumerate()
                .filter(|&(_, &e)| e != UNDEF)
                .map(|(i, &e)| (i64::try_from(i).unwrap_or(i64::MAX), e))
                .collect();
        }
        self.data
            .as_chunks::<BUCKET>()
            .0
            .iter()
            .take(self.used as usize)
            .filter(|b| b[0] != UNDEF)
            .map(|b| (b[1].cast_signed(), b[0]))
            .collect()
    }
}

/// How many resources made outside a request [`RegularList`] keeps before
/// it has a table.
const EARLY: usize = 4;

/// The list: [`Table`], and the resources made before the request.
///
/// php-src makes the list at each request start and the CLI registers
/// `STDIN`, `STDOUT` and `STDERR` in it then (`cli_register_file_handles()`
/// after `RINIT`). Ours are made with the VM, before any request: they wait
/// in `early`, which allocates nothing, and the request's first resource
/// builds the table with them. Its first block is made in the
/// [`set_prealloc`] scope: in php-src it was there before the script ran,
/// so the script's `memory_get_usage()` does not see it made, while
/// `zend_test`'s heap trace, installed at `RINIT`, does.
#[derive(Debug)]
struct RegularList {
    /// (number, entry) of resources made outside a request, by number.
    early: [(i64, u64); EARLY],
    early_len: usize,
    /// A request runs ([`begin_request`]).
    in_request: bool,
    table: Table,
}

impl RegularList {
    const fn new() -> Self {
        RegularList {
            early: [(0, 0); EARLY],
            early_len: 0,
            in_request: false,
            table: Table::new(),
        }
    }

    fn get(&self, handle: i64) -> Option<u64> {
        if self.early_len != 0 {
            if let Some(&(_, e)) = self.early[..self.early_len].iter().find(|x| x.0 == handle) {
                return Some(e);
            }
        }
        self.table.get(handle)
    }

    /// `zend_list_insert()`. A number already listed keeps its resource: a
    /// second block made with it is not listed.
    #[inline]
    fn insert(&mut self, handle: i64, e: u64) {
        if self.in_request && self.early_len == 0 {
            self.table.insert(handle, e);
        } else {
            self.insert_outside(handle, e);
        }
    }

    /// [`insert`](Self::insert) outside a request, or of the request's
    /// first resource after some made outside it.
    #[cold]
    #[inline(never)]
    fn insert_outside(&mut self, handle: i64, e: u64) {
        if self.get(handle).is_some() {
            return;
        }
        if !self.in_request && self.early_len < EARLY && self.table.is_empty() {
            self.early[self.early_len] = (handle, e);
            self.early_len += 1;
            return;
        }
        let (early, n) = (self.early, std::mem::take(&mut self.early_len));
        let table = &mut self.table;
        let mut build = || {
            for &(h, x) in &early[..n] {
                table.insert(h, x);
            }
        };
        match PREALLOC.get() {
            Some(hide) if n != 0 => hide(&mut build),
            _ => build(),
        }
        self.table.insert(handle, e);
    }

    /// `zend_hash_index_del(&EG(regular_list), res->handle)` in
    /// `zend_list_free()`, if entry `e` is the one listed under `handle` (a
    /// block of an earlier request's list is in none).
    #[inline]
    fn remove(&mut self, handle: i64, e: u64) {
        if self.early_len != 0 {
            let n = self.early_len;
            if let Some(i) = self.early[..n].iter().position(|&x| x == (handle, e)) {
                self.early.copy_within(i + 1..n, i);
                self.early_len -= 1;
                return;
            }
        }
        self.table.remove(handle, e);
    }

    fn entries(&self) -> Vec<(i64, u64)> {
        let mut out: Vec<(i64, u64)> = self.early[..self.early_len].to_vec();
        out.extend(self.table.entries());
        out
    }
}

thread_local! {
    static LIST: std::cell::RefCell<RegularList> =
        const { std::cell::RefCell::new(RegularList::new()) };
}

/// [`set_prealloc`]'s scope.
static PREALLOC: std::sync::OnceLock<fn(&mut dyn FnMut())> = std::sync::OnceLock::new();

/// Lists entry `e` (nonzero) under `handle`.
#[inline]
pub(crate) fn insert(handle: i64, e: u64) {
    let _ = LIST.try_with(|l| l.borrow_mut().insert(handle, e));
}

/// Takes entry `e` out of the list, if `handle` lists it.
#[inline]
pub(crate) fn remove(handle: i64, e: u64) {
    let _ = LIST.try_with(|l| l.borrow_mut().remove(handle, e));
}

/// The entry `handle` lists.
pub(crate) fn get(handle: i64) -> Option<u64> {
    LIST.try_with(|l| l.borrow().get(handle)).ok().flatten()
}

/// The (number, entry) pairs in the list's order.
pub(crate) fn entries() -> Vec<(i64, u64)> {
    LIST.try_with(|l| l.borrow().entries()).unwrap_or_default()
}

/// `zend_destroy_rsrc_list()`: the list's block is freed and the next
/// request's list starts empty.
pub(crate) fn destroy() {
    let old = LIST.try_with(|l| std::mem::replace(&mut *l.borrow_mut(), RegularList::new()));
    drop(old);
}

/// `zend_init_rsrc_list()`: a request starts.
pub(crate) fn begin_request() {
    let _ = LIST.try_with(|l| l.borrow_mut().in_request = true);
}

/// The scope the list's first block is made in when resources made before
/// the request wait for it. Once per process.
pub(crate) fn set_prealloc(scope: fn(&mut dyn FnMut())) {
    let _ = PREALLOC.set(scope);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Entries for numbers: any nonzero value.
    fn e(h: i64) -> u64 {
        h.cast_unsigned() + 1000
    }

    /// C's blocks: a packed table of 8 (136 bytes) for the first numbers,
    /// doubled at 8 and 16 while every resource is kept, a hash of 40
    /// bytes a bucket once the numbers thin out.
    #[test]
    fn grows_as_zend_hash() {
        let mut t = Table::new();
        assert_eq!(t.block_bytes(), 0);
        for h in 1..=7 {
            t.insert(h, e(h));
        }
        assert!(t.packed);
        assert_eq!(t.block_bytes(), 136);
        t.insert(8, e(8));
        assert_eq!((t.packed, t.block_bytes()), (true, 264));
        for h in 9..=16 {
            t.insert(h, e(h));
        }
        assert_eq!((t.packed, t.block_bytes()), (true, 520));
        assert_eq!(t.entries().len(), 16);
        assert_eq!(t.get(16), Some(e(16)));
        assert_eq!(t.get(17), None);
    }

    /// Numbers opened and freed one at a time leave few live entries: at
    /// the end of the first 8 slots the table becomes a hash of 8 (320
    /// bytes), which compacts itself in place from then on.
    #[test]
    fn a_sparse_list_is_a_compacting_hash() {
        let mut t = Table::new();
        for h in 1..=4 {
            t.insert(h, e(h));
        }
        for h in 5..10_000 {
            t.insert(h, e(h));
            assert!(t.remove(h, e(h)));
        }
        assert!(!t.packed);
        assert_eq!(t.block_bytes(), 320);
        assert_eq!(
            t.entries(),
            vec![(1, e(1)), (2, e(2)), (3, e(3)), (4, e(4))]
        );
    }

    /// Kept resources past a hash's size double it; the order stays the
    /// order of insertion.
    #[test]
    fn a_full_hash_doubles() {
        let mut t = Table::new();
        t.insert(100, e(100));
        assert!(!t.packed);
        for h in 101..=140 {
            t.insert(h, e(h));
        }
        assert_eq!(t.block_bytes(), 40 * 64);
        let numbers: Vec<i64> = t.entries().iter().map(|&(h, _)| h).collect();
        assert_eq!(numbers, (100..=140).collect::<Vec<_>>());
        for h in 100..=140 {
            assert_eq!(t.get(h), Some(e(h)));
        }
    }

    /// A number listed keeps its entry; an entry is removed only by its
    /// own number and value; a hole below `used` makes the packed table a
    /// hash, in order.
    #[test]
    fn insert_keeps_and_remove_checks() {
        let mut t = Table::new();
        t.insert(1, e(1));
        t.insert(2, e(2));
        t.insert(3, e(3));
        t.insert(2, 99);
        assert_eq!(t.get(2), Some(e(2)));
        assert!(!t.remove(2, 99));
        assert!(t.remove(2, e(2)));
        assert!(!t.remove(2, e(2)));
        assert!(t.packed);
        t.insert(2, 77);
        assert!(!t.packed);
        assert_eq!(t.entries(), vec![(1, e(1)), (3, e(3)), (2, 77)]);
        assert!(t.remove(3, e(3)));
        assert_eq!(t.entries(), vec![(1, e(1)), (2, 77)]);
    }
}
