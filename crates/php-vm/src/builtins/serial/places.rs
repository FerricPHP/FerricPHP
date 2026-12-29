// Derived from php-src ext/standard/var_unserializer.re. Similarity metric to original: 4%
//   Copyright © The PHP Group and Contributors. Author: Sascha Schumann <sascha@schumann.cx>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Where the values an `unserialize()` has read are: php-src's `var_hash`
//! keeps a `zval *` for each, so `R:` and `r:` find what is there now, and an
//! `R:` makes a reference of it in place, also after user code (an error
//! handler, `Serializable::unserialize()`) has seen the value, holds a copy
//! of the array it is in or has changed it. Here a [`Spot`] says how to get
//! there: which container, which key.

use super::{Dtor, UnserData};
use crate::object;
use php_runtime::{ArrayKey, HashTable, Kind, KindMut, ObjWeak, PhpRef, Slot, Value, ZArray};

#[derive(Clone, PartialEq)]
pub(super) enum Spot {
    /// The outermost value, or the array for an `__unserialize()` while it
    /// is read (an entry of `roots`).
    Root(usize),
    /// `var_tmp_var()`: an entry of `dtors`.
    Kept(usize),
    /// An element of the array with this number in `holders`.
    Element(usize, ArrayKey),
    /// A declared property (its slot) of the object with this number.
    Declared(usize, usize),
    /// Another property of it.
    Dynamic(usize, ArrayKey),
}

/// A container that values were read into.
pub(super) enum Holder {
    /// The array in this place.
    Array(Spot),
    /// (Counting it would show in when its destructor runs.)
    Object(ObjWeak),
}

/// Calls `f` with the place `at`; not at all when user code took it away.
fn reach(
    holders: &[Holder],
    roots: &mut [Value],
    dtors: &mut [Dtor],
    at: &Spot,
    f: &mut dyn FnMut(&mut Slot),
) {
    match at {
        Spot::Root(i) => {
            if let Some(v) = roots.get_mut(*i) {
                f(Slot::from_mut(v));
            }
        }
        Spot::Kept(i) => {
            if let Some(Dtor::Keep(v) | Dtor::Unserialize(_, v)) = dtors.get_mut(*i) {
                f(Slot::from_mut(v));
            }
        }
        Spot::Element(n, key) => reach_table(holders, roots, dtors, *n, &mut |t| {
            if let Some(v) = t.get_mut(key) {
                f(v);
            }
        }),
        Spot::Declared(n, slot) => {
            if let Some(Holder::Object(o)) = holders.get(*n) {
                if let Some(o) = o.upgrade() {
                    if let Some(v) = object::data(&o).slots.borrow_mut().get_mut(*slot) {
                        f(Slot::from_mut(v));
                    }
                }
            }
        }
        Spot::Dynamic(n, key) => {
            if let Some(Holder::Object(o)) = holders.get(*n) {
                if let Some(o) = o.upgrade() {
                    let mut table = object::data(&o).dynamic.borrow_mut();
                    if let Some(v) = table.as_mut().and_then(|t| t.make_mut().get_mut(key)) {
                        f(v);
                    }
                }
            }
        }
    }
}

/// Reads the counted [`ZArray`] stored at `at` using only shared borrows,
/// releasing every ancestor borrow before returning so the caller never holds
/// two aliasing `&mut HashTable` references on the stack at once.
fn find_counted_array(
    holders: &[Holder],
    roots: &[Value],
    dtors: &[Dtor],
    at: &Spot,
) -> Option<ZArray> {
    fn from_value(v: &Value) -> Option<ZArray> {
        match v.kind() {
            Kind::Array(a) if !a.is_uncounted() => Some(a.clone()),
            Kind::Reference(r) => r.try_borrow().and_then(|inner| from_value(&inner)),
            _ => None,
        }
    }

    match at {
        Spot::Root(i) => roots.get(*i).and_then(from_value),
        Spot::Kept(i) => match dtors.get(*i) {
            Some(Dtor::Keep(v) | Dtor::Unserialize(_, v)) => from_value(v),
            _ => None,
        },
        Spot::Element(n, key) => {
            let Holder::Array(parent_at) = holders.get(*n)? else {
                return None;
            };
            let parent = find_counted_array(holders, roots, dtors, parent_at)?;
            parent.get(key).and_then(from_value)
        }
        Spot::Declared(n, slot) => {
            let Holder::Object(o) = holders.get(*n)? else {
                return None;
            };
            let o = o.upgrade()?;
            let res = object::data(&o)
                .slots
                .borrow()
                .get(*slot)
                .and_then(from_value);
            res
        }
        Spot::Dynamic(n, key) => {
            let Holder::Object(o) = holders.get(*n)? else {
                return None;
            };
            let o = o.upgrade()?;
            let res = object::data(&o)
                .dynamic
                .borrow()
                .as_ref()
                .and_then(|t| t.get(key))
                .and_then(from_value);
            res
        }
    }
}

/// Calls `f` with the table of array number `n`.
fn reach_table(
    holders: &[Holder],
    roots: &mut [Value],
    dtors: &mut [Dtor],
    n: usize,
    f: &mut dyn FnMut(&mut HashTable),
) {
    let Some(Holder::Array(at)) = holders.get(n) else {
        return;
    };
    if let Some(mut a) = find_counted_array(holders, roots, dtors, at) {
        // The table itself, whoever else holds the array by now, as through
        // php-src's pointers: the object a `Serializable::unserialize()`
        // filled shares its elements with an `R:` read later.
        // SAFETY: `find_counted_array` released all ancestor borrows before
        // returning; `f` reads or writes one leaf slot/element and never
        // recurses into `reach_table` or runs user code.
        if let Some(t) = unsafe { a.table_mut_shared() } {
            f(t);
            return;
        }
    }
    // Uncounted (empty/immutable) array: materialize a unique mutable table in place.
    reach(holders, roots, dtors, at, &mut |v| in_table_cow(v, f));
}

fn in_table_cow(v: &mut Slot, f: &mut dyn FnMut(&mut HashTable)) {
    if let Some(r) = v.as_php_ref() {
        let mut inner = r.replace(Value::Null);
        in_table_cow(Slot::from_mut(&mut inner), f);
        r.set(inner);
        return;
    }
    if let KindMut::Array(mut a) = v.kind_mut() {
        f(a.make_mut());
    }
}

impl UnserData {
    /// What `f` returns for the place `at` (`None`: it is gone). `f` runs no
    /// user code.
    pub(super) fn with<R>(&mut self, at: &Spot, f: impl FnOnce(&mut Slot) -> R) -> Option<R> {
        let (mut f, mut out) = (Some(f), None);
        reach(
            &self.holders,
            &mut self.roots,
            &mut self.dtors,
            at,
            &mut |v| {
                if let Some(f) = f.take() {
                    out = Some(f(v));
                }
            },
        );
        out
    }

    /// Makes `v` element `key` of array number `n`; the old value.
    pub(super) fn set_element(&mut self, n: usize, key: &ArrayKey, v: Value) -> Option<Value> {
        let (mut v, mut old) = (Some(v), None);
        reach_table(
            &self.holders,
            &mut self.roots,
            &mut self.dtors,
            n,
            &mut |t| {
                let Some(v) = v.take() else { return };
                match t.get_mut(key) {
                    Some(s) => old = Some(s.replace(v)),
                    None => drop(t.insert(key.clone(), v)),
                }
            },
        );
        old
    }

    /// The number of a new container.
    pub(super) fn holder(&mut self, h: Holder) -> usize {
        self.holders.push(h);
        self.holders.len() - 1
    }

    /// `var_push_dtor_value()` of what was at `at` before: it lives until the
    /// end, and the values in it are found there.
    pub(super) fn keep_old(&mut self, at: &Spot, old: Value) {
        use php_runtime::tymask::{ARRAY, OBJECT, REFERENCE, STRING};
        if !old.ty_in(ARRAY | OBJECT | REFERENCE | STRING) {
            return;
        }
        self.moved(at);
        self.dtors.push(Dtor::Keep(old));
    }

    /// The array at `at` is about to become the next entry of `dtors`.
    pub(super) fn moved(&mut self, at: &Spot) {
        let to = self.dtors.len();
        for h in &mut self.holders {
            if matches!(h, Holder::Array(s) if s == at) {
                *h = Holder::Array(Spot::Kept(to));
            }
        }
    }

    /// The reference at `at`, made there if it isn't one yet (and whether
    /// it was).
    pub(super) fn reference(&mut self, at: &Spot) -> Option<(PhpRef, bool)> {
        self.with(at, |s| {
            if let Some(r) = s.as_php_ref() {
                return (r.clone(), false);
            }
            let r = PhpRef::new(s.take());
            s.set(Value::Reference(r.clone()));
            (r, true)
        })
    }

    /// The place of a whole result: the outermost call's own, a joined one's
    /// a `var_tmp_var()`, which lives until the outermost is done.
    pub(super) fn place_for_result(&mut self, outermost: bool) -> Spot {
        if outermost {
            self.roots.push(Value::Null);
            Spot::Root(self.roots.len() - 1)
        } else {
            self.dtors.push(Dtor::Keep(Value::UNDEF));
            Spot::Kept(self.dtors.len() - 1)
        }
    }

    /// Forbids later references to the values from number `first` on: those
    /// of a call that failed.
    pub(super) fn forget(&mut self, first: usize) {
        self.values.iter_mut().skip(first).for_each(|v| *v = None);
    }

    /// Nothing asks for the values any more.
    pub(super) fn forget_all(&mut self) {
        self.values.clear();
        self.holders.clear();
    }
}
