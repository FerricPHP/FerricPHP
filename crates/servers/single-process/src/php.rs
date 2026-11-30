// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The PHP threads: each owns a VM, made once (module startup), takes
//! requests from the shared bounded queue, runs each through the CGI
//! SAPI's request path of `php-cli-server` (as our php-fpm runs one),
//! sends the output to the network side as it is written, and resets the
//! VM for the next request (`Vm::request_reset`, as `mod_php` and `php -S`
//! do).

use bytes::Bytes;
use php_cli_server::request::Request;
use php_cli_server::sapi::{
    run_request, CgiInfo, CliServerModule, ExtensionFactory, FastCgiStreams, PreparedVm,
    RequestCtx, ServerConfig, ServerOutput,
};
use php_vm::ext::Extension;
use php_vm::{Vm, VmOptions};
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

    fn peer_gone(&self) -> bool {
        self.gone.get()
            || self
                .tx
                .borrow()
                .as_ref()
                .is_none_or(mpsc::Sender::is_closed)
    }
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

impl Pool {
    /// Starts `threads` PHP threads (one, until the engine runs a VM per
    /// thread) with a queue of `queue` requests, and waits for their
    /// module startup. `None` when a thread could not start.
    pub fn start(
        threads: usize,
        queue: usize,
        document_root: &std::path::Path,
        ini: &[(String, String)],
        extensions: ExtensionFactory,
    ) -> Option<Pool> {
        let (tx, rx) = mpsc::channel::<Job>(queue);
        let rx = Arc::new(Mutex::new(rx));
        let mut all_ini: Vec<(String, String)> = SAPI_INI
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        all_ini.extend(ini.iter().cloned());
        let cfg = ServerConfig {
            document_root: document_root.to_string_lossy().as_bytes().to_vec(),
            host: String::new(),
            port: 0,
            router: None,
            ini: all_ini,
            extensions,
        };
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
        for i in 0..threads {
            let (rx, cfg, ready) = (rx.clone(), cfg.clone(), ready_tx.clone());
            std::thread::Builder::new()
                .name(format!("php-{i}"))
                .stack_size(256 << 20)
                .spawn(move || serve(&rx, &cfg, &ready))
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
/// for a script behind nginx and php-fpm), writing to the request its
/// slot holds.
fn new_vm(cfg: &ServerConfig) -> PreparedVm {
    let opts = VmOptions {
        ini: cfg.ini.clone(),
    };
    let mut exts = (cfg.extensions)();
    exts.push(Box::new(CliServerModule {
        cgi: true,
        fpm: true,
    }));
    let refs: Vec<&dyn Extension> = exts.iter().map(AsRef::as_ref).collect();
    let slot = Rc::new(RefCell::new(None));
    let vm = Vm::with_extensions(&opts, Box::new(ServerOutput(slot.clone())), &refs);
    PreparedVm { vm, slot }
}

/// A PHP thread's life: module startup, then one request after another
/// until the queue closes.
fn serve(
    jobs: &Mutex<mpsc::Receiver<Job>>,
    cfg: &ServerConfig,
    ready: &std::sync::mpsc::Sender<()>,
) {
    let mut prepared = new_vm(cfg);
    let slot = prepared.slot.clone();
    let _ = ready.send(());
    loop {
        // One thread waits on the queue at a time; the others wait for the
        // lock, and the next request goes to whichever gets it.
        let job = match jobs.lock() {
            Ok(mut rx) => rx.blocking_recv(),
            Err(_) => None,
        };
        let Some(job) = job else {
            return;
        };
        let cgi = CgiInfo {
            php_self: job.php_self,
            fcgi_env: Some(job.vars),
            ..CgiInfo::default()
        };
        let channel = Rc::new(Channel::new(job.out));
        let streams: Rc<dyn FastCgiStreams> = channel.clone();
        let ctx = Rc::new(RequestCtx::new_cgi(job.request, cgi).with_fastcgi(streams));
        let (_, mut vm) = run_request(prepared, &ctx, cfg, false);
        // `zend_deactivate()` restores the INI entries (what that reports
        // still reaches the client), then the response ends.
        vm.ini_deactivate();
        channel.close();
        drop(ctx);
        vm.request_reset();
        prepared = PreparedVm {
            vm,
            slot: slot.clone(),
        };
    }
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
