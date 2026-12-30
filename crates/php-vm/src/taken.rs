// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The classes the types of declarations took last, one table for the
//! thread, so that a declaration is only read once it is finished.
//!
//! A type is known in it by a [`Number`] of its own, which it gets with the
//! first class it takes and no other type is ever given. (Its address would
//! not do: a type that comes to lie where one was would take the classes of
//! that one, which it does not name.) Numbers are given in turn, so types
//! share a place only once more than [`PLACES`] have one; the older one then
//! has its classes looked up by name again.

use crate::class::Class;
use crate::lookup_memo::{release, zeroed_table};
use std::cell::{Cell, OnceCell};
use std::rc::{Rc, Weak};

/// How many types the table has room for, a power of two. (A framework's
/// pages pass objects to some thousand of them.)
const PLACES: usize = 2048;

/// What a type took last. Zeros: nothing.
#[repr(C)]
struct Entry {
    /// Two classes, newest first (a property or parameter that takes objects
    /// of two classes in turn finds both): their addresses, held weakly
    /// (`Weak::into_raw`), so that no other class is given them; 0 for none.
    classes: [Cell<usize>; 2],
    /// The request ([`this_request`]) in which one of them came in by an
    /// alias, which another request may not have; 0 for none: a class has its
    /// own name and its ancestors' in all of them.
    alias_in: Cell<usize>,
    /// The type's number.
    of: Cell<u32>,
}

impl Entry {
    /// Whether the classes are right in the running request.
    #[inline]
    fn holds(&self) -> bool {
        let request = self.alias_in.get();
        request == 0 || request == this_request()
    }

    fn give_to(&self, number: u32) {
        self.of.set(number);
        self.alias_in.set(0);
        for class in &self.classes {
            release(class.replace(0));
        }
    }
}

type Entries = [Entry; PLACES];

/// The entries of a thread whose types took no class yet.
struct Nothing(Entries);
// SAFETY: nobody writes to them: `learn` makes the thread's own first.
unsafe impl Sync for Nothing {}
static NOTHING: Nothing = Nothing(
    [const {
        Entry {
            classes: [const { Cell::new(0) }; 2],
            alias_in: Cell::new(0),
            of: Cell::new(0),
        }
    }; PLACES],
);

/// The thread's entries, without memory until a type takes a class.
struct Table(OnceCell<Box<Entries>>);

impl Table {
    fn clear(&self) {
        for e in self.0.get().into_iter().flat_map(|t| t.iter()) {
            e.give_to(0);
        }
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        ENTRIES.set(&raw const NOTHING.0);
        self.clear();
    }
}

thread_local! {
    static TABLE: Table = const { Table(OnceCell::new()) };
    /// Where they are, for a look at them: [`TABLE`]'s or [`NOTHING`].
    static ENTRIES: Cell<*const Entries> = const { Cell::new(&raw const NOTHING.0) };
    /// The last number given to a type.
    static LAST: Cell<u32> = const { Cell::new(0) };
}

/// The running request's number, never 0.
#[inline]
fn this_request() -> usize {
    crate::zend_execute::request_epoch().wrapping_add(1).max(1)
}

/// Forgets all classes: those of the scripts a restart of opcache gives up
/// are to go with them.
pub(crate) fn forget() {
    TABLE.with(Table::clear);
}

/// What a type is known by; 0 until it has taken a class, and for good once
/// the thread has used all numbers up.
#[derive(Clone, Debug, Default)]
pub struct Number(Cell<u32>);

impl Number {
    /// The type's entry. (One without a number finds one without a class.)
    #[inline]
    fn entry(&self) -> Option<&Entry> {
        let number = self.0.get();
        // SAFETY: the entries stay until the thread ends or `Table` is
        // dropped, which puts others here, and are only read and written
        // through cells; no code of a class runs while one is looked at.
        let entries = unsafe { &*ENTRIES.get() };
        Some(&entries[number as usize % PLACES]).filter(|e| e.of.get() == number)
    }

    /// Whether the type took `class` and does so in this request.
    #[inline]
    pub(crate) fn has(&self, class: &Rc<Class>) -> bool {
        let class = Rc::as_ptr(class) as usize;
        self.entry()
            .is_some_and(|e| e.classes.iter().any(|c| c.get() == class) && e.holds())
    }

    /// Whether no class of the type came in by an alias.
    #[inline]
    pub(crate) fn without_alias(&self) -> bool {
        self.entry().is_some_and(|e| e.alias_in.get() == 0)
    }

    /// The type takes `class`, by a name of its own or an ancestor's, or in
    /// this request `by_alias`.
    pub(crate) fn learn(&self, class: &Rc<Class>, by_alias: bool) {
        if self.0.get() == 0 {
            let next = LAST.with(|last| last.get().checked_add(1).inspect(|&n| last.set(n)));
            self.0.set(next.unwrap_or(0));
        }
        let number = self.0.get();
        if number == 0 {
            return;
        }
        // (No table any more: the thread ends.)
        let _ = TABLE.try_with(|table| {
            // SAFETY: zeros are empty entries, cells of integers.
            let table = table.0.get_or_init(|| unsafe { zeroed_table() });
            ENTRIES.set(&raw const **table);
            let e = &table[number as usize % PLACES];
            if e.of.get() != number || !e.holds() {
                e.give_to(number);
            }
            let [newest, oldest] = &e.classes;
            // (The class's own address: `Weak::into_raw` gives what `as_ptr` does.)
            let class = Weak::into_raw(Rc::downgrade(class)) as usize;
            release(oldest.replace(newest.replace(class)));
            if by_alias {
                e.alias_in.set(this_request());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::TypeDecl;
    use crate::{Vm, VmOptions};

    fn classes() -> (Vm, [Rc<Class>; 3]) {
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        vm.run_script(b"<?php class A {} class B {} class C {}", "classes.php");
        let found = [b"a", b"b", b"c"].map(|n| vm.classes.get(&n[..]).expect("declared").clone());
        (vm, found)
    }

    #[test]
    fn a_type_has_the_two_classes_it_took_last() {
        let (_vm, [a, b, c]) = classes();
        let ty = TypeDecl::default();
        let has = |ty: &TypeDecl| [&a, &b, &c].map(|class| ty.alias_class_is(class));
        assert_eq!(has(&ty), [false; 3]);
        ty.learn_class(&a);
        ty.learn_class(&b);
        assert_eq!(has(&ty), [true, true, false]);
        ty.learn_class(&c);
        assert_eq!(has(&ty), [false, true, true]);
        assert_eq!(has(&ty.clone()), [false, true, true]);
        assert_eq!(has(&TypeDecl::default()), [false; 3]);
    }

    /// A script's types are freed, and those of another lie where they were.
    #[test]
    fn a_type_has_nothing_of_one_that_was_at_its_address() {
        let (_vm, [a, ..]) = classes();
        let mut ty = Box::new(TypeDecl::default());
        ty.learn_class(&a);
        assert!(ty.alias_class_is(&a));
        *ty = TypeDecl::default();
        assert!(!ty.alias_class_is(&a));
    }

    #[test]
    fn what_came_in_by_an_alias_is_the_requests() {
        let (_vm, [a, b, _]) = classes();
        let ty = TypeDecl::default();
        ty.learn_class(&a);
        assert!(ty.took_without_alias());
        ty.learn_alias_class(&b);
        assert!(ty.alias_class_is(&a) && ty.alias_class_is(&b) && !ty.took_without_alias());
        crate::zend_execute::next_request_epoch();
        assert!(!ty.alias_class_is(&a) && !ty.alias_class_is(&b));
        ty.learn_class(&a);
        assert!(ty.alias_class_is(&a) && !ty.alias_class_is(&b) && ty.took_without_alias());
    }

    #[test]
    fn types_that_share_a_place_take_only_their_own() {
        let (_vm, [a, b, _]) = classes();
        let types: Vec<TypeDecl> = (0..=PLACES).map(|_| TypeDecl::default()).collect();
        let (first, last) = (&types[0], &types[PLACES]);
        first.learn_class(&a);
        for ty in &types[1..] {
            assert!(first.alias_class_is(&a) && !first.alias_class_is(&b));
            ty.learn_class(&b);
        }
        assert!(!first.alias_class_is(&a) && !first.alias_class_is(&b));
        assert!(last.alias_class_is(&b) && !last.alias_class_is(&a));
        first.learn_class(&a);
        assert!(first.alias_class_is(&a) && !first.alias_class_is(&b));
        assert!(!last.alias_class_is(&a) && !last.alias_class_is(&b));
    }

    /// A restart of opcache gives up the scripts and their classes: nothing
    /// here holds one of them after it.
    #[test]
    fn a_restart_lets_go_of_the_classes() {
        let (mut vm, [a, b, _]) = classes();
        let held = Rc::weak_count(&a);
        let ty = TypeDecl::default();
        ty.learn_class(&a);
        ty.learn_class(&b);
        assert_eq!(Rc::weak_count(&a), held + 1);
        vm.forget_name_addresses();
        assert_eq!(Rc::weak_count(&a), held);
        assert!(!ty.alias_class_is(&a));
        ty.learn_class(&a);
        assert!(ty.alias_class_is(&a) && !ty.alias_class_is(&b));
    }
}
