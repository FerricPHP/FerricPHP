// Derived from php-src Zend/zend_gc.c, Zend/zend_gc.h. Similarity metric to original: 0%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: David Wang <planetbeing@gmail.com>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The possible-root buffers for references and arrays
//! (`gc_check_possible_root`, `gc_possible_root`, `GC_REMOVE_FROM_BUFFER`,
//! `Zend/zend_gc.c`), consumed by the VM's cycle collector.
//!
//! When a [`PhpRef`] handle is dropped while other handles remain, the
//! reference may now be part of an unreachable cycle (`$a[] = &$a;
//! unset($a);`). It is buffered (at most once) so that the collector can
//! start from it. Nothing is recorded until the collector turns recording
//! on.
//!
//! Arrays are possible roots too, as every non-persistent `zend_array` is
//! collectable in php-src: the VM's release sites hand an array released to
//! a non-zero count to [`array_released`].
//!
//! As in php-src the buffer holds no count. A slot holds the block's
//! address, and the block's `GC_INFO` word holds the slot number + 1
//! ([`ZArray::gc_root_mark`], [`PhpRef::is_buffered`]), so "is it buffered
//! already" is one load in the block's own header (`GC_MAY_LEAK`). A block
//! leaves the buffer when it is freed (`GC_REMOVE_FROM_BUFFER`): one
//! indexed store links its slot into the unused list, threaded through the
//! free slots themselves as php-src's is (`GC_LINK_UNUSED`), and the next
//! root takes it without a threshold check (`GC_FETCH_UNUSED`).
//!
//! Buffering a root in a new slot is where php-src tests the threshold
//! (`GC_HAS_NEXT_UNUSED_UNDER_THRESHOLD`, else
//! `gc_possible_root_when_full`). The threshold and the object slots live
//! in the VM's collector state, so the test is the collector's: it grants
//! a *headroom*, the number of new slots the next roots may take before
//! the buffer grows or a run is due, and those roots are buffered without
//! calling it, each a decrement of the headroom. The collector counts them
//! (and withdraws the headroom) whenever it next looks at its state
//! ([`take_deferred`]), so what it sees is what one call per root would
//! have shown it.

use crate::array::{ArrBox, ZArray};
use crate::hint::unexpected;
use crate::reference::{PhpRef, RefBox};
use crate::value::Value;
use std::cell::{Cell, UnsafeCell};

/// The words a possible-root check reads or writes, in one thread-local
/// without a destructor: each access is a load or store at a fixed offset
/// from the thread pointer, with no state check (php-src's `GC_G()`).
struct Hot {
    /// Whether roots are recorded (`!GC_G(gc_protected)`, and no run is
    /// active).
    recording: Cell<bool>,
    /// Slots of roots freed while buffered since the buffer was last
    /// emptied: php-src takes a freed root out of the buffer
    /// (`GC_REMOVE_FROM_BUFFER`) and the next root reuses its slot
    /// (`GC_FETCH_UNUSED`), which hands out no new slot, so it neither
    /// moves nor checks the threshold. Each one lets the next root be
    /// buffered without [`Hot::notify`].
    freed: Cell<usize>,
    /// New slots the collector lets roots take without its notice (see the
    /// module documentation): it is under the threshold and the buffer
    /// size for this many more.
    headroom: Cell<usize>,
    /// Roots buffered under [`Hot::headroom`] that the collector has not
    /// counted yet.
    deferred: Cell<usize>,
    /// Called before a root takes a new slot with no headroom left
    /// (`gc_possible_root_when_full`'s threshold test, the VM's).
    notify: Cell<Option<fn()>>,
    /// Runs a buffer's growth outside `memory_get_usage()`, as php-src's
    /// root buffer is allocated persistently (set by the VM; without it
    /// the growth is counted).
    persistent: Cell<Option<fn(&mut dyn FnMut())>>,
    /// The top of [`Positions::free`], kept here ([`NO_POS`]: none): the
    /// position a constructed object's root takes and gives back, without
    /// the buffers.
    pos_top: Cell<u32>,
    /// This thread's [`Buffers`], null before their first use and once they
    /// are gone: the common paths reach them by one load, without the
    /// state check of a thread-local that has a destructor.
    buffers: Cell<*mut Buffers>,
}

/// [`Hot::pos_top`] holding no position.
const NO_POS: u32 = u32::MAX;

impl Hot {
    const fn new() -> Hot {
        Hot {
            recording: Cell::new(false),
            freed: Cell::new(0),
            headroom: Cell::new(0),
            deferred: Cell::new(0),
            notify: Cell::new(None),
            persistent: Cell::new(None),
            pos_top: Cell::new(NO_POS),
            buffers: Cell::new(std::ptr::null_mut()),
        }
    }
}

/// The bit of an array's or a reference's `GC_INFO` that says that the rest
/// of it is no slot of a root buffer but the block's number in the graph of
/// the collection that is running (slots stay below it: php-src's buffer
/// has `GC_MAX_BUF_SIZE`, as many, at most). The collector sets it on
/// blocks that are in no buffer, and clears it before anything is released.
pub const GC_NODE: u32 = 1 << 30;

/// The two root buffers, and the positions all roots share.
struct Buffers {
    refs: Roots<RefBox>,
    arrays: Roots<ArrBox>,
    pos: Positions,
    /// The positions of the roots the last [`take`] returned, in its order.
    taken: Vec<u32>,
}

impl Drop for Buffers {
    fn drop(&mut self) {
        HOT.with(|h| h.buffers.set(std::ptr::null_mut()));
    }
}

/// The slot numbers of php-src's single root buffer (`GC_G(buf)`), which
/// holds objects, arrays and references alike: the references' and
/// arrays' buffers here and the VM's object buffer number their slots
/// apart, so each root also takes a position from this one list
/// (`GC_FETCH_UNUSED`, else `GC_G(first_unused)++`) and gives it back
/// when it leaves (`GC_LINK_UNUSED`). A collection compacts the roots by
/// position (`gc_compact`): the order it calls destructors in is theirs.
struct Positions {
    /// Freed positions, the last freed on top.
    free: Vec<u32>,
    /// The next position never handed out.
    next: u32,
}

impl Positions {
    const fn new() -> Positions {
        Positions {
            free: Vec::new(),
            next: 0,
        }
    }

    /// A position for a new root.
    #[inline]
    fn alloc(&mut self) -> u32 {
        let top = HOT.with(|h| h.pos_top.replace(NO_POS));
        if top != NO_POS {
            return top;
        }
        self.alloc_below()
    }

    /// [`Positions::alloc`] with no top.
    #[inline]
    fn alloc_below(&mut self) -> u32 {
        if let Some(p) = self.free.pop() {
            p
        } else {
            let p = self.next;
            self.next = p.wrapping_add(1);
            p
        }
    }

    /// `p` is free again.
    #[inline]
    fn release(&mut self, p: u32) {
        let below = HOT.with(|h| h.pos_top.replace(p));
        if below != NO_POS {
            // (The growth is a call in the last place: the common path
            // saves no register for it.)
            if self.free.len() == self.free.capacity() {
                return push_growing(&mut self.free, below);
            }
            self.free.push(below);
        }
    }

    /// The top of the free list, taken if it is `p`.
    fn take_top(p: u32) -> bool {
        HOT.with(|h| {
            if h.pos_top.get() == p {
                h.pos_top.set(NO_POS);
                true
            } else {
                false
            }
        })
    }

    /// Whether `p` is free.
    fn is_free(&self, p: u32) -> bool {
        HOT.with(|h| h.pos_top.get()) == p || self.free.contains(&p)
    }

    /// Forgets the free positions; `next` is the next new one.
    fn reset(&mut self, next: u32) {
        HOT.with(|h| h.pos_top.set(NO_POS));
        self.free.clear();
        self.next = next;
    }
}

thread_local! {
    static HOT: Hot = const { Hot::new() };
    static BUFFERS: UnsafeCell<Buffers> = const {
        UnsafeCell::new(Buffers {
            refs: Roots::new(),
            arrays: Roots::new(),
            pos: Positions::new(),
            taken: Vec::new(),
        })
    };
}

/// Runs `f` on the root buffers (`None` once the thread's buffers are
/// gone, at its exit).
#[inline(always)]
#[allow(clippy::inline_always)] // a thread-local address and a call
fn with_buffers<R>(f: impl FnOnce(&mut Buffers) -> R) -> Option<R> {
    BUFFERS
        .try_with(|b| {
            HOT.with(|h| h.buffers.set(b.get()));
            // SAFETY: the buffers are reached only through this function,
            // and none of the closures passed to it calls anything that
            // could reach them again: they move block addresses, slot
            // numbers and marks, and the only call they make is a vector's
            // growth or release (an allocation, in the `persistent` scope,
            // which runs no PHP and releases no value). So this is the only
            // reference to the buffers while it lives.
            f(unsafe { &mut *b.get() })
        })
        .ok()
}

/// Sets the function a root buffer's growth runs in (the VM's
/// `php_memlimit::persistent`, which leaves it out of
/// `memory_get_usage()`, as php-src allocates its root buffer with
/// `pemalloc`).
pub fn set_persistent_scope(f: Option<fn(&mut dyn FnMut())>) {
    HOT.with(|h| h.persistent.set(f));
}

/// `v.push(x)`, growing `v` in the [`Hot::persistent`] scope.
#[inline]
fn push_persistent<T>(v: &mut Vec<T>, x: T) {
    if v.len() == v.capacity() {
        reserve_persistent(v);
    }
    v.push(x);
}

/// [`push_persistent`] into a full vector.
#[cold]
#[inline(never)]
fn push_growing<T>(v: &mut Vec<T>, x: T) {
    push_persistent(v, x);
}

/// Grows `v` (amortized doubling, from 1,024 entries) in the
/// [`Hot::persistent`] scope
/// (`gc_grow_root_buffer`).
#[cold]
#[inline(never)]
fn reserve_persistent<T>(v: &mut Vec<T>) {
    let more = if v.capacity() == 0 { 1024 } else { 1 };
    match HOT.with(|h| h.persistent.get()) {
        Some(scope) => scope(&mut || v.reserve(more)),
        None => v.reserve(more),
    }
}

/// One slot of a root buffer (`gc_root_buffer`).
struct Slot<T> {
    /// The buffered block; null while unused (`GC_UNUSED`).
    block: *const T,
    /// While the slot holds a block: 0 while the entry is in the buffer,
    /// otherwise the [`Stash`] it was set aside in. While it is unused:
    /// the next unused slot + 1, 0 at the end of the list
    /// (`GC_LINK_UNUSED`).
    stash: u32,
    /// Its position ([`Positions`]) while it holds a block.
    pos: u32,
}

impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Slot<T> {}

/// A root buffer (`GC_G(buf)`): slot `i` is the one whose block's mark is
/// `i + 1`. Freed slots are reused last-in first-out (`GC_FETCH_UNUSED`),
/// and a collection takes the entries in slot order.
struct Roots<T> {
    slots: Vec<Slot<T>>,
    /// The most recently freed unused slot + 1, the head of the list the
    /// unused slots thread through their [`Slot::stash`] (`GC_G(unused)`;
    /// 0 for none, `GC_INVALID`).
    unused: u32,
    /// Entries in the buffer (not set aside).
    live: usize,
    /// Occupied slots (in the buffer or set aside; `GC_G(num_roots)`).
    used: usize,
    /// The last [`Stash`] number handed out.
    last_stash: u32,
}

impl<T> Roots<T> {
    const fn new() -> Roots<T> {
        Roots {
            slots: Vec::new(),
            unused: 0,
            live: 0,
            used: 0,
            last_stash: 0,
        }
    }

    /// Buffers `block` (`gc_possible_root` from `GC_HAS_UNUSED()` on): its
    /// mark, or `None` when the buffer cannot number another slot.
    #[inline]
    fn insert(&mut self, block: *const T, pos: &mut Positions) -> Option<u32> {
        if self.unused != 0 {
            return Some(self.insert_reused(block, pos));
        }
        let i = u32::try_from(self.slots.len()).ok()?;
        if i >= ZArray::GC_IMMUTABLE - 1 {
            return None;
        }
        let p = pos.alloc();
        push_persistent(
            &mut self.slots,
            Slot {
                block,
                stash: 0,
                pos: p,
            },
        );
        self.live += 1;
        self.used += 1;
        Some(i + 1)
    }

    /// [`Roots::insert`] in the slot freed last, which there is
    /// (`GC_FETCH_UNUSED()`: the head of the unused list).
    #[inline(always)]
    #[allow(clippy::inline_always)] // the common path of every new root
    fn insert_reused(&mut self, block: *const T, pos: &mut Positions) -> u32 {
        let mark = self.unused;
        // SAFETY: every index on the unused list was previously pushed to `self.slots`.
        let slot = unsafe { self.slots.get_unchecked_mut(mark as usize - 1) };
        self.unused = slot.stash;
        *slot = Slot {
            block,
            stash: 0,
            pos: pos.alloc(),
        };
        self.live += 1;
        self.used += 1;
        mark
    }

    /// Frees slot `i` (its entry was taken or its block freed:
    /// `gc_remove_from_roots`).
    #[inline]
    fn release(&mut self, i: usize, pos: &mut Positions) {
        let own = self.slots[i].pos;
        if self.slots[i].stash == 0 {
            self.live -= 1;
        }
        self.used -= 1;
        if self.used == 0 {
            // Nothing left: the slots are numbered from the start again
            // (php-src compacts its buffer when a run empties it).
            self.slots.clear();
            self.unused = 0;
        } else {
            // `GC_LINK_UNUSED`: the slot heads the unused list.
            #[allow(clippy::cast_possible_truncation)] // slots are numbered by u32
            let link = i as u32 + 1;
            self.slots[i] = Slot {
                block: std::ptr::null(),
                stash: self.unused,
                pos: 0,
            };
            self.unused = link;
        }
        pos.release(own);
    }

    /// `GC_REMOVE_FROM_BUFFER` of `block`, whose mark is `mark`: whether a
    /// slot was freed (not when the slot holds another block).
    #[inline]
    fn remove(&mut self, block: *const T, mark: u32, pos: &mut Positions) -> bool {
        let i = (mark - 1) as usize;
        match self.slots.get(i) {
            Some(s) if std::ptr::eq(s.block, block) => {
                self.release(i, pos);
                true
            }
            _ => false,
        }
    }

    /// `block`, buffered with `mark`, takes position `at`, which was just
    /// released: its own goes back (as if never handed out, when it was
    /// the last one).
    fn take_position(&mut self, block: *const T, mark: u32, at: u32, pos: &mut Positions) {
        let Some(s) = self.slots.get_mut((mark - 1) as usize) else {
            return;
        };
        if !std::ptr::eq(s.block, block) || s.pos < at || !Positions::take_top(at) {
            return;
        }
        let own = std::mem::replace(&mut s.pos, at);
        if own.wrapping_add(1) == pos.next && !pos.is_free(own) {
            pos.next = own;
        } else {
            pos.release(own);
        }
    }

    /// Takes the blocks in the buffer (not those set aside), in slot order;
    /// their slots are freed. The caller clears their marks.
    fn take(&mut self, pos: &mut Positions, taken: &mut Vec<u32>) -> Vec<*const T> {
        let mut out = Vec::with_capacity(self.live);
        if self.live == self.used {
            // Nothing is set aside: the buffer is emptied, as `release` of
            // each slot leaves it.
            taken.reserve(self.live);
            for s in self.slots.drain(..).filter(|s| !s.block.is_null()) {
                out.push(s.block);
                taken.push(s.pos);
                pos.release(s.pos);
            }
            self.unused = 0;
            self.live = 0;
            self.used = 0;
            return out;
        }
        // (`release` empties the slots when it frees the last one.)
        let mut i = 0;
        while let Some(&s) = self.slots.get(i) {
            if !s.block.is_null() && s.stash == 0 {
                out.push(s.block);
                taken.push(s.pos);
                self.release(i, pos);
            }
            i += 1;
        }
        out
    }

    /// Number of entries set aside in stash `n`.
    fn stashed(&self, n: u32) -> usize {
        self.slots
            .iter()
            .filter(|s| !s.block.is_null() && s.stash == n)
            .count()
    }

    /// Sets every entry in the buffer aside in a new stash; its number (0
    /// when there was nothing to set aside).
    fn stash(&mut self) -> u32 {
        if self.live == 0 {
            return 0;
        }
        self.last_stash = self.last_stash.wrapping_add(1).max(1);
        let n = self.last_stash;
        for s in &mut self.slots {
            if !s.block.is_null() && s.stash == 0 {
                s.stash = n;
            }
        }
        self.live = 0;
        n
    }

    /// Puts the entries set aside in stash `n` back in the buffer.
    fn unstash(&mut self, n: u32) {
        if n == 0 {
            return;
        }
        let mut back = 0;
        for s in &mut self.slots {
            if !s.block.is_null() && s.stash == n {
                s.stash = 0;
                back += 1;
            }
        }
        self.live += back;
    }

    /// Forgets every entry; the blocks still occupying a slot.
    fn clear(&mut self) -> Vec<*const T> {
        let blocks = self
            .slots
            .iter()
            .filter(|s| !s.block.is_null())
            .map(|s| s.block)
            .collect();
        let last_stash = self.last_stash;
        *self = Roots::new();
        self.last_stash = last_stash;
        blocks
    }
}

/// Whether the array or reference block `p` is a buffered root (or an
/// immutable array): its `GC_INFO`, at the same place in both.
///
/// # Safety
/// `p` points to a live block of one of the two kinds.
#[inline(always)]
#[allow(clippy::inline_always)] // one load, in the loop of every return
#[must_use]
pub unsafe fn block_is_buffered(p: *const u32) -> bool {
    const _: () = assert!(ZArray::GC_ROOT_OFFSET == 4);
    // SAFETY: the caller's; both blocks have the word there (asserted).
    unsafe { *p.add(1) & !crate::array::WATCHED != 0 }
}

/// Whether roots are recorded.
#[inline(always)]
#[allow(clippy::inline_always)] // one thread-local load
fn recording() -> bool {
    HOT.with(|h| h.recording.get())
}

/// A slot for a new root that needs no notice to the collector: one freed
/// by a root that died while buffered ([`Hot::freed`]), else a new one
/// within the collector's [`Hot::headroom`] (counted in
/// [`Hot::deferred`]). `false` when there is neither: the collector must
/// see the new slot first.
#[inline(always)]
#[allow(clippy::inline_always)] // the common path of every new root
fn fetch_quiet_slot() -> bool {
    HOT.with(|h| {
        let freed = h.freed.get();
        if freed != 0 {
            h.freed.set(freed - 1);
            return true;
        }
        let room = h.headroom.get();
        if room != 0 {
            h.headroom.set(room - 1);
            h.deferred.set(h.deferred.get() + 1);
            return true;
        }
        false
    })
}

/// The new root takes a slot the collector has not granted: it is told
/// first, and may make a run due (and set the buffered roots aside)
/// before the root is added (`gc_possible_root_when_full`).
#[inline(never)]
fn possible_root_when_full() {
    if let Some(f) = HOT.with(|h| h.notify.get()) {
        f();
    }
}

/// `gc_check_possible_root` of an array one of whose handles is being
/// released while others remain (the VM calls it at the release sites
/// that check, never at the `_nogc` ones): buffers it unless it is
/// buffered already or immutable (its mark, `GC_MAY_LEAK`, which the
/// callers test inline too) or nothing is recorded (`gc_possible_root`).
#[inline(never)]
pub fn array_released(a: &ZArray) {
    if a.gc_root_mark() != 0 {
        return;
    }
    HOT.with(|h| {
        if unexpected(!h.recording.get()) {
            return;
        }
        let buffers = h.buffers.get();
        // SAFETY: this thread's live buffers (the pointer is null when
        // they are not); no reference to them exists here, as in
        // `with_buffers`.
        let Some(b) = (unsafe { buffers.as_mut() }) else {
            return array_released_full(a);
        };
        if b.arrays.unused == 0 {
            return array_released_full(a);
        }
        // `fetch_quiet_slot`, or the collector's notice.
        let freed = h.freed.get();
        if freed != 0 {
            h.freed.set(freed - 1);
        } else {
            let room = h.headroom.get();
            if room == 0 {
                return array_released_full(a);
            }
            h.headroom.set(room - 1);
            h.deferred.set(h.deferred.get() + 1);
        }
        let block = a.block();
        let mark = b.arrays.insert_reused(block, &mut b.pos);
        // SAFETY: `a` keeps the block alive.
        unsafe { ZArray::set_block_mark(block, mark) };
    });
}

/// [`array_released`] while recording, of an array not buffered, when it
/// takes a new slot or the collector must be told first.
#[inline(never)]
fn array_released_full(a: &ZArray) {
    if !fetch_quiet_slot() {
        possible_root_when_full();
        if a.gc_root_mark() != 0 {
            return;
        }
    }
    let block = a.block();
    with_buffers(|b| {
        if let Some(mark) = b.arrays.insert(block, &mut b.pos) {
            // SAFETY: `a` keeps the block alive.
            unsafe { ZArray::set_block_mark(block, mark) };
        }
    });
}

/// `GC_REMOVE_FROM_BUFFER` of the array block `p`, being freed, whose mark
/// is `mark` (not 0): its slot is freed (the next root reuses it), unless
/// the slot holds another block. Nothing here drops a value.
#[inline(never)]
pub(crate) fn array_freed(p: *const ArrBox, mark: u32) {
    let buffers = HOT.with(|h| h.buffers.get());
    // SAFETY: this thread's live buffers, if any; no reference to them
    // exists here, as in `with_buffers`.
    let Some(b) = (unsafe { buffers.as_mut() }) else {
        return;
    };
    // (An immutable array's mark is past every slot.)
    let i = (mark - 1) as usize;
    if b.arrays
        .slots
        .get(i)
        .is_some_and(|s| std::ptr::eq(s.block, p))
    {
        buffered_freed();
        b.arrays.release(i, &mut b.pos);
    }
}

/// `GC_REMOVE_FROM_BUFFER` of the reference block `p`, being freed, whose
/// mark is `mark` (not 0).
#[inline(never)]
pub(crate) fn ref_freed(p: *const RefBox, mark: u32, inner: Option<(*const ArrBox, u32)>) {
    if with_buffers(|b| {
        let at = b.refs.slots.get((mark - 1) as usize).map(|s| s.pos);
        if !b.refs.remove(p, mark, &mut b.pos) {
            return false;
        }
        if let (Some(at), Some((arr, amark))) = (at, inner) {
            b.arrays.take_position(arr, amark, at, &mut b.pos);
        }
        true
    }) == Some(true)
    {
        buffered_freed();
    }
}

/// Forgets every buffered array, also those set aside, clearing their
/// marks (the request's end: `gc_reset`). Takes no handle.
pub fn clear_arrays() {
    let blocks = with_buffers(|b| {
        if b.arrays.used == 0 {
            Vec::new()
        } else {
            b.arrays.clear()
        }
    })
    .unwrap_or_default();
    for p in blocks {
        // SAFETY: an occupied slot's block is alive: it leaves the buffer
        // before it is freed.
        unsafe { ZArray::set_block_mark(p, 0) };
    }
}

/// A buffered root was freed: its slot is free for the next root.
#[inline]
fn buffered_freed() {
    HOT.with(|h| h.freed.set(h.freed.get() + 1));
}

/// `GC_HAS_UNUSED()` for a root of another kind (an object, which the VM
/// buffers itself): takes a slot freed by a buffered reference or array,
/// if there is one. php-src has one root buffer and one list of unused
/// slots, so the next root of any kind reuses such a slot without
/// checking the threshold.
#[inline]
#[must_use]
pub fn take_freed_slot() -> bool {
    HOT.with(|h| {
        let k = h.freed.get();
        if k > 0 {
            h.freed.set(k - 1);
        }
        k > 0
    })
}

/// Whether a root freed while buffered left a slot to reuse (what
/// [`take_freed_slot`] would take), without taking it.
#[inline]
#[must_use]
pub fn has_freed_slot() -> bool {
    HOT.with(|h| h.freed.get() > 0)
}

/// The collector gave `n` of the headroom it granted ([`grant_headroom`])
/// to roots of its own.
#[inline]
pub fn shrink_headroom(n: usize) {
    HOT.with(|h| h.headroom.set(h.headroom.get().saturating_sub(n)));
}

/// The buffer was emptied: no freed slot is left to reuse.
fn forget_freed_slots() {
    HOT.with(|h| h.freed.set(0));
}

/// The collector grants `n` new slots to roots buffered from now on
/// without its notice (see the module documentation): the next `n` roots
/// that take a new slot neither grow the buffer nor reach the threshold.
/// It counts them with [`take_deferred`].
#[inline]
pub fn grant_headroom(n: usize) {
    HOT.with(|h| h.headroom.set(n));
}

/// The roots buffered in new slots under the collector's headroom since
/// it last asked (each one it would have counted, had it been called),
/// and the headroom withdrawn: the collector calls this whenever it looks
/// at or changes its state, so a grant never outlives the state it was
/// computed from.
#[inline]
#[must_use]
pub fn take_deferred() -> usize {
    HOT.with(|h| {
        h.headroom.set(0);
        h.deferred.replace(0)
    })
}

/// How many roots [`take_deferred`] would report, without taking them.
#[inline]
#[must_use]
pub fn deferred() -> usize {
    HOT.with(|h| h.deferred.get())
}

/// Called by `PhpRef::drop` (and the inline value release) when a handle
/// is released, others remain, and the reference is not buffered and
/// holds an array or object (only those can close a cycle,
/// `Z_COLLECTABLE`): the callers test both inline. Costs one
/// thread-local load while recording is off.
#[inline]
pub(crate) fn released(r: &PhpRef) {
    if recording() {
        buffer(r);
    }
}

/// [`released`] while recording: buffers the reference
/// (`gc_possible_root`).
#[inline(never)]
fn buffer(r: &PhpRef) {
    debug_assert!(!r.is_buffered() && r.holds_collectable());
    if unexpected(!fetch_quiet_slot()) {
        possible_root_when_full();
        if r.is_buffered() {
            return;
        }
    }
    let block = r.block();
    with_buffers(|b| {
        if let Some(mark) = b.refs.insert(block, &mut b.pos) {
            r.set_gc_mark(mark);
        }
    });
}

/// `gc_check_possible_root` for a reference a live temporary or loop
/// variable holds after a collection (`zend_gc_check_root_tmpvars`):
/// buffers it like a release of one of its handles would.
pub fn check_possible_root(r: &PhpRef) {
    if r.gc_mark() == 0 && r.holds_collectable() && recording() {
        buffer(r);
    }
}

/// Takes the buffered references, then the buffered arrays, as strong
/// handles, and empties the buffers (roots set aside by [`stash`] stay).
#[must_use]
pub fn take() -> Vec<Value> {
    forget_freed_slots();
    let (refs, arrays) = with_buffers(|b| {
        if b.refs.live == 0 && b.arrays.live == 0 {
            return (Vec::new(), Vec::new());
        }
        let mut taken = std::mem::take(&mut b.taken);
        taken.clear();
        let refs = b.refs.take(&mut b.pos, &mut taken);
        let arrays = b.arrays.take(&mut b.pos, &mut taken);
        b.taken = taken;
        (refs, arrays)
    })
    .unwrap_or_default();
    if refs.is_empty() && arrays.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(refs.len() + arrays.len());
    for p in refs {
        // SAFETY: a block taken from its slot was alive: it leaves the
        // buffer before it is freed, and nothing was dropped since.
        unsafe {
            PhpRef::set_block_mark(p, 0);
            out.push(Value::Reference(PhpRef::from_block(p)));
        }
    }
    for p in arrays {
        // SAFETY: as above.
        unsafe {
            ZArray::set_block_mark(p, 0);
            out.push(Value::Array(ZArray::from_block(p)));
        }
    }
    out
}

/// The positions ([`Positions`]) the roots [`take`] returned last had, in
/// its order.
#[must_use]
pub fn taken_positions() -> Vec<u32> {
    with_buffers(|b| b.taken.clone()).unwrap_or_default()
}

/// A position for a root of another kind (an object, which the VM buffers
/// itself).
#[inline]
#[must_use]
pub fn alloc_position() -> u32 {
    let top = HOT.with(|h| h.pos_top.replace(NO_POS));
    if top != NO_POS {
        return top;
    }
    alloc_position_slow()
}

/// [`alloc_position`] below the top.
#[cold]
#[inline(never)]
fn alloc_position_slow() -> u32 {
    with_buffers(|b| b.pos.alloc()).unwrap_or(0)
}

/// A root of another kind gave its position back.
#[inline]
pub fn release_position(p: u32) {
    let below = HOT.with(|h| h.pos_top.replace(p));
    if below == NO_POS {
        return;
    }
    let b = HOT.with(|h| h.buffers.get());
    if !b.is_null() {
        // SAFETY: as in `alloc_ready_position`.
        let free = unsafe { &mut (*b).pos.free };
        if free.len() < free.capacity() {
            free.push(below);
            return;
        }
    }
    // (In the last place: the common path saves no register for it.)
    release_position_slow(below);
}

/// [`release_position`] of the position below the new top.
#[cold]
#[inline(never)]
fn release_position_slow(below: u32) {
    with_buffers(|b| push_persistent(&mut b.pos.free, below));
}

/// Whether [`alloc_ready_position`] has the positions at hand: this
/// thread's buffers were used before, and are not gone.
#[inline]
#[must_use]
pub fn positions_ready() -> bool {
    HOT.with(|h| !h.buffers.get().is_null())
}

/// [`alloc_position`] while [`positions_ready`], with no call (0 once the
/// buffers are gone, as there).
#[inline(always)]
#[allow(clippy::inline_always)] // two users, whose registers a call would cost
#[must_use]
pub fn alloc_ready_position() -> u32 {
    let top = HOT.with(|h| h.pos_top.replace(NO_POS));
    if top != NO_POS {
        return top;
    }
    let b = HOT.with(|h| h.buffers.get());
    if b.is_null() {
        return 0;
    }
    // SAFETY: this thread's buffers (null once they are gone); as in
    // `with_buffers`, nothing done here reaches them again.
    unsafe { (*b).pos.alloc_below() }
}

/// The positions of the buffered references and arrays, set aside too.
#[must_use]
pub fn positions() -> Vec<u32> {
    with_buffers(|b| {
        let refs = b
            .refs
            .slots
            .iter()
            .filter(|s| !s.block.is_null())
            .map(|s| s.pos);
        let arrays = b
            .arrays
            .slots
            .iter()
            .filter(|s| !s.block.is_null())
            .map(|s| s.pos);
        refs.chain(arrays).collect()
    })
    .unwrap_or_default()
}

/// Gives every root a new position (`gc_compact` after a collection): the
/// references' and arrays' through `map`, and none is free below `next`.
pub fn renumber_positions(map: &dyn Fn(u32) -> u32, next: u32) {
    with_buffers(|b| {
        for s in b.refs.slots.iter_mut().filter(|s| !s.block.is_null()) {
            s.pos = map(s.pos);
        }
        for s in b.arrays.slots.iter_mut().filter(|s| !s.block.is_null()) {
            s.pos = map(s.pos);
        }
        b.pos.reset(next);
    });
}

/// Resets the shared position allocator to 0 in place when no reference or
/// array root is currently buffered (the common case at request reset),
/// returning `true` if the fast path applied.
#[must_use]
pub fn reset_positions_if_empty() -> bool {
    with_buffers(|b| {
        if b.refs.used == 0 && b.arrays.used == 0 {
            b.pos.reset(0);
            true
        } else {
            false
        }
    })
    .unwrap_or(true)
}

/// Number of buffered references and arrays (not set aside).
#[must_use]
pub fn len() -> usize {
    with_buffers(|b| b.refs.live + b.arrays.live).unwrap_or(0)
}

/// Roots set aside by [`stash`]: the roots a due collection will look at,
/// kept apart from roots buffered after it became due
/// (`gc_possible_root_when_full` collects before buffering). They stay in
/// their slots, numbered with the stash (0 for none), so that freeing one
/// still frees its slot, and a set-aside root is still buffered (a release
/// of it changes nothing).
#[derive(Default)]
pub struct Stash {
    refs: u32,
    arrays: u32,
}

impl Stash {
    /// Number of set-aside references and arrays still alive.
    #[must_use]
    pub fn len(&self) -> usize {
        if self.refs == 0 && self.arrays == 0 {
            return 0;
        }
        with_buffers(|b| {
            let refs = if self.refs == 0 {
                0
            } else {
                b.refs.stashed(self.refs)
            };
            let arrays = if self.arrays == 0 {
                0
            } else {
                b.arrays.stashed(self.arrays)
            };
            refs + arrays
        })
        .unwrap_or(0)
    }

    /// Whether no set-aside root is alive.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl std::fmt::Debug for Stash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Stash({}, {})", self.refs, self.arrays)
    }
}

/// Sets every buffered reference and array aside.
#[must_use]
pub fn stash() -> Stash {
    forget_freed_slots();
    with_buffers(|b| Stash {
        refs: b.refs.stash(),
        arrays: b.arrays.stash(),
    })
    .unwrap_or_default()
}

/// Puts set-aside roots back in the buffer. They keep their slots, which
/// are below those of roots buffered since unless a freed slot was reused.
pub fn unstash(s: Stash) {
    // The collector counts the buffer afresh after this ([`len`]): a slot
    // freed before is no longer one to reuse.
    forget_freed_slots();
    with_buffers(|b| {
        b.refs.unstash(s.refs);
        b.arrays.unstash(s.arrays);
    });
}

/// Turns recording on or off; returns the previous setting.
pub fn set_recording(on: bool) -> bool {
    HOT.with(|h| h.recording.replace(on))
}

/// Sets the function called before a new root takes a slot the collector
/// has not granted; withdraws any grant.
pub fn set_notify(f: Option<fn()>) {
    HOT.with(|h| {
        h.notify.set(f);
        h.headroom.set(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Kind;

    fn arr() -> Value {
        Value::Array(list(1))
    }

    #[test]
    fn records_shared_releases_once() {
        set_recording(true);
        drop(take());
        let r = PhpRef::new(arr());
        let r2 = r.clone();
        let r3 = r.clone();
        drop(r2);
        drop(r3);
        assert_eq!(len(), 1);
        let roots = take();
        assert_eq!(roots.len(), 1);
        assert_eq!(len(), 0);
        set_recording(false);
        drop(roots);
        drop(r);
    }

    #[test]
    fn stash_sets_roots_aside_and_unstash_puts_them_back() {
        set_recording(true);
        drop(take());
        let a = PhpRef::new(arr());
        let b = PhpRef::new(arr());
        drop(a.clone());
        let s = stash();
        assert_eq!((s.len(), len()), (1, 0));
        drop(b.clone());
        // Still buffered while set aside: a release changes nothing.
        drop(a.clone());
        assert_eq!(len(), 1);
        unstash(s);
        assert_eq!(len(), 2);
        let roots = take();
        assert!(matches!(roots[0].kind(), Kind::Reference(r) if PhpRef::ptr_eq(r, &a)));
        assert!(matches!(roots[1].kind(), Kind::Reference(r) if PhpRef::ptr_eq(r, &b)));
        set_recording(false);
        drop(roots);
    }

    /// Many references, each released several times, are buffered once
    /// each and in release order.
    #[test]
    fn many_references_are_buffered_once_in_order() {
        set_recording(true);
        drop(take());
        let refs: Vec<PhpRef> = (0..300).map(|_| PhpRef::new(arr())).collect();
        for _ in 0..3 {
            for r in &refs {
                drop(r.clone());
            }
        }
        assert_eq!(len(), refs.len());
        let roots = take();
        assert_eq!(roots.len(), refs.len());
        assert!(roots
            .iter()
            .zip(&refs)
            .all(|(v, r)| matches!(v.kind(), Kind::Reference(x) if PhpRef::ptr_eq(x, r))));
        set_recording(false);
        drop(roots);
    }

    /// The buffered mark follows the entry: set while buffered, cleared by
    /// `take`, so the next release buffers the reference again.
    #[test]
    fn take_clears_the_buffered_mark() {
        set_recording(true);
        drop(take());
        let r = PhpRef::new(arr());
        assert!(!r.is_buffered());
        drop(r.clone());
        assert!(r.is_buffered());
        let roots = take();
        assert_eq!(roots.len(), 1);
        assert!(!r.is_buffered());
        drop(roots);
        // Dropping the taken root (a handle while `r` remains) buffers again.
        assert!(r.is_buffered());
        assert_eq!(len(), 1);
        let roots = take();
        assert!(!r.is_buffered());
        set_recording(false);
        drop(roots);
        assert!(!r.is_buffered());
    }

    /// A reference freed while buffered leaves the buffer.
    #[test]
    fn reference_freed_while_buffered() {
        set_recording(true);
        drop(take());
        let a = PhpRef::new(arr());
        let b = PhpRef::new(arr());
        drop(a.clone());
        drop(b.clone());
        assert_eq!(len(), 2);
        drop(a);
        assert_eq!(len(), 1);
        let roots = take();
        assert_eq!(roots.len(), 1);
        assert!(matches!(roots[0].kind(), Kind::Reference(r) if PhpRef::ptr_eq(r, &b)));
        set_recording(false);
        drop(roots);
        drop(b);
    }

    thread_local! {
        static NOTIFIED: Cell<usize> = const { Cell::new(0) };
    }

    fn count_notify() {
        NOTIFIED.with(|n| n.set(n.get() + 1));
    }

    /// A reference freed while buffered frees its slot: the next root
    /// buffered takes it without a notify (no threshold check), as
    /// php-src's root buffer reuses a removed root's slot.
    #[test]
    fn a_freed_buffered_reference_frees_its_slot() {
        set_recording(true);
        drop(take());
        set_notify(Some(count_notify));
        NOTIFIED.with(|n| n.set(0));
        let a = PhpRef::new(arr());
        drop(a.clone());
        assert_eq!(NOTIFIED.with(Cell::get), 1);
        drop(a);
        assert_eq!(len(), 0);
        let b = PhpRef::new(arr());
        drop(b.clone());
        assert_eq!(NOTIFIED.with(Cell::get), 1);
        assert_eq!(len(), 1);
        let c = PhpRef::new(arr());
        drop(c.clone());
        assert_eq!(NOTIFIED.with(Cell::get), 2);
        set_notify(None);
        set_recording(false);
        drop(take());
        drop((b, c));
    }

    /// Roots taking new slots under a granted headroom are buffered without
    /// a notify and counted by `take_deferred`, which withdraws the rest of
    /// the grant; a freed slot is reused before the headroom is touched.
    #[test]
    fn headroom_buffers_new_roots_without_notice() {
        set_recording(true);
        drop(take());
        set_notify(Some(count_notify));
        NOTIFIED.with(|n| n.set(0));
        grant_headroom(2);
        let a = list(1);
        let b = list(1);
        let c = list(1);
        release_copy(&a);
        release_copy(&b);
        assert_eq!((NOTIFIED.with(Cell::get), len()), (0, 2));
        release_copy(&c);
        assert_eq!((NOTIFIED.with(Cell::get), len()), (1, 3));
        assert_eq!(take_deferred(), 2);
        grant_headroom(5);
        drop(a);
        let d = list(1);
        release_copy(&d);
        assert_eq!((NOTIFIED.with(Cell::get), len()), (1, 3));
        assert_eq!(take_deferred(), 0);
        let e = list(1);
        release_copy(&e);
        assert_eq!((NOTIFIED.with(Cell::get), len()), (2, 4));
        set_notify(None);
        set_recording(false);
        drop(take());
        drop((b, c, d, e));
    }

    /// Freed slots are reused last freed first, and the slots taken in slot
    /// order: a root buffered into a freed slot comes before later ones.
    #[test]
    fn freed_slots_are_reused_last_freed_first() {
        set_recording(true);
        drop(take());
        let a = list(1);
        let b = list(1);
        let c = list(1);
        let d = list(1);
        release_copy(&a);
        release_copy(&b);
        release_copy(&c);
        let (mb, mc) = (b.gc_root_mark(), c.gc_root_mark());
        drop(b);
        drop(c);
        release_copy(&d);
        assert_eq!(d.gc_root_mark(), mc);
        let e = list(1);
        release_copy(&e);
        assert_eq!(e.gc_root_mark(), mb);
        let roots = take();
        assert!(matches!(roots[0].kind(), Kind::Array(x) if ZArray::ptr_eq(x, &a)));
        assert!(matches!(roots[1].kind(), Kind::Array(x) if ZArray::ptr_eq(x, &e)));
        assert!(matches!(roots[2].kind(), Kind::Array(x) if ZArray::ptr_eq(x, &d)));
        set_recording(false);
        drop(roots);
        drop((a, d, e));
    }

    /// A reference an array held is a possible root when the array goes
    /// and other holders remain (`zend_array_destroy` releases each element
    /// with `i_zval_ptr_dtor`).
    #[test]
    fn a_reference_released_by_an_array_is_buffered() {
        set_recording(true);
        drop(take());
        let r = PhpRef::new(arr());
        let a = ZArray::from_values([Value::Reference(r.clone())]);
        assert!(!r.is_buffered());
        drop(a);
        assert!(r.is_buffered());
        assert_eq!(len(), 1);
        set_recording(false);
        drop(take());
    }

    #[test]
    fn scalars_are_not_collectable() {
        set_recording(true);
        drop(take());
        let r = PhpRef::new(Value::Int(1));
        drop(r.clone());
        assert_eq!(len(), 0);
        assert!(!r.is_buffered());
        check_possible_root(&r);
        assert_eq!(len(), 0);
        set_recording(false);
    }

    #[test]
    fn nothing_recorded_when_off() {
        set_recording(false);
        let r = PhpRef::new(arr());
        drop(r.clone());
        assert_eq!(len(), 0);
        let a = list(1);
        array_released(&a.clone());
        assert_eq!((len(), a.gc_root_mark()), (0, 0));
    }

    fn list(n: i64) -> ZArray {
        ZArray::from_values((0..n).map(Value::Int))
    }

    /// Releases one of `a`'s handles while `a` remains, as the VM's
    /// release sites do (`$b = $a; unset($b);`).
    fn release_copy(a: &ZArray) {
        let b = a.clone();
        array_released(&b);
        drop(b);
    }

    /// An array released while still held is buffered once (its mark
    /// set), and a freed buffered array leaves the buffer.
    #[test]
    fn arrays_are_buffered_once_and_leave_when_freed() {
        set_recording(true);
        drop(take());
        let a = list(3);
        assert_eq!(a.gc_root_mark(), 0);
        release_copy(&a);
        assert_eq!(len(), 1);
        assert_ne!(a.gc_root_mark(), 0);
        release_copy(&a);
        assert_eq!(len(), 1);
        let b = list(2);
        release_copy(&b);
        assert_eq!(len(), 2);
        drop(a);
        assert_eq!(len(), 1);
        drop(b);
        assert_eq!(len(), 0);
        set_recording(false);
    }

    /// The shared empty array is immutable (`zend_empty_array`): never
    /// buffered, and a write separates an unmarked copy.
    #[test]
    fn the_empty_array_is_never_buffered() {
        set_recording(true);
        drop(take());
        let e = ZArray::new();
        assert_eq!(e.gc_root_mark(), ZArray::GC_IMMUTABLE);
        release_copy(&e);
        assert_eq!(len(), 0);
        let mut w = e.clone();
        let _ = w.make_mut().push(Value::Int(1));
        assert_eq!(w.gc_root_mark(), 0);
        release_copy(&w);
        assert_eq!(len(), 1);
        drop(w);
        assert_eq!(len(), 0);
        set_recording(false);
    }

    /// The buffer holds no count: a buffered array whose other handles
    /// went is written in place (copy-on-write unchanged) and keeps its
    /// mark; a separated copy is unmarked.
    #[test]
    fn buffering_leaves_copy_on_write_alone() {
        set_recording(true);
        drop(take());
        let mut a = list(2);
        release_copy(&a);
        let mark = a.gc_root_mark();
        assert_eq!(a.refcount(), 1);
        let p = a.addr();
        let _ = a.make_mut().push(Value::Int(9));
        assert_eq!((a.addr(), a.gc_root_mark()), (p, mark));
        let mut c = a.clone();
        let _ = c.make_mut().push(Value::Int(10));
        assert_eq!(c.gc_root_mark(), 0);
        assert_eq!(len(), 1);
        drop(c);
        drop(a);
        assert_eq!(len(), 0);
        set_recording(false);
    }

    /// `take` hands the buffered arrays over in slot order, clears their
    /// marks, and holds no count once its handles are dropped.
    #[test]
    fn take_returns_buffered_arrays_and_clears_their_marks() {
        set_recording(true);
        drop(take());
        let a = list(1);
        let b = list(2);
        release_copy(&a);
        release_copy(&b);
        let roots = take();
        assert_eq!(roots.len(), 2);
        assert!(matches!(roots[0].kind(), Kind::Array(x) if ZArray::ptr_eq(x, &a)));
        assert!(matches!(roots[1].kind(), Kind::Array(x) if ZArray::ptr_eq(x, &b)));
        assert_eq!((a.gc_root_mark(), b.gc_root_mark(), len()), (0, 0, 0));
        assert_eq!(a.refcount(), 2);
        drop(roots);
        assert_eq!((a.refcount(), b.refcount()), (1, 1));
        release_copy(&a);
        assert_eq!(len(), 1);
        drop(take());
        set_recording(false);
    }

    /// Arrays set aside by `stash` are not taken, still leave when freed,
    /// and come back with `unstash`.
    #[test]
    fn stash_sets_arrays_aside() {
        set_recording(true);
        drop(take());
        let a = list(1);
        let b = list(1);
        release_copy(&a);
        release_copy(&b);
        let s = stash();
        assert_eq!((s.len(), len()), (2, 0));
        release_copy(&a);
        assert_eq!(len(), 0);
        let c = list(1);
        release_copy(&c);
        assert_eq!(len(), 1);
        drop(b);
        assert_eq!(s.len(), 1);
        assert_eq!(take().len(), 1);
        unstash(s);
        assert_eq!(len(), 1);
        let roots = take();
        assert!(matches!(roots[0].kind(), Kind::Array(x) if ZArray::ptr_eq(x, &a)));
        drop(roots);
        drop((a, c));
        set_recording(false);
    }

    /// `clear_arrays` forgets everything, also what was set aside, and
    /// clears the marks.
    #[test]
    fn clear_arrays_forgets_every_array() {
        set_recording(true);
        drop(take());
        let a = list(1);
        let b = list(1);
        release_copy(&a);
        let s = stash();
        release_copy(&b);
        clear_arrays();
        assert_eq!(
            (a.gc_root_mark(), b.gc_root_mark(), len(), s.len()),
            (0, 0, 0, 0)
        );
        unstash(s);
        assert_eq!(len(), 0);
        release_copy(&a);
        assert_eq!(len(), 1);
        drop(a);
        assert_eq!(len(), 0);
        drop(b);
        set_recording(false);
    }
}
