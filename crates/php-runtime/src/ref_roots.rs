// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The possible-root buffers for references and arrays
//! (`gc_check_possible_root`, Zend/zend_gc.c), consumed by the VM's cycle
//! collector.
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
//! already" is one load in the block's own header. A block leaves the
//! buffer when it is freed (`GC_REMOVE_FROM_BUFFER`); its slot is then free
//! for the next root, which takes it without a threshold check, as
//! php-src's unused list hands it out (`GC_FETCH_UNUSED`).

use crate::array::{ArrBox, ZArray};
use crate::reference::{PhpRef, RefBox};
use crate::value::Value;
use std::cell::{Cell, RefCell};

thread_local! {
    static RECORDING: Cell<bool> = const { Cell::new(false) };
    static NOTIFY: Cell<Option<fn()>> = const { Cell::new(None) };
    static REFS: RefCell<Roots<RefBox>> = const { RefCell::new(Roots::new()) };
    static ARRAYS: RefCell<Roots<ArrBox>> = const { RefCell::new(Roots::new()) };
    /// Slots of roots freed while buffered since the buffer was last
    /// emptied: php-src takes a freed root out of the buffer
    /// (`GC_REMOVE_FROM_BUFFER`) and the next root reuses its slot
    /// (`GC_FETCH_UNUSED`), which hands out no new slot, so it neither
    /// moves nor checks the threshold. Each one lets the next root be
    /// buffered without [`NOTIFY`].
    static FREED: Cell<usize> = const { Cell::new(0) };
    /// Runs a buffer's growth outside `memory_get_usage()`, as php-src's
    /// root buffer is allocated persistently (set by the VM; without it
    /// the growth is counted).
    static PERSISTENT: Cell<Option<fn(&mut dyn FnMut())>> = const { Cell::new(None) };
}

/// Sets the function a root buffer's growth runs in (the VM's
/// `php_memlimit::persistent`, which leaves it out of
/// `memory_get_usage()`, as php-src allocates its root buffer with
/// `pemalloc`).
pub fn set_persistent_scope(f: Option<fn(&mut dyn FnMut())>) {
    let _ = PERSISTENT.try_with(|p| p.set(f));
}

/// `v.push(x)`, growing `v` in the [`PERSISTENT`] scope.
#[inline]
fn push_persistent<T>(v: &mut Vec<T>, x: T) {
    if v.len() == v.capacity() {
        reserve_persistent(v);
    }
    v.push(x);
}

/// Grows `v` (amortized doubling) in the [`PERSISTENT`] scope.
#[cold]
#[inline(never)]
fn reserve_persistent<T>(v: &mut Vec<T>) {
    match PERSISTENT.try_with(Cell::get).ok().flatten() {
        Some(scope) => scope(&mut || v.reserve(1)),
        None => v.reserve(1),
    }
}

/// One slot of a root buffer.
struct Slot<T> {
    /// The buffered block; null while unused.
    block: *const T,
    /// 0 while the entry is in the buffer; otherwise the [`Stash`] it was
    /// set aside in.
    stash: u32,
}

impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Slot<T> {}

impl<T> Slot<T> {
    const UNUSED: Slot<T> = Slot {
        block: std::ptr::null(),
        stash: 0,
    };
}

/// A root buffer: slot `i` is the one whose block's mark is `i + 1`. Freed
/// slots are reused last-in first-out (`GC_FETCH_UNUSED`), and a
/// collection takes the entries in slot order.
struct Roots<T> {
    slots: Vec<Slot<T>>,
    /// Unused slots below `slots.len()`, the last freed on top.
    unused: Vec<u32>,
    /// Entries in the buffer (not set aside).
    live: usize,
    /// Occupied slots (in the buffer or set aside).
    used: usize,
    /// The last [`Stash`] number handed out.
    last_stash: u32,
}

impl<T> Roots<T> {
    const fn new() -> Roots<T> {
        Roots {
            slots: Vec::new(),
            unused: Vec::new(),
            live: 0,
            used: 0,
            last_stash: 0,
        }
    }

    /// Buffers `block`; its mark, or `None` when the buffer cannot number
    /// another slot.
    fn insert(&mut self, block: *const T) -> Option<u32> {
        let i = match self.unused.pop() {
            Some(i) => i,
            None => {
                let i = u32::try_from(self.slots.len()).ok()?;
                if i >= ZArray::GC_IMMUTABLE - 1 {
                    return None;
                }
                push_persistent(&mut self.slots, Slot::UNUSED);
                i
            }
        };
        self.slots[i as usize] = Slot { block, stash: 0 };
        self.live += 1;
        self.used += 1;
        Some(i + 1)
    }

    /// Frees slot `i` (its entry was taken or its block freed); whether
    /// the entry was in the buffer (not set aside).
    fn release(&mut self, i: usize) -> bool {
        let in_buffer = self.slots[i].stash == 0;
        self.slots[i] = Slot::UNUSED;
        self.used -= 1;
        if in_buffer {
            self.live -= 1;
        }
        if self.used == 0 {
            // Nothing left: the slots are numbered from the start again
            // (php-src compacts its buffer when a run empties it).
            self.slots.clear();
            self.unused.clear();
        } else {
            #[allow(clippy::cast_possible_truncation)] // slots are numbered by u32
            push_persistent(&mut self.unused, i as u32);
        }
        in_buffer
    }

    /// `GC_REMOVE_FROM_BUFFER` of `block`, whose mark is `mark`: whether a
    /// slot was freed.
    fn remove(&mut self, block: *const T, mark: u32) -> bool {
        let i = (mark - 1) as usize;
        if !self
            .slots
            .get(i)
            .is_some_and(|s| std::ptr::eq(s.block, block))
        {
            return false;
        }
        self.release(i);
        true
    }

    /// Takes the blocks in the buffer (not those set aside), in slot order;
    /// their slots are freed. The caller clears their marks.
    fn take(&mut self) -> Vec<*const T> {
        let mut out = Vec::with_capacity(self.live);
        // (`release` empties the slots when it frees the last one.)
        let mut i = 0;
        while let Some(&s) = self.slots.get(i) {
            if !s.block.is_null() && s.stash == 0 {
                out.push(s.block);
                self.release(i);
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

/// Whether roots are recorded.
#[inline(always)]
fn recording() -> bool {
    RECORDING.try_with(Cell::get).unwrap_or(false)
}

/// Before a new root is buffered: a slot freed by a root that died while
/// buffered is reused; otherwise the collector may run (and empty the
/// buffer) before the new root is added (`gc_possible_root_when_full`).
fn before_new_root() {
    if !reuse_freed_slot() {
        if let Some(f) = NOTIFY.try_with(Cell::get).ok().flatten() {
            f();
        }
    }
}

/// `gc_check_possible_root` of an array one of whose handles is being
/// released while others remain (the VM calls it at the release sites
/// that check, never at the `_nogc` ones): buffers it unless it is
/// buffered already or immutable (its mark, tested by the caller too) or
/// nothing is recorded.
#[inline(never)]
pub fn array_released(a: &ZArray) {
    if a.gc_root_mark() != 0 || !recording() {
        return;
    }
    before_new_root();
    if a.gc_root_mark() != 0 {
        return;
    }
    let block = a.block();
    let _ = ARRAYS.try_with(|b| {
        if let Ok(mut b) = b.try_borrow_mut() {
            if let Some(mark) = b.insert(block) {
                // SAFETY: `a` keeps the block alive.
                unsafe { ZArray::set_block_mark(block, mark) };
            }
        }
    });
}

/// `GC_REMOVE_FROM_BUFFER` of the array block `p`, being freed, whose mark
/// is `mark` (not 0): its slot is freed (the next root reuses it), unless
/// the slot holds another block. Nothing here drops a value.
#[inline(never)]
pub(crate) fn array_freed(p: *const ArrBox, mark: u32) {
    if mark == ZArray::GC_IMMUTABLE {
        return;
    }
    let freed = ARRAYS
        .try_with(|b| b.try_borrow_mut().is_ok_and(|mut b| b.remove(p, mark)))
        .unwrap_or(false);
    if freed {
        buffered_freed();
    }
}

/// `GC_REMOVE_FROM_BUFFER` of the reference block `p`, being freed, whose
/// mark is `mark` (not 0).
#[cold]
#[inline(never)]
pub(crate) fn ref_freed(p: *const RefBox, mark: u32) {
    let freed = REFS
        .try_with(|b| b.try_borrow_mut().is_ok_and(|mut b| b.remove(p, mark)))
        .unwrap_or(false);
    if freed {
        buffered_freed();
    }
}

/// Forgets every buffered array, also those set aside, clearing their
/// marks (the request's end: `gc_reset`). Takes no handle.
pub fn clear_arrays() {
    let blocks = ARRAYS
        .try_with(|b| {
            b.try_borrow_mut()
                .map(|mut b| b.clear())
                .unwrap_or_default()
        })
        .unwrap_or_default();
    for p in blocks {
        // SAFETY: an occupied slot's block is alive: it leaves the buffer
        // before it is freed.
        unsafe { ZArray::set_block_mark(p, 0) };
    }
}

/// A buffered root was freed: its slot is free for the next root.
#[cold]
fn buffered_freed() {
    let _ = FREED.try_with(|n| n.set(n.get() + 1));
}

/// Takes one freed slot, if there is one (see [`FREED`]).
fn reuse_freed_slot() -> bool {
    FREED
        .try_with(|n| {
            let k = n.get();
            if k > 0 {
                n.set(k - 1);
            }
            k > 0
        })
        .unwrap_or(false)
}

/// `GC_HAS_UNUSED()` for a root of another kind (an object, which the VM
/// buffers itself): takes a slot freed by a buffered reference or array,
/// if there is one. php-src has one root buffer and one list of unused
/// slots, so the next root of any kind reuses such a slot without
/// checking the threshold.
#[inline]
#[must_use]
pub fn take_freed_slot() -> bool {
    reuse_freed_slot()
}

/// The buffer was emptied: no freed slot is left to reuse.
fn forget_freed_slots() {
    let _ = FREED.try_with(|n| n.set(0));
}

/// Called by `PhpRef::drop` when a handle is released, others remain and
/// the reference is not buffered. Costs one thread-local load while
/// recording is off.
#[inline]
pub(crate) fn released(r: &PhpRef) {
    if recording() {
        buffer(r);
    }
}

/// [`released`] while recording: buffers the reference if it holds an
/// array or object (only those can close a cycle, `Z_COLLECTABLE`).
#[inline(never)]
fn buffer(r: &PhpRef) {
    if r.is_buffered() || !r.holds_collectable() {
        return;
    }
    before_new_root();
    if r.is_buffered() {
        return;
    }
    let block = r.block();
    let _ = REFS.try_with(|b| {
        if let Ok(mut b) = b.try_borrow_mut() {
            if let Some(mark) = b.insert(block) {
                r.set_gc_mark(mark);
            }
        }
    });
}

/// `gc_check_possible_root` for a reference a live temporary or loop
/// variable holds after a collection (`zend_gc_check_root_tmpvars`):
/// buffers it like a release of one of its handles would.
pub fn check_possible_root(r: &PhpRef) {
    if r.gc_mark() == 0 && recording() {
        buffer(r);
    }
}

/// Takes the buffered references, then the buffered arrays, as strong
/// handles, and empties the buffers (roots set aside by [`stash`] stay).
#[must_use]
pub fn take() -> Vec<Value> {
    forget_freed_slots();
    let refs = REFS
        .try_with(|b| b.try_borrow_mut().map(|mut b| b.take()).unwrap_or_default())
        .unwrap_or_default();
    let arrays = ARRAYS
        .try_with(|b| b.try_borrow_mut().map(|mut b| b.take()).unwrap_or_default())
        .unwrap_or_default();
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

/// Number of buffered references and arrays (not set aside).
#[must_use]
pub fn len() -> usize {
    REFS.try_with(|b| b.try_borrow().map_or(0, |b| b.live))
        .unwrap_or(0)
        + ARRAYS
            .try_with(|b| b.try_borrow().map_or(0, |b| b.live))
            .unwrap_or(0)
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
        let refs = if self.refs == 0 {
            0
        } else {
            REFS.try_with(|b| b.try_borrow().map_or(0, |b| b.stashed(self.refs)))
                .unwrap_or(0)
        };
        let arrays = if self.arrays == 0 {
            0
        } else {
            ARRAYS
                .try_with(|b| b.try_borrow().map_or(0, |b| b.stashed(self.arrays)))
                .unwrap_or(0)
        };
        refs + arrays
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
    Stash {
        refs: REFS
            .try_with(|b| b.try_borrow_mut().map_or(0, |mut b| b.stash()))
            .unwrap_or(0),
        arrays: ARRAYS
            .try_with(|b| b.try_borrow_mut().map_or(0, |mut b| b.stash()))
            .unwrap_or(0),
    }
}

/// Puts set-aside roots back in the buffer. They keep their slots, which
/// are below those of roots buffered since unless a freed slot was reused.
pub fn unstash(s: Stash) {
    // The collector counts the buffer afresh after this ([`len`]): a slot
    // freed before is no longer one to reuse.
    forget_freed_slots();
    let _ = REFS.try_with(|b| {
        if let Ok(mut b) = b.try_borrow_mut() {
            b.unstash(s.refs);
        }
    });
    let _ = ARRAYS.try_with(|b| {
        if let Ok(mut b) = b.try_borrow_mut() {
            b.unstash(s.arrays);
        }
    });
}

/// Turns recording on or off; returns the previous setting.
pub fn set_recording(on: bool) -> bool {
    RECORDING.try_with(|r| r.replace(on)).unwrap_or(false)
}

/// Sets the function called before a new root is buffered.
pub fn set_notify(f: Option<fn()>) {
    let _ = NOTIFY.try_with(|n| n.set(f));
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(matches!(&roots[0], Value::Reference(r) if PhpRef::ptr_eq(r, &a)));
        assert!(matches!(&roots[1], Value::Reference(r) if PhpRef::ptr_eq(r, &b)));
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
            .all(|(v, r)| matches!(v, Value::Reference(x) if PhpRef::ptr_eq(x, r))));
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
        assert!(matches!(&roots[0], Value::Reference(r) if PhpRef::ptr_eq(r, &b)));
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
        assert!(matches!(&roots[0], Value::Array(x) if ZArray::ptr_eq(x, &a)));
        assert!(matches!(&roots[1], Value::Array(x) if ZArray::ptr_eq(x, &b)));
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
        assert!(matches!(&roots[0], Value::Array(x) if ZArray::ptr_eq(x, &a)));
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
