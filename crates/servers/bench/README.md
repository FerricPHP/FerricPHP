# Server benchmarks

Measuring `php-server` (`crates/servers/single-process`, binary `php-server`,
built with `cargo build --release -p php-cli --features fast`) against C's PHP.
Nothing here is wired into CI; it needs a quiet box, and all of it pins to CPUs
(`taskset`) so it stays inside a CPU budget.

| Script | What |
|---|---|
| `compare.py` | The original: the three-page site (+ 4 MiB and 32 MiB files) against nginx + `php-cgi8.5`, one PHP thread each, with `ab`. |
| `loadgen.py` | Keep-alive HTTP/1.1 and HTTP/2 (h2c) load generator, stdlib only: req/s, p50/p90/p99/p99.9/max latency, server CPU per request from `/proc`. |
| `compare_apps.py` | `php-server --php-threads 1,4,8` against nginx + `php-cgi` with the same number of processes (or php-fpm) and against `php8.5 -S`, over the site, application-like pages, the perf suite, and WordPress and MediaWiki; prints tables and ratio tables. |
| `docroot.py` | Generates the document root: the three-page site, `app/*.php`, optionally big files and `perf/bench/suite`. |

`wrk`, `oha`, `h2load` are not installed and python's `h2` is missing, hence
`loadgen.py`. It was written without being run (see "Status" below).

## Quick start

```sh
cargo build --release -p php-cli --features fast     # target/release/php-server

# The three-page site and the app pages, php-server 1/4/8 threads vs cgi vs php -S:
crates/servers/bench/compare_apps.py --seconds 3 --rounds 3

# HTTP/1.1 and HTTP/2, with the large files, give the servers more CPUs
# (the load generator has its own):
crates/servers/bench/compare_apps.py --set site --large --proto h1,h2 \
    --server-cpus 0-5 --load-cpus 6,7 --json /tmp/site.json

# What timing.py times, through the servers (needs app-tests/apps, wp-cli, MariaDB):
app-tests/run-all-app-tests.sh --fetch-only wordpress mediawiki
MYSQL_TEST_HOST=127.0.0.1 MYSQL_TEST_USER=phptest MYSQL_TEST_PASSWD=phptest \
    crates/servers/bench/compare_apps.py --set wordpress,mediawiki --rounds 2
```

One command line per question; a few options:

- `--threads 1,4,8` PHP threads for `ours-N` and processes for `cgi-N`/`fpm-N`.
  `cli` is `php8.5 -S` and always one thread. Keep `--server-cpus` at least as
  wide as the largest N or the comparison measures the CPU limit.
- `--set site,app,suite,wordpress,mediawiki`; `--filter RX` on `set/page`
  (for example `--filter 'wordpress/(home|admin-)'`). `suite` is CPU-bound
  scripts that take seconds a request (`--suite-seconds`).
- `--proto h1|h2|h1,h2`. HTTP/2 is cleartext with prior knowledge; nginx gets a
  second listener (`--port` + 1) for it; `php -S` has no HTTP/2 and is skipped.
- `--procs N` load generator processes (default one per `--load-cpus` CPU).
- `--reuse-install` keeps WordPress/MediaWiki from an earlier run (the site URL
  is baked into the database, so `--port` must not change).
- `--no-ours`, `--no-cgi`, `--no-cli`, `--fpm PATH`, `--php-cgi`, `--php-cli`,
  `--server PATH`.

`loadgen.py` also runs alone, against any server:

```sh
crates/servers/bench/loadgen.py http://127.0.0.1:8080/page.php --proto h2 \
    -c 4 --streams 8 -s 5 --procs 2 --pid "$(pgrep -f 'php-server -l')"
```

## What is measured, and how

- Each server is started by the script (pinned with `taskset`), on one port,
  one at a time, and stopped with SIGTERM to the pids the script started
  (SIGKILL to those and their children if they stay; nothing by name or
  process group). Rounds rotate the order of the servers; the table gives the
  median round.
- Same settings for all servers (production-like INI, opcache on) and the same
  files. Before measuring, every page of `site`/`app`/`suite` is fetched from
  every server and the bodies must be identical (a `BODY DIFFERS` note
  otherwise); for the applications the status is checked.
- Load is closed-loop: `max(4, 2N)` requests in flight (so a server with N PHP
  threads has work for all of them): that many keep-alive HTTP/1.1
  connections, or fewer h2 connections with `--streams` each. The window starts
  after `--warmup` seconds; latency is request sent to last response byte.
  `php -S` closes after each response; `loadgen.py` reconnects and the notes
  column shows the count (`reconn`).
- Server CPU per request is user+system from `/proc/<pid>/stat` of the server
  process and its descendants (nginx, its worker, php-cgi and its children
  included) over the measured window, divided by the requests completed in it.
  It moves much less with box load than req/s, so trust it first.
- The `lg` figure, and a `LOADGEN-BOUND` note, say when the load generator
  used over 90 % of its CPUs: add `--procs`/`--load-cpus`, or the number is the
  generator's, not the server's.
- nginx opens a new FastCGI connection per request (its default), as a plain
  nginx + php-fpm site does; that cost is in the `cgi-N` CPU column.

Ratio tables read "ours over reference", and every column is arranged so
**> 1 favours ours**: req/s ours/ref, p99 and CPU ref/ours. They compare
`ours-N` with `cgi-N` (same worker count), with `php -S`, and with `ours-1`
(scaling).

## Status

Written without being compiled or run (no cargo, no server starts, in the
session that wrote it): only `python3 -m py_compile` and the generated PHP
pages were checked. The HTTP/2 client is the part most likely to need fixing
(it parses frames by hand and reads only `:status`'s first byte); `loadgen.py`
against `php-server` with `--proto h2`, and `compare_apps.py` with `--no-cgi
--no-cli --threads 1 --seconds 1 --rounds 1`, are the first things to run. php-fpm
is not installed here, so the `--fpm` path (static pool, `-y` config) has not
been exercised either.
