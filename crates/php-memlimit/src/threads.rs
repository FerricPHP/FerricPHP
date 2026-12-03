// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! One accounting allocator per PHP thread, as php-src ZTS has one
//! `zend_mm` heap per thread.
//!
//! A threaded SAPI (an application server running several VMs at once)
//! [attaches](attach_thread) each PHP thread: the thread gets an allocator
//! of its own from a static pool ([`MAX_THREADS`]), with its own
//! small-block heap, counters, `memory_limit` and pending violation, so
//! `memory_get_usage()` and the limit count that thread's request alone.
//! Every other thread (the process's main thread, a server's network
//! threads) keeps using [`GLOBAL`](crate::GLOBAL), and so does every thread
//! of a process that never attaches one (`php`, `php-cgi`), unchanged.
//!
//! Rust may free a block on another thread than the one that allocated it
//! (a server's network thread drops a response chunk its PHP thread made).
//! The block goes back to the allocator that owns it, which accounts the
//! free as one made by another thread (its counters, and its heap's remote
//! lists, already handle that):
//!
//! * a small heap block names its heap in its chunk's header
//!   ([`heap::chunk_heap`], `zend_mm_chunk.heap`);
//! * any other block came from mimalloc, where each pool allocator has a
//!   heap of its own ([`MiHeap`], `mi_heap_new`) and `mi_heap_of` names
//!   the heap that holds a block; blocks of mimalloc's main heap are
//!   [`GLOBAL`](crate::GLOBAL)'s.
//!
//! Until the first thread attaches, [`ThreadAlloc`] forwards straight to
//! [`GLOBAL`](crate::GLOBAL) after one load of a flag: the single-threaded
//! SAPIs pay nothing else.

use crate::counting::CountingAlloc;
use crate::heap;
use crate::GLOBAL;
use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::ptr;
use std::sync::atomic::{
    AtomicBool, AtomicPtr,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};

/// The most PHP threads attached at a time.
pub const MAX_THREADS: usize = 128;

// mimalloc v3's heap API (`mimalloc.h`), linked through `libmimalloc-sys`
// with the rest of mimalloc.
unsafe extern "C" {
    fn mi_heap_new() -> *mut c_void;
    fn mi_heap_main() -> *mut c_void;
    fn mi_heap_of(p: *const c_void) -> *mut c_void;
    fn mi_heap_malloc_aligned(heap: *mut c_void, size: usize, alignment: usize) -> *mut c_void;
    fn mi_heap_zalloc_aligned(heap: *mut c_void, size: usize, alignment: usize) -> *mut c_void;
    fn mi_heap_realloc_aligned(
        heap: *mut c_void,
        p: *mut c_void,
        newsize: usize,
        alignment: usize,
    ) -> *mut c_void;
    fn mi_malloc_aligned(size: usize, alignment: usize) -> *mut c_void;
    fn mi_zalloc_aligned(size: usize, alignment: usize) -> *mut c_void;
    fn mi_realloc_aligned(p: *mut c_void, newsize: usize, alignment: usize) -> *mut c_void;
    fn mi_free(p: *mut c_void);
}

/// mimalloc as an allocator's inner allocator: its main heap, or a heap of
/// its own once [`own_heap`](Self::own_heap) made one (a pool allocator's,
/// so that `mi_heap_of` tells its blocks from other threads').
#[derive(Debug)]
pub struct MiHeap {
    heap: AtomicPtr<c_void>,
}

impl MiHeap {
    /// mimalloc's main heap (`mi_malloc`), as [`mimalloc::MiMalloc`].
    pub const fn main() -> Self {
        MiHeap {
            heap: AtomicPtr::new(ptr::null_mut()),
        }
    }

    /// Gives this allocator a mimalloc heap of its own, once; it is kept
    /// for the allocator's life (a pool slot outlives its threads).
    fn own_heap(&self) -> bool {
        if !self.heap.load(Acquire).is_null() {
            return true;
        }
        // SAFETY: plain FFI call; mimalloc's heap structures come from its
        // own OS memory, not from the Rust allocator.
        let h = unsafe { mi_heap_new() };
        if h.is_null() {
            return false;
        }
        // One thread attaches a slot at a time, so no other heap races in.
        self.heap.store(h, Release);
        true
    }

    /// Whether mimalloc's block `p` is this allocator's.
    fn holds(&self, owner_heap: *mut c_void) -> bool {
        let h = self.heap.load(Relaxed);
        !h.is_null() && h == owner_heap
    }
}

// SAFETY: every method forwards to mimalloc's aligned API for the same
// layout (the heap variants allocate from this allocator's heap); `mi_free`
// releases a block of any heap, from any thread.
unsafe impl GlobalAlloc for MiHeap {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let h = self.heap.load(Relaxed);
        // SAFETY: as the impl comment says.
        unsafe {
            if h.is_null() {
                mi_malloc_aligned(layout.size(), layout.align()).cast()
            } else {
                mi_heap_malloc_aligned(h, layout.size(), layout.align()).cast()
            }
        }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let h = self.heap.load(Relaxed);
        // SAFETY: as the impl comment says.
        unsafe {
            if h.is_null() {
                mi_zalloc_aligned(layout.size(), layout.align()).cast()
            } else {
                mi_heap_zalloc_aligned(h, layout.size(), layout.align()).cast()
            }
        }
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
        // SAFETY: `ptr` is a live mimalloc block (contract).
        unsafe { mi_free(ptr.cast()) }
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let h = self.heap.load(Relaxed);
        // SAFETY: as the impl comment says.
        unsafe {
            if h.is_null() {
                mi_realloc_aligned(ptr.cast(), new_size, layout.align()).cast()
            } else {
                mi_heap_realloc_aligned(h, ptr.cast(), new_size, layout.align()).cast()
            }
        }
    }
}

/// The pool of per-thread allocators.
static POOL: [CountingAlloc<MiHeap>; MAX_THREADS] =
    [const { CountingAlloc::new(MiHeap::main()) }; MAX_THREADS];

/// Which pool slots a thread holds.
static TAKEN: [AtomicBool; MAX_THREADS] = [const { AtomicBool::new(false) }; MAX_THREADS];

/// Set when the first thread attaches, never cleared: from then on frees
/// and reallocations are routed to the block's owner.
static THREADED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The calling thread's pool slot plus one, 0 for [`GLOBAL`].
    /// Const-initialised and without a destructor, so the allocator can
    /// read it at any time without allocating.
    static SLOT: Cell<usize> = const { Cell::new(0) };
}

/// The pool allocator the calling thread is attached to, if any.
#[inline]
fn attached() -> Option<&'static CountingAlloc<MiHeap>> {
    let slot = SLOT.try_with(Cell::get).ok()?;
    slot.checked_sub(1).and_then(|i| POOL.get(i))
}

/// The calling thread's allocator: its pool allocator once
/// [attached](attach_thread), otherwise [`GLOBAL`]. Every free function of
/// this crate acts on it.
#[inline]
pub fn current() -> &'static CountingAlloc<MiHeap> {
    if THREADED.load(Relaxed) {
        if let Ok(slot) = SLOT.try_with(Cell::get) {
            if let Some(a) = slot.checked_sub(1).and_then(|i| POOL.get(i)) {
                return a;
            }
        }
    }
    &GLOBAL
}

/// Every allocator: [`GLOBAL`] and the pool (process-wide settings are
/// applied to all of them).
pub(crate) fn all() -> impl Iterator<Item = &'static CountingAlloc<MiHeap>> {
    std::iter::once(&GLOBAL).chain(POOL.iter())
}

/// A PHP thread's hold on its pool allocator: the thread's allocations and
/// accounting are its own until this is dropped (on the same thread).
#[derive(Debug)]
pub struct Attached {
    slot: usize,
    /// Dropped on the thread that attached.
    _thread: PhantomData<*const ()>,
}

impl Attached {
    /// The pool slot (for diagnostics).
    pub fn slot(&self) -> usize {
        self.slot
    }
}

/// Gives the calling thread an allocator of its own for as long as the
/// returned guard lives (php-src ZTS's per-thread heap). Call it first
/// thing on a PHP thread, before the thread's VM exists, so that
/// everything the VM allocates is the thread's. `None` when the thread is
/// attached already, every slot is taken, or mimalloc gives no heap.
pub fn attach_thread() -> Option<Attached> {
    if SLOT.with(Cell::get) != 0 {
        return None;
    }
    for (slot, taken) in TAKEN.iter().enumerate() {
        if taken
            .compare_exchange(false, true, AcqRel, Relaxed)
            .is_err()
        {
            continue;
        }
        let alloc = &POOL[slot];
        if !alloc.inner().own_heap() || !alloc.bind_to_current_thread() {
            taken.store(false, Release);
            return None;
        }
        SLOT.with(|s| s.set(slot + 1));
        THREADED.store(true, Release);
        return Some(Attached {
            slot,
            _thread: PhantomData,
        });
    }
    None
}

impl Drop for Attached {
    fn drop(&mut self) {
        let alloc = &POOL[self.slot];
        // What the thread frees from now on goes back through the remote
        // lists; the next thread that takes the slot takes them over.
        // The slot first: from here on the thread's allocations go to
        // `GLOBAL`, so none takes `alloc_attached`'s owner-free path on an
        // allocator being unbound.
        SLOT.with(|s| s.set(0));
        alloc.unbind_current_thread();
        TAKEN[self.slot].store(false, Release);
    }
}

/// The allocator that owns the live block `p` allocated with `layout`.
#[cold]
#[inline(never)]
fn owner_of(p: *mut u8, layout: Layout) -> &'static CountingAlloc<MiHeap> {
    if heap::small_bin(layout).is_some() && heap::is_heap_block(p) {
        // SAFETY: a block of a live heap chunk, held by the caller.
        let h = unsafe { heap::chunk_heap(p) };
        return all().find(|a| ptr::eq(a.heap_addr(), h)).unwrap_or(&GLOBAL);
    }
    // SAFETY: `p` is a live mimalloc block; `mi_heap_main` is a plain
    // accessor.
    let (h, main) = unsafe { (mi_heap_of(p.cast()), mi_heap_main()) };
    if h == main {
        return &GLOBAL;
    }
    POOL.iter().find(|a| a.inner().holds(h)).unwrap_or(&GLOBAL)
}

/// Whether the calling thread's allocator `cur` owns the live block `p`.
#[inline]
fn owns(cur: &CountingAlloc<MiHeap>, p: *mut u8, layout: Layout) -> bool {
    if heap::small_bin(layout).is_some() && heap::is_heap_block(p) {
        // SAFETY: a block of a live heap chunk, held by the caller.
        return ptr::eq(unsafe { heap::chunk_heap(p) }, cur.heap_addr());
    }
    // SAFETY: `p` is a live mimalloc block.
    let h = unsafe { mi_heap_of(p.cast()) };
    if ptr::eq(cur, &raw const GLOBAL) {
        // `GLOBAL` allocates from mimalloc's main heap.
        // SAFETY: a plain accessor.
        return h == unsafe { mi_heap_main() };
    }
    cur.inner().holds(h)
}

/// The program's global allocator ([`install_global_allocator!`]): the
/// calling thread's allocator ([`current`]) serves each allocation; frees
/// and reallocations go to the block's owner.
///
/// [`install_global_allocator!`]: crate::install_global_allocator
#[derive(Debug, Clone, Copy, Default)]
pub struct ThreadAlloc;

// SAFETY: every block is served by one of the allocators of `all()` and
// freed or resized by the one that served it (`owns` / `owner_of`: its
// chunk's heap or its mimalloc heap); a block moved to the calling
// thread's allocator is a fresh allocation of its own, the bytes copied,
// the old block freed by its owner.
unsafe impl GlobalAlloc for ThreadAlloc {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // An attached PHP thread's allocation: its own allocator, which it
        // owns, so the fast path skips the owner test (`current` and then
        // the allocator's own `alloc` looked the thread up twice).
        if THREADED.load(Relaxed) {
            if let Some(a) = attached() {
                // SAFETY: forwarded contract; `attach_thread` bound `a` to
                // this thread.
                return unsafe { a.alloc_attached(layout) };
            }
        }
        // SAFETY: forwarded contract.
        unsafe { current().alloc(layout) }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded contract.
        unsafe { current().alloc_zeroed(layout) }
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if !THREADED.load(Relaxed) {
            // SAFETY: every block is `GLOBAL`'s while no thread attached.
            return unsafe { GLOBAL.dealloc(ptr, layout) };
        }
        let cur = current();
        // The commonest free of a PHP thread: a small block of its own
        // heap. The chunk's header names the heap, so one layout lookup,
        // one chunk test and one owner test decide it (`owns` and then
        // the allocator's own `dealloc` did each twice).
        if let Some(info) = heap::small_layout_info(layout) {
            if heap::is_heap_block(ptr)
                // SAFETY: a block of a live heap chunk, held by the caller.
                && ptr::eq(unsafe { heap::chunk_heap(ptr) }, cur.heap_addr())
                // SAFETY: a live block of `cur`'s heap of that layout,
                // given up by the caller.
                && unsafe { cur.free_small_owned(ptr, info) }
            {
                return;
            }
        }
        let owner = if owns(cur, ptr, layout) {
            cur
        } else {
            owner_of(ptr, layout)
        };
        // SAFETY: `owner` served the block.
        unsafe { owner.dealloc(ptr, layout) }
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if !THREADED.load(Relaxed) {
            // SAFETY: as in `dealloc`.
            return unsafe { GLOBAL.realloc(ptr, layout, new_size) };
        }
        let cur = current();
        if owns(cur, ptr, layout) {
            // SAFETY: `cur` served the block.
            return unsafe { cur.realloc(ptr, layout, new_size) };
        }
        // Another thread's block: the new one is the calling thread's.
        // SAFETY: `realloc`'s contract makes this a valid layout.
        let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };
        // SAFETY: `new_layout` has a non-zero size (contract).
        let q = unsafe { cur.alloc(new_layout) };
        if !q.is_null() {
            // SAFETY: both blocks are live and distinct and hold the bytes
            // copied; the old one goes back to the allocator that served it.
            unsafe {
                ptr::copy_nonoverlapping(ptr, q, layout.size().min(new_size));
                owner_of(ptr, layout).dealloc(ptr, layout);
            }
        }
        q
    }
}
