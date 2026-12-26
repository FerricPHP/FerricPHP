// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! [`KeptCaches`]: what lets a part of the run-time caches outlive the
//! request that filled it.
//!
//! php-src gives every request empty run-time caches. Here the entries of
//! some sites stay (the slots from `OpArray::kept_from` on): a method call's
//! and a property access's by a literal name, whose hit is guarded by the
//! class of the object at hand, and a call's of an internal function the
//! compiler knew. An entry is an address of a class beside what the class
//! answered, so it is right for as long as
//!
//! * the address is that class's: every class the VM has made or got from a
//!   kept link is held weakly here, which keeps its memory, and so its
//!   address, from being given to another class after it is gone. The memory of the classes that went is
//!   given back from time to time, and with it a new *generation* begins;
//!   a function's kept entries are of the generation it notes
//!   (`OpArray::cache_epoch`, [`since`]) and are cleared with the rest in another one;
//! * the class's answer depends on nothing else a later request may have
//!   otherwise, the scope that asks above all: checked when a site is
//!   filled (`zend_execute`'s `settle_kept`), and a function with an entry
//!   that is not so is cleared whole by the next request.
//!
//! A generation is one VM's: another VM has other internal classes and
//! functions.

use crate::class::Class;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

thread_local! {
    /// The generation of the VM whose request runs; 0 keeps nothing.
    static GENERATION: Cell<u32> = const { Cell::new(0) };
    /// [`since`].
    static SINCE: Cell<usize> = const { Cell::new(usize::MAX) };
    /// The last number given to a generation of any VM of the thread.
    static LAST: Cell<u32> = const { Cell::new(0) };
}

/// The running VM's generation, 0 when nothing is to be kept.
#[cfg(test)]
fn generation() -> u32 {
    GENERATION.with(Cell::get)
}

/// The first request (`request_epoch`) from which on all of the thread were
/// of the generation that is current: what a run-time cache last filled
/// then has in its kept slots is of that generation. `usize::MAX` when
/// nothing is kept.
#[inline]
pub(crate) fn since() -> usize {
    SINCE.with(Cell::get)
}

/// A number no generation had (nor a VM, [`KeptCaches::id`]); 0 once they
/// are used up.
fn new_generation() -> u32 {
    LAST.with(|last| {
        let n = last.get().checked_add(1);
        n.inspect(|&n| last.set(n)).unwrap_or(0)
    })
}

/// So many classes are held before the ones that are gone are looked for.
const SWEEP_AT: usize = 1024;

/// A VM's generation and the classes whose addresses it holds (see the
/// module's comment).
#[derive(Debug)]
pub(crate) struct KeptCaches {
    /// The VM's number, which no other VM of the thread has.
    id: u32,
    generation: Cell<u32>,
    /// `Vm::internal_fn_gen` as of the generation.
    internal_fn_gen: Cell<u64>,
    /// Every class got since the last sweep, some more than once, and those
    /// alive then.
    classes: RefCell<Vec<Weak<Class>>>,
    /// The length of `classes` the next sweep waits for ([`SWEEP_AT`] at
    /// least).
    sweep_at: Cell<usize>,
}

impl Default for KeptCaches {
    fn default() -> Self {
        KeptCaches {
            id: new_generation(),
            generation: Cell::new(0),
            internal_fn_gen: Cell::new(0),
            classes: RefCell::default(),
            sweep_at: Cell::new(0),
        }
    }
}

impl KeptCaches {
    /// Holds the address of `cls`, whose link the thread kept and hands out
    /// to this VM: another one may have made it. `held_by` is the link's
    /// note of the last VM it was handed out to, 0 at first.
    #[inline]
    pub(crate) fn class_handed_out(&self, cls: &Rc<Class>, held_by: &Cell<u32>) {
        if held_by.get() != self.id || self.id == 0 {
            held_by.set(self.id);
            self.class_made(cls);
        }
    }

    /// Holds the address of `cls`, a class just made.
    #[cold]
    #[inline(never)]
    pub(crate) fn class_made(&self, cls: &Rc<Class>) {
        let mut classes = self.classes.borrow_mut();
        let len = classes.len();
        if len == classes.capacity() {
            // (The VM's memory, not the request's.)
            php_memlimit::persistent(|| classes.reserve(len.max(64)));
        }
        classes.push(Rc::downgrade(cls));
    }

    /// A request of the VM begins, with internal functions as of
    /// `internal_fn_gen`. No code of the VM runs now, so the addresses of
    /// the classes that are gone may be given up, in a new generation.
    pub(crate) fn activate(&self, internal_fn_gen: u64) {
        let swept = self.sweep();
        let functions = self.internal_fn_gen.replace(internal_fn_gen) != internal_fn_gen;
        if swept || functions || self.generation.get() == 0 {
            self.generation.set(new_generation());
        }
        let generation = self.generation.get();
        if generation == 0 {
            SINCE.with(|s| s.set(usize::MAX));
        } else if GENERATION.with(Cell::get) != generation {
            SINCE.with(|s| s.set(crate::zend_execute::request_epoch()));
        }
        GENERATION.with(|g| g.set(generation));
    }

    /// Lets go of the classes that are gone, once there are many to look
    /// at; whether there was one.
    fn sweep(&self) -> bool {
        let mut classes = self.classes.borrow_mut();
        if classes.len() < self.sweep_at.get().max(SWEEP_AT) {
            return false;
        }
        let mut gone = false;
        // (Frees memory another request allocated: not this one's usage.)
        php_memlimit::persistent(|| {
            classes.retain(|c| {
                let alive = c.strong_count() > 0;
                gone |= !alive;
                alive
            });
        });
        classes.sort_unstable_by_key(|c| c.as_ptr() as usize);
        classes.dedup_by(|a, b| Weak::ptr_eq(a, b));
        self.sweep_at.set(classes.len() * 2);
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A generation lasts until a class's address is given up or an
    /// internal function changes; two VMs never share one.
    #[test]
    fn a_generation_ends_with_an_address() {
        let vm = crate::Vm::new(&crate::VmOptions::default(), Box::new(std::io::sink()));
        let alive = vm.classes.get(b"exception".as_slice()).cloned();
        let alive = alive.expect("a builtin class");
        let kept = KeptCaches::default();
        kept.activate(7);
        let first = generation();
        assert_ne!(first, 0);
        for _ in 0..SWEEP_AT {
            kept.class_made(&alive);
        }
        // (All are alive: nothing is given up; one hold of each is enough.)
        kept.activate(7);
        assert_eq!(generation(), first);
        assert_eq!(kept.classes.borrow().len(), 1);
        kept.activate(8);
        let second = generation();
        assert_ne!(second, first);
        kept.classes.borrow_mut().push(Weak::new());
        kept.activate(8);
        assert_eq!(generation(), second, "too few to look at");
        for _ in 0..SWEEP_AT {
            kept.class_made(&alive);
        }
        kept.activate(8);
        let third = generation();
        assert!(third != second && third != first);
        assert_eq!(kept.classes.borrow().len(), 1);
        // What was filled in another VM's requests is not kept, nor what
        // was before them.
        let other = KeptCaches::default();
        crate::zend_execute::next_request_epoch();
        let epoch = crate::zend_execute::request_epoch();
        assert!(since() < epoch);
        other.activate(8);
        assert_ne!(generation(), third);
        assert_eq!(since(), epoch);
        crate::zend_execute::next_request_epoch();
        other.activate(8);
        assert_eq!(since(), epoch);
        // A link's class is held once by the VM it is handed out to.
        let held_by = Cell::new(0);
        for (vm, held) in [(&kept, 2), (&kept, 2), (&other, 1), (&other, 1)] {
            vm.class_handed_out(&alive, &held_by);
            assert_eq!(vm.classes.borrow().len(), held);
        }
        kept.activate(8);
        assert_eq!(generation(), third);
    }
}
