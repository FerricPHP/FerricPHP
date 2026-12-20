// buzzs-rust-php-project - Copyright (c) 2026 Aleks <al-git001@none.at>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! [`ResetCell`]: a class's per-request state (a constant's value, the
//! property defaults, the enum cases) that knows whether it was written
//! since it was last put back to its fresh state, so the end of a request
//! and the next request's declaration leave an untouched class alone.
//!
//! A php-fpm worker inherits the master's classes copy-on-write: every
//! write to them, even of the value already there or of a `RefCell`'s
//! borrow flag, copies the page into the worker. The check here reads a
//! [`Cell`], which writes nothing.

use std::cell::{BorrowError, Cell, Ref, RefCell, RefMut};

/// A [`RefCell`] with a flag set by every mutable borrow.
#[derive(Debug, Default)]
pub struct ResetCell<T> {
    value: RefCell<T>,
    /// Written (borrowed mutably) since [`ResetCell::mark_fresh`].
    dirty: Cell<bool>,
}

impl<T> ResetCell<T> {
    /// A cell holding `value`, which counts as fresh.
    pub const fn new(value: T) -> Self {
        Self {
            value: RefCell::new(value),
            dirty: Cell::new(false),
        }
    }

    /// [`RefCell::borrow`].
    #[inline]
    #[track_caller]
    pub fn borrow(&self) -> Ref<'_, T> {
        self.value.borrow()
    }

    /// [`RefCell::try_borrow`].
    #[inline]
    pub fn try_borrow(&self) -> Result<Ref<'_, T>, BorrowError> {
        self.value.try_borrow()
    }

    /// [`RefCell::try_borrow_unguarded`]: a read that writes nothing, not
    /// even the borrow flag.
    ///
    /// # Safety
    /// As [`RefCell::try_borrow_unguarded`]: no mutable borrow of the cell
    /// may start while the returned reference is in use.
    #[inline]
    pub unsafe fn try_borrow_unguarded(&self) -> Result<&T, BorrowError> {
        // SAFETY: the caller's.
        unsafe { self.value.try_borrow_unguarded() }
    }

    /// [`RefCell::borrow_mut`]; the cell is no longer fresh.
    #[inline]
    #[track_caller]
    pub fn borrow_mut(&self) -> RefMut<'_, T> {
        if !self.dirty.get() {
            self.dirty.set(true);
        }
        self.value.borrow_mut()
    }

    /// Whether the cell was written since it was last fresh.
    #[inline]
    pub fn is_dirty(&self) -> bool {
        self.dirty.get()
    }

    /// The value now is the fresh state (a link's result, a put-back).
    #[inline]
    pub fn mark_fresh(&self) {
        if self.dirty.get() {
            self.dirty.set(false);
        }
    }

    /// Puts `fresh()` back when the cell was written, and marks it fresh.
    pub fn restore_with(&self, fresh: impl FnOnce() -> T) {
        if self.dirty.get() {
            *self.value.borrow_mut() = fresh();
            self.dirty.set(false);
        }
    }

    /// Stores `cleared()` when the cell was written (it stays written: the
    /// cleared value is not its fresh state).
    pub fn clear_with(&self, cleared: impl FnOnce() -> T) {
        if self.dirty.get() {
            *self.value.borrow_mut() = cleared();
        }
    }
}

impl<T: Clone> Clone for ResetCell<T> {
    fn clone(&self) -> Self {
        Self {
            value: RefCell::new(self.value.borrow().clone()),
            dirty: Cell::new(self.dirty.get()),
        }
    }
}

#[cfg(test)]
#[path = "resetcell_tests.rs"]
mod tests;
