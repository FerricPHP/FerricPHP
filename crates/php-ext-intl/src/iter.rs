// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `IntlIterator`: wraps a native element source (string enumerations,
//! break iterator boundaries and parts) as a PHP `Iterator`.

use std::borrow::Cow;

use php_runtime::{Obj, Value, ZStr};
use php_vm::ext::{Args, NativeFn, NativeIterator, QuickMethodFn, VmResult};
use php_vm::Vm;

use crate::core;

/// A native element source (`zend_object_iterator` funcs).
pub(crate) trait IterSource {
    /// Moves to the first element (`None` → rewind unsupported); may
    /// change the iteration index.
    fn rewind(&mut self, vm: &mut Vm, index: &mut i64) -> Option<VmResult<()>>;
    /// Whether there is a current element.
    fn valid(&self) -> bool;
    /// The current element (`null` when invalid).
    fn current(&self) -> Value;
    /// The current key given the iteration index.
    fn key(&self, index: i64) -> Value {
        Value::Int(index)
    }
    /// Advances; may change the iteration index.
    fn move_forward(&mut self, vm: &mut Vm, index: &mut i64) -> VmResult<()>;
    /// The object a parts iterator wraps.
    fn wrapped(&self) -> Option<Obj> {
        None
    }
}

/// The payload of an `IntlIterator`.
pub(crate) struct IterState {
    /// The source.
    pub src: Source,
    /// `zend_object_iterator::index`.
    pub index: i64,
    /// `zoi_with_current::wrapping_obj` of a string enumeration: the
    /// iterator references its own object, a cycle only the collector
    /// breaks (reported by [`gc_payload`]).
    pub wrapping: Option<Obj>,
}

/// The source of an iterator. A list of strings sits inline.
pub(crate) enum Source {
    /// A string enumeration.
    Strings(StringList),
    /// Any other.
    Other(Box<dyn IterSource>),
}

impl std::ops::Deref for Source {
    type Target = dyn IterSource;

    fn deref(&self) -> &(dyn IterSource + 'static) {
        match self {
            Source::Strings(s) => s,
            Source::Other(s) => &**s,
        }
    }
}

impl std::ops::DerefMut for Source {
    fn deref_mut(&mut self) -> &mut (dyn IterSource + 'static) {
        match self {
            Source::Strings(s) => s,
            Source::Other(s) => &mut **s,
        }
    }
}

/// `IntlIterator_object_get_gc` / `zoi_with_current_get_gc`.
pub(crate) fn gc_payload(d: &dyn std::any::Any, v: &mut php_vm::gc::GcVisitor<'_>) {
    if let Some(IterState {
        wrapping: Some(o), ..
    }) = d.downcast_ref::<IterState>()
    {
        v.obj(o);
    }
}

/// A string enumeration (a list fetched up front, either owned or static).
pub(crate) struct StringList {
    items: Cow<'static, [String]>,
    pos: usize,
    started: bool,
}

impl StringList {
    /// Wraps a list.
    pub(crate) fn new(items: impl Into<Cow<'static, [String]>>) -> Self {
        Self {
            items: items.into(),
            pos: 0,
            started: false,
        }
    }
}

impl IterSource for StringList {
    fn rewind(&mut self, _vm: &mut Vm, _index: &mut i64) -> Option<VmResult<()>> {
        self.pos = 0;
        self.started = true;
        Some(Ok(()))
    }

    fn valid(&self) -> bool {
        self.started && self.pos < self.items.len()
    }

    fn current(&self) -> Value {
        if self.valid() {
            Value::Str(ZStr::from(self.items[self.pos].as_str()))
        } else {
            Value::Null
        }
    }

    fn move_forward(&mut self, _vm: &mut Vm, _index: &mut i64) -> VmResult<()> {
        if self.started {
            self.pos += 1;
        } else {
            // `next()` before any rewind fetches the first element.
            self.started = true;
        }
        Ok(())
    }
}

/// Creates an `IntlIterator` (or subclass) object around `src`.
pub(crate) fn wrap(vm: &mut Vm, class: &str, src: Box<dyn IterSource>) -> VmResult<Obj> {
    wrap_source(vm, class, Source::Other(src))
}

fn wrap_source(vm: &mut Vm, class: &str, src: Source) -> VmResult<Obj> {
    let o = core::instantiate(vm, class)?;
    core::set_data(
        &o,
        IterState {
            src,
            index: 0,
            wrapping: None,
        },
    );
    Ok(o)
}

/// Creates an `IntlIterator` over strings (`IntlIterator_from_StringEnumeration`).
pub(crate) fn from_strings(
    vm: &mut Vm,
    items: impl Into<Cow<'static, [String]>>,
) -> VmResult<Value> {
    let o = wrap_source(vm, "IntlIterator", Source::Strings(StringList::new(items)))?;
    // `ZVAL_OBJ_COPY(&zoi->wrapping_obj, Z_OBJ_P(object))`.
    let this = o.clone();
    core::with::<IterState, _>(&o, |s| s.wrapping = Some(this));
    Ok(Value::Object(o))
}

fn fetch(vm: &mut Vm, a: &Args) -> VmResult<Obj> {
    let o = a.this_obj();
    core::reset_both(&o);
    if !core::is_constructed::<IterState>(&o) {
        return Err(core::unconstructed(vm, "IntlIterator"));
    }
    Ok(o)
}

fn current(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let o = fetch(vm, a)?;
    Ok(core::with::<IterState, _>(&o, |s| s.src.current()).unwrap_or_default())
}

fn key(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let o = fetch(vm, a)?;
    Ok(core::with::<IterState, _>(&o, |s| s.src.key(s.index)).unwrap_or_default())
}

fn next(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let o = fetch(vm, a)?;
    core::with::<IterState, _>(&o, |s| {
        let r = s.src.move_forward(vm, &mut s.index);
        s.index += 1;
        r
    })
    .unwrap_or(Ok(()))?;
    Ok(Value::Null)
}

fn rewind(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let o = fetch(vm, a)?;
    let r = core::with::<IterState, _>(&o, |s| s.src.rewind(vm, &mut s.index)).flatten();
    match r {
        Some(r) => r?,
        None => core::errors_set(
            vm,
            &o,
            php_intl::UErrorCode::UNSUPPORTED_ERROR,
            "rewind not supported",
        )?,
    }
    Ok(Value::Null)
}

fn valid(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let o = fetch(vm, a)?;
    Ok(Value::Bool(
        core::with::<IterState, _>(&o, |s| s.src.valid()).unwrap_or(false),
    ))
}

/// `foreach` over an `IntlIterator`: drives the source directly.
struct Foreach(Obj);

impl NativeIterator for Foreach {
    fn rewind(&mut self, vm: &mut Vm) -> VmResult<()> {
        core::with::<IterState, _>(&self.0, |s| {
            s.index = 0;
            let r = s.src.rewind(vm, &mut s.index).unwrap_or(Ok(()));
            // The engine resets the index to -1 and increments it before
            // the first fetch.
            s.index = 0;
            r
        })
        .unwrap_or(Ok(()))
    }

    fn valid(&mut self, _vm: &mut Vm) -> VmResult<bool> {
        Ok(core::with::<IterState, _>(&self.0, |s| s.src.valid()).unwrap_or(false))
    }

    fn current(&mut self, _vm: &mut Vm) -> VmResult<Value> {
        Ok(core::with::<IterState, _>(&self.0, |s| s.src.current()).unwrap_or_default())
    }

    fn key(&mut self, _vm: &mut Vm) -> VmResult<Value> {
        Ok(core::with::<IterState, _>(&self.0, |s| s.src.key(s.index)).unwrap_or_default())
    }

    fn next(&mut self, vm: &mut Vm) -> VmResult<()> {
        core::with::<IterState, _>(&self.0, |s| {
            s.index += 1;
            s.src.move_forward(vm, &mut s.index)
        })
        .unwrap_or(Ok(()))
    }
}

/// The `get_iterator` hook of `IntlIterator`.
pub(crate) fn get_iterator(
    vm: &mut Vm,
    o: &Obj,
    by_ref: bool,
) -> VmResult<Box<dyn NativeIterator>> {
    if by_ref {
        return Err(vm.throw("Exception", "Iteration by reference is not supported"));
    }
    if !core::is_constructed::<IterState>(o) {
        return Err(vm.throw("Exception", "The IntlIterator is not properly constructed"));
    }
    Ok(Box::new(Foreach(o.clone())))
}

/// Pure 0-arg [`QuickMethodFn`] readers for `IntlIterator` and subclasses.
pub(crate) fn quick_method(class: &[u8], method: &[u8]) -> Option<QuickMethodFn> {
    fn q_current(o: &Obj) -> Option<Value> {
        core::with_clean_ref::<IterState, _>(o, |s| s.src.current())
    }
    fn q_key(o: &Obj) -> Option<Value> {
        core::with_clean_ref::<IterState, _>(o, |s| s.src.key(s.index))
    }
    fn q_valid(o: &Obj) -> Option<Value> {
        core::with_clean_ref::<IterState, _>(o, |s| Value::Bool(s.src.valid()))
    }
    match (class, method) {
        (b"IntlIterator", b"current") => Some(q_current),
        (b"IntlIterator", b"key") => Some(q_key),
        (b"IntlIterator", b"valid") => Some(q_valid),
        _ => None,
    }
}

/// Handlers by stub key.
pub(crate) fn handlers() -> Vec<(&'static str, NativeFn)> {
    vec![
        ("IntlIterator::current", current),
        ("IntlIterator::key", key),
        ("IntlIterator::next", next),
        ("IntlIterator::rewind", rewind),
        ("IntlIterator::valid", valid),
    ]
}
