// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The WebSocket PHP threads, and the PHP functions of WebSockets.
//!
//! Each lane of the registry ([`super::hub`]) has a PHP thread of its own,
//! started with the lane's first event, with a VM as the server's other
//! PHP threads have one ([`crate::php`]). Both kinds of thread run the
//! dispatcher script ([`super::DISPATCHER`]):
//! - a per-event thread runs it once per event, as a request of its own
//!   on a clean VM (`run_request`, then `request_reset`): it loads the
//!   handler file and calls the event's handler;
//! - a persistent thread runs it once, as one long request, as worker mode
//!   runs its script: each event is a request of that script
//!   (`worker_request_begin` before the handler, `worker_request_end`
//!   after), and the handler files it loaded stay loaded, their top-level
//!   code run outside any event, as a worker script's start is.
//!
//! A handler file whose lifetime is not the thread's sends the event, and
//! its connection, to the other pool; its next connections go there at
//! once.

// The PHP functions return `VmResult`, as the module builder registers
// them, whether or not they can throw.
#![allow(clippy::unnecessary_wraps)]

use super::hub::{self, ConnId, Event, EventKind, Lifetime, OpenReply};
use crate::php::{self as server, LogStreams, Preload};
use bytes::Bytes;
use php_cli_server::sapi::{
    run_request, worker_request_begin, worker_request_end, CgiInfo, FastCgiStreams, OutputSlot,
    PreparedVm, RequestCtx, ServerConfig, WorkerRequest,
};
use php_runtime::{Value, ZArray};
use php_vm::ext::{Args, Extension, ModuleBuilder};
use php_vm::{Throw, Vm, VmResult};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// The longest close reason (RFC 6455 §5.5: a control frame's payload is
/// 125 bytes, two of them the code).
const MAX_REASON: usize = 123;

/// The most of an `open` event's output kept for its answer.
const MAX_CAPTURE: usize = 1 << 20;

/// What a WebSocket PHP thread needs.
#[derive(Clone)]
pub struct ThreadCfg {
    /// The server's PHP settings (no router: a WebSocket request has none).
    pub server: ServerConfig,
    /// The handler root: a persistent thread's script runs there.
    pub root: PathBuf,
}

impl std::fmt::Debug for ThreadCfg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThreadCfg")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

/// The registry's [`hub::Spawn`]: starts the thread of a lane, with the
/// settings `cfg` has by then (the server's PHP threads make them, and the
/// first event comes after they started).
pub fn spawner(cfg: Arc<OnceLock<ThreadCfg>>) -> hub::Spawn {
    Box::new(move |life, index, rx| {
        let Some(cfg) = cfg.get() else {
            eprintln!("php-server: a WebSocket event came before the PHP threads started");
            return;
        };
        let lane = Arc::new(Mutex::new(rx));
        if let Some(hub) = hub::hub() {
            hub.thread_started();
        }
        if let Err(e) = spawn_thread(cfg, life, index, lane, 0) {
            eprintln!("php-server: {e}; its WebSocket events are dropped");
            if let Some(hub) = hub::hub() {
                hub.thread_ended();
            }
        }
    })
}

/// A lane's events, shared with the thread that replaces its thread.
type Lane = Arc<Mutex<mpsc::UnboundedReceiver<Event>>>;

fn thread_name(life: Lifetime, index: usize) -> String {
    match life {
        Lifetime::PerEvent => format!("ws-e{index}"),
        Lifetime::Persistent => format!("ws-p{index}"),
    }
}

fn spawn_thread(
    cfg: &ThreadCfg,
    life: Lifetime,
    index: usize,
    lane: Lane,
    streak: u32,
) -> Result<(), String> {
    let cfg = cfg.clone();
    let name = thread_name(life, index);
    std::thread::Builder::new()
        .name(name.clone())
        .stack_size(256 << 20)
        .spawn(move || thread_main(&cfg, life, index, &lane, streak))
        .map(drop)
        .map_err(|e| format!("{name}: {e}"))
}

/// Consecutive panics of a thread, none with an event handled in between,
/// after which it is not replaced again.
const MAX_PANIC_STREAK: u32 = 5;

/// A WebSocket PHP thread's life, and its replacement when it panics: the
/// event it ran is lost (an `open` is answered 500, a `close` forgets its
/// connection), the others wait in the lane for the new thread.
fn thread_main(cfg: &ThreadCfg, life: Lifetime, index: usize, lane: &Lane, streak: u32) {
    php_cli_server::sapi::thread_start();
    let served = Rc::new(Cell::new(false));
    let name = thread_name(life, index);
    let ended = || {
        if let Some(hub) = hub::hub() {
            hub.thread_ended();
        }
    };
    if catch_unwind(AssertUnwindSafe(|| serve(cfg, life, lane, &served))).is_ok() {
        ended();
        return;
    }
    THREAD.with(|t| drop(t.borrow_mut().take()));
    let streak = if served.get() { 1 } else { streak + 1 };
    if streak >= MAX_PANIC_STREAK {
        eprintln!("php-server: {name} panicked {streak} times in a row; not replaced");
        ended();
        return;
    }
    eprintln!("php-server: {name} panicked; its event was lost, starting a new thread");
    std::thread::sleep(Duration::from_millis(250));
    if let Err(e) = spawn_thread(cfg, life, index, lane.clone(), streak) {
        eprintln!("php-server: {e}; not replaced");
        ended();
    }
}

/// The next event of the lane for a thread of lifetime `life`; `None`
/// once the server closed the lane. An event whose handler is known to be
/// of the other lifetime (its connection opened before that was learned)
/// goes to the other pool without running anything here.
fn next(lane: &Lane, life: Lifetime) -> Option<Event> {
    loop {
        let event = lane
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .blocking_recv()?;
        let Some(hub) = hub::hub() else {
            return Some(event);
        };
        match hub.lifetime(&event.conn.handler) {
            Some(known) if known != life && !event.moved => hub.relane(event, known),
            _ => return Some(event),
        }
    }
}

/// A thread's module startup, then its events.
fn serve(cfg: &ThreadCfg, life: Lifetime, lane: &Lane, served: &Rc<Cell<bool>>) {
    let attached = php_memlimit::attach_thread();
    let preload = match server::run_preload(&cfg.server) {
        Ok(preload) => preload,
        Err(e) => {
            eprintln!("php-server: {e}");
            return;
        }
    };
    let mut prepared = server::new_vm(&cfg.server);
    server::install_preload(&mut prepared.vm, &preload);
    let thread = Rc::new(Thread {
        life,
        lane: lane.clone(),
        server: cfg.server.clone(),
        slot: prepared.slot.clone(),
        boot: RefCell::new(None),
        current: RefCell::new(None),
        handed: Cell::new(false),
        in_handler: Cell::new(false),
        closed: Cell::new(false),
        handled: Cell::new(0),
        served: served.clone(),
    });
    THREAD.with(|t| *t.borrow_mut() = Some(thread.clone()));
    match life {
        Lifetime::PerEvent => per_event(&thread, prepared, &preload),
        Lifetime::Persistent => persistent(&thread, prepared, &preload, &cfg.root),
    }
    THREAD.with(|t| drop(t.borrow_mut().take()));
    drop(preload);
    drop(attached);
}

thread_local! {
    /// This thread's side of the WebSocket server, for the dispatcher's
    /// functions.
    static THREAD: RefCell<Option<Rc<Thread>>> = const { RefCell::new(None) };
}

/// A WebSocket PHP thread.
struct Thread {
    life: Lifetime,
    lane: Lane,
    server: ServerConfig,
    slot: OutputSlot,
    /// Persistent: the dispatcher's own request, between events.
    boot: RefCell<Option<Rc<RequestCtx>>>,
    /// The event being handled.
    current: RefCell<Option<Running>>,
    /// Per event: the dispatcher was given its event.
    handed: Cell<bool>,
    /// A handler is running: the dispatcher's functions do nothing (a
    /// handler that called them would take the next event inside its own).
    in_handler: Cell<bool>,
    /// The lane closed: the server is shutting down.
    closed: Cell<bool>,
    /// Events taken.
    handled: Cell<usize>,
    /// An event was handled (for the panic streak).
    served: Rc<Cell<bool>>,
}

/// An event being handled.
struct Running {
    /// Until it is finished ([`finish`]).
    event: Option<Event>,
    /// Its request.
    ctx: Rc<RequestCtx>,
    /// Its output, for an `open` event's answer.
    capture: Option<Rc<Capture>>,
    /// Its handler ran (or it had none).
    dispatched: bool,
    /// The `open` handler returned `false`.
    refused: bool,
    /// An uncaught exception, or a handler file that returned no handlers.
    failed: bool,
    /// The handler's lifetime is another pool's: the event goes there.
    relane: Option<Lifetime>,
}

impl Running {
    fn new(event: Event) -> Running {
        let conn = &event.conn;
        let dispatcher = conn
            .handler
            .parent()
            .unwrap_or_else(|| Path::new("/"))
            .join(super::DISPATCHER_NAME);
        let mut request = conn.request.clone();
        request.path_translated = Some(dispatcher.as_os_str().as_bytes().to_vec());
        let cgi = CgiInfo {
            php_self: conn.php_self.clone(),
            fcgi_env: Some(Rc::new(conn.vars.clone())),
            preread: Some(super::dispatcher()),
            ..CgiInfo::default()
        };
        let (streams, capture): (Rc<dyn FastCgiStreams>, _) =
            if matches!(event.kind, EventKind::Open(_)) {
                let c = Rc::new(Capture::default());
                (c.clone(), Some(c))
            } else {
                (Rc::new(LogStreams::default()), None)
            };
        let ctx = Rc::new(RequestCtx::new_cgi(request, cgi).with_fastcgi(streams));
        Running {
            event: Some(event),
            ctx,
            capture,
            dispatched: false,
            refused: false,
            failed: false,
            relane: None,
        }
    }

    fn file(&self) -> Option<&Path> {
        self.event.as_ref().map(|e| e.conn.handler.as_path())
    }
}

impl Drop for Running {
    /// An event dropped unfinished (its thread panicked): a `close` still
    /// forgets its connection. An `open` is answered by its dropped reply.
    fn drop(&mut self) {
        if let Some(event) = self.event.take() {
            if matches!(event.kind, EventKind::Close { .. }) {
                if let Some(hub) = hub::hub() {
                    hub.remove(event.conn.id);
                }
            }
        }
    }
}

/// What an `open` event's answer is when it failed.
const FAILED_OPEN: &[u8] = b"Status: 500 Internal Server Error\r\n\
Content-Type: text/plain; charset=UTF-8\r\n\r\nInternal Server Error\n";

/// Ends `run`'s event: an `open` is answered, a `close` forgets its
/// connection, a mislaned event goes to its pool. Its inbox place is given
/// back.
fn finish(mut run: Running) {
    let Some(event) = run.event.take() else {
        return;
    };
    let Some(hub) = hub::hub() else {
        return;
    };
    if let Some(life) = run.relane {
        hub.relane(event, life);
        return;
    }
    match event.kind {
        EventKind::Open(reply) => {
            let ok = run.dispatched && !run.failed;
            let cgi = match &run.capture {
                Some(c) if ok => c.out.take(),
                _ => FAILED_OPEN.to_vec(),
            };
            // A handshake that gave up waiting has forgotten the connection.
            let _ = reply.send(OpenReply {
                accept: ok && !run.refused,
                cgi,
            });
        }
        EventKind::Close { .. } => hub.remove(event.conn.id),
        EventKind::Message { .. } => {}
    }
}

/// A per-event thread: each event is a request of the dispatcher on a
/// clean VM.
fn per_event(t: &Rc<Thread>, mut prepared: PreparedVm, preload: &Preload) {
    let slot = prepared.slot.clone();
    while let Some(event) = next(&t.lane, t.life) {
        let run = Running::new(event);
        let ctx = run.ctx.clone();
        t.handed.set(false);
        t.handled.set(t.handled.get() + 1);
        *t.current.borrow_mut() = Some(run);
        let (_, mut vm) = run_request(prepared, &ctx, &t.server, false);
        vm.ini_deactivate();
        let run = t.current.borrow_mut().take();
        if let Some(run) = run {
            finish(run);
        }
        drop(ctx);
        vm.request_reset();
        php_memlimit::collect_at_request_end();
        server::install_preload(&mut vm, preload);
        prepared = PreparedVm {
            vm,
            slot: slot.clone(),
        };
        t.served.set(true);
    }
}

/// A persistent thread: the dispatcher runs as one long request, and starts
/// again when a fatal error ends it.
fn persistent(t: &Rc<Thread>, mut prepared: PreparedVm, preload: &Preload, root: &Path) {
    let script = root.join(super::DISPATCHER_NAME);
    let script = script.to_string_lossy();
    let name = format!("/{}", super::DISPATCHER_NAME);
    loop {
        let slot = prepared.slot.clone();
        let boot = server::log_ctx(&script, &name, &t.server, Some(super::dispatcher()));
        *t.boot.borrow_mut() = Some(boot.clone());
        let before = t.handled.get();
        let (_, mut vm) = run_request(prepared, &boot, &t.server, false);
        // A fatal error in a handler ended the script with its event.
        let run = t.current.borrow_mut().take();
        if let Some(mut run) = run {
            run.failed = true;
            finish(run);
        }
        vm.ini_deactivate();
        *t.boot.borrow_mut() = None;
        drop(boot);
        vm.request_reset();
        php_memlimit::collect_at_request_end();
        if t.closed.get() {
            return;
        }
        if t.handled.get() == before {
            eprintln!(
                "php-server: {}: the WebSocket dispatcher ended without an event; restarting in 1 s",
                thread_name(t.life, 0)
            );
            std::thread::sleep(Duration::from_secs(1));
        }
        prepared = PreparedVm { vm, slot };
        server::install_preload(&mut prepared.vm, preload);
    }
}

/// An `open` event's output: the answer to the handshake when refused.
#[derive(Debug, Default)]
struct Capture {
    out: RefCell<Vec<u8>>,
}

impl FastCgiStreams for Capture {
    fn stdout(&self, data: &[u8]) -> bool {
        let mut out = self.out.borrow_mut();
        let room = MAX_CAPTURE.saturating_sub(out.len());
        out.extend_from_slice(&data[..data.len().min(room)]);
        true
    }

    fn stderr(&self, data: &[u8]) -> bool {
        std::io::stderr().write_all(data).is_ok()
    }

    fn flush(&self) -> bool {
        true
    }
}

/// The WebSocket functions, in every VM of the server once WebSockets are
/// on.
#[derive(Debug)]
pub struct WsModule;

impl Extension for WsModule {
    fn name(&self) -> &'static str {
        "php_server_ws"
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        m.function_static(
            "php_server_ws_send(int $id, string $data, bool $binary = false): bool",
            ws_send,
        );
        m.function_static(
            "php_server_ws_close(int $id, int $code = 1000, string $reason = \"\"): bool",
            ws_close,
        );
        m.function_static("php_server_ws_join(int $id, string $room): bool", ws_join);
        m.function_static("php_server_ws_leave(int $id, string $room): bool", ws_leave);
        m.function_static(
            "php_server_ws_publish(string $room, string $data, bool $binary = false, array $exclude = []): int",
            ws_publish,
        );
        m.function_static("php_server_ws_members(string $room): array", ws_members);
        m.function_static(
            "php_server_ws_set(int $id, string $key, ?string $value): bool",
            ws_set,
        );
        m.function_static("php_server_ws_get(int $id, string $key): ?string", ws_get);
        m.function_static("php_server_ws_wait(): ?string", ws_wait);
        m.function_static("php_server_ws_dispatch(mixed $handlers): void", ws_dispatch);
        m.function_static("php_server_ws_failed(): void", ws_failed);
    }
}

/// A connection id argument: ids are positive.
fn conn_id(a: &Args, n: usize) -> Option<ConnId> {
    ConnId::try_from(a.int(n)).ok()
}

/// The message `data` makes: text must be UTF-8.
fn message(vm: &mut Vm, a: &Args, data: &[u8], binary: bool) -> VmResult<Message> {
    if binary {
        return Ok(Message::Binary(Bytes::copy_from_slice(data)));
    }
    match std::str::from_utf8(data) {
        Ok(s) => Ok(Message::Text(s.into())),
        Err(_) => Err(a.value_error(vm, 2, "must be valid UTF-8 unless sent as binary")),
    }
}

/// `php_server_ws_send(int $id, string $data, bool $binary = false): bool`:
/// queues a message for connection `$id`; `false` when it is not open or
/// already has 256 messages waiting.
fn ws_send(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let data = a.str(1);
    let m = message(vm, a, data.as_bytes(), a.bool(2))?;
    let sent = hub::hub()
        .zip(conn_id(a, 0))
        .is_some_and(|(hub, id)| hub.send(id, m));
    Ok(Value::Bool(sent))
}

/// `php_server_ws_close(int $id, int $code = 1000, string $reason = ""): bool`:
/// closes connection `$id`; its `close` event follows.
fn ws_close(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let code = a.int(1);
    if !hub::valid_close_code(code) {
        return Err(a.value_error(
            vm,
            2,
            "must be 1000, 1001, 1003, between 1007 and 1011, or between 3000 and 4999",
        ));
    }
    let reason = a.str(2);
    let reason = match std::str::from_utf8(reason.as_bytes()) {
        Ok(r) if r.len() <= MAX_REASON => r.to_string(),
        Ok(_) => return Err(a.value_error(vm, 3, "must be at most 123 bytes long")),
        Err(_) => return Err(a.value_error(vm, 3, "must be valid UTF-8")),
    };
    let code = u16::try_from(code).unwrap_or(1000);
    let closed = hub::hub()
        .zip(conn_id(a, 0))
        .is_some_and(|(hub, id)| hub.close(id, code, reason));
    Ok(Value::Bool(closed))
}

/// `php_server_ws_join(int $id, string $room): bool`.
fn ws_join(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let room = a.str(1);
    let joined = hub::hub()
        .zip(conn_id(a, 0))
        .is_some_and(|(hub, id)| hub.join(id, room.as_bytes()));
    Ok(Value::Bool(joined))
}

/// `php_server_ws_leave(int $id, string $room): bool`.
fn ws_leave(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let room = a.str(1);
    let left = hub::hub()
        .zip(conn_id(a, 0))
        .is_some_and(|(hub, id)| hub.leave(id, room.as_bytes()));
    Ok(Value::Bool(left))
}

/// `php_server_ws_publish(string $room, string $data, bool $binary = false,
/// array $exclude = []): int`: sends a message to everyone in `$room` but
/// the ids in `$exclude`; how many it was queued for.
fn ws_publish(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let room = a.str(0);
    let data = a.str(1);
    let m = message(vm, a, data.as_bytes(), a.bool(2))?;
    let exclude: Vec<ConnId> = a
        .array_ref(3)
        .iter()
        .filter_map(|(_, v)| v.as_int().and_then(|i| ConnId::try_from(i).ok()))
        .collect();
    let n = hub::hub().map_or(0, |hub| hub.publish(room.as_bytes(), &m, &exclude));
    Ok(Value::Int(i64::try_from(n).unwrap_or(i64::MAX)))
}

/// `php_server_ws_members(string $room): array`: the ids in `$room`,
/// ascending.
fn ws_members(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let room = a.str(0);
    let ids = hub::hub().map_or_else(Vec::new, |hub| hub.members(room.as_bytes()));
    Ok(Value::Array(ZArray::from_values(ids.into_iter().map(
        |id| Value::Int(i64::try_from(id).unwrap_or(i64::MAX)),
    ))))
}

/// `php_server_ws_set(int $id, string $key, ?string $value): bool`: keeps
/// `$value` for connection `$id` (`null` removes it), for any later event
/// or request.
fn ws_set(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let key = a.str(1);
    let value = a.opt(2).map(|_| a.str(2).as_bytes().to_vec());
    let set = hub::hub()
        .zip(conn_id(a, 0))
        .is_some_and(|(hub, id)| hub.set(id, key.as_bytes(), value));
    Ok(Value::Bool(set))
}

/// `php_server_ws_get(int $id, string $key): ?string`.
fn ws_get(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let key = a.str(1);
    let value = hub::hub()
        .zip(conn_id(a, 0))
        .and_then(|(hub, id)| hub.get_data(id, key.as_bytes()));
    Ok(value.map_or(Value::Null, Value::str))
}

/// This thread's WebSocket side, for the dispatcher's functions: `None`
/// outside a WebSocket thread, or inside a handler.
fn current_thread() -> Option<Rc<Thread>> {
    THREAD
        .with(|t| t.borrow().clone())
        .filter(|t| !t.in_handler.get())
}

/// Calls `handler` with `args`, the dispatcher's functions off meanwhile.
fn call_handler(
    t: &Thread,
    vm: &mut Vm,
    handler: Option<Value>,
    args: Vec<Value>,
) -> VmResult<Value> {
    let Some(handler) = handler else {
        return Ok(Value::Null);
    };
    t.in_handler.set(true);
    let r = vm.call_value(&handler, args);
    t.in_handler.set(false);
    r
}

/// `php_server_ws_wait(): ?string`, the dispatcher's: the handler file of
/// the next event, `null` when there is none (per event: after the one
/// event of the request; persistent: once the server shuts down). Outside
/// a WebSocket thread, `null`.
fn ws_wait(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let Some(t) = current_thread() else {
        return Ok(Value::Null);
    };
    let file = |run: &Running| {
        run.file()
            .map_or(Value::Null, |f| Value::str(f.as_os_str().as_bytes()))
    };
    if t.life == Lifetime::PerEvent {
        if t.handed.replace(true) {
            return Ok(Value::Null);
        }
        return Ok(t.current.borrow().as_ref().map_or(Value::Null, file));
    }
    // An event whose handler file never got to dispatch.
    let left = t.current.borrow_mut().take();
    if let Some(mut run) = left {
        run.failed = true;
        finish(run);
    }
    // No clock while waiting: the last event's would run out in the idle
    // time.
    vm.set_time_limit(0);
    let Some(event) = next(&t.lane, t.life) else {
        t.closed.set(true);
        return Ok(Value::Null);
    };
    t.handled.set(t.handled.get() + 1);
    let run = Running::new(event);
    let f = file(&run);
    *t.current.borrow_mut() = Some(run);
    Ok(f)
}

/// `php_server_ws_failed(): void`, the dispatcher's: the event's handler
/// threw (it was logged), or its file did.
fn ws_failed(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let Some(t) = current_thread() else {
        return Ok(Value::Null);
    };
    if t.life == Lifetime::PerEvent {
        if let Some(run) = t.current.borrow_mut().as_mut() {
            run.failed = true;
        }
        return Ok(Value::Null);
    }
    let left = t.current.borrow_mut().take();
    if let Some(mut run) = left {
        run.failed = true;
        finish(run);
    }
    Ok(Value::Null)
}

/// What a handler is called with, and its key in the handler array.
fn handler_args(event: &Event) -> (&'static str, Vec<Value>) {
    let id = Value::Int(i64::try_from(event.conn.id).unwrap_or(i64::MAX));
    let args = match &event.kind {
        EventKind::Open(_) => vec![id],
        EventKind::Message { data, binary } => {
            vec![id, Value::str(&data[..]), Value::Bool(*binary)]
        }
        EventKind::Close { code, reason } => {
            vec![
                id,
                Value::Int(i64::from(*code)),
                Value::str(reason.as_bytes()),
            ]
        }
    };
    (event.kind.name(), args)
}

/// `php_server_ws_dispatch(mixed $handlers): void`, the dispatcher's: calls
/// the event's handler from what its file returned. A persistent thread
/// runs it as a request of its own; an exception goes on to the
/// dispatcher, after the event has ended.
fn ws_dispatch(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let handlers = a.get(0).unwrap_or(Value::Null);
    let Some(t) = current_thread() else {
        return Ok(Value::Null);
    };
    let Some((file, moved, name, args)) = t.current.borrow().as_ref().and_then(|run| {
        let event = run.event.as_ref()?;
        let (name, args) = handler_args(event);
        Some((event.conn.handler.clone(), event.moved, name, args))
    }) else {
        return Ok(Value::Null);
    };
    let Some(table) = handlers.as_array() else {
        eprintln!(
            "php-server: {} returns no array of WebSocket handlers",
            file.to_string_lossy()
        );
        return fail_current(&t);
    };
    let persistent = table
        .get_str("persistent")
        .is_some_and(|v| v.to_bool(vm).unwrap_or(false));
    let life = if persistent {
        Lifetime::Persistent
    } else {
        Lifetime::PerEvent
    };
    if let Some(hub) = hub::hub() {
        if life != t.life && !moved {
            let run = t.current.borrow_mut().take();
            if let Some(mut run) = run {
                run.relane = Some(life);
                if t.life == Lifetime::Persistent {
                    finish(run);
                } else {
                    *t.current.borrow_mut() = Some(run);
                }
            }
            return Ok(Value::Null);
        }
        if hub.lifetime(&file) != Some(life) {
            hub.learn(&file, life);
        }
    }
    let handler = table.get_str(name).cloned();
    if t.life == Lifetime::PerEvent {
        let r = call_handler(&t, vm, handler, args);
        if let Some(run) = t.current.borrow_mut().as_mut() {
            record(run, &r);
        }
        return r.map(|_| Value::Null);
    }
    // Persistent: the event is a request of the running script.
    let (Some(run_ctx), Some(boot)) = (
        t.current.borrow().as_ref().map(|r| r.ctx.clone()),
        t.boot.borrow().clone(),
    ) else {
        return Ok(Value::Null);
    };
    let started: WorkerRequest = worker_request_begin(vm, &t.slot, &run_ctx, &t.server);
    if let Some(dir) = file.parent() {
        let _ = php_support::vcwd::set_current_dir(dir);
    }
    vm.script_timer();
    let r = call_handler(&t, vm, handler, args);
    worker_request_end(vm, &t.slot, &run_ctx, &boot, &started);
    vm.set_time_limit(0);
    let run = t.current.borrow_mut().take();
    if let Some(mut run) = run {
        record(&mut run, &r);
        finish(run);
    }
    t.served.set(true);
    match r {
        // `exit` ends the event, not the script.
        Ok(_) | Err(Throw::Exit) => Ok(Value::Null),
        Err(e) => Err(e),
    }
}

/// What a handler's return says about its event.
fn record(run: &mut Running, r: &VmResult<Value>) {
    match r {
        Ok(v) => {
            run.dispatched = true;
            run.refused = matches!(v.as_bool(), Some(false));
        }
        Err(Throw::Exit) => run.dispatched = true,
        Err(_) => run.failed = true,
    }
}

/// The event failed before its handler ran.
fn fail_current(t: &Thread) -> VmResult<Value> {
    let run = t.current.borrow_mut().take();
    if let Some(mut run) = run {
        run.failed = true;
        if t.life == Lifetime::Persistent {
            finish(run);
        } else {
            *t.current.borrow_mut() = Some(run);
        }
    }
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capture_keeps_a_bounded_answer() {
        let c = Capture::default();
        assert!(c.stdout(b"Status: 403\r\n\r\n"));
        assert!(c.stdout(&vec![b'x'; MAX_CAPTURE]));
        assert_eq!(c.out.borrow().len(), MAX_CAPTURE);
    }

    #[test]
    fn thread_names_tell_the_pool() {
        assert_eq!(thread_name(Lifetime::PerEvent, 3), "ws-e3");
        assert_eq!(thread_name(Lifetime::Persistent, 0), "ws-p0");
    }
}
