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
//!
//! Several PHP threads share the queue. Each thread's VM has its own working
//! directory, environment view, interrupt flag and timers (the engine's
//! per-thread state, its `zts` feature, which the server always builds with),
//! and all of them share one opcache segment.
//! A thread that panics answers its request 500 and is replaced by a new
//! one, so a bug reached from one script does not take the process down.

use crate::body::BodyPermit;
use crate::script::ScriptCache;
use bytes::Bytes;
use php_cli_server::headers::HeaderOp;
use php_cli_server::parser::Method;
use php_cli_server::preload;
use php_cli_server::request::Request;
use php_cli_server::sapi::{
    router_return, run_request, worker_request_begin, worker_request_end, CgiInfo, CliServerModule,
    ExtensionFactory, FastCgiStreams, Outcome, OutputSlot, PreparedVm, RequestCtx, ServerConfig,
    ServerOutput,
};
use php_runtime::Value;
use php_vm::ext::{Args, Extension, ModuleBuilder};
use php_vm::{PersistentDeclarations, Throw, Vm, VmOptions, VmResult};
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;

/// The SAPI's INI defaults: php-fpm's (the CGI SAPI's `main.c` defaults,
/// as `php-cgi` and `php-fpm` apply them), except for errors. php-fpm
/// shows errors to the client and logs none only when no `php.ini` says
/// otherwise, and distributions install `php.ini-production`
/// (`display_errors=Off`, `log_errors=On`). php-server reads no `php.ini`,
/// so it keeps errors, and the paths and code they show, from the clients
/// itself: they are logged, to stderr when no `error_log` is set.
/// `-d display_errors=1` shows them.
const SAPI_INI: &[(&str, &str)] = &[
    ("display_errors", "0"),
    ("html_errors", "1"),
    ("implicit_flush", "0"),
    ("log_errors", "1"),
    ("max_execution_time", "30"),
    // Compiled scripts are kept across requests and shared between the PHP
    // threads through the opcache segment (bytecode payloads, O6); `-d
    // opcache.enable=0` turns it off.
    ("opcache.enable", "1"),
    ("register_argc_argv", "0"),
];

/// Tracks whether a client's TCP socket is still open while its PHP job waits
/// in the bounded pool queue, without ever inspecting a closed/reused fd.
#[derive(Debug)]
pub struct PeerWatch {
    #[cfg(unix)]
    fd: Mutex<Option<std::os::fd::RawFd>>,
    #[cfg(not(unix))]
    closed: AtomicBool,
}

/// Clears [`PeerWatch`] before the underlying TCP stream drops and closes its
/// descriptor.
#[derive(Debug)]
pub struct PeerGuard(Arc<PeerWatch>);

impl Drop for PeerGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            *self.0.fd.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
        #[cfg(not(unix))]
        {
            self.0.closed.store(true, Ordering::Release);
        }
    }
}

impl PeerWatch {
    /// Creates a `(watch, guard)` pair tied to `fd`. Drop `guard` strictly
    /// before closing `fd`.
    #[cfg(unix)]
    #[must_use]
    pub fn new(fd: std::os::fd::RawFd) -> (Arc<Self>, PeerGuard) {
        let watch = Arc::new(PeerWatch {
            fd: Mutex::new(Some(fd)),
        });
        let guard = PeerGuard(watch.clone());
        (watch, guard)
    }

    /// Returns `true` if the client connection has already closed or reset.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        #[cfg(unix)]
        {
            let guard = self.fd.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(fd) = *guard else {
                return true;
            };
            let mut byte = 0u8;
            // SAFETY: holding `guard` blocks `PeerGuard::drop`, which runs
            // strictly before the owning `TcpStream` drops and closes `fd`.
            let n = unsafe {
                libc::recv(
                    fd,
                    (&raw mut byte).cast::<libc::c_void>(),
                    1,
                    libc::MSG_PEEK | libc::MSG_DONTWAIT,
                )
            };
            if n == 0 {
                return true;
            }
            if n < 0 {
                let err = std::io::Error::last_os_error().raw_os_error();
                #[allow(unreachable_patterns)] // EWOULDBLOCK == EAGAIN on Linux
                return !matches!(err, Some(libc::EAGAIN | libc::EWOULDBLOCK | libc::EINTR));
            }
            false
        }
        #[cfg(not(unix))]
        {
            self.closed.load(Ordering::Acquire)
        }
    }
}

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
    /// Optional TCP peer watch for skipping jobs whose client disconnected
    /// while waiting in the queue.
    pub peer: Option<Arc<PeerWatch>>,
    /// The request is for a static file (or for nothing): with a router,
    /// only the router runs, and when it declines (`return false`) the
    /// request ends with nothing written and `declined` set, so the network
    /// side serves the file.
    pub is_static: bool,
    /// Set when the router declined a static request (see `is_static`).
    pub declined: Arc<AtomicBool>,
    /// Global request-body byte budget permit, held until the PHP thread
    /// consumes and finishes the job.
    pub body_permit: Option<BodyPermit>,
}

impl Job {
    /// Whether the client already aborted or disconnected before execution.
    fn client_gone(&self) -> bool {
        self.out.is_closed() || self.peer.as_ref().is_some_and(|p| p.is_closed())
    }
}

/// Initial capacity of a request's output buffer: kept at 8 KiB so small
/// responses do not over-allocate memory, while larger responses grow lazily
/// up to [`OUTPUT_RECORD`] before handing off a chunk to the network thread.
const OUTPUT_INITIAL_CAP: usize = 8 << 10;

/// Output collected before it goes to the network thread: 128 KiB lets
/// medium-to-large responses (e.g. JSON payloads) travel in a single chunk
/// instead of many 8 KiB handoffs, while [`OUTPUT_INITIAL_CAP`] keeps small
/// responses lean. No record is larger: a larger write is split, so the
/// records the response channel holds bound the memory a response a
/// client reads slowly takes (16 records, 2 MiB), however much one `echo`
/// writes.
const OUTPUT_RECORD: usize = 128 << 10;

/// Maximum time a PHP thread waits on a full response channel before treating
/// a stalled remote reader as gone. Must stay well below `max_execution_time`
/// (default 30s) so a stalled client can never trigger ZTS `hard_timeout`
/// (`libc::_exit(124)`) or permanently wedge the PHP worker pool.
const WRITE_STALL_TIMEOUT: Duration = Duration::from_secs(10);

/// The request's output channel as the SAPI layer writes to it. The PHP
/// thread closes it when the request is done ([`Channel::close`]): the
/// response must end then, not once the last holder of the request's
/// context lets go of it (the `php://input` hook keeps one until the next
/// request), as `php -S` shuts its socket's write side.
#[derive(Debug)]
struct Channel {
    tx: RefCell<Option<mpsc::Sender<Bytes>>>,
    peer: Option<Arc<PeerWatch>>,
    gone: Cell<bool>,
    /// Output not sent yet: up to [`OUTPUT_RECORD`] bytes, until a
    /// `flush()` or the end of the request.
    pending: RefCell<Vec<u8>>,
    /// Some output went to the network side: the response has begun.
    sent: Cell<bool>,
    /// Maximum wait when the bounded output channel is full.
    write_timeout: Duration,
}

/// What a client gets when its PHP thread panicked before any output.
const PANIC_RESPONSE: &[u8] = b"Status: 500 Internal Server Error\r\n\
Content-Type: text/plain; charset=UTF-8\r\n\r\nInternal Server Error\n";

impl Channel {
    #[cfg(test)]
    fn new(tx: mpsc::Sender<Bytes>) -> Self {
        Self::with_peer(tx, None, WRITE_STALL_TIMEOUT)
    }

    fn with_peer(
        tx: mpsc::Sender<Bytes>,
        peer: Option<Arc<PeerWatch>>,
        write_timeout: Duration,
    ) -> Self {
        Channel {
            tx: RefCell::new(Some(tx)),
            peer,
            gone: Cell::new(false),
            pending: RefCell::new(Vec::with_capacity(OUTPUT_INITIAL_CAP)),
            sent: Cell::new(false),
            write_timeout,
        }
    }

    #[cfg(test)]
    fn with_timeout(tx: mpsc::Sender<Bytes>, write_timeout: Duration) -> Self {
        Self::with_peer(tx, None, write_timeout)
    }

    /// Sends what is pending. Waits up to `self.write_timeout` while the
    /// client is behind (and aborts immediately if the PHP execution timer
    /// fired or the network side dropped the response).
    fn send_pending(&self) -> bool {
        self.send_pending_with(Vec::with_capacity(OUTPUT_INITIAL_CAP))
    }

    /// [`Channel::send_pending`], leaving `next` as the buffer the output
    /// that follows goes into: the end of the response has none to fill,
    /// and passes an empty `Vec` that allocates nothing.
    fn send_pending_with(&self, next: Vec<u8>) -> bool {
        let mut pending = self.pending.borrow_mut();
        if pending.is_empty() {
            return !self.gone.get();
        }
        let tx = self.tx.borrow();
        let Some(tx) = tx.as_ref().filter(|_| !self.gone.get()) else {
            pending.clear();
            return false;
        };
        let mut chunk = Bytes::from(std::mem::replace(&mut *pending, next));
        match tx.try_send(chunk) {
            Ok(()) => {
                self.sent.set(true);
                return true;
            }
            Err(TrySendError::Closed(_)) => {
                self.gone.set(true);
                return false;
            }
            Err(TrySendError::Full(c)) => chunk = c,
        }
        // Bounded wait under backpressure: poll with short backoff and honour
        // PHP's timeout flag so a slow remote reader can never wedge a PHP
        // thread or trigger ZTS `hard_timeout` `libc::_exit(124)`.
        let deadline = Instant::now() + self.write_timeout;
        let mut pause = Duration::from_millis(1);
        loop {
            if php_vm::interrupt::timeout_pending() {
                self.gone.set(true);
                return false;
            }
            let now = Instant::now();
            if now >= deadline {
                self.gone.set(true);
                return false;
            }
            std::thread::sleep(pause.min(deadline - now));
            pause = (pause * 2).min(Duration::from_millis(10));
            match tx.try_send(chunk) {
                Ok(()) => {
                    self.sent.set(true);
                    return true;
                }
                Err(TrySendError::Closed(_)) => {
                    self.gone.set(true);
                    return false;
                }
                Err(TrySendError::Full(c)) => chunk = c,
            }
        }
    }

    /// Nothing was written: no output pending or sent.
    fn untouched(&self) -> bool {
        !self.sent.get() && self.pending.borrow().is_empty()
    }

    /// Ends the response, after what is pending.
    fn close(&self) {
        self.send_pending_with(Vec::new());
        drop(self.tx.borrow_mut().take());
    }

    /// Ends the response of a request whose PHP thread panicked: a 500 in
    /// place of what was pending if no output reached the client yet, else
    /// the response stops where it is.
    fn fail(&self) {
        if !self.sent.get() {
            let mut pending = self.pending.borrow_mut();
            pending.clear();
            pending.extend_from_slice(PANIC_RESPONSE);
        }
        self.close();
    }
}

impl FastCgiStreams for Channel {
    fn stdout(&self, data: &[u8]) -> bool {
        if self.gone.get() || self.tx.borrow().is_none() {
            return false;
        }
        let mut data = data;
        loop {
            {
                let mut pending = self.pending.borrow_mut();
                let take = OUTPUT_RECORD.saturating_sub(pending.len()).min(data.len());
                pending.extend_from_slice(&data[..take]);
                data = &data[take..];
                if pending.len() < OUTPUT_RECORD {
                    return true;
                }
            }
            // A full record goes; the next buffer is sized for what is left.
            let next = data.len().clamp(OUTPUT_INITIAL_CAP, OUTPUT_RECORD);
            if !self.send_pending_with(Vec::with_capacity(next)) {
                return false;
            }
            if data.is_empty() {
                return true;
            }
        }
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
            || self.peer.as_ref().is_some_and(|p| p.is_closed())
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
#[derive(Clone)]
pub struct Pool {
    jobs: mpsc::Sender<Job>,
    threads: usize,
    /// The PHP settings the threads run with.
    server: ServerConfig,
}

impl std::fmt::Debug for Pool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pool")
            .field("threads", &self.threads)
            .finish_non_exhaustive()
    }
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
    /// The scripts' sources, shared by the threads.
    scripts: Arc<ScriptCache>,
}

/// A thread's report that its module startup is over: `Err` when it could
/// not start.
type Ready = std::sync::mpsc::Sender<Result<(), String>>;

/// Consecutive panics of a PHP thread, none with a request served in
/// between, after which it is not replaced again.
const MAX_PANIC_STREAK: u32 = 5;

/// Pause before a PHP thread that panicked is replaced.
const RESPAWN_DELAY: Duration = Duration::from_millis(250);

impl Pool {
    /// Starts `threads` PHP threads with a queue of `queue` requests, and
    /// waits for their module startup (and `opcache.preload`).
    ///
    /// The first thread starts alone: its module startup creates what the
    /// threads share (opcache's segment), as php-src ZTS does in `MINIT`
    /// before the first thread runs. The others start together after it.
    ///
    /// # Errors
    /// A message when a thread could not start.
    pub fn start(
        threads: usize,
        queue: usize,
        document_root: &std::path::Path,
        ini: &[(String, String)],
        extensions: ExtensionFactory,
        worker: Option<WorkerConfig>,
        router: Option<&std::path::Path>,
    ) -> Result<Pool, String> {
        let threads = threads.max(1);
        // Not the CLI: no STDIN/STDOUT/STDERR constants, php://fd refused.
        php_cli_server::sapi_is_not_cli();
        let (tx, rx) = mpsc::channel::<Job>(queue);
        let mut all_ini: Vec<(String, String)> = SAPI_INI
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        all_ini.extend(ini.iter().cloned());
        let router = router.map(|r| r.to_string_lossy().as_bytes().to_vec());
        let server = ServerConfig {
            document_root: document_root.to_string_lossy().as_bytes().to_vec(),
            host: String::new(),
            port: 0,
            router,
            ini: all_ini,
            extensions,
        };
        let cfg = ThreadCfg {
            jobs: Arc::new(Mutex::new(rx)),
            server: server.clone(),
            worker,
            scripts: Arc::new(ScriptCache::default()),
        };
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let wait = |n: usize| -> Result<(), String> {
            for _ in 0..n {
                ready_rx
                    .recv()
                    .map_err(|_| "a PHP thread ended before it was ready".to_string())??;
            }
            Ok(())
        };
        spawn_thread(&cfg, 0, Some(ready_tx.clone()), 0)?;
        wait(1)?;
        for i in 1..threads {
            spawn_thread(&cfg, i, Some(ready_tx.clone()), 0)?;
        }
        drop(ready_tx);
        wait(threads - 1)?;
        Ok(Pool {
            jobs: tx,
            threads,
            server,
        })
    }

    /// The PHP settings the threads run with (module startup's INI, the
    /// extensions, the document root).
    pub fn server_config(&self) -> &ServerConfig {
        &self.server
    }

    /// The PHP threads running.
    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Whether the PHP queue currently has free slots (used before buffering
    /// large request bodies to fail fast with 503 when saturated).
    pub fn has_capacity(&self) -> bool {
        self.jobs.capacity() > 0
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

/// Starts PHP thread `index`. `streak` is the number of panics in a row of
/// the threads it replaces.
fn spawn_thread(
    cfg: &ThreadCfg,
    index: usize,
    ready: Option<Ready>,
    streak: u32,
) -> Result<(), String> {
    let cfg = cfg.clone();
    std::thread::Builder::new()
        .name(format!("php-{index}"))
        .stack_size(256 << 20)
        .spawn(move || thread_main(&cfg, index, ready, streak))
        .map(drop)
        .map_err(|e| format!("php-{index}: {e}"))
}

/// The body of a PHP thread: [`serve`], and a replacement thread when it
/// panics. The request being run has been answered 500 by then
/// ([`AnswerPanic`]); the thread's VM and allocator went with it, and the
/// replacement starts from clean thread-local state, as a new thread of
/// php-src ZTS does.
fn thread_main(cfg: &ThreadCfg, index: usize, mut ready: Option<Ready>, streak: u32) {
    php_cli_server::sapi::thread_start();
    let served = Rc::new(Cell::new(false));
    if catch_unwind(AssertUnwindSafe(|| serve(cfg, &mut ready, &served))).is_ok() {
        return;
    }
    if let Some(ready) = ready.take() {
        let _ = ready.send(Err(format!("php-{index} panicked during startup")));
        return;
    }
    let streak = if served.get() { 1 } else { streak + 1 };
    if streak >= MAX_PANIC_STREAK {
        eprintln!("php-server: php-{index} panicked {streak} times in a row; not replaced");
        return;
    }
    eprintln!("php-server: php-{index} panicked; its request got a 500, starting a new thread");
    std::thread::sleep(RESPAWN_DELAY);
    if let Err(e) = spawn_thread(cfg, index, None, streak) {
        eprintln!("php-server: {e}; not replaced");
    }
}

/// Reports the end of module startup to the pool, once.
fn tell(ready: &mut Option<Ready>, r: Result<(), String>) {
    if let Some(ready) = ready.take() {
        let _ = ready.send(r);
    }
}

/// A VM registered as the FPM SAPI (`php_sapi_name()` is `fpm-fcgi`, as
/// for a script behind nginx and php-fpm), with the server's own functions
/// ([`WorkerModule`]), writing to the request its slot holds.
pub(crate) fn new_vm(cfg: &ServerConfig) -> PreparedVm {
    let opts = VmOptions {
        ini: cfg.ini.clone(),
    };
    let mut exts = (cfg.extensions)();
    exts.push(Box::new(CliServerModule {
        cgi: true,
        fpm: true,
    }));
    exts.push(Box::new(WorkerModule {
        router: cfg.router.is_some(),
    }));
    if crate::ws::hub::hub().is_some() {
        exts.push(Box::new(crate::ws::php::WsModule));
    }
    let refs: Vec<&dyn Extension> = exts.iter().map(AsRef::as_ref).collect();
    let slot = Rc::new(RefCell::new(None));
    let vm = Box::new(Vm::with_extensions(
        &opts,
        Box::new(ServerOutput(slot.clone())),
        &refs,
    ));
    PreparedVm { vm, slot }
}

/// The request context of `job`, writing to its channel, with whether the
/// request is static and the flag the router's decline sets. `scripts`, when
/// given, supplies the source of the job's script (a worker's handler runs
/// no script of the job's).
fn job_ctx(
    job: Job,
    scripts: Option<&ScriptCache>,
) -> (
    Rc<RequestCtx>,
    Rc<Channel>,
    bool,
    Arc<AtomicBool>,
    Option<BodyPermit>,
) {
    let preread = scripts
        .filter(|_| !job.is_static)
        .zip(job.request.path_translated.as_deref())
        .and_then(|(scripts, path)| scripts.get(std::path::Path::new(OsStr::from_bytes(path))));
    let cgi = CgiInfo {
        php_self: job.php_self,
        fcgi_env: Some(Rc::new(job.vars)),
        preread,
        ..CgiInfo::default()
    };
    let channel = Rc::new(Channel::with_peer(job.out, job.peer, WRITE_STALL_TIMEOUT));
    let streams: Rc<dyn FastCgiStreams> = channel.clone();
    let ctx = Rc::new(RequestCtx::new_cgi(job.request, cgi).with_fastcgi(streams));
    (ctx, channel, job.is_static, job.declined, job.body_permit)
}

/// The next live job from the shared queue; `None` once the server shuts the
/// queue. Jobs whose client already disconnected while queued are dropped
/// immediately without executing PHP so live requests do not starve behind
/// abandoned ones.
fn next_job(jobs: &Mutex<mpsc::Receiver<Job>>) -> Option<Job> {
    // A lock poisoned by a thread that panicked still guards a good queue.
    let mut rx = jobs.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        let job = rx.blocking_recv()?;
        if job.client_gone() {
            continue;
        }
        return Some(job);
    }
}

/// Answers a request 500 when its thread unwinds from a panic while
/// running it.
struct AnswerPanic(Rc<Channel>);

impl Drop for AnswerPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.fail();
        }
    }
}

/// What opcache preloading made of `opcache.preload` on this thread.
pub(crate) type Preload = Option<Rc<PersistentDeclarations>>;

/// An INI value as PHP reads a boolean (`zend_ini_parse_bool()`).
fn ini_true(value: &str) -> bool {
    let v = value.trim().to_ascii_lowercase();
    matches!(v.as_str(), "true" | "yes" | "on") || v.parse::<i64>().is_ok_and(|n| n != 0)
}

/// `accel_preload()` for this thread: runs the `opcache.preload` script
/// (when set and opcache is on) as the thread's startup request, on a VM
/// of its own, and returns the declarations it made, for
/// [`install_preload`] in every request's VM. The first thread runs the
/// script and keeps its declarations in opcache's shared segment (the
/// preload image); the threads that start after it decode that image
/// instead of running the script again (`accel_finish_startup`: "Preloading
/// was done in another process"). The declarations themselves stay per
/// thread (`Rc`, not `Send`): each thread builds its own classes from the
/// image, and a thread that finds none (the image did not fit, or was
/// compiled under other settings) runs the script itself. A server that is
/// root needs an `opcache.preload_user`, as every SAPI but the CLI, and has a
/// child that became that user run the script.
pub(crate) fn run_preload(server: &ServerConfig) -> Result<Preload, String> {
    let ini = |name: &str| {
        server
            .ini
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    let Some(path) = ini("opcache.preload").filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    if !ini("opcache.enable").is_none_or(ini_true) {
        return Ok(None);
    }
    if ini("opcache.file_cache_only").is_some_and(ini_true) {
        eprintln!("php-server: preloading doesn't work in \"file_cache_only\" mode");
        return Ok(None);
    }
    let mut cfg = server.clone();
    cfg.ini.push(("open_basedir".to_string(), String::new()));
    let PreparedVm { vm, slot } = new_vm(&cfg);
    let run = |mut vm: Vm| {
        let script = std::fs::canonicalize(path);
        let (script, source) = script
            .and_then(|script| Ok((script.clone(), std::fs::read(script)?)))
            .map_err(|e| {
                eprintln!("php-server: opcache.preload {path}: {e}");
                1
            })?;
        let script = script.to_string_lossy().into_owned();
        // The script's output goes to the log, as a worker script's does.
        *slot.borrow_mut() = Some(log_ctx(&script, &script, &cfg, None));
        vm.request_startup();
        let result = vm.run_preload(&source, &php_runtime::ZStr::from(script.as_str()));
        // A preload script that fails, or exits, fails the startup
        // (`accel_preload()`).
        vm.finish_preload(result)
    };
    let failed = |status| format!("opcache.preload {path} failed (status {status})");
    let declarations = match preload::subprocess(*vm, &run).map_err(failed)? {
        preload::Preload::Off => return Ok(None),
        preload::Preload::Done(declarations) => *declarations,
        preload::Preload::Here(mut vm) => {
            // Taken in the state a thread's VM starts in, as the loader's is.
            let fingerprint = vm.compile_fingerprint();
            let declarations = run(*vm).map_err(failed)?;
            // Best effort: the threads that start later decode it instead.
            php_vm::publish_shared_preload(fingerprint, &declarations);
            declarations
        }
    };
    Ok(Some(Rc::new(declarations)))
}

/// Installs the preloaded declarations in a VM that has none, before its
/// request (what `php`'s `preload::install` does for its VM).
pub(crate) fn install_preload(vm: &mut Vm, preload: &Preload) {
    if let Some(declarations) = preload {
        if let Err(e) = vm.install_persistent_declarations(declarations) {
            eprintln!("php-server: installing the preloaded code failed: {e:?}");
        }
    }
}

/// A PHP thread's life: an allocator of its own (its `memory_limit` and
/// `memory_get_usage()` count its requests alone, as php-src ZTS's heap
/// per thread), module startup and preloading, then requests until the
/// queue closes. `served` is set once a request completed.
fn serve(cfg: &ThreadCfg, ready: &mut Option<Ready>, served: &Rc<Cell<bool>>) {
    let attached = php_memlimit::attach_thread();
    if attached.is_none() {
        eprintln!(
            "php-server: {}: no allocator of its own (at most {} PHP threads); memory_limit counts the shared one",
            std::thread::current().name().unwrap_or("php"),
            php_memlimit::MAX_THREADS
        );
    }
    let preload = match run_preload(&cfg.server) {
        Ok(preload) => preload,
        Err(e) => {
            eprintln!("php-server: {e}");
            tell(ready, Err(e));
            return;
        }
    };
    let mut prepared = new_vm(&cfg.server);
    install_preload(&mut prepared.vm, &preload);
    tell(ready, Ok(()));
    match &cfg.worker {
        None => per_request(cfg, prepared, &preload, served),
        Some(worker) => worker_loop(cfg, worker, prepared, &preload, served),
    }
    drop(preload);
    drop(attached);
}

/// Classic mode: each request runs its script from a clean VM.
fn per_request(
    cfg: &ThreadCfg,
    mut prepared: PreparedVm,
    preload: &Preload,
    served: &Rc<Cell<bool>>,
) {
    let slot = prepared.slot.clone();
    while let Some(job) = next_job(&cfg.jobs) {
        let (ctx, channel, is_static, declined, _body_permit) = job_ctx(job, Some(&cfg.scripts));
        let _answer = AnswerPanic(channel.clone());
        let (outcome, mut vm) = run_request(prepared, &ctx, &cfg.server, is_static);
        // `zend_deactivate()` restores the INI entries (what that reports
        // still reaches the client), then the response ends.
        vm.ini_deactivate();
        // A router that declined a static file wrote nothing: the network
        // side serves the file.
        if outcome == Outcome::ServeStatic && channel.untouched() {
            declined.store(true, Ordering::Release);
        }
        channel.close();
        drop(ctx);
        vm.request_reset();
        php_memlimit::collect_at_request_end();
        install_preload(&mut vm, preload);
        prepared = PreparedVm {
            vm,
            slot: slot.clone(),
        };
        served.set(true);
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
    /// The thread's flag that a request completed ([`thread_main`]).
    served: Rc<Cell<bool>>,
}

/// Worker mode: the worker script runs as one long PHP request and handles
/// the thread's requests with `php_server_handle_request()`. When it ends
/// (its loop is done, `max_requests` was reached, an uncaught exception or
/// a fatal error), its request shuts down and it starts again, on a fresh
/// VM after `max_requests`.
fn worker_loop(
    cfg: &ThreadCfg,
    worker: &WorkerConfig,
    mut prepared: PreparedVm,
    preload: &Preload,
    served: &Rc<Cell<bool>>,
) {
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
            served: served.clone(),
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
            std::thread::sleep(Duration::from_secs(1));
        }
        prepared = if recycle {
            drop(vm);
            php_vm::reset::release_dropped_vm_objects();
            new_vm(&cfg.server)
        } else {
            PreparedVm { vm, slot }
        };
        install_preload(&mut prepared.vm, preload);
    }
}

/// The worker script's own request: `GET /` of the script, with no client.
fn boot_ctx(worker: &WorkerConfig, server: &ServerConfig) -> Rc<RequestCtx> {
    let script = worker.script.to_string_lossy();
    log_ctx(&script, &worker.script_name, server, None)
}

/// A request for `script` (`SCRIPT_NAME` `name`) with no client: its output
/// goes to the log ([`LogStreams`]). The worker script's own request, the
/// preload script's, and a persistent WebSocket thread's; `preread` is the
/// script's source when it is no file.
pub(crate) fn log_ctx(
    script: &str,
    name: &str,
    server: &ServerConfig,
    preread: Option<Arc<[u8]>>,
) -> Rc<RequestCtx> {
    let script = script.as_bytes().to_vec();
    let name = name.as_bytes().to_vec();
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
        fcgi_env: Some(Rc::new(vars)),
        preread,
        ..CgiInfo::default()
    };
    let streams: Rc<dyn FastCgiStreams> = Rc::new(LogStreams::default());
    Rc::new(RequestCtx::new_cgi(request, cgi).with_fastcgi(streams))
}

/// Where a worker script's output outside a request goes: the server's
/// standard error, as `FrankenPHP` logs it, without the CGI head its
/// request sends first.
#[derive(Debug, Default)]
pub(crate) struct LogStreams {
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
struct WorkerModule {
    /// A router script is configured: its `return` statements call the
    /// hook that tells `return false` (`php-cli-server`'s `router`).
    router: bool,
}

impl Extension for WorkerModule {
    fn name(&self) -> &'static str {
        "php_server"
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        m.function_static(
            "php_server_handle_request(callable $handler): bool",
            handle_request,
        );
        if self.router {
            m.function(
                &format!(
                    "{}(mixed $value): mixed",
                    php_cli_server::router::RETURN_HOOK
                ),
                router_return,
            );
        }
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
    // The worker waits for its request without a clock running: the timer
    // of the script's own request, or of the last one, would expire in the
    // idle time.
    vm.set_time_limit(0);
    let Some(job) = next_job(&w.jobs) else {
        w.closed.set(true);
        return Ok(Value::Bool(false));
    };
    let (ctx, channel, _, _, _body_permit) = job_ctx(job, None);
    let _answer = AnswerPanic(channel.clone());
    let started = worker_request_begin(vm, &w.slot, &ctx, &w.server);
    // `max_execution_time` counts each request.
    vm.script_timer();
    let r = vm.call_value(&handler, Vec::new());
    if matches!(r, Err(Throw::Exception(_))) && !ctx.headers_sent() {
        let _ = ctx.header_op(HeaderOp::SetStatus(500));
    }
    worker_request_end(vm, &w.slot, &ctx, &w.boot, &started);
    vm.set_time_limit(0);
    channel.close();
    drop(ctx);
    w.handled.set(w.handled.get() + 1);
    w.served.set(true);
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
        assert!(ch.stdout(&vec![b'x'; OUTPUT_RECORD]));
        assert_eq!(rx.try_recv().unwrap().len(), OUTPUT_RECORD);
        assert!(ch.stdout(b"</p>"));
        ch.close();
        assert_eq!(&rx.try_recv().unwrap()[..], b"</p>");
        assert!(rx.try_recv().is_err());
        assert!(!ch.stdout(b"late"), "nothing after the end");
    }

    #[test]
    fn the_end_of_a_response_leaves_no_output_buffer_behind() {
        let (tx, mut rx) = mpsc::channel::<Bytes>(16);
        let ch = Channel::new(tx);
        assert!(ch.stdout(b"<p>"));
        assert!(ch.flush());
        assert!(
            ch.pending.borrow().capacity() >= OUTPUT_INITIAL_CAP,
            "a flush keeps a buffer for the output that follows"
        );
        assert!(
            ch.pending.borrow().capacity() < OUTPUT_RECORD,
            "small responses do not eagerly pre-allocate the full 128 KiB record"
        );
        assert!(ch.stdout(b"</p>"));
        ch.close();
        assert_eq!(&rx.try_recv().unwrap()[..], b"<p>");
        assert_eq!(&rx.try_recv().unwrap()[..], b"</p>");
        assert_eq!(ch.pending.borrow().capacity(), 0);
    }

    #[test]
    fn a_large_write_goes_in_records() {
        let (tx, mut rx) = mpsc::channel::<Bytes>(16);
        let ch = Channel::new(tx);
        assert!(ch.stdout(&vec![b'x'; (1 << 20) + 5]));
        for _ in 0..8 {
            assert_eq!(rx.try_recv().unwrap().len(), OUTPUT_RECORD);
        }
        assert!(rx.try_recv().is_err(), "the last 5 bytes wait");
        ch.close();
        assert_eq!(rx.try_recv().unwrap().len(), 5);
    }

    #[test]
    fn a_large_write_to_a_slow_client_is_not_held_in_memory() {
        // Room for two records, and a client that reads none of them.
        let (tx, mut rx) = mpsc::channel::<Bytes>(2);
        let ch = Channel::with_timeout(tx, Duration::from_millis(20));
        assert!(!ch.stdout(&vec![b'x'; 64 << 20]), "the client is gone");
        assert_eq!(rx.try_recv().unwrap().len(), OUTPUT_RECORD);
        assert_eq!(rx.try_recv().unwrap().len(), OUTPUT_RECORD);
        assert!(rx.try_recv().is_err());
        assert!(ch.pending.borrow().capacity() <= OUTPUT_RECORD);
    }

    #[test]
    fn medium_response_goes_in_a_single_chunk() {
        let (tx, mut rx) = mpsc::channel::<Bytes>(16);
        let ch = Channel::new(tx);
        let payload = vec![b'j'; 68 << 10];
        assert!(ch.stdout(&payload));
        assert!(
            rx.try_recv().is_err(),
            "68 KiB stays buffered under 128 KiB OUTPUT_RECORD until close"
        );
        ch.close();
        assert_eq!(rx.try_recv().unwrap().len(), 68 << 10);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_panicked_request_gets_a_500_unless_its_output_began() {
        let (tx, mut rx) = mpsc::channel::<Bytes>(16);
        let ch = Channel::new(tx);
        assert!(ch.stdout(b"Status: 200\r\n\r\npartial"));
        ch.fail();
        let got = rx.try_recv().unwrap();
        assert!(got.starts_with(b"Status: 500 Internal Server Error\r\n"));
        assert!(
            !got.starts_with(b"Status: 200"),
            "pending output is dropped"
        );
        assert!(rx.try_recv().is_err());

        let (tx, mut rx) = mpsc::channel::<Bytes>(16);
        let ch = Channel::new(tx);
        assert!(ch.stdout(&vec![b'x'; OUTPUT_RECORD]));
        ch.fail();
        assert_eq!(rx.try_recv().unwrap().len(), OUTPUT_RECORD);
        assert!(rx.try_recv().is_err(), "a begun response just stops");
    }

    #[test]
    fn a_panic_while_a_request_runs_answers_it() {
        let (tx, mut rx) = mpsc::channel::<Bytes>(16);
        let ch = Rc::new(Channel::new(tx));
        let r = catch_unwind(AssertUnwindSafe(|| {
            let _answer = AnswerPanic(ch.clone());
            panic!("a bug");
        }));
        assert!(r.is_err());
        assert!(rx
            .try_recv()
            .unwrap()
            .starts_with(b"Status: 500 Internal Server Error"));
    }

    #[test]
    fn errors_are_logged_not_shown_to_clients() {
        assert!(SAPI_INI.contains(&("display_errors", "0")));
        assert!(SAPI_INI.contains(&("log_errors", "1")));
    }

    #[test]
    fn ini_booleans_are_read_as_php_reads_them() {
        assert!(ini_true("1") && ini_true("On") && ini_true("yes") && ini_true("true"));
        assert!(!ini_true("0") && !ini_true("") && !ini_true("off") && !ini_true("no"));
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

    #[test]
    fn a_stalled_reader_times_out_instead_of_blocking_php_thread() {
        // CHANSTARVE-001: when the bounded output channel is full and the
        // receiver never drains, send_pending_with gives up after
        // write_timeout instead of blocking indefinitely.
        let (tx, _rx) = mpsc::channel::<Bytes>(1);
        let ch = Channel::with_timeout(tx, Duration::from_millis(25));
        assert!(ch.stdout(b"first"));
        assert!(ch.flush());
        let start = Instant::now();
        assert!(ch.stdout(b"second"));
        assert!(!ch.flush(), "stalled reader must abort send");
        assert!(ch.peer_gone());
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "must return promptly instead of hanging"
        );
    }

    #[test]
    fn next_job_skips_closed_clients_and_delivers_live_ones() {
        use std::net::{TcpListener, TcpStream};
        use std::os::fd::AsRawFd;

        let make_job = |uri: &[u8], peer: Option<Arc<PeerWatch>>| {
            let (out, rx) = mpsc::channel::<Bytes>(4);
            let job = Job {
                request: Request {
                    method: Method::Get,
                    request_uri: Some(uri.to_vec()),
                    ..Request::default()
                },
                vars: Vec::new(),
                php_self: Vec::new(),
                out,
                peer,
                is_static: false,
                declined: Arc::new(AtomicBool::new(false)),
                body_permit: None,
            };
            (job, rx)
        };

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        // Client 1 connects and immediately closes (zombie TCP peer).
        let c1 = TcpStream::connect(addr).unwrap();
        let (s1, _) = listener.accept().unwrap();
        let (pw1, _pg1) = PeerWatch::new(s1.as_raw_fd());
        drop(c1);
        // Wait briefly for the loopback FIN to land.
        let deadline = Instant::now() + Duration::from_secs(1);
        while !pw1.is_closed() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(pw1.is_closed());

        // Client 2 stays open (live TCP peer).
        let _c2 = TcpStream::connect(addr).unwrap();
        let (s2, _) = listener.accept().unwrap();
        let (pw2, pg2) = PeerWatch::new(s2.as_raw_fd());
        assert!(!pw2.is_closed());

        let (tx, rx) = mpsc::channel::<Job>(8);
        let (dead_out_job, dead_out_rx) = make_job(b"/dead-out", None);
        drop(dead_out_rx);
        let (dead_tcp_job, _dead_tcp_rx) = make_job(b"/dead-tcp", Some(pw1));
        let (live_job, _live_rx) = make_job(b"/live", Some(pw2.clone()));

        tx.try_send(dead_out_job).unwrap();
        tx.try_send(dead_tcp_job).unwrap();
        tx.try_send(live_job).unwrap();
        drop(tx);

        let jobs = Mutex::new(rx);
        let got = next_job(&jobs).expect("live job should be returned");
        assert_eq!(got.request.request_uri.as_deref(), Some(&b"/live"[..]));
        assert!(next_job(&jobs).is_none());

        // Dropping PeerGuard before the socket closes marks PeerWatch closed.
        drop(pg2);
        assert!(pw2.is_closed());
        drop(s2);
    }
}
