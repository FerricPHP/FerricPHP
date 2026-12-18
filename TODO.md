# TODO — phprust (entire project)

The single priority-ordered work queue for the entire project, listing only unfinished work (completed items are deleted rather than ticked; finished work lives in git history). Companion docs: **`FEATURE_GAP.md`** is the factual per-area completion scorecard (`%` pass rates and status, refreshed from PHPT runs by `scripts/update_feature_gap.py`), and **`ALIGNING_DATA.md`** is the VM architecture specification, C-layout reference, and WordPress/MediaWiki profiling log that feeds the performance work below.

Status: [ ] open · [~] in progress · [-] blocked/awaiting.
Last updated 18 Dec 2026.

## A. Current Steering Priority (Track 1: Exceed C on user-experienced performance, no JIT)

**Active rule (owner, 18 Dec):** Stay on Track 1 until user-experienced performance (WordPress / MediaWiki cached & uncached pages, plus `perf/bench/timing.py`) **exceeds C PHP** (`< 1.00× C`) — **without a JIT compiler**. Once Track 1 crosses that bar, re-evaluate Sections B–D (several earlier conformance/community/opcache failures have already been fixed and must be re-measured before working them).

**Baseline after Track 1 Workpieces 1–4 (`fdbdf03d4`..`6220b8ac2` + PGO/`cdsort`, 18 Dec 2026):**
- **`perf/bench/timing.py` (all ops + suite)**: **`0.983× C` wall / `0.983× C` cpu** (plain release, **faster than C overall**; `suite/arrays` **0.36×**, `suite/int_loop` **0.53×**, `suite/array_rw` **0.63×**, `suite/page_render` **0.67×**, `suite/calls` **0.80×**, `suite/props` **0.81×**, `suite/builtins` **0.89×**, `suite/fib` **0.99×**).
- **`apps/wordpress/home` (JIT off both, PGO + `cdsort`)**: uncached **1,973.2M vs 1,980.0M (1.00× C)**, cached **307.4M vs 235.8M (1.30× C, -14.9M Ir vs Wave 15, gap 71.6M)**, `perf stat` **254.0 vs 168.4 Mcycles (1.51× C, -21.1 Mcycles, IPC 1.18 vs C 1.39, iTLB 74.8k -10%)**. Arrays (`26.9M` vs `40.0M`), allocation (`6.0M` vs `14.7M`), operators (`0.3M` vs `5.5M`), and objects (`4.4M` vs `5.1M`) are now all **below C**.

### Next Track 1 Workpieces (closing the remaining `71.6M` Ir / `1.51×` cycles gap on cached WordPress):

1. [ ] **Tighten hot VM handler I-cache footprint under PGO (`L1i 14.18M vs 5.65M`, `2.51× C`)**: PGO inlined cold helpers into `FetchDimWFast` (`6.89M`), `SendVarEx<8>` (`5.78M`), `InitFcallByName` (`3.89M`), `InitFcall` (`3.73M`), and `Return` (`4.39M + 2.58M`); outline slow paths (`#[cold] #[inline(never)]`) + tune PGO/BOLT hot-section layout so L1i misses drop below `2.0× C` and IPC rises from `1.18` toward `1.35+`.
2. [ ] **Chained dim/isset superinstructions & `LeaveFast`/`DoFcall` call-frame trim**: fuse WP's hottest remaining multi-op patterns (`FETCH_DIM_IS + ISSET_ISEMPTY_DIM_OBJ`, `FETCH_DIM_R + FETCH_DIM_R`), cut `DoFcallOther` (`5.29M`) and `zend_leave_resume_cvs` (`4.02M`), and optimize `FeFetchR` (`7.39M` combined).
3. [ ] **WP-hot builtin/PCRE/GC outliers (`builtins (other)` `16.3M`, PCRE `10.9M`)**: shrink `in_array_identical` (`3.48M`), `replace_in_place` (`2.64M`), `Heap::gc_count_and_unlink` (`2.51M`), and remaining `zend_icall_direct_ex` callers (`array_walk_recursive`, `compact`, `unserialize`/`serialize`, `array_replace_recursive`).

### Secondary Track 1 outliers:

- [ ] **Real-world builtin outliers** (non-benchmark slowdowns):
  - `unserialize()` about **5.3× C** (25 Nov): two-pass node tree — rethink representation before micro-fixing.
  - `get_browser()` about **30× C** (`1.1 s` vs `0.03 s` release on test `browscap.ini`, `php-stdmisc` browscap matching; causes `gh12621.phpt` timeout in debug runs).

## B. Deferred until Track 1 exceeds C (re-measure first)

- [ ] **Re-check `php-vm --lib` unit tests** (8 pre-existing failures noted in `ALIGNING_DATA.md` from `69e916133`) and run a fresh full-suite PHPT archive (`e098719f1` resolved the 5 `17-DEC` baseline regressions).
- [~] **FPM** (in scope since 22 Nov, owner): `php-fpm` is done (see `FEATURE_GAP.md`), with `crates/php-cli/tests/fpm_e2e.rs` (nginx -> php-fpm). Open (besides `get_browser()` in §A):
  - The slowlog trace is written by the worker at its next safe point, so a builtin that blocks (`sleep()`) shows its caller, not itself (C reads the stopped worker by ptrace).
- [~] Re-derive the 8.3 data with 8.5.12 (owner, 22 Nov). Done: php-hash vectors, php-filter HTML/Unicode tables, php-ctype/php-json/php-filter `oracle.txt` (only filter's differed; its replay now matches 8.5 on every record). To do: the other oracle fixtures recorded from 8.3 (php-sodium, php-fileinfo, php-support fmt/ini cases, php-intl constants, php-mbstring and the php-stdstr/stdarr/stdmisc fixtures) with `/usr/bin/php8.5`, re-check the "(8.3)" expected outputs in the php-vm tests, and fix toward 8.5/master whatever then differs. About 60 lines under `crates/` still name 8.3 or 8.3.6.
- [ ] Per-request state in long-running workers: `php -S`, php-cgi's FastCGI loop and php-fpm keep one VM per worker and reset it (`Vm::request_reset`, as mod_php does) instead of making a new VM per request. The check: every php-src test script run in order on one `php -S` against a fresh server per script (scripts whose two fresh runs agree); still to do: act on its differences, and the cost of an empty request (`request_reset` rebuilds tables such as `CallBufs` and `ExtState`).

## C. Conformance and features

- [ ] **The PHPT variants upstream's CI runs**, open when they were last counted (27 Nov):
  - `Zend/tests/stack_limit/stack_limit_010.phpt`, in every variant and in every CI job (it
    runs only with `STACK_LIMIT_DEFAULTS_CHECK=1`, which CI sets): it expects the stack
    `zend_call_stack_get()` detects to be the system's default (8 MB; 16 MB on GitHub's
    runners), and ours is the 256 MB the VM raises `RLIMIT_STACK` to (`main_stack.rs`). The
    owner's call: report the limit the process started with (it has to survive the
    re-execution), or keep the true figure and the failure.
  - opcache with the tracing JIT asked for (`-d opcache.enable_cli=1 -d opcache.jit=tracing
    -d opcache.jit_buffer_size=64M`): `ext/opcache/tests/jit/gh13400`
    (`opcache_get_status()['jit']['buffer_free']` does not shrink in the parent after a
    forked child compiled), `jit/preload_restart_function_jit` and
    `jit/preload_restart_hot_counters` ("Call to undefined function preloaded_sum()" after
    an opcache restart). All three are skipped in the default run.
  - the observer variant (`-d zend_test.observer.enabled=1 -d
    zend_test.observer.show_output=0`): `ext/openssl/tests/bug79881` and
    `ext/standard/tests/serialize/bug81142` compare `memory_get_usage()` before and after
    (192 bytes more with the observer on).
- [ ] **Preloading, found with a Symfony application's preload file** (1,750 classes; it
  preloads and runs since `f81aea0d`, and `997fbbadb` caches the installed preload image per
  thread: ~2.2 ms -> ~0.36 ms per request for 1,000 classes). Open:
  - `get_declared_classes()` in a request does not list a preloaded anonymous class,
    which C lists.
  - Not ours to fix: php-src master warns that a class implementing
    `SessionHandlerInterface` lacks `create_sid()` (8.5 does not), and a Symfony 8.1
    application in debug mode turns that warning into an exception.
- [ ] **curl's verbose log in a stream without a descriptor, while a handle is freed**
  (27 Nov). `CURLOPT_STDERR` given a `php://memory`, user-space or filtered stream writes
  through an `fopencookie()` FILE whose text reaches the stream by way of the running
  transfer (`Handler::stderr`). What libcurl prints outside a transfer (`* Closing
  connection` when a handle with a kept-alive connection is freed, or a multi handle is
  cleaned up) has no transfer to go through and is dropped; C writes it to the stream. A
  plain file and `php://temp` get it (they are written through a descriptor). Also not
  ported: C's FILE is buffered and reaches the stream at the stream's next seek, so
  `ftell()` straight after `curl_exec()` says 0 there and the log's length here.
- [ ] **The nightly's community job, read from the run of 27 Nov** (`b22a5d8f`, issue #27).
  A step of that job fails only on a crash or a timeout (an exit status above 128, as
  upstream), so a green step can hold failing tests. Open, to be read again from the next
  run's log:
  - `mysqli.default_socket` has no default here, where `/usr/bin/php8.5` (Debian's build)
    has `/var/run/mysqld/mysqld.sock`, the default our `pdo_mysql.default_socket` already
    has. `mysqli_connect('localhost', ...)` therefore fails here ("No such file or
    directory") on a host where it connects under C. The WordPress step ended there
    before its first test and passed; the job now sets both sockets, as upstream's install
    action does, so that suite runs for the first time in the next nightly.
  - Laravel, 13 of 16,853: `usort()` refusing the callback of `Collection::sortBy()` with
    several keys (2), cached routes not found (3), `config:cache` not failing on a value
    that cannot be serialized (3), `FileFailedJobProviderTest` counting and flushing (4),
    `ProviderMakeCommandTest` (1).
  - PHPUnit's own suite, 11 of 10,795, all in its property-based testing
    (`GeneratorDeriverTest`, 8: `Closure` is given a constructor to call, "Instantiation
    of class Closure is not allowed"; three end-to-end tests of it print something else).
  - ReactPHP async, 2: `AwaitTest::testAwaitShouldNotCreateAnyGarbageReferences...` counts
    8 collected cycles where it expects 0.
  - Symfony, about 96: FrameworkBundle's secrets vault
    (sodium, about 12), Routing's compiled URL generator for route names with special
    characters (11), HtmlSanitizer's `UrlSanitizer::parse()` giving null (8), Ldap's
    security listener (10, `Call to a member function escape() on null`), Intl's
    `GzipStreamWrapper` (`require` through a user wrapper returns an int;
    `url_stat`/`mkdir` "is not implemented"), DependencyInjection's `AbstractKernelTest`
    (5), VarDumper's closure caster (4), Config's `ReflectionClassResourceTest` (4: the
    string form of an attribute evaluates `new MissingClass` when the source cannot be
    read again), Security/Http's stubbed `refreshUser()` returning null (3), Cache's
    `PhpArrayAdapter` (2: "Warm up should create a PHP file that OPCache can load in
    memory"), AssetMapper (4), Messenger's configuration (4) and its AMPHP SQL transport
    (4, needs a database service).
- [ ] **When a user stream without `stream_stat()` is told so** (27 Nov). Reading a whole
  stream (`file_get_contents()`, `stream_get_contents()` without a length) asks it for its
  size first, as `_php_stream_copy_to_mem()` does, so a user wrapper's `stream_stat()` runs.
  One without that method gets "`V::stream_stat is not implemented!`": C prints it straight
  after `stream_open()`, ours after the read has finished (the warning is raised when the
  call returns to the VM). The text and count match; only the place in the output differs.
- [ ] **The size a growing array asks for when it crosses the memory limit**: `$x[] = $i`
  in a loop past a 4M limit reports "tried to allocate 2097152 bytes" where C 8.5 reports
  2101248 (the fatal's frame and trace match C's).
- [ ] An object of another class as intl's `$timezone`
  (`IntlDateFormatter::create('en', 0, 0, new stdClass)`): C throws `Error: Object of class
  stdClass could not be converted to string`, ours a `TypeError` with the argument's prefix.
- [ ] **Reflection of internal functions against C** (27 Nov;
  `crates/php-cli/tests/differential/refldiff.py` dumps every parameter of every internal
  function and method under both and compares). Of 5,594 parameters both know, 154 differ
  from PHP 8.5 (some will be php-src master's own changes: to be separated). A generator of
  test doubles or proxies reads exactly this; a missing default made one declare
  `SplFileInfo::setFileClass()` incompatibly and ended a framework's test run (the
  `X::class` defaults are fixed).
  - (8 Dec: SPL, Phar, intl, sysv, `mkdir`, `extract`, `debug_backtrace`, `openBlob` done;
    150 -> 80 differing parameters; subsequent commits `6c5446877`, `1691c3c50`, `d9d121db7`
    fixed `SplTempFileObject`'s `2 * 1024 * 1024`, constant/octal stub default texts, and
    `IDNA_DEFAULT`. Re-run `refldiff.py` to recount what remains.)
  - Types (8 Dec: 51 -> 15; arginfo types written as `@unchecked T` where the builtin checks
    its argument itself). Left on purpose: intl's `$timezone` stays `object|string|null`
    (the VM's check of it gives C's TypeError for an array), `getPartsIterator(int)` is
    master's, and so are `openssl_*()`'s `?string $aad` and `pcntl_signal()`'s `?bool`.
  - (8 Dec, later: 44 -> 30.) The CSV functions, `session_set_save_handler()`,
    `Dom\TokenList` and SPL's quote style now match. `ReflectionMethod::invoke()`/`invokeArgs()`
    and `DatePeriod::__construct()` show their required parameters (`@self-counted`: required
    for Reflection, counted by the function). Found on the way: a builtin parameter skipped by
    a named argument now gets its default *as passed* (`zend_handle_undef_args`), so
    `fputcsv($f, $r, eol: "\r\n")` no longer warns about `$escape`; one with no known default
    throws "must be passed explicitly" (`mt_rand(max: 5)`).
- [ ] SAPIs (from PR #9, whose `php-sapi` crate gave every SAPI one `RequestInfo`): the
  SAPI-internal request structs (the CLI's `Request`, CGI's `RequestInfo`, the built-in
  server's `Request`, Apache's accessors) still exist; move them onto `RequestInfo` with a
  `SapiModule` trait after `sapi_module_struct`. `crates/php-vm/src/include.rs` still
  resolves include paths with `std::fs::canonicalize`, not the realpath cache
  (`tsrm_realpath`); measure before changing it, it is on the include path.
- [ ] A long-running `php -S` dies (`_exit(137)` from the memory limit's hard-limit path)
  after scripts that exhaust a lowered `memory_limit` (`Zend/tests/oom_*`,
  `json_decode_oom_utf8_substitute`); C ends only the request with "Allowed memory size
  exhausted". Found by the shared-server check (every php-src test script in order on one
  `php -S`), which otherwise showed 19 differences against fresh servers before
  `c6419b5a` fixed 5 of them (mbstring regex state), 11 of them also in C's own `php -S`;
  the rest: `Zend/tests/gc/bug70805*`, `generators/gh9801`. Run it again after this.
- [ ] One `#[ignore]`d server test (`TEST_PHP_EXECUTABLE=<debug php> cargo test -p php-cli
  --test suite php_cli_server_tests::server -- --ignored`):
  `header_callback_exception_reaches_the_script` (an exception the header callback throws at
  the first `echo` lets the script go on to the next `echo` before the fatal error; php8.5
  stops at once). (`filter_default_reaches_a_jit_server` was fixed in `b17f52ab8`.)
- [ ] opcache's own JIT (`opcache.jit=tracing|function`) reports "JIT is not available",
  so 5 `ext/opcache/tests/jit` tests skip (bug80426, gh13400, gh21710,
  preload_restart_function_jit, preload_restart_hot_counters). C's CLI default has it
  disabled.
- [ ] Needs host libraries this box does not have (the tests skip): sodium
  AEGIS/IPCrypt/XOF/ML-KEM (libsodium >= 1.0.19/1.0.21; 9 tests); `setlocale(LC_CTYPE)`
  table selection in ext/ctype (lc_ctype_inheritance needs a de_DE locale);
  newer-libzip paths (seekable streams, torrentzip, zstd).
- [ ] No test covers (FEATURE_GAP "Missing"): http `ftp://` proxying; ext/zip callbacks
  when a stream closes the last reference.

## D. Housekeeping

- [ ] Update this file after each evidence run.
- [ ] CI: reuse what php-src's GitHub Actions do (reviewed 24 Nov in `modules/php-src/.github`
  at the pin: `workflows/test-suite.yml`, `actions/*`). Our CI so far is
  `.github/workflows/aarch64-linux.yml`. Worth taking, roughly in this order:
  - The variants of a test run (`actions/test-linux`): the suite again with
    `-d opcache.enable_cli=1`, and with `--repeat 2` (every test twice in one process: the
    per-request state; `php --repeat` and the runner's `--repeat` exist); run-tests.php's
    `-g FAIL,BORK,LEAK,XLEAK --offline --show-slow 1000 --set-timeout 120` and the
    environment `SKIP_IO_CAPTURE_TESTS=1 STACK_LIMIT_DEFAULTS_CHECK=1
    RUN_RESOURCE_HEAVY_TESTS=1`.
  - `OPCACHE_VARIATION`: the file cache primed, then used (after shared memory, and with
    `opcache.file_cache_only=1` both ways). The runner needs `--file-cache-prime` and
    `--file-cache-use` (run-tests.php sets `opcache.file_cache`, `opcache.record_warnings=1`,
    `opcache.jit=0`, `opcache.validate_timestamps=0` when using, and skips the opcache tests).
  - The host setup that turns on tests that skip here (`actions/apt-x64`, `setup-x64`):
    the `de_DE` locale (`language-pack-de`, `locale-gen de_DE`: ext/ctype
    lc_ctype_inheritance), MySQL 8.4 as a service (mysqli and pdo_mysql against MySQL as
    well as MariaDB), the Caddy server for HTTP tests (`actions/setup-caddy`), newer
    library versions on a newer image (libsodium >= 1.0.19 for AEGIS/ML-KEM).
  - The 32-bit job (`LINUX_X32`): the 32-bit-only tests that skip here, on an
    `i686-unknown-linux-gnu` build.
  - `COMMUNITY`: the test suites of real projects run on the built `php` (AMPHP, Laravel,
    ReactPHP, Revolt, Symfony, PHPUnit, ...: `git clone --depth 1`, `composer install
    --ignore-platform-req=php+`, `vendor/bin/phpunit`), and the Symfony demo with preloading.
  - `BENCHMARKING`: `benchmark/benchmark.php` counts instructions under valgrind for
    `Zend/bench.php` and two framework applications through `php-cgi` (50 warm-ups, 50 runs),
    and php-src keeps every commit's numbers in `php/benchmarking-data`: a C baseline per
    commit to compare `perf/bench` with.
  - Scheduling (`workflows/test.yml`, `.github/matrix.php`): a nightly run of every job;
    pull-request labels (`CI: All jobs`) select the heavy ones.
  - Later: sanitizer jobs (ours would be nightly Rust's address sanitizer over the FFI
    code), macOS, Alpine (musl) and FreeBSD builds, the stale-PR and labeler workflows.
    Not applicable: stub/arginfo verification (`verify-generated-files`), the
    bundled-library checks, Windows builds, the C unit tests, the self-hosted benchmark
    (`real-time-benchmark.yml`).
- [ ] CI, low priority (owner, 26 Nov): the x86-64 and AArch64 release jobs keep the binaries
  they built (`php`, `php-cgi`, `php-fpm`) as a downloadable artifact for 90 days
  (`actions/upload-artifact` with `retention-days: 90`, named by architecture and commit), so
  that a past day's build can be fetched and measured without building it again. The jobs keep
  only the PHPT reports (14 days) and the benchmark's profiles (30 days) so far.
- [ ] (8 Dec: `-T` now runs on one module startup, the VM reset between runs as FastCGI's
  workers do; an empty request went from ~1.8 ms to ~0.04 ms in a release build; C ~0.005 ms.) CI `BENCHMARKING` counts too much for us: C's `php-cgi -T <warmup>,<runs>` switches
  callgrind's counting off for start-up and the warm-up runs (`CALLGRIND_STOP_INSTRUMENTATION`,
  `CALLGRIND_ZERO_STATS`, `CALLGRIND_START_INSTRUMENTATION` in `sapi/cgi/cgi_main.c`); ours
  (`crates/php-cli/src/cgi/main.rs`) does not, so start-up and the 50 warm-up runs are in the
  total that `benchmark.php` divides by 50. Our figures are comparable with each other from
  run to run, but not with php-src's in `php/benchmarking-data` (they are about twice the
  request's cost). Issue the three client requests, or count the measured runs alone.
- Rule that stays: never push unless the owner asks (`git push davidbuzz master`).
