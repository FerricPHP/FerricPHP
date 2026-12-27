# Performance work not done yet

What `php-server` does not do yet to be as fast as `SERVER_PLAN.md` asks,
roughly by how much it would matter. Measured with `../bench/compare.py`
(nginx with C's `php-cgi8.5` as the reference) unless said otherwise.
Numbers are from 30 Nov 2026, on a loaded box (load average 7–11), one
network thread and one PHP thread against one nginx worker and one
`php-cgi` process, pinned to the same two CPUs. "CPU" is the server's CPU
time per request, which the box's load moves less than requests per second.

Where it stands (ours / nginx; > 1 favours ours):

| Page | req/s | CPU |
|---|---|---|
| `index.html`, 10 KB static | 0.87–0.96× | 0.84–0.96× |
| `big.bin`, 4 MiB static (`sendfile`) | 0.96–1.21× | 0.93–0.95× |
| `huge.bin`, 32 MiB static (`sendfile`) | 0.81–1.02× | 0.92–1.00× |
| `hello.php` | 0.60–0.63× | 0.56–0.63× |
| `page.php`, 200-row table | 0.37–0.43× | 0.41× |

## Request handling, and how it differs from `php -S` and php-fpm

Done: SIGINT and SIGTERM both stop the listener, let
in-flight requests finish for `--grace` seconds (default 10; a second
signal stops at once), then exit; a header-read timeout
(`--header-timeout`, default 30 s) and HTTP/2 keep-alive pings, so a
client that stalls is dropped; HTTP/2 requests get `HTTP_HOST` and
`SERVER_NAME` from `:authority`, and their separate `cookie` headers are
joined by "; " (`cgi::merge_headers`); the engine's "not the CLI" switch
(no `STDIN` constants) is set before the first VM; a recycled worker VM
releases the dropped VM's objects as `php-cgi` does.

Also done, and checked by `tests/smoke.sh` and the unit tests:
- `--router SCRIPT`, as `php -S`: the script runs for every request (the
  request is also `SCRIPT_FILENAME`/`SCRIPT_NAME`/`PATH_INFO` as `php -S`
  names them); returning `false` serves the requested file (404 when there
  is none) or, for a PHP script, runs it. A router excludes `--worker`
  (worker mode runs its handler with no request to route).
- With a router, paths map as `php -S` maps them
  (`php_cli_server::request::translate_vpath`): a directory serves
  `index.php`, then `index.html`; a path that is no file walks up for a
  script with `PATH_INFO`. Static files answer DELETE, PUT and PATCH with
  405.
- `--body-timeout SEC` (default 30): a request body that stalls that long
  without a byte is answered 408 (with `Connection: close` on HTTP/1.x).
- Static files: `Last-Modified`, `Accept-Ranges`, `Range` with `If-Range`
  (206, or 416 with `Content-Range: bytes */size`; GET only, strong
  comparison, as RFC 9110 §13.1.5), for memory, mapped (`sendfile`) and
  streamed files (`src/range.rs`).
- Conditional requests as RFC 9110 §13.2.2 orders them (`range::evaluate`):
  `If-Match` (strong comparison, `*`) and `If-Unmodified-Since` answer 412
  when they fail, on every method; `If-None-Match` (weak comparison) is
  parsed as a list of quoted tags, so commas inside a tag and `W/` are
  honoured, `*` matches any file, repeated header lines count as one list;
  it answers 304 for GET and HEAD and 412 for the other methods;
  `If-Modified-Since` (IMF-fixdate, and the obsolete rfc850 and asctime
  forms) counts for GET and HEAD without `If-None-Match`.
- Error pages are `php -S`'s HTML pages (`php_cli_server::status::error_body`,
  from `sapi/cli/php_cli_server.c`) with `Content-Type`, `X-Powered-By` and,
  for 405, `Allow: GET, HEAD, POST`; HEAD gets the head and a length of 0. 404, 405, 413 (it
  names `--max-body`, where `php -S` names `post_max_size`) and 500 are
  `php -S`'s; 408, 412, 502 and 503 have no page in `php -S`, they use the
  same layout with their own text.
- `--router` names the request as `php -S` does (checked against `php -S`
  8.5 with a router dumping `$_SERVER`): `SCRIPT_FILENAME` is the mapped
  file, or the router exactly as given on the command line when nothing
  maps (`Config::router_arg`); `SCRIPT_NAME` is the normalised decoded
  path (`/sub` is `/sub/index.php`, `//a//b` is `/a/b`); `PATH_INFO` is
  set only when a remainder exists; `PHP_SELF` is both together
  (`cgi::php_self`); `REQUEST_URI` is the raw target with its query.
- A client that connects and sends nothing is dropped after
  `--header-timeout` (hyper's protocol detection has no timeout of its own;
  the server peeks the first byte under one; over TLS the handshake has the
  same limit, and a client that completes it and then sends nothing is not
  covered, as the stream cannot be peeked). Each network thread's runtime is
  shut down with a 2 s limit after the grace period so a stuck blocking task
  cannot hold the process.
- Hop-by-hop headers (`Connection` and the headers it names, `Keep-Alive`,
  `Transfer-Encoding`, `TE`, `Trailer`, `Upgrade`, `Proxy-*`) a script sets
  are dropped from the response (`cgi::without_hop_by_hop`).
- opcache is on for the server (`opcache.enable=1` in the SAPI defaults;
  `-d opcache.enable=0` turns it off), and compiled scripts are shared
  between the PHP threads through the segment as serialized bytecode
  payloads (O6: one compile, a decode per thread).

Not done, differences from `php -S` and php-fpm:
- Errors hyper itself answers before the service sees the request (400 for
  a malformed head, 414, 431 for a head over hyper's 400 KB limit, and
  HTTP/2 stream errors) have an empty body and no `X-Powered-By`: the
  service cannot customise them, `php -S`'s are pages. A header-read
  timeout closes the connection with no 408. HTTP/2's header list limit is
  hyper's 16 KB default, below the HTTP/1 limit.
- `php -S` runs the router for a path with a NUL byte (`/x.php%00y`); this
  server answers 400.
- `PATH_TRANSLATED` and `ORIG_PATH_INFO` are absent in `php -S`; the FastCGI
  style variables this server sets (`DOCUMENT_URI`, `REQUEST_SCHEME`,
  `GATEWAY_INTERFACE`, …) are extra to `php -S`'s `$_SERVER`.
- A `Range` of several ranges (`multipart/byteranges`) is answered with the
  whole file, which RFC 9110 allows.
- A router that echoes output and then returns `false` for a static file:
  the output is the response, as in `php -S`.
- `fastcgi.error_header` and the "Unable to open primary script" log line of
  php-fpm are not produced (`CgiInfo.fpm_log` is `None`).
- An idle keep-alive connection is closed after 30 s (`--header-timeout`);
  nginx's default `keepalive_timeout` keeps one 75 s. Not decided.

## The engine (the biggest gap for PHP pages)

`page.php` (build, sort and render a 200-row table) costs 2.1 ms of CPU per
request through the server against C's 0.85 ms, and most of that is the
engine: in the CLI, the same page run in a loop takes 1.0 ms with ours
against 0.34 ms with C, compiling excluded. By part, per call (`scratchpad` timing, ours / C):

| Part | Ours | C | Ratio |
|---|---|---|---|
| `usort()` with a closure comparator, 200 rows | 565 µs | 104 µs | 5.4× |
| `implode()` in a loop of echoes | 79 µs | 17 µs | 4.6× |
| `htmlspecialchars()` in a loop of echoes | 103 µs | 34 µs | 3.1× |
| `echo` of ints and inline HTML into `ob_start()` | 31 µs | 15 µs | 2.0× |
| `number_format()` in a loop of echoes | 106 µs | 70 µs | 1.5× |
| building the 200 rows (arrays of arrays, interpolation) | 69 µs | 58 µs | 1.2× |

The acceptance workloads do not cover these: add them (`perf/bench`) and fix
them there. A user callback called from an internal function (`usort`,
`array_map`, `preg_replace_callback`) is the first suspect; output into an
output buffer is the second, as every row above that echoes is slow.

## PHP execution in the server

- **Several PHP threads in one process.** `cargo build -p php-cli -p
  php-shims` builds the `php-server` binary (the `fast` feature, on by
  default, turns on the engine's per-thread state for it).
  `--php-threads N` (default one per available CPU, at most
  `php_memlimit::MAX_THREADS`) starts N std threads:
  - each owns a VM (`prepare`, `run_request`, `request_reset`, as with one
    thread) and an allocator (`php_memlimit::attach_thread`), so
    `memory_limit` is per thread;
  - one bounded request queue is shared by them; a full queue answers 503
    with `Retry-After`;
  - the first thread starts alone, so its module startup creates the shared
    opcache segment before the others start;
  - `opcache.preload` runs once, on the first thread: its declarations go
    into opcache's shared segment as a serialized image, and each later
    thread decodes that image into its own VM (the declarations are `Rc`,
    not `Send`, so each thread keeps its own copy) and reinstalls it after
    every `request_reset`; a thread that finds no image (too big, other
    compile settings) runs the script itself;
  - worker mode runs per thread;
  - a panic in a PHP thread answers its request 500 (when no output had
    begun) and replaces the thread after 250 ms; five panics in a row
    without a served request stop the replacing.
  `tests/smoke.sh` runs two PHP threads, and worker mode with one and two.
  Still to do: a stress harness for the server (many scripts, many threads, outputs
  equal to a single-threaded run, `memory_limit` holding per thread);
  module startup per VM and libmagic's
  stderr capture; worker mode with N threads (written, see below); zero-copy shared compiled
  code (O6 shares serialized bytecode in the segment, so a thread decodes
  a script once instead of compiling it, but keeps its own decoded copy;
  see the opcache plan under `perf/`). The decoded copy is not reduced:
  each thread decodes a script once, on its first request for it, and keeps
  the unit in its own `local_units`, so the cost is memory (one decoded
  copy per thread) and one decode per script per thread, not a decode per
  request. Sharing the decoded unit needs O6 steps (a)–(e) of
  `perf/OPCACHE_ZTS_PLAN.md` (`Rc<CompiledUnit>` and `ZStr` are `!Send`),
  weeks of engine work, so it is documented, not attempted; the default timezone and `intl.default_locale` per
  thread.
- **`max_execution_time` counts wall-clock time** under ZTS, as C's ZTS
  build does (`Zend/zend_max_execution_timer.c`, `CLOCK_BOOTTIME`), where
  php-fpm's usual NTS build counts CPU time (`ITIMER_PROF`): a page that
  streams or waits for 30 s is stopped here and would not be behind
  php-fpm. Not decided: counting CPU time per thread, as NTS does, is 1 to
  2 hours.
- **opcache tuned for the server:** `validate_timestamps=0` with the file
  watcher invalidating changed scripts, so no `stat` per included file;
  `opcache.preload` at startup. Compiled scripts are already kept across
  requests.
- **Response cache** in the network threads (`cache.rs`): unit-tested, not
  yet checked end to end or measured. A PHP response marked cacheable
  (`Cache-Control` `s-maxage`, then `max-age`, else `Expires` less `Date`;
  not `private`, `no-store`, `no-cache`; no `Set-Cookie`; no `Vary: *`;
  statuses 200, 203, 204, 300, 301, 308, 404, 410) is stored when the script
  had ended before the head went out and the body is at most
  `--cache-max-entry` (1 MiB), under a byte budget (`--response-cache`, 64
  MiB, 0 turns it off) with LRU eviction and a TTL capped by
  `--cache-max-ttl`. Only GET (a HEAD hit is served from it); a request with
  `Authorization`, `Range`, a body or a `PHPSESSID` cookie
  (`--cache-skip-cookie`) bypasses it. `Vary` keys up to 8 variants per URL.
  A hit never queues for PHP: it carries `Age` and `X-Cache: HIT`, answers
  `If-None-Match` / `If-Modified-Since` with 304 through `range.rs`'s helpers
  (shared with static files), and `PURGE <url>` from loopback drops it
  (`X-Purge-Prefix` for a prefix). Not done: coalescing concurrent misses,
  stale-while-revalidate / stale-if-error, a PHP-callable purge, a response
  that streams (not stored), `--cache-default-ttl` for responses with no
  freshness header is off (0).
- **Worker mode** is in (`--worker FILE`, `--max-requests N`,
  `php_server_handle_request(callable)`; `examples/worker.php`), checked by
  `tests/smoke.sh`. The end of each handler call does the parts of `php_request_shutdown()` a long-running script
  has (`php_cli_server::sapi::worker_request_end`):
  - the shutdown functions the handler registered run, in order, and are
    forgotten (`Vm::worker_run_shutdown_functions`; the ones the worker
    script registered at boot stay);
  - an active session is written and closed (`session_write_close()`, after
    the output buffers end);
  - INI directives the handler changed go back, those the worker script set
    before keep the worker's value (`Vm::worker_ini_snapshot` /
    `worker_ini_restore`);
  - unmoved uploads are deleted (as before), the stat cache and
    `php://input` start empty for each request, and the execution timer is
    off while the worker waits for a request (it would expire in idle time).
  - error and exception handlers, `putenv()`, `setlocale()`, `umask()`,
    `chdir()`, the default timezone, mbstring's and libxml's settings go back to what the worker script set up before the
    request (`ModuleBuilder::on_worker_request`; `tests/smoke.sh`). An
    application that boots inside its first request loses what it set there.
  - Not undone: the script's objects, globals, resources, classes, included
    files and autoloaders (`require_once` would not register them again).
  - A request sees its own `putenv()` only, and so do the commands it runs;
    C libraries read the process's environment, where the last one counts.
    The umask is each thread's (where `unshare(CLONE_FS)` is allowed), and
    so is the C library's locale (with glibc; elsewhere it is the process's).
  - With `--php-threads N` each thread boots its own worker script and
    takes jobs from the shared queue; all worker state is per thread
    (`WORKER`, the VM, the allocator), so nothing new is shared.
    `tests/smoke.sh` runs two worker threads (a slow request on one does
    not show on the other); not tested yet: idle workers, queue close with
    several workers waiting, `--max-requests`.
  Still to do: it is not measured yet (against per-request mode and
  FrankenPHP's worker mode); whether `RSHUTDOWN` of every extension (not
  only the session's) should run per handler call.
- **Per-request overhead:** `hello.php` costs 270 µs of CPU per request
  against 170 µs for nginx and `php-cgi` together, so about 100 µs more is
  spent around a request that does nothing. Not profiled yet; changes made
  by reading the code, built and tested but not measured:
  - `$_SERVER`/`$_ENV` no longer register every process environment
    variable again per request: the arrays are built once per thread, kept
    in persistent memory and shared copy-on-write until `putenv()` changes
    the environment (`php_stdmisc::sys::env_generation`) or
    `max_input_nesting_level`/`display_errors` change
    (`php_cli_server::vars::cached_env`);
  - `request_reset` skips the pass over the class table when no class was
    added since the last reset (as it did for functions);
  - no copy of the startup-hook list, no `format!` for `X-Powered-By`, no
    second 8 KiB buffer allocated when a response ends;
  - `read_body` returns at once for a request with no body (no timer);
    `php_response` slices the first output record instead of copying it.
  Second round, also by reading the code, built and unit-tested
  (`script.rs`, `cgi.rs`), not measured:
  - `script::ScriptCache`: the PHP thread no longer reads the script per
    request. One `stat` gives a stamp (device, inode, size, mtime, ctime);
    a match returns the kept source (`Arc<[u8]>`, handed to
    `php_cli_server::sapi::CgiInfo::preread`, which `run_cgi_script` uses
    instead of `fs::read`). A file touched within 2 s is never kept (the
    racy-timestamp rule git uses), files over 4 MiB are not kept, and the
    cache is cleared past 64 MiB. A rename-over changes the inode, an
    in-place write changes the ctime, so either re-reads. The stat that
    `run_cgi_script` itself makes (`is_file`) is skipped when the source is
    preread;
  - `cgi::ConnVars`: `REMOTE_ADDR`, `REMOTE_PORT`, `SERVER_ADDR` and
    `SERVER_PORT` are formatted once per connection, not per request;
    `variables` reserves its `Vec` once, builds `HTTP_X_Y` names in one
    pass, and looks for duplicate header names only among the header
    entries; `parse_head` no longer allocates per header name or for the
    status digits; `without_hop_by_hop` compares in place (no lowercased
    copy per header); `title_case` is one pass; `php_response` reserves the
    header map once;
  - static files: `Last-Modified` is formatted once per cache entry and the
    `ETag` is an `Arc<str>`, so a request clones two small values instead
    of formatting a date and a string;
  - `php_cli_server::sapi.rs` was touched (outside this crate): only
    `CgiInfo.preread` and its use in `run_cgi_script`.
  Not done (each needs a profile first, or a change outside this crate):
  - the execution timer under ZTS: `arm_timer` takes the `ZTS_TIMERS` lock
    and scans it, and `wake_watchdog` does a `getpid` and a futex wake per
    arm; a skip when the watchdog is already due before the new deadline
    (an atomic wake time, checked against the pid for forked children) is
    designed but not written; the timer must stay armed per request,
    because `max_execution_time` is 30 in the server's INI;
  - `Vm::run_top_level`'s `canonicalize` of the primary script (about six
    `readlink`s) and its two copies of the source (`src.to_vec()` then
    `Rc::from`): a short-lived per-thread realpath cache like PHP's (120 s)
    would do;
  - `refresh_facts` (four INI lookups, run twice with `php_header`): needs
    an INI change counter;
  - the router file is read and rewritten per request in `run_request_inner`;
  - `route::resolve`'s `is_file` stat on the network thread and the PHP
    thread's stat of the same path: handing the metadata over would save one;
  - `CgiInfo.fcgi_env` is `Vec<(Vec<u8>, Vec<u8>)>`, so key allocations
    stay until `php-cli-server/src/vars.rs` can change;
  - the hop to the PHP thread and back: the per-request `mpsc` channel
    allocates a fixed block whatever its capacity, a `oneshot` for a
    response that fits one record would avoid it, but that changes
    `Channel`/`ChannelBody` and needs tests that run;
  - `Date`: hyper caches it per second already, so there is nothing to do;
  - keep-alive: `php_response`, `read_body` and the HTTP/1.0 buffering were
    read through and no bug was found.
  Still to find (measure first, e.g. `perf` on the `hello.php` loop):
  `reset_internal_class`, and hyper's own request and response handling.
  (Output is already collected into 8 KiB records, as php-fpm's FastCGI
  layer does: that halved `page.php`'s CPU per request.)
- **Shared decoded code (investigated):** opcache keeps a compiled script
  in the segment as a serialized bytecode image; each thread decodes it
  once into its own `CompiledUnit` (`ZCG.local_units`, kept across requests
  and cleared only on an opcache restart), and a request after the first
  reuses that unit (`install_cached_unit` plus `clear_runtime_caches`). So
  the decode cost is per thread and per script, not per request; what is
  left per request is installing the unit's functions and classes into the
  VM's tables. Not done: lazy decode of a unit's functions and classes (a
  script defining many that a request does not call), because it needs the
  decoder in `php-vm`'s `bytecode_cache` to keep the image's byte ranges and
  every user of a function body to go through a decode-on-demand handle, a
  change to the executor's hot paths that cannot be made safely without
  building and measuring it. Memory is N decoded copies for N threads; a
  single shared copy would need `Send + Sync` code, which `Rc`-based
  `CompiledUnit` is not.

## Static files

Done:

- Files of 64 KiB and more go to the socket with `sendfile` on HTTP/1.x
  (`src/sendfile.rs`): the body is the file mapped into memory, and the
  connection's stream turns hyper's write of it into `sendfile` from the
  page cache, with the head sent `MSG_MORE` so it shares a packet with the
  file's start. No copy into user space, as nginx's `sendfile on`.
- Smaller files, and every file on HTTP/2, are served from memory: up to
  16 MiB a file within a 128 MiB budget that drops the least recently served
  file. One write with the head (one copy into the kernel; `sendfile` would
  cost a second system call for a small file). HTTP/2 files over 16 MiB
  stream from disk in 256 KiB pieces read ahead of the client.
- One `stat` for routing and one for freshness per request on a cache miss
  or an untrusted entry, on the network thread (no hop to tokio's blocking
  pool).

Also done (unit tests in `src/inotify.rs`, `src/statics.rs`,
`src/sendfile.rs`, `src/config.rs` and `src/route.rs`; `tests/smoke.sh`):

- **File watcher:** inotify through `libc` (`src/inotify.rs`, no `notify`
  crate) on every directory the cache holds a file of; a thread drops a
  changed, moved or deleted file (and a `.br`/`.zst`/`.gz` sibling's family)
  from the cache, so a hit makes no `stat`. A file is read only after its
  directory is watched, and not cached when the watcher saw a change meanwhile
  (an epoch). `--no-static-watch` turns it off; `--static-revalidate SEC`
  (default 60, as nginx's `open_file_cache_valid`; 0 trusts the watcher alone)
  is how long a cached file goes without a `stat` as a safety net for what
  inotify cannot see (a renamed ancestor directory, a symlinked file: those
  entries are never trusted, they are re-checked every request).
- **One `stat` instead of two:** routing asks the cache (`is_fresh_file`) before
  it stats, and a fresh hit then makes none; a miss still costs routing's
  `stat` and the fill's. With `--router`, routing still stats as it
  walks the path.
- **Keeping the mapping:** a file of 64 KiB and more is mapped once
  (`SharedMap`) and the mapping lives with the cache entry (up to 256 MiB a
  file, 512 files, 2 GiB mapped in all, least recently served dropped first;
  mapped bytes are not counted in `--static-cache`). Each response registers
  the shared mapping with its connection and releases it when sent.
- **Precompressed variants:** `--static-precompressed` serves `NAME.br`,
  `NAME.zst` or `NAME.gz` for `NAME` when `Accept-Encoding` allows it (highest
  q, ties br > zstd > gzip; `identity;q=0` and `*` are read). `--static-gzip`
  also gzips a text-like file (256 B and up, level 6, kept only if smaller)
  on its first request and caches the result. A variant has its own `ETag`
  (`"<mtime>-<size>-<coding>"`), its length as `Content-Length`, the original's
  `Content-Type`, and `Range` applies to the encoded bytes; every response of a
  file that has variants says `Vary: Accept-Encoding`, and a variant says
  `Content-Encoding`. Both flags are off by default (the hot path stays as it
  was).
- **`Cache-Control` / `Expires` rules:** `--static-cache-control
  [EXT,..:]VALUE` and `--static-expires [EXT,..:]DURATION` (`30s 10m 2h 7d 1w 1y`,
  seconds, `off`), repeatable, the first rule that matches the extension wins
  (`*` or no extension list: every file). An `Expires` rule sets `Expires` and
  `Cache-Control: max-age` unless a `Cache-Control` rule matches. Sent on
  200, 206 and 304.

Known gaps of the above: inotify events arrive asynchronously, so a request
right after a write can still get the old file; an uncacheable (large)
identity or variant is not held as a family and is stat'ed each request; a
mapped entry that an HTTP/2 request gets (the cache is shared by both)
is read through the mapping by hyper's framing, so a file truncated while it
is sent could raise `SIGBUS` there (HTTP/1.x `sendfile` never reads it).

Not done:

- **`sendfile` over TLS** needs kTLS (the kernel encrypting): over TLS
  static files (including the precompressed variants) are written through
  the stream, with no zero-copy mapping.
- **HTTP/2 large files** copy into hyper's DATA frames: two copies with the
  read. A file read once into memory (up to 16 MiB) saves the read.

## The network side

- **HTTP/1.0 clients** (ab, nginx's `proxy_pass` by default) get PHP
  responses of up to 1 MiB collected to send their length, so the
  connection stays open; larger ones close it.
- **Small PHP responses with a length** (`collect.rs`): unit-tested, not
  measured. When the script has ended before the head is sent (its channel
  is closed, or closes within 15 µs of being found empty), a body of up to
  64 KiB goes out with `Content-Length` in one write instead of chunked;
  a script that runs on (a `flush()`, a long page) still streams. Not done:
  measured (the 15 µs spin is a guess; it could be smaller or replaced by an
  "ended" flag from the PHP thread, but `php.rs` is not touched here).
- **TLS** (`tls.rs`, `--tls-cert`, `--tls-key`, `--tls-no-h2`,
  `--tls-no-tickets`, `--tls-session-cache`): rustls with the `ring` provider behind the cargo feature `tls` (on by
  default; the crates resolve offline), ALPN `h2` and `http/1.1`, session
  tickets (rotating keys) and an id cache, `HTTPS=on` and
  `REQUEST_SCHEME=https` for PHP. `tests/smoke.sh` serves HTTPS with
  `--secure`, and `wss://` was checked with node's client. Not done: `sendfile` over TLS (kTLS: static files are written through the
  stream), OCSP stapling, client certificates, SNI with several
  certificates, certificate reload, 0-RTT, measuring the cost.
- **Accept** (`listener.rs`, unit-tested): with more than
  one network thread each thread is a current-thread runtime with its own
  listener on the address (`SO_REUSEPORT`, `--no-reuse-port` for one
  listener on one multi-thread runtime, `--backlog`). Connections stay on
  the thread that accepted them; SIGINT/SIGTERM stop every listener, the
  connections finish their request for `--grace` seconds, and the
  first-byte `--header-timeout` check runs per connection in `http.rs`
  (`spawn_conn`). The kernel picks the listener by a hash of
  the addresses, so a few connections can land unevenly; not measured against
  the old arrangement, which could steal work between threads.
- **HTTP/2 and HTTP/1 tuning** (`tuning.rs`, its options unit-tested):
  `--h2-stream-window`, `--h2-conn-window`, `--h2-adaptive-window`,
  `--h2-max-streams`, `--h2-max-frame`, `--h2-max-send-buf`,
  `--h2-max-header-list`, `--h2-ping`, `--h1-max-buf`, `--h1-max-headers`,
  `--h1-pipeline-flush` (see `--help`); hyper's defaults unless given. Not
  done: finding good defaults by measuring.

## WebSockets

Built in (`src/ws/`, `SERVER_PLAN.md` step 6); how to use them is in
`high-performance-server.md` at the top of the repository. Checked by the
unit tests in `src/ws/` and by `tests/smoke.sh`: the handshake's answers
with curl, the messages with node's client against the handler files it
writes (`tests/ws-client.mjs`), and the demo in the repository's
`site_demo_ws` (chat, echo, announce; `tests/ws-demo.mjs`). `wss://` over
`--tls-cert` was checked by hand with node. Not done yet:
- permessage-deflate (RFC 7692): tungstenite has none, so the handshake
  agrees to no extension.
- WebSockets over HTTP/2 (RFC 8441, extended CONNECT): an HTTP/2 request
  asking for one gets 400.
- `drain` (the out queue has room again) and `timer` events, and pipes
  (a Rust-side relay between two connections that PHP sets up once).
- The limits are constants (`ws/conn.rs`): 16 MiB messages, 32 MiB and
  2000 messages a second per client, 64 waiting events, 256 queued
  messages, a ping every 10 s; no options yet.
- Socket.IO: Engine.IO v4 / Socket.IO v5, namespaces mapped to handler
  files as paths are.
- Each event clones the handshake's request and CGI variables for its
  request; shared would save that allocation per message.
- A connection is pinned to one PHP thread: a slow handler holds up the
  other connections of its thread. A persistent handler runs on one
  thread, so one handler file gets one thread's worth of PHP.
- Measured on the debug build (10,000 idle connections to a persistent
  handler: 29–34 kB each, a page's publish to all of them in 223–241 ms, all
  closed with 1001 within 0.6–0.7 s of SIGTERM); not yet on the release build.
- The demo's pages were not run in a browser: `tests/ws-demo.mjs` speaks
  their protocol with node, and their scripts are only syntax-checked.

## Measuring

- `ab` speaks HTTP/1.0, so nginx's PHP responses close the connection (no
  length) while ours keep it: the PHP rows compare slightly different things.
  `../bench/loadgen.py`, a keep-alive HTTP/1.1 and HTTP/2 (h2c) load
  generator, compares like with like; `compare.py` still runs `ab`.
- php-fpm is not installed; `php-cgi8.5` with one process stands in for one
  FPM worker. FrankenPHP, the plan's yardstick for the single-process
  design, is not installed either.
- The application pages of `perf/bench/timing.py` (the plan's ruler) are not
  run through the server yet, only the three-page site.
- The server has not been profiled (`perf` is allowed:
  `perf_event_paranoid` is 1).
