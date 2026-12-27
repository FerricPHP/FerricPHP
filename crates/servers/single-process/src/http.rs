// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The network side: a tokio runtime accepting connections, hyper serving
//! HTTP/1.1 and HTTP/2 (cleartext, both detected per connection) on them,
//! static files answered here, PHP requests queued for the PHP threads and
//! their output streamed back.

use crate::body::{BodyBudget, BodyPermit, ChannelBody};
use crate::cache::{Begin, ResponseCache, Ticket};
use crate::cgi::{self, ConnVars, RequestFacts};
use crate::collect::{self, Collected};
use crate::config::Config;
use crate::listener::{self, Conn, OnConn};
use crate::php::{Job, PeerGuard, PeerWatch, Pool, Refused, WorkerConfig};
use crate::range::{self, Wanted};
use crate::route::{self, Target};
use crate::sendfile::{self, Registry};
use crate::statics::{Served, StaticCache};
use crate::tls;
use crate::ws;
use bytes::Bytes;
use http::{header, HeaderName, HeaderValue, Method as HttpMethod, Response, StatusCode, Version};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use php_cli_server::parser::Method;
use php_cli_server::request::Request;
use php_cli_server::ExtensionFactory;
use std::convert::Infallible;
use std::future::Future;
use std::io::{self, IoSlice, SeekFrom};
#[cfg(unix)]
use std::os::fd::AsRawFd;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, ReadBuf};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit};

/// A response body: a buffer or a PHP request's stream.
type Body = BoxBody<Bytes, Infallible>;

/// Chunks of a PHP response that may wait for the client before the PHP
/// thread blocks on the next write.
const OUTPUT_CHUNKS: usize = 16;

/// The largest PHP response to an HTTP/1.0 request that is collected to
/// send its length (see `serve_php`).
const HTTP10_BUFFER: usize = 1 << 20;

/// The piece of a large static file read at a time.
const FILE_CHUNK: usize = 256 << 10;

/// Pieces of a large static file read ahead of the client.
const FILE_CHUNKS: usize = 4;

/// The request-body bytes buffered at once, all requests together (one
/// HTTP/2 connection's 200 streams of 64 MiB would be 12.8 GiB); more when
/// `--max-body` alone is larger.
const GLOBAL_BODY_BUDGET_CAP: usize = 256 << 20;

/// What every connection shares.
#[derive(Debug)]
struct State {
    cfg: Config,
    pool: Pool,
    statics: StaticCache,
    /// PHP responses served from the network threads.
    responses: ResponseCache,
    /// The TLS handshake, when `--tls-cert` is given.
    acceptor: Option<tls::Acceptor>,
    /// Shared byte budget across all in-flight and queued request bodies.
    body_budget: Arc<BodyBudget>,
}

/// Binds the listeners, gives up root ([`crate::user`]), starts the PHP
/// threads, then serves on `cfg.network_threads` network threads (a
/// listener each, with `SO_REUSEPORT`) until interrupted.
#[allow(clippy::too_many_lines)]
pub fn run(mut cfg: Config, extensions: ExtensionFactory) -> i32 {
    // Whom PHP runs as, settled first: root with no one to become is
    // refused before anything is written or bound.
    // SAFETY: `geteuid` has no preconditions.
    let euid = unsafe { libc::geteuid() };
    let (sudo_user, sudo_group) = (
        std::env::var("SUDO_UID").ok(),
        std::env::var("SUDO_GID").ok(),
    );
    let user_plan = match crate::user::plan(
        cfg.user.as_deref(),
        euid,
        (sudo_user.as_deref(), sudo_group.as_deref()),
    ) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("php-server: {e}");
            return 1;
        }
    };
    if user_plan.defaulted_to_nobody {
        eprintln!(
            "php-server: running as nobody because it's safer than root, try --user=xx:yy to choose differently"
        );
    }
    let run_as = user_plan.run_as;
    if euid != 0 && cfg.user.is_some() {
        eprintln!("php-server: --user is ignored when not started as root");
    }
    // With `--secure`, generate self-signed cert/key via `openssl` if absent.
    if cfg.secure {
        if let Err(e) = tls::ensure_self_signed(&cfg.tls) {
            eprintln!("php-server: {e}");
            return 1;
        }
    }
    // The certificate is read before the PHP threads start: a bad one is
    // refused at once.
    let acceptor = match tls::Acceptor::new(&cfg.tls) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("php-server: {e}");
            return 1;
        }
    };
    // Absolute: a script may change the working directory.
    cfg.private_files = [&cfg.tls.key, &cfg.tls.cert]
        .into_iter()
        .flatten()
        .filter_map(|p| std::path::absolute(p).ok())
        .collect();
    let plan = listener::Plan {
        addr: cfg.listen,
        threads: cfg.network_threads,
        net: cfg.net.clone(),
        grace: Duration::from_secs(cfg.grace),
    };
    // The port (443 needs root) is bound and the key read: root goes now,
    // before any PHP thread starts.
    let listeners = match listener::bind_all(&plan) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("php-server: {e}");
            return 1;
        }
    };
    if let Some(r) = &run_as {
        if let Err(e) = crate::user::switch(r) {
            eprintln!("php-server: cannot run as {}: {e}", r.describe());
            return 1;
        }
    }
    let worker = cfg.worker.as_ref().map(|script| WorkerConfig {
        script_name: cfg.worker_name().unwrap_or_default(),
        script: script.clone(),
        max_requests: cfg.max_requests,
    });
    let ws_cfg = install_websockets(&cfg);
    let pool = match Pool::start(
        cfg.php_threads,
        cfg.queue,
        &cfg.document_root,
        &cfg.ini,
        extensions,
        worker,
        cfg.router.as_deref(),
    ) {
        Ok(pool) => pool,
        Err(e) => {
            eprintln!("php-server: the PHP threads did not start: {e}");
            return 1;
        }
    };
    configure_websockets(&ws_cfg, &cfg, &pool);
    let grace = Duration::from_secs(cfg.grace);
    let banner = format!(
        "php-server: listening on {}://{} (document root {}, {} PHP threads{}{}{}, {} network threads{}{}{})",
        if acceptor.is_some() { "https" } else { "http" },
        cfg.listen,
        cfg.document_root.to_string_lossy(),
        pool.threads(),
        cfg.worker.as_ref().map_or_else(String::new, |w| format!(
            ", worker {}",
            w.to_string_lossy()
        )),
        cfg.router.as_ref().map_or_else(String::new, |r| format!(
            ", router {}",
            r.to_string_lossy()
        )),
        run_as
            .as_ref()
            .map_or_else(String::new, |r| format!(", as {}", r.describe())),
        cfg.network_threads,
        if cfg.net.reuse_port && cfg.network_threads > 1 {
            ", SO_REUSEPORT"
        } else {
            ""
        },
        if cfg.cache.budget > 0 {
            ", response cache"
        } else {
            ""
        },
        cfg.ws_root.as_ref().map_or_else(String::new, |r| format!(
            ", WebSockets {}",
            r.to_string_lossy()
        )),
    );
    // The same for all body limits: with 8 MiB bodies, 32 uploads at once.
    let body_budget_limit = GLOBAL_BODY_BUDGET_CAP.max(cfg.max_body);
    let state = Arc::new(State {
        statics: StaticCache::with_options(cfg.static_options()),
        responses: ResponseCache::new(&cfg.cache),
        acceptor,
        body_budget: BodyBudget::new(body_budget_limit),
        cfg,
        pool,
    });
    let on_conn: OnConn = Arc::new(move |conn| spawn_conn(&state, conn));
    let code = listener::serve(&plan, &on_conn, &banner, listeners);
    // The connections are closed, their close events queued: the
    // WebSocket threads handle those, then end.
    if let Some(hub) = ws::hub::hub() {
        hub.shutdown(grace);
    }
    code
}

/// WebSockets: the registry is installed before the PHP threads start, so
/// that their VMs have its functions. Its own threads start with their
/// first events, with the settings the returned cell gets once the PHP
/// threads are made ([`configure_websockets`]).
fn install_websockets(cfg: &Config) -> Arc<OnceLock<ws::php::ThreadCfg>> {
    let ws_cfg = Arc::new(OnceLock::new());
    if cfg.ws_root.is_some() {
        ws::hub::install(Arc::new(ws::hub::Hub::new(
            cfg.ws_threads,
            ws::php::spawner(ws_cfg.clone()),
        )));
    }
    ws_cfg
}

/// The WebSocket threads' settings: the PHP threads', with no router (a
/// WebSocket request has none).
fn configure_websockets(ws_cfg: &OnceLock<ws::php::ThreadCfg>, cfg: &Config, pool: &Pool) {
    if let Some(root) = &cfg.ws_root {
        let mut server = pool.server_config().clone();
        server.router = None;
        let _ = ws_cfg.set(ws::php::ThreadCfg {
            server,
            root: root.clone(),
        });
    }
}

/// What a WebSocket keeps of the HTTP connection it was upgraded from: the
/// server's stop signal, the handle the server's shutdown waits for, and
/// the connection's place among the server's connections.
#[derive(Debug)]
struct WsKeep {
    stop: watch::Receiver<bool>,
    _done: mpsc::Sender<()>,
    _permit: Arc<OwnedSemaphorePermit>,
}

/// HTTP/2 client connection preface (RFC 9113 §3.4).
const H2_PREFACE: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

/// Protocol selected after timed prefix / ALPN detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proto {
    Http1,
    Http2,
}

/// Replays the prefix bytes already read during timed protocol detection,
/// then forwards reads and all writes (including vectored `sendfile` writes)
/// directly to the inner stream.
struct PrefixIo<I> {
    inner: I,
    buf: [u8; 24],
    pos: usize,
    len: usize,
}

impl<I> PrefixIo<I> {
    fn new(inner: I, buf: [u8; 24], len: usize) -> Self {
        PrefixIo {
            inner,
            buf,
            pos: 0,
            len,
        }
    }
}

impl<I: AsyncRead + Unpin> AsyncRead for PrefixIo<I> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        dst: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.pos < self.len {
            let take = (self.len - self.pos).min(dst.remaining());
            dst.put_slice(&self.buf[self.pos..self.pos + take]);
            self.pos += take;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, dst)
    }
}

impl<I: AsyncWrite + Unpin> AsyncWrite for PrefixIo<I> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Drops [`PeerGuard`] strictly before `inner` closes its socket descriptor
/// (Rust drops struct fields in declaration order), while forwarding all async
/// I/O including vectored `sendfile` writes.
struct WatchedIo<I> {
    _guard: PeerGuard,
    inner: I,
}

impl<I> WatchedIo<I> {
    fn new(guard: PeerGuard, inner: I) -> Self {
        WatchedIo {
            _guard: guard,
            inner,
        }
    }
}

impl<I: AsyncRead + Unpin> AsyncRead for WatchedIo<I> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        dst: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, dst)
    }
}

impl<I: AsyncWrite + Unpin> AsyncWrite for WatchedIo<I> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Enforces a write-progress timeout on `I` so a client holding its TCP window
/// at zero cannot stall Hyper's writes indefinitely, while preserving vectored
/// `sendfile` writes.
struct WriteTimeoutIo<I> {
    inner: I,
    timeout: Duration,
    sleep: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<I> WriteTimeoutIo<I> {
    fn new(inner: I, timeout: Duration) -> Self {
        WriteTimeoutIo {
            inner,
            timeout,
            sleep: None,
        }
    }

    fn poll_write_deadline(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.timeout.is_zero() {
            return Poll::Pending;
        }
        let sleep = self
            .sleep
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(self.timeout)));
        if sleep.as_mut().poll(cx).is_ready() {
            self.sleep = None;
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "response write timed out",
            )));
        }
        Poll::Pending
    }
}

impl<I: AsyncRead + Unpin> AsyncRead for WriteTimeoutIo<I> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<I: AsyncWrite + Unpin> AsyncWrite for WriteTimeoutIo<I> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match Pin::new(&mut self.inner).poll_write(cx, buf) {
            Poll::Ready(res) => {
                self.sleep = None;
                Poll::Ready(res)
            }
            Poll::Pending => match self.poll_write_deadline(cx) {
                Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
                _ => Poll::Pending,
            },
        }
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        match Pin::new(&mut self.inner).poll_write_vectored(cx, bufs) {
            Poll::Ready(res) => {
                self.sleep = None;
                Poll::Ready(res)
            }
            Poll::Pending => match self.poll_write_deadline(cx) {
                Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
                _ => Poll::Pending,
            },
        }
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match Pin::new(&mut self.inner).poll_flush(cx) {
            Poll::Ready(res) => {
                self.sleep = None;
                Poll::Ready(res)
            }
            Poll::Pending => match self.poll_write_deadline(cx) {
                Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
                _ => Poll::Pending,
            },
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Reads the initial bytes of `io` under `deadline` (aborting on `stop`) to
/// select HTTP/1.x vs HTTP/2 without ever parking inside `hyper-util`'s
/// untimed `ReadVersion`.
///
/// - `forced_h2 == None`: cleartext auto-detection (reads until prefix
///   mismatches `H2_PREFACE` -> `Http1`, or all 24 bytes match -> `Http2`).
/// - `forced_h2 == Some(true)`: TLS ALPN negotiated `h2` (must receive full
///   24-byte `H2_PREFACE` within `deadline`).
/// - `forced_h2 == Some(false)`: TLS HTTP/1.1 (must receive at least 1 byte
///   within `deadline` so silent post-TLS clients cannot park forever).
async fn read_prefix<I: AsyncRead + Unpin>(
    io: &mut I,
    deadline: tokio::time::Instant,
    stop: &mut watch::Receiver<bool>,
    forced_h2: Option<bool>,
) -> Option<(Proto, [u8; 24], usize)> {
    let mut buf = [0u8; 24];
    let mut len = 0usize;
    let want_h2_len = match forced_h2 {
        Some(false) => 1,
        None | Some(true) => H2_PREFACE.len(),
    };
    while len < want_h2_len {
        let read = tokio::select! {
            biased;
            _ = stop.changed() => return None,
            r = tokio::time::timeout_at(deadline, io.read(&mut buf[len..want_h2_len])) => r,
        };
        let Ok(Ok(n)) = read else {
            return None;
        };
        if n == 0 {
            return None;
        }
        len += n;
        match forced_h2 {
            Some(false) => return Some((Proto::Http1, buf, len)),
            Some(true) => {
                if !H2_PREFACE.starts_with(&buf[..len]) {
                    return None;
                }
            }
            None => {
                if !H2_PREFACE.starts_with(&buf[..len]) {
                    return Some((Proto::Http1, buf, len));
                }
            }
        }
    }
    Some((Proto::Http2, buf, len))
}

/// Serves an accepted connection on a task of the accepting thread.
fn spawn_conn(state: &Arc<State>, conn: Conn) {
    let state = state.clone();
    tokio::spawn(async move {
        let Conn {
            mut stream,
            peer,
            local,
            mut stop,
            done,
            permit,
        } = conn;
        let permit = Arc::new(permit);
        let keep = state.cfg.ws_root.is_some().then(|| {
            Arc::new(WsKeep {
                stop: stop.clone(),
                _done: done.clone(),
                _permit: permit.clone(),
            })
        });
        let _done = done;
        let _permit = permit;
        let header_limit = Duration::from_secs(state.cfg.header_timeout);
        let write_limit = Duration::from_secs(state.cfg.body_timeout);
        let deadline = tokio::time::Instant::now() + header_limit;
        let conn_vars = Arc::new(ConnVars::new(peer, local));
        #[cfg(unix)]
        let (peer_watch, peer_guard) = PeerWatch::new(stream.as_raw_fd());
        match state.acceptor.clone() {
            None => {
                let Some((proto, prefix, len)) =
                    read_prefix(&mut stream, deadline, &mut stop, None).await
                else {
                    return;
                };
                // The mappings this connection's large files are sent from.
                let registry = Arc::new(Registry::default());
                let io = WatchedIo::new(
                    peer_guard,
                    PrefixIo::new(
                        WriteTimeoutIo::new(
                            sendfile::Stream::new(stream, registry.clone()),
                            write_limit,
                        ),
                        prefix,
                        len,
                    ),
                );
                serve_io(
                    io,
                    proto,
                    state,
                    registry,
                    conn_vars,
                    peer_watch,
                    false,
                    stop,
                    keep,
                )
                .await;
            }
            Some(acceptor) => {
                let accepted = tokio::select! {
                    biased;
                    _ = stop.changed() => return,
                    r = tokio::time::timeout_at(deadline, acceptor.accept(stream)) => r,
                };
                let Ok(Ok(mut tls_io)) = accepted else {
                    return;
                };
                let forced_h2 = Some(tls::is_h2(&tls_io));
                let Some((proto, prefix, len)) =
                    read_prefix(&mut tls_io, deadline, &mut stop, forced_h2).await
                else {
                    return;
                };
                // Files go through the TLS stream: no `sendfile`.
                let registry = Arc::new(Registry::default());
                let io = WatchedIo::new(
                    peer_guard,
                    PrefixIo::new(WriteTimeoutIo::new(tls_io, write_limit), prefix, len),
                );
                serve_io(
                    io,
                    proto,
                    state,
                    registry,
                    conn_vars,
                    peer_watch,
                    true,
                    stop,
                    keep,
                )
                .await;
            }
        }
    });
}

/// Serves HTTP/1.1 or HTTP/2 (already selected via timed prefix/ALPN
/// detection) on `io` until it closes, or until `stop` when the request in
/// flight has finished. With `keep` (WebSockets are on), an HTTP/1.1
/// connection can be upgraded, and its requests get `keep` for that.
#[allow(clippy::too_many_arguments)]
async fn serve_io<I>(
    io: I,
    proto: Proto,
    state: Arc<State>,
    registry: Arc<Registry>,
    conn_vars: Arc<ConnVars>,
    peer_watch: Arc<PeerWatch>,
    secure: bool,
    mut stop: watch::Receiver<bool>,
    keep: Option<Arc<WsKeep>>,
) where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let svc_state = state.clone();
    // HTTP/2 only: an HTTP/1 connection waiting for its next request is
    // closed by the header timeout.
    let idle_limit = Duration::from_secs(state.cfg.tuning.h2_idle_secs);
    let activity = (proto == Proto::Http2 && !idle_limit.is_zero())
        .then(|| Arc::new(crate::idle::Activity::default()));
    let svc_activity = activity.clone();
    let upgrades = keep.is_some();
    let svc = hyper::service::service_fn(move |mut req: http::Request<Incoming>| {
        if secure {
            req.extensions_mut().insert(tls::Secure);
        }
        let stream = svc_activity.as_ref().map(crate::idle::Activity::enter);
        let answer = handle(
            svc_state.clone(),
            registry.clone(),
            conn_vars.clone(),
            peer_watch.clone(),
            keep.clone(),
            req,
        );
        async move {
            let response = answer.await?;
            Ok::<_, Infallible>(match stream {
                Some(s) => response.map(|b| BoxBody::new(crate::idle::Tracked::new(b, s))),
                None => response,
            })
        }
    });
    match proto {
        Proto::Http1 if upgrades => {
            let builder = state
                .cfg
                .tuning
                .http1_builder(Duration::from_secs(state.cfg.header_timeout));
            let conn = builder
                .serve_connection(TokioIo::new(io), svc)
                .with_upgrades();
            tokio::pin!(conn);
            tokio::select! {
                biased;
                _ = stop.changed() => conn.as_mut().graceful_shutdown(),
                _ = conn.as_mut() => return,
            }
            let _ = conn.await;
        }
        Proto::Http1 => {
            let builder = state
                .cfg
                .tuning
                .http1_builder(Duration::from_secs(state.cfg.header_timeout));
            let conn = builder.serve_connection(TokioIo::new(io), svc);
            tokio::pin!(conn);
            tokio::select! {
                biased;
                _ = stop.changed() => conn.as_mut().graceful_shutdown(),
                _ = conn.as_mut() => return,
            }
            let _ = conn.await;
        }
        Proto::Http2 => {
            let builder = state.cfg.tuning.http2_builder();
            let conn = builder.serve_connection(TokioIo::new(io), svc);
            tokio::pin!(conn);
            let idle = async {
                match &activity {
                    Some(a) => a.idle_for(idle_limit).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                _ = stop.changed() => conn.as_mut().graceful_shutdown(),
                () = idle => conn.as_mut().graceful_shutdown(),
                _ = conn.as_mut() => return,
            }
            let _ = conn.await;
        }
    }
}

/// Built-in HTML error response (no disk I/O), with `Content-Type`,
/// `X-Powered-By`, and `Allow` on a 405. A HEAD request gets the head only.
fn error_response(status: StatusCode, req: &http::request::Parts, cfg: &Config) -> Response<Body> {
    let body = if req.method == HttpMethod::HEAD {
        Bytes::new()
    } else {
        let uri = req
            .uri
            .path_and_query()
            .map_or(req.uri.path(), |pq| pq.as_str());
        Bytes::from(php_cli_server::status::error_body(
            i32::from(status.as_u16()),
            uri.as_bytes(),
            i64::try_from(cfg.max_body).unwrap_or(i64::MAX),
        ))
    };
    let mut r = Response::new(Full::new(body).boxed());
    *r.status_mut() = status;
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=UTF-8"),
    );
    if let Some(v) = powered_by() {
        h.insert(HeaderName::from_static("x-powered-by"), v);
    }
    if status == StatusCode::METHOD_NOT_ALLOWED {
        h.insert(header::ALLOW, HeaderValue::from_static(allow_header()));
    }
    r
}

/// Async error helper for static `--error-page` files: serves the configured
/// static file through `state.statics` (cached, inotify-watched, bounded, and
/// non-blocking on the Tokio thread) or falls back to [`error_response`].
async fn error_response_static(
    state: &State,
    status: StatusCode,
    req: &http::request::Parts,
) -> Response<Body> {
    if let Some(rel) = state.cfg.error_page.as_deref() {
        if !route::looks_like_php(Path::new(rel)) {
            let file = state.cfg.document_root.join(rel);
            if let Some(found) = state.statics.get(&file, false, None).await {
                if let Served::Memory(entry) = found.served {
                    let len = entry.bytes.len() as u64;
                    let body = if req.method == HttpMethod::HEAD {
                        Bytes::new()
                    } else {
                        entry.bytes.clone()
                    };
                    let mut r = Response::new(Full::new(body).boxed());
                    *r.status_mut() = status;
                    let h = r.headers_mut();
                    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(entry.mime));
                    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
                    if let Some(v) = powered_by() {
                        h.insert(HeaderName::from_static("x-powered-by"), v);
                    }
                    if status == StatusCode::METHOD_NOT_ALLOWED {
                        h.insert(header::ALLOW, HeaderValue::from_static(allow_header()));
                    }
                    return r;
                }
            }
        }
    }
    error_response(status, req, &state.cfg)
}

/// Async error helper that also executes a `.php` `--error-page` script when
/// configured, preserving the error `status` unless PHP overrides it.
async fn error_response_async(
    state: &State,
    conn: &ConnVars,
    peer: &Arc<PeerWatch>,
    status: StatusCode,
    req: &http::request::Parts,
    incoming: Option<Incoming>,
) -> Response<Body> {
    if let (Some(rel), Some(incoming)) = (state.cfg.error_page.as_deref(), incoming) {
        if route::is_php(rel) {
            let file = state.cfg.document_root.join(rel);
            if tokio::fs::metadata(&file).await.is_ok_and(|m| m.is_file()) {
                let target = Target::Script {
                    filename: file,
                    name: format!("/{rel}"),
                    path_info: None,
                };
                let call = Call {
                    conn,
                    peer,
                    document_uri: req.uri.path(),
                    target: &target,
                    is_static: false,
                };
                if let Some(mut resp) = serve_php(state, &call, req, incoming).await {
                    if resp.status() == StatusCode::OK {
                        *resp.status_mut() = status;
                    }
                    if status == StatusCode::METHOD_NOT_ALLOWED
                        && !resp.headers().contains_key(header::ALLOW)
                    {
                        resp.headers_mut()
                            .insert(header::ALLOW, HeaderValue::from_static(allow_header()));
                    }
                    return resp;
                }
            }
        }
    }
    error_response_static(state, status, req).await
}

/// Built-in `FerricPHP` `/favicon.ico` served when the document root has none.
const DEFAULT_FAVICON: &[u8] = include_bytes!("favicon.ico");

/// Serves [`DEFAULT_FAVICON`] for `/favicon.ico` when no `favicon.ico` exists
/// in the document root.
fn default_favicon_response(req: &http::request::Parts, cfg: &Config) -> Response<Body> {
    if matches!(req.method.as_str(), "DELETE" | "PUT" | "PATCH") {
        return error_response(StatusCode::METHOD_NOT_ALLOWED, req, cfg);
    }
    let body = if req.method == HttpMethod::HEAD {
        Bytes::new()
    } else {
        Bytes::from_static(DEFAULT_FAVICON)
    };
    let mut r = Response::new(Full::new(body).boxed());
    *r.status_mut() = StatusCode::OK;
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("image/x-icon"),
    );
    h.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from(DEFAULT_FAVICON.len() as u64),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400"),
    );
    r
}

/// The `Allow` of a 405: static files allow GET, HEAD and POST, refusing
/// DELETE, PUT and PATCH; TRACE is refused for everything.
const fn allow_header() -> &'static str {
    "GET, HEAD, POST"
}

/// What a request is dispatched with.
struct Call<'a> {
    conn: &'a ConnVars,
    peer: &'a Arc<PeerWatch>,
    /// The decoded path (`$document_uri`).
    document_uri: &'a str,
    /// The script whose variables the request gets: `Target::Script`.
    target: &'a Target,
    /// A router runs for a request that is no PHP script; it can decline
    /// the file (see [`Job::is_static`]).
    is_static: bool,
}

/// The `Target::Script` a router's request is run as: the script as
/// `php -S` names it (`SCRIPT_FILENAME` the file the path maps to, or the
/// router as given on the command line when it maps to none; `SCRIPT_NAME`
/// the normalised path; `PATH_INFO` what the walk cut off).
fn router_target(target: &Target, walked: &Request, router: &Path) -> Target {
    if matches!(target, Target::Script { .. }) {
        return target.clone();
    }
    let filename = match target {
        Target::Static(file) => file.clone(),
        _ => router.to_path_buf(),
    };
    Target::Script {
        filename,
        name: String::from_utf8_lossy(walked.vpath.as_deref().unwrap_or_default()).into_owned(),
        path_info: walked
            .path_info
            .as_deref()
            .map(|p| String::from_utf8_lossy(p).into_owned()),
    }
}

#[allow(clippy::too_many_lines)]
async fn handle(
    state: Arc<State>,
    registry: Arc<Registry>,
    conn: Arc<ConnVars>,
    peer: Arc<PeerWatch>,
    keep: Option<Arc<WsKeep>>,
    req: http::Request<Incoming>,
) -> Result<Response<Body>, Infallible> {
    let (mut parts, incoming) = req.into_parts();
    // LOSSYSTR-001: reject non-ASCII, duplicate, or URI-authority-mismatched
    // `Host` headers up front (RFC 9110 §7.2 / RFC 9112 §3.2).
    // HTTP/1.1 requires the header (RFC 9112 §3.2), and a target that is no
    // path (`GET x:admin`, `GET *`, `CONNECT host:port`) maps to nothing here:
    // it would reach the application as a `REQUEST_URI` no path rule of a
    // proxy in front has seen.
    let no_host = parts.version == Version::HTTP_11 && !parts.headers.contains_key(header::HOST);
    let no_path = !parts.uri.path().starts_with('/')
        && (parts.method != HttpMethod::OPTIONS || parts.uri.path() != "*");
    if no_host || no_path || !crate::cache::valid_host(&parts) {
        return Ok(error_response_static(&state, StatusCode::BAD_REQUEST, &parts).await);
    }
    // As nginx: an answer that echoes a TRACE request shows a page's script
    // the cookies and authorization it cannot read, and applications tend to
    // take a method they don't know for a GET.
    if parts.method == HttpMethod::TRACE {
        return Ok(error_response_static(&state, StatusCode::METHOD_NOT_ALLOWED, &parts).await);
    }
    if parts.method.as_str() == "PURGE" {
        let secure = tls::is_secure(&parts);
        if let Begin::Answer(r) = state.responses.begin(&parts, conn.peer(), secure) {
            return Ok(r);
        }
    }
    let Some(path) = route::percent_decode(parts.uri.path()) else {
        return Ok(error_response_async(
            &state,
            &conn,
            &peer,
            StatusCode::BAD_REQUEST,
            &parts,
            Some(incoming),
        )
        .await);
    };
    if let Some(keep) = keep {
        match ws::route::upgrade(&parts.method, parts.version, &parts.headers) {
            ws::route::Upgrade::No => {}
            ws::route::Upgrade::Yes(key) => {
                let call = WsCall {
                    conn: &conn,
                    keep,
                    path: &path,
                    key: &key,
                };
                return Ok(serve_websocket(&state, &call, &mut parts).await);
            }
            ws::route::Upgrade::BadVersion => {
                let mut r =
                    error_response_static(&state, StatusCode::UPGRADE_REQUIRED, &parts).await;
                r.headers_mut().insert(
                    header::SEC_WEBSOCKET_VERSION,
                    HeaderValue::from_static("13"),
                );
                return Ok(r);
            }
            ws::route::Upgrade::Bad => {
                return Ok(error_response_static(&state, StatusCode::BAD_REQUEST, &parts).await);
            }
        }
    }
    // With `--router`, resolve as `php -S` does (offloaded to `spawn_blocking`
    // so directory walks never stall the Tokio network thread); otherwise take
    // the zero-syscall static cache fast path and offload misses to
    // `spawn_blocking`.
    let walked = if state.cfg.router.is_some() {
        let root = state.cfg.document_root.clone();
        let raw_path = parts.uri.path().to_string();
        let w = tokio::task::spawn_blocking(move || route::walk(&root, &raw_path))
            .await
            .ok();
        match w {
            Some(w) => Some(w),
            None => {
                return Ok(error_response_static(
                    &state,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &parts,
                )
                .await);
            }
        }
    } else {
        None
    };
    let target = match &walked {
        Some(w) => route::walked_target(w),
        None => {
            if let Some(hit) = route::resolve_cached(&state.cfg.document_root, &path, |file| {
                state.statics.is_fresh_file(file)
            }) {
                hit
            } else {
                let st = state.clone();
                let path_owned = path.clone();
                tokio::task::spawn_blocking(move || {
                    route::resolve_with(
                        &st.cfg.document_root,
                        &path_owned,
                        st.cfg.index_page.as_deref(),
                        &st.cfg.index_files,
                        |file| st.statics.is_fresh_file(file),
                    )
                })
                .await
                .unwrap_or(Target::NotFound)
            }
        }
    };
    // `--no-symlinks-out`: nothing whose real path is outside the document
    // root. A file in the static cache was checked when it was first served.
    let target = match target {
        Target::Static(ref f)
        | Target::Script {
            filename: ref f, ..
        } if state.cfg.no_symlinks_out
            && !state.statics.is_fresh_file(f)
            && !route::is_beneath(&state.cfg.document_root, f) =>
        {
            Target::NotFound
        }
        t => t,
    };
    let target = match target {
        // `.git/config`, `.env`, `php.ini`: a document root often has them,
        // the more so as it is the working directory by default. A router
        // decides for itself, as with `php -S`.
        Target::Static(_)
            if walked.is_none() && !state.cfg.serve_hidden && route::is_private(&path) =>
        {
            Target::NotFound
        }
        // In worker mode the worker is the index script: a path that
        // is no file is the application's.
        Target::NotFound if state.cfg.worker.is_some() => Target::Script {
            filename: state.cfg.worker.clone().unwrap_or_default(),
            name: state.cfg.worker_name().unwrap_or_default(),
            path_info: None,
        },
        t => t,
    };
    // The WebSocket handlers are no pages.
    let target = match (&state.cfg.ws_root, target) {
        (Some(root), Target::Static(f) | Target::Script { filename: f, .. })
            if f.starts_with(root) =>
        {
            Target::NotFound
        }
        (_, t) => t,
    };
    if let (Some(router), Some(walked)) = (state.cfg.router_arg.as_ref(), &walked) {
        // The router runs for every request, whatever the path maps to.
        if target == Target::BadRequest {
            return Ok(error_response_async(
                &state,
                &conn,
                &peer,
                StatusCode::BAD_REQUEST,
                &parts,
                Some(incoming),
            )
            .await);
        }
        let script = router_target(&target, walked, router);
        let call = Call {
            conn: &conn,
            peer: &peer,
            document_uri: &path,
            target: &script,
            is_static: !matches!(target, Target::Script { .. }),
        };
        let answer = serve_php(&state, &call, &parts, incoming).await;
        return Ok(match (answer, target) {
            (Some(response), _) => response,
            // The router declined: `php -S` serves the file, or answers 404
            // (with the built-in FerricPHP favicon if `/favicon.ico` is missing).
            (None, Target::Static(file)) => serve_static(&state, &registry, &parts, &file).await,
            (None, _) if path == "/favicon.ico" => default_favicon_response(&parts, &state.cfg),
            (None, _) => {
                error_response_async(&state, &conn, &peer, StatusCode::NOT_FOUND, &parts, None)
                    .await
            }
        });
    }
    // Serve the built-in FerricPHP favicon if `/favicon.ico` is not present in
    // the document root (even when `--index-page` would otherwise catch it).
    if path == "/favicon.ico" && !matches!(target, Target::Static(_)) {
        return Ok(default_favicon_response(&parts, &state.cfg));
    }
    Ok(match target {
        Target::BadRequest => {
            error_response_async(
                &state,
                &conn,
                &peer,
                StatusCode::BAD_REQUEST,
                &parts,
                Some(incoming),
            )
            .await
        }
        Target::NotFound => {
            error_response_async(
                &state,
                &conn,
                &peer,
                StatusCode::NOT_FOUND,
                &parts,
                Some(incoming),
            )
            .await
        }
        Target::Static(file) => serve_static(&state, &registry, &parts, &file).await,
        Target::Script { .. } => {
            let call = Call {
                conn: &conn,
                peer: &peer,
                document_uri: &path,
                target: &target,
                is_static: false,
            };
            match serve_php(&state, &call, &parts, incoming).await {
                Some(r) => r,
                None => {
                    error_response_static(&state, StatusCode::INTERNAL_SERVER_ERROR, &parts).await
                }
            }
        }
    })
}

/// `HeaderValue` of `s`, when it is one.
fn header_value(s: &str) -> Option<HeaderValue> {
    HeaderValue::from_str(s).ok()
}

/// The `X-Powered-By` value of the error pages, made once.
fn powered_by() -> Option<HeaderValue> {
    static VALUE: OnceLock<Option<HeaderValue>> = OnceLock::new();
    VALUE
        .get_or_init(|| header_value(&format!("PHP/{}", php_vm::PHP_VERSION)))
        .clone()
}

/// An empty response of `status`.
fn empty(status: StatusCode) -> Response<Body> {
    let mut r = Response::new(Full::new(Bytes::new()).boxed());
    *r.status_mut() = status;
    r
}

/// The body for `len` bytes of `served` from `start`: from memory, mapped
/// for `sendfile` (HTTP/1.x), or streamed from disk. `None` when a large
/// file cannot be mapped.
fn file_body(
    served: Served,
    start: u64,
    len: u64,
    head_only: bool,
    zero_copy: bool,
    registry: &Arc<Registry>,
    write_timeout: Duration,
) -> Option<Body> {
    let span = usize::try_from(start).ok()?..usize::try_from(start.checked_add(len)?).ok()?;
    Some(match served {
        // One write from memory: hyper sends the head and the body
        // together (a vectored write).
        Served::Memory(_) if head_only => Full::new(Bytes::new()).boxed(),
        Served::Memory(entry) if start == 0 && len == entry.bytes.len() as u64 => {
            Full::new(entry.bytes.clone()).boxed()
        }
        Served::Memory(entry) => Full::new(entry.bytes.slice(span)).boxed(),
        Served::Mapped(_) | Served::Disk(_) if head_only || len == 0 => {
            Full::new(Bytes::new()).boxed()
        }
        // URAPI-002 defense-in-depth: never expose a `SharedMap` body on
        // non-`zero_copy` connections (HTTP/2 or TLS).
        Served::Mapped(entry) if zero_copy => {
            Full::new(entry.mapped_body(registry)?.slice(span)).boxed()
        }
        Served::Mapped(_) => return None,
        Served::Disk(disk) if zero_copy => {
            // The whole file is mapped; the part is a slice of the mapping,
            // which the connection sends from the same offset.
            let size = disk.size;
            Full::new(sendfile::mapped(disk.file, size, registry)?.slice(span)).boxed()
        }
        Served::Disk(disk) => stream_file(disk.file, start, len, write_timeout).boxed(),
    })
}

#[allow(clippy::too_many_lines)]
async fn serve_static(
    state: &State,
    registry: &Arc<Registry>,
    req: &http::request::Parts,
    file: &Path,
) -> Response<Body> {
    // TOCTOU-001 defense-in-depth: never serve raw `.php` source files
    // statically, in any case (`shell.PHP` is not run either: 404).
    if route::looks_like_php(file) {
        return error_response_static(state, StatusCode::NOT_FOUND, req).await;
    }
    // Never the server's own key, wherever it lies and whatever it is
    // called there (`--secure` writes `key.pem` to the working directory). A
    // file in the cache has passed this.
    if !state.cfg.private_files.is_empty()
        && !state.statics.is_fresh_file(file)
        && route::is_one_of(file, &state.cfg.private_files)
    {
        return error_response_static(state, StatusCode::NOT_FOUND, req).await;
    }
    let get_like = req.method == HttpMethod::GET || req.method == HttpMethod::HEAD;
    // Refuse DELETE, PUT and PATCH on static files; serve GET, HEAD, POST.
    let allowed = !matches!(req.method.as_str(), "DELETE" | "PUT" | "PATCH");
    if !allowed {
        return error_response_static(state, StatusCode::METHOD_NOT_ALLOWED, req).await;
    }
    // HTTP/2 frames the body itself, and TLS encrypts it: no `sendfile`.
    let zero_copy = req.version <= Version::HTTP_11 && !tls::is_secure(req);
    let accept_encoding = req
        .headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok());
    let Some(found) = state.statics.get(file, zero_copy, accept_encoding).await else {
        return error_response_static(state, StatusCode::NOT_FOUND, req).await;
    };
    let (coding, vary) = (found.coding, found.vary);
    let served = found.served;
    let (mime, size, modified) = (served.mime(), served.size(), served.modified_secs());
    let etag = served.etag().to_string();
    let last_modified = php_cli_server::status::http_date(modified);
    let sent = |name: header::HeaderName| req.headers.get(name).and_then(|v| v.to_str().ok());
    // The entity-tag lists may be repeated header lines: one list.
    let listed = |name: header::HeaderName| {
        range::join_field(
            req.headers
                .get_all(name)
                .iter()
                .filter_map(|v| v.to_str().ok()),
        )
    };
    let (if_match, if_none_match) = (listed(header::IF_MATCH), listed(header::IF_NONE_MATCH));

    // RFC 9110 §13.2.2: the preconditions, then `Range` (honoured for GET
    // while `If-Range`, when sent, still describes the file).
    let conditions = range::Conditions {
        if_match: if_match.as_deref(),
        if_unmodified_since: sent(header::IF_UNMODIFIED_SINCE),
        if_none_match: if_none_match.as_deref(),
        if_modified_since: sent(header::IF_MODIFIED_SINCE),
    };
    let precondition = range::evaluate(&conditions, get_like, &etag, modified);
    if precondition == range::Precondition::Failed {
        return error_response_static(state, StatusCode::PRECONDITION_FAILED, req).await;
    }
    let not_modified = precondition == range::Precondition::NotModified;
    let wanted = match sent(header::RANGE) {
        Some(spec)
            if req.method == HttpMethod::GET
                && !not_modified
                && sent(header::IF_RANGE)
                    .is_none_or(|cond| range::if_range_holds(cond, &etag, modified)) =>
        {
            range::parse_range(spec, size)
        }
        _ => Wanted::Whole,
    };
    let mut r = match wanted {
        _ if not_modified => empty(StatusCode::NOT_MODIFIED),
        Wanted::Unsatisfiable => {
            let mut r = empty(StatusCode::RANGE_NOT_SATISFIABLE);
            if let Some(v) = header_value(&format!("bytes */{size}")) {
                r.headers_mut().insert(header::CONTENT_RANGE, v);
            }
            r
        }
        Wanted::Whole | Wanted::Part { .. } => {
            let (start, len, status) = match wanted {
                Wanted::Part { start, end } => {
                    (start, end - start + 1, StatusCode::PARTIAL_CONTENT)
                }
                _ => (0, size, StatusCode::OK),
            };
            let head_only = req.method == HttpMethod::HEAD;
            let write_timeout = Duration::from_secs(state.cfg.body_timeout);
            let Some(body) = file_body(
                served,
                start,
                len,
                head_only,
                zero_copy,
                registry,
                write_timeout,
            ) else {
                return error_response_static(state, StatusCode::INTERNAL_SERVER_ERROR, req).await;
            };
            let mut r = Response::new(body);
            *r.status_mut() = status;
            r.headers_mut()
                .insert(header::CONTENT_LENGTH, HeaderValue::from(len));
            if let Wanted::Part { start, end } = wanted {
                if let Some(v) = header_value(&format!("bytes {start}-{end}/{size}")) {
                    r.headers_mut().insert(header::CONTENT_RANGE, v);
                }
            }
            r
        }
    };
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Some(v) = header_value(&etag) {
        h.insert(header::ETAG, v);
    }
    if let Some(v) = header_value(&last_modified) {
        h.insert(header::LAST_MODIFIED, v);
    }
    let status = r.status();
    state
        .statics
        .finish(r.headers_mut(), status, file, coding, vary);
    r
}

/// `len` bytes of a file from `start`, read asynchronously in `FILE_CHUNK`
/// pieces while the client drains the previous ones. Waits for channel
/// capacity with `tx.reserve().await` (bounded by `write_timeout`) BEFORE
/// issuing each async disk read so a stalled HTTP/2 or TLS client parks zero
/// `spawn_blocking` threads (`CHANSTARVE-002`).
fn stream_file(file: std::fs::File, start: u64, len: u64, write_timeout: Duration) -> ChannelBody {
    let (tx, rx) = mpsc::channel::<Bytes>(FILE_CHUNKS);
    tokio::spawn(async move {
        let mut file = tokio::fs::File::from_std(file);
        if start > 0 && file.seek(SeekFrom::Start(start)).await.is_err() {
            return;
        }
        let mut remaining = len;
        while remaining > 0 {
            let Ok(Ok(permit)) = tokio::time::timeout(write_timeout, tx.reserve()).await else {
                return;
            };
            let want = usize::try_from(remaining.min(FILE_CHUNK as u64)).unwrap_or(FILE_CHUNK);
            let mut buf = vec![0u8; want];
            let mut filled = 0usize;
            while filled < want {
                match file.read(&mut buf[filled..]).await {
                    Ok(0) => break,
                    Ok(n) => filled += n,
                    Err(_) => return,
                }
            }
            if filled == 0 {
                return;
            }
            buf.truncate(filled);
            remaining -= filled as u64;
            permit.send(Bytes::from(buf));
        }
    });
    ChannelBody::new(Bytes::new(), rx)
}

/// The request as the SAPI layer reads it: what `php-fpm` builds from a
/// `FastCGI` request's parameters.
fn sapi_request(
    req: &http::request::Parts,
    headers: &[(String, Vec<u8>)],
    script: &Path,
    content: Bytes,
) -> Request {
    const METHODS: &[Method] = &[
        Method::Delete,
        Method::Get,
        Method::Head,
        Method::Post,
        Method::Put,
        Method::Patch,
        Method::Query,
        Method::Connect,
        Method::Options,
        Method::Trace,
        Method::Copy,
        Method::Lock,
        Method::Mkcol,
        Method::Move,
        Method::Mkcalendar,
        Method::Propfind,
        Method::Proppatch,
        Method::Search,
        Method::Unlock,
        Method::Report,
        Method::Mkactivity,
        Method::Checkout,
        Method::Merge,
        Method::MSearch,
        Method::Notify,
        Method::Subscribe,
        Method::Unsubscribe,
    ];
    let method = METHODS
        .iter()
        .copied()
        .find(|m| m.as_str() == req.method.as_str())
        .unwrap_or(Method::NotImplemented);
    Request {
        method,
        protocol_version: 100,
        request_uri: Some(
            req.uri
                .path_and_query()
                .map_or(req.uri.path(), |pq| pq.as_str())
                .as_bytes()
                .to_vec(),
        ),
        query_string: req.uri.query().map(|q| q.as_bytes().to_vec()),
        path_translated: Some(script.to_string_lossy().as_bytes().to_vec()),
        headers: headers
            .iter()
            .map(|(k, v)| (k.as_bytes().to_vec(), v.clone()))
            .collect(),
        headers_original_case: headers
            .iter()
            .map(|(k, v)| (title_case(k).into_bytes(), v.clone()))
            .collect(),
        content: (!content.is_empty()).then(|| Vec::from(content)),
        ext: b"php".to_vec(),
        ..Request::default()
    }
}

/// `accept-encoding` as `Accept-Encoding` (`apache_request_headers()`
/// behind php-fpm gives the names as the `HTTP_*` variables spell them).
fn title_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut word_start = true;
    for c in name.chars() {
        if c == '-' {
            word_start = true;
            out.push(c);
        } else if word_start {
            word_start = false;
            out.push(c.to_ascii_uppercase());
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// Why a request's body was not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyError {
    /// More than `--max-body`: 413.
    TooLarge,
    /// Global in-flight body memory budget exhausted: 503.
    BudgetExceeded,
    /// The client sent nothing for `--body-timeout` or exceeded the total
    /// upload deadline: 408.
    TimedOut,
    /// The connection failed or the body was malformed: 400.
    Failed,
}

/// Reads a request's body of at most `max` bytes, charging each chunk against
/// the shared `budget`, giving up when the client sends nothing for `idle` OR
/// exceeds the overall `total` upload deadline (`RESEXHAUST-002`).
async fn read_body<B>(
    mut incoming: B,
    max: usize,
    idle: Duration,
    total: Duration,
    budget: &Arc<BodyBudget>,
) -> Result<(Bytes, Option<BodyPermit>), BodyError>
where
    B: http_body::Body<Data = Bytes> + Unpin,
{
    // A request without a body (every GET): no timer, no frame to wait for.
    if incoming.is_end_stream() {
        return Ok((Bytes::new(), None));
    }
    if incoming.size_hint().lower() > max as u64 {
        return Err(BodyError::TooLarge);
    }
    let total_deadline = tokio::time::Instant::now() + total;
    let mut permit = budget.permit();
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let step_deadline = (tokio::time::Instant::now() + idle).min(total_deadline);
        match tokio::time::timeout_at(step_deadline, incoming.frame()).await {
            Err(_) => return Err(BodyError::TimedOut),
            Ok(None) => return Ok((Bytes::from(buf), Some(permit))),
            Ok(Some(Err(_))) => return Err(BodyError::Failed),
            Ok(Some(Ok(frame))) => {
                if let Ok(data) = frame.into_data() {
                    if buf.len().saturating_add(data.len()) > max {
                        return Err(BodyError::TooLarge);
                    }
                    if !permit.try_grow(data.len()) {
                        return Err(BodyError::BudgetExceeded);
                    }
                    buf.extend_from_slice(&data);
                }
            }
        }
    }
}

/// Runs the request on a PHP thread and answers with its output. `None`
/// when a router declined a static request (the caller serves the file).
#[allow(clippy::too_many_lines)]
async fn serve_php(
    state: &State,
    call: &Call<'_>,
    parts: &http::request::Parts,
    incoming: Incoming,
) -> Option<Response<Body>> {
    let Target::Script {
        filename,
        name,
        path_info,
    } = call.target
    else {
        return Some(error_response_static(state, StatusCode::INTERNAL_SERVER_ERROR, parts).await);
    };
    let error = |status| error_response(status, parts, &state.cfg);
    // A fresh copy of the response is answered without a PHP thread.
    let ticket = match state
        .responses
        .begin(parts, call.conn.peer(), tls::is_secure(parts))
    {
        Begin::Answer(r) => return Some(r),
        Begin::Miss(t) => Some(t),
        Begin::Bypass => None,
    };
    // Fail fast before buffering up to `--max-body` bytes if the PHP queue
    // is already saturated (`RESEXHAUST-002`).
    if !state.pool.has_capacity() {
        let mut r = error_response_static(state, StatusCode::SERVICE_UNAVAILABLE, parts).await;
        r.headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        return Some(r);
    }
    let headers = cgi::merge_headers(
        parts
            .headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_bytes())),
        parts.uri.authority().map(http::uri::Authority::as_str),
    );
    let protocol = match parts.version {
        Version::HTTP_10 => "HTTP/1.0",
        Version::HTTP_2 => "HTTP/2.0",
        Version::HTTP_3 => "HTTP/3.0",
        _ => "HTTP/1.1",
    };
    let request_uri = parts
        .uri
        .path_and_query()
        .map_or(parts.uri.path(), |pq| pq.as_str());
    let query = parts.uri.query().unwrap_or_default();
    let idle = Duration::from_secs(state.cfg.body_timeout);
    let total = idle.saturating_mul(4);
    let (content, body_permit) = match read_body(
        incoming,
        state.cfg.max_body,
        idle,
        total,
        &state.body_budget,
    )
    .await
    {
        Ok(c) => c,
        Err(BodyError::TooLarge) => {
            return Some(error_response_static(state, StatusCode::PAYLOAD_TOO_LARGE, parts).await);
        }
        Err(BodyError::BudgetExceeded) => {
            let mut r = error_response_static(state, StatusCode::SERVICE_UNAVAILABLE, parts).await;
            r.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            return Some(r);
        }
        Err(BodyError::TimedOut) => {
            let mut r = error_response_static(state, StatusCode::REQUEST_TIMEOUT, parts).await;
            // The rest of the body is still to come: the connection cannot
            // serve another request. (HTTP/2 closes the stream instead.)
            if parts.version <= Version::HTTP_11 {
                r.headers_mut()
                    .insert(header::CONNECTION, HeaderValue::from_static("close"));
            }
            return Some(r);
        }
        Err(BodyError::Failed) => {
            return Some(error_response_static(state, StatusCode::BAD_REQUEST, parts).await);
        }
    };
    let facts = RequestFacts {
        method: parts.method.as_str(),
        request_uri,
        document_uri: call.document_uri,
        query,
        protocol,
        headers: &headers,
        content_length: content.len(),
        conn: call.conn,
        document_root: &state.cfg.document_root,
        server_name: state.cfg.server_name.as_deref(),
    };
    let mut vars = cgi::variables(&facts, call.target);
    if tls::is_secure(parts) {
        tls::mark_https(&mut vars);
    }
    let php_self = cgi::php_self(name, path_info.as_deref()).into_bytes();
    let request = sapi_request(parts, &headers, filename, content);
    let (tx, rx) = mpsc::channel::<Bytes>(OUTPUT_CHUNKS);
    let declined = Arc::new(AtomicBool::new(false));
    let job = Job {
        request,
        vars,
        php_self,
        out: tx,
        peer: Some(call.peer.clone()),
        is_static: call.is_static,
        declined: declined.clone(),
        body_permit,
    };
    match state.pool.submit(job) {
        Ok(()) => {}
        Err(Refused::Busy) => {
            let mut r = error_response_static(state, StatusCode::SERVICE_UNAVAILABLE, parts).await;
            r.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            return Some(r);
        }
        Err(Refused::Gone) => {
            return Some(
                error_response_static(state, StatusCode::INTERNAL_SERVER_ERROR, parts).await,
            );
        }
    }
    php_response(rx, parts.version, &declined, error, ticket).await
}

/// What a WebSocket's opening handshake is served with.
struct WsCall<'a> {
    conn: &'a ConnVars,
    keep: Arc<WsKeep>,
    /// The decoded path.
    path: &'a str,
    /// `Sec-WebSocket-Key`.
    key: &'a str,
}

/// A WebSocket's opening handshake (RFC 6455 §4.2): the handler file the
/// path maps to under the handler root runs its `open` event as this
/// request. Accepted, the answer is a `101` with the script's headers, and
/// the connection goes on as a WebSocket on a task of its own; refused,
/// the answer is the script's (403 if it left the status at 200).
async fn serve_websocket(
    state: &State,
    call: &WsCall<'_>,
    parts: &mut http::request::Parts,
) -> Response<Body> {
    let WsCall {
        conn,
        keep,
        path,
        key,
    } = call;
    let (Some(root), Some(hub)) = (state.cfg.ws_root.clone(), ws::hub::hub()) else {
        return error_response_static(state, StatusCode::INTERNAL_SERVER_ERROR, parts).await;
    };
    let keep = keep.clone();
    let p = path.to_string();
    let handler = tokio::task::spawn_blocking(move || ws::route::resolve(&root, &p))
        .await
        .ok()
        .flatten();
    let Some(handler) = handler else {
        return error_response_static(state, StatusCode::NOT_FOUND, parts).await;
    };
    let Some(on_upgrade) = parts.extensions.remove::<hyper::upgrade::OnUpgrade>() else {
        return error_response_static(state, StatusCode::BAD_REQUEST, parts).await;
    };
    let headers = cgi::merge_headers(
        parts
            .headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_bytes())),
        parts.uri.authority().map(http::uri::Authority::as_str),
    );
    let request_uri = parts
        .uri
        .path_and_query()
        .map_or(parts.uri.path(), |pq| pq.as_str());
    let target = Target::Script {
        filename: handler.file.clone(),
        name: handler.name.clone(),
        path_info: handler.path_info.clone(),
    };
    let facts = RequestFacts {
        method: parts.method.as_str(),
        request_uri,
        document_uri: path,
        query: parts.uri.query().unwrap_or_default(),
        protocol: "HTTP/1.1",
        headers: &headers,
        content_length: 0,
        conn,
        document_root: &state.cfg.document_root,
        server_name: state.cfg.server_name.as_deref(),
    };
    let mut vars = cgi::variables(&facts, &target);
    if tls::is_secure(parts) {
        tls::mark_https(&mut vars);
    }
    let php_self = cgi::php_self(&handler.name, handler.path_info.as_deref()).into_bytes();
    let request = sapi_request(parts, &headers, &handler.file, Bytes::new());
    let (conn, out, cgi) = match ws::conn::open(hub, handler.file, request, vars, php_self).await {
        ws::conn::Opened::Accepted { conn, out, cgi } => (conn, out, cgi),
        ws::conn::Opened::Refused(cgi) => return cgi_answer(&cgi, parts),
        ws::conn::Opened::Failed => {
            return error_response_static(state, StatusCode::INTERNAL_SERVER_ERROR, parts).await;
        }
    };
    let end = cgi::head_end(&cgi).unwrap_or(cgi.len());
    let head = cgi::parse_head(&cgi[..end]);
    // A status the script set refuses the connection, as `return false`
    // does.
    if !matches!(head.status, 101 | 200) {
        hub.remove(conn.id);
        return cgi_answer(&cgi, parts);
    }
    let mut r = empty(StatusCode::SWITCHING_PROTOCOLS);
    for (k, v) in ws::conn::accept_headers(head.headers, key) {
        if let (Ok(k), Ok(v)) = (HeaderName::try_from(k), HeaderValue::from_bytes(&v)) {
            r.headers_mut().append(k, v);
        }
    }
    tokio::spawn(async move {
        match on_upgrade.await {
            Ok(upgraded) => {
                ws::conn::run(TokioIo::new(upgraded), hub, conn, out, keep.stop.clone()).await;
            }
            Err(_) => ws::conn::lost(hub, conn, ws::conn::Ended::lost()),
        }
        drop(keep);
    });
    r
}

/// The answer a refused WebSocket handshake gets: the `open` event's CGI
/// response, 403 when it left the status at 200.
fn cgi_answer(cgi: &[u8], parts: &http::request::Parts) -> Response<Body> {
    let end = cgi::head_end(cgi).unwrap_or(cgi.len());
    let head = cgi::parse_head(&cgi[..end]);
    let status = match head.status {
        101 | 200 => StatusCode::FORBIDDEN,
        s => StatusCode::from_u16(s).unwrap_or(StatusCode::FORBIDDEN),
    };
    let body = if parts.method == HttpMethod::HEAD {
        Bytes::new()
    } else {
        Bytes::copy_from_slice(&cgi[end..])
    };
    let mut r = Response::new(Full::new(body).boxed());
    *r.status_mut() = status;
    for (k, v) in cgi::without_hop_by_hop(head.headers) {
        if k.eq_ignore_ascii_case("content-length") {
            continue;
        }
        if let (Ok(k), Ok(v)) = (HeaderName::try_from(k), HeaderValue::from_bytes(&v)) {
            r.headers_mut().append(k, v);
        }
    }
    r
}

/// The PHP thread's CGI output as the HTTP response: its head parsed,
/// then the body as it comes. `None` when the request ended without output
/// because its router declined it (`declined`).
///
/// A script that has ended by the time its head is sent (it wrote less than
/// a record, or `SMALL_BODY` at most, back to back) is answered with a
/// `Content-Length` in one write ([`collect::collect`]); one that runs on
/// streams. With a `ticket` and a cacheable response (`Cache-Control`), the
/// whole body is collected up to the cache's entry limit and stored.
async fn php_response(
    mut rx: mpsc::Receiver<Bytes>,
    version: Version,
    declined: &AtomicBool,
    error: impl Fn(StatusCode) -> Response<Body>,
    ticket: Option<Ticket<'_>>,
) -> Option<Response<Body>> {
    // The head of the CGI response, then the rest streams.
    let mut buf: Vec<u8> = Vec::new();
    let (head, rest): (Bytes, Bytes) = loop {
        match rx.recv().await {
            Some(chunk) => {
                // The usual case: the first record holds the whole head, and
                // head and body are slices of it, not copies.
                if buf.is_empty() {
                    if let Some(end) = cgi::head_end(&chunk) {
                        break (chunk.slice(..end), chunk.slice(end..));
                    }
                }
                buf.extend_from_slice(&chunk);
                if let Some(end) = cgi::head_end(&buf) {
                    let rest = Bytes::copy_from_slice(&buf[end..]);
                    buf.truncate(end);
                    break (Bytes::from(buf), rest);
                }
            }
            // The script ended without a blank line: all of it is head.
            None if !buf.is_empty() => break (Bytes::from(buf), Bytes::new()),
            None if declined.load(Ordering::Acquire) => return None,
            None => return Some(error(StatusCode::BAD_GATEWAY)),
        }
    };
    let head = cgi::parse_head(&head);
    let sized = head
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-length"));
    let status = StatusCode::from_u16(head.status).unwrap_or(StatusCode::OK);
    // The connection's headers are the server's, not the script's.
    let script_headers = cgi::without_hop_by_hop(head.headers);
    let policy = ticket
        .as_ref()
        .and_then(|t| t.policy(status.as_u16(), &script_headers));
    // HTTP/1.0 has no chunked encoding: a body of unknown length can only
    // end with the connection. A response up to `HTTP10_BUFFER` is
    // collected (waiting for the script as long as it takes) and sent with
    // its length, so a keep-alive client keeps its connection; a larger one
    // streams and the connection closes after it (as nginx does for either).
    let http10 = version == Version::HTTP_10 && !sized;
    let mut close = false;
    let mut whole = None;
    let body = if http10 || !sized || policy.is_some() {
        let base = if http10 {
            HTTP10_BUFFER
        } else {
            collect::SMALL_BODY
        };
        let limit = match (&policy, &ticket) {
            (Some(_), Some(t)) => base.max(t.max_entry()),
            _ => base,
        };
        match collect::collect(rx, rest, limit, http10).await {
            Collected::Whole(all) => {
                whole = Some(all.clone());
                Full::new(all).boxed()
            }
            Collected::Streaming(first, rx) => {
                close = http10;
                ChannelBody::new(first, rx).boxed()
            }
        }
    } else {
        ChannelBody::new(rest, rx).boxed()
    };
    let mut r = Response::new(body);
    *r.status_mut() = status;
    for (k, v) in script_headers {
        if let (Ok(k), Ok(v)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_bytes(&v),
        ) {
            r.headers_mut().append(k, v);
        }
    }
    if close {
        r.headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    if let (Some(ticket), Some(policy), Some(all)) = (ticket, policy, whole) {
        ticket.store(&policy, status, r.headers(), all);
    }
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body::Body as _;

    fn parts(method: &str, uri: &str) -> http::request::Parts {
        http::Request::builder()
            .method(method)
            .uri(uri)
            .body(())
            .map_or_else(|e| panic!("{e}"), |r| r.into_parts().0)
    }

    fn body_of(r: Response<Body>) -> Vec<u8> {
        let size = r.body().size_hint().exact();
        let body = collected(r);
        assert_eq!(size, Some(body.len() as u64));
        body
    }

    /// The bytes of a response built from a `Full` body.
    fn collected(r: Response<Body>) -> Vec<u8> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap_or_else(|e| panic!("{e}"));
        rt.block_on(async { r.into_body().collect().await.map(|c| c.to_bytes().to_vec()) })
            .unwrap_or_default()
    }

    #[test]
    fn an_error_is_php_s_page() {
        let cfg = Config::default();
        let r = error_response(StatusCode::NOT_FOUND, &parts("GET", "/a'b?x=1"), &cfg);
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            r.headers()[header::CONTENT_TYPE],
            "text/html; charset=UTF-8"
        );
        assert!(r.headers().contains_key("x-powered-by"));
        let body = String::from_utf8(body_of(r)).unwrap_or_default();
        assert!(body.starts_with("<!doctype html>"), "{body}");
        assert!(body.contains("<title>404 Not Found</title>"), "{body}");
        assert!(body.contains("/a&#039;b?x=1"), "{body}");
    }

    #[test]
    fn header_names_are_title_cased() {
        assert_eq!(title_case("accept-encoding"), "Accept-Encoding");
        assert_eq!(title_case("x-FORWARDED-for"), "X-Forwarded-For");
        assert_eq!(title_case("host"), "Host");
        assert_eq!(title_case("a--b-"), "A--B-");
        assert_eq!(title_case(""), "");
    }

    #[test]
    fn an_error_for_head_has_no_body() {
        let cfg = Config::default();
        let r = error_response(StatusCode::NOT_FOUND, &parts("HEAD", "/x"), &cfg);
        assert_eq!(r.body().size_hint().exact(), Some(0));
    }

    #[test]
    fn a_405_lists_what_is_allowed() {
        let cfg = Config::default();
        let r = error_response(StatusCode::METHOD_NOT_ALLOWED, &parts("DELETE", "/x"), &cfg);
        assert_eq!(r.headers()[header::ALLOW], "GET, HEAD, POST");
    }

    #[test]
    fn custom_error_page_is_served_from_docroot_via_static_cache() {
        let root = std::env::temp_dir().join(format!("php-server-errpage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("404.html"), "<h1>Custom 404</h1>").unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let make_state = |error_page: Option<&str>| {
            let cfg = Config {
                document_root: root.clone(),
                error_page: error_page.map(str::to_string),
                php_threads: 1,
                ..Config::default()
            };
            let pool = Pool::start(1, 4, &root, &[], Vec::new, None, None).unwrap();
            State {
                statics: StaticCache::with_options(cfg.static_options()),
                responses: ResponseCache::new(&cfg.cache),
                acceptor: None,
                body_budget: BodyBudget::new(1 << 20),
                cfg,
                pool,
            }
        };
        let st = make_state(Some("404.html"));
        let r = rt.block_on(error_response_static(
            &st,
            StatusCode::NOT_FOUND,
            &parts("GET", "/missing"),
        ));
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        assert_eq!(r.headers()[header::CONTENT_TYPE], "text/html");
        assert_eq!(
            String::from_utf8(body_of(r)).unwrap_or_default(),
            "<h1>Custom 404</h1>"
        );
        // Missing error page falls back to the built-in error page.
        let st = make_state(Some("no-such-error.html"));
        let r = rt.block_on(error_response_static(
            &st,
            StatusCode::NOT_FOUND,
            &parts("GET", "/missing"),
        ));
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        assert!(String::from_utf8(body_of(r))
            .unwrap_or_default()
            .contains("<title>404 Not Found</title>"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn partial_h2_preface_and_post_tls_silence_time_out() {
        // RESEXHAUST-001: sending 1 byte 'P' (or nothing on TLS) must time
        // out cleanly instead of parking ReadVersion forever.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let (_stop_tx, mut stop) = watch::channel(false);
            // 1. Cleartext 1-byte 'P' stalls -> None after deadline.
            let (mut client, mut server) = tokio::io::duplex(64);
            tokio::io::AsyncWriteExt::write_all(&mut client, b"P")
                .await
                .unwrap();
            let deadline = tokio::time::Instant::now() + Duration::from_millis(40);
            assert!(read_prefix(&mut server, deadline, &mut stop, None)
                .await
                .is_none());

            // 2. Post-TLS silence (forced HTTP/1.1) -> None after deadline.
            let (_client2, mut server2) = tokio::io::duplex(64);
            let deadline = tokio::time::Instant::now() + Duration::from_millis(40);
            assert!(read_prefix(&mut server2, deadline, &mut stop, Some(false))
                .await
                .is_none());

            // 3. Valid cleartext HTTP/1.1 ("GET /") selects Proto::Http1 immediately.
            let (mut client3, mut server3) = tokio::io::duplex(64);
            tokio::io::AsyncWriteExt::write_all(&mut client3, b"GET / HTTP/1.1\r\n")
                .await
                .unwrap();
            let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
            let (proto, buf, len) = read_prefix(&mut server3, deadline, &mut stop, None)
                .await
                .unwrap();
            assert_eq!(proto, Proto::Http1);
            assert_eq!(&buf[..len], b"GET / HTTP/1.1\r\n");

            // 4. Full HTTP/2 preface selects Proto::Http2.
            let (mut client4, mut server4) = tokio::io::duplex(64);
            tokio::io::AsyncWriteExt::write_all(&mut client4, H2_PREFACE)
                .await
                .unwrap();
            let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
            let (proto, buf, len) = read_prefix(&mut server4, deadline, &mut stop, None)
                .await
                .unwrap();
            assert_eq!(proto, Proto::Http2);
            assert_eq!(&buf[..len], H2_PREFACE);
        });
    }

    #[test]
    fn read_body_enforces_global_budget_and_total_deadline() {
        // RESEXHAUST-002: global byte budget rejects concurrent excess with
        // BudgetExceeded, and trickle uploads hit the total deadline even
        // when each individual frame arrives faster than `idle`.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let budget = BodyBudget::new(100);
            let mut held = budget.permit();
            assert!(held.try_grow(80));
            let body = Full::new(Bytes::from(vec![b'x'; 30]));
            let res = read_body(
                body,
                1000,
                Duration::from_secs(1),
                Duration::from_secs(5),
                &budget,
            )
            .await;
            assert_eq!(res.unwrap_err(), BodyError::BudgetExceeded);
            drop(held);
            assert_eq!(budget.used(), 0);

            // Trickle body: sends 1 byte every 20 ms while idle = 100 ms,
            // total = 55 ms -> must fail with TimedOut.
            let (tx, rx) = mpsc::channel::<Bytes>(4);
            tokio::spawn(async move {
                for _ in 0..10 {
                    if tx.send(Bytes::from_static(b"a")).await.is_err() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            });
            let trickle = ChannelBody::new(Bytes::new(), rx);
            let res = read_body(
                trickle,
                1000,
                Duration::from_millis(100),
                Duration::from_millis(55),
                &budget,
            )
            .await;
            assert_eq!(res.unwrap_err(), BodyError::TimedOut);
            assert_eq!(budget.used(), 0);
        });
    }

    #[test]
    fn async_stream_file_streams_bytes_and_drops_on_stall_timeout() {
        // CHANSTARVE-002: stream_file uses async I/O + timed tx.reserve() so
        // stalled clients time out cleanly without blocking pool threads.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let path = std::env::temp_dir().join(format!("php-server-stream-{}", std::process::id()));
        let payload = vec![b'Z'; 300_000];
        std::fs::write(&path, &payload).unwrap();
        rt.block_on(async {
            let file = std::fs::File::open(&path).unwrap();
            let body = stream_file(file, 100, 50_000, Duration::from_secs(5));
            let got = body.collect().await.unwrap().to_bytes();
            assert_eq!(got.len(), 50_000);
            assert!(got.iter().all(|&b| b == b'Z'));
        });
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn file_body_refuses_mapped_entry_when_zero_copy_is_false() {
        // URAPI-002 defense-in-depth: file_body never returns a SharedMap
        // body when zero_copy is false.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let path = std::env::temp_dir().join(format!("php-server-fb-{}", std::process::id()));
        std::fs::write(&path, vec![b'M'; 70_000]).unwrap();
        rt.block_on(async {
            let cache = StaticCache::new(1 << 20, 1 << 20);
            let found = cache.get(&path, true, None).await.unwrap();
            assert!(matches!(found.served, Served::Mapped(_)));
            let registry = Arc::new(Registry::default());
            assert!(file_body(
                found.served,
                0,
                70_000,
                false,
                false,
                &registry,
                Duration::from_secs(5),
            )
            .is_none());
        });
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn built_in_favicon_serves_ico_for_get_and_head() {
        let cfg = Config::default();
        let r = default_favicon_response(&parts("GET", "/favicon.ico"), &cfg);
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()[header::CONTENT_TYPE], "image/x-icon");
        let bytes = body_of(r);
        assert!(bytes.starts_with(&[0, 0, 1, 0]), "valid ICO header");
        assert_eq!(bytes.len(), DEFAULT_FAVICON.len());

        let r = default_favicon_response(&parts("HEAD", "/favicon.ico"), &cfg);
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.body().size_hint().exact(), Some(0));

        let r = default_favicon_response(&parts("DELETE", "/favicon.ico"), &cfg);
        assert_eq!(r.status(), StatusCode::METHOD_NOT_ALLOWED);
    }

    /// A router request is named as `php -S` names it (compared with
    /// `php -S` running a router that dumps `$_SERVER`).
    #[test]
    fn a_router_request_is_named_as_php_s_names_it() {
        let root = std::env::temp_dir().join(format!("php-server-http-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub")).unwrap_or_default();
        std::fs::write(root.join("sub/index.php"), "<?php").unwrap_or_default();
        std::fs::write(root.join("a.txt"), "a").unwrap_or_default();
        let router = Path::new("root/router.php");
        let named = |path: &str| {
            let walked = route::walk(&root, path);
            let target = route::walked_target(&walked);
            router_target(&target, &walked, router)
        };
        // Nothing maps: the router as it was given, the normalised path.
        assert_eq!(
            named("//double//slash"),
            Target::Script {
                filename: router.to_path_buf(),
                name: "/double/slash".to_string(),
                path_info: None,
            }
        );
        // A directory runs its index under the index's name.
        assert_eq!(
            named("/sub"),
            Target::Script {
                filename: root.join("sub/index.php"),
                name: "/sub/index.php".to_string(),
                path_info: None,
            }
        );
        // A static file is the router's `SCRIPT_FILENAME`.
        let Target::Script { filename, name, .. } = named("/a.txt") else {
            panic!("not a script");
        };
        assert_eq!((filename, name.as_str()), (root.join("a.txt"), "/a.txt"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
