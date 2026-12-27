// Derived from php-src Zend/zend_alloc.c. Similarity metric to original: 0%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Huge blocks on mappings of their own, as `zend_mm` keeps them
//! (`zend_mm_alloc_huge`, `zend_mm_realloc_huge`, `zend_mm_free_huge`),
//! made, grown and given back with the system calls `zend_mm` makes, in
//! its order, so that a block lands where php-src's would and grows in
//! place exactly when php-src's can.
//!
//! A block above `ZEND_MM_MAX_LARGE_SIZE` gets an anonymous mapping of its
//! page-rounded size, aligned to a chunk ([`chunk_alloc`], as
//! `zend_mm_chunk_alloc_int`), which is released when the block is freed
//! (`zend_mm_chunk_free` unmaps it). A block that shrinks gives its tail
//! back (`zend_mm_chunk_truncate`). One that grows stays where it is if
//! the pages after it are free ([`grow_in_place`]: `zend_mm_chunk_extend`,
//! `mremap()` without `MREMAP_MAYMOVE`); otherwise it moves to a new block
//! (`zend_mm_realloc_slow`), which
//! [`CountingAlloc`](crate::CountingAlloc) does, since that move checks the
//! memory limit for the whole new block where growing in place checks the
//! growth alone. Which of the two happens depends on where the kernel put
//! the block and the mappings made since: the free pages a chunk-aligned
//! block leaves after it, and the blocks freed above it, are php-src's.
//! (So `$a[] = $i` past an 8M limit stops where php-src's does: the step
//! to 4 MiB moves the block and is refused whole.)
//!
//! Only the physical blocks live here: the accounting of huge blocks
//! (their page-rounded charge, their list node, the limit) is
//! [`CountingAlloc`](crate::CountingAlloc)'s, which serves every layout
//! [`serves`] accepts from these functions and every other one from its
//! inner allocator, so a block always returns to where it came from.
//!
//! `zend_mm` finds the heap of a huge block in that heap's `huge_list`.
//! Here a block of an allocator other than [`GLOBAL`](crate::GLOBAL) (a
//! PHP thread's own, `threads.rs`) is recorded with its allocator in a
//! static table ([`owner`]); a block the table does not hold is
//! `GLOBAL`'s, as every block is while no thread is attached. The table
//! takes no memory of the request's and makes no mapping, which would move
//! the blocks that follow.

use std::alloc::Layout;

use crate::limit::{MAX_LARGE_SIZE, PAGE_SIZE};

/// Whether a block of `layout` gets a mapping of its own: a huge size
/// with an alignment that a page start satisfies.
#[inline]
pub(crate) fn serves(layout: Layout) -> bool {
    cfg!(target_os = "linux") && layout.size() > MAX_LARGE_SIZE && layout.align() <= PAGE_SIZE
}

/// The length of the mapping for a block of `size` bytes: `size` rounded
/// up to whole pages (`ZEND_MM_ALIGNED_SIZE_EX(size, REAL_PAGE_SIZE)`), or
/// `None` past the address space.
#[inline]
fn mapping_len(size: usize) -> Option<usize> {
    size.checked_next_multiple_of(PAGE_SIZE)
}

/// The address of [`GLOBAL`](crate::GLOBAL), the allocator of every huge
/// block the owner table does not hold.
#[inline]
fn global_owner() -> usize {
    std::ptr::from_ref(&crate::GLOBAL).addr()
}

#[cfg(target_os = "linux")]
mod sys {
    use crate::limit::{CHUNK_SIZE, PAGE_SIZE};

    /// `zend_mm_mmap`: a new anonymous mapping of `len` bytes where the
    /// kernel puts it, or null.
    ///
    /// # Safety
    ///
    /// `len` is a non-zero multiple of the page size.
    pub(super) unsafe fn mmap(len: usize) -> *mut u8 {
        // SAFETY: an anonymous private mapping at an address the kernel
        // picks touches no existing memory.
        let p = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if p == libc::MAP_FAILED {
            std::ptr::null_mut()
        } else {
            p.cast()
        }
    }

    /// `zend_mm_munmap`. A failure (which needs an invalid range) leaves
    /// the pages mapped, which only leaks them.
    ///
    /// # Safety
    ///
    /// `[p, p + len)` is whole pages of mappings this module made, which
    /// nothing uses any more.
    pub(super) unsafe fn munmap(p: *mut u8, len: usize) {
        // SAFETY: the caller's.
        unsafe {
            libc::munmap(p.cast(), len);
        }
    }

    /// `zend_mm_chunk_alloc_int(len, ZEND_MM_CHUNK_SIZE)`: a zero-filled
    /// mapping of `len` bytes that starts on a chunk boundary, or null. The
    /// first try is a mapping of `len` bytes, kept if the kernel put it on
    /// a boundary; otherwise one longer by a chunk less a page, of which
    /// the pages before the first boundary and those after the block are
    /// unmapped again.
    ///
    /// # Safety
    ///
    /// `len` is a non-zero multiple of the page size.
    pub(super) unsafe fn chunk_alloc(len: usize) -> *mut u8 {
        // SAFETY: the caller's `len`.
        let p = unsafe { mmap(len) };
        if p.is_null() || p.addr().is_multiple_of(CHUNK_SIZE) {
            return p;
        }
        // SAFETY: the mapping just made, unused.
        unsafe { munmap(p, len) };
        let Some(padded) = len.checked_add(CHUNK_SIZE - PAGE_SIZE) else {
            return std::ptr::null_mut();
        };
        // SAFETY: a multiple of the page size, as `len` and the padding are.
        let mut p = unsafe { mmap(padded) };
        if p.is_null() {
            return p;
        }
        let mut alignment = CHUNK_SIZE;
        let offset = p.addr() % CHUNK_SIZE;
        if offset != 0 {
            let offset = CHUNK_SIZE - offset;
            // SAFETY: the `offset` bytes before the boundary are the start
            // of the mapping just made, page multiples since both ends are
            // page aligned; the block starts at the boundary.
            unsafe {
                munmap(p, offset);
                p = p.add(offset);
            }
            alignment -= offset;
        }
        if alignment > PAGE_SIZE {
            // SAFETY: the mapping goes on `alignment - PAGE_SIZE` bytes
            // past the block's `len`, its tail.
            unsafe { munmap(p.add(len), alignment - PAGE_SIZE) };
        }
        p
    }

    /// `zend_mm_chunk_extend`: grows the mapping of `old_len` bytes at `p`
    /// to `new_len` where it is (`mremap()` without `MREMAP_MAYMOVE`,
    /// which `zend_mm` does not use because its huge blocks must stay
    /// chunk aligned). False, with nothing changed, when the pages after
    /// it are not free.
    ///
    /// # Safety
    ///
    /// `[p, p + old_len)` is a whole mapping this module made.
    pub(super) unsafe fn extend(p: *mut u8, old_len: usize, new_len: usize) -> bool {
        // SAFETY: without `MREMAP_MAYMOVE` the mapping only grows into
        // free pages after it, or the call fails and leaves it as it was.
        let q = unsafe { libc::mremap(p.cast(), old_len, new_len, 0) };
        q != libc::MAP_FAILED
    }
}

/// The table of huge blocks that are not [`GLOBAL`](crate::GLOBAL)'s:
/// open addressing on the block address, under a spin lock (a huge block
/// is made or freed with a system call besides).
#[cfg(target_os = "linux")]
mod owners {
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};

    /// Slots: 65,536 blocks of 2 MiB or more, at least 128 GiB in use by
    /// PHP threads at once, with one slot always empty.
    pub(super) const SLOTS: usize = 1 << 16;

    static KEYS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
    static VALUES: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
    static LOCK: AtomicBool = AtomicBool::new(false);
    /// The blocks recorded: 0 lets [`get`] answer without the lock.
    static LIVE: AtomicUsize = AtomicUsize::new(0);

    struct Guard;

    impl Guard {
        fn lock() -> Self {
            while LOCK
                .compare_exchange_weak(false, true, Acquire, Relaxed)
                .is_err()
            {
                std::hint::spin_loop();
            }
            Guard
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            LOCK.store(false, Release);
        }
    }

    /// The home slot of block `p` (chunk aligned: its chunk number,
    /// Fibonacci-hashed).
    fn home(p: usize) -> usize {
        let h = ((p >> 21) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - 16);
        // The shift leaves 16 bits.
        usize::try_from(h).unwrap_or(0) & (SLOTS - 1)
    }

    /// The slot that holds `p`, or the empty slot where its probe ends.
    fn find(p: usize) -> (usize, bool) {
        let mut i = home(p);
        loop {
            match KEYS[i].load(Relaxed) {
                0 => return (i, false),
                k if k == p => return (i, true),
                _ => i = (i + 1) & (SLOTS - 1),
            }
        }
    }

    /// Records `owner` for the block at `p`; false when the table is full.
    pub(super) fn insert(p: usize, owner: usize) -> bool {
        let _g = Guard::lock();
        let (i, found) = find(p);
        if !found {
            if LIVE.load(Relaxed) + 1 >= SLOTS {
                return false;
            }
            KEYS[i].store(p, Relaxed);
            LIVE.fetch_add(1, Relaxed);
        }
        VALUES[i].store(owner, Relaxed);
        true
    }

    /// The owner recorded for `p`.
    pub(super) fn get(p: usize) -> Option<usize> {
        if LIVE.load(Acquire) == 0 {
            return None;
        }
        let _g = Guard::lock();
        match find(p) {
            (i, true) => Some(VALUES[i].load(Relaxed)),
            _ => None,
        }
    }

    /// Forgets `p`, moving back the entries its slot was in the way of
    /// (deletion without tombstones).
    pub(super) fn remove(p: usize) {
        if LIVE.load(Acquire) == 0 {
            return;
        }
        let _g = Guard::lock();
        let (mut hole, found) = find(p);
        if !found {
            return;
        }
        let mut j = hole;
        loop {
            j = (j + 1) & (SLOTS - 1);
            let k = KEYS[j].load(Relaxed);
            if k == 0 {
                break;
            }
            // Whether `k`'s home lies cyclically in (hole, j]: then it
            // stays, else the hole would cut its probe and it moves up.
            let h = home(k);
            let stays = if hole <= j {
                hole < h && h <= j
            } else {
                hole < h || h <= j
            };
            if !stays {
                KEYS[hole].store(k, Relaxed);
                VALUES[hole].store(VALUES[j].load(Relaxed), Relaxed);
                hole = j;
            }
        }
        KEYS[hole].store(0, Relaxed);
        VALUES[hole].store(0, Relaxed);
        LIVE.fetch_sub(1, Release);
    }
}

/// A new zero-filled huge block of `size` bytes (`zend_mm_chunk_alloc` of
/// a huge size, chunk aligned) charged to the allocator at address
/// `owner`, or null when no mapping can be made (or the owner table is
/// full).
///
/// # Safety
///
/// `size` is huge ([`serves`]); the block is released only with
/// [`dealloc`] or [`realloc`].
#[cfg(target_os = "linux")]
pub(crate) unsafe fn alloc(size: usize, owner: usize) -> *mut u8 {
    let Some(len) = mapping_len(size) else {
        return std::ptr::null_mut();
    };
    // SAFETY: `len` is a non-zero page multiple.
    let p = unsafe { sys::chunk_alloc(len) };
    if !p.is_null() && owner != global_owner() && !owners::insert(p.addr(), owner) {
        // SAFETY: the mapping just made, unused.
        unsafe { sys::munmap(p, len) };
        return std::ptr::null_mut();
    }
    p
}

/// The address of the allocator the huge block `p` is charged to, as
/// [`alloc`] was given it.
///
/// # Safety
///
/// `p` is a live block [`alloc`] or [`realloc`] returned.
#[cfg(target_os = "linux")]
#[inline]
pub(crate) unsafe fn owner(p: *mut u8) -> usize {
    owners::get(p.addr()).unwrap_or_else(global_owner)
}

/// Releases the huge block `p` of `size` bytes (`zend_mm_chunk_free`).
///
/// # Safety
///
/// `p` is a live block [`alloc`] or [`realloc`] returned for `size`.
#[cfg(target_os = "linux")]
pub(crate) unsafe fn dealloc(p: *mut u8, size: usize) {
    let Some(len) = mapping_len(size) else {
        return;
    };
    // Forgotten while still mapped, so that no new block at its address is
    // recorded first.
    owners::remove(p.addr());
    // SAFETY: the mapping of `len` bytes made for this block, which nothing
    // uses once its owner frees it.
    unsafe { sys::munmap(p, len) };
}

/// Grows the huge block `p` of `old_size` bytes to `new_size` where it
/// is, if the pages after it are free (`zend_mm_chunk_extend`); false,
/// with nothing changed, if not. True at once when the page count does
/// not grow.
///
/// # Safety
///
/// `p` is a live block [`alloc`] or [`realloc`] returned for `old_size`;
/// `new_size` is huge ([`serves`]).
#[cfg(target_os = "linux")]
pub(crate) unsafe fn grow_in_place(p: *mut u8, old_size: usize, new_size: usize) -> bool {
    let (Some(old_len), Some(new_len)) = (mapping_len(old_size), mapping_len(new_size)) else {
        return false;
    };
    // SAFETY: the block's whole mapping.
    new_len <= old_len || unsafe { sys::extend(p, old_len, new_len) }
}

/// Resizes the huge block `p` of `old_size` bytes to the huge `new_size`,
/// keeping its contents: the same pointer when the page count does not
/// grow (the tail given back, `zend_mm_chunk_truncate`) or the pages after
/// it are free ([`grow_in_place`]), else a new block of `owner` (its
/// [`alloc`]) with the bytes copied and `p` released. Null, with `p`
/// untouched, when no new block can be made. The accounting's moves go
/// through [`CountingAlloc`](crate::CountingAlloc), which checks the limit
/// for the new block first; this serves the blocks it does not count.
///
/// # Safety
///
/// `p` is a live block [`alloc`] or [`realloc`] returned for `old_size`,
/// charged to `owner`; `new_size` is huge ([`serves`]). On success `p` is
/// no longer valid unless returned.
#[cfg(target_os = "linux")]
pub(crate) unsafe fn realloc(
    p: *mut u8,
    old_size: usize,
    new_size: usize,
    owner: usize,
) -> *mut u8 {
    let (Some(old_len), Some(new_len)) = (mapping_len(old_size), mapping_len(new_size)) else {
        return std::ptr::null_mut();
    };
    if new_len < old_len {
        // SAFETY: the pages past `new_len` are the block's tail, which the
        // caller gives up.
        unsafe { sys::munmap(p.add(new_len), old_len - new_len) };
        return p;
    }
    // SAFETY: the caller's block.
    if unsafe { grow_in_place(p, old_size, new_size) } {
        return p;
    }
    // SAFETY: `new_size` is huge; the new block is the caller's.
    let q = unsafe { alloc(new_size, owner) };
    if !q.is_null() {
        // SAFETY: two live distinct mappings, each at least `old_size`
        // long; then the old block is released.
        unsafe {
            std::ptr::copy_nonoverlapping(p, q, old_size);
            dealloc(p, old_size);
        }
    }
    q
}

#[cfg(not(target_os = "linux"))]
pub(crate) unsafe fn alloc(_size: usize, _owner: usize) -> *mut u8 {
    unreachable!("huge mappings are made on Linux only (`serves`)")
}

#[cfg(not(target_os = "linux"))]
pub(crate) unsafe fn owner(_p: *mut u8) -> usize {
    unreachable!("huge mappings are made on Linux only (`serves`)")
}

#[cfg(not(target_os = "linux"))]
pub(crate) unsafe fn dealloc(_p: *mut u8, _size: usize) {
    unreachable!("huge mappings are made on Linux only (`serves`)")
}

#[cfg(not(target_os = "linux"))]
pub(crate) unsafe fn grow_in_place(_p: *mut u8, _old_size: usize, _new_size: usize) -> bool {
    unreachable!("huge mappings are made on Linux only (`serves`)")
}

#[cfg(not(target_os = "linux"))]
pub(crate) unsafe fn realloc(
    _p: *mut u8,
    _old_size: usize,
    _new_size: usize,
    _owner: usize,
) -> *mut u8 {
    unreachable!("huge mappings are made on Linux only (`serves`)")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::limit::CHUNK_SIZE;

    const M: usize = 1 << 20;

    #[test]
    fn serves_huge_page_aligned_layouts_only() {
        let at = |size, align| serves(Layout::from_size_align(size, align).expect("layout"));
        assert!(!at(MAX_LARGE_SIZE, 8));
        assert!(at(MAX_LARGE_SIZE + 1, 8));
        assert!(at(8 * M, PAGE_SIZE));
        assert!(
            !at(8 * M, 2 * M),
            "a chunk-aligned block stays with the inner allocator"
        );
    }

    #[test]
    fn grows_and_shrinks_keeping_the_bytes() {
        // SAFETY: each block is used within its size and released once.
        unsafe {
            let p = alloc(3 * M, 0x1234_5678);
            assert!(!p.is_null());
            assert_eq!(p.addr() % CHUNK_SIZE, 0, "chunk aligned");
            assert_eq!(owner(p), 0x1234_5678);
            assert_eq!(*p.add(3 * M - 1), 0, "zero-filled");
            *p = 7;
            *p.add(3 * M - 101) = 9;
            assert_eq!(
                realloc(p, 3 * M, 3 * M - 100, 0x1234_5678),
                p,
                "same page count: in place"
            );
            let q = realloc(p, 3 * M - 100, 40 * M, 0x1234_5678);
            assert!(!q.is_null());
            assert_eq!((*q, *q.add(3 * M - 101), *q.add(40 * M - 1)), (7, 9, 0));
            assert_eq!(owner(q), 0x1234_5678, "the owner goes with the block");
            let r = realloc(q, 40 * M, 3 * M, 0x1234_5678);
            assert_eq!(r, q, "a shrink gives the tail back in place");
            assert_eq!((*r, *r.add(3 * M - 101)), (7, 9));
            dealloc(r, 3 * M);
        }
    }

    #[test]
    fn global_blocks_are_not_recorded() {
        // SAFETY: the block is used within its size and released once.
        unsafe {
            let p = alloc(3 * M, global_owner());
            assert!(!p.is_null());
            assert_eq!(owners::get(p.addr()), None);
            assert_eq!(owner(p), global_owner());
            dealloc(p, 3 * M);
        }
    }

    #[test]
    fn grows_in_place_only_into_free_pages() {
        // The tests beside this one map and unmap pages too. Where one of them
        // has the page after the block, or takes it in between, nothing can
        // be said: the next block is tried, elsewhere, as this one is kept.
        let mut kept = Vec::new();
        let grown = (0..50).any(|_| {
            // SAFETY: the block is used within its size and released once; the
            // guard page is a mapping of this test's own.
            unsafe {
                let p = alloc(3 * M, global_owner());
                assert!(!p.is_null());
                let after = p.add(3 * M);
                let guard = libc::mmap(
                    after.cast(),
                    PAGE_SIZE,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE,
                    -1,
                    0,
                );
                assert!(grow_in_place(p, 3 * M, 3 * M), "no new page");
                if guard == libc::MAP_FAILED {
                    kept.push((p, 3 * M));
                    return false;
                }
                assert_eq!(guard.cast(), after);
                assert!(
                    !grow_in_place(p, 3 * M, 3 * M + 1),
                    "the next page is taken"
                );
                libc::munmap(guard, PAGE_SIZE);
                let grown = grow_in_place(p, 3 * M, 3 * M + 1);
                kept.push((p, 3 * M + usize::from(grown)));
                grown
            }
        });
        for (p, size) in kept {
            // SAFETY: the block is this test's, of that size, released once.
            unsafe { dealloc(p, size) };
        }
        assert!(grown, "one page more fits where the next page is free");
    }

    #[test]
    fn the_owner_table_keeps_colliding_blocks_apart() {
        // Blocks a multiple of the table size apart in chunks share a home
        // slot; addresses far above any real mapping, never dereferenced.
        let base = 1usize << 46;
        let step = owners::SLOTS << 21;
        let keys: Vec<usize> = (0..5).map(|i| base + i * step).collect();
        for (n, &k) in keys.iter().enumerate() {
            assert!(owners::insert(k, 100 + n));
        }
        for (n, &k) in keys.iter().enumerate() {
            assert_eq!(owners::get(k), Some(100 + n));
        }
        owners::remove(keys[1]);
        assert_eq!(owners::get(keys[1]), None);
        for (n, &k) in keys.iter().enumerate().filter(|&(n, _)| n != 1) {
            assert_eq!(owners::get(k), Some(100 + n), "found past the removed slot");
        }
        for &k in &keys {
            owners::remove(k);
        }
        assert!(keys.iter().all(|&k| owners::get(k).is_none()));
    }

    #[test]
    fn mapping_len_rounds_to_pages() {
        assert_eq!(mapping_len(MAX_LARGE_SIZE + 1), Some(2 * M));
        assert_eq!(mapping_len(2 * M + 1), Some(2 * M + PAGE_SIZE));
        assert_eq!(mapping_len(usize::MAX), None);
    }
}
