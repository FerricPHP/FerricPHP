# Plan: a single-process PHP application server on tokio

Status: steps 1 to 6 are built, each without what [todo.md](todo.md) lists as not done yet. How to use the server is in [high-performance-server.md](../../../high-performance-server.md) at the top of the repository.

## Goals

1. **One process.** No php-fpm, no nginx, no Apache. Network and PHP run in the same process.
2. **Fast static pages.** Static files never reach PHP.
3. **WebSockets architecturally possible.** No PHP thread ever waits on a socket.
4. **As fast as possible.** Maximum caching and preloading.

The yardsticks are nginx for static files, nginx with C's php-fpm for per-request PHP, and FrankenPHP (C PHP, threads, worker mode) for the single-process design.

## Shape

```
                 one process
 ┌───────────────────────────────────────────────────────────┐
 │ tokio runtime (network threads)                           │
 │   accept → TLS (rustls) → HTTP/1.1, HTTP/2 (hyper)        │
 │   ├─ static file cache: served here, never queued         │
 │   ├─ response cache: served here when fresh               │
 │   ├─ WebSocket connections: owned here                    │
 │   └─ PHP request → bounded queue ──┐                      │
 │                                    ▼                      │
 │ PHP threads (std threads, one VM each, 256 MiB stack)     │
 │   take a request, run it, stream the response back,       │
 │   request_reset, take the next                            │
 └───────────────────────────────────────────────────────────┘
```

- Thread counts scale with the hardware unless the config says otherwise. "Available CPUs" means `std::thread::available_parallelism()`, which honours CPU affinity and cgroup CPU quotas, so containers get the right count.
  - PHP threads: one per available CPU by default, at most `php_memlimit::MAX_THREADS`. `--php-threads N` sets any count.
  - Network threads: one per available CPU by default, each with its own listener (`SO_REUSEPORT`). `--network-threads N` sets any count.
  - Both counts can be set explicitly in the config.
- Each PHP thread owns a `PreparedVm` and stays bound to its own memory-limit heap.
- A request crosses to a PHP thread as a struct: method, URI, headers, peer and TLS details, a body receiver (`php://input` reads block on the PHP thread, which is fine) and a response sender.
- The response sender carries the headers once, then body chunks through a bounded channel. `flush()` sends a chunk, and a slow client slows its own PHP thread only.
- When the queue is full the server answers 503 with `Retry-After`. A per-request time limit plays the part of `request_terminate_timeout`.

## Crates

- **Built on:** `tokio`, `hyper` 1.x with `hyper-util` and `http-body-util`, `rustls` with `tokio-rustls`, `tokio-tungstenite` (WebSockets), `notify` (file watching), `brotli`, `zstd` and `flate2` (compression ahead of time), and `toml` (config).
- **Later, for HTTP/3:** `quinn`, `h3` and `h3-quinn`.
- **Reused from this repo:**
  - `php-cli-server`: `sapi::prepare_vm`, `sapi::run_request`, `RequestCtx`, `mime.rs`.
  - `php-sapi`: `SG(request_info)`.
  - `php-vm`: `Vm::request_reset`.
  - `php-opcache`: the bytecode image from #6.
- **TLS:** the server uses rustls. PHP's own `openssl` extension stays on OpenSSL.
- **New crate:** `crates/<name>`, a library plus a binary, holding the server and its small PHP extension (worker mode and WebSocket functions).

## Suggested steps

Each step ends with a measured "done when". The steps are worked on together, not one after another. Engine changes go through the usual checks (fmt, clippy, affected tests, PHPT, and the acceptance check when hot paths are touched).

### 1. A VM per thread, running at the same time (engine; the critical path)

Today the VM is single-threaded per process. mod_php under a threaded MPM already keeps a VM per Apache thread, but it serialises all requests behind a process-wide mutex. Real concurrency needs:

- **Process-wide OS state**, with C's ZTS behaviour as the model. These are the call sites in the engine today:
  - working directory (11 call sites): a virtual working directory per thread, as TSRM's `virtual_cwd` does, with the file layer resolving relative paths against it;
  - `putenv`/`getenv` (15): a per-thread environment overlay over the process environment;
  - `setlocale` (9): per-thread locales (`uselocale`);
  - `umask` (5): per thread, as in ZTS;
  - pcntl and signals: off in threaded mode, as in C ZTS.
- **Process statics:** 50 files in about 20 crates hold `static` Mutex, Atomic, OnceLock or LazyLock values. Each needs sorting:
  - truly process-wide (config, caches behind a lock): keep;
  - per-request state that leaked into a static: move it to a thread-local.
- **Interrupt flag** (`interrupt.rs`): it is process-wide, and `ExecutionGuard` already counts executing threads. It has to become per thread, or carry which thread it is for, so one request's timeout doesn't interrupt another's.
- **`max_execution_time`:** a timer per thread, as in C ZTS.
- **Memory limit:** `php-memlimit` has one request heap per process today (`bind_to_current_thread`). It needs one heap per PHP thread, as C ZTS has one zend_mm heap per thread. git001's `vm-threads` and `memlimit-fallible` branches are prior work to read first.
- **C libraries with global state:** libxml2's error and parser globals, ICU's default locale, and libmagic.

**Done when:** a stress harness runs Zend/tests and ext/standard scripts on many threads at once (by default one per available CPU, and at least 8), each script repeatedly, and every output matches its single-threaded run, with each thread's `memory_limit` holding. As a side effect, mod_php can drop its mutex under the worker and event MPMs.

### 2. The server skeleton: per-request PHP behind hyper

- Listeners: TCP or a unix socket; TLS through rustls with ALPN (h2 and http/1.1); h2c (plain HTTP/2).
- Routing: a docroot; a static file if one exists; otherwise the index page (`index.php`) or the requested `.php` file; `PATH_INFO` split as nginx's `fastcgi_split_path_info` does.
- `$_SERVER` and the other request globals: the same set and values that our php-fpm gets behind nginx with the stock `fastcgi_params`.
- Body limits (`post_max_size`), uploads, streamed responses, keep-alive, graceful shutdown, and config reload on SIGHUP.

**Done when:**
- A dump of `$_SERVER`, `$_GET`, `$_POST`, `$_FILES`, `$_COOKIE` and `php://input` for about 30 requests (methods, encodings, uploads, path info, TLS) matches our php-fpm behind nginx.
- A framework page renders byte-identically.

### 3. Fast static files

- An in-memory cache keyed by path, holding each file's bytes plus brotli, zstd and gzip variants made in advance (or on first request), and its MIME type, ETag and Last-Modified.
- 304 for `If-None-Match` and `If-Modified-Since`; 206 for `Range`.
- Files up to a size limit live in memory. Larger ones stream from disk, with `sendfile` on plain HTTP.
- A `notify` watcher drops changed files, so no request stats the disk.
- `Cache-Control` and `Expires` rules come from the config.

**Done when:** for small files, requests per second and p99 latency are at least nginx's on the same cores, measured with the same load generator.

### 4. Caching and preloading

1. **opcache on by default**, with `validate_timestamps=0`. The same file watcher invalidates changed scripts, so freshness costs no `stat` per request.
2. **`opcache.preload`** runs at startup: once per PHP thread until shared code lands, then once in total.
3. **A response cache** in the network threads:
   - it honours `Cache-Control` from PHP (`public`, `s-maxage`, `max-age`) and `Vary`;
   - it skips responses with `Set-Cookie`, requests with `Authorization` or a session cookie, and anything other than GET or HEAD;
   - it is a size-bounded LRU with a purge call.
4. **Shared compiled code.**
   - First step: hold the compiled app as one in-memory bytecode image in #6's format, and let each PHP thread decode its own copy. No hot path changes.
   - Then: immutable code behind `Arc`, with the per-thread caches (`fcall_cache`, `rt_cache`, `prop_cache`, `method_cache`, `tape`) moved into side tables, and JIT code shared. This touches hot paths, so it is gated by the acceptance check.

**Done when:** the framework page's requests per second with the response cache off, and then on, are reported against nginx with C's php-fpm and opcache on.

### 5. Worker mode (the framework boots once per thread)

- A worker script boots the app once, then loops on a handler call that receives each request. Between calls, the superglobals, output buffers, headers and per-request INI values are reset. A `max_requests` setting recycles the VM.

**Done when:** the framework page in worker mode is measured against FrankenPHP worker mode, and against per-request mode.

### 6. WebSockets (and server-sent events)

- The HTTP upgrade happens in the network threads (hyper upgrade plus tungstenite), which own every connection. Ping/pong and backpressure stay in Rust.
- A request asking for a WebSocket runs the handler file its path maps to under the handler root (`--ws-root`, by default the document root's `ws` directory), as a page path maps to a script: `/chat` runs `ws/chat.php`, `/orders/42` runs `ws/orders.php` with `PATH_INFO` `/42`. Handler files are never served as pages (404).
- The file returns its handlers (`open`, `message`, `close`). The opening handshake is the `open` event, run as the request it is: `header()` adds to the `101`, `return false` (or an error status) refuses it with the script's answer.
- Two lifetimes, chosen by the file (`'persistent' => true`): per event (each event is a request on a clean VM, opcache keeping the file compiled) or persistent (the file runs once, on the one PHP thread its path picks, and its handlers' state stays for all its connections, as a worker script's does). Each lifetime has its own pool of PHP threads (`--ws-threads`), each started with its first event.
- A connection is pinned to one PHP thread: its events run one at a time, in order. 64 waiting events stop the connection being read.
- PHP gets functions to send to a connection, publish to a room (with exclusions), list a room, keep data per connection and close a connection, from any PHP thread, pages included, through a bounded queue to the network side (`ws/mod.rs` documents them).
- Server-sent events come from the streamed responses of the server skeleton (step 2).
- A demo, `site_demo_ws` at the top of the repository, has a chat (persistent, with rooms), an echo (per event) and an ordinary page that publishes to every chat; `tests/smoke.sh` checks it.
- Not yet: permessage-deflate (tungstenite has none), WebSockets over HTTP/2 (RFC 8441), `drain` and `timer` events, Socket.IO (namespaces mapped to handler files).

**Done when:**
- 10,000 idle connections hold no PHP thread.
- A chat-style broadcast reaches all of them.
- Memory per idle connection is measured.

### 7. Later

HTTP/3 (quinn and h3), automatic TLS certificates (ACME), a Prometheus metrics endpoint, access logs, multiple sites on one server (SNI), and io_uring, if measurements ever show the network side as the bottleneck.

## Measuring

- **Load generator:** `ab` is installed but speaks HTTP/1.0 only. `oha` (Rust) or `wrk` instead.
- **CPU limit:** within the box's 3-CPU limit, run the server on 2 pinned cores and the load generator on 1.
- **Baselines:**
  - nginx (installed) for static files;
  - nginx with C's php-fpm and opcache for per-request PHP;
  - FrankenPHP for the single-process design and worker mode.
- **Reported per run:** requests per second, p50 and p99 latency, memory per PHP thread, and startup time.

## Rough size

| Step | Size | Builds on |
|---|---|---|
| 1. VM per thread | large | — |
| 2. Skeleton | medium | 1 for parallel requests; correct with one PHP thread without it |
| 3. Static files | small | 2 |
| 4. Caching and preloading | items 1–3 small; shared code large | 2 |
| 5. Worker mode | medium | 2 |
| 6. WebSockets | medium | 5 |
| 7. Later | as needed | — |

Status of step 1: the engine keeps its per-thread state (cwd, environment, locale, umask, interrupt flag, timers and allocator heaps; one shared opcache segment) and the server uses it: `--php-threads N` (default: one per available CPU) runs N PHP threads, each with its own VM, on one bounded queue, with opcache preload per thread and a replacement thread after a panic. Build the binary with `cargo build -p php-cli -p php-shims` (`php-server`). `tests/smoke.sh` runs it with two PHP threads; the stress harness is not written yet (see `todo.md`).

## Considered and not used

| Option | Why not |
|---|---|
| nginx or Apache in front of PHP, the usual path | The goal is one process and no nginx or Apache. They stay supported as before (our php-fpm and mod_php), just not as this server. |
| A Rust front server in front of our php-fpm over FastCGI | Two processes, plus a FastCGI round trip per request. Ferron already does this with no new code, so it remains a deployment option outside this plan. |
| Ferron as the base, with PHP as a module inside it (MIT, Rust, on tokio; it already has static files, caching, compression, HTTP/3 and automatic TLS) | Decided 24 Nov 2026: building directly on tokio, which is far more widely used and known than Ferron. Basing on Ferron would also mean depending on its module interface, whose support for modules kept outside its repo is unconfirmed, or maintaining a fork. |
| Pre-forked worker processes in one binary, as `php -S` with `PHP_CLI_SERVER_WORKERS` does | Not one process. Each worker holds its own copy of the VM, caches and compiled code, and a cache shared across workers needs shared memory. |
| Growing `php -S` into this server | `php -S` is a port of C's development server and has to keep behaving like C's: HTTP/1.1, no TLS, one process and one request at a time by default. Adding TLS, HTTP/2 or threads to it would be a user-visible difference from C. Its request code is reused instead (`sapi::run_request`, `RequestCtx`, `mime.rs`). |
| RoadRunner-style workers: separate `php` CLI processes fed requests over pipes | Not one process, and every request and response is serialised across a pipe. Its boot-once idea is kept, in-process, as worker mode (step 5). |
| One VM serving many requests at once (async or fibers) | A PHP request's state (globals, statics, output buffers, INI values) lives in the VM, so two requests can't share one VM at the same time. Hence one VM per PHP thread. |
| Embedding C PHP (libphp through FFI), as FrankenPHP, Pasir, Rapira, ePHPm and Askr do | The point is a Rust engine from the socket to the script. Linking C PHP back in would bring back the memory-safety exposure this project is meant to remove. |
| io_uring with one thread per core (monoio, glommio) for the network side | Linux only, and the HTTP/2, HTTP/3 and TLS libraries for those runtimes are less mature than tokio's. The engine, not the network side, is the bottleneck for now. Listed under "Later" (step 7), to revisit only if measurements show the network side limiting. |
| OpenSSL for the server's TLS (`tokio-openssl`) | rustls is the usual pairing with tokio and hyper, and it is memory-safe. PHP's own `openssl` extension stays on OpenSSL; only the server's TLS uses rustls. |
| `ab` as the load generator | It speaks HTTP/1.0 only: no keep-alive by default and no HTTP/2, so it would understate the server. `oha` or `wrk` instead (to install). |
