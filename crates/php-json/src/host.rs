// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! [`JsonHost`]: what the JSON extension needs from the VM.
//!
//! Everything object-related goes through this trait: `JsonSerializable`
//! calls, enum cases, property tables, `stdClass` creation for decoding,
//! recursion guards and the `JsonException` class. It extends
//! [`RuntimeContext`], whose `serialize_precision()` is used for floats and
//! whose `object_properties(obj, PropertyPurpose::Json)` is the default
//! property source.

use php_runtime::string::ZStrBuilder;
use php_runtime::{
    HashTable, KeyOwned, Obj, PropertyPurpose, RtResult, RuntimeContext, RuntimeError, Value,
    ZArray, ZStr,
};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};

/// Default nesting limit used by [`JsonHost::json_stack_limit_reached`]: the
/// encoder recurses once per nested array/object, so very deep values are
/// rejected with `JSON_ERROR_DEPTH` (like php-src's `zend.max_allowed_stack_size`
/// check) instead of overflowing the native stack.
pub const DEFAULT_MAX_NESTING: usize = 3000;

/// A recursion-guard slot (`GC_PROTECT_RECURSION` / `ZEND_GUARD_PROTECT_RECURSION`).
///
/// The `usize` is an identity address ([`ZArray::addr`] or [`Obj::addr`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GuardKey {
    /// An array or native property table being encoded (protects its hash table).
    Array(usize),
    /// An object whose properties are being encoded.
    Object(usize),
    /// An object whose `jsonSerialize()` is running (the per-object `JSON`
    /// guard).
    JsonSerialize(usize),
}

impl GuardKey {
    /// The guard for an array value.
    #[must_use]
    pub fn array(a: &ZArray) -> Self {
        GuardKey::Array(a.addr())
    }

    /// The property guard for an object.
    #[must_use]
    pub fn object(o: &Obj) -> Self {
        GuardKey::Object(o.addr())
    }

    /// The `jsonSerialize()` guard for an object.
    #[must_use]
    pub fn json_serialize(o: &Obj) -> Self {
        GuardKey::JsonSerialize(o.addr())
    }
}

/// A multiplicative hasher for the guard keys, which are addresses: the
/// default SipHash costs more than the encoding of a small array.
#[derive(Default)]
struct GuardHasher(u64);

impl GuardHasher {
    const K: u64 = 0x517c_c1b7_2722_0a95;

    #[inline]
    fn add(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(Self::K);
    }
}

impl Hasher for GuardHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.add(u64::from(b));
        }
    }

    #[inline]
    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }

    #[inline]
    fn write_isize(&mut self, n: isize) {
        self.add(n.unsigned_abs() as u64);
    }
}

thread_local! {
    static GUARDS: RefCell<HashSet<GuardKey, BuildHasherDefault<GuardHasher>>> =
        RefCell::new(HashSet::default());
    /// Count of active entries in [`GUARDS`], readable in one TLS load without
    /// borrowing [`GUARDS`]. Zero whenever no array or object is currently
    /// protected on this thread's call stack.
    static ACTIVE_GUARDS: Cell<usize> = const { Cell::new(0) };
}

/// Whether any recursion guard is currently active in [`GUARDS`].
///
/// Used by the frameless `json_encode` fast path to bail to the full encoder
/// whenever an enclosing `json_encode()` (e.g. calling `json_encode()` from
/// inside `JsonSerializable::jsonSerialize()`) holds active recursion guards.
#[inline]
#[must_use]
pub fn has_active_guards() -> bool {
    ACTIVE_GUARDS.with(Cell::get) != 0
}

/// Whether `key` is currently present in [`GUARDS`], without inserting it.
#[inline]
#[must_use]
pub fn default_is_protected(key: GuardKey) -> bool {
    if !has_active_guards() {
        return false;
    }
    GUARDS.with(|g| g.borrow().contains(&key))
}

/// Default [`JsonHost::json_protect`]: a thread-local set, so that nested
/// `json_encode()` calls (from `jsonSerialize()`) see the outer call's
/// guards, like php-src's flags on the objects themselves.
#[must_use]
pub fn default_protect(key: GuardKey) -> bool {
    let inserted = GUARDS.with(|g| g.borrow_mut().insert(key));
    if inserted {
        ACTIVE_GUARDS.with(|n| n.set(n.get() + 1));
    }
    inserted
}

/// Default [`JsonHost::json_unprotect`].
pub fn default_unprotect(key: GuardKey) {
    let removed = GUARDS.with(|g| g.borrow_mut().remove(&key));
    if removed {
        ACTIVE_GUARDS.with(|n| n.set(n.get() - 1));
    }
}

/// The services the JSON extension needs from the VM.
///
/// All methods have defaults suitable for a VM without objects; a real VM
/// overrides the object hooks. Method contracts:
///
/// * Encoding an object first asks [`is_json_serializable`](Self::is_json_serializable)
///   (`instanceof JsonSerializable`), then [`is_enum`](Self::is_enum), and
///   otherwise encodes [`json_properties`](Self::json_properties).
/// * Decoding to objects calls [`new_std_class`](Self::new_std_class) when
///   php-src creates the object (at the first member, or at `}` for `{}`),
///   then [`std_class_write`](Self::std_class_write) for each member, so
///   object handle numbers match.
pub trait JsonHost: RuntimeContext {
    /// Reserves space for an output-buffer append. A VM may check its
    /// `memory_limit` before the allocation.
    fn json_reserve(&mut self, buf: &mut ZStrBuilder, additional: usize) -> RtResult<()> {
        buf.reserve(additional);
        Ok(())
    }

    /// Whether `bytes` more could be allocated within `memory_limit`,
    /// without recording anything (a reservation the encoder may skip).
    fn json_would_fit(&mut self, bytes: usize) -> bool {
        let _ = bytes;
        true
    }

    /// A fallible allocation of `bytes` (`zend_string_falloc(..., /*
    /// fallible */ true)`): `false` when it would exceed `memory_limit`, in
    /// which case the host records the out-of-memory fatal (so that
    /// [`json_oom_pending`](Self::json_oom_pending) reports it and the VM
    /// raises it once the call returns) and nothing is allocated. The
    /// decoder asks before it builds a large string value, with php-src's
    /// size for it (header, bytes and NUL, 8-byte aligned).
    fn json_try_reserve(&mut self, bytes: usize) -> bool {
        let _ = bytes;
        true
    }

    /// Whether the object's class implements `JsonSerializable`.
    fn is_json_serializable(&mut self, obj: &Obj) -> bool {
        let _ = obj;
        false
    }

    /// Calls `$obj->jsonSerialize()` and returns its result. Only called when
    /// [`is_json_serializable`](Self::is_json_serializable) returned true; an
    /// `Err` is an exception thrown by the method and aborts the encoding.
    fn json_serialize(&mut self, obj: &Obj) -> RtResult<Value> {
        Err(RuntimeError::Error(format!(
            "Cannot call {}::jsonSerialize() without a VM",
            obj.class_name()
        )))
    }

    /// Whether the object is an enum case.
    fn is_enum(&mut self, obj: &Obj) -> bool {
        let _ = obj;
        false
    }

    /// The backing value of a backed enum case (`None` for pure enums).
    fn enum_backing_value(&mut self, obj: &Obj) -> Option<Value> {
        let _ = obj;
        None
    }

    /// The property table to encode (`zend_get_properties_for(obj,
    /// ZEND_PROP_PURPOSE_JSON)`), in property-table order with mangled keys
    /// (`"\0Class\0name"` for private, `"\0*\0name"` for protected): the
    /// encoder skips mangled keys, so only public properties (declared, in
    /// declaration order, then dynamic) are output. Uninitialized typed
    /// properties must be absent; hooked properties must hold the value of
    /// their `get` hook (virtual properties without `get` are absent).
    /// `Ok(None)` encodes as `{}`.
    fn json_properties(&mut self, obj: &Obj) -> RtResult<Option<ZArray>> {
        self.object_properties(obj, PropertyPurpose::Json)
    }

    /// How many properties the class of `obj` declares, when they are all
    /// the object has and reading them runs no code (no hooks, no dynamic
    /// properties, no handler of the class, not lazy): the encoder then asks
    /// for one after the other ([`json_declared_at`](Self::json_declared_at))
    /// instead of a table of them ([`json_properties`](Self::json_properties)).
    fn json_declared(&mut self, obj: &Obj) -> Option<usize> {
        let _ = obj;
        None
    }

    /// The name and the present value of the declared property `i` of `obj`;
    /// `None` when it is not public or has no value.
    fn json_declared_at(&mut self, obj: &Obj, i: usize) -> Option<(ZStr, Value)> {
        let _ = (obj, i);
        None
    }

    /// A native property handler's table and recursion identity. Unhooked
    /// handlers protect the table, which may be rebuilt on each visit;
    /// hooked properties protect the object instead. `None` falls back to
    /// ordinary property snapshots from [`json_properties`](Self::json_properties),
    /// protected by the object identity.
    fn json_native_properties(&mut self, obj: &Obj) -> RtResult<Option<(ZArray, GuardKey)>> {
        let _ = obj;
        Ok(None)
    }

    /// Creates an empty `stdClass` object (`object_init`) for `json_decode`.
    fn new_std_class(&mut self) -> RtResult<Value> {
        self.create_std_object(ZArray::new())
    }

    /// Writes a property of a `stdClass` created by
    /// [`new_std_class`](Self::new_std_class) (`zend_std_write_property`).
    /// `name` is used verbatim (never numeric-normalized); it never starts
    /// with a NUL byte.
    fn std_class_write(&mut self, obj: &Value, name: ZStr, value: Value) -> RtResult<()> {
        let _ = (obj, name, value);
        Err(RuntimeError::Error(
            "Cannot write object properties without a VM".to_string(),
        ))
    }

    /// Attaches a built property table to a `stdClass` created by
    /// [`new_std_class`](Self::new_std_class). Every key in `table` is a raw
    /// string key (never numeric-normalized) and never starts with a NUL byte.
    ///
    /// The default implementation writes each entry through
    /// [`std_class_write`](Self::std_class_write); a VM overrides this to
    /// attach `ZArray::from_table(table)` directly in O(1).
    fn finish_std_class(&mut self, obj: &Value, table: HashTable) -> RtResult<()> {
        for (k, v) in table {
            let name = match k.into_owned() {
                KeyOwned::Str(s) => s,
                KeyOwned::Int(i) => ZStr::from_long(i),
            };
            self.std_class_write(obj, name, v)?;
        }
        Ok(())
    }

    /// Whether `key` is already protected by an enclosing encode, without
    /// inserting it. Used for lazy cycle-guard entry on arrays: flat scalar
    /// arrays check this once at entry and never insert or remove a guard.
    fn json_is_protected(&self, key: GuardKey) -> bool {
        default_is_protected(key)
    }

    /// Marks `key` as being encoded. Returns `false` if it already was
    /// (recursion). The default uses a thread-local set; a VM may map these
    /// onto the same flags `var_dump()` and friends use.
    fn json_protect(&mut self, key: GuardKey) -> bool {
        default_protect(key)
    }

    /// Clears a mark set by [`json_protect`](Self::json_protect).
    fn json_unprotect(&mut self, key: GuardKey) {
        default_unprotect(key);
    }

    /// The stack-limit check of `php_json_encode_array`
    /// (`zend_call_stack_overflowed`): `nesting` is the number of arrays and
    /// objects currently open in this encoder. Returning `true` makes the
    /// encoder fail with `JSON_ERROR_DEPTH`.
    fn json_stack_limit_reached(&mut self, nesting: usize) -> bool {
        nesting >= DEFAULT_MAX_NESTING
    }

    /// Whether the host has a delayed out-of-memory fatal pending
    /// (`ZEND_HAS_OOM()`, set once an allocation crossed `memory_limit`):
    /// the decoder then stops before the next value instead of building a
    /// structure the host could not hold. The default never aborts.
    fn json_oom_pending(&mut self) -> bool {
        false
    }

    /// Creates the `JsonException` thrown with `JSON_THROW_ON_ERROR`
    /// (`zend_throw_exception(php_json_exception_ce, message, code)`).
    fn json_exception(&mut self, message: &str, code: i64) -> RuntimeError {
        let _ = code;
        RuntimeError::Error(message.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_vm_host_keeps_default_stack_limit() {
        let mut host = php_runtime::CollectingContext::new();
        assert!(!host.json_stack_limit_reached(DEFAULT_MAX_NESTING - 1));
        assert!(host.json_stack_limit_reached(DEFAULT_MAX_NESTING));
    }

    #[test]
    fn default_guards() {
        let k = GuardKey::Array(12345);
        assert!(!has_active_guards());
        assert!(!default_is_protected(k));
        assert!(default_protect(k));
        assert!(has_active_guards());
        assert!(default_is_protected(k));
        // Duplicate protect does not double-count active guards.
        assert!(!default_protect(k));
        default_unprotect(k);
        assert!(!has_active_guards());
        assert!(!default_is_protected(k));
        // Removing an absent key does not underflow.
        default_unprotect(k);
        assert!(!has_active_guards());
        assert!(default_protect(k));
        default_unprotect(k);
        assert_ne!(GuardKey::Object(1), GuardKey::JsonSerialize(1));
    }
}
