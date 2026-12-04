// Derived from php-src Zend/zend_object_handlers.c, Zend/zend_vm_def.h. Similarity metric to original: 1%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Handlers of the dedicated property ops ([`Op::FetchObjProp`],
//! [`Op::FetchObjPropDim`], [`Op::AssignObjProp`], [`Op::AssignObjPropDim`],
//! [`Op::AssignOpObjProp`], [`Op::AssignOpObjPropDim`], [`Op::IncDecObjProp`],
//! [`Op::IncDecObjPropDim`], [`Op::IssetObjProp`], [`Op::IssetObjPropDim`]):
//! `$this->p` and `$cv->p` with literal property names (and their one-dimension
//! or append forms) calling the property cache directly, skipping the place walk.
//!
//! On a cache hit the handler accesses the property's storage directly
//! (`place/propcache.rs`); anything the cache declines (magic methods, hooks,
//! readonly or visibility errors, typed-property coercion, references where
//! they matter, diagnostics) falls back to the generic place walk unchanged.
//!
//! [`Op::FetchObjProp`]: crate::opcode::Op::FetchObjProp
//! [`Op::FetchObjPropDim`]: crate::opcode::Op::FetchObjPropDim
//! [`Op::AssignObjProp`]: crate::opcode::Op::AssignObjProp
//! [`Op::AssignObjPropDim`]: crate::opcode::Op::AssignObjPropDim
//! [`Op::AssignOpObjProp`]: crate::opcode::Op::AssignOpObjProp
//! [`Op::AssignOpObjPropDim`]: crate::opcode::Op::AssignOpObjPropDim
//! [`Op::IncDecObjProp`]: crate::opcode::Op::IncDecObjProp
//! [`Op::IncDecObjPropDim`]: crate::opcode::Op::IncDecObjPropDim
//! [`Op::IssetObjProp`]: crate::opcode::Op::IssetObjProp
//! [`Op::IssetObjPropDim`]: crate::opcode::Op::IssetObjPropDim

// The hit paths are small and must disappear into the dispatch loop's
// pre-match: as calls, they return their results through memory.
#![allow(clippy::inline_always)]

use super::super::{discard_unrooted, release_slot_value, Flow, Num};
use super::{plain_truth, put_tmp, store_fetched_in};
use crate::object::{self, ObjectData};
use crate::opcode::{
    ClassSpec, FetchMode, IncDecKind, Op, Operand, PlaceBase, PlaceId, Seg, PROP_CACHE_THIS,
};
use crate::place::propcache::{
    accepts, scope_addr, PC_DYN, PC_INIT, PC_ISSET, PC_NO_MAGIC_ISSET, PC_NO_MAGIC_SET, PC_NO_SET,
    PC_READ, PC_WRITE,
};
use crate::vm::{CvSlot, Frame, FrameKind, Vm, VmResult};
use php_runtime::{ArrayKey, BinaryOp, Obj, Value, ZArray, ZStr};
use php_runtime::{KeyRef, Kind, KindMut};
use std::rc::Rc;

/// The plain data of a property cache entry that a hit needs, copied out
/// of the cache so that no borrow of it is held while the property is
/// accessed (the `CACHED_PTR` pair of a property op's runtime cache slot:
/// the class and the property's offset).
#[derive(Clone, Copy)]
struct Hit {
    /// [`crate::opcode::PropCacheEntry::class_addr`].
    class: usize,
    /// The declared property's slot (`prop_info->offset`).
    slot: usize,
    /// [`crate::opcode::PropCacheEntry::ok_class_addr`].
    ok_class: usize,
    /// The place's base: a compiled variable or [`PROP_CACHE_THIS`].
    base: u32,
    /// The literal index of the property name.
    lit: u32,
    /// [`crate::opcode::PropCacheEntry::accept`].
    accept: u32,
    /// The entry's `PC_*` bits.
    flags: u16,
}

/// [`hit_key`] of a write: an entry with [`PC_WRITE`] or [`PC_INIT`].
#[inline(always)]
#[allow(clippy::inline_always)] // the key of every cached property write
fn write_hit_key(f: &Frame, pid: PlaceId) -> Option<Hit> {
    if f.kind() == FrameKind::Builtin {
        return None;
    }
    // SAFETY: as in `plain_hit`: the entry's fields are copied out at
    // once, and nothing runs meanwhile that could refill the cache.
    let cache = unsafe { f.code().prop_cache.try_borrow_unguarded() }.ok()?;
    let e = entry_for_base(f, cache.get(pid as usize)?);
    if e.class_addr == 0 || e.flags & (PC_WRITE | PC_INIT) == 0 || e.scope_addr != scope_addr(f) {
        return None;
    }
    Some(Hit {
        class: e.class_addr,
        slot: e.slot as usize,
        ok_class: e.ok_class_addr,
        base: e.base,
        lit: e.lit,
        accept: e.accept,
        flags: e.flags,
    })
}

/// The entry of place `pid` in frame `f`'s property cache when it is filled
/// in `f`'s class scope, allows every access in `want` and has none of the
/// `PC_*` bits in `refuse` (`PC_DYN`: a declared property only); the
/// object's class is checked by [`with_hit_obj`].
#[inline(always)]
fn hit_key(f: &Frame, pid: PlaceId, want: u16, refuse: u16) -> Option<Hit> {
    if f.kind() == FrameKind::Builtin {
        return None;
    }
    // SAFETY: as in `plain_hit`: the entry's fields are copied out at
    // once, and nothing runs meanwhile that could refill the cache. The
    // entry is the one filled for the base object's class (an alternate
    // of a polymorphic site: `CACHE_POLYMORPHIC_PTR`'s class compare,
    // without swapping the entries).
    let cache = unsafe { f.code().prop_cache.try_borrow_unguarded() }.ok()?;
    let e = entry_for_base(f, cache.get(pid as usize)?);
    if e.class_addr == 0 || e.flags & (want | refuse) != want || e.scope_addr != scope_addr(f) {
        return None;
    }
    let hit = Hit {
        class: e.class_addr,
        slot: e.slot as usize,
        ok_class: e.ok_class_addr,
        base: e.base,
        lit: e.lit,
        accept: e.accept,
        flags: e.flags,
    };
    Some(hit)
}

/// Runs `access` on the data of the object the base of `hit` holds in
/// frame `f` (`$this`, or a compiled variable holding the object directly
/// or through a reference that is not being modified) when the object is of
/// the entry's class and not lazy (`EXPECTED(zobj->ce ==
/// CACHED_PTR(cache_slot))`); `None` otherwise. `access` is called from
/// this one place, so that it is inlined into each fast path (a closure
/// called from several places, as `with_base_obj`'s is, stays a call).
#[inline(always)]
fn with_hit_obj<R>(
    f: &Frame,
    hit: &Hit,
    access: impl FnOnce(&ObjectData) -> Option<R>,
) -> Option<R> {
    let guard;
    let obj: &Obj = if hit.base == PROP_CACHE_THIS {
        f.this()?
    } else {
        match f.slots.cvs().get(hit.base as usize)?.get()?.kind() {
            Kind::Object(o) => o,
            // A reference being modified elsewhere (`descend`'s "Cannot
            // modify a value while it is being iterated") is left to the
            // walk.
            Kind::Reference(r) => {
                guard = r.try_borrow()?;
                if let Some(o) = guard.as_object() {
                    o
                } else {
                    std::hint::cold_path();
                    return None;
                }
            }
            _ => {
                std::hint::cold_path();
                return None;
            }
        }
    };
    let od = object::data(obj);
    // (`not_lazy`: the object's flag, not a borrow of the lazy state.)
    if Rc::as_ptr(&od.class) as usize != hit.class || !od.not_lazy() {
        std::hint::cold_path();
        return None;
    }
    access(od)
}

/// `ZVAL_COPY` of a property or operand value: scalars are copied, and
/// strings, arrays and objects get their handle's count incremented,
/// inline, without the out-of-line `Value::clone` call.
#[inline(always)]
fn copy_value(v: &Value) -> Value {
    // `ZVAL_COPY`; an undefined slot reads as null.
    if v.is_undef() {
        Value::Null
    } else {
        v.clone()
    }
}

/// Whether `v` may be stored as-is in the property `hit` describes: an
/// untyped property, a value of an accepted builtin type, or an object of
/// the class last accepted for a class-typed property.
#[inline(always)]
fn hit_accepts(hit: &Hit, v: &Value) -> bool {
    if hit.accept == u32::MAX || accepts(hit.accept, v) {
        return true;
    }
    match v.kind() {
        Kind::Object(o) => {
            hit.ok_class != 0 && Rc::as_ptr(object::class_of(o)) as usize == hit.ok_class
        }
        _ => false,
    }
}

/// The name of the dynamic property `hit` describes (`None` for a declared
/// one).
#[inline(always)]
fn dyn_name<'a>(f: &'a Frame, hit: &Hit) -> Option<&'a ZStr> {
    if hit.flags & PC_DYN == 0 {
        std::hint::cold_path();
        return None;
    }
    f.code().literals.get(hit.lit as usize)?.as_str()
}

/// The data of the object the base of `hit` holds directly in frame `f`
/// (`$this`, or a compiled variable holding the object itself, not a
/// reference) when it is of the entry's class and not lazy: the hit's
/// `Z_OBJ_P(container)` and `EXPECTED(zobj->ce == CACHED_PTR(cache_slot))`
/// without a closure, so that the access after it is inlined into the
/// dispatch loop. `None` otherwise (a variable holding a reference is
/// then tried through [`with_hit_obj`]).
#[inline(always)]
fn hit_data<'a>(f: &'a Frame, hit: &Hit) -> Option<&'a ObjectData> {
    let obj: &Obj = if hit.base == PROP_CACHE_THIS {
        f.this()?
    } else {
        if let Some(o) = f.slots.cvs().get(hit.base as usize)?.value().as_object() {
            o
        } else {
            std::hint::cold_path();
            return None;
        }
    };
    let od = object::data(obj);
    // (`not_lazy`: the object's flag, not a borrow of the lazy state.)
    if Rc::as_ptr(&od.class) as usize != hit.class || !od.not_lazy() {
        std::hint::cold_path();
        return None;
    }
    Some(od)
}

/// Whether the base of `hit` in frame `f` is a compiled variable holding
/// a reference (the only base [`with_hit_obj`] accepts that [`hit_data`]
/// does not).
#[inline(always)]
fn base_is_ref(f: &Frame, hit: &Hit) -> bool {
    hit.base != PROP_CACHE_THIS
        && f.slots
            .cvs()
            .get(hit.base as usize)
            .is_some_and(|c| c.value().is_reference())
}

/// The (dereferenced) value of the property in `od` that entry `idx` of
/// frame `f`'s property cache describes, copied: the initialized declared
/// slot `slot`, or the existing dynamic property `dyn_prop` (whose bucket
/// position `slot` caches, [`dyn_find`]). The slots and the table are read
/// as C reads `OBJ_PROP` and `zobj->properties`, without counting a borrow.
#[inline(always)]
fn read_in(
    f: &Frame,
    idx: usize,
    od: &ObjectData,
    slot: usize,
    dyn_prop: Option<&ZStr>,
) -> Option<Value> {
    if let Some(name) = dyn_prop {
        // SAFETY: the value is copied out (at most a count incremented)
        // and nothing else runs while the table is used.
        let table = unsafe { od.dynamic_peek() }?;
        let v = dyn_find(f, idx, od, slot, table, name)?;
        return match v.kind() {
            Kind::Reference(r) => r.try_borrow().map(|inner| copy_value(&inner)),
            _ => Some(copy_value(v)),
        };
    }
    // SAFETY: as for the table, for the slots.
    let slots = unsafe { od.slots.peek() }?;
    match slots.get(slot)?.as_opt().map(|v| (v, v.kind())) {
        Some((_, Kind::Reference(r))) => r.try_borrow().map(|inner| copy_value(&inner)),
        Some((v, _)) => Some(copy_value(v)),
        None => None,
    }
}

/// The value of the existing dynamic property `name` in `table`, the
/// property table of `od`: first the bucket at position `pos`, the
/// position entry `idx` of frame `f`'s property cache remembers, when its
/// key is `name` (`ZEND_FETCH_OBJ_R`'s `IS_DYNAMIC_PROPERTY_OFFSET` branch:
/// `p->key == name`, else equal hash and content; ref:
/// `Zend/zend_vm_def.h`), else the hash lookup ([`dyn_find_slow`]).
#[inline(always)]
fn dyn_find<'t>(
    f: &Frame,
    idx: usize,
    od: &ObjectData,
    pos: usize,
    table: &'t php_runtime::HashTable,
    name: &ZStr,
) -> Option<&'t Value> {
    if let Ok(pos) = u32::try_from(pos) {
        if let Some((v, Some(key))) = table.entry_at(pos) {
            if matches!(key.kind(), KeyRef::Str(k) if k == name) {
                return Some(v);
            }
        }
    }
    dyn_find_slow(f, idx, od, table, name)
}

/// [`dyn_find`] by hash (`zend_hash_find`), remembering the bucket's
/// position in the cache entry (`zend_std_read_property`'s
/// `CACHE_PTR_EX(cache_slot + 1, ZEND_ENCODE_DYN_PROP_OFFSET(idx))`; ref:
/// `Zend/zend_object_handlers.c`).
#[inline(never)]
fn dyn_find_slow<'t>(
    f: &Frame,
    idx: usize,
    od: &ObjectData,
    table: &'t php_runtime::HashTable,
    name: &ZStr,
) -> Option<&'t Value> {
    let v = table.get_str(name)?;
    if let Some(pos) = table.position_of(&ArrayKey::Str(name.clone())) {
        crate::place::propcache::remember_dyn_offset(
            f.code(),
            idx,
            Rc::as_ptr(&od.class) as usize,
            scope_addr(f),
            pos,
        );
    }
    Some(v)
}

/// `ZEND_FETCH_OBJ_IS` (`$obj->name ?? x`) of a dynamic property the
/// object lacks, on a hit of the place's dynamic cache entry: `true` when
/// the read is `null` without a diagnostic and without user code
/// (`zend_std_read_property` with `BP_VAR_IS`: no `__isset()` and no
/// `__get()` to call, an object that is not lazy, no table entry), or of
/// a variable holding no object ([`is_of_non_object`]). A table that is
/// being borrowed, and every other case, give `false`.
#[inline]
pub(in crate::exec) fn is_miss_hit(f: &Frame, pid: PlaceId) -> bool {
    let Some(hit) = hit_key(f, pid, PC_READ, 0) else {
        return is_of_non_object(f, pid);
    };
    let Some(name) = dyn_name(f, &hit) else {
        return is_of_non_object(f, pid);
    };
    let absent = |od: &ObjectData| -> Option<bool> {
        if od.class.magic.get.is_some() || od.class.magic.isset.is_some() {
            return Some(false);
        }
        // SAFETY: the table is only read while it is used.
        let table = unsafe { od.dynamic.try_borrow_unguarded() }.ok()?;
        Some(table.as_deref().is_none_or(|t| t.get_str(name).is_none()))
    };
    if let Some(od) = hit_data(f, &hit) {
        return absent(od) == Some(true);
    }
    if base_is_ref(f, &hit) {
        if let Some(absent) = with_hit_obj(f, &hit, absent) {
            return absent;
        }
    }
    is_of_non_object(f, pid)
}

/// `ZEND_FETCH_OBJ_IS` (`$v->name ?? x`) of a compiled variable that holds
/// no object (null, undefined, a scalar, an array; also through a
/// reference) and a literal property name: `null`, silently (the handler's
/// `ZVAL_NULL(EX_VAR(opline->result.var))` for a non-object container).
#[inline]
fn is_of_non_object(f: &Frame, pid: PlaceId) -> bool {
    let Some(place) = f.code().places.get(pid as usize) else {
        return false;
    };
    let (PlaceBase::Cv(cv), [Seg::Prop(Operand::Lit(_))]) = (&place.base, place.segs.as_slice())
    else {
        return false;
    };
    match f
        .slots
        .cvs()
        .get(*cv as usize)
        .and_then(CvSlot::get)
        .map(Value::kind)
    {
        Some(Kind::Object(_)) => false,
        Some(Kind::Reference(r)) => r.try_borrow().is_some_and(|v| {
            !v.ty_in(php_runtime::tymask::OBJECT | php_runtime::tymask::REFERENCE)
        }),
        // Undefined (read silently in `isset` mode), or any other value.
        _ => true,
    }
}

/// `ZEND_FETCH_OBJ_R` on a cache hit: the (dereferenced) value of an
/// initialized declared property or of an existing dynamic property
/// (`ZEND_DYNAMIC_PROPERTY_OFFSET`: `zend_hash_find` in
/// `zobj->properties`), copied.
#[inline(always)]
pub(in crate::exec) fn read_hit(f: &Frame, pid: PlaceId) -> Option<Value> {
    let hit = hit_key(f, pid, PC_READ, 0)?;
    let dyn_prop = dyn_name(f, &hit);
    if hit.flags & PC_DYN != 0 && dyn_prop.is_none() {
        return None;
    }
    let slot = hit.slot;
    let idx = pid as usize;
    if let Some(od) = hit_data(f, &hit) {
        return read_in(f, idx, od, slot, dyn_prop);
    }
    if !base_is_ref(f, &hit) {
        return None;
    }
    with_hit_obj(f, &hit, |od| read_in(f, idx, od, slot, dyn_prop))
}

/// `isset()` (or, with `empty`, `empty()`) of a plain value.
#[inline(always)]
fn isset_of(v: &Value, empty: bool) -> Option<bool> {
    if empty {
        plain_truth(v).map(|t| !t)
    } else {
        Some(!v.ty_in(php_runtime::tymask::UNDEF | php_runtime::tymask::NULL))
    }
}

/// `isset()`/`empty()` of a property value, also through a reference.
#[inline(always)]
fn isset_deref(v: &Value, empty: bool) -> Option<bool> {
    match v.kind() {
        Kind::Reference(rf) => {
            let inner = rf.try_borrow()?;
            isset_of(&inner, empty)
        }
        _ => isset_of(v, empty),
    }
}

/// The array a declared property slot holds, directly or through a
/// reference (left by `&$this->a`, a by-reference argument or `foreach` by
/// reference), for reading.
#[inline(always)]
fn slot_array<R>(slot: Option<&Value>, read: impl FnOnce(&ZArray) -> Option<R>) -> Option<R> {
    match slot?.kind() {
        Kind::Array(a) => read(a),
        Kind::Reference(r) => match r.try_borrow()?.kind() {
            Kind::Array(a) => read(a),
            _ => None,
        },
        _ => None,
    }
}

/// `ZEND_FETCH_OBJ_R` + `ZEND_FETCH_DIM_R` (or the `_IS` pair) of
/// `$this->name[dim]` / `$cv->name[dim]` on a property cache hit, read in
/// frame `f` alone: the base holds the object directly (a reference base
/// takes [`Vm::prop_cache_read_elem`]), the declared slot holds an array
/// with the int or string offset `dim` peeks as. The element,
/// dereferenced and copied; `None` otherwise.
#[inline(always)]
fn read_dim_hit(f: &Frame, pid: PlaceId, dim: Operand) -> Option<Value> {
    let (od, e) = plain_hit(f, pid, allows(PC_READ))?;
    let key = super::dim_ref_in(f, dim)?;
    // SAFETY: the element is copied out (at most a count incremented);
    // nothing runs that could borrow the slots mutably meanwhile.
    let slots = unsafe { od.slots.peek() }?;
    let v = match slots.get(e.slot)?.as_opt().map(Value::kind) {
        Some(Kind::Array(a)) => elem_copy(a, key),
        Some(Kind::Reference(r)) => elem_copy_ref(r, key),
        _ => None,
    };
    debug_assert!(!od.slots.is_mut_borrowed());
    v
}

/// Writes a copy of `v` (not a reference) over `dest`, variant by variant:
/// a scalar is two stores, where moving a `Value` of unknown variant
/// through an `Option` copied it byte-wise across the stack three times.
///
/// # Safety
/// `dest` is valid for writes and holds nothing that needs dropping.
#[inline(always)]
unsafe fn write_copy(dest: *mut Value, v: &Value) {
    // SAFETY: the caller's contract.
    unsafe {
        match v.kind() {
            Kind::Undef | Kind::Null => dest.write(Value::Null),
            Kind::Bool(b) => dest.write(Value::Bool(*b)),
            Kind::Int(i) => dest.write(Value::Int(*i)),
            Kind::Float(x) => dest.write(Value::Float(*x)),
            _ => dest.write(v.clone()),
        }
    }
}

/// [`write_copy`] into a compiled variable's slot.
///
/// # Safety
/// As [`write_copy`].
#[inline(always)]
unsafe fn write_copy_some(dest: *mut Value, v: &Value) {
    // SAFETY: the caller's contract.
    unsafe {
        match v.kind() {
            Kind::Undef | Kind::Null => dest.write(Value::Null),
            Kind::Bool(b) => dest.write(Value::Bool(*b)),
            Kind::Int(i) => dest.write(Value::Int(*i)),
            Kind::Float(x) => dest.write(Value::Float(*x)),
            _ => dest.write(v.clone()),
        }
    }
}

/// Stores a copy of the fetched value `v` (not a reference; it may live in
/// an object or array reached from `f`, never in `f`'s own temporaries or
/// variables) as [`store_fetched_in`] stores a value: into the variable
/// `to` of the folded `AssignCv` (`Some(true)`) or the temporary `dst`
/// (`Some(false)`: there is no folded variable, or it holds a value to
/// release). `None`, nothing written, when the temporary holds a value to
/// release or the frame has a symbol table attached: the caller's general
/// path stores then.
///
/// # Safety
/// `tmps` points at `f`'s temporaries and `dst` is one of them.
#[inline(always)]
unsafe fn store_copy_lean(
    f: &Frame,
    tmps: *mut Value,
    dst: u32,
    to: Option<u32>,
    v: &Value,
) -> Option<bool> {
    if let Some(cv) = to {
        if f.symtab_attached() {
            // The store mirrors the variable in the symbol table.
            return None;
        }
        if let Some(cell) = f.slots.cvs().get(cv as usize) {
            // SAFETY: no reference into this variable's slot is alive:
            // `v` does not live in the frame's variables, and the
            // offset the caller looked up is no longer used.
            let slot = unsafe { cell.get_mut_unchecked() };
            if matches!(
                slot.as_opt_mut().map(Value::kind_mut),
                None | Some(
                    KindMut::Undef
                        | KindMut::Null
                        | KindMut::Bool(_)
                        | KindMut::Int(_)
                        | KindMut::Float(_)
                )
            ) {
                // SAFETY: the slot holds nothing to drop.
                unsafe { write_copy_some(slot, v) };
                return Some(true);
            }
            if matches!(
                slot.as_opt_mut().map(Value::kind_mut),
                Some(KindMut::Str(_))
            ) {
                // SAFETY: the old string is read out before the slot
                // is overwritten, and released after (no side effect).
                let old = unsafe { std::ptr::read(slot) };
                unsafe { write_copy_some(slot, v) };
                drop(old);
                return Some(true);
            }
        }
        // A variable holding a value to release: the temporary takes the
        // value and the `AssignCv` stores it (`store_fetched_in`).
    }
    // SAFETY: the caller's contract; the old value is tested first.
    unsafe {
        let out = tmps.add(dst as usize);
        if !(*out).ty_in(
            php_runtime::tymask::UNDEF
                | php_runtime::tymask::NULL
                | php_runtime::tymask::BOOL
                | php_runtime::tymask::LONG
                | php_runtime::tymask::DOUBLE,
        ) {
            return None;
        }
        write_copy(out, v);
    }
    Some(false)
}

/// [`fetch_prop_dim_in`]'s plainest hit with the store folded in: a
/// declared slot holding an array (directly or through a reference) of an object
/// the base holds directly, an element that is not a reference, and a
/// destination with nothing to release ([`store_copy_lean`]). The element
/// is copied from the array into the destination while the slots are
/// borrowed, without passing through an `Option<Value>`. `None`, nothing
/// changed, for anything else.
#[inline(always)]
pub(in crate::exec) fn fetch_prop_dim_lean(
    f: &mut Frame,
    pid: PlaceId,
    dim: Operand,
    dst: u32,
    to: Option<u32>,
) -> Option<bool> {
    if (dst as usize) >= f.slots.tmps().len() {
        return None;
    }
    let tmps = f.slots.tmps_mut().as_mut_ptr();
    let f: &Frame = f;
    let (od, e) = plain_hit(f, pid, allows(PC_READ))?;
    let key = super::dim_ref_in(f, dim)?;
    // SAFETY: the element is copied out (`store_copy_lean` clones it and
    // releases at most a string or a scalar the destination held; the
    // offset temporary it may clear holds a string): nothing runs that
    // could borrow the slots mutably while `slots` is used.
    let slots = unsafe { od.slots.peek() }?;
    // The array, directly or through a reference (left by `&$this->a`, a
    // by-reference argument or `foreach` by reference).
    let guard;
    let a = match slots.get(e.slot).and_then(Value::as_opt).map(Value::kind) {
        Some(Kind::Array(a)) => a,
        Some(Kind::Reference(r)) => {
            guard = r.try_borrow()?;
            match guard.kind() {
                Kind::Array(a) => a,
                _ => return None,
            }
        }
        _ => return None,
    };
    let el = match key {
        super::DimRef::Str(s) => a.get_sym(s),
        k @ super::DimRef::Int(_) => super::table_dim(a, k),
    }?;
    if el.ty_in(php_runtime::tymask::REFERENCE) {
        return None;
    }
    // `FREE_OP2` of a string offset in a temporary, before the store (the
    // result's temporary may be the offset's): `key` is not used again.
    if let (Operand::Tmp(t), super::DimRef::Str(_)) = (dim, key) {
        // SAFETY: `dim_ref_in` read this temporary, so `t` is in range;
        // `tmps` is the frame's temporaries, which nothing else borrows
        // from here on.
        unsafe { *tmps.add(t as usize) = Value::Null };
    }
    // SAFETY: `tmps` is `f.tmps`' buffer and `dst` was checked above.
    unsafe { store_copy_lean(f, tmps, dst, to, el) }
}

/// `$this->name` / `$cv->name` read on a property cache hit in its
/// plainest form (a declared, initialized slot holding a
/// value, not a reference, of an object the base holds directly) with the
/// store folded in ([`store_copy_lean`]): the value is copied from the
/// slot into the destination while the slots are borrowed. `None`, nothing
/// changed, for anything else.
#[inline(always)]
pub(in crate::exec) fn fetch_prop_lean(
    f: &mut Frame,
    pid: PlaceId,
    dst: u32,
    to: Option<u32>,
) -> Option<bool> {
    if (dst as usize) >= f.slots.tmps().len() {
        return None;
    }
    let tmps = f.slots.tmps_mut().as_mut_ptr();
    let f: &Frame = f;
    let (od, e) = plain_hit(f, pid, allows(PC_READ))?;
    // SAFETY: the value is copied out (`store_copy_lean` clones it and
    // releases at most a string or a scalar the variable held): nothing
    // runs that could borrow the slots mutably while `slots` is used.
    let slots = unsafe { od.slots.peek() }?;
    let r = match slots.get(e.slot)?.as_opt().map(|v| (v, v.kind())) {
        None => None,
        // `ZVAL_COPY_DEREF` of a reference the slot holds (left by
        // `&$this->p`, a by-reference argument or `foreach` by reference):
        // the referenced value, which is never a reference itself.
        Some((_, Kind::Reference(rf))) => {
            let inner = rf.try_borrow()?;
            // SAFETY: as below; the release `store_copy_lean` may do (a
            // string or a scalar) cannot reach the reference.
            unsafe { store_copy_lean(f, tmps, dst, to, &inner) }
        }
        // SAFETY: `tmps` is `f.tmps`' buffer and `dst` was checked above.
        Some((v, _)) => unsafe { store_copy_lean(f, tmps, dst, to, v) },
    };
    debug_assert!(!od.slots.is_mut_borrowed());
    r
}

/// `$this->name[dim]` / `$cv->name[dim]` read on a property cache hit in
/// frame `f` alone ([`fetch_prop_dim_lean`], else [`read_dim_hit`] or the
/// silent miss of `Is` mode): the part of
/// [`Vm::fetch_obj_prop_dim_fast`] that needs no VM, which the tape runs
/// as an instruction of its own (`tape::props::fetch_prop_dim`). Whether
/// the folded `AssignCv`'s variable took the value; `None`, with nothing
/// changed, on a miss.
#[inline(always)]
pub(in crate::exec) fn fetch_prop_dim_in(
    f: &mut Frame,
    pid: PlaceId,
    dim: Operand,
    dst: u32,
    to: Option<u32>,
    mode: FetchMode,
) -> Option<bool> {
    if mode == FetchMode::List {
        return None;
    }
    if let Some(stored) = fetch_prop_dim_lean(f, pid, dim, dst, to) {
        return Some(stored);
    }
    fetch_prop_dim_rest(f, pid, dim, dst, to, mode)
}

/// The hits of [`fetch_prop_dim_in`] its lean form leaves: a reference in
/// the slot or the element, a destination holding a value to release, a
/// symbol table attached, the silent miss of `Is` mode. Out of line.
#[inline(never)]
pub(in crate::exec) fn fetch_prop_dim_rest(
    f: &mut Frame,
    pid: PlaceId,
    dim: Operand,
    dst: u32,
    to: Option<u32>,
    mode: FetchMode,
) -> Option<bool> {
    if let Some(v) = read_dim_hit(f, pid, dim) {
        super::release_str_tmp_in(f, dim);
        return Some(store_fetched_in(f, dst, to, v));
    }
    // `$this->name['k'] ?? d` with nothing there: null, silently.
    if mode == FetchMode::Is && is_dim_miss_hit(f, pid, dim) {
        super::release_str_tmp_in(f, dim);
        return Some(store_fetched_in(f, dst, to, Value::Null));
    }
    None
}

/// The element of `a` at the int or string offset `key`, dereferenced and
/// copied (`zend_fetch_dimension_address_inner` with `BP_VAR_R`, then
/// `ZVAL_COPY_DEREF`). A string offset's probe is inlined
/// (`HashTable::sym_zstr_probe`): it is the body of the element read.
#[inline(always)]
fn elem_copy(a: &ZArray, key: super::DimRef<'_>) -> Option<Value> {
    let el = match key {
        super::DimRef::Str(s) => a.get_sym(s),
        k => super::table_dim(a, k),
    }?;
    match el.kind() {
        Kind::Reference(r) => Some(copy_value(&*r.try_borrow()?)),
        _ => Some(copy_value(el)),
    }
}

/// [`elem_copy`] of the array a slot holds through a reference (left by
/// `&$this->a`, a by-reference argument or `foreach` by reference), out of
/// line.
#[inline(never)]
fn elem_copy_ref(r: &php_runtime::PhpRef, key: super::DimRef<'_>) -> Option<Value> {
    match r.try_borrow()?.kind() {
        Kind::Array(a) => elem_copy(a, key),
        _ => None,
    }
}

/// Whether `$this->name[dim]` / `$cv->name[dim]` read in `Is` mode (the
/// operand of `??`: `ZEND_FETCH_OBJ_IS`, then `ZEND_FETCH_DIM_IS`) is
/// null without a diagnostic, on the property cache hit [`read_dim_hit`]
/// takes: the declared slot holds an array without the int or string
/// offset `dim` peeks as, or null, a bool, an int or a float (a scalar
/// container reads as null in that mode). `false` for anything else (a
/// string or an object container, a reference, an uninitialized slot, a
/// miss of the cache), which the generic walk reads. The walk ran for
/// every such miss before (`place_fetch`).
#[inline(never)]
fn is_dim_miss_hit(f: &Frame, pid: PlaceId, dim: Operand) -> bool {
    let Some(hit) = hit_key(f, pid, PC_READ, PC_DYN) else {
        std::hint::cold_path();
        return false;
    };
    let Some(key) = super::dim_ref_in(f, dim) else {
        std::hint::cold_path();
        return false;
    };
    let Some(od) = hit_data(f, &hit) else {
        std::hint::cold_path();
        return false;
    };
    let Ok(slots) = od.slots.try_borrow() else {
        std::hint::cold_path();
        return false;
    };
    let miss = match slots.get(hit.slot).and_then(Value::as_opt).map(Value::kind) {
        Some(Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Float(_)) => true,
        Some(Kind::Array(a)) => super::table_dim(a, key).is_none(),
        _ => false,
    };
    drop(slots);
    miss
}

/// `isset($this->name[dim])` / `empty(...)` (`ZEND_FETCH_OBJ_IS`, then
/// `ZEND_ISSET_ISEMPTY_DIM_OBJ`) on a property cache hit in frame `f`
/// alone, as [`read_dim_hit`]: a missing key or a null property answers
/// without conversions. `None` for the slower paths.
#[inline(always)]
fn isset_dim_hit(f: &Frame, pid: PlaceId, dim: Operand, empty: bool) -> Option<bool> {
    let (od, e) = plain_hit(f, pid, allows(PC_ISSET))?;
    let key = super::dim_ref_in(f, dim)?;
    // SAFETY: only read (`plain_truth` of the element runs no code);
    // nothing runs that could borrow the slots mutably meanwhile.
    let slots = unsafe { od.slots.peek() }?;
    let sv = slots.get(e.slot)?.as_opt()?;
    let r = match sv.kind() {
        Kind::Undef | Kind::Null => Some(empty),
        _ => slot_array(Some(sv), |a| match super::table_dim(a, key) {
            Some(el) => isset_deref(el, empty),
            None => Some(empty),
        }),
    };
    debug_assert!(!od.slots.is_mut_borrowed());
    r
}

/// `$this->name[dim] = val` / `$this->name[] = val` (`dim`
/// [`Operand::Unused`]) on a property cache hit for writing in frame `f`
/// alone (`ZEND_FETCH_OBJ_W` + `ZEND_ASSIGN_DIM` + `OP_DATA`): the base
/// holds the object directly, the declared slot holds an array (also
/// through a reference), the offset is an int or a string and the value
/// is plain, an array or an object; the store is
/// [`super::dims::assign_write_dim`]'s (separation, an existing element
/// overwritten unless it is a reference, a missing one added). The
/// offset's string temporary and the value's temporary are consumed and
/// the value written to `dst` when used. `false`, nothing changed but a
/// separation, otherwise.
#[inline(never)]
fn assign_dim_hit(
    f: &mut Frame,
    pid: PlaceId,
    dim: Operand,
    val: Operand,
    dst: Option<u32>,
) -> bool {
    use super::dims::{assign_write_sep, WriteDim};
    let Some((od, e)) = plain_hit(f, pid, allows(PC_READ | PC_WRITE)) else {
        std::hint::cold_path();
        return false;
    };
    let slot = e.slot;
    let Some(v) = super::dim_value_in(f, val) else {
        std::hint::cold_path();
        return false;
    };
    let wd = if dim == Operand::Unused {
        WriteDim::Append
    } else {
        match super::dim_ref_in(f, dim) {
            Some(super::DimRef::Int(i)) => WriteDim::Int(i),
            Some(super::DimRef::Str(s)) => WriteDim::Str(s),
            None => {
                std::hint::cold_path();
                return false;
            }
        }
    };
    let ret = dst.map(|_| copy_value(&v));
    let Ok(mut slots) = od.slots.try_borrow_mut() else {
        std::hint::cold_path();
        return false;
    };
    let ok = match slots
        .get_mut(slot)
        .and_then(Value::as_opt_mut)
        .map(Value::kind_mut)
    {
        Some(KindMut::Array(mut arr)) => assign_write_sep(&mut arr, wd, v),
        Some(KindMut::Reference(r)) => match r.try_borrow_mut() {
            Some(mut inner) => match inner.kind_mut() {
                KindMut::Array(mut arr) => assign_write_sep(&mut arr, wd, v),
                _ => false,
            },
            None => false,
        },
        _ => false,
    };
    drop(slots);
    if !ok {
        std::hint::cold_path();
        return false;
    }
    if matches!(wd, WriteDim::Str(_)) {
        super::release_str_tmp_in(f, dim);
    }
    if let Operand::Tmp(t) = val {
        if let Some(slot) = f.slots.tmps_mut().get_mut(t as usize) {
            put_tmp(slot, Value::Null);
        }
    }
    if let (Some(d), Some(r)) = (dst, ret) {
        if let Some(slot) = f.slots.tmps_mut().get_mut(d as usize) {
            put_tmp(slot, r);
        }
    }
    true
}

/// [`assign_dim_hit`] for the tape's own instruction
/// (`tape::props::assign_prop_dim`).
#[inline(always)]
pub(in crate::exec) fn assign_prop_dim_in(
    f: &mut Frame,
    pid: PlaceId,
    dim: Operand,
    val: Operand,
    dst: Option<u32>,
) -> bool {
    assign_dim_hit(f, pid, dim, val, dst)
}

/// `isset($obj->name[dim])` / `empty($obj->name[dim])` on a property cache
/// hit in frame `f` alone (`isset_dim_hit`), the answer stored in the
/// temporary `dst` and a consumed string offset released: the part of
/// [`Vm::isset_obj_prop_dim_fast`] that needs no VM, for the tape's own
/// instruction (`tape::props::isset_prop_dim`). `false`, nothing changed,
/// on a miss.
#[inline(always)]
pub(in crate::exec) fn isset_prop_dim_in(
    f: &mut Frame,
    pid: PlaceId,
    dim: Operand,
    dst: u32,
    empty: bool,
) -> bool {
    if (dst as usize) >= f.slots.tmps().len() {
        return false;
    }
    let Some(r) = isset_dim_hit(f, pid, dim, empty) else {
        return false;
    };
    super::release_str_tmp_in(f, dim);
    put_tmp(&mut f.slots.tmps_mut()[dst as usize], Value::Bool(r));
    true
}

/// `$this->name[dim]++` & co. (`ZEND_FETCH_OBJ_RW` + `ZEND_FETCH_DIM_RW`
/// + `PRE/POST_INC/DEC`) on a property cache hit for writing in frame `f`
/// alone, as [`assign_dim_hit`]: the declared slot holds an array (also
/// through a reference) whose element at the int or string offset is an
/// int that does not overflow, or a float. The array is separated when
/// shared, the element updated in place, and the expression's value
/// returned (a consumed string offset released). `None`, nothing changed,
/// otherwise (a missing key warns on the generic path).
#[inline(never)]
fn incdec_dim_hit(f: &mut Frame, pid: PlaceId, dim: Operand, kind: IncDecKind) -> Option<Value> {
    let hit = hit_key(f, pid, PC_READ | PC_WRITE, PC_DYN)?;
    let key = super::dim_ref_in(f, dim)?;
    let od = hit_data(f, &hit)?;
    let mut slots = od.slots.try_borrow_mut().ok()?;
    let step = |arr: &mut ZArray| -> Option<(Value, Value)> {
        let (old, new) = match super::table_dim(arr, key)?.kind() {
            Kind::Int(i) => {
                let i = *i;
                let n = if kind.is_inc() {
                    i.checked_add(1)?
                } else {
                    i.checked_sub(1)?
                };
                (Value::Int(i), Value::Int(n))
            }
            Kind::Float(x) => {
                let x = *x;
                let n = if kind.is_inc() { x + 1.0 } else { x - 1.0 };
                (Value::Float(x), Value::Float(n))
            }
            _ => {
                std::hint::cold_path();
                return None;
            }
        };
        let el = super::table_dim_mut(arr.make_mut(), key)?;
        // A number replaces a number: no drop glue to run.
        std::mem::forget(el.replace(copy_value(&new)));
        Some((old, new))
    };
    let r = match (slots.get_mut(hit.slot)?).as_opt_mut().map(Value::kind_mut) {
        Some(KindMut::Array(mut arr)) => step(&mut arr),
        Some(KindMut::Reference(r)) => match r.try_borrow_mut()?.kind_mut() {
            KindMut::Array(mut arr) => step(&mut arr),
            _ => None,
        },
        _ => None,
    };
    drop(slots);
    let (old, new) = r?;
    super::release_str_tmp_in(f, dim);
    Some(if kind.is_post() { old } else { new })
}

/// `isset()`/`empty()` of the property `hit` describes in `od` when it is
/// an initialized declared slot or the existing dynamic property
/// `dyn_prop`.
#[inline(always)]
fn isset_in(
    f: &Frame,
    idx: usize,
    od: &ObjectData,
    slot: usize,
    dyn_prop: Option<&ZStr>,
    empty: bool,
    no_magic: bool,
) -> Option<bool> {
    if let Some(name) = dyn_prop {
        // SAFETY: the table is only read (no value released, nothing run)
        // while it is used.
        let table = unsafe { od.dynamic.try_borrow_unguarded() }.ok()?;
        match table
            .as_deref()
            .and_then(|t| dyn_find(f, idx, od, slot, t, name))
        {
            Some(v) => isset_deref(v, empty),
            // A magic-free dynamic name that is absent: simply not set
            // (`zend_std_has_property` returning without a handler).
            None if no_magic => Some(empty),
            None => None,
        }
    } else {
        // SAFETY: as for the table, for the slots.
        let slots = unsafe { od.slots.peek() }?;
        match (slots.get(slot)?).as_opt() {
            Some(v) => isset_deref(v, empty),
            None => None,
        }
    }
}

/// `ZEND_ISSET_ISEMPTY_PROP_OBJ` on a cache hit: an initialized declared
/// property or an existing dynamic property (`zend_std_has_property`
/// returns without `__isset()`).
#[inline(always)]
fn isset_hit(f: &Frame, pid: PlaceId, empty: bool) -> Option<bool> {
    let hit = hit_key(f, pid, PC_ISSET, 0)?;
    let dyn_prop = dyn_name(f, &hit);
    if hit.flags & PC_DYN != 0 && dyn_prop.is_none() {
        // A magic-free dynamic name that is absent: not set (and empty).
        if hit.flags & PC_NO_MAGIC_ISSET != 0 {
            return Some(!empty);
        }
        return None;
    }
    let slot = hit.slot;
    let idx = pid as usize;
    let no_magic = hit.flags & PC_NO_MAGIC_ISSET != 0;
    if let Some(od) = hit_data(f, &hit) {
        return isset_in(f, idx, od, slot, dyn_prop, empty, no_magic);
    }
    if !base_is_ref(f, &hit) {
        return None;
    }
    with_hit_obj(f, &hit, |od| {
        isset_in(f, idx, od, slot, dyn_prop, empty, no_magic)
    })
}

/// Whether `v` is a reference something else holds too. A reference with
/// one holder (what `&$this->p`, a by-reference argument or `foreach` by
/// reference leave in a property slot once they are done) behaves as its
/// value: `ZEND_ASSIGN_OBJ` assigns through it, which nothing can tell
/// from replacing it with the new value, and the slot is plain again for
/// the reads and writes after. PHP-Parser's `$self->semValue` was such a
/// slot, and every write of it took the generic path.
#[inline(always)]
fn shared_ref(v: &Value) -> bool {
    matches!(v.kind(), Kind::Reference(r) if r.refcount() > 1)
}

/// Stores `new_val` into the property `hit` describes in `od` (the
/// dynamic property `dyn_key` when set): replaces the value (not a
/// reference) of an initialized declared slot or of an existing dynamic
/// property, or fills an undefined declared slot that `__set()` cannot
/// claim. Returns the replaced value (`Some(None)` for a filled slot), or
/// `None`, having changed nothing.
#[inline(always)]
fn store_in(
    od: &ObjectData,
    hit: &Hit,
    dyn_key: Option<ZStr>,
    new_val: Value,
) -> Option<Option<Value>> {
    // The name is hashed only to add a new property (the lookups below
    // find an existing one by its name); an `ArrayKey` carries its hash.
    if let Some(key) = dyn_key {
        // A dynamic property that may be created without any diagnostic
        // and without `__set()` (`PC_NO_MAGIC_SET`): `zend_std_write_
        // property`'s `zend_update_dynamic_property` with a silent
        // `zend_check_dynamic_properties`.
        if hit.flags & PC_NO_MAGIC_SET != 0 {
            let mut table = od.dynamic.try_borrow_mut().ok()?;
            let t = table.get_or_insert_with(Box::default);
            match t.get_str_mut(&key) {
                Some(cur) if !cur.ty_in(php_runtime::tymask::REFERENCE) => {
                    return Some(Some(cur.replace(new_val)));
                }
                Some(_) => {
                    std::hint::cold_path();
                    return None;
                }
                None => {
                    t.insert(ArrayKey::Str(key), new_val);
                    return Some(None);
                }
            }
        }
        let mut table = od.dynamic.try_borrow_mut().ok()?;
        let cur = table.as_deref_mut()?.get_str_mut(&key)?;
        if cur.ty_in(php_runtime::tymask::REFERENCE) {
            std::hint::cold_path();
            return None;
        }
        return Some(Some(cur.replace(new_val)));
    }
    let slot = hit.slot;
    let mut slots = od.slots.try_borrow_mut().ok()?;
    let cell = slots.get_mut(slot)?;
    // An init-only entry (a readonly property: `PC_INIT` without
    // `PC_WRITE`) takes only the uninitialized slot, and not while the
    // object is being cloned (its reinitialization is the generic op's).
    if hit.flags & PC_WRITE == 0
        && (cell.is_def() || od.flags.get() & crate::object::oflags::CLONING != 0)
    {
        std::hint::cold_path();
        return None;
    }
    match cell.as_opt_mut() {
        Some(cur) if shared_ref(cur) => None,
        Some(cur) => Some(Some(std::mem::replace(cur, new_val))),
        None => {
            // `write_std_property` stores into an undefined declared
            // slot without `__set()` when the class has none, or when
            // the typed slot is uninitialized rather than unset.
            if hit.flags & PC_NO_SET != 0 || (hit.accept != u32::MAX && !od.slot_unset(slot)) {
                *cell = new_val;
                od.set_slot_unset(slot, false);
                Some(None)
            } else {
                None
            }
        }
    }
}

/// `ZEND_ASSIGN_OBJ` with a plain `OP_DATA` on a cache hit, under one look
/// at frame `f`: the value (not a reference, of a type the property takes
/// as-is) replaces the slot's value (not a reference), or fills an
/// undefined slot that `__set()` cannot claim, or replaces the value (not
/// a reference) of an existing dynamic property (creating one may warn);
/// a consumed temporary operand is released and the result written to
/// `dst` when used. Returns `false`, having changed nothing, otherwise.
#[inline(always)]
fn assign_hit(f: &mut Frame, pid: PlaceId, val: Operand, dst: Option<u32>) -> bool {
    // A write, or a readonly property's initialization (`PC_INIT` alone:
    // `store_in` takes only its uninitialized slot).
    let Some(hit) = write_hit_key(f, pid) else {
        std::hint::cold_path();
        return false;
    };
    let dyn_key = match dyn_name(f, &hit) {
        Some(name) => Some(name.clone()),
        None if hit.flags & PC_DYN != 0 => {
            std::hint::cold_path();
            return false;
        }
        None => None,
    };
    let src = match val {
        Operand::Tmp(t) | Operand::TmpKeep(t) => f.slots.tmps().get(t as usize),
        Operand::Cv(cv) => f.slots.cvs().get(cv as usize).and_then(CvSlot::get),
        Operand::Lit(lit) => f.code().literals.get(lit as usize),
        Operand::Unused => None,
    };
    let Some(src) = src else {
        std::hint::cold_path();
        return false;
    };
    if src.ty_in(php_runtime::tymask::REFERENCE)
        || !(hit_accepts(&hit, src)
            || crate::place::propcache::learn_accepted_class(
                f.code(),
                pid as usize,
                hit.class,
                src,
            ))
    {
        std::hint::cold_path();
        return false;
    }
    let new_val = copy_value(src);
    let result = dst.map(|_| copy_value(&new_val));
    let old = if let Some(od) = hit_data(f, &hit) {
        store_in(od, &hit, dyn_key, new_val)
    } else if base_is_ref(f, &hit) {
        with_hit_obj(f, &hit, |od| store_in(od, &hit, dyn_key, new_val))
    } else {
        None
    };
    let Some(old) = old else {
        std::hint::cold_path();
        return false;
    };
    // The old value is released once nothing is borrowed (a scalar is
    // forgotten; an array, object or reference that stays referenced
    // becomes a possible root: `zval_ptr_dtor` of the old value).
    release_slot_value(old);
    if let Operand::Tmp(t) = val {
        if let Some(slot) = f.slots.tmps_mut().get_mut(t as usize) {
            put_tmp(slot, Value::Null);
        }
    }
    if let (Some(d), Some(r)) = (dst, result) {
        if let Some(slot) = f.slots.tmps_mut().get_mut(d as usize) {
            put_tmp(slot, r);
        }
    }
    true
}

/// `ZEND_ASSIGN_OBJ_OP` of a number on the initialized declared slot
/// `slot` of `od` holding a number: `+`, `-`, `*` (an int result that
/// overflows becomes a float only where the property's type, `accept`,
/// allows one) and the bitwise ops of two ints. Returns the new value, or
/// `None`, having changed nothing.
#[inline(always)]
#[allow(clippy::too_many_lines, clippy::cast_precision_loss)] // PHP's int-to-float overflow
fn assign_op_in(
    od: &ObjectData,
    slot: usize,
    accept: u32,
    op: BinaryOp,
    rhs: Num,
) -> Option<Value> {
    if let Ok(mut slots) = od.slots.try_borrow_mut() {
        if let Some(cell) = slots.get_mut(slot).and_then(Value::as_opt_mut) {
            match cell.kind() {
                Kind::Int(n) => match rhs {
                    Num::Int(y) => match op {
                        BinaryOp::Add => {
                            if let Some(res) = n.checked_add(y) {
                                cell.set(Value::Int(res));
                                return Some(Value::Int(res));
                            } else {
                                let res = *n as f64 + y as f64;
                                if accept == u32::MAX || (accept & crate::types::mask::DOUBLE != 0)
                                {
                                    cell.set(Value::Float(res));
                                    return Some(Value::Float(res));
                                }
                            }
                        }
                        BinaryOp::Sub => {
                            if let Some(res) = n.checked_sub(y) {
                                cell.set(Value::Int(res));
                                return Some(Value::Int(res));
                            } else {
                                let res = *n as f64 - y as f64;
                                if accept == u32::MAX || (accept & crate::types::mask::DOUBLE != 0)
                                {
                                    cell.set(Value::Float(res));
                                    return Some(Value::Float(res));
                                }
                            }
                        }
                        BinaryOp::Mul => {
                            if let Some(res) = n.checked_mul(y) {
                                cell.set(Value::Int(res));
                                return Some(Value::Int(res));
                            } else {
                                let res = *n as f64 * y as f64;
                                if accept == u32::MAX || (accept & crate::types::mask::DOUBLE != 0)
                                {
                                    cell.set(Value::Float(res));
                                    return Some(Value::Float(res));
                                }
                            }
                        }
                        BinaryOp::BitAnd => {
                            let r = *n & y;
                            cell.set(Value::Int(r));
                            return Some(Value::Int(r));
                        }
                        BinaryOp::BitOr => {
                            let r = *n | y;
                            cell.set(Value::Int(r));
                            return Some(Value::Int(r));
                        }
                        BinaryOp::BitXor => {
                            let r = *n ^ y;
                            cell.set(Value::Int(r));
                            return Some(Value::Int(r));
                        }
                        _ => {}
                    },
                    Num::Float(y) => {
                        let res = match op {
                            BinaryOp::Add => *n as f64 + y,
                            BinaryOp::Sub => *n as f64 - y,
                            BinaryOp::Mul => *n as f64 * y,
                            _ => {
                                std::hint::cold_path();
                                return None;
                            }
                        };
                        if accept == u32::MAX || (accept & crate::types::mask::DOUBLE != 0) {
                            cell.set(Value::Float(res));
                            return Some(Value::Float(res));
                        }
                    }
                },
                Kind::Float(f) => {
                    let y = match rhs {
                        Num::Int(i) => i as f64,
                        Num::Float(fl) => fl,
                    };
                    match op {
                        BinaryOp::Add => {
                            let r = *f + y;
                            cell.set(Value::Float(r));
                            return Some(Value::Float(r));
                        }
                        BinaryOp::Sub => {
                            let r = *f - y;
                            cell.set(Value::Float(r));
                            return Some(Value::Float(r));
                        }
                        BinaryOp::Mul => {
                            let r = *f * y;
                            cell.set(Value::Float(r));
                            return Some(Value::Float(r));
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// [`assign_op_in`] on a cache hit of place `pid` in frame `f`: the new
/// value; a consumed temporary operand (a number) is left as it is.
#[inline(always)]
fn assign_op_hit(f: &Frame, pid: PlaceId, op: BinaryOp, val: Operand) -> Option<Value> {
    let hit = hit_key(f, pid, PC_READ | PC_WRITE, PC_DYN)?;
    let rhs = Vm::peek_num(f, val)?;
    if let Some(od) = hit_data(f, &hit) {
        return assign_op_in(od, hit.slot, hit.accept, op, rhs);
    }
    if !base_is_ref(f, &hit) {
        return None;
    }
    with_hit_obj(f, &hit, |od| {
        assign_op_in(od, hit.slot, hit.accept, op, rhs)
    })
}

/// `ZEND_PRE_INC_OBJ` & co. on a number in the initialized declared slot
/// `slot` of `od` (an int that would overflow takes the generic path): the
/// op's result.
#[inline(always)]
fn incdec_in(od: &ObjectData, slot: usize, kind: IncDecKind) -> Option<Value> {
    let mut slots = od.slots.try_borrow_mut().ok()?;
    let Some(cell) = slots.get_mut(slot).and_then(Value::as_opt_mut) else {
        std::hint::cold_path();
        return None;
    };
    let out = match cell.kind_mut() {
        KindMut::Int(n) => {
            let old = *n;
            let new = if kind.is_inc() {
                old.checked_add(1)
            } else {
                old.checked_sub(1)
            };
            new.map(|new_n| {
                *n = new_n;
                Value::Int(if kind.is_post() { old } else { new_n })
            })
        }
        KindMut::Float(x) => {
            let old = *x;
            let new_x = if kind.is_inc() { old + 1.0 } else { old - 1.0 };
            *x = new_x;
            Some(Value::Float(if kind.is_post() { old } else { new_x }))
        }
        _ => None,
    };
    out
}

/// [`incdec_in`] on a cache hit of place `pid` in frame `f`: the entry
/// and the object as the plain hits take them ([`plain_hit`]); a base
/// holding the object through a reference out of line
/// ([`incdec_ref_base`]).
#[inline(always)]
fn incdec_hit(f: &Frame, pid: PlaceId, kind: IncDecKind) -> Option<Value> {
    if let Some((od, e)) = plain_hit(f, pid, allows(PC_READ | PC_WRITE)) {
        return incdec_in(od, e.slot, kind);
    }
    incdec_ref_base(f, pid, kind)
}

/// [`incdec_hit`] when the base is a compiled variable holding the object
/// through a reference (`$o = &$x; $o->p++`).
#[inline(never)]
fn incdec_ref_base(f: &Frame, pid: PlaceId, kind: IncDecKind) -> Option<Value> {
    let hit = hit_key(f, pid, PC_READ | PC_WRITE, PC_DYN)?;
    if !base_is_ref(f, &hit) {
        return None;
    }
    with_hit_obj(f, &hit, |od| incdec_in(od, hit.slot, kind))
}

/// `ZEND_ASSIGN_OBJ_OP` of `.=` (`$this->p .= 'x'`, `$cv->p .= $s`) on a
/// property cache hit of place `pid` in frame `f`: a declared property
/// holding a string, whose type (`accept`) takes a string, extended in
/// place by a string or an int (`concat_function`: the string moved out of
/// its slot, so that one nothing else holds grows without a copy), the
/// value operand consumed (`FREE_OP_DATA`) and the result into `dst`.
/// `false`, having changed nothing, for anything else (another value in
/// the property or the operand, a reference, a typed property that does
/// not take a string, a miss): the generic op, which also fills the cache.
#[inline(never)]
pub(in crate::exec) fn concat_prop_in(
    f: &mut Frame,
    pid: PlaceId,
    val: Operand,
    dst: Option<u32>,
) -> bool {
    let Some(hit) = hit_key(f, pid, PC_READ | PC_WRITE, PC_DYN) else {
        return false;
    };
    if hit.accept != u32::MAX && hit.accept & crate::types::mask::STRING == 0 {
        return false;
    }
    let res = {
        let rhs = match val {
            Operand::Lit(l) => f.code().literals.get(l as usize),
            Operand::Tmp(t) => f.slots.tmps().get(t as usize),
            Operand::Cv(cv) => f.slots.cvs().get(cv as usize).and_then(CvSlot::get),
            _ => None,
        };
        let rhs = match rhs.map(|v| (v, v.kind())) {
            Some((v, Kind::Str(_) | Kind::Int(_))) => v,
            _ => return false,
        };
        let apply = |od: &ObjectData| concat_slot_in(od, hit.slot, rhs, dst.is_some());
        if let Some(od) = hit_data(f, &hit) {
            apply(od)
        } else if base_is_ref(f, &hit) {
            with_hit_obj(f, &hit, apply)
        } else {
            None
        }
    };
    let Some(res) = res else {
        return false;
    };
    if let Operand::Tmp(t) = val {
        if let Some(slot) = f.slots.tmps_mut().get_mut(t as usize) {
            put_tmp(slot, Value::Null);
        }
    }
    if let Some(v) = res {
        put_dst(f, dst, v);
    }
    true
}

/// [`concat_prop_in`]'s `.=` of `rhs` (a string or an int) onto the string
/// in the initialized declared slot `slot` of `od`: `Some` once done, with
/// the new value when `want` (the op's result is used); `None`, nothing
/// changed, when the slot holds anything else.
#[inline(always)]
fn concat_slot_in(od: &ObjectData, slot: usize, rhs: &Value, want: bool) -> Option<Option<Value>> {
    let mut slots = od.slots.try_borrow_mut().ok()?;
    let Some(cell) = slots.get_mut(slot).and_then(Value::as_opt_mut) else {
        return None;
    };
    let s = match cell.kind_mut() {
        KindMut::Str(mut s) => std::mem::take(&mut *s),
        _ => return None,
    };
    let new = match rhs.kind() {
        Kind::Str(t) if s.is_empty() => t.clone(),
        Kind::Str(t) => s.concat_owned_str_spare(t),
        Kind::Int(n) => s.concat_owned_long_spare(*n),
        // Unreachable (the caller checked): the string goes back.
        _ => s,
    };
    let out = want.then(|| Value::Str(new.clone()));
    cell.set(Value::Str(new));
    Some(out)
}

/// The entry of `e`'s chain for the object the place's base holds in
/// frame `f`: `e` itself, or the alternate for the object's class when `e`
/// is for another (a site seeing objects of several classes in turn: a
/// base class's method for its subclasses). Testing it here,
/// before the miss, keeps such a site off the refill path, where the two
/// entries swapped on every access. Only a first entry that does not match
/// pays the object's lookup.
#[inline(always)]
#[allow(clippy::inline_always)] // part of every plain property hit
fn entry_for_base<'c>(
    f: &Frame,
    e: &'c crate::opcode::PropCacheEntry,
) -> &'c crate::opcode::PropCacheEntry {
    let Some(alt) = e.alt.as_deref() else {
        return e;
    };
    let obj = if e.base == PROP_CACHE_THIS {
        f.this()
    } else {
        match f
            .slots
            .cvs()
            .get(e.base as usize)
            .and_then(crate::vm::CvSlot::get)
            .map(Value::kind)
        {
            Some(Kind::Object(o)) => Some(o),
            _ => None,
        }
    };
    let Some(o) = obj else {
        return e;
    };
    let cls = Rc::as_ptr(&object::data(o).class) as usize;
    if cls == e.class_addr {
        return e;
    }
    // The alternates (at most three: `place::propcache::MAX_ALTS`).
    let mut node = Some(alt);
    while let Some(a) = node {
        if cls == a.class_addr && a.base == e.base {
            return a;
        }
        node = a.alt.as_deref();
    }
    e
}

/// The fields of a property cache entry a plain hit uses, copied out of
/// the cache (no borrow of it is held while the property is accessed).
#[derive(Clone, Copy)]
struct PlainEntry {
    /// The declared property's slot (`prop_info->offset`).
    slot: usize,
    /// [`crate::opcode::PropCacheEntry::accept`].
    accept: u32,
    /// The entry's `PC_*` bits.
    flags: u16,
    /// [`crate::opcode::PropCacheEntry::ok_class_addr`].
    ok_class: usize,
}

/// The object a place's base holds directly in frame `f`: `$this`
/// ([`PROP_CACHE_THIS`]) or a compiled variable holding the object itself
/// (`Z_OBJ_P(container)` of `IS_UNUSED` / an `IS_CV` holding an object).
#[inline(always)]
fn base_obj(f: &Frame, base: u32) -> Option<&Obj> {
    if base == PROP_CACHE_THIS {
        f.this()
    } else {
        match f.slots.cvs().get(base as usize)?.get()?.kind() {
            Kind::Object(o) => Some(o),
            _ => None,
        }
    }
}

/// The alternate of entry `e` (a polymorphic site,
/// `place::propcache::store_entry`) filled for the class at address `cls`
/// with the same base, if any.
#[inline(always)]
fn alt_entry(
    e: &crate::opcode::PropCacheEntry,
    cls: usize,
) -> Option<&crate::opcode::PropCacheEntry> {
    let mut node = e.alt.as_deref();
    while let Some(a) = node {
        if a.class_addr == cls && a.base == e.base {
            return Some(a);
        }
        node = a.alt.as_deref();
    }
    None
}

/// The cache hit of the plain property paths, for place `pid` in frame
/// `f`: the object the place's base holds directly (not through a
/// reference), not lazy, and the entry (or its alternate,
/// `CACHE_POLYMORPHIC_PTR`) filled for that object's class in `f`'s class
/// scope whose `PC_*` bits pass `ok`. The object's class is compared once,
/// with the entry's (`EXPECTED(zobj->ce == CACHED_PTR(cache_slot))`); an
/// unfilled entry's class address (0) matches no object. The object is
/// fetched before the entry is chosen, so that a polymorphic site reads
/// it once.
#[inline(always)]
fn plain_hit(
    f: &Frame,
    pid: PlaceId,
    ok: impl FnOnce(u16) -> bool,
) -> Option<(&ObjectData, PlainEntry)> {
    if f.kind() == FrameKind::Builtin {
        std::hint::cold_path();
        return None;
    }
    // SAFETY: the shared reference lives for the copies below only; no
    // exclusive borrow of the cache (a refill) can start meanwhile, since
    // nothing runs here but reads.
    let cache = unsafe { f.code().prop_cache.try_borrow_unguarded() }.ok()?;
    let mut e = cache.get(pid as usize)?;
    let od = object::data(base_obj(f, e.base)?);
    let cls = Rc::as_ptr(&od.class) as usize;
    if cls != e.class_addr {
        e = alt_entry(e, cls)?;
    }
    // (`not_lazy`: the object's flag, not a borrow of the lazy state.)
    if !ok(e.flags) || e.scope_addr != scope_addr(f) || !od.not_lazy() {
        std::hint::cold_path();
        return None;
    }
    Some((
        od,
        PlainEntry {
            slot: e.slot as usize,
            accept: e.accept,
            flags: e.flags,
            ok_class: e.ok_class_addr,
        },
    ))
}

/// [`plain_hit`]'s test of a read: a declared property ([`PC_DYN`] clear)
/// whose entry allows every access in `want`.
#[inline(always)]
fn allows(want: u16) -> impl FnOnce(u16) -> bool {
    move |flags| flags & (want | PC_DYN) == want
}

/// [`plain_hit`]'s test of a write: a declared property whose entry allows
/// a plain write ([`PC_WRITE`]) or the initialization of an uninitialized
/// slot ([`PC_INIT`]).
#[inline(always)]
fn allows_write(flags: u16) -> bool {
    flags & (PC_WRITE | PC_INIT) != 0 && flags & PC_DYN == 0
}

/// `ZEND_ASSIGN_OBJ` with a plain `OP_DATA` on a cache hit in its
/// plainest form: the value (not a reference, of a type the property
/// takes as-is) replaces the value (not a reference) of an initialized
/// declared slot of an object the base holds directly; the old value is
/// released once the slots are no longer borrowed (a scalar is
/// forgotten), a consumed temporary released and the result written to
/// `dst` when used. `false`, having changed nothing, for anything else,
/// which [`assign_hit`] then tries.
#[inline(always)]
fn assign_plain(f: &mut Frame, pid: PlaceId, val: Operand, dst: Option<u32>) -> bool {
    // The temporaries, for the move out of a consumed one below.
    let tmps_len = f.slots.tmps().len();
    let tmps = f.slots.tmps_mut().as_mut_ptr();
    let src = match val {
        Operand::Tmp(t) | Operand::TmpKeep(t) if (t as usize) < tmps_len => {
            // SAFETY: `t` is in bounds; the reference is read before the
            // move below and not after it.
            Some(unsafe { &*tmps.add(t as usize) })
        }
        Operand::Cv(cv) => f.slots.cvs().get(cv as usize).and_then(CvSlot::get),
        Operand::Lit(lit) => f.code().literals.get(lit as usize),
        // (Out of range, or no operand.)
        Operand::Tmp(_) | Operand::TmpKeep(_) | Operand::Unused => None,
    };
    let Some(src) = src else {
        std::hint::cold_path();
        return false;
    };
    let Some((od, e)) = plain_hit(f, pid, allows_write) else {
        std::hint::cold_path();
        return false;
    };
    // `hit_accepts`: the builtin types the property takes as-is, or an
    // object of exactly the class last accepted for a class-typed property
    // (constructor promotion of `Foo $foo`); anything else (a subclass not
    // yet seen, a union, a coercion) is the general hit's.
    let accepted = accepts(e.accept, src)
        || matches!(src.kind(), Kind::Object(o)
            if e.ok_class != 0 && Rc::as_ptr(object::class_of(o)) as usize == e.ok_class);
    if src.ty_in(php_runtime::tymask::REFERENCE) || !accepted {
        std::hint::cold_path();
        return false;
    }
    let (slot, flags) = (e.slot, e.flags);
    // `OBJ_PROP(zobj, prop_offset)`: the slot, with no borrow flag written.
    // SAFETY: until the slice's last use below, only values are cloned
    // (counts incremented), moved and forgotten; the old value is
    // released after it, and nothing else reads or writes the slots.
    let Some(slots) = (unsafe { od.slots.peek_mut() }) else {
        std::hint::cold_path();
        return false;
    };
    let Some(cell) = slots.get_mut(slot) else {
        std::hint::cold_path();
        return false;
    };
    // A consumed temporary (`Operand::Tmp`, released right after the store)
    // holding a counted value moves into a slot whose old value owns
    // nothing: no handle taken and released, and nothing runs in between
    // either way (no old value to release).
    let take_tmp = |cur_owns_nothing: bool| -> Option<Value> {
        match val {
            Operand::Tmp(t)
                if cur_owns_nothing
                    && src.ty_in(
                        php_runtime::tymask::STRING
                            | php_runtime::tymask::ARRAY
                            | php_runtime::tymask::OBJECT,
                    ) =>
            {
                // SAFETY: `t` was bounds-checked above and `src`, the only
                // reference into it, is not used after this; the slot
                // gets `Null`, what the release below would leave in it.
                Some(unsafe { std::ptr::replace(tmps.add(t as usize), Value::Null) })
            }
            _ => None,
        }
    };
    // The result for `dst` (`Null` when there is none), set beside the
    // store: no `Option` of the old value or of the result is moved
    // through the stack (each was copied byte-wise, 30 instructions a
    // write); an old value that owns nothing is overwritten, one that owns
    // something released in its own arm.
    let mut result = Value::Null;
    match cell.as_opt_mut() {
        // An initialized slot holding a scalar or null, which owns nothing:
        // a plain write, with nothing to release.
        Some(cur)
            if flags & PC_WRITE != 0
                && cur.ty_in(
                    php_runtime::tymask::NULL
                        | php_runtime::tymask::BOOL
                        | php_runtime::tymask::LONG
                        | php_runtime::tymask::DOUBLE,
                ) =>
        {
            let new_val = match take_tmp(true) {
                Some(v) => v,
                None => copy_value(src),
            };
            if dst.is_some() {
                result = copy_value(&new_val);
            }
            // SAFETY: `cur` is a valid, initialized value that owns
            // nothing: overwriting it without a drop leaks nothing.
            unsafe { std::ptr::write(cur, new_val) };
        }
        // An initialized slot holding a counted value: a plain write and
        // the old value's release once the slots are no longer used (a
        // destructor may touch the object); one that stays referenced
        // becomes a possible root (`zval_ptr_dtor` of the old value:
        // `$this->child = null` of a child in a cycle of its own was never
        // collected).
        // (A reference nothing else holds is a plain value again: it is
        // replaced with the value itself, see `shared_ref`.)
        Some(cur) if flags & PC_WRITE != 0 && !shared_ref(cur) => {
            let new_val = copy_value(src);
            if dst.is_some() {
                result = copy_value(&new_val);
            }
            let old = std::mem::replace(cur, new_val);
            release_slot_value(Some(old));
        }
        // An uninitialized one: its initialization (`PC_INIT`: no magic
        // applies, and a readonly property is written from its class). A
        // readonly property (`PC_INIT` without `PC_WRITE`) of an object
        // being cloned is the generic op's: `__clone()` and clone-with
        // reinitialize such a property once, which its markers count.
        None if flags & PC_INIT != 0
            && (flags & PC_WRITE != 0 || od.flags.get() & crate::object::oflags::CLONING == 0) =>
        {
            let new_val = match take_tmp(true) {
                Some(v) => v,
                None => copy_value(src),
            };
            if dst.is_some() {
                result = copy_value(&new_val);
            }
            *cell = new_val;
            // (As `store_in`: the slot is no longer one `unset()` left.)
            od.set_slot_unset(slot, false);
        }
        _ => {
            std::hint::cold_path();
            return false;
        }
    }
    if let Operand::Tmp(t) = val {
        if let Some(slot) = f.slots.tmps_mut().get_mut(t as usize) {
            put_tmp(slot, Value::Null);
        }
    }
    match dst {
        Some(d) => {
            if let Some(slot) = f.slots.tmps_mut().get_mut(d as usize) {
                put_tmp(slot, result);
            }
        }
        // `result` is `Null`: nothing to drop.
        None => std::mem::forget(result),
    }
    true
}

/// [`assign_hit`] out of line: the cases [`assign_plain`] declines (a
/// dynamic property, an undefined slot, a class-typed property, a
/// reference base).
#[inline(never)]
#[cold]
fn assign_hit_slow(f: &mut Frame, pid: PlaceId, val: Operand, dst: Option<u32>) -> bool {
    assign_hit(f, pid, val, dst)
}

/// [`incdec_hit`] and the result into `dst`: [`prop_op_in`]'s
/// `IncDecObjProp` arm.
#[inline(always)]
fn incdec_op(f: &mut Frame, pid: PlaceId, kind: IncDecKind, dst: Option<u32>) -> bool {
    let Some(res) = incdec_hit(f, pid, kind) else {
        return false;
    };
    put_dst(f, dst, res);
    true
}

/// The single-op entry points of the tape's property handlers
/// (`exec/tape/props.rs`). Methods, so that the tape reaches them without
/// a re-export: each is the arm [`prop_op_in`] runs for its op, with the
/// plainest hit tried first inline and the rest of the hit out of line.
impl Frame {
    /// `$o->p = v` on a cache hit ([`assign_plain`], else [`assign_hit`]),
    /// exactly as [`prop_op_in`]'s `AssignObjProp` arm.
    #[inline(always)]
    pub(in crate::exec) fn prop_assign_hit(
        &mut self,
        pid: PlaceId,
        val: Operand,
        dst: Option<u32>,
    ) -> bool {
        assign_plain(self, pid, val, dst) || assign_hit_slow(self, pid, val, dst)
    }

    /// `$o->p++` & co. on a cache hit, exactly as [`prop_op_in`]'s
    /// `IncDecObjProp` arm.
    #[inline(always)]
    pub(in crate::exec) fn prop_incdec_hit(
        &mut self,
        pid: PlaceId,
        kind: IncDecKind,
        dst: Option<u32>,
    ) -> bool {
        incdec_op(self, pid, kind, dst)
    }
}

/// The frame-local fast paths of the property ops (`exec/hot.rs`, which
/// runs them in its own loop like the other run-time cache hits): `$o->p`
/// read, `=`, `op=` of a number, `++`/`--` and `isset()`/`empty()` on a
/// property cache hit, exactly as the [`Vm`] fast paths below do on a hit.
/// Returns `false`, having changed nothing, when the hit path does not
/// apply (the op then runs as its generic op, whose fast path also fills
/// the cache); `ip` is advanced past a folded `AssignCv`.
#[inline(always)]
pub(in crate::exec) fn prop_op_in(f: &mut Frame, op: &Op, ip: &mut usize) -> bool {
    match *op {
        Op::FetchObjProp {
            place,
            dst,
            to,
            mode,
        } => {
            if mode == FetchMode::List {
                return false;
            }
            let Some(v) = read_hit(f, place) else {
                return false;
            };
            if store_fetched_in(f, dst, to, v) {
                *ip += 1;
            }
            true
        }
        Op::AssignObjProp { place, val, dst } => assign_hit(f, place, val, dst),
        Op::AssignOpObjProp {
            place,
            op: kind,
            val,
            dst,
        } => {
            let Some(res) = assign_op_hit(f, place, kind, val) else {
                return false;
            };
            if let Operand::Tmp(t) = val {
                if let Some(slot) = f.slots.tmps_mut().get_mut(t as usize) {
                    put_tmp(slot, Value::Null);
                }
            }
            put_dst(f, dst, res);
            true
        }
        Op::IncDecObjProp { place, kind, dst } => {
            let Some(res) = incdec_hit(f, place, kind) else {
                return false;
            };
            put_dst(f, dst, res);
            true
        }
        Op::IssetObjProp { place, dst, empty } => {
            let Some(r) = isset_hit(f, place, empty) else {
                return false;
            };
            match f.slots.tmps_mut().get_mut(dst as usize) {
                Some(slot) => {
                    put_tmp(slot, Value::Bool(r));
                    true
                }
                None => false,
            }
        }
        Op::New {
            class: ClassSpec::Named(lit),
            dst,
            skip,
        } => {
            if dst as usize >= f.slots.tmps().len() {
                return false;
            }
            let Some(cls) = cached_class(f, lit) else {
                return false;
            };
            let o = if cls.magic.construct.is_none() {
                // `new C` without arguments of a class without a
                // constructor (`skip` jumps over the `DoCall`). With
                // arguments, the generic op starts the placeholder call
                // that evaluates them.
                if skip == 0 {
                    return false;
                }
                let Some(o) = crate::props::new_plain(&cls) else {
                    return false;
                };
                *ip = skip as usize;
                o
            } else {
                // `new C(...)` of a class with a constructor: the object
                // and the constructor call on it (`DoCall` runs it).
                let Some(o) = crate::props::new_with_ctor(cls, f.calls_mut()) else {
                    return false;
                };
                o
            };
            if let Some(slot) = f.slots.tmps_mut().get_mut(dst as usize) {
                put_tmp(slot, Value::Object(o));
            }
            true
        }
        _ => false,
    }
}

/// The class named by literal `lit` when it is in frame `f`'s run-time
/// cache (`CACHED_PTR`, filled by the generic op's
/// `Vm::resolve_class_spec`, which returns the cached class without
/// further effects).
#[inline(always)]
fn cached_class(f: &Frame, lit: u32) -> Option<Rc<crate::class::Class>> {
    f.code()
        .class_cache
        .try_borrow()
        .ok()?
        .get(lit as usize)?
        .upgrade()
}

/// `Vm::set_dst` on frame `f`: the result of an op into its used
/// temporary; an unused scalar result is forgotten (no out-of-line
/// `drop_in_place`).
#[inline(always)]
fn put_dst(f: &mut Frame, dst: Option<u32>, v: Value) {
    if let Some(slot) = dst.and_then(|d| f.slots.tmps_mut().get_mut(d as usize)) {
        put_tmp(slot, v);
    } else {
        discard_unrooted(Some(v));
    }
}

impl Vm {
    /// `Fetch` of `$cv->name` / `$this->name` on a property cache hit:
    /// reads the slot directly, folds the following `AssignCv` when `to` is
    /// set, and returns whether `to` was written (`Some(true)`: the loop skips
    /// that op) or `dst` was (`Some(false)`). `None` on a cache miss (or
    /// `FetchMode::List`).
    #[inline(always)]
    pub(in crate::exec) fn fetch_obj_prop_fast(
        &mut self,
        pid: PlaceId,
        dst: u32,
        to: Option<u32>,
        mode: FetchMode,
    ) -> Option<bool> {
        if mode == FetchMode::List {
            return None;
        }
        // The hit: the read and the folded store under one look at the
        // frame.
        if let Some(f) = self.frames.last_mut() {
            if let Some(v) = read_hit(f, pid) {
                return Some(store_fetched_in(f, dst, to, v));
            }
            if mode == FetchMode::Is && is_miss_hit(f, pid) {
                return Some(store_fetched_in(f, dst, to, Value::Null));
            }
        }
        let v = self.prop_cache_read(pid)?;
        Some(self.store_fetched(dst, to, v))
    }

    /// `Fetch` of `$cv->name[dim]` / `$this->name[dim]` on a property cache
    /// hit: reads the array element directly; `to` as in
    /// [`Vm::fetch_obj_prop_fast`].
    #[inline]
    pub(in crate::exec) fn fetch_obj_prop_dim_fast(
        &mut self,
        pid: PlaceId,
        dim: Operand,
        dst: u32,
        to: Option<u32>,
        mode: FetchMode,
    ) -> Option<bool> {
        if mode == FetchMode::List {
            return None;
        }
        if let Some(f) = self.frames.last_mut() {
            if let Some(stored) = fetch_prop_dim_in(f, pid, dim, dst, to, mode) {
                return Some(stored);
            }
        }
        let key = self.peek_dim_key(dim)?;
        let v = if mode == FetchMode::Is {
            self.prop_cache_read_elem_is(pid, &key)?
        } else {
            self.prop_cache_read_elem(pid, &key)?
        };
        self.release_tmp_str(dim);
        Some(self.store_fetched(dst, to, v))
    }

    /// `$cv->name = val` / `$this->name = val` on a property cache hit:
    /// writes a plain value directly into the property slot. Returns `true`
    /// on hit, `false` otherwise.
    #[inline(always)]
    pub(in crate::exec) fn assign_obj_prop_fast(
        &mut self,
        pid: PlaceId,
        val: Operand,
        dst: Option<u32>,
    ) -> bool {
        if let Some(f) = self.frames.last_mut() {
            if assign_hit(f, pid, val, dst) {
                return true;
            }
        }
        // A plain value, or an object (its handle copied: `ZVAL_COPY` of
        // the `OP_DATA` operand; a consumed temporary is released below):
        // `$this->p = new Foo` from a base class's constructor run for
        // many subclasses.
        let Some(v) = self
            .peek_plain_value(val)
            .or_else(|| self.peek_object_value(val))
        else {
            return false;
        };
        match self.prop_cache_assign(pid, v) {
            Ok(r) => {
                if let Operand::Tmp(t) = val {
                    self.set_tmp(t, Value::Null);
                }
                if let Some(d) = dst {
                    self.set_tmp(d, r);
                }
                true
            }
            Err(_) => false,
        }
    }

    /// `$cv->name[dim] = val` / `$this->name[dim] = val` (or append `[]`
    /// when `dim` is [`Operand::Unused`]) on a property cache hit.
    #[inline]
    pub(in crate::exec) fn assign_obj_prop_dim_fast(
        &mut self,
        pid: PlaceId,
        dim: Operand,
        val: Operand,
        dst: Option<u32>,
    ) -> bool {
        if let Some(f) = self.frames.last_mut() {
            if assign_dim_hit(f, pid, dim, val, dst) {
                return true;
            }
        }
        let key = match dim {
            Operand::Unused => None,
            other => Some(match self.peek_dim_key(other) {
                Some(k) => k,
                None => return false,
            }),
        };
        let Some(v) = self.peek_dim_value(val) else {
            return false;
        };
        match self.prop_cache_assign_elem(pid, key.as_ref(), v) {
            Ok(r) => {
                self.release_tmp_str(dim);
                if let Operand::Tmp(t) = val {
                    self.set_tmp(t, Value::Null);
                }
                if let Some(d) = dst {
                    self.set_tmp(d, r);
                }
                true
            }
            Err(_) => false,
        }
    }

    /// `$cv->name op= val` / `$this->name op= val` on a property cache hit:
    /// `.=` on a string property, or a numeric op on a number property.
    #[inline(always)]
    pub(in crate::exec) fn assign_op_obj_prop_fast(
        &mut self,
        pid: PlaceId,
        op: BinaryOp,
        val: Operand,
        dst: Option<u32>,
    ) -> bool {
        if let Some(res) = self
            .frames
            .last()
            .and_then(|f| assign_op_hit(f, pid, op, val))
        {
            if let Operand::Tmp(t) = val {
                self.set_tmp(t, Value::Null);
            }
            if let Some(d) = dst {
                self.set_tmp(d, res);
            }
            return true;
        }
        if op == BinaryOp::Concat {
            let Some(rhs) = self.peek_plain_value(val) else {
                return false;
            };
            if let Some(r) = self.prop_cache_concat(pid, &rhs) {
                if let Operand::Tmp(t) = val {
                    self.set_tmp(t, Value::Null);
                }
                if let Some(d) = dst {
                    self.set_tmp(d, r);
                }
                return true;
            }
            return false;
        }
        let Some(rhs) = Self::peek_num(self.frame(), val) else {
            return false;
        };
        let rhs_val = match rhs {
            Num::Int(i) => Value::Int(i),
            Num::Float(f) => Value::Float(f),
        };
        if let Some(r) = self.prop_cache_assign_op_pure(pid, op, &rhs_val) {
            if let Operand::Tmp(t) = val {
                self.set_tmp(t, Value::Null);
            }
            if let Some(d) = dst {
                self.set_tmp(d, r);
            }
            return true;
        }
        false
    }

    /// `$cv->name[dim] op= val` / `$this->name[dim] op= val` on a property
    /// cache hit.
    #[inline]
    pub(in crate::exec) fn assign_op_obj_prop_dim_fast(
        &mut self,
        pid: PlaceId,
        dim: Operand,
        op: BinaryOp,
        val: Operand,
        dst: Option<u32>,
    ) -> bool {
        let Some(key) = self.peek_dim_key(dim) else {
            return false;
        };
        let Some(rhs) = self.peek_plain_value(val) else {
            return false;
        };
        if let Some(r) = self.prop_cache_assign_op_elem(pid, &key, op, &rhs) {
            self.release_tmp_str(dim);
            if let Operand::Tmp(t) = val {
                self.set_tmp(t, Value::Null);
            }
            if let Some(d) = dst {
                self.set_tmp(d, r);
            }
            return true;
        }
        false
    }

    /// `++`/`--` of `$cv->name` / `$this->name` on a property cache hit.
    #[inline(always)]
    pub(in crate::exec) fn incdec_obj_prop_fast(
        &self,
        pid: PlaceId,
        kind: IncDecKind,
    ) -> Option<Value> {
        let fast_val = self.frames.last().and_then(|f| incdec_hit(f, pid, kind));
        if let Some(v) = fast_val {
            return Some(v);
        }
        self.prop_cache_incdec(pid, kind)
    }

    /// `++`/`--` of `$cv->name[dim]` / `$this->name[dim]` on a property
    /// cache hit.
    #[inline]
    pub(in crate::exec) fn incdec_obj_prop_dim_fast(
        &mut self,
        pid: PlaceId,
        dim: Operand,
        kind: IncDecKind,
    ) -> Option<Value> {
        if let Some(f) = self.frames.last_mut() {
            if let Some(r) = incdec_dim_hit(f, pid, dim, kind) {
                return Some(r);
            }
        }
        let key = self.peek_dim_key(dim)?;
        let r = self.prop_cache_incdec_elem(pid, &key, kind)?;
        self.release_tmp_str(dim);
        Some(r)
    }

    /// `isset($cv->name)` / `empty($cv->name)` on a property cache hit.
    #[inline(always)]
    pub(in crate::exec) fn isset_obj_prop_fast(&self, pid: PlaceId, empty: bool) -> Option<bool> {
        if let Some(r) = self.frames.last().and_then(|f| isset_hit(f, pid, empty)) {
            return Some(r);
        }
        self.prop_cache_isset_pure(pid, empty)
    }

    /// `isset($cv->name[dim])` / `empty($cv->name[dim])` on a property
    /// cache hit.
    #[inline]
    pub(in crate::exec) fn isset_obj_prop_dim_fast(
        &mut self,
        pid: PlaceId,
        dim: Operand,
        empty: bool,
    ) -> Option<bool> {
        if let Some(f) = self.frames.last_mut() {
            if let Some(r) = isset_dim_hit(f, pid, dim, empty) {
                super::release_str_tmp_in(f, dim);
                return Some(r);
            }
        }
        let key = self.peek_dim_key(dim)?;
        let r = self.prop_cache_isset_elem_pure(pid, &key, empty)?;
        self.release_tmp_str(dim);
        Some(r)
    }

    /// Handler for [`Op::FetchObjProp`].
    pub(in crate::exec) fn op_fetch_obj_prop(
        &mut self,
        place: PlaceId,
        dst: u32,
        to: Option<u32>,
        mode: FetchMode,
        ip: &mut usize,
    ) -> VmResult<Flow> {
        if let Some(skipped) = self.fetch_obj_prop_fast(place, dst, to, mode) {
            if skipped {
                *ip += 1;
            }
            return Ok(Flow::Next);
        }
        // A magic class: the object has no such dynamic property and the
        // entry says `__get()` answers for it, so call it directly. A
        // throw from the magic method propagates as the walk's would.
        if mode != FetchMode::List {
            if let Some(r) = self.prop_cache_magic_read(place, mode) {
                let v = r?;
                if self.store_fetched(dst, to, v) {
                    *ip += 1;
                }
                return Ok(Flow::Next);
            }
        }
        let v = self.place_fetch(place, mode)?;
        self.set_tmp(dst, v);
        Ok(Flow::Next)
    }

    /// Handler for [`Op::FetchObjPropDim`].
    pub(in crate::exec) fn op_fetch_obj_prop_dim(
        &mut self,
        place: PlaceId,
        dim: Operand,
        dst: u32,
        to: Option<u32>,
        mode: FetchMode,
        ip: &mut usize,
    ) -> VmResult<Flow> {
        if let Some(skipped) = self.fetch_obj_prop_dim_fast(place, dim, dst, to, mode) {
            if skipped {
                *ip += 1;
            }
            return Ok(Flow::Next);
        }
        let v = self.place_fetch(place, mode)?;
        self.set_tmp(dst, v);
        Ok(Flow::Next)
    }

    /// Handler for [`Op::AssignObjProp`].
    pub(in crate::exec) fn op_assign_obj_prop(
        &mut self,
        place: PlaceId,
        val: Operand,
        dst: Option<u32>,
    ) -> VmResult<Flow> {
        if self.assign_obj_prop_fast(place, val, dst) {
            return Ok(Flow::Next);
        }
        let r = match val {
            Operand::Cv(cv) => match self.read_cv_op_data(cv) {
                super::super::CvOpData::Value(v) => match self.prop_cache_assign(place, v) {
                    Ok(r) => r,
                    // A magic class: the object has no such dynamic
                    // property and the entry says `__set()` takes the
                    // write, so call it directly.
                    Err(v) => match self.magic_write_target(place) {
                        Some((obj, name)) => self.magic_write(&obj, &name, v)?,
                        None => self.place_assign(place, v)?,
                    },
                },
                super::super::CvOpData::Deferred => self.place_assign_cv_ref(place, cv)?,
                super::super::CvOpData::Undefined => self.place_assign_undef_cv(place, cv)?,
            },
            other => {
                let v = self.read(other)?;
                let v = self.copy_on_assign(v);
                match self.prop_cache_assign(place, v) {
                    Ok(r) => r,
                    Err(v) => match self.magic_write_target(place) {
                        Some((obj, name)) => self.magic_write(&obj, &name, v)?,
                        None => self.place_assign(place, v)?,
                    },
                }
            }
        };
        self.set_dst(dst, r);
        Ok(Flow::Next)
    }

    /// Handler for [`Op::AssignObjPropDim`].
    pub(in crate::exec) fn op_assign_obj_prop_dim(
        &mut self,
        place: PlaceId,
        dim: Operand,
        val: Operand,
        dst: Option<u32>,
    ) -> VmResult<Flow> {
        if self.assign_obj_prop_dim_fast(place, dim, val, dst) {
            return Ok(Flow::Next);
        }
        let key = match dim {
            Operand::Unused => None,
            other => self.peek_dim_key(other),
        };
        let r = match val {
            Operand::Cv(cv) => match self.read_cv_op_data(cv) {
                super::super::CvOpData::Value(v) => {
                    if dim == Operand::Unused || key.is_some() {
                        match self.prop_cache_assign_elem(place, key.as_ref(), v) {
                            Ok(r) => {
                                self.release_tmp_str(dim);
                                r
                            }
                            Err(v) => self.place_assign(place, v)?,
                        }
                    } else {
                        self.place_assign(place, v)?
                    }
                }
                super::super::CvOpData::Deferred => self.place_assign_cv_ref(place, cv)?,
                super::super::CvOpData::Undefined => self.place_assign_undef_cv(place, cv)?,
            },
            other => {
                let v = self.read(other)?;
                let v = self.copy_on_assign(v);
                if dim == Operand::Unused || key.is_some() {
                    match self.prop_cache_assign_elem(place, key.as_ref(), v) {
                        Ok(r) => {
                            self.release_tmp_str(dim);
                            r
                        }
                        Err(v) => self.place_assign(place, v)?,
                    }
                } else {
                    self.place_assign(place, v)?
                }
            }
        };
        self.set_dst(dst, r);
        Ok(Flow::Next)
    }

    /// Handler for [`Op::AssignOpObjProp`].
    pub(in crate::exec) fn op_assign_op_obj_prop(
        &mut self,
        place: PlaceId,
        op: BinaryOp,
        val: Operand,
        dst: Option<u32>,
    ) -> VmResult<Flow> {
        if self.assign_op_obj_prop_fast(place, op, val, dst) {
            return Ok(Flow::Next);
        }
        let v = self.read(val)?;
        let r = if op == BinaryOp::Concat {
            match self.prop_cache_concat(place, &v) {
                Some(r) => r,
                None => self.place_assign_op(place, op, v)?,
            }
        } else {
            match self.prop_cache_assign_op(place, op, &v)? {
                Some(r) => r,
                None => self.place_assign_op(place, op, v)?,
            }
        };
        self.set_dst(dst, r);
        Ok(Flow::Next)
    }

    /// Handler for [`Op::AssignOpObjPropDim`].
    pub(in crate::exec) fn op_assign_op_obj_prop_dim(
        &mut self,
        place: PlaceId,
        dim: Operand,
        op: BinaryOp,
        val: Operand,
        dst: Option<u32>,
    ) -> VmResult<Flow> {
        if self.assign_op_obj_prop_dim_fast(place, dim, op, val, dst) {
            return Ok(Flow::Next);
        }
        let key = self.peek_dim_key(dim);
        let v = self.read(val)?;
        let r = if let Some(key) = key {
            match self.prop_cache_assign_op_elem(place, &key, op, &v) {
                Some(r) => {
                    self.release_tmp_str(dim);
                    r
                }
                None => self.place_assign_op(place, op, v)?,
            }
        } else {
            self.place_assign_op(place, op, v)?
        };
        self.set_dst(dst, r);
        Ok(Flow::Next)
    }

    /// Handler for [`Op::IncDecObjProp`].
    pub(in crate::exec) fn op_incdec_obj_prop(
        &mut self,
        place: PlaceId,
        kind: IncDecKind,
        dst: Option<u32>,
    ) -> VmResult<Flow> {
        let r = match self.incdec_obj_prop_fast(place, kind) {
            Some(r) => r,
            None => self.place_incdec(place, kind)?,
        };
        self.set_dst(dst, r);
        Ok(Flow::Next)
    }

    /// Handler for [`Op::IncDecObjPropDim`].
    pub(in crate::exec) fn op_incdec_obj_prop_dim(
        &mut self,
        place: PlaceId,
        dim: Operand,
        kind: IncDecKind,
        dst: Option<u32>,
    ) -> VmResult<Flow> {
        let r = match self.incdec_obj_prop_dim_fast(place, dim, kind) {
            Some(r) => r,
            None => self.place_incdec(place, kind)?,
        };
        self.set_dst(dst, r);
        Ok(Flow::Next)
    }

    /// Handler for [`Op::IssetObjProp`].
    pub(in crate::exec) fn op_isset_obj_prop(
        &mut self,
        place: PlaceId,
        dst: u32,
        empty: bool,
    ) -> VmResult<Flow> {
        let v = match self.isset_obj_prop_fast(place, empty) {
            Some(v) => v,
            None => match self.prop_cache_isset(place, empty)? {
                Some(v) => v,
                None => self.place_isset(place, empty)?,
            },
        };
        self.set_tmp(dst, Value::Bool(v));
        Ok(Flow::Next)
    }

    /// Handler for [`Op::IssetObjPropDim`].
    pub(in crate::exec) fn op_isset_obj_prop_dim(
        &mut self,
        place: PlaceId,
        dim: Operand,
        dst: u32,
        empty: bool,
    ) -> VmResult<Flow> {
        let v = match self.isset_obj_prop_dim_fast(place, dim, empty) {
            Some(v) => v,
            None => self.place_isset(place, empty)?,
        };
        self.set_tmp(dst, Value::Bool(v));
        Ok(Flow::Next)
    }
}

/// The keys of the dimensions after the head `->name` of place `pid` of
/// frame `f` (`$base->name[d1]...[dn]`, one to [`super::MAX_WRITE_DIMS`]
/// of them, the last possibly `[]`), as [`dim_keys_in`]. `None` for any
/// other shape.
fn prop_dim_keys_in(
    f: &Frame,
    pid: PlaceId,
) -> Option<([Option<ArrayKey>; super::MAX_WRITE_DIMS], usize)> {
    let segs = f.code().places.get(pid as usize)?.segs.get(1..)?;
    dim_keys_in(f, segs)
}

/// The keys of the dimension segments `segs` of frame `f` (at most
/// [`super::MAX_WRITE_DIMS`]), and how many: every offset peeks as an int
/// or a string ([`super::dim_key_in`]), the last segment may be `[]`
/// (`None`, an append). All are computed before a write walk changes
/// anything.
pub(super) fn dim_keys_in(
    f: &Frame,
    segs: &[crate::opcode::Seg],
) -> Option<([Option<ArrayKey>; super::MAX_WRITE_DIMS], usize)> {
    use crate::opcode::Seg;
    if segs.is_empty() || segs.len() > super::MAX_WRITE_DIMS {
        return None;
    }
    let mut keys: [Option<ArrayKey>; super::MAX_WRITE_DIMS] = Default::default();
    let last = segs.len() - 1;
    for (i, (key, seg)) in keys.iter_mut().zip(segs).enumerate() {
        *key = match seg {
            Seg::Dim(dim) => Some(super::dim_key_in(f, *dim)?),
            Seg::Append if i == last => None,
            _ => return None,
        };
    }
    Some((keys, segs.len()))
}

/// `unset($this->name[d1]...[dn])` / `unset($cv->name[...])` of place
/// `pid` of frame `f` on a property cache hit for writing (a declared,
/// initialized, accessible slot that is neither readonly nor
/// set-restricted, holding an array directly or through a reference not
/// borrowed elsewhere): `ZEND_FETCH_OBJ_UNSET`, which hands out the slot
/// (`get_property_ptr_ptr` with `BP_VAR_UNSET`: no magic method is
/// consulted for an initialized slot), then the dimension chain of
/// [`super::dims::unset_dims`]. A consumed string offset is released and
/// the removed element dropped. `false`, nothing changed but separations,
/// for the generic walk.
#[inline(never)]
pub(super) fn unset_prop_dims_in(f: &mut Frame, pid: PlaceId) -> bool {
    let Some(hit) = hit_key(f, pid, PC_WRITE, PC_DYN) else {
        std::hint::cold_path();
        return false;
    };
    let Some((keys, n)) = prop_dim_keys_in(f, pid) else {
        std::hint::cold_path();
        return false;
    };
    let Some(keys) = keys.get(..n) else {
        std::hint::cold_path();
        return false;
    };
    let slot = hit.slot;
    let removed = with_hit_obj(f, &hit, |od| {
        let mut slots = od.slots.try_borrow_mut().ok()?;
        let res = match (slots.get_mut(slot)?).as_opt_mut().map(Value::kind_mut) {
            Some(KindMut::Array(mut arr)) => super::dims::unset_dims(&mut arr, keys),
            Some(KindMut::Reference(r)) => {
                let mut guard = r.try_borrow_mut()?;
                let res = match guard.kind_mut() {
                    KindMut::Array(mut arr) => super::dims::unset_dims(&mut arr, keys),
                    _ => None,
                };
                drop(guard);
                res
            }
            _ => None,
        };
        drop(slots);
        res
    });
    let Some(removed) = removed else {
        std::hint::cold_path();
        return false;
    };
    super::release_place_str_tmps(f, pid);
    // `zval_ptr_dtor` of the removed element: a possible root when it
    // stays referenced.
    super::super::release_rooted(removed);
    true
}

/// The dimensions after the head `->name` of place `pid` of frame `f`
/// when the place is `$base->name[d1]...[dn]` (one or more offsets, none
/// `[]`).
#[inline(always)]
fn prop_dim_segs(f: &Frame, pid: PlaceId) -> Option<&[crate::opcode::Seg]> {
    let segs = f.code().places.get(pid as usize)?.segs.get(1..)?;
    (!segs.is_empty()).then_some(segs)
}

/// The value of `cur[d1]...[dn]` along the dimension segments `segs` of
/// frame `f`, cloned and dereferenced, when every container is an array
/// (`cur` itself possibly through a reference) holding the int or string
/// offset its operand peeks as: the chain of `ZEND_FETCH_DIM_R`/`_IS`
/// hits. `None` (a miss, which warns in `Read` mode, a string offset, an
/// object, an element held by reference on the way) for the generic walk.
#[inline]
pub(super) fn dims_read(f: &Frame, cur: &Value, segs: &[crate::opcode::Seg]) -> Option<Value> {
    let guard;
    let mut cur = match cur.kind() {
        Kind::Reference(r) => {
            guard = r.try_borrow()?;
            &*guard
        }
        _ => cur,
    };
    for seg in segs {
        let crate::opcode::Seg::Dim(dim) = seg else {
            return None;
        };
        let key = super::dim_ref_in(f, *dim)?;
        let Some(a) = cur.as_array() else {
            return None;
        };
        cur = super::table_dim(a, key)?;
    }
    Some(match cur.kind() {
        Kind::Reference(r) => copy_value(&*r.try_borrow()?),
        _ => copy_value(cur),
    })
}

/// `isset(cur[d1]...[dn])` (or, with `empty`, `empty(...)`) along `segs`
/// of frame `f`: a missing key, or a null container on the way, answers
/// at once (`ZEND_FETCH_DIM_IS` yields null, `ZEND_ISSET_ISEMPTY_DIM_OBJ`
/// on null is false); the last element is tested without conversions.
/// `None` for a string offset, an object (`offsetExists()`), an element
/// held by reference on the way, an offset that needs converting, or a
/// value whose truth needs a cast handler.
#[inline]
fn dims_isset(f: &Frame, cur: &Value, segs: &[crate::opcode::Seg], empty: bool) -> Option<bool> {
    let guard;
    let mut cur = match cur.kind() {
        Kind::Reference(r) => {
            guard = r.try_borrow()?;
            &*guard
        }
        _ => cur,
    };
    for seg in segs {
        let crate::opcode::Seg::Dim(dim) = seg else {
            std::hint::cold_path();
            return None;
        };
        let key = super::dim_ref_in(f, *dim)?;
        cur = match cur.kind() {
            Kind::Array(a) => match super::table_dim(a, key) {
                Some(v) => v,
                None => return Some(empty),
            },
            Kind::Undef | Kind::Null => return Some(empty),
            _ => {
                std::hint::cold_path();
                return None;
            }
        };
    }
    isset_deref(cur, empty)
}

/// `cur[k1]...[kn] = v` on the table `tbl` of an array along `keys` (all
/// `Some` but possibly the last, `None` being `[]`): the
/// `ZEND_FETCH_DIM_W` chain, separating each nested array
/// (`SEPARATE_ARRAY`) and making a missing or null element on the way an
/// empty array (silently, as the generic walk's `descend` does), then
/// `ZEND_ASSIGN_DIM`'s store of `v` over the element, or added, or
/// appended. `Some(old)` on success (the replaced element, null for an
/// added one; `v` taken); `None`, `v` left and nothing created, when an
/// element on the way is of another kind (a reference, an object, a
/// string, `false`, ...), the last one is a reference (the generic
/// assignment writes through it) or an append finds the next index taken
/// (the generic assignment throws; an array created on the way is empty,
/// so this only happens to one that existed). Arrays on the way may have
/// been separated, which the generic walk repeats as no-ops.
pub(super) fn store_dims(
    tbl: &mut php_runtime::HashTable,
    keys: &[Option<ArrayKey>],
    v: &mut Value,
) -> Option<Value> {
    let (first, rest) = keys.split_first()?;
    if rest.is_empty() {
        let Some(key) = first else {
            let new = v.take()?;
            return match tbl.try_push(new) {
                Ok(()) => Some(Value::Null),
                Err(back) => {
                    *v = back;
                    None
                }
            };
        };
        if matches!(tbl.get(key).map(Value::kind), Some(Kind::Reference(_))) {
            return None;
        }
        let new = v.take()?;
        return Some(tbl.lookup_ex(key.clone()).0.replace(new));
    }
    let key = first.as_ref()?;
    let (elem, _) = tbl.lookup_ex(key.clone());
    if elem.is_null() {
        elem.set(Value::Array(php_runtime::ZArray::new()));
    }
    let inner = elem.as_array_mut()?;
    store_dims(inner, rest, v)
}

/// `$this->name[d1]...[dn]` / `$cv->name[...]` read (`Read` or `Is`
/// mode: no diagnostic on a hit) of place `pid` of frame `f` on a
/// property cache hit for reading: `ZEND_FETCH_OBJ_R`/`_IS` of an
/// initialized declared slot or an existing dynamic property, then
/// [`dims_read`]. A consumed string offset is released. `None`, nothing
/// consumed, for the generic fetch.
#[inline(never)]
pub(super) fn read_prop_dims_in(f: &mut Frame, pid: PlaceId) -> Option<Value> {
    let hit = hit_key(f, pid, PC_READ, 0)?;
    let segs = prop_dim_segs(f, pid)?;
    let dyn_prop = dyn_name(f, &hit);
    if hit.flags & PC_DYN != 0 && dyn_prop.is_none() {
        return None;
    }
    let slot = hit.slot;
    let v = with_hit_obj(f, &hit, |od| {
        if let Some(name) = dyn_prop {
            let table = od.dynamic.try_borrow().ok()?;
            let r = dims_read(f, table.as_deref()?.get_str(name)?, segs);
            drop(table);
            return r;
        }
        let slots = od.slots.try_borrow().ok()?;
        let r = dims_read(f, slots.get(slot)?.as_opt()?, segs);
        drop(slots);
        r
    })?;
    super::release_place_str_tmps(f, pid);
    Some(v)
}

/// The `Is`-mode read of `$this->name[d1]...[dn]` / `$cv->name[...]`
/// (`$this->map[$k][$j] ?? d`) that [`read_prop_dims_in`] did not take,
/// on the same property cache hit: a key missing on the way, or a null or
/// `bool`/`int`/`float` container, gives null silently
/// (`ZEND_FETCH_DIM_IS`, [`super::dims::is_dims_value`]); every offset
/// must be an int or a string. A consumed string offset is released.
/// `None`, nothing consumed, for the generic fetch (a string offset,
/// `ArrayAccess`, a property the cache does not hold: `__get`, hooks).
#[inline(never)]
pub(super) fn read_prop_dims_is_in(f: &mut Frame, pid: PlaceId) -> Option<Value> {
    let hit = hit_key(f, pid, PC_READ, 0)?;
    let segs = prop_dim_segs(f, pid)?;
    if !super::dims::plain_dims(f, segs) {
        return None;
    }
    let dyn_prop = dyn_name(f, &hit);
    if hit.flags & PC_DYN != 0 && dyn_prop.is_none() {
        return None;
    }
    let slot = hit.slot;
    let v = with_hit_obj(f, &hit, |od| {
        if let Some(name) = dyn_prop {
            let table = od.dynamic.try_borrow().ok()?;
            let r = super::dims::is_dims_value(f, Some(table.as_deref()?.get_str(name)?), segs);
            drop(table);
            return r;
        }
        let slots = od.slots.try_borrow().ok()?;
        let r = super::dims::is_dims_value(f, Some(slots.get(slot)?.as_opt()?), segs);
        drop(slots);
        r
    })?;
    super::release_place_str_tmps(f, pid);
    Some(v)
}

/// `isset($this->name[d1]...[dn])` / `empty(...)` (and on `$cv->name`) of
/// place `pid` of frame `f` on a property cache hit for `isset()`:
/// `ZEND_FETCH_OBJ_IS` of an initialized declared slot or an existing
/// dynamic property, then [`dims_isset`]. A consumed string offset is
/// released. `None`, nothing consumed, for the generic `place_isset`.
#[inline(never)]
pub(super) fn isset_prop_dims_in(f: &mut Frame, pid: PlaceId, empty: bool) -> Option<bool> {
    let hit = hit_key(f, pid, PC_ISSET, 0)?;
    let segs = prop_dim_segs(f, pid)?;
    let dyn_prop = dyn_name(f, &hit);
    if hit.flags & PC_DYN != 0 && dyn_prop.is_none() {
        return None;
    }
    let slot = hit.slot;
    let r = with_hit_obj(f, &hit, |od| {
        if let Some(name) = dyn_prop {
            let table = od.dynamic.try_borrow().ok()?;
            let r = dims_isset(f, table.as_deref()?.get_str(name)?, segs, empty);
            drop(table);
            return r;
        }
        let slots = od.slots.try_borrow().ok()?;
        let r = dims_isset(f, slots.get(slot)?.as_opt()?, segs, empty);
        drop(slots);
        r
    })?;
    super::release_place_str_tmps(f, pid);
    Some(r)
}

/// `$this->name[d1]...[dn] = v` / `$cv->name[...] = v` (one to four
/// offsets, none `[]`) of place `pid` of frame `f` on a property cache hit
/// for writing, when the declared, initialized slot holds an array
/// directly: `ZEND_FETCH_OBJ_W` (which hands out the slot: no magic
/// method, no type check for a nested write into an array) and the chain
/// of [`store_dims`]. Returns the replaced element (to be released once
/// nothing is borrowed), `v` taken; `None`, `v` left, for the generic
/// assignment (a null or `false` property, whose promotion a type may
/// forbid, a reference, a dynamic property, ...).
#[inline(never)]
pub(super) fn assign_prop_dims_in(f: &mut Frame, pid: PlaceId, v: &mut Value) -> Option<Value> {
    let hit = hit_key(f, pid, PC_WRITE, PC_DYN)?;
    let (keys, n) = prop_dim_keys_in(f, pid)?;
    let keys = keys.get(..n)?;
    let slot = hit.slot;
    let old = with_hit_obj(f, &hit, |od| {
        let mut slots = od.slots.try_borrow_mut().ok()?;
        let r = match (slots.get_mut(slot)?).as_opt_mut().map(Value::kind_mut) {
            Some(KindMut::Array(mut arr)) => store_dims(arr.make_mut(), keys, v),
            _ => None,
        };
        drop(slots);
        r
    })?;
    super::release_place_str_tmps(f, pid);
    Some(old)
}

/// The object at the end of the dimension segments `segs` of frame `f`
/// from `cur` (itself possibly through a reference): every container an
/// array holding the int or string offset its operand peeks as, the last
/// element an object (also through a reference), its handle copied. The
/// chain of `ZEND_FETCH_DIM_R`/`_IS` hits before a `ZEND_FETCH_OBJ_R`;
/// `None` for anything else.
#[inline]
fn dims_to_object(f: &Frame, cur: &Value, segs: &[crate::opcode::Seg]) -> Option<Obj> {
    let guard;
    let mut cur = match cur.kind() {
        Kind::Reference(r) => {
            guard = r.try_borrow()?;
            &*guard
        }
        _ => cur,
    };
    for seg in segs {
        let crate::opcode::Seg::Dim(dim) = seg else {
            std::hint::cold_path();
            return None;
        };
        let key = super::dim_ref_in(f, *dim)?;
        let Some(a) = cur.as_array() else {
            std::hint::cold_path();
            return None;
        };
        cur = super::table_dim(a, key)?;
    }
    match cur.kind() {
        Kind::Object(o) => Some(o.clone()),
        Kind::Reference(r) => match r.try_borrow()?.kind() {
            Kind::Object(o) => Some(o.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// `ZEND_FETCH_OBJ_R`/`_IS` of a place's last `->name` (literal `lit`) on
/// `obj`, with that segment's own cache entry `idx` (see
/// `place::propcache`'s tail entries), in frame `f` alone: the entry was
/// filled for the object's class and the frame's scope and allows plain
/// reads, the object is not lazy, and the property is an initialized
/// declared slot or an existing dynamic property. Its value, dereferenced
/// and copied; `None` otherwise.
#[inline]
fn read_tail_hit(f: &Frame, idx: usize, lit: u32, obj: &Obj) -> Option<Value> {
    let od = object::data(obj);
    let (slot, flags) = {
        // SAFETY: as in `plain_hit`.
        let cache = unsafe { f.code().prop_cache.try_borrow_unguarded() }.ok()?;
        let e = cache.get(idx)?;
        if e.class_addr == 0
            || e.lit != lit
            || Rc::as_ptr(&od.class) as usize != e.class_addr
            || e.scope_addr != scope_addr(f)
            || e.flags & PC_READ == 0
        {
            std::hint::cold_path();
            return None;
        }
        (e.slot as usize, e.flags)
    };
    if !od.not_lazy() {
        std::hint::cold_path();
        return None;
    }
    let dyn_prop = if flags & PC_DYN == 0 {
        None
    } else {
        if let Some(name) = f.code().literals.get(lit as usize).and_then(Value::as_str) {
            Some(name)
        } else {
            std::hint::cold_path();
            return None;
        }
    };
    read_in(f, idx, od, slot, dyn_prop)
}

/// The object a place ending in `->name` (literal `lit`) holds that last
/// property on, reached without the walk: `$this->a->b` / `$cv->a[$k]->b`
/// (the head from its cache entry, as [`read_hit`], then dimensions) or
/// `$cv[$k]...->b` (the variable, possibly a reference, then dimensions),
/// with the index of the last segment's own cache entry and `lit`. The
/// containers are only read: a write through the object needs no
/// separation of the arrays on the way (`FETCH_DIM_W` would separate
/// them, which no PHP code can observe: the copies share the object).
/// `None` for any other shape or container.
#[inline]
fn chain_object(f: &Frame, pid: PlaceId) -> Option<(Obj, usize, u32)> {
    use crate::opcode::Seg;
    let p = f.code().places.get(pid as usize)?;
    let (Seg::Prop(Operand::Lit(lit)), mid) = p.segs.split_last()? else {
        std::hint::cold_path();
        return None;
    };
    if crate::place::propcache::cacheable_head(p) {
        // `[->head, [dims...], ->name]`: one property before the last at
        // least, read through the head's entry.
        let (_, dims) = mid.split_first()?;
        let hit = hit_key(f, pid, PC_READ, PC_DYN)?;
        let od = hit_data(f, &hit)?;
        let slots = od.slots.try_borrow().ok()?;
        let o = dims_to_object(f, slots.get(hit.slot)?.as_opt()?, dims);
        drop(slots);
        return Some((o?, f.code().places.len() + pid as usize, *lit));
    }
    let PlaceBase::Cv(cv) = p.base else {
        std::hint::cold_path();
        return None;
    };
    if mid.is_empty() {
        std::hint::cold_path();
        return None;
    }
    let o = dims_to_object(f, f.slots.cvs().get(cv as usize)?.get()?, mid)?;
    Some((o, pid as usize, *lit))
}

/// A read (`Read` or `Is` mode: no diagnostic on a hit) of a place ending
/// in `->name` whose object [`chain_object`] reaches, the last property
/// read with its own cache entry ([`read_tail_hit`]). A consumed string
/// offset is released. `None`, nothing consumed, for the generic fetch
/// (which also fills the entries).
#[inline(never)]
pub(super) fn read_chain_in(f: &mut Frame, pid: PlaceId) -> Option<Value> {
    let (obj, idx, lit) = chain_object(f, pid)?;
    let v = read_tail_hit(f, idx, lit, &obj)?;
    drop(obj);
    super::release_place_str_tmps(f, pid);
    Some(v)
}

/// [`read_chain_in`]'s `isset`-mode miss (`$this->a->name ?? x`): `null`
/// when the object the chain reaches lacks the dynamic property its tail
/// entry describes and no user code is to run, as [`is_miss_hit`]
/// decides for a one-segment place. Consumed string offsets are
/// released. `None`, nothing consumed, for the generic fetch.
#[inline(never)]
fn read_chain_is_miss_in(f: &mut Frame, pid: PlaceId) -> Option<Value> {
    let (obj, idx, lit) = chain_object(f, pid)?;
    let hit = tail_hit(f, idx, lit, &obj, PC_READ)?;
    if hit.flags & PC_DYN == 0 {
        return None;
    }
    let Some(name) = f.code().literals.get(lit as usize).and_then(Value::as_str) else {
        return None;
    };
    let od = object::data(&obj);
    if od.class.magic.get.is_some() || od.class.magic.isset.is_some() {
        return None;
    }
    let absent = od
        .dynamic
        .try_borrow()
        .ok()?
        .as_deref()
        .is_none_or(|t| t.get_str(name).is_none());
    if !absent {
        return None;
    }
    drop(obj);
    super::release_place_str_tmps(f, pid);
    Some(Value::Null)
}

/// The tail cache entry `idx` (literal `lit`) as a [`Hit`] for `obj` in
/// frame `f`, when it was filled for the object's class and the frame's
/// scope, allows every access in `want`, and the object is not lazy.
#[inline]
fn tail_hit(f: &Frame, idx: usize, lit: u32, obj: &Obj, want: u16) -> Option<Hit> {
    let od = object::data(obj);
    let hit = {
        // SAFETY: as in `plain_hit`.
        let cache = unsafe { f.code().prop_cache.try_borrow_unguarded() }.ok()?;
        let e = cache.get(idx)?;
        if e.class_addr == 0
            || e.lit != lit
            || Rc::as_ptr(&od.class) as usize != e.class_addr
            || e.scope_addr != scope_addr(f)
            || e.flags & want != want
        {
            return None;
        }
        Hit {
            class: e.class_addr,
            slot: e.slot as usize,
            ok_class: e.ok_class_addr,
            base: e.base,
            lit: e.lit,
            accept: e.accept,
            flags: e.flags,
        }
    };
    if !od.not_lazy() {
        return None;
    }
    Some(hit)
}

/// `ZEND_ASSIGN_OBJ` of `v` to the last `->name` of a place whose object
/// [`chain_object`] reaches (`$this->a->b = v`, `$list[$k]->name = v`),
/// on that segment's cache entry for writing: the value (not a reference,
/// of a type the property takes as-is) replaces an initialized slot's
/// value (not a reference), or fills an undefined slot `__set()` cannot
/// claim, or replaces the value of an existing dynamic property, as
/// [`assign_hit`] does ([`store_in`]). Consumed string offsets are
/// released. The replaced value on success (released by the caller);
/// `None` for the generic assignment, `v` dropped (the caller keeps a
/// copy).
#[inline(never)]
#[allow(clippy::option_option)] // "stored, replacing this" or "for the walk"
fn assign_chain_in(f: &mut Frame, pid: PlaceId, v: Value) -> Option<Option<Value>> {
    let (obj, idx, lit) = chain_object(f, pid)?;
    let hit = tail_hit(f, idx, lit, &obj, PC_WRITE)?;
    if v.ty_in(php_runtime::tymask::REFERENCE) || !hit_accepts(&hit, &v) {
        std::hint::cold_path();
        return None;
    }
    let dyn_key = if hit.flags & PC_DYN == 0 {
        None
    } else {
        if let Some(name) = f.code().literals.get(lit as usize).and_then(Value::as_str) {
            Some(name.clone())
        } else {
            std::hint::cold_path();
            return None;
        }
    };
    let old = store_in(object::data(&obj), &hit, dyn_key, v)?;
    drop(obj);
    super::release_place_str_tmps(f, pid);
    Some(old)
}

/// Whether place `pid` of the current frame is `$this->name[d1]...[dn]`
/// or `$cv->name[...]`: a literal property name and only dimensions
/// after it.
#[inline]
fn is_prop_dims_place(f: &Frame, pid: PlaceId) -> bool {
    f.code().places.get(pid as usize).is_some_and(|p| {
        matches!(p.base, PlaceBase::This | PlaceBase::Cv(_))
            && matches!(
                p.segs.as_slice(),
                [
                    crate::opcode::Seg::Prop(Operand::Lit(_)),
                    crate::opcode::Seg::Dim(_),
                    ..
                ]
            )
    })
}

impl Vm {
    /// Fills the property cache entry of place `pid`'s head after a miss of
    /// one of the `*_prop_dims_in` fast paths, when the entry is unfilled
    /// or was filled for another class or scope than the object's
    /// (php-src's `CACHE_POLYMORPHIC_PTR` is overwritten on such a miss
    /// too). Returns whether it was filled, so that the caller tries its
    /// fast path once more; an entry that matches but declined the access
    /// stays as it is (`false`).
    #[cold]
    #[inline(never)]
    fn prop_head_refill(&self, pid: PlaceId) -> bool {
        let stale = {
            let f = self.frame();
            let Ok(cache) = f.code().prop_cache.try_borrow() else {
                std::hint::cold_path();
                return false;
            };
            match cache.get(pid as usize) {
                None => true,
                Some(e) => {
                    e.class_addr == 0
                        || e.scope_addr != scope_addr(f)
                        || crate::place::propcache::with_base_obj(f, e.base, |o| {
                            Rc::as_ptr(object::class_of(o)) as usize != e.class_addr
                        })
                        .unwrap_or(false)
                }
            }
        };
        stale && self.prop_cache_fill(pid)
    }

    /// [`unset_prop_dims_in`] after a cache miss ([`Vm::prop_head_refill`]).
    #[cold]
    #[inline(never)]
    pub(in crate::exec) fn unset_prop_dims_refill(&mut self, pid: PlaceId) -> bool {
        if !self.prop_head_refill(pid) {
            return false;
        }
        match self.frames.last_mut() {
            Some(f) => unset_prop_dims_in(f, pid),
            None => false,
        }
    }

    /// The current frame, when it runs user code (a builtin's frame has no
    /// places of its own).
    #[inline(always)]
    fn user_frame_mut(&mut self) -> Option<&mut Frame> {
        self.frames
            .last_mut()
            .filter(|f| f.kind() != FrameKind::Builtin)
    }

    /// `Fetch` (`Read` or `Is` mode) of `$this->name[d1]...[dn]` /
    /// `$cv->name[...]` without the place walk ([`read_prop_dims_in`]),
    /// filling the head's cache entry on a miss, or of a place ending in a
    /// property whose cache entries are filled ([`read_chain_in`]). `None`
    /// for the generic fetch.
    pub(crate) fn fetch_prop_dims_fast(&mut self, pid: PlaceId, mode: FetchMode) -> Option<Value> {
        if mode == FetchMode::List {
            return None;
        }
        let f = self.user_frame_mut()?;
        if !is_prop_dims_place(f, pid) {
            // `$this->a->b`, `$list[$k]->name` & co.; in `Is` mode also a
            // missing dynamic property (`?? d`).
            return read_chain_in(f, pid).or_else(|| {
                if mode == FetchMode::Is {
                    read_chain_is_miss_in(f, pid)
                } else {
                    None
                }
            });
        }
        // A hit; in `Is` mode also a missing key (`?? d`).
        let read = |f: &mut Frame| {
            read_prop_dims_in(f, pid).or_else(|| {
                if mode == FetchMode::Is {
                    read_prop_dims_is_in(f, pid)
                } else {
                    None
                }
            })
        };
        if let Some(v) = read(f) {
            return Some(v);
        }
        if !self.prop_head_refill(pid) {
            return None;
        }
        read(self.user_frame_mut()?)
    }

    /// `isset()` / `empty()` of `$this->name[d1]...[dn]` / `$cv->name[...]`
    /// without the place walk ([`isset_prop_dims_in`]), filling the
    /// head's cache entry on a miss. `None` for the generic `place_isset`.
    pub(crate) fn isset_prop_dims_fast(&mut self, pid: PlaceId, empty: bool) -> Option<bool> {
        let f = self.user_frame_mut()?;
        if !is_prop_dims_place(f, pid) {
            // `isset($this->a->b)`, `isset($list[$k]->name)`: the chain's
            // read on its cache hits (an existing, initialized property:
            // no `__isset`), then the value tested.
            let v = read_chain_in(f, pid)?;
            return if empty {
                plain_truth(&v).map(|t| !t)
            } else {
                Some(!v.is_null())
            };
        }
        if let Some(r) = isset_prop_dims_in(f, pid, empty) {
            return Some(r);
        }
        if !self.prop_head_refill(pid) {
            std::hint::cold_path();
            return None;
        }
        isset_prop_dims_in(self.user_frame_mut()?, pid, empty)
    }

    /// `$this->name[d1]...[dn] = v` / `$cv->name[...] = v` without the
    /// place walk ([`assign_prop_dims_in`]), filling the head's cache
    /// entry on a miss: the assignment's value on success, `v` back
    /// otherwise for the generic assignment.
    pub(crate) fn assign_prop_dims_fast(&mut self, pid: PlaceId, v: Value) -> Result<Value, Value> {
        let Some(f) = self.user_frame_mut() else {
            std::hint::cold_path();
            return Err(v);
        };
        if !is_prop_dims_place(f, pid) {
            // `$this->a->b = v`, `$list[$k]->name = v`.
            if matches!(
                f.code()
                    .places
                    .get(pid as usize)
                    .and_then(|p| p.segs.last()),
                Some(crate::opcode::Seg::Prop(_))
            ) {
                let ret = v.clone();
                return match assign_chain_in(f, pid, v) {
                    Some(old) => {
                        super::super::release_rooted(old);
                        Ok(ret)
                    }
                    None => Err(ret),
                };
            }
            // `$a[$k][] = v`, `$a[$k][$j] = [...]` & co. on a variable.
            let ret = v.clone();
            let mut slot = v;
            return match (
                super::dims::assign_cv_dims_in(f, pid, &mut slot),
                slot.into_opt(),
            ) {
                (Some(old), None) => {
                    super::super::release_rooted(Some(old));
                    Ok(ret)
                }
                (_, Some(v)) => Err(v),
                (None, None) => Ok(ret),
            };
        }
        let ret = v.clone();
        let mut slot = v;
        let mut old = assign_prop_dims_in(f, pid, &mut slot);
        if old.is_none() && slot.is_def() && self.prop_head_refill(pid) {
            if let Some(f) = self.user_frame_mut() {
                old = assign_prop_dims_in(f, pid, &mut slot);
            }
        }
        match (old, slot.into_opt()) {
            (Some(old), None) => {
                super::super::release_rooted(Some(old));
                Ok(ret)
            }
            (_, Some(v)) => Err(v),
            (None, None) => Ok(ret),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Vm, VmOptions};
    use std::cell::RefCell;
    use std::io::Write;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct Sink(Rc<RefCell<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn run(src: &str) -> String {
        let sink = Sink::default();
        let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
        vm.run_script(src.as_bytes(), "test.php");
        let bytes = sink.0.borrow().clone();
        String::from_utf8(bytes).unwrap()
    }

    /// Class-typed property writes on the plain hit (the class last
    /// accepted, exactly) and the cases it leaves to the general hit: a
    /// subclass, an interface type, a union, a nullable type given null, a
    /// mismatch, readonly modification and initialization out of scope.
    /// Expected output from C PHP 8.5.
    #[test]
    fn class_typed_property_writes_match_php() {
        let out = run(r#"<?php
interface I {}
class Foo implements I {}
class Bar extends Foo {}
class Baz implements I {}
class Holder {
    public Foo $f;
    public ?Foo $n = null;
    public I $i;
    public Foo|Baz $u;
    public function __construct(public readonly Foo $ro) {}
    public function set($v) { $this->f = $v; }
    public function setN($v) { $this->n = $v; }
    public function setI($v) { $this->i = $v; }
    public function setU($v) { $this->u = $v; }
    public function setRo($v) { $this->ro = $v; }
}
$foo = new Foo; $bar = new Bar; $baz = new Baz;
for ($k = 0; $k < 3; $k++) {
    $h = new Holder($k % 2 ? $bar : $foo);
    // exact class, then a subclass, then the exact class again
    foreach ([$foo, $bar, $foo, $bar] as $v) { $h->set($v); echo get_class($h->f), ' '; }
    try { $h->set($baz); } catch (TypeError $e) { echo "TE:", $e->getMessage(), ' '; }
    foreach ([$foo, null, $bar, null] as $v) { $h->setN($v); echo $h->n ? get_class($h->n) : 'null', ' '; }
    foreach ([$foo, $baz, $bar, $foo] as $v) { $h->setI($v); echo get_class($h->i), ' '; }
    foreach ([$baz, $foo, $baz, $bar] as $v) { $h->setU($v); echo get_class($h->u), ' '; }
    try { $h->setRo($foo); } catch (Error $e) { echo "E:", $e->getMessage(), ' '; }
    try { $h->ro = $foo; } catch (Error $e) { echo "E2:", $e->getMessage(), ' '; }
    echo get_class($h->ro), "\n";
}
// readonly initialized from outside its class scope
class R { public readonly Foo $x; public function init(Foo $f) { $this->x = $f; } }
$r = new R; 
try { $r->x = $foo; } catch (Error $e) { echo "E3:", $e->getMessage(), "\n"; }
$r->init($foo); echo get_class($r->x), "\n";
try { $r->init($foo); } catch (Error $e) { echo "E4:", $e->getMessage(), "\n"; }
$c = clone $r; echo get_class($c->x), "\n";
"#);
        assert_eq!(
            out,
            r"Foo Bar Foo Bar TE:Cannot assign Baz to property Holder::$f of type Foo Foo null Bar null Foo Baz Bar Foo Baz Foo Baz Bar E:Cannot modify readonly property Holder::$ro E2:Cannot modify readonly property Holder::$ro Foo
Foo Bar Foo Bar TE:Cannot assign Baz to property Holder::$f of type Foo Foo null Bar null Foo Baz Bar Foo Baz Foo Baz Bar E:Cannot modify readonly property Holder::$ro E2:Cannot modify readonly property Holder::$ro Bar
Foo Bar Foo Bar TE:Cannot assign Baz to property Holder::$f of type Foo Foo null Bar null Foo Baz Bar Foo Baz Foo Baz Bar E:Cannot modify readonly property Holder::$ro E2:Cannot modify readonly property Holder::$ro Foo
E3:Cannot modify protected(set) readonly property R::$x from global scope
Foo
E4:Cannot modify readonly property R::$x
Foo
"
        );
    }

    /// Writes from temporaries: moved into a slot whose old value owns
    /// nothing, copied where the result is used (`$a->p = $a->q = $x`,
    /// `return $this->p = $x`, an argument) or the old value is released
    /// (its destructor's order). Expected output from C PHP 8.5.
    #[test]
    fn property_writes_from_temporaries_match_php() {
        let out = run(r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "~", $this->n, " "; } }
class P {
    public $p = null; public $q = null; public string $s = '';
    public function chain($x) { return $this->p = $this->q = $x . '!'; }
    public function ret($x) { return $this->p = [$x, 1]; }
    public function arg($x) { return strlen($this->s = $x . $x); }
    public function obj($n) { $this->p = new D($n); }
    public function strOverStr($x) { $this->s = $x . '-'; $this->s = $x . '+'; }
}
function f($v) { return is_array($v) ? count($v) : $v; }
for ($i = 0; $i < 3; $i++) {
    $o = new P;
    echo $o->chain("c$i"), ' ', $o->p, ' ', $o->q, "\n";
    $r = $o->ret("r$i"); $r[0] .= 'x'; echo $r[0], ' ', $o->p[0], ' ', f($o->p = ['a', 'b']), "\n";
    echo $o->arg("a$i"), ' ', $o->s, "\n";
    $o->obj("A$i"); $o->obj("B$i"); echo "| "; $o->p = null; echo "\n";
    $o->strOverStr("s$i"); echo $o->s, "\n";
    $t = new D("T$i"); $o->q = $t; unset($t); echo "kept "; $o->q = 1; echo "\n";
}
"#);
        assert_eq!(
            out,
            r"c0! c0! c0!
r0x r0 2
4 a0a0
~A0 | ~B0 
s0+
kept ~T0 
c1! c1! c1!
r1x r1 2
4 a1a1
~A1 | ~B1 
s1+
kept ~T1 
c2! c2! c2!
r2x r2 2
4 a2a2
~A2 | ~B2 
s2+
kept ~T2 
"
        );
    }

    /// Plain writes over values that own nothing (null, a bool, an int, a
    /// float), with the result used and not, and the initialization of an
    /// uninitialized typed slot: the old value is never released, the
    /// result is a copy. Expected output from C PHP 8.5.
    #[test]
    fn property_writes_over_scalars_match_php() {
        let out = run(r"<?php
class Q { public $p = 0; public int $i; public ?string $s = null; public $o = 1.5; }
$q = new Q; $str = 'x'; $obj = new stdClass;
for ($k = 0; $k < 3; $k++) {
    $r = $q->p = $k; echo $r, ' ', $q->p, ' ';
    $q->p = $str . $k; echo $q->p, ' ';
    $r = $q->p = 7; echo $r, ' ', $q->p, ' ';
    $q->p = true; var_dump($q->p);
    $r = $q->o = null; var_dump($r, $q->o);
    $q->o = $obj; echo get_class($q->o), ' ';
    $r = $q->o = 2.5; echo $r, ' ';
    if ($k == 0) { $r = $q->i = 5; echo $r, ' ', $q->i, ' '; } else { $q->i = $k; echo $q->i, ' '; }
    $r = $q->s = $str; echo $r, $q->s, ' ';
    $q->s = null; var_dump($q->s);
}
");
        assert_eq!(
            out,
            r"0 0 x0 7 7 bool(true)
NULL
NULL
stdClass 2.5 5 5 xx NULL
1 1 x1 7 7 bool(true)
NULL
NULL
stdClass 2.5 1 xx NULL
2 2 x2 7 7 bool(true)
NULL
NULL
stdClass 2.5 2 xx NULL
"
        );
    }

    #[test]
    fn dedicated_property_ops_execute_correctly() {
        let out = run(r#"<?php
class Test {
    public $p = 10;
    public $arr = ['a' => 1, 'b' => 'hello'];
    public $str = 'foo';
}

$o = new Test();
// Read
echo $o->p, "\n";
echo $o->arr['a'], "\n";
echo $o->arr['b'], "\n";

// Write
$o->p = 20;
echo $o->p, "\n";
$o->arr['a'] = 42;
echo $o->arr['a'], "\n";
$o->arr[] = 100;
echo $o->arr[0], "\n";

// Assign-op
$o->p += 5;
echo $o->p, "\n";
$o->p /= 5;
echo $o->p, "\n";
$o->str .= 'bar';
echo $o->str, "\n";
$o->arr['a'] += 8;
echo $o->arr['a'], "\n";

// Inc/dec
$o->p++;
echo $o->p, "\n";
$o->arr['a']--;
echo $o->arr['a'], "\n";

// Isset/empty
echo isset($o->p) ? "1\n" : "0\n";
echo empty($o->p) ? "1\n" : "0\n";
echo isset($o->arr['a']) ? "1\n" : "0\n";
echo empty($o->arr['a']) ? "1\n" : "0\n";
echo isset($o->nonexistent) ? "1\n" : "0\n";
"#);

        assert_eq!(
            out,
            "10\n1\nhello\n20\n42\n100\n25\n5\nfoobar\n50\n6\n49\n1\n0\n1\n0\n0\n"
        );
    }

    /// Cached reads, writes and `isset`/`empty` of declared and dynamic
    /// properties in loops (the hits), with the cases they leave to the
    /// generic path: typed coercion, `__get`/`__isset` after `unset`,
    /// references in slots and dynamic properties, an object held by
    /// reference, a used assignment result, and released old values.
    #[test]
    fn cached_property_hits_match_php() {
        let out = run(r#"<?php
class T { public $p = 1; public int $n = 0; public ?T $t = null; public $u; }
class M { public $a = 1; function __get($k) { return "get:$k"; } function __isset($k) { return $k === 'a'; } }
$o = new stdClass; $o->v = 1;
$t = new T; $m = new M;
$r = [];
for ($i = 0; $i < 3; $i++) {
    $o->v = $o->v + $i;          // dynamic read + write
    $r[] = $o->v;
    $r[] = isset($o->v) ? 'set' : 'unset';
    $r[] = empty($o->w) ? 'empty' : 'full';
    $t->p = $i * 2;              // declared write
    $r[] = $t->p;
    $t->n = "5";                 // typed coercion (generic path)
    $r[] = var_export($t->n, true);
    $t->t = $t;                  // class-typed
    $r[] = $t->t === $t ? 'same' : 'diff';
    $r[] = isset($t->u) ? 'u' : 'no-u';
    $r[] = empty($t->p) ? 'e' : 'ne';
    unset($m->a);
    $r[] = $m->a;                 // __get after unset
    $r[] = isset($m->a) ? 'i' : 'ni';
    $m->a = $i;
    $r[] = $m->a;
}
// a reference in a declared slot and in a dynamic property
$x = 10; $t->p = &$x; $o->v = &$x;
for ($i = 0; $i < 2; $i++) { $t->p = $i; $o->v = $o->v + 1; $r[] = "$x/{$t->p}/{$o->v}"; }
unset($x);
// a reference holding the object
$ref = &$t; for ($i = 0; $i < 2; $i++) { $ref->p = $i + 100; $r[] = $ref->p; $r[] = isset($ref->p) ? 's' : 'n'; }
// result of an assignment used
for ($i = 0; $i < 2; $i++) { $y = $o->z = $i; $r[] = $y; $r[] = $o->z; }
// objects replaced in a slot are released
class D { function __construct(public $id) {} function __destruct() { echo "d{$this->id} "; } }
$h = new stdClass; $h->d = null;
for ($i = 0; $i < 3; $i++) { $h->d = new D($i); }
unset($h); echo "\n";
echo implode(',', $r), "\n";"#);
        assert_eq!(out, "d0 d1 d2 \n1,set,empty,0,5,same,no-u,e,get:a,i,0,2,set,empty,2,5,same,no-u,ne,get:a,i,1,4,set,empty,4,5,same,no-u,ne,get:a,i,2,1/1/1,2/2/2,100,s,101,s,0,0,1,1\n");
    }

    /// Cached `++`/`--` and compound assignments: int overflow into a
    /// float, typed-property overflow and coercion errors, strings, and a
    /// dynamic property.
    #[test]
    fn cached_property_incdec_and_assign_ops_match_php() {
        let out = run(r#"<?php
class N { public $a = PHP_INT_MAX - 1; public int $n = PHP_INT_MAX - 1; public float $f = 1.5; public $s = 'x'; }
$o = new N; $r = [];
for ($i = 0; $i < 2; $i++) { $o->a++; $r[] = var_export($o->a, true); }
for ($i = 0; $i < 2; $i++) { $o->f += 1; $r[] = var_export($o->f, true); $r[] = var_export($o->f--, true); }
for ($i = 0; $i < 2; $i++) { $o->s .= 'y'; $r[] = $o->s; }
try { for ($i = 0; $i < 2; $i++) { $o->n++; $r[] = $o->n; } } catch (Error $e) { $r[] = $e->getMessage(); }
try { for ($i = 0; $i < 2; $i++) { $o->n += 0; $o->n -= -1; $r[] = $o->n; } } catch (TypeError $e) { $r[] = get_class($e) . ': ' . $e->getMessage(); }
$d = new stdClass; $d->c = 0;
for ($i = 0; $i < 3; $i++) { $d->c += 2; $d->c++; $r[] = $d->c; }
echo implode(',', $r), "\n";"#);
        assert_eq!(out, "9223372036854775807,9.223372036854776E+18,2.5,2.5,2.5,2.5,xy,xyy,9223372036854775807,Cannot increment property N::$n of type int past its maximal value,TypeError: Cannot assign float to property N::$n of type int,3,6,9\n");
    }

    /// `$x = isset($o->p)` / `$x = empty($o->p)` with the assignment folded
    /// into the hit: variables holding scalars, a string, an array, and a
    /// reference (left to the assignment).
    #[test]
    fn folded_isset_assignment_matches_php() {
        let out = run(r#"<?php
class T { public $p = 1; public $q; function run() { $r = []; for ($i = 0; $i < 2; $i++) { $a = isset($this->p); $b = empty($this->q); $r[] = var_export($a, true) . '/' . var_export($b, true); } return $r; } }
$t = new T; $r = $t->run();
$s = 'str'; $z = [1];
for ($i = 0; $i < 2; $i++) { $s = isset($t->p); $z = empty($t->p); $r[] = var_export($s, true) . '/' . var_export($z, true); }
$v = 5; $w = &$v;
for ($i = 0; $i < 2; $i++) { $w = isset($t->q); $r[] = var_export($v, true); }
echo implode(',', $r), "\n";"#);
        assert_eq!(
            out,
            "true/true,true/true,true/false,true/false,false,false\n"
        );
    }

    /// The plain hits (`plain_hit`: the object fetched first, then the
    /// entry or the alternate for its class) at polymorphic sites: a base
    /// class's method writing, appending, reading, testing and
    /// incrementing for its subclasses, and a `$cv->p` site over more
    /// unrelated classes than the alternates hold, the property at a
    /// different slot in each. Also a reference in the slot, `__get` of an
    /// unset declared property, readonly and type errors, a dynamic
    /// property, the assignment's result and copy-on-write of an array
    /// property. Expected output from `/usr/bin/php8.5`.
    #[test]
    fn polymorphic_plain_hits_match_php() {
        let out = run(r#"<?php
class Base {
    public $a = [];
    public $n = 0;
    public int $t = 0;
    public function run($k, $v) {
        $this->a[$k] = $v;
        $this->a[] = $v;
        $x = $this->a[$k];
        $i = isset($this->a[$k]) ? 'Y' : 'N';
        $e = empty($this->a['zz']) ? 'E' : 'F';
        $r = $this->n = $v;
        $this->n++;
        $this->t = "7";
        return $x . $i . $e . $r . $this->n . $this->t . count($this->a);
    }
}
class A extends Base { public $pad1 = 1; }
class B extends Base { public $pad1 = 1; public $pad2 = 2; }
class C extends Base {
    public function __get($name) { return "magic:$name"; }
}
$objs = [new Base, new A, new B, new C, new A, new B];
for ($j = 0; $j < 3; $j++) {
    foreach ($objs as $o) { echo get_class($o), ':', $o->run("k$j", $j), ' '; }
    echo "\n";
}
$o = new A;
$ref = &$o->n;
echo $o->run('r', 5), ' ', $ref, "\n";
unset($ref);
echo $o->run('r', 6), "\n";
$c = new C;
unset($c->n);
echo $c->n, "\n";
class RO { public function __construct(public readonly int $v) {} public function set($x) { $this->v = $x; } }
$r = new RO(1);
try { $r->set(2); } catch (Error $e) { echo $e->getMessage(), "\n"; }
$b = new Base;
try { $b->t = "x"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
#[AllowDynamicProperties]
class Dyn { public function get() { return $this->d ?? 'none'; } public function set($v) { $this->d = $v; } }
$d1 = new Dyn; $d2 = new Dyn;
echo $d1->get(), ' '; $d1->set(3); echo $d1->get(), ' ', $d2->get(), "\n";
$a = new A; $a->a = [1, 2]; $copy = $a->a; $a->run(0, 9); echo "[", $copy[0], ",", $copy[1], "][", $a->a[0], ",", $a->a[1], ",", $a->a[2], "]\n";
class X1 { public $v = 'x1'; public $w = []; }
class X2 { public $p = 0; public $v = 'x2'; public $w = []; }
class X3 { public $p = 0; public $q = 0; public $v = 'x3'; public $w = []; }
class X4 { public $p = 0; public $q = 0; public $r = 0; public $v = 'x4'; public $w = []; }
class X5 { public $p = 0; public $q = 0; public $r = 0; public $s = 0; public $v = 'x5'; public $w = []; }
function poke($o, $i) { $o->v = $o->v . $i; $o->w[] = $i; $o->w[$i] = $i; return $o->v . (isset($o->w[$i]) ? count($o->w) : '-'); }
$xs = [new X1, new X2, new X3, new X4, new X5];
for ($i = 0; $i < 3; $i++) { foreach ($xs as $x) { echo poke($x, $i), ' '; } echo "\n"; }
"#);
        assert_eq!(
            out,
            "Base:0YE0172 A:0YE0172 B:0YE0172 C:0YE0172 A:0YE0172 B:0YE0172 \n\
             Base:1YE1274 A:1YE1274 B:1YE1274 C:1YE1274 A:1YE1274 B:1YE1274 \n\
             Base:2YE2376 A:2YE2376 B:2YE2376 C:2YE2376 A:2YE2376 B:2YE2376 \n\
             5YE5672 6\n\
             6YE6773\n\
             magic:n\n\
             Cannot modify readonly property RO::$v\n\
             Cannot assign string to property Base::$t of type int\n\
             none 3 none\n\
             [1,2][9,2,9]\n\
             x101 x201 x301 x401 x501 \n\
             x1012 x2012 x3012 x4012 x5012 \n\
             x10123 x20123 x30123 x40123 x50123 \n"
        );
    }

    /// The property ops in loops, where they run in the frame-local hot
    /// loop (`prop_op_in`): hits on `$this` and on a variable held by
    /// reference, and every fallback (typed overflow, readonly, coercion,
    /// uninitialized, magic methods, unset slots, dynamic properties,
    /// visibility). Expected output from `/usr/bin/php8.5 -n`.
    #[test]
    fn hot_loop_property_ops_match_php() {
        let out = run(r#"<?php
class A {
    public int $n = 0;
    public $u = 1;
    public ?A $next = null;
    public int $big = PHP_INT_MAX - 2;
    public float $fl = 0.5;
    public readonly int $ro;
    public int $un;
    function __construct() { $this->ro = 7; }
    function loop() {
        $s = 0;
        for ($i = 0; $i < 5; $i++) {
            $this->n += 2;
            $this->u = $this->n * 3;
            $this->u++;
            ++$this->n;
            $this->fl *= 2;
            $s += $this->u;
            $x = isset($this->next);
            $y = empty($this->u);
            try { $this->big++; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
        }
        var_dump($s, $this->n, $this->u, $this->fl, $x, $y, $this->big);
    }
}
$a = new A; $a->loop();
$b = new A; $r = &$b;
for ($i = 0; $i < 3; $i++) { $r->u = $i; $r->n += $i; $v = $r->u; }
var_dump($v, $b->n);
try { for ($i = 0; $i < 2; $i++) { $b->ro = 1; } } catch (Error $e) { echo $e->getMessage(), "\n"; }
for ($i = 0; $i < 2; $i++) { echo isset($b->un) ? "set" : "unset", "\n"; }
try { for ($i = 0; $i < 2; $i++) { echo $b->un; } } catch (Error $e) { echo $e->getMessage(), "\n"; }
for ($i = 0; $i < 3; $i++) { try { $b->n = $i == 2 ? "x" : "5"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } var_dump($b->n); }
class M { private $data = []; public $real = 1;
  function __get($k) { echo "get $k\n"; return 3; }
  function __set($k, $v) { echo "set $k\n"; }
  function __isset($k) { echo "isset $k\n"; return true; } }
$m = new M;
for ($i = 0; $i < 2; $i++) { $z = $m->virt; $m->virt = 1; $q = isset($m->virt); $m->real += $z; }
var_dump($m->real);
unset($m->real);
for ($i = 0; $i < 2; $i++) { $z = $m->real; }
$o = new stdClass; $o->d = 1;
for ($i = 0; $i < 3; $i++) { $o->d += $i; $o->d++; $w = $o->d; $o->e = $w; }
var_dump($o);
#[AllowDynamicProperties]
class D { public $p = 1; }
$d = new D;
for ($i = 0; $i < 2; $i++) { $d->dyn = $i; }
var_dump($d);
class P { private $priv = 1; }
$p = new P;
try { for ($i = 0; $i < 2; $i++) { echo $p->priv; } } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#);
        assert_eq!(
            out,
            r#"TypeError: Cannot increment property A::$big of type int past its maximal value
TypeError: Cannot increment property A::$big of type int past its maximal value
TypeError: Cannot increment property A::$big of type int past its maximal value
int(125)
int(15)
int(43)
float(16)
bool(false)
bool(false)
int(9223372036854775807)
int(2)
int(3)
Cannot modify readonly property A::$ro
unset
unset
Typed property A::$un must not be accessed before initialization
int(5)
int(5)
Cannot assign string to property A::$n of type int
int(5)
get virt
set virt
isset virt
get virt
set virt
isset virt
int(7)
get real
get real
object(stdClass)#5 (2) {
  ["d"]=>
  int(7)
  ["e"]=>
  int(7)
}
object(D)#6 (2) {
  ["p"]=>
  int(1)
  ["dyn"]=>
  int(1)
}
Cannot access private property P::$priv
"#
        );
    }

    /// `new` in loops, where a class without a constructor is created in
    /// the frame-local hot loop (`new_in`): defaults evaluated on the first
    /// `new`, handle reuse order, constructors, `Throwable`s, abstract
    /// classes. Expected output from `/usr/bin/php8.5 -n`.
    #[test]
    fn hot_loop_new_matches_php() {
        let out = run(r#"<?php
class K { const C = 5; public $a = [1, 2]; public $b = self::C * 2; public int $t; }
class Ctor { public $v; function __construct() { $this->v = 1; echo "ctor\n"; } }
abstract class Ab {}
class E extends Exception {}
$ids = [];
for ($i = 0; $i < 4; $i++) {
    $k = new K;
    $k->a[] = $i;
    $ids[] = spl_object_id($k);
    $c = new Ctor;
    $e = new E;
}
var_dump($k, $ids, $e->getLine());
$keep = [];
for ($i = 0; $i < 3; $i++) { $keep[] = new K; }
echo count($keep), " ", spl_object_id($keep[2]), "\n";
for ($i = 0; $i < 2; $i++) { try { $x = new Ab; } catch (Error $err) { echo $err->getMessage(), "\n"; } }
for ($i = 0; $i < 2; $i++) { $o = new stdClass; $o->n = $i; }
var_dump($o);
"#);
        assert_eq!(
            out,
            r#"ctor
ctor
ctor
ctor
object(K)#2 (2) {
  ["a"]=>
  array(3) {
    [0]=>
    int(1)
    [1]=>
    int(2)
    [2]=>
    int(3)
  }
  ["b"]=>
  int(10)
  ["t"]=>
  uninitialized(int)
}
array(4) {
  [0]=>
  int(1)
  [1]=>
  int(4)
  [2]=>
  int(3)
  [3]=>
  int(2)
}
int(12)
3 6
Cannot instantiate abstract class Ab
Cannot instantiate abstract class Ab
object(stdClass)#9 (1) {
  ["n"]=>
  int(1)
}
"#
        );
    }

    /// `new C(...)` of a class with a constructor on the dispatch loop's
    /// hot path (`crate::props::new_with_ctor`): handle reuse, inherited
    /// constructor scope, promoted and readonly properties, destructor
    /// order, a private constructor, an argument that throws
    /// (`ZEND_LIVE_NEW`), `WeakMap` keys and GC roots. Expected
    /// output from `/usr/bin/php8.5 -n`, except the root count
    /// (`gc_status()["roots"]`): 8.5 reports 5, buffering the array
    /// `implode()` releases (`GC_TRY_DTOR_NO_REF`), and this collector
    /// buffers objects only (see TODO.md), so it reports 4.
    #[test]
    fn new_with_constructor_matches_php() {
        let out = run(r#"<?php
class P { public $x; public $y;
    function __construct($x, $y) { $this->x = $x; $this->y = $y; } }
class Base { private $secret; protected $n;
    function __construct($n) { $this->secret = "s$n"; $this->n = $n; }
    function secret() { return $this->secret; } }
class Child extends Base {}
class D { function __construct(public int $v, public readonly string $tag = "t") {}
    function __destruct() { echo "~D{$this->v} "; } }
class Priv { private function __construct() { echo "priv\n"; }
    static function make() { return new Priv; } }
class E { function __construct($a) { echo "ctor\n"; } function __destruct() { echo "dtor E\n"; } }
function boom() { throw new Exception("boom"); }
$ids = [];
for ($i = 0; $i < 4; $i++) { $p = new P($i, $i + 1); $ids[] = spl_object_id($p); }
echo implode(",", $ids), " ", $p->x + $p->y, "\n";
$c = new Child(7);
echo $c->secret(), "\n";
var_dump($c);
for ($i = 0; $i < 3; $i++) { $d = new D($i); }
echo "\n";
unset($d);
echo "\n";
$d = new D(9, "z");
var_dump($d);
$d = null;
echo "\n";
try { $x = new Priv; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$q = Priv::make();
try { $e1 = new E(boom()); } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; }
$e2 = new E(1);
$e2 = null;
$wm = new WeakMap;
for ($i = 0; $i < 3; $i++) { $k = new P($i, 0); $wm[$k] = new D(100 + $i); echo spl_object_id($k), " "; }
echo count($wm), "\n";
unset($k);
echo count($wm), "\n";
$objs = [];
for ($i = 0; $i < 5; $i++) { $objs[] = new P($i, $i); }
$objs = null;
$s = gc_status();
echo $s['roots'], "\n";
$a = new P(1, 2); $b = new P(3, 4);
echo spl_object_id($a), spl_object_id($b), "\n";
$a = null;
$z = new P(5, 6);
echo spl_object_id($z), "\n";
for ($i = 0; $i < 100; $i++) { $t = new P($i, "s$i"); }
echo spl_object_id($t), " ", $t->y, "\n";
"#);
        assert_eq!(
            out,
            r#"1,2,1,2 7
s7
object(Child)#1 (2) {
  ["secret":"Base":private]=>
  string(2) "s7"
  ["n":protected]=>
  int(7)
}
~D0 ~D1 
~D2 
object(D)#3 (2) {
  ["v"]=>
  int(9)
  ["tag"]=>
  string(1) "z"
}
~D9 
Error: Call to private Priv::__construct() from global scope
priv
caught boom
ctor
dtor E
5 ~D100 8 ~D101 7 1
~D102 0
4
109
10
8 s99
"#
        );
    }
}
