// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! [`ClassTable`]: the declared classes by lower-case name, and the ones
//! asked for by the name they were declared with.

use crate::class::{cflags, Class, NameMap};
use php_runtime::ZStr;
use std::cell::Cell;
use std::ops::Deref;
use std::rc::Rc;

/// Places of [`ClassTable`]'s remembered classes. Two classes of one place
/// take it from each other, and a page of a framework declares several
/// hundred classes: with 512 places most lookups of such a page found
/// their class's place taken.
const PLACES: usize = 2048;

/// `EG(class_table)`: read as the [`NameMap`] it is, changed only through
/// its own methods, so that what is remembered of it stays true.
///
/// php-src remembers the class an interned name resolved to in the string
/// (`CE_CACHE`), and so lower-cases and looks up a name once. Here a class
/// is remembered by the hash of its name, from its declaration on; one
/// found there is the answer when its name is the one asked for, letter by
/// letter. Nothing is remembered of a name written differently, of an alias
/// or of a miss.
#[derive(Default)]
pub struct ClassTable {
    classes: NameMap<Rc<Class>>,
    /// Classes of the table, or null; empty until the first is remembered.
    known: Vec<Cell<*const Class>>,
    /// The places of `known` that hold a class, in its first `taken_len`
    /// entries: what [`ClassTable::forget`] empties, instead of every
    /// place at the end of every request.
    taken: Vec<Cell<usize>>,
    taken_len: Cell<usize>,
    /// Whether an internal class (an alias of one) was declared since
    /// [`ClassTable::settle`].
    internal_added: bool,
}

impl std::fmt::Debug for ClassTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.classes.keys()).finish()
    }
}

impl Deref for ClassTable {
    type Target = NameMap<Rc<Class>>;
    #[inline]
    fn deref(&self) -> &NameMap<Rc<Class>> {
        &self.classes
    }
}

impl ClassTable {
    /// The place of a class named `name`.
    #[inline]
    fn place(&self, name: &ZStr) -> Option<&Cell<*const Class>> {
        // (Never out of range once the places are there.)
        #[allow(clippy::cast_possible_truncation)]
        self.known.get(name.hash_value() as usize % PLACES)
    }

    /// The remembered class declared as `name`, if any: `None` says
    /// nothing about the table.
    #[inline]
    pub(crate) fn known(&self, name: &ZStr) -> Option<&Rc<Class>> {
        let p = self.place(name)?;
        if p.get().is_null() {
            return None;
        }
        // SAFETY: the pointer of an `Rc<Class>` the table holds
        // ([`ClassTable::remember`]): the places are emptied before a class
        // leaves the table. An `Rc` is that pointer.
        let class = unsafe { &*std::ptr::from_ref(p).cast::<Rc<Class>>() };
        (class.name == *name).then_some(class)
    }

    /// Remembers `class`, which the table gave for `name`, when that is the
    /// name it was declared with.
    #[inline]
    pub(crate) fn remember(&self, name: &ZStr, class: &Rc<Class>) {
        if class.name == *name {
            // (Never out of range once the places are there.)
            #[allow(clippy::cast_possible_truncation)]
            let at = name.hash_value() as usize % PLACES;
            let Some(p) = self.known.get(at) else {
                return;
            };
            if p.get().is_null() {
                // A place taken is listed for `forget`: there is room for
                // every place, and one that could not be listed stays empty.
                let n = self.taken_len.get();
                let Some(t) = self.taken.get(n) else {
                    return;
                };
                t.set(at);
                self.taken_len.set(n + 1);
            }
            // SAFETY: an `Rc` is one pointer, copied without its count.
            p.set(unsafe { std::mem::transmute_copy::<Rc<Class>, *const Class>(class) });
        }
    }

    /// Empties the places that hold a class.
    fn forget(&mut self) {
        let n = self.taken_len.replace(0);
        for t in self.taken.iter().take(n) {
            if let Some(p) = self.known.get(t.get()) {
                p.set(std::ptr::null());
            }
        }
    }

    /// Makes room for `additional` more classes.
    pub fn reserve(&mut self, additional: usize) {
        self.classes.reserve(additional);
    }

    /// Declares `class` as `lc`; the class that was there. A class declared
    /// under its own name is remembered for it at once: the first lookup by
    /// that name finds it without lower-casing the name.
    pub fn insert(&mut self, lc: ZStr, class: Rc<Class>) -> Option<Rc<Class>> {
        if self.known.is_empty() {
            // The table is the VM's, not the request's
            // (`memory_get_usage()`).
            php_memlimit::persistent(|| {
                self.known
                    .resize_with(PLACES, || Cell::new(std::ptr::null()));
                self.taken.resize_with(PLACES, || Cell::new(0));
            });
        }
        if class.flags & cflags::INTERNAL != 0 {
            self.internal_added = true;
        }
        // (An alias is declared under another name than its class's; a
        // class's `lc_name` is its name in lower case.)
        let own = (class.lc_name == lc).then(|| class.clone());
        let old = self.classes.insert(lc, class);
        if old.is_some() {
            self.forget();
        }
        if let Some(class) = own {
            self.remember(&class.name, &class);
        }
        old
    }

    /// Whether an internal class or an alias of one was declared since
    /// [`ClassTable::settle`]: without one, every class declared since is a
    /// user class, and the end of a request need not look at them.
    pub(crate) fn internal_added(&self) -> bool {
        self.internal_added
    }

    /// The table holds what it has at the start of a request.
    pub(crate) fn settle(&mut self) {
        self.internal_added = false;
    }

    /// Takes class `lc` out of the table.
    pub fn remove(&mut self, lc: &ZStr) -> Option<Rc<Class>> {
        self.forget();
        self.classes.remove(lc)
    }

    /// Keeps the first `first` classes, and of the ones declared after them
    /// those `keep` answers true for ([`NameMap::retain_from`]).
    pub fn retain_from(&mut self, first: usize, keep: impl FnMut(&ZStr, &mut Rc<Class>) -> bool) {
        self.forget();
        self.classes.retain_from(first, keep);
    }
}

#[cfg(test)]
mod tests {
    use crate::{Vm, VmOptions};
    use php_runtime::ZStr;

    /// A class found by name is the table's class of that name, after
    /// aliases, removals and replacements, in any case.
    #[test]
    fn remembered_classes_follow_the_table() {
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        vm.run_script(b"<?php class Ab {} class_alias('Ab', 'Cd');", "t.php");
        let (ab, lc) = (ZStr::from("Ab"), ZStr::from("ab"));
        let class = vm.find_class_named(&ab).expect("declared");
        assert!(std::rc::Rc::ptr_eq(
            vm.classes.known(&ab).expect("known"),
            &class
        ));
        for other in ["AB", "ab", "\\Ab", "Cd"] {
            let name = ZStr::from(other);
            let found = vm.find_class_named(&name).expect("declared");
            assert!(std::rc::Rc::ptr_eq(&found, &class));
            assert!(vm.classes.known(&name).is_none(), "{other}");
        }
        let std_class = vm.find_class(b"stdClass").expect("internal");
        vm.classes.insert(lc.clone(), std_class.clone());
        let found = vm.find_class_named(&ab).expect("replaced");
        assert!(std::rc::Rc::ptr_eq(&found, &std_class));
        assert!(vm.classes.known(&ab).is_none());
        vm.classes.insert(lc.clone(), class);
        assert!(vm.find_class_named(&ab).is_some() && vm.classes.known(&ab).is_some());
        vm.classes.remove(&lc);
        assert!(vm.find_class_named(&ab).is_none());
        assert!(vm.find_class_named(&ZStr::from("Missing")).is_none());
    }

    /// A class is known by its name from its declaration on, before any
    /// lookup; an alias and another spelling are not, nor is a class the
    /// table gave up. As many classes as the table has places stay right.
    #[test]
    fn a_declared_class_is_known_before_it_is_looked_up() {
        use std::fmt::Write as _;
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        let mut src = String::from("<?php class Ef {} class_alias('Ef', 'Gh');");
        for i in 0..3000 {
            let _ = write!(src, " class K{i} {{}}");
        }
        vm.run_script(src.as_bytes(), "t.php");
        let ef = ZStr::from("Ef");
        let class = vm.find_class(b"ef").expect("declared");
        // (`find_class` remembers nothing: the place, if still Ef's, is
        // from the declaration.)
        if let Some(known) = vm.classes.known(&ef) {
            assert!(std::rc::Rc::ptr_eq(known, &class));
        }
        let mut known = 0;
        for i in 0..3000 {
            let name = ZStr::from(format!("K{i}").as_str());
            let declared = vm.find_class(name.as_bytes()).expect("declared");
            if let Some(c) = vm.classes.known(&name) {
                assert!(std::rc::Rc::ptr_eq(c, &declared), "K{i}");
                known += 1;
            }
            let found = vm.find_class_named(&name).expect("declared");
            assert!(std::rc::Rc::ptr_eq(&found, &declared), "K{i}");
        }
        // (The last one declared has its place for certain.)
        assert!(known > 0 && vm.classes.known(&ZStr::from("K2999")).is_some());
        for other in ["EF", "ef", "Gh"] {
            assert!(vm.classes.known(&ZStr::from(other)).is_none(), "{other}");
        }
        vm.classes.remove(&ZStr::from("ef"));
        assert!(vm.classes.known(&ef).is_none());
        // (Every place was emptied, and is taken again by a lookup.)
        for i in 0..3000 {
            let name = ZStr::from(format!("K{i}").as_str());
            assert!(vm.classes.known(&name).is_none(), "K{i}");
        }
        for i in [0, 2999] {
            let name = ZStr::from(format!("K{i}").as_str());
            let found = vm.find_class_named(&name).expect("declared");
            assert!(std::rc::Rc::ptr_eq(
                vm.classes.known(&name).expect("known"),
                &found
            ));
        }
        vm.classes.remove(&ZStr::from("k0"));
        assert!(vm.classes.known(&ZStr::from("K2999")).is_none());
    }
}
