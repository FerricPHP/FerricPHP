// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The network side: a tokio runtime accepting connections, hyper serving
//! HTTP/1.1 and HTTP/2 (cleartext, both detected per connection) on them,
//! static files answered here, PHP requests queued for the PHP threads and
//! their output streamed back.

use crate::body::ChannelBody;
use crate::cache::{Begin, ResponseCache, Ticket};
use crate::cgi::{self, ConnVars, RequestFacts};
use crate::collect::{self, Collected};
use crate::config::Config;
use crate::listener::{self, Conn, OnConn};
use crate::php::{Job, Pool, Refused, WorkerConfig};
use crate::range::{self, Wanted};
use crate::route::{self, Target};
use crate::sendfile::{self, Registry};
use crate::statics::{Served, StaticCache};
use crate::tls;
use bytes::Bytes;
use http::{header, HeaderName, HeaderValue, Method as HttpMethod, Response, StatusCode, Version};
use http_body::Body as _;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use php_cli_server::parser::Method;
use php_cli_server::request::Request;
use php_cli_server::ExtensionFactory;
use std::convert::Infallible;
use std::io::{Read, Seek, SeekFrom};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, watch};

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
}

/// Starts the PHP threads, then serves on `cfg.network_threads` network
/// threads (a listener each, with `SO_REUSEPORT`) until interrupted.
pub fn run(cfg: Config, extensions: ExtensionFactory) -> i32 {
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
    let worker = cfg.worker.as_ref().map(|script| WorkerConfig {
        script_name: cfg.worker_name().unwrap_or_default(),
        script: script.clone(),
        max_requests: cfg.max_requests,
    });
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
    let plan = listener::Plan {
        addr: cfg.listen,
        threads: cfg.network_threads,
        net: cfg.net.clone(),
        grace: Duration::from_secs(cfg.grace),
    };
    let banner = format!(
        "php-server: listening on {}://{} (document root {}, {} PHP threads{}{}, {} network threads{}{})",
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
    );
    let state = Arc::new(State {
        statics: StaticCache::with_options(cfg.static_options()),
        responses: ResponseCache::new(&cfg.cache),
        acceptor,
        cfg,
        pool,
    });
    let on_conn: OnConn = Arc::new(move |conn| spawn_conn(&state, conn));
    listener::serve(&plan, &on_conn, &banner)
}

/// Serves an accepted connection on a task of the accepting thread.
fn spawn_conn(state: &Arc<State>, conn: Conn) {
    let state = state.clone();
    tokio::spawn(async move {
        let Conn {
            stream,
            peer,
            local,
            mut stop,
            done,
        } = conn;
        let _done = done;
        match state.acceptor.clone() {
            None => {
                // hyper's protocol detection (HTTP/1 or the HTTP/2 preface)
                // has no timeout of its own: a client that connects and
                // sends nothing would be held for ever. The first byte has
                // the same time as a request head; the connection then runs
                // on its own timeouts.
                let mut first = [0u8; 1];
                let limit = Duration::from_secs(state.cfg.header_timeout);
                let seen = tokio::select! {
                    seen = tokio::time::timeout(limit, stream.peek(&mut first)) => seen,
                    _ = stop.changed() => return,
                };
                if !matches!(seen, Ok(Ok(n)) if n > 0) {
                    return;
                }
                // The mappings this connection's large files are sent from.
                let registry = Arc::new(Registry::default());
                let io = sendfile::Stream::new(stream, registry.clone());
                serve_io(io, state, registry, peer, local, false, stop).await;
            }
            Some(acceptor) => {
                let limit = Duration::from_secs(state.cfg.header_timeout);
                let Ok(Ok(io)) = tokio::time::timeout(limit, acceptor.accept(stream)).await else {
                    return;
                };
                // Files go through the TLS stream: no `sendfile`.
                let registry = Arc::new(Registry::default());
                serve_io(io, state, registry, peer, local, true, stop).await;
            }
        }
    });
}

/// Serves HTTP/1.1 or HTTP/2 (detected from the first bytes) on `io` until
/// it closes, or until `stop` when the request in flight has finished.
async fn serve_io<I>(
    io: I,
    state: Arc<State>,
    registry: Arc<Registry>,
    peer: SocketAddr,
    local: SocketAddr,
    secure: bool,
    mut stop: watch::Receiver<bool>,
) where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let builder = state
        .cfg
        .tuning
        .builder(Duration::from_secs(state.cfg.header_timeout));
    let conn_vars = Arc::new(ConnVars::new(peer, local));
    let svc = hyper::service::service_fn(move |mut req: http::Request<Incoming>| {
        if secure {
            req.extensions_mut().insert(tls::Secure);
        }
        handle(state.clone(), registry.clone(), conn_vars.clone(), req)
    });
    let conn = builder.serve_connection(TokioIo::new(io), svc);
    tokio::pin!(conn);
    tokio::select! {
        _ = conn.as_mut() => return,
        _ = stop.changed() => conn.as_mut().graceful_shutdown(),
    }
    let _ = conn.await;
}

/// The error response for `status`: if `--error-page` names a static file
/// under the document root that exists, serves that file with `status`;
/// otherwise sends the HTML page `php -S` sends
/// (`php_cli_server_send_error_page`), with its `Content-Type` and
/// `X-Powered-By`, and `Allow` on a 405. A HEAD request gets the head only.
fn error_response(status: StatusCode, req: &http::request::Parts, cfg: &Config) -> Response<Body> {
    if let Some(rel) = cfg.error_page.as_deref() {
        if !route::is_php(rel) {
            let file = cfg.document_root.join(rel);
            if let Ok(bytes) = std::fs::read(&file) {
                let len = bytes.len() as u64;
                let body = if req.method == HttpMethod::HEAD {
                    Bytes::new()
                } else {
                    Bytes::from(bytes)
                };
                let mut r = Response::new(Full::new(body).boxed());
                *r.status_mut() = status;
                let h = r.headers_mut();
                h.insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static(crate::statics::mime_of(&file)),
                );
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

/// Async error helper that also executes a `.php` `--error-page` script when
/// configured, preserving the error `status` unless PHP overrides it.
async fn error_response_async(
    state: &State,
    conn: &ConnVars,
    status: StatusCode,
    req: &http::request::Parts,
    incoming: Option<Incoming>,
) -> Response<Body> {
    if let (Some(rel), Some(incoming)) = (state.cfg.error_page.as_deref(), incoming) {
        if route::is_php(rel) {
            let file = state.cfg.document_root.join(rel);
            if file.is_file() {
                let target = Target::Script {
                    filename: file,
                    name: format!("/{rel}"),
                    path_info: None,
                };
                let call = Call {
                    conn,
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
    error_response(status, req, &state.cfg)
}

/// Built-in FerricPHP `/favicon.ico` served when the document root has none.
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

/// The `Allow` of a 405 for a static file: static files allow GET, HEAD and
/// POST, refusing DELETE, PUT and PATCH.
const fn allow_header() -> &'static str {
    "GET, HEAD, POST"
}

/// What a request is dispatched with.
struct Call<'a> {
    conn: &'a ConnVars,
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

async fn handle(
    state: Arc<State>,
    registry: Arc<Registry>,
    conn: Arc<ConnVars>,
    req: http::Request<Incoming>,
) -> Result<Response<Body>, Infallible> {
    let (parts, incoming) = req.into_parts();
    if parts.method.as_str() == "PURGE" {
        let secure = tls::is_secure(&parts);
        if let Begin::Answer(r) = state.responses.begin(&parts, conn.peer(), secure) {
            return Ok(r);
        }
    }
    let Some(path) = route::percent_decode(parts.uri.path()) else {
        return Ok(
            error_response_async(&state, &conn, StatusCode::BAD_REQUEST, &parts, Some(incoming))
                .await,
        );
    };
    // With `--router`, resolve as `php -S` does; otherwise resolve directly
    // with the zero-stat static cache fast path and `--index-page` / `--index-files`.
    let walked = state
        .cfg
        .router
        .is_some()
        .then(|| route::walk(&state.cfg.document_root, parts.uri.path()));
    let target = match &walked {
        Some(w) => route::walked_target(w),
        None => route::resolve_with(
            &state.cfg.document_root,
            &path,
            state.cfg.index_page.as_deref(),
            &state.cfg.index_files,
            |file| state.statics.is_fresh_file(file),
        ),
    };
    let target = match target {
        // In worker mode the worker is the index script: a path that
        // is no file is the application's.
        Target::NotFound if state.cfg.worker.is_some() => Target::Script {
            filename: state.cfg.worker.clone().unwrap_or_default(),
            name: state.cfg.worker_name().unwrap_or_default(),
            path_info: None,
        },
        t => t,
    };
    if let (Some(router), Some(walked)) = (state.cfg.router_arg.as_ref(), &walked) {
        // The router runs for every request, whatever the path maps to.
        if target == Target::BadRequest {
            return Ok(error_response_async(
                &state,
                &conn,
                StatusCode::BAD_REQUEST,
                &parts,
                Some(incoming),
            )
            .await);
        }
        let script = router_target(&target, walked, router);
        let call = Call {
            conn: &conn,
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
            (None, _) => error_response_async(&state, &conn, StatusCode::NOT_FOUND, &parts, None).await,
        });
    }
    // Serve the built-in FerricPHP favicon if `/favicon.ico` is not present in
    // the document root (even when `--index-page` would otherwise catch it).
    if path == "/favicon.ico" && !matches!(target, Target::Static(_)) {
        return Ok(default_favicon_response(&parts, &state.cfg));
    }
    Ok(match target {
        Target::BadRequest => {
            error_response_async(&state, &conn, StatusCode::BAD_REQUEST, &parts, Some(incoming))
                .await
        }
        Target::NotFound => {
            error_response_async(&state, &conn, StatusCode::NOT_FOUND, &parts, Some(incoming))
                .await
        }
        Target::Static(file) => serve_static(&state, &registry, &parts, &file).await,
        Target::Script { .. } => {
            let call = Call {
                conn: &conn,
                document_uri: &path,
                target: &target,
                is_static: false,
            };
            serve_php(&state, &call, &parts, incoming)
                .await
                .unwrap_or_else(|| {
                    error_response(StatusCode::INTERNAL_SERVER_ERROR, &parts, &state.cfg)
                })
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
        Served::Mapped(_) if head_only || len == 0 => Full::new(Bytes::new()).boxed(),
        Served::Mapped(entry) => Full::new(entry.mapped_body(registry)?.slice(span)).boxed(),
        Served::Disk(_) if head_only || len == 0 => Full::new(Bytes::new()).boxed(),
        Served::Disk(disk) if zero_copy => {
            // The whole file is mapped; the part is a slice of the mapping,
            // which the connection sends from the same offset.
            let size = disk.size;
            Full::new(sendfile::mapped(disk.file, size, registry)?.slice(span)).boxed()
        }
        Served::Disk(disk) => stream_file(disk.file, start, len).boxed(),
    })
}

async fn serve_static(
    state: &State,
    registry: &Arc<Registry>,
    req: &http::request::Parts,
    file: &Path,
) -> Response<Body> {
    let get_like = req.method == HttpMethod::GET || req.method == HttpMethod::HEAD;
    // Refuse DELETE, PUT and PATCH on static files; serve GET, HEAD, POST.
    let allowed = !matches!(req.method.as_str(), "DELETE" | "PUT" | "PATCH");
    if !allowed {
        return error_response(StatusCode::METHOD_NOT_ALLOWED, req, &state.cfg);
    }
    // HTTP/2 frames the body itself, and TLS encrypts it: no `sendfile`.
    let zero_copy = req.version <= Version::HTTP_11 && !tls::is_secure(req);
    let accept_encoding = req
        .headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok());
    let Some(found) = state.statics.get(file, zero_copy, accept_encoding).await else {
        return error_response(StatusCode::NOT_FOUND, req, &state.cfg);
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
        return error_response(StatusCode::PRECONDITION_FAILED, req, &state.cfg);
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
            let Some(body) = file_body(served, start, len, head_only, zero_copy, registry) else {
                return error_response(StatusCode::INTERNAL_SERVER_ERROR, req, &state.cfg);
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

/// `len` bytes of a file from `start`, read in `FILE_CHUNK` pieces off the
/// network threads while the client takes the previous ones. A file cut
/// shorter meanwhile ends the body early, and hyper closes the connection
/// (the length was already sent), as nginx does.
fn stream_file(mut file: std::fs::File, start: u64, len: u64) -> ChannelBody {
    let (tx, rx) = mpsc::channel::<Bytes>(FILE_CHUNKS);
    tokio::task::spawn_blocking(move || {
        if start > 0 && file.seek(SeekFrom::Start(start)).is_err() {
            return;
        }
        let mut file = file.take(len);
        loop {
            let mut buf = Vec::with_capacity(FILE_CHUNK);
            match (&mut file).take(FILE_CHUNK as u64).read_to_end(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    if tx.blocking_send(Bytes::from(buf)).is_err() {
                        return;
                    }
                }
            }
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
enum BodyError {
    /// More than `--max-body`: 413.
    TooLarge,
    /// The client sent nothing for `--body-timeout`: 408.
    TimedOut,
    /// The connection failed or the body was malformed: 400.
    Failed,
}

/// Reads a request's body of at most `max` bytes, giving up when the client
/// sends nothing for `idle` (a slow upload that keeps sending is not cut).
async fn read_body(mut incoming: Incoming, max: usize, idle: Duration) -> Result<Bytes, BodyError> {
    // A request without a body (every GET): no timer, no frame to wait for.
    if incoming.is_end_stream() {
        return Ok(Bytes::new());
    }
    if incoming.size_hint().lower() > max as u64 {
        return Err(BodyError::TooLarge);
    }
    let mut buf: Vec<u8> = Vec::new();
    loop {
        match tokio::time::timeout(idle, incoming.frame()).await {
            Err(_) => return Err(BodyError::TimedOut),
            Ok(None) => return Ok(Bytes::from(buf)),
            Ok(Some(Err(_))) => return Err(BodyError::Failed),
            Ok(Some(Ok(frame))) => {
                if let Ok(data) = frame.into_data() {
                    if buf.len() + data.len() > max {
                        return Err(BodyError::TooLarge);
                    }
                    buf.extend_from_slice(&data);
                }
            }
        }
    }
}

/// Runs the request on a PHP thread and answers with its output. `None`
/// when a router declined a static request (the caller serves the file).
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
        return Some(error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            parts,
            &state.cfg,
        ));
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
    let content = match read_body(incoming, state.cfg.max_body, idle).await {
        Ok(c) => c,
        Err(BodyError::TooLarge) => return Some(error(StatusCode::PAYLOAD_TOO_LARGE)),
        Err(BodyError::TimedOut) => {
            let mut r = error(StatusCode::REQUEST_TIMEOUT);
            // The rest of the body is still to come: the connection cannot
            // serve another request. (HTTP/2 closes the stream instead.)
            if parts.version <= Version::HTTP_11 {
                r.headers_mut()
                    .insert(header::CONNECTION, HeaderValue::from_static("close"));
            }
            return Some(r);
        }
        Err(BodyError::Failed) => return Some(error(StatusCode::BAD_REQUEST)),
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
        is_static: call.is_static,
        declined: declined.clone(),
    };
    match state.pool.submit(job) {
        Ok(()) => {}
        Err(Refused::Busy) => {
            let mut r = error(StatusCode::SERVICE_UNAVAILABLE);
            r.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            return Some(r);
        }
        Err(Refused::Gone) => return Some(error(StatusCode::INTERNAL_SERVER_ERROR)),
    }
    php_response(rx, parts.version, &declined, error, ticket).await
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

    fn parts(method: &str, uri: &str) -> http::request::Parts {
        http::Request::builder()
            .method(method)
            .uri(uri)
            .body(())
            .map(|r| r.into_parts().0)
            .unwrap_or_else(|e| panic!("{e}"))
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
    fn custom_error_page_is_served_from_docroot() {
        let root =
            std::env::temp_dir().join(format!("php-server-errpage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("404.html"), "<h1>Custom 404</h1>").unwrap();
        let mut cfg = Config {
            document_root: root.clone(),
            error_page: Some("404.html".to_string()),
            ..Config::default()
        };
        let r = error_response(StatusCode::NOT_FOUND, &parts("GET", "/missing"), &cfg);
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        assert_eq!(r.headers()[header::CONTENT_TYPE], "text/html");
        assert_eq!(
            String::from_utf8(body_of(r)).unwrap_or_default(),
            "<h1>Custom 404</h1>"
        );
        // Missing error page falls back to the built-in error page.
        cfg.error_page = Some("no-such-error.html".to_string());
        let r = error_response(StatusCode::NOT_FOUND, &parts("GET", "/missing"), &cfg);
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        assert!(
            String::from_utf8(body_of(r))
                .unwrap_or_default()
                .contains("<title>404 Not Found</title>")
        );
        let _ = std::fs::remove_dir_all(&root);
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
