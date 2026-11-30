// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The network side: a tokio runtime accepting connections, hyper serving
//! HTTP/1.1 and HTTP/2 (cleartext, both detected per connection) on them,
//! static files answered here, PHP requests queued for the PHP threads and
//! their output streamed back.

use crate::body::PhpBody;
use crate::cgi::{self, RequestFacts};
use crate::config::Config;
use crate::php::{Job, Pool, Refused};
use crate::route::{self, Target};
use crate::statics::StaticCache;
use bytes::Bytes;
use http::{header, HeaderName, HeaderValue, Method as HttpMethod, Response, StatusCode, Version};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use php_cli_server::parser::Method;
use php_cli_server::request::Request;
use php_cli_server::ExtensionFactory;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::mpsc;

/// A response body: a buffer or a PHP request's stream.
type Body = BoxBody<Bytes, Infallible>;

/// Chunks of a PHP response that may wait for the client before the PHP
/// thread blocks on the next write.
const OUTPUT_CHUNKS: usize = 16;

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
    // SERVER_PLAN.md step 1 (a VM per thread) is not done: two VMs at once
    // would share the working directory, the environment and the request
    // heap. One PHP thread is correct, only not parallel.
    let threads = 1;
    if cfg.php_threads > threads {
        eprintln!(
            "php-server: {threads} PHP thread (asked for {}): the engine does not run a VM per thread yet",
            cfg.php_threads
        );
    }
    let Some(pool) = Pool::start(threads, cfg.queue, &cfg.document_root, &cfg.ini, extensions)
    else {
        eprintln!("php-server: the PHP threads did not start");
        return 1;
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
        statics: StaticCache::new(cfg.static_max),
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
        "php-server: listening on http://{} (document root {}, {} PHP thread, {} network threads)",
        state.cfg.listen,
        state.cfg.document_root.to_string_lossy(),
        state.pool.threads(),
        state.cfg.network_threads,
    );
    loop {
        let (stream, peer) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("php-server: accept: {e}");
                    continue;
                }
            },
            _ = tokio::signal::ctrl_c() => {
                eprintln!("php-server: shutting down");
                return 0;
            }
        };
        let local = stream.local_addr().unwrap_or(state.cfg.listen);
        let _ = stream.set_nodelay(true);
        let state = state.clone();
        tokio::spawn(async move {
            let svc = service_fn(move |req| handle(state.clone(), peer, local, req));
            let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new())
                .serve_connection(TokioIo::new(stream), svc)
                .await;
        });
    }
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
    peer: SocketAddr,
    local: SocketAddr,
    req: http::Request<Incoming>,
) -> Result<Response<Body>, Infallible> {
    let Some(path) = route::percent_decode(req.uri().path()) else {
        return Ok(simple(StatusCode::BAD_REQUEST));
    };
    let target = route::resolve(
        &state.cfg.document_root,
        &path,
        state.cfg.front_controller.as_deref(),
    );
    Ok(match target {
        Target::BadRequest => simple(StatusCode::BAD_REQUEST),
        Target::NotFound => simple(StatusCode::NOT_FOUND),
        Target::Static(file) => serve_static(&state, &req, &file).await,
        Target::Script { .. } => serve_php(&state, peer, local, &path, target, req).await,
    })
}

async fn serve_static(state: &State, req: &http::Request<Incoming>, file: &Path) -> Response<Body> {
    if req.method() != HttpMethod::GET && req.method() != HttpMethod::HEAD {
        let mut r = simple(StatusCode::METHOD_NOT_ALLOWED);
        r.headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
        return r;
    }
    let Some(entry) = state.statics.get(file).await else {
        return simple(StatusCode::NOT_FOUND);
    };
    let etag = HeaderValue::from_str(&entry.etag).ok();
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
        Response::new(Full::new(entry.bytes.clone()).boxed())
    };
    r.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(entry.mime));
    if let Some(etag) = etag {
        r.headers_mut().insert(header::ETAG, etag);
    }
    r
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
    let headers: Vec<(String, Vec<u8>)> = parts
        .headers
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), v.as_bytes().to_vec()))
        .collect();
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
    let (tx, mut rx) = mpsc::channel::<Bytes>(OUTPUT_CHUNKS);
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
    let mut r = Response::new(PhpBody::new(rest, rx).boxed());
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
