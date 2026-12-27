// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A single-process PHP application server ([`SERVER_PLAN.md`]): the
//! network side runs on tokio and hyper, PHP runs on threads of its own
//! with one VM each, and nothing sits between them but a bounded queue.
//!
//! ```text
//!  network threads (tokio)                      PHP threads (std)
//!  accept → HTTP/1.1, HTTP/2 (hyper)
//!   ├─ static file: served here (statics)
//!   └─ PHP request → bounded queue ─────────────→ take a request, run it,
//!        503 when full                               stream the output back,
//!      ← response headers, body chunks ←──────────  request_reset, next
//! ```
//!
//! A PHP thread runs a request as our php-fpm runs one behind nginx: the
//! CGI SAPI's request path of `php-cli-server` with the variables nginx's
//! `fastcgi_params` give ([`cgi`]), its output a CGI response the network
//! side turns into the HTTP response ([`cgi::parse_head`]).
//!
//! The network side also has: a listener per network thread with
//! `SO_REUSEPORT` ([`listener`]), responses of PHP scripts that finished
//! before their head went out sent with a `Content-Length` in one write
//! ([`collect`]), HTTP/1 and HTTP/2 tuning flags ([`tuning`]), a response
//! cache in the network threads for what PHP marks cacheable ([`cache`]),
//! and TLS with rustls behind the `tls` feature ([`tls`]).
//!
//! What this first cut has and has not, against the plan's steps:
//! - Step 2 (skeleton): listeners, routing with an index page,
//!   `PATH_INFO`, request bodies, streamed responses, keep-alive (hyper),
//!   503 with `Retry-After`, a request-body idle timeout (`--body-timeout`,
//!   408), hop-by-hop headers dropped from responses. Not yet: unix
//!   sockets, uploads beyond the body limit, `request_terminate_timeout`,
//!   config reload, php.ini. SIGINT and SIGTERM shut down gracefully
//!   (`--grace`).
//! - `php -S` router script handling (`--router SCRIPT`): runs the router
//!   script for every request; its `return false` serves the static file, or
//!   runs the PHP script, as `php -S` does.
//! - Step 3 (static files): an in-memory cache validated by size and
//!   modification time, `ETag`, `Last-Modified`, the preconditions of
//!   RFC 9110 (`If-Match`, `If-Unmodified-Since`: 412; `If-None-Match`,
//!   `If-Modified-Since`: 304), `Range` and `If-Range` ([`range`]); errors
//!   are `php -S`'s HTML pages. An inotify watcher ([`inotify`]) drops
//!   changed files from the cache so a hit needs no `stat`; large files keep
//!   their mapping for `sendfile`; `.br`/`.zst`/`.gz` siblings and on-the-fly
//!   gzip follow `Accept-Encoding`; `Cache-Control`/`Expires` come from
//!   config rules. Not yet: multiple ranges.
//! - Step 1 (a VM per thread) is done by the engine's per-thread state:
//!   `--php-threads N` (default: available CPUs) runs N PHP threads, one VM and
//!   allocator each, on one bounded queue (default 512; [`config::Config::php_threads`]).
//! - Step 6 (WebSockets, [`ws`]): an upgrade request runs the handler file
//!   its path maps to under `--ws-root` (default: the document root's `ws`
//!   directory); its `open`, `message` and `close` events run on PHP
//!   threads of their own, per event or persistent as the file says, and
//!   any PHP code of the server can send to a connection or a room. Not
//!   yet: permessage-deflate, WebSockets over HTTP/2 (RFC 8441), Socket.IO.
//!
//! [`SERVER_PLAN.md`]: https://github.com/FerricPHP/FerricPHP/blob/master/crates/servers/single-process/SERVER_PLAN.md

pub mod body;
pub mod cache;
pub mod cgi;
pub mod collect;
pub mod config;
pub mod http;
pub mod idle;
pub mod inotify;
pub mod listener;
pub mod php;
pub mod range;
pub mod route;
pub mod script;
pub mod sendfile;
pub mod statics;
pub mod tls;
pub mod tuning;
pub mod user;
pub mod ws;

pub use php_cli_server::ExtensionFactory;

/// The server's entry point: parses `args` (without the program name),
/// starts the PHP threads (module startup first, as php-fpm does before it
/// serves), then serves until interrupted. Returns the exit status.
pub fn main(args: &[std::ffi::OsString], extensions: ExtensionFactory) -> i32 {
    let cfg = match config::Config::from_args(args) {
        Ok(config::Parsed::Run(cfg)) => cfg,
        Ok(config::Parsed::Help) => {
            print!("{}", config::usage());
            return 0;
        }
        Err(e) => {
            eprintln!("php-server: {e}\n\n{}", config::usage());
            return 64;
        }
    };
    http::run(cfg, extensions)
}
