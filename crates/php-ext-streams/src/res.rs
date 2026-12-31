// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Stream and stream-context resources.
//!
//! A stream resource's payload shares a [`StreamCell`] (the library
//! [`Stream`] plus VM-side data). A registry maps library stream ids to
//! cells so values the library hands back (`$this->stream` of user filters,
//! streams returned by user wrappers) can be turned into resources again.
//! When the last reference goes away the stream is closed; if closing needs
//! PHP code (user-space wrapper or filter) and no native call is running,
//! the stream is queued and closed by the next stream function or at
//! request shutdown.

use php_runtime::{Kind, Owned};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell, RefMut};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use php_runtime::{Resource, Value};
use php_streams::context::{ContextRef, StreamContext};
use php_streams::stream::Stream;
use php_vm::ext::{Args, VmResult};
use php_vm::vm::Throw;
use php_vm::Vm;

use crate::bridge;

/// Resource type name of streams.
pub const STREAM: &str = "stream";
/// Resource type name of persistent streams.
pub const PERSISTENT_STREAM: &str = "persistent stream";
/// Resource type name of stream contexts.
pub const CONTEXT: &str = "stream-context";

/// The shared state behind a stream resource: with the stream, the
/// `php_stream` of php-src (240 bytes, `zend_mm`'s 256 bin with the `Rc`
/// counts).
pub struct StreamCell {
    stream: RefCell<Option<Stream>>,
    id: Cell<u64>,
    handle: Cell<i64>,
    /// Opened with `pfsockopen()`.
    pub persistent: bool,
    /// `stream->ctx`: the resource of the context the stream was opened
    /// with, one reference to it (`php_stream_context_set()`'s
    /// `GC_ADDREF`), given back when the stream closes.
    ctx_keep: Cell<Option<Resource>>,
    /// `fclose()` was called while the stream was in use: close it when
    /// the running operation ends.
    close_requested: Cell<bool>,
    /// Being closed by `fclose()`: its resource is still valid
    /// (`_php_stream_free()` flushes before `zend_list_close()`).
    fclosing: Cell<bool>,
    /// A stand-in for a stream that has no resource of its own (opened by
    /// `file_get_contents()`, `include`, ...) while its user filter runs:
    /// never holds the stream, which is busy.
    proxy: bool,
    /// One of the CLI's `STDIN`, `STDOUT` and `STDERR`
    /// ([`new_std_stream`]). Not told by its number: under the other SAPIs
    /// 1 to 3 are the script's own first resources.
    std: bool,
}

impl std::fmt::Debug for StreamCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamCell")
            .field("stream", &self.stream)
            .field("id", &self.id)
            .field("handle", &self.handle)
            .field("persistent", &self.persistent)
            .finish_non_exhaustive()
    }
}

impl StreamCell {
    /// Borrows the stream, `None` when closed or already in use (a user
    /// callback operating on the stream it was called for).
    pub fn get(&self) -> Option<RefMut<'_, Stream>> {
        let b = self.stream.try_borrow_mut().ok()?;
        RefMut::filter_map(b, Option::as_mut).ok()
    }

    /// Whether the stream has been closed.
    pub fn is_closed(&self) -> bool {
        !self.proxy && self.stream.try_borrow().is_ok_and(|s| s.is_none())
    }

    /// Removes the stream (for closing).
    pub fn take(&self) -> Option<Stream> {
        self.stream.try_borrow_mut().ok()?.take()
    }

    /// Drops the stream where it lies (no move out of the cell): only for
    /// a stream whose drop runs no PHP code ([`runs_no_php`]), which
    /// therefore cannot find its cell still borrowed.
    pub(crate) fn drop_in_place(&self) {
        if let Ok(mut s) = self.stream.try_borrow_mut() {
            *s = None;
        }
    }

    /// Asks for the stream to be closed when its running operation ends.
    pub fn request_close(&self) {
        self.close_requested.set(true);
    }

    /// The library stream id.
    pub fn id(&self) -> u64 {
        self.id.get()
    }

    /// Replaces the stream behind the resource (e.g. a TLS upgrade of a
    /// socket), keeping the resource identity. Returns the old stream.
    pub fn replace_stream(self: &Rc<Self>, new: Stream) -> Option<Stream> {
        let new_id = new.id();
        let old = self.stream.try_borrow_mut().ok()?.replace(new);
        if new_id == self.id.get() {
            // Its own stream come back (`SplFileObject` between calls).
            return old;
        }
        STREAMS.with(|m| {
            let mut m = m.borrow_mut();
            m.remove(self.id.get());
            m.insert(new_id, self);
        });
        self.id.set(new_id);
        old
    }

    /// Whether this is the CLI's `STDIN`, `STDOUT` or `STDERR`.
    pub fn is_std(&self) -> bool {
        self.std
    }

    /// The resource handle number.
    pub fn handle(&self) -> i64 {
        self.handle.get()
    }

    /// Keeps a context resource alive with the stream
    /// (`stream->ctx = context->res`).
    pub fn keep_context(&self, v: Value) {
        if let Owned::Resource(r) = v.into_owned() {
            self.ctx_keep.set(Some(r));
        }
    }

    /// The last step of `_php_stream_free()`,
    /// `zend_list_delete(context->res)`: the closed stream gives back its
    /// reference to its context's resource.
    pub(crate) fn release_context(&self) {
        drop(self.ctx_keep.take());
    }
}

/// Whether closing `s` runs PHP code.
/// Whether `s` was opened through a user-space wrapper (file or directory).
pub fn is_user_stream(s: &Stream) -> bool {
    s.ops().is_userspace()
        || s.wrapper()
            .is_some_and(|w| w.label == php_streams::user::LABEL)
}

fn needs_vm(s: &Stream) -> bool {
    is_user_stream(s)
        || s.read_filters
            .iter()
            .chain(s.write_filters.iter())
            .any(|f| f.filter.label() == "user-filter")
}

impl Drop for StreamCell {
    fn drop(&mut self) {
        if self.proxy {
            return;
        }
        let _ = STREAMS.try_with(|m| {
            if let Ok(mut m) = m.try_borrow_mut() {
                m.remove(self.id.get());
            }
        });
        let Some(mut s) = self.stream.get_mut().take() else {
            return;
        };
        // The resource is gone: user filters see `$this->stream === null`.
        let id = s.id();
        let _ = RELEASED.try_with(|r| r.borrow_mut().push(id));
        if needs_vm(&s) && !bridge::has_vm() {
            // Released by the executor itself (a CV going out of scope):
            // the close runs PHP code, so it waits for the next safe point
            // (`zend_list_free` closes at once in php-src).
            let ctx = self.ctx_keep.take();
            php_vm::object::queue_close(Box::new(move |vm| {
                let r = bridge::run(vm, || s.close());
                drop(s);
                drop(ctx);
                unrelease(id);
                crate::process::reap(id);
                r.map(|_| ())
            }));
        } else {
            s.close();
            unrelease(id);
            crate::process::reap(id);
        }
    }
}

/// A stream resource shares its [`StreamCell`] (`zend_resource.ptr` is the
/// `php_stream`): [`stream_resource`] makes one.
///
/// The memory stream a `php://temp` or `data:` stream encloses is a
/// resource of its own (`php_stream_temp_create()` registers it;
/// `php_stream_encloses()` sets `PHP_STREAM_FLAG_NO_FCLOSE` on it). It
/// refers to the enclosing stream's cell without keeping it alive, and
/// stands for that stream, which reads and writes through it.
fn stream_resource(handle: i64, ty: &'static str, cell: &Rc<StreamCell>) -> Resource {
    Resource::with_handle_rc(handle, ty, Rc::clone(cell) as Rc<dyn std::any::Any>)
}

/// The live streams by library id, which php-src has no table of: it
/// finds a stream from its resource, which `EG(regular_list)` holds
/// (php-runtime's [`Resource::find`]). So the table's own blocks are not
/// the request's memory: they are made and freed in
/// [`persistent_if`](php_streams::sys::persistent_if)'s scope, as
/// `pemalloc()` blocks are, which `memory_get_usage()` does not count. It
/// allocates nothing until the request's first stream and is dropped at
/// request shutdown ([`Registry::end_request`]). The CLI opens `STDIN`,
/// `STDOUT` and `STDERR` when it makes the VM, before the request starts
/// (php-src's `cli_register_file_handles()` runs after `RINIT`), so their
/// entries are in slots of their own, which allocate nothing: a table made
/// then would be freed by the request's first growth, which `zend_test`'s
/// custom heap handlers would see as a block they never saw made.
struct Registry {
    /// Resources 1 to 3, by handle: the CLI's `STDIN`, `STDOUT` and
    /// `STDERR` (in another SAPI, the request's first streams).
    std: [(u64, Weak<StreamCell>); 3],
    table: FxHashMap<u64, Weak<StreamCell>>,
}

impl Registry {
    const fn new() -> Self {
        Self {
            std: [(0, Weak::new()), (0, Weak::new()), (0, Weak::new())],
            table: FxHashMap::with_hasher(rustc_hash::FxBuildHasher),
        }
    }

    /// Registers stream `id` of `cell`: resources 1 to 3 in their slots.
    #[inline]
    fn insert(&mut self, id: u64, cell: &Rc<StreamCell>) {
        // One compare for the usual resource, numbered 4 and up.
        let i = cell.handle().wrapping_sub(1);
        if (0..3).contains(&i) {
            let slot = usize::try_from(i).ok().and_then(|i| self.std.get_mut(i));
            if let Some(e) = slot.filter(|e| e.1.strong_count() == 0 || e.0 == id) {
                *e = (id, Rc::downgrade(cell));
                return;
            }
        }
        if self.table.len() == self.table.capacity() {
            self.make_room();
        }
        self.table.insert(id, Rc::downgrade(cell));
    }

    /// Room for one more stream: the table grows, or rehashes in place,
    /// outside the request's memory (see [`Registry`]).
    #[cold]
    #[inline(never)]
    fn make_room(&mut self) {
        php_streams::sys::persistent_if(true, || self.table.reserve(1));
    }

    /// Unregisters stream `id`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // in every stream cell's drop
    fn remove(&mut self, id: u64) {
        if self.table.remove(&id).is_none() {
            if let Some(e) = self.std.iter_mut().find(|e| e.0 == id) {
                *e = (0, Weak::new());
            }
        }
    }

    /// The live cell of stream `id`.
    #[inline]
    fn get(&self, id: u64) -> Option<Rc<StreamCell>> {
        match self.table.get(&id) {
            Some(w) => w.upgrade(),
            None => self
                .std
                .iter()
                .find(|e| e.0 == id)
                .and_then(|e| e.1.upgrade()),
        }
    }

    /// Every live cell.
    fn cells(&self) -> Vec<Rc<StreamCell>> {
        self.std
            .iter()
            .map(|e| &e.1)
            .chain(self.table.values())
            .filter_map(Weak::upgrade)
            .collect()
    }

    /// `zend_destroy_rsrc_list(&EG(regular_list))`, once every stream the
    /// request opened is closed: the table goes with its request. A stream
    /// still open (one opened while the others closed) keeps it.
    fn end_request(&mut self) {
        self.table
            .retain(|_, w| w.upgrade().is_some_and(|c| !c.is_closed()));
        if self.table.is_empty() {
            let old = std::mem::replace(
                &mut self.table,
                FxHashMap::with_hasher(rustc_hash::FxBuildHasher),
            );
            php_streams::sys::persistent_if(true, || drop(old));
        }
    }
}

// The registries keyed by stream id or address hash with `FxHash` (one
// multiply), not SipHash: every stream open and close touches them.
thread_local! {
    static STREAMS: RefCell<Registry> = const { RefCell::new(Registry::new()) };
    /// Streams a fatal error left open (see [`park_bailed`]).
    static BAILED: RefCell<Vec<Stream>> = const { RefCell::new(Vec::new()) };
    /// Streams whose resource was released while they still close (one per
    /// nested release: a stack, searched from the top).
    static RELEASED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    /// Persistent ids of open persistent streams.
    static PERSISTENT: RefCell<HashMap<String, u64>> = RefCell::new(HashMap::new());
    /// `FG(default_context)`: the resource and its library context.
    static DEFAULT_CONTEXT: RefCell<Option<(Resource, ContextRef)>> = const { RefCell::new(None) };
    /// The enclosed-stream resources ([`register_enclosed`]) by the library id of
    /// their enclosing stream.
    static ENCLOSED: RefCell<FxHashMap<u64, Resource>> =
        const { RefCell::new(FxHashMap::with_hasher(rustc_hash::FxBuildHasher)) };
}

/// Stream `id` finished closing after its resource was released.
fn unrelease(id: u64) {
    release_enclosed(id);
    let _ = RELEASED.try_with(|r| {
        let mut r = r.borrow_mut();
        if let Some(i) = r.iter().rposition(|&x| x == id) {
            r.swap_remove(i);
        }
    });
}

/// Whether `php_stream_temp_create()` backs a stream of this type with an
/// enclosed memory stream resource.
fn has_enclosed_stream(s: &Stream) -> bool {
    matches!(s.ops_label(), "TEMP" | "RFC2397")
}

/// Registers the enclosed-stream resource of `cell`, numbered right after
/// the enclosing stream's (`php_stream_memory_create()` inside
/// `php_stream_temp_create()`).
fn register_enclosed(cell: &Rc<StreamCell>, number: Option<i64>) {
    let data: Weak<dyn std::any::Any> = Rc::downgrade(cell) as Weak<StreamCell>;
    let inner = match number {
        Some(n) => Resource::with_handle_weak(n, STREAM, data),
        None => Resource::new_weak(STREAM, data),
    };
    ENCLOSED.with(|m| m.borrow_mut().insert(cell.id(), inner));
}

/// Whether `r` is the enclosed memory stream of a `php://temp` or `data:`
/// stream (`PHP_STREAM_FLAG_NO_FCLOSE`: `fclose()` refuses it).
pub fn is_enclosed(r: &Resource) -> bool {
    r.is_weak()
}

/// `php_stream_free_enclosed()`: the enclosing stream `id` was closed, so
/// its enclosed-stream resource is freed too (and what is known of `id` as a
/// server socket).
pub fn release_enclosed(id: u64) {
    crate::xport::forget_server(id);
    // (A stream may go as late as the thread itself.)
    let r = ENCLOSED.try_with(|m| {
        let mut m = m.borrow_mut();
        if m.is_empty() {
            None
        } else {
            m.remove(&id)
        }
    });
    if let Ok(Some(r)) = r {
        r.close();
    }
}

/// Wraps a library stream in a new resource.
pub fn new_stream(stream: Stream, wrapper_data: Option<Value>) -> Value {
    new_stream_ex(stream, wrapper_data, false)
}

/// Wraps a library stream in a new (optionally persistent) resource.
pub fn new_stream_ex(mut stream: Stream, wrapper_data: Option<Value>, persistent: bool) -> Value {
    // The stream keeps the context it was made with, the default one
    // included: `php_stream_xport_create()` sets any context on a socket
    // (main/streams/transports.c), so every socket made without one shares
    // `FG(default_context)`. A wrapper's open leaves the default context
    // off (`php_stream_open_wrapper_ex()`, [`php_streams::open`]).
    // The user-space wrapper object (`wrapper_data` in the meta data).
    if wrapper_data.is_some() {
        stream.wrapper_object = wrapper_data;
    }
    let id = stream.id();
    let number = stream.resource_number();
    let encloses = has_enclosed_stream(&stream);
    // `php_stream_context_set()`: the stream holds its context's resource;
    // a directory stream does not attach its context.
    let ctx_keep = stream
        .context
        .as_ref()
        .filter(|_| !stream.has_flag(php_streams::stream::flags::IS_DIR))
        .and_then(context_resource);
    let cell = Rc::new(StreamCell {
        ctx_keep: Cell::new(ctx_keep),
        stream: RefCell::new(Some(stream)),
        id: Cell::new(id),
        handle: Cell::new(0),
        persistent,
        proxy: false,
        std: false,
        close_requested: Cell::new(false),
        fclosing: Cell::new(false),
    });
    let ty = if persistent {
        PERSISTENT_STREAM
    } else {
        STREAM
    };
    // The number the stream took when it was allocated (`php_stream_alloc`).
    let r = stream_resource(number.unwrap_or_else(Resource::take_number), ty, &cell);
    cell.handle.set(r.handle());
    STREAMS.with(|m| m.borrow_mut().insert(id, &cell));
    if encloses {
        register_enclosed(&cell, number.map(|n| n + 1));
    }
    Value::Resource(r)
}

/// Wraps a socket stream; with a persistent id it becomes a `persistent
/// stream` found again by [`persistent_stream`].
pub fn new_persistent(stream: Stream, pid: Option<String>) -> Value {
    let id = stream.id();
    let v = new_stream_ex(stream, None, pid.is_some());
    if let Some(p) = pid {
        PERSISTENT.with(|m| m.borrow_mut().insert(p, id));
    }
    v
}

/// Closes the stream of resource `v`, which failed to come up (a
/// connection whose TLS handshake failed: `php_stream_close()` in
/// `php_stream_xport_create()` once the stream had its resource).
pub fn close_failed(v: &Value) {
    let Kind::Resource(r) = v.kind() else {
        return;
    };
    let cell = cell_of(r);
    if let Some(mut s) = cell.as_ref().and_then(|c| c.take()) {
        s.close();
    }
    r.close();
    if let Some(c) = cell {
        c.release_context();
    }
}

/// `php_stream_from_persistent_id()`: the live stream opened with `pid`.
pub fn persistent_stream(pid: &str) -> Option<Value> {
    let id = PERSISTENT.with(|m| m.borrow().get(pid).copied())?;
    let v = stream_value_by_id(id);
    if v.is_none() {
        PERSISTENT.with(|m| m.borrow_mut().remove(pid));
    }
    v
}

/// Wraps the stream of `STDIN`, `STDOUT` or `STDERR` in a resource with the
/// fixed handle 1, 2 or 3.
pub fn new_std_stream(stream: Stream, handle: i64) -> Value {
    let id = stream.id();
    let cell = Rc::new(StreamCell {
        stream: RefCell::new(Some(stream)),
        id: Cell::new(id),
        handle: Cell::new(handle),
        persistent: false,
        ctx_keep: Cell::new(None),
        proxy: false,
        std: true,
        close_requested: Cell::new(false),
        fclosing: Cell::new(false),
    });
    let r = stream_resource(handle, STREAM, &cell);
    STREAMS.with(|m| m.borrow_mut().insert(id, &cell));
    Value::Resource(r)
}

/// The cell of a stream resource (open or not). An enclosed-stream
/// resource gives its enclosing stream's.
#[inline]
pub fn cell_of(r: &Resource) -> Option<Rc<StreamCell>> {
    r.rc::<StreamCell>().or_else(|| r.upgrade::<StreamCell>())
}

/// The library stream id of a stream resource.
pub fn stream_id_of(r: &Resource) -> Option<u64> {
    cell_of(r).map(|c| c.id())
}

/// The live stream cell with library id `id`.
pub(crate) fn cell_by_id(id: u64) -> Option<Rc<StreamCell>> {
    STREAMS.with(|m| m.borrow().get(id))
}

/// A resource value for the live stream with library id `id`.
pub fn stream_value_by_id(id: u64) -> Option<Value> {
    let cell = STREAMS.with(|m| m.borrow().get(id))?;
    if cell.is_closed() {
        return None;
    }
    Some(Value::Resource(resource_of_cell(&cell)))
}

/// `$this->stream` for a user filter of stream `id`: its resource; `null`
/// while the resource is being closed (`res->type < 0`); for a stream
/// without a resource of its own, a stand-in resource that functions see
/// as a busy stream (`feof()` reports the filter-time EOF flag).
pub fn filter_stream_value(id: u64) -> Value {
    if RELEASED.with(|r| r.borrow().contains(&id)) {
        return Value::Null;
    }
    let cell = STREAMS.with(|m| m.borrow().get(id));
    match cell {
        // fclose(): the resource is still valid while the stream closes.
        Some(c) if c.is_closed() && c.fclosing.get() => Value::Resource(resource_of_cell(&c)),
        Some(c) if c.is_closed() => Value::Null,
        Some(_) => stream_value_by_id(id).unwrap_or(Value::Null),
        None => {
            let cell = Rc::new(StreamCell {
                stream: RefCell::new(None),
                id: Cell::new(id),
                handle: Cell::new(0),
                persistent: false,
                ctx_keep: Cell::new(None),
                proxy: true,
                std: false,
                close_requested: Cell::new(false),
                fclosing: Cell::new(false),
            });
            let r = stream_resource(Resource::take_number(), STREAM, &cell);
            cell.handle.set(r.handle());
            Value::Resource(r)
        }
    }
}

/// Closes the streams whose last reference went while the request ended
/// ([`StreamCell`]'s `Drop`).
pub fn close_released(vm: &mut Vm) {
    if let Err(Throw::Exception(e)) = vm.run_released_destructors() {
        vm.report_uncaught(&e);
    }
}

/// Closes `s` as `zend_close_rsrc_list()` does: nothing executes that could
/// catch an exception a callback throws, so it is reported at once and ends
/// this close only.
fn close_at_end(vm: &mut Vm, mut s: Stream) {
    if let Err(Throw::Exception(e)) = bridge::run(vm, || s.close()) {
        vm.report_uncaught(&e);
    }
}

/// Keeps a stream without a resource of its own (opened by `include`) that
/// a fatal error interrupted open until request shutdown: `zend_bailout()`
/// skips its `php_stream_close()`, so php-src finds it in
/// `EG(regular_list)` there.
pub fn park_bailed(s: Stream) {
    BAILED.with(|b| b.borrow_mut().push(s));
}

/// `zend_close_rsrc_list()` for the [`park_bailed`] streams: newest first;
/// a fatal error raised by one `stream_close()` does not stop the others
/// (each close runs in its own `zend_try`), and streams parked meanwhile
/// (an `include` inside `stream_close()` that bails out again, GH-20286)
/// are closed from the top again.
fn close_bailed(vm: &mut Vm) {
    loop {
        let next = BAILED.with(|b| {
            let mut b = b.borrow_mut();
            let i = b
                .iter()
                .enumerate()
                .max_by_key(|(_, s)| s.id())
                .map(|(i, _)| i)?;
            Some(b.swap_remove(i))
        });
        let Some(s) = next else {
            break;
        };
        close_at_end(vm, s);
    }
}

/// Request shutdown: closes every stream still open, most recent first
/// (`zend_close_rsrc_list`).
pub fn shutdown(vm: &mut Vm) {
    close_released(vm);
    close_bailed(vm);
    let mut cells: Vec<Rc<StreamCell>> = STREAMS.with(|m| m.borrow().cells());
    cells.sort_by_key(|c| std::cmp::Reverse(c.handle()));
    for c in cells {
        if c.is_std() {
            // STDIN/STDOUT/STDERR keep their descriptors (NO_CLOSE), but
            // their write filters are flushed when the resource list is
            // destroyed.
            let filtered = c.get().is_some_and(|s| !s.write_filters.is_empty());
            if let Some(s) = filtered.then(|| c.take()).flatten() {
                close_at_end(vm, s);
            }
            continue;
        }
        if let Some(s) = c.take() {
            close_at_end(vm, s);
            crate::process::reap(c.id());
        }
        c.release_context();
        close_bailed(vm);
    }
    close_released(vm);
    close_bailed(vm);
    let _ = STREAMS.try_with(|m| {
        if let Ok(mut m) = m.try_borrow_mut() {
            m.end_request();
        }
    });
    // What belonged to the streams closed here.
    let enclosed = ENCLOSED.with(|m| std::mem::take(&mut *m.borrow_mut()));
    enclosed.values().for_each(Resource::close);
    crate::xport::forget_servers();
    // `FG(default_context) = NULL` (`PHP_RINIT_FUNCTION(basic)`): a
    // `stream_context_set_default()` stays with its own request.
    php_streams::context::set_default_context(None);
    DEFAULT_CONTEXT.with(|d| *d.borrow_mut() = None);
}

/// Runs `f` (closing the stream of `cell`) as `fclose()` does: user
/// filters still see the stream's resource.
pub fn fclosing<R>(cell: &StreamCell, f: impl FnOnce() -> R) -> R {
    let was = cell.fclosing.replace(true);
    let r = f();
    cell.fclosing.set(was);
    r
}

/// `get_resources()`: the resources of `EG(regular_list)`, by number,
/// closed ones included (as `Unknown`). The filters detached from their
/// streams lose the reference their attaching kept first.
pub fn live_resources() -> Vec<(i64, &'static str, Value)> {
    crate::userfilter::prune_filters();
    Resource::listed()
        .into_iter()
        .map(|(h, r)| (h, r.kind(), Value::Resource(r)))
        .collect()
}

// ---------------------------------------------------------------------------
// Contexts
// ---------------------------------------------------------------------------

/// Creates a context resource.
pub fn new_context(ctx: StreamContext) -> Value {
    new_context_shared(&ctx.shared())
}

/// Creates the resource of context `lib` (`php_stream_context_alloc()`'s
/// `zend_register_resource()`): the context is the resource's payload, and
/// knows its number (`context->res`).
fn new_context_shared(lib: &ContextRef) -> Value {
    let r = Resource::new_rc(CONTEXT, Rc::clone(lib) as Rc<dyn std::any::Any>);
    lib.set_res(r.handle());
    Value::Resource(r)
}

/// The context of a context resource.
pub fn ctx_cell_of(r: &Resource) -> Option<ContextRef> {
    if r.is_closed() {
        return None;
    }
    r.rc::<StreamContext>()
}

/// The resource of a library context (user wrappers' `$context`): the
/// context's own, one more reference to it (`GC_ADDREF(context->res)` in
/// `user_stream_create_object()`).
pub fn context_value(ctx: &ContextRef) -> Value {
    context_resource(ctx).map_or(Value::Null, Value::Resource)
}

/// The resource of a library context, while it is listed.
fn context_resource(ctx: &ContextRef) -> Option<Resource> {
    own_resource(ctx.res(), |r| {
        ctx_cell_of(r).is_some_and(|o| Rc::ptr_eq(&o, ctx))
    })
}

/// The listed resource numbered `handle`, if `is_it` says it is the one
/// sought (the number of a resource that was freed may be another's now).
fn own_resource(handle: i64, is_it: impl FnOnce(&Resource) -> bool) -> Option<Resource> {
    Resource::find(handle).filter(|r| is_it(r))
}

/// The resource of stream `cell`: its own, one more reference to it
/// (`stream->res`), or, if that went, a new one with its number.
fn resource_of_cell(cell: &Rc<StreamCell>) -> Resource {
    let ty = if cell.persistent {
        PERSISTENT_STREAM
    } else {
        STREAM
    };
    own_resource(cell.handle(), |r| {
        r.rc::<StreamCell>().is_some_and(|c| Rc::ptr_eq(&c, cell))
    })
    .unwrap_or_else(|| stream_resource(cell.handle(), ty, cell))
}

/// `FG(default_context)` if it has been created.
pub fn existing_default_context() -> Option<ContextRef> {
    DEFAULT_CONTEXT.with(|d| d.borrow().as_ref().map(|(_, c)| Rc::clone(c)))
}

/// Worker mode: a default context one client's request created goes with
/// that request; one the worker script had made before stays.
pub(crate) fn worker_request(phase: php_vm::ext::WorkerPhase) {
    use php_vm::ext::WorkerPhase;
    thread_local! {
        static KEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    match phase {
        WorkerPhase::Begin => KEPT.set(existing_default_context().is_some()),
        WorkerPhase::End if !KEPT.get() => {
            php_streams::context::set_default_context(None);
            let gone = DEFAULT_CONTEXT.with(|d| d.borrow_mut().take());
            drop(gone);
        }
        WorkerPhase::End | WorkerPhase::IniRestored => {}
    }
}

/// `FG(default_context)`, created on first use.
pub fn default_context() -> Resource {
    with_default_context(|r, _| r.clone())
}

/// The library context of `FG(default_context)`, created on first use
/// (`php_stream_context_from_zval(NULL, 0)`, for every `fopen()` without
/// a context).
pub fn default_context_lib() -> ContextRef {
    with_default_context(|_, c| Rc::clone(c))
}

fn with_default_context<R>(f: impl FnOnce(&Resource, &ContextRef) -> R) -> R {
    DEFAULT_CONTEXT.with(|d| {
        let mut d = d.borrow_mut();
        if let Some((r, c)) = d.as_ref() {
            return f(r, c);
        }
        let ctx = StreamContext::new();
        let lib = ctx.shared();
        let Owned::Resource(r) = new_context_shared(&lib).into_owned() else {
            unreachable!("new_context returns a resource")
        };
        let out = f(&r, &lib);
        php_streams::context::set_default_context(Some(&lib));
        *d = Some((r, lib));
        out
    })
}

// ---------------------------------------------------------------------------
// Argument helpers
// ---------------------------------------------------------------------------

/// The running function's name (for messages).
pub fn fname(a: &Args) -> String {
    a.func
        .as_ref()
        .map_or_else(String::new, |f| f.name.to_string_lossy())
}

/// Argument `n` (0-based) as a resource, with ZPP's `TypeError`.
pub fn resource_arg(vm: &mut Vm, a: &Args, n: usize) -> VmResult<Resource> {
    match a.at(n).into_owned() {
        Owned::Resource(r) => Ok(r),
        other => Err(a.type_error(
            vm,
            n + 1,
            &format!(
                "must be of type resource, {} given",
                bridge::given_type(&Value::from(other))
            ),
        )),
    }
}

/// The cell of `r` when both the resource and its stream are open.
fn open_cell(r: &Resource) -> Option<Rc<StreamCell>> {
    if r.is_closed() {
        return None;
    }
    cell_of(r).filter(|c| !c.is_closed())
}

/// `PHP_Z_PARAM_STREAM`: argument `n` as an open stream.
pub fn stream_arg(vm: &mut Vm, a: &Args, n: usize) -> VmResult<Rc<StreamCell>> {
    // The argument read in place (`Z_PARAM_RESOURCE` takes no reference):
    // every stream function comes here.
    if let Some(Kind::Resource(r)) = a.values.get(n).map(Value::kind) {
        if let Some(c) = open_cell(r) {
            return Ok(c);
        }
    }
    let r = resource_arg(vm, a, n)?;
    match open_cell(&r) {
        Some(c) => Ok(c),
        None => Err(a.type_error(vm, n + 1, "must be an open stream resource")),
    }
}

/// `PHP_Z_PARAM_STREAM` returning the resource too.
pub fn stream_arg_res(vm: &mut Vm, a: &Args, n: usize) -> VmResult<(Resource, Rc<StreamCell>)> {
    if let Some(Kind::Resource(r)) = a.values.get(n).map(Value::kind) {
        if let Some(c) = open_cell(r) {
            return Ok((r.clone(), c));
        }
    }
    let r = resource_arg(vm, a, n)?;
    match open_cell(&r) {
        Some(c) => Ok((r, c)),
        None => Err(a.type_error(vm, n + 1, "must be an open stream resource")),
    }
}

/// The open stream behind a resource, or the "not a valid stream
/// resource" `TypeError`.
pub fn stream_of_resource(vm: &mut Vm, a: &Args, r: &Resource) -> VmResult<Rc<StreamCell>> {
    match cell_of(r) {
        Some(c) if !r.is_closed() && !c.is_closed() => Ok(c),
        _ => Err(vm.throw(
            "TypeError",
            &format!(
                "{}(): supplied resource is not a valid stream resource",
                fname(a)
            ),
        )),
    }
}

/// `php_stream_context_from_zval`: argument `n` as a context; `null` gives
/// the default context unless `no_default`.
pub fn context_arg(
    vm: &mut Vm,
    a: &Args,
    n: usize,
    no_default: bool,
) -> VmResult<Option<ContextRef>> {
    match a.at(n).into_owned() {
        Owned::Null => {
            if no_default {
                crate::errors::set_operation_context(None);
                Ok(None)
            } else {
                // Errors report with the default context when the
                // operation has none (`errors::report`): the operation
                // keeps no reference of its own.
                crate::errors::set_operation_context(None);
                Ok(Some(default_context_lib()))
            }
        }
        Owned::Resource(r) => match ctx_cell_of(&r) {
            Some(c) => {
                crate::errors::set_operation_context(Some(Rc::clone(&c)));
                Ok(Some(c))
            }
            None => Err(vm.throw(
                "TypeError",
                &format!(
                    "{}(): supplied resource is not a valid Stream-Context resource",
                    fname(a)
                ),
            )),
        },
        other => Err(a.type_error(
            vm,
            n + 1,
            &format!(
                "must be of type resource or null, {} given",
                bridge::given_type(&Value::from(other))
            ),
        )),
    }
}

/// A `string` argument as bytes.
pub fn str_arg(a: &Args, n: usize) -> Vec<u8> {
    a.str(n).as_bytes().to_vec()
}

/// A path argument (`Z_PARAM_PATH`): rejects embedded NUL bytes.
pub fn path_arg(vm: &mut Vm, a: &Args, n: usize) -> VmResult<Vec<u8>> {
    let s = str_arg(a, n);
    if php_streams::util::has_nul(&s) {
        return Err(a.value_error(vm, n + 1, "must not contain any null bytes"));
    }
    Ok(s)
}

/// [`path_arg`] as the argument's string itself: no copy of the bytes
/// (the stat family runs for every `file_exists()`).
pub fn path_zstr(vm: &mut Vm, a: &Args, n: usize) -> VmResult<php_runtime::ZStr> {
    let s = a.str(n);
    if php_streams::util::has_nul(s.as_bytes()) {
        return Err(a.value_error(vm, n + 1, "must not contain any null bytes"));
    }
    Ok(s)
}

/// Whether an operation on `s` can run no PHP code: a plain-file, memory
/// or temp stream (no user wrapper, no `php://output`) with no filter (a
/// user filter's callbacks) and no context (its notifier, called when the
/// stream reaches EOF).
#[inline]
pub(crate) fn runs_no_php(s: &Stream) -> bool {
    s.context.is_none()
        && s.read_filters.is_empty()
        && s.write_filters.is_empty()
        && s.ops_run_no_php()
}

/// Runs `f` on the open stream of `cell` inside a library scope. Returns
/// `None` when the stream is busy (re-entered from its own callback).
pub fn with_stream<R>(
    vm: &mut Vm,
    cell: &StreamCell,
    f: impl FnOnce(&mut Stream) -> R,
) -> VmResult<Option<R>> {
    if let Some(mut s) = cell.get() {
        if runs_no_php(&s) && bridge::outermost() {
            // Every fread()/fwrite()/fgets() of a file or memory stream:
            // no operation stack entry, no VM lent. The closure owns the
            // borrow, so the stream is free again when its diagnostics
            // reach an error handler, as in `run_stream`.
            crate::errors::set_operation_context(None);
            return bridge::run_self_contained(vm, move || Some(f(&mut s)));
        }
    }
    crate::errors::set_operation_context(cell.get().and_then(|s| s.context.clone()));
    let r = bridge::run_stream(vm, || cell.get().map(|mut s| f(&mut s)));
    if cell.close_requested.replace(false) {
        if let Some(mut s) = cell.take() {
            let closed = bridge::run(vm, || s.close());
            cell.release_context();
            closed?;
        }
    }
    r
}

/// Argument `n` if it is an open stream whose operation runs no PHP code
/// ([`runs_no_php`]), is `usable` and is the [outermost](bridge::outermost):
/// the resource, from which the operation borrows its stream.
fn plain_stream_arg(a: &Args, n: usize, usable: impl FnOnce(&Stream) -> bool) -> Option<&Resource> {
    let Some(Kind::Resource(r)) = a.values.get(n).map(Value::kind) else {
        return None;
    };
    let plain = r.with_rc_static(STREAM, |cell: &StreamCell| {
        cell.get().is_some_and(|s| runs_no_php(&s) && usable(&s))
    });
    (plain == Some(true) && bridge::outermost()).then_some(r)
}

/// [`with_stream`] on the stream of `r`, which [`plain_stream_arg`] gave. The
/// borrows end with `f`: the stream is free when its diagnostics reach an error
/// handler, which may close it.
fn with_plain_stream<R>(
    vm: &mut Vm,
    r: &Resource,
    f: impl FnOnce(&mut Stream) -> R,
) -> VmResult<Option<R>> {
    crate::errors::set_operation_context(None);
    bridge::run_self_contained(vm, || {
        r.with_rc_static(STREAM, |cell: &StreamCell| {
            cell.get().map(|mut s| f(&mut s))
        })
        .flatten()
    })
}

/// [`with_stream`] on argument `n` ([`stream_arg`]), as every `fread()`,
/// `fgets()` and `feof()` of a file runs: a plain stream is borrowed from its
/// resource, no reference taken (`PHP_Z_PARAM_STREAM` takes none either).
pub fn with_stream_arg<R>(
    vm: &mut Vm,
    a: &Args,
    n: usize,
    f: impl FnOnce(&mut Stream) -> R,
) -> VmResult<Option<R>> {
    if let Some(r) = plain_stream_arg(a, n, |_| true) {
        return with_plain_stream(vm, r, f);
    }
    let cell = stream_arg(vm, a, n)?;
    with_stream(vm, &cell, f)
}

/// [`with_stream_arg`] for an `f` that writes: buffered output goes first
/// ([`sync_stdio`](crate::files::sync_stdio)).
pub fn with_written_stream_arg<R>(
    vm: &mut Vm,
    a: &Args,
    n: usize,
    f: impl FnOnce(&mut Stream) -> R,
) -> VmResult<Option<R>> {
    if let Some(r) = plain_stream_arg(a, n, |s| !s.ops_write_std_output()) {
        return with_plain_stream(vm, r, f);
    }
    let cell = stream_arg(vm, a, n)?;
    crate::files::sync_stdio(vm, &cell);
    with_stream(vm, &cell, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stream resource's cell, with its `Rc` counts, takes `zend_mm`'s
    /// 64 bin, and the stream's data 192: the 256 of php-src master's
    /// `php_stream` (240 bytes).
    #[test]
    fn stream_cell_takes_the_php_stream_bin() {
        let rc_block = std::mem::size_of::<StreamCell>() + 16;
        assert!((49..=64).contains(&rc_block), "{rc_block}");
        assert_eq!(php_streams::stream::STREAM_DATA_BIN + 64, 256);
    }
    #[allow(unused_imports)]
    use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};

    /// `STDIN`, `STDOUT` and `STDERR`, which the CLI opens before the
    /// request, take slots that allocate nothing; the table of the
    /// request's own streams is made by its first one and goes at its end
    /// once they are closed (`EG(regular_list)` is the request's memory).
    #[test]
    fn registry_table_is_the_requests_own() {
        let table_capacity = || STREAMS.with(|m| m.borrow().table.capacity());
        let memory = || php_streams::memory::memory_create(php_streams::mode::TempMode::Default);
        let id_of = |v: &Value| {
            let Kind::Resource(r) = &v.kind() else {
                panic!("a resource")
            };
            stream_id_of(r).expect("a stream")
        };
        let std: Vec<Value> = (1..=3).map(|h| new_std_stream(memory(), h)).collect();
        assert_eq!(table_capacity(), 0);
        let std_ids: Vec<u64> = std.iter().map(id_of).collect();
        assert!(std_ids.iter().all(|&id| cell_by_id(id).is_some()));

        let v = new_std_stream(memory(), 10);
        let id = id_of(&v);
        assert!(table_capacity() > 0);
        assert!(cell_by_id(id).is_some());
        assert_eq!(STREAMS.with(|m| m.borrow().cells().len()), 4);
        // An open stream keeps the table at the request's end.
        STREAMS.with(|m| m.borrow_mut().end_request());
        assert!(table_capacity() > 0);
        assert!(cell_by_id(id).is_some());
        drop(v);
        assert!(cell_by_id(id).is_none());
        STREAMS.with(|m| m.borrow_mut().end_request());
        assert_eq!(table_capacity(), 0);

        // The standard streams stay, and their slots empty as they go.
        assert!(std_ids.iter().all(|&id| cell_by_id(id).is_some()));
        drop(std);
        assert!(std_ids.iter().all(|&id| cell_by_id(id).is_none()));
        assert!(STREAMS.with(|m| m.borrow().std.iter().all(|e| e.1.strong_count() == 0)));
        assert_eq!(table_capacity(), 0);
    }

    #[test]
    fn stream_registry() {
        let s = php_streams::memory::memory_create(php_streams::mode::TempMode::Default);
        let id = s.id();
        let v = new_stream(s, None);
        let Kind::Resource(r) = &v.kind() else {
            panic!()
        };
        assert_eq!(stream_id_of(r), Some(id));
        let alias = stream_value_by_id(id).expect("alias");
        let Kind::Resource(ar) = &alias.kind() else {
            panic!()
        };
        assert_eq!(ar.handle(), r.handle());
        drop(alias);
        drop(v);
        assert!(stream_value_by_id(id).is_none());
    }

    /// `fclose()` of a memory stream drops it inside its cell: the cell
    /// reads as closed, as after a `take()`.
    #[test]
    fn stream_dropped_in_place_leaves_a_closed_cell() {
        let s = php_streams::memory::memory_create(php_streams::mode::TempMode::Default);
        let v = new_stream(s, None);
        let Kind::Resource(r) = &v.kind() else {
            panic!()
        };
        let cell = cell_of(r).expect("cell");
        assert!(cell.get().is_some_and(|s| runs_no_php(&s)));
        assert!(!cell.is_closed());
        cell.drop_in_place();
        assert!(cell.is_closed());
        assert!(cell.get().is_none());
        assert!(cell.take().is_none());
    }

    /// A stream is borrowed from its own open resource only, and a busy one
    /// (used from its own callback) not at all.
    #[test]
    fn streams_are_borrowed_from_their_resource() {
        let s = php_streams::memory::temp_create(
            php_streams::mode::TempMode::Default,
            php_streams::memory::MAX_MEM,
            None,
        );
        let id = s.id();
        let v = new_stream(s, None);
        let Kind::Resource(r) = &v.kind() else {
            panic!()
        };
        let borrowed =
            |r: &Resource| r.with_rc_static(STREAM, |cell: &StreamCell| cell.get().map(|s| s.id()));
        let count = r.refcount();
        assert_eq!(borrowed(r), Some(Some(id)));
        assert_eq!(r.refcount(), count);
        assert!(r
            .with_rc_static(PERSISTENT_STREAM, |_: &StreamCell| ())
            .is_none());
        assert!(r.with_rc_static(STREAM, |_: &StreamContext| ()).is_none());
        // The enclosed memory stream's resource stands for this one.
        let inner = ENCLOSED
            .with(|m| m.borrow().get(&id).cloned())
            .expect("enclosed");
        assert_eq!(borrowed(&inner), None);
        let cell = cell_of(r).expect("cell");
        let busy = cell.get();
        assert_eq!(borrowed(r), Some(None));
        drop(busy);
        drop(cell);
        r.close();
        assert_eq!(borrowed(r), None);
    }

    /// A context is its resource's payload and knows the resource's
    /// number (`context->res`); it goes with its last holder.
    #[test]
    fn a_context_is_its_resources_payload() {
        let v = new_context(StreamContext::new());
        let Kind::Resource(r) = &v.kind() else {
            panic!("context resource expected")
        };
        let ctx = ctx_cell_of(r).expect("ctx");
        assert_eq!(ctx.res(), r.handle());
        assert!(
            matches!(context_value(&ctx).kind(), Kind::Resource(a) if a.handle() == r.handle())
        );
        let weak = Rc::downgrade(&ctx);
        drop(ctx);
        drop(v);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn temp_streams_enclose_a_resource() {
        let s = php_streams::memory::temp_create(
            php_streams::mode::TempMode::Default,
            php_streams::memory::MAX_MEM,
            None,
        );
        let id = s.id();
        let v = new_stream(s, None);
        let Kind::Resource(r) = &v.kind() else {
            panic!()
        };
        let inner = ENCLOSED
            .with(|m| m.borrow().get(&id).cloned())
            .expect("enclosed");
        assert_eq!(inner.handle(), r.handle() + 1);
        assert!(is_enclosed(&inner));
        assert!(!is_enclosed(r));
        let cell = cell_of(&inner).expect("enclosing cell");
        assert_eq!(cell.id(), id);
        assert!(live_resources()
            .iter()
            .any(|(h, ty, _)| *h == inner.handle() && *ty == STREAM));
        release_enclosed(id);
        assert!(inner.is_closed());

        // So does the last reference to the stream, without fclose(); what is
        // known of it as a server socket goes too.
        let s = php_streams::memory::temp_create(
            php_streams::mode::TempMode::Default,
            php_streams::memory::MAX_MEM,
            None,
        );
        let id = s.id();
        crate::xport::note_server(id, "tcp");
        let v = new_stream(s, None);
        let inner = ENCLOSED
            .with(|m| m.borrow().get(&id).cloned())
            .expect("enclosed");
        assert!(crate::xport::is_server(id));
        drop(v);
        assert!(inner.is_closed());
        assert!(ENCLOSED.with(|m| !m.borrow().contains_key(&id)));
        assert!(!crate::xport::is_server(id));

        // php://memory streams enclose nothing.
        let m = php_streams::memory::memory_create(php_streams::mode::TempMode::Default);
        let mid = m.id();
        let _mv = new_stream(m, None);
        assert!(ENCLOSED.with(|e| e.borrow().get(&mid).is_none()));
    }

    #[test]
    fn open_streams_hold_their_context() {
        let cv = new_context(StreamContext::new());
        let Kind::Resource(cr) = &cv.kind() else {
            panic!()
        };
        let ctx = ctx_cell_of(cr).expect("ctx");
        let alone = cr.refcount();
        let mut s = php_streams::memory::memory_create(php_streams::mode::TempMode::Default);
        s.context = Some(Rc::clone(&ctx));
        let sv = new_stream(s, None);
        let Kind::Resource(sr) = &sv.kind() else {
            panic!()
        };
        assert_eq!(cr.refcount(), alone + 1);
        close_failed(&sv);
        assert!(sr.is_closed());
        assert_eq!(cr.refcount(), alone);
    }

    #[test]
    fn context_alias() {
        let v = new_context(StreamContext::new());
        let Kind::Resource(r) = &v.kind() else {
            panic!()
        };
        let cell = ctx_cell_of(r).expect("ctx");
        let alias = context_value(&cell);
        let Kind::Resource(ar) = &alias.kind() else {
            panic!()
        };
        assert_eq!(ar.handle(), r.handle());
    }
}
