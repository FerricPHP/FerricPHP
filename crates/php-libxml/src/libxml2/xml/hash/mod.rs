// Derived from libxml2 2.9.14 hash.c, and from libxml2 2.15.3 hash.c through libxml-rs 0.1.0-alpha.60 src/xml/hash/mod.rs.
//   libxml2 2.9.14 hash.c: Copyright (C) 2000,2012 Bjorn Reese and Daniel Veillard. Author: breese@users.sourceforge.net
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors.
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: LicenseRef-libxml2-dict-list AND MIT AND (MIT OR Apache-2.0)
//! Hash table: the public xmlHash API, laid out as libxml2 2.9.14 lays it out.
//!
//! Used for the DTD entity, element, attribute and notation tables, the ID
//! and IDREF tables, XPath function, variable and namespace lookup, and the
//! XSLT tables.
//!
//! # Upstream contract
//!
//! The layout is 2.9.14's `hash.c`, the version Ubuntu's PHP links, because
//! the order of `xmlHashScan` is visible to PHP programs: it is the order of
//! `DOMDocumentType::$entities` and `$notations`. That means:
//!
//! - a table of `size` buckets (256 when created with `size <= 0`), seeded
//!   from `__xmlRandom()` (HASH_RANDOMIZATION), so its order changes with
//!   the second the process started in, exactly as C's does;
//! - `xmlHashComputeKey` over the seed and the three names;
//! - chains in insertion order, the first entry stored in the bucket array;
//! - growth by eight when a chain has passed `MAX_HASH_LEN` entries, which
//!   reinserts a chain's tail right after the new head (reversing it);
//! - removal of a head copying its successor into the bucket;
//! - `xmlHashScanFull`'s handling of callbacks that change the table;
//! - `xmlHashCopy` creating a fresh table, with a fresh seed.
//!
//! Keys are always copied in and owned by the table. 2.9.14 interns them in
//! the table's dictionary instead; that changes only where the key bytes
//! live, not which bucket a key lands in or how keys compare.

use core::ffi::c_void;
use core::ptr;
use std::os::raw::{c_char, c_int};

use crate::libxml2::abi::allocator;
use crate::libxml2::abi::callbacks::xmlHashCopier;
use crate::libxml2::abi::callbacks::xmlHashDeallocator;
use crate::libxml2::abi::callbacks::xmlHashScanner;
use crate::libxml2::abi::callbacks::xmlHashScannerFull;

use crate::libxml2::abi::types::xmlChar;

// ═══════════════════════════════════════════════════════════════════════════════
// Constants
// ═══════════════════════════════════════════════════════════════════════════════

/// Upstream `xmlHashCreate`'s size when called with `size <= 0`.
const HASH_DEFAULT_SIZE: usize = 256;

/// Upstream `MAX_HASH_LEN`: a chain longer than this grows the table.
const MAX_HASH_LEN: usize = 8;

/// Upstream `xmlHashGrow` refuses sizes above `8 * 2048`.
const HASH_MAX_SIZE: usize = 8 * 2048;

// ═══════════════════════════════════════════════════════════════════════════════
// Internal Types
// ═══════════════════════════════════════════════════════════════════════════════

/// A hash table entry (upstream `struct _xmlHashEntry`, less `next` and
/// `valid`, which the bucket vectors stand for).
#[derive(Debug)]
struct HashEntry {
    /// The key string(s), owned copies.
    key1: *const xmlChar,
    key2: *const xmlChar,
    key3: *const xmlChar,
    /// The value.
    payload: *mut c_void,
}

/// The hash table (upstream `struct _xmlHashTable`).
///
/// `buckets[i][0]` is the entry upstream keeps in `table[i]` itself, and
/// `buckets[i][1..]` its `next` chain in order; an empty vector is a bucket
/// whose `valid` is 0.
#[derive(Debug)]
pub struct HashTable {
    /// The buckets; their number is upstream's `size`.
    buckets: Vec<Vec<HashEntry>>,
    /// Number of entries (upstream `nbElems`).
    count: usize,
    /// Upstream `random_seed`, from `__xmlRandom()` at creation.
    random_seed: c_int,
}

// ═══════════════════════════════════════════════════════════════════════════════
// String Hashing
// ═══════════════════════════════════════════════════════════════════════════════

/// One step of upstream's string hash over the bytes of `s` (NULL adds
/// nothing).
///
/// # Safety
///
/// `s` must be NULL or a NUL-terminated string.
unsafe fn hash_mix(mut value: u64, s: *const xmlChar) -> u64 {
    if s.is_null() {
        return value;
    }
    let mut p = s;
    loop {
        // SAFETY: the caller guarantees a NUL-terminated string.
        let ch = unsafe { *p };
        if ch == 0 {
            return value;
        }
        value ^= (value << 5)
            .wrapping_add(value >> 3)
            .wrapping_add(u64::from(ch));
        // SAFETY: still inside the string (ch was not the terminator).
        p = unsafe { p.add(1) };
    }
}

/// Upstream `xmlHashComputeKey`: the bucket of `(name, name2, name3)`.
///
/// # Safety
///
/// Each name must be NULL or a NUL-terminated string.
unsafe fn compute_key(
    t: &HashTable,
    name: *const xmlChar,
    name2: *const xmlChar,
    name3: *const xmlChar,
) -> usize {
    // `unsigned long value = table->random_seed`: the seed is a rand_r
    // value, never negative.
    let mut value = t.random_seed as u64;
    if !name.is_null() {
        // SAFETY: a non-NULL name has at least its terminator.
        value = value.wrapping_add(30 * u64::from(unsafe { *name }));
        value = unsafe { hash_mix(value, name) };
    }
    value ^= (value << 5).wrapping_add(value >> 3);
    value = unsafe { hash_mix(value, name2) };
    value ^= (value << 5).wrapping_add(value >> 3);
    value = unsafe { hash_mix(value, name3) };
    (value % t.buckets.len() as u64) as usize
}

/// Copy a key into the table (upstream `xmlStrdup`; NULL stays NULL).
///
/// # Safety
///
/// `s` must be NULL or a NUL-terminated string.
unsafe fn dup_key(s: *const xmlChar) -> *const xmlChar {
    if s.is_null() {
        ptr::null()
    } else {
        #[cfg(test)]
        tests::KEYS_LIVE.with(|n| n.set(n.get() + 1));
        unsafe { allocator::xmlMemStrdupImpl(s as *const c_char) as *const xmlChar }
    }
}

/// Free an entry's keys.
///
/// # Safety
///
/// The keys must be the table's own copies, not used afterwards.
unsafe fn free_keys(entry: &HashEntry) {
    for k in [entry.key1, entry.key2, entry.key3] {
        if !k.is_null() {
            #[cfg(test)]
            tests::KEYS_LIVE.with(|n| n.set(n.get() - 1));
            unsafe { allocator::xmlFreeImpl(k as *mut c_void) };
        }
    }
}

/// Whether `entry` has the keys `(name, name2, name3)` (upstream
/// `xmlStrEqual` on each).
///
/// # Safety
///
/// Each name must be NULL or a NUL-terminated string.
unsafe fn entry_matches(
    entry: &HashEntry,
    name: *const xmlChar,
    name2: *const xmlChar,
    name3: *const xmlChar,
) -> bool {
    keys_equal(entry.key1, name) && keys_equal(entry.key2, name2) && keys_equal(entry.key3, name3)
}

/// Whether two entries are the same entry: their keys are the table's own
/// copies, so the pointers identify it.
fn same_entry(a: &HashEntry, b: (*const xmlChar, *const xmlChar, *const xmlChar)) -> bool {
    ptr::eq(a.key1, b.0) && ptr::eq(a.key2, b.1) && ptr::eq(a.key3, b.2)
}

// ═══════════════════════════════════════════════════════════════════════════════
// Public API
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a new hash table (upstream `xmlHashCreate`): `size` buckets, 256
/// when `size <= 0`, seeded from `__xmlRandom()`.
pub fn hash_create(size: c_int) -> *mut HashTable {
    hash_create_seeded(size, crate::libxml2::xml::dictionary::xml_random())
}

/// [`hash_create`] with a given seed.
fn hash_create_seeded(size: c_int, random_seed: c_int) -> *mut HashTable {
    let size = if size <= 0 {
        HASH_DEFAULT_SIZE
    } else {
        size as usize
    };
    let table = Box::new(HashTable {
        buckets: (0..size).map(|_| Vec::new()).collect(),
        count: 0,
        random_seed,
    });
    Box::into_raw(table)
}

/// Create a hash table for a dictionary (upstream `xmlHashCreateDict`).
///
/// The keys are still the table's own copies (see the module notes), so the
/// dictionary is not referenced.
pub fn hash_create_dict(size: c_int, _dict: *mut c_void) -> *mut HashTable {
    hash_create(size)
}

/// Free a hash table (upstream `xmlHashFree`), calling `f` on each non-NULL
/// payload in scan order.
///
/// # Safety
///
/// `table` must be a valid table from `hash_create`, or NULL.
pub unsafe fn hash_free(table: *mut HashTable, f: Option<xmlHashDeallocator>) {
    if table.is_null() {
        return;
    }
    // SAFETY: the caller hands the table over; nothing else uses it now.
    let t = unsafe { Box::from_raw(table) };
    for bucket in &t.buckets {
        for entry in bucket {
            if let Some(dealloc) = f {
                if !entry.payload.is_null() {
                    unsafe { dealloc(entry.payload, entry.key1 as *mut xmlChar) };
                }
            }
            unsafe { free_keys(entry) };
        }
    }
}

/// Add an entry with a single key (upstream `xmlHashAddEntry`).
///
/// # Safety
///
/// As [`hash_add_entry3`].
pub unsafe fn hash_add_entry(
    table: *mut HashTable,
    name: *const xmlChar,
    userdata: *mut c_void,
) -> c_int {
    unsafe { hash_add_entry3(table, name, ptr::null(), ptr::null(), userdata) }
}

/// Add an entry with two keys (upstream `xmlHashAddEntry2`).
///
/// # Safety
///
/// As [`hash_add_entry3`].
pub unsafe fn hash_add_entry2(
    table: *mut HashTable,
    name: *const xmlChar,
    name2: *const xmlChar,
    userdata: *mut c_void,
) -> c_int {
    unsafe { hash_add_entry3(table, name, name2, ptr::null(), userdata) }
}

/// Add an entry with three keys (upstream `xmlHashAddEntry3`).
///
/// Returns 0, or -1 for a NULL table or name, or a key already present.
/// The entry goes at the end of its chain; a chain that had passed
/// `MAX_HASH_LEN` entries grows the table eightfold.
///
/// # Safety
///
/// `table` must be a valid table or NULL; each name NULL or a
/// NUL-terminated string.
pub unsafe fn hash_add_entry3(
    table: *mut HashTable,
    name: *const xmlChar,
    name2: *const xmlChar,
    name3: *const xmlChar,
    userdata: *mut c_void,
) -> c_int {
    if table.is_null() || name.is_null() {
        return -1;
    }
    // SAFETY: valid table, per the contract.
    let t = unsafe { &mut *table };
    let key = unsafe { compute_key(t, name, name2, name3) };
    let bucket = &t.buckets[key];
    if bucket
        .iter()
        .any(|e| unsafe { entry_matches(e, name, name2, name3) })
    {
        return -1;
    }
    // Upstream counts the links it walks to reach the chain's end.
    let len = bucket.len().saturating_sub(1);
    let entry = HashEntry {
        key1: unsafe { dup_key(name) },
        key2: unsafe { dup_key(name2) },
        key3: unsafe { dup_key(name3) },
        payload: userdata,
    };
    t.buckets[key].push(entry);
    t.count += 1;
    if len > MAX_HASH_LEN {
        unsafe { hash_grow(t, MAX_HASH_LEN * t.buckets.len()) };
    }
    0
}

/// Upstream `xmlHashGrow`: rehash into `size` buckets with the same seed.
///
/// The bucket heads move first, each to its own new bucket; then each
/// chain's tail is reinserted in order, an entry landing in an occupied
/// bucket going right after its head.
///
/// # Safety
///
/// The table's keys must be valid strings.
unsafe fn hash_grow(t: &mut HashTable, size: usize) {
    if !(8..=HASH_MAX_SIZE).contains(&size) {
        return;
    }
    let old = core::mem::replace(&mut t.buckets, (0..size).map(|_| Vec::new()).collect());
    let mut tails = Vec::with_capacity(old.len());
    for mut bucket in old {
        if bucket.is_empty() {
            tails.push(Vec::new());
            continue;
        }
        let tail = bucket.split_off(1);
        let head = bucket.pop();
        if let Some(head) = head {
            let key = unsafe { compute_key(t, head.key1, head.key2, head.key3) };
            t.buckets[key].push(head);
        }
        tails.push(tail);
    }
    for tail in tails {
        for entry in tail {
            let key = unsafe { compute_key(t, entry.key1, entry.key2, entry.key3) };
            let bucket = &mut t.buckets[key];
            if bucket.is_empty() {
                bucket.push(entry);
            } else {
                bucket.insert(1, entry);
            }
        }
    }
}

/// Update or add an entry with a single key (upstream `xmlHashUpdateEntry`).
///
/// # Safety
///
/// As [`hash_update_entry3`].
pub unsafe fn hash_update_entry(
    table: *mut HashTable,
    name: *const xmlChar,
    userdata: *mut c_void,
    f: Option<xmlHashDeallocator>,
) -> c_int {
    unsafe { hash_update_entry3(table, name, ptr::null(), ptr::null(), userdata, f) }
}

/// Update or add an entry with two keys (upstream `xmlHashUpdateEntry2`).
///
/// # Safety
///
/// As [`hash_update_entry3`].
pub unsafe fn hash_update_entry2(
    table: *mut HashTable,
    name: *const xmlChar,
    name2: *const xmlChar,
    userdata: *mut c_void,
    f: Option<xmlHashDeallocator>,
) -> c_int {
    unsafe { hash_update_entry3(table, name, name2, ptr::null(), userdata, f) }
}

/// Update or add an entry with three keys (upstream `xmlHashUpdateEntry3`).
///
/// An existing entry has its payload freed with `f` and replaced; a new
/// one goes at the end of its chain. Unlike adding, updating never grows
/// the table.
///
/// # Safety
///
/// As [`hash_add_entry3`].
pub unsafe fn hash_update_entry3(
    table: *mut HashTable,
    name: *const xmlChar,
    name2: *const xmlChar,
    name3: *const xmlChar,
    userdata: *mut c_void,
    f: Option<xmlHashDeallocator>,
) -> c_int {
    if table.is_null() || name.is_null() {
        return -1;
    }
    // SAFETY: valid table, per the contract.
    let t = unsafe { &mut *table };
    let key = unsafe { compute_key(t, name, name2, name3) };
    if let Some(entry) = t.buckets[key]
        .iter_mut()
        .find(|e| unsafe { entry_matches(e, name, name2, name3) })
    {
        if let Some(dealloc) = f {
            unsafe { dealloc(entry.payload, entry.key1 as *mut xmlChar) };
        }
        entry.payload = userdata;
        return 0;
    }
    let entry = HashEntry {
        key1: unsafe { dup_key(name) },
        key2: unsafe { dup_key(name2) },
        key3: unsafe { dup_key(name3) },
        payload: userdata,
    };
    t.buckets[key].push(entry);
    t.count += 1;
    0
}

/// Look up a single-key entry (upstream `xmlHashLookup`).
///
/// # Safety
///
/// As [`hash_lookup3`].
pub unsafe fn hash_lookup(table: *mut HashTable, name: *const xmlChar) -> *mut c_void {
    unsafe { hash_lookup3(table, name, ptr::null(), ptr::null()) }
}

/// Look up a two-key entry (upstream `xmlHashLookup2`).
///
/// # Safety
///
/// As [`hash_lookup3`].
pub unsafe fn hash_lookup2(
    table: *mut HashTable,
    name: *const xmlChar,
    name2: *const xmlChar,
) -> *mut c_void {
    unsafe { hash_lookup3(table, name, name2, ptr::null()) }
}

/// Look up a three-key entry (upstream `xmlHashLookup3`); NULL when absent.
///
/// # Safety
///
/// `table` must be a valid table or NULL; each name NULL or a
/// NUL-terminated string.
pub unsafe fn hash_lookup3(
    table: *mut HashTable,
    name: *const xmlChar,
    name2: *const xmlChar,
    name3: *const xmlChar,
) -> *mut c_void {
    if table.is_null() || name.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: valid table, per the contract.
    let t = unsafe { &*table };
    let key = unsafe { compute_key(t, name, name2, name3) };
    t.buckets[key]
        .iter()
        .find(|e| unsafe { entry_matches(e, name, name2, name3) })
        .map_or(ptr::null_mut(), |e| e.payload)
}

/// The number of entries (upstream `xmlHashSize`), -1 for NULL.
pub fn hash_size(table: *mut HashTable) -> c_int {
    if table.is_null() {
        return -1;
    }
    // SAFETY: a non-NULL table is valid, per the callers' contract.
    unsafe { (*table).count as c_int }
}

/// Remove a single-key entry (upstream `xmlHashRemoveEntry`).
///
/// # Safety
///
/// As [`hash_remove_entry3`].
pub unsafe fn hash_remove_entry(
    table: *mut HashTable,
    name: *const xmlChar,
    f: Option<xmlHashDeallocator>,
) -> c_int {
    unsafe { hash_remove_entry3(table, name, ptr::null(), ptr::null(), f) }
}

/// Remove a two-key entry (upstream `xmlHashRemoveEntry2`).
///
/// # Safety
///
/// As [`hash_remove_entry3`].
pub unsafe fn hash_remove_entry2(
    table: *mut HashTable,
    name: *const xmlChar,
    name2: *const xmlChar,
    f: Option<xmlHashDeallocator>,
) -> c_int {
    unsafe { hash_remove_entry3(table, name, name2, ptr::null(), f) }
}

/// Remove a three-key entry (upstream `xmlHashRemoveEntry3`), freeing a
/// non-NULL payload with `f`. Returns 0, or -1 when absent.
///
/// The rest of the chain keeps its order: removing a head moves its
/// successor into the bucket, as upstream's `memcpy` does.
///
/// # Safety
///
/// As [`hash_lookup3`].
pub unsafe fn hash_remove_entry3(
    table: *mut HashTable,
    name: *const xmlChar,
    name2: *const xmlChar,
    name3: *const xmlChar,
    f: Option<xmlHashDeallocator>,
) -> c_int {
    if table.is_null() || name.is_null() {
        return -1;
    }
    // SAFETY: valid table, per the contract.
    let t = unsafe { &mut *table };
    let key = unsafe { compute_key(t, name, name2, name3) };
    let Some(idx) = t.buckets[key]
        .iter()
        .position(|e| unsafe { entry_matches(e, name, name2, name3) })
    else {
        return -1;
    };
    let entry = t.buckets[key].remove(idx);
    t.count -= 1;
    if let Some(dealloc) = f {
        if !entry.payload.is_null() {
            unsafe { dealloc(entry.payload, entry.key1 as *mut xmlChar) };
        }
    }
    unsafe { free_keys(&entry) };
    0
}

/// Scan the table (upstream `xmlHashScan`), calling `f(payload, data, name)`
/// for each entry with a non-NULL payload.
///
/// # Safety
///
/// As [`hash_scan_full`].
pub unsafe fn hash_scan(table: *mut HashTable, f: Option<xmlHashScanner>, data: *mut c_void) {
    struct Stub {
        f: xmlHashScanner,
        data: *mut c_void,
    }
    /// Upstream `stubHashScannerFull`.
    unsafe extern "C" fn stub(
        payload: *mut c_void,
        data: *mut c_void,
        name: *const xmlChar,
        _name2: *const xmlChar,
        _name3: *const xmlChar,
    ) {
        // SAFETY: `data` is the `Stub` below, alive for the scan.
        let s = unsafe { &*(data as *const Stub) };
        unsafe { (s.f)(payload, s.data, name) };
    }
    let Some(f) = f else { return };
    let mut s = Stub { f, data };
    unsafe { hash_scan_full(table, Some(stub), (&raw mut s).cast()) };
}

/// Scan the table (upstream `xmlHashScanFull`), calling
/// `f(payload, data, name, name2, name3)` for each entry with a non-NULL
/// payload, in bucket order and chain order.
///
/// The callback may change the table, as php-dom's entity unlinking does
/// (`xmlHashRemoveEntry` on the entry scanned). As upstream, a change made
/// while a bucket's head is scanned rescans that bucket's head, now its old
/// successor, unless the bucket became empty; one made at a later entry
/// goes on with the entry that followed it.
///
/// # Safety
///
/// `table` must be a valid table or NULL; `f` must be safe to call with
/// `data`. A callback must not free the table.
pub unsafe fn hash_scan_full(
    table: *mut HashTable,
    f: Option<xmlHashScannerFull>,
    data: *mut c_void,
) {
    if table.is_null() {
        return;
    }
    let Some(f) = f else { return };
    let mut i = 0;
    loop {
        // Re-read the table each step: the callback may have changed it.
        // SAFETY: valid table, per the contract; no reference is held
        // across the callback.
        let size = unsafe { (*table).buckets.len() };
        if i >= size {
            break;
        }
        let mut j = 0;
        loop {
            let (payload, keys, next, nb) = {
                let t = unsafe { &*table };
                let Some(e) = t.buckets[i].get(j) else { break };
                let next = t.buckets[i].get(j + 1).map(|n| (n.key1, n.key2, n.key3));
                (e.payload, (e.key1, e.key2, e.key3), next, t.count)
            };
            if !payload.is_null() {
                unsafe { f(payload, data, keys.0, keys.1, keys.2) };
            }
            let t = unsafe { &*table };
            if i >= t.buckets.len() {
                break;
            }
            if nb == t.count {
                j += 1;
            } else if j == 0 {
                // The head's bucket: done if it emptied, else its head is
                // scanned again (upstream `iter = &(table->table[i])`).
            } else {
                // Upstream goes on with the `next` it saved; find where
                // that entry is now.
                match next {
                    Some(n) => match t.buckets[i].iter().position(|e| same_entry(e, n)) {
                        Some(p) => j = p,
                        None => break,
                    },
                    None => break,
                }
            }
        }
        i += 1;
    }
}

/// Copy the table (upstream `xmlHashCopy`), copying each payload with `f`.
///
/// The copy is a new table of the same size, with its own seed; the entries
/// are added in scan order. NULL without a copier, as upstream.
///
/// # Safety
///
/// `table` must be a valid table or NULL; `f` must be safe to call on each
/// payload.
pub unsafe fn hash_copy(table: *mut HashTable, f: Option<xmlHashCopier>) -> *mut HashTable {
    if table.is_null() {
        return ptr::null_mut();
    }
    let Some(f) = f else {
        return ptr::null_mut();
    };
    // SAFETY: valid table, per the contract.
    let t = unsafe { &*table };
    let ret = hash_create(t.buckets.len() as c_int);
    for bucket in &t.buckets {
        for e in bucket {
            let payload = unsafe { f(e.payload, e.key1) };
            unsafe { hash_add_entry3(ret, e.key1, e.key2, e.key3, payload) };
        }
    }
    // `ret->nbElems = table->nbElems`.
    unsafe { (*ret).count = t.count };
    ret
}

// ═══════════════════════════════════════════════════════════════════════════════
// Helper Functions
// ═══════════════════════════════════════════════════════════════════════════════

/// Upstream `xmlStrEqual`: byte equality of two strings, NULL equal only to
/// NULL.
fn keys_equal(a: *const xmlChar, b: *const xmlChar) -> bool {
    if a.is_null() && b.is_null() {
        return true;
    }
    if a.is_null() || b.is_null() {
        return false;
    }
    if a == b {
        return true;
    }
    let mut i = 0;
    loop {
        // SAFETY: Both are null-terminated strings.
        let ca = unsafe { *a.add(i) };
        let cb = unsafe { *b.add(i) };
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// Key copies made by this thread's tables and not yet freed.
        pub(super) static KEYS_LIVE: Cell<isize> = const { Cell::new(0) };
    }

    /// Allocate a NUL-terminated xmlChar key buffer with the libxml2 allocator.
    ///
    /// # Safety
    ///
    /// - `s` must be a valid string; the returned pointer is
    ///   allocator-owned and valid for `bytes.len() + 1` bytes, or NULL on
    ///   allocation failure.
    fn c_str(s: &str) -> *const xmlChar {
        let bytes = s.as_bytes();
        let buf = unsafe { allocator::xmlMallocImpl(bytes.len() + 1) as *mut u8 };
        if !buf.is_null() {
            unsafe {
                ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len());
                *buf.add(bytes.len()) = 0;
            }
        }
        buf as *const xmlChar
    }

    /// Create and free a hash table.
    ///
    /// # Safety
    ///
    /// - `table` is non-NULL (asserted) and valid until freed with
    ///   `hash_free`, which must be called exactly once.
    #[test]
    fn test_hash_create_free() {
        unsafe {
            let table = hash_create(16);
            assert!(!table.is_null());
            hash_free(table, None);
        }
    }

    /// Add, look up and reject a duplicate key in a hash table.
    ///
    /// # Safety
    ///
    /// - `table` is non-NULL (asserted); `key` is a valid NUL-terminated
    ///   string allocated by `c_str` and stays valid until `hash_free`;
    ///   `value` points to a stack `c_int` alive for the whole test;
    ///   `hash_free` releases the table exactly once.
    #[test]
    fn test_hash_add_lookup() {
        unsafe {
            let table = hash_create(16);
            let key = c_str("key1");
            let value = &mut 42 as *mut c_int as *mut c_void;

            let result = hash_add_entry(table, key, value);
            assert_eq!(result, 0);

            let found = hash_lookup(table, key);
            assert_eq!(found, value);
            assert_eq!(*(found as *mut c_int), 42);

            // Duplicate key should fail
            let result2 = hash_add_entry(table, key, &mut 99 as *mut c_int as *mut c_void);
            assert_eq!(result2, -1);

            hash_free(table, None);
        }
    }

    /// Looking up a missing key returns NULL.
    ///
    /// # Safety
    ///
    /// - `table` is non-NULL (asserted); the lookup key is a valid
    ///   NUL-terminated string valid for the call; `hash_free` releases
    ///   the table exactly once.
    #[test]
    fn test_hash_lookup_not_found() {
        unsafe {
            let table = hash_create(16);
            let found = hash_lookup(table, c_str("nonexistent"));
            assert!(found.is_null());
            hash_free(table, None);
        }
    }

    /// Remove an entry and check that a second removal fails.
    ///
    /// # Safety
    ///
    /// - `table` is non-NULL (asserted); `key` is a valid NUL-terminated
    ///   string valid for the calls; `value` stays alive until `hash_free`
    ///   releases the table exactly once.
    #[test]
    fn test_hash_remove_entry() {
        unsafe {
            let table = hash_create(16);
            let key = c_str("remove_me");
            let value = &mut 42 as *mut c_int as *mut c_void;

            hash_add_entry(table, key, value);
            assert_eq!(hash_size(table), 1);

            let result = hash_remove_entry(table, key, None);
            assert_eq!(result, 0);
            assert_eq!(hash_size(table), 0);

            // Removing again should fail
            let result2 = hash_remove_entry(table, key, None);
            assert_eq!(result2, -1);

            hash_free(table, None);
        }
    }

    /// Update an entry's payload and verify the new value is returned.
    ///
    /// # Safety
    ///
    /// - `table` is non-NULL (asserted); `key` is a valid NUL-terminated
    ///   string; `val1`/`val2` point to stack `c_int`s alive for the test;
    ///   `hash_free` releases the table exactly once.
    #[test]
    fn test_hash_update_entry() {
        unsafe {
            let table = hash_create(16);
            let key = c_str("update_key");
            let val1 = &mut 1 as *mut c_int as *mut c_void;
            let val2 = &mut 2 as *mut c_int as *mut c_void;

            hash_update_entry(table, key, val1, None);
            assert_eq!(hash_lookup(table, key), val1);

            hash_update_entry(table, key, val2, None);
            assert_eq!(hash_lookup(table, key), val2);

            hash_free(table, None);
        }
    }

    /// Look up an entry keyed by two strings.
    ///
    /// # Safety
    ///
    /// - `table` is non-NULL (asserted); both key strings are valid
    ///   NUL-terminated strings valid for the calls; `value` is a stack
    ///   `c_int` alive for the test; `hash_free` releases the table
    ///   exactly once.
    #[test]
    fn test_hash_two_key_lookup() {
        unsafe {
            let table = hash_create(16);
            let key1 = c_str("ns");
            let key2 = c_str("local");
            let value = &mut 42 as *mut c_int as *mut c_void;

            hash_add_entry2(table, key1, key2, value);
            let found = hash_lookup2(table, key1, key2);
            assert_eq!(found, value);

            // Wrong second key should not find
            let not_found = hash_lookup2(table, key1, c_str("wrong"));
            assert!(not_found.is_null());

            hash_free(table, None);
        }
    }

    /// Look up an entry keyed by three strings.
    ///
    /// # Safety
    ///
    /// - `table` is non-NULL (asserted); all three key strings are valid
    ///   NUL-terminated strings valid for the calls; `value` is a stack
    ///   `c_int` alive for the test; `hash_free` releases the table
    ///   exactly once.
    #[test]
    fn test_hash_three_key_lookup() {
        unsafe {
            let table = hash_create(16);
            let k1 = c_str("a");
            let k2 = c_str("b");
            let k3 = c_str("c");
            let value = &mut 42 as *mut c_int as *mut c_void;

            hash_add_entry3(table, k1, k2, k3, value);
            let found = hash_lookup3(table, k1, k2, k3);
            assert_eq!(found, value);

            hash_free(table, None);
        }
    }

    /// Count entries as keys are added.
    ///
    /// # Safety
    ///
    /// - `table` is non-NULL (asserted); each `c_str` key is a valid
    ///   NUL-terminated string valid until `hash_free` releases the table
    ///   exactly once; NULL payloads are accepted.
    #[test]
    fn test_hash_size() {
        unsafe {
            let table = hash_create(16);
            assert_eq!(hash_size(table), 0);

            hash_add_entry(table, c_str("a"), ptr::null_mut());
            assert_eq!(hash_size(table), 1);

            hash_add_entry(table, c_str("b"), ptr::null_mut());
            assert_eq!(hash_size(table), 2);

            hash_add_entry(table, c_str("c"), ptr::null_mut());
            assert_eq!(hash_size(table), 3);

            hash_free(table, None);
        }
    }

    /// NULL table/key arguments must be tolerated without crashing.
    ///
    /// # Safety
    ///
    /// - `hash_lookup`, `hash_size` and `hash_free` handle NULL table
    ///   pointers as documented no-ops; no pointer is dereferenced.
    #[test]
    fn test_hash_null_handling() {
        unsafe {
            assert!(hash_lookup(ptr::null_mut(), ptr::null()).is_null());
            assert_eq!(hash_size(ptr::null_mut()), -1);
            hash_free(ptr::null_mut(), None); // Should not crash
        }
    }

    /// A non-NULL payload: the scanners skip NULL ones, as upstream.
    const PAYLOAD: *mut c_void = 1 as *mut c_void;

    /// Add `names` to `t` in order, each with [`PAYLOAD`].
    unsafe fn add_names(t: *mut HashTable, names: &[String]) {
        for n in names {
            let c = std::ffi::CString::new(n.as_str()).unwrap();
            assert_eq!(
                unsafe { hash_add_entry(t, c.as_ptr().cast(), PAYLOAD) },
                0,
                "{n}"
            );
        }
    }

    /// Scanner collecting each entry's first name.
    unsafe extern "C" fn collect_names(
        _payload: *mut c_void,
        data: *mut c_void,
        name: *const xmlChar,
    ) {
        let out = unsafe { &mut *data.cast::<Vec<String>>() };
        let name = unsafe { std::ffi::CStr::from_ptr(name.cast()) };
        out.push(name.to_string_lossy().into_owned());
    }

    /// The names of `t` in scan order.
    unsafe fn scan_names(t: *mut HashTable) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        unsafe { hash_scan(t, Some(collect_names), (&raw mut out).cast()) };
        out
    }

    fn owned(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    /// The scan order of 2.9.14 for a given seed. The seed and the order are
    /// php8.5's (libxml2 2.9.14), read with gdb at the `xmlHashScan` of
    /// `DOMDocumentType::$entities` for a DTD declaring these entities in
    /// this order.
    #[test]
    fn test_scan_order_is_2_9_14_for_the_seed_of_c() {
        let mut names: Vec<String> = (0..40).map(|i| format!("ent{i}")).collect();
        names.extend(owned(&[
            "a", "b", "c", "dd", "e", "f", "copy", "nbsp", "x:y",
        ]));
        let expected = "ent24 ent22 ent20 ent13 ent33 ent31 ent18 ent17 copy ent1 ent23 \
            ent27 ent28 ent5 ent34 ent0 ent38 ent37 x:y b a ent30 ent4 ent6 ent9 c ent15 \
            ent19 nbsp ent11 ent25 ent7 f ent21 ent35 ent29 ent39 ent36 ent14 ent16 dd ent8 \
            ent3 ent10 ent32 ent12 ent2 ent26 e";
        unsafe {
            let t = hash_create_seeded(0, 158_468_059);
            assert_eq!((*t).buckets.len(), 256);
            add_names(t, &names);
            assert_eq!(scan_names(t).join(" "), expected);
            hash_free(t, None);
        }
    }

    /// Growth as 2.9.14's: 3000 entities grow the 256 buckets to 2048, and
    /// the scan order is php8.5's for the same seed (read as above; the
    /// FNV-1a digest is of the names joined by spaces).
    #[test]
    fn test_growth_order_is_2_9_14_for_the_seed_of_c() {
        let names: Vec<String> = (0..3000).map(|i| format!("n{i}")).collect();
        unsafe {
            let t = hash_create_seeded(0, 617_289_614);
            add_names(t, &names);
            assert_eq!((*t).buckets.len(), 2048);
            assert_eq!(hash_size(t), 3000);
            let order = scan_names(t).join(" ");
            assert!(
                order.starts_with("n664 n1377 n1967 n734 n851 n415 n2739 n2954 n2973 n520"),
                "{}",
                &order[..80]
            );
            assert_eq!(order.len(), 16889);
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for b in order.bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
            assert_eq!(h, 0x2ea9_c454_60ad_3bed);
            // Every entry is still found after the growth.
            for n in &names {
                let c = std::ffi::CString::new(n.as_str()).unwrap();
                assert_eq!(hash_lookup(t, c.as_ptr().cast()), PAYLOAD, "{n}");
            }
            hash_free(t, None);
        }
    }

    /// The table and the visits of a scan whose callback may remove entries.
    struct Unlinking {
        table: *mut HashTable,
        visits: Vec<String>,
        /// `(when visiting, remove)`; `None` removes the entry visited.
        remove: Option<(&'static str, &'static str)>,
    }

    unsafe extern "C" fn unlinking_scanner(
        _payload: *mut c_void,
        data: *mut c_void,
        name: *const xmlChar,
    ) {
        let u = unsafe { &mut *data.cast::<Unlinking>() };
        let visited = unsafe { std::ffi::CStr::from_ptr(name.cast()) }
            .to_string_lossy()
            .into_owned();
        u.visits.push(visited.clone());
        let target = match u.remove {
            None => Some(visited),
            Some((when, what)) => (when == visited).then(|| what.to_owned()),
        };
        if let Some(target) = target {
            let c = std::ffi::CString::new(target).unwrap();
            unsafe { hash_remove_entry(u.table, c.as_ptr().cast(), None) };
        }
    }

    /// A callback removing the entry it is given, as php-dom's
    /// `unlink_entity_scanner` does, sees every entry once and leaves the
    /// table empty: heads and chain entries alike (one bucket holds a whole
    /// chain; 256 buckets hold heads).
    #[test]
    fn test_scan_survives_removing_the_scanned_entry() {
        for size in [1, 0] {
            let names: Vec<String> = (0..50).map(|i| format!("k{i}")).collect();
            unsafe {
                let t = hash_create_seeded(size, 12_345);
                add_names(t, &names);
                let before = scan_names(t);
                let mut u = Unlinking {
                    table: t,
                    visits: Vec::new(),
                    remove: None,
                };
                hash_scan(t, Some(unlinking_scanner), (&raw mut u).cast());
                assert_eq!(u.visits, before, "size {size}");
                assert_eq!(hash_size(t), 0, "size {size}");
                assert!(scan_names(t).is_empty());
                hash_free(t, None);
            }
        }
    }

    /// 2.9.14's xmlHashScanFull rescans a bucket's head when the callback
    /// changed the table while at that head, even when it removed another
    /// entry; at a later entry it goes on with the one that followed it.
    #[test]
    fn test_scan_after_a_change_goes_on_as_2_9_14() {
        unsafe {
            let t = hash_create_seeded(1, 1);
            add_names(t, &owned(&["a", "b", "c"]));
            let mut u = Unlinking {
                table: t,
                visits: Vec::new(),
                remove: Some(("a", "c")),
            };
            hash_scan(t, Some(unlinking_scanner), (&raw mut u).cast());
            assert_eq!(u.visits, owned(&["a", "a", "b"]));
            hash_free(t, None);

            let t = hash_create_seeded(1, 1);
            add_names(t, &owned(&["a", "b", "c", "d"]));
            let mut u = Unlinking {
                table: t,
                visits: Vec::new(),
                remove: Some(("b", "a")),
            };
            hash_scan(t, Some(unlinking_scanner), (&raw mut u).cast());
            assert_eq!(u.visits, owned(&["a", "b", "c", "d"]));
            hash_free(t, None);
        }
    }

    /// Removal keeps the rest of a chain in order, a removed head's
    /// successor taking its place.
    #[test]
    fn test_remove_keeps_the_chain_order() {
        unsafe {
            let t = hash_create_seeded(1, 7);
            add_names(t, &owned(&["a", "b", "c", "d"]));
            assert_eq!(hash_remove_entry(t, c"a".as_ptr().cast(), None), 0);
            assert_eq!(scan_names(t), owned(&["b", "c", "d"]));
            assert_eq!(hash_remove_entry(t, c"c".as_ptr().cast(), None), 0);
            assert_eq!(scan_names(t), owned(&["b", "d"]));
            add_names(t, &owned(&["a"]));
            assert_eq!(scan_names(t), owned(&["b", "d", "a"]));
            hash_free(t, None);
        }
    }

    /// A dictionary table owns copies of its keys and frees them: on
    /// removal and with the table. (The copies used to be made and never
    /// freed.)
    #[test]
    fn test_dict_tables_free_their_keys() {
        unsafe {
            let live = KEYS_LIVE.with(Cell::get);
            let t = hash_create_dict(0, ptr::null_mut());
            for (a, b) in [(c"x", c"1"), (c"y", c"2"), (c"z", c"3")] {
                assert_eq!(
                    hash_add_entry2(t, a.as_ptr().cast(), b.as_ptr().cast(), PAYLOAD),
                    0
                );
            }
            assert_eq!(hash_update_entry(t, c"w".as_ptr().cast(), PAYLOAD, None), 0);
            assert_eq!(KEYS_LIVE.with(Cell::get) - live, 7);
            assert_eq!(
                hash_remove_entry2(t, c"y".as_ptr().cast(), c"2".as_ptr().cast(), None),
                0
            );
            assert_eq!(KEYS_LIVE.with(Cell::get) - live, 5);
            hash_free(t, None);
            assert_eq!(KEYS_LIVE.with(Cell::get), live);
        }
    }

    unsafe extern "C" fn copy_payload(payload: *mut c_void, _name: *const xmlChar) -> *mut c_void {
        payload
    }

    /// xmlHashCopy: every entry, same size and count; NULL without a copier.
    #[test]
    fn test_copy_as_2_9_14() {
        unsafe {
            let t = hash_create_seeded(0, 99);
            let names: Vec<String> = (0..20).map(|i| format!("c{i}")).collect();
            add_names(t, &names);
            assert!(hash_copy(t, None).is_null());
            let c = hash_copy(t, Some(copy_payload));
            assert_eq!((*c).buckets.len(), 256);
            assert_eq!(hash_size(c), 20);
            let mut got = scan_names(c);
            got.sort();
            let mut want = names.clone();
            want.sort();
            assert_eq!(got, want);
            hash_free(c, None);
            hash_free(t, None);
        }
    }

    /// Payload deallocation in hash_free skips NULL payloads, as upstream.
    #[test]
    fn test_free_skips_null_payloads() {
        static FREED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        unsafe extern "C" fn count(_p: *mut c_void, _n: *mut xmlChar) {
            FREED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        unsafe {
            let t = hash_create_seeded(0, 3);
            hash_add_entry(t, c"p".as_ptr().cast(), PAYLOAD);
            hash_add_entry(t, c"q".as_ptr().cast(), ptr::null_mut());
            hash_free(t, Some(count));
        }
        assert_eq!(FREED.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
}
