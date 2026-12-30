// Derived from php-src sapi/apache2handler/sapi_apache2.c, main/SAPI.c, main/main.c.
//   Copyright © The PHP Group and Contributors.
//   (sapi/apache2handler/sapi_apache2.c) Authors: Sascha Schumann <sascha@schumann.cx>
//            Parts based on Apache 1.3 SAPI module by
//            Rasmus Lerdorf and Zeev Suraski
//   (main/SAPI.c) Original design: Shane Caraveo <shane@caraveo.com>
//            Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>
//   (main/main.c) Authors: Andi Gutmans <andi@php.net>, Rasmus Lerdorf <rasmus@lerdorf.on.ca>,
//            Zeev Suraski <zeev@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! One PHP request: the state shared between the VM, the SAPI functions and
//! the output writer ([`RequestCtx`]), and the request lifecycle
//! ([`run`]) — `php_apache_request_ctor()`, `php_request_startup()`,
//! script execution and `php_request_shutdown()`.
//!
//! A request runs on its own thread (fresh thread-locals for the VM and the
//! extension crates, and a large stack); the context is reachable from
//! native functions through a thread-local ([`with_ctx`]).
//!
//! While it runs it is the server's active PHP request: a sub-request the
//! server makes for it (`virtual()`, an SSI `include` in its output) runs
//! in it as an include ([`run_include`]), and any other request made
//! meanwhile — an `ErrorDocument` for a request body that cannot be read,
//! a module's internal redirect — is deferred by the shim until it has shut
//! down. From then on the request is interrupted
//! ([`Backend::request_interrupted`]): nothing it writes or sets reaches
//! the client.
//!
//! The parts of `main/SAPI.c` / `main/main.c` that need the VM —
//! `sapi_send_headers()` with its `header_register_callback()` callable
//! ([`php_header`]), `sapi_flush()` ([`sapi_flush`]),
//! `php_handle_aborted_connection()` ([`handle_aborted_connection`]) and
//! `zend_set_timeout()` ([`arm_timer`]) — are installed into the VM as its
//! SAPI hooks by [`crate::functions::Apache2Handler`].

use crate::backend::{
    Backend, DirEntry, IntField, RequestState, StrField, Table, TableOp, BODY_FLATTEN_FAILED,
};
use crate::config::ProcessConfig;
use crate::headers::{HeaderFacts, HeaderOp, SapiHeaders};
use php_runtime::{Value, ZStr};
use php_vm::{Throw, Vm, VmOptions, VmResult};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// `SAPI_POST_BLOCK_SIZE`.
pub const POST_BLOCK_SIZE: usize = 0x4000;

/// `PHP_CONNECTION_ABORTED`.
pub const CONNECTION_ABORTED: i64 = 1;
/// `PHP_CONNECTION_TIMEOUT`.
pub const CONNECTION_TIMEOUT: i64 = 2;

/// What the watchdog found when it checked the [`Timer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expiry {
    /// The limit is not reached (or no timer is armed).
    None,
    /// `max_execution_time` elapsed: the executor is to raise the fatal
    /// error.  With `hard_timeout` set the timer now counts that; otherwise
    /// it is disarmed.
    Soft,
    /// `hard_timeout` elapsed after the soft expiry; the timer is disarmed.
    Hard,
}

/// `max_execution_time` bookkeeping shared with the handler thread's
/// watchdog: `zend_set_timeout()` / `zend_timeout_handler()` for a timer
/// the SAPI runs itself.  The request thread's CPU time counts, as
/// php-src's `ITIMER_PROF` timer does on Linux: a script blocked in
/// `sleep()` or on I/O never times out.
///
/// The request thread re-arms it (`set_time_limit()`) while the watchdog
/// checks it, so the state sits behind one lock: a check never sees half
/// of a re-arm.
#[derive(Debug, Default)]
pub struct Timer {
    state: Mutex<TimerState>,
}

/// The [`Timer`]'s state.
#[derive(Debug, Default, Clone, Copy)]
struct TimerState {
    /// Seconds until the armed expiry (0: disarmed).
    limit_secs: i64,
    /// The request thread's CPU time when the timer was (re)armed.
    start_cpu_ns: i64,
    /// `EG(timeout_seconds)`: the configured limit, for messages.
    timeout_secs: i64,
    /// `EG(hard_timeout)` in seconds (0: none).
    hard_secs: i64,
    /// The soft expiry fired; the armed limit is `hard_timeout`.
    hard_armed: bool,
    /// Soft expiries so far. `php_on_timeout()` ORs
    /// `PHP_CONNECTION_TIMEOUT` into `PG(connection_status)` when the VM
    /// handles the expiry (`php_sapi::connection::timed_out`).
    timeouts: u64,
}

impl Timer {
    fn state(&self) -> MutexGuard<'_, TimerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `zend_set_timeout(secs)`: (re)arms the timer with `secs` seconds
    /// (0 = unlimited) and `hard` as `hard_timeout`.  Call on the request
    /// thread: its CPU clock is the one measured.
    pub fn reset(&self, secs: i64, hard: i64) {
        self.reset_at(thread_cpu_ns(), secs, hard);
    }

    /// [`Timer::reset`] with the request thread's CPU time given.
    pub(crate) fn reset_at(&self, cpu_ns: i64, secs: i64, hard: i64) {
        let mut s = self.state();
        s.start_cpu_ns = cpu_ns;
        s.timeout_secs = secs.max(0);
        s.limit_secs = secs.max(0);
        s.hard_secs = hard.max(0);
        s.hard_armed = false;
    }

    /// The configured limit in seconds (`EG(timeout_seconds)`).
    pub fn limit(&self) -> i64 {
        self.state().timeout_secs
    }

    /// `hard_timeout` in seconds.
    pub fn hard_limit(&self) -> i64 {
        self.state().hard_secs
    }

    /// Whether the limit was exceeded (`PHP_CONNECTION_TIMEOUT`).
    pub fn timed_out(&self) -> bool {
        self.timeouts() > 0
    }

    /// How many times the limit was exceeded in this request.
    pub fn timeouts(&self) -> u64 {
        self.state().timeouts
    }

    /// Disarms the timer (`zend_unset_timeout()`).
    pub fn disarm(&self) {
        let mut s = self.state();
        s.limit_secs = 0;
        s.hard_armed = false;
    }

    /// The watchdog's check with the request thread's CPU time `cpu_ns`
    /// (`zend_timeout_handler()` on each expiry): a soft expiry re-arms
    /// for `hard_timeout` when that is set and disarms otherwise; a hard
    /// expiry disarms.
    pub fn check(&self, cpu_ns: i64) -> Expiry {
        let mut s = self.state();
        if s.limit_secs <= 0
            || cpu_ns.saturating_sub(s.start_cpu_ns) < s.limit_secs.saturating_mul(1_000_000_000)
        {
            return Expiry::None;
        }
        if s.hard_armed {
            s.limit_secs = 0;
            s.hard_armed = false;
            return Expiry::Hard;
        }
        s.timeouts += 1;
        if s.hard_secs > 0 {
            s.start_cpu_ns = cpu_ns;
            s.limit_secs = s.hard_secs;
            s.hard_armed = true;
        } else {
            s.limit_secs = 0;
        }
        Expiry::Soft
    }
}

/// CPU time of the calling thread in nanoseconds.
pub fn thread_cpu_ns() -> i64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes into the timespec we own.
    unsafe {
        libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut ts);
    }
    ts.tv_sec
        .saturating_mul(1_000_000_000)
        .saturating_add(ts.tv_nsec)
}

/// `SG(request_info).request_body`: the buffer `php://input` reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// Not created yet: `php://input` reads what the server still has (the
    /// multipart parser reads the server directly and leaves no buffer;
    /// what it consumed is gone).
    Unread,
    /// Read by `sapi_read_standard_form_data()` (at startup or for
    /// `request_parse_body()`) or by `php://input`.
    Buffered(Vec<u8>),
}

/// State of one request shared by the VM thread's components.
pub struct RequestCtx {
    /// The web server side.
    pub backend: Box<dyn Backend>,
    /// `SG(sapi_headers)`.
    pub headers: RefCell<SapiHeaders>,
    /// Method, protocol and default content type.
    pub facts: RefCell<HeaderFacts>,
    /// `SG(request_info).headers_only`: a HEAD request (`sapi_activate()`).
    headers_only: bool,
    /// `PHP_OUTPUT_DISABLED` set by [`RequestCtx::write`] itself (see
    /// there).
    output_disabled: Cell<bool>,
    /// Whether implicit flush is enabled (`implicit_flush` or `zlib.output_compression`).
    pub implicit_flush: Cell<bool>,
    /// The request body.
    pub body: RefCell<Body>,
    /// Whether `ap_setup_client_block` ran (and whether a body follows).
    body_ready: Cell<Option<bool>>,
    /// Bytes of the body read so far (`SG(read_post_bytes)`).
    pub read_post_bytes: Cell<i64>,
    /// `max_execution_time` timer.
    pub timer: Arc<Timer>,
    /// `header_register_callback()` callable (`SG(send_header_fcc)`).
    pub header_callback: RefCell<Option<Value>>,
    /// `application/x-httpd-php-source`: the request highlights its file.
    highlight: Cell<bool>,
    /// The request's script was started, so its peak memory is noted once
    /// the script is over ([`note_memory_usage`]).
    memory_note: Cell<bool>,
    /// A bailout was resumed with no VM at hand and waits in
    /// [`Vm::pending_throw`] ([`RequestCtx::resume_bailout`]).
    resumed: Cell<bool>,
}

impl std::fmt::Debug for RequestCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestCtx")
            .field("headers", &self.headers)
            .field("connection_status", &php_sapi::connection::status())
            .finish_non_exhaustive()
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<RequestCtx>>> = const { RefCell::new(None) };
    static PERSISTENT_VM: RefCell<Option<Vm>> = const { RefCell::new(None) };
    static ACTIVE_VM: Cell<*mut Vm> = const { Cell::new(std::ptr::null_mut()) };
}

pub(crate) fn with_active_vm<R>(f: impl FnOnce(&mut Vm) -> R) -> Option<R> {
    let ptr = ACTIVE_VM.with(Cell::get);
    if ptr.is_null() {
        None
    } else {
        // SAFETY: ACTIVE_VM is set only while the VM reference is uniquely held on the current thread in run().
        Some(f(unsafe { &mut *ptr }))
    }
}

/// Runs `f` with the current request context (`None` outside a request).
pub fn with_ctx<R>(f: impl FnOnce(&RequestCtx) -> R) -> Option<R> {
    let ctx = current()?;
    Some(f(&ctx))
}

/// The current request context.
pub(crate) fn current() -> Option<Rc<RequestCtx>> {
    CURRENT.with(|c| c.borrow().clone())
}

impl RequestCtx {
    /// A context for `backend`.
    pub fn new(backend: Box<dyn Backend>, timer: Arc<Timer>) -> Self {
        let status = i32::try_from(backend.int_field(IntField::Status)).unwrap_or(200);
        let facts = HeaderFacts {
            method: backend.str_field(StrField::Method).unwrap_or_default(),
            proto_num: i32::try_from(backend.int_field(IntField::ProtoNum)).unwrap_or(1001),
            ..HeaderFacts::default()
        };
        let headers_only = facts.method == b"HEAD";
        RequestCtx {
            backend,
            headers: RefCell::new(SapiHeaders::new(status)),
            facts: RefCell::new(facts),
            headers_only,
            output_disabled: Cell::new(false),
            implicit_flush: Cell::new(false),
            body: RefCell::new(Body::Unread),
            body_ready: Cell::new(None),
            read_post_bytes: Cell::new(0),
            timer,
            header_callback: RefCell::new(None),
            highlight: Cell::new(false),
            memory_note: Cell::new(false),
            resumed: Cell::new(false),
        }
    }

    /// Applies a header operation.
    pub fn header_op(&self, op: HeaderOp<'_>) -> Result<bool, crate::headers::HeaderError> {
        let facts = self.facts.borrow();
        self.headers.borrow_mut().op(op, &facts, &*self.backend)
    }

    /// The default `Content-Type` header, added once before the headers go
    /// out: the first half of `sapi_send_headers()`, which php-src runs
    /// before the `header_register_callback()` callable.
    pub fn add_default_content_type(&self) {
        let facts = self.facts.borrow();
        self.headers
            .borrow_mut()
            .add_default_content_type(&facts, &*self.backend);
    }

    /// `sapi_send_headers()` without the VM (no-op once sent); callers
    /// holding the VM use [`php_header`], which also runs the
    /// `header_register_callback()` callable.
    pub fn send_headers(&self) {
        let facts = self.facts.borrow();
        self.headers.borrow_mut().send(&facts, &*self.backend);
    }

    /// The outer `sapi_send_headers()`'s own `php_apache_sapi_send_headers()`
    /// after a `header_register_callback()` callable whose output already
    /// sent the headers (see [`SapiHeaders::resend`]).
    pub(crate) fn resend_headers(&self) {
        let facts = self.facts.borrow();
        self.headers.borrow_mut().resend(&facts, &*self.backend);
    }

    /// Whether headers were sent (`SG(headers_sent)`).
    pub fn headers_sent(&self) -> bool {
        self.headers.borrow().sent
    }

    /// `SG(request_info).headers_only`: a HEAD request gets no body.
    pub fn headers_only(&self) -> bool {
        self.headers_only
    }

    /// Whether `r->connection->aborted` says the client is gone.
    fn client_gone(&self) -> bool {
        self.backend.int_field(IntField::Aborted) != 0
    }

    /// `PG(connection_status)`, with an abort Apache saw recorded first.
    pub fn connection_status(&self) -> i64 {
        self.record_if_gone();
        php_sapi::connection::status()
    }

    /// Records the abort `r->connection->aborted` shows, if not done yet.
    fn record_if_gone(&self) {
        if !php_sapi::connection::aborted() && self.client_gone() {
            php_sapi::connection::record_abort();
        }
    }

    /// `php_apache_sapi_ub_write()`.  Output of the activated output layer
    /// reaches it once `php_header()` allowed it, so the headers are out.
    /// Output written before the layer is activated (request-startup
    /// warnings) finds them unsent: php-src's layer is already active then
    /// and its `php_header()` would refuse a HEAD request's output for the
    /// rest of the request, which this does in its place.
    ///
    /// Output of a request the server interrupted is dropped — after the
    /// headers count as sent, as the output layer's `php_header()` runs
    /// before `ub_write` in php-src too.
    pub fn write(&self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if !self.headers_sent() {
            let allowed = with_active_vm(|vm| vm.send_headers());
            match allowed {
                Some(false) => {
                    self.output_disabled.set(true);
                }
                None => {
                    self.send_headers();
                    if self.headers_only {
                        self.output_disabled.set(true);
                    }
                }
                _ => {}
            }
        }
        if self.output_disabled.get() || php_sapi::connection::aborted() {
            return;
        }
        if self.backend.request_interrupted() {
            return;
        }
        // (The server may run an include of the request while it takes
        // the output: an SSI `include` in what the script writes.)
        let written = !self.client_gone() && self.backend.write(data);
        self.resume_bailout();
        if !written {
            php_vm::connection::note_abort(None);
        } else if self.implicit_flush.get() && ACTIVE_VM.with(|p| p.get().is_null()) {
            self.flush();
        }
    }

    /// `php_apache_sapi_flush()` without the VM: sends the headers, then
    /// `ap_rflush`.  `false` when the client is gone (the caller runs
    /// `php_handle_aborted_connection()`). Nothing is done for a request
    /// the server interrupted.
    pub fn flush(&self) -> bool {
        if self.backend.request_interrupted() {
            return true;
        }
        self.send_headers();
        let flushed = self.rflush();
        self.resume_bailout();
        flushed
    }

    /// `ap_rflush()` as `php_apache_sapi_flush()` calls it, once the
    /// headers are sent; `false` when the client is gone.
    fn rflush(&self) -> bool {
        if php_sapi::connection::aborted() || self.client_gone() {
            php_vm::connection::note_abort(None);
            return false;
        }
        if self.backend.flush() && !self.client_gone() {
            return true;
        }
        php_vm::connection::note_abort(None);
        false
    }

    /// `php_apache_resume_bailout()` where no VM is at hand (the output
    /// writer, the body reader): an include of the request that ran while
    /// the server was called bailed out, so the request ends here. The
    /// code that called raises it — `ZEND_ECHO` and the output functions
    /// test [`Vm::pending_throw`] after a write — or else the VM does at
    /// its next safe point ([`abort_interrupt`]).
    fn resume_bailout(&self) {
        if self.backend.take_bailout() {
            self.resumed.set(true);
            let _ = with_active_vm(|vm| vm.pending_throw = Some(resumed_bailout()));
            php_vm::interrupt::request_interrupt();
        }
    }

    /// Prepares reading the request body; `false` when there is none.
    fn body_available(&self) -> bool {
        if let Some(b) = self.body_ready.get() {
            return b;
        }
        let ok = self.backend.body_setup().unwrap_or(false);
        self.body_ready.set(Some(ok));
        ok
    }

    /// `sapi_module.read_post()` (`php_apache_sapi_read_post()`): fills
    /// `buf` as far as the body goes; returns the number of bytes read (0
    /// at the end). A read that fails returns 0 for the whole call and
    /// leaves the connection status alone: what the server makes of the
    /// failure (an error response, deferred until the request has shut
    /// down) interrupts the request instead.
    pub fn read_post(&self, buf: &mut [u8]) -> usize {
        if buf.is_empty() || !self.body_available() {
            return 0;
        }
        let n = self.backend.body_read(buf);
        // (`php_apache_sapi_read_post()` returns before it for a brigade
        // it could not flatten.)
        if n != BODY_FLATTEN_FAILED {
            self.resume_bailout();
        }
        let total = usize::try_from(n).unwrap_or(0);
        self.read_post_bytes
            .set(self.read_post_bytes.get() + i64::try_from(total).unwrap_or(0));
        total
    }

    /// Reads the rest of the body.
    pub fn read_rest(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = vec![0u8; POST_BLOCK_SIZE];
        loop {
            let n = self.read_post(&mut buf);
            out.extend_from_slice(&buf[..n]);
            if n < buf.len() {
                break;
            }
        }
        out
    }

    /// The body for `php://input`: the request body buffer, created on
    /// first use from what the server still has (`php_stream_input_read()`).
    pub fn input(&self) -> Vec<u8> {
        let current = self.body.borrow().clone();
        match current {
            Body::Buffered(b) => b,
            Body::Unread => {
                let b = self.read_rest();
                *self.body.borrow_mut() = Body::Buffered(b.clone());
                b
            }
        }
    }

    /// Re-reads the INI values cached by the SAPI (default content type,
    /// timer limit is handled by the callers).
    pub fn refresh_facts(&self, vm: &Vm) {
        let mut f = self.facts.borrow_mut();
        f.default_mimetype = vm.ini_string("default_mimetype").unwrap_or_default();
        f.default_charset = vm.ini_string("default_charset").unwrap_or_default();
        let implicit = vm.ini_bool("implicit_flush") || is_zlib_compression_on(vm);
        self.implicit_flush.set(implicit);
    }
}

/// Whether `zlib.output_compression` is enabled in the VM configuration.
fn is_zlib_compression_on(vm: &Vm) -> bool {
    if let Some(v) = vm.ini_string("zlib.output_compression") {
        if v.eq_ignore_ascii_case(b"on") || v.eq_ignore_ascii_case(b"1") {
            return true;
        }
        if let Ok(n) = std::str::from_utf8(&v).unwrap_or("").trim().parse::<i64>() {
            return n > 0;
        }
    }
    false
}

/// `php_header()` for this SAPI, installed as the VM's `send_headers_hook`
/// (so it runs when output first reaches the SAPI and at request
/// shutdown): `sapi_send_headers()` adds the default `Content-Type`, runs
/// the `header_register_callback()` callable — whose own output sends the
/// headers at once, as in php-src — and sends the headers through
/// [`RequestCtx::send_headers`].  Returns whether output may follow
/// (`SG(request_info).headers_only` denies it to HEAD requests).
pub fn php_header(vm: &mut Vm) -> bool {
    let Some(ctx) = current() else {
        return true;
    };
    if !ctx.headers_sent() {
        ctx.add_default_content_type();
        if !crate::handler::execute_header_callback(vm) {
            return !ctx.headers_only();
        }
        ctx.send_headers();
    }
    vm.headers_sent = true;
    !ctx.headers_only()
}

/// What `php_apache_resume_bailout()` raises in this VM: the bailout of a
/// fatal error, or the one of `php_handle_aborted_connection()`, which
/// unwinds as an exit here.
pub(crate) fn resumed_bailout() -> Throw {
    if php_sapi::connection::bailed_out() {
        Throw::Exit
    } else {
        Throw::Fatal
    }
}

/// `sapi_flush()`: `php_apache_sapi_flush()` — the headers, then
/// `ap_rflush`; a lost client is `php_handle_aborted_connection()`.
/// Nothing is done for a request the server interrupted. The server may
/// run an include of the request while it flushes (an SSI `include` in
/// the output): its bailout is resumed here, and what it left pending is
/// thrown.
pub fn sapi_flush(vm: &mut Vm) -> VmResult<()> {
    let Some(ctx) = current() else {
        return Ok(());
    };
    if ctx.backend.request_interrupted() {
        return Ok(());
    }
    php_header(vm);
    let flushed = ctx.rflush();
    // php_apache_resume_bailout()
    if ctx.backend.take_bailout() {
        return Err(resumed_bailout());
    }
    if !flushed {
        handle_aborted_connection(vm)?;
    }
    match vm.pending_throw.take() {
        Some(t) => Err(t),
        None => Ok(()),
    }
}

/// The VM's `sapi_flush_hook`: the output layer's implicit flush
/// (`implicit_flush`, `ob_implicit_flush()`).  A bailout surfaces right
/// after the write that triggered it, as php-src's `longjmp` does.
pub fn implicit_flush(vm: &mut Vm) {
    if let Err(t) = sapi_flush(vm) {
        if vm.pending_throw.is_none() {
            vm.pending_throw = Some(t);
        }
    }
}

/// `php_handle_aborted_connection()`: see
/// [`php_vm::connection::handle_aborted_connection`].
pub fn handle_aborted_connection(vm: &mut Vm) -> VmResult<()> {
    php_vm::connection::handle_aborted_connection(vm)
}

/// The module's VM interrupt handler: an abort Apache saw on its own
/// (`r->connection->aborted`, which the watchdog polls) is recorded, then
/// `php_handle_aborted_connection()` finishes once as for one `ap_rwrite`
/// noticed ([`php_vm::connection::finish_pending_abort`]).
pub fn abort_interrupt(vm: &mut Vm) -> VmResult<()> {
    // The bailout of an include that a write or a read resumed
    // ([`RequestCtx::resume_bailout`]), when the code that called the
    // server did not raise it itself.
    if with_ctx(|c| c.resumed.replace(false)) == Some(true)
        && matches!(vm.pending_throw, Some(Throw::Fatal | Throw::Exit))
    {
        if let Some(t) = vm.pending_throw.take() {
            return Err(t);
        }
    }
    with_ctx(RequestCtx::record_if_gone);
    php_vm::connection::finish_pending_abort(vm)
}

/// The last step of `php_apache_request_ctor()` in `php_handler()`, as the
/// module's request-startup hook (the last one: its extension registers
/// last): a request the server interrupted while it started — its body
/// could not be read — does not run its script (`zend_bailout()`); any
/// other is running from here on, so a sub-request of it is an include.
pub fn request_started(vm: &mut Vm) {
    let Some(ctx) = current() else {
        return;
    };
    if ctx.backend.request_interrupted() {
        vm.startup_bailout = true;
        return;
    }
    ctx.backend.request_state(RequestState::Running);
    ctx.memory_note.set(!ctx.highlight.get());
}

/// `php_handler()` once `php_execute_script()` returned, before
/// `php_request_shutdown()`: the peak memory of the script in the
/// request's `mod_php_memory_usage` note (for the server's log formats).
/// Called by the request's first shutdown function; not for a highlighted
/// source or a request whose startup failed.
pub fn note_memory_usage() {
    with_ctx(|ctx| {
        if ctx.memory_note.replace(false) {
            set_memory_note(&*ctx.backend);
        }
    });
}

/// `apr_table_set(r->notes, "mod_php_memory_usage", zend_memory_peak_usage(1))`.
fn set_memory_note(r: &dyn Backend) {
    let peak = php_memlimit::memory_get_peak_usage(true).to_string();
    r.table_op(
        Table::Notes,
        TableOp::Set,
        b"mod_php_memory_usage",
        peak.as_bytes(),
    );
}

/// The VM's `timer_hook` (`zend_set_timeout()`): (re)arms the request's
/// CPU-time timer with the new `max_execution_time`.
pub fn arm_timer(vm: &mut Vm, secs: i64) {
    let hard = vm.ini_long("hard_timeout");
    with_ctx(|c| c.timer.reset(secs, hard));
}

/// The VM's standard output: `ub_write` to Apache, sending the headers
/// before the first byte.  Writes are dispatched to the active request
/// context through [`with_ctx`].  `flush()` is a no-op: the VM flushes its stdout
/// before log writes and at shutdown, which must neither commit the
/// headers nor force a chunked response (Apache computes Content-Length
/// for responses that end without an intermediate flush).  PHP's
/// `flush()` and the implicit flush go through [`sapi_flush`] instead.
#[derive(Debug, Default, Clone)]
pub struct ApacheOutput;

impl Write for ApacheOutput {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        with_ctx(|c| c.write(buf));
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `E_ERROR | E_PARSE | E_COMPILE_ERROR | E_USER_ERROR | E_RECOVERABLE_ERROR`:
/// the levels after which `php_error_cb` turns a 200 into a 500 when
/// errors are not displayed.
pub fn is_fatal_level(level: i64) -> bool {
    matches!(level, 1 | 4 | 64 | 256 | 4096)
}

/// `PG(display_errors)` as a boolean.
pub fn display_errors(vm: &Vm) -> bool {
    let v = vm.ini_string("display_errors").unwrap_or_default();
    php_support::ini::display_errors_mode(Some(&v)) != 0
}

/// The 500 status of `php_error_cb` for a fatal error with
/// `display_errors` off, applied when the request's last error is fatal.
pub fn apply_fatal_status(vm: &Vm) {
    let fatal = vm
        .last_error
        .as_ref()
        .is_some_and(|e| is_fatal_level(e.level));
    if !fatal || display_errors(vm) {
        return;
    }
    with_ctx(|ctx| {
        if !ctx.headers_sent() && ctx.headers.borrow().response_code == 200 {
            let _ = ctx.header_op(HeaderOp::Replace(b"HTTP/1.0 500 Internal Server Error", 0));
        }
    });
}

/// Applies the merged `php_value`-family directives (`apply_config()`):
/// `php_admin_*` with `PHP_INI_SYSTEM` access (which also locks the entry
/// against `ini_set`), the others with `PHP_INI_PERDIR`, `.htaccess` ones
/// at the HTACCESS stage.
pub fn apply_dir_config(vm: &mut Vm, entries: &[crate::backend::DirEntry]) {
    use php_support::ini::{Access, Stage};
    let mut sink: Vec<php_support::Diagnostic> = Vec::new();
    for e in entries {
        let access = match e.status {
            crate::backend::DirStatus::PerDir => Access::PERDIR,
            crate::backend::DirStatus::System => Access::SYSTEM,
        };
        let stage = if e.htaccess {
            Stage::Htaccess
        } else {
            Stage::Activate
        };
        let accepted = vm
            .ini
            .alter(&e.name, &e.value, access, stage, false, &mut sink);
        // `zend_alter_ini_entry_ex()` runs the entry's on-modify handler
        // too: an extension that keeps its own copy of its directives
        // (ext/session: `session.save_path`, `session.upload_progress.*`)
        // must see the per-directory value. It restores its copy at
        // request shutdown, as the registry does.
        if accepted {
            let hook_stage = if e.htaccess {
                php_vm::ext::IniStage::Htaccess
            } else {
                php_vm::ext::IniStage::Activate
            };
            let _ = vm.run_ini_modify_hook(&e.name, &e.value, hook_stage);
        }
    }
    sync_cached_ini(vm);
}

/// Mirrors the VM's cached copies of `error_reporting`, `precision` and
/// `serialize_precision` after INI changes made outside `ini_set()`.
pub fn sync_cached_ini(vm: &mut Vm) {
    vm.error_reporting = match vm.ini.get("error_reporting") {
        Some(v) if !v.is_empty() => std::str::from_utf8(v)
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(0),
        _ => 30719,
    };
    vm.precision = vm.ini.get_long("precision");
    vm.serialize_precision = vm.ini.get_long("serialize_precision");
}

/// `apply_config()` of `php_handler()` for an include of the running
/// request: the include's per-directory configuration, applied to the
/// request (and left applied once the include ran, as in php-src). The
/// live `xbithack` and `engine`, which decide whether the include runs;
/// `None` when no script runs on this thread.
pub(crate) fn apply_include_config(entries: &[DirEntry]) -> Option<(bool, bool)> {
    with_active_vm(|vm| {
        apply_dir_config(vm, entries);
        // `OnUpdateTimeout` restarts the timer with a new limit.
        if entries.iter().any(|e| e.name == "max_execution_time") {
            let limit = vm.ini_long("max_execution_time");
            vm.set_time_limit(limit);
        }
        with_ctx(|c| c.refresh_facts(vm));
        (vm.ini_bool("xbithack"), vm.ini_bool("engine"))
    })
}

/// `php_apache_ini_dtor()` for an include `php_handler()` refuses after it
/// applied the include's configuration: `zend_restore_ini_entry(name,
/// ZEND_INI_STAGE_SHUTDOWN)` for each of its entries — back to the value
/// the entry had before the request, not the one before the include.
pub(crate) fn restore_include_config(entries: &[DirEntry]) {
    use php_support::ini::Stage;
    let _ = with_active_vm(|vm| {
        let mut sink: Vec<php_support::Diagnostic> = Vec::new();
        for e in entries {
            if !vm.ini.is_modified(&e.name) || !vm.ini.restore(&e.name, Stage::Shutdown, &mut sink)
            {
                continue;
            }
            vm.sync_ini(&e.name);
            let value = vm.ini.get(&e.name).map(<[u8]>::to_vec).unwrap_or_default();
            let _ = vm.run_ini_modify_hook(&e.name, &value, php_vm::ext::IniStage::Shutdown);
        }
        with_ctx(|c| c.refresh_facts(vm));
    });
}

/// `php_handler()` for an include of the running request, once its checks
/// passed (`parent_req` set): the file of sub-request `r` runs in the
/// request — its superglobals, its output in order — as an include of the
/// code executing now (`zend_execute_script(ZEND_INCLUDE)`), or is
/// highlighted.
///
/// A fatal error (or a lost client) while the file runs ends the request
/// too, but only once the server has returned to it: the bailout is
/// recorded (`ctx->bailout`) and resumed by whoever called the server
/// (`php_apache_resume_bailout()`). One raised before any of the file's
/// code ran — its compile — leaves the including script running. What
/// the file leaves pending (`EG(exception)`: a `ParseError`) is thrown in
/// the including script.
pub(crate) fn run_include(r: &dyn Backend, highlight: bool) {
    use php_vm::include::ScriptEnd;
    let filename = r.str_field(StrField::Filename).unwrap_or_default();
    let bailout = with_active_vm(|vm| {
        if vm.ini_bool("last_modified") {
            r.set_last_modified();
        }
        if highlight {
            let file = Value::Str(ZStr::from(filename.as_slice()));
            return match vm.call_function("highlight_file", vec![file]) {
                Ok(_) => false,
                // No frame of the file was pushed (`EG(vm_stack_top)` is
                // where it was): the including script continues.
                Err(Throw::Fatal | Throw::Exit) => {
                    vm.survive_bailout();
                    false
                }
                Err(t) => {
                    if vm.pending_throw.is_none() {
                        vm.pending_throw = Some(t);
                    }
                    false
                }
            };
        }
        let path = String::from_utf8_lossy(&filename).into_owned();
        match vm.execute_script_as_include(&path) {
            ScriptEnd::BailoutRunning | ScriptEnd::Aborted => true,
            ScriptEnd::BailoutBeforeRun => false,
            end @ (ScriptEnd::Returned | ScriptEnd::Thrown(_)) => {
                set_memory_note(r);
                if let ScriptEnd::Thrown(t) = end {
                    if vm.pending_throw.is_none() {
                        vm.pending_throw = Some(t);
                    }
                }
                false
            }
        }
    });
    if bailout == Some(true) {
        // The request cannot continue after a bailout in a running include.
        with_ctx(|c| c.backend.set_bailout());
    }
}

/// Parameters of [`run`].
#[derive(Debug, Clone)]
pub struct RunParams {
    /// The process configuration.
    pub config: Arc<ProcessConfig>,
    /// The timer watched by the handler thread.
    pub timer: Arc<Timer>,
    /// `application/x-httpd-php-source`: highlight instead of executing.
    pub highlight: bool,
}

pub use php_sapi::{handle_auth_data as auth_data, AuthData};

/// `SG(request_info)` as `php_apache_request_ctor()` and `sapi_activate()`
/// fill it from the `request_rec`, with the authentication already worked
/// out (`php_handle_auth_data()`, else `r->user`).
fn request_info(
    r: &dyn Backend,
    user: Option<&[u8]>,
    password: Option<&[u8]>,
    digest: Option<&[u8]>,
) -> php_sapi::RequestInfo {
    let header = |name: &[u8]| r.table_get(Table::HeadersIn, name);
    let method = r.str_field(StrField::Method);
    php_sapi::RequestInfo {
        headers_only: php_sapi::RequestInfo::is_head(method.as_deref()),
        request_method: method,
        query_string: r.str_field(StrField::Args),
        cookie_data: header(b"Cookie"),
        content_length: header(b"Content-Length").map_or(0, |v| php_support::atol(&v)),
        path_translated: r.str_field(StrField::Filename),
        request_uri: r.str_field(StrField::Uri),
        content_type: header(b"Content-Type"),
        auth_user: user.map(<[u8]>::to_vec),
        auth_password: password.map(<[u8]>::to_vec),
        auth_digest: digest.map(<[u8]>::to_vec),
        proto_num: i32::try_from(r.int_field(IntField::ProtoNum)).unwrap_or(0),
        ..php_sapi::RequestInfo::default()
    }
}

/// Escapes `s` for a single-quoted PHP string literal.
fn php_single_quoted(s: &[u8]) -> Vec<u8> {
    let mut out = vec![b'\''];
    for &c in s {
        if c == b'\'' || c == b'\\' {
            out.push(b'\\');
        }
        out.push(c);
    }
    out.push(b'\'');
    out
}

/// Runs one request on the current thread (`php_handler()` from
/// `php_apache_request_ctor()` to `php_apache_request_dtor()`), maintaining
/// a persistent VM per worker thread and resetting state between requests.
#[allow(clippy::too_many_lines)]
pub fn run(backend: Box<dyn Backend>, params: &RunParams) {
    let _ = php_memlimit::bind_to_current_thread();
    let ctx = Rc::new(RequestCtx::new(backend, params.timer.clone()));
    ctx.highlight.set(params.highlight);
    CURRENT.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let _cleanup = RequestScopeGuard;
    // `php_apache_active_request = ctx`: from here on the shim defers what
    // the server would run inside this request, and tells its includes.
    ctx.backend.request_begin();

    PERSISTENT_VM.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if borrow.is_none() {
            let opts = VmOptions {
                ini: params.config.ini.clone(),
            };
            let exts = crate::extensions::all();
            let refs: Vec<&dyn php_vm::ext::Extension> = exts.iter().map(AsRef::as_ref).collect();
            php_ext_streams::sapi_is_not_cli();
            let vm = Vm::with_extensions(&opts, Box::new(ApacheOutput), &refs);
            *borrow = Some(vm);
        }
        let vm = borrow.as_mut().unwrap();

        apply_dir_config(vm, &ctx.backend.dir_config());
        ctx.refresh_facts(vm);
        if ctx.implicit_flush.get() {
            let mut sink = Vec::new();
            vm.ini.alter(
                "implicit_flush",
                b"1",
                php_support::ini::Access::SYSTEM,
                php_support::ini::Stage::Runtime,
                false,
                &mut sink,
            );
            php_support::output::ob_implicit_flush(vm, true);
        }
        // `zend_set_timeout(EG(timeout_seconds))` at request startup, through
        // the VM's timer hook ([`arm_timer`] → `params.timer`): it also clears
        // an engine timeout flag a previous request left unhandled.  With
        // `max_input_time` at -1 the limit covers reading the input too;
        // `Vm::run_script` re-arms it when the script starts.
        let limit = vm.ini_long("max_execution_time");
        vm.set_time_limit(limit);

        // php_apache_request_ctor()
        let headers_in_auth = ctx.backend.table_get(Table::HeadersIn, b"Authorization");
        let (mut user, password, digest) = auth_data(headers_in_auth.as_deref());
        if user.is_none() {
            user = ctx.backend.str_field(StrField::User);
        }
        ctx.backend.set_user(user.as_deref());
        vm.request_info = request_info(
            &*ctx.backend,
            user.as_deref(),
            password.as_deref(),
            digest.as_deref(),
        );
        for h in ["Content-Length", "Last-Modified", "Expires", "ETag"] {
            ctx.backend
                .table_op(Table::HeadersOut, TableOp::Unset, h.as_bytes(), b"");
        }
        if vm.ini_bool("last_modified") {
            ctx.backend.set_last_modified();
        }

        // php_request_startup()
        vm.script_path = ZStr::from("Unknown");
        if vm.ini_bool("expose_php") {
            let line = format!("X-Powered-By: PHP/{}", php_vm::PHP_VERSION);
            let _ = ctx.header_op(HeaderOp::Replace(line.as_bytes(), 0));
        }
        crate::vars::populate(
            vm,
            &ctx,
            &crate::vars::Auth {
                user,
                password,
                digest,
            },
        );
        install_input_hook();
        vm.shutdown_functions
            .insert(0, (Value::from(crate::functions::FATAL_CHECK), Vec::new()));

        if ctx.client_gone() {
            php_sapi::connection::record_abort();
            if !vm.ini_bool("ignore_user_abort") {
                finish(vm, &ctx);
                vm.request_reset();
                return;
            }
        }

        struct VmGuard;
        impl Drop for VmGuard {
            fn drop(&mut self) {
                ACTIVE_VM.with(|c| c.set(std::ptr::null_mut()));
            }
        }
        ACTIVE_VM.with(|c| c.set(vm as *mut Vm));
        let _vm_guard = VmGuard;

        let filename = ctx
            .backend
            .str_field(StrField::Filename)
            .unwrap_or_default();
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(&filename));
        let saved_cwd = php_support::vcwd::current_dir().ok();
        if let Some(dir) = path.parent() {
            let _ = php_support::vcwd::set_current_dir(dir);
        }
        let script = String::from_utf8_lossy(&filename).into_owned();
        if params.highlight {
            let mut src = b"<?php highlight_file(".to_vec();
            src.extend_from_slice(&php_single_quoted(&filename));
            src.extend_from_slice(b");");
            vm.run_script(&src, &script);
        } else {
            let src = std::fs::read(&path).unwrap_or_default();
            vm.run_script(&src, &script);
        }
        // The executor is shut down (`!EG(active)`): no include from here.
        ctx.backend.request_state(RequestState::Ended);
        finish(vm, &ctx);
        if let Some(cwd) = saved_cwd {
            let _ = php_support::vcwd::set_current_dir(&cwd);
        }
        vm.request_reset();
    });
}

/// Cleanup guard executed at the end of each request on the worker thread,
/// collecting freed heap memory back to mimalloc chunks while retaining thread
/// ownership for subsequent requests.
struct RequestScopeGuard;

impl Drop for RequestScopeGuard {
    fn drop(&mut self) {
        CURRENT.with(|c| *c.borrow_mut() = None);
        let _ = php_memlimit::collect_heap();
    }
}

/// After `php_request_shutdown()` (which `Vm::run_script` performed: the
/// shutdown functions applied the fatal status, the output layer sent the
/// headers through [`php_header`]): the timer is disarmed
/// (`zend_unset_timeout`), the headers go out if nothing did yet, and
/// uploaded files that were not moved are deleted.
fn finish(vm: &mut Vm, ctx: &RequestCtx) {
    ctx.timer.disarm();
    apply_fatal_status(vm);
    php_header(vm);
    // A callable registered after the headers went out never ran: it may
    // not outlive the request.
    let unused = ctx.header_callback.borrow_mut().take();
    drop(unused);
    crate::multipart::cleanup(&std::mem::take(&mut vm.rfc1867_uploaded_files));
}

/// Makes `php://input` read the request body through the SAPI (the
/// streams layer's output/filename hooks are re-installed as
/// `php-ext-streams` sets them up).
fn install_input_hook() {
    use php_ext_streams::bridge::with_vm;
    // The streams layer's per-request state (the `php://input` body it
    // caches, per-request wrapper and filter registrations, the stat
    // cache) starts empty: a prefork child serves many requests on this
    // thread.
    php_streams::state::reset_request();
    php_streams::state::set_hooks(php_streams::state::Hooks {
        output: Some(Box::new(|data: &[u8]| {
            let data = data.to_vec();
            let _ = with_vm(|vm| vm.output(&data));
        })),
        executed_filename: Some(Box::new(|| {
            with_vm(|vm| vm.current_location().0.as_bytes().to_vec())
        })),
        request_body: Some(Box::new(|| with_ctx(|c| c.input()).unwrap_or_default())),
    });
    php_streams::state::update_settings(|s| s.sapi_is_cli = false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::MockBackend;

    const SEC: i64 = 1_000_000_000;

    #[test]
    fn timer_unlimited_never_expires() {
        let t = Timer::default();
        t.reset_at(0, 0, 0);
        assert_eq!(t.check(i64::MAX), Expiry::None);
        assert!(!t.timed_out());
        assert_eq!(t.limit(), 0);
    }

    #[test]
    fn timer_soft_expiry_without_hard_timeout_disarms() {
        let t = Timer::default();
        t.reset_at(10 * SEC, 2, 0);
        assert_eq!(t.check(10 * SEC + 2 * SEC - 1), Expiry::None);
        assert!(!t.timed_out());
        assert_eq!(t.check(12 * SEC), Expiry::Soft);
        assert!(t.timed_out(), "PHP_CONNECTION_TIMEOUT");
        assert_eq!(t.limit(), 2);
        // Disarmed: php-src's zend_timeout() unsets the timer.
        assert_eq!(t.check(i64::MAX), Expiry::None);
    }

    #[test]
    fn timer_hard_timeout_follows_the_soft_expiry() {
        let t = Timer::default();
        t.reset_at(0, 3, 5);
        assert_eq!(t.check(3 * SEC), Expiry::Soft);
        assert_eq!(t.hard_limit(), 5);
        // Counting hard_timeout from the soft expiry.
        assert_eq!(t.check(3 * SEC + 5 * SEC - 1), Expiry::None);
        assert_eq!(t.check(8 * SEC), Expiry::Hard);
        assert_eq!(
            t.check(i64::MAX),
            Expiry::None,
            "disarmed after the hard expiry"
        );
    }

    #[test]
    fn timer_reset_cancels_the_hard_phase() {
        let t = Timer::default();
        t.reset_at(0, 1, 5);
        assert_eq!(t.check(SEC), Expiry::Soft);
        // set_time_limit() in a shutdown function re-arms a soft timer.
        t.reset_at(SEC, 2, 5);
        assert_eq!(t.check(2 * SEC), Expiry::None);
        assert_eq!(t.check(3 * SEC), Expiry::Soft);
        t.disarm();
        assert_eq!(t.check(i64::MAX), Expiry::None);
    }

    #[test]
    fn timer_reset_uses_the_thread_clock() {
        let t = Timer::default();
        t.reset(1, 0);
        assert!(t.state().start_cpu_ns <= thread_cpu_ns());
        assert_eq!(t.check(thread_cpu_ns()), Expiry::None);
        t.reset(-5, -1);
        assert_eq!(t.limit(), 0, "negative limits are unlimited");
        assert_eq!(t.hard_limit(), 0);
    }

    #[test]
    fn ctx_output_sends_headers_once() {
        let ctx = RequestCtx::new(Box::new(MockBackend::default()), Arc::new(Timer::default()));
        assert!(!ctx.headers_sent());
        ctx.write(b"hi");
        assert!(ctx.headers_sent());
        ctx.write(b" there");
        assert!(ctx.flush());
        assert!(!php_sapi::connection::aborted());
        assert_eq!(ctx.connection_status(), 0);
    }

    #[test]
    fn flush_sends_headers_like_php_apache_sapi_flush() {
        let ctx = RequestCtx::new(Box::new(MockBackend::default()), Arc::new(Timer::default()));
        assert!(ctx.flush());
        assert!(
            ctx.headers_sent(),
            "sapi_send_headers() precedes ap_rflush()"
        );
    }

    #[test]
    fn lost_client_marks_the_connection_aborted() {
        let m = MockBackend::default();
        *m.disconnected.borrow_mut() = true;
        let ctx = RequestCtx::new(Box::new(m), Arc::new(Timer::default()));
        ctx.write(b"hi");
        assert!(php_sapi::connection::aborted());
        assert_eq!(ctx.connection_status(), CONNECTION_ABORTED);
        assert!(!ctx.flush());
        // Later writes are dropped without touching the server again.
        ctx.write(b"more");
        assert!(php_sapi::connection::aborted());
    }

    #[test]
    fn head_requests_get_no_body() {
        let m = MockBackend::default().with_str(StrField::Method, b"HEAD");
        let ctx = RequestCtx::new(Box::new(m), Arc::new(Timer::default()));
        assert!(ctx.headers_only());
        let m = MockBackend::default().with_str(StrField::Method, b"GET");
        let ctx = RequestCtx::new(Box::new(m), Arc::new(Timer::default()));
        assert!(!ctx.headers_only());
    }

    #[test]
    fn ctx_reads_body() {
        let m = MockBackend::default();
        m.body_in.borrow_mut().extend_from_slice(b"abc");
        let ctx = RequestCtx::new(Box::new(m), Arc::new(Timer::default()));
        assert_eq!(ctx.input(), b"abc");
        assert_eq!(ctx.input(), b"abc");
        assert_eq!(ctx.read_post_bytes.get(), 3);
    }

    #[test]
    fn an_interrupted_request_reaches_the_client_no_more() {
        let m = Rc::new(MockBackend::default());
        let ctx = RequestCtx::new(Box::new(m.clone()), Arc::new(Timer::default()));
        ctx.write(b"shown");
        *m.interrupted.borrow_mut() = true;
        ctx.write(b"dropped");
        assert!(ctx.flush(), "php_apache_sapi_flush() returns at once");
        assert_eq!(*m.flushes.borrow(), 0);
        assert_eq!(*m.body_out.borrow(), b"shown");
        assert!(!php_sapi::connection::aborted());
    }

    #[test]
    fn headers_of_an_interrupted_request_only_count_as_sent() {
        let m = Rc::new(MockBackend::default());
        *m.interrupted.borrow_mut() = true;
        let ctx = RequestCtx::new(Box::new(m.clone()), Arc::new(Timer::default()));
        assert_eq!(ctx.header_op(HeaderOp::Replace(b"X-A: 1", 0)), Ok(true));
        ctx.write(b"x");
        assert!(ctx.headers_sent(), "SG(headers_sent)");
        assert!(
            ctx.headers.borrow().headers.is_empty(),
            "php_apache_sapi_header_handler() returned 0"
        );
        assert_eq!(*m.status.borrow(), None);
        assert_eq!(*m.content_type.borrow(), None);
        assert_eq!(m.table_entries(Table::HeadersOut), Vec::new());
        assert!(m.body_out.borrow().is_empty());
    }

    #[test]
    fn a_failed_body_read_returns_nothing_and_aborts_nothing() {
        let m = MockBackend::default();
        m.body_in.borrow_mut().extend_from_slice(b"abc");
        *m.body_error.borrow_mut() = true;
        let ctx = RequestCtx::new(Box::new(m), Arc::new(Timer::default()));
        let mut buf = [0u8; 8];
        assert_eq!(ctx.read_post(&mut buf), 0);
        assert_eq!(ctx.read_post_bytes.get(), 0);
        assert!(
            !php_sapi::connection::aborted(),
            "php_apache_sapi_read_post() leaves PG(connection_status) alone"
        );
        assert_eq!(ctx.input(), b"", "php://input is empty");
    }

    #[test]
    fn a_body_read_fills_the_buffer_in_one_call() {
        let m = MockBackend::default();
        m.body_in.borrow_mut().extend_from_slice(b"abcdef");
        let ctx = RequestCtx::new(Box::new(m), Arc::new(Timer::default()));
        let mut buf = [0u8; 4];
        assert_eq!(ctx.read_post(&mut buf), 4);
        assert_eq!(&buf, b"abcd");
        assert_eq!(ctx.read_post(&mut buf), 2);
        assert_eq!(ctx.read_post(&mut []), 0);
        assert_eq!(ctx.read_post_bytes.get(), 6);
    }

    #[test]
    fn a_bailout_resumed_by_a_write_waits_for_the_vm() {
        let m = Rc::new(MockBackend::default());
        let ctx = RequestCtx::new(Box::new(m.clone()), Arc::new(Timer::default()));
        // An include ran inside the write and bailed out.
        m.set_bailout();
        ctx.write(b"x");
        assert!(!m.take_bailout(), "php_apache_resume_bailout() cleared it");
        assert!(ctx.resumed.get());
        assert_eq!(*m.body_out.borrow(), b"x");
        assert!(matches!(resumed_bailout(), Throw::Fatal));
    }

    #[test]
    fn the_request_becomes_the_active_one() {
        let m = Rc::new(MockBackend::default());
        let ctx = Rc::new(RequestCtx::new(
            Box::new(m.clone()),
            Arc::new(Timer::default()),
        ));
        CURRENT.with(|c| *c.borrow_mut() = Some(ctx.clone()));
        let mut vm = Vm::new(&VmOptions::default(), Box::new(ApacheOutput));
        ctx.backend.request_begin();
        assert_eq!(*m.state.borrow(), Some(RequestState::Starting));
        // php_apache_request_ctor() of a request the server interrupted
        // (its body could not be read): zend_bailout().
        *m.interrupted.borrow_mut() = true;
        request_started(&mut vm);
        assert!(vm.startup_bailout);
        assert_eq!(*m.state.borrow(), Some(RequestState::Starting));
        note_memory_usage();
        assert_eq!(m.table_get(Table::Notes, b"mod_php_memory_usage"), None);
        // Any other is running from here on.
        *m.interrupted.borrow_mut() = false;
        vm.startup_bailout = false;
        request_started(&mut vm);
        assert!(!vm.startup_bailout);
        assert_eq!(*m.state.borrow(), Some(RequestState::Running));
        note_memory_usage();
        let note = m.table_get(Table::Notes, b"mod_php_memory_usage");
        let note = String::from_utf8(note.expect("the note is set")).unwrap();
        assert!(note.parse::<u64>().is_ok(), "{note}");
        CURRENT.with(|c| *c.borrow_mut() = None);
    }

    #[test]
    fn quoting() {
        assert_eq!(php_single_quoted(b"a'b\\c"), b"'a\\'b\\\\c'");
    }

    #[test]
    fn client_aborted_field_detected() {
        let m = MockBackend::default().with_int(IntField::Aborted, 1);
        let ctx = RequestCtx::new(Box::new(m), Arc::new(Timer::default()));
        assert_eq!(ctx.connection_status(), CONNECTION_ABORTED);
        assert!(php_sapi::connection::aborted());
        assert!(!ctx.flush());
    }

    #[test]
    fn implicit_flush_flag_detected() {
        let opts = VmOptions::default();
        let mut vm = Vm::new(&opts, Box::new(ApacheOutput));
        let ctx = RequestCtx::new(Box::new(MockBackend::default()), Arc::new(Timer::default()));
        assert!(!ctx.implicit_flush.get());
        let mut sink = Vec::new();
        vm.ini.alter(
            "implicit_flush",
            b"1",
            php_support::ini::Access::SYSTEM,
            php_support::ini::Stage::Runtime,
            false,
            &mut sink,
        );
        ctx.refresh_facts(&vm);
        assert!(ctx.implicit_flush.get());
    }
}
