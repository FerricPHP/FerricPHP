// buzzs-rust-php-project - Copyright (c) 2026 git001 (Aleks)
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A list most declarations leave empty ([`Few`]).

use std::fmt;
use std::ops::Deref;
use std::rc::Rc;

/// A list that is mostly empty and never changes once its declaration is
/// finished: one word where a `Vec` is three, nothing allocated while it is
/// empty, and shared by its copies (a trait's method in every class using
/// it). A worker holds tens of thousands of declarations with several such
/// lists each.
pub struct Few<T>(Option<Rc<Vec<T>>>);

impl<T> Few<T> {
    /// An empty list.
    #[must_use]
    pub const fn new() -> Self {
        Few(None)
    }

    /// Its elements.
    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        self.0.as_deref().map_or(&[], Vec::as_slice)
    }

    /// Adds `value` at the end, of this copy alone.
    pub fn push(&mut self, value: T)
    where
        T: Clone,
    {
        Rc::make_mut(self.0.get_or_insert_with(Rc::default)).push(value);
    }
}

impl<T> Default for Few<T> {
    fn default() -> Self {
        Few::new()
    }
}

impl<T> Clone for Few<T> {
    fn clone(&self) -> Self {
        Few(self.0.clone())
    }
}

impl<T> Deref for Few<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T> From<Vec<T>> for Few<T> {
    fn from(list: Vec<T>) -> Self {
        Few((!list.is_empty()).then(|| Rc::new(list)))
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

#[cfg(test)]
mod tests {
    use super::Few;

    #[test]
    fn an_empty_list_holds_nothing() {
        assert_eq!(size_of::<Few<String>>(), size_of::<usize>());
        for list in [
            Few::<u8>::new(),
            Vec::new().into(),
            [].into_iter().collect(),
        ] {
            assert!(list.is_empty() && list.0.is_none());
            assert_eq!(list, Few::default());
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
}
