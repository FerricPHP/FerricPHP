// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The PHP threads: each has an allocator of its own (`php_memlimit`'s
//! per-thread heap, as php-src ZTS) and owns a VM, made once (module
//! startup), and takes requests from the shared bounded queue. In classic
//! mode it runs each through the CGI SAPI's request path of
//! `php-cli-server` (as our php-fpm runs one) and resets the VM for the
//! next request (`Vm::request_reset`, as `mod_php` and `php -S` do). In
//! worker mode a worker script boots the application once and handles the
//! requests itself (`php_server_handle_request()`, the model of `FrankenPHP`).
//! Either way the output goes to the network side as it is written.

use bytes::Bytes;
use php_cli_server::headers::HeaderOp;
use php_cli_server::parser::Method;
use php_cli_server::request::Request;
use php_cli_server::sapi::{
    run_request, worker_request_begin, worker_request_end, CgiInfo, CliServerModule,
    ExtensionFactory, FastCgiStreams, OutputSlot, PreparedVm, RequestCtx, ServerConfig,
    ServerOutput,
};
use php_runtime::Value;
use php_vm::ext::{Args, Extension, ModuleBuilder};
use php_vm::{Throw, Vm, VmOptions, VmResult};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

/// The SAPI's INI defaults: php-fpm's (the CGI SAPI's `main.c` defaults,
/// as `php-cgi` and `php-fpm` apply them).
const SAPI_INI: &[(&str, &str)] = &[
    ("display_errors", "1"),
    ("html_errors", "1"),
    ("implicit_flush", "0"),
    ("max_execution_time", "30"),
    ("register_argc_argv", "0"),
];

/// One request for a PHP thread.
#[derive(Debug)]
pub struct Job {
    /// The request as the SAPI layer reads it (method, URI, headers, body,
    /// the script in `path_translated`).
    pub request: Request,
    /// The CGI variables (`$_SERVER`).
    pub vars: Vec<(Vec<u8>, Vec<u8>)>,
    /// `$_SERVER['PHP_SELF']`.
    pub php_self: Vec<u8>,
    /// Where the output goes: the CGI response, head then body.
    pub out: mpsc::Sender<Bytes>,
}

/// Output collected before it goes to the network thread: `php-fpm`'s
/// `FastCGI` layer fills 8 KiB records the same way (`fcgi_write`), and a
/// page of many small `echo`s would otherwise cost a handoff between
/// threads for each one.
const OUTPUT_RECORD: usize = 8 << 10;

/// The request's output channel as the SAPI layer writes to it. The PHP
/// thread closes it when the request is done ([`Channel::close`]): the
/// response must end then, not once the last holder of the request's
/// context lets go of it (the `php://input` hook keeps one until the next
/// request), as `php -S` shuts its socket's write side.
#[derive(Debug)]
struct Channel {
    tx: RefCell<Option<mpsc::Sender<Bytes>>>,
    gone: Cell<bool>,
    /// Output not sent yet: up to [`OUTPUT_RECORD`] bytes, until a
    /// `flush()` or the end of the request.
    pending: RefCell<Vec<u8>>,
}

impl Channel {
    fn new(tx: mpsc::Sender<Bytes>) -> Self {
        Channel {
            tx: RefCell::new(Some(tx)),
            gone: Cell::new(false),
            pending: RefCell::new(Vec::with_capacity(OUTPUT_RECORD)),
        }
    }

    /// Sends what is pending. Waits while the client is behind (the
    /// channel is bounded); fails once the network side dropped the
    /// response.
    fn send_pending(&self) -> bool {
        let mut pending = self.pending.borrow_mut();
        if pending.is_empty() {
            return !self.gone.get();
        }
        let tx = self.tx.borrow();
        let Some(tx) = tx.as_ref().filter(|_| !self.gone.get()) else {
            pending.clear();
            return false;
        };
        let chunk = Bytes::from(std::mem::replace(
            &mut *pending,
            Vec::with_capacity(OUTPUT_RECORD),
        ));
        if tx.blocking_send(chunk).is_err() {
            self.gone.set(true);
            return false;
        }
        true
    }

    /// Ends the response, after what is pending.
    fn close(&self) {
        self.send_pending();
        drop(self.tx.borrow_mut().take());
    }
}

impl FastCgiStreams for Channel {
    fn stdout(&self, data: &[u8]) -> bool {
        if self.gone.get() || self.tx.borrow().is_none() {
            return false;
        }
        self.pending.borrow_mut().extend_from_slice(data);
        if self.pending.borrow().len() >= OUTPUT_RECORD {
            return self.send_pending();
        }
        true
    }

    fn stderr(&self, data: &[u8]) -> bool {
        std::io::stderr().write_all(data).is_ok()
    }

    fn flush(&self) -> bool {
        self.send_pending()
    }

    fn is_finished(&self) -> bool {
        self.tx.borrow().is_none()
    }

    /// `fastcgi_finish_request()`: the response ends now; the script runs
    /// on with its output dropped.
    fn finish(&self) -> bool {
        if self.tx.borrow().is_none() {
            return false;
        }
        self.close();
        true
    }

    fn peer_gone(&self) -> bool {
        self.gone.get()
            || self
                .tx
                .borrow()
                .as_ref()
                .is_none_or(mpsc::Sender::is_closed)
    }
}

/// Worker mode: one script per PHP thread boots the application once,
/// then handles request after request (`php_server_handle_request()`).
#[derive(Debug, Clone)]
pub struct WorkerConfig {
    /// The worker script, absolute.
    pub script: std::path::PathBuf,
    /// `SCRIPT_NAME` of the worker script (its path under the document
    /// root).
    pub script_name: String,
    /// Requests a worker handles before its VM is replaced by a fresh one
    /// (0: no limit).
    pub max_requests: usize,
}

/// The PHP side: the queue's sending end.
#[derive(Debug, Clone)]
pub struct Pool {
    jobs: mpsc::Sender<Job>,
    threads: usize,
}

/// Why a job was not queued.
#[derive(Debug)]
pub enum Refused {
    /// The queue is full: 503.
    Busy,
    /// The PHP threads are gone: 500.
    Gone,
}

/// What a PHP thread needs from the pool.
#[derive(Clone)]
struct ThreadCfg {
    jobs: Arc<Mutex<mpsc::Receiver<Job>>>,
    server: ServerConfig,
    worker: Option<WorkerConfig>,
}

impl Pool {
    /// Starts `threads` PHP threads with a queue of `queue` requests, and
    /// waits for their module startup. `None` when a thread could not
    /// start.
    pub fn start(
        threads: usize,
        queue: usize,
        document_root: &std::path::Path,
        ini: &[(String, String)],
        extensions: ExtensionFactory,
        worker: Option<WorkerConfig>,
    ) -> Option<Pool> {
        let (tx, rx) = mpsc::channel::<Job>(queue);
        let mut all_ini: Vec<(String, String)> = SAPI_INI
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        all_ini.extend(ini.iter().cloned());
        let cfg = ThreadCfg {
            jobs: Arc::new(Mutex::new(rx)),
            server: ServerConfig {
                document_root: document_root.to_string_lossy().as_bytes().to_vec(),
                host: String::new(),
                port: 0,
                router: None,
                ini: all_ini,
                extensions,
            },
            worker,
        };
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
        for i in 0..threads {
            let (cfg, ready) = (cfg.clone(), ready_tx.clone());
            std::thread::Builder::new()
                .name(format!("php-{i}"))
                .stack_size(256 << 20)
                .spawn(move || serve(&cfg, &ready))
                .ok()?;
        }
        drop(ready_tx);
        for _ in 0..threads {
            ready_rx.recv().ok()?;
        }
        Some(Pool { jobs: tx, threads })
    }

    /// The PHP threads running.
    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Queues `job` without waiting.
    ///
    /// # Errors
    /// [`Refused::Busy`] when the queue is full, [`Refused::Gone`] when no
    /// PHP thread is left.
    pub fn submit(&self, job: Job) -> Result<(), Refused> {
        self.jobs.try_send(job).map_err(|e| match e {
            mpsc::error::TrySendError::Full(_) => Refused::Busy,
            mpsc::error::TrySendError::Closed(_) => Refused::Gone,
        })
    }
}

/// A VM registered as the FPM SAPI (`php_sapi_name()` is `fpm-fcgi`, as
/// for a script behind nginx and php-fpm), with the server's own functions
/// ([`WorkerModule`]), writing to the request its slot holds.
fn new_vm(cfg: &ServerConfig) -> PreparedVm {
    let opts = VmOptions {
        ini: cfg.ini.clone(),
    };
    let mut exts = (cfg.extensions)();
    exts.push(Box::new(CliServerModule {
        cgi: true,
        fpm: true,
    }));
    exts.push(Box::new(WorkerModule));
    let refs: Vec<&dyn Extension> = exts.iter().map(AsRef::as_ref).collect();
    let slot = Rc::new(RefCell::new(None));
    let vm = Vm::with_extensions(&opts, Box::new(ServerOutput(slot.clone())), &refs);
    PreparedVm { vm, slot }
}

/// The request context of `job`, writing to its channel.
fn job_ctx(job: Job) -> (Rc<RequestCtx>, Rc<Channel>) {
    let cgi = CgiInfo {
        php_self: job.php_self,
        fcgi_env: Some(job.vars),
        ..CgiInfo::default()
    };
    let channel = Rc::new(Channel::new(job.out));
    let streams: Rc<dyn FastCgiStreams> = channel.clone();
    let ctx = Rc::new(RequestCtx::new_cgi(job.request, cgi).with_fastcgi(streams));
    (ctx, channel)
}

/// The next job from the shared queue; `None` once the server shuts the
/// queue. One thread waits on the queue at a time; the others wait for
/// the lock, and the next request goes to whichever gets it.
fn next_job(jobs: &Mutex<mpsc::Receiver<Job>>) -> Option<Job> {
    match jobs.lock() {
        Ok(mut rx) => rx.blocking_recv(),
        Err(_) => None,
    }
}

/// A PHP thread's life: an allocator of its own (its `memory_limit` and
/// `memory_get_usage()` count its requests alone, as php-src ZTS's heap
/// per thread), module startup, then requests until the queue closes.
fn serve(cfg: &ThreadCfg, ready: &std::sync::mpsc::Sender<()>) {
    let attached = php_memlimit::attach_thread();
    if attached.is_none() {
        eprintln!(
            "php-server: {}: no allocator of its own (at most {} PHP threads); memory_limit counts the shared one",
            std::thread::current().name().unwrap_or("php"),
            php_memlimit::MAX_THREADS
        );
    }
    let prepared = new_vm(&cfg.server);
    let _ = ready.send(());
    match &cfg.worker {
        None => per_request(cfg, prepared),
        Some(worker) => worker_loop(cfg, worker, prepared),
    }
    drop(attached);
}

/// Classic mode: each request runs its script from a clean VM.
fn per_request(cfg: &ThreadCfg, mut prepared: PreparedVm) {
    let slot = prepared.slot.clone();
    while let Some(job) = next_job(&cfg.jobs) {
        let (ctx, channel) = job_ctx(job);
        let (_, mut vm) = run_request(prepared, &ctx, &cfg.server, false);
        // `zend_deactivate()` restores the INI entries (what that reports
        // still reaches the client), then the response ends.
        vm.ini_deactivate();
        channel.close();
        drop(ctx);
        vm.request_reset();
        php_memlimit::collect_at_request_end();
        prepared = PreparedVm {
            vm,
            slot: slot.clone(),
        };
    }
}

thread_local! {
    /// The worker running on this thread, for `php_server_handle_request()`.
    static WORKER: RefCell<Option<Rc<WorkerState>>> = const { RefCell::new(None) };
}

/// A running worker script's side of the server.
struct WorkerState {
    jobs: Arc<Mutex<mpsc::Receiver<Job>>>,
    server: ServerConfig,
    slot: OutputSlot,
    /// The worker script's own context: its output (to the log) and
    /// `$_SERVER` between requests.
    boot: Rc<RequestCtx>,
    max_requests: usize,
    handled: Cell<usize>,
    /// The queue closed: the server is shutting down.
    closed: Cell<bool>,
}

/// Worker mode: the worker script runs as one long PHP request and handles
/// the thread's requests with `php_server_handle_request()`. When it ends
/// (its loop is done, `max_requests` was reached, an uncaught exception or
/// a fatal error), its request shuts down and it starts again, on a fresh
/// VM after `max_requests`.
fn worker_loop(cfg: &ThreadCfg, worker: &WorkerConfig, mut prepared: PreparedVm) {
    loop {
        let slot = prepared.slot.clone();
        let boot = boot_ctx(worker, &cfg.server);
        let state = Rc::new(WorkerState {
            jobs: cfg.jobs.clone(),
            server: cfg.server.clone(),
            slot: slot.clone(),
            boot: boot.clone(),
            max_requests: worker.max_requests,
            handled: Cell::new(0),
            closed: Cell::new(false),
        });
        WORKER.with(|w| *w.borrow_mut() = Some(state.clone()));
        let (_, mut vm) = run_request(prepared, &boot, &cfg.server, false);
        WORKER.with(|w| *w.borrow_mut() = None);
        vm.ini_deactivate();
        drop(boot);
        vm.request_reset();
        php_memlimit::collect_at_request_end();
        if state.closed.get() {
            return;
        }
        let recycle = worker.max_requests > 0 && state.handled.get() >= worker.max_requests;
        if state.handled.get() == 0 {
            // A script that ends before its first request would restart
            // in a busy loop: wait a little first.
            eprintln!(
                "php-server: worker {} ended without handling a request; restarting in 1 s",
                worker.script.to_string_lossy()
            );
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        prepared = if recycle {
            drop(vm);
            new_vm(&cfg.server)
        } else {
            PreparedVm { vm, slot }
        };
    }
}

/// The worker script's own request: `GET /` of the script, with no client.
fn boot_ctx(worker: &WorkerConfig, server: &ServerConfig) -> Rc<RequestCtx> {
    let script = worker.script.to_string_lossy().as_bytes().to_vec();
    let name = worker.script_name.as_bytes().to_vec();
    let request = Request {
        method: Method::Get,
        protocol_version: 101,
        request_uri: Some(name.clone()),
        vpath: Some(name.clone()),
        path_translated: Some(script.clone()),
        ext: b"php".to_vec(),
        ..Request::default()
    };
    let vars: Vec<(Vec<u8>, Vec<u8>)> = [
        (&b"SCRIPT_FILENAME"[..], script.clone()),
        (b"SCRIPT_NAME", name.clone()),
        (b"REQUEST_URI", name.clone()),
        (b"DOCUMENT_ROOT", server.document_root.clone()),
        (b"REQUEST_METHOD", b"GET".to_vec()),
        (b"SERVER_PROTOCOL", b"HTTP/1.1".to_vec()),
        (b"GATEWAY_INTERFACE", b"CGI/1.1".to_vec()),
        (b"SERVER_SOFTWARE", b"php-server".to_vec()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_vec(), v))
    .collect();
    let cgi = CgiInfo {
        php_self: name,
        fcgi_env: Some(vars),
        ..CgiInfo::default()
    };
    let streams: Rc<dyn FastCgiStreams> = Rc::new(LogStreams::default());
    Rc::new(RequestCtx::new_cgi(request, cgi).with_fastcgi(streams))
}

/// Where a worker script's output outside a request goes: the server's
/// standard error, as `FrankenPHP` logs it, without the CGI head its
/// request sends first.
#[derive(Debug, Default)]
struct LogStreams {
    /// The head has been passed (its blank line seen).
    past_head: Cell<bool>,
    /// The end of the head seen so far, to find its blank line across
    /// writes.
    tail: RefCell<Vec<u8>>,
}

impl FastCgiStreams for LogStreams {
    fn stdout(&self, data: &[u8]) -> bool {
        let mut data = data;
        if !self.past_head.get() {
            let mut tail = self.tail.borrow_mut();
            let seen = tail.len();
            tail.extend_from_slice(data);
            let Some(end) = crate::cgi::head_end(&tail) else {
                let keep = tail.len().saturating_sub(3);
                tail.drain(..keep);
                return true;
            };
            self.past_head.set(true);
            data = &data[end.saturating_sub(seen).min(data.len())..];
        }
        std::io::stderr().write_all(data).is_ok()
    }

    fn stderr(&self, data: &[u8]) -> bool {
        std::io::stderr().write_all(data).is_ok()
    }

    fn flush(&self) -> bool {
        true
    }
}

/// The server's PHP functions.
#[derive(Debug)]
struct WorkerModule;

impl Extension for WorkerModule {
    fn name(&self) -> &'static str {
        "php_server"
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        m.function_static(
            "php_server_handle_request(callable $handler): bool",
            handle_request,
        );
    }
}

/// `php_server_handle_request(callable $handler): bool`: waits for the
/// next request for this thread, runs `$handler()` as that request (its
/// superglobals, headers and output), ends the response, and returns
/// `true`; `false` without a request when the server shuts down, the
/// worker reached `--max-requests`, or the script is not a worker.
/// `$handler`'s exception is thrown on after the response ended (as a
/// 500 if nothing was sent yet).
fn handle_request(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let handler = a.get(0).unwrap_or(Value::Null);
    let Some(w) = WORKER.with(|w| w.borrow().clone()) else {
        return Ok(Value::Bool(false));
    };
    if w.max_requests > 0 && w.handled.get() >= w.max_requests {
        return Ok(Value::Bool(false));
    }
    let Some(job) = next_job(&w.jobs) else {
        w.closed.set(true);
        return Ok(Value::Bool(false));
    };
    let (ctx, channel) = job_ctx(job);
    worker_request_begin(vm, &w.slot, &ctx, &w.server);
    // `max_execution_time` counts each request.
    vm.script_timer();
    let r = vm.call_value(&handler, Vec::new());
    if matches!(r, Err(Throw::Exception(_))) && !ctx.headers_sent() {
        let _ = ctx.header_op(HeaderOp::SetStatus(500));
    }
    worker_request_end(vm, &w.slot, &ctx, &w.boot);
    channel.close();
    drop(ctx);
    w.handled.set(w.handled.get() + 1);
    r.map(|_| Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_goes_in_records_until_a_flush_or_the_end() {
        let (tx, mut rx) = mpsc::channel::<Bytes>(16);
        let ch = Channel::new(tx);
        assert!(ch.stdout(b"Status: 200\r\n\r\n"));
        assert!(ch.stdout(b"<p>"));
        assert!(rx.try_recv().is_err(), "small writes wait");
        assert!(ch.flush());
        assert_eq!(&rx.try_recv().unwrap()[..], b"Status: 200\r\n\r\n<p>");
        assert!(ch.stdout(&[b'x'; OUTPUT_RECORD]));
        assert_eq!(rx.try_recv().unwrap().len(), OUTPUT_RECORD);
        assert!(ch.stdout(b"</p>"));
        ch.close();
        assert_eq!(&rx.try_recv().unwrap()[..], b"</p>");
        assert!(rx.try_recv().is_err());
        assert!(!ch.stdout(b"late"), "nothing after the end");
    }

    #[test]
    fn a_gone_client_is_reported() {
        let (tx, rx) = mpsc::channel::<Bytes>(16);
        let ch = Channel::new(tx);
        drop(rx);
        assert!(ch.stdout(b"a"), "pending until sent");
        assert!(!ch.flush());
        assert!(ch.peer_gone());
        assert!(!ch.stdout(b"b"));
    }
}
