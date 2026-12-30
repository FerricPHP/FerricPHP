// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! PHP's Standard PHP Library (`ext/spl`) for phprust.
//!
//! The crate implements the internal state and the methods of every SPL
//! class, the SPL object handlers, the exception hierarchy and the `spl_*`
//! / `iterator_*` / `class_*` functions, on top of `php-runtime` values.
//! User code (overridden methods, callbacks, `__toString`, foreign
//! iterators) is reached through the [`SplHost`] trait, which the VM
//! implements once.
//!
//! # Integration
//!
//! * Register the classes described by [`classes::class_table`] (names,
//!   parents, interfaces, constants, method signatures).
//! * When instantiating a class whose nearest SPL ancestor is `base`, store
//!   [`object::create_state`]`(base)` with the object and return it from
//!   [`SplHost::spl_state`].
//! * Route every call of an internal SPL method to [`call_method`] with the
//!   declaring class, and every SPL function to [`call_function`].
//! * Consult [`handlers`] for dimension access, `count()`, property tables,
//!   debug info, comparison, cloning and native `foreach` iteration.
//!
//! # Re-entrancy
//!
//! State lives in an [`object::SplObject`] (a `RefCell`) that SPL borrows
//! only briefly; it never holds a borrow while calling into the host, so
//! user callbacks may use the same object again (PHP's own guards such as
//! "Heap cannot be changed when it is already being modified." apply).

#![forbid(unsafe_code)]

pub mod args;
pub mod array;
pub mod classes;
pub mod directory;
pub mod dllist;
pub mod exceptions;
pub mod fixedarray;
pub mod functions;
pub mod handlers;
pub mod heap;
pub mod host;
pub mod iter;
pub mod iterators;
pub mod object;
pub mod observer;
pub mod serial;
pub mod util;

pub use host::{
    ClassInfo, Held, HostIterator, MethodIterator, NativeOp, ObjectIterator, QuickStep, SplHost,
};
pub use object::{create_state, SplObject, SplState};
pub use util::DimKind;

/// A method without arguments that reads the object's state and nothing
/// else (no user override, no callback, no error when it answers), chosen
/// once per method by [`quick_reader`] and answered by [`quick_read`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickRead {
    /// `SplDoublyLinkedList::top()`.
    ListTop,
    /// `SplDoublyLinkedList::bottom()`.
    ListBottom,
    /// `SplDoublyLinkedList::count()`.
    ListCount,
    /// `SplFixedArray::getSize()` and `count()`.
    FixedSize,
    /// `SplObjectStorage::count()` (its `$mode` not passed).
    StorageCount,
    /// `ArrayObject::count()` / `ArrayIterator::count()` over an array of
    /// its own.
    ArrayCount,
    /// `ArrayIterator::current()` at an iterator already attached.
    ArrayCurrent,
    /// `ArrayIterator::key()` likewise.
    ArrayKey,
    /// `ArrayIterator::valid()` likewise.
    ArrayValid,
    /// `IteratorIterator::current()` of a constructed iterator
    /// (`FilterIterator` & co. inherit it, and the next three).
    DualCurrent,
    /// `IteratorIterator::key()` likewise.
    DualKey,
    /// `IteratorIterator::valid()` likewise.
    DualValid,
    /// `IteratorIterator::getInnerIterator()` likewise.
    DualInner,
    /// `LimitIterator::valid()` and `CachingIterator::valid()`.
    DualValidOwn,
    /// `RecursiveDirectoryIterator::hasChildren()` of an entry whose type
    /// reading the directory gave.
    DirHasChildren,
    /// `SplFileInfo::getPathname()` and `__toString()`.
    FilePathname,
    /// `SplFileInfo::getFilename()`.
    FileFilename,
    /// `SplFileInfo::getPath()`.
    FilePath,
    /// `SplFileInfo::getExtension()`.
    FileExtension,
    /// `DirectoryIterator::getFilename()` and `__toString()`.
    DirEntryName,
    /// `DirectoryIterator::isDot()`.
    DirIsDot,
    /// `DirectoryIterator::key()`.
    DirIndex,
    /// `DirectoryIterator::valid()`.
    DirValid,
    /// `FilesystemIterator::key()`.
    DirKey,
    /// `RecursiveDirectoryIterator::getSubPath()`.
    DirSubPath,
}

/// The [`QuickRead`] of method `method` (as declared) of SPL class
/// `class` (the declaring one), if it is one.
#[must_use]
pub fn quick_reader(class: &str, method: &str) -> Option<QuickRead> {
    match (class, method) {
        ("ArrayIterator", "current") => Some(QuickRead::ArrayCurrent),
        ("ArrayIterator", "key") => Some(QuickRead::ArrayKey),
        ("ArrayIterator", "valid") => Some(QuickRead::ArrayValid),
        ("IteratorIterator", "current") => Some(QuickRead::DualCurrent),
        ("IteratorIterator", "key") => Some(QuickRead::DualKey),
        ("IteratorIterator" | "AppendIterator", "valid") => Some(QuickRead::DualValid),
        ("LimitIterator" | "CachingIterator", "valid") => Some(QuickRead::DualValidOwn),
        ("IteratorIterator", "getInnerIterator") => Some(QuickRead::DualInner),
        ("RecursiveDirectoryIterator", "hasChildren") => Some(QuickRead::DirHasChildren),
        ("SplFileInfo", "getPathname" | "__toString") => Some(QuickRead::FilePathname),
        ("SplFileInfo", "getFilename") => Some(QuickRead::FileFilename),
        ("SplFileInfo", "getPath") => Some(QuickRead::FilePath),
        ("SplFileInfo", "getExtension") => Some(QuickRead::FileExtension),
        ("DirectoryIterator", "getFilename" | "__toString") => Some(QuickRead::DirEntryName),
        ("DirectoryIterator", "isDot") => Some(QuickRead::DirIsDot),
        ("DirectoryIterator", "key") => Some(QuickRead::DirIndex),
        ("DirectoryIterator", "valid") => Some(QuickRead::DirValid),
        ("FilesystemIterator", "key") => Some(QuickRead::DirKey),
        ("RecursiveDirectoryIterator", "getSubPath") => Some(QuickRead::DirSubPath),
        ("SplDoublyLinkedList", "top") => Some(QuickRead::ListTop),
        ("SplDoublyLinkedList", "bottom") => Some(QuickRead::ListBottom),
        ("SplDoublyLinkedList", "count") => Some(QuickRead::ListCount),
        ("SplFixedArray", "getSize" | "count") => Some(QuickRead::FixedSize),
        ("SplObjectStorage", "count") => Some(QuickRead::StorageCount),
        ("ArrayObject" | "ArrayIterator", "count") => Some(QuickRead::ArrayCount),
        _ => None,
    }
}

/// What the [`QuickRead`] method returns for the object of state `st`
/// called without arguments, as [`call_method_canonical`] would; `None`
/// where that call would do more (throw, find another state): the caller
/// then makes it.
#[must_use]
pub fn quick_read(st: &SplObject, q: QuickRead) -> Option<Value> {
    match q {
        QuickRead::ListTop => dllist::quick_peek(st, true),
        QuickRead::ListBottom => dllist::quick_peek(st, false),
        QuickRead::ListCount => dllist::quick_count(st),
        QuickRead::FixedSize => fixedarray::quick_size(st),
        QuickRead::StorageCount => observer::quick_count(st),
        QuickRead::ArrayCount => array::quick_count(st),
        QuickRead::ArrayCurrent => {
            array::quick_at(st, |ht, p| ht.at(p).map_or(Value::Null, |(_, v)| v.deref()))
        }
        QuickRead::ArrayKey => array::quick_at(st, |ht, p| {
            ht.at(p).map_or(Value::Null, |(k, _)| k.to_value())
        }),
        QuickRead::ArrayValid => array::quick_at(st, |ht, p| Value::Bool(ht.at(p).is_some())),
        QuickRead::DualCurrent => iterators::dual_read(st, iterators::DualRead::Current),
        QuickRead::DualKey => iterators::dual_read(st, iterators::DualRead::Key),
        QuickRead::DualValid => iterators::dual_read(st, iterators::DualRead::Valid),
        QuickRead::DualInner => iterators::dual_read(st, iterators::DualRead::Inner),
        QuickRead::DualValidOwn => iterators::dual_read(st, iterators::DualRead::ValidOwn),
        QuickRead::DirHasChildren => directory::quick_has_children(st),
        QuickRead::FilePathname => directory::quick_pathname(st),
        QuickRead::FileFilename => directory::quick_read(st, directory::FileRead::Filename),
        QuickRead::FilePath => directory::quick_read(st, directory::FileRead::Path),
        QuickRead::FileExtension => directory::quick_read(st, directory::FileRead::Extension),
        QuickRead::DirEntryName => directory::quick_read(st, directory::FileRead::EntryName),
        QuickRead::DirIsDot => directory::quick_read(st, directory::FileRead::IsDot),
        QuickRead::DirIndex => directory::quick_read(st, directory::FileRead::Index),
        QuickRead::DirValid => directory::quick_read(st, directory::FileRead::Valid),
        QuickRead::DirKey => directory::quick_read(st, directory::FileRead::Key),
        QuickRead::DirSubPath => directory::quick_read(st, directory::FileRead::SubPath),
    }
}

/// What a state-only `isset`, `empty` or `offsetExists()` asks
/// ([`SplObject::quick_has`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickHas {
    /// `offsetExists()`: the element is there, whatever it holds.
    Exists,
    /// `isset($o[$k])`: there and not null.
    Isset,
    /// `!empty($o[$k])`: there and true.
    NotEmpty,
}

/// Whether `v` is true, where finding out needs no host: null, booleans,
/// numbers (NaN warns), strings and arrays; `None` for the rest (an
/// object may convert through a handler).
pub(crate) fn plain_truth(v: &Value) -> Option<bool> {
    match v.kind() {
        php_runtime::Kind::Null => Some(false),
        php_runtime::Kind::Bool(b) => Some(*b),
        php_runtime::Kind::Int(n) => Some(*n != 0),
        php_runtime::Kind::Float(f) if !f.is_nan() => Some(*f != 0.0),
        php_runtime::Kind::Str(s) => {
            let b = s.as_bytes();
            Some(!(b.is_empty() || b == b"0"))
        }
        php_runtime::Kind::Array(a) => Some(!a.is_empty()),
        _ => None,
    }
}

/// A method the object's state alone carries out for a call with plain
/// arguments ([`quick_call`]): what the general handler does when the
/// call needs no host (no diagnostic, no exception, no user code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickCall {
    /// `ArrayObject::offsetGet()`, `ArrayIterator::offsetGet()`.
    ArrayGet,
    /// `offsetSet()` of the same.
    ArraySet,
    /// `offsetExists()` of the same.
    ArrayExists,
    /// `append()` of the same.
    ArrayAppend,
    /// `ArrayIterator::next()`.
    ArrayNext,
    /// `ArrayIterator::rewind()`.
    ArrayRewind,
    /// `ArrayObject::__construct()`, `ArrayIterator::__construct()`.
    ArrayConstruct,
    /// `IteratorIterator::next()`.
    DualNext,
    /// `IteratorIterator::rewind()`.
    DualRewind,
    /// `LimitIterator::next()`.
    LimitNext,
    /// `LimitIterator::rewind()`.
    LimitRewind,
    /// `CachingIterator::next()`.
    CachingNext,
    /// `CachingIterator::rewind()`.
    CachingRewind,
    /// `InfiniteIterator::next()`.
    InfiniteNext,
    /// `NoRewindIterator::next()`.
    NoRewindNext,
    /// `AppendIterator::next()`.
    AppendNext,
    /// `DirectoryIterator::next()`.
    DirNext,
    /// `DirectoryIterator::rewind()`.
    DirRewind,
    /// `FilesystemIterator::rewind()`.
    TreeRewind,
    /// `SplFixedArray::offsetGet()`.
    FixedGet,
    /// `SplFixedArray::offsetSet()`.
    FixedSet,
    /// `SplFixedArray::offsetExists()`.
    FixedExists,
    /// `SplDoublyLinkedList::push()`, `SplQueue::enqueue()`.
    ListPush,
    /// `SplDoublyLinkedList::unshift()`.
    ListUnshift,
    /// `SplDoublyLinkedList::pop()`.
    ListPop,
    /// `SplDoublyLinkedList::shift()`, `SplQueue::dequeue()`.
    ListShift,
    /// `SplHeap::insert()`.
    HeapInsert,
    /// `SplHeap::extract()`.
    HeapExtract,
    /// `SplPriorityQueue::insert()`.
    QueueInsert,
    /// `SplPriorityQueue::extract()`.
    QueueExtract,
    /// `SplObjectStorage::offsetGet()`.
    StorageGet,
    /// `SplObjectStorage::offsetExists()`.
    StorageExists,
}

impl QuickCall {
    /// The method the call hands part of its work to when a subclass
    /// declares it in user code (`append()` assigns through
    /// `offsetSet()`, a heap orders by `compare()`, a storage keys by
    /// `getHash()`): the quick call stands only while that method is the
    /// class's own, which is the caller's to see to.
    #[must_use]
    pub fn native_method(self) -> Option<&'static str> {
        match self {
            QuickCall::ArrayAppend => Some("offsetSet"),
            QuickCall::HeapInsert
            | QuickCall::HeapExtract
            | QuickCall::QueueInsert
            | QuickCall::QueueExtract => Some("compare"),
            QuickCall::StorageGet | QuickCall::StorageExists => Some("getHash"),
            _ => None,
        }
    }
}

/// The [`QuickCall`] of method `method` (as declared) of SPL class
/// `class` (the declaring one), if it is one.
#[must_use]
pub fn quick_caller(class: &str, method: &str) -> Option<QuickCall> {
    Some(match (class, method) {
        ("ArrayObject" | "ArrayIterator", "offsetGet") => QuickCall::ArrayGet,
        ("ArrayObject" | "ArrayIterator", "offsetSet") => QuickCall::ArraySet,
        ("ArrayObject" | "ArrayIterator", "offsetExists") => QuickCall::ArrayExists,
        ("ArrayObject" | "ArrayIterator", "append") => QuickCall::ArrayAppend,
        ("ArrayIterator", "next") => QuickCall::ArrayNext,
        ("ArrayIterator", "rewind") => QuickCall::ArrayRewind,
        ("ArrayObject" | "ArrayIterator", "__construct") => QuickCall::ArrayConstruct,
        ("IteratorIterator", "next") => QuickCall::DualNext,
        ("IteratorIterator", "rewind") => QuickCall::DualRewind,
        ("LimitIterator", "next") => QuickCall::LimitNext,
        ("LimitIterator", "rewind") => QuickCall::LimitRewind,
        ("CachingIterator", "next") => QuickCall::CachingNext,
        ("CachingIterator", "rewind") => QuickCall::CachingRewind,
        ("InfiniteIterator", "next") => QuickCall::InfiniteNext,
        ("NoRewindIterator", "next") => QuickCall::NoRewindNext,
        ("AppendIterator", "next") => QuickCall::AppendNext,
        ("DirectoryIterator", "next") => QuickCall::DirNext,
        ("DirectoryIterator", "rewind") => QuickCall::DirRewind,
        ("FilesystemIterator", "rewind") => QuickCall::TreeRewind,
        ("SplFixedArray", "offsetGet") => QuickCall::FixedGet,
        ("SplFixedArray", "offsetSet") => QuickCall::FixedSet,
        ("SplFixedArray", "offsetExists") => QuickCall::FixedExists,
        ("SplDoublyLinkedList", "push") | ("SplQueue", "enqueue") => QuickCall::ListPush,
        ("SplDoublyLinkedList", "unshift") => QuickCall::ListUnshift,
        ("SplDoublyLinkedList", "pop") => QuickCall::ListPop,
        ("SplDoublyLinkedList", "shift") | ("SplQueue", "dequeue") => QuickCall::ListShift,
        ("SplHeap", "insert") => QuickCall::HeapInsert,
        ("SplHeap", "extract") => QuickCall::HeapExtract,
        ("SplPriorityQueue", "insert") => QuickCall::QueueInsert,
        ("SplPriorityQueue", "extract") => QuickCall::QueueExtract,
        ("SplObjectStorage", "offsetGet") => QuickCall::StorageGet,
        ("SplObjectStorage", "offsetExists") => QuickCall::StorageExists,
        _ => return None,
    })
}

/// [`iterators::quick_move`] as a call's answer.
fn dual_move(st: &SplObject, what: iterators::DualMove) -> Option<Value> {
    iterators::quick_move(st, what).then_some(Value::Null)
}

/// Carries out the [`QuickCall`] method on the object of state `st` with
/// the arguments as passed, and returns what the call returns, as
/// [`call_method_named`] would; `None` where that call would do more
/// (other arguments, a diagnostic, an exception, another kind of
/// storage): nothing was done then, and the caller makes the call.
#[inline]
#[must_use]
pub fn quick_call(st: &SplObject, q: QuickCall, args: &[Value]) -> Option<Value> {
    match (q, args) {
        (QuickCall::ArrayGet | QuickCall::FixedGet, [k]) => {
            st.quick_dimension_read(k).filter(|v| !v.is_reference())
        }
        (QuickCall::ArraySet | QuickCall::FixedSet, [k, v]) => {
            st.quick_dimension_write(Some(k), v).then_some(Value::Null)
        }
        (QuickCall::ArrayAppend, [v]) => st.quick_dimension_write(None, v).then_some(Value::Null),
        (QuickCall::ArrayExists | QuickCall::FixedExists, [k]) => {
            st.quick_has(k, QuickHas::Exists).map(Value::Bool)
        }
        (QuickCall::ArrayNext, []) => array::quick_step(st, false),
        (QuickCall::ArrayRewind, []) => array::quick_step(st, true),
        (QuickCall::DualNext, []) => dual_move(st, iterators::DualMove::Next),
        (QuickCall::DualRewind, []) => dual_move(st, iterators::DualMove::Rewind),
        (QuickCall::LimitNext, []) => dual_move(st, iterators::DualMove::LimitNext),
        (QuickCall::LimitRewind, []) => dual_move(st, iterators::DualMove::LimitRewind),
        (QuickCall::CachingNext, []) => dual_move(st, iterators::DualMove::CachingNext),
        (QuickCall::CachingRewind, []) => dual_move(st, iterators::DualMove::CachingRewind),
        (QuickCall::InfiniteNext, []) => dual_move(st, iterators::DualMove::InfiniteNext),
        (QuickCall::NoRewindNext, []) => dual_move(st, iterators::DualMove::NoRewindNext),
        (QuickCall::AppendNext, []) => dual_move(st, iterators::DualMove::AppendNext),
        (QuickCall::DirNext, []) => directory::quick_move(st, false, true).then_some(Value::Null),
        (QuickCall::DirRewind, []) => directory::quick_move(st, true, false).then_some(Value::Null),
        (QuickCall::TreeRewind, []) => directory::quick_move(st, true, true).then_some(Value::Null),
        (QuickCall::ArrayConstruct, [array]) => array::quick_construct(st, array),
        (QuickCall::ListPush, [v]) => dllist::quick_add(st, true, v),
        (QuickCall::ListUnshift, [v]) => dllist::quick_add(st, false, v),
        (QuickCall::ListPop, []) => dllist::quick_take(st, true),
        (QuickCall::ListShift, []) => dllist::quick_take(st, false),
        (QuickCall::HeapInsert, [v]) => heap::quick_insert(st, v, None),
        (QuickCall::QueueInsert, [v, p]) => heap::quick_insert(st, v, Some(p)),
        (QuickCall::HeapExtract, []) => heap::quick_extract(st, false),
        (QuickCall::QueueExtract, []) => heap::quick_extract(st, true),
        (QuickCall::StorageGet, [o]) => observer::quick_get(st, o),
        (QuickCall::StorageExists, [o]) => {
            observer::quick_has(st, o, QuickHas::Exists).map(Value::Bool)
        }
        _ => None,
    }
}

use php_runtime::{Obj, RtResult, RuntimeError, Value};

/// Calls the internal implementation of `class::method` (the declaring SPL
/// class and the method name, any case). `this` is `None` for static
/// methods.
pub fn call_method(
    host: &mut dyn SplHost,
    class: &str,
    method: &str,
    this: Option<&Obj>,
    args: &[Value],
) -> RtResult<Value> {
    // Lower-cased in buffers on the stack: this runs for every SPL method
    // call (each step of a `foreach` over an SPL iterator makes several),
    // and two `String`s a call were two allocations.
    let mut mbuf = [0u8; 64];
    let mut cbuf = [0u8; 64];
    let m_owned;
    let m: &str = if let Some(m) = lower_in(&mut mbuf, method) {
        m
    } else {
        m_owned = method.to_ascii_lowercase();
        &m_owned
    };
    let c_owned;
    let lc_class: &str = if let Some(c) = lower_in(&mut cbuf, class) {
        c
    } else {
        c_owned = class.to_ascii_lowercase();
        &c_owned
    };
    let r = match lc_class {
        "splfixedarray" => fixedarray::call(host, m, this, args),
        "splheap" => heap::call(host, "SplHeap", m, this, args),
        "splminheap" => heap::call(host, "SplMinHeap", m, this, args),
        "splmaxheap" => heap::call(host, "SplMaxHeap", m, this, args),
        "splpriorityqueue" => heap::call(host, "SplPriorityQueue", m, this, args),
        "spldoublylinkedlist" => dllist::call(host, "SplDoublyLinkedList", m, this, args),
        "splqueue" => dllist::call(host, "SplQueue", m, this, args),
        "splobjectstorage" => observer::call(host, "SplObjectStorage", m, this, args),
        "multipleiterator" => observer::call(host, "MultipleIterator", m, this, args),
        "arrayobject" => array::call(host, "ArrayObject", m, None, this, args),
        "arrayiterator" => array::call(host, "ArrayIterator", m, None, this, args),
        "recursivearrayiterator" => {
            array::call(host, "RecursiveArrayIterator", m, None, this, args)
        }
        lc => match classes::canonical_name(lc) {
            Some(c) if directory::is_file_class(c) => directory::call(host, c, m, this, args),
            Some(c) => iterators::call(host, c, m, this, args),
            None => None,
        },
    };
    r.unwrap_or_else(|| {
        Err(RuntimeError::Error(format!(
            "Call to undefined method {class}::{method}()"
        )))
    })
}

/// [`call_method`] of a method `php-ext-spl` registered: `class` is the
/// declaring SPL class's canonical name and `method` the method's name as
/// declared, so neither is looked up again. (Every step of a `foreach`
/// over an SPL iterator calls several: the lookups by name were most of
/// each call.)
pub fn call_method_canonical(
    host: &mut dyn SplHost,
    class: &'static str,
    method: &'static str,
    this: Option<&Obj>,
    args: &[Value],
) -> RtResult<Value> {
    let mut buf = [0u8; 64];
    let lowered;
    let m: &str = if !method.bytes().any(|b| b.is_ascii_uppercase()) {
        method
    } else if let Some(m) = lower_in(&mut buf, method) {
        m
    } else {
        lowered = method.to_ascii_lowercase();
        &lowered
    };
    call_declared(host, class, m, method, None, this, args)
}

/// The names of a method `php-ext-spl` registered, each made once per
/// method and process ([`method_names`]) where every call lower-cased the
/// method's name and looked its declaration up again for the name an
/// argument error shows (~500 instructions of an
/// `ArrayObject::offsetGet()` call).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MethodNames {
    /// The declaring SPL class's canonical name.
    pub class: &'static str,
    /// The method's name as declared.
    pub method: &'static str,
    /// The method's name in lower case.
    pub lower: &'static str,
    /// `Class::method`, as an argument error names the function.
    pub func: &'static str,
}

/// The [`MethodNames`] of `method` as `class` declares it (both as
/// [`call_method_canonical`] takes them). They live for the process: one
/// set per method, however many threads ask.
///
/// # Panics
/// Never: a poisoned table is used as it is.
#[must_use]
pub fn method_names(class: &'static str, method: &'static str) -> &'static MethodNames {
    type Table = rustc_hash::FxHashMap<(usize, usize), &'static MethodNames>;
    static NAMES: std::sync::OnceLock<std::sync::Mutex<Table>> = std::sync::OnceLock::new();
    let mut table = NAMES
        .get_or_init(std::sync::Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // (The addresses of `'static` strings name their text for good.)
    let key = (class.as_ptr() as usize, method.as_ptr() as usize);
    if let Some(names) = table.get(&key).copied() {
        return names;
    }
    let lower: &'static str = if method.bytes().any(|b| b.is_ascii_uppercase()) {
        Box::leak(method.to_ascii_lowercase().into_boxed_str())
    } else {
        method
    };
    let names: &'static MethodNames = Box::leak(Box::new(MethodNames {
        class,
        method,
        lower,
        func: Box::leak(format!("{class}::{method}").into_boxed_str()),
    }));
    table.insert(key, names);
    names
}

/// [`call_method_canonical`] of a method whose [`MethodNames`] are made.
pub fn call_method_named(
    host: &mut dyn SplHost,
    names: &MethodNames,
    this: Option<&Obj>,
    args: &[Value],
) -> RtResult<Value> {
    call_declared(
        host,
        names.class,
        names.lower,
        names.method,
        Some(names.func),
        this,
        args,
    )
}

/// [`call_method_canonical`], the method's name lower-cased (`m`) and,
/// when its [`MethodNames`] are made, the name its argument errors show.
fn call_declared(
    host: &mut dyn SplHost,
    class: &'static str,
    m: &str,
    method: &'static str,
    func: Option<&'static str>,
    this: Option<&Obj>,
    args: &[Value],
) -> RtResult<Value> {
    let r = match class {
        "SplFixedArray" => fixedarray::call(host, m, this, args),
        "SplHeap" | "SplMinHeap" | "SplMaxHeap" | "SplPriorityQueue" => {
            heap::call(host, class, m, this, args)
        }
        "SplDoublyLinkedList" | "SplQueue" => dllist::call(host, class, m, this, args),
        "SplObjectStorage" | "MultipleIterator" => observer::call(host, class, m, this, args),
        "ArrayObject" | "ArrayIterator" | "RecursiveArrayIterator" => {
            array::call(host, class, m, func, this, args)
        }
        c if directory::is_file_class(c) => directory::call(host, c, m, this, args),
        c => Some(iterators::call_named(host, c, m, method, this, args)),
    };
    r.unwrap_or_else(|| {
        Err(RuntimeError::Error(format!(
            "Call to undefined method {class}::{method}()"
        )))
    })
}

/// `s` lower-cased into `buf`, or `None` when it does not fit.
fn lower_in<'b>(buf: &'b mut [u8; 64], s: &str) -> Option<&'b str> {
    let out = buf.get_mut(..s.len())?;
    out.copy_from_slice(s.as_bytes());
    out.make_ascii_lowercase();
    // ASCII lower-casing keeps UTF-8 valid.
    std::str::from_utf8(out).ok()
}

/// Calls an SPL function (`spl_object_id`, `iterator_to_array`, ...).
/// Returns `None` for names that are not SPL functions.
pub fn call_function(
    host: &mut dyn SplHost,
    name: &str,
    args: &[Value],
) -> Option<RtResult<Value>> {
    if name.bytes().any(|b| b.is_ascii_uppercase()) {
        functions::call(host, &name.to_ascii_lowercase(), args)
    } else {
        functions::call(host, name, args)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn quick_readers_are_the_state_only_methods() {
        use super::{quick_reader, QuickRead};
        assert_eq!(
            quick_reader("SplDoublyLinkedList", "top"),
            Some(QuickRead::ListTop)
        );
        assert_eq!(
            quick_reader("SplDoublyLinkedList", "bottom"),
            Some(QuickRead::ListBottom)
        );
        assert_eq!(
            quick_reader("SplDoublyLinkedList", "count"),
            Some(QuickRead::ListCount)
        );
        assert_eq!(
            quick_reader("SplFixedArray", "getSize"),
            Some(QuickRead::FixedSize)
        );
        assert_eq!(
            quick_reader("SplFixedArray", "count"),
            Some(QuickRead::FixedSize)
        );
        // `isEmpty()` may call a user `count()`; SplQueue's own methods
        // are only `enqueue`/`dequeue`; other names go the general way.
        assert_eq!(quick_reader("SplDoublyLinkedList", "isEmpty"), None);
        assert_eq!(quick_reader("SplQueue", "count"), None);
        assert_eq!(
            quick_reader("SplObjectStorage", "count"),
            Some(QuickRead::StorageCount)
        );
        assert_eq!(quick_reader("MultipleIterator", "count"), None);
        assert_eq!(
            quick_reader("ArrayObject", "count"),
            Some(QuickRead::ArrayCount)
        );
        assert_eq!(
            quick_reader("ArrayIterator", "count"),
            Some(QuickRead::ArrayCount)
        );
        assert_eq!(
            quick_reader("ArrayIterator", "current"),
            Some(QuickRead::ArrayCurrent)
        );
        assert_eq!(quick_reader("ArrayIterator", "next"), None);
        assert_eq!(quick_reader("ArrayObject", "current"), None);
        assert_eq!(quick_reader("SplHeap", "top"), None);
        assert_eq!(quick_reader("SplDoublyLinkedList", "pop"), None);
    }

    #[test]
    fn quick_callers_are_the_declared_methods() {
        use super::{quick_caller, QuickCall};
        assert_eq!(
            quick_caller("ArrayObject", "offsetSet"),
            Some(QuickCall::ArraySet)
        );
        assert_eq!(
            quick_caller("ArrayIterator", "offsetGet"),
            Some(QuickCall::ArrayGet)
        );
        assert_eq!(
            quick_caller("ArrayIterator", "next"),
            Some(QuickCall::ArrayNext)
        );
        assert_eq!(quick_caller("ArrayObject", "next"), None);
        // A method is asked about under the class that declares it.
        assert_eq!(
            quick_caller("SplQueue", "enqueue"),
            Some(QuickCall::ListPush)
        );
        assert_eq!(quick_caller("SplQueue", "push"), None);
        assert_eq!(
            quick_caller("SplHeap", "insert"),
            Some(QuickCall::HeapInsert)
        );
        assert_eq!(quick_caller("SplMinHeap", "insert"), None);
        assert_eq!(
            quick_caller("SplPriorityQueue", "extract"),
            Some(QuickCall::QueueExtract)
        );
        // Deprecated aliases and the classes sharing a state stay out.
        assert_eq!(quick_caller("SplObjectStorage", "contains"), None);
        assert_eq!(quick_caller("MultipleIterator", "offsetExists"), None);
        assert_eq!(quick_caller("SplDoublyLinkedList", "top"), None);
        assert_eq!(QuickCall::ArrayAppend.native_method(), Some("offsetSet"));
        assert_eq!(QuickCall::QueueInsert.native_method(), Some("compare"));
        assert_eq!(QuickCall::HeapExtract.native_method(), Some("compare"));
        assert_eq!(QuickCall::StorageGet.native_method(), Some("getHash"));
        assert_eq!(QuickCall::ListPop.native_method(), None);
        assert_eq!(QuickCall::ArraySet.native_method(), None);
    }

    #[test]
    fn plain_truth_is_what_needs_no_host() {
        use super::plain_truth;
        use php_runtime::Value;
        assert_eq!(plain_truth(&Value::Null), Some(false));
        assert_eq!(plain_truth(&Value::Bool(true)), Some(true));
        assert_eq!(plain_truth(&Value::Int(0)), Some(false));
        assert_eq!(plain_truth(&Value::Int(-1)), Some(true));
        assert_eq!(plain_truth(&Value::Float(0.0)), Some(false));
        assert_eq!(plain_truth(&Value::Float(0.5)), Some(true));
        // NaN is true with a warning: the handler's.
        assert_eq!(plain_truth(&Value::Float(f64::NAN)), None);
        assert_eq!(plain_truth(&Value::from("")), Some(false));
        assert_eq!(plain_truth(&Value::from("0")), Some(false));
        assert_eq!(plain_truth(&Value::from("0.0")), Some(true));
        assert_eq!(plain_truth(&Value::empty_array()), Some(false));
    }

    use super::lower_in;

    /// The stack lower-casing `call_method` uses: names that fit come back
    /// lower-cased, longer ones are left to the allocating path.
    #[test]
    fn lower_in_lower_cases_names_that_fit() {
        let mut buf = [0u8; 64];
        assert_eq!(lower_in(&mut buf, "FilterIterator"), Some("filteriterator"));
        assert_eq!(
            lower_in(&mut buf, "getInnerIterator"),
            Some("getinneriterator")
        );
        assert_eq!(lower_in(&mut buf, ""), Some(""));
        let long = "A".repeat(65);
        assert_eq!(lower_in(&mut buf, &long), None);
        assert_eq!(
            lower_in(&mut buf, &"B".repeat(64)),
            Some("b".repeat(64).as_str())
        );
    }
}
