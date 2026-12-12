# TODO — phprust (entire project)

The action-ordered work queue, by impact. It lists only work that is not finished: a
completed item is deleted, not ticked (finished work is in git history and
`FEATURE_GAP.md`). `FEATURE_GAP.md` is the per-area table with % and priority; its %
column is refreshed from a PHPT run by `scripts/update_feature_gap.py`. The work that
makes the executor's data C's is planned in `ALIGNING_DATA.md`, not here.

Status: [ ] open · [~] in progress · [-] blocked/awaiting.
Last updated 13 Dec 2026.

## A. Next

- [~] **FPM** (in scope since 22 Nov, owner): `php-fpm` is done (see FEATURE_GAP), with
  the end-to-end test `crates/php-cli/tests/fpm_e2e.rs` (nginx -> php-fpm). Open:
  - `get_browser()` is 30 times slower than C (1.1 s against 0.03 s on the test
    browscap.ini in a release build, 14 s in a debug build), so `gh12621.phpt` times
    out in debug runs (`php-stdmisc` browscap matching, not FPM).
  - The slowlog trace is written by the worker at its next safe point, so a builtin
    that blocks (`sleep()`) shows its caller, not itself (C reads the stopped worker
    by ptrace).
- [~] Re-derive the 8.3 data with 8.5.12 (owner, 22 Nov). Done: php-hash vectors, php-filter
  HTML/Unicode tables, php-ctype/php-json/php-filter `oracle.txt` (only filter's differed;
  its replay now matches 8.5 on every record). To do: the other oracle fixtures recorded
  from 8.3 (php-sodium, php-fileinfo, php-support fmt/ini cases,
  php-intl constants, php-mbstring and the php-stdstr/stdarr/stdmisc fixtures) with
  `/usr/bin/php8.5`, re-check the "(8.3)" expected outputs in the php-vm tests, and fix
  toward 8.5/master whatever then differs. About 60 lines under `crates/` still name 8.3
  or 8.3.6.

## B. Performance beyond the benchmark inputs

- [ ] Per-request state in long-running workers: `php -S`, php-cgi's FastCGI loop and
  php-fpm keep one VM per worker and reset it (`Vm::request_reset`, as mod_php does)
  instead of making a new VM per request. The check: every php-src test script run in
  order on one `php -S` against a fresh server per script (scripts whose two fresh runs
  agree); still to do: act on its differences, and the cost of an empty request
  (`request_reset` rebuilds tables such as `CallBufs` and `ExtState`).
- [ ] `unserialize()` about 5.3× C (25 Nov): the two-pass node tree; look at the
  representation before micro-fixing it.
- [ ] Memory allocator (FEATURE_GAP 50%): the per-allocation cost (about 81 -> 30
  instructions) is a design estimate; profile the release build and set the % from it.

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
    an opcache restart: preloading is wired for the CLI only, not for `php -S`, php-cgi or
    FPM). All three are skipped in the default run.
  - the observer variant (`-d zend_test.observer.enabled=1 -d
    zend_test.observer.show_output=0`): `ext/openssl/tests/bug79881` and
    `ext/standard/tests/serialize/bug81142` compare `memory_get_usage()` before and after
    (192 bytes more with the observer on).
- [ ] **Preloading, found with a Symfony application's preload file** (1,750 classes; it
  preloads and runs since `f81aea0d`). Open:
  - `get_declared_classes()` in a request does not list what C lists for preloaded
    code: a class alias made by the preload script (C lists its lowercase key where
    `class_alias()` ran) and a preloaded anonymous class.
  - The same list without preloading: C lists an anonymous class from the moment its
    file is compiled, in the file's order (`class A {} function mk() { return new class {};
    } class_alias('A', 'X');` gives `A, class@anonymous, x` before `mk()` ever runs); ours
    lists it only once its `new` has run, and last (`A, x`, then `A, x, class@anonymous`).
    `Vm::order_unit_classes` (include.rs) leaves anonymous classes out.
  - Preloaded classes are linked again in every request (`install_persistent_declarations`),
    where C links them once at startup: the same result, but a cost per request that grows
    with the preload. Not measured yet.
  - Not ours to fix: php-src master warns that a class implementing
    `SessionHandlerInterface` lacks `create_sid()` (8.5 does not), and a Symfony 8.1
    application in debug mode turns that warning into an exception.
- [ ] **Object numbers after a container of mixed objects is released** (27 Nov). A
  destructor runs at the executor's next safe point, not inside the release, so an object
  with `__destruct()` gives its number back after the objects without one that were
  released with it: `class B { function __destruct() {} } class A {}` then, with numbers 1
  and 2 free, `$arr = [new B, new A]; unset($arr); $x = new stdClass; $y = new stdClass;`
  gives `$x` number 1 under C and 2 under ours. Seen through `var_dump()` and
  `spl_object_id()`. A closure or an object holding the last reference to one such
  object is in C's order already.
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
- [ ] **The stack trace of a memory-limit fatal.** With `fatal_error_backtraces` on (the
  default), C 8.5 prints one frame under "Allowed memory size of N bytes exhausted", then
  `{main}`: the builtin that was allocating (`#0 t.php(3): range(1, 200000)`,
  `str_repeat('a', 8000000)`, `array_fill(0, 200000, 1)`) or, when user code allocated,
  the function it runs in. Ours names the user function that called the builtin instead
  (`range()`, `array_fill()`: `#0 t.php(4): g()`), or the builtin and then every frame
  under it (`str_repeat()`). The size a growing array asks for differs too (`$x[] = $i`
  past the limit: "tried to allocate 2097152 bytes" against C's 2101248).
- [ ] **Reflection of internal functions against C** (27 Nov;
  `crates/php-cli/tests/differential/refldiff.py` dumps every parameter of every internal
  function and method under both and compares). Of 5,594 parameters both know, 154 differ
  from PHP 8.5 (some will be php-src master's own changes: to be separated). A generator of
  test doubles or proxies reads exactly this; a missing default made one declare
  `SplFileInfo::setFileClass()` incompatibly and ended a framework's test run (the
  `X::class` defaults are fixed).
  - 77 defaults shown as their value where C shows the stub's text (`int $flags = 0` for
    `= SORT_REGULAR`, `= 4096` for `= FilesystemIterator::KEY_AS_PATHNAME |
    FilesystemIterator::CURRENT_AS_FILEINFO | ...`), with `isDefaultValueConstant()` false:
    the SPL binding (`php-ext-spl/src/dispatch.rs`, `signature()`) evaluates each stub
    default and writes the literal back. Passing the stub's text through needs the VM's
    signature parser checked for quoted commas and escapes (`","`, `"\\"`), and `A|B`
    printed as gen_stub prints it (`A | B`: Phar's too).
  - 53 types (`mixed` where C has `BcMath\Number|string|int`, ...), names or optionality.
  - 18 with no default where C has one (`fgetcsv()`'s `string $separator = ","` is
    `UNKNOWN` in ours), and 6 strings in single quotes where the stub has double.
- [ ] SAPIs (from PR #9, whose `php-sapi` crate gave every SAPI one `RequestInfo`): the
  SAPI-internal request structs (the CLI's `Request`, CGI's `RequestInfo`, the built-in
  server's `Request`, Apache's accessors) still exist; move them onto `RequestInfo` with a
  `SapiModule` trait after `sapi_module_struct`. `crates/php-vm/src/include.rs` still
  resolves include paths with `std::fs::canonicalize`, not the realpath cache
  (`tsrm_realpath`); measure before changing it, it is on the include path.
- [ ] Startup warnings in php-cgi: an invalid INI value given with `-d` (`pcre.backtrack_limit
  =xyz`) is reported before the output and as text; php-cgi 8.5 prints it after the output
  and as HTML (`html_errors=1` in CGI).
- [ ] A long-running `php -S` dies (`_exit(137)` from the memory limit's hard-limit path)
  after scripts that exhaust a lowered `memory_limit` (`Zend/tests/oom_*`,
  `json_decode_oom_utf8_substitute`); C ends only the request with "Allowed memory size
  exhausted". Found by the shared-server check (every php-src test script in order on one
  `php -S`), which otherwise showed 19 differences against fresh servers before
  `c6419b5a` fixed 5 of them (mbstring regex state), 11 of them also in C's own `php -S`;
  the rest: `Zend/tests/gc/bug70805*`, `generators/gh9801`. Run it again after this.

- [ ] `gc_status()["roots"]`: php-src buffers an array that `implode()` releases with
  `GC_TRY_DTOR_NO_REF` (`$c = explode(",", "a,b,c"); implode(",", $c);` adds a root there,
  none here). `gc_collect_cycles()` results are not affected (cycles always pass through
  an object or a reference here).
- [ ] `$g .= $g` with `$g` undefined and an error handler that throws: C reads the right
  operand first (the handler throws), suppresses the left operand's warning while the
  exception is pending and stores `""`; ours stops at the first warning. (The other
  compound assignments now store their result before throwing, as php-src does.)

- [ ] `php -S` (CLI built-in web server row): its "Missing" note (session cookies, the
  header callback when output sends the headers, the "output started at" location, the
  `ignore_user_abort` bailout) dates from 3 Nov, and every run `sapi/cli` test passes;
  check each and fix or remove it.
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
- [ ] Compile-time "Cannot use temporary expression in write context" for a write to a
  property of a constant's object (`EN::A->dyn = 1;`, `C::K->x = 1;`): C raises the
  compile error; ours reaches the run time and throws "Cannot create dynamic property".
  (The `gh10497*`, `varSyntax/writeToTempExpr` and `pipe_operator/gh22490` tests pass.)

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
- [ ] CI `BENCHMARKING` counts too much for us: C's `php-cgi -T <warmup>,<runs>` switches
  callgrind's counting off for start-up and the warm-up runs (`CALLGRIND_STOP_INSTRUMENTATION`,
  `CALLGRIND_ZERO_STATS`, `CALLGRIND_START_INSTRUMENTATION` in `sapi/cgi/cgi_main.c`); ours
  (`crates/php-cli/src/cgi/main.rs`) does not, so start-up and the 50 warm-up runs are in the
  total that `benchmark.php` divides by 50. Our figures are comparable with each other from
  run to run, but not with php-src's in `php/benchmarking-data` (they are about twice the
  request's cost). Issue the three client requests, or count the measured runs alone.
- Rule that stays: never push unless the owner asks (`git push davidbuzz master`).
