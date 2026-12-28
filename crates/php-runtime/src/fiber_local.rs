// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! State a library keeps for the calls under way, once for each stack.
//!
//! php-src keeps what a call needs in the call's C stack frame, and each
//! fiber has a C stack of its own. A library here that keeps a stack of its
//! running calls in a thread-local (a callback has to find the call that
//! made it) mixes them up when a fiber suspends inside a callback: the calls
//! of several fibers don't end innermost first. [`FiberLocal`] holds one
//! value for each stack; the VM names the running one when it switches
//! ([`set_current`]).

use std::cell::{Cell, RefCell};

thread_local! {
    /// The running stack: 0 for the thread's own, else a fiber's number.
    static CURRENT: Cell<u64> = const { Cell::new(0) };
    /// The number given last.
    static LAST: Cell<u64> = const { Cell::new(0) };
}

/// The number of the running stack.
#[inline]
#[must_use]
pub fn current() -> u64 {
    CURRENT.with(Cell::get)
}

/// Another stack runs from now on; returns the number of the one that ran.
#[inline]
pub fn set_current(stack: u64) -> u64 {
    CURRENT.with(|c| c.replace(stack))
}

/// A number for a fiber's new stack, never given twice in a thread.
#[must_use]
pub fn new_stack() -> u64 {
    LAST.with(|l| {
        l.set(l.get() + 1);
        l.get()
    })
}

/// A value of [`FiberLocal`]: its default is what a new stack starts with.
pub trait PerFiber: Default {
    /// Whether it is as at the start (no call under way): not worth
    /// keeping for its stack.
    fn is_idle(&self) -> bool;
}

impl<T> PerFiber for Vec<T> {
    fn is_idle(&self) -> bool {
        self.is_empty()
    }
}

/// One `T` for each stack. The switch itself costs nothing here: the first
/// use on another stack than the last one exchanges the values.
#[derive(Debug, Default)]
pub struct FiberLocal<T> {
    /// The stack [`Self::value`] belongs to.
    owner: Cell<u64>,
    value: RefCell<T>,
    /// The values of other stacks with calls under way.
    others: RefCell<Vec<(u64, T)>>,
}

impl<T: PerFiber> FiberLocal<T> {
    /// `value` for the thread's own stack.
    pub const fn new(value: T) -> Self {
        Self {
            owner: Cell::new(0),
            value: RefCell::new(value),
            others: RefCell::new(Vec::new()),
        }
    }

    /// The running stack's value. Don't hold a borrow of it while PHP code
    /// runs.
    #[inline]
    pub fn get(&self) -> &RefCell<T> {
        if self.owner.get() != current() {
            self.change();
        }
        &self.value
    }

    #[cold]
    fn change(&self) {
        let to = current();
        let from = self.owner.replace(to);
        let mut others = self.others.borrow_mut();
        let own = others
            .iter()
            .position(|(stack, _)| *stack == to)
            .map_or_else(T::default, |i| others.swap_remove(i).1);
        let old = self.value.replace(own);
        if !old.is_idle() {
            others.push((from, old));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_of_several_stacks_end_in_any_order() {
        let calls: FiberLocal<Vec<&str>> = FiberLocal::new(Vec::new());
        let on = |stack| assert_ne!(set_current(stack), stack);
        let (a, b) = (new_stack(), new_stack());
        assert_ne!(a, b);
        calls.get().borrow_mut().push("main");
        on(a);
        assert!(calls.get().borrow().is_empty());
        calls.get().borrow_mut().push("a1");
        calls.get().borrow_mut().push("a2");
        on(b);
        calls.get().borrow_mut().push("b1");
        on(a);
        assert_eq!(calls.get().borrow_mut().pop(), Some("a2"));
        assert_eq!(calls.get().borrow_mut().pop(), Some("a1"));
        on(0);
        assert_eq!(*calls.get().borrow(), ["main"]);
        on(b);
        assert_eq!(*calls.get().borrow(), ["b1"]);
        calls.get().borrow_mut().clear();
        on(0);
        assert_eq!(calls.get().borrow_mut().pop(), Some("main"));
        // Nothing is kept for a stack without calls.
        assert!(calls.others.borrow().is_empty());
    }
}
