// Derived from php-src Zend/zend_types.h, Zend/zend_variables.h, Zend/zend_variables.c, Zend/zend_gc.h. Similarity metric to original: 2%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   (Zend/zend_types.h) Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Dmitry Stogov <dmitry@php.net>, Xinchen Hui <laruence@php.net>
//   (Zend/zend_variables.h, Zend/zend_variables.c) Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Dmitry Stogov <dmitry@php.net>
//   (Zend/zend_gc.h) Authors: David Wang <planetbeing@gmail.com>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! PHP values: [`Value`], the `zval` of this runtime (`Zend/zend_types.h`),
//! and the handles it holds: [`Obj`] (`zend_object*`), [`Resource`]
//! (`zend_resource*`) and, from `reference.rs`, [`PhpRef`]
//! (`zend_reference*`).
//!
//! # What is taken from php-src
//!
//! * **16 bytes.** A tag and one word, as a zval. Scalars are the word;
//!   everything else is one pointer to a counted block.
//! * **Copying is the tag test and one increment.** Scalars copy as bytes.
//!   A string that is interned, static or kept in its handle is not counted
//!   at all (php-src's `IS_TYPE_REFCOUNTED`; here the string handle says it).
//!   An array that is the shared empty array is not counted either
//!   (`zend_empty_array`).
//! * **Counts are plain 32-bit integers** in the first word of the block,
//!   never atomic, never behind a borrow flag.
//! * **Releasing is the tag test and one decrement**; the code that frees
//!   is out of line, as `rc_dtor_func` is.
//!
//! Every operation is measured against C by `perf/bench/value-bench`.

pub use crate::reference::PhpRef;

use crate::array::ZArray;
use crate::string::ZStr;
use std::alloc::{self, Layout};
use std::any::{Any, TypeId};
use std::cell::Cell;
use std::fmt;
use std::ops::Deref;
use std::ptr::NonNull;

/// A PHP value.
///
/// The variants are in php-src's type order; the tag is the first byte and
/// an `Int`'s payload is at offset 8, which the JIT reads directly
/// (`tests/jit_value_layout.rs`).
#[derive(Debug, Default)]
#[repr(u8)]
pub enum Value {
    /// `IS_NULL`
    #[default]
    Null,
    /// `IS_FALSE` / `IS_TRUE`
    Bool(bool),
    /// `IS_LONG`
    Int(i64),
    /// `IS_DOUBLE`
    Float(f64),
    /// `IS_STRING`
    Str(ZStr),
    /// `IS_ARRAY`
    Array(ZArray),
    /// `IS_OBJECT`
    Object(Obj),
    /// `IS_RESOURCE`
    Resource(Resource),
    /// `IS_REFERENCE`
    Reference(PhpRef),
}

const _: () = assert!(size_of::<Value>() == 16 && size_of::<Option<Value>>() == 16);

/// The first tag whose word is a handle (`Str`); the last is `Reference`.
const TAG_HANDLE: u8 = 4;
/// The tag of `Value::Reference`.
const TAG_REFERENCE: u8 = 8;
const HANDLE_TAGS: u8 = 5;

/// `Z_TRY_ADDREF`: raises the count of what the 16 bytes at `p` (a `Value`
/// or an `Option<Value>`) hold, if it is counted.
///
/// This is php-src's one test for every type (`Z_REFCOUNTED`). It works
/// because every handle is one word at offset 8, every counted block
/// starts with its 32-bit count, and a handle that is not counted (an
/// interned or short string, the empty array) has a low bit set.
///
/// # Safety
///
/// `p` points at a valid `Value` or `Option<Value>`.
#[inline(always)]
pub(crate) unsafe fn addref_raw(p: *const u8) {
    // SAFETY: the tag is the first byte; tags 4 to 8 hold a handle.
    unsafe {
        if (*p).wrapping_sub(TAG_HANDLE) < HANDLE_TAGS {
            let rc = p.add(8).cast::<*mut u32>().read();
            if rc.addr() & 3 == 0 {
                debug_assert!(*rc != u32::MAX, "refcount overflow");
                *rc = (*rc).wrapping_add(1);
            }
        }
    }
}

/// [`addref_raw`] `n` times over, in one increment.
///
/// # Safety
///
/// As [`addref_raw`].
#[inline(always)]
pub(crate) unsafe fn addref_raw_n(p: *const u8, n: u32) {
    // SAFETY: as in `addref_raw`.
    unsafe {
        if (*p).wrapping_sub(TAG_HANDLE) < HANDLE_TAGS {
            let rc = p.add(8).cast::<*mut u32>().read();
            if rc.addr() & 3 == 0 {
                *rc = (*rc).wrapping_add(n);
            }
        }
    }
}

/// `i_zval_ptr_dtor`: releases what the 16 bytes at `p` (a `Value` or an
/// `Option<Value>`) hold. The bytes are left as they were: the caller
/// treats the slot as empty afterwards.
///
/// One test for every type, as php-src's `Z_REFCOUNTED`: the tag is one of
/// the five handle tags and the handle's low bits are clear (an interned or
/// short string, or the empty array, is not counted). Then the count, the
/// first 32 bits of every counted block: the last holder goes out of line
/// to the cold [`drop_last`] (`rc_dtor_func`), any other is one decrement
/// and, for a reference, `gc_check_possible_root`. No jump table and no
/// call while the count stays above zero, where `drop_in_place::<Value>`
/// dispatches on the tag through a table and a call.
///
/// php-src decrements first and destroys at zero; here the test is for 1
/// before the decrement, because an object's last handle lets the object
/// act while it still counts that handle (`release_last`), and the cold
/// path's own release does the decrement.
///
/// # Safety
///
/// `p` points at a valid `Value` or `Option<Value>` that is not used again.
#[inline(always)]
#[allow(clippy::inline_always)] // `i_zval_ptr_dtor` is `zend_always_inline`
pub(crate) unsafe fn drop_raw(p: *mut u8) {
    // SAFETY: as in `addref_raw`; the last holder goes through the type's
    // own release.
    unsafe {
        if (*p).wrapping_sub(TAG_HANDLE) < HANDLE_TAGS {
            let rc = p.add(8).cast::<*mut u32>().read();
            if rc.addr() & 3 == 0 {
                if *rc == 1 {
                    drop_last(p);
                } else {
                    *rc -= 1;
                    // `gc_check_possible_root` of a reference that is not
                    // buffered yet (its `GC_INFO`, the word after the count).
                    // Arrays and objects are buffered by the engine's
                    // release sites (`php_vm::gc`), not by the release.
                    if *p == TAG_REFERENCE {
                        let r = &*p.add(8).cast::<PhpRef>();
                        if r.gc_mark() == 0 && r.holds_collectable() {
                            crate::ref_roots::released(r);
                        }
                    }
                }
            }
        }
    }
}

/// `rc_dtor_func`: the last holder of a counted value lets go. Out of line
/// and cold, so that the inline release ([`drop_raw`]) stays a few
/// instructions wherever it is used.
///
/// # Safety
///
/// `p` points at a valid `Value` or `Option<Value>` holding a counted
/// handle whose count is 1, and is not used again.
#[cold]
#[inline(never)]
unsafe fn drop_last(p: *mut u8) {
    // SAFETY: the caller's.
    unsafe { std::ptr::drop_in_place(p.cast::<Value>()) }
}

impl Clone for Value {
    /// `ZVAL_COPY`: the 16 bytes, and one increment when what they hold is
    /// counted.
    #[inline(always)]
    fn clone(&self) -> Value {
        // SAFETY: the copy is a second holder, which the increment paid for.
        unsafe {
            addref_raw(std::ptr::from_ref(self).cast());
            std::ptr::read(self)
        }
    }
}

impl Value {
    /// `zval_ptr_dtor`: releases the value, as dropping it does, with the
    /// release inline ([`drop_raw`]): a scalar costs the tag test, an
    /// uncounted string one more test, a counted value whose count stays
    /// above zero the decrement, and only the last holder calls out (cold,
    /// `rc_dtor_func`). `drop(v)` is the same release through
    /// `drop_in_place::<Value>`, a call and a jump table; hot paths use
    /// this.
    #[inline(always)]
    #[allow(clippy::inline_always)] // `i_zval_ptr_dtor` is `zend_always_inline`
    pub fn release(self) {
        let mut v = std::mem::ManuallyDrop::new(self);
        // SAFETY: `ManuallyDrop` is `repr(transparent)`: the pointer is to a
        // valid `Value` that nothing uses or drops again.
        unsafe { drop_raw((&raw mut v).cast::<u8>()) }
    }

    /// [`release`](Self::release) of a slot that may be empty (`IS_UNDEF`
    /// is not counted): the same one test, as `None` has a tag that is not
    /// a handle tag.
    #[inline(always)]
    #[allow(clippy::inline_always)] // `i_zval_ptr_dtor` is `zend_always_inline`
    pub fn release_opt(v: Option<Value>) {
        let mut v = std::mem::ManuallyDrop::new(v);
        // SAFETY: as in `release`; `Option<Value>` is 16 bytes with the tag
        // first (`addref_raw` and `drop_raw` take either).
        unsafe { drop_raw((&raw mut v).cast::<u8>()) }
    }

    /// A string value of `s`.
    #[inline]
    #[must_use]
    pub fn string(s: impl Into<ZStr>) -> Value {
        Value::Str(s.into())
    }

    /// A string value of `s` (`ZVAL_STRING`).
    #[inline]
    #[must_use]
    pub fn str(s: impl AsRef<[u8]>) -> Value {
        Value::Str(ZStr::new(s))
    }

    /// The empty array (`ZVAL_EMPTY_ARRAY`): nothing is allocated.
    #[inline]
    #[must_use]
    pub fn empty_array() -> Value {
        Value::Array(ZArray::new())
    }

    /// A list of `values` (keys 0, 1, ...).
    #[must_use]
    pub fn list(values: impl IntoIterator<Item = Value>) -> Value {
        Value::Array(ZArray::from_values(values))
    }

    /// The value behind a reference, or the value itself (`ZVAL_DEREF`).
    #[inline]
    #[must_use]
    pub fn deref(&self) -> Value {
        match self {
            Value::Reference(r) => r.get(),
            other => other.clone(),
        }
    }

    /// `ZVAL_UNREF`: a reference is replaced by its value, moved out when
    /// this is its only holder, else copied.
    pub fn unwrap_reference(&mut self) {
        if let Value::Reference(r) = self {
            let v = if r.refcount() == 1 { r.take() } else { r.get() };
            *self = v;
        }
    }

    /// `ZVAL_MAKE_REF`: the value becomes a reference to itself, unless it
    /// already is one; returns a handle to that reference.
    #[inline]
    pub fn make_ref(&mut self) -> PhpRef {
        if let Value::Reference(r) = self {
            return r.clone();
        }
        let r = PhpRef::new(std::mem::take(self));
        *self = Value::Reference(r.clone());
        r
    }

    /// `Z_ISREF`.
    #[inline(always)]
    #[must_use]
    pub fn is_reference(&self) -> bool {
        matches!(self, Value::Reference(_))
    }

    /// `Z_TYPE == IS_NULL`.
    #[inline(always)]
    #[must_use]
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// The integer, if this is one.
    #[inline(always)]
    #[must_use]
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            _ => None,
        }
    }

    /// The float, if this is one.
    #[inline(always)]
    #[must_use]
    pub fn as_float(&self) -> Option<f64> {
        match self {
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }

    /// The boolean, if this is one.
    #[inline(always)]
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// The string, if this is one.
    #[inline(always)]
    #[must_use]
    pub fn as_str(&self) -> Option<&ZStr> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The string's bytes, if this is a string.
    #[inline(always)]
    #[must_use]
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Str(s) => Some(s.as_bytes()),
            _ => None,
        }
    }

    /// The array, if this is one.
    #[inline(always)]
    #[must_use]
    pub fn as_array(&self) -> Option<&ZArray> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    /// The array's table, writable, if this is an array: the array becomes
    /// this value's alone first (`SEPARATE_ARRAY`).
    #[inline]
    #[must_use]
    pub fn as_array_mut(&mut self) -> Option<&mut crate::array::HashTable> {
        match self {
            Value::Array(a) => Some(a.make_mut()),
            _ => None,
        }
    }

    /// The object, if this is one.
    #[inline(always)]
    #[must_use]
    pub fn as_object(&self) -> Option<&Obj> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    /// `zend_zval_type_name`: the type as error messages name it (`int`,
    /// `string`, ...; an object by its class).
    #[must_use]
    pub fn type_name(&self) -> std::borrow::Cow<'static, str> {
        match self {
            Value::Object(o) => std::borrow::Cow::Owned(o.class_name().to_string_lossy()),
            Value::Reference(r) => r.with(Value::type_name),
            other => std::borrow::Cow::Borrowed(other.kind_name()),
        }
    }

    /// `zend_get_type_by_const` of the value's type: `null`, `bool`,
    /// `int`, `float`, `string`, `array`, `object`, `resource`.
    #[must_use]
    pub fn kind_name(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Str(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
            Value::Resource(_) => "resource",
            Value::Reference(r) => r.with(Value::kind_name),
        }
    }

    /// `gettype()`: `NULL`, `boolean`, `integer`, `double`, `string`,
    /// `array`, `object`, `resource` or `resource (closed)`.
    #[must_use]
    pub fn legacy_type_name(&self) -> &'static str {
        match self {
            Value::Null => "NULL",
            Value::Bool(_) => "boolean",
            Value::Int(_) => "integer",
            Value::Float(_) => "double",
            Value::Str(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
            Value::Resource(r) if r.is_closed() => "resource (closed)",
            Value::Resource(_) => "resource",
            Value::Reference(r) => r.with(Value::legacy_type_name),
        }
    }

    /// `is_scalar()`: a bool, an int, a float or a string.
    #[inline]
    #[must_use]
    pub fn is_scalar(&self) -> bool {
        matches!(
            self,
            Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Str(_)
        )
    }

    /// A scalar or a string: a value whose copy is its bytes or one
    /// string count, and whose release runs no PHP code and frees no
    /// possible cycle.
    #[inline(always)]
    #[must_use]
    pub fn is_plain(&self) -> bool {
        matches!(
            self,
            Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Str(_)
        )
    }

    /// `zend_zval_value_name`: as [`type_name`](Self::type_name), but an
    /// object is its class and a boolean its value.
    #[must_use]
    pub fn value_name(&self) -> String {
        match self {
            Value::Bool(true) => "true".to_string(),
            Value::Bool(false) => "false".to_string(),
            Value::Object(o) => o.class_name().to_string_lossy(),
            Value::Reference(r) => r.with(Value::value_name),
            other => other.type_name().into_owned(),
        }
    }
}

impl From<bool> for Value {
    #[inline(always)]
    fn from(b: bool) -> Value {
        Value::Bool(b)
    }
}
impl From<i64> for Value {
    #[inline(always)]
    fn from(i: i64) -> Value {
        Value::Int(i)
    }
}
impl From<i32> for Value {
    #[inline(always)]
    fn from(i: i32) -> Value {
        Value::Int(i64::from(i))
    }
}
impl From<u32> for Value {
    #[inline(always)]
    fn from(i: u32) -> Value {
        Value::Int(i64::from(i))
    }
}
impl From<f64> for Value {
    #[inline(always)]
    fn from(f: f64) -> Value {
        Value::Float(f)
    }
}
impl From<ZStr> for Value {
    #[inline(always)]
    fn from(s: ZStr) -> Value {
        Value::Str(s)
    }
}
impl From<&ZStr> for Value {
    #[inline(always)]
    fn from(s: &ZStr) -> Value {
        Value::Str(s.clone())
    }
}
impl From<&str> for Value {
    #[inline]
    fn from(s: &str) -> Value {
        Value::Str(ZStr::from(s))
    }
}
impl From<String> for Value {
    #[inline]
    fn from(s: String) -> Value {
        Value::Str(ZStr::from(s))
    }
}
impl From<&[u8]> for Value {
    #[inline]
    fn from(s: &[u8]) -> Value {
        Value::Str(ZStr::from(s))
    }
}
impl<const N: usize> From<&[u8; N]> for Value {
    #[inline]
    fn from(s: &[u8; N]) -> Value {
        Value::Str(ZStr::from(s))
    }
}
impl From<Vec<u8>> for Value {
    #[inline]
    fn from(s: Vec<u8>) -> Value {
        Value::Str(ZStr::from(s))
    }
}
impl From<ZArray> for Value {
    #[inline(always)]
    fn from(a: ZArray) -> Value {
        Value::Array(a)
    }
}
impl From<Obj> for Value {
    #[inline(always)]
    fn from(o: Obj) -> Value {
        Value::Object(o)
    }
}
impl From<PhpRef> for Value {
    #[inline(always)]
    fn from(r: PhpRef) -> Value {
        Value::Reference(r)
    }
}
impl<T: Into<Value>> From<Option<T>> for Value {
    #[inline]
    fn from(v: Option<T>) -> Value {
        v.map_or(Value::Null, Into::into)
    }
}

impl PartialEq for Value {
    /// The same type and the same content: what `===` tests
    /// (`zend_is_identical`) without looking through references. Objects and
    /// resources are equal when they are the same one; two references are
    /// equal when they are the same reference or hold equal values.
    fn eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Array(a), Value::Array(b)) => a == b,
            (Value::Object(a), Value::Object(b)) => Obj::ptr_eq(a, b),
            (Value::Resource(a), Value::Resource(b)) => Resource::ptr_eq(a, b),
            (Value::Reference(a), Value::Reference(b)) => {
                PhpRef::ptr_eq(a, b) || *a.borrow() == *b.borrow()
            }
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Objects
// ---------------------------------------------------------------------------

/// What the runtime needs of an object. The VM's object type implements it;
/// everything else about an object (its class, its handlers) is reached
/// through [`RuntimeContext`](crate::RuntimeContext) or by downcasting.
pub trait PhpObject: Any {
    /// The object's handle: the number `var_dump()` shows after `#`.
    fn handle(&self) -> u32;
    /// The object's class name.
    fn class_name(&self) -> ZStr;
    /// The object, for downcasting.
    fn as_any(&self) -> &dyn Any;
    /// Called by the drop of the last handle `this`, before the count
    /// reaches zero (`zend_objects_store_del` calls the destructor there).
    /// A clone of `this` taken here keeps the object alive.
    fn release_last(&self, _this: &Obj) {}
}

/// The block an [`Obj`] points to: a 32-byte header, then the object.
/// `zend_object` likewise starts with its refcount.
#[repr(C)]
struct ObjBox<T: ?Sized> {
    strong: Cell<u32>,
    weak: Cell<u32>,
    /// The vtable half of a `*const dyn PhpObject` to `value`.
    vtable: *const (),
    /// The type [`Obj::downcast_ref`] gives: the object's own, or the
    /// header type its family shares ([`Obj::new_in_family`]).
    type_id: TypeId,
    value: T,
}

/// The offset of an object of type `T` inside its block: 32 for every type
/// aligned to 16 bytes or less. The JIT addresses object fields with it.
#[must_use]
pub const fn obj_payload_offset<T>() -> usize {
    std::mem::offset_of!(ObjBox<T>, value)
}

const _: () = assert!(obj_payload_offset::<u64>() == 32);
// A `*const dyn Trait` is a data pointer and a vtable pointer.
const _: () = assert!(size_of::<*const dyn PhpObject>() == 16);

/// The header of any object block.
type ObjHead = ObjBox<()>;

/// A PHP object handle (`zend_object*`): one pointer to a counted block.
///
/// Not `Send` or `Sync`: the count is not atomic.
#[repr(transparent)]
pub struct Obj(NonNull<ObjHead>);

const _: () = assert!(size_of::<Obj>() == 8 && size_of::<Option<Obj>>() == 8);

impl Obj {
    /// A new object, count 1.
    #[must_use]
    pub fn new<T: PhpObject>(value: T) -> Obj {
        assert!(
            align_of::<T>() <= 16,
            "object types are aligned to 16 bytes at most"
        );
        let layout = Layout::new::<ObjBox<T>>();
        // SAFETY: the block is not zero-sized and is initialised before the
        // handle exists. The vtable is taken from a real fat pointer to the
        // value in place.
        unsafe {
            let p = alloc::alloc(layout).cast::<ObjBox<T>>();
            if p.is_null() {
                alloc::handle_alloc_error(layout);
            }
            p.write(ObjBox {
                strong: Cell::new(1),
                weak: Cell::new(1),
                vtable: std::ptr::null(),
                type_id: TypeId::of::<T>(),
                value,
            });
            let fat: *const dyn PhpObject = &raw const (*p).value;
            let [_, vtable]: [*const (); 2] = std::mem::transmute(fat);
            (*p).vtable = vtable;
            Obj(NonNull::new_unchecked(p.cast()))
        }
    }

    /// A new object of type `T` that [`downcast_ref`](Self::downcast_ref)
    /// sees as an `F`: the header type a family of payload types shares
    /// (an object with its property slots inline is one type per slot
    /// count, all starting with the same fixed part).
    ///
    /// # Safety
    ///
    /// `T` is `repr(C)` and starts with an `F`.
    #[must_use]
    pub unsafe fn new_in_family<T: PhpObject, F: 'static>(value: T) -> Obj {
        // SAFETY: the caller's; the closure writes the whole value.
        unsafe { Obj::new_in_family_with::<T, F>(|p| p.as_ptr().write(value)) }
    }

    /// [`new_in_family`](Self::new_in_family) with the object built in
    /// place: `init` writes the whole `T` at the pointer it is given.
    ///
    /// # Safety
    ///
    /// `T` is `repr(C)` and starts with an `F`, and `init` initialises the
    /// whole value (it must not unwind before it has).
    #[must_use]
    pub unsafe fn new_in_family_with<T: PhpObject, F: 'static>(
        init: impl FnOnce(NonNull<T>),
    ) -> Obj {
        assert!(
            align_of::<T>() <= 16,
            "object types are aligned to 16 bytes at most"
        );
        let layout = Layout::new::<ObjBox<T>>();
        // SAFETY: the block is not zero-sized; the header is written, then
        // `init` writes the value (the caller's promise). The vtable comes
        // from a fat pointer to where the value is, which needs no value.
        unsafe {
            let p = alloc::alloc(layout).cast::<ObjBox<T>>();
            if p.is_null() {
                alloc::handle_alloc_error(layout);
            }
            (&raw mut (*p).strong).write(Cell::new(1));
            (&raw mut (*p).weak).write(Cell::new(1));
            (&raw mut (*p).type_id).write(TypeId::of::<F>());
            let value = &raw mut (*p).value;
            let fat: *const dyn PhpObject = value.cast_const();
            let [_, vtable]: [*const (); 2] = std::mem::transmute(fat);
            (&raw mut (*p).vtable).write(vtable);
            init(NonNull::new_unchecked(value));
            Obj(NonNull::new_unchecked(p.cast()))
        }
    }

    /// The object's handle number (`spl_object_id`).
    #[inline(always)]
    #[must_use]
    pub fn handle(&self) -> u32 {
        self.as_dyn().handle()
    }

    /// The object's class name.
    #[inline]
    #[must_use]
    pub fn class_name(&self) -> ZStr {
        self.as_dyn().class_name()
    }

    /// The object as an `F` (see [`downcast_ref`](Self::downcast_ref)), as
    /// a pointer that carries the provenance of the whole block.
    #[inline(always)]
    #[must_use]
    pub fn payload_ptr<F: 'static>(&self) -> Option<NonNull<F>> {
        // SAFETY: the payload is inside the block.
        (self.head().type_id == TypeId::of::<F>())
            .then(|| unsafe { NonNull::new_unchecked(self.payload().cast_mut().cast()) })
    }

    /// The address of the block holding the object `payload` (what
    /// [`addr`](Self::addr) of its handles gives).
    #[inline(always)]
    #[must_use]
    pub fn addr_of_payload<T>(payload: &T) -> usize {
        std::ptr::from_ref(payload) as usize - obj_payload_offset::<T>()
    }

    /// The number of weak handles (`Rc::weak_count`): those taken by
    /// [`downgrade`](Self::downgrade) and still held.
    #[inline]
    #[must_use]
    pub fn weak_count(&self) -> u32 {
        self.head().weak.get() - 1
    }

    /// An object of class `class` with no properties, for tests.
    #[must_use]
    pub fn dummy(class: impl Into<ZStr>) -> Obj {
        Obj::new(Dummy {
            class: class.into(),
        })
    }

    #[inline(always)]
    fn head(&self) -> &ObjHead {
        // SAFETY: the block lives while a handle does.
        unsafe { self.0.as_ref() }
    }

    /// The address of the object inside its block.
    #[inline(always)]
    fn payload(&self) -> *const () {
        // Every object type is aligned to 16 at most, so it starts at 32.
        // SAFETY: inside the block.
        unsafe { self.0.as_ptr().cast::<u8>().add(32).cast() }
    }

    /// The object as its trait.
    #[inline(always)]
    #[must_use]
    pub fn as_dyn(&self) -> &dyn PhpObject {
        // SAFETY: the two halves are those of the fat pointer `new` took
        // apart; the block has not moved.
        unsafe {
            let fat: *const dyn PhpObject =
                std::mem::transmute([self.payload(), self.head().vtable]);
            &*fat
        }
    }

    /// The object as a `T`, if that is its type (or the header type of its
    /// family). One comparison, no call.
    #[inline(always)]
    #[must_use]
    pub fn downcast_ref<T: 'static>(&self) -> Option<&T> {
        if self.head().type_id == TypeId::of::<T>() {
            // SAFETY: the block holds a `T` at its payload.
            Some(unsafe { &*self.payload().cast::<T>() })
        } else {
            None
        }
    }

    /// The `TypeId` of the payload, or of its family
    /// ([`Obj::new_in_family`]): what [`Obj::downcast_ref`] compares. A
    /// caller that keeps the `TypeId` it tests for in memory (in a
    /// `OnceLock`) compares with two loads instead of building the 128-bit
    /// constant in registers, then casts with
    /// [`Obj::downcast_ref_unchecked`]: the VM's property and method paths.
    #[inline(always)]
    #[must_use]
    pub fn header_type_id(&self) -> TypeId {
        self.head().type_id
    }

    /// The payload as a `T` (the family type of [`Obj::new_in_family`]),
    /// without the type test of [`Obj::downcast_ref`].
    ///
    /// # Safety
    ///
    /// [`Obj::header_type_id`] is `TypeId::of::<T>()`.
    #[inline(always)]
    #[must_use]
    pub unsafe fn downcast_ref_unchecked<T: 'static>(&self) -> &T {
        debug_assert_eq!(self.head().type_id, TypeId::of::<T>());
        // SAFETY: the caller has checked the type; the block holds a `T` at
        // its payload.
        unsafe { &*self.payload().cast::<T>() }
    }

    /// Whether the object is a `T` (or of the family of header `T`).
    #[inline(always)]
    #[must_use]
    pub fn is<T: 'static>(&self) -> bool {
        self.head().type_id == TypeId::of::<T>()
    }

    /// Whether the two handles are the same object.
    #[inline(always)]
    #[must_use]
    pub fn ptr_eq(a: &Obj, b: &Obj) -> bool {
        a.0 == b.0
    }

    /// The block's address: the object's identity.
    #[inline(always)]
    #[must_use]
    pub fn addr(&self) -> usize {
        self.0.as_ptr() as usize
    }

    /// `GC_REFCOUNT`.
    #[inline(always)]
    #[must_use]
    pub fn strong_count(&self) -> u32 {
        self.head().strong.get()
    }

    /// `GC_REFCOUNT`.
    #[inline(always)]
    #[must_use]
    pub fn refcount(&self) -> u32 {
        self.head().strong.get()
    }

    /// A handle that does not keep the object alive (`WeakReference`).
    #[inline]
    #[must_use]
    pub fn downgrade(&self) -> ObjWeak {
        let w = &self.head().weak;
        w.set(w.get() + 1);
        ObjWeak(self.0)
    }
}

/// The same object (`===` on objects).
impl PartialEq for Obj {
    #[inline(always)]
    fn eq(&self, other: &Obj) -> bool {
        Obj::ptr_eq(self, other)
    }
}
impl Eq for Obj {}

impl Deref for Obj {
    type Target = dyn PhpObject;
    #[inline(always)]
    fn deref(&self) -> &(dyn PhpObject + 'static) {
        self.as_dyn()
    }
}

impl Clone for Obj {
    /// `GC_ADDREF`.
    #[inline(always)]
    fn clone(&self) -> Obj {
        let c = &self.head().strong;
        debug_assert!(c.get() != u32::MAX, "object refcount overflow");
        c.set(c.get().wrapping_add(1));
        Obj(self.0)
    }
}

impl Drop for Obj {
    /// `OBJ_RELEASE`; the last handle first lets the object act
    /// ([`PhpObject::release_last`]).
    #[inline(always)]
    fn drop(&mut self) {
        let c = &self.head().strong;
        let n = c.get();
        if n == 1 {
            release_last_obj(self);
        } else {
            c.set(n - 1);
        }
    }
}

/// The last handle of an object lets go: the object acts first (it may
/// take a new handle), then the count drops and, at zero, the object is
/// freed. Out of line and cold, as `zend_objects_store_del` is behind
/// `rc_dtor_func`.
#[cold]
#[inline(never)]
fn release_last_obj(o: &Obj) {
    o.as_dyn().release_last(o);
    let c = &o.head().strong;
    let n = c.get() - 1;
    c.set(n);
    if n == 0 {
        free_obj(o.0);
    }
}

/// The layout of the block holding the live object `fat` points to.
unsafe fn box_layout(fat: *const dyn PhpObject) -> Layout {
    // SAFETY: the caller guarantees the object is alive.
    let value = Layout::for_value(unsafe { &*fat });
    Layout::new::<ObjHead>()
        .extend(value)
        .map_or(Layout::new::<ObjHead>(), |(l, _)| l.pad_to_align())
}

#[cold]
#[inline(never)]
fn free_obj(p: NonNull<ObjHead>) {
    // SAFETY: the last strong handle is gone. The object is dropped; the
    // block goes when no weak handle is left (the strong handles held one
    // weak count together). Until then its layout is kept where its type
    // id was, which nothing reads once no strong handle exists.
    unsafe {
        let head = p.as_ptr();
        let fat: *mut dyn PhpObject = std::mem::transmute([
            p.as_ptr().cast::<u8>().add(32).cast::<()>(),
            (*head).vtable.cast_mut(),
        ]);
        let layout = box_layout(fat);
        std::ptr::drop_in_place(fat);
        let w = (*head).weak.get() - 1;
        (*head).weak.set(w);
        if w == 0 {
            alloc::dealloc(p.as_ptr().cast(), layout);
        } else {
            (&raw mut (*head).type_id)
                .cast::<[usize; 2]>()
                .write([layout.size(), layout.align()]);
        }
    }
}

impl fmt::Debug for Obj {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Obj({}#{})",
            self.class_name().to_string_lossy(),
            self.handle()
        )
    }
}

/// A handle that does not keep its object alive.
pub struct ObjWeak(NonNull<ObjHead>);

impl ObjWeak {
    /// A weak handle of no object (`Weak::new`): it never upgrades.
    #[must_use]
    pub fn new() -> ObjWeak {
        let layout = Layout::new::<ObjHead>();
        // SAFETY: a header-only block, no object in it: strong 0, one weak
        // count (this handle), and its layout where the type id would be,
        // as `free_obj` leaves a dead block.
        unsafe {
            let p = alloc::alloc(layout).cast::<ObjHead>();
            if p.is_null() {
                alloc::handle_alloc_error(layout);
            }
            (&raw mut (*p).strong).write(Cell::new(0));
            (&raw mut (*p).weak).write(Cell::new(1));
            (&raw mut (*p).vtable).write(std::ptr::null());
            (&raw mut (*p).type_id)
                .cast::<[usize; 2]>()
                .write([layout.size(), layout.align()]);
            ObjWeak(NonNull::new_unchecked(p))
        }
    }

    /// The object, if it is still alive.
    #[inline]
    #[must_use]
    pub fn upgrade(&self) -> Option<Obj> {
        // SAFETY: the block lives while a weak handle does.
        let head = unsafe { self.0.as_ref() };
        let n = head.strong.get();
        if n == 0 {
            return None;
        }
        head.strong.set(n + 1);
        Some(Obj(self.0))
    }

    /// The block's address: the identity of the object it was taken from.
    #[inline(always)]
    #[must_use]
    pub fn addr(&self) -> usize {
        self.0.as_ptr() as usize
    }

    /// How many handles keep the object alive; 0 once it is gone.
    #[inline]
    #[must_use]
    pub fn strong_count(&self) -> u32 {
        // SAFETY: the block lives while a weak handle does.
        unsafe { self.0.as_ref().strong.get() }
    }

    /// Whether the two handles are of the same object.
    #[inline(always)]
    #[must_use]
    pub fn ptr_eq(a: &ObjWeak, b: &ObjWeak) -> bool {
        a.0 == b.0
    }
}

impl Clone for ObjWeak {
    #[inline]
    fn clone(&self) -> ObjWeak {
        // SAFETY: the block lives while a weak handle does.
        let w = unsafe { &self.0.as_ref().weak };
        w.set(w.get() + 1);
        ObjWeak(self.0)
    }
}

impl Drop for ObjWeak {
    fn drop(&mut self) {
        // SAFETY: the block lives while a weak handle does. When this is the
        // last handle of either kind the object is already dropped and
        // `free_obj` left the block's layout in place of the type id.
        unsafe {
            let head = self.0.as_ptr();
            let w = (*head).weak.get() - 1;
            (*head).weak.set(w);
            if w == 0 {
                let [size, align] = (&raw const (*head).type_id).cast::<[usize; 2]>().read();
                alloc::dealloc(head.cast(), Layout::from_size_align_unchecked(size, align));
            }
        }
    }
}

impl Default for ObjWeak {
    fn default() -> ObjWeak {
        ObjWeak::new()
    }
}

impl fmt::Debug for ObjWeak {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ObjWeak({:#x})", self.addr())
    }
}

/// [`Obj::dummy`]'s object.
struct Dummy {
    class: ZStr,
}

impl PhpObject for Dummy {
    fn handle(&self) -> u32 {
        0
    }
    fn class_name(&self) -> ZStr {
        self.class.clone()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ---------------------------------------------------------------------------
// Resources
// ---------------------------------------------------------------------------

thread_local! {
    /// `zend_list_insert`'s next index.
    static NEXT_RESOURCE: Cell<i64> = const { Cell::new(1) };
}

#[repr(C)]
struct ResBox {
    count: Cell<u32>,
    handle: i64,
    kind: &'static str,
    closed: Cell<bool>,
    data: std::cell::RefCell<Option<Box<dyn Any>>>,
}

/// A PHP resource handle (`zend_resource*`): one pointer to a counted block
/// holding the resource number, its type name and the extension's data.
pub struct Resource(NonNull<ResBox>);

impl Resource {
    /// A new resource of type `kind` with the next free number.
    #[must_use]
    pub fn new(kind: &'static str, data: Option<Box<dyn Any>>) -> Resource {
        let handle = NEXT_RESOURCE.with(|n| {
            let h = n.get();
            n.set(h + 1);
            h
        });
        Resource::with_handle(handle, kind, data)
    }

    /// A resource with the number `handle`.
    #[must_use]
    pub fn with_handle(handle: i64, kind: &'static str, data: Option<Box<dyn Any>>) -> Resource {
        let b = Box::new(ResBox {
            count: Cell::new(1),
            handle,
            kind,
            closed: Cell::new(false),
            data: std::cell::RefCell::new(data),
        });
        Resource(NonNull::from(Box::leak(b)))
    }

    /// Takes the number the next [`new`](Self::new) resource would get, so
    /// that no resource gets it (php-src uses up a resource number there).
    pub fn take_number() -> i64 {
        NEXT_RESOURCE.with(|n| {
            let h = n.get();
            n.set(h + 1);
            h
        })
    }

    /// Sets the number the next [`new`](Self::new) resource gets (a request
    /// starts again at 1).
    pub fn set_next_handle(next: i64) {
        NEXT_RESOURCE.with(|n| n.set(next));
    }

    #[inline(always)]
    fn inner(&self) -> &ResBox {
        // SAFETY: the block lives while a handle does.
        unsafe { self.0.as_ref() }
    }

    /// `Z_RES_HANDLE`: the resource number.
    #[inline(always)]
    #[must_use]
    pub fn handle(&self) -> i64 {
        self.inner().handle
    }

    /// The type name (`get_resource_type()`), `Unknown` once closed.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        if self.inner().closed.get() {
            "Unknown"
        } else {
            self.inner().kind
        }
    }

    /// The type name (`zend_rsrc_list_get_rsrc_type`): `None` once closed.
    #[must_use]
    pub fn type_name(&self) -> Option<&'static str> {
        (!self.inner().closed.get()).then_some(self.inner().kind)
    }

    /// The extension's data.
    #[must_use]
    pub fn data(&self) -> std::cell::Ref<'_, Option<Box<dyn Any>>> {
        self.inner().data.borrow()
    }

    /// The extension's data, writable.
    #[must_use]
    pub fn data_mut(&self) -> std::cell::RefMut<'_, Option<Box<dyn Any>>> {
        self.inner().data.borrow_mut()
    }

    /// Whether the resource was closed (`zend_list_close`).
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.inner().closed.get()
    }

    /// Closes the resource: its data is dropped, its handles stay valid.
    pub fn close(&self) {
        self.inner().closed.set(true);
        drop(self.inner().data.borrow_mut().take());
    }

    /// Runs `f` on the extension's data, if it is a `T`.
    pub fn with_data<T: Any, R>(&self, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        let mut d = self.inner().data.borrow_mut();
        d.as_mut().and_then(|b| b.downcast_mut::<T>()).map(f)
    }

    /// Whether the two handles are the same resource.
    #[inline(always)]
    #[must_use]
    pub fn ptr_eq(a: &Resource, b: &Resource) -> bool {
        a.0 == b.0
    }

    /// `GC_REFCOUNT`.
    #[must_use]
    pub fn refcount(&self) -> u32 {
        self.inner().count.get()
    }
}

impl Clone for Resource {
    #[inline(always)]
    fn clone(&self) -> Resource {
        let c = &self.inner().count;
        c.set(c.get().wrapping_add(1));
        Resource(self.0)
    }
}

impl Drop for Resource {
    #[inline(always)]
    fn drop(&mut self) {
        let c = &self.inner().count;
        let n = c.get() - 1;
        c.set(n);
        if n == 0 {
            free_resource(self.0);
        }
    }
}

/// `zend_list_free` at zero: out of line and cold, as `rc_dtor_func`.
#[cold]
#[inline(never)]
fn free_resource(p: NonNull<ResBox>) {
    // SAFETY: the last handle is gone; the block came from a `Box`.
    drop(unsafe { Box::from_raw(p.as_ptr()) });
}

impl fmt::Debug for Resource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Resource(#{} {})", self.handle(), self.kind())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_type_id_is_the_payload_type() {
        let o = Obj::dummy("X");
        assert_eq!(o.header_type_id(), TypeId::of::<Dummy>());
        assert_ne!(o.header_type_id(), TypeId::of::<u32>());
        // SAFETY: tested just above.
        let p = unsafe { o.downcast_ref_unchecked::<Dummy>() };
        assert!(std::ptr::eq(p, o.downcast_ref::<Dummy>().expect("payload")));
        assert_eq!(p.class, "X");
    }

    /// `Value::release` is `drop`: each counted type loses one count, the
    /// last holder is freed, and nothing uncounted is touched.
    #[test]
    fn release_matches_drop() {
        let text = "a string long enough to need a counted block";
        let s = Value::Str(ZStr::from(text));
        let t = s.clone();
        s.release();
        assert!(matches!(&t, Value::Str(x) if x == text));
        t.release();

        let a = ZArray::from_values([Value::Int(1)]);
        let v = Value::Array(a.clone());
        assert_eq!(a.refcount(), 2);
        v.release();
        assert_eq!(a.refcount(), 1);
        Value::Array(a).release();

        let o = Obj::dummy("X");
        let v = Value::Object(o.clone());
        assert_eq!(o.refcount(), 2);
        v.release();
        assert_eq!(o.refcount(), 1);
        let weak = o.downgrade();
        Value::Object(o).release();
        assert!(weak.upgrade().is_none());

        let r = PhpRef::new(Value::Int(3));
        let v = Value::Reference(r.clone());
        assert_eq!(r.refcount(), 2);
        v.release();
        assert_eq!(r.refcount(), 1);
        Value::Reference(r).release();

        let res = Resource::new("test", None);
        let v = Value::Resource(res.clone());
        assert_eq!(res.refcount(), 2);
        v.release();
        assert_eq!(res.refcount(), 1);
        Value::Resource(res).release();

        Value::Null.release();
        Value::Int(1).release();
        Value::Str(ZStr::from("x")).release();
        Value::empty_array().release();
        Value::release_opt(None);
        let o = Obj::dummy("Y");
        Value::release_opt(Some(Value::Object(o.clone())));
        assert_eq!(o.refcount(), 1);
    }
}
