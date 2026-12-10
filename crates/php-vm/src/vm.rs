// Derived from php-src Zend/zend_vm_def.h, Zend/zend_execute.c, Zend/zend_execute.h, Zend/zend_compile.h. Similarity metric to original: 3%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Andi Gutmans <andi@php.net>
//            Zeev Suraski <zeev@php.net>
//            Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The virtual machine: global state, frames and request lifecycle.

use crate::class::{Class, NameMap};
use crate::compiler::CompiledUnit;
use crate::func::{Func, UserFunction};
use crate::opcode::{Code, OpArray, NO_MAIN_CV};
use php_runtime::{HashTable, Obj, PhpRef, Value, ZStr};
use php_runtime::{Kind, Owned};
use php_support::ini::IniRegistry;
use php_support::output::OutputStack;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::mem::ManuallyDrop;
use std::ptr::NonNull;
use std::rc::Rc;

/// Non-local exits of the interpreter.
#[derive(Debug, Clone)]
pub enum Throw {
    /// A PHP exception is being thrown.
    Exception(Obj),
    /// `exit()`: unwind everything, run shutdown functions.
    Exit,
    /// A fatal error was reported: bail out.
    Fatal,
    /// The running fiber suspended (unwinds to `Fiber::start`/`resume`).
    FiberSuspend,
}

/// Result type of VM operations.
pub type VmResult<T> = Result<T, Throw>;

/// The lower-case names of the internal classes and their aliases
/// ([`Vm::internal_class_names`]).
pub(crate) type InternalClassNames = Rc<rustc_hash::FxHashSet<Vec<u8>>>;

/// The names of a variable table's slots (`op_array->vars`).
///
/// Every frame of a function shares the compiled-variable names of its op
/// array; a table copies them only when a variable is created at run time
/// (`$$name`, `extract()`, the variables of an included file), as php-src
/// builds a symbol table (`zend_rebuild_symbol_table`) only then. The
/// names read as one slice either way (`Deref<Target = [ZStr]>`).
#[derive(Default)]
pub struct VarNames {
    /// The op array whose compiled-variable names are the slots' names,
    /// while none was added at run time.
    shared: Option<Rc<Code>>,
    /// The table's own names, once a variable was added at run time
    /// (empty while `shared` is set).
    owned: Vec<ZStr>,
}

impl VarNames {
    /// The compiled-variable names of `code`, shared with it.
    #[must_use]
    pub fn shared(code: &Rc<Code>) -> Self {
        VarNames {
            shared: Some(code.clone()),
            owned: Vec::new(),
        }
    }

    /// Makes the names those of `code`'s compiled variables again, keeping
    /// a small owned buffer for the next run-time copy.
    fn share(&mut self, code: &Rc<Code>) {
        // A recycled frame of the same function still shares them
        // (`Frame::clear_for_reuse`): no reference count to move.
        if !self.shared.as_ref().is_some_and(|c| Rc::ptr_eq(c, code)) {
            self.shared = Some(code.clone());
        }
        self.owned.clear();
    }

    /// Drops all names; a small owned buffer keeps its capacity for reuse.
    /// Inline, and a no-op on names already dropped: every recycled frame
    /// calls it on its return.
    #[inline]
    fn clear(&mut self) {
        clear_opt(&mut self.shared);
        clear_frame_buffer(&mut self.owned);
    }

    /// The names as a list this table owns, copying shared ones first
    /// (once per table, like php-src's symbol-table rebuild).
    pub fn to_mut(&mut self) -> &mut Vec<ZStr> {
        if let Some(code) = self.shared.take() {
            self.owned.clear();
            self.owned.extend_from_slice(&code.cv_names);
        }
        &mut self.owned
    }

    /// Makes the interned string `name` the table's own name of slot
    /// `idx` when that slot has the same name in another string: the
    /// global table's names, made from bytes when a variable is added,
    /// become the instance the compiled code's literals share, so that
    /// the warm `global $x` bind ([`Vm::bind_global_cached`]) proves the
    /// slot's name with one pointer compare (`p->key == varname`, php-src's
    /// interned keys). Nothing changes while the names are shared with an
    /// op array, or when `name` is not interned.
    fn adopt_interned(&mut self, idx: usize, name: &ZStr) {
        if self.shared.is_some() || !name.is_interned() {
            return;
        }
        if let Some(n) = self.owned.get_mut(idx) {
            if !ZStr::ptr_eq(n, name) && *n == *name {
                *n = name.clone();
            }
        }
    }

    /// The capacity of the owned list (0 while the names are shared and
    /// no buffer is kept).
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.owned.capacity()
    }
}

impl std::ops::Deref for VarNames {
    type Target = [ZStr];

    #[inline]
    fn deref(&self) -> &[ZStr] {
        match &self.shared {
            Some(code) => &code.cv_names,
            None => &self.owned,
        }
    }
}

impl std::fmt::Debug for VarNames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// Records slot `slot` of compiled variable `cv` (of `ncv`) in a frame's
/// [`Frame::symtab_slots`]. The list stays empty (nothing allocated) while
/// every variable is at its own index, as in a function's own table; the
/// first one elsewhere fills in the ones before it.
#[inline]
fn record_slot(slots: &mut Vec<u32>, cv: usize, slot: u32, ncv: usize) {
    if slots.is_empty() {
        if slot as usize == cv {
            return;
        }
        slots.reserve(ncv);
        slots.extend((0..cv).map(|i| u32::try_from(i).unwrap_or(u32::MAX)));
    }
    slots.push(slot);
}

/// The attached table's slot of compiled variable `cv` named `name`: from
/// `slots` (the frame's [`Frame::symtab_slots`]) when they are this
/// table's, else by name.
#[inline]
fn mapped_slot(
    slots: &[u32],
    valid: bool,
    st: &mut VarStore,
    cv: usize,
    name: &ZStr,
) -> Option<u32> {
    match slots.get(cv) {
        Some(&s) if valid && (s as usize) < st.slots.len() => Some(s),
        _ => st.find_cv_z(cv, name),
    }
}

/// The attached table's slot of each compiled variable
/// ([`FrameCold::symtab_slots`]) of a frame with the rare state `cold`,
/// and the table they are of (null: none). On the field, so that the
/// frame's slots stay free to change.
#[inline]
#[allow(clippy::borrowed_box, clippy::ref_option)] // the frame's field as it is
fn symtab_map(cold: &Option<Box<FrameCold>>) -> (&[u32], *const RefCell<VarStore>) {
    match cold {
        Some(c) => (&c.symtab_slots, c.symtab_slots_of),
        None => (&[], std::ptr::null()),
    }
}

/// Whether `a` and `b` are the same handle (or equal scalars): a frame's
/// compiled variable that already holds its symbol-table slot's value.
#[inline]
fn same_handle(a: &Value, b: &Value) -> bool {
    use php_runtime::ty;
    // Undefined and null are one; the booleans are their type; any other
    // type is the same value or handle when the value words are equal
    // (a float by its bits).
    let (ta, tb) = (a.ty(), b.ty());
    if ta <= ty::NULL && tb <= ty::NULL {
        return true;
    }
    ta == tb && (ta <= ty::TRUE || a.word() == b.word())
}

/// A variable table (symbol table): compiled variables plus dynamically
/// created ones.
#[derive(Debug, Default)]
pub struct VarStore {
    /// Values (`None` = undefined).
    pub slots: Vec<Value>,
    /// Names, parallel to `slots`.
    pub names: VarNames,
    index: Option<NameMap<u32>>,
}

impl VarStore {
    /// A store for variables with the given names (its own copy).
    pub fn with_names(names: &[ZStr]) -> Self {
        VarStore {
            slots: vec![Value::UNDEF; names.len()],
            names: VarNames {
                shared: None,
                owned: names.to_vec(),
            },
            index: None,
        }
    }

    /// A store for the compiled variables of `code`, sharing their names
    /// with the op array (a php-src frame reads `op_array->vars`).
    #[must_use]
    pub fn for_code(code: &Rc<Code>) -> Self {
        VarStore {
            slots: vec![Value::UNDEF; code.cv_names.len()],
            names: VarNames::shared(code),
            index: None,
        }
    }

    /// Empties the table and gives it the compiled-variable names of
    /// `code` (a private table reused for the next walk, see
    /// `Vm::with_cv_symtab`).
    pub(crate) fn reset_for(&mut self, code: &Rc<Code>) {
        self.names.share(code);
        self.index = None;
        self.slots.clear();
        self.slots.resize(code.cv_names.len(), Value::UNDEF);
    }

    fn build_index(&mut self) {
        if self.index.is_none() {
            let mut m = NameMap::default();
            m.reserve(self.names.len());
            for (i, n) in self.names.iter().enumerate() {
                m.insert(n.clone(), u32::try_from(i).unwrap_or(0));
            }
            self.index = Some(m);
        }
    }

    /// Finds a variable slot by name.
    pub fn find(&mut self, name: &[u8]) -> Option<u32> {
        let p = if self.names.len() < 8 {
            self.names
                .iter()
                .position(|n| n.as_bytes() == name)
                .map(|p| u32::try_from(p).unwrap_or(0))
        } else {
            self.build_index();
            self.index.as_ref().and_then(|m| m.get(name).copied())
        };
        if let Some(idx) = p {
            if self.slots.len() <= idx as usize {
                self.slots
                    .resize(self.names.len().max(idx as usize + 1), Value::UNDEF);
            }
        }
        p
    }

    /// The slot of compiled variable `cv`, named `name`: `cv` itself when
    /// the table's names line up with the op array's there (every
    /// function's own table), else [`VarStore::find`] by name.
    #[inline]
    pub fn find_cv(&mut self, cv: usize, name: &[u8]) -> Option<u32> {
        if self.names.get(cv).is_some_and(|n| n.as_bytes() == name) {
            if self.slots.len() <= cv {
                self.slots
                    .resize(self.names.len().max(cv + 1), Value::UNDEF);
            }
            if let Ok(i) = u32::try_from(cv) {
                return Some(i);
            }
        }
        self.find(name)
    }

    /// [`VarStore::find_cv`] for a name that is usually the very string
    /// the table holds (the op array's own `cv_names`): compared by
    /// pointer before by bytes.
    #[inline]
    pub fn find_cv_z(&mut self, cv: usize, name: &ZStr) -> Option<u32> {
        if self
            .names
            .get(cv)
            .is_some_and(|n| ZStr::ptr_eq(n, name) || n.as_bytes() == name.as_bytes())
        {
            if self.slots.len() <= cv {
                self.slots
                    .resize(self.names.len().max(cv + 1), Value::UNDEF);
            }
            if let Ok(i) = u32::try_from(cv) {
                return Some(i);
            }
        }
        self.find(name.as_bytes())
    }

    /// [`VarStore::find_cv`], creating the slot when the name is missing.
    #[inline]
    pub fn find_or_add_cv(&mut self, cv: usize, name: &[u8]) -> u32 {
        match self.find_cv(cv, name) {
            Some(i) => i,
            None => self.find_or_add(name),
        }
    }

    /// Finds or creates a variable slot by name.
    pub fn find_or_add(&mut self, name: &[u8]) -> u32 {
        if let Some(i) = self.find(name) {
            return i;
        }
        let i = u32::try_from(self.slots.len()).unwrap_or(0);
        self.slots.push(Value::UNDEF);
        let z = ZStr::from(name);
        self.names.to_mut().push(z.clone());
        if let Some(m) = &mut self.index {
            m.insert(z, i);
        }
        i
    }

    /// The variables as the array a `$GLOBALS` read yields
    /// (`ZEND_FETCH_GLOBALS` -> `zend_proptable_to_symtable(.., 1)`):
    /// undefined slots (php-src's UNDEF `INDIRECT` entries) are skipped, a
    /// reference only the table holds (refcount 1) is copied as its value
    /// (`zend_array_dup_value`), and canonical numeric names such as
    /// `${'1'}` become integer keys (`ZEND_HANDLE_NUMERIC`).
    pub fn to_array(&self) -> HashTable {
        let mut t = HashTable::new();
        for (n, v) in self.names.iter().zip(&self.slots) {
            let Some(v) = v.as_opt() else { continue };
            let v = match v.kind() {
                Kind::Reference(r) if r.refcount() == 1 => r.get(),
                _ => v.clone(),
            };
            t.insert(php_runtime::ArrayKey::from_zstr(n), v);
        }
        t
    }
}

/// State of a finally block in a frame.
#[derive(Debug, Clone, Default)]
pub enum FinState {
    /// Not active.
    #[default]
    None,
    /// Entered by `FastCall`: return to this op.
    Return(usize),
    /// Entered while unwinding an exception.
    Exception(Obj),
}

/// Where a frame's return value goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetTarget {
    /// Discarded.
    Discard,
    /// Stored in the caller's temporary.
    Tmp(u32),
}

/// The kind of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    /// A user function, method or closure.
    Function,
    /// The main script.
    Main,
    /// An included file.
    Include,
    /// `eval()`'d code.
    Eval,
    /// A builtin function call (for backtraces).
    Builtin,
    /// Constant expression evaluation.
    ConstExpr,
}

/// A registered class loader: the callable as `spl_autoload_functions()`
/// reports it and the call it was resolved to when it was registered
/// (`zend_fcall_info_cache`). The resolution happens in the registering
/// scope, so a loader that names a method inaccessible from the code
/// triggering the autoload (or a `__call` trampoline) is still called
/// as registered.
#[derive(Debug, Clone)]
pub struct ClassLoader {
    /// The callable value.
    pub callable: Value,
    /// The resolved call; `None` resolves `callable` at call time.
    pub fcc: Option<PendingCall>,
}

impl ClassLoader {
    /// A loader resolved at call time.
    #[must_use]
    pub fn unresolved(callable: Value) -> Self {
        Self {
            callable,
            fcc: None,
        }
    }

    /// Whether both entries stand for the same registered callable
    /// (identical values).
    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        php_runtime::ops::is_identical(&self.callable, &other.callable).unwrap_or(false)
    }
}

/// A call being prepared (`INIT_FCALL` .. `DO_FCALL`).
///
/// php-src's pending call is the callee's `zend_execute_data` header on
/// the VM stack (`zend_vm_stack_push_call_frame`): the function,
/// `This` with `num_args` and the `ZEND_CALL_*` flags, then the argument
/// slots. What only some calls need (`extra_named_params`, the
/// `__call` trampoline's name, a partial application's placeholders) is
/// not in the header but behind one pointer, set when used. So here: the
/// hot fields are the function, `$this` and the scopes, the closure, the
/// argument buffers and the flags; the rare ones live in
/// [`PendingCallExtra`], boxed and allocated only by the calls that use
/// it, so the record built, read and moved per call is 184 bytes, and
/// the in-place paths test one pointer for "nothing unusual".
#[derive(Debug, Clone)]
pub struct PendingCall {
    /// The function.
    pub func: Func,
    /// `$this`.
    pub this: Option<Obj>,
    /// The scope (declaring class of a method).
    pub scope: Option<Rc<Class>>,
    /// The called scope (`static::`).
    pub called: Option<Rc<Class>>,
    /// The arguments sent, by position (`ZEND_CALL_ARG(call, 1..)`).
    pub args: CallArgs,
    /// The rare parts of the call (extra named arguments, the `__call`
    /// name, a partial application), `None` for most calls. Declared
    /// where the extra named arguments were, so that a dropped call
    /// releases them in the same order.
    pub extra: Option<Box<PendingCallExtra>>,
    /// The closure object being called.
    pub closure: Option<Obj>,
    /// Whether named arguments were used.
    pub has_named: bool,
    /// Whether `INIT_FCALL` resolved a statically named call.
    pub direct: bool,
    /// Whether this is a constructor call from `new`.
    pub is_ctor: bool,
    /// Coerce arguments in strict mode (`ZEND_CALL_STRICT_TYPES` for calls
    /// made from Rust, e.g. attribute instantiation).
    pub strict: bool,
    /// Made by `ZEND_INIT_DYNAMIC_CALL` (`$f()`): `ZEND_CALL_DYNAMIC`.
    pub dynamic: bool,
}

// The record the call protocol builds, reads in place and (on the
// general paths) moves: 16 (function) + 3 x 8 (`$this`, scopes) + 24
// (spilled arguments) + 96 (inline arguments) + 8 (cold part) + 8
// (closure) + 6 flag bytes, padded.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<PendingCall>() <= 192);

/// How many arguments a [`CallArgs`] holds without a vector.
pub const INLINE_ARGS: usize = 6;

/// `CallArgs::n` once the arguments live in the vector.
const SPILLED: u8 = u8::MAX;

/// A pending call's arguments (`ZEND_CALL_ARG(call, 1..)`): up to
/// [`INLINE_ARGS`] in place, more in a vector, behind one slice API.
#[derive(Debug, Clone)]
pub struct CallArgs {
    inline: [Value; INLINE_ARGS],
    /// How many of `inline` are live, or [`SPILLED`].
    n: u8,
    heap: Vec<Value>,
}

impl Default for CallArgs {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(clippy::inline_always)] // the argument slots of every call
impl CallArgs {
    /// No arguments.
    #[inline(always)]
    #[must_use]
    pub const fn new() -> Self {
        CallArgs {
            inline: [
                Value::UNDEF,
                Value::UNDEF,
                Value::UNDEF,
                Value::UNDEF,
                Value::UNDEF,
                Value::UNDEF,
            ],
            n: 0,
            heap: Vec::new(),
        }
    }

    /// Whether the arguments live in the vector.
    #[inline(always)]
    #[must_use]
    pub fn spilled(&self) -> bool {
        self.n == SPILLED
    }

    /// Moves the inline arguments into the vector, which from then on
    /// holds them all.
    #[inline]
    fn spill(&mut self) {
        if !self.spilled() {
            let n = self.n as usize;
            self.heap.reserve(n);
            for slot in &mut self.inline[..n] {
                self.heap.push(std::mem::replace(slot, Value::UNDEF));
            }
            self.n = SPILLED;
        }
    }

    /// The vector, holding every argument (for the operations a slice
    /// does not have).
    #[inline]
    pub fn vec_mut(&mut self) -> &mut Vec<Value> {
        self.spill();
        &mut self.heap
    }

    /// The arguments as a vector, leaving none.
    #[inline]
    pub fn take_vec(&mut self) -> Vec<Value> {
        self.spill();
        self.n = 0;
        std::mem::take(&mut self.heap)
    }

    /// The arguments as a vector.
    #[inline]
    #[must_use]
    pub fn into_vec(mut self) -> Vec<Value> {
        self.take_vec()
    }

    /// Replaces the arguments with `v`'s.
    #[inline]
    pub fn set_vec(&mut self, v: Vec<Value>) {
        self.clear();
        self.heap = v;
        self.n = SPILLED;
    }

    /// Forgets the arguments, every one of them having been moved out
    /// (each left undefined): nothing to release.
    #[inline(always)]
    pub fn forget_moved(&mut self) {
        debug_assert!(self.iter().all(Value::is_undef));
        if self.spilled() {
            // SAFETY: undefined values own nothing.
            unsafe { self.heap.set_len(0) };
        }
        self.n = 0;
    }

    /// The vector, if it has a buffer, for the pool; the store is left
    /// with none.
    #[inline]
    pub fn take_spare(&mut self) -> Option<Vec<Value>> {
        if self.heap.capacity() == 0 {
            return None;
        }
        self.spill();
        self.n = 0;
        Some(std::mem::take(&mut self.heap))
    }

    /// The spare vector's capacity (the argument-buffer pool's test).
    #[inline(always)]
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.heap.capacity()
    }

    /// Sends the next argument.
    #[inline(always)]
    pub fn push(&mut self, v: Value) {
        let n = self.n as usize;
        if n < INLINE_ARGS {
            self.inline[n] = v;
            self.n += 1;
        } else {
            self.push_slow(v);
        }
    }

    #[inline(never)]
    fn push_slow(&mut self, v: Value) {
        self.spill();
        self.heap.push(v);
    }

    /// Removes and returns the last argument.
    #[inline]
    pub fn pop(&mut self) -> Option<Value> {
        if self.spilled() {
            return self.heap.pop();
        }
        if self.n == 0 {
            return None;
        }
        self.n -= 1;
        Some(std::mem::replace(
            &mut self.inline[self.n as usize],
            Value::UNDEF,
        ))
    }

    /// Releases the arguments past the first `len`.
    #[inline]
    pub fn truncate(&mut self, len: usize) {
        if self.spilled() {
            self.heap.truncate(len);
        } else {
            while self.n as usize > len {
                self.pop();
            }
        }
    }

    /// Releases every argument; a vector keeps its capacity.
    #[inline]
    pub fn clear(&mut self) {
        if self.spilled() {
            self.heap.clear();
        } else {
            for slot in &mut self.inline[..self.n as usize] {
                drop(std::mem::replace(slot, Value::UNDEF));
            }
        }
        self.n = 0;
    }

    /// Reserves room for `extra` more arguments.
    #[inline]
    pub fn reserve(&mut self, extra: usize) {
        if self.len() + extra > INLINE_ARGS || self.spilled() {
            self.vec_mut().reserve(extra);
        }
    }

    /// Inserts `v` at position `i`.
    pub fn insert(&mut self, i: usize, v: Value) {
        self.vec_mut().insert(i, v);
    }

    /// Removes the argument at position `i`.
    pub fn remove(&mut self, i: usize) -> Value {
        self.vec_mut().remove(i)
    }

    /// Resizes to `len` arguments, padding with `v`.
    pub fn resize(&mut self, len: usize, v: Value) {
        self.vec_mut().resize(len, v);
    }

    /// Appends every value of `it`.
    pub fn extend(&mut self, it: impl IntoIterator<Item = Value>) {
        for v in it {
            self.push(v);
        }
    }
}

impl FromIterator<Value> for CallArgs {
    fn from_iter<I: IntoIterator<Item = Value>>(it: I) -> Self {
        let mut a = CallArgs::new();
        a.extend(it);
        a
    }
}

impl From<Vec<Value>> for CallArgs {
    #[inline]
    fn from(v: Vec<Value>) -> Self {
        let mut a = CallArgs::new();
        a.heap = v;
        a.n = SPILLED;
        a
    }
}

#[allow(clippy::inline_always)] // every argument read
impl std::ops::Deref for CallArgs {
    type Target = [Value];
    #[inline(always)]
    fn deref(&self) -> &[Value] {
        if self.spilled() {
            &self.heap
        } else {
            &self.inline[..self.n as usize]
        }
    }
}

#[allow(clippy::inline_always)] // every argument write
impl std::ops::DerefMut for CallArgs {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [Value] {
        if self.spilled() {
            &mut self.heap
        } else {
            &mut self.inline[..self.n as usize]
        }
    }
}

impl<'a> IntoIterator for &'a CallArgs {
    type Item = &'a Value;
    type IntoIter = std::slice::Iter<'a, Value>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut CallArgs {
    type Item = &'a mut Value;
    type IntoIter = std::slice::IterMut<'a, Value>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

/// The rare parts of a [`PendingCall`] (php-src keeps their equivalents
/// out of the `zend_execute_data` header too: `extra_named_params`,
/// `ZEND_CALL_HAS_EXTRA_NAMED_PARAMS`, the trampoline's
/// `function_name`), allocated only by the calls that use them.
#[derive(Debug, Clone, Default)]
pub struct PendingCallExtra {
    /// Extra named arguments (collected by a variadic or `__call`).
    pub named: Vec<(ZStr, Value)>,
    /// The original method name when calling `__call`/`__callStatic`.
    pub magic_name: Option<ZStr>,
    /// Placeholders of a partial application.
    pub pfa: Option<Box<crate::pfa::PfaArgs>>,
}

impl PendingCallExtra {
    /// The cold part of a `__call`/`__callStatic` trampoline call named
    /// `name`.
    #[must_use]
    pub fn magic(name: ZStr) -> Option<Box<Self>> {
        Some(Box::new(Self {
            magic_name: Some(name),
            ..Self::default()
        }))
    }

    /// The cold part of a call whose `__call` name is `name`, if any
    /// (`None` allocates nothing).
    #[must_use]
    pub fn magic_opt(name: Option<ZStr>) -> Option<Box<Self>> {
        name.and_then(Self::magic)
    }

    /// The cold part holding extra named arguments `named` (`None` for an
    /// empty list).
    #[must_use]
    pub fn with_named(named: Vec<(ZStr, Value)>) -> Option<Box<Self>> {
        if named.is_empty() && named.capacity() == 0 {
            return None;
        }
        Some(Box::new(Self {
            named,
            ..Self::default()
        }))
    }
}

/// What an internal function keeps of a closure of a plain user function
/// to call it again and again (`array_map()`'s callback): the handles of
/// the [`PendingCall`] [`Vm::prepare_call_value`] would build, without
/// that call's 184 bytes (built, moved twice and dropped per builtin call).
/// See [`Vm::prepare_plain_closure`], [`Vm::call_plain`].
#[derive(Debug)]
pub struct PlainClosure {
    pub(crate) uf: Rc<UserFunction>,
    pub(crate) this: Option<Obj>,
    pub(crate) scope: Option<Rc<Class>>,
    pub(crate) called: Option<Rc<Class>>,
    pub(crate) closure: Option<Obj>,
}

/// How many argument records [`CallBufs::args_pool`] keeps: the depth of
/// nested builtin calls (a callback's builtin call inside `array_map()`)
/// served without allocating.
const ARGS_POOL: usize = 8;

/// Reusable buffers of the call protocol (see [`Vm::call_bufs`]).
#[derive(Debug, Default)]
pub(crate) struct CallBufs {
    /// Pending-call argument vectors.
    pub(crate) args: Vec<Vec<Value>>,
    /// ZPP value vectors.
    pub(crate) values: Vec<Vec<Value>>,
    /// ZPP passed-flag vectors.
    pub(crate) passed: Vec<Vec<bool>>,
    /// The value vector lent to the handler of the newest builtin call
    /// ([`CallBufs::take_values`]): taken and put back whole, three words
    /// each way, where a pool `pop` and an out-of-line `push` cost ~30
    /// instructions a call. Empty (no capacity) while lent; a nested call
    /// meanwhile takes from [`CallBufs::values`].
    pub(crate) lent_values: Vec<Value>,
    /// The passed-flag vector lent alongside [`CallBufs::lent_values`].
    pub(crate) lent_passed: Vec<bool>,
    /// Boxed argument records for the tape's internal call
    /// (`exec/tape/calls.rs`, `call_native`; [`CallBufs::take_args`]):
    /// one is taken whole for a call, one pointer each way, its two
    /// vectors keeping their capacity, where lending the vectors one by
    /// one and building the record on the stack cost ~105 instructions a
    /// call. A nested call takes the next one.
    pub(crate) args_pool: Vec<Box<crate::func::Args>>,
    /// The record lent to the newest builtin call when it is home
    /// ([`CallBufs::take_args`]): taken and given back with one pointer
    /// load and store each way, where the pool's pop and push test and
    /// store its length too. A nested call meanwhile takes from
    /// [`CallBufs::args_pool`]; the first record given back fills the slot
    /// again, the next ones go to the pool.
    pub(crate) args_spare: Option<Box<crate::func::Args>>,
    /// Prewarmed and pooled user function frames.
    pub(crate) user_frames: Vec<Frame>,
    /// The run-time cache of `ZEND_INIT_METHOD_CALL`.
    pub(crate) methods: crate::call::MethodCache,
}

impl CallBufs {
    /// Pools pre-filled at startup so that reaching steady state does not
    /// allocate while user code runs (`memory_get_usage()` deltas, e.g.
    /// Zend/tests/bug79514.phpt, must not see the pools grow).
    pub(crate) fn prewarmed(empty_code: &Rc<Code>) -> Self {
        let mut b = CallBufs {
            args: Vec::with_capacity(128),
            values: Vec::with_capacity(16),
            passed: Vec::with_capacity(16),
            lent_values: Vec::with_capacity(8),
            lent_passed: Vec::with_capacity(8),
            args_pool: Vec::with_capacity(ARGS_POOL),
            args_spare: Some(CallBufs::new_args()),
            user_frames: Vec::with_capacity(8),
            methods: crate::call::MethodCache::default(),
        };
        for _ in 0..4 {
            b.args.push(Vec::with_capacity(8));
            b.values.push(Vec::with_capacity(8));
            b.passed.push(Vec::with_capacity(8));
            b.user_frames.push(Frame::new_pooled(empty_code.clone()));
            b.args_pool.push(CallBufs::new_args());
        }
        b
    }

    /// An empty argument record for a builtin call, taken whole: the spare
    /// one ([`CallBufs::args_spare`]) when it is home, else one from the
    /// pool ([`CallBufs::args_pool`]); a new one when the calls in progress
    /// hold them all. (php-src's handler reads its arguments in the call
    /// frame, which `zend_vm_stack_push_call_frame` bumps the stack top
    /// for: one store.)
    #[inline(always)]
    #[allow(clippy::inline_always)] // a load, a store and a test per builtin call
    pub(crate) fn take_args(&mut self) -> Box<crate::func::Args> {
        match self.args_spare.take() {
            Some(a) => a,
            None => self.take_pooled_args(),
        }
    }

    /// [`CallBufs::take_args`] of a nested call: the spare record is lent.
    #[cold]
    #[inline(never)]
    fn take_pooled_args(&mut self) -> Box<crate::func::Args> {
        self.args_pool.pop().unwrap_or_else(CallBufs::new_args)
    }

    /// Gives back a record [`CallBufs::take_args`] lent, emptied by the
    /// caller (`Args::release_in_place`).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a length test and a push, per builtin call
    pub(crate) fn put_args(&mut self, a: Box<crate::func::Args>) {
        debug_assert!(a.values.is_empty(), "the values were released");
        // The spare slot first: empty unless a call is nested in this one.
        if self.args_spare.is_none() {
            self.args_spare = Some(a);
            return;
        }
        let len = self.args_pool.len();
        if len < ARGS_POOL {
            // The pool is made with room for `ARGS_POOL` records and never
            // reallocated, so the push needs no growth path (a `Vec::push`
            // the compiler stopped inlining cost 16 instructions a call).
            debug_assert!(self.args_pool.capacity() >= ARGS_POOL);
            if let Some(slot) = self.args_pool.spare_capacity_mut().first_mut() {
                slot.write(a);
                // SAFETY: the slot just written is the one at `len`, within
                // the capacity.
                unsafe { self.args_pool.set_len(len + 1) };
            } else {
                std::hint::cold_path();
                self.args_pool.push(a);
            }
        } else {
            CallBufs::drop_args(a);
        }
    }

    /// A record with room for eight arguments. It outlives the request,
    /// as php-src's VM stack does: its memory is not the request's
    /// (`memory_get_usage()`).
    #[cold]
    #[inline(never)]
    fn new_args() -> Box<crate::func::Args> {
        php_memlimit::persistent(|| {
            Box::new(crate::func::Args {
                values: Vec::with_capacity(8),
                passed: Vec::with_capacity(8),
                ..crate::func::Args::default()
            })
        })
    }

    /// Releases a record the full pool has no room for.
    #[cold]
    #[inline(never)]
    fn drop_args(a: Box<crate::func::Args>) {
        php_memlimit::persistent(|| drop(a));
    }

    /// An empty value vector for a builtin's [`crate::func::Args`]: the
    /// lent one when it is home, else one from the pool (a nested call's,
    /// or the lent one was kept by a handler), else a new one.
    #[inline]
    pub(crate) fn take_values(&mut self) -> Vec<Value> {
        if self.lent_values.capacity() != 0 {
            std::mem::take(&mut self.lent_values)
        } else {
            self.values.pop().unwrap_or_default()
        }
    }

    /// An empty passed-flag vector, as [`CallBufs::take_values`].
    #[inline]
    pub(crate) fn take_passed(&mut self) -> Vec<bool> {
        if self.lent_passed.capacity() != 0 {
            std::mem::take(&mut self.lent_passed)
        } else {
            self.passed.pop().unwrap_or_default()
        }
    }

    /// Gives back a value vector [`CallBufs::take_values`] lent, emptied
    /// by the caller (its values released in their order): home when home
    /// is free, else to the pool, as `Vm::put_val_vec` returns one.
    #[inline]
    pub(crate) fn put_values(&mut self, v: Vec<Value>) {
        debug_assert!(v.is_empty(), "the values were released");
        let cap = v.capacity();
        if cap == 0 || cap > 256 {
            return;
        }
        if self.lent_values.capacity() == 0 {
            // The empty vector there owns nothing.
            std::mem::forget(std::mem::replace(&mut self.lent_values, v));
        } else if self.values.len() < 4 {
            self.values.push(v);
        }
    }

    /// Gives back a passed-flag vector, as [`CallBufs::put_values`].
    #[inline]
    pub(crate) fn put_passed(&mut self, mut v: Vec<bool>) {
        let cap = v.capacity();
        if cap == 0 || cap > 256 {
            return;
        }
        v.clear();
        if self.lent_passed.capacity() == 0 {
            std::mem::forget(std::mem::replace(&mut self.lent_passed, v));
        } else if self.passed.len() < 4 {
            self.passed.push(v);
        }
    }
}

impl PendingCall {
    /// A call without object context.
    pub fn new(func: Func) -> Self {
        PendingCall {
            func,
            this: None,
            scope: None,
            called: None,
            args: CallArgs::new(),
            closure: None,
            extra: None,
            has_named: false,
            direct: false,
            is_ctor: false,
            strict: false,
            dynamic: false,
        }
    }

    /// Total number of arguments currently stored in this pending call.
    #[inline(always)]
    pub fn arg_count(&self) -> usize {
        self.args.len()
    }

    /// The arguments sent so far, in order (`ZEND_CALL_ARG(call, 1..)`).
    #[inline(always)]
    #[allow(clippy::inline_always)] // one load and a slice
    #[must_use]
    pub fn args(&self) -> &[Value] {
        &self.args
    }

    /// As [`PendingCall::args`], writable.
    #[inline(always)]
    #[allow(clippy::inline_always)] // one load and a slice
    pub fn args_mut(&mut self) -> &mut [Value] {
        &mut self.args
    }

    /// Sends the next argument (`ZEND_SEND_VAL`).
    #[inline(always)]
    #[allow(clippy::inline_always)] // one load and a slice
    pub fn push_arg(&mut self, v: Value) {
        self.args.push(v);
    }

    /// Releases every argument sent.
    #[inline]
    pub fn clear_args(&mut self) {
        self.args.clear();
    }

    /// Whether the call has extra named arguments, a `__call` name or a
    /// partial application: one pointer test for a call without a cold
    /// part.
    #[inline(always)]
    #[must_use]
    pub fn has_extra(&self) -> bool {
        match &self.extra {
            None => false,
            Some(e) => !e.named.is_empty() || e.magic_name.is_some() || e.pfa.is_some(),
        }
    }

    /// The cold part, allocated on first use.
    #[inline]
    pub fn extra_mut(&mut self) -> &mut PendingCallExtra {
        self.extra.get_or_insert_with(Box::default)
    }

    /// Extra named arguments (collected by a variadic or `__call`).
    #[inline]
    #[must_use]
    pub fn named(&self) -> &[(ZStr, Value)] {
        match &self.extra {
            Some(e) => &e.named,
            None => &[],
        }
    }

    /// The extra named arguments, to add to (allocates the cold part).
    #[inline]
    pub fn named_mut(&mut self) -> &mut Vec<(ZStr, Value)> {
        &mut self.extra_mut().named
    }

    /// Takes the extra named arguments, leaving none.
    #[inline]
    pub fn take_named(&mut self) -> Vec<(ZStr, Value)> {
        match &mut self.extra {
            Some(e) => std::mem::take(&mut e.named),
            None => Vec::new(),
        }
    }

    /// Replaces the extra named arguments (an empty list allocates
    /// nothing when there is no cold part yet).
    #[inline]
    pub fn set_named(&mut self, named: Vec<(ZStr, Value)>) {
        if self.extra.is_none() && named.is_empty() && named.capacity() == 0 {
            return;
        }
        self.extra_mut().named = named;
    }

    /// The original method name when calling `__call`/`__callStatic`.
    #[inline]
    #[must_use]
    pub fn magic_name(&self) -> Option<&ZStr> {
        self.extra.as_ref().and_then(|e| e.magic_name.as_ref())
    }

    /// Sets the `__call` name (`None` allocates nothing when there is no
    /// cold part yet).
    #[inline]
    pub fn set_magic_name(&mut self, name: Option<ZStr>) {
        if name.is_none() && self.extra.is_none() {
            return;
        }
        self.extra_mut().magic_name = name;
    }

    /// Takes the `__call` name.
    #[inline]
    pub fn take_magic_name(&mut self) -> Option<ZStr> {
        self.extra.as_mut().and_then(|e| e.magic_name.take())
    }

    /// Placeholders of a partial application.
    #[inline]
    #[must_use]
    pub fn pfa(&self) -> Option<&crate::pfa::PfaArgs> {
        self.extra.as_ref().and_then(|e| e.pfa.as_deref())
    }

    /// Placeholders of a partial application, to change.
    #[inline]
    pub fn pfa_mut(&mut self) -> Option<&mut crate::pfa::PfaArgs> {
        self.extra.as_mut().and_then(|e| e.pfa.as_deref_mut())
    }

    /// Sets the placeholders of a partial application (`None` allocates
    /// nothing when there is no cold part yet).
    #[inline]
    pub fn set_pfa(&mut self, pfa: Option<Box<crate::pfa::PfaArgs>>) {
        if pfa.is_none() && self.extra.is_none() {
            return;
        }
        self.extra_mut().pfa = pfa;
    }

    /// Takes the placeholders of a partial application.
    #[inline]
    pub fn take_pfa(&mut self) -> Option<Box<crate::pfa::PfaArgs>> {
        self.extra.as_mut().and_then(|e| e.pfa.take())
    }

    /// Whether this is a magic `__call` or `__callStatic` trampoline.
    #[inline(always)]
    pub fn is_magic_trampoline(&self) -> bool {
        // One pointer test for the calls without a cold part.
        let Some(magic) = self.magic_name() else {
            return false;
        };
        !self.func.is_closure()
            && !(magic.eq_ignore_ascii_case(b"__invoke")
                && (self.closure.is_some()
                    || self
                        .scope
                        .as_ref()
                        .is_some_and(|s| s.lc_name.as_bytes() == b"closure")))
    }
}

/// An active foreach loop.
#[derive(Debug)]
pub enum ForeachIter {
    /// By-value over an array snapshot.
    Array {
        /// The array.
        arr: php_runtime::ZArray,
        /// Next position.
        pos: u32,
    },
    /// By-reference over an array in a variable.
    ArrayRef {
        /// The reference holding the array.
        r: PhpRef,
        /// The registered iterator.
        id: php_runtime::IterId,
    },
    /// Over an object's properties.
    Props {
        /// The object, or the reference holding it for by-reference iteration.
        subject: Value,
        /// Identity of the last property target, without keeping it alive.
        target: php_runtime::ObjWeak,
        /// Snapshot of (key, name) pairs.
        keys: Vec<(Value, ZStr, Option<ZStr>)>,
        /// Next index.
        pos: usize,
        /// By reference.
        by_ref: bool,
    },
    /// An `Iterator` object.
    Iterator {
        /// The iterator.
        obj: Obj,
        /// Whether `rewind` has been done / first fetch.
        started: bool,
        /// The `zend_object_iterator`'s own handle, released after `obj`.
        handle: crate::object::HandleGuard,
    },
    /// A generator.
    Generator {
        /// The generator.
        obj: Obj,
        /// First fetch done.
        started: bool,
        /// The `zend_object_iterator`'s own handle, released after `obj`.
        handle: crate::object::HandleGuard,
    },
    /// A native iterator (extension `get_iterator` hook), whether the first
    /// fetch is done, and the iterator's own handle (released last).
    Native(NativeIter, bool, crate::object::HandleGuard),
    /// An empty iteration (non-iterable subject).
    Empty,
}

/// Wrapper for native iterators in `foreach`.
pub struct NativeIter(pub Box<dyn crate::ext::NativeIterator>);

impl std::fmt::Debug for NativeIter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NativeIter")
    }
}

/// A call frame.
///
/// The fields are declared in the order php-src's `zend_leave_helper`
/// releases what a frame holds, so that dropping a `Frame` (unwinding,
/// `frames.truncate`, a generator destroyed with its suspended frame) and
/// recycling one ([`Frame::clear_for_pool`]) queue destructors in the same
/// order: temporaries, iterators, finally states and unfinished calls (all
/// empty after a normal return: an exception releases them before leaving
/// the frame), then the compiled variables in order
/// (`i_free_compiled_variables`), the extra named arguments
/// (`zend_free_extra_named_params`), the extra positional arguments
/// (`zend_vm_stack_free_extra_args_ex`), `$this` and the closure object
/// (`OBJ_RELEASE`), and last the state no PHP code can observe.
use std::cell::UnsafeCell;

/// An inline compiled variable slot in a frame.
///
/// A compiled variable's slot: a `zval` (16 bytes, `IS_UNDEF` when the
/// variable is unset), so the tape interpreter and the JIT can address
/// slots by offset. Safe code reads through `&self` and writes only
/// through `&mut self`, so a reference from [`CvSlot::get`] can never
/// outlive the value it points to: a store while one is held (a destructor
/// or `__set` run by user code replacing the variable) does not compile.
/// The only shared-reference write is the `unsafe`
/// [`CvSlot::get_mut_unchecked`], whose callers must hold no such
/// reference.
#[repr(transparent)]
pub struct CvSlot(UnsafeCell<Value>);

const _: () = assert!(size_of::<CvSlot>() == 16);

impl CvSlot {
    #[inline(always)]
    pub fn new(val: Option<Value>) -> Self {
        Self(UnsafeCell::new(val.unwrap_or(Value::UNDEF)))
    }

    #[inline(always)]
    pub fn get(&self) -> Option<&Value> {
        // SAFETY: writes need `&mut self` (or the `unsafe`
        // `get_mut_unchecked`, whose contract excludes live shared
        // references), so no write can happen while this borrow lives.
        unsafe { (*self.0.get()).as_opt() }
    }

    /// The slot's `zval` itself (`IS_UNDEF` when unset).
    #[inline(always)]
    pub fn value(&self) -> &Value {
        // SAFETY: as in `get`.
        unsafe { &*self.0.get() }
    }

    #[inline(always)]
    pub fn get_clone(&self) -> Option<Value> {
        self.get().cloned()
    }

    /// Stores `val` (`None`: `IS_UNDEF`), returning the previous value
    /// (whose drop may run a destructor: callers drop it once they no
    /// longer borrow the frame).
    #[inline(always)]
    pub fn set(&mut self, val: Option<Value>) -> Option<Value> {
        self.0.get_mut().replace(val.unwrap_or(Value::UNDEF))
    }

    /// The slot's `zval`, writable through a shared reference, for the
    /// paths that hold the frame only by `&` (the tape interpreter's raw
    /// slot pointers).
    ///
    /// # Safety
    ///
    /// No reference from [`CvSlot::get`] (or another
    /// `get_mut_unchecked`) to this slot may be alive while the returned
    /// one is used.
    #[inline(always)]
    pub unsafe fn get_mut_unchecked(&self) -> &mut Value {
        // SAFETY: the caller guarantees exclusive access (see above).
        unsafe { &mut *self.0.get() }
    }

    /// The slot's `zval`, writable (`IS_UNDEF` when unset).
    #[inline(always)]
    pub fn as_mut(&mut self) -> &mut Value {
        self.0.get_mut()
    }

    #[inline(always)]
    pub fn is_none(&self) -> bool {
        self.get().is_none()
    }

    #[inline(always)]
    pub fn is_some(&self) -> bool {
        self.get().is_some()
    }
}

impl Clone for CvSlot {
    fn clone(&self) -> Self {
        Self::new(self.get_clone())
    }
}

impl std::fmt::Debug for CvSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.get().fmt(f)
    }
}

/// The execution stack of call frames.
///
/// Each frame is in a heap block of its own (`vec[..live]` holds the
/// pointers), which stays where it is for the frame's life: a generator's
/// frame, kept in the generator while it is suspended, goes on and off the
/// stack as a pointer (`FrameStack::push_boxed`, `FrameStack::pop_boxed`),
/// as a fiber's frames do when it switches (`php-src`'s generator
/// `execute_data` likewise stays in its own allocation,
/// `zend_generator_create_zval`). Released frames in `vec[live..]` are
/// retained in place (up to 128 spare) as the pool, for the next calls at
/// their depths.
#[derive(Debug, Default)]
pub struct FrameStack {
    /// The frames, each in a heap block of its own that never moves while
    /// the frame lives: pushing a generator's frame (or popping it) moves
    /// a pointer, not the frame (`perf/REDESIGN-FRAMES.md`, stage 2a).
    #[allow(clippy::vec_box)] // the boxes are the point: frames that never move
    vec: Vec<Box<Frame>>,
    live: usize,
    /// One more than the index of the newest frame of the global scope
    /// (`Vm::global_scope_top`) as the last walk down the stack found it;
    /// `0`, none known. php-src has the attached global frame at hand
    /// (`EG(symbol_table)`'s `IS_INDIRECT` slots point at its CVs); this
    /// is the stack's memory of it, so that a `global` statement run
    /// several calls above it does not walk the frames below each time
    /// ([`FrameStack::hinted_global_top`] proves it in O(1)).
    ///
    /// It is cleared by every method that can place a frame of the global
    /// scope on the stack (a `Main` frame, or one sharing the global
    /// table: `push`, `push_box`, `insert`, `extend`, `splice`) or move
    /// live frames below others (`drain`, `split_off`), and by `clear`.
    /// The methods that only take frames off (the returns' `pop_returned`,
    /// `leave_released`, `pop_cleared_top`, ...) and the call protocol's
    /// pushes (`enter_pooled`, `push_in_place`, `push_builtin*`, and
    /// `push_boxed` of a generator's frame) leave it: those pushes place
    /// only function, builtin or generator frames, whose variable store
    /// is their own or `empty_vars` (`Frame::reinit_for_call`,
    /// `Frame::ready_builtin`, `Frame::clear_for_reuse` never keep a
    /// shared store), never the global table, and never of kind `Main`.
    /// So while it is set, the frames below the remembered one are those
    /// the walk saw, all of the global scope: had one of them gone, the
    /// remembered index would have been popped too, and only those
    /// non-global pushes could have put a frame there again. Hence
    /// `hinted_global_top` only checks the remembered frame and the one
    /// above it. A `Cell`: the walk refreshes it through `&self`.
    global_top: std::cell::Cell<usize>,
}

impl Drop for FrameStack {
    /// The frames leave top-down, as returns take them: each frame's block
    /// is its VM stack's top as it goes (`zend_vm_stack_free_call_frame`).
    fn drop(&mut self) {
        self.clear();
    }
}

impl FrameStack {
    pub fn new() -> Self {
        Self {
            vec: Vec::with_capacity(128),
            live: 0,
            global_top: std::cell::Cell::new(0),
        }
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self {
            vec: Vec::with_capacity(cap),
            live: 0,
            global_top: std::cell::Cell::new(0),
        }
    }

    /// The newest frame of the global scope and its index, from
    /// [`FrameStack::global_top`]'s memory, when it is proven still to be
    /// that frame: it shares the global table `globals`, and the frame
    /// above it, if any, is not of the global scope (neither `Main` nor
    /// sharing `globals`). `None` when nothing is remembered or the proof
    /// fails: the caller walks ([`Vm::global_scope_top`]).
    ///
    /// The frames below it need no look (see `global_top`): the walk that
    /// set the memory found them all of the global scope, and they are
    /// still there. The remembered frame's own test is the strict one
    /// (its store is `globals`, not only a `Main` kind): a table replaced
    /// since (the request reset) fails it.
    #[inline(always)]
    #[allow(clippy::inline_always)] // once per warm `global` bind
    pub(crate) fn hinted_global_top(
        &self,
        globals: *const RefCell<VarStore>,
    ) -> Option<(usize, &Frame)> {
        let h = self.global_top.get();
        let live = self.as_slice();
        let t = h.checked_sub(1)?;
        let f = live.get(t)?;
        if !std::ptr::eq(Rc::as_ptr(&f.vars_store), globals) {
            return None;
        }
        let above_global = live.get(h).is_some_and(|n| {
            n.kind == FrameKind::Main || std::ptr::eq(Rc::as_ptr(&n.vars_store), globals)
        });
        if above_global {
            return None;
        }
        Some((t, &**f))
    }

    /// Remembers `top` as the newest frame of the global scope (the walk's
    /// result, [`Vm::global_scope_top`]), or that there is none.
    #[inline]
    pub(crate) fn remember_global_top(&self, top: Option<usize>) {
        self.global_top.set(top.map_or(0, |t| t + 1));
    }

    /// Forgets the newest frame of the global scope (a frame that may be
    /// of the global scope was placed, or live frames moved).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a store
    fn forget_global_top(&self) {
        self.global_top.set(0);
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.live
    }

    // ---- The call protocol's view of the pool (`perf/REDESIGN-FRAMES.md`) ----
    //
    // Outside this module the stack's storage (`vec`, `live`) is reached
    // only through these and the methods below: a call readies the
    // released frame right above the live ones (index `len()`), and enters
    // it. A later stage that moves the frames' headers onto a VM stack
    // replaces them here.

    /// Frames `i - 1` and `i` (the latter may be the released frame above
    /// the live ones): a call's caller and callee, or a return's.
    ///
    /// # Panics
    /// When `i` is past the frames kept (live and released).
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every call and return
    pub(crate) fn pair_mut(&mut self, i: usize) -> (Option<&mut Frame>, Option<&mut Frame>) {
        let (a, b) = self.vec.split_at_mut(i);
        (
            a.last_mut().map(|f| &mut **f),
            b.first_mut().map(|f| &mut **f),
        )
    }

    /// Frames `i - 1` and `i` (see [`FrameStack::pair_mut`]), when both
    /// exist.
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every call and return
    pub(crate) fn both_mut(&mut self, i: usize) -> Option<(&mut Frame, &mut Frame)> {
        if i == 0 || i >= self.vec.len() {
            return None;
        }
        let (a, b) = self.vec.split_at_mut(i);
        Some((&mut a[i - 1], &mut b[0]))
    }

    /// [`FrameStack::both_mut`], to read.
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of builtin calls
    pub(crate) fn both(&self, i: usize) -> Option<(&Frame, &Frame)> {
        if i == 0 || i >= self.vec.len() {
            return None;
        }
        Some((&self.vec[i - 1], &self.vec[i]))
    }

    /// The caller (`live - 1`, the top frame) and the released frame
    /// above it (`live`) a planned call is readied in, for
    /// `exec::tape::calls::call_planned`: `EX(prev_execute_data)` and the
    /// call's frame, read as two loads, without the bounds tests of
    /// `split_at_mut` and of the two slices' ends (five compares a call).
    ///
    /// # Safety
    ///
    /// `1 <= live < self.vec.len()`: the caller is live and a released
    /// frame sits above it (`FrameStack::ensure_pooled`).
    #[inline(always)]
    #[allow(clippy::inline_always)] // two loads per planned call
    pub(crate) unsafe fn calling_pair_mut(&mut self, live: usize) -> (&mut Frame, &mut Frame) {
        debug_assert!(live >= 1 && live < self.vec.len());
        let p = self.vec.as_mut_ptr();
        // SAFETY: `live - 1` and `live` are distinct indices below
        // `vec.len()` (the caller's contract), so both boxes exist; each
        // frame is its own heap block, borrowed mutably with `self`.
        unsafe { (&mut **p.add(live - 1), &mut **p.add(live)) }
    }

    /// The caller (`idx - 1`) and the returning top frame (`idx`), for
    /// `Vm::return_plain`: `EX(prev_execute_data)` and `execute_data`,
    /// read as two loads, without the bounds tests of `split_at_mut` and
    /// of the two slices' ends (five compares a return).
    ///
    /// # Safety
    ///
    /// `1 <= idx < self.len()`: the frame and its caller are live (and so
    /// in `vec`, whose first `live` elements are the live frames).
    #[inline(always)]
    #[allow(clippy::inline_always)] // two loads per plain return
    pub(crate) unsafe fn returning_pair_mut(&mut self, idx: usize) -> (&mut Frame, &mut Frame) {
        debug_assert!((1..self.live).contains(&idx) && self.live <= self.vec.len());
        let p = self.vec.as_mut_ptr();
        // SAFETY: `idx - 1` and `idx` are distinct indices below
        // `live <= vec.len()` (the caller's contract), so both boxes exist;
        // each frame is its own heap block, borrowed mutably with `self`.
        unsafe { (&mut **p.add(idx - 1), &mut **p.add(idx)) }
    }

    /// Frame `i`, live or the released one a call is readied in.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a bounds test
    pub(crate) fn pooled(&self, i: usize) -> Option<&Frame> {
        self.vec.get(i).map(|f| &**f)
    }

    /// Frame `i`, live or released, to change.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a bounds test
    pub(crate) fn pooled_mut(&mut self, i: usize) -> Option<&mut Frame> {
        self.vec.get_mut(i).map(|f| &mut **f)
    }

    /// Frame `i`, live or released.
    ///
    /// # Panics
    /// When there is no frame `i`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a bounds test
    pub(crate) fn pooled_at(&self, i: usize) -> &Frame {
        &self.vec[i]
    }

    /// Frame `i`, live or released, to change.
    ///
    /// # Panics
    /// When there is no frame `i`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a bounds test
    pub(crate) fn pooled_at_mut(&mut self, i: usize) -> &mut Frame {
        &mut self.vec[i]
    }

    /// Makes the released frame readied at index `live` (the number of
    /// live frames when the call started) the top frame: the call enters
    /// it.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a store
    pub(crate) fn enter_pooled(&mut self, live: usize) {
        debug_assert!(live < self.vec.len());
        self.vec[live].slots.activate();
        self.live = live + 1;
    }

    /// Takes the top frame, already released in place, off the live ones
    /// (it stays in the pool).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a store
    pub(crate) fn leave_released(&mut self) {
        self.live -= 1;
        self.vec[self.live].slots.release_block();
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    #[inline(always)]
    fn as_slice(&self) -> &[Box<Frame>] {
        &self.vec[..self.live]
    }

    #[inline(always)]
    fn as_mut_slice(&mut self) -> &mut [Box<Frame>] {
        &mut self.vec[..self.live]
    }

    /// The live frames, oldest first (`{main}` at index 0). An iterator
    /// of its own ([`FrameIter`]), not a slice: the frames need not lie
    /// side by side.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a slice of the live frames
    pub fn iter(&self) -> FrameIter<'_> {
        FrameIter(self.as_slice().iter())
    }

    /// The live frames, oldest first, to change.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a slice of the live frames
    pub fn iter_mut(&mut self) -> FrameIterMut<'_> {
        FrameIterMut(self.as_mut_slice().iter_mut())
    }

    /// The oldest live frame (`{main}`'s, or a nested run's base).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a slice of the live frames
    pub fn first(&self) -> Option<&Frame> {
        self.as_slice().first().map(|f| &**f)
    }

    /// The oldest live frame, to change.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a slice of the live frames
    pub fn first_mut(&mut self) -> Option<&mut Frame> {
        self.as_mut_slice().first_mut().map(|f| &mut **f)
    }

    #[inline]
    pub fn push(&mut self, frame: Frame) {
        if crate::callstats::enabled() {
            crate::callstats::note_frame(frame.code(), frame.kind());
        }
        self.forget_global_top();
        if self.live < self.vec.len() {
            *self.vec[self.live] = frame;
        } else {
            self.vec.push(Box::new(frame));
        }
        self.vec[self.live].slots.activate();
        self.live += 1;
    }

    #[inline]
    pub fn pop(&mut self) -> Option<Frame> {
        if self.live == 0 {
            return None;
        }
        self.live -= 1;
        self.vec[self.live].slots.deactivate();
        Some(*self.vec.remove(self.live))
    }

    /// Pushes a boxed frame (a generator's) as it is: its box takes the
    /// place of the released frame kept for the next call at this depth,
    /// which comes back for [`FrameStack::pop_boxed`] to put back. Only
    /// the pointers move. With no frame kept there, the box is appended
    /// and `None` is returned.
    #[inline]
    pub(crate) fn push_boxed(&mut self, mut frame: Box<Frame>) -> Option<Box<Frame>> {
        if crate::callstats::enabled() {
            crate::callstats::note_frame(frame.code(), frame.kind());
        }
        if let Some(slot) = self.vec.get_mut(self.live) {
            std::mem::swap(slot, &mut frame);
            slot.slots.activate();
            self.live += 1;
            return Some(frame);
        }
        frame.slots.activate();
        self.vec.push(frame);
        self.live += 1;
        None
    }

    /// Pushes a frame in its box as it is (a generator's, lent for a
    /// backtrace or an exception made inside it), above the live ones: the
    /// released frames kept for the next calls stay, one place up.
    #[inline]
    pub(crate) fn push_box(&mut self, frame: Box<Frame>) {
        self.forget_global_top();
        self.vec.insert(self.live, frame);
        self.vec[self.live].slots.activate();
        self.live += 1;
    }

    /// Pops the top frame in its box, as it is
    /// ([`FrameStack::push_box`]'s converse).
    #[inline]
    pub(crate) fn pop_box(&mut self) -> Option<Box<Frame>> {
        self.live = self.live.checked_sub(1)?;
        self.vec[self.live].slots.deactivate();
        Some(self.vec.remove(self.live))
    }

    /// Pops the top frame in its box, putting `spare` (the released frame
    /// [`FrameStack::push_boxed`] gave back) in its place; with none, the
    /// place is given up when it is the last one kept, and otherwise takes
    /// an empty frame, for the frames kept above to stay where they are.
    /// `None` when the stack is empty.
    #[inline]
    pub(crate) fn pop_boxed(
        &mut self,
        spare: Option<Box<Frame>>,
        empty_code: &Rc<Code>,
        empty_vars: &Rc<RefCell<VarStore>>,
    ) -> Option<Box<Frame>> {
        let top = self.live.checked_sub(1)?;
        self.live = top;
        self.vec[top].slots.deactivate();
        Some(match spare {
            Some(b) => std::mem::replace(&mut self.vec[top], b),
            None if top + 1 == self.vec.len() => self.vec.pop()?,
            None => std::mem::replace(
                &mut self.vec[top],
                Box::new(Frame::empty_builtin(empty_code, empty_vars)),
            ),
        })
    }

    #[inline]
    pub fn truncate(&mut self, len: usize) {
        if len < self.live {
            // Top-down: each frame's block is its stack's top as it goes.
            for i in (len..self.live).rev() {
                self.vec[i].slots.deactivate();
            }
            self.live = len;
            self.vec.truncate(len);
        }
    }

    #[inline]
    pub fn clear(&mut self) {
        self.forget_global_top();
        for i in (0..self.live).rev() {
            self.vec[i].slots.deactivate();
        }
        self.live = 0;
        self.vec.clear();
    }

    #[inline]
    pub fn last(&self) -> Option<&Frame> {
        self.as_slice().last().map(|f| &**f)
    }

    #[inline]
    pub fn last_mut(&mut self) -> Option<&mut Frame> {
        self.as_mut_slice().last_mut().map(|f| &mut **f)
    }

    #[inline]
    pub fn get(&self, index: usize) -> Option<&Frame> {
        if index < self.live {
            self.vec.get(index).map(|f| &**f)
        } else {
            None
        }
    }

    #[inline]
    pub fn get_mut(&mut self, index: usize) -> Option<&mut Frame> {
        if index < self.live {
            self.vec.get_mut(index).map(|f| &mut **f)
        } else {
            None
        }
    }

    /// Reinitializes and advances the callee frame at `self.live` in place.
    #[inline]
    pub fn push_in_place(&mut self, code: &Rc<Code>, kind: FrameKind) -> usize {
        if crate::callstats::enabled() {
            crate::callstats::note_frame(code, kind);
        }
        let idx = self.live;
        if idx < self.vec.len() {
            let f = &mut self.vec[idx];
            if f.slots.cvs().len() == code.cv_names.len()
                && f.slots.tmps().len() == code.num_tmps as usize
                && f.iters.len() == code.num_iters as usize
                && f.fins.len() == code.num_finally as usize
            {
                f.reinit_same_call(code, kind);
            } else {
                f.reinit_for_call(code, kind);
            }
        } else {
            self.vec.push(Box::new(Frame::new(code.clone(), kind)));
        }
        self.vec[idx].slots.activate();
        self.live += 1;
        idx
    }

    /// Pushes the frame of a builtin call (`zend_execute_internal`'s small
    /// call frame on the VM stack) and returns it, for the caller to set
    /// the call's parts: the function, arguments, `$this`, scopes and names.
    ///
    /// A pooled frame at this depth is readied in place
    /// ([`Frame::ready_builtin_bare`]): its buffers stay with it for the
    /// next user call made at this depth, and no `Frame` is built and
    /// copied. Otherwise an empty frame for `empty_code` sharing
    /// `empty_vars` is appended. Every field the caller does not set is
    /// in its released state (that of [`Frame::clear_for_reuse`]); the
    /// function and its name are not set.
    #[inline]
    pub(crate) fn push_builtin(
        &mut self,
        empty_code: &Rc<Code>,
        empty_vars: &Rc<RefCell<VarStore>>,
    ) -> &mut Frame {
        let idx = self.live;
        if idx < self.vec.len() {
            self.vec[idx].ready_builtin_bare(empty_code, empty_vars);
        } else {
            self.vec
                .push(Box::new(Frame::empty_builtin(empty_code, empty_vars)));
        }
        self.vec[idx].slots.activate();
        self.live = idx + 1;
        &mut self.vec[idx]
    }

    /// [`FrameStack::push_builtin`] of a call of `b`, the frame readied
    /// with the function and, when `named`, its name
    /// ([`Frame::ready_builtin`]: nothing to store when the last call at
    /// this depth was of `b` too).
    #[inline(always)]
    #[allow(clippy::inline_always)] // once per pooled builtin call
    pub(crate) fn push_builtin_for(
        &mut self,
        empty_code: &Rc<Code>,
        empty_vars: &Rc<RefCell<VarStore>>,
        b: &Rc<crate::func::Builtin>,
        named: bool,
    ) -> &mut Frame {
        let idx = self.live;
        if idx >= self.vec.len() {
            std::hint::cold_path();
            self.vec
                .push(Box::new(Frame::empty_builtin(empty_code, empty_vars)));
        }
        self.vec[idx].ready_builtin(empty_code, empty_vars, b, named);
        self.vec[idx].slots.activate();
        self.live = idx + 1;
        &mut self.vec[idx]
    }

    /// Makes sure a released frame sits right above the live ones: the
    /// frame a call made at this depth is readied in (`exec/tape/calls.rs`
    /// prepares its calls in place). The first call at a depth normally
    /// leaves one there; when none did (only calls that push no frame ran
    /// so far: frameless builtins), an empty one is appended, as
    /// [`FrameStack::push_builtin`] appends it.
    #[inline(always)]
    #[allow(clippy::inline_always)] // one length test per prepared call
    pub(crate) fn ensure_pooled(
        &mut self,
        empty_code: &Rc<Code>,
        empty_vars: &Rc<RefCell<VarStore>>,
    ) {
        if self.vec.len() <= self.live {
            self.grow_pool(empty_code, empty_vars);
        }
    }

    /// [`FrameStack::ensure_pooled`]'s append, out of line.
    #[cold]
    #[inline(never)]
    fn grow_pool(&mut self, empty_code: &Rc<Code>, empty_vars: &Rc<RefCell<VarStore>>) {
        self.vec
            .push(Box::new(Frame::empty_builtin(empty_code, empty_vars)));
    }

    /// Releases the builtin frame on top of the stack in place
    /// ([`Frame::clear_builtin_for_reuse`]), keeping it in the pool.
    #[inline]
    pub(crate) fn release_builtin_top(
        &mut self,
        empty_code: &Rc<Code>,
        empty_vars: &Rc<RefCell<VarStore>>,
    ) {
        if self.live > 0 {
            self.live -= 1;
            self.vec[self.live].slots.release_block_all();
            self.vec[self.live].clear_builtin_for_reuse(empty_code, empty_vars);
        }
    }

    /// Releases the topmost frame in place (retaining it in `vec[live..]` for pool reuse).
    #[inline]
    pub fn release_top(&mut self, empty_code: &Rc<Code>) {
        if self.live > 0 {
            let last_idx = self.live - 1;
            self.vec[last_idx].clear_for_reuse(empty_code);
            self.pop_cleared_top();
        }
    }

    /// [`FrameStack::release_top`] of a returning frame, with what
    /// [`crate::gc::frame_released`] records first, the calling frame's
    /// `$this` taken from the frame below ([`Frame::release_returning`]).
    #[inline]
    pub(crate) fn release_top_returning(&mut self, empty_code: &Rc<Code>) {
        if self.live > 0 {
            let (callers, rest) = self.vec.split_at_mut(self.live - 1);
            if let Some(frame) = rest.first_mut() {
                let caller_this = callers.last().and_then(|c| c.this.as_ref());
                frame.release_returning(caller_this, empty_code);
            }
            self.pop_cleared_top();
        }
    }

    /// The rest of [`FrameStack::release_top`] once the top frame has been
    /// released in place ([`Frame::clear_for_reuse`]) by a caller that
    /// already holds it (`Vm::return_simple`): the frame leaves the live
    /// ones and stays in the pool, which is cut back to 128 spare frames.
    ///
    /// Inline, with the cut out of line: as a call of its own it cost ~15
    /// instructions per return for a decrement and a comparison.
    #[inline(always)]
    #[allow(clippy::inline_always)] // once per return
    pub(crate) fn pop_cleared_top(&mut self) {
        if self.live > 0 {
            self.live -= 1;
            self.vec[self.live].slots.release_block_all();
            if self.vec.len() > self.live + 128 {
                self.trim_pool();
            }
        }
    }

    /// [`FrameStack::pop_cleared_top`] of the frame at `idx`, the top one,
    /// which its caller has just released in place and whose index it
    /// knows (`Vm::return_plain`): `EG(vm_stack_top) = (zval*)execute_data`
    /// of `zend_leave_helper`, the top lowered to the frame, without the
    /// count read and tested again. The pool is cut as there.
    #[inline(always)]
    #[allow(clippy::inline_always)] // once per plain return
    pub(crate) fn pop_returned(&mut self, idx: usize) {
        debug_assert_eq!(self.live, idx + 1, "the returning frame is the top one");
        self.vec[idx].slots.release_block();
        self.live = idx;
        if php_runtime::hint::unexpected(self.vec.len() > idx + 128) {
            self.trim_pool();
        }
    }

    /// Cuts the pool of released frames back to 128 spare frames
    /// ([`FrameStack::pop_cleared_top`] after a deep recursion unwound).
    #[cold]
    #[inline(never)]
    fn trim_pool(&mut self) {
        self.vec.truncate(self.live + 128);
    }

    /// Frees the released frames kept in `vec[live..]` for reuse.
    ///
    /// php-src takes call frames from the VM stack, whose first page is
    /// allocated at startup, so calls never show in `memory_get_usage()`;
    /// the pooled frames' buffers do. Freeing the pool before reading the
    /// usage makes every reading see an empty pool, so that it does not
    /// depend on the calls made before (Symfony's
    /// `NativeSessionStorageTest`).
    ///
    /// The live builtin frames, which may sit in pooled frames that kept
    /// the buffers of an earlier user call ([`FrameStack::push_builtin`]),
    /// give those back too and share `empty_vars` again: they own what a
    /// builtin frame built afresh owns, and nothing more.
    pub fn drop_pool(&mut self, empty_vars: &Rc<RefCell<VarStore>>) {
        self.vec.truncate(self.live);
        for f in &mut self.vec {
            if f.kind == FrameKind::Builtin {
                f.shrink_builtin(empty_vars);
            }
        }
    }

    /// Takes the live frames in `range` off the stack, in their boxes
    /// (a fiber's prefix stashed while it runs: they move as pointers).
    pub fn drain<R>(&mut self, range: R) -> std::vec::Drain<'_, Box<Frame>>
    where
        R: std::ops::RangeBounds<usize>,
    {
        let start = match range.start_bound() {
            std::ops::Bound::Included(&s) => s,
            std::ops::Bound::Excluded(&s) => s + 1,
            std::ops::Bound::Unbounded => 0,
        };
        let end = match range.end_bound() {
            std::ops::Bound::Included(&e) => (e + 1).min(self.live),
            std::ops::Bound::Excluded(&e) => e.min(self.live),
            std::ops::Bound::Unbounded => self.live,
        };
        let count = end.saturating_sub(start);
        self.forget_global_top();
        self.live = self.live.saturating_sub(count);
        self.vec.drain(start..end)
    }

    /// Pushes frames in their boxes ([`FrameStack::drain`],
    /// [`FrameStack::split_off`]), each in the place of the released frame
    /// kept at its depth, as [`FrameStack::push`] puts a frame there.
    pub fn extend<I: IntoIterator<Item = Box<Frame>>>(&mut self, iter: I) {
        self.forget_global_top();
        for f in iter {
            if self.live < self.vec.len() {
                self.vec[self.live] = f;
            } else {
                self.vec.push(f);
            }
            self.vec[self.live].slots.activate();
            self.live += 1;
        }
    }

    /// Takes the live frames from `at` on off the stack, in their boxes.
    /// Their function handles become counted ([`Frame::own_handles`]): a
    /// suspended fiber keeps them, and may outlive the request's tables
    /// (`borrows_func`).
    pub fn split_off(&mut self, at: usize) -> Vec<Box<Frame>> {
        if at >= self.live {
            return Vec::new();
        }
        let count = self.live - at;
        self.forget_global_top();
        // Top-down: each frame's block is its stack's top as it goes.
        for i in (at..self.live).rev() {
            self.vec[i].slots.deactivate();
        }
        self.live = at;
        let mut taken: Vec<Box<Frame>> = self.vec.drain(at..(at + count)).collect();
        for f in &mut taken {
            f.own_handles();
        }
        taken
    }

    /// [`FrameStack::split_off`] of a suspending fiber's frames: their
    /// blocks stay on the fiber's own VM stack, which nothing else pushes
    /// on while it is suspended.
    pub fn split_off_keeping_blocks(&mut self, at: usize) -> Vec<Box<Frame>> {
        if at >= self.live {
            return Vec::new();
        }
        let count = self.live - at;
        self.forget_global_top();
        self.live = at;
        let mut taken: Vec<Box<Frame>> = self.vec.drain(at..(at + count)).collect();
        for f in &mut taken {
            f.own_handles();
        }
        taken
    }

    /// Replaces the live frames in `range` by `replace_with` (frames in
    /// their boxes), dropping the released ones kept above.
    pub fn splice<R, I>(&mut self, range: R, replace_with: I) -> Vec<Box<Frame>>
    where
        R: std::ops::RangeBounds<usize>,
        I: IntoIterator<Item = Box<Frame>>,
    {
        self.forget_global_top();
        self.vec.truncate(self.live);
        let removed: Vec<Box<Frame>> = self.vec.splice(range, replace_with).collect();
        self.live = self.vec.len();
        removed
    }

    pub fn insert(&mut self, index: usize, element: Frame) {
        self.forget_global_top();
        self.vec.truncate(self.live);
        self.vec.insert(index, Box::new(element));
        self.live += 1;
    }

    /// The live frames, in their boxes.
    pub fn into_vec(mut self) -> Vec<Box<Frame>> {
        self.vec.truncate(self.live);
        self.live = 0;
        // (The frames go to the caller with their blocks, as `split_off`
        // gives them: the emptied stack drops nothing.)
        std::mem::take(&mut self.vec)
    }
}

impl IntoIterator for FrameStack {
    type Item = Box<Frame>;
    type IntoIter = std::vec::IntoIter<Box<Frame>>;

    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}

/// The live frames of a [`FrameStack`], oldest first
/// ([`FrameStack::iter`]).
#[derive(Clone, Debug)]
pub struct FrameIter<'a>(std::slice::Iter<'a, Box<Frame>>);

#[allow(clippy::inline_always)] // forwarding, a few instructions each
impl<'a> Iterator for FrameIter<'a> {
    type Item = &'a Frame;
    #[inline(always)]
    fn next(&mut self) -> Option<&'a Frame> {
        self.0.next().map(|f| &**f)
    }
    #[inline(always)]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
    #[inline(always)]
    fn nth(&mut self, n: usize) -> Option<&'a Frame> {
        self.0.nth(n).map(|f| &**f)
    }
    #[inline(always)]
    fn last(self) -> Option<&'a Frame> {
        self.0.last().map(|f| &**f)
    }
    #[inline(always)]
    fn count(self) -> usize {
        self.0.count()
    }
}

#[allow(clippy::inline_always)] // forwarding, a few instructions each
impl<'a> DoubleEndedIterator for FrameIter<'a> {
    #[inline(always)]
    fn next_back(&mut self) -> Option<&'a Frame> {
        self.0.next_back().map(|f| &**f)
    }
    #[inline(always)]
    fn nth_back(&mut self, n: usize) -> Option<&'a Frame> {
        self.0.nth_back(n).map(|f| &**f)
    }
}

impl ExactSizeIterator for FrameIter<'_> {}
impl std::iter::FusedIterator for FrameIter<'_> {}

/// The live frames of a [`FrameStack`], oldest first, to change
/// ([`FrameStack::iter_mut`]).
#[derive(Debug)]
pub struct FrameIterMut<'a>(std::slice::IterMut<'a, Box<Frame>>);

#[allow(clippy::inline_always)] // forwarding, a few instructions each
impl<'a> Iterator for FrameIterMut<'a> {
    type Item = &'a mut Frame;
    #[inline(always)]
    fn next(&mut self) -> Option<&'a mut Frame> {
        self.0.next().map(|f| &mut **f)
    }
    #[inline(always)]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
    #[inline(always)]
    fn nth(&mut self, n: usize) -> Option<&'a mut Frame> {
        self.0.nth(n).map(|f| &mut **f)
    }
}

#[allow(clippy::inline_always)] // forwarding, a few instructions each
impl<'a> DoubleEndedIterator for FrameIterMut<'a> {
    #[inline(always)]
    fn next_back(&mut self) -> Option<&'a mut Frame> {
        self.0.next_back().map(|f| &mut **f)
    }
    #[inline(always)]
    fn nth_back(&mut self, n: usize) -> Option<&'a mut Frame> {
        self.0.nth_back(n).map(|f| &mut **f)
    }
}

impl ExactSizeIterator for FrameIterMut<'_> {}
impl std::iter::FusedIterator for FrameIterMut<'_> {}

impl<'a> IntoIterator for &'a FrameStack {
    type Item = &'a Frame;
    type IntoIter = FrameIter<'a>;
    #[inline]
    fn into_iter(self) -> FrameIter<'a> {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut FrameStack {
    type Item = &'a mut Frame;
    type IntoIter = FrameIterMut<'a>;
    #[inline]
    fn into_iter(self) -> FrameIterMut<'a> {
        self.iter_mut()
    }
}

#[allow(clippy::inline_always)] // forwarding, a few instructions each
impl std::ops::Index<usize> for FrameStack {
    type Output = Frame;
    #[inline(always)]
    fn index(&self, index: usize) -> &Frame {
        &self.as_slice()[index]
    }
}

#[allow(clippy::inline_always)] // forwarding, a few instructions each
impl std::ops::IndexMut<usize> for FrameStack {
    #[inline(always)]
    fn index_mut(&mut self, index: usize) -> &mut Frame {
        &mut self.as_mut_slice()[index]
    }
}

impl From<Vec<Box<Frame>>> for FrameStack {
    fn from(v: Vec<Box<Frame>>) -> Self {
        let live = v.len();
        Self {
            vec: v,
            live,
            global_top: std::cell::Cell::new(0),
        }
    }
}

/// See [`Vm::main_stack_release`].
#[derive(Debug, Default)]
pub(crate) struct MainStackRelease;

impl Drop for MainStackRelease {
    fn drop(&mut self) {
        crate::vm_stack::destroy_main();
    }
}

/// What few frames carry, behind one pointer of the [`Frame`]
/// ([`Frame::cold`]): a call with extra named arguments, a generator's
/// frame, one that caught an exception, one with an `@` open, and a frame
/// attached to a symbol table whose slots it has mapped.
#[derive(Debug)]
pub struct FrameCold {
    /// Extra named args.
    pub named: Vec<(ZStr, Value)>,
    /// The generator this frame belongs to.
    pub generator: Option<Obj>,
    /// The exception being matched by `Catch` ops.
    pub pending_exc: Option<Obj>,
    /// The `error_reporting` masks saved by the `@` operators active in
    /// this frame (`ZEND_BEGIN_SILENCE`), restored when an exception
    /// leaves them.
    pub silence_saved: Vec<i64>,
    /// The attached table's slot of each compiled variable, as
    /// [`Frame::attach_symbol_table`] found them, for the table at
    /// `symtab_slots_of` (a table's slots never move while it lives): an
    /// included file's variables are not where the global table has its
    /// names, and each synchronisation would look them up by name.
    pub(crate) symtab_slots: Vec<u32>,
    pub(crate) symtab_slots_of: *const RefCell<VarStore>,
}

impl Default for FrameCold {
    fn default() -> Self {
        FrameCold {
            named: Vec::new(),
            generator: None,
            pending_exc: None,
            silence_saved: Vec::new(),
            symtab_slots: Vec::new(),
            symtab_slots_of: std::ptr::null(),
        }
    }
}

impl FrameCold {
    /// Whether nothing is held: the frame could do without it.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.named.is_empty()
            && self.generator.is_none()
            && self.pending_exc.is_none()
            && self.silence_saved.is_empty()
            && self.symtab_slots.is_empty()
            && self.symtab_slots_of.is_null()
    }
}

/// The compiled variables and temporaries of a [`Frame`]
/// (`perf/REDESIGN-FRAMES.md`, stage 1). Outside this module they are
/// reached only through the accessors, as slices: stage 2 replaces the two
/// vectors with one contiguous block per call on a VM stack, and only this
/// type and the frame's readying and release change. Its own field of the
/// frame, so that a borrow of the slots leaves the frame's other fields
/// free.
pub struct FrameSlots {
    /// The temporaries: the first `ntmp` of `tmps`' elements.
    tmp_ptr: NonNull<Value>,
    ntmp: u32,
    /// The compiled variables: the first `ncv` of `cvs`' elements.
    cv_ptr: NonNull<CvSlot>,
    ncv: u32,
    /// Temporaries' buffer. Past the first `ntmp`, its elements are
    /// released slots kept for a later call that needs more (its high-water
    /// mark): fitting the slots to another function is a length store, not
    /// a loop over the vector (`perf/REDESIGN-FRAMES.md`, stage 2).
    tmps: Vec<Value>,
    /// Compiled variables' buffer (inline values), likewise.
    cvs: Vec<CvSlot>,
    /// The frame's block on the VM stack (`zend_execute_data` with its
    /// compiled variables and temporaries after it), when the slots live
    /// there ([`FrameSlots::activate`]); null while they are `tmps` and
    /// `cvs`.
    block: *mut crate::vm_stack::ExecuteData,
    /// The VM stack `block` was pushed on (the main one or a fiber's);
    /// null for a generator's heap block ([`FrameSlots::move_to_heap`]).
    owner: *mut crate::vm_stack::VmStack,
}

impl Default for FrameSlots {
    fn default() -> Self {
        FrameSlots::from_vecs(Vec::new(), Vec::new())
    }
}

impl std::fmt::Debug for FrameSlots {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameSlots")
            .field("tmps", &self.tmps())
            .field("cvs", &self.cvs())
            .finish()
    }
}

impl FrameSlots {
    /// The slots held in these vectors: a frame built afresh.
    #[inline]
    fn from_vecs(tmps: Vec<Value>, cvs: Vec<CvSlot>) -> Self {
        let mut s = FrameSlots {
            tmp_ptr: NonNull::dangling(),
            ntmp: 0,
            cv_ptr: NonNull::dangling(),
            ncv: 0,
            tmps,
            cvs,
            block: std::ptr::null_mut(),
            owner: std::ptr::null_mut(),
        };
        s.sync_all();
        s
    }

    /// Moves the frame's slots onto the VM stack as C lays a call out
    /// (`zend_vm_stack_push_call_frame`): one block pushed on the current
    /// stack, the 80-byte header, then the `ncv` compiled variables, then
    /// the `ntmp` temporaries (`ZEND_CALL_VAR_NUM`), each holding what the
    /// frame's own buffers held (moved, the buffers left `IS_UNDEF`). Done
    /// when the frame goes on the frame stack's top ([`FrameStack`]'s
    /// pushes); nothing when the slots are in a block already.
    pub(crate) fn activate(&mut self) {
        use crate::vm_stack::{ExecuteData, CALL_FRAME_SLOT};
        if !self.block.is_null() {
            return;
        }
        let (ncv, ntmp) = (self.ncv as usize, self.ntmp as usize);
        let owner = crate::vm_stack::current();
        // SAFETY: `current` is a live stack of this thread; the block has
        // `ncv + ntmp` slots after its header. The views are the first
        // `ncv`/`ntmp` elements of the buffers: each value is moved (its
        // bytes copied, the source left `IS_UNDEF`, which owns nothing).
        unsafe {
            let ex =
                (*owner).push_call_frame(CALL_FRAME_SLOT + ncv + ntmp, 0, std::ptr::null(), 0, 0);
            let first = ExecuteData::var_num(ex, 0);
            // Moved as bytes, then the sources made `IS_UNDEF` (all zero
            // bytes, asserted below `FrameSlots`): two bulk copies instead of a
            // read, a write and a store per slot.
            let cv_src = self.cv_ptr.as_ptr().cast::<Value>();
            std::ptr::copy_nonoverlapping(cv_src, first, ncv);
            std::ptr::write_bytes(cv_src, 0, ncv);
            let tmp_src = self.tmp_ptr.as_ptr();
            std::ptr::copy_nonoverlapping(tmp_src, first.add(ncv), ntmp);
            std::ptr::write_bytes(tmp_src, 0, ntmp);
            self.cv_ptr = NonNull::new_unchecked(first.cast::<CvSlot>());
            self.tmp_ptr = NonNull::new_unchecked(first.add(ncv));
            self.block = ex;
            self.owner = owner;
        }
    }

    /// [`FrameSlots::activate`] of a frame nothing was written into since
    /// its last block went (a readied frame whose arguments are sent after
    /// this): the block is readied as `i_init_func_execute_data` readies a
    /// frame (its variables undefined; its temporaries `null`, which our
    /// handlers may read before they write) instead of taking the buffers'
    /// values, which are all `IS_UNDEF` (the last activation moved them
    /// out) or values that own nothing.
    #[cfg_attr(not(debug_assertions), inline(always))]
    #[cfg_attr(debug_assertions, inline)]
    #[allow(clippy::inline_always)] // once per call
    pub(crate) fn activate_fresh(&mut self) {
        use crate::vm_stack::{ExecuteData, CALL_FRAME_SLOT};
        if !self.block.is_null() {
            return;
        }
        debug_assert!(
            self.cvs()
                .iter()
                .all(|c| c.get().is_none_or(|v| !v.is_refcounted()))
                && self.tmps().iter().all(|v| !v.is_refcounted()),
            "a frame written into before its block was pushed"
        );
        let (ncv, ntmp) = (self.ncv as usize, self.ntmp as usize);
        let owner = crate::vm_stack::current();
        // SAFETY: `current` is a live stack of this thread; the block has
        // `ncv + ntmp` slots after its header, each written here.
        unsafe {
            let ex =
                (*owner).push_call_frame(CALL_FRAME_SLOT + ncv + ntmp, 0, std::ptr::null(), 0, 0);
            let first = ExecuteData::var_num(ex, 0);
            for i in 0..ncv {
                std::ptr::write(first.add(i), Value::UNDEF);
            }
            for i in 0..ntmp {
                std::ptr::write(first.add(ncv + i), Value::Null);
            }
            self.cv_ptr = NonNull::new_unchecked(first.cast::<CvSlot>());
            self.tmp_ptr = NonNull::new_unchecked(first.add(ncv));
            self.block = ex;
            self.owner = owner;
        }
    }

    /// Moves the slots back into the frame's own buffers and pops the
    /// block ([`FrameSlots::activate`]; `zend_vm_stack_free_call_frame`):
    /// the frame leaves the frame stack's top (a return, a generator's
    /// suspension, a fiber's). Nothing when the slots are not in a block.
    pub(crate) fn deactivate(&mut self) {
        if self.block.is_null() || self.owner.is_null() {
            return;
        }
        let (ncv, ntmp) = (self.ncv as usize, self.ntmp as usize);
        // SAFETY: the views are the block's `ncv + ntmp` slots, the buffers
        // hold at least `ncv`/`ntmp` elements (the views were made over
        // them), each `IS_UNDEF` since `activate`: each value is moved back.
        // `block` is `owner`'s top frame (frames leave the top in order).
        unsafe {
            let first = crate::vm_stack::ExecuteData::var_num(self.block, 0);
            let cv_dst = self.cvs.as_mut_ptr().cast::<Value>();
            std::ptr::copy_nonoverlapping(first, cv_dst, ncv);
            let tmp_dst = self.tmps.as_mut_ptr();
            std::ptr::copy_nonoverlapping(first.add(ncv), tmp_dst, ntmp);
            (*self.owner).free_call_frame(self.block);
            self.cv_ptr = NonNull::new_unchecked(cv_dst.cast::<CvSlot>());
            self.tmp_ptr = NonNull::new_unchecked(tmp_dst);
        }
        self.block = std::ptr::null_mut();
        self.owner = std::ptr::null_mut();
    }

    /// Debug builds: a write through the slot accessors while the slots
    /// have no block is appended, once per call site, to the file
    /// `BUZZS_SLOT_TRACE` names (the writes that must come after the
    /// frame's block is pushed, as C writes a frame only once it is).
    #[cfg(debug_assertions)]
    fn trace_unblocked_write(&self) {
        thread_local! {
            static SEEN: RefCell<std::collections::HashSet<String>> =
                RefCell::new(std::collections::HashSet::new());
        }
        if !self.block.is_null() || self.ncv + self.ntmp == 0 {
            return;
        }
        let Some(path) = std::env::var_os("BUZZS_SLOT_TRACE") else {
            return;
        };
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let site: Vec<&str> = bt
            .lines()
            .filter(|l| !l.trim_start().starts_with("at "))
            .map(|l| l.split_once(": ").map_or(l, |x| x.1).trim())
            .filter(|l| l.starts_with("php_vm::") || l.starts_with("<php_vm::"))
            .filter(|l| !l.contains("FrameSlots>::"))
            .take(4)
            .collect();
        let key = site.join(" < ");
        if SEEN.with(|s| s.borrow_mut().insert(key.clone())) {
            use std::io::Write as _;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = writeln!(f, "{key}");
            }
        }
    }

    /// [`FrameSlots::release_block`] of a frame whose slots may still hold
    /// counted values (a builtin's frame, one cleared for reuse): they
    /// are released first.
    pub(crate) fn release_block_all(&mut self) {
        if self.block.is_null() || self.owner.is_null() {
            return;
        }
        let n = self.ncv as usize + self.ntmp as usize;
        // SAFETY: the block's `ncv + ntmp` slots, each a valid value; one
        // released is left `IS_UNDEF`.
        unsafe {
            let first = crate::vm_stack::ExecuteData::var_num(self.block, 0);
            for i in 0..n {
                if (*first.add(i)).is_refcounted() {
                    drop(std::ptr::replace(first.add(i), Value::UNDEF));
                }
            }
        }
        self.release_block();
    }

    /// Pops the block of a frame that returned (`zend_leave_helper`:
    /// `i_free_compiled_variables`, then `zend_vm_stack_free_call_frame`):
    /// what counted values the slots still hold are released, and nothing
    /// is copied back: the buffers stay as [`FrameSlots::activate`] left
    /// them, every slot `IS_UNDEF` (it moved their values out), which the
    /// next activation takes as they are. Nothing
    /// when the slots are not a VM-stack block.
    #[cfg_attr(not(debug_assertions), inline(always))]
    #[cfg_attr(debug_assertions, inline)]
    #[allow(clippy::inline_always)] // once per return
    pub(crate) fn release_block(&mut self) {
        if self.block.is_null() || self.owner.is_null() {
            return;
        }
        // The return released the variables (`i_free_compiled_variables`
        // is our `release_plain`'s), and every temporary is dead (its
        // `FREE` ran): nothing is left to release.
        #[cfg(debug_assertions)]
        {
            let n = self.ncv as usize + self.ntmp as usize;
            // SAFETY: the block's `ncv + ntmp` slots.
            let first = unsafe { crate::vm_stack::ExecuteData::var_num(self.block, 0) };
            for i in 0..n {
                // SAFETY: as above.
                let v = unsafe { &*first.add(i) };
                debug_assert!(
                    !v.is_refcounted(),
                    "slot {i} of a returned frame still holds {v:?}"
                );
            }
        }
        // SAFETY: `block` is `owner`'s top frame.
        unsafe {
            (*self.owner).free_call_frame(self.block);
            self.cv_ptr = NonNull::new_unchecked(self.cvs.as_mut_ptr());
            self.tmp_ptr = NonNull::new_unchecked(self.tmps.as_mut_ptr());
        }
        self.block = std::ptr::null_mut();
        self.owner = std::ptr::null_mut();
    }

    /// Moves the slots into a heap block of their own, header included,
    /// where they stay for the frame's life: a generator's frame
    /// (`zend_generator_create_zval` copies the frame off the VM stack
    /// once; every resume runs it in place, `zend_generator_resume`).
    /// [`FrameSlots::activate`] and [`FrameSlots::deactivate`] leave such
    /// a block alone. The frame is off the VM stack.
    #[allow(clippy::cast_ptr_alignment, clippy::cast_sign_loss)] // 16-byte slots; a forward offset
    pub(crate) fn move_to_heap(&mut self) {
        use crate::vm_stack::{ExecuteData, CALL_FRAME_SLOT};
        debug_assert!(self.block.is_null(), "a generator's frame is off the stack");
        let (ncv, ntmp) = (self.ncv as usize, self.ntmp as usize);
        let layout = heap_block_layout(ncv + ntmp);
        // SAFETY: the layout has a non-zero size (the header). The header
        // is zeroed (null pointers, `IS_UNDEF` `This`); the slots get the
        // values, moved (each source left `IS_UNDEF`, which owns nothing).
        unsafe {
            let ex = std::alloc::alloc_zeroed(layout).cast::<ExecuteData>();
            if ex.is_null() {
                std::alloc::handle_alloc_error(layout);
            }
            let first = ExecuteData::var_num(ex, 0);
            let cv_src = self.cv_ptr.as_ptr().cast::<Value>();
            for i in 0..ncv {
                std::ptr::write(first.add(i), std::ptr::replace(cv_src.add(i), Value::UNDEF));
            }
            let tmp_src = self.tmp_ptr.as_ptr();
            for i in 0..ntmp {
                std::ptr::write(
                    first.add(ncv + i),
                    std::ptr::replace(tmp_src.add(i), Value::UNDEF),
                );
            }
            debug_assert_eq!(
                first.cast::<u8>().offset_from(ex.cast::<u8>()) as usize,
                CALL_FRAME_SLOT * size_of::<Value>()
            );
            self.cv_ptr = NonNull::new_unchecked(first.cast::<CvSlot>());
            self.tmp_ptr = NonNull::new_unchecked(first.add(ncv));
            self.block = ex;
        }
        self.owner = std::ptr::null_mut();
    }

    /// Puts the slots back in the frame's own buffers, whatever block
    /// holds them (the VM stack's, popped; a generator's heap block,
    /// freed): before the buffers change, and when the frame goes.
    pub(crate) fn move_to_vecs(&mut self) {
        if self.block.is_null() {
            return;
        }
        if !self.owner.is_null() {
            self.deactivate();
            return;
        }
        let (ncv, ntmp) = (self.ncv as usize, self.ntmp as usize);
        // SAFETY: the heap block `to_heap` made for `ncv + ntmp` slots,
        // owned by this frame alone; each value is moved back into the
        // buffers (which hold at least `ncv`/`ntmp` elements, `IS_UNDEF`
        // since `to_heap`), then the block is freed.
        unsafe {
            let first = crate::vm_stack::ExecuteData::var_num(self.block, 0);
            let cv_dst = self.cvs.as_mut_ptr().cast::<Value>();
            for i in 0..ncv {
                std::ptr::write(cv_dst.add(i), std::ptr::read(first.add(i)));
            }
            let tmp_dst = self.tmps.as_mut_ptr();
            for i in 0..ntmp {
                std::ptr::write(tmp_dst.add(i), std::ptr::read(first.add(ncv + i)));
            }
            std::alloc::dealloc(self.block.cast::<u8>(), heap_block_layout(ncv + ntmp));
            self.cv_ptr = NonNull::new_unchecked(cv_dst.cast::<CvSlot>());
            self.tmp_ptr = NonNull::new_unchecked(tmp_dst);
        }
        self.block = std::ptr::null_mut();
    }

    /// Points the view at the whole vectors (a frame built afresh).
    #[inline]
    fn sync_all(&mut self) {
        self.sync_tmps();
        self.sync_cvs();
    }

    /// Points the temporaries' view at the whole vector (after a change
    /// to it that leaves no released slot past the view).
    #[inline]
    fn sync_tmps(&mut self) {
        debug_assert!(
            self.block.is_null(),
            "the buffers are resized only off the stack"
        );
        self.tmp_ptr = NonNull::from(self.tmps.as_mut_slice()).cast();
        self.ntmp = u32::try_from(self.tmps.len()).expect("temporaries");
    }

    /// The same for the compiled variables.
    #[inline]
    fn sync_cvs(&mut self) {
        debug_assert!(
            self.block.is_null(),
            "the buffers are resized only off the stack"
        );
        self.cv_ptr = NonNull::from(self.cvs.as_mut_slice()).cast();
        self.ncv = u32::try_from(self.cvs.len()).expect("compiled variables");
    }

    /// The compiled variables (`ZEND_CALL_VAR_NUM(ex, 0..last_var)`).
    #[inline(always)]
    #[allow(clippy::inline_always)] // two field reads
    #[must_use]
    pub fn cvs(&self) -> &[CvSlot] {
        // SAFETY: the view is the first `ncv` elements of `cvs` (`ncv` is
        // at most its length, and `cv_ptr` its buffer: every change to the
        // vector updates both), borrowed with `self`.
        unsafe { std::slice::from_raw_parts(self.cv_ptr.as_ptr(), self.ncv as usize) }
    }

    /// The compiled variables, to change.
    #[inline(always)]
    #[allow(clippy::inline_always)] // two field reads
    pub fn cvs_mut(&mut self) -> &mut [CvSlot] {
        #[cfg(debug_assertions)]
        self.trace_unblocked_write();
        // SAFETY: as `cvs`, borrowed mutably with `self`.
        unsafe { std::slice::from_raw_parts_mut(self.cv_ptr.as_ptr(), self.ncv as usize) }
    }

    /// The temporaries (`ZEND_CALL_VAR_NUM(ex, last_var..)`).
    #[inline(always)]
    #[allow(clippy::inline_always)] // two field reads
    #[must_use]
    pub fn tmps(&self) -> &[Value] {
        // SAFETY: as `cvs`, for `tmps`.
        unsafe { std::slice::from_raw_parts(self.tmp_ptr.as_ptr(), self.ntmp as usize) }
    }

    /// The temporaries, to change.
    #[inline(always)]
    #[allow(clippy::inline_always)] // two field reads
    pub fn tmps_mut(&mut self) -> &mut [Value] {
        #[cfg(debug_assertions)]
        self.trace_unblocked_write();
        // SAFETY: as `cvs_mut`, for `tmps`.
        unsafe { std::slice::from_raw_parts_mut(self.tmp_ptr.as_ptr(), self.ntmp as usize) }
    }

    /// The address of temporary `t` (`EX_VAR(opline->result.var)`), for a
    /// callee's result slot (`Frame::set_return`); `None` past the
    /// temporaries. It stays valid while these slots are not refitted
    /// (`fit_tmps`) or released: see `Frame`'s `return_value`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a bounds test and an add
    #[must_use]
    pub fn tmp_addr(&mut self, t: u32) -> Option<NonNull<Value>> {
        self.tmps_mut().get_mut(t as usize).map(NonNull::from)
    }

    /// Empties the temporaries' vector for the pool (`clear_frame_buffer`).
    #[inline]
    fn clear_tmps_buffer(&mut self) {
        self.move_to_vecs();
        clear_frame_buffer(&mut self.tmps);
        self.sync_tmps();
    }

    /// Empties the compiled variables' vector for the pool.
    #[inline]
    fn clear_cvs_buffer(&mut self) {
        self.move_to_vecs();
        clear_frame_buffer(&mut self.cvs);
        self.sync_cvs();
    }

    /// Cuts the released temporaries to none (`cut_released`): they stay
    /// in the vector, past the view.
    #[inline]
    fn cut_tmps(&mut self) {
        self.move_to_vecs();
        self.ntmp = 0;
    }

    /// Cuts the released compiled variables to none.
    #[inline]
    fn cut_cvs(&mut self) {
        self.move_to_vecs();
        self.ncv = 0;
    }

    /// Fits the released temporaries to `n`: a length store when the
    /// vector has them (released slots past the view), else it grows.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a test and a store
    // (`n` is at most the vector's length, which `sync_tmps` checks fits.)
    #[allow(clippy::cast_possible_truncation)]
    fn fit_tmps(&mut self, n: usize) {
        self.move_to_vecs();
        if n <= self.tmps.len() {
            self.ntmp = n as u32;
        } else {
            self.grow_tmps(n);
        }
    }

    #[cold]
    #[inline(never)]
    fn grow_tmps(&mut self, n: usize) {
        self.tmps.resize_with(n, || Value::Null);
        self.sync_tmps();
    }

    /// Fits the released compiled variables to `n`, likewise.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a test and a store
    // (`n` is at most the vector's length, which `sync_cvs` checks fits.)
    #[allow(clippy::cast_possible_truncation)]
    fn fit_cvs(&mut self, n: usize) {
        self.move_to_vecs();
        if n <= self.cvs.len() {
            self.ncv = n as u32;
        } else {
            self.grow_cvs(n);
        }
    }

    #[cold]
    #[inline(never)]
    fn grow_cvs(&mut self, n: usize) {
        self.cvs.resize_with(n, || CvSlot::new(None));
        self.sync_cvs();
    }

    /// Gives back the temporaries' buffer when every slot is released.
    #[inline]
    fn shrink_released_tmps(&mut self) {
        self.move_to_vecs();
        if self
            .tmps
            .iter()
            .all(|v| v.ty_in(php_runtime::tymask::UNDEF | php_runtime::tymask::NULL))
        {
            self.tmps = Vec::new();
            self.sync_tmps();
        }
    }

    /// Gives back the compiled variables' buffer when every slot is
    /// released.
    #[inline]
    fn shrink_released_cvs(&mut self) {
        self.move_to_vecs();
        if self.cvs.iter().all(CvSlot::is_none) {
            self.cvs = Vec::new();
            self.sync_cvs();
        }
    }

    /// Changes the temporaries' storage itself, for the tests of the frame
    /// pool (what a released frame keeps): not for the VM's own code,
    /// which sees slices only. The view becomes the whole vector.
    #[doc(hidden)]
    pub fn edit_tmps_storage<R>(&mut self, f: impl FnOnce(&mut Vec<Value>) -> R) -> R {
        self.move_to_vecs();
        let r = f(&mut self.tmps);
        self.sync_tmps();
        r
    }

    /// Both, to change at once (an op reading one kind of slot and
    /// writing the other).
    #[inline(always)]
    #[allow(clippy::inline_always)] // four field reads
    pub fn split_mut(&mut self) -> (&mut [CvSlot], &mut [Value]) {
        #[cfg(debug_assertions)]
        self.trace_unblocked_write();
        // SAFETY: as `cvs_mut` and `tmps_mut`; two vectors never overlap.
        unsafe {
            (
                std::slice::from_raw_parts_mut(self.cv_ptr.as_ptr(), self.ncv as usize),
                std::slice::from_raw_parts_mut(self.tmp_ptr.as_ptr(), self.ntmp as usize),
            )
        }
    }
}

/// `IS_UNDEF` is the all-zero value (`FrameSlots::activate` zero-fills the
/// slots it moved out of).
const _: () = {
    // SAFETY: `Value` is 16 plain bytes (its layout asserts).
    let b: [u8; 16] = unsafe { std::mem::transmute(Value::UNDEF) };
    let mut i = 0;
    while i < 16 {
        assert!(b[i] == 0);
        i += 1;
    }
};

/// The layout of a heap block of `slots` 16-byte slots after the
/// header ([`FrameSlots::move_to_heap`]).
fn heap_block_layout(slots: usize) -> std::alloc::Layout {
    std::alloc::Layout::array::<Value>(crate::vm_stack::CALL_FRAME_SLOT + slots)
        .expect("a frame's size")
}

impl Drop for FrameSlots {
    /// A frame dropped while its slots are a block: they go back into the
    /// buffers (which drop them) and the block is popped.
    fn drop(&mut self) {
        self.move_to_vecs();
    }
}

#[derive(Debug)]
pub struct Frame {
    /// The compiled variables and temporaries ([`FrameSlots`]).
    pub slots: FrameSlots,
    /// Foreach iterators.
    iters: Vec<Option<ForeachIter>>,
    /// Finally states.
    fins: Vec<FinState>,
    /// Pending calls.
    calls: Vec<PendingCall>,
    /// The call's flags (`ZEND_CALL_INFO(call)`, php-src's
    /// `This.u1.type_info`): [`call_info`]'s bits, one word that the
    /// plain return tests with one mask ([`Frame::plain_return_ready`]).
    /// A `Cell`: [`Frame::vars`] marks the store as looked at
    /// (`VARS_USED`) through a shared borrow.
    call_info: std::cell::Cell<u32>,
    /// Variables / attached symbol table. Reached through [`Frame::vars`],
    /// which marks the store as looked at (`call_info::VARS_USED`); only
    /// the frame's own readying and release read the field itself.
    vars_store: Rc<RefCell<VarStore>>,
    /// Arguments as passed (positional; `None` = skipped, or already moved
    /// into its compiled variable when the frame was pushed).
    args: Vec<Value>,
    /// `$this`.
    this: Option<Obj>,
    /// The closure being executed.
    closure: Option<Obj>,
    /// Static variable storage for this call (closures have their own).
    statics: Option<Rc<RefCell<Vec<Option<PhpRef>>>>>,
    /// The function (None for top-level code). Written through
    /// [`Frame::set_func`], [`Frame::take_func`], [`Frame::release_func`]
    /// and [`Frame::borrow_user_code`] only, which keep `ufn` and
    /// `func_borrowed` in step.
    func: Option<Func>,
    /// Whether `func` is borrowed: a bitwise copy of a declared function's
    /// handle, not counted (php-src's `EX(func)`, a plain pointer whose
    /// lifetime the function table guarantees). Never dropped as a counted
    /// handle: [`Frame::release_func`] and the frame's drop forget it,
    /// [`Frame::own_func`] counts it before `func` hands it out. Set only
    /// by [`Frame::borrow_user_code`], for a function [`borrows_func`]
    /// accepts.
    func_borrowed: bool,
    /// The user function `func` holds, uncounted (stage 3.1,
    /// `perf/REDESIGN-FRAMES.md`): `func`'s own handle keeps it alive, so
    /// the frame holds one counted handle, not two. Read by
    /// [`Frame::ufn_addr`] and [`ufn_of`].
    ufn: Option<NonNull<UserFunction>>,
    /// The code. In a user frame readied for a changed callee it is the
    /// function's own handle, uncounted (`code_borrowed`, stage 3.2,
    /// `perf/REDESIGN-FRAMES.md`): `func` keeps it alive. Written through
    /// [`Frame::set_code`] and [`Frame::borrow_user_code`]; the frame's
    /// drop releases it only when owned.
    code: CodeHandle,
    /// Whether `code` is borrowed from the function `func` holds (not
    /// counted).
    code_borrowed: bool,
    /// Next instruction.
    ip: usize,
    /// Class scope (`self`).
    scope: Option<Rc<Class>>,
    /// Called scope (`static`).
    called: Option<Rc<Class>>,
    /// Whether `scope` and `called` are uncounted (php-src's
    /// `fbc->common.scope` and `Z_OBJCE(This)` or the `ce` in `This`,
    /// plain pointers): set by a planned method or static call
    /// ([`Frame::set_borrowed_scopes`]), whose classes are declared ones
    /// that outlive the frame's call (a method's `$this` keeps its class,
    /// and so the method's scope, alive; the class table holds a static
    /// call's to the request's end). Any mutable access makes them counted
    /// first ([`Frame::own_scopes`]), and so does a fiber taking the frame
    /// off the stack ([`Frame::own_handles`]); the frame's release
    /// forgets them.
    scopes_borrowed: bool,
    /// Where the return value goes.
    ret: RetTarget,
    /// Frame kind.
    kind: FrameKind,
    /// Whether this is a constructor call (`new` result is the object).
    is_ctor: bool,
    /// The state only rare frames have ([`FrameCold`]): `None` in a plain
    /// call's frame, so readying, testing and releasing one touch a single
    /// word for all of it (php-src keeps the like in `call_info` flags and
    /// side tables: `ZEND_CALL_HAS_EXTRA_NAMED_PARAMS`,
    /// `ZEND_CALL_GENERATOR`, the silence temporaries). Set through
    /// [`Frame::cold_mut`]; read through the accessors of the same names.
    ///
    /// The box outlives its use: a frame that needed it once keeps it,
    /// emptied, for the next call in its slot (as it kept the buffers when
    /// they were fields: an `@` in a loop's callee allocates once, and
    /// `memory_get_usage()` does not move), and `call_info::COLD` says whether
    /// it holds anything. Not in use, it is empty.
    cold: Option<Box<FrameCold>>,
    /// Builtin being executed (for backtraces).
    builtin_name: Option<ZStr>,
    /// Original method name for `__call` frames.
    magic_name: Option<ZStr>,
    /// Whether arguments were passed from strict-types code.
    caller_strict: bool,
    /// Whether the call came from internal code (no "called in" suffix).
    called_from_internal: bool,
    /// Whether this invocation has an active begin/end observation.
    observed: bool,
    /// VM implementation frames must not be exposed as PHP calls.
    observer_hidden: bool,
    /// Made current by the tape's call protocol (`exec::tape::calls`),
    /// which leaves every field but the slots, the passed arguments and the
    /// resume state as [`Frame::clear_for_reuse`] leaves them: released by
    /// [`Frame::release_returning`].
    direct: bool,
    /// The passed-argument count of a frame the tape's call protocol made
    /// current (`ZEND_CALL_NUM_ARGS`): its arguments are all in their
    /// compiled variables, so `args` stays empty instead of holding a
    /// `None` per argument. See [`Frame::num_args`].
    direct_argc: u32,
    /// Released by [`Frame::release_returning`] and untouched since: every
    /// field is in its released state, the slot vectors are sized for the
    /// code of `ufunc`, which the frame still holds (`keeps_function`),
    /// and the variable store is empty ([`Frame::is_released_for`]). A
    /// call of that same function readies it with nothing left to do
    /// (`exec::tape::calls::ready_frame`). Cleared by every other release
    /// and by every readying.
    released_direct: bool,
    /// The caller's result slot (`EX(return_value)`): the address of the
    /// caller's temporary that `ret` names, stored with it at the call
    /// ([`Frame::set_return`]), so that the plain return writes the value
    /// through it without looking the slot up. `None` for a discarded
    /// result. Meaningful only while `call_info::RET_UNPLACED` is clear
    /// (every write of `ret` that does not give the address sets it:
    /// [`Frame::set_ret`]); read by `Vm::return_plain` only.
    ///
    /// Valid while the frame is live: it points into the caller's
    /// temporaries' buffer ([`FrameSlots`]' `tmps`), which is resized
    /// only when the caller's frame is readied for a call
    /// ([`FrameSlots::fit_tmps`]) or released (`clear_tmps_buffer`,
    /// `shrink_released_tmps`), never while it is live, and so never
    /// while a frame it called is (the caller stays live below its
    /// callee; a fiber or generator moves the frames' boxes, not the
    /// buffers).
    return_value: Option<NonNull<Value>>,
}

/// The bits of [`Frame`]'s `call_info` word (php-src's `ZEND_CALL_*` of
/// `Zend/zend_compile.h`, where one has the same meaning:
/// `HAS_SYMBOL_TABLE` is `ZEND_CALL_HAS_SYMBOL_TABLE`).
///
/// ref: `Zend/zend_compile.h` (`ZEND_CALL_INFO`, `ZEND_CALL_*`)
pub(crate) mod call_info {
    /// A plain call's frame: entered through a call plan
    /// (`exec::tape::calls::call_planned`) or by the prepared call of a
    /// plain declaration (`calls::enter`), with nothing but its slots, a
    /// method's `$this` and scopes to release. Its return is
    /// `Vm::return_plain`, which releases it through
    /// `Frame::release_plain`. Cleared by every release. (C has no such
    /// bit: its return tests the bits that make a frame not plain.)
    pub(crate) const PLAIN: u32 = 1 << 0;
    /// Whether anything has reached the variable store since the frame
    /// was readied (`Frame::vars`, `Frame::set_vars`). Unset, the store
    /// is as the readying left it: this frame's alone, without values,
    /// own names or a name index, so a return has nothing to test or
    /// release there (three loads and a loop a call otherwise).
    pub(crate) const VARS_USED: u32 = 1 << 1;
    /// The frame's `ret` names a temporary whose address `return_value`
    /// does not hold (`Frame::set_ret` without it).
    pub(crate) const RET_UNPLACED: u32 = 1 << 2;
    /// Whether the rare state (`FrameCold`: extra named arguments, the
    /// generator, a caught exception, `@` masks, symbol-table slots) is
    /// in use: php-src's `ZEND_CALL_HAS_EXTRA_NAMED_PARAMS`,
    /// `ZEND_CALL_GENERATOR` and side tables, one bit here.
    pub(crate) const COLD: u32 = 1 << 3;
    /// The frame has been given something a plain builtin call's frame
    /// does not hold: `$this`, a class scope or called scope, a closure,
    /// static variables, a `__call` name or a pending call. Set by the
    /// accessors that can store one (`Frame::this_mut`, `scope_mut`,
    /// `called_mut`, `closure_mut`, `statics_mut`, `magic_name_mut`,
    /// `calls_mut`, `set_borrowed_scopes`), one `or` each; cleared only by
    /// a release that leaves all of them empty. php-src's
    /// `ZEND_CALL_RELEASE_THIS`, `ZEND_CALL_CLOSURE` and the like, which
    /// `zend_vm_stack_free_call_frame`'s callers test in the same word
    /// (ref: `Zend/zend_vm_def.h` `ZEND_DO_ICALL`). The bit may be set while
    /// the fields are empty again (it only sends a builtin's release to
    /// its full test); a field holding something while it is clear is a
    /// bug, which `Frame::release_builtin` asserts in debug builds.
    pub(crate) const HELD: u32 = 1 << 4;
    /// A builtin frame released by `Frame::release_builtin`, which keeps
    /// its function handle and name for the next builtin call at this
    /// depth: `kind` is `Builtin`, the code is the empty op array, the
    /// slot views are cut, `func` holds the builtin (`ufn` is `None`, the
    /// code owned) and `builtin_name` its name or nothing, `VARS_USED`,
    /// `HELD`, `COLD` and `HAS_SYMBOL_TABLE` are clear. A call of the same
    /// builtin readies it with one pointer compare
    /// (`Frame::ready_builtin`), as php-src's `zend_vm_init_call_frame`
    /// stores `func` and nothing else changes. Cleared by every readying
    /// and full release (`Frame::reinit_same_call` drops the kept handles
    /// for a user call).
    pub(crate) const BUILTIN_KEPT: u32 = 1 << 5;
    /// `$this` is the caller's own, held uncounted: a method called as
    /// `$this->m()`, whose callee's `This` php-src neither counts nor
    /// marks `ZEND_CALL_RELEASE_THIS` (ref: `Zend/zend_vm_def.h`
    /// `ZEND_INIT_METHOD_CALL`, `OP1_TYPE == IS_UNUSED`): the caller holds
    /// the object for the whole call, below this frame. Set only by
    /// `Frame::set_borrowed_this`, with `HELD`. A borrowed `$this` is
    /// never released as a counted handle: the releases forget it
    /// (`Frame::release_this`, `Frame::clear_this`, the frame's drop), and
    /// it is counted first (`Frame::own_this`) before it may change
    /// (`Frame::this_mut`) or the frame may outlive its caller's hold
    /// (`Frame::own_handles`, a fiber's frames taken off the stack). Every
    /// reader that keeps the object (a closure binding `$this`, a
    /// backtrace, an exception) clones it, which counts.
    pub(crate) const THIS_BORROWED: u32 = 1 << 6;
    /// The frame's call was made by its caller running on its tape: a
    /// planned call (`exec::tape::calls::call_planned`, reached only from
    /// `run_tape`'s call instruction, which runs a frame whose op array
    /// is lowered, whose tape state is prepared, and whose slots fit the
    /// code). Those stay so while the caller is live below this frame (a
    /// live frame's slots are not refitted, a tape's state is not undone),
    /// so the return takes the caller up testing only what a callee can
    /// change (`exec::tape::take_up`'s `UP_LEAVE`: a symbol table
    /// attached, a safe point due), as php-src's `ZEND_VM_LEAVE` reloads
    /// `execute_data` and the opline. Set by `Frame::init_planned` with
    /// `PLAIN`; cleared wherever `PLAIN` is set by another call
    /// (`Frame::set_plain`) or cleared by a release, so it is never left
    /// from an earlier call in the frame.
    pub(crate) const CALLER_TAPED: u32 = 1 << 7;
    /// What `Frame::release_builtin` tests at once: a builtin's frame that
    /// acquired nothing (`HELD`), whose store nothing reached (`VARS_USED`),
    /// without rare state or a symbol table, is released by
    /// `zend_vm_stack_free_args` and the header stores alone.
    pub(crate) const BUILTIN_RELEASE_MASK: u32 = HELD | VARS_USED | COLD | HAS_SYMBOL_TABLE;
    /// `ZEND_CALL_HAS_SYMBOL_TABLE`: a symbol table has been attached.
    pub(crate) const HAS_SYMBOL_TABLE: u32 = 1 << 20;
    /// What `Vm::return_plain` tests at once (`zend_leave_helper`'s
    /// `call_info & (ZEND_CALL_CODE | ZEND_CALL_TOP |
    /// ZEND_CALL_HAS_SYMBOL_TABLE | ...)`): the frame is plain when its
    /// word, masked, is `PLAIN` alone.
    pub(crate) const RETURN_MASK: u32 = PLAIN | VARS_USED | RET_UNPLACED | COLD | HAS_SYMBOL_TABLE;
}

/// The user function a frame's `func` holds ([`Frame::ufunc`]), from the
/// field alone: for code that borrows the frame's other fields meanwhile.
#[inline(always)]
#[allow(clippy::inline_always)] // a tag test and a load
#[must_use]
pub fn user_fn(func: Option<&Func>) -> Option<&Rc<UserFunction>> {
    match func {
        Some(Func::User(u)) => Some(u),
        _ => None,
    }
}

/// The user function of a frame from its `func` and `ufn` fields alone
/// ([`Frame::ufunc`] without the variant test), borrowed as long as
/// `func`: for code that borrows the frame's other fields meanwhile.
#[inline(always)]
#[allow(clippy::inline_always)] // a load
#[must_use]
pub(crate) fn ufn_of(
    func: Option<&Func>,
    ufn: Option<NonNull<UserFunction>>,
) -> Option<&UserFunction> {
    debug_assert_eq!(
        ufn.map_or(0, |p| p.as_ptr() as usize),
        user_fn(func).map_or(0, |u| Rc::as_ptr(u) as usize)
    );
    // SAFETY: `ufn` is the address of the function `func` holds (every
    // write of `func` sets it: `Frame::set_func`, `Frame::take_func`,
    // `Frame::release_func`, `Frame::borrow_user_code`), and `func` is
    // borrowed for the result's lifetime, so the function lives at least
    // that long: a counted `func` keeps it alive, a borrowed one stands for
    // the table's handle, which outlives the frame's (`borrows_func`).
    ufn.map(|p| unsafe { &*p.as_ptr() })
}

/// Whether a frame readied for `uf` may hold its function borrowed
/// (`Frame::func_borrowed`, uncounted, as php-src's `EX(func)`): `uf` is a
/// declared function or method, which the function table or its class's
/// method table holds from its declaration to the request's end, and
/// whose frame never leaves the call stack before its return.
///
/// The tables let a user function go only in `Vm::request_reset` (the
/// functions' and classes' passes, after the request's shutdown, when no
/// PHP code runs again in the request: destructors are off, and every
/// frame left over is only dropped, `FrameStack::clear`, which forgets a
/// borrowed handle without reading it), and when the process discards
/// the tables. The frames that would outlive their call, or whose
/// function the tables do not hold, keep counted handles:
///
/// - a closure's function (`CLOSURE`, `FAKE_CLOSURE`): its closure object
///   holds it, and the object can die while a pooled frame still keeps the
///   function for the next call (`Frame::keeps_function`); a closure's
///   template is held by its declaring unit, which an include can drop;
/// - a generator function's (`GENERATOR`): its frame moves into the
///   generator object, which may run its `finally` blocks after the call;
/// - a frame that a suspended fiber takes off the stack
///   (`FrameStack::split_off` counts its handles, `Frame::own_handles`).
#[inline(always)]
#[allow(clippy::inline_always)] // a mask test
#[must_use]
pub(crate) fn borrows_func(uf: &UserFunction) -> bool {
    use crate::func::flags;
    uf.flags & (flags::CLOSURE | flags::FAKE_CLOSURE | flags::GENERATOR) == 0
}

/// What the shared compiled-variable names of a frame's variable store
/// (`VarNames::shared`) are, as [`Frame::clear_for_reuse`] found them, so
/// that the rest of the release goes back to the store only to change
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SharedNames {
    /// Not looked at.
    Unknown,
    /// None.
    None,
    /// Those of the frame's code.
    Code,
    /// Those of another code.
    Other,
}

/// Keep small call buffers allocation-free without retaining exceptional frame sizes.
///
/// An empty buffer is left alone: `Vec::clear` of an empty vector still
/// calls the element type's out-of-line slice `drop_in_place` (measured on
/// every return for the named and positional argument buffers).
#[inline]
fn clear_frame_buffer<T>(buffer: &mut Vec<T>) {
    if buffer.capacity() > 256 {
        *buffer = Vec::new();
    } else if !buffer.is_empty() {
        buffer.clear();
    }
}

/// [`clear_frame_buffer`] of the passed-argument buffer of a recycled
/// frame, without the out-of-line slice drop glue of `Vec::clear`: a call
/// with arguments leaves one entry per argument, `None` once moved into its
/// compiled variable (`ZEND_CALL_NUM_ARGS`), so the buffer is usually
/// non-empty but owns nothing. The values left in it (extra arguments) are
/// released front to back, as `clear` releases them.
#[inline]
fn clear_arg_buffer(buffer: &mut Vec<Value>) {
    if buffer.capacity() > 256 {
        *buffer = Vec::new();
        return;
    }
    for arg in &mut *buffer {
        if let Some(v) = arg.take() {
            release_slot(v);
        }
    }
    // SAFETY: every element is `IS_UNDEF` now, which owns nothing, so
    // cutting the length to zero forgets no value (the elements are initialised
    // and `0 <= capacity`).
    unsafe { buffer.set_len(0) };
}

/// [`clear_arg_buffer`] of a returning builtin's frame
/// ([`Frame::release_builtin`]): every entry holds a sent argument, which
/// the caller's variable usually still holds too, so each is released as
/// [`release_cv`] releases a compiled variable (a handle that is not the
/// last decremented inline, without `Value`'s out-of-line drop glue: ~30
/// instructions an argument), front to back.
#[inline(always)]
#[allow(clippy::inline_always)] // once per tape builtin call
fn clear_native_args(buffer: &mut Vec<Value>) {
    if buffer.capacity() > 256 {
        *buffer = Vec::new();
        return;
    }
    for arg in &mut *buffer {
        release_native_arg(arg);
    }
    // SAFETY: every element is `IS_UNDEF` now, which owns nothing, so
    // cutting the length to zero forgets no value (the elements are initialised
    // and `0 <= capacity`).
    unsafe { buffer.set_len(0) };
}

/// Releases one argument of a builtin's frame, leaving `None`: a scalar
/// is forgotten, a handle is read out of its slot alone (`take` copied the
/// whole `Option<Value>` through the stack in two overlapping pieces, a
/// failed store forward on every argument).
#[inline(always)]
#[allow(clippy::inline_always)] // once per argument of a builtin call
fn release_native_arg(arg: &mut Value) {
    if !arg.is_refcounted() {
        // Undefined, a scalar or an uncounted string: owns nothing, only
        // the slot's state changes.
        std::mem::forget(std::mem::replace(arg, Value::UNDEF));
        return;
    }
    // The handle moved out, `IS_UNDEF` left; a last handle is released as
    // a variable's is (`release_cv`), a shared one only loses its count.
    match std::mem::replace(arg, Value::UNDEF).into_owned() {
        Owned::Str(s) => drop(s),
        Owned::Array(h) if h.refcount() > 1 => drop(h),
        Owned::Object(h) if h.refcount() > 1 => drop(h),
        Owned::Reference(h) if h.refcount() > 1 => drop(h),
        other => release_cv(Value::from(other)),
    }
}

/// Empties an `Option` field of a frame being recycled. Only a set field is
/// written: storing `None` over an unknown value calls the payload's
/// out-of-line `drop_in_place` (an object handle's) even when it was
/// already `None`, the common case for most fields of a returning frame.
#[inline(always)]
#[allow(clippy::inline_always)] // a dozen fields per return
fn clear_opt<T>(slot: &mut Option<T>) {
    if slot.is_some() {
        *slot = None;
    }
}

/// [`clear_opt`] of a name field (a builtin frame's): `ZStr`'s release is
/// in line, where storing `None` over the `Option` called the out-of-line
/// drop glue (~15 instructions a builtin call).
#[inline(always)]
#[allow(clippy::inline_always)] // once per builtin call
fn release_name_field(slot: &mut Option<ZStr>) {
    if let Some(name) = slot.take() {
        drop(name);
    }
}

/// Empties an object-handle field (`$this`, the closure) of a frame
/// being recycled: a handle that is not the object's last is released
/// inline (`GC_DELREF`), without the call into `Option<Obj>`'s
/// out-of-line drop glue (~18 instructions a method or closure return);
/// the last one, whose release may run a destructor, is left to that glue
/// in place, as [`clear_opt`] leaves it (the field still holds the handle
/// while it is released).
#[inline(always)]
#[allow(clippy::inline_always)] // twice per direct return
fn release_obj_field(slot: &mut Option<Obj>) {
    let last = match slot.as_ref() {
        None => return,
        Some(o) => o.refcount() <= 1,
    };
    if last {
        release_last_obj_field(slot);
    } else if let Some(o) = slot.take() {
        drop(o);
    }
}

/// [`release_obj_field`] of an object's last handle, out of line.
#[cold]
#[inline(never)]
fn release_last_obj_field(slot: &mut Option<Obj>) {
    *slot = None;
}

/// Releases a value taken out of a compiled variable of a frame being
/// released (`i_free_compiled_variables`): a value that is not counted
/// (`Z_REFCOUNTED_P` clear: scalars, interned strings, the empty array)
/// owns nothing and is forgotten without the drop glue's dispatch on the
/// type; a counted one is released through it.
#[inline(always)]
#[allow(clippy::inline_always)] // once per compiled variable of a return
fn release_cv(v: Value) {
    if v.is_refcounted() {
        drop(v);
    } else {
        std::mem::forget(v);
    }
}

/// Releases a value taken out of a recycled frame's slot: scalars own
/// nothing and are forgotten (no `drop_in_place` call); anything else is
/// dropped as before.
#[inline(always)]
#[allow(clippy::inline_always)] // once per temporary and compiled variable
fn release_slot(v: Value) {
    if v.ty_in(
        php_runtime::tymask::UNDEF
            | php_runtime::tymask::NULL
            | php_runtime::tymask::BOOL
            | php_runtime::tymask::LONG
            | php_runtime::tymask::DOUBLE,
    ) {
        std::mem::forget(v);
    } else {
        drop(v);
    }
}

/// Whether `v` is counted: anything but `null`, a boolean or a number.
fn is_counted(v: &Value) -> bool {
    !v.ty_in(
        php_runtime::tymask::UNDEF
            | php_runtime::tymask::NULL
            | php_runtime::tymask::BOOL
            | php_runtime::tymask::LONG
            | php_runtime::tymask::DOUBLE,
    )
}

/// Releases a compiled variable of a returning frame in place
/// (`i_free_compiled_variables`, with its `gc_check_possible_root`).
///
/// C's loop tests each variable once, `Z_REFCOUNTED_P(cv)` (the
/// `type_flags` byte), and does nothing more for one that owns nothing.
/// So does this: an undefined variable, a scalar, an interned string or
/// the shared empty array costs the test and the store of the undefined
/// state; a string an inline count decrement; an array or a reference held
/// elsewhere too a count decrement and the possible-root test inline; a
/// last array or reference handle, an object or a resource one call
/// ([`release_rooted_cv`]).
#[inline(always)]
#[allow(clippy::inline_always)] // once per compiled variable of a return
fn release_cv_in_place(slot: &mut Value) {
    if slot.is_refcounted() {
        // Each handle is read out of the slot where it is, the slot left
        // undefined, then the count decremented (`GC_DELREF`).
        //
        // php-src's loop does `if (!GC_DELREF(ref)) rc_dtor_func(ref);
        // else gc_check_possible_root(ref);` inline for every kind. So
        // does this for the handles a return releases most (a WordPress
        // request: 4 in 10 counted variables an array still held
        // elsewhere, 3 in 10 a reference still held elsewhere: `global`
        // binds, by-reference parameters): no call, ~10 instructions,
        // where the out-of-line release ([`release_rooted_cv`]) cost ~45.
        // The rest (a last handle, an object, a resource) goes out of
        // line by the slot's address, which takes it out there.
        // One switch on the type byte, as C's: the handle is read out
        // of the slot (left undefined) only for the cases released here.
        // SAFETY (each `take_handle_unchecked`): the arm's type is the
        // slot's.
        match slot.ty() {
            php_runtime::ty::STRING => drop(unsafe { slot.take_handle_unchecked::<ZStr>() }),
            php_runtime::ty::ARRAY if slot.as_array().is_some_and(|a| a.refcount() > 1) => {
                release_shared_array(unsafe { slot.take_handle_unchecked() });
            }
            // `GC_DELREF`; the handle's own release does the reference's
            // `gc_check_possible_root` (as `release_rooted_cv` drops it).
            php_runtime::ty::REFERENCE if slot.as_php_ref().is_some_and(|r| r.refcount() > 1) => {
                drop(unsafe { slot.take_handle_unchecked::<PhpRef>() });
            }
            _ => release_rooted_cv(slot),
        }
    } else {
        // Nothing counted: the undefined state stored, the old bytes
        // forgotten (`ZVAL_UNDEF`).
        std::mem::forget(slot.take_keep_u2());
    }
}

/// The release of a compiled variable's array handle that is not the
/// last one (`refcount() > 1`), already out of its slot:
/// `gc_check_possible_root` (the array buffered as a possible root
/// unless it has a mark: one flag test inline, the buffering out of line)
/// then `GC_DELREF`, in [`release_rooted_cv`]'s order ([`crate::gc::possible_root`]
/// of the handle before its drop). An empty array's shared handle
/// (count 2, an immutable mark) is neither buffered nor counted.
#[inline(always)]
#[allow(clippy::inline_always)] // once per shared array of a return
fn release_shared_array(a: php_runtime::ZArray) {
    debug_assert!(a.refcount() > 1);
    if a.gc_root_mark() == 0 {
        php_runtime::ref_roots::array_released(&a);
    }
    drop(a);
}

/// [`release_cv_in_place`] of an array's last handle, an object, a
/// resource or a reference's last handle: taken out of its slot (left undefined first, as `take`
/// leaves it), then what `crate::gc::cvs_released` records for it
/// ([`crate::gc::possible_root`]: a handle released to a non-zero count,
/// or the elements of an array whose last handle goes), then its release.
/// Out of line: the call is that of `possible_root` it replaces. Given
/// the slot, not the value: a value argument was copied to the caller's
/// stack first, in the loop over the variables.
#[inline(never)]
fn release_rooted_cv(slot: &mut Value) {
    let Some(v) = slot.take() else {
        return;
    };
    match v.into_owned() {
        // A reference held elsewhere too (`global $x`, a by-reference
        // parameter): `GC_DELREF` and `gc_check_possible_root`, which the
        // handle's own release makes inline (a reference to an array or
        // an object is recorded there). [`crate::gc::possible_root`] of
        // such a handle records nothing, so it is not called for it.
        Owned::Reference(r) if r.refcount() > 1 => drop(r),
        // The last handle of an array: destroyed in one pass, its
        // elements' roots buffered as they go.
        Owned::Array(a) if a.refcount() == 1 => {
            crate::gc::release_rooted_value(Value::Array(a));
        }
        v => {
            let v = Value::from(v);
            crate::gc::possible_root(&v);
            release_cv(v);
        }
    }
}

/// Empties `v` and fills it with `n` values made by `make` (the
/// temporaries, iterators, finally slots and compiled variables of one
/// function, in a pooled frame buffer that usually has the capacity
/// already).
#[inline]
pub(crate) fn refill_with<T>(v: &mut Vec<T>, n: usize, make: impl Fn() -> T) {
    // A recycled buffer is usually empty already (see `clear_frame_buffer`).
    if !v.is_empty() {
        v.clear();
    }
    if n != 0 {
        // `resize_with` stores the length once, after the loop; a `push`
        // per element stored it every time (~9 instructions an element).
        v.resize_with(n, make);
    }
}

/// Cuts or grows `v`, whose elements are all in their released state, to
/// `n` elements, making the new ones with `make`: the ones kept are not
/// written ([`Frame::reinit_for_call`]). When the frame has room for `n`
/// (the common case: most functions have no iterator or finally state)
/// it is one length store, as php-src's frame sizes are
/// (`i_init_func_execute_data`); only a growth makes elements.
///
/// A growth within the capacity (a frame cut for a function with fewer
/// iterators, now readied for one with more: one readying in six of a
/// pooled frame for another function in a `WordPress` request) writes the
/// new elements in place, inline: `resize_with` was a call of ~30
/// instructions for one or two elements. Only a growth past the capacity
/// (the frame's first use for that many) calls out.
#[inline(always)]
#[allow(clippy::inline_always)] // a compare and a store, twice per readying
fn fit_released<T>(v: &mut Vec<T>, n: usize, make: impl Fn() -> T) {
    let len = v.len();
    if n <= len {
        // SAFETY: `n` is at most the length, and the elements cut are
        // released: they own nothing, so not dropping them forgets nothing
        // (the callers' contract, above).
        unsafe { v.set_len(n) };
    } else if n <= v.capacity() {
        let p = v.as_mut_ptr();
        for i in len..n {
            // SAFETY: `i` is below the capacity, so `p.add(i)` is in the
            // buffer, past the length: uninitialised (or a forgotten
            // released element, which owns nothing), written once without
            // reading or dropping what is there.
            unsafe { p.add(i).write(make()) };
        }
        // SAFETY: the elements `len..n` were just initialised, and `n` is
        // at most the capacity.
        unsafe { v.set_len(n) };
    } else {
        grow_released(v, n, make);
    }
}

/// [`fit_released`] past the vector's capacity.
#[cold]
#[inline(never)]
fn grow_released<T>(v: &mut Vec<T>, n: usize, make: impl Fn() -> T) {
    v.resize_with(n, make);
}

/// Empties `v`, whose elements are all in their released state
/// ([`fit_released`] to no element; [`Frame::reinit_for_builtin`]).
#[inline]
fn cut_released<T>(v: &mut Vec<T>) {
    forget_released(v, 0);
}

/// Cuts `v` to `n` elements without dropping the ones cut, which own
/// nothing (released slots, scalars): each is popped and forgotten, a
/// loop that reads nothing it uses and compiles to one store of the
/// length. `truncate` and `clear` run the drop glue of every element (a
/// jump on the tag of each temporary, or a call of the out-of-line glue:
/// ~10 instructions each), and a forgotten `drain` leaves a call of the
/// drain's own out-of-line drop (~22 instructions a cut).
#[inline(always)]
#[allow(clippy::inline_always)] // a store, in the callers' own loops
pub(crate) fn forget_released<T>(v: &mut Vec<T>, n: usize) {
    if v.len() > n {
        // SAFETY: `n` is below the length, and the elements cut are
        // released: they own nothing, so not dropping them forgets nothing
        // (the callers' contract, above).
        unsafe { v.set_len(n) };
    }
}

/// Moves the last frame of `from` onto the end of `to` with one copy.
///
/// php-src reuses the VM stack memory in place
/// (`zend_vm_stack_push_call_frame` / `zend_vm_stack_free_call_frame`); the
/// frame pool stands in for that, and a `Frame` is a few hundred bytes, so
/// how it travels matters: `Vec::pop` + `Vec::push` and `extend(drain(..))`
/// both copy it twice, through a temporary (measured at 227 instructions
/// per transfer). Returns `false`, moving nothing, when `from` is empty.
#[inline]
#[allow(dead_code)]
pub(crate) fn move_last_frame(from: &mut Vec<Frame>, to: &mut Vec<Frame>) -> bool {
    let Some(last) = from.len().checked_sub(1) else {
        return false;
    };
    to.reserve(1);
    let len = to.len();
    // SAFETY: `from[last]` is an initialised element, and `to` has room
    // for one more element after `reserve`. The frame's bytes are copied
    // once into that spare slot; `from` then stops owning the frame (its
    // length is cut below `last`) and `to` starts owning the copy (its
    // length is raised over it). Nothing between the copy and the two
    // length stores can panic, so the frame is owned by exactly one of the
    // two vectors at every point: this is `Vec::pop` followed by
    // `Vec::push` without the intermediate value.
    unsafe {
        std::ptr::copy_nonoverlapping(from.as_ptr().add(last), to.as_mut_ptr().add(len), 1);
        from.set_len(last);
        to.set_len(len + 1);
    }
    true
}

/// A frame's code handle ([`Frame::code`]): an `Rc` that the frame may
/// hold uncounted (borrowed from its function). Not `Clone`: `.clone()`
/// goes through `Deref` to `Rc::clone`, a counted handle of its own.
///
/// **The invariant of a borrowed code** (`Frame::code_borrowed`): the
/// function whose `code` handle it copies, which owns the counted handle,
/// outlives the borrow. The frame's `func` holds that function for as long
/// as the code is borrowed: every write of `func` other than
/// `Frame::borrow_user_code` makes the code owned first (`own_code`). The
/// function's code is also not mutated while borrowed: nothing changes an
/// op array a function holds once it is declared (the optimizer's
/// `Rc::get_mut` runs on a freshly compiled unit, before any frame can
/// borrow its code; [`code_is_borrowed`] asserts it in debug builds).
pub struct CodeHandle(ManuallyDrop<Rc<Code>>);

#[cfg(debug_assertions)]
thread_local! {
    /// The op arrays borrowed by frames, with the number of borrows (debug
    /// builds: `code_is_borrowed`).
    static BORROWED_CODE: std::cell::RefCell<HashMap<usize, usize>> =
        std::cell::RefCell::new(HashMap::new());
}

/// Counts a borrow of `code` taken (`+1`) or given up (`-1`), in debug
/// builds.
#[inline(always)]
#[allow(clippy::inline_always)] // nothing in a release build
fn note_borrow(code: &Rc<Code>, taken: bool) {
    #[cfg(debug_assertions)]
    BORROWED_CODE.with(|b| {
        let mut b = b.borrow_mut();
        let key = Rc::as_ptr(code) as usize;
        let n = b.entry(key).or_insert(0);
        if taken {
            *n += 1;
        } else {
            *n -= 1;
            if *n == 0 {
                b.remove(&key);
            }
        }
    });
    #[cfg(not(debug_assertions))]
    let _ = (code, taken);
}

/// Whether a frame holds `code` borrowed ([`CodeHandle`]): always `false`
/// in a release build, where it is not tracked. For the debug assertion of
/// code that mutates an op array in place.
#[must_use]
pub fn code_is_borrowed(code: *const Code) -> bool {
    #[cfg(debug_assertions)]
    {
        BORROWED_CODE.with(|b| b.borrow().contains_key(&(code as usize)))
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = code;
        false
    }
}

impl CodeHandle {
    #[inline(always)]
    #[allow(clippy::inline_always)] // a move and a flag test
    fn new(code: Rc<Code>) -> Self {
        // Every frame takes its code here: what runs is marked, so that
        // clearing the caches skips the rest (`Code::clear_runtime_caches`).
        code.mark_used();
        CodeHandle(ManuallyDrop::new(code))
    }
}

impl std::ops::Deref for CodeHandle {
    type Target = Rc<Code>;
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    fn deref(&self) -> &Rc<Code> {
        &self.0
    }
}

impl std::fmt::Debug for CodeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

/// A frame's parts a return reads apart ([`Frame::return_parts_mut`]).
pub(crate) struct ReturnParts<'a> {
    pub(crate) func: Option<&'a Func>,
    pub(crate) ufn: Option<NonNull<UserFunction>>,
    /// (The fields themselves: read only when a declared type is tested.)
    pub(crate) scope: &'a Option<Rc<Class>>,
    pub(crate) called: &'a Option<Rc<Class>>,
    pub(crate) slots: &'a mut FrameSlots,
    pub(crate) code: &'a OpArray,
}

/// Byte offsets of the header fields compiled traces read
/// (`exec::tape::jit`): the header's layout, kept with the fields.
pub(crate) const FRAME_THIS_OFFSET: usize = std::mem::offset_of!(Frame, this);
pub(crate) const FRAME_SCOPE_OFFSET: usize = std::mem::offset_of!(Frame, scope);
pub(crate) const FRAME_CALLED_OFFSET: usize = std::mem::offset_of!(Frame, called);

// ---- The header view (stage 3.4, `perf/REDESIGN-FRAMES.md`) ----
//
// Outside this module the frame's header fields are reached only through
// these, so that a later stage can move them into a block header on the
// VM stack.
impl Frame {
    /// The frame's variable store (see `perf/REDESIGN-FRAMES.md`, header
    /// view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub(crate) fn vars_store(&self) -> &Rc<RefCell<VarStore>> {
        &self.vars_store
    }

    /// The user function of a user frame, as the raw handle
    /// (`perf/REDESIGN-FRAMES.md`, stage 3.1).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub(crate) fn ufn_ptr(&self) -> Option<NonNull<UserFunction>> {
        self.ufn
    }

    /// `released_direct` (a frame flag; see `perf/REDESIGN-FRAMES.md`,
    /// header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub(crate) fn released_direct(&self) -> bool {
        self.released_direct
    }

    /// Sets `released_direct`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub(crate) fn set_released_direct(&mut self, v: bool) {
        self.released_direct = v;
    }

    /// The slots and the argument buffer at once (arguments are moved
    /// from the buffer into the compiled variables).
    #[inline(always)]
    #[allow(clippy::inline_always)] // two field accesses
    pub fn slots_args_mut(&mut self) -> (&mut FrameSlots, &mut Vec<Value>) {
        (&mut self.slots, &mut self.args)
    }

    /// The argument buffer (extra arguments; see `perf/REDESIGN-FRAMES.md`,
    /// header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn args(&self) -> &Vec<Value> {
        &self.args
    }

    /// The argument buffer, writable.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn args_mut(&mut self) -> &mut Vec<Value> {
        &mut self.args
    }

    /// The pending calls, the slots and the code at once (an argument is
    /// sent from a slot or a literal into the pending call). It does not
    /// set `call_info::HELD` as [`Frame::calls_mut`] does: it is the
    /// running user frame's, an op handler's (one per `SEND`), and a
    /// builtin's frame runs no op (`Frame::release_builtin` asserts its
    /// pending calls are empty in debug builds).
    #[inline(always)]
    #[allow(clippy::inline_always)] // three field accesses
    pub fn calls_slots_code_mut(
        &mut self,
    ) -> (&mut Vec<PendingCall>, &mut FrameSlots, &CodeHandle) {
        (&mut self.calls, &mut self.slots, &self.code)
    }

    /// The closure and the slots at once (a closure's bound variables are
    /// copied into the slots).
    #[inline(always)]
    #[allow(clippy::inline_always)] // two field accesses
    pub fn closure_slots_mut(&mut self) -> (&Option<Obj>, &mut FrameSlots) {
        (&self.closure, &mut self.slots)
    }

    /// `calls` (see `perf/REDESIGN-FRAMES.md`, header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn calls(&self) -> &Vec<PendingCall> {
        &self.calls
    }

    /// `calls`, writable.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn calls_mut(&mut self) -> &mut Vec<PendingCall> {
        self.set_info(call_info::HELD, true);
        &mut self.calls
    }

    /// `closure` (see `perf/REDESIGN-FRAMES.md`, header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn closure(&self) -> &Option<Obj> {
        &self.closure
    }

    /// `closure`, writable.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn closure_mut(&mut self) -> &mut Option<Obj> {
        self.set_info(call_info::HELD, true);
        &mut self.closure
    }

    /// `statics` (see `perf/REDESIGN-FRAMES.md`, header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn statics(&self) -> &Option<Rc<RefCell<Vec<Option<PhpRef>>>>> {
        &self.statics
    }

    /// `statics`, writable.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn statics_mut(&mut self) -> &mut Option<Rc<RefCell<Vec<Option<PhpRef>>>>> {
        self.set_info(call_info::HELD, true);
        &mut self.statics
    }

    /// `symtab_attached` (a frame flag; see `perf/REDESIGN-FRAMES.md`, header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn symtab_attached(&self) -> bool {
        self.has_info(call_info::HAS_SYMBOL_TABLE)
    }

    /// Sets `symtab_attached`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub fn set_symtab_attached(&mut self, v: bool) {
        self.set_info(call_info::HAS_SYMBOL_TABLE, v);
    }

    /// `is_ctor` (a frame flag; see `perf/REDESIGN-FRAMES.md`, header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn is_ctor(&self) -> bool {
        self.is_ctor
    }

    /// Sets `is_ctor`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub fn set_is_ctor(&mut self, v: bool) {
        self.is_ctor = v;
    }

    /// `caller_strict` (a frame flag; see `perf/REDESIGN-FRAMES.md`, header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn caller_strict(&self) -> bool {
        self.caller_strict
    }

    /// Sets `caller_strict`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub fn set_caller_strict(&mut self, v: bool) {
        self.caller_strict = v;
    }

    /// `called_from_internal` (a frame flag; see `perf/REDESIGN-FRAMES.md`, header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn called_from_internal(&self) -> bool {
        self.called_from_internal
    }

    /// Sets `called_from_internal`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub fn set_called_from_internal(&mut self, v: bool) {
        self.called_from_internal = v;
    }

    /// `observed` (a frame flag; see `perf/REDESIGN-FRAMES.md`, header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub(crate) fn observed(&self) -> bool {
        self.observed
    }

    /// Sets `observed`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub(crate) fn set_observed(&mut self, v: bool) {
        self.observed = v;
    }

    /// `observer_hidden` (a frame flag; see `perf/REDESIGN-FRAMES.md`, header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub(crate) fn observer_hidden(&self) -> bool {
        self.observer_hidden
    }

    /// Sets `observer_hidden`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub(crate) fn set_observer_hidden(&mut self, v: bool) {
        self.observer_hidden = v;
    }

    /// `direct` (a frame flag; see `perf/REDESIGN-FRAMES.md`, header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    #[allow(dead_code)] // the header view's read of the flag, for stage 3.4's block header
    pub(crate) fn direct(&self) -> bool {
        self.direct
    }

    /// Sets `direct`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub(crate) fn set_direct(&mut self, v: bool) {
        self.direct = v;
    }

    /// `plain` (a frame flag; see `perf/REDESIGN-FRAMES.md`, header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub(crate) fn plain(&self) -> bool {
        self.has_info(call_info::PLAIN)
    }

    /// Sets `plain`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub(crate) fn set_plain(&mut self, v: bool) {
        // (A call other than a planned one: its caller's tape is not
        // known, `call_info::CALLER_TAPED`.)
        let w = self.call_info.get() & !(call_info::PLAIN | call_info::CALLER_TAPED);
        self.call_info.set(if v { w | call_info::PLAIN } else { w });
    }

    /// Whether the frame's call was made from its caller's tape
    /// ([`call_info::CALLER_TAPED`]).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a load and a test
    #[must_use]
    pub(crate) fn caller_taped(&self) -> bool {
        self.has_info(call_info::CALLER_TAPED)
    }

    /// Whether the flags word has `bit` ([`call_info`]'s).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a load and a test
    fn has_info(&self, bit: u32) -> bool {
        self.call_info.get() & bit != 0
    }

    /// Sets or clears `bit` of the flags word ([`call_info`]'s): a
    /// read-modify-write, which a constant `on` folds to one `or` or
    /// `and`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a load, an `or`/`and` and a store
    fn set_info(&self, bit: u32, on: bool) {
        let w = self.call_info.get();
        self.call_info.set(if on { w | bit } else { w & !bit });
    }

    /// The foreach iterators.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access (see `perf/REDESIGN-FRAMES.md`, header view)
    pub fn iters(&self) -> &Vec<Option<ForeachIter>> {
        &self.iters
    }

    /// The foreach iterators, writable.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn iters_mut(&mut self) -> &mut Vec<Option<ForeachIter>> {
        &mut self.iters
    }

    /// The slots and the foreach iterators at once (the foreach steps
    /// write a variable while they hold the iterator).
    #[inline(always)]
    #[allow(clippy::inline_always)] // two field accesses
    pub fn slots_iters_mut(&mut self) -> (&mut FrameSlots, &mut Vec<Option<ForeachIter>>) {
        (&mut self.slots, &mut self.iters)
    }

    /// The finally states.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn fins(&self) -> &Vec<FinState> {
        &self.fins
    }

    /// The finally states, writable.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn fins_mut(&mut self) -> &mut Vec<FinState> {
        &mut self.fins
    }

    /// The function, the scopes, the slots and the code apart: for code that
    /// changes a slot while it tests a value against the scopes (a
    /// declared return type).
    #[inline(always)]
    #[allow(clippy::inline_always)] // field reads
    pub(crate) fn return_parts_mut(&mut self) -> ReturnParts<'_> {
        ReturnParts {
            func: self.func.as_ref(),
            ufn: self.ufn,
            scope: &self.scope,
            called: &self.called,
            slots: &mut self.slots,
            code: &self.code,
        }
    }

    /// The `ip` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn ip(&self) -> usize {
        self.ip
    }

    /// Sets the `ip` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub fn set_ip(&mut self, v: usize) {
        self.ip = v;
    }

    /// The `ret` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn ret(&self) -> RetTarget {
        self.ret
    }

    /// Sets the `ret` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub fn set_ret(&mut self, v: RetTarget) {
        self.ret = v;
        // Without the slot's address: a temporary is unplaced (the plain
        // return declines it), a discarded result is placed as it is.
        self.return_value = None;
        self.set_info(call_info::RET_UNPLACED, matches!(v, RetTarget::Tmp(_)));
    }

    /// Sets the `ret` field with the result slot's address
    /// (`EX(return_value) = EX_VAR(opline->result.var)` of `ZEND_DO_UCALL`,
    /// `i_init_func_execute_data`'s `return_value`): `addr` is the
    /// caller's temporary that `v` names ([`FrameSlots::tmp_addr`]),
    /// `None` for a discarded result; a temporary without its address is
    /// left unplaced, as [`Frame::set_ret`] leaves it.
    ///
    /// The address stays valid while this frame is live: see the
    /// `return_value` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every planned call
    pub(crate) fn set_return(&mut self, v: RetTarget, addr: Option<NonNull<Value>>) {
        debug_assert!(addr.is_none() || matches!(v, RetTarget::Tmp(_)));
        self.ret = v;
        self.return_value = addr;
        self.set_info(
            call_info::RET_UNPLACED,
            matches!(v, RetTarget::Tmp(_)) && addr.is_none(),
        );
    }

    /// The header of a planned call's frame, written at once as
    /// `i_init_func_execute_data` and `ZEND_DO_UCALL` write it: the
    /// result target `dst` (a caller's temporary, `None` for a discarded
    /// result) with its slot's address `addr` (`EX(return_value)`, see
    /// [`Frame::set_return`]), the caller's strictness, the passed
    /// argument count (`ZEND_CALL_NUM_ARGS`), the first op (`EX(opline)`),
    /// and the call's flags (`ZEND_CALL_INFO`: `PLAIN`, and
    /// `RET_UNPLACED` for a temporary without its address) in one write
    /// of the word. The frame is a readied one: the release left the
    /// other fields as the call wants them.
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every planned call
    pub(crate) fn init_planned(
        &mut self,
        dst: Option<u32>,
        addr: Option<NonNull<Value>>,
        strict: bool,
        argc: u32,
        ip: usize,
    ) {
        debug_assert!(addr.is_none() || dst.is_some());
        self.ret = dst.map_or(RetTarget::Discard, RetTarget::Tmp);
        self.return_value = addr;
        let unplaced = if dst.is_some() && addr.is_none() {
            call_info::RET_UNPLACED
        } else {
            0
        };
        // (`CALLER_TAPED`: only `run_tape`'s call instruction makes a
        // planned call, from the caller's tape.)
        self.call_info.set(
            (self.call_info.get() & !call_info::RET_UNPLACED)
                | call_info::PLAIN
                | call_info::CALLER_TAPED
                | unplaced,
        );
        self.caller_strict = strict;
        self.direct_argc = argc;
        self.ip = ip;
        self.direct = true;
    }

    /// The caller's result slot ([`Frame::set_return`]): meaningful only
    /// while `call_info::RET_UNPLACED` is clear.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub(crate) fn return_value(&self) -> Option<NonNull<Value>> {
        self.return_value
    }

    /// The released state of the return target: the result discarded.
    #[inline(always)]
    #[allow(clippy::inline_always)] // two stores and a mask
    fn reset_ret(&mut self) {
        self.ret = RetTarget::Discard;
        self.return_value = None;
        self.set_info(call_info::RET_UNPLACED, false);
    }

    /// The `kind` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn kind(&self) -> FrameKind {
        self.kind
    }

    /// Sets the `kind` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub fn set_kind(&mut self, v: FrameKind) {
        self.kind = v;
    }

    /// The `builtin_name` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn builtin_name(&self) -> Option<&ZStr> {
        self.builtin_name.as_ref()
    }

    /// The `builtin_name` field itself.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn builtin_name_ref(&self) -> &Option<ZStr> {
        &self.builtin_name
    }

    /// The `builtin_name` field, to change.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    pub fn builtin_name_mut(&mut self) -> &mut Option<ZStr> {
        &mut self.builtin_name
    }

    /// The `magic_name` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn magic_name(&self) -> Option<&ZStr> {
        self.magic_name.as_ref()
    }

    /// The `magic_name` field itself.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn magic_name_ref(&self) -> &Option<ZStr> {
        &self.magic_name
    }

    /// The `magic_name` field, to change.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    pub fn magic_name_mut(&mut self) -> &mut Option<ZStr> {
        self.set_info(call_info::HELD, true);
        &mut self.magic_name
    }

    /// Sets the `direct_argc` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field write
    pub(crate) fn set_direct_argc(&mut self, v: u32) {
        self.direct_argc = v;
    }

    /// The `this` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn this(&self) -> Option<&Obj> {
        self.this.as_ref()
    }

    /// The `this` field itself.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn this_ref(&self) -> &Option<Obj> {
        &self.this
    }

    /// The `this` field, to change.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    pub fn this_mut(&mut self) -> &mut Option<Obj> {
        // (`$this` keeps borrowed scopes alive: once it may change, they
        // are counted. A borrowed `$this` is counted too: the handle
        // handed out may be taken or replaced.)
        self.own_scopes();
        self.own_this();
        self.set_info(call_info::HELD, true);
        &mut self.this
    }

    /// Makes a borrowed `$this` ([`call_info::THIS_BORROWED`]) counted.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a flag test on every mutable access
    fn own_this(&mut self) {
        if self.has_info(call_info::THIS_BORROWED) {
            self.own_this_slow();
        }
    }

    #[cold]
    #[inline(never)]
    fn own_this_slow(&mut self) {
        self.set_info(call_info::THIS_BORROWED, false);
        if let Some(o) = &self.this {
            // The count the borrowed handle lacked, added: the field now
            // owns its handle (the caller still holds the object, so it
            // is alive).
            std::mem::forget(o.clone());
        }
    }

    /// Lets go of a borrowed `$this` ([`call_info::THIS_BORROWED`], set):
    /// forgotten, never counted, and not read (the frame's drop may run
    /// after the caller's).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a store and a mask
    fn forget_borrowed_this(&mut self) {
        debug_assert!(self.has_info(call_info::THIS_BORROWED));
        self.set_info(call_info::THIS_BORROWED, false);
        std::mem::forget(self.this.take());
    }

    /// Empties `$this` at a return ([`release_obj_field`]): a borrowed one
    /// is forgotten, a counted one released.
    #[inline(always)]
    #[allow(clippy::inline_always)] // in each return's release
    fn release_this(&mut self) {
        if self.has_info(call_info::THIS_BORROWED) {
            self.forget_borrowed_this();
        } else {
            release_obj_field(&mut self.this);
        }
    }

    /// Empties `$this` ([`clear_opt`]): a borrowed one is forgotten, a
    /// counted one released.
    #[inline(always)]
    #[allow(clippy::inline_always)] // in each full release
    fn clear_this(&mut self) {
        if self.has_info(call_info::THIS_BORROWED) {
            self.forget_borrowed_this();
        } else {
            clear_opt(&mut self.this);
        }
    }

    /// Sets the `$this` of a readied frame holding none to the calling
    /// frame's own `$this`, uncounted ([`call_info::THIS_BORROWED`]):
    /// php-src's `ZEND_INIT_METHOD_CALL` with an `UNUSED` object operand
    /// (`$this->m()`), which adds no reference and leaves
    /// `ZEND_CALL_RELEASE_THIS` unset.
    ///
    /// # Safety
    /// `this` is the `$this` of the frame that calls this one, which holds
    /// it, unchanged, until this frame has returned (a frame's `$this`
    /// changes only through [`Frame::this_mut`], which nothing calls on a
    /// caller while its callee runs), and this frame is entered right
    /// after as that frame's callee.
    #[inline(always)]
    #[allow(clippy::inline_always)] // once per planned `$this->m()` call
    pub(crate) unsafe fn set_borrowed_this(&mut self, this: &Obj) {
        debug_assert!(self.this.is_none() && !self.has_info(call_info::THIS_BORROWED));
        // SAFETY: a bitwise copy of the caller's handle, never dropped as a
        // counted one (`THIS_BORROWED` is set with it: the releases and the
        // frame's drop forget it, `own_this` counts it before it is handed
        // out); the caller's handle keeps the object alive meanwhile (the
        // contract above).
        self.this = Some(unsafe { std::ptr::read(this) });
        self.call_info
            .set(self.call_info.get() | call_info::THIS_BORROWED | call_info::HELD);
    }

    /// The `scope` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn scope(&self) -> Option<&Rc<Class>> {
        self.scope.as_ref()
    }

    /// The `scope` field itself.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn scope_ref(&self) -> &Option<Rc<Class>> {
        &self.scope
    }

    /// The `scope` field, to change.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    pub fn scope_mut(&mut self) -> &mut Option<Rc<Class>> {
        self.own_scopes();
        self.set_info(call_info::HELD, true);
        &mut self.scope
    }

    /// The `called` field.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn called(&self) -> Option<&Rc<Class>> {
        self.called.as_ref()
    }

    /// The `called` field itself.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn called_ref(&self) -> &Option<Rc<Class>> {
        &self.called
    }

    /// The `called` field, to change.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    pub fn called_mut(&mut self) -> &mut Option<Rc<Class>> {
        self.own_scopes();
        self.set_info(call_info::HELD, true);
        &mut self.called
    }

    /// Makes borrowed `scope` and `called` counted ([`Frame::scopes_borrowed`]).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a flag test on every mutable access
    fn own_scopes(&mut self) {
        if self.scopes_borrowed {
            self.own_scopes_slow();
        }
    }

    #[cold]
    #[inline(never)]
    fn own_scopes_slow(&mut self) {
        self.scopes_borrowed = false;
        for c in [&self.scope, &self.called].into_iter().flatten() {
            // SAFETY: a borrowed handle points at a live class (see
            // `scopes_borrowed`); the count it lacked is added.
            unsafe { Rc::increment_strong_count(Rc::as_ptr(c)) };
        }
    }

    /// Empties `scope` and `called`: borrowed ones are forgotten, counted
    /// ones released.
    #[inline(always)]
    #[allow(clippy::inline_always)] // in each release path
    fn clear_scopes(&mut self) {
        if std::mem::replace(&mut self.scopes_borrowed, false) {
            std::mem::forget(self.scope.take());
            std::mem::forget(self.called.take());
        } else {
            clear_opt(&mut self.scope);
            clear_opt(&mut self.called);
        }
    }

    /// Sets `scope` and `called` of a frame holding neither, uncounted
    /// (php-src's plain pointers), for a call whose classes outlive it: a
    /// method call whose `$this` (already in the frame, or set right after
    /// with no access in between) is an object of `called`, and whose
    /// method's scope `scope` is `called` or an ancestor, alive as long as
    /// `$this` is; or a static call (`ZEND_INIT_STATIC_METHOD_CALL`) of
    /// declared classes, which the class table holds to the request's end
    /// (`Vm::request_reset`, after every frame of the request has
    /// returned; `Vm::preload_link`'s failure path lets go only of a class
    /// it registered itself, with no frame of its methods live).
    ///
    /// # Safety
    /// `scope` and `called` point at live classes that stay alive while
    /// the frame is live, as above.
    #[inline(always)]
    #[allow(clippy::inline_always)] // once per planned method call
    pub(crate) unsafe fn set_borrowed_scopes(&mut self, scope: *const Class, called: *const Class) {
        debug_assert!(self.scope.is_none() && self.called.is_none() && !self.scopes_borrowed);
        // SAFETY: the caller's contract; these handles are never released
        // as counted ones (`clear_scopes`, the frame's drop).
        unsafe {
            self.scope = Some(Rc::from_raw(scope));
            self.called = Some(Rc::from_raw(called));
        }
        self.scopes_borrowed = true;
        self.set_info(call_info::HELD, true);
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        if self.has_info(call_info::THIS_BORROWED) {
            // Borrowed: forgotten, never counted, and not read (the caller,
            // dropped first when a stack is dropped whole, may have
            // released the object already).
            std::mem::forget(self.this.take());
        }
        if self.scopes_borrowed {
            std::mem::forget(self.scope.take());
            std::mem::forget(self.called.take());
        }
        if self.code_borrowed {
            // Borrowed: not released (the function owns the counted
            // handle, and `func`, dropped after this, still holds it).
            note_borrow(&self.code, false);
        } else {
            // SAFETY: an owned `code` is dropped once, here; the field is
            // not used again.
            unsafe { ManuallyDrop::drop(&mut self.code.0) };
        }
        if self.func_borrowed {
            // Borrowed: forgotten, never counted, and not read (the
            // function may be gone already: a frame dropped after the
            // request's tables, `borrows_func`).
            std::mem::forget(self.func.take());
        }
    }
}

impl Frame {
    /// Makes `code` the frame's code, owned (counted).
    #[inline]
    pub fn set_code(&mut self, code: Rc<Code>) {
        let old = std::mem::replace(&mut self.code, CodeHandle::new(code));
        if std::mem::replace(&mut self.code_borrowed, false) {
            // Borrowed: forgotten, never counted.
            note_borrow(&old, false);
        } else {
            drop(ManuallyDrop::into_inner(old.0));
        }
    }

    /// Makes `uf` the frame's function and its code the frame's code,
    /// borrowed: no reference count changes for the code, nor for the
    /// function when [`borrows_func`] accepts it (the readying of a
    /// released frame for another function: `EX(func) = fbc`, two pointers
    /// stored, the previous function's handle forgotten when it was
    /// borrowed too).
    #[inline(always)]
    #[allow(clippy::inline_always)] // once per changed callee
    pub(crate) fn borrow_user_code(&mut self, uf: &Rc<UserFunction>) {
        // The common exchange (a declared function's frame readied for
        // another declared function): both old handles borrowed, the new
        // ones borrowed too. Nothing of the old is read or released, and
        // the flags stay set: three pointer stores, as `EX(func) = fbc`.
        // The general exchange below tested each old handle in turn and
        // stored each flag back.
        if self.code_borrowed && self.func_borrowed && borrows_func(uf) {
            // SAFETY: as the general exchange's two copies below: the
            // code's stands for the handle `uf` owns, the function's for
            // the one its table holds (`borrows_func`); neither is ever
            // dropped as a counted handle (`code_borrowed` and
            // `func_borrowed` stay set with them).
            let (code, func) = unsafe { (std::ptr::read(&raw const uf.code), std::ptr::read(uf)) };
            note_borrow(&code, true);
            let old = std::mem::replace(&mut self.code, CodeHandle::new(code));
            // Borrowed: forgotten, never counted (`CodeHandle` has no drop).
            note_borrow(&old, false);
            self.ufn = Some(NonNull::from(&**uf));
            // The previous function's handle was never counted.
            std::mem::forget(self.func.replace(Func::User(func)));
            return;
        }
        // SAFETY: a bitwise copy of the function's own code handle that is
        // never dropped (`CodeHandle` is `ManuallyDrop`, and
        // `code_borrowed` keeps the frame's drop and `set_code` from
        // releasing it): it stands for the handle the function owns. The
        // invariant of a borrowed code (`CodeHandle`): the function, which
        // owns the counted handle, outlives the borrow. `func` holds the
        // function from right below on (counted, or borrowed from the
        // table that holds it to the request's end: `borrows_func`), and
        // `set_func`/`take_func`/`release_func` make the code owned before
        // `func` lets the function go.
        let borrowed = unsafe { std::ptr::read(&raw const uf.code) };
        note_borrow(&borrowed, true);
        let old = std::mem::replace(&mut self.code, CodeHandle::new(borrowed));
        if std::mem::replace(&mut self.code_borrowed, true) {
            note_borrow(&old, false);
        } else {
            drop(ManuallyDrop::into_inner(old.0));
        }
        let lends = borrows_func(uf);
        let new = if lends {
            // SAFETY: a bitwise copy of the caller's handle of `uf`, never
            // dropped as a counted one (`func_borrowed` is set with it:
            // `release_func` and the frame's drop forget it, `own_func`
            // counts it before it is handed out). It stands for the handle
            // the function table or the class's method table holds:
            // `borrows_func` accepted `uf`, a declared function or method
            // that the table keeps from its declaration to the request's
            // end, past every use of this frame (see there).
            Func::User(unsafe { std::ptr::read(uf) })
        } else {
            Func::User(Rc::clone(uf))
        };
        self.ufn = Some(NonNull::from(&**uf));
        let old = self.func.replace(new);
        if std::mem::replace(&mut self.func_borrowed, lends) {
            // The previous function's handle was never counted.
            std::mem::forget(old);
        } else if let Some(old) = old {
            drop(old);
        }
    }

    /// Before `func` is handed out or let go otherwise: a borrowed `func`
    /// becomes counted, so that the handle given out (`set_func`,
    /// `take_func`) is a handle of its own.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a test
    fn own_func(&mut self) {
        if self.func_borrowed {
            self.own_func_slow();
        }
    }

    #[cold]
    #[inline(never)]
    fn own_func_slow(&mut self) {
        self.func_borrowed = false;
        if let Some(Func::User(u)) = &self.func {
            // SAFETY: the borrowed handle is a bitwise copy of the table's
            // live handle (`borrows_func`: the function lives while the
            // frame can run or be looked at); counting it once makes it a
            // handle of its own, which `func` then drops as any other.
            unsafe { Rc::increment_strong_count(Rc::as_ptr(u)) };
        }
    }

    /// Both function handles counted ([`Frame::own_func`],
    /// [`Frame::own_code`]), a borrowed `$this` ([`Frame::own_this`]) and
    /// borrowed scopes ([`Frame::own_scopes`]): for a frame that leaves
    /// the call stack and may outlive the request's tables or its caller's
    /// hold of the object (a suspended fiber's, [`FrameStack::split_off`]).
    #[inline]
    pub(crate) fn own_handles(&mut self) {
        self.own_func();
        self.own_code();
        self.own_this();
        self.own_scopes();
    }

    /// Lets go of the function (`func` empty after): a counted handle is
    /// dropped, a borrowed one forgotten (it was never counted), the code
    /// made owned first when it is borrowed from it. What `take_func`
    /// followed by a drop does, without counting a borrowed handle to
    /// drop it at once.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a few tests
    pub(crate) fn release_func(&mut self) {
        self.own_code();
        self.ufn = None;
        let old = self.func.take();
        if std::mem::replace(&mut self.func_borrowed, false) {
            std::mem::forget(old);
        } else if let Some(old) = old {
            drop(old);
        }
    }

    /// Before `func` changes otherwise: a borrowed `code` becomes owned
    /// (counted), so that it does not outlive the function it was
    /// borrowed from.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a test
    fn own_code(&mut self) {
        if self.code_borrowed {
            self.own_code_slow();
        }
    }

    #[cold]
    #[inline(never)]
    fn own_code_slow(&mut self) {
        let owned = Rc::clone(&self.code);
        note_borrow(&owned, false);
        // (The borrowed handle is forgotten: it was never counted.)
        self.code = CodeHandle::new(owned);
        self.code_borrowed = false;
    }
    /// The rare state, created empty when the frame has none yet.
    #[inline]
    pub fn cold_mut(&mut self) -> &mut FrameCold {
        self.set_info(call_info::COLD, true);
        self.cold.get_or_insert_with(Box::default)
    }

    /// The variable store (the attached symbol table, or the frame's
    /// own). Marks it as looked at: what the caller does with the handle
    /// is not followed.
    #[inline]
    pub fn vars(&self) -> &Rc<RefCell<VarStore>> {
        self.set_info(call_info::VARS_USED, true);
        &self.vars_store
    }

    /// Replaces the variable store, returning the old one.
    #[inline]
    pub fn set_vars(&mut self, vars: Rc<RefCell<VarStore>>) -> Rc<RefCell<VarStore>> {
        self.set_info(call_info::VARS_USED, true);
        std::mem::replace(&mut self.vars_store, vars)
    }

    /// Whether the frame carries the rare state ([`FrameCold`]).
    #[inline]
    #[must_use]
    pub fn has_cold(&self) -> bool {
        self.has_info(call_info::COLD)
    }

    /// The rare state, when the frame has it.
    #[inline]
    fn cold_opt(&self) -> Option<&FrameCold> {
        if self.has_info(call_info::COLD) {
            self.cold.as_deref()
        } else {
            None
        }
    }

    /// The rare state to change, when the frame has it.
    #[inline]
    pub(crate) fn cold_opt_mut(&mut self) -> Option<&mut FrameCold> {
        if self.has_info(call_info::COLD) {
            self.cold.as_deref_mut()
        } else {
            None
        }
    }

    /// Extra named arguments of the call (`extra_named_params`).
    #[inline]
    #[must_use]
    pub fn named(&self) -> &[(ZStr, Value)] {
        match self.cold_opt() {
            Some(c) => &c.named,
            None => &[],
        }
    }

    /// The generator this frame belongs to.
    #[inline]
    #[must_use]
    pub fn generator(&self) -> Option<&Obj> {
        self.cold_opt()?.generator.as_ref()
    }

    /// The exception being matched by `Catch` ops.
    #[inline]
    #[must_use]
    pub fn pending_exc(&self) -> Option<&Obj> {
        self.cold_opt()?.pending_exc.as_ref()
    }

    /// The `error_reporting` masks saved by the `@` operators open in this
    /// frame, oldest first.
    #[inline]
    #[must_use]
    pub fn silence_saved(&self) -> &[i64] {
        match self.cold_opt() {
            Some(c) => &c.silence_saved,
            None => &[],
        }
    }

    /// Marks the rare state unused when it holds nothing; whether the
    /// frame has none now.
    #[cold]
    #[inline(never)]
    fn drop_empty_cold(&mut self) -> bool {
        if self.cold.as_ref().is_none_or(|c| c.is_empty()) {
            self.set_info(call_info::COLD, false);
        }
        !self.has_info(call_info::COLD)
    }

    /// Empties what is left of the rare state (in the order the fields
    /// were released as the frame's own: named arguments, generator,
    /// caught exception, `@` masks) and marks it unused; the box stays
    /// for the slot's next call, without oversized buffers.
    #[cold]
    #[inline(never)]
    fn reset_cold(&mut self) {
        if let Some(c) = &mut self.cold {
            clear_frame_buffer(&mut c.named);
            c.generator = None;
            c.pending_exc = None;
            clear_frame_buffer(&mut c.silence_saved);
            clear_frame_buffer(&mut c.symtab_slots);
            c.symtab_slots_of = std::ptr::null();
        }
        self.set_info(call_info::COLD, false);
    }

    /// The extra named arguments of [`Frame::clear_for_reuse`].
    #[cold]
    #[inline(never)]
    fn clear_cold_named(&mut self) {
        if let Some(c) = &mut self.cold {
            clear_frame_buffer(&mut c.named);
        }
    }

    /// Creates a pre-allocated empty frame for the pool.
    pub fn new_pooled(empty_code: Rc<Code>) -> Self {
        Frame {
            slots: FrameSlots::from_vecs(Vec::with_capacity(16), Vec::with_capacity(8)),
            iters: Vec::with_capacity(4),
            fins: Vec::with_capacity(2),
            calls: Vec::with_capacity(4),
            call_info: std::cell::Cell::new(call_info::VARS_USED),
            vars_store: Rc::new(RefCell::new(VarStore {
                slots: Vec::with_capacity(8),
                names: VarNames::default(),
                index: None,
            })),
            args: Vec::with_capacity(8),
            this: None,
            closure: None,
            statics: None,
            func: None,
            func_borrowed: false,
            ufn: None,
            code: CodeHandle::new(empty_code),
            code_borrowed: false,
            scopes_borrowed: false,
            ip: 0,
            scope: None,
            called: None,
            ret: RetTarget::Discard,
            kind: FrameKind::Function,
            is_ctor: false,
            // Allocated with the frame, as its buffers were: the first
            // `@` or named argument in the slot allocates nothing.
            cold: Some(Box::new(FrameCold {
                named: Vec::with_capacity(4),
                silence_saved: Vec::with_capacity(2),
                ..FrameCold::default()
            })),
            builtin_name: None,
            magic_name: None,
            caller_strict: false,
            called_from_internal: false,
            observed: false,
            observer_hidden: false,
            direct: false,
            direct_argc: 0,
            released_direct: false,
            return_value: None,
        }
    }

    /// Releases everything the frame holds, in the order a dropped `Frame`
    /// releases it (see the type's documentation: php-src's
    /// `zend_leave_helper` order), and leaves it ready for the pool:
    /// ordinary buffers keep their capacity, oversized ones are released,
    /// and a variable store shared with another frame is left to that
    /// frame and replaced.
    pub fn clear_for_pool(&mut self, empty_code: &Rc<Code>) {
        self.slots.clear_tmps_buffer();
        clear_frame_buffer(&mut self.iters);
        clear_frame_buffer(&mut self.fins);
        clear_frame_buffer(&mut self.calls);
        self.slots.clear_cvs_buffer();
        self.set_info(call_info::HAS_SYMBOL_TABLE, false);
        if let Some(rc_mut) = Rc::get_mut(&mut self.vars_store) {
            let vs = rc_mut.get_mut();
            clear_frame_buffer(&mut vs.slots);
            vs.names.clear();
            vs.index = None;
        } else {
            drop(self.set_vars(Rc::new(RefCell::new(VarStore::default()))));
        }
        self.clear_cold_named();
        clear_frame_buffer(&mut self.args);
        self.clear_this();
        self.closure = None;
        if let Some(c) = &mut self.cold {
            c.generator = None;
            c.pending_exc = None;
        }
        self.statics = None;
        self.release_func();
        self.set_code(empty_code.clone());
        self.ip = 0;
        self.clear_scopes();
        self.reset_ret();
        self.is_ctor = false;
        self.cold = None;
        // (Every field `HELD` stands for, and a kept builtin's handles,
        // are released above.)
        self.set_info(
            call_info::COLD | call_info::HELD | call_info::BUILTIN_KEPT,
            false,
        );
        self.builtin_name = None;
        self.magic_name = None;
        self.caller_strict = false;
        self.called_from_internal = false;
        self.observed = false;
        self.observer_hidden = false;
        self.direct = false;
        self.direct_argc = 0;
        self.released_direct = false;
    }

    /// Clears a frame for pool reuse while retaining its compiled code and buffer sizes.
    ///
    /// Every PHP object, closure, generator, value in CVs and temporaries is dropped
    /// so no observable state or handles survive, but the allocated vectors (`tmps`, `cvs`,
    /// `iters`, `fins`) retain their capacity and element counts so that calling the same
    /// function requires zero reallocation.
    ///
    /// The values are released in the same order as before; only fields
    /// that hold something are written ([`clear_opt`], [`release_slot`]),
    /// which keeps the `drop_in_place` calls of empty fields off the
    /// return path.
    ///
    /// The variable store is reached once (one `Rc::get_mut`): what its
    /// shared names are is noted here for `clear_rest_for_reuse`, which
    /// only goes back to the store when they must change. Nothing reads or
    /// writes the store in between: the handles released there queue
    /// their destructors (no user code runs), and the frame's code is
    /// replaced only after its names are dealt with.
    #[inline]
    pub fn clear_for_reuse(&mut self, empty_code: &Rc<Code>) {
        self.clear_slots_for_reuse();
        let shared = if let Some(rc_mut) = Rc::get_mut(&mut self.vars_store) {
            let vs = rc_mut.get_mut();
            clear_frame_buffer(&mut vs.slots);
            // The shared names are dropped in `clear_rest_for_reuse`, with
            // the function handles (`keeps_function`): they are the code's.
            clear_frame_buffer(&mut vs.names.owned);
            clear_opt(&mut vs.index);
            match &vs.names.shared {
                None => SharedNames::None,
                Some(c) if Rc::ptr_eq(c, &self.code) => SharedNames::Code,
                Some(_) => SharedNames::Other,
            }
        } else {
            drop(self.set_vars(Rc::new(RefCell::new(VarStore::default()))));
            SharedNames::None
        };
        self.clear_rest_for_reuse(empty_code, shared);
    }

    /// [`Frame::clear_for_reuse`] of a frame a prepared call readied and
    /// never entered (`exec::tape::calls::materialize`, the call turned
    /// back into a pending one, which took the arguments sent into its
    /// compiled variables and the `$this`, scopes and closure readied
    /// with it): such a frame holds nothing, and when it still holds the
    /// function as a released frame keeps it (`keeps_function`), it is in
    /// exactly the state [`Frame::release_returning`] leaves, so it is marked
    /// so ([`Frame::released_direct`]) and the next call of that function
    /// in this slot readies nothing. The fields readying and sending could
    /// have set are tested; anything else (a frame that was entered, a
    /// function not kept) takes the full release. The full release of
    /// such an empty frame walked every slot and field again (~100
    /// instructions for each call whose argument started another call:
    /// `f(g($x))`).
    #[inline]
    pub(crate) fn release_unentered(&mut self, empty_code: &Rc<Code>) {
        if self.kind == FrameKind::Function
            && !self.direct
            && self.ip == 0
            && !self.has_info(call_info::HAS_SYMBOL_TABLE)
            && self.this.is_none()
            && self.closure.is_none()
            && self.scope.is_none()
            && self.called.is_none()
            && self.args.is_empty()
            && self.named().is_empty()
            && self.calls.is_empty()
            && self.silence_saved().is_empty()
            && matches!(self.ret, RetTarget::Discard)
            && !self.is_ctor
            && self.keeps_function()
        {
            debug_assert!(self.slots_released());
            debug_assert!(self.ufunc().is_some_and(|uf| self.is_released_for(uf)));
            self.released_direct = true;
            return;
        }
        self.clear_for_reuse(empty_code);
    }

    /// [`Frame::clear_for_reuse`] of a builtin frame (the one
    /// [`FrameStack::push_builtin`] readied), whose variable store is
    /// either its own (kept from a pooled user frame, and emptied here) or
    /// the shared `empty_vars`, which is kept as it is: a frame left
    /// sharing it gets its own store from the next user call made in it
    /// ([`Frame::reinit_same_call`], [`Frame::reinit_for_call`]).
    #[inline]
    pub(crate) fn clear_builtin_for_reuse(
        &mut self,
        empty_code: &Rc<Code>,
        empty_vars: &Rc<RefCell<VarStore>>,
    ) {
        // Empty unless the handler used them: nothing to loop over.
        self.clear_slots_for_reuse();
        if let Some(rc_mut) = Rc::get_mut(&mut self.vars_store) {
            let vs = rc_mut.get_mut();
            clear_frame_buffer(&mut vs.slots);
            vs.names.clear();
            clear_opt(&mut vs.index);
        } else if !Rc::ptr_eq(&self.vars_store, empty_vars) {
            drop(self.set_vars(empty_vars.clone()));
        }
        self.clear_rest_for_reuse(empty_code, SharedNames::Unknown);
    }

    /// Readies a pooled frame (released by [`Frame::clear_for_reuse`] or
    /// [`Frame::clear_builtin_for_reuse`]) for a builtin call: the empty op
    /// array and no compiled variables, temporaries, iterators or finally
    /// slots (their buffers keep their capacity; the released slots own
    /// nothing). The variable store is kept: it is empty, either the
    /// frame's own or the shared `empty_vars`.
    ///
    /// Always inline: with the tape's builtin call as a second caller it
    /// came out of line, which cost every generic builtin call ~13
    /// instructions.
    #[inline(always)]
    #[allow(clippy::inline_always)]
    pub(crate) fn reinit_for_builtin(&mut self, empty_code: &Rc<Code>) {
        debug_assert!(self.slots_released());
        self.released_direct = false;
        self.kind = FrameKind::Builtin;
        debug_assert!(self.slots_released());
        // The slots of the user function called in this frame before are
        // released (they own nothing) and are cut as
        // [`Frame::reinit_for_call`] cuts them: `clear` ran the drop glue
        // of every temporary, out of line (490,000 times a request of a
        // framework application, where builtin and user calls alternate
        // at every depth).
        self.slots.cut_tmps();
        cut_released(&mut self.iters);
        cut_released(&mut self.fins);
        self.slots.cut_cvs();
        // Kept by `keeps_function` for a user function (`ufunc` is
        // derived from it).
        if self.func.is_some() {
            self.release_func();
        }
        if !Rc::ptr_eq(&self.code, empty_code) {
            self.set_code(empty_code.clone());
        }
    }

    /// `zend_vm_stack_push_call_frame` + `zend_vm_init_call_frame` of an
    /// internal function's call in this pooled frame: the function `b`
    /// and, when `named`, its name (backtraces, error prefixes) stored,
    /// every other field as a release left it. `$this` and the scopes a
    /// method's call readied on the frame before (`prepare_method`) are
    /// kept, and so is `call_info::HELD`, which they set.
    ///
    /// A frame [`Frame::release_builtin`] released (`call_info::BUILTIN_KEPT`)
    /// is in the builtin shape already and still holds its last function
    /// and name: a call of the same builtin stores nothing but the flags
    /// word (one pointer compare, as the user call's `is_released_for`
    /// test), another builtin exchanges the handle and the name. Any other
    /// released frame (a user call's, a full release's) is cut to the
    /// builtin shape first ([`Frame::ready_builtin_cold`]).
    ///
    /// ref: `Zend/zend_execute.h` (`zend_vm_stack_push_call_frame_ex`,
    /// `zend_vm_init_call_frame`)
    #[inline(always)]
    #[allow(clippy::inline_always)] // once per pooled builtin call
    pub(crate) fn ready_builtin(
        &mut self,
        empty_code: &Rc<Code>,
        empty_vars: &Rc<RefCell<VarStore>>,
        b: &Rc<crate::func::Builtin>,
        named: bool,
    ) {
        let info = self.call_info.get();
        if php_runtime::hint::unexpected(info & call_info::BUILTIN_KEPT == 0) {
            self.ready_builtin_cold(empty_code, empty_vars, b, named);
            return;
        }
        debug_assert_eq!(self.kind, FrameKind::Builtin);
        debug_assert!(Rc::ptr_eq(&self.code, empty_code) && !self.code_borrowed);
        debug_assert!(self.ufn.is_none() && !self.released_direct && !self.observer_hidden);
        debug_assert!(self.slots.tmps().is_empty() && self.slots.cvs().is_empty());
        debug_assert_eq!(info & call_info::VARS_USED, 0);
        // `call->func = func`: the kept handle when it is `b`'s.
        let same = matches!(&self.func, Some(Func::Builtin(kept)) if Rc::ptr_eq(kept, b));
        if !same {
            self.exchange_kept_builtin(b);
        }
        // The name: kept with the function (`b`'s when `same`).
        if named != self.builtin_name.is_some() {
            if named {
                self.builtin_name = Some(b.name.clone());
            } else {
                release_name_field(&mut self.builtin_name);
            }
        }
        // Live: no longer a released frame.
        self.call_info.set(info & !call_info::BUILTIN_KEPT);
    }

    /// [`Frame::ready_builtin`]'s exchange of a kept builtin for `b`: the
    /// handle and the name both replaced (the code is owned and `ufn` is
    /// `None` in a kept frame, so `func` is written directly).
    #[inline]
    fn exchange_kept_builtin(&mut self, b: &Rc<crate::func::Builtin>) {
        match self.func.replace(Func::Builtin(Rc::clone(b))) {
            Some(Func::Builtin(old)) => drop(old),
            None => {}
            other => {
                // Not a kept frame's (a user function): made consistent as
                // `set_func` would, the code owned before the function it
                // may borrow from is let go.
                std::hint::cold_path();
                self.own_code();
                self.ufn = None;
                if std::mem::replace(&mut self.func_borrowed, false) {
                    // Never counted (`borrow_user_code`).
                    std::mem::forget(other);
                } else {
                    drop(other);
                }
            }
        }
        release_name_field(&mut self.builtin_name);
    }

    /// [`Frame::ready_builtin`] of a frame that is not a kept builtin
    /// frame: the builtin shape ([`Frame::reinit_for_builtin`]), the
    /// variable store's state settled ([`Frame::ready_builtin_store`]), a
    /// user frame's `observer_hidden` cleared, then the function and its
    /// name stored. Its own function: inline, this transition (builtin and
    /// user calls alternating at a depth, as in every framework
    /// application) would grow every builtin call site.
    #[inline(never)]
    fn ready_builtin_cold(
        &mut self,
        empty_code: &Rc<Code>,
        empty_vars: &Rc<RefCell<VarStore>>,
        b: &Rc<crate::func::Builtin>,
        named: bool,
    ) {
        self.ready_builtin_bare(empty_code, empty_vars);
        if let Some(old) = self.set_func(Some(Func::Builtin(Rc::clone(b)))) {
            drop(old);
        }
        let name = named.then(|| b.name.clone());
        if let Some(old) = std::mem::replace(&mut self.builtin_name, name) {
            drop(old);
        }
    }

    /// The readying of [`FrameStack::push_builtin`]: the builtin shape,
    /// without a function or name (the generic call stores them, with
    /// `$this`, the scopes and the rest it has). A kept builtin frame
    /// gives its function and name up ([`Frame::forget_kept_builtin`]);
    /// any other is cut to the shape ([`Frame::reinit_for_builtin`]). The
    /// variable store's state is settled as [`Frame::ready_builtin`]'s.
    #[inline]
    pub(crate) fn ready_builtin_bare(
        &mut self,
        empty_code: &Rc<Code>,
        empty_vars: &Rc<RefCell<VarStore>>,
    ) {
        if self.has_info(call_info::BUILTIN_KEPT) {
            self.forget_kept_builtin();
            return;
        }
        self.reinit_for_builtin(empty_code);
        if self.has_info(call_info::VARS_USED) {
            self.ready_builtin_store(empty_vars);
        }
        // A user call's `HELD` (its `$this`, scopes, pending calls), which
        // the user returns leave set to keep their one flags store: cleared
        // when the fields are empty, so that the builtin's release tests
        // the word alone. A method's `$this` and scopes readied for this
        // call already (`prepare_method`) keep it set.
        if self.has_info(call_info::HELD)
            && self.this.is_none()
            && self.closure.is_none()
            && self.scope.is_none()
            && self.called.is_none()
            && self.statics.is_none()
            && self.magic_name.is_none()
            && self.calls.is_empty()
        {
            self.set_info(call_info::HELD, false);
        }
        if self.observer_hidden {
            self.observer_hidden = false;
        }
        // A stale name left by a path that released the function only.
        if self.builtin_name.is_some() {
            release_name_field(&mut self.builtin_name);
        }
    }

    /// Lets go of the function and name a kept builtin frame holds
    /// (`call_info::BUILTIN_KEPT`) and clears the mark: before the frame
    /// is readied for anything but a call of a builtin by
    /// [`Frame::ready_builtin`] (a user call: [`Frame::reinit_same_call`];
    /// the generic builtin call, which stores its own), and when the pool
    /// is cut back ([`Frame::shrink_builtin`]).
    #[cold]
    #[inline(never)]
    fn forget_kept_builtin(&mut self) {
        self.set_info(call_info::BUILTIN_KEPT, false);
        if self.func.is_some() {
            self.release_func();
        }
        release_name_field(&mut self.builtin_name);
    }

    /// The variable store of a frame being readied for a builtin whose
    /// `call_info::VARS_USED` is set: cleared when the store is one a
    /// builtin's release leaves as it is, so that the release need not
    /// look at it ([`Frame::release_builtin`]'s one test). That is the
    /// VM's shared empty store (never written through a builtin's frame;
    /// a user call readied in the frame later gets a store of its own:
    /// [`Frame::reinit_same_call`] finds it shared), or the frame's own
    /// once it holds no value, own names or index, its slots (all
    /// undefined) cut and the shared names forgotten, as
    /// [`Frame::direct_releasable`] leaves a store whose bit it clears.
    /// Any other store keeps the bit: the release then tests it as before
    /// ([`Frame::holds_empty_store`]) and, holding something, takes the
    /// full release.
    #[cold]
    #[inline(never)]
    fn ready_builtin_store(&mut self, empty_vars: &Rc<RefCell<VarStore>>) {
        let clean = if Rc::ptr_eq(&self.vars_store, empty_vars) {
            true
        } else if let Some(rc_mut) = Rc::get_mut(&mut self.vars_store) {
            let vs = rc_mut.get_mut();
            if vs.names.owned.is_empty()
                && vs.index.is_none()
                && vs.slots.iter().all(Value::is_undef)
            {
                // Every slot is undefined: cut without dropping.
                forget_released(&mut vs.slots, 0);
                clear_opt(&mut vs.names.shared);
                true
            } else {
                false
            }
        } else {
            false
        };
        if clean {
            self.set_info(call_info::VARS_USED, false);
        }
    }

    /// Empties `$this`, the closure, the scopes and the `__call` name of a
    /// pooled frame about to be readied for a plain builtin call
    /// (`call::ready_plain_builtin_frame`), when `call_info::HELD` says
    /// any may be set: a released frame normally holds none, and the bit
    /// is then tested alone.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a bit test per pooled builtin call
    pub(crate) fn clear_held(&mut self) {
        if self.has_info(call_info::HELD) {
            self.clear_held_slow();
        }
    }

    /// [`Frame::clear_held`]'s release, in `ready_plain_builtin_frame`'s
    /// former order; the bit is cleared when nothing it stands for is
    /// left (static variables and pending calls are not released here).
    #[cold]
    #[inline(never)]
    fn clear_held_slow(&mut self) {
        self.clear_this();
        clear_opt(&mut self.closure);
        self.clear_scopes();
        clear_opt(&mut self.magic_name);
        if self.statics.is_none() && self.calls.is_empty() {
            self.set_info(call_info::HELD, false);
        }
    }

    /// The frame [`FrameStack::push_builtin`] appends when no pooled frame
    /// is left: the frame `Frame::with_vars` makes for the empty op array,
    /// built without allocating.
    fn empty_builtin(empty_code: &Rc<Code>, empty_vars: &Rc<RefCell<VarStore>>) -> Self {
        Frame {
            slots: FrameSlots::default(),
            iters: Vec::new(),
            fins: Vec::new(),
            calls: Vec::new(),
            call_info: std::cell::Cell::new(call_info::VARS_USED),
            vars_store: empty_vars.clone(),
            args: Vec::new(),
            this: None,
            closure: None,
            statics: None,
            func: None,
            func_borrowed: false,
            ufn: None,
            code: CodeHandle::new(empty_code.clone()),
            code_borrowed: false,
            scopes_borrowed: false,
            ip: 0,
            scope: None,
            called: None,
            ret: RetTarget::Discard,
            kind: FrameKind::Builtin,
            is_ctor: false,
            cold: None,
            builtin_name: None,
            magic_name: None,
            caller_strict: false,
            called_from_internal: false,
            observed: false,
            observer_hidden: false,
            direct: false,
            direct_argc: 0,
            released_direct: false,
            return_value: None,
        }
    }

    /// Gives back the buffers a live builtin frame kept from the pooled
    /// frame it was readied in, and makes it share `empty_vars` again
    /// ([`FrameStack::drop_pool`]).
    fn shrink_builtin(&mut self, empty_vars: &Rc<RefCell<VarStore>>) {
        fn shrink<T>(v: &mut Vec<T>) {
            if v.is_empty() && v.capacity() > 0 {
                *v = Vec::new();
            }
        }
        // A kept builtin's handles (`Frame::release_builtin`) are let go
        // with the rest.
        if self.has_info(call_info::BUILTIN_KEPT) {
            self.forget_kept_builtin();
        }
        // A pooled frame keeps its cleared slots at their length for the
        // next call of the same function; a builtin frame uses none, and
        // the call paths resize them when the lengths do not match.
        self.slots.shrink_released_tmps();
        shrink(&mut self.iters);
        shrink(&mut self.fins);
        shrink(&mut self.calls);
        self.slots.shrink_released_cvs();
        if self.drop_empty_cold() {
            self.cold = None;
        }
        // The passed-argument buffer an earlier user call left behind.
        if self.args.iter().all(Value::is_undef) {
            self.args = Vec::new();
        }
        // Only a store of its own that holds nothing (one kept from a
        // pooled frame, its slots cleared) is given back.
        let own_and_empty = Rc::get_mut(&mut self.vars_store)
            .is_some_and(|rc_mut| rc_mut.get_mut().slots.iter().all(Value::is_undef));
        if own_and_empty {
            drop(self.set_vars(empty_vars.clone()));
        }
    }

    /// The compiled variables, temporaries, iterators, finally states and
    /// pending calls of [`Frame::clear_for_reuse`].
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every return
    fn clear_slots_for_reuse(&mut self) {
        for t in self.slots.tmps_mut() {
            release_slot(std::mem::take(t));
        }
        // Foreach iterators, finally states and pending calls: absent from
        // most functions (`num_iters`/`num_finally` are zero) and empty
        // after a return.
        if !(self.iters.is_empty() && self.fins.is_empty() && self.calls.is_empty())
            || self.calls.capacity() > 256
        {
            self.clear_loop_state();
        }
        for slot in self.slots.cvs_mut() {
            if let Some(old) = slot.as_mut().take() {
                release_cv(old);
            }
        }
        self.set_info(call_info::HAS_SYMBOL_TABLE, false);
    }

    /// The fields after the variable store of [`Frame::clear_for_reuse`].
    /// `shared` is what the store's shared names are, when the caller
    /// looked ([`SharedNames`]).
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every return
    fn clear_rest_for_reuse(&mut self, empty_code: &Rc<Code>, shared: SharedNames) {
        if self.has_info(call_info::COLD) {
            self.clear_cold_named();
        }
        clear_arg_buffer(&mut self.args);
        self.clear_this();
        clear_opt(&mut self.closure);
        // Generator, caught exception and static variables: one test for
        // the three fields a plain call leaves empty.
        if self.has_info(call_info::COLD) || self.statics.is_some() {
            self.clear_rare_handles();
        }
        if self.keeps_function() {
            // The variable store's names stay shared with the kept code,
            // which the next call of the same function shares again
            // (`VarNames::share`); a different code replaces them
            // (`reinit_same_call`, `reinit_for_call`). Known to be none or
            // the code's already (the common case): the store is left alone.
            if !matches!(shared, SharedNames::None | SharedNames::Code) {
                if let Some(rc_mut) = Rc::get_mut(&mut self.vars_store) {
                    let names = &mut rc_mut.get_mut().names;
                    if names
                        .shared
                        .as_ref()
                        .is_some_and(|c| !Rc::ptr_eq(c, &self.code))
                    {
                        names.shared = None;
                    }
                }
            }
        } else {
            if shared != SharedNames::None {
                if let Some(rc_mut) = Rc::get_mut(&mut self.vars_store) {
                    clear_opt(&mut rc_mut.get_mut().names.shared);
                }
            }
            if self.func.is_some() {
                self.release_func();
            }
            if !Rc::ptr_eq(&self.code, empty_code) {
                self.set_code(empty_code.clone());
            }
        }
        self.ip = 0;
        self.clear_scopes();
        self.reset_ret();
        self.is_ctor = false;
        // `@` masks, builtin and `__call` names: one test for the three.
        if self.has_info(call_info::COLD)
            || self.builtin_name.is_some()
            || self.magic_name.is_some()
        {
            self.clear_rare_names();
        }
        self.caller_strict = false;
        self.called_from_internal = false;
        self.observed = false;
        self.observer_hidden = false;
        self.direct = false;
        // Both callers emptied the pending calls first
        // (`clear_slots_for_reuse`), and everything else `HELD` stands for
        // is released above; a kept builtin's handles too (`take_func`,
        // `clear_rare_names`).
        self.set_info(
            call_info::PLAIN | call_info::CALLER_TAPED | call_info::HELD | call_info::BUILTIN_KEPT,
            false,
        );
        self.direct_argc = 0;
        self.released_direct = false;
    }

    /// Whether a [`Frame::plain`] frame still is as its call left it but
    /// for its slots: no symbol table attached or looked at, no rare
    /// state, no pending call, its result slot's address at hand
    /// ([`Frame::set_return`]). (What [`Frame::direct_releasable`] tests,
    /// less what the mark already says: the frame is a direct one of a
    /// function that is kept and has no static variables.)
    ///
    /// The return's own test is [`Frame::plain_return_ready`]; this is
    /// what it falls back to for a closure's frame.
    #[cold]
    #[inline(never)]
    pub(crate) fn plain_releasable(&self) -> bool {
        self.call_info.get() & call_info::RETURN_MASK == call_info::PLAIN
            && self.calls.is_empty()
            // A closure's function is kept in the pooled frame only when
            // something else holds it too (`keeps_function`, as the direct
            // release requires): a named function's table always does.
            && (self.closure.is_none() || self.keeps_function())
    }

    /// [`Frame::plain_releasable`] of a frame without a closure, in one
    /// test: `zend_leave_helper`'s `call_info & (ZEND_CALL_CODE |
    /// ZEND_CALL_TOP | ZEND_CALL_HAS_SYMBOL_TABLE | ...)`, the flags word
    /// masked ([`call_info::RETURN_MASK`]) being `PLAIN` alone, with the
    /// pending calls' count and the closure handle or'ed in without a
    /// branch of their own (C keeps no pending call in the frame, and
    /// tests `ZEND_CALL_CLOSURE` in the same word). `false` for a frame
    /// the full test may still take (a closure's).
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every plain return
    #[must_use]
    pub(crate) fn plain_return_ready(&self) -> bool {
        let info = self.call_info.get() & call_info::RETURN_MASK;
        ((info ^ call_info::PLAIN) as usize
            | self.calls.len()
            | usize::from(self.closure.is_some()))
            == 0
    }

    /// The release of a [`Frame::plain_releasable`] frame at its return:
    /// the compiled variables (with their possible roots, in variable
    /// order; no temporary: the ops and the compiler freed them,
    /// [`Frame::debug_assert_tmps_released`]), then a method's `$this` (its possible
    /// root first) and scopes, as [`Frame::release_returning`] releases
    /// them, then the call's fields. A plan's frame has no closure and no
    /// argument buffer to release. `caller` is the calling frame, whose
    /// `$this` is read only for a frame that holds a handle (it decides
    /// the possible root of this frame's `$this`).
    ///
    /// ref: `Zend/zend_vm_def.h` (`zend_leave_helper`'s first branch),
    /// `Zend/zend_execute.c` (`i_free_compiled_variables`).
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every planned return
    pub(crate) fn release_plain(&mut self, caller: &Frame) {
        // C frees no temporary here (`zend_leave_helper` has no loop over
        // them): every `TMP` is consumed by the op that reads it
        // (`FREE_OP1`/`FREE_OP2`), or freed by `ZEND_FREE`/`FE_FREE` before
        // the `RETURN` (`zend_handle_loops_and_finally`). Ours are too: what
        // a handler may leave is a scalar (a number it read in place), which
        // owns nothing, and every later use of the slot writes it first.
        self.debug_assert_tmps_released();
        // `i_free_compiled_variables`: `i_zval_ptr_dtor` of each variable,
        // in order.
        for slot in self.slots.cvs_mut() {
            release_cv_in_place(slot.as_mut());
        }
        // `call_info & (ZEND_CALL_FREE_EXTRA_ARGS | ZEND_CALL_RELEASE_THIS
        // | ZEND_CALL_CLOSURE)`: one test for everything a plain
        // function's call does not hold. `$this`, a closure, a method's
        // scopes (counted or borrowed) are what `call_info::HELD` stands
        // for (every accessor that can store one sets it), so the flags
        // word read once replaces the five fields' loads; a variadic
        // call's extra arguments are or'ed in. `HELD` may be set while the
        // fields are empty (a frame a method used before, until a release
        // clears it): `release_plain_held` tests them itself.
        if self.has_info(call_info::HELD) | !self.args.is_empty() {
            self.release_plain_held(caller.this());
        }
        debug_assert!(
            self.this.is_none()
                && self.closure.is_none()
                && self.scope.is_none()
                && self.called.is_none()
                && !self.scopes_borrowed
                && self.args.is_empty(),
            "a frame holding a handle without `HELD`"
        );
        // The released state of the call's fields. C writes nothing here:
        // its next call initialises the frame header
        // (`i_init_func_execute_data`, `ZEND_DO_UCALL`). Ours is a pooled
        // frame that every protocol finds in this state: a builtin call
        // made in it reads the fields it does not set
        // (`FrameStack::push_builtin`), a planned call sets all but
        // `is_ctor` and `called_from_internal` (`calls::call_planned`), and
        // a readied frame that is never entered is recognised by them
        // (`Frame::release_unentered`). Adjacent flags, stored together by
        // the compiler (seven stores for the ten fields).
        self.ip = 0;
        self.ret = RetTarget::Discard;
        self.return_value = None;
        self.is_ctor = false;
        self.caller_strict = false;
        // (Set by a call from native code, `calls::push_method_from_native`.)
        self.called_from_internal = false;
        self.direct = false;
        // `PLAIN` and `RET_UNPLACED` cleared in one read-modify-write (a
        // bit the release itself set, `VARS_USED`, is kept; so is `HELD`,
        // which a builtin readied in the frame next settles:
        // `Frame::ready_builtin_bare`).
        self.call_info.set(
            self.call_info.get()
                & !(call_info::PLAIN | call_info::CALLER_TAPED | call_info::RET_UNPLACED),
        );
        self.direct_argc = 0;
        self.released_direct = true;
    }

    /// [`Frame::release_plain`] of what a method's, a closure's or a
    /// variadic call's frame holds besides its variables, in
    /// `zend_leave_helper`'s order: the extra arguments
    /// (`zend_vm_stack_free_extra_args_ex`), then the call's own handle
    /// (`$this` or the closure's object, its possible root first:
    /// `OBJ_RELEASE`), then the scopes.
    ///
    /// Then `call_info::HELD` is cleared when nothing it stands for is
    /// left (no static variables, `__call` name or pending call either),
    /// as C's next call writes a `call_info` without
    /// `ZEND_CALL_RELEASE_THIS`: the next plain return in this pooled frame
    /// then passes over this release with the one test of the flags word.
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every method's planned return
    fn release_plain_held(&mut self, caller_this: Option<&Obj>) {
        // A variadic call's extra arguments, after the compiled variables
        // (`zend_leave_helper`'s `zend_vm_stack_free_extra_args_ex`).
        if !self.args.is_empty() {
            self.release_extra_args();
        }
        // A `$this` borrowed from the caller (`$this->m()`): no
        // `ZEND_CALL_RELEASE_THIS`, so nothing to release, and no possible
        // root (it is the caller's `$this`, which `call_handle_released`
        // passes over).
        if self.has_info(call_info::THIS_BORROWED) {
            self.forget_borrowed_this();
        }
        // The call's own handle: `$this`, or a closure's object (its
        // possible root first), as `release_direct_rest` releases them.
        if self.this.is_some() || self.closure.is_some() {
            crate::gc::call_handle_released(self, caller_this);
            release_obj_field(&mut self.this);
            release_obj_field(&mut self.closure);
        }
        self.clear_scopes();
        // (No pending call is left: the plain return takes only a frame
        // without one, `plain_return_ready`/`plain_releasable`, and the
        // release of its variables pushes none on it: a destructor runs in
        // a frame of its own. Its count was the third load here.)
        debug_assert!(self.calls.is_empty(), "a plain release with a pending call");
        if self.statics.is_none() & self.magic_name.is_none() {
            self.set_info(call_info::HELD, false);
        }
    }

    /// The extra arguments of a variadic call ([`Frame::release_plain`]),
    /// released in order as the compiled variables are.
    #[inline(never)]
    fn release_extra_args(&mut self) {
        for arg in &mut self.args {
            release_cv_in_place(arg);
        }
        // SAFETY: every element is `IS_UNDEF` now, which owns nothing, so
        // cutting the length to zero forgets no value (no second pass).
        unsafe { self.args.set_len(0) };
    }

    /// [`Frame::clear_for_reuse`] of a frame the tape's call protocol made
    /// current ([`Frame::direct`]): every other field is as that release
    /// leaves it, and the function's code can only have changed a few of
    /// them since, which are tested; then the slots and the passed
    /// arguments are released (`zend_leave_helper`'s one test of
    /// `call_info`, then its loop over the compiled variables). `false`,
    /// having released nothing, for any other frame, or when the code left
    /// more behind (a symbol table attached or used, a caught exception
    /// held, an `@` still open, a pending call, a function nothing else
    /// holds): the full `clear_for_reuse` then runs.
    ///
    /// For the tests of the released mark: a return goes through
    /// [`Frame::release_returning`], which also records the possible roots.
    #[cfg(test)]
    pub(crate) fn release_direct(&mut self) -> bool {
        if !self.direct_releasable() {
            return false;
        }
        // In `release_returning`'s order: the compiled variables, the
        // passed arguments (the temporaries are released already).
        self.debug_assert_tmps_released();
        for slot in self.slots.cvs_mut() {
            if let Some(old) = slot.as_mut().take() {
                release_cv(old);
            }
        }
        self.release_direct_args();
        self.release_direct_rest();
        true
    }

    /// The tests of [`Frame::release_returning`]: whether the frame is a
    /// directly entered one whose code left nothing behind but its slots,
    /// passed arguments and call handles. Changes nothing.
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every direct return
    fn direct_releasable(&mut self) -> bool {
        if !self.direct
            || self.has_info(call_info::HAS_SYMBOL_TABLE)
            || (self.has_info(call_info::COLD) && !self.drop_empty_cold())
            || !self.calls.is_empty()
            || !self.keeps_function()
        {
            return false;
        }
        // The variable store: untouched since the frame was readied
        // (`vars_used`), it is as a release leaves it.
        if !self.has_info(call_info::VARS_USED) {
            debug_assert!(self.vars_store_is_clean());
            return true;
        }
        if !self.vars_store_is_clean() {
            return false;
        }
        // Left as a readying for another function wants it, so that one
        // tests nothing there (`ready_released_for`): no slots (they ran
        // parallel to the names of this code) and no shared names.
        if let Some(rc_mut) = Rc::get_mut(&mut self.vars_store) {
            let vs = rc_mut.get_mut();
            forget_released(&mut vs.slots, 0);
            clear_opt(&mut vs.names.shared);
        }
        self.set_info(call_info::VARS_USED, false);
        true
    }

    /// Whether the variable store is this frame's alone and holds no
    /// value, no names of its own and no name index: what `vars_used`
    /// unset stands for.
    #[inline]
    fn vars_store_is_clean(&mut self) -> bool {
        let Some(rc_mut) = Rc::get_mut(&mut self.vars_store) else {
            return false;
        };
        let vs = rc_mut.get_mut();
        vs.names.owned.is_empty() && vs.index.is_none() && !vs.slots.iter().any(Value::is_def)
    }

    /// The temporaries of a returning frame ([`Frame::release_plain`],
    /// [`Frame::release_returning`]), which a return does not release:
    /// `zend_leave_helper` has no loop over them, because every handler
    /// frees the temporary operands it reads (`FREE_OP1`/`FREE_OP2`) and the
    /// compiler frees the ones live across a `return`
    /// (`zend_handle_loops_and_finally`: `FE_FREE` of a `foreach`, `FREE`
    /// of a `switch` subject). A temporary may still hold a scalar an op
    /// read in place (it owns nothing, and the slot's next use writes it
    /// first), never a counted value: that one would be released late,
    /// with its destructor, when the slot is next written. Debug builds
    /// check it and panic naming the function, the line and the
    /// temporary; release builds test nothing.
    #[inline(always)]
    #[allow(clippy::inline_always)] // nothing in a release build
    fn debug_assert_tmps_released(&self) {
        if cfg!(debug_assertions) {
            if let Some(t) = self.slots.tmps().iter().position(is_counted) {
                self.leaked_tmp(t);
            }
        }
    }

    /// [`Frame::debug_assert_tmps_released`]'s failure.
    #[cold]
    #[inline(never)]
    fn leaked_tmp(&self, t: usize) -> ! {
        let name = self
            .ufunc()
            .map_or_else(|| "{main}".to_owned(), |u| u.name.to_string_lossy());
        let code = self.code();
        let line = code
            .lines
            .get(self.ip.min(code.lines.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0);
        let kind = self.slots.tmps().get(t).map(Value::type_name);
        panic!(
            "T{t} ({kind:?}) left in a temporary at the return of {name}() ({}:{line}): \
             the op reading it must free it (FREE_OP), or the compiler must free it \
             before the return (zend_handle_loops_and_finally)",
            code.filename.to_string_lossy(),
        );
    }

    /// [`Frame::release_returning`]'s release of the passed arguments.
    ///
    /// A direct frame's passed arguments are in its compiled variables
    /// and the buffer is empty (`calls::enter` keeps the count in
    /// `direct_argc`), except for a variadic call's extra arguments
    /// (`calls::variadic_extras`): it is emptied here, as
    /// `clear_arg_buffer` would, without the call (the drop of any value
    /// it held runs as there). Tested first: `clear` of the empty buffer
    /// still called the out-of-line slice drop glue (~12 instructions a
    /// return).
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every direct return
    fn release_direct_args(&mut self) {
        if self.args.capacity() > 256 {
            self.args = Vec::new();
        } else if !self.args.is_empty() {
            self.args.clear();
        }
    }

    /// The rest of [`Frame::release_returning`] once the slots and the passed
    /// arguments are released: a method's `$this` and scopes, a closure,
    /// in `clear_rest_for_reuse`'s order, and the call's fields.
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every direct return
    fn release_direct_rest(&mut self) {
        self.release_this();
        release_obj_field(&mut self.closure);
        self.ip = 0;
        self.clear_scopes();
        self.reset_ret();
        self.is_ctor = false;
        self.caller_strict = false;
        self.direct = false;
        // (`HELD` is left: a closure's frame may keep a `__call` name. A
        // builtin readied in the frame next settles it:
        // `Frame::ready_builtin_bare`.)
        self.set_info(call_info::PLAIN | call_info::CALLER_TAPED, false);
        self.direct_argc = 0;
        self.called_from_internal = false;
        // Every field is in its released state now, and the function's
        // handles and slot sizes are kept: the next call of the same
        // function in this slot readies nothing (`calls::ready_frame`).
        self.released_direct = true;
    }

    /// `zend_leave_helper` of a returning user frame in one step: what
    /// [`crate::gc::frame_released`] records, then the release
    /// ([`Frame::release_returning`], else [`Frame::clear_for_reuse`]).
    /// `caller_this` is the calling frame's `$this`.
    ///
    /// A directly entered frame ([`Frame::direct_releasable`]) is released
    /// in one pass over its compiled variables, as
    /// `i_free_compiled_variables` releases them: a scalar is a tag test
    /// and a store, a string or an array or reference held elsewhere too
    /// an inline count decrement (with the array's possible-root test),
    /// and a last array or reference handle or an object calls out once
    /// ([`release_rooted_cv`]: its possible root, then its release), in
    /// variable order; then the
    /// passed arguments, then the call's own handle (`$this`, a closure:
    /// [`crate::gc::call_handle_released`], then its release), as
    /// `zend_leave_helper` releases them after the variables. The roots
    /// are buffered in php-src's order: variable order, then the call's
    /// handle (a shared reference's root, which its release buffers, came
    /// after the call's handle when every other root was buffered by a
    /// walk before the release). That walk was a second pass over the
    /// variables (~8 instructions a variable), and the
    /// release moved each value to the stack and dispatched on its tag
    /// again (~15). Destructors are queued by the release (no user code
    /// runs in it), so nothing can observe the roots of the later
    /// variables not being buffered yet.
    ///
    /// Any other frame takes the two steps: the roots of every variable
    /// and of the call's handle (and of an attached symbol table's
    /// values), then the release.
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of every return
    pub(crate) fn release_returning(&mut self, caller_this: Option<&Obj>, empty_code: &Rc<Code>) {
        if self.direct_releasable() {
            // No loop over the temporaries, as `zend_leave_helper` has none
            // (see `release_plain`).
            self.debug_assert_tmps_released();
            for slot in self.slots.cvs_mut() {
                release_cv_in_place(slot.as_mut());
            }
            self.release_direct_args();
            crate::gc::call_handle_released(self, caller_this);
            self.release_direct_rest();
            return;
        }
        if self.has_info(call_info::HAS_SYMBOL_TABLE) {
            crate::gc::frame_released(self, caller_this);
        } else {
            crate::gc::cvs_released(self.slots.cvs());
            crate::gc::call_handle_released(self, caller_this);
        }
        self.clear_for_reuse(empty_code);
    }

    /// Whether the frame's variable store is its own and holds nothing:
    /// the store the last user call made in this pooled frame left (a
    /// released frame keeps its store for the next one,
    /// [`Frame::clear_for_reuse`]). A builtin's frame does not use it, and
    /// there is nothing in it to release.
    #[inline(always)]
    #[allow(clippy::inline_always)] // part of `release_builtin`
    fn holds_empty_store(&mut self) -> bool {
        Rc::get_mut(&mut self.vars_store).is_some_and(|rc| {
            let vs = rc.get_mut();
            vs.slots.is_empty()
                && vs.names.shared.is_none()
                && vs.names.owned.is_empty()
                && vs.index.is_none()
        })
    }

    /// `zend_vm_stack_free_args` + `zend_vm_stack_free_call_frame` of the
    /// builtin frame a pooled builtin call made current
    /// ([`Frame::ready_builtin`]: the tape's `native_call_tail`,
    /// `Vm::run_pooled_builtin`): the passed arguments are released and the
    /// header's fields put back in their released state. The function and
    /// its name stay, marked `call_info::BUILTIN_KEPT`, for the next
    /// builtin call at this depth (C's frame keeps `func` too: the next
    /// push overwrites it).
    ///
    /// One test of the flags word decides (`ZEND_DO_ICALL`'s
    /// `call_info & (ZEND_CALL_HAS_EXTRA_NAMED_PARAMS | ...)`): with
    /// nothing in [`call_info::BUILTIN_RELEASE_MASK`] set, the frame holds
    /// no `$this`, scope, closure, statics, `__call` name or pending call
    /// (`HELD`), its store is as the readying left it (`VARS_USED`), and it
    /// has no rare state or symbol table. Otherwise the fields are tested
    /// one by one ([`Frame::builtin_releasable`], what the release tested
    /// on every call before: ~40 instructions), and `false`, having
    /// released nothing, when the handler left more behind (a pending
    /// call, a symbol table, an `@`, named arguments, a variable store that
    /// holds something): the full release then runs.
    ///
    /// Always inline (its two callers, the tape's call and
    /// `Vm::run_pooled_builtin`, run it once a call): out of line its
    /// call, register saves and restores cost ~17 instructions a call.
    ///
    /// ref: `Zend/zend_vm_def.h` (`ZEND_DO_ICALL`), `Zend/zend_execute.h`
    /// (`zend_vm_stack_free_args`, `zend_vm_stack_free_call_frame_ex`)
    #[inline(always)]
    #[allow(clippy::inline_always)]
    pub(crate) fn release_builtin(&mut self, empty_vars: &Rc<RefCell<VarStore>>) -> bool {
        if php_runtime::hint::unexpected(
            self.call_info.get() & call_info::BUILTIN_RELEASE_MASK != 0,
        ) && !self.builtin_releasable(empty_vars)
        {
            return false;
        }
        // The fields the flags word stands for, in debug builds (a field
        // set without `HELD` would leak into the next call at this depth).
        debug_assert!(self.builtin_releasable(empty_vars));
        debug_assert!(
            !self.has_info(call_info::VARS_USED)
                || Rc::ptr_eq(&self.vars_store, empty_vars)
                || self.holds_empty_store()
        );
        // `zend_vm_stack_free_args`.
        clear_native_args(&mut self.args);
        // The released state of the header's fields: stores, adjacent
        // flags merged by the compiler. `func` and `builtin_name` are kept.
        self.ip = 0;
        self.ret = RetTarget::Discard;
        self.return_value = None;
        self.is_ctor = false;
        self.caller_strict = false;
        self.called_from_internal = false;
        self.observed = false;
        self.observer_hidden = false;
        self.direct = false;
        self.direct_argc = 0;
        self.released_direct = false;
        // One read-modify-write: what the full test found empty (`HELD`),
        // the store's mark (a store it took is one the next readying need
        // not look at: the shared empty one or an empty own one), the
        // return's bits, and the kept mark set.
        self.call_info.set(
            (self.call_info.get()
                & !(call_info::HELD
                    | call_info::VARS_USED
                    | call_info::PLAIN
                    | call_info::CALLER_TAPED
                    | call_info::RET_UNPLACED))
                | call_info::BUILTIN_KEPT,
        );
        true
    }

    /// The field-by-field test of [`Frame::release_builtin`]: whether the
    /// builtin's frame holds nothing but its function, name and passed
    /// arguments, and a variable store the release leaves as it is.
    ///
    /// The store is the shared empty one in a frame only builtins used,
    /// and the frame's own in one a user function was called in before
    /// ([`Frame::holds_empty_store`]): in an application nearly every
    /// frame is of the second kind, and refusing those sent every builtin
    /// call of a request through the full release (62,700 of 64,400).
    #[inline(never)]
    fn builtin_releasable(&mut self, empty_vars: &Rc<RefCell<VarStore>>) -> bool {
        self.kind == FrameKind::Builtin
            && !self.has_info(call_info::HAS_SYMBOL_TABLE)
            && self.calls.is_empty()
            && !self.has_info(call_info::COLD)
            && self.magic_name.is_none()
            && self.this.is_none()
            && self.closure.is_none()
            && self.scope.is_none()
            && self.called.is_none()
            && self.statics.is_none()
            && self.slots.tmps().is_empty()
            && self.slots.cvs().is_empty()
            // The VM's shared empty store, or the frame's own that
            // nothing reached (`vars_used`) or that is found empty: the
            // one a user function's call left at this depth, which the
            // next one takes again (releasing it here, through the full
            // release, cost this call ~260 instructions and the next
            // user call a new store).
            && (Rc::ptr_eq(&self.vars_store, empty_vars)
                || !self.has_info(call_info::VARS_USED)
                || self.holds_empty_store())
    }

    /// [`Frame::release_builtin`] of a builtin frame made by the generic
    /// call (`Vm::call_builtin_impl`): an internal method called from
    /// native code (`FilterIterator::valid()` for a `foreach`, ...) also
    /// holds `$this`, its scope and called class, released here as
    /// [`Frame::clear_builtin_for_reuse`] releases them (`$this` first).
    /// The caller has taken the passed arguments out (`Vm::pop_frames_to`
    /// releases them after the frame). `false`, having released nothing,
    /// for a frame the handler left more in: the full release then runs.
    /// (The full release cost each such call ~180 instructions.)
    #[inline]
    pub(crate) fn release_native_call(&mut self, empty_vars: &Rc<RefCell<VarStore>>) -> bool {
        if self.kind != FrameKind::Builtin
            || self.has_info(call_info::HAS_SYMBOL_TABLE)
            || !self.calls.is_empty()
            || self.has_info(call_info::COLD)
            || self.magic_name.is_some()
            || self.closure.is_some()
            || self.statics.is_some()
            || !self.slots.tmps().is_empty()
            || !self.slots.cvs().is_empty()
            || !self.args.is_empty()
            || !(Rc::ptr_eq(&self.vars_store, empty_vars)
                || !self.has_info(call_info::VARS_USED)
                || self.holds_empty_store())
        {
            return false;
        }
        self.release_this();
        match self.take_func() {
            Some(Func::Builtin(b)) => drop(b),
            None => {}
            other => drop(other),
        }
        clear_opt(&mut self.builtin_name);
        self.ip = 0;
        self.clear_scopes();
        self.reset_ret();
        self.is_ctor = false;
        self.caller_strict = false;
        self.called_from_internal = false;
        self.observed = false;
        self.observer_hidden = false;
        self.direct = false;
        // Everything `HELD` stands for is empty now (tested or released
        // above).
        self.set_info(
            call_info::PLAIN | call_info::CALLER_TAPED | call_info::HELD,
            false,
        );
        self.direct_argc = 0;
        self.released_direct = false;
        true
    }

    /// The foreach iterators, finally states and pending calls of
    /// [`Frame::clear_for_reuse`], in that order.
    #[cold]
    #[inline(never)]
    fn clear_loop_state(&mut self) {
        for it in &mut self.iters {
            clear_opt(it);
        }
        for fin in &mut self.fins {
            if !matches!(fin, FinState::None) {
                *fin = FinState::None;
            }
        }
        clear_frame_buffer(&mut self.calls);
    }

    /// The generator, caught exception and static variables of
    /// [`Frame::clear_for_reuse`], in that order.
    #[cold]
    #[inline(never)]
    fn clear_rare_handles(&mut self) {
        if let Some(c) = &mut self.cold {
            clear_opt(&mut c.generator);
            clear_opt(&mut c.pending_exc);
        }
        clear_opt(&mut self.statics);
    }

    /// The `@` masks, builtin name and `__call` name of
    /// [`Frame::clear_for_reuse`], in that order.
    #[cold]
    #[inline(never)]
    fn clear_rare_names(&mut self) {
        // (The `@` masks and the symbol-table map: what is left of it.)
        if self.has_info(call_info::COLD) {
            self.reset_cold();
        }
        clear_opt(&mut self.builtin_name);
        clear_opt(&mut self.magic_name);
    }

    /// The function (`None` for top-level code). Written through
    /// [`Frame::set_func`] and [`Frame::take_func`].
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn func_ref(&self) -> &Option<Func> {
        &self.func
    }

    /// The op array the frame runs (owned, or borrowed from its function:
    /// [`CodeHandle`]). Written through [`Frame::set_code`].
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field read
    #[must_use]
    pub fn code(&self) -> &Rc<Code> {
        &self.code
    }

    /// The slots and the code at once (an op's operands are read from the
    /// code while it writes a slot).
    #[inline(always)]
    #[allow(clippy::inline_always)] // two field accesses
    pub fn slots_code_mut(&mut self) -> (&mut FrameSlots, &Rc<Code>) {
        (&mut self.slots, &self.code)
    }

    /// The frame's code handle, writable (see `perf/REDESIGN-FRAMES.md`,
    /// header view).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a field access
    pub fn code_mut(&mut self) -> &mut CodeHandle {
        &mut self.code
    }

    /// The user function of a user frame: the one `func` holds (stage
    /// 3.1, `perf/REDESIGN-FRAMES.md`: one counted handle, not two).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a tag test and a load
    #[must_use]
    pub fn ufunc(&self) -> Option<&Rc<UserFunction>> {
        user_fn(self.func.as_ref())
    }

    /// Sets the function, returning the one it replaces.
    #[inline(always)]
    #[allow(clippy::inline_always)] // two stores
    pub fn set_func(&mut self, f: Option<Func>) -> Option<Func> {
        self.own_code();
        // (The handle returned is the caller's: counted.)
        self.own_func();
        self.ufn = user_fn(f.as_ref()).map(|u| NonNull::from(&**u));
        std::mem::replace(&mut self.func, f)
    }

    /// Takes the function out (a counted handle: a borrowed one is counted
    /// first). A caller that only drops it calls [`Frame::release_func`].
    #[inline(always)]
    #[allow(clippy::inline_always)] // two stores
    pub fn take_func(&mut self) -> Option<Func> {
        self.own_code();
        self.own_func();
        self.ufn = None;
        self.func.take()
    }

    /// The address of the user function (0 when the frame has none): the
    /// planned call's test of the function a released frame holds.
    #[inline(always)]
    #[allow(clippy::inline_always)] // a load
    #[must_use]
    pub(crate) fn ufn_addr(&self) -> usize {
        debug_assert_eq!(
            self.ufn.map_or(0, |p| p.as_ptr() as usize),
            self.ufunc().map_or(0, |u| Rc::as_ptr(u) as usize)
        );
        self.ufn.map_or(0, |p| p.as_ptr() as usize)
    }

    /// The number of arguments passed to the call (`ZEND_CALL_NUM_ARGS`):
    /// the argument buffer's length, or the count a directly entered frame
    /// keeps instead ([`Frame::direct_argc`]).
    #[inline]
    pub(crate) fn num_args(&self) -> usize {
        self.args.len().max(self.direct_argc as usize)
    }

    /// Whether the frame is in the state [`Frame::release_returning`] leaves
    /// for a later call of `uf` ([`Frame::released_direct`]): what
    /// `calls::ready_frame` would otherwise set up for that call
    /// (`reinit_same_call` of its code, the function handles) is already
    /// so. For the debug assertion of that path.
    pub(crate) fn is_released_for(&self, uf: &Rc<UserFunction>) -> bool {
        let code = &uf.code;
        let store_empty = self.vars_store.try_borrow().is_ok_and(|vs| {
            vs.slots.iter().all(Value::is_undef) && vs.index.is_none() && vs.names.owned.is_empty()
        });
        self.kind == FrameKind::Function
            && self.ip == 0
            && !self.direct
            && self.direct_argc == 0
            && !self.has_info(call_info::HAS_SYMBOL_TABLE)
            && self.calls.is_empty()
            && !self.has_info(call_info::COLD)
            && self.args.is_empty()
            && self.this.is_none()
            && self.closure.is_none()
            && self.scope.is_none()
            && self.called.is_none()
            && self.statics.is_none()
            && !self.is_ctor
            && matches!(self.ret, RetTarget::Discard)
            && Rc::ptr_eq(&self.code, code)
            && self.ufunc().is_some_and(|f| Rc::ptr_eq(f, uf))
            && matches!(&self.func, Some(Func::User(f)) if Rc::ptr_eq(f, uf))
            && self.slots.cvs().len() == code.cv_names.len()
            && self.slots.cvs().iter().all(CvSlot::is_none)
            && self.slots.tmps().len() == code.num_tmps as usize
            && self.iters.len() == code.num_iters as usize
            && self.fins.len() == code.num_finally as usize
            && store_empty
    }

    /// Whether a frame being recycled keeps its function handles (`func`,
    /// `ufunc` and `code`), so that the next call of the same function in
    /// this slot (a loop calling it) does not replace them: when they are
    /// one user function and its code, the function has no static
    /// variables (`statics` stays empty: the pool holds no PHP value
    /// through it) and something besides this frame holds the function
    /// (dropping the frame's handles would free nothing). The handles are
    /// overwritten by the next call made in the slot.
    ///
    /// Inline: out of line it cost every direct return a call (16
    /// instructions and the call's own).
    #[inline(always)]
    #[allow(clippy::inline_always)]
    fn keeps_function(&self) -> bool {
        match &self.func {
            // (The frame's own handle is one count: another holds it.)
            Some(Func::User(u)) => {
                Rc::ptr_eq(&u.code, &self.code)
                    // (A named function's or a method's static variables
                    // live with the function, which its table holds: the
                    // pool keeps none alive. A closure's are in `statics`.)
                    && (u.code.num_statics == 0
                        || (u.flags & crate::func::flags::CLOSURE == 0 && self.statics.is_none()))
                    // (A borrowed handle is the table's own: the table
                    // holds the function, `borrows_func`.)
                    && (self.func_borrowed || Rc::strong_count(u) > 1)
            }
            _ => false,
        }
    }

    /// Readies a [`Frame::released_direct`] frame, which the last call of
    /// another function left, for a call of `uf`: what
    /// [`Frame::reinit_for_call`] and the function handles' exchange do,
    /// less what that release already guarantees (the kind, `ip`, no
    /// pending call, rare state or symbol table, a variable store without
    /// values, own names or index). The slot vectors are fitted to the
    /// code, the store forgets the shared names and slots of the previous
    /// code, and the code and both function handles are replaced.
    /// `false`, nothing changed, when the store is shared.
    #[inline(always)]
    #[allow(clippy::inline_always)] // once per call of a changed callee
    pub(crate) fn ready_released_for(&mut self, uf: &Rc<UserFunction>) -> bool {
        debug_assert!(self.released_direct);
        // The variable store: untouched since the release that left it
        // without slots and shared names (`direct_releasable`), it is
        // ready as it is; else it is emptied the same way here.
        if self.has_info(call_info::VARS_USED) {
            let Some(rc_mut) = Rc::get_mut(&mut self.vars_store) else {
                std::hint::cold_path();
                return false;
            };
            let vs = rc_mut.get_mut();
            // Every slot is undefined (the release left the store clean).
            forget_released(&mut vs.slots, 0);
            clear_opt(&mut vs.names.shared);
        } else {
            debug_assert!(Rc::get_mut(&mut self.vars_store).is_some_and(|vs| {
                let vs = vs.get_mut();
                vs.slots.is_empty() && vs.names.shared.is_none()
            }));
        }
        // The four sizes read before any store: the stores into the
        // frame's vectors could alias the op array as far as the compiler
        // knows, and it read the code's fields again after each one.
        let code = &uf.code;
        let (tmps, cvs, iters, fins) = (
            code.num_tmps as usize,
            code.cv_names.len(),
            code.num_iters as usize,
            code.num_finally as usize,
        );
        self.slots.fit_tmps(tmps);
        self.slots.fit_cvs(cvs);
        fit_released(&mut self.iters, iters, || None);
        fit_released(&mut self.fins, fins, || FinState::None);
        // The released frame holds its last function's handles
        // (`keeps_function`): replaced, the code borrowed from the new one,
        // and the function itself borrowed from its table when it is a
        // declared one (`borrows_func`): no count moves, as php-src's
        // `EX(func) = fbc` stores a pointer.
        self.borrow_user_code(uf);
        self.released_direct = false;
        debug_assert!(self.is_released_for(uf));
        true
    }

    /// Re-initializes an existing frame when `cvs` and `tmps` already have the right lengths.
    #[inline(always)]
    pub(crate) fn reinit_same_call(&mut self, code: &Rc<Code>, kind: FrameKind) {
        // A builtin's frame released with its function and name kept
        // (`Frame::release_builtin`): every user call readied in a pooled
        // frame comes here (the only change of `kind`), so the handles go
        // here.
        if self.has_info(call_info::BUILTIN_KEPT) {
            self.forget_kept_builtin();
        }
        self.released_direct = false;
        self.kind = kind;
        self.ip = 0;
        // Empty after a return: `clear` would still call the out-of-line
        // slice drop glue of `PendingCall`.
        if !self.calls.is_empty() {
            self.calls.clear();
        }
        if self.has_info(call_info::COLD) {
            self.reset_cold();
        }
        self.set_info(call_info::HAS_SYMBOL_TABLE, false);
        // A recycled frame may still hold this code (`keeps_function`).
        let same_code = Rc::ptr_eq(&self.code, code);
        if !same_code {
            self.set_code(code.clone());
        }
        if let Some(rc_mut) = Rc::get_mut(&mut self.vars_store) {
            let vs = rc_mut.get_mut();
            if same_code {
                for slot in &mut vs.slots {
                    *slot = Value::UNDEF;
                }
            } else {
                // Names kept shared with the previous code
                // (`clear_for_reuse`) are not this code's:
                // `attach_symbol_table` shares the new ones, and sizes the
                // slots for them (a store's slots run parallel to its
                // names: the previous code may have had more variables).
                if !vs.slots.is_empty() {
                    vs.slots.clear();
                }
                clear_opt(&mut vs.names.shared);
            }
        } else {
            // A pooled frame last used by a builtin may still share the
            // VM's `empty_vars` (`Frame::clear_builtin_for_reuse`): a
            // function without compiled variables passes the size checks
            // and must not write into that store.
            drop(self.set_vars(Rc::new(RefCell::new(VarStore::default()))));
        }
    }

    /// Re-initializes a pooled frame for a new user function call, leaving
    /// the compiled variables empty for the caller to fill (the arguments
    /// move into them, [`crate::call`]'s `init_cvs`).
    ///
    /// A pooled frame is released ([`Frame::slots_released`]: every
    /// temporary owns nothing, every compiled variable, iterator and
    /// finally state nothing), so only the lengths change: each slot vector
    /// is cut or grown to the code's count, and the slots it keeps are not
    /// written again (php-src's `i_init_func_execute_data` sets the
    /// variables after the arguments to undefined and leaves the
    /// temporaries alone). Emptying and refilling them cost ~250
    /// instructions a call of another function than the one the frame
    /// held (`Vec::clear` calls `Value`'s out-of-line drop glue for every
    /// temporary). The rest is [`Frame::reinit_same_call`]'s, which leaves
    /// the variable names to the first attach of a symbol table instead of
    /// sharing them on every call (`VarNames::share`).
    pub(crate) fn reinit_for_call(&mut self, code: &Rc<Code>, kind: FrameKind) {
        debug_assert!(self.slots_released());
        self.slots.fit_tmps(code.num_tmps as usize);
        fit_released(&mut self.iters, code.num_iters as usize, || None);
        fit_released(&mut self.fins, code.num_finally as usize, || FinState::None);
        self.slots.fit_cvs(code.cv_names.len());
        self.reinit_same_call(code, kind);
    }

    /// Whether every slot of the frame is in its released state: the
    /// temporaries owning nothing (`null`, or a scalar an op read in place
    /// and a return leaves: [`Frame::release_plain`]), the compiled
    /// variables undefined, the foreach iterators and finally states
    /// empty. Every release leaves a frame so
    /// ([`Frame::release_returning`], [`Frame::clear_for_reuse`],
    /// [`Frame::clear_builtin_for_reuse`], [`Frame::clear_for_pool`] and a
    /// newly built frame); [`Frame::reinit_for_call`] relies on it. For
    /// debug assertions.
    pub(crate) fn slots_released(&self) -> bool {
        !self.slots.tmps().iter().any(is_counted)
            && self.slots.cvs().iter().all(CvSlot::is_none)
            && self.iters.iter().all(Option::is_none)
            && self.fins.iter().all(|f| matches!(f, FinState::None))
    }

    /// Re-initializes a pooled frame for a new user function call, with
    /// every compiled variable undefined.
    pub fn reinit_for_user(&mut self, code: Rc<Code>, kind: FrameKind) {
        self.reinit_for_call(&code, kind);
        let ncv = self.code.cv_names.len();
        if let Some(rc_mut) = Rc::get_mut(&mut self.vars_store) {
            let vs = rc_mut.get_mut();
            vs.slots.clear();
            vs.names.share(&code);
            refill_with(&mut vs.slots, ncv, || Value::UNDEF);
            // (The store has slots and names now: `ready_released_for`
            // must look at it.)
            self.set_info(call_info::VARS_USED, true);
        } else {
            let mut vs = VarStore::for_code(&code);
            refill_with(&mut vs.slots, ncv, || Value::UNDEF);
            drop(self.set_vars(Rc::new(RefCell::new(vs))));
        }
    }

    /// Creates a frame for `code` with its own variable store, whose
    /// compiled-variable names are shared with the op array.
    pub fn new(code: Rc<Code>, kind: FrameKind) -> Self {
        let vars = Rc::new(RefCell::new(VarStore::for_code(&code)));
        Frame::with_vars(code, kind, vars, None)
    }

    /// Creates a frame sharing an existing variable store.
    pub fn with_vars(
        code: Rc<Code>,
        kind: FrameKind,
        vars: Rc<RefCell<VarStore>>,
        _cv_map: Option<Rc<[u32]>>,
    ) -> Self {
        let ncv = code.cv_names.len();
        let symtab_attached = matches!(kind, FrameKind::Include | FrameKind::Eval);
        // The main script's compiled variables get their symbol-table
        // entries now, as `zend_attach_symbol_table` adds them to
        // `EG(symbol_table)` when the script starts (php-src's
        // `i_init_code_execute_data`): adding them on the first generic
        // access instead would grow the global table mid-script, which
        // `memory_get_usage()` sees (ext/openssl/tests/bug79881.phpt) and
        // which would order them after variables created before that.
        let add_names = symtab_attached || matches!(kind, FrameKind::Main);
        let mut cvs = Vec::with_capacity(ncv);
        // An attached frame's slots, as `attach_symbol_table` records them.
        let mut symtab_slots = Vec::new();
        let symtab_slots_of = if symtab_attached {
            Rc::as_ptr(&vars)
        } else {
            std::ptr::null()
        };
        {
            let mut st = vars.borrow_mut();
            for name in &code.cv_names {
                let val = if add_names {
                    let slot = st.find_or_add(name.as_bytes());
                    // The main script's slots too, though its table is
                    // attached later (`attach_symbol_table` reuses the
                    // list's room): recording them on the first generic
                    // access (an `unset()` at the top level) would
                    // allocate mid-script (bug79881).
                    record_slot(&mut symtab_slots, cvs.len(), slot, ncv);
                    let slot = slot as usize;
                    st.slots.get(slot).cloned().and_then(Value::into_opt)
                } else {
                    st.find(name.as_bytes()).and_then(|slot| {
                        st.slots
                            .get(slot as usize)
                            .cloned()
                            .and_then(Value::into_opt)
                    })
                };
                cvs.push(CvSlot::new(val));
            }
        }
        let ntmps = code.num_tmps as usize;
        let niters = code.num_iters as usize;
        let nfin = code.num_finally as usize;
        Frame {
            slots: FrameSlots::from_vecs(
                if ntmps == 0 {
                    Vec::new()
                } else {
                    vec![Value::Null; ntmps]
                },
                cvs,
            ),
            iters: if niters == 0 {
                Vec::new()
            } else {
                (0..niters).map(|_| None).collect()
            },
            fins: if nfin == 0 {
                Vec::new()
            } else {
                vec![FinState::None; nfin]
            },
            calls: Vec::with_capacity(4),
            call_info: std::cell::Cell::new(
                call_info::VARS_USED
                    | if symtab_attached { call_info::HAS_SYMBOL_TABLE } else { 0 }
                    // A script's frame has the rare state from the start,
                    // like its symbol-table entries above: the first
                    // generic access of a variable must not allocate
                    // (bug79881, `memory_get_usage()`).
                    | if add_names || !symtab_slots.is_empty() || !symtab_slots_of.is_null() {
                        call_info::COLD
                    } else {
                        0
                    },
            ),
            vars_store: vars,
            args: Vec::with_capacity(8),
            this: None,
            closure: None,
            statics: None,
            func: None,
            func_borrowed: false,
            ufn: None,
            code: CodeHandle::new(code),
            code_borrowed: false,
            scopes_borrowed: false,
            ip: 0,
            scope: None,
            called: None,
            ret: RetTarget::Discard,
            kind,
            is_ctor: false,
            cold: if !add_names && symtab_slots.is_empty() && symtab_slots_of.is_null() {
                None
            } else {
                Some(Box::new(FrameCold {
                    symtab_slots,
                    symtab_slots_of,
                    ..FrameCold::default()
                }))
            },
            builtin_name: None,
            magic_name: None,
            caller_strict: false,
            called_from_internal: false,
            observed: false,
            observer_hidden: false,
            direct: false,
            direct_argc: 0,
            released_direct: false,
            return_value: None,
        }
    }

    /// Attaches the symbol table to this frame on demand (`zend_attach_symbol_table`),
    /// populating it from the current CV slots.
    pub fn attach_symbol_table(&mut self) {
        if self.has_info(call_info::HAS_SYMBOL_TABLE) {
            return;
        }
        self.set_info(call_info::HAS_SYMBOL_TABLE, true);
        self.set_info(call_info::VARS_USED, true);
        let mut st = self.vars_store.borrow_mut();
        if st.names.is_empty() {
            st.names.share(&self.code);
            if st.slots.len() < self.code.cv_names.len() {
                st.slots.resize(self.code.cv_names.len(), Value::UNDEF);
            }
        }
        let mut symtab_slots = self
            .cold
            .as_mut()
            .map(|c| std::mem::take(&mut c.symtab_slots))
            .unwrap_or_default();
        symtab_slots.clear();
        for (i, name) in self.code.cv_names.iter().enumerate() {
            let slot = st.find_or_add_cv(i, name.as_bytes());
            record_slot(&mut symtab_slots, i, slot, self.code.cv_names.len());
            let slot = slot as usize;
            if slot < st.slots.len() {
                if let Some(val) = self.slots.cvs().get(i).and_then(CvSlot::get) {
                    st.slots[slot] = val.clone();
                }
            }
        }
        drop(st);
        let table = Rc::as_ptr(&self.vars_store);
        let cold = self.cold_mut();
        cold.symtab_slots = symtab_slots;
        cold.symtab_slots_of = table;
    }

    /// Undoes an [`Frame::attach_symbol_table`] that only a generic
    /// variable access needed (the place walk of `place.rs` works on the
    /// table's slots): the table's value of each compiled variable
    /// moves back into the CV slot (the table is authoritative while
    /// attached, as in [`Frame::sync_from_symbol_table`]) and the table
    /// keeps no duplicate handle, so later in-place writes see refcount 1
    /// and no write has to be mirrored. Variables the table holds that are
    /// not compiled variables stay in it. The next attach copies the CVs
    /// back in.
    pub fn detach_symbol_table(&mut self) {
        if !self.has_info(call_info::HAS_SYMBOL_TABLE) {
            return;
        }
        self.set_info(call_info::HAS_SYMBOL_TABLE, false);
        let (symtab_slots, symtab_slots_of) = symtab_map(&self.cold);
        self.set_info(call_info::VARS_USED, true);
        let valid = std::ptr::eq(symtab_slots_of, Rc::as_ptr(&self.vars_store));
        let mut st = self.vars_store.borrow_mut();
        for (i, name) in self.code.cv_names.iter().enumerate() {
            let Some(idx) = mapped_slot(symtab_slots, valid, &mut st, i, name) else {
                continue;
            };
            let Some(sv) = st.slots.get_mut(idx as usize) else {
                continue;
            };
            let val = sv.take();
            if let Some(cv) = self.slots.cvs_mut().get_mut(i) {
                if let Some(old) = cv.set(val) {
                    crate::gc::release_duplicate(old);
                }
            }
        }
    }

    /// Synchronizes CV slots from the attached symbol table (`zend_detach_symbol_table`).
    /// A CV already holding the slot's value (the same handle) is left as
    /// it is: most are, when the table is synchronised after each write.
    pub fn sync_from_symbol_table(&mut self) {
        if !self.has_info(call_info::HAS_SYMBOL_TABLE) {
            return;
        }
        let (symtab_slots, symtab_slots_of) = symtab_map(&self.cold);
        self.set_info(call_info::VARS_USED, true);
        let valid = std::ptr::eq(symtab_slots_of, Rc::as_ptr(&self.vars_store));
        let mut st = self.vars_store.borrow_mut();
        for (i, name) in self.code.cv_names.iter().enumerate() {
            if let Some(slot) = mapped_slot(symtab_slots, valid, &mut st, i, name) {
                let Some(cv) = self.slots.cvs_mut().get_mut(i) else {
                    continue;
                };
                let table = st.slots.get(slot as usize).and_then(Value::as_opt);
                match (cv.get(), table) {
                    (None, None) => continue,
                    (Some(a), Some(b)) if same_handle(a, b) => continue,
                    _ => {}
                }
                if let Some(old) = cv.set(table.cloned()) {
                    crate::gc::release_duplicate(old);
                }
            }
        }
    }

    /// Synchronizes all CV slots into the attached symbol table.
    pub fn sync_cvs_to_symtab(&self) {
        if !self.has_info(call_info::HAS_SYMBOL_TABLE) {
            return;
        }
        let (symtab_slots, symtab_slots_of) = symtab_map(&self.cold);
        self.set_info(call_info::VARS_USED, true);
        let valid = std::ptr::eq(symtab_slots_of, Rc::as_ptr(&self.vars_store));
        let mut st = self.vars_store.borrow_mut();
        for (i, name) in self.code.cv_names.iter().enumerate() {
            if let Some(slot) = mapped_slot(symtab_slots, valid, &mut st, i, name) {
                let slot = slot as usize;
                if slot < st.slots.len() {
                    // A CV that is `None` was never assigned in this frame
                    // (e.g. cleared by `clear_cv_for_symtab_slot` ahead of an
                    // in-place mutation of the shared slot); it must not wipe
                    // a live global slot that another frame still owns.
                    let Some(cv) = self.slots.cvs().get(i).and_then(CvSlot::get) else {
                        continue;
                    };
                    if st.slots[slot].as_opt().is_some_and(|t| same_handle(t, cv)) {
                        continue;
                    }
                    if let Some(old) =
                        (std::mem::replace(&mut st.slots[slot], cv.clone())).into_opt()
                    {
                        crate::gc::release_duplicate(old);
                    }
                }
            }
        }
    }

    /// Drops the duplicate handle held by the attached symbol table for `cv`
    /// before an in-place mutation of `self.slots.cvs_mut()[cv]`, so a value owned only by
    /// this variable sees refcount 1 (`is_unique_mutable` / `make_mut`).
    /// Call [`Frame::sync_cv_to_symtab`] once the mutation is complete.
    #[inline(always)]
    pub fn unsync_cv_from_symtab(&self, cv: u32) {
        if self.has_info(call_info::HAS_SYMBOL_TABLE) {
            self.unsync_cv_from_symtab_slow(cv);
        }
    }

    #[cold]
    #[inline(never)]
    fn unsync_cv_from_symtab_slow(&self, cv: u32) {
        if let Some(name) = self.code.cv_names.get(cv as usize) {
            let (symtab_slots, symtab_slots_of) = symtab_map(&self.cold);
            self.set_info(call_info::VARS_USED, true);
            let valid = std::ptr::eq(symtab_slots_of, Rc::as_ptr(&self.vars_store));
            let mut st = self.vars_store.borrow_mut();
            let idx = mapped_slot(symtab_slots, valid, &mut st, cv as usize, name);
            if let Some(idx) = idx {
                let idx = idx as usize;
                if idx < st.slots.len() {
                    if let Some(old) =
                        std::mem::replace(&mut st.slots[idx], Value::UNDEF).into_opt()
                    {
                        crate::gc::release_duplicate(old);
                    }
                }
            }
        }
    }

    /// Clears the CV slot mirroring `sym_idx` of `store` before an in-place
    /// mutation of `store.slots[sym_idx]` that will be followed by
    /// [`Frame::sync_from_symbol_table`].
    #[inline]
    pub fn clear_cv_for_symtab_slot(&mut self, store: &Rc<RefCell<VarStore>>, sym_idx: usize) {
        self.set_info(call_info::VARS_USED, true);
        if self.has_info(call_info::HAS_SYMBOL_TABLE) && Rc::ptr_eq(store, &self.vars_store) {
            let st = self.vars_store.borrow();
            if let Some(name) = st.names.get(sym_idx) {
                if self
                    .code
                    .cv_names
                    .get(sym_idx)
                    .is_some_and(|cv_name| cv_name.as_bytes() == name.as_bytes())
                {
                    if let Some(slot) = self.slots.cvs_mut().get_mut(sym_idx) {
                        if let Some(old) = slot.set(None) {
                            crate::gc::release_duplicate(old);
                        }
                    }
                } else if let Some(cv_idx) = self
                    .code
                    .cv_names
                    .iter()
                    .position(|cv_name| cv_name.as_bytes() == name.as_bytes())
                {
                    if let Some(slot) = self.slots.cvs_mut().get_mut(cv_idx) {
                        if let Some(old) = slot.set(None) {
                            crate::gc::release_duplicate(old);
                        }
                    }
                }
            }
        }
    }

    /// Synchronizes a single modified CV slot into the attached symbol table.
    #[inline(always)]
    pub fn sync_cv_to_symtab(&self, cv: u32, v: &Value) {
        if self.has_info(call_info::HAS_SYMBOL_TABLE) {
            self.sync_cv_to_symtab_slow(cv, v);
        }
    }

    /// Binds compiled variable `cv` to `v` (a reference): `Vm::cv_bind`'s
    /// store, for a caller that holds the frame already (the warm
    /// `global` bind, [`Vm::bind_global_cached`]), inline. `v` moves into
    /// the slot after an attached symbol table got its copy, and the old
    /// value is released last, as `Vm::cv_bind` releases it (a possible
    /// GC root out of line, anything else inline).
    #[inline(always)]
    #[allow(clippy::inline_always)] // the store of the warm `global` bind
    pub(crate) fn bind_cv(&mut self, cv: u32, v: Value) {
        let idx = cv as usize;
        if idx < self.slots.cvs().len() {
            self.sync_cv_to_symtab(cv, &v);
            if let Some(slot) = self.slots.cvs_mut().get_mut(idx) {
                let old = slot.set(Some(v));
                if matches!(
                    old.as_ref().map(|v| v.kind()),
                    Some(Kind::Array(_) | Kind::Object(_) | Kind::Reference(_))
                ) {
                    crate::exec::release_rooted(old);
                } else {
                    Value::release_opt(old);
                }
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn sync_cv_to_symtab_slow(&self, cv: u32, v: &Value) {
        if let Some(name) = self.code.cv_names.get(cv as usize) {
            let (symtab_slots, symtab_slots_of) = symtab_map(&self.cold);
            self.set_info(call_info::VARS_USED, true);
            let valid = std::ptr::eq(symtab_slots_of, Rc::as_ptr(&self.vars_store));
            let mut st = self.vars_store.borrow_mut();
            let idx = match mapped_slot(symtab_slots, valid, &mut st, cv as usize, name) {
                Some(i) => i,
                None => st.find_or_add(name.as_bytes()),
            };
            let idx = idx as usize;
            if let Some(slot) = st.slots.get_mut(idx) {
                // Every write of a compiled variable of an attached frame
                // (the top level of an included file, a function that used
                // `extract()`) comes here: a scalar is copied and the old
                // scalar forgotten inline, without the out-of-line
                // `Value::clone` and drop glue.
                if let Some(old) = slot.replace(crate::call::clone_value(v)) {
                    if old.ty_in(
                        php_runtime::tymask::UNDEF
                            | php_runtime::tymask::NULL
                            | php_runtime::tymask::BOOL
                            | php_runtime::tymask::LONG
                            | php_runtime::tymask::DOUBLE,
                    ) {
                        std::mem::forget(old);
                    } else {
                        crate::gc::release_duplicate(old);
                    }
                }
            }
        }
    }

    /// The slot index of compiled variable `cv`.
    #[inline(always)]
    pub fn cv_idx(&self, cv: u32) -> usize {
        cv as usize
    }

    /// Looks at compiled variable `cv` in place (php-src's `EX_VAR(cv)`):
    /// `read` gets the slot's value (`None` = undefined), and what it
    /// returns cannot borrow from it.
    #[inline(always)]
    #[allow(clippy::inline_always)]
    pub(crate) fn peek_cv<R>(&self, cv: u32, read: impl FnOnce(Option<&Value>) -> R) -> R {
        let idx = cv as usize;
        read(self.slots.cvs().get(idx).and_then(CvSlot::get))
    }

    /// `$cv[i]` looked up for a 64-bit integer index on a packed array:
    /// zero-overhead fast path avoiding `ArrayKey` conversion or hashing.
    #[inline(always)]
    pub(crate) fn peek_cv_dim_int(&self, cv: u32, i: i64) -> Option<Value> {
        let idx = cv as usize;
        let slot = self.slots.cvs().get(idx).and_then(CvSlot::get)?;
        let guard;
        let arr = match slot.kind() {
            Kind::Array(a) => a,
            Kind::Reference(r) => {
                guard = r.try_borrow()?;
                match guard.kind() {
                    Kind::Array(a) => a,
                    _ => return None,
                }
            }
            _ => return None,
        };
        let val = arr.get_packed(i)?;
        Some(val.deref())
    }

    /// The current line.
    pub fn line(&self) -> u32 {
        self.code.line(self.ip.saturating_sub(1))
    }
}

/// [`Frame::peek_cv`] on a mutably borrowed store: the panic
/// `RefCell::borrow` raises.
#[cold]
#[inline(never)]
#[track_caller]
#[allow(dead_code)]
fn store_mutably_borrowed() -> ! {
    panic!("already mutably borrowed: BorrowError")
}

/// An entry of the error handler stack.
#[derive(Debug, Clone)]
pub struct ErrorHandler {
    /// The callable (`Null` = none).
    pub callback: Value,
    /// The error types it handles.
    pub mask: i64,
}

/// Information about the last error (`error_get_last`).
#[derive(Debug, Clone)]
pub struct LastError {
    /// Type bits.
    pub level: i64,
    /// Message.
    pub message: Vec<u8>,
    /// File.
    pub file: ZStr,
    /// Line.
    pub line: u32,
}

/// A table whose every change is counted: anything borrowing it mutably
/// (an insert, a removal, a `retain()`) bumps [`Versioned::version`]
/// first, so a result worked out from it is reused while the version it
/// was made at is current. Reads go through `Deref` as they did on the
/// table itself.
#[derive(Debug, Default, Clone)]
pub struct Versioned<T> {
    inner: T,
    version: u64,
}

impl<T> Versioned<T> {
    /// A table at version 0.
    pub fn new(inner: T) -> Self {
        Self { inner, version: 0 }
    }

    /// The number of mutable borrows of the table so far.
    #[inline]
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }
}

impl<T> std::ops::Deref for Versioned<T> {
    type Target = T;
    #[inline]
    fn deref(&self) -> &T {
        &self.inner
    }
}

impl<T> std::ops::DerefMut for Versioned<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut T {
        self.version = self.version.wrapping_add(1);
        &mut self.inner
    }
}

/// The PHP virtual machine (one request).
pub struct Vm {
    /// Call frames.
    pub frames: FrameStack,
    /// Frees the thread's main VM stack when the VM goes, after its frames
    /// (whose blocks are on it): `shutdown_executor`'s
    /// `zend_vm_stack_destroy`, at the end of the request rather than of
    /// the thread.
    #[allow(dead_code)] // held for its drop
    pub(crate) main_stack_release: MainStackRelease,
    /// `EG(current_execute_data)` while a frame runs on C's ops
    /// (`zend_execute::execute_ex`); null otherwise.
    pub(crate) current_execute_data: *mut crate::vm_stack::ExecuteData,
    /// `EG(exception)` while a frame runs on C's ops: the throw a handler
    /// raised, taken by the loop (`zend_execute::execute_ex`).
    pub(crate) eg_exception: Option<Throw>,
    /// `EG(vm_stack)` while frames run on C's ops (`zend_execute`).
    pub(crate) vm_stack: *mut crate::vm_stack::VmStack,
    /// The old frames' count when the C-ops main script began: an old frame
    /// above it (a constant expression, an attribute being instantiated)
    /// is more recent than the frames on C's ops.
    pub(crate) zend_old_base: usize,
    /// `EG(fake_scope)`: the scope an internal function acts in while the
    /// innermost user code is on C's ops (reflection's property access).
    pub(crate) fake_scope: Option<Option<std::rc::Rc<crate::class::Class>>>,
    /// The main script's frame while it runs on C's ops (null otherwise):
    /// its compiled variables are handed to the global table while code
    /// on the old ops runs ([`crate::zend_execute::main_detach`]).
    pub(crate) zend_main: *mut crate::vm_stack::ExecuteData,
    /// How many calls into the old ops have the main script's variables
    /// handed to the global table ([`Vm::zend_set_main_detached`]).
    pub(crate) zend_main_detached: u32,
    /// The object and offset of the last `ZEND_FETCH_DIM_W` on C's ops that
    /// ended at an object's dimension (its result a handler's value, not a
    /// slot): where `ZEND_ASSIGN_REF` then binds through `write_dimension`.
    pub(crate) zend_dim_obj: Option<(php_runtime::Obj, Value)>,
    /// The frame a delegated generator on C's ops links to when it runs:
    /// the innermost delegating generator's frame (`execute_fake`'s
    /// resolution, `zend_generator_check_placeholder_frame`), null for the
    /// resumer.
    pub(crate) zend_gen_link: *mut crate::vm_stack::ExecuteData,
    /// Per `gen_lend_chain` under way: the frames on C's ops of the
    /// delegating generators it linked (unlinked by `gen_return_chain`), by
    /// pointer: no handle on the generators (the collector sees them
    /// through the frames).
    pub(crate) zend_lent: Vec<Vec<*mut crate::vm_stack::ExecuteData>>,
    /// Object handles native code holds across a call that may suspend a
    /// fiber (a generator being resumed, a delegated iterator taken out of
    /// its generator), as uncounted aliases of those counted handles: a
    /// suspended fiber's traversal reports them (php-src keeps these in
    /// frames, `zend_fiber_object_gc`).
    pub(crate) gc_aliases: Vec<usize>,
    /// Freed [`crate::zend_execute::MagicCallRec`]s awaiting reuse (a
    /// `__call` trampoline's record): a magic call's record is recycled here
    /// instead of freed, so a steady run of magic calls allocates it once.
    /// Capped (the records are small); beyond the cap they are freed.
    pub(crate) magic_rec_pool: Vec<Box<crate::zend_execute::MagicCallRec>>,
    /// An include from code on C's ops is being set up (`zend_include`).
    pub(crate) zend_including: bool,
    /// The unit, source and path of the file that include read, for its
    /// compilation to C's ops.
    pub(crate) zend_include_src: Option<(
        std::rc::Rc<crate::compiler::CompiledUnit>,
        std::rc::Rc<[u8]>,
        ZStr,
    )>,
    /// The caller's `strict_types` for the C-ops function `call_function`
    /// is entering (`ZEND_ARG_USES_STRICT_TYPES()` of its `RECV`s).
    pub(crate) zend_entry_strict: bool,
    /// The argument slots of the internal call on C's ops being made, and
    /// their count: the builtin protocol writes its arguments there once
    /// coerced (C's ZPP converts them in the frame), so a backtrace reads
    /// what the handler reads ([`Vm::mirror_icall_args`]).
    pub(crate) icall_mirror: (*mut Value, usize, *const crate::func::Builtin),
    /// A frameless call running bare (`ZEND_FRAMELESS_ICALL_*`: no frame of
    /// its own, as C runs it): the function, the old frames' depth when it
    /// began (it is the innermost while the depth is unchanged), and its
    /// arguments, for `get_active_function_name()` and its arguments in an
    /// error's origin.
    pub(crate) zend_bare_icall: (*const crate::func::Builtin, usize, *const Value, usize),
    /// The object iterations of `foreach` loops on C's ops
    /// (`EG(ht_iterators)`): a loop's object holds its index in `u2`
    /// (`Z_FE_ITER`).
    pub(crate) zend_fe_iters: Vec<Option<crate::vm::ForeachIter>>,
    /// The calls from frames on C's ops into user functions on the old ops
    /// still running: the old frames' count when each began (the index of
    /// its first frame) and the frame on C's ops that made it. Errors and
    /// backtraces in the old frames go on into C's frames there.
    pub(crate) zend_bridges: Vec<(usize, *mut crate::vm_stack::ExecuteData)>,
    /// The context of an include a function on C's ops makes and the old
    /// ops run: the function's symbol table, `$this`, scope and called
    /// scope, which the next include frame takes
    /// (`Vm::push_include_frame`) instead of the frame below's.
    pub(crate) zend_include_ctx: Option<crate::zend_execute::ZendIncludeCtx>,
    /// The value of such an include that ran nothing.
    pub(crate) zend_include_value: Option<Value>,
    /// The internal functions called on C's ops, their `zend_function`
    /// records by lower-case name.
    pub(crate) zend_internal_functions:
        std::collections::HashMap<Vec<u8>, Box<crate::zend_execute::InternalFunction>>,
    /// Functions by lower-case name (`EG(function_table)`). A [`NameMap`],
    /// like php-src's tables hashed with the unseeded
    /// `zend_inline_hash_func`; nothing depends on its iteration order
    /// (declaration order is kept where it is observable).
    pub functions: NameMap<Func>,
    /// Classes by lower-case name (`EG(class_table)`, a [`NameMap`]).
    /// Every change to it is counted ([`Versioned`]).
    pub classes: Versioned<NameMap<Rc<Class>>>,
    /// Class declaration order (lower-case names) for `get_declared_classes`.
    /// Every change to it is counted ([`Versioned`]).
    pub class_order: Versioned<Vec<ZStr>>,
    /// The last lists `get_declared_classes()`, `get_declared_interfaces()`
    /// and `get_declared_traits()` returned, with the versions of
    /// [`Vm::classes`] and [`Vm::class_order`] they were made from.
    pub(crate) declared_lists: [Option<(u64, u64, Value)>; 3],
    /// Constants by name (`EG(zend_constants)`, a [`NameMap`]).
    pub constants: NameMap<Value>,
    /// User-defined constant names in definition order.
    pub user_constants: Vec<ZStr>,
    /// The global variable table.
    pub globals: Rc<RefCell<VarStore>>,
    /// INI settings.
    pub ini: IniRegistry,
    /// Complete startup configuration supplied by the SAPI, if available.
    pub(crate) configuration: Option<php_support::ini::IniMap>,
    /// Output buffering stack.
    pub output: OutputStack<Value>,
    /// Standard output.
    pub stdout: Box<dyn Write>,
    /// `error_reporting`.
    pub error_reporting: i64,
    /// User error handlers.
    pub error_handlers: Vec<ErrorHandler>,
    /// User exception handlers.
    pub exception_handlers: Vec<Value>,
    /// Included files (resolved paths), in order.
    pub included: Vec<ZStr>,
    /// Set of included files (`EG(included_files)`), probed by every
    /// `include_once`/`require_once`: hashed with [`FxHasher`], as the
    /// VM's name tables are, not `SipHash` (paths are the request's own,
    /// not chosen keys an attacker can collide).
    ///
    /// [`FxHasher`]: rustc_hash::FxHasher
    pub included_set: HashSet<ZStr, rustc_hash::FxBuildHasher>,
    /// The VM's own script cache, used when no script-cache extension
    /// hooks includes: every file included while it was compiled is kept
    /// with the file's stat stamp, so re-including it (same request, or
    /// a later one on a persistent VM) skips the open, read, lex and
    /// compile until the file changes.
    pub(crate) script_cache: HashMap<ZStr, crate::include::CachedScript, rustc_hash::FxBuildHasher>,
    /// Registered class loaders, in call order
    /// (`zend_class_autoload_functions`).
    pub autoloaders: Vec<ClassLoader>,
    /// Classes currently being autoloaded.
    pub autoloading: HashSet<ZStr>,
    /// How many old frames there were as each autoload under way began
    /// (`zend_lookup_class_ex` clears `EG(filename_override)` for the
    /// autoload, whichever interpreter its loaders run on).
    pub(crate) autoload_depths: Vec<usize>,
    /// The dummy call frames of `ReflectionAttribute::newInstance()`
    /// (`zend_get_attribute_object`): the index of the builtin frame and
    /// the attribute's file and line, which calls made from it report as
    /// their call site.
    pub attribute_call_sites: Vec<(usize, ZStr, u32)>,
    /// Exit status.
    pub exit_status: i32,
    /// Shutdown functions.
    pub shutdown_functions: Vec<(Value, Vec<Value>)>,
    /// The last error.
    pub last_error: Option<LastError>,
    /// `EG(last_fatal_error_backtrace)`: the stack recorded for the last
    /// fatal error under `fatal_error_backtraces` (cleared by every error).
    pub last_fatal_error_backtrace: Option<php_runtime::ZArray>,
    /// `EG(active)`: false once the executor has shut down
    /// (`shutdown_executor()`, see [`Vm::ini_deactivate`]) and in a VM
    /// that only judges INI values between requests. A fatal error then
    /// records and prints no backtrace (GHSA-2fjv-p558-g82m), and a
    /// `php_error_docref()` origin is `PHP Request Shutdown` (or `Unknown`
    /// before the first request).
    pub executor_active: bool,
    /// `zend_memory_usage(true)` when the request's accounting ended: what
    /// the request still holds while [`Vm::ini_deactivate`] restores the
    /// memory limits (C frees the last error message only after that).
    pub(crate) end_usage: usize,
    /// `EG_FLAGS_IN_SHUTDOWN`: `php_request_shutdown()` has begun (the
    /// shutdown functions, destructors, extension shutdowns and resource
    /// closing that follow). A docref error raised then with no function
    /// running comes from "PHP Request Shutdown".
    pub request_ending: bool,
    /// Exceptions/bailouts raised inside runtime callbacks.
    pub pending_throw: Option<Throw>,
    /// The last user output handler call threw (`retval` UNDEF), even if
    /// the user exception handler took the exception at shutdown.
    pub(crate) output_handler_threw: bool,
    /// The main script path.
    pub script_path: ZStr,
    /// `SG(request_info)`: the request as the SAPI describes it.
    pub request_info: php_sapi::RequestInfo,
    /// Command line arguments.
    pub argv: Vec<ZStr>,
    /// Class declarations already bound (by address).
    pub bound_decls: HashMap<usize, Rc<Class>>,
    /// Compiled units that declare functions, closures, classes or
    /// attributed constants (Reflection finds closures here; preloading
    /// images them). Units declaring nothing are freed once run.
    pub units: Vec<Rc<CompiledUnit>>,
    /// `precision`.
    pub precision: i64,
    /// `serialize_precision`.
    pub serialize_precision: i64,
    /// Whether we are in shutdown.
    pub in_shutdown: bool,
    /// Nesting depth of user error handler calls.
    pub in_error_handler: u32,
    /// An op on C's ops goes on after an error handler threw, its
    /// exception pending as in `EG(exception)`: `zend_call_function` calls
    /// no user error handler meanwhile, so an error the op raises reaches
    /// none and is not displayed either, and the op's code after it sees
    /// the exception (`if (EG(exception))`) and stops.
    pub(crate) eg_exception_pending: Option<php_runtime::Obj>,
    /// Set just before reporting a message that `php_verror` already
    /// HTML-escaped (and may have given a docref link) under `html_errors`;
    /// consumed by the next report so the display does not escape it again.
    pub(crate) error_msg_html_ready: bool,
    /// A delayed `memory_limit` fatal is being reported
    /// (`zend_handle_delayed_oom`, heap `overflow` set): user output
    /// handlers do not run while its buffers are discarded.
    pub(crate) reporting_oom: bool,
    /// Builtin-specific state.
    pub ext: crate::builtins::ExtState,
    /// Anonymous class counter.
    pub anon_counter: u32,
    /// Depth of nested `execute` calls (stack protection).
    pub depth: u32,
    /// Strings already reported by `E_DEPRECATED` once-only notices.
    pub once_flags: HashSet<String>,
    /// Ticks functions.
    pub tick_functions: Vec<Value>,
    /// Extension interrupt handlers (run when the interrupt flag is set).
    pub interrupt_handlers: Vec<crate::interrupt::InterruptFn>,
    /// Handlers of deferred release work ([`crate::interrupt::request_release`]).
    pub release_handlers: Vec<crate::interrupt::InterruptFn>,
    /// Extension tick handlers (`php_add_tick_function`).
    pub tick_hooks: Vec<crate::interrupt::TickFn>,
    /// `register_tick_function()` entries.
    pub(crate) user_ticks: Vec<crate::interrupt::UserTick>,
    /// `EG(ticks_count)`.
    pub(crate) ticks_count: u32,
    /// `zend_fiber_switch_block()` depth.
    pub fiber_switch_block: u32,
    /// `EG(timeout_seconds)`.
    pub(crate) timeout_seconds: i64,
    /// Whether output has been flushed to the SAPI at least once.
    pub headers_sent: bool,
    /// First accepted response MIME type (`SG(sapi_headers).mimetype`).
    pub(crate) response_mimetype: Option<Vec<u8>>,
    /// Whether the SAPI still needs to supply its default content type.
    pub(crate) send_default_content_type: bool,
    /// Active non-CLI SAPI's header operation (`sapi_header_op`).
    pub response_header_hook: Option<crate::ext::ResponseHeaderFn>,
    /// Active non-CLI SAPI's `sapi_send_headers()` run with the VM at hand
    /// (`php_header()`): called when output first reaches the SAPI
    /// (`php_output_header`) and at request shutdown, before the CLI's own
    /// header state is marked sent; it runs the SAPI's
    /// `header_register_callback()` callable and sends its header list.
    /// Returning `false` disables output (a HEAD request).
    pub send_headers_hook: Option<crate::ext::SendHeadersFn>,
    /// Active non-CLI SAPI's `sapi_flush()`, run by the output layer after
    /// every write under `implicit_flush` / `ob_implicit_flush()`; the CLI
    /// flushes its stdout instead.
    pub sapi_flush_hook: Option<crate::ext::SapiFlushFn>,
    /// A SAPI running the execution timer itself (`zend_set_timeout` on a
    /// CPU-time clock, as `ITIMER_PROF` does): [`Vm::set_time_limit`] tells
    /// it the limit instead of arming the VM's wall-clock timer thread, and
    /// it reports expiry with [`crate::interrupt::sapi_timer_expired`].
    pub timer_hook: Option<crate::ext::TimerFn>,
    /// Observer of the SAPI's multipart parser (`php_rfc1867_callback`).
    pub rfc1867_callback: Option<crate::ext::Rfc1867Fn>,
    /// `SG(rfc1867_uploaded_files)`: the temporary files of this request's
    /// uploads, the only paths ext/standard's `is_uploaded_file()` and
    /// `move_uploaded_file()` accept. The multipart parser's caller (the
    /// SAPI, or `zend_test_handle_post_data()`) fills it and deletes the
    /// files still listed at request shutdown.
    pub rfc1867_uploaded_files: Vec<std::path::PathBuf>,
    /// Active web SAPI's request body parse for `request_parse_body()`
    /// ([`crate::ext::ParseBodyFn`]); `None` (the CLI) means the request
    /// has no content type.
    pub parse_body_hook: Option<crate::ext::ParseBodyFn>,
    /// Running fibers (innermost last).
    pub fibers: Vec<Obj>,
    /// Destination temporary of the builtin call in progress (fibers).
    pub pending_call_dst: Option<u32>,
    /// What a builtin the tape loop called threw (`exec::hot::THREW`),
    /// until `Vm::run` takes it.
    pub(crate) tape_throw: Option<Throw>,
    /// One more than the base of the nested execution whose base frame the
    /// tape is running from `Vm::run_base_on_tape` (0: none): that frame's
    /// plain return may end the execution on the tape
    /// ([`Vm::return_plain`], `exec::hot::BASE_RETURNED`).
    pub(crate) tape_base: usize,
    /// The value the base frame of a nested execution returned on the
    /// tape (`exec::hot::BASE_RETURNED`), until `Vm::run_base_on_tape`
    /// takes it.
    pub(crate) tape_base_value: Value,
    /// Set by `op_do_call_nodiscard` when it already reported a native
    /// function's deprecation (`call_builtin_impl` consumes it).
    pub(crate) builtin_deprecation_reported: bool,
    /// Names of registered extensions.
    pub loaded_extensions: Vec<String>,
    /// Request shutdown hooks of extensions.
    pub shutdown_hooks: Vec<fn(&mut Vm)>,
    /// Unix timestamp in seconds when the current request started
    /// (`(time_t)sapi_get_request_time()`).
    pub request_time: i64,
    /// Bailouts so far (fatal errors that end the script): a module's
    /// `RSHUTDOWN` that bails out ends the process (`zend_deactivate_modules`).
    pub bailouts: u32,
    /// Request startup hooks of extensions (`RINIT`).
    pub startup_hooks: Vec<fn(&mut Vm)>,
    /// Module startup hooks of extensions, run after registration.
    pub module_startup_hooks: Vec<fn(&mut Vm)>,
    /// Extension `on_modify` handlers by INI name (`ZEND_INI_MH`).
    pub ini_modify_hooks: HashMap<String, crate::ext::IniModifyFn>,
    /// `PHP_MINFO` callbacks by extension name.
    pub module_info: Vec<(String, crate::ext::ModuleInfoFn)>,
    /// Context of the running `read_dimension` hook.
    pub(crate) dim_ctx: crate::ext::DimensionCtx,
    /// Context of the running `read_property` hook.
    pub(crate) prop_ctx: crate::ext::PropCtx,
    /// Stage of the running INI `on_modify` handler.
    pub(crate) ini_stage: crate::ext::IniStage,
    /// Method name of the native `__call`/`__callStatic` being run.
    pub(crate) magic_call_name: Option<ZStr>,
    /// The `Closure` class, found once (the class table never replaces it).
    pub(crate) closure_cls: Option<Rc<Class>>,
    /// INI warnings raised while building the registry at startup (the
    /// SAPI reports them as "PHP Startup: ...").
    pub startup_diagnostics: Vec<php_support::Diagnostic>,
    /// INI warnings raised while the extensions registered their
    /// directives (`zend_register_ini_entries` in `MINIT`, e.g. an invalid
    /// quantity given with `-d`); the SAPI reports them once at startup.
    pub module_diagnostics: Vec<php_support::Diagnostic>,
    /// SAPI log sink for `log_errors` (`sapi_module.log_message`);
    /// `None` writes to stderr / the `error_log` file.
    pub log_hook: Option<Box<dyn FnMut(&[u8])>>,
    /// The value the main script `return`ed (a router's `false`).
    pub main_return: Value,
    /// Native stack address at the first execution (stack-limit checks).
    pub(crate) native_stack_base: usize,
    /// Size of the native stack the VM runs on.
    pub(crate) native_stack_size: usize,
    /// Cached `(zend.max_allowed_stack_size, zend.reserved_stack_size)`;
    /// both are `INI_SYSTEM`, so they never change after startup.
    pub(crate) stack_limit_ini: Option<(i64, usize)>,
    /// The native stack budget worked out for a stack size
    /// (`Vm::native_stack_exhausted`): `(size, budget)`.
    pub(crate) stack_budget: Option<(usize, usize)>,
    /// The nested-execution depth at which the native stack whose base is
    /// the second field overflowed (`Vm::execute`), for the request: a
    /// later execution as deep on that stack overflows too. php-src's
    /// frames are the same at the same depth, whichever path reached it
    /// (`stack_limit_008`: a `catch` block calls back as deep as the call
    /// that overflowed); ours are not (a frame resumed after a caught
    /// exception runs in `Vm::run`, not on the tape).
    pub(crate) stack_overflow_mark: Option<(u32, usize)>,
    /// `zend.max_allowed_stack_size` and `zend.reserved_stack_size` as set
    /// ([`Vm::stack_size_inis`]), read once.
    pub(crate) stack_size_inis: std::cell::Cell<Option<(i64, i64)>>,
    /// The OS thread's stack bounds as `crate::exec::os_thread_stack`
    /// first found them, read once: `pthread_getattr_np` re-reads
    /// `/proc/self/maps` (~20 syscalls, ~100us) and the bounds never change.
    pub(crate) os_thread_stack: std::cell::Cell<Option<(usize, usize)>>,
    /// Methods `Vm::call_method_by_name` found, by class and name (both
    /// held weakly: the addresses compared stay pinned, nothing is kept
    /// alive), replaced in turn.
    pub(crate) method_name_cache: Vec<(
        std::rc::Weak<crate::class::Class>,
        Box<str>,
        std::rc::Weak<crate::func::Method>,
    )>,
    /// The entry of `method_name_cache` replaced next.
    pub(crate) method_name_cache_next: usize,
    /// Internal reflection classes by the name `reflection::refl_class`
    /// was asked for (internal classes live as long as the VM).
    pub(crate) refl_classes: Vec<(Box<str>, Rc<Class>)>,
    /// The class the last `getAttributes($name, IS_INSTANCEOF)` filtered
    /// by, with the request it was found in (valid for the rest of that
    /// request: see `class::AttrClassCache`).
    pub(crate) attr_filter_class: Option<(u64, ZStr, std::rc::Weak<Class>)>,
    /// Reusable buffers of the call protocol (php-src keeps call frames and
    /// arguments on the VM stack; these pools avoid per-call mallocs).
    pub(crate) call_bufs: CallBufs,
    /// Named native output handlers (`ob_start('ob_gzhandler')`).
    pub output_handler_aliases: HashMap<ZStr, crate::ext::OutputHandlerAlias>,
    /// Module conflict checks, keyed by exact handler name.
    pub output_handler_conflicts: HashMap<ZStr, crate::ext::OutputHandlerConflictFn>,
    /// Request-setting refresh hooks for internal handlers.
    pub output_handler_hooks: HashMap<ZStr, crate::ext::OutputHandlerHookFn>,
    /// `include` opener hook.
    pub include_opener: Option<crate::ext::IncludeOpenerFn>,
    /// The include the opener hook is running (frame depth, kind, name):
    /// `php_verror` names `kind()` while the opline is on
    /// `ZEND_INCLUDE_OR_EVAL` and no function runs above it.
    pub(crate) including: Option<(usize, &'static str, ZStr)>,
    /// The `__call`/`__callStatic` frame entered with a `memory_limit`
    /// violation pending: backtraces show it as the trampoline it still is.
    pub(crate) trampoline_entry: Option<usize>,
    /// The compiled variable of the running function whose generic write
    /// walk works on a private one-slot table instead of the function's
    /// symbol table (see `Vm::with_cv_symtab`).
    pub(crate) cv_root: Option<crate::place::CvRoot>,
    /// The private table kept for the next [`Vm::cv_root`].
    pub(crate) cv_scratch: Option<Rc<RefCell<VarStore>>>,
    /// The resolution of the running builtin's callable argument, made by
    /// its parameter check, for `call_user_func[_array]()` to take.
    pub(crate) checked_callable: Option<(Value, PendingCall)>,
    /// Source filter hook.
    pub source_filter: Option<crate::ext::SourceFilterFn>,
    /// Which scripts the source filter may rewrite.
    pub source_filter_probe: Option<crate::ext::SourceFilterProbeFn>,
    /// Current mbstring encoding/substitution settings.
    pub(crate) script_encoding_provider: Option<crate::ext::ScriptEncodingFn>,
    /// Source ASTs retained with their original compile-time encoding semantics.
    pub(crate) parsed_sources: std::cell::RefCell<HashMap<ZStr, Rc<php_parser::Program>>>,
    /// The next file compile keeps its parse for the script cache's compile
    /// to C's ops ([`Vm::keep_next_parse_for_cache`]).
    pub(crate) keep_parse_for_cache: bool,
    /// Bumped whenever an internal function enters, leaves or changes in
    /// the function table: the key of [`Vm::zend_internal_lookup`]'s
    /// table.
    pub(crate) internal_fn_gen: u64,
    /// [`Vm::zend_internal_lookup`] as built at `internal_fn_gen`.
    pub(crate) internal_fn_lookup:
        std::cell::RefCell<Option<(u64, crate::zend_compile::InternalLookup)>>,
    /// Bumped whenever an internal class, or an alias of one, enters or
    /// leaves the class table: the key of the internal class names the
    /// script cache's compile to C's ops sees.
    pub(crate) internal_class_gen: u64,
    /// The lower-case names of the internal classes and their aliases as
    /// of `internal_class_gen`.
    pub(crate) internal_class_names: std::cell::RefCell<Option<(u64, InternalClassNames)>>,
    /// The parse a file compile kept for the script cache, by file name:
    /// what [`Vm::compile_zend_ops_for_cache`] compiles instead of parsing
    /// the source again.
    pub(crate) cache_parse: Option<(ZStr, Rc<php_parser::Program>)>,
    /// The parse of the code an `eval()` made from code on C's ops
    /// compiled (`Vm::op_include`): what its compile to C's ops takes
    /// instead of parsing it again.
    pub(crate) zend_eval_parse: Option<Rc<php_parser::Program>>,
    /// `#[\Deprecated]` suffixes (" since X, msg") of native functions,
    /// by lowercase name.
    pub builtin_deprecations: HashMap<ZStr, Vec<u8>>,
    /// Attributes of native functions and methods declared by stubs
    /// (`zend_add_function_attribute`), by lowercase `name` or
    /// `class::method`.
    pub builtin_attributes: HashMap<ZStr, Rc<Vec<crate::class::AttributeInfo>>>,
    /// Doc comments of native functions and methods exposed by stubs
    /// (`@genstubs-expose-comment-block`), keyed like
    /// [`Vm::builtin_attributes`].
    pub builtin_doc_comments: HashMap<ZStr, ZStr>,
    /// Class constants whose `#[\Deprecated]` notice is being built.
    pub(crate) const_deprecation_guard: HashSet<usize>,
    /// Attributes of user constants declared with `const` (by name).
    pub const_attributes: HashMap<ZStr, Rc<Vec<crate::class::AttributeInfo>>>,
    /// File that defined each user constant (`ReflectionConstant::getFileName`).
    pub const_files: HashMap<ZStr, ZStr>,
    /// `zend_constant.name` of user constants whose name differs from
    /// their `EG(zend_constants)` key (`define()` lowercases the key's
    /// namespace part only; GH-11423).
    pub const_names: HashMap<ZStr, ZStr>,
    /// Deprecated native constants: name → " since X, msg" suffix.
    pub deprecated_constants: HashMap<ZStr, Vec<u8>>,
    /// `(entries, sorted hashes)` of the names in `deprecated_constants`
    /// and `const_attributes`, rebuilt when their size changes (entries
    /// are only ever added).
    pub(crate) const_deprecation_filter: std::cell::RefCell<(usize, Vec<u64>)>,
    /// The constants the compiler substitutes (`zend_try_ct_eval_const`),
    /// keyed by the number of internal and deprecated constants it was
    /// built from (see [`Vm::ct_constants`]).
    pub(crate) ct_constants: Option<((usize, usize), crate::compiler::CtConstants)>,
    /// `ZEND_COMPILE_NO_BUILTINS`: compile every builtin call as a call
    /// instead of the dedicated opcodes and constants of
    /// `zend_try_compile_special_func()` (see [`Vm::special_builtins`]).
    /// Off by default, as in php-src.
    pub compile_no_builtins: bool,
    /// Shared empty code for builtin frames.
    pub empty_code: Rc<Code>,
    /// Shared empty variable store for builtin frames.
    pub empty_vars: Rc<RefCell<VarStore>>,
    /// Active `__get`/`__set`/`__isset`/`__unset` guards and the
    /// readonly reinitialization markers of a clone in progress
    /// ([`PropGuards`]).
    pub prop_guards: PropGuards,
    /// Request-local observer initialization and callback state.
    pub(crate) observer: crate::observer::ObserverState,
    /// `zend_set_user_opcode_handler()` hooks: Zend opcode name and the
    /// handler run before each such opcode compiled after registration.
    pub(crate) user_opcode_handlers: Vec<(&'static str, crate::observer::UserOpcodeHandler)>,
    /// Dropped last (fields drop in declaration order), after the units and
    /// class tables above: releases this thread's kept class links that
    /// only the dropped VM's scripts held.  Read by nothing: the guard
    /// works through its `Drop`.
    #[allow(dead_code)]
    pub(crate) linked_guard: crate::classlink::LinkedGuard,
}

impl std::fmt::Debug for Vm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vm")
            .field("frames", &self.frames.len())
            .finish_non_exhaustive()
    }
}

impl Vm {
    /// `zend_rebuild_symbol_table()` for native code that reads or writes
    /// the variables of frame `idx` by name (`extract()`, `compact()`,
    /// `$http_response_header`, `zend_set_local_var()`): attaches the
    /// frame's symbol table and copies its compiled variables into it.
    /// After writing, call [`Vm::sync_symbol_table_writes`].
    pub fn rebuild_symbol_table(&mut self, idx: usize) -> Option<Rc<RefCell<VarStore>>> {
        let f = self.frames.get_mut(idx)?;
        f.attach_symbol_table();
        f.sync_cvs_to_symtab();
        Some(f.vars().clone())
    }

    /// Refreshes the compiled variables of every frame attached to the global
    /// symbol table (the main script and top-level `include`/`eval` frames,
    /// which share it) after a write to it, as php-src's `IS_INDIRECT` slots
    /// would show the new value. Those frames form the bottom of the stack,
    /// so the walk stops at the first frame that is not one of them.
    ///
    /// The running frame is skipped: its compiled variables are live (a
    /// `foreach` value or a fast-path assignment writes them without
    /// mirroring the table), and callers that wrote the table refresh it
    /// themselves. Refreshing it here let `global $x` in an included file
    /// replace the loop variable with the table's stale copy.
    pub(crate) fn sync_global_frames(&mut self) {
        let globals = self.globals.clone();
        let running = self.frames.len().saturating_sub(1);
        for f in self
            .frames
            .iter_mut()
            .take(running)
            .take_while(|f| f.kind == FrameKind::Main || Rc::ptr_eq(&f.vars_store, &globals))
        {
            if f.has_info(call_info::HAS_SYMBOL_TABLE) {
                f.sync_from_symbol_table();
            }
        }
    }

    /// [`Vm::rebuild_symbol_table`] for the global symbol table (`&EG(symbol_table)`).
    pub fn rebuild_global_symbol_table(&mut self) -> Rc<RefCell<VarStore>> {
        self.attach_globals_symbol_table();
        self.globals.clone()
    }

    /// Makes writes that native code made to the symbol table `vars`
    /// visible to the compiled variables of every frame attached to it
    /// (php-src's attached tables hold `IS_INDIRECT` slots into the CVs).
    pub fn sync_symbol_table_writes(&mut self, vars: &Rc<RefCell<VarStore>>) {
        for f in &mut self.frames {
            if f.has_info(call_info::HAS_SYMBOL_TABLE) && Rc::ptr_eq(&f.vars_store, vars) {
                f.sync_from_symbol_table();
            }
        }
    }

    /// Whether the main script's frame is the newest frame of the global
    /// scope: no top-level `include` or `eval` runs above it (those frames
    /// share the global table and sit right above it, see
    /// [`Vm::sync_global_frames`]). Only then are the main frame's compiled
    /// variables the global variables' current values. php-src's symbol
    /// table points at the slots of the global-scope frame that is running
    /// (`zend_attach_symbol_table()` on entering an included file or an
    /// `eval`, `zend_detach_symbol_table()` on leaving it): while one runs,
    /// its variables are the current ones, mirrored into the table, and the
    /// main frame's are older until it resumes.
    #[inline]
    pub(crate) fn main_is_global_top(&self) -> bool {
        match self.frames.pooled(1) {
            Some(f) if self.frames.len() > 1 => {
                !std::ptr::eq(Rc::as_ptr(&f.vars_store), Rc::as_ptr(&self.globals))
            }
            _ => true,
        }
    }

    /// The index of the newest frame of the global scope: the main
    /// script's, or a top-level `include`/`eval` above it sharing the
    /// global table. Those frames form the bottom of the stack (see
    /// [`Vm::sync_global_frames`]). `None` when there is none.
    ///
    /// php-src has it at hand (the frame `EG(symbol_table)` is attached
    /// to); here the stack remembers the last walk's answer
    /// ([`FrameStack::hinted_global_top`], proven in O(1)) and walks only
    /// when that fails.
    #[inline]
    pub(crate) fn global_scope_top(&self) -> Option<usize> {
        if let Some((t, _)) = self.frames.hinted_global_top(Rc::as_ptr(&self.globals)) {
            return Some(t);
        }
        self.global_scope_top_walk()
    }

    /// [`Vm::global_scope_top`] by walking up from the bottom of the stack,
    /// its answer remembered for the next ([`FrameStack::remember_global_top`]).
    #[inline(never)]
    fn global_scope_top_walk(&self) -> Option<usize> {
        let top = self.global_scope_top_by_walk();
        self.frames.remember_global_top(top);
        top
    }

    /// The walk of [`Vm::global_scope_top_walk`].
    #[inline]
    fn global_scope_top_by_walk(&self) -> Option<usize> {
        let globals = Rc::as_ptr(&self.globals);
        let global = |f: &Frame| {
            f.kind == FrameKind::Main || std::ptr::eq(Rc::as_ptr(&f.vars_store), globals)
        };
        // The commonest stack: a function's frame right above the main
        // script's (two tests, where the walk below set up an iterator).
        if let (Some(main), Some(next)) = (self.frames.get(0), self.frames.get(1)) {
            if global(main) && !global(next) {
                return Some(0);
            }
        }
        self.frames
            .iter()
            .take_while(|f| global(f))
            .count()
            .checked_sub(1)
    }

    /// Attaches the global symbol table to the newest frame of the global
    /// scope ([`Vm::global_scope_top`]) if it is unattached, and syncs
    /// that frame's CV slots into `self.globals`, before the table is read
    /// or written by name.
    ///
    /// Only the newest one holds values the table may lack (a write of a
    /// fast path that is not mirrored): each frame below it synchronised
    /// its variables when it started the `include` or `eval` above it
    /// (`Vm::op_include`) and has not run since, so its compiled variables
    /// can only be older than the table. Copying the main frame's in here
    /// while a top-level `eval()` ran above it put the main script's old
    /// values back over the ones the `eval` had just written, which a
    /// function called from it then read through `$GLOBALS`.
    #[inline]
    pub(crate) fn attach_globals_symbol_table(&mut self) {
        let Some(top) = self.global_scope_top() else {
            return;
        };
        if let Some(f) = self.frames.get_mut(top) {
            if !f.has_info(call_info::HAS_SYMBOL_TABLE) {
                f.attach_symbol_table();
            }
            f.sync_cvs_to_symtab();
        }
    }

    /// `ZEND_BIND_STATIC` of static variable `idx` into variable `cv` of
    /// the current frame once the variable was initialised (the op's
    /// branch that binds the stored reference and jumps over the
    /// initialiser: `Op::BindStatic`'s `skip`), without the generic arm's
    /// handle copies: the reference from the function's store
    /// (`UserFunction::statics`, or a closure's own, `Frame::statics`),
    /// bound as `Vm::cv_bind` binds it. The tape runs it in place
    /// (`exec/tape.rs`, `run_vm_op`). `false`, having changed nothing,
    /// when the slot is not initialised yet (or its store is in use): the
    /// generic op runs.
    #[inline(never)]
    pub(crate) fn bind_static_cached(&mut self, cv: u32, idx: u32) -> bool {
        let r = {
            let Some(f) = self.frames.last() else {
                std::hint::cold_path();
                return false;
            };
            let found = match (&f.statics, f.ufunc()) {
                (Some(s), _) => s
                    .try_borrow()
                    .ok()
                    .and_then(|b| b.get(idx as usize).cloned().flatten()),
                (None, Some(uf)) => uf
                    .statics
                    .try_borrow()
                    .ok()
                    .and_then(|b| b.get(idx as usize).cloned().flatten()),
                (None, None) => None,
            };
            let Some(r) = found else {
                std::hint::cold_path();
                return false;
            };
            r
        };
        self.cv_bind(cv, Value::Reference(r));
        true
    }

    /// `ZEND_BIND_GLOBAL` of `global $name` (`lit`, the name's literal in
    /// the running code) into compiled variable `cv` of a function frame,
    /// when its run-time cache slot is warm (ref: `Zend/zend_vm_def.h`,
    /// `ZEND_BIND_GLOBAL`). The steps follow the handler's:
    ///
    /// 1. `CACHED_PTR(opline->extended_value)`: the statement's own
    ///    run-time cache slot (`Code::global_binds`, by the name literal,
    ///    filled by [`Vm::fill_global_bind`] after a slow bind), valid for
    ///    the global-scope op array it names.
    /// 2. `p->key == varname || zend_string_equal_content(...)`: for a
    ///    direct entry, the table slot still has that name (one word
    ///    compare when the two are the same handle, as php-src's interned
    ///    keys are: the fill makes the table's name the literal's interned
    ///    string).
    /// 3. `Z_ISREF_P(value)`: the slot already holds a reference (the cold
    ///    bind made it one, `ZVAL_MAKE_REF_EX`), bound as it is.
    /// 4. `ZVAL_REF(variable_ptr, ref)` with the old value released
    ///    (`Frame::bind_cv`, inline).
    ///
    /// php-src's global table holds, for each compiled variable of the
    /// attached global-scope frame (the main script's, or a top-level
    /// `include`/`eval` above it), an `IS_INDIRECT` slot pointing at that
    /// frame's own CV (`zend_attach_symbol_table`): the handler's
    /// `check_indirect` step (`Z_TYPE_P(value) == IS_INDIRECT` ->
    /// `value = Z_INDIRECT_P(value)`) makes the CV the value, so there is
    /// one store. Here the same holds of the newest global-scope frame
    /// ([`Vm::global_scope_top`], "the main frame"): its compiled variables
    /// are the current values of their names, the table's entries for them
    /// being, in effect, indirect. The generic bind
    /// ([`Vm::global_ref_lit`]) shows it: whatever the table's slot holds,
    /// a main-frame variable that is a reference is copied over it
    /// (`Frame::sync_cvs_to_symtab` when attached, the lazy tie of
    /// `Vm::global_slot_lazy_ref` otherwise) and is the reference bound. So
    /// for a name the main frame has as a compiled variable, step 3 reads
    /// that variable, through the cached indirection (the statement's
    /// slot: the main frame's op array's compiled variable of the name),
    /// and binds its reference without looking at the table's copy, the
    /// two stores never compared. Only a name the main frame has no
    /// variable of is read from the table's own slot (a direct entry, as
    /// php-src's dynamic globals). `false`, nothing changed, when the
    /// value is not a reference yet (the cold bind's `ZVAL_MAKE_REF_EX`) or
    /// any cached step misses: the generic bind runs.
    pub(crate) fn bind_global_cached(&mut self, cv: u32, lit: u32) -> bool {
        let r = {
            let Some(cur) = self.frames.last() else {
                std::hint::cold_path();
                return false;
            };
            // `CACHED_PTR(opline->extended_value)`: the statement's slot.
            let Some(slot) = cur
                .code
                .global_binds
                .get()
                .and_then(|s| s.get(lit as usize))
            else {
                std::hint::cold_path();
                return false;
            };
            // The newest global-scope frame, below the running one (a
            // `global` statement of the global scope itself, or one run
            // on a fiber's own stack, takes the generic bind): php-src's
            // attached frame, at hand as the stack remembers it
            // (`FrameStack::hinted_global_top`: one load and the two
            // frames' tests, no walk), its store the global table.
            let main = if let Some((top, main)) =
                self.frames.hinted_global_top(Rc::as_ptr(&self.globals))
            {
                if top + 1 >= self.frames.len() {
                    std::hint::cold_path();
                    return false;
                }
                main
            } else {
                std::hint::cold_path();
                let Some(top) = self.global_scope_top_walk() else {
                    return false;
                };
                if top + 1 >= self.frames.len() {
                    return false;
                }
                let Some(main) = self.frames.get(top) else {
                    return false;
                };
                if !Rc::ptr_eq(&main.vars_store, &self.globals) {
                    return false;
                }
                main
            };
            // The slot answers for one global-scope op array: the main
            // frame's must be it.
            if !std::ptr::eq(slot.code.get(), Rc::as_ptr(&main.code)) {
                std::hint::cold_path();
                return false;
            }
            // The table slot's indirection: the main frame's compiled
            // variable of the name (`NO_MAIN_CV`: a direct entry).
            let mi = slot.cv.get();
            if mi == NO_MAIN_CV {
                // A direct entry: the table's own slot.
                // `varname = Z_STR_P(GET_OP2_ZVAL_PTR(BP_VAR_R))`
                let Some(name) = cur.code.literals.get(lit as usize).and_then(Value::as_str) else {
                    std::hint::cold_path();
                    return false;
                };
                let idx = slot.idx.get() as usize;
                // `p->key == varname || (p->h == ZSTR_H(varname) &&
                // zend_string_equal_content(p->key, varname))`
                //
                // A read of the table without counting a borrow, as
                // php-src reads `EG(symbol_table)`: `Err` while it is
                // borrowed mutably.
                // SAFETY: `st` lives to the end of this block only, and
                // nothing in it can borrow the table mutably: it compares
                // the slot's name, reads its value and the running
                // frame's CV, and clones a reference handle (a count
                // increment); no value is released and no PHP code runs.
                // The bind that may release the CV's old value
                // (`Frame::bind_cv`) runs after the block.
                let Ok(st) = (unsafe { self.globals.try_borrow_unguarded() }) else {
                    std::hint::cold_path();
                    return false;
                };
                if st.names.get(idx).is_none_or(|key| key != name) {
                    std::hint::cold_path();
                    return false;
                }
                // `Z_ISREF_P(value)`: `ref = Z_REF_P(value)`.
                let Some(Kind::Reference(r)) =
                    st.slots.get(idx).and_then(Value::as_opt).map(Value::kind)
                else {
                    std::hint::cold_path();
                    return false;
                };
                if matches!(
                    cur.slots.cvs().get(cv as usize).and_then(CvSlot::get).map(Value::kind),
                    Some(Kind::Reference(m)) if PhpRef::ptr_eq(m, r)
                ) {
                    return true;
                }
                r.clone()
            } else {
                // `check_indirect`: `value = Z_INDIRECT_P(value)`, the
                // main frame's variable. The slot's op array is the main
                // frame's, whose variable of the name `mi` is: no other
                // proof, and no look at the table.
                let i = mi as usize;
                // `Z_ISREF_P(value)`: `ref = Z_REF_P(value)`.
                let Some(Kind::Reference(r)) = main
                    .slots
                    .cvs()
                    .get(i)
                    .and_then(CvSlot::get)
                    .map(Value::kind)
                else {
                    std::hint::cold_path();
                    return false;
                };
                // Re-`global` of a variable already bound in this frame
                // (a `global` statement inside a loop): the cv's slot
                // holds this very reference, so there is nothing to
                // re-bind. Without this, every iteration released its own
                // reference and bound a fresh handle of the same slot.
                if matches!(
                    cur.slots.cvs().get(cv as usize).and_then(CvSlot::get).map(Value::kind),
                    Some(Kind::Reference(m)) if PhpRef::ptr_eq(m, r)
                ) {
                    return true;
                }
                // `GC_ADDREF(ref)`
                r.clone()
            }
        };
        // `ZVAL_REF(variable_ptr, ref)`, the old value released: the
        // store inline, where `Vm::cv_bind` was a call.
        let Some(f) = self.frames.last_mut() else {
            // (Unreachable: the running frame was read above.)
            std::hint::cold_path();
            return false;
        };
        f.bind_cv(cv, Value::Reference(r));
        true
    }

    /// The hint [`Vm::global_ref_lit`] takes for `global $name` (`lit`,
    /// the name's literal in the running code): the global table's slot
    /// the statement's cache slot remembers, or `u32::MAX`.
    #[inline]
    pub(crate) fn global_bind_hint(&self, lit: u32) -> u32 {
        self.frames
            .last()
            .and_then(|f| f.code.global_binds.get())
            .and_then(|s| s.get(lit as usize))
            .map_or(u32::MAX, |s| s.idx.get())
    }

    /// Fills the run-time cache slot of `global $name` (`lit`, the name's
    /// literal in the running code) after the slow bind found the name in
    /// slot `idx` of the global table (php-src's `CACHE_PTR(...,
    /// (void*)(uintptr_t)(idx + 1))` in `ZEND_BIND_GLOBAL`): the newest
    /// global-scope frame's op array and its compiled variable of the
    /// name, or [`NO_MAIN_CV`] (the table slot is a direct entry), as
    /// `zend_attach_symbol_table` decides which entries become
    /// `IS_INDIRECT`. Nothing is filled when that frame is not below the
    /// running one (a `global` statement of the global scope itself, or
    /// on a fiber's own stack), or the slot is not named `name`: the next
    /// bind takes the slow path again. Out of line: a by-name search,
    /// once per statement and global-scope op array.
    ///
    /// The table slot's name becomes the literal's interned string when
    /// it is the same name in another string (`VarNames::adopt_interned`):
    /// the warm bind's test of a direct entry's name is then one pointer
    /// compare. Not when the table is borrowed.
    #[cold]
    #[inline(never)]
    pub(crate) fn fill_global_bind(&self, lit: u32, idx: u32) {
        let Some(top) = self.global_scope_top() else {
            return;
        };
        if top + 1 >= self.frames.len() {
            return;
        }
        let Some(main) = self.frames.get(top) else {
            return;
        };
        if !Rc::ptr_eq(&main.vars_store, &self.globals) {
            return;
        }
        let main_code = main.code.clone();
        let Some(cur) = self.frames.last() else {
            return;
        };
        let code = cur.code.clone();
        let Some(name) = code.literals.get(lit as usize).and_then(Value::as_str) else {
            return;
        };
        {
            let Ok(mut st) = self.globals.try_borrow_mut() else {
                return;
            };
            if st.names.get(idx as usize).is_none_or(|key| key != name) {
                return;
            }
            st.names.adopt_interned(idx as usize, name);
        }
        let slots = code.global_binds.get_or_init(|| {
            (0..code.literals.len())
                .map(|_| crate::opcode::GlobalBindSlot::default())
                .collect()
        });
        let Some(slot) = slots.get(lit as usize) else {
            return;
        };
        let mi = main_code.cv_named(name.as_bytes()).unwrap_or(NO_MAIN_CV);
        slot.set(idx, &main_code, mi);
    }
}

#[cfg(test)]
mod tests {
    use super::{Frame, FrameKind};
    use crate::opcode::{Code, OpArray};
    #[allow(unused_imports)]
    use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};
    use php_runtime::{Obj, PhpRef, Value, ZStr};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn frame_with(names: &[&str]) -> Frame {
        let code = OpArray {
            cv_names: names.iter().map(|n| ZStr::from(*n)).collect(),
            ..OpArray::default()
        };
        Frame::new(Code::new(code), FrameKind::Function)
    }

    fn as_int(s: Option<&Value>) -> Option<i64> {
        match s.map(Value::kind) {
            Some(Kind::Int(i)) => Some(*i),
            _ => None,
        }
    }

    #[test]
    fn peek_cv_reads_slots_in_place_without_holding_a_borrow() {
        let mut f = frame_with(&["a", "b"]);
        f.slots.cvs[0].set(Some(Value::Int(7)));
        assert_eq!(f.peek_cv(0, as_int), Some(7));
        // Undefined.
        assert!(f.peek_cv(1, |s| s.is_none()));
    }

    #[test]
    fn detach_symbol_table_moves_values_back_into_the_cvs() {
        use php_runtime::ZArray;
        let mut f = frame_with(&["a", "b", "c"]);
        let arr = ZArray::from_values([Value::Int(1)]);
        f.slots.cvs[0].set(Some(Value::Array(arr.clone())));
        f.slots.cvs[1].set(Some(Value::Int(2)));
        f.attach_symbol_table();
        // Attached: the table holds a second handle of the array.
        assert_eq!(arr.refcount(), 3);
        // A write through the table (`write_place` on its slot) ...
        f.vars().borrow_mut().slots[1] = Value::Int(5);
        // ... and a variable only the table has.
        let extra = f.vars().borrow_mut().find_or_add(b"extra");
        f.vars().borrow_mut().slots[extra as usize] = Value::Int(9);
        f.detach_symbol_table();
        assert!(!f.has_info(super::call_info::HAS_SYMBOL_TABLE));
        // The table's values moved into the CVs; it keeps no duplicate.
        assert_eq!(arr.refcount(), 2);
        assert_eq!(as_int(f.slots.cvs[1].get()), Some(5));
        assert!(f.slots.cvs[2].is_none());
        let st = f.vars().borrow();
        assert!(st.slots[..3].iter().all(Value::is_undef));
        assert_eq!(st.slots[extra as usize].as_int(), Some(9));
        drop(st);
        // Detaching again is a no-op; attaching copies the CVs back in.
        f.detach_symbol_table();
        f.attach_symbol_table();
        assert_eq!(f.vars().borrow().slots[1].as_int(), Some(5));
    }

    #[test]
    fn find_cv_uses_the_position_when_the_names_line_up() {
        let f = frame_with(&["a", "b"]);
        let mut st = f.vars().borrow_mut();
        assert_eq!(st.find_cv(1, b"b"), Some(1));
        // Not at that position: looked up by name.
        assert_eq!(st.find_cv(0, b"b"), Some(1));
        assert_eq!(st.find_cv(0, b"zz"), None);
        assert_eq!(st.find_or_add_cv(5, b"zz"), 2);
    }

    #[test]
    fn peek_cv_clones_share_the_string() {
        let mut f = frame_with(&["s"]);
        f.slots.cvs[0].set(Some(Value::Str(ZStr::from("abc"))));
        let v = f.peek_cv(0, |slot: Option<&Value>| slot.cloned());
        assert!(
            matches!(&v.as_ref().map(Value::kind), Some(Kind::Str(s)) if s.as_bytes() == b"abc")
        );
        // The slot still holds its value.
        assert!(f.peek_cv(0, |s| matches!(s.map(Value::kind), Some(Kind::Str(_)))));
    }

    #[test]
    fn the_remembered_global_top_is_proven_and_forgotten_on_pushes() {
        let empty = Code::new(OpArray::default());
        let globals = Rc::new(RefCell::new(super::VarStore::default()));
        let g = Rc::as_ptr(&globals);
        let global_frame = |kind| Frame::with_vars(empty.clone(), kind, globals.clone(), None);
        let top = |s: &super::FrameStack| s.hinted_global_top(g).map(|(t, _)| t);

        let mut stack = super::FrameStack::new();
        stack.push(global_frame(FrameKind::Main));
        stack.push(global_frame(FrameKind::Include));
        stack.push(frame_with(&["a"]));
        // Nothing remembered yet.
        assert_eq!(top(&stack), None);
        stack.remember_global_top(Some(1));
        assert_eq!(top(&stack), Some(1));
        // A frame above the remembered one that is of the global scope
        // disproves it: index 0 is not the newest.
        stack.remember_global_top(Some(0));
        assert_eq!(top(&stack), None);
        stack.remember_global_top(Some(1));
        // A function's frame released and taken off: still proven, the
        // remembered frame now the top one.
        stack.release_top(&empty);
        assert_eq!(top(&stack), Some(1));
        // A push forgets it (it may place a frame of the global scope).
        stack.push(global_frame(FrameKind::Include));
        assert_eq!(top(&stack), None);
        stack.remember_global_top(Some(2));
        assert_eq!(top(&stack), Some(2));
        // The global table replaced (the request reset): disproven.
        let other = Rc::new(RefCell::new(super::VarStore::default()));
        assert!(stack.hinted_global_top(Rc::as_ptr(&other)).is_none());
        // Moving live frames forgets it too.
        drop(stack.split_off(2));
        assert_eq!(top(&stack), None);
        stack.remember_global_top(Some(1));
        stack.clear();
        assert_eq!(top(&stack), None);
        // `None` remembered: nothing proven.
        stack.push(global_frame(FrameKind::Main));
        stack.remember_global_top(None);
        assert_eq!(top(&stack), None);
    }

    #[test]
    fn drop_pool_frees_released_frames_and_keeps_live_ones() {
        let empty = Code::new(OpArray::default());
        let mut stack = super::FrameStack::new();
        stack.push(frame_with(&["a"]));
        stack.push(frame_with(&["b"]));
        stack.push(frame_with(&["c"]));
        stack.release_top(&empty);
        stack.release_top(&empty);
        assert_eq!(stack.len(), 1);
        assert_eq!(stack.vec.len(), 3);
        let empty_vars = Rc::new(RefCell::new(super::VarStore::default()));
        stack.drop_pool(&empty_vars);
        assert_eq!(stack.len(), 1);
        assert_eq!(stack.vec.len(), 1);
        assert_eq!(stack.last().map(|f| f.code.cv_names.len()), Some(1));
        // Nothing pooled: nothing to free.
        stack.drop_pool(&empty_vars);
        assert_eq!(stack.vec.len(), 1);
    }

    #[test]
    fn clear_for_reuse_releases_every_value_and_keeps_slot_counts() {
        let mut f = frame_with(&["a", "b"]);
        let s = ZStr::from("a string held by the frame");
        f.slots.cvs[0].set(Some(Value::Str(s.clone())));
        f.slots.cvs[1].set(Some(Value::Int(3)));
        f.slots
            .edit_tmps_storage(|t| *t = vec![Value::Str(s.clone()), Value::Float(1.5)]);
        f.args.push(Value::Str(s.clone()));
        f.magic_name = Some(s.clone());
        assert_eq!(s.refcount(), 5);
        let empty = Code::new(OpArray::default());
        f.clear_for_reuse(&empty);
        assert_eq!(s.refcount(), 1);
        assert_eq!(f.slots.cvs().len(), 2);
        assert!(f.slots.cvs().iter().all(super::CvSlot::is_none));
        assert_eq!(f.slots.tmps().len(), 2);
        assert!(f.slots.tmps().iter().all(php_runtime::Value::is_null));
        assert!(f.args.is_empty());
        assert!(f.magic_name.is_none());
        assert!(Rc::ptr_eq(&f.code, &empty));
        // Recycling a recycled frame changes nothing.
        f.clear_for_reuse(&empty);
        assert_eq!(f.slots.cvs().len(), 2);
        assert!(Rc::ptr_eq(&f.code, &empty));
    }

    /// `release_returning` releases what `clear_for_reuse` does (it adds
    /// only the possible-root walk, which records nothing while the root
    /// buffer is protected, as in a fresh thread), and so does
    /// `release_top_returning` for the top frame, leaving the one below.
    #[test]
    fn release_returning_releases_like_clear_for_reuse() {
        let empty = Code::new(OpArray::default());
        let s = ZStr::from("a string held by the frame");
        let arr = php_runtime::ZArray::from_values(vec![Value::Int(1), Value::Str(s.clone())]);
        let mut f = frame_with(&["a", "b", "c"]);
        f.slots.cvs[0].set(Some(Value::Str(s.clone())));
        f.slots.cvs[1].set(Some(Value::Array(arr)));
        f.slots.cvs[2].set(Some(Value::Reference(PhpRef::new(Value::Int(2)))));
        f.slots
            .edit_tmps_storage(|t| *t = vec![Value::Str(s.clone())]);
        assert_eq!(s.refcount(), 4);
        f.release_returning(None, &empty);
        assert_eq!(s.refcount(), 1);
        assert_eq!(f.slots.cvs().len(), 3);
        assert!(f.slots.cvs().iter().all(super::CvSlot::is_none));
        assert!(f.slots.tmps().iter().all(php_runtime::Value::is_null));
        assert!(Rc::ptr_eq(&f.code, &empty));

        let mut stack = super::FrameStack::new();
        let mut below = frame_with(&["x"]);
        below.slots.cvs[0].set(Some(Value::Str(s.clone())));
        stack.push(below);
        let mut top = frame_with(&["y"]);
        top.slots.cvs[0].set(Some(Value::Str(s.clone())));
        stack.push(top);
        assert_eq!(s.refcount(), 3);
        stack.release_top_returning(&empty);
        assert_eq!(stack.len(), 1);
        assert_eq!(s.refcount(), 2);
        assert!(stack
            .last()
            .is_some_and(|f| f.slots.cvs()[0].get().is_some()));
        stack.release_top_returning(&empty);
        assert_eq!(stack.len(), 0);
        assert_eq!(s.refcount(), 1);
        // Nothing live: nothing to release.
        stack.release_top_returning(&empty);
        assert_eq!(stack.len(), 0);
    }

    /// `release_cv` releases one handle of each kind: the shared ones keep
    /// their value with one count less, the last ones free it.
    #[test]
    fn release_cv_releases_shared_and_last_handles() {
        let s = ZStr::from("a string held twice, not interned");
        super::release_cv(Value::Str(s.clone()));
        assert_eq!(s.refcount(), 1);
        let a = php_runtime::ZArray::from_values(vec![Value::Str(s.clone())]);
        assert_eq!(s.refcount(), 2);
        super::release_cv(Value::Array(a.clone()));
        assert_eq!(a.refcount(), 1);
        super::release_cv(Value::Array(a));
        assert_eq!(s.refcount(), 1);
        let r = PhpRef::new(Value::Str(s.clone()));
        super::release_cv(Value::Reference(r.clone()));
        assert_eq!(r.refcount(), 1);
        super::release_cv(Value::Reference(r));
        assert_eq!(s.refcount(), 1);
        let o = Obj::dummy("C");
        let w = o.clone();
        super::release_cv(Value::Object(o));
        assert_eq!(w.refcount(), 1);
        for v in [
            Value::Null,
            Value::Bool(true),
            Value::Int(3),
            Value::Float(0.5),
        ] {
            super::release_cv(v);
        }
    }

    fn user_function(code: Rc<Code>) -> Rc<crate::func::UserFunction> {
        Rc::new(crate::func::UserFunction {
            name: ZStr::from("f"),
            params: Vec::new(),
            required: 0,
            return_type: None,
            flags: 0,
            code,
            line_start: 1,
            line_end: 1,
            doc_comment: None,
            statics: std::cell::RefCell::new(Vec::new()),
            uses: Vec::new(),
            class_name: None,
            attributes: Vec::new(),
            hook_prop: None,
            call_shape: crate::func::CallShape::default(),
        })
    }

    /// `release_direct` marks the frame ready for the next call of the same
    /// function (`calls::ready_frame` then sets nothing up), in exactly
    /// the state `is_released_for` describes; any other readying or
    /// release clears the mark.
    #[test]
    fn release_direct_marks_the_frame_ready_for_the_same_function() {
        let empty = Code::new(OpArray::default());
        let code = Code::new(OpArray::default());
        let uf = user_function(code.clone());
        let other = user_function(Code::new(OpArray::default()));
        let mut f = Frame::new_pooled(empty.clone());
        f.reinit_for_call(&code, FrameKind::Function);
        drop(f.set_func(Some(crate::func::Func::User(uf.clone()))));
        assert!(!f.released_direct);
        // Only a frame the tape's protocol entered is released directly.
        assert!(!f.release_direct());
        assert!(!f.released_direct);
        f.direct = true;
        f.direct_argc = 1;
        f.set_ret(super::RetTarget::Tmp(0));
        f.ip = 3;
        assert!(f.release_direct());
        assert!(f.released_direct);
        assert!(f.is_released_for(&uf));
        assert!(!f.is_released_for(&other));
        f.reinit_same_call(&code, FrameKind::Function);
        assert!(!f.released_direct);
        f.direct = true;
        assert!(f.release_direct());
        assert!(f.released_direct);
        f.reinit_for_call(&code, FrameKind::Function);
        assert!(!f.released_direct);
        f.direct = true;
        assert!(f.release_direct());
        f.clear_for_reuse(&empty);
        assert!(!f.released_direct);
        f.reinit_for_call(&code, FrameKind::Function);
        drop(f.set_func(Some(crate::func::Func::User(uf.clone()))));
        f.direct = true;
        assert!(f.release_direct());
        f.reinit_for_builtin(&empty);
        assert!(!f.released_direct);
    }

    /// `release_returning` of a directly entered frame releases every
    /// variable in one pass (scalars, a string, a shared array, a shared
    /// reference, each released to its other holders' count) and the
    /// extra arguments (no temporary: see `release_plain`), and leaves the frame in the
    /// state `release_direct` leaves (`is_released_for`).
    #[test]
    fn release_returning_releases_a_direct_frame_in_one_pass() {
        let empty = Code::new(OpArray::default());
        let code = crate::opcode::Code::new(OpArray {
            cv_names: ["i", "f", "s", "a", "r", "u"]
                .iter()
                .map(|n| ZStr::from(*n))
                .collect(),
            num_tmps: 1,
            ..OpArray::default()
        });
        let uf = user_function(code.clone());
        let mut f = Frame::new_pooled(empty.clone());
        f.reinit_for_call(&code, FrameKind::Function);
        drop(f.set_func(Some(crate::func::Func::User(uf.clone()))));
        f.direct = true;
        f.direct_argc = 3;
        f.set_ret(super::RetTarget::Tmp(0));
        f.ip = 4;
        let s = ZStr::from("a string held by the frame");
        let arr = php_runtime::ZArray::from_values(vec![Value::Int(1), Value::Str(s.clone())]);
        let held = Value::Array(arr);
        let r = PhpRef::new(Value::Int(2));
        f.slots.cvs[0].set(Some(Value::Int(7)));
        f.slots.cvs[1].set(Some(Value::Float(1.5)));
        f.slots.cvs[2].set(Some(Value::Str(s.clone())));
        f.slots.cvs[3].set(Some(held.clone()));
        f.slots.cvs[4].set(Some(Value::Reference(r.clone())));
        // A scalar an op read in place: a return does not release
        // temporaries (`zend_leave_helper`), and it owns nothing.
        f.slots.tmps[0] = Value::Int(9);
        f.args.push(Value::Str(s.clone()));
        assert_eq!(s.refcount(), 4);
        assert_eq!(r.refcount(), 2);
        f.release_returning(None, &empty);
        assert_eq!(s.refcount(), 2, "the array keeps its element");
        assert_eq!(r.refcount(), 1);
        assert!(matches!(held.kind(), Kind::Array(a) if a.refcount() == 1));
        assert!(f.slots.cvs().iter().all(super::CvSlot::is_none));
        assert_eq!(f.slots.tmps()[0].as_int(), Some(9));
        assert!(f.args.is_empty());
        assert!(f.released_direct);
        assert!(f.is_released_for(&uf));
        drop(held);
        assert_eq!(s.refcount(), 1);
    }

    /// `release_cv_in_place` reads the tag byte of an `Option<Value>`: the
    /// undefined state and every scalar are not counted, the five handle
    /// variants are, and each is released to its other holders' count.
    #[test]
    fn release_cv_in_place_tests_the_tag_byte() {
        let s = ZStr::from("a counted string held by the test");
        let arr = php_runtime::ZArray::from_values(vec![Value::Int(1)]);
        let r = PhpRef::new(Value::Int(2));
        let mut slots: Vec<Value> = vec![
            Value::UNDEF,
            Value::Null,
            Value::Bool(true),
            Value::Bool(false),
            Value::Int(-1),
            Value::Float(0.5),
            Value::Str(s.clone()),
            Value::Array(arr.clone()),
            Value::Reference(r.clone()),
        ];
        let counted: Vec<bool> = slots.iter().map(Value::is_refcounted).collect();
        assert_eq!(
            counted,
            [false, false, false, false, false, false, true, true, true]
        );
        assert_eq!(s.refcount(), 2);
        assert_eq!(arr.refcount(), 2);
        assert_eq!(r.refcount(), 2);
        for slot in &mut slots {
            super::release_cv_in_place(slot);
        }
        assert!(slots.iter().all(Value::is_undef));
        assert_eq!(s.refcount(), 1);
        assert_eq!(arr.refcount(), 1);
        assert_eq!(r.refcount(), 1);
    }

    /// `release_cv_in_place` of handles that stay held elsewhere, released
    /// inline: a shared array is buffered as a possible root
    /// (`gc_check_possible_root`) exactly as the out-of-line release
    /// buffers it (`gc::possible_root` before the drop), once; the empty
    /// array's shared handle is neither buffered nor counted; a shared
    /// reference loses one count.
    #[test]
    fn release_cv_in_place_roots_shared_handles_inline() {
        let was = php_runtime::ref_roots::set_recording(true);
        let arr = php_runtime::ZArray::from_values(vec![Value::Int(1)]);
        let other = php_runtime::ZArray::from_values(vec![Value::Int(2)]);
        let empty = php_runtime::ZArray::new();
        let r = PhpRef::new(Value::Int(3));
        assert_eq!(arr.gc_root_mark(), 0);
        let mut slots: Vec<Value> = vec![
            Value::Array(arr.clone()),
            Value::Array(arr.clone()),
            Value::Array(empty.clone()),
            Value::Reference(r.clone()),
        ];
        for slot in &mut slots {
            super::release_cv_in_place(slot);
        }
        assert!(slots.iter().all(Value::is_undef));
        assert_eq!(arr.refcount(), 1);
        assert_ne!(arr.gc_root_mark(), 0, "buffered as a possible root");
        assert_eq!(r.refcount(), 1);
        // The out-of-line path's record of the same release.
        let held = Value::Array(other.clone());
        crate::gc::possible_root(&held);
        drop(held);
        assert_eq!(other.refcount(), 1);
        assert_ne!(other.gc_root_mark(), 0);
        assert_eq!(empty.gc_root_mark(), php_runtime::ZArray::GC_IMMUTABLE);
        drop((arr, other, empty));
        php_runtime::ref_roots::set_recording(was);
    }

    /// `release_cv_in_place` of a last handle: a string is freed where it
    /// is, an array (out of line, by the slot's address) releases its
    /// elements with it; the slot is left undefined either way.
    #[test]
    fn release_cv_in_place_releases_last_handles() {
        let held = ZStr::from("an element held by the test");
        let arr = php_runtime::ZArray::from_values(vec![Value::Str(held.clone())]);
        assert_eq!(held.refcount(), 2);
        let mut slots: Vec<Value> = vec![
            Value::Str(ZStr::from("the last handle of a string")),
            Value::Array(arr),
            Value::Int(7),
        ];
        for slot in &mut slots {
            super::release_cv_in_place(slot);
        }
        assert!(slots.iter().all(Value::is_undef));
        assert_eq!(held.refcount(), 1);
    }

    /// A return releases no temporary (`zend_leave_helper` has no loop
    /// over them): the plain release leaves the scalars an op read in
    /// place where they are, and passes the check of
    /// `debug_assert_tmps_released`.
    #[test]
    fn release_plain_leaves_scalar_temporaries() {
        let empty = Code::new(OpArray::default());
        let caller = Frame::new_pooled(empty.clone());
        let mut f = Frame::new_pooled(empty);
        f.slots.edit_tmps_storage(|v| {
            *v = vec![
                Value::Null,
                Value::Bool(true),
                Value::Int(3),
                Value::Float(0.5),
            ];
        });
        f.release_plain(&caller);
        assert_eq!(f.slots.tmps()[2].as_int(), Some(3));
    }

    /// A counted value left in a temporary at a return is a missing
    /// `FREE_OP`/`FREE`: debug builds panic naming it.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "T1 (Some(\"string\")) left in a temporary at the return")]
    fn release_plain_panics_on_a_counted_temporary() {
        let empty = Code::new(OpArray::default());
        let caller = Frame::new_pooled(empty.clone());
        let mut f = Frame::new_pooled(empty);
        f.slots.edit_tmps_storage(|v| {
            *v = vec![
                Value::Int(1),
                Value::Str(ZStr::from("a counted string left in a temporary")),
            ];
        });
        f.release_plain(&caller);
    }

    /// The plain release clears `call_info::HELD` once nothing it stands
    /// for is left, so the next plain return in the pooled frame tests the
    /// flags word alone; what the release does not empty (a `__call` name,
    /// static variables) keeps it set.
    #[test]
    fn release_plain_clears_held_when_nothing_is_left() {
        let empty = Code::new(OpArray::default());
        let caller = Frame::new_pooled(empty.clone());
        let mut f = Frame::new_pooled(empty.clone());
        *f.magic_name_mut() = Some(ZStr::from("missing"));
        assert!(f.has_info(super::call_info::HELD));
        f.release_plain(&caller);
        assert!(f.has_info(super::call_info::HELD), "the name is left");
        *f.magic_name_mut() = None;
        f.release_plain(&caller);
        assert!(!f.has_info(super::call_info::HELD));
        *f.statics_mut() = Some(Rc::new(RefCell::new(Vec::new())));
        f.release_plain(&caller);
        assert!(f.has_info(super::call_info::HELD), "the statics are left");
    }

    /// A frame a prepared call readied and never entered (the call turned
    /// back into a pending one) is marked released for that function when
    /// it keeps the function; with anything the readying left behind, or a
    /// function nothing else holds, it is released in full.
    #[test]
    fn release_unentered_marks_a_readied_frame_released_for_its_function() {
        let empty = Code::new(OpArray::default());
        let code = crate::opcode::Code::new(OpArray {
            cv_names: vec![ZStr::from("a"), ZStr::from("b")],
            num_tmps: 2,
            ..OpArray::default()
        });
        let uf = user_function(code.clone());
        let mut f = Frame::new_pooled(empty.clone());
        f.reinit_for_call(&code, FrameKind::Function);
        drop(f.set_func(Some(crate::func::Func::User(uf.clone()))));
        // An argument sent, then taken back by the turned-back call.
        f.slots.cvs[0].set(Some(Value::Int(1)));
        drop(f.slots.cvs[0].as_mut().take());
        f.release_unentered(&empty);
        assert!(f.released_direct);
        assert!(f.is_released_for(&uf));
        // A frame that went further than readying (a result target set):
        // the full release.
        f.reinit_same_call(&code, FrameKind::Function);
        f.set_ret(super::RetTarget::Tmp(1));
        let s = ZStr::from("held");
        f.slots.tmps[1] = Value::Str(s.clone());
        f.release_unentered(&empty);
        assert!(!f.released_direct);
        assert_eq!(f.ret, super::RetTarget::Discard);
        assert_eq!(s.refcount(), 1);
        // A function only the frame holds is let go.
        f.reinit_same_call(&code, FrameKind::Function);
        drop(uf);
        f.release_unentered(&empty);
        assert!(!f.released_direct);
        assert!(f.ufunc().is_none() && f.func.is_none());
        assert!(Rc::ptr_eq(&f.code, &empty));
    }

    #[test]
    fn clear_for_reuse_keeps_the_handles_of_a_function_held_elsewhere() {
        let empty = Code::new(OpArray::default());
        let code = Code::new(OpArray::default());
        let uf = user_function(code.clone());
        let mut f = Frame::new_pooled(empty.clone());
        f.reinit_for_call(&code, FrameKind::Function);
        drop(f.set_func(Some(crate::func::Func::User(uf.clone()))));
        f.clear_for_reuse(&empty);
        // Held by `uf` too: the frame keeps the function (one handle)
        // and its code.
        assert!(f.ufunc().is_some_and(|u| Rc::ptr_eq(u, &uf)));
        assert!(Rc::ptr_eq(&f.code, &code));
        assert_eq!(Rc::strong_count(&uf), 2);
        // Calling it again in the slot replaces nothing.
        f.reinit_same_call(&code, FrameKind::Function);
        assert!(Rc::ptr_eq(&f.code, &code));
        // Held by nothing else: the frame lets it go.
        drop(uf);
        f.clear_for_reuse(&empty);
        assert!(f.func.is_none() && f.ufunc().is_none());
        assert!(Rc::ptr_eq(&f.code, &empty));
        assert_eq!(Rc::strong_count(&code), 1);
    }

    #[test]
    fn a_kept_function_keeps_its_shared_names_and_another_code_replaces_them() {
        let empty = Code::new(OpArray::default());
        let named = |n: &str| {
            crate::opcode::Code::new(OpArray {
                cv_names: vec![ZStr::from(n)],
                ..OpArray::default()
            })
        };
        let code = named("a");
        let uf = user_function(code.clone());
        let mut f = Frame::new_pooled(empty.clone());
        f.reinit_for_call(&code, FrameKind::Function);
        drop(f.set_func(Some(crate::func::Func::User(uf.clone()))));
        // `code`, `uf.code` and `f.code`: the names are shared only by a
        // symbol table's attach.
        assert_eq!(Rc::strong_count(&code), 3);
        f.attach_symbol_table();
        assert_eq!(Rc::strong_count(&code), 4);
        f.clear_for_reuse(&empty);
        assert_eq!(Rc::strong_count(&code), 4);
        // The same function again: nothing to share anew.
        f.reinit_for_call(&code, FrameKind::Function);
        assert_eq!(Rc::strong_count(&code), 4);
        f.clear_for_reuse(&empty);
        // Another function of the same shape: its own names.
        let other = named("b");
        f.reinit_same_call(&other, FrameKind::Function);
        f.slots.cvs[0].set(Some(Value::Int(7)));
        f.attach_symbol_table();
        assert_eq!(
            f.vars().borrow().names.first().map(ZStr::as_bytes),
            Some(&b"b"[..])
        );
        assert_eq!(Rc::strong_count(&code), 2);
    }

    #[test]
    fn argument_records_are_lent_whole_and_the_pool_keeps_eight() {
        let code = Code::new(OpArray::default());
        let mut bufs = super::CallBufs::prewarmed(&code);
        let prewarmed = bufs.args_pool.len();
        assert_eq!(prewarmed, 4);
        assert!(bufs.args_spare.is_some());
        // Calls nested ten deep: the spare record, the prewarmed ones,
        // then new ones.
        let mut held: Vec<_> = (0..10).map(|_| bufs.take_args()).collect();
        assert!(bufs.args_spare.is_none());
        assert!(bufs.args_pool.is_empty());
        for a in &held {
            assert!(a.values.is_empty() && a.values.capacity() >= 8);
            assert!(a.passed.is_empty() && a.passed.capacity() >= 8);
        }
        // Back in the reverse order: the innermost call's record fills the
        // spare slot; the pool keeps eight.
        let innermost = held.last().map(|a| a.values.as_ptr());
        while let Some(a) = held.pop() {
            bufs.put_args(a);
        }
        assert_eq!(
            bufs.args_spare.as_ref().map(|a| a.values.as_ptr()),
            innermost
        );
        assert_eq!(bufs.args_pool.len(), super::ARGS_POOL);
        // A record goes back with the capacity it has.
        let mut a = bufs.take_args();
        a.values.push(Value::Int(1));
        a.passed.push(true);
        a.release_in_place();
        let ptr = a.values.as_ptr();
        bufs.put_args(a);
        assert_eq!(bufs.take_args().values.as_ptr(), ptr);
    }

    #[test]
    fn lent_call_buffers_go_home_and_nested_calls_take_pooled_ones() {
        let code = Code::new(OpArray::default());
        let mut bufs = super::CallBufs::prewarmed(&code);
        let pooled = bufs.values.len();
        // The first call borrows the lent pair.
        let outer = bufs.take_values();
        let outer_flags = bufs.take_passed();
        assert_eq!(outer.capacity(), 8);
        assert_eq!(bufs.lent_values.capacity(), 0);
        assert_eq!(bufs.values.len(), pooled);
        // A builtin called meanwhile (a callback's) takes a pooled pair.
        let inner = bufs.take_values();
        let inner_flags = bufs.take_passed();
        assert_eq!(bufs.values.len(), pooled - 1);
        assert_eq!(bufs.passed.len(), pooled - 1);
        // The inner one returns first, and goes home; the outer one then
        // finds home taken and goes to the pool.
        bufs.put_values(inner);
        bufs.put_passed(inner_flags);
        assert_eq!(bufs.lent_values.capacity(), 8);
        bufs.put_values(outer);
        bufs.put_passed(outer_flags);
        assert_eq!(bufs.values.len(), pooled);
        assert_eq!(bufs.passed.len(), pooled);
        // A vector a handler swapped for an empty one is not kept.
        let kept = bufs.take_values();
        bufs.put_values(Vec::new());
        assert_eq!(bufs.lent_values.capacity(), 0);
        assert_eq!(bufs.take_values().capacity(), 8);
        drop(kept);
        // Flags come back cleared.
        let mut flags = bufs.take_passed();
        flags.extend([true, false]);
        bufs.put_passed(flags);
        assert!(bufs.take_passed().is_empty());
    }

    #[test]
    fn clear_native_args_releases_every_argument_front_to_back() {
        let s = ZStr::from("a sent string");
        // (Not `ZArray::new()`: the empty array is one shared table, which
        // has a holder of its own.)
        let a = php_runtime::ZArray::from_values([Value::Int(1)]);
        let held = a.clone();
        let mut args = Vec::with_capacity(8);
        args.push(Value::Str(s.clone()));
        args.push(Value::Array(held));
        args.push(Value::Int(4));
        args.push(Value::UNDEF);
        assert_eq!(a.refcount(), 2);
        super::clear_native_args(&mut args);
        assert!(args.is_empty());
        assert_eq!(args.capacity(), 8);
        assert_eq!(s.refcount(), 1);
        assert_eq!(a.refcount(), 1);
        // The last handle of an array is released too.
        args.push(Value::Array(php_runtime::ZArray::new()));
        super::clear_native_args(&mut args);
        assert!(args.is_empty());
    }

    #[test]
    fn clear_arg_buffer_releases_extra_arguments_and_keeps_the_capacity() {
        let s = ZStr::from("an extra argument");
        let mut args = Vec::with_capacity(8);
        args.push(Value::UNDEF);
        args.push(Value::Str(s.clone()));
        args.push(Value::Int(4));
        assert_eq!(s.refcount(), 2);
        super::clear_arg_buffer(&mut args);
        assert!(args.is_empty());
        assert_eq!(args.capacity(), 8);
        assert_eq!(s.refcount(), 1);
        // An oversized buffer is let go.
        let mut big: Vec<Value> = Vec::with_capacity(512);
        big.push(Value::UNDEF);
        super::clear_arg_buffer(&mut big);
        assert!(big.is_empty());
        assert_eq!(big.capacity(), 0);
    }

    #[test]
    fn frame_stack_reuses_frames_in_place() {
        let code = Code::new(OpArray::default());
        let mut stack = super::FrameStack::new();
        let idx0 = stack.push_in_place(&code, FrameKind::Function);
        assert_eq!(idx0, 0);
        assert_eq!(stack.len(), 1);
        stack.release_top(&code);
        assert_eq!(stack.len(), 0);
        let idx1 = stack.push_in_place(&code, FrameKind::Function);
        assert_eq!(idx1, 0);
        assert_eq!(stack.len(), 1);
    }

    #[test]
    fn builtin_frames_reuse_pooled_frames_and_keep_the_pool_above() {
        let empty = Code::new(OpArray::default());
        let empty_vars = Rc::new(RefCell::new(super::VarStore::default()));
        let code = crate::opcode::Code::new(OpArray {
            cv_names: vec![ZStr::from("a"), ZStr::from("b")],
            num_tmps: 3,
            ..OpArray::default()
        });
        let mut stack = super::FrameStack::new();
        stack.push_in_place(&code, FrameKind::Function);
        stack.push_in_place(&code, FrameKind::Function);
        stack.release_top(&empty);
        stack.release_top(&empty);
        assert_eq!(stack.vec.len(), 2);
        let held = ZStr::from("this");
        {
            let f = stack.push_builtin(&empty, &empty_vars);
            assert_eq!(f.kind, FrameKind::Builtin);
            assert!(f.slots.cvs().is_empty() && f.slots.tmps().is_empty());
            assert!(Rc::ptr_eq(&f.code, &empty));
            assert!(f.ufunc().is_none());
            f.args.push(Value::Str(held.clone()));
        }
        assert_eq!(stack.len(), 1);
        stack.release_builtin_top(&empty, &empty_vars);
        assert_eq!(stack.len(), 0);
        assert_eq!(held.refcount(), 1);
        // The pooled frame above the builtin's is still there.
        assert_eq!(stack.vec.len(), 2);
        assert_eq!(stack.vec[1].slots.cvs().len(), 2);
        // A user call in the builtin's frame gets the right slots back.
        let idx = stack.push_in_place(&code, FrameKind::Function);
        assert_eq!(idx, 0);
        assert_eq!(stack.vec[0].slots.cvs().len(), 2);
        assert_eq!(stack.vec[0].slots.tmps().len(), 3);
    }

    #[test]
    fn a_frame_released_by_a_builtin_gets_its_own_variable_store() {
        let empty = Code::new(OpArray::default());
        let empty_vars = Rc::new(RefCell::new(super::VarStore::default()));
        let mut stack = super::FrameStack::new();
        // A fresh builtin frame shares `empty_vars`.
        assert!(Rc::ptr_eq(
            stack.push_builtin(&empty, &empty_vars).vars(),
            &empty_vars
        ));
        stack.release_builtin_top(&empty, &empty_vars);
        assert!(Rc::ptr_eq(&stack.vec[0].vars_store, &empty_vars));
        // A function without variables or temporaries passes the size
        // checks of `push_in_place` and must not write into the shared store.
        let code = Code::new(OpArray::default());
        stack.push_in_place(&code, FrameKind::Function);
        assert!(!Rc::ptr_eq(&stack.vec[0].vars_store, &empty_vars));
        assert_eq!(Rc::strong_count(&stack.vec[0].vars_store), 1);
    }

    #[test]
    fn a_released_builtin_frame_keeps_its_function_for_the_next_call() {
        use super::call_info;
        use crate::func::{Builtin, Func, Signature};
        let empty = Code::new(OpArray::default());
        let empty_vars = Rc::new(RefCell::new(super::VarStore::default()));
        let builtin = |name: &str| {
            Rc::new(Builtin::new(
                ZStr::from(name),
                Signature::default(),
                0,
                |_vm, _args| Ok(Value::Null),
            ))
        };
        let (f, g) = (builtin("f"), builtin("g"));
        let holds = |fr: &Frame, b: &Rc<Builtin>| matches!(&fr.func, Some(Func::Builtin(k)) if Rc::ptr_eq(k, b));
        let name = |fr: &Frame| fr.builtin_name.as_ref().map(|n| n.as_bytes().to_vec());
        let mut stack = super::FrameStack::new();
        // A new frame readied for `f`, named; released in one test.
        let fr = stack.push_builtin_for(&empty, &empty_vars, &f, true);
        assert!(holds(fr, &f));
        assert_eq!(name(fr), Some(b"f".to_vec()));
        fr.args.push(Value::Int(1));
        assert!(fr.release_builtin(&empty_vars));
        stack.pop_cleared_top();
        assert_eq!(stack.len(), 0);
        // Released, it keeps the function and the name, and no argument.
        let kept = &stack.vec[0];
        assert!(kept.has_info(call_info::BUILTIN_KEPT));
        assert!(kept.args.is_empty());
        assert!(holds(kept, &f));
        assert_eq!(name(kept), Some(b"f".to_vec()));
        // The next call of `f` takes them as they are.
        let count = Rc::strong_count(&f);
        let fr = stack.push_builtin_for(&empty, &empty_vars, &f, true);
        assert!(!fr.has_info(call_info::BUILTIN_KEPT));
        assert_eq!(Rc::strong_count(&f), count);
        assert_eq!(name(fr), Some(b"f".to_vec()));
        // Something only the full release takes (a `__call` name) sets
        // `HELD`: the release refuses the frame, and the full one empties
        // it, kept handles and all.
        *fr.magic_name_mut() = Some(ZStr::from("m"));
        assert!(fr.has_info(call_info::HELD));
        assert!(!fr.release_builtin(&empty_vars));
        stack.release_builtin_top(&empty, &empty_vars);
        let released = &stack.vec[0];
        assert!(!released.has_info(call_info::BUILTIN_KEPT | call_info::HELD));
        assert!(released.func.is_none() && released.builtin_name.is_none());
        assert!(released.magic_name.is_none());
        assert_eq!(Rc::strong_count(&f), count - 1);
        // Another builtin, unnamed, then `f` again: exchanged each time.
        let fr = stack.push_builtin_for(&empty, &empty_vars, &g, false);
        assert!(holds(fr, &g) && name(fr).is_none());
        assert!(fr.release_builtin(&empty_vars));
        stack.pop_cleared_top();
        let fr = stack.push_builtin_for(&empty, &empty_vars, &f, true);
        assert!(holds(fr, &f));
        assert_eq!(name(fr), Some(b"f".to_vec()));
        assert!(fr.release_builtin(&empty_vars));
        stack.pop_cleared_top();
        // A user call readied in the kept frame lets go of both, and gets
        // a variable store of its own.
        let count = Rc::strong_count(&f);
        let code = Code::new(OpArray::default());
        stack.push_in_place(&code, FrameKind::Function);
        let user = &stack.vec[0];
        assert!(!user.has_info(call_info::BUILTIN_KEPT));
        assert!(user.func.is_none() && user.builtin_name.is_none());
        assert_eq!(Rc::strong_count(&f), count - 1);
        assert!(!Rc::ptr_eq(&user.vars_store, &empty_vars));
    }

    #[test]
    fn drop_pool_gives_back_what_a_live_builtin_frame_kept() {
        let empty = Code::new(OpArray::default());
        let empty_vars = Rc::new(RefCell::new(super::VarStore::default()));
        let code = crate::opcode::Code::new(OpArray {
            cv_names: vec![ZStr::from("a")],
            num_tmps: 2,
            ..OpArray::default()
        });
        let mut stack = super::FrameStack::new();
        stack.push_in_place(&code, FrameKind::Function);
        stack.release_top(&empty);
        stack.push_builtin(&empty, &empty_vars);
        assert!(stack.vec[0].slots.tmps.capacity() > 0);
        stack.drop_pool(&empty_vars);
        let f = &stack.vec[0];
        assert_eq!(f.slots.tmps.capacity(), 0);
        assert_eq!(f.slots.cvs.capacity(), 0);
        assert!(Rc::ptr_eq(&f.vars_store, &empty_vars));
    }

    #[test]
    fn move_last_frame_transfers_ownership_once() {
        let code = Code::new(OpArray::default());
        let mut pool = vec![
            Frame::new_pooled(code.clone()),
            Frame::new_pooled(code.clone()),
        ];
        let mut stack: Vec<Frame> = Vec::new();
        let held = ZStr::from("held by the moved frame");
        pool[1]
            .slots
            .edit_tmps_storage(|t| t.push(Value::Str(held.clone())));
        pool[1].ip = 7;
        // The op array: this handle plus one per frame.
        assert_eq!(Rc::strong_count(&code), 3);
        assert!(super::move_last_frame(&mut pool, &mut stack));
        assert_eq!((pool.len(), stack.len()), (1, 1));
        assert_eq!(stack[0].ip, 7);
        assert!(
            matches!(stack[0].slots.tmps(), [v] if v.as_str().is_some_and(|s| s.as_bytes() == held.as_bytes()))
        );
        // Moved, not copied: one frame holds the string and the code.
        assert_eq!(held.refcount(), 2);
        assert_eq!(Rc::strong_count(&code), 3);
        // And back.
        assert!(super::move_last_frame(&mut stack, &mut pool));
        assert_eq!((pool.len(), stack.len()), (2, 0));
        assert_eq!(pool[1].ip, 7);
        assert_eq!(held.refcount(), 2);
        // An empty source moves nothing.
        assert!(!super::move_last_frame(&mut stack, &mut pool));
        assert_eq!((pool.len(), stack.len()), (2, 0));
        drop(pool);
        assert_eq!(held.refcount(), 1);
        assert_eq!(Rc::strong_count(&code), 1);
    }

    #[test]
    fn refill_with_reuses_the_buffer_and_fills_exactly_n() {
        let mut v: Vec<Value> = Vec::with_capacity(8);
        v.push(Value::Int(1));
        let p = v.as_ptr();
        super::refill_with(&mut v, 3, || Value::Null);
        assert_eq!(v.len(), 3);
        assert!(v.iter().all(Value::is_null));
        assert_eq!(v.as_ptr(), p);
        super::refill_with(&mut v, 0, || Value::Null);
        assert!(v.is_empty());
        assert_eq!(v.capacity(), 8);
        super::refill_with(&mut v, 20, || Value::Int(2));
        assert_eq!(v.len(), 20);
        assert!(v.iter().all(|x| matches!(x.kind(), Kind::Int(2))));
    }

    /// Two functions of different shapes alternating in one pooled frame
    /// (the next call at a depth calling another function): each entry
    /// cuts or grows the slot vectors to the code's counts, keeps their
    /// buffers, and finds every slot released; the variable names follow
    /// the code that attaches a table.
    #[test]
    fn reinit_for_call_fits_the_slots_of_alternating_functions() {
        let empty = Code::new(OpArray::default());
        let big = crate::opcode::Code::new(OpArray {
            cv_names: ["a", "b", "c", "d"].map(ZStr::from).to_vec(),
            num_tmps: 6,
            num_iters: 2,
            num_finally: 1,
            ..OpArray::default()
        });
        let small = crate::opcode::Code::new(OpArray {
            cv_names: vec![ZStr::from("x")],
            num_tmps: 2,
            ..OpArray::default()
        });
        let mut f = Frame::new_pooled(empty.clone());
        for round in 0..3 {
            f.reinit_for_call(&big, FrameKind::Function);
            assert_eq!(
                (
                    f.slots.cvs().len(),
                    f.slots.tmps().len(),
                    f.iters.len(),
                    f.fins.len()
                ),
                (4, 6, 2, 1)
            );
            assert!(f.slots_released());
            let tmps_at = f.slots.tmps.as_ptr();
            let s = ZStr::from(format!("v{round}").as_str());
            f.slots.tmps[5] = Value::Str(s.clone());
            f.slots.cvs[3].set(Some(Value::Str(s.clone())));
            f.attach_symbol_table();
            assert_eq!(
                f.vars()
                    .borrow()
                    .names
                    .iter()
                    .map(ZStr::as_bytes)
                    .collect::<Vec<_>>(),
                [&b"a"[..], b"b", b"c", b"d"]
            );
            f.clear_for_reuse(&empty);
            assert_eq!(s.refcount(), 1);
            assert!(f.slots_released());
            f.reinit_for_call(&small, FrameKind::Function);
            assert_eq!(
                (
                    f.slots.cvs().len(),
                    f.slots.tmps().len(),
                    f.iters.len(),
                    f.fins.len()
                ),
                (1, 2, 0, 0)
            );
            assert_eq!(f.slots.tmps.as_ptr(), tmps_at);
            assert!(f.slots_released());
            assert!(Rc::ptr_eq(&f.code, &small));
            {
                let vars = f.vars().borrow();
                assert!(vars.slots.is_empty() && vars.names.is_empty());
            }
            f.slots.cvs[0].set(Some(Value::Int(round)));
            f.attach_symbol_table();
            {
                let vars = f.vars().borrow();
                assert_eq!(vars.names.len(), 1);
                assert_eq!(vars.slots.len(), 1);
                assert_eq!(vars.slots[0].as_int(), Some(round));
            }
            f.clear_for_reuse(&empty);
        }
    }

    /// `ready_released_for` readies a frame the direct release of one
    /// function's call left for another function: the slot vectors fitted,
    /// the store without the previous code's names and slots, the code and
    /// both handles exchanged, the other function's handles released; the
    /// frame is then as that function's own release leaves it.
    /// A changed callee's readying borrows its code from the function
    /// (stage 3.2): the code's count does not move, a change of `func`
    /// makes the code owned again before the function can go, and a frame
    /// dropped with a borrowed code releases nothing of it.
    #[test]
    fn borrowed_code_follows_the_function() {
        let empty = Code::new(OpArray::default());
        let code_a = Code::new(OpArray::default());
        let code_b = Code::new(OpArray::default());
        let ua = user_function(code_a.clone());
        let ub = user_function(code_b.clone());
        let mut f = Frame::new_pooled(empty.clone());
        f.reinit_for_call(&code_a, FrameKind::Function);
        drop(f.set_func(Some(crate::func::Func::User(ua.clone()))));
        f.direct = true;
        assert!(f.release_direct());
        let (a0, b0) = (Rc::strong_count(&code_a), Rc::strong_count(&code_b));
        assert!(f.ready_released_for(&ub));
        assert!(Rc::ptr_eq(&f.code, &code_b));
        // The code is borrowed: only the frame's old code was released.
        assert_eq!(Rc::strong_count(&code_b), b0);
        assert_eq!(Rc::strong_count(&code_a), a0 - 1);
        // `func` changes otherwise: the code becomes the frame's own.
        drop(f.set_func(None));
        assert_eq!(Rc::strong_count(&code_b), b0 + 1);
        drop(ub);
        assert!(Rc::ptr_eq(&f.code, &code_b));
        // Borrowed again from a function that outlives the frame (as the
        // function table outlives every frame: `borrows_func`), the
        // function borrowed too: its count does not move, and the frame's
        // drop releases neither handle.
        let uc = user_function(code_b.clone());
        f.direct = false;
        f.released_direct = true;
        let before = Rc::strong_count(&code_b);
        let uc0 = Rc::strong_count(&uc);
        assert!(f.ready_released_for(&uc));
        assert!(f.func_borrowed && f.code_borrowed);
        assert_eq!(Rc::strong_count(&uc), uc0);
        assert_eq!(Rc::strong_count(&code_b), before - 1);
        drop(f);
        assert_eq!(Rc::strong_count(&uc), uc0);
        assert_eq!(Rc::strong_count(&code_b), before - 1);
        drop(uc);
        assert_eq!(Rc::strong_count(&code_b), before - 2);
        drop(ua);
        assert_eq!(Rc::strong_count(&code_a), 1);
    }

    /// A declared function's handle is borrowed by the readying of a
    /// released frame (`borrows_func`): exchanging two declared functions
    /// moves no count; `set_func`, `take_func` and `own_handles` count it
    /// before it is handed out or the frame leaves the stack, and
    /// `release_func` forgets it. A closure's function stays counted.
    #[test]
    fn borrowed_function_is_counted_only_when_handed_out() {
        let empty = Code::new(OpArray::default());
        let code_a = Code::new(OpArray::default());
        let code_b = Code::new(OpArray::default());
        let ua = user_function(code_a.clone());
        let ub = user_function(code_b.clone());
        let mut f = Frame::new_pooled(empty.clone());
        f.reinit_for_call(&code_a, FrameKind::Function);
        drop(f.set_func(Some(crate::func::Func::User(ua.clone()))));
        f.direct = true;
        assert!(f.release_direct());
        let (a0, b0) = (Rc::strong_count(&ua), Rc::strong_count(&ub));
        // Owned `ua` let go, `ub` borrowed.
        assert!(f.ready_released_for(&ub));
        assert!(f.func_borrowed);
        assert_eq!(Rc::strong_count(&ua), a0 - 1);
        assert_eq!(Rc::strong_count(&ub), b0);
        // Released and readied again for `ua`: the borrowed `ub` is
        // forgotten, `ua` borrowed; no count moves.
        f.direct = true;
        assert!(f.release_direct());
        assert!(f.ready_released_for(&ua));
        assert!(f.func_borrowed && f.is_released_for(&ua));
        assert_eq!(Rc::strong_count(&ua), a0 - 1);
        assert_eq!(Rc::strong_count(&ub), b0);
        // Handed out: counted first.
        let taken = f.take_func();
        assert!(!f.func_borrowed && f.ufunc().is_none());
        assert_eq!(Rc::strong_count(&ua), a0);
        drop(taken);
        assert_eq!(Rc::strong_count(&ua), a0 - 1);
        // Borrowed again, then the frame leaves the stack (a fiber's).
        drop(f.set_func(Some(crate::func::Func::User(ua.clone()))));
        f.set_code(code_a.clone());
        f.direct = true;
        assert!(f.release_direct());
        assert!(f.ready_released_for(&ub));
        f.own_handles();
        assert!(!f.func_borrowed && !f.code_borrowed);
        assert_eq!(Rc::strong_count(&ub), b0 + 1);
        f.release_func();
        assert_eq!(Rc::strong_count(&ub), b0);
        // A closure's function is counted.
        let mut uclosure = user_function(code_b.clone());
        Rc::get_mut(&mut uclosure).expect("unshared").flags = crate::func::flags::CLOSURE;
        drop(f.set_func(Some(crate::func::Func::User(ub.clone()))));
        f.set_code(code_b.clone());
        f.direct = true;
        assert!(f.release_direct());
        let c0 = Rc::strong_count(&uclosure);
        assert!(f.ready_released_for(&uclosure));
        assert!(!f.func_borrowed);
        assert_eq!(Rc::strong_count(&uclosure), c0 + 1);
        assert_eq!(Rc::strong_count(&ub), b0);
        drop(f);
        assert_eq!(Rc::strong_count(&uclosure), c0);
    }

    /// A table's own name made from bytes becomes the literal's interned
    /// string of the same name, so the warm `global` bind's name test is
    /// a pointer compare; another name, a string not interned, or names
    /// shared with an op array are left as they are.
    #[test]
    fn adopt_interned_takes_the_interned_string_of_the_same_name() {
        let mut st = super::VarStore::default();
        let i = st.find_or_add(b"a_long_global_name") as usize;
        let j = st.find_or_add(b"another_long_name") as usize;
        let lit = ZStr::intern("a_long_global_name");
        assert!(lit.is_interned());
        assert!(!ZStr::ptr_eq(&st.names[i], &lit));
        st.names.adopt_interned(i, &lit);
        assert!(ZStr::ptr_eq(&st.names[i], &lit));
        // The lookup by name still finds it.
        assert_eq!(st.find(b"a_long_global_name"), Some(i as u32));
        // Another slot's name, or a counted string: nothing changes.
        st.names.adopt_interned(j, &lit);
        assert_eq!(st.names[j].as_bytes(), b"another_long_name");
        let counted = ZStr::from("another_long_name");
        let before = st.names[j].clone();
        st.names.adopt_interned(j, &counted);
        assert!(ZStr::ptr_eq(&st.names[j], &before));
        // Names shared with an op array are the op array's.
        let code = Code::new(OpArray {
            cv_names: vec![ZStr::from("a_long_global_name")],
            ..OpArray::default()
        });
        let mut shared = super::VarStore::for_code(&code);
        shared.names.adopt_interned(0, &lit);
        assert!(ZStr::ptr_eq(&shared.names[0], &code.cv_names[0]));
    }

    /// `Frame::bind_cv` stores the reference in the variable and releases
    /// the old value: a reference bound before loses its handle.
    #[test]
    fn bind_cv_stores_the_reference_and_releases_the_old_value() {
        let mut f = frame_with(&["x", "y"]);
        let a = PhpRef::new(Value::Int(1));
        let b = PhpRef::new(Value::Int(2));
        f.bind_cv(1, Value::Reference(a.clone()));
        assert_eq!(a.refcount(), 2);
        f.bind_cv(1, Value::Reference(b.clone()));
        assert_eq!(a.refcount(), 1);
        assert_eq!(b.refcount(), 2);
        assert!(matches!(
            f.slots.cvs()[1].get().map(Value::kind),
            Some(Kind::Reference(r)) if PhpRef::ptr_eq(r, &b)
        ));
        assert!(f.slots.cvs()[0].get().is_none());
        // Past the variables: nothing stored, the handle released.
        f.bind_cv(2, Value::Reference(a.clone()));
        assert_eq!(a.refcount(), 1);
    }

    /// `fit_released` cuts by a length store, grows within the capacity
    /// in place (the elements made again), and past it through
    /// `resize_with`.
    #[test]
    fn fit_released_grows_in_place_within_the_capacity() {
        let mut v: Vec<Option<u32>> = Vec::new();
        super::fit_released(&mut v, 3, || None);
        assert_eq!(v, [None, None, None]);
        let cap = v.capacity();
        super::fit_released(&mut v, 1, || None);
        assert_eq!(v.len(), 1);
        assert_eq!(v.capacity(), cap);
        super::fit_released(&mut v, 3, || Some(7));
        assert_eq!(v, [None, Some(7), Some(7)]);
        assert_eq!(v.capacity(), cap);
        super::fit_released(&mut v, cap + 2, || None);
        assert_eq!(v.len(), cap + 2);
        super::fit_released(&mut v, 0, || None);
        assert!(v.is_empty());
    }

    /// The exchange of a released frame's borrowed handles for another
    /// declared function's (`borrow_user_code`'s first path) moves no
    /// count, however often it alternates, and leaves both borrowed; a
    /// closure's function after it is counted again, and given back.
    #[test]
    fn borrow_user_code_exchanges_borrowed_handles_without_counts() {
        let empty = Code::new(OpArray::default());
        let ca = Code::new(OpArray::default());
        let cb = Code::new(OpArray::default());
        let ua = user_function(ca.clone());
        let ub = user_function(cb.clone());
        assert!(super::borrows_func(&ua) && super::borrows_func(&ub));
        let counts = |f: &Rc<crate::func::UserFunction>, c: &Rc<Code>| {
            (Rc::strong_count(f), Rc::strong_count(c))
        };
        let (a0, b0) = (counts(&ua, &ca), counts(&ub, &cb));
        let mut f = Frame::new_pooled(empty);
        f.borrow_user_code(&ua);
        for _ in 0..3 {
            f.borrow_user_code(&ub);
            assert!(f.code_borrowed && f.func_borrowed);
            assert!(Rc::ptr_eq(&f.code, &cb));
            assert_eq!(f.ufn_addr(), Rc::as_ptr(&ub) as usize);
            assert!(matches!(&f.func, Some(crate::func::Func::User(u)) if Rc::ptr_eq(u, &ub)));
            f.borrow_user_code(&ua);
            assert!(Rc::ptr_eq(&f.code, &ca));
            assert_eq!(f.ufn_addr(), Rc::as_ptr(&ua) as usize);
            assert_eq!((counts(&ua, &ca), counts(&ub, &cb)), (a0, b0));
        }
        let mut uc = user_function(cb.clone());
        Rc::get_mut(&mut uc).expect("unshared").flags = crate::func::flags::CLOSURE;
        let b0 = counts(&ub, &cb);
        let c0 = Rc::strong_count(&uc);
        f.borrow_user_code(&uc);
        assert!(!f.func_borrowed);
        assert_eq!(Rc::strong_count(&uc), c0 + 1);
        assert_eq!((counts(&ua, &ca), counts(&ub, &cb)), (a0, b0));
        f.borrow_user_code(&ua);
        assert_eq!(Rc::strong_count(&uc), c0);
        drop(f);
        assert_eq!((counts(&ua, &ca), counts(&ub, &cb)), (a0, b0));
    }

    #[test]
    fn ready_released_for_readies_a_frame_for_another_function() {
        let empty = Code::new(OpArray::default());
        let big = crate::opcode::Code::new(OpArray {
            cv_names: ["a", "b", "c"].map(ZStr::from).to_vec(),
            num_tmps: 5,
            num_iters: 1,
            num_finally: 1,
            ..OpArray::default()
        });
        let small = crate::opcode::Code::new(OpArray {
            cv_names: vec![ZStr::from("x")],
            num_tmps: 2,
            ..OpArray::default()
        });
        let ubig = user_function(big.clone());
        let usmall = user_function(small.clone());
        let mut f = Frame::new_pooled(empty.clone());
        // A symbol table attached by an earlier call leaves the store
        // sharing the code's names.
        f.reinit_for_call(&big, FrameKind::Function);
        f.slots.cvs[0].set(Some(Value::Int(1)));
        f.attach_symbol_table();
        f.clear_for_reuse(&empty);
        f.reinit_for_call(&big, FrameKind::Function);
        drop(f.set_func(Some(crate::func::Func::User(ubig.clone()))));
        f.direct = true;
        assert!(f.release_direct());
        assert!(f.released_direct && f.is_released_for(&ubig));
        let big_count = Rc::strong_count(&ubig);
        for _ in 0..2 {
            assert!(f.ready_released_for(&usmall));
            assert!(!f.released_direct);
            assert!(f.is_released_for(&usmall));
            assert_eq!(
                (
                    f.slots.cvs().len(),
                    f.slots.tmps().len(),
                    f.iters.len(),
                    f.fins.len()
                ),
                (1, 2, 0, 0)
            );
            assert_eq!(Rc::strong_count(&ubig), big_count - 1);
            {
                let vars = f.vars().borrow();
                assert!(vars.slots.is_empty() && vars.names.is_empty());
            }
            f.slots.cvs[0].set(Some(Value::Int(2)));
            f.direct = true;
            assert!(f.release_direct());
            assert!(f.ready_released_for(&ubig));
            assert!(f.is_released_for(&ubig));
            assert_eq!(
                (
                    f.slots.cvs().len(),
                    f.slots.tmps().len(),
                    f.iters.len(),
                    f.fins.len()
                ),
                (3, 5, 1, 1)
            );
            f.direct = true;
            assert!(f.release_direct());
        }
        // A shared store is left to the general readying. (Shared as the
        // VM shares one: through `vars()`, which marks it used.)
        let shared = f.vars().clone();
        assert!(!f.ready_released_for(&usmall));
        assert!(f.released_direct && f.is_released_for(&ubig));
        drop(shared);
    }

    #[test]
    fn reinit_for_call_leaves_the_compiled_variables_to_the_caller() {
        let empty = Code::new(OpArray::default());
        let code = crate::opcode::Code::new(OpArray {
            cv_names: vec![ZStr::from("a"), ZStr::from("b")],
            num_tmps: 3,
            num_iters: 1,
            num_finally: 1,
            ..OpArray::default()
        });
        let mut f = Frame::new_pooled(empty.clone());
        f.reinit_for_call(&code, FrameKind::Function);
        assert_eq!(f.slots.tmps().len(), 3);
        assert_eq!(f.iters.len(), 1);
        assert_eq!(f.fins.len(), 1);
        assert_eq!(f.kind, FrameKind::Function);
        assert!(Rc::ptr_eq(&f.code, &code));
        {
            // The names wait for a symbol table's attach.
            let vars = f.vars().borrow();
            assert!(vars.slots.is_empty());
            assert!(vars.names.is_empty());
        }
        f.attach_symbol_table();
        assert_eq!(f.vars().borrow().names.len(), 2);
        // `reinit_for_user` fills them as undefined.
        f.clear_for_pool(&empty);
        f.reinit_for_user(code.clone(), FrameKind::Function);
        let vars = f.vars().borrow();
        assert_eq!(vars.slots.len(), 2);
        assert!(vars.slots.iter().all(Value::is_undef));
    }

    #[test]
    fn clear_for_pool_releases_every_handle() {
        let empty = Code::new(OpArray::default());
        let code = crate::opcode::Code::new(OpArray {
            cv_names: vec![ZStr::from("a")],
            num_tmps: 1,
            ..OpArray::default()
        });
        let mut f = Frame::new_pooled(empty.clone());
        f.reinit_for_user(code.clone(), FrameKind::Function);
        // Longer than 7 bytes: a counted block (a shorter string is kept in
        // its handle and has no count to watch).
        let s = ZStr::from("a counted value");
        f.vars().borrow_mut().slots[0] = Value::Str(s.clone());
        f.slots.tmps[0] = Value::Str(s.clone());
        f.args.push(Value::Str(s.clone()));
        f.cold_mut()
            .named
            .push((ZStr::from("n"), Value::Str(s.clone())));
        f.ip = 5;
        f.set_ret(super::RetTarget::Tmp(2));
        f.caller_strict = true;
        assert_eq!(s.refcount(), 5);
        f.clear_for_pool(&empty);
        assert_eq!(s.refcount(), 1);
        assert_eq!(Rc::strong_count(&code), 1);
        assert!(Rc::ptr_eq(&f.code, &empty));
        assert_eq!(f.ip, 0);
        assert_eq!(f.ret, super::RetTarget::Discard);
        assert!(!f.caller_strict);
        assert!(f.slots.tmps().is_empty() && f.args.is_empty() && f.named().is_empty());
        assert!(f.vars().borrow().slots.is_empty());
    }

    /// A `$this` borrowed from the caller (`$this->m()`,
    /// `call_info::THIS_BORROWED`) takes no count, as php-src's callee
    /// `This` without `ZEND_CALL_RELEASE_THIS`, and every release forgets
    /// it: the plain return's, the full one, the pool's and the drop.
    #[test]
    fn a_borrowed_this_is_never_counted_nor_released() {
        use super::call_info::THIS_BORROWED;
        let empty = Code::new(OpArray::default());
        let o = Obj::dummy("C");
        let mut caller = Frame::new_pooled(empty.clone());
        *caller.this_mut() = Some(o.clone());
        assert_eq!(o.refcount(), 2);
        let mut f = Frame::new_pooled(empty.clone());
        // SAFETY: `caller` holds `o` past every use of `f` below.
        unsafe { f.set_borrowed_this(&o) };
        assert_eq!(o.refcount(), 2);
        assert!(f.this().is_some_and(|t| Obj::ptr_eq(t, &o)));
        f.release_plain(&caller);
        assert!(f.this().is_none() && !f.has_info(THIS_BORROWED));
        assert!(!f.has_info(super::call_info::HELD));
        assert_eq!(o.refcount(), 2);
        // SAFETY: as above.
        unsafe { f.set_borrowed_this(&o) };
        f.clear_for_reuse(&empty);
        assert!(f.this().is_none() && !f.has_info(THIS_BORROWED));
        assert_eq!(o.refcount(), 2);
        // SAFETY: as above.
        unsafe { f.set_borrowed_this(&o) };
        f.clear_for_pool(&empty);
        assert!(f.this().is_none() && !f.has_info(THIS_BORROWED));
        assert_eq!(o.refcount(), 2);
        // SAFETY: as above.
        unsafe { f.set_borrowed_this(&o) };
        drop(f);
        assert_eq!(o.refcount(), 2);
        drop(caller);
        assert_eq!(o.refcount(), 1);
    }

    /// A borrowed `$this` handed out to change (`this_mut`: a closure's
    /// binding, a `__call` frame's) is counted first, so the handle taken
    /// is one of its own.
    #[test]
    fn this_mut_counts_a_borrowed_this() {
        let empty = Code::new(OpArray::default());
        let o = Obj::dummy("C");
        let mut f = Frame::new_pooled(empty);
        // SAFETY: `o` outlives `f`.
        unsafe { f.set_borrowed_this(&o) };
        assert_eq!(o.refcount(), 1);
        let taken = f.this_mut().take();
        assert!(!f.has_info(super::call_info::THIS_BORROWED));
        assert_eq!(o.refcount(), 2);
        drop(taken);
        assert_eq!(o.refcount(), 1);
        drop(f);
        assert_eq!(o.refcount(), 1);
    }

    /// A frame a suspended fiber takes off the stack (`split_off`) counts
    /// its borrowed `$this`: it may outlive its caller's hold (the fiber
    /// kept after the caller returned), and is then released as any other.
    #[test]
    fn split_off_counts_a_borrowed_this() {
        let empty = Code::new(OpArray::default());
        let o = Obj::dummy("C");
        let mut stack = super::FrameStack::new();
        let mut caller = Frame::new_pooled(empty.clone());
        *caller.this_mut() = Some(o.clone());
        let mut callee = Frame::new_pooled(empty);
        // SAFETY: the caller holds `o` until the callee is split off and
        // counts it.
        unsafe { callee.set_borrowed_this(&o) };
        stack.push(caller);
        stack.push(callee);
        assert_eq!(o.refcount(), 2);
        let taken = stack.split_off(1);
        assert_eq!(o.refcount(), 3);
        assert!(!taken[0].has_info(super::call_info::THIS_BORROWED));
        // The caller goes first: the fiber's frame still holds the object.
        stack.clear();
        assert_eq!(o.refcount(), 2);
        drop(taken);
        assert_eq!(o.refcount(), 1);
    }

    /// A static call's scopes held uncounted (`Name::m()`, as php-src's
    /// `ce` pointers): the releases forget them, and a fiber taking the
    /// frame off the stack counts them (it may outlive the class table),
    /// releasing them as counted handles after.
    #[test]
    fn borrowed_static_scopes_are_forgotten_or_counted_off_the_stack() {
        let vm = crate::Vm::new(&crate::VmOptions::default(), Box::new(std::io::sink()));
        let cls = vm.find_class(b"stdclass").expect("stdClass is declared");
        let base = Rc::strong_count(&cls);
        let empty = Code::new(OpArray::default());
        let caller = Frame::new_pooled(empty.clone());
        let mut f = Frame::new_pooled(empty.clone());
        // SAFETY: `cls` (and the table) outlive `f`'s uses below.
        unsafe { f.set_borrowed_scopes(Rc::as_ptr(&cls), Rc::as_ptr(&cls)) };
        assert_eq!(Rc::strong_count(&cls), base);
        f.release_plain(&caller);
        assert!(f.scope().is_none() && f.called().is_none() && !f.scopes_borrowed);
        assert_eq!(Rc::strong_count(&cls), base);
        // SAFETY: as above.
        unsafe { f.set_borrowed_scopes(Rc::as_ptr(&cls), Rc::as_ptr(&cls)) };
        let mut stack = super::FrameStack::new();
        stack.push(caller);
        stack.push(f);
        let taken = stack.split_off(1);
        assert!(!taken[0].scopes_borrowed);
        assert_eq!(Rc::strong_count(&cls), base + 2);
        drop(stack);
        drop(taken);
        assert_eq!(Rc::strong_count(&cls), base);
        drop(vm);
    }

    /// `call_info::CALLER_TAPED` belongs to the call that set it: a
    /// planned call sets it with `PLAIN`, any other call that marks its
    /// frame plain clears it, and so does every release, so the return of
    /// a later call in the same frame never takes it for its own.
    #[test]
    fn caller_taped_is_set_by_a_planned_call_and_cleared_by_any_other() {
        let empty = Code::new(OpArray::default());
        let caller = Frame::new_pooled(empty.clone());
        let mut f = Frame::new_pooled(empty.clone());
        f.init_planned(None, None, false, 0, 0);
        assert!(f.plain() && f.caller_taped());
        f.release_plain(&caller);
        assert!(!f.plain() && !f.caller_taped());
        f.init_planned(None, None, false, 0, 0);
        f.set_plain(true);
        assert!(f.plain() && !f.caller_taped());
        f.init_planned(None, None, false, 0, 0);
        f.clear_for_reuse(&empty);
        assert!(!f.plain() && !f.caller_taped());
    }
}

/// The property guards in effect: php-src's `zend_get_property_guard`
/// (`Zend/zend_object_handlers.c`), which keeps, per object, a flag word
/// for the name of a magic access in progress (`IN_GET`, `IN_SET`,
/// `IN_ISSET`, `IN_UNSET`) and a table only when several names are in
/// flight, plus the `IS_PROP_REINITABLE` state of a readonly property
/// during `__clone()`. Here one list holds (object handle, property name,
/// kind) for every guard in effect, innermost last: a magic access pushes
/// its guard and removes it when the method returns, and only the
/// accesses in progress are on it (a handful at most), so a push, a
/// compare of the handle and kind first, and a removal from the end cost
/// a few instructions where a hash set hashed the name twice.
#[derive(Debug, Default)]
pub struct PropGuards {
    /// The guards in effect, innermost last.
    active: Vec<(u32, ZStr, u8)>,
}

impl PropGuards {
    /// Whether no guard is in effect.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    /// Whether the guard `kind` of `name` on the object `handle` is in
    /// effect.
    #[inline]
    #[must_use]
    pub fn contains(&self, handle: u32, name: &ZStr, kind: u8) -> bool {
        self.active
            .iter()
            .any(|(h, n, k)| *h == handle && *k == kind && n.as_bytes() == name.as_bytes())
    }

    /// Puts the guard `kind` of `name` on the object `handle` in effect.
    #[inline]
    pub fn insert(&mut self, handle: u32, name: ZStr, kind: u8) {
        self.active.push((handle, name, kind));
    }

    /// Ends the innermost guard `kind` of `name` on the object `handle`
    /// (the last one put in effect: magic accesses nest, and a fiber
    /// suspended inside one may end it out of order). Nothing when none is
    /// in effect.
    #[inline]
    pub fn remove(&mut self, handle: u32, name: &ZStr, kind: u8) {
        if let Some(i) = self
            .active
            .iter()
            .rposition(|(h, n, k)| *h == handle && *k == kind && n.as_bytes() == name.as_bytes())
        {
            self.active.remove(i);
        }
    }

    /// Keeps only the guards `keep` accepts.
    pub fn retain(&mut self, keep: impl FnMut(&(u32, ZStr, u8)) -> bool) {
        self.active.retain(keep);
    }

    /// The guards in effect, outermost first.
    pub fn iter(&self) -> std::slice::Iter<'_, (u32, ZStr, u8)> {
        self.active.iter()
    }

    /// Ends every guard (request shutdown).
    pub fn clear(&mut self) {
        self.active.clear();
    }
}

impl<'a> IntoIterator for &'a PropGuards {
    type Item = &'a (u32, ZStr, u8);
    type IntoIter = std::slice::Iter<'a, (u32, ZStr, u8)>;

    fn into_iter(self) -> Self::IntoIter {
        self.active.iter()
    }
}
