// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The network side: a tokio runtime accepting connections, hyper serving
//! HTTP/1.1 and HTTP/2 (cleartext, both detected per connection) on them,
//! static files answered here, PHP requests queued for the PHP threads and
//! their output streamed back.

use crate::body::ChannelBody;
use crate::cgi::{self, RequestFacts};
use crate::config::Config;
use crate::php::{Job, Pool, Refused, WorkerConfig};
use crate::route::{self, Target};
use crate::sendfile::{self, Registry};
use crate::statics::{Served, StaticCache};
use bytes::Bytes;
use http::{header, HeaderName, HeaderValue, Method as HttpMethod, Response, StatusCode, Version};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use php_cli_server::parser::Method;
use php_cli_server::request::Request;
use php_cli_server::ExtensionFactory;
use std::convert::Infallible;
use std::io::Read;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::signal::unix::{signal, SignalKind};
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
}

/// Starts the PHP threads, then serves on a runtime of
/// `cfg.network_threads` threads until interrupted (Ctrl-C).
pub fn run(cfg: Config, extensions: ExtensionFactory) -> i32 {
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
    ) {
        Ok(pool) => pool,
        Err(e) => {
            eprintln!("php-server: the PHP threads did not start: {e}");
            return 1;
        }
    };
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(cfg.network_threads)
        .thread_name("php-server-net")
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("php-server: {e}");
            return 1;
        }
    };
    let state = Arc::new(State {
        statics: StaticCache::new(cfg.static_max, cfg.static_cache),
        cfg,
        pool,
    });
    rt.block_on(accept_loop(state))
}

async fn accept_loop(state: Arc<State>) -> i32 {
    let listener = match TcpListener::bind(state.cfg.listen).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("php-server: {}: {e}", state.cfg.listen);
            return 1;
        }
    };
    eprintln!(
        "php-server: listening on http://{} (document root {}, {} PHP threads{}, {} network threads)",
        state.cfg.listen,
        state.cfg.document_root.to_string_lossy(),
        state.pool.threads(),
        state.cfg.worker.as_ref().map_or_else(String::new, |w| format!(
            ", worker {}",
            w.to_string_lossy()
        )),
        state.cfg.network_threads,
    );
    let (Ok(mut sigint), Ok(mut sigterm)) = (
        signal(SignalKind::interrupt()),
        signal(SignalKind::terminate()),
    ) else {
        eprintln!("php-server: cannot install the signal handlers");
        return 1;
    };
    // `stop` tells the connections to finish their request and close; a
    // connection holds a clone of `done` until it ends, so `done_rx` sees
    // the last of them go.
    let (stop_tx, stop_rx) = watch::channel(false);
    let (done_tx, mut done_rx) = mpsc::channel::<()>(1);
    let header_timeout = Duration::from_secs(state.cfg.header_timeout);
    loop {
        let (stream, peer) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("php-server: accept: {e}");
                    // A descriptor shortage would otherwise spin.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
            _ = sigint.recv() => break,
            _ = sigterm.recv() => break,
        };
        let local = stream.local_addr().unwrap_or(state.cfg.listen);
        let _ = stream.set_nodelay(true);
        let state = state.clone();
        let mut stop = stop_rx.clone();
        let done = done_tx.clone();
        tokio::spawn(async move {
            let _done = done;
            // The mappings this connection's large files are sent from.
            let registry = Arc::new(Registry::default());
            let io = sendfile::Stream::new(stream, registry.clone());
            let svc =
                service_fn(move |req| handle(state.clone(), registry.clone(), peer, local, req));
            let mut builder = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
            // Body buffers are written as they are (no copy into hyper's
            // buffer), which `sendfile` needs to see them. The timer lets a
            // client that is slow to send its request head be dropped.
            builder
                .http1()
                .timer(TokioTimer::new())
                .header_read_timeout(header_timeout)
                .writev(true);
            builder
                .http2()
                .timer(TokioTimer::new())
                .keep_alive_interval(Some(Duration::from_secs(30)));
            let conn = builder.serve_connection(TokioIo::new(io), svc);
            tokio::pin!(conn);
            tokio::select! {
                _ = conn.as_mut() => return,
                _ = stop.changed() => conn.as_mut().graceful_shutdown(),
            }
            let _ = conn.await;
        });
    }
    eprintln!("php-server: shutting down");
    drop(listener);
    drop(done_tx);
    let _ = stop_tx.send(true);
    let grace = Duration::from_secs(state.cfg.grace);
    tokio::select! {
        drained = tokio::time::timeout(grace, done_rx.recv()) => {
            if drained.is_err() {
                eprintln!("php-server: requests still running after {grace:?}; stopping them");
            }
        }
        _ = sigint.recv() => {}
        _ = sigterm.recv() => {}
    }
    0
}

/// A response with a short text body.
fn simple(status: StatusCode) -> Response<Body> {
    let mut r = Response::new(
        Full::new(Bytes::from(format!(
            "{} {}\n",
            status.as_u16(),
            status.canonical_reason().unwrap_or_default()
        )))
        .boxed(),
    );
    *r.status_mut() = status;
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=UTF-8"),
    );
    r
}

async fn handle(
    state: Arc<State>,
    registry: Arc<Registry>,
    peer: SocketAddr,
    local: SocketAddr,
    req: http::Request<Incoming>,
) -> Result<Response<Body>, Infallible> {
    let Some(path) = route::percent_decode(req.uri().path()) else {
        return Ok(simple(StatusCode::BAD_REQUEST));
    };
    let target = match route::resolve(
        &state.cfg.document_root,
        &path,
        state.cfg.front_controller.as_deref(),
    ) {
        // In worker mode the worker is the front controller: a path that
        // is no file is the application's.
        Target::NotFound if state.cfg.worker.is_some() => Target::Script {
            filename: state.cfg.worker.clone().unwrap_or_default(),
            name: state.cfg.worker_name().unwrap_or_default(),
            path_info: None,
        },
        t => t,
    };
    Ok(match target {
        Target::BadRequest => simple(StatusCode::BAD_REQUEST),
        Target::NotFound => simple(StatusCode::NOT_FOUND),
        Target::Static(file) => serve_static(&state, &registry, &req, &file).await,
        Target::Script { .. } => serve_php(&state, peer, local, &path, target, req).await,
    })
}

async fn serve_static(
    state: &State,
    registry: &Arc<Registry>,
    req: &http::Request<Incoming>,
    file: &Path,
) -> Response<Body> {
    if req.method() != HttpMethod::GET && req.method() != HttpMethod::HEAD {
        let mut r = simple(StatusCode::METHOD_NOT_ALLOWED);
        r.headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
        return r;
    }
    // HTTP/2 frames the body itself: no `sendfile` there.
    let zero_copy = req.version() <= Version::HTTP_11;
    let Some(served) = state.statics.get(file, zero_copy).await else {
        return simple(StatusCode::NOT_FOUND);
    };
    let mime = served.mime();
    let etag = HeaderValue::from_str(served.etag()).ok();
    let not_modified = req
        .headers()
        .get(header::IF_NONE_MATCH)
        .zip(etag.as_ref())
        .is_some_and(|(sent, ours)| sent == ours);
    let mut r = if not_modified {
        let mut r = Response::new(Full::new(Bytes::new()).boxed());
        *r.status_mut() = StatusCode::NOT_MODIFIED;
        r
    } else {
        match served {
            // One write from memory: hyper sends the head and the body
            // together (a vectored write).
            Served::Memory(entry) => Response::new(Full::new(entry.bytes.clone()).boxed()),
            Served::Disk(disk) => {
                let size = disk.size;
                let mut r = if req.method() == HttpMethod::HEAD {
                    Response::new(Full::new(Bytes::new()).boxed())
                } else if zero_copy {
                    match sendfile::mapped(disk.file, size, registry) {
                        Some(body) => Response::new(Full::new(body).boxed()),
                        None => return simple(StatusCode::INTERNAL_SERVER_ERROR),
                    }
                } else {
                    Response::new(stream_file(disk.file, size).boxed())
                };
                r.headers_mut()
                    .insert(header::CONTENT_LENGTH, HeaderValue::from(size));
                r
            }
        }
    };
    r.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    if let Some(etag) = etag {
        r.headers_mut().insert(header::ETAG, etag);
    }
    r
}

/// A file's first `size` bytes, read in `FILE_CHUNK` pieces off the
/// network threads while the client takes the previous ones. A file cut
/// shorter meanwhile ends the body early, and hyper closes the connection
/// (the length was already sent), as nginx does.
fn stream_file(file: std::fs::File, size: u64) -> ChannelBody {
    let (tx, rx) = mpsc::channel::<Bytes>(FILE_CHUNKS);
    tokio::task::spawn_blocking(move || {
        let mut file = file.take(size);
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
    name.split('-')
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or_else(String::new, |f| {
                f.to_ascii_uppercase().to_string() + &c.as_str().to_ascii_lowercase()
            })
        })
        .collect::<Vec<_>>()
        .join("-")
}

async fn serve_php(
    state: &State,
    peer: SocketAddr,
    local: SocketAddr,
    document_uri: &str,
    target: Target,
    req: http::Request<Incoming>,
) -> Response<Body> {
    let Target::Script {
        filename,
        name,
        path_info,
    } = &target
    else {
        return simple(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let (parts, incoming) = req.into_parts();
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
    let content = match Limited::new(incoming, state.cfg.max_body).collect().await {
        Ok(c) => c.to_bytes(),
        Err(e) if e.downcast_ref::<LengthLimitError>().is_some() => {
            return simple(StatusCode::PAYLOAD_TOO_LARGE);
        }
        Err(_) => return simple(StatusCode::BAD_REQUEST),
    };
    let facts = RequestFacts {
        method: parts.method.as_str(),
        request_uri,
        document_uri,
        query,
        protocol,
        headers: &headers,
        content_length: content.len(),
        peer,
        local,
        document_root: &state.cfg.document_root,
    };
    let vars = cgi::variables(&facts, &target);
    let php_self = format!("{name}{}", path_info.as_deref().unwrap_or_default()).into_bytes();
    let request = sapi_request(&parts, &headers, filename, content);
    let (tx, rx) = mpsc::channel::<Bytes>(OUTPUT_CHUNKS);
    let job = Job {
        request,
        vars,
        php_self,
        out: tx,
    };
    match state.pool.submit(job) {
        Ok(()) => {}
        Err(Refused::Busy) => {
            let mut r = simple(StatusCode::SERVICE_UNAVAILABLE);
            r.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            return r;
        }
        Err(Refused::Gone) => return simple(StatusCode::INTERNAL_SERVER_ERROR),
    }
    php_response(rx, parts.version).await
}

/// The PHP thread's CGI output as the HTTP response: its head parsed,
/// then the body as it comes.
async fn php_response(mut rx: mpsc::Receiver<Bytes>, version: Version) -> Response<Body> {
    // The head of the CGI response, then the rest streams.
    let mut buf = Vec::new();
    let (head, rest) = loop {
        match rx.recv().await {
            Some(chunk) => {
                buf.extend_from_slice(&chunk);
                if let Some(end) = cgi::head_end(&buf) {
                    let rest = Bytes::copy_from_slice(&buf[end..]);
                    buf.truncate(end);
                    break (buf, rest);
                }
            }
            // The script ended without a blank line: all of it is head.
            None if !buf.is_empty() => break (buf, Bytes::new()),
            None => return simple(StatusCode::BAD_GATEWAY),
        }
    };
    let head = cgi::parse_head(&head);
    let sized = head
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-length"));
    let mut close = false;
    let body = if version == Version::HTTP_10 && !sized {
        // HTTP/1.0 has no chunked encoding: a body of unknown length can
        // only end with the connection. A response up to `HTTP10_BUFFER`
        // is collected and sent with its length, so a keep-alive client
        // keeps its connection; a larger one streams and the connection
        // closes after it (as nginx does for either).
        let mut all = rest.to_vec();
        loop {
            if all.len() > HTTP10_BUFFER {
                close = true;
                break ChannelBody::new(Bytes::from(all), rx).boxed();
            }
            match rx.recv().await {
                Some(chunk) => all.extend_from_slice(&chunk),
                None => break Full::new(Bytes::from(all)).boxed(),
            }
        }
    } else {
        ChannelBody::new(rest, rx).boxed()
    };
    let mut r = Response::new(body);
    if close {
        r.headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    *r.status_mut() = StatusCode::from_u16(head.status).unwrap_or(StatusCode::OK);
    for (k, v) in head.headers {
        if let (Ok(k), Ok(v)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_bytes(&v),
        ) {
            r.headers_mut().append(k, v);
        }
    }
    r
}
