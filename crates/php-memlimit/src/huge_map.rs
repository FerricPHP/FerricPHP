// Derived from php-src Zend/zend_alloc.c. Similarity metric to original: 0%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Huge blocks on mappings of their own, as `zend_mm` keeps them
//! (`zend_mm_alloc_huge`, `zend_mm_realloc_huge`, `zend_mm_free_huge`).
//!
//! A block above `ZEND_MM_MAX_LARGE_SIZE` gets an anonymous mapping of its
//! page-rounded size, which is released when the block is freed
//! (`zend_mm_chunk_free` unmaps it). A huge block that grows or shrinks
//! keeps its contents where they are: `zend_mm_chunk_extend` grows it in
//! place with `mremap()`, and `zend_mm_chunk_truncate` gives its tail back.
//! Here `mremap()` may also move the mapping, which `zend_mm` does not
//! allow only because its huge blocks must stay aligned to a chunk; the
//! page tables move, the bytes are not copied. So a string that `.=`
//! grows by exactly the bytes it needs (`zend_string_extend`) costs no
//! copy per growth past 2 MiB, as in C.
//!
//! Only the physical blocks live here: the accounting of huge blocks
//! (their page-rounded charge, their list node, the limit) is
//! [`CountingAlloc`](crate::CountingAlloc)'s, which serves every layout
//! [`serves`] accepts from these functions and every other one from its
//! inner allocator, so a block always returns to where it came from.
//!
//! `zend_mm` finds the heap of a huge block in that heap's `huge_list`;
//! here the mapping starts with a page of its own ([`HEAD`]) that holds
//! the allocator the block is charged to ([`owner`]), which a free on
//! another thread needs. The page is never handed out, and moves with the
//! block.

use std::alloc::Layout;

use crate::limit::{MAX_LARGE_SIZE, PAGE_SIZE};

/// Whether a block of `layout` gets a mapping of its own: a huge size
/// with an alignment that a page start satisfies.
#[inline]
pub(crate) fn serves(layout: Layout) -> bool {
    cfg!(target_os = "linux") && layout.size() > MAX_LARGE_SIZE && layout.align() <= PAGE_SIZE
}

/// The page before a block, which holds its [`owner`].
pub(crate) const HEAD: usize = PAGE_SIZE;

/// The length of the mapping for a block of `size` bytes: [`HEAD`] and
/// `size` rounded up to whole pages (`ZEND_MM_ALIGNED_SIZE_EX(size,
/// REAL_PAGE_SIZE)`), or `None` past the address space.
#[inline]
fn mapping_len(size: usize) -> Option<usize> {
    size.checked_next_multiple_of(PAGE_SIZE)?.checked_add(HEAD)
}

/// A new zero-filled huge block of `size` bytes (`zend_mm_chunk_alloc` of
/// a huge size) charged to the allocator at address `owner`, or null when
/// no mapping can be made.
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
    // SAFETY: an anonymous private mapping at an address the kernel picks
    // touches no existing memory.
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
        return std::ptr::null_mut();
    }
    let base = p.cast::<u8>();
    // SAFETY: the mapping is `HEAD` + at least one page long and page
    // aligned, so its first word is writable (and aligned).
    unsafe {
        base.cast::<usize>().write_unaligned(owner);
        base.add(HEAD)
    }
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
    // SAFETY: the block's mapping starts `HEAD` bytes before it, with the
    // owner in its first word.
    unsafe { p.sub(HEAD).cast::<usize>().read_unaligned() }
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
    // SAFETY: the mapping of `len` bytes made for this block starts `HEAD`
    // bytes before it, and nothing uses it once its owner frees it. A
    // failure (which needs an invalid range) leaves the mapping in place,
    // which only leaks it.
    unsafe {
        libc::munmap(p.sub(HEAD).cast(), len);
    }
}

/// Resizes the huge block `p` of `old_size` bytes to the huge `new_size`,
/// keeping its contents (`zend_mm_chunk_extend` / `zend_mm_chunk_truncate`):
/// the same pointer when the page count does not change, else wherever
/// `mremap()` puts the mapping. Null, with `p` untouched, when the kernel
/// cannot.
///
/// # Safety
///
/// `p` is a live block [`alloc`] or [`realloc`] returned for `old_size`;
/// `new_size` is huge ([`serves`]). On success `p` is no longer valid
/// unless returned.
#[cfg(target_os = "linux")]
pub(crate) unsafe fn realloc(p: *mut u8, old_size: usize, new_size: usize) -> *mut u8 {
    let (Some(old_len), Some(new_len)) = (mapping_len(old_size), mapping_len(new_size)) else {
        return std::ptr::null_mut();
    };
    if old_len == new_len {
        return p;
    }
    // SAFETY: the mapping of `old_len` bytes that is this block alone (and
    // its head) starts `HEAD` bytes before it; `MREMAP_MAYMOVE` lets the
    // kernel move it whole, so nothing else is touched, and a failure
    // leaves it as it was.
    let q = unsafe { libc::mremap(p.sub(HEAD).cast(), old_len, new_len, libc::MREMAP_MAYMOVE) };
    if q == libc::MAP_FAILED {
        std::ptr::null_mut()
    } else {
        // SAFETY: the moved mapping is `HEAD` + the block long.
        unsafe { q.cast::<u8>().add(HEAD) }
    }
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
pub(crate) unsafe fn realloc(_p: *mut u8, _old_size: usize, _new_size: usize) -> *mut u8 {
    unreachable!("huge mappings are made on Linux only (`serves`)")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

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
            assert_eq!(p.addr() % PAGE_SIZE, 0, "page aligned");
            assert_eq!(owner(p), 0x1234_5678);
            assert_eq!(*p.add(3 * M - 1), 0, "zero-filled");
            *p = 7;
            *p.add(3 * M - 1) = 9;
            assert_eq!(
                realloc(p, 3 * M, 3 * M - 100),
                p,
                "same page count: in place"
            );
            let q = realloc(p, 3 * M - 100, 40 * M);
            assert!(!q.is_null());
            assert_eq!((*q, *q.add(3 * M - 1), *q.add(40 * M - 1)), (7, 9, 0));
            assert_eq!(owner(q), 0x1234_5678, "the head moves with the block");
            let r = realloc(q, 40 * M, 3 * M);
            assert!(!r.is_null());
            assert_eq!((*r, *r.add(3 * M - 1)), (7, 9));
            dealloc(r, 3 * M);
        }
    }

    #[test]
    fn mapping_len_rounds_to_pages() {
        assert_eq!(mapping_len(MAX_LARGE_SIZE + 1), Some(2 * M + HEAD));
        assert_eq!(mapping_len(2 * M + 1), Some(2 * M + PAGE_SIZE + HEAD));
        assert_eq!(mapping_len(usize::MAX), None);
    }
}
