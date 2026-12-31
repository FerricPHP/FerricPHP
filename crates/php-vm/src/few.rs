// buzzs-rust-php-project - Copyright (c) 2026 git001 (Aleks)
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A list most declarations leave empty ([`Few`]).

use std::alloc::{self, Layout};
use std::cell::Cell;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Deref;
use std::ptr::{self, NonNull};

/// A list that is mostly empty and never changes once its declaration is
/// finished: one word where a `Vec` is three, nothing allocated while it is
/// empty, and shared by its copies (a trait's method in every class using
/// it). A worker holds tens of thousands of declarations with several such
/// lists each.
///
/// The word is the address of a block with a [`Head`] and the elements. With
/// its lowest bit set nothing counts who has the list: copies and drops do
/// not look at what it points to.
pub struct Few<T>(NonNull<Head>, PhantomData<T>);

/// What lies before the elements. (8-byte aligned for them.)
#[repr(C, align(8))]
struct Head {
    holders: Cell<usize>,
    len: usize,
}

/// The bit of an address that says that nothing is counted there.
const UNCOUNTED: usize = 1;

/// The [`Head`] of all empty lists.
#[repr(align(8))]
struct Empty(#[allow(dead_code)] [usize; 2]);
static EMPTY: Empty = Empty([0, 0]);
const _: () = assert!(size_of::<Empty>() == size_of::<Head>());

impl<T> Few<T> {
    /// An empty list.
    #[must_use]
    pub const fn new() -> Self {
        let head = (&raw const EMPTY).cast::<Head>().cast_mut();
        // SAFETY: within the static, so not null.
        let head = unsafe { NonNull::new_unchecked(head.byte_add(UNCOUNTED)) };
        Few(head, PhantomData)
    }

    #[inline]
    fn head(&self) -> *mut Head {
        self.0.as_ptr().map_addr(|a| a & !UNCOUNTED)
    }

    fn is_counted(&self) -> bool {
        self.0.addr().get() & UNCOUNTED == 0
    }

    /// The layout of a block of `len` elements.
    fn layout(len: usize) -> Layout {
        const { assert!(align_of::<T>() <= align_of::<Head>()) };
        let elements = Layout::array::<T>(len).expect("a list in memory");
        let (all, _) = (Layout::new::<Head>().extend(elements)).expect("a list in memory");
        all
    }

    /// Its elements.
    #[inline]
    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        let head = self.head();
        // SAFETY: a head and its elements, which nothing changes; after the
        // one of all empty lists there are none.
        unsafe { std::slice::from_raw_parts(head.add(1).cast::<T>(), (*head).len) }
    }

    /// The bytes a list of `len` elements takes in memory.
    pub(crate) fn size(len: usize) -> usize {
        Self::layout(len).size()
    }

    /// The list of `elements` at `to`, which is not counted.
    ///
    /// # Safety
    /// [`size`](Self::size) bytes can be written there, 8-byte aligned. They
    /// stay as they are for as long as the result or a copy of it is looked
    /// at. (It may be dropped after that.)
    pub(crate) unsafe fn write_to(
        to: NonNull<u8>,
        elements: impl ExactSizeIterator<Item = T>,
    ) -> Self {
        let head = to.cast::<Head>();
        let most = elements.len();
        let mut len = 0;
        for element in elements.take(most) {
            // SAFETY: one of `most` places after the head.
            unsafe { head.add(1).cast::<T>().add(len).write(element) };
            len += 1;
        }
        let holders = Cell::new(1);
        // SAFETY: the contract.
        unsafe { head.write(Head { holders, len }) };
        Few(head.map_addr(|a| a | UNCOUNTED), PhantomData)
    }

    /// Adds `value` at the end, of this copy alone.
    pub fn push(&mut self, value: T)
    where
        T: Clone,
    {
        let mut list = Vec::with_capacity(self.len() + 1);
        list.extend_from_slice(self);
        list.push(value);
        *self = list.into();
    }
}

impl<T> Drop for Few<T> {
    fn drop(&mut self) {
        if !self.is_counted() {
            return;
        }
        let head = self.head();
        // SAFETY: a block `from` made. The last to have it drops the
        // elements, once, and frees it.
        unsafe {
            let others = (*head).holders.get() - 1;
            (*head).holders.set(others);
            if others == 0 {
                let len = (*head).len;
                ptr::drop_in_place(ptr::slice_from_raw_parts_mut(head.add(1).cast::<T>(), len));
                alloc::dealloc(head.cast(), Self::layout(len));
            }
        }
    }
}

impl<T> Default for Few<T> {
    fn default() -> Self {
        Few::new()
    }
}

impl<T> Clone for Few<T> {
    fn clone(&self) -> Self {
        if self.is_counted() {
            // SAFETY: a block `from` made, which `self` has.
            let holders = unsafe { &(*self.head()).holders };
            holders.set(holders.get().checked_add(1).expect("holders in memory"));
        }
        Few(self.0, PhantomData)
    }
}

impl<T> Deref for Few<T> {
    type Target = [T];
    #[inline]
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T> From<Vec<T>> for Few<T> {
    fn from(mut list: Vec<T>) -> Self {
        let len = list.len();
        if len == 0 {
            return Few::new();
        }
        let layout = Self::layout(len);
        // SAFETY: the size is not zero. The elements move into the block,
        // the vector's are forgotten.
        unsafe {
            #[allow(clippy::cast_ptr_alignment)] // the layout's
            let Some(head) = NonNull::new(alloc::alloc(layout).cast::<Head>()) else {
                alloc::handle_alloc_error(layout);
            };
            let holders = Cell::new(1);
            head.write(Head { holders, len });
            ptr::copy_nonoverlapping(list.as_ptr(), head.add(1).cast::<T>().as_ptr(), len);
            list.set_len(0);
            Few(head, PhantomData)
        }
    }
}

impl<T> FromIterator<T> for Few<T> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Vec::from_iter(items).into()
    }
}

impl<'a, T> IntoIterator for &'a Few<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: fmt::Debug> fmt::Debug for Few<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_slice().fmt(f)
    }
}

impl<T: PartialEq> PartialEq for Few<T> {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<T: Eq> Eq for Few<T> {}

impl<T: PartialEq, const N: usize> PartialEq<[T; N]> for Few<T> {
    fn eq(&self, other: &[T; N]) -> bool {
        self.as_slice() == other
    }
}

/// One value, held as the elements of a [`Few`] are.
pub struct One<T>(Few<T>);

impl<T> One<T> {
    #[must_use]
    pub fn new(value: T) -> Self {
        One(vec![value].into())
    }

    /// The element of `list`.
    ///
    /// # Safety
    /// It is the only one, or there is none and the result and its copies
    /// are not looked at, only dropped.
    pub(crate) unsafe fn of(list: Few<T>) -> Self {
        One(list)
    }
}

impl<T> Deref for One<T> {
    type Target = T;
    #[inline]
    fn deref(&self) -> &T {
        debug_assert_eq!(self.0.len(), 1);
        // SAFETY: the element after the head: it is a list of one.
        unsafe { &*self.0.head().add(1).cast::<T>() }
    }
}

impl<T> Clone for One<T> {
    fn clone(&self) -> Self {
        One(self.0.clone())
    }
}

impl<T: PartialEq> PartialEq for One<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: fmt::Debug> fmt::Debug for One<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn an_empty_list_holds_nothing() {
        assert_eq!(size_of::<Option<Few<String>>>(), size_of::<usize>());
        for list in [
            Few::<u8>::new(),
            Vec::new().into(),
            [].into_iter().collect(),
        ] {
            assert!(list.is_empty() && !list.is_counted());
            assert_eq!(list, Few::default());
            assert_eq!(list.clone(), []);
        }
    }

    #[test]
    fn copies_share_their_elements_until_one_grows() {
        let mut a: Few<u8> = vec![1, 2].into();
        let b = a.clone();
        assert!(std::ptr::eq(a.as_slice(), b.as_slice()));
        a.push(3);
        assert_eq!(a, [1, 2, 3]);
        assert_eq!(b, [1, 2]);
        assert_eq!((&b).into_iter().sum::<u8>(), 3);
        assert_eq!(format!("{b:?}"), "[1, 2]");
    }

    /// The memory may be another list's by the time the last copy goes.
    #[test]
    fn an_uncounted_list_is_not_looked_at_by_copies_and_drops() {
        let mut memory = vec![0_u64; Few::<Rc<u8>>::size(2).div_ceil(8)];
        let element = Rc::new(7);
        let elements = [element.clone(), element.clone()].into_iter();
        // SAFETY: room for two, read before it is written again.
        let a = unsafe { Few::write_to(NonNull::from(&mut memory[..]).cast(), elements) };
        assert!(!a.is_counted() && a.iter().all(|e| Rc::ptr_eq(e, &element)));
        memory.fill(u64::MAX);
        drop((a.clone(), a));
        assert_eq!(Rc::strong_count(&element), 3);
    }

    #[test]
    fn the_elements_go_with_the_last_copy() {
        let element = Rc::new(7);
        let a: Few<_> = vec![element.clone(), element.clone()].into();
        let (b, one) = (a.clone(), One::new(element.clone()));
        assert_eq!((Rc::strong_count(&element), **one), (4, 7));
        drop(a);
        assert_eq!(Rc::strong_count(&element), 4);
        drop((b, one.clone()));
        assert_eq!(Rc::strong_count(&element), 2);
        drop(one);
        assert_eq!(Rc::strong_count(&element), 1);
    }
}
