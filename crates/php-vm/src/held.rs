// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The operand of an op that works on a fetch's result (`$a[$k]++`,
//! `$o->list[$k] .= $x`): an `IS_VAR` that points at the element or property
//! (`IS_INDIRECT`), which its container may free or move as soon as PHP code
//! runs: an error handler, a `__toString()`.
//!
//! An op that is about to run PHP code calls [`Operand::hold`] first and
//! [`Operand::settle`] afterwards, which finds the element again. Only the
//! branches that run PHP code do this; the others use the pointer as it is.
//!
//! The container is noted without a count of its own: a counted array would
//! be separated when the PHP code writes to it, and that write would be lost
//! or the op's.

use crate::object::data_unchecked;
use crate::vm::Vm;
use crate::vm_stack::ExecuteData;
use crate::zend_execute::{frame_this, OpArray};
use crate::zend_op::{ex_var, op, ZendOp, IS_CV, IS_UNUSED, IS_VAR};
use php_runtime::{ArrayKey, HashTable, Obj, ObjWeak, Value, WeakZArray};
use std::cell::OnceCell;
use std::mem::ManuallyDrop;
use std::ptr;

/// Where the value an operand points at lives.
enum Place {
    /// A slot that outlives the op: the frame's, a static property's.
    Fixed(*mut Value),
    /// An array's element.
    Element(WeakZArray, ArrayKey),
    /// A global variable the main script has no compiled variable for.
    Global(*const HashTable, ArrayKey),
    /// A declared property.
    Property(ObjWeak, usize),
}

/// The first operand of an op, its `IS_VAR` pointing at a value.
pub(crate) struct Operand {
    op: Option<(*mut ExecuteData, *const ZendOp)>,
    place: OnceCell<Place>,
}

impl Operand {
    /// An operand that needs no holding: a compiled variable, a temporary.
    pub(crate) const fn fixed() -> Operand {
        Operand {
            op: None,
            place: OnceCell::new(),
        }
    }

    /// `opline`'s first operand, an `IS_VAR`.
    ///
    /// # Safety
    /// `opline` is the op `ex` runs, its operand live, until the last use of
    /// this.
    pub(crate) const unsafe fn of(ex: *mut ExecuteData, opline: *const ZendOp) -> Operand {
        Operand {
            op: Some((ex, opline)),
            place: OnceCell::new(),
        }
    }

    /// Notes where the value lives, before PHP code runs for the first time
    /// (later calls do nothing).
    #[cold]
    #[inline(never)]
    pub(crate) fn hold(&self, vm: &Vm) {
        if let Some((ex, opline)) = self.op {
            // SAFETY: the promise of `of`; no PHP code has run since the
            // fetch, or the op it ran in has settled its operand.
            self.place
                .get_or_init(|| unsafe { find_place(vm, ex, opline) });
        }
    }

    /// The value, which was at `p`: where it is now, or `None` when its
    /// container is gone or no longer has it.
    pub(crate) fn find(&self, p: *mut Value) -> Option<*mut Value> {
        match self.place.get() {
            None => Some(p),
            // SAFETY: the globals live as long as the VM.
            Some(place) => unsafe { place.value() },
        }
    }

    /// Whether the value was there when it was held and is no more.
    pub(crate) fn gone(&self) -> bool {
        self.find(ptr::null_mut()).is_none()
    }

    /// [`find`](Self::find), and the operand pointed there (at nothing when
    /// the value is gone), for the ops that use it after this one.
    pub(crate) fn settle(&self, p: *mut Value) -> Option<*mut Value> {
        let now = self.find(p);
        if let (Some((ex, opline)), Some(place)) = (self.op, self.place.get()) {
            if !matches!(place, Place::Fixed(_)) {
                // SAFETY: the op's operand, an `IS_INDIRECT`, which needs no
                // release.
                unsafe {
                    ptr::write(
                        ex_var(ex, (*opline).op1),
                        now.map_or(Value::Null, Value::indirect),
                    );
                }
            }
        }
        now
    }
}

/// Runs `f`, which reads another operand of the op `opline` (a property's
/// name converted by a `__toString()`, an undefined variable reported: PHP
/// code), while the first one, an `IS_VAR` if `T1` says so, is held: from then
/// on it points at the value's present place, or is null when that is gone, so
/// it has to be read after this.
///
/// # Safety
/// As [`Operand::of`]'s.
#[inline(always)]
#[allow(clippy::inline_always)] // nothing but `f` for the other operands
pub(crate) unsafe fn beside_op1<const T1: u8, T>(
    vm: &mut Vm,
    ex: *mut ExecuteData,
    opline: *const ZendOp,
    f: impl FnOnce(&mut Vm) -> T,
) -> T {
    if T1 != IS_VAR {
        return f(vm);
    }
    // SAFETY: the caller's.
    unsafe {
        let at = Operand::of(ex, opline);
        at.hold(vm);
        let r = f(vm);
        let slot = ex_var(ex, (*opline).op1);
        at.settle((*slot).as_indirect().unwrap_or(slot));
        r
    }
}

/// [`beside_op1`] of an op on an object's property: when the variable the
/// object was in is gone, the op goes on with the object, or with an empty
/// one if that is gone as well (what is written to it goes with it).
///
/// # Safety
/// As [`Operand::of`]'s.
#[inline(always)]
#[allow(clippy::inline_always)] // nothing but `f` for the other operands
pub(crate) unsafe fn beside_object<const T1: u8, T>(
    vm: &mut Vm,
    ex: *mut ExecuteData,
    opline: *const ZendOp,
    f: impl FnOnce(&mut Vm) -> T,
) -> T {
    if T1 != IS_VAR {
        return f(vm);
    }
    // SAFETY: the caller's.
    unsafe {
        let slot = ex_var(ex, (*opline).op1);
        let object = (*slot)
            .as_indirect()
            .and_then(|p| (*p).deref().as_object().map(Obj::downgrade));
        let r = beside_op1::<T1, T>(vm, ex, opline, f);
        if let (Some(object), None) = (object, (*slot).as_indirect()) {
            let object = object.upgrade().map(Value::Object);
            ptr::write(slot, object.unwrap_or_else(|| vm.std_object()));
        }
        r
    }
}

impl Place {
    /// # Safety
    /// The VM whose globals this may name is alive.
    unsafe fn value(&self) -> Option<*mut Value> {
        match self {
            Place::Fixed(p) => Some(*p),
            Place::Element(table, key) => {
                let mut table = table.upgrade()?;
                // (The table stays: the handle that kept it alive does. The
                // element is asked for as one to write, as anything may be
                // stored in it: `UNCOUNTED_VALS` in `php_runtime`'s array.rs.)
                // SAFETY: nothing else has the table borrowed between two ops.
                let v = unsafe { table.table_mut_shared() }?.get_mut(key)?;
                Some(ptr::from_mut(v).cast::<Value>())
            }
            Place::Global(globals, key) => {
                // (Read-only is enough here: the fetch that found the variable
                // first lent its slot (`symtab_find_or_add_slot`), and the
                // table of the globals is never said to hold uncounted values
                // only after that.)
                // SAFETY: the caller's: the VM they belong to is alive.
                let v = unsafe { (**globals).get(key) }?;
                Some(v.as_indirect().unwrap_or(ptr::from_ref(v).cast_mut()))
            }
            Place::Property(object, index) => {
                let object = object.upgrade()?;
                // SAFETY: the slot is used before anything borrows it.
                let slot = unsafe { data_unchecked(&object).slots.slot_for_write(*index) };
                // SAFETY: a slot of a live object, always initialised.
                slot.filter(|p| unsafe { !(**p).is_undef() })
            }
        }
    }
}

/// Finds the container of the value `opline`'s operand points at, from the
/// fetch that made the operand.
///
/// # Safety
/// The operand and the fetch's own operands are as the fetch left them.
#[allow(clippy::cast_ptr_alignment)] // an op array is one of its own
unsafe fn find_place(vm: &Vm, ex: *mut ExecuteData, opline: *const ZendOp) -> Place {
    // SAFETY: the caller's; the ops walked are the op array's.
    unsafe {
        let slot = ex_var(ex, (*opline).op1);
        let Some(p) = (*slot).as_indirect() else {
            return Place::Fixed(slot);
        };
        let oa: &OpArray = &*(*ex).func.cast::<OpArray>();
        let first = oa.block.ops().as_ptr();
        let mut fetch = opline;
        while fetch > first {
            fetch = fetch.sub(1);
            if (*fetch).result_type != IS_VAR || (*fetch).result != (*opline).op1 {
                continue;
            }
            let place = match (*fetch).opcode {
                op::FETCH_DIM_W
                | op::FETCH_DIM_RW
                | op::FETCH_DIM_FUNC_ARG
                | op::FETCH_DIM_UNSET
                | op::FETCH_LIST_W => container(ex, fetch).and_then(|c| element(&c, p)),
                op::FETCH_OBJ_W
                | op::FETCH_OBJ_RW
                | op::FETCH_OBJ_FUNC_ARG
                | op::FETCH_OBJ_UNSET => {
                    container(ex, fetch).and_then(|c| property(c.as_object()?, p))
                }
                op::FETCH_W | op::FETCH_RW | op::FETCH_FUNC_ARG | op::FETCH_UNSET => vm
                    .globals
                    .key_of_value(p)
                    .map(|key| Place::Global(&raw const vm.globals, key)),
                _ => return Place::Fixed(p),
            };
            debug_assert!(
                place.is_some()
                    || matches!(
                        (*fetch).opcode,
                        op::FETCH_W | op::FETCH_RW | op::FETCH_FUNC_ARG | op::FETCH_UNSET
                    ),
                "the container of a fetched value is not where the fetch (opcode {}) read it",
                (*fetch).opcode
            );
            return place.unwrap_or(Place::Fixed(p));
        }
        Place::Fixed(p)
    }
}

/// The element of array `c` at `p`.
fn element(c: &Value, p: *mut Value) -> Option<Place> {
    let a = c.as_array()?;
    let key = a.table().key_of_value(p)?;
    Some(Place::Element(a.watch(), key))
}

/// The property of `o` at `p`: a declared one, or an element of its table;
/// of a lazy proxy, its instance's.
fn property(o: &Obj, p: *mut Value) -> Option<Place> {
    // SAFETY: a value's object is this VM's; the slots are only compared.
    let data = unsafe { data_unchecked(o) };
    // SAFETY: as above: an address, which nothing reads or writes.
    let slot = |i| unsafe { data.slots.slot_for_write(i) };
    let index = slot(0)
        .and_then(|first| p.addr().checked_sub(first.addr()))
        .map(|offset| offset / size_of::<Value>())
        .filter(|&i| slot(i) == Some(p));
    if let Some(index) = index {
        return Some(Place::Property(o.downgrade(), index));
    }
    if let Some(table) = data.dynamic.borrow().as_ref() {
        if let Some(key) = table.table().key_of_value(p) {
            return Some(Place::Element(table.watch(), key));
        }
    }
    let lazy = data.extra()?.lazy.borrow();
    property(lazy.as_ref()?.instance.as_ref()?, p)
}

/// The container `fetch` read, a reference's value looked through.
///
/// # Safety
/// As [`find_place`]'s.
unsafe fn container(ex: *mut ExecuteData, fetch: *const ZendOp) -> Option<Value> {
    // SAFETY: the caller's.
    unsafe {
        if (*fetch).op1_type == IS_UNUSED {
            return frame_this(ex).cloned().map(Value::Object);
        }
        let slot = ex_var(ex, (*fetch).op1);
        if (*fetch).op1_type == IS_CV {
            return Some((*slot).deref());
        }
        if let Some(c) = (*slot).as_indirect() {
            return Some((*c).deref());
        }
        if (*slot).is_undef() {
            return released(slot).map(|v| Value::deref(&v));
        }
        Some((*slot).deref())
    }
}

/// Releases the temporary a fetch read its container from, the slot left
/// undefined but still telling what it held, for [`find_place`]: `f()` in
/// `f()->list[$k]++`, whose object something else holds.
///
/// # Safety
/// `slot` is a live `IS_VAR` with a counted value.
#[inline(always)]
#[allow(clippy::inline_always)] // part of the fetch's handler
pub(crate) unsafe fn take_container(slot: *mut Value) -> Value {
    // SAFETY: the caller's; `u2` of an undefined value is nobody's, and the
    // type in the low half of the second word is `IS_UNDEF` (0).
    unsafe {
        let v = ptr::read(slot);
        let words = slot.cast::<[u64; 2]>();
        let [value, info] = words.read();
        words.write([value, info << 32]);
        v
    }
}

/// What [`take_container`] took from `slot`, still alive (the value found
/// in it is).
///
/// # Safety
/// As [`find_place`]'s.
unsafe fn released(slot: *mut Value) -> Option<ManuallyDrop<Value>> {
    // SAFETY: the caller's.
    unsafe {
        let [value, info] = slot.cast::<[u64; 2]>().read();
        if info >> 32 == 0 {
            return None;
        }
        let v = [value, info >> 32];
        Some(ManuallyDrop::new(ptr::read(
            ptr::from_ref(&v).cast::<Value>(),
        )))
    }
}
