// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `foreach` (`FE_RESET_*`, `FE_FETCH_*`, `FE_FREE`) and generic iteration
//! of `Traversable` objects.

use crate::class::{iter_funcs, traversal};
use crate::func::flags;
use crate::object;
use crate::props::{PropLookup, PropLookupRef};
use crate::vm::{ForeachIter, Vm, VmResult};
use php_runtime::{ArrayKey, Obj, PhpRef, Value, ZArray, ZStr};
use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};
use std::rc::Rc;

impl Vm {
    /// Calls the `Iterator` / `IteratorAggregate` method `which` (an
    /// [`iter_funcs`] slot) of `o`, as `zend_user_it_*` call
    /// `ce->iterator_funcs_ptr->zf_*`: the method resolved once for the
    /// class, called as [`Vm::call_method_name`] calls a method it finds
    /// (a method the class lacks goes by name, to its `__call`).
    fn call_iter_method(&mut self, o: &Obj, which: usize) -> VmResult<Value> {
        if let Some(m) = iter_funcs::method(object::class_of(o), which) {
            Ok(self.call_method(o, &m, Vec::new())?.deref())
        } else {
            let name = iter_funcs::NAMES.get(which).copied().unwrap_or_default();
            self.call_method_name(o, name, Vec::new())
        }
    }

    /// One step of a `foreach` over the user `Iterator` `obj`
    /// (`zend_user_it_move_forward`, `zend_user_it_valid`,
    /// `zend_user_it_get_current_data`, `zend_user_it_get_current_key`):
    /// `next()` when `advance`, then `valid()`, `current()` and, `want_key`,
    /// `key()`; `None` when it is not valid. `plain` is the loop's note of
    /// these methods.
    pub(crate) fn user_iter_step(
        &mut self,
        obj: &Obj,
        advance: bool,
        want_key: bool,
        plain: &mut crate::vm::IterPlain,
    ) -> VmResult<Option<(Value, Option<Value>)>> {
        if advance {
            self.call_iter_step(obj, iter_funcs::NEXT, plain)?;
        }
        let valid = self.call_iter_step(obj, iter_funcs::VALID, plain)?;
        let valid = match valid.as_bool() {
            Some(b) => b,
            None => self.to_bool(&valid)?,
        };
        if !valid {
            return Ok(None);
        }
        let value = self.call_iter_step(obj, iter_funcs::CURRENT, plain)?;
        let key = if want_key {
            Some(self.call_iter_step(obj, iter_funcs::KEY, plain)?)
        } else {
            None
        };
        Ok(Some((value, key)))
    }

    /// [`Vm::call_iter_method`] of one of the methods a loop calls at
    /// every step: a method whose call needs nothing but its frame
    /// ([`Vm::plain_method`]) is looked up and asked about once, at its
    /// first call, and then called by its op array; any other is called
    /// as before. (Inlined into the step: `which` is a constant at each of
    /// its four calls.)
    #[inline(always)]
    #[allow(clippy::inline_always)]
    fn call_iter_step(
        &mut self,
        o: &Obj,
        which: usize,
        plain: &mut crate::vm::IterPlain,
    ) -> VmResult<Value> {
        let Some(op) = plain.ops.get_mut(which) else {
            return self.call_iter_method(o, which);
        };
        if plain.asked & (1 << which) == 0 {
            plain.asked |= 1 << which;
            *op = iter_funcs::method(object::class_of(o), which)
                .and_then(|m| self.plain_method(&m))
                .unwrap_or(std::ptr::null());
        }
        // (What `plain_method` asks of the VM is asked at every call: code
        // on C's ops is running, no fake scope is set.)
        if op.is_null() || self.current_execute_data.is_null() || self.fake_scope.is_some() {
            return self.call_iter_method(o, which);
        }
        // SAFETY: the op array of a method of the object's class that
        // takes nothing by reference (`plain_method` answered for it);
        // the class holds it while the object lives, and the call holds
        // the object.
        let r = unsafe { crate::zend_execute::call_method_fast(self, &**op, o, &mut []) };
        Ok(r?.deref())
    }

    /// Resolves `IteratorAggregate::getIterator()` chains.
    pub(crate) fn get_iterator(&mut self, o: &Obj) -> VmResult<Obj> {
        let mut cur = o.clone();
        for _ in 0..64 {
            let kind = object::class_of(&cur).traversal();
            if kind & traversal::ITERATOR != 0 {
                return Ok(cur);
            }
            if kind & traversal::AGGREGATE != 0 {
                let r = self.call_iter_method(&cur, iter_funcs::GET_ITERATOR)?;
                match r.into_owned() {
                    Owned::Object(n) if object::class_of(&n).is_traversable() => {
                        cur = n;
                        continue;
                    }
                    _ => {
                        return Err(self.make_throw(
                            "Exception",
                            &format!(
                                "Objects returned by {}::getIterator() must be traversable or implement interface Iterator",
                                object::display_name(&object::class_of(&cur).name)
                            ),
                        ))
                    }
                }
            }
            return Ok(cur);
        }
        Ok(cur)
    }

    /// Visible property names of an object for iteration from the current
    /// scope: (key value, unmangled name, declaring class for privates).
    pub(crate) fn visible_props(&mut self, o: &Obj) -> VmResult<Vec<(Value, ZStr, Option<ZStr>)>> {
        let target = self.lazy_object_for(o)?;
        let o = &target;
        let scope = self.scope();
        let cls = object::class_of(o).clone();
        let mut out = Vec::new();
        let mut table = Vec::new();
        for pi in &cls.props {
            let readable_hook = pi.hooks.as_ref().is_some_and(|h| h.get.is_some());
            let defined = if pi.is_virtual() {
                false
            } else {
                object::data(o)
                    .slots
                    .borrow()
                    .get(pi.slot as usize)
                    .is_some_and(Value::is_def)
            };
            if readable_hook || defined {
                table.push((ArrayKey::Str(pi.name.clone()), Some(pi.clone())));
            }
        }
        for (k, v, pi) in self.object_prop_table(o, false) {
            // (A copy php-src does not make: no possible root.)
            if let Some(v) = v {
                crate::gc::release_duplicate(v);
            }
            if pi.is_none() {
                table.push((k, pi));
            }
        }
        if let Some(order) = object::prop_order(object::data(o)) {
            order.sort(&mut table, |(k, pi)| (pi.as_ref().map(|p| p.slot), k));
        }
        for (k, pi) in table {
            if let Some(pi) = pi {
                let name = pi.name.clone();
                match self.lookup_prop(&cls, &name, scope.as_ref()) {
                    PropLookup::Found(found) if found.slot == pi.slot => {
                        // A parent's private property seen from the
                        // parent's scope is not in the object's own
                        // property map: record its declaring class so
                        // the fetch does not look it up there.
                        let private_of = (pi.visibility() == flags::PRIVATE
                            && !pi.class.eq_ignore_ascii_case(cls.name.as_bytes()))
                        .then(|| pi.class.clone());
                        out.push((Value::Str(name.clone()), name, private_of));
                    }
                    _ => {
                        // Private props of other classes / inaccessible.
                        if pi.visibility() == flags::PRIVATE
                            && scope
                                .as_ref()
                                .is_some_and(|s| s.name.eq_ignore_ascii_case(pi.class.as_bytes()))
                        {
                            out.push((Value::Str(name.clone()), name, Some(pi.class.clone())));
                        }
                    }
                }
            } else {
                let name = match k.kind() {
                    KeyRef::Str(s) => s.clone(),
                    KeyRef::Int(i) => ZStr::from(i.to_string()),
                };
                if name.as_bytes().first() == Some(&0) {
                    // `zend_fe_fetch_object_helper`: a dynamic key that
                    // looks mangled (`(object)["\0A\0b" => 1]`) is
                    // always accessible and yields its unmangled name.
                    out.push((unmangled_key(&name), name, None));
                } else if !matches!(
                    self.lookup_prop(&cls, &name, scope.as_ref()),
                    PropLookup::Found(pi) if pi.visibility() == flags::PRIVATE
                ) {
                    out.push((k.to_value(), name, None));
                }
            }
        }
        Ok(out)
    }

    /// `FE_RESET_R` / `FE_RESET_RW` on an object: `ce->get_iterator()`
    /// (`zend_fe_reset_iterator`) for a `Traversable`, its properties
    /// table otherwise.
    pub(crate) fn object_iter(&mut self, o: Obj, by_ref: bool) -> VmResult<ForeachIter> {
        // A generator (asked first: no test of its class by name).
        if object::has_internal::<crate::generator::GenData>(&o) {
            return self.generator_foreach(o, by_ref);
        }
        // `ce->get_iterator` is only set for `Traversable` classes; other
        // classes with extension hooks (`SplFileInfo`) iterate properties.
        let traversable = object::class_of(&o).is_traversable();
        if let Some(f) = crate::ext::hooks_of(&o)
            .and_then(|h| h.get_iterator)
            .filter(|_| traversable)
        {
            let it = f(self, &o, by_ref)?;
            // The iterator holds its handle from here on (`zend_iterator_init`
            // in the handler); if `rewind` throws, it is released before the
            // handle (`OBJ_RELEASE(&iter->std)` frees the iterator's data
            // first), as the variant's field order drops them.
            let mut fe = ForeachIter::Native(
                crate::vm::NativeIter(it),
                false,
                object::HandleGuard::reserve(),
            );
            if let ForeachIter::Native(it, ..) = &mut fe {
                it.0.rewind(self)?;
            }
            return Ok(fe);
        }
        if traversable {
            return self.traversable_foreach(o, by_ref);
        }
        self.props_foreach(o, by_ref)
    }

    /// `zend_generator_get_iterator`: a `foreach` over the generator `gen`
    /// (the subject, or what `getIterator()` returned). The iterator takes
    /// its handle before the generator runs to its first `yield`.
    fn generator_foreach(&mut self, gen: Obj, by_ref: bool) -> VmResult<ForeachIter> {
        if self.gen_finished(&gen) {
            return Err(self.make_throw("Exception", "Cannot traverse an already closed generator"));
        }
        if by_ref
            && !object::internal::<crate::generator::GenData, _>(&gen, |d| {
                crate::generator::yields_by_ref(d)
            })
            .unwrap_or(false)
        {
            return Err(self.make_throw(
                "Exception",
                "You can only iterate a generator by-reference if it declared that it yields by-reference",
            ));
        }
        let fe = ForeachIter::Generator {
            obj: gen,
            started: false,
            handle: object::HandleGuard::reserve(),
        };
        if let ForeachIter::Generator { obj, .. } = &fe {
            self.gen_rewind(obj)?;
        }
        Ok(fe)
    }

    /// A `foreach` over a user `Traversable`: `zend_user_it_get_new_iterator`
    /// resolves `IteratorAggregate::getIterator()` chains, then the iterator
    /// takes its handle (`zend_user_it_get_iterator`) and rewinds.
    fn traversable_foreach(&mut self, o: Obj, by_ref: bool) -> VmResult<ForeachIter> {
        if by_ref {
            // `zend_user_it_get_new_iterator`: an IteratorAggregate
            // delegates to its iterator's own by-ref support (a
            // by-reference generator); user Iterators have none.
            let kind = object::class_of(&o).traversal();
            if kind & traversal::ITERATOR == 0 && kind & traversal::AGGREGATE != 0 {
                let r = self.call_iter_method(&o, iter_funcs::GET_ITERATOR)?;
                if let Owned::Object(n) = r.into_owned() {
                    if object::class_of(&n).is_traversable() {
                        return self.object_iter(n, true);
                    }
                }
                return Err(self.make_throw(
                    "Exception",
                    &format!(
                        "Objects returned by {}::getIterator() must be traversable or implement interface Iterator",
                        object::display_name(&object::class_of(&o).name)
                    ),
                ));
            }
            return Err(self.make_throw(
                "Error",
                "An iterator cannot be used with foreach by reference",
            ));
        }
        let it = self.get_iterator(&o)?;
        // `zend_user_it_get_new_iterator` hands over to the returned
        // object's own `ce->get_iterator`: a generator, or a native
        // iterator (`ArrayIterator`'s `spl_array_get_iterator`) that walks
        // its storage without a method call per element.
        if object::has_internal::<crate::generator::GenData>(&it)
            || (!Obj::ptr_eq(&it, &o)
                && crate::ext::hooks_of(&it).is_some_and(|h| h.get_iterator.is_some()))
        {
            return self.object_iter(it, false);
        }
        let fe = ForeachIter::Iterator {
            obj: it,
            started: false,
            handle: object::HandleGuard::reserve(),
            plain: crate::vm::IterPlain::NEW,
        };
        if let ForeachIter::Iterator { obj, .. } = &fe {
            self.call_iter_method(obj, iter_funcs::REWIND)?;
        }
        Ok(fe)
    }

    /// A `foreach` over an object's properties (`FE_RESET_R` / `FE_RESET_RW`
    /// without `get_iterator`): the loop walks `zobj->properties`, built
    /// here if it does not exist yet.
    pub(crate) fn props_foreach(&mut self, o: Obj, by_ref: bool) -> VmResult<ForeachIter> {
        // Iterating properties initializes a lazy object (a proxy iterates
        // its real instance).
        let o = self.lazy_object_for(&o)?;
        if let Some(f) = object::class_of(&o)
            .hooks
            .as_ref()
            .and_then(|h| h.get_properties)
        {
            // By reference the loop walks the table itself, but the
            // handler may still have to fill it first.
            let table = f(self, &o)?;
            if let (false, Some(t)) = (by_ref, table) {
                if t.is_empty() {
                    return Ok(ForeachIter::Empty);
                }
                return Ok(ForeachIter::Array { arr: t, pos: 0 });
            }
        }
        // A class with property hooks has `get_iterator` set
        // (`zend_hooked_object_get_iterator`): its properties are walked by
        // a `zend_object_iterator` holding an object handle of its own, the
        // hooks called as each property is fetched.
        if iterates_by_hooks(object::class_of(&o)) {
            let handle = object::HandleGuard::reserve();
            let it = self.hooked_props_iter(o, by_ref)?;
            return Ok(ForeachIter::Native(
                crate::vm::NativeIter(Box::new(it)),
                false,
                handle,
            ));
        }
        // A table shared with a ghost's initialization snapshot is
        // separated first (`GC_REFCOUNT(properties) > 1`: `zend_array_dup`),
        // which freezes the declared properties' values in it; a table of
        // frozen copies is what the loop then walks.
        crate::lazy::separate_props_for_iteration(&o);
        object::separate_dynamic(object::data(&o));
        if object::data(&o).flags.get() & object::oflags::STALE_PROPS != 0 {
            return self.frozen_props_foreach(&o, by_ref);
        }
        // By value, the properties are walked by position, as `FE_FETCH_R`
        // walks `zobj->properties`, so what the loop's body adds, removes
        // and adds again is met the way php-src meets it.
        if !by_ref {
            if let Some(walk) = self.props_walk(&o) {
                return Ok(walk);
            }
        }
        let keys = self.visible_props(&o)?;
        if keys.is_empty() {
            return Ok(ForeachIter::Empty);
        }
        Ok(ForeachIter::Props {
            target: o.downgrade(),
            subject: Value::Object(o),
            keys,
            pos: 0,
            by_ref,
        })
    }

    /// A `foreach` over an object whose properties table holds frozen copies
    /// of its declared properties ([`crate::lazy::stale_slots`]): php-src
    /// walks that table, so the loop sees the copies rather than the slots.
    /// Its plain entries pass `zend_check_property_access()` as dynamic
    /// ones do: a mangled key is accessible from any scope and yields the
    /// unmangled name, an unmangled one must not name a non-public declared
    /// property. By reference, the entries become references
    /// (`ZEND_FE_FETCH_RW`), so writes land in the table.
    #[cold]
    #[inline(never)]
    fn frozen_props_foreach(&mut self, o: &Obj, by_ref: bool) -> VmResult<ForeachIter> {
        let cls = object::class_of(o).clone();
        let scope = self.scope();
        let mut table = php_runtime::HashTable::new();
        for (key, value) in crate::lazy::property_table(o, by_ref) {
            let Some(value) = value else {
                continue;
            };
            let key = match key.into_owned() {
                KeyOwned::Str(name) if name.as_bytes().first() == Some(&0) => {
                    let (_, prop) = php_runtime::dump::unmangle_property_name(name.as_bytes());
                    ArrayKey::Str(ZStr::from(prop))
                }
                KeyOwned::Str(name) => match self.lookup_prop(&cls, &name, scope.as_ref()) {
                    PropLookup::NotFound => ArrayKey::Str(name),
                    PropLookup::Found(pi) if pi.visibility() == flags::PUBLIC => {
                        ArrayKey::Str(name)
                    }
                    PropLookup::Found(_) | PropLookup::Inaccessible(_) => continue,
                },
                KeyOwned::Int(i) => ArrayKey::Int(i),
            };
            table.insert(key, value);
        }
        if table.is_empty() {
            return Ok(ForeachIter::Empty);
        }
        let mut arr = ZArray::from_table(table);
        if by_ref {
            let id = arr.make_mut().iterator_add(0);
            return Ok(ForeachIter::ArrayRef {
                r: PhpRef::new(Value::Array(arr)),
                id,
            });
        }
        Ok(ForeachIter::Array { arr, pos: 0 })
    }

    /// `ZEND_FE_FETCH_R` of an object's iteration (frames on C's ops): the
    /// next value and, `want_key`, its key; `None` at the end.
    pub(crate) fn fe_fetch_iter(
        &mut self,
        it: &mut ForeachIter,
        want_key: bool,
    ) -> VmResult<Option<(Value, Option<Value>)>> {
        match it {
            ForeachIter::Array { arr, pos } => Ok(arr.fe_fetch(*pos).map(|(p, v)| {
                let v = v.deref();
                let k = if want_key { arr.key_value_at(p) } else { None };
                *pos = p + 1;
                (v, k)
            })),
            ForeachIter::Props {
                subject,
                target,
                keys,
                pos,
                by_ref,
            } => {
                let by_ref = *by_ref;
                let obj = match subject.deref().into_owned() {
                    // A lazy object initialized first by reference (the
                    // proxy's instance iterated).
                    Owned::Object(o) if by_ref => self.lazy_object_for(&o)?,
                    Owned::Object(o) => o,
                    _ => return Ok(None),
                };
                let current = obj.downgrade();
                if !php_runtime::ObjWeak::ptr_eq(target, &current) {
                    *keys = self.visible_props(&obj)?;
                    *pos = 0;
                    *target = current;
                }
                Ok(self
                    .fetch_next_prop(&obj, keys, pos, by_ref)?
                    .map(|(k, v)| (v, Some(k))))
            }
            ForeachIter::PropsTable(walk) | ForeachIter::PropsSlots(walk) => {
                Ok(self.props_walk_step(walk, want_key))
            }
            ForeachIter::Iterator {
                obj,
                started,
                plain,
                ..
            } => {
                let obj = obj.clone();
                let advance = std::mem::replace(started, true);
                self.user_iter_step(&obj, advance, want_key, plain)
            }
            ForeachIter::Generator { obj, started, .. } => {
                let obj = obj.clone();
                let advance = *started;
                *started = true;
                Ok(self.gen_fetch(&obj, advance)?.map(|(k, v)| (v, Some(k))))
            }
            ForeachIter::Native(native, started, _) => {
                let advance = *started;
                *started = true;
                native.0.fetch(self, advance, want_key)
            }
            // By reference over a table of an object's own (its frozen
            // properties table): `ZEND_FE_FETCH_RW`'s hash iterator, each
            // element made a reference in the table (`ZVAL_MAKE_REF_EX`),
            // so writes through the loop variable land there.
            ForeachIter::ArrayRef { r, id } => {
                let mut b = r.borrow_mut();
                let KindMut::Array(mut a) = b.kind_mut() else {
                    return Ok(None);
                };
                // SAFETY: a loop's step: nothing else borrows the table.
                let t = unsafe { a.walk_table_mut(*id) };
                Ok(t.iterator_fetch(*id).and_then(|pos| {
                    let k = if want_key {
                        Some(t.key_value_at(pos)?)
                    } else {
                        None
                    };
                    Some((Value::Reference(t.at_mut(pos)?.make_ref()), k))
                }))
            }
            ForeachIter::Empty => Ok(None),
        }
    }

    /// `zend_fe_fetch_object_helper` over the properties of `obj`: the next
    /// property of `keys` from `pos` on that still exists (properties added
    /// since the reset are picked up at the end), with its value: a
    /// reference to it `by_ref`, else the value read as `FE_FETCH_R` does.
    /// `None` at the end.
    fn fetch_next_prop(
        &mut self,
        obj: &Obj,
        keys: &mut Vec<(Value, ZStr, Option<ZStr>)>,
        pos: &mut usize,
        by_ref: bool,
    ) -> VmResult<Option<(Value, Value)>> {
        if *pos >= keys.len() {
            for (key, name, private_of) in self.visible_props(obj)? {
                if !keys.iter().any(|(_, old_name, old_private)| {
                    *old_name == name && *old_private == private_of
                }) {
                    keys.push((key, name, private_of));
                }
            }
        }
        // Hooks that came with a trait alone: the loop is over what is stored
        // ([`iterates_by_hooks`]).
        let hooked = |name: &ZStr| {
            let pi = object::class_of(obj).prop_map.get(name);
            pi.filter(|p| p.hooks.is_some()).cloned()
        };
        let stored = by_ref && !iterates_by_hooks(object::class_of(obj));
        let mut found = None;
        while *pos < keys.len() {
            let (k, name, private_of) = keys[*pos].clone();
            *pos += 1;
            if let Some(pi) = Some(&name).filter(|_| stored).and_then(hooked) {
                let slot = pi.slot as usize;
                let value = object::data(obj).slots.borrow()[slot].clone().into_opt();
                let Some(value) = value.filter(|_| !pi.is_virtual()) else {
                    continue;
                };
                if value.is_reference() {
                    return Ok(Some((k, value)));
                }
                let r = php_runtime::PhpRef::new(value);
                self.add_slot_type_source(obj, slot, &r);
                let old =
                    object::data(obj).slots.borrow_mut()[slot].replace(Value::Reference(r.clone()));
                drop(old);
                return Ok(Some((k, Value::Reference(r))));
            }
            // Skip properties removed since the reset.
            let exists = match &private_of {
                Some(_) => true,
                None => Self::has_property_raw(obj, &name),
            };
            if exists {
                found = Some((k, name));
                break;
            }
        }
        let Some((k, name)) = found else {
            return Ok(None);
        };
        let v = if by_ref {
            self.foreach_readonly_ref_check(obj, &name)?;
            let cls = object::class_of(obj);
            if let Some(pi) = cls.prop_map.get(&name) {
                if pi
                    .hooks
                    .as_ref()
                    .and_then(|h| h.get.as_ref())
                    .is_some_and(|g| g.flags & flags::RETURN_REF == 0)
                {
                    return Err(self.make_throw(
                        "Error",
                        &format!(
                            "Cannot create reference to property {}::${name}",
                            object::display_name(&cls.name)
                        ),
                    ));
                }
            }
            match nul_dynamic_prop_ref(obj, &name) {
                Some(r) => Value::Reference(r),
                None => Value::Reference(self.property_ref(obj, &name)?),
            }
        } else if fetch_refuses(obj, &name) {
            nul_dynamic_prop(obj, &name)
        } else {
            self.read_property(obj, &name, crate::opcode::FetchMode::Is)?
        };
        Ok(Some((k, v)))
    }

    /// The walk by position over the properties of `o`
    /// ([`ForeachIter::PropsTable`] without declared properties,
    /// [`ForeachIter::PropsSlots`] with), for an object whose properties are
    /// its slots and its dynamic table as they are: no handlers of an
    /// extension, no hooks (the caller's), not lazy, no frozen table, no
    /// order of its own, and few enough declared properties for the mask
    /// of the visible ones. `None` for any other object.
    ///
    /// What the loop's scope may read of the declared properties is
    /// settled here: the scope, the class and its properties are the same
    /// at every step.
    fn props_walk(&mut self, o: &Obj) -> Option<ForeachIter> {
        let d = object::data(o);
        let cls = object::class_of(o);
        let odd = object::oflags::STALE_PROPS | object::oflags::PROP_ORDER;
        if cls.hooks.is_some() || !d.not_lazy() || d.flags.get() & odd != 0 || cls.props.len() > 64
        {
            return None;
        }
        if cls.props.is_empty() {
            // Nothing but the dynamic table: its position is registered
            // here (`zend_hash_num_elements(properties) == 0`: no loop).
            let id = match d.dynamic.try_borrow_mut().ok()?.as_mut() {
                Some(t) if !t.is_empty() => t.make_mut().iterator_add(0),
                _ => return Some(ForeachIter::Empty),
            };
            return Some(ForeachIter::PropsTable(crate::vm::PropsWalk {
                obj: o.clone(),
                id,
                slot: 0,
                visible: 0,
            }));
        }
        let simple = cls.flags & crate::class::cflags::HAS_ANCESTOR_PRIVATE == 0;
        let mut scope = None;
        let mut visible = 0u64;
        for (i, pi) in cls.props.iter().enumerate() {
            // A public property no ancestor's private one shadows is read
            // from any scope.
            let seen = (simple && pi.visibility() == flags::PUBLIC) || {
                let scope = scope.get_or_insert_with(|| self.scope());
                self.declared_prop_visible(cls, pi, scope.as_ref())
            };
            visible |= u64::from(seen) << i;
        }
        Some(ForeachIter::PropsSlots(crate::vm::PropsWalk {
            obj: o.clone(),
            id: crate::vm::PropsWalk::NO_ITER,
            slot: 0,
            visible,
        }))
    }

    /// Whether `scope` may read the declared property `pi` of an object of
    /// `cls` in a `foreach` (`zend_check_property_access()` of its
    /// `INDIRECT` entry): the property its name gives from that scope is
    /// this one, or it is a private property of the scope's class.
    fn declared_prop_visible(
        &self,
        cls: &Rc<crate::class::Class>,
        pi: &crate::class::PropInfo,
        scope: Option<&Rc<crate::class::Class>>,
    ) -> bool {
        match self.lookup_prop_ref(cls, &pi.name, scope.map(Rc::as_ref)) {
            PropLookupRef::Found(found) if found.slot == pi.slot => true,
            _ => {
                pi.visibility() == flags::PRIVATE
                    && scope.is_some_and(|s| s.name.eq_ignore_ascii_case(pi.class.as_bytes()))
            }
        }
    }

    /// `zlo_is_iterating()`: whether a `foreach` is walking the properties
    /// of `o` (php-src: its properties table has an iterator registered),
    /// or those of the instance of an initialized proxy.
    pub(crate) fn props_iterating(&self, o: &Obj) -> bool {
        let table_walked = object::data(o)
            .dynamic
            .try_borrow()
            .is_ok_and(|t| t.as_ref().is_some_and(|t| t.has_iterators()));
        if table_walked {
            return true;
        }
        let me = o.downgrade();
        let walks = |it: &ForeachIter| match it {
            ForeachIter::Props { target, .. } => php_runtime::ObjWeak::ptr_eq(target, &me),
            ForeachIter::PropsTable(walk) | ForeachIter::PropsSlots(walk) => {
                Obj::ptr_eq(&walk.obj, o)
            }
            _ => false,
        };
        if self.zend_fe_iters.iter().flatten().any(walks)
            || (&self.frames)
                .into_iter()
                .any(|f| f.iters().iter().flatten().any(walks))
        {
            return true;
        }
        let instance = crate::reflection::lazy::real(o);
        !Obj::ptr_eq(&instance, o) && self.props_iterating(&instance)
    }

    /// `ZEND_FE_FETCH_R`'s step of a [`ForeachIter::PropsTable`]: the next
    /// entry of the dynamic table of an object without declared
    /// properties, where every entry is shown, with its value
    /// dereferenced and its key when `want_key`; `None` at the end. A
    /// table that took the place of the one the position was registered
    /// with is walked from where `zend_hash_iterator_pos()` says.
    ///
    /// (Inlined into the op's function, its one hot caller.)
    #[inline(always)]
    #[allow(clippy::inline_always)]
    pub(crate) fn props_table_quick(
        walk: &crate::vm::PropsWalk,
        want_key: bool,
    ) -> Option<(Value, Option<Value>)> {
        let mut table = object::data(&walk.obj).dynamic.try_borrow_mut().ok()?;
        let table = table.as_mut()?;
        let pos = match table.iterator_fetch_here(walk.id) {
            Some(pos) => pos?,
            None => table.make_mut().iterator_fetch(walk.id)?,
        };
        let (key, value) = table.at(pos)?;
        Some((value.deref(), want_key.then(|| dynamic_key(key))))
    }

    /// `ZEND_FE_FETCH_R`'s step of a [`ForeachIter::PropsSlots`] where it
    /// needs nothing of the VM: the next declared property that is
    /// initialized and visible, then the next entry of the dynamic table.
    /// The value comes dereferenced, with its key when `want_key`.
    /// [`PropsStep::Scope`] when the step is [`Self::props_walk_step`]'s:
    /// a dynamic entry of a class one of whose ancestors has private
    /// properties, where the scope decides whether the entry is shown.
    ///
    /// (Inlined into the op's function, its one hot caller.)
    #[inline(always)]
    #[allow(clippy::inline_always)]
    pub(crate) fn props_walk_quick(walk: &mut crate::vm::PropsWalk, want_key: bool) -> PropsStep {
        let data = object::data(&walk.obj);
        let class = &data.class;
        let props = &class.props;
        if (walk.slot as usize) < props.len() {
            let slots = data.slots.borrow();
            while let Some(pi) = props.get(walk.slot as usize) {
                let seen = walk.visible >> walk.slot & 1 != 0;
                walk.slot += 1;
                if !seen {
                    continue;
                }
                if let Some(value) = slots.get(pi.slot as usize).filter(|v| v.is_def()) {
                    let key = want_key.then(|| Value::Str(pi.name.clone()));
                    return PropsStep::Item(value.deref(), key);
                }
            }
        }
        let Ok(mut table) = data.dynamic.try_borrow_mut() else {
            return PropsStep::End;
        };
        let Some(table) = table.as_mut() else {
            return PropsStep::End;
        };
        // `zend_check_property_access(.., is_dynamic = 1)` of a class with
        // declared properties: without an ancestor's private properties
        // the scope makes no difference to it.
        let checked = !props.is_empty();
        if checked && class.flags & crate::class::cflags::HAS_ANCESTOR_PRIVATE != 0 {
            return if table.is_empty() {
                PropsStep::End
            } else {
                PropsStep::Scope
            };
        }
        loop {
            let Some(pos) = Self::props_table_pos(table, &mut walk.id) else {
                return PropsStep::End;
            };
            let Some((key, value)) = table.at(pos) else {
                return PropsStep::End;
            };
            if checked && !Self::dynamic_entry_shown(class, key) {
                continue;
            }
            return PropsStep::Item(value.deref(), want_key.then(|| dynamic_key(key)));
        }
    }

    /// Whether a `foreach` shows the dynamic entry `key` of an object of
    /// `class`, a class without private properties of ancestors: a mangled
    /// name is shown, any other when it names no declared instance
    /// property that is not public (`zend_check_property_access(..,
    /// is_dynamic = 1)`, which no scope changes for such a class).
    #[inline]
    fn dynamic_entry_shown(class: &crate::class::Class, key: &ArrayKey) -> bool {
        match key.kind() {
            KeyRef::Str(name) if name.as_bytes().first() != Some(&0) => class
                .prop_map
                .get(name)
                .is_none_or(|pi| pi.flags & flags::STATIC != 0 || pi.visibility() == flags::PUBLIC),
            _ => true,
        }
    }

    /// The position of the next entry of an object's dynamic `table` for
    /// the loop's position `id`, which moves past it; `None` at the end.
    /// A position not registered yet (the walk arrives from the declared
    /// properties) is registered at the table's start. A table that took
    /// the place of the one the position was registered with is walked
    /// from where `zend_hash_iterator_pos()` says: a copy's position, else
    /// the table's internal pointer.
    #[inline(always)]
    #[allow(clippy::inline_always)]
    fn props_table_pos(table: &mut ZArray, id: &mut php_runtime::IterId) -> Option<u32> {
        if id.0 == crate::vm::PropsWalk::NO_ITER.0 {
            if table.is_empty() {
                return None;
            }
            *id = Self::props_table_register(table);
        }
        match table.iterator_fetch_here(*id) {
            Some(pos) => pos,
            None => table.make_mut().iterator_fetch(*id),
        }
    }

    /// `zend_hash_iterator_add(properties, ..)` at the first dynamic entry.
    #[cold]
    #[inline(never)]
    fn props_table_register(table: &mut ZArray) -> php_runtime::IterId {
        table.make_mut().iterator_add(0)
    }

    /// The step of a walk over an object's properties, whatever it is: what
    /// [`Self::props_walk_quick`] does, and the dynamic entries of a class
    /// with private properties of ancestors, each checked as
    /// `zend_check_property_access(.., is_dynamic = 1)` checks it from the
    /// loop's scope: a mangled name passes, any other must not name a
    /// property the scope sees declared and not public.
    #[cold]
    #[inline(never)]
    fn props_walk_step(
        &mut self,
        walk: &mut crate::vm::PropsWalk,
        want_key: bool,
    ) -> Option<(Value, Option<Value>)> {
        match Self::props_walk_quick(walk, want_key) {
            PropsStep::Item(value, key) => return Some((value, key)),
            PropsStep::End => return None,
            PropsStep::Scope => {}
        }
        let cls = object::class_of(&walk.obj).clone();
        let scope = self.scope();
        loop {
            let (key, value) = {
                let mut table = object::data(&walk.obj).dynamic.try_borrow_mut().ok()?;
                let table = table.as_mut()?;
                let pos = Self::props_table_pos(table, &mut walk.id)?;
                let (key, value) = table.at(pos)?;
                let shown = match key.kind() {
                    KeyRef::Str(name) if name.as_bytes().first() != Some(&0) => {
                        match self.lookup_prop_ref(&cls, name, scope.as_deref()) {
                            PropLookupRef::NotFound => true,
                            PropLookupRef::Found(pi) => pi.visibility() == flags::PUBLIC,
                            PropLookupRef::Inaccessible(_) => false,
                        }
                    }
                    _ => true,
                };
                (shown.then(|| dynamic_key(key)), value.deref())
            };
            if let Some(key) = key {
                return Some((value, want_key.then_some(key)));
            }
        }
    }

    fn has_property_raw(o: &Obj, name: &ZStr) -> bool {
        let cls = object::class_of(o);
        if let Some(pi) = cls.prop_map.get(name) {
            if pi.flags & flags::STATIC == 0 {
                if pi.hooks.as_ref().is_some_and(|h| h.get.is_some()) {
                    return true;
                }
                return object::data(o)
                    .slots
                    .borrow()
                    .get(pi.slot as usize)
                    .is_some_and(Value::is_def);
            }
        }
        object::data(o)
            .dynamic
            .borrow()
            .as_ref()
            .is_some_and(|t| t.contains_key(&ArrayKey::Str(name.clone())))
    }

    /// Collects the (key, value) pairs of an array or `Traversable`
    /// (`ZEND_SEND_UNPACK`, `ZEND_ADD_ARRAY_UNPACK`).
    pub(crate) fn iterate_to_vec(&mut self, v: &Value) -> VmResult<Vec<(Value, Value)>> {
        match v.kind() {
            Kind::Array(a) => Ok(a.iter().map(|(k, v)| (k.to_value(), v.deref())).collect()),
            Kind::Object(o) => self.object_to_vec(o),
            _ => Ok(Vec::new()),
        }
    }

    /// The pairs of `o`: those its iterator walks ([`Vm::iterate_each`]),
    /// or, for an object that is not traversable (the bare VM's
    /// `iterator_to_array()`), its visible properties. When an error ends
    /// the walk, the iterator is released before the pairs collected so far
    /// (`spl_iterator_apply`'s `zend_iterator_dtor`, then the partial
    /// result).
    fn object_to_vec(&mut self, o: &Obj) -> VmResult<Vec<(Value, Value)>> {
        let iterable = crate::ext::hooks_of(o).is_some_and(|h| h.get_iterator.is_some())
            || object::has_internal::<crate::generator::GenData>(o)
            || object::class_of(o).is_traversable();
        if iterable {
            let mut out = Vec::new();
            self.iterate_each(o, &mut |_: &mut Vm, key: Value, value: Value| {
                out.push((key, value));
                Ok(())
            })?;
            return Ok(out);
        }
        let mut out = Vec::new();
        for (key, name, _) in self.visible_props(o)? {
            let value = if fetch_refuses(o, &name) {
                nul_dynamic_prop(o, &name)
            } else {
                self.read_property(o, &name, crate::opcode::FetchMode::Is)?
            };
            out.push((key, value));
        }
        Ok(out)
    }

    /// Walks the iterable object `o` the way `ZEND_SEND_UNPACK` and
    /// `ZEND_ADD_ARRAY_UNPACK` do: `ce->get_iterator()`, `rewind`, then for
    /// each element `valid`, `current`, `key`, `each(key, value)` and
    /// `move_forward`, so whatever `each` does with an element (send it,
    /// warn, fail) happens before the iterator moves on. The iterator holds
    /// an object handle for the walk ([`UnpackIter`]), as
    /// `zend_iterator_init` gives one. An error, from the iterator or from
    /// `each`, ends the walk: the iterator is released
    /// (`zend_iterator_dtor`) before the error returns, and what `each`
    /// kept stays where it put it, for the caller to release after its
    /// operand (`FREE_OP1`, then `cleanup_unfinished_calls` /
    /// `cleanup_live_vars`).
    pub(crate) fn iterate_each(
        &mut self,
        o: &Obj,
        each: &mut dyn FnMut(&mut Vm, Value, Value) -> VmResult<()>,
    ) -> VmResult<()> {
        // A generator is walked without its iterator object (the class's
        // `get_iterator` hook would make one): the same steps, with key and
        // value read once per element.
        if object::has_internal::<crate::generator::GenData>(o) {
            return self.generator_each(o.clone(), each);
        }
        if let Some(f) = crate::ext::hooks_of(o).and_then(|h| h.get_iterator) {
            let mut it = UnpackIter::new(f(self, o, false)?);
            it.inner.rewind(self)?;
            while it.inner.valid(self)? {
                let value = it.inner.current(self)?;
                let key = it.inner.key(self)?;
                each(self, key, value)?;
                it.inner.next(self)?;
            }
            return it.finish(self);
        }
        let it = self.get_iterator(o)?;
        if object::has_internal::<crate::generator::GenData>(&it) {
            return self.generator_each(it, each);
        }
        // `zend_user_it_get_iterator`: the handle comes after the
        // `getIterator()` calls, before `rewind`.
        let it = UnpackIter::new(it);
        self.call_iter_method(&it.inner, iter_funcs::REWIND)?;
        loop {
            let valid = self.call_iter_method(&it.inner, iter_funcs::VALID)?;
            if !self.to_bool(&valid)? {
                break;
            }
            let value = self.call_iter_method(&it.inner, iter_funcs::CURRENT)?;
            let key = self.call_iter_method(&it.inner, iter_funcs::KEY)?;
            each(self, key, value)?;
            self.call_iter_method(&it.inner, iter_funcs::NEXT)?;
        }
        it.finish(self)
    }

    /// `zend_generator_get_iterator` and the walk of [`Vm::iterate_each`]
    /// over the generator `gen` (unpacked directly or returned by
    /// `getIterator()`): the handle is taken before the generator runs to
    /// its first `yield`.
    fn generator_each(
        &mut self,
        gen: Obj,
        each: &mut dyn FnMut(&mut Vm, Value, Value) -> VmResult<()>,
    ) -> VmResult<()> {
        if self.gen_finished(&gen) {
            return Err(self.make_throw("Exception", "Cannot traverse an already closed generator"));
        }
        let it = UnpackIter::new(gen);
        self.gen_rewind(&it.inner)?;
        // (`gen_fetch`: `next` for every element but the first, then
        // `valid` and the current key and value.)
        let mut advance = false;
        while let Some((key, value)) = self.gen_fetch(&it.inner, advance)? {
            each(self, key, value)?;
            advance = true;
        }
        it.finish(self)
    }

    /// Converts iteration results to an array (`iterator_to_array`).
    pub(crate) fn pairs_to_array(
        &mut self,
        pairs: Vec<(Value, Value)>,
        preserve_keys: bool,
    ) -> VmResult<ZArray> {
        let mut t = php_runtime::HashTable::new();
        for (k, v) in pairs {
            if preserve_keys {
                let key = self.array_key_for_insert(&k)?;
                t.insert(key, v);
            } else {
                let _ = t.push(v);
            }
        }
        Ok(ZArray::from_table(t))
    }

    /// Converts a value to an array key for insertion (with PHP's errors).
    pub(crate) fn array_key_for_insert(&mut self, k: &Value) -> VmResult<ArrayKey> {
        match self.array_key(k, crate::exec::KeyCtx::Write)? {
            Some(k) => Ok(k),
            None => Ok(ArrayKey::Str(ZStr::empty())),
        }
    }

    /// Converts an offset to an array key; `None` after an error was thrown.
    pub(crate) fn array_key(
        &mut self,
        k: &Value,
        ctx: crate::exec::KeyCtx,
    ) -> VmResult<Option<ArrayKey>> {
        let mut diags = Vec::new();
        let r = crate::place::key_of(k, &mut diags, ctx);
        self.flush_diags(diags)?;
        match r {
            Ok(k) => Ok(Some(k)),
            Err(e) => Err(self.walk_err(e)),
        }
    }
}

/// A `zend_object_iterator` driven to its end outside `foreach`
/// (`ZEND_SEND_UNPACK`, `ZEND_ADD_ARRAY_UNPACK`): the iterated object (or
/// the native iterator) and the object handle `zend_iterator_init` gives the
/// iterator, taken after any `getIterator()` call and before `rewind`. The
/// fields drop in order: `zend_iterator_dtor` releases the object
/// (`zend_user_it_dtor`) before the iterator's own handle returns to the
/// free list (`zend_objects_store_del` of `iter->std`).
struct UnpackIter<T> {
    inner: T,
    handle: object::HandleGuard,
}

impl<T> UnpackIter<T> {
    fn new(inner: T) -> Self {
        Self {
            inner,
            handle: object::HandleGuard::reserve(),
        }
    }

    /// `zend_iterator_dtor` after the walk: the object goes first (a
    /// destructor its release queues runs now, as it would inside
    /// `zend_objects_store_del`), then the handle. The caller releases the
    /// unpacked operand afterwards (`FREE_OP1`).
    fn finish(self, vm: &mut Vm) -> VmResult<()> {
        let Self { inner, handle } = self;
        drop(inner);
        let r = if object::has_pending_destructors() {
            vm.run_pending_destructors()
        } else {
            Ok(())
        };
        drop(handle);
        r
    }
}

/// Whether `cls` has `get_iterator` set to `zend_hooked_object_get_iterator`: it
/// or an ancestor declares a property with hooks in its own body
/// (`zend_compile_property_hooks()`, `zend_do_inheritance()`). Hooks that come
/// with a trait don't set it: a loop then walks the values as they are stored.
pub(crate) fn iterates_by_hooks(cls: &crate::class::Class) -> bool {
    if !cls.props.iter().any(|p| p.hooks.is_some()) {
        return false;
    }
    let mut next = Some(cls);
    while let Some(c) = next {
        let own = c
            .decl
            .as_ref()
            .is_some_and(|d| d.props.iter().any(|p| p.hooks.is_some()));
        if own {
            return true;
        }
        next = c.parent.as_deref();
    }
    false
}

/// `zend_hooked_object_get_iterator`: the `zend_object_iterator` a
/// `foreach` over an object of a class with property hooks goes through
/// (the object's own handle lives in the `ForeachIter::Native` variant).
/// `valid` fetches the next property ([`Vm::fetch_next_prop`], calling its
/// hook) and keeps it for `current` / `key` until `next`.
pub(crate) struct HookedPropsIter {
    obj: Obj,
    keys: Vec<(Value, ZStr, Option<ZStr>)>,
    pos: usize,
    by_ref: bool,
    /// The (key, value) pair `valid` fetched, until `next`.
    item: Option<(Value, Value)>,
}

impl Vm {
    /// `zend_hooked_object_get_iterator` of `o`.
    pub(crate) fn hooked_props_iter(&mut self, o: Obj, by_ref: bool) -> VmResult<HookedPropsIter> {
        let keys = self.visible_props(&o)?;
        Ok(HookedPropsIter {
            obj: o,
            keys,
            pos: 0,
            by_ref,
            item: None,
        })
    }
}

impl crate::ext::NativeIterator for HookedPropsIter {
    fn rewind(&mut self, _vm: &mut Vm) -> VmResult<()> {
        Ok(())
    }

    fn valid(&mut self, vm: &mut Vm) -> VmResult<bool> {
        if self.item.is_none() {
            self.item =
                vm.fetch_next_prop(&self.obj, &mut self.keys, &mut self.pos, self.by_ref)?;
        }
        Ok(self.item.is_some())
    }

    fn current(&mut self, _vm: &mut Vm) -> VmResult<Value> {
        Ok(self
            .item
            .as_ref()
            .map_or(Value::Null, |(_, value)| value.clone()))
    }

    fn key(&mut self, _vm: &mut Vm) -> VmResult<Value> {
        Ok(self
            .item
            .as_ref()
            .map_or(Value::Null, |(key, _)| key.clone()))
    }

    fn next(&mut self, _vm: &mut Vm) -> VmResult<()> {
        self.item = None;
        Ok(())
    }
}

/// What [`Vm::props_walk_quick`] found.
pub(crate) enum PropsStep {
    /// The next property's value and, when asked for, its key.
    Item(Value, Option<Value>),
    /// The end of the properties.
    End,
    /// Nothing yet: the next entry is one the loop's scope decides on.
    Scope,
}

/// The key a `foreach` gives for an entry of an object's dynamic table: of
/// a name starting with NUL the property part, any other as it is.
#[inline(always)]
#[allow(clippy::inline_always)]
fn dynamic_key(key: &ArrayKey) -> Value {
    match key.kind() {
        KeyRef::Str(name) if name.as_bytes().first() == Some(&0) => unmangled_key(name),
        _ => key.to_value(),
    }
}

/// The iteration key of a NUL-prefixed dynamic property: the property part
/// of `zend_unmangle_property_name_ex()`.
#[cold]
fn unmangled_key(name: &ZStr) -> Value {
    let (_, prop) = php_runtime::dump::unmangle_property_name(name.as_bytes());
    Value::Str(ZStr::from(prop))
}

/// Whether a property fetch would refuse what `foreach` finds in the table of
/// properties: a name that starts with a NUL, and every property of a
/// `__PHP_Incomplete_Class`.
fn fetch_refuses(o: &Obj, name: &ZStr) -> bool {
    let cls = object::class_of(o);
    name.as_bytes().first() == Some(&0)
        || (cls.hooks.is_some() && crate::builtins::serial::is_incomplete(cls))
}

/// Reads such a dynamic property straight from the property table,
/// as `zend_fe_fetch_object_helper` does (a property fetch would reject the
/// name).
#[cold]
fn nul_dynamic_prop(o: &Obj, name: &ZStr) -> Value {
    object::data(o)
        .dynamic
        .borrow()
        .as_ref()
        .and_then(|t| t.get(&ArrayKey::Str(name.clone())))
        .map_or(Value::Null, Value::deref)
}

/// By-reference counterpart of [`nul_dynamic_prop`] (`ZEND_FE_FETCH_RW`);
/// `None` for one that a fetch finds.
fn nul_dynamic_prop_ref(o: &Obj, name: &ZStr) -> Option<PhpRef> {
    if !fetch_refuses(o, name) {
        return None;
    }
    object::data(o)
        .dynamic
        .borrow_mut()
        .as_mut()
        .and_then(|t| t.make_mut().get_mut(&ArrayKey::Str(name.clone())))
        .map(php_runtime::Slot::make_ref)
}
