// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A bump region for what one parse allocates (php-src's `CG(ast_arena)`).
//!
//! php-src builds a file's AST in an arena and frees it whole once the
//! file is compiled (`zend_arena_destroy`), with no free per node. While a
//! region is on (`region_begin` .. `region_pause`), the owner thread's
//! allocations are carved from region chunks; a region block's free is a
//! no-op while the region is live, and `region_end` gives the chunks back.
//! A block reallocated after the pause moves out of the region.
//!
//! The caller guarantees that nothing allocated while the region was on is
//! used after `region_end`: the compiler only borrows the AST, and copies
//! what the compiled code keeps.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// At most this many chunks; past them a region allocates normally and
/// says so ([`Region::overflowed`]).
const MAX_CHUNKS: usize = 48;
const FIRST_CHUNK: usize = 64 * 1024;
const MAX_CHUNK: usize = 1024 * 1024;

pub(crate) struct Region {
    cur: usize,
    end: usize,
    lo: usize,
    hi: usize,
    n: usize,
    chunks: [(usize, usize); MAX_CHUNKS],
    next_size: usize,
    /// An allocation was served outside the region while it was on.
    pub(crate) overflowed: bool,
}

impl Region {
    const fn new() -> Self {
        Region {
            cur: 0,
            end: 0,
            lo: usize::MAX,
            hi: 0,
            n: 0,
            chunks: [(0, 0); MAX_CHUNKS],
            next_size: FIRST_CHUNK,
            overflowed: false,
        }
    }

    /// A block of `size` bytes aligned to `align` from the current chunk.
    #[inline(always)]
    pub(crate) fn bump(&mut self, size: usize, align: usize) -> Option<*mut u8> {
        // (No region: `cur` = `end` = 0, so nothing fits. Addresses and
        // sizes are far from `usize::MAX`: a chunk is a live allocation.)
        let p = self.cur.wrapping_add(align - 1) & !(align - 1);
        if p > self.end || size > self.end - p {
            return None;
        }
        self.cur = p + size;
        Some(std::ptr::with_exposed_provenance_mut(p))
    }

    /// The size of the next chunk for a block of `size` bytes.
    pub(crate) fn chunk_size_for(&self, size: usize, align: usize) -> Option<usize> {
        if self.n == MAX_CHUNKS {
            return None;
        }
        Some(self.next_size.max(size.checked_add(align)?))
    }

    /// Records a new chunk `[p, p + len)` and makes it current.
    pub(crate) fn add_chunk(&mut self, p: *mut u8, len: usize) {
        let a = p.expose_provenance();
        self.chunks[self.n] = (a, a + len);
        self.n += 1;
        self.lo = self.lo.min(a);
        self.hi = self.hi.max(a + len);
        self.cur = a;
        self.end = a + len;
        self.next_size = (self.next_size * 2).min(MAX_CHUNK);
    }

    /// Whether `p` lies in a chunk of the region.
    #[inline]
    pub(crate) fn contains(&self, p: *const u8) -> bool {
        let a = p.addr();
        a >= self.lo && a < self.hi && self.chunks[..self.n].iter().any(|&(s, e)| a >= s && a < e)
    }

    /// Forgets every chunk, handing each to `free` (its start and length).
    pub(crate) fn take_chunks(&mut self, mut free: impl FnMut(*mut u8, usize)) {
        for &(s, e) in &self.chunks[..self.n] {
            free(std::ptr::with_exposed_provenance_mut(s), e - s);
        }
        *self = Region::new();
    }
}

/// The region of the allocator's owner thread.
pub(crate) struct RegionCell {
    /// Allocations go to the region.
    pub(crate) on: AtomicBool,
    /// The region has chunks (frees of its blocks are no-ops).
    pub(crate) live: AtomicBool,
    cell: UnsafeCell<Region>,
}

// SAFETY: the region is read and written only by the allocator's owner
// thread (every access is behind `CountingAlloc::is_owner`), and `on` /
// `live` are set by that thread for that thread; other threads only read
// the flags and then test `is_owner`, which is false for them.
unsafe impl Sync for RegionCell {}

impl RegionCell {
    pub(crate) const fn new() -> Self {
        RegionCell {
            on: AtomicBool::new(false),
            live: AtomicBool::new(false),
            cell: UnsafeCell::new(Region::new()),
        }
    }

    /// The region.
    ///
    /// # Safety
    /// Only the owner thread calls this, and holds no other reference
    /// to the region while the returned one lives.
    #[allow(clippy::mut_from_ref)] // single-thread access, see the type
    pub(crate) unsafe fn get(&self) -> &mut Region {
        // SAFETY: the caller's contract.
        unsafe { &mut *self.cell.get() }
    }

    #[inline(always)]
    pub(crate) fn is_on(&self) -> bool {
        self.on.load(Relaxed)
    }

    #[inline(always)]
    pub(crate) fn is_live(&self) -> bool {
        self.live.load(Relaxed)
    }
}
