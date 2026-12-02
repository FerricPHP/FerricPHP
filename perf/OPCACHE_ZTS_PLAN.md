# Plan: opcache like C's, and a `zts` build

Status: audit done 2026-11-30 on `master` (`1274d250`). Nothing in this plan has been implemented.
The rule this plan follows: any way phprust differs from C PHP that needs explaining, or has side effects C does not have, is a bug. That includes differences that show only under fork, threads, multi-process servers or timing.

Estimates are working days of agent time, done one at a time: one build, test or PHPT run at once, 3 CPUs. "Risk" means risk to `scripts/acceptance.sh` (instruction counts against C).

---

## Part 1: what the audit found

### 1a. Opcache: how ours differs from C

Ours lives in `crates/php-opcache/src/lib.rs` (`ScriptCache`) and `crates/php-ext-opcache/src/lib.rs`. C's lives in `ext/opcache/` (`ZendAccelerator.c`, `zend_shared_alloc.c`, `shared_alloc_mmap.c`, `zend_accelerator_hash.c`, `zend_persist.c`).

All 1092 ext/opcache PHPT tests pass; the baseline lists none. None of them start two processes or threads against one cache, so the suite does not see most of the differences below.

| # | Area | C | phprust now | Visible as |
|---|---|---|---|---|
| D1 | Where the cache lives | One `mmap(MAP_SHARED\|MAP_ANONYMOUS)` segment of `opcache.memory_consumption`, mapped at startup (`accel_startup` → `zend_shared_alloc_startup`), so every forked child (php-fpm, php-cgi with `PHP_FCGI_CHILDREN`, `pcntl_fork`) uses it. | `thread_local! GLOBAL_CACHE: ScriptCache<Rc<CompiledUnit>>`: each process, and each thread, has its own copy. | Each worker compiles every script again. Memory is N× larger. Hit rate and timing differ. |
| D2 | Lifetime | The segment lives while any process maps it and is freed when the last one exits. Restarts empty it in place. | Freed with the thread. The stand-in "shared index" file (`shared_index.rs`) holds only script *names*, so other processes can list them. | `opcache_get_status()` in a child lists scripts whose code that child does not have. |
| D3 | Lock | A `.ZendSem.XXXXXX` file in `opcache.lockfile_path`, unlinked at once. `fcntl` write lock for changes; a read lock on byte 1 per request (`accel_activate_add` / `accel_deactivate_sub`). ZTS adds a readers mutex (`accel_zts_*`). | None. | Restart timing (D5). `opcache.lockfile_path` has no effect. |
| D4 | Invalidation | `zend_accel_discard_script` sets the script's `corrupted` flag and `timestamp = 0`. The entry and its memory stay, counted as `wasted_shared_memory`. When memory is exhausted, a restart is scheduled once wasted memory ≥ `max_wasted_percentage`. | The entry is removed and its memory freed at once (`ScriptCache::remove`). | `wasted_memory`, `current_wasted_percentage`, `free_memory`, `num_cached_scripts`, and when OOM restarts happen. |
| D5 | Restart (`opcache_reset`, OOM, hash full) | `zend_accel_schedule_restart` sets `restart_pending` and `accelerator_enabled = false` *for every process*, for the rest of the current requests. The actual restart happens at the start of a later request, under the lock, and only when no process holds a read lock (`accel_is_inactive`). `force_restart_timeout` (180 s) then kills the lockers (`kill_all_lockers`). | `opcache_reset()` empties this thread's cache immediately. The cache stays enabled for the rest of the request. Only manual restarts are counted, through the index file. | Scripts included after `opcache_reset()` in the same request: C does not cache them, we do. `restart_pending`, `restart_in_progress`, `opcache_enabled`. |
| D6 | Counters | `oom_restarts`, `hash_restarts`, `manual_restarts`, `hits`, `misses`, `blacklist_misses` live in shared memory. `zend_reset_cache_vars` zeroes hits, misses, blacklist misses and wasted memory on restart. | `oom_restarts`, `hash_restarts`, `blacklist_misses` are hard-coded 0. `misses` counts stale lookups, which C does not. | `opcache_statistics`. |
| D7 | Memory accounting | The exact bytes `zend_persist` copied into the segment (`dynamic_members.memory_consumption`). | `src.len() + 1024`, an estimate (`opcache_compile_hook`). Used memory = that sum + 1 MiB. | `memory_usage`, per-script `memory_consumption`, and *which* script is the first refused for lack of memory. |
| D8 | Interned strings buffer | `opcache.interned_strings_buffer` MiB in the segment. Every interned string of every script, plus the permanent strings copied at startup (`accel_copy_permanent_strings`), is shared by all processes. | Not implemented. `interned_strings_usage` reports `used_memory: 1024`, `number_of_strings: 100`, constants. | `interned_strings_usage`. Memory and speed. |
| D9 | Keys | `accel_make_persistent_key`: a relative include gets a key built from the path, cwd, include_path and the including file. Real paths are added as extra keys (`zend_accel_add_key`). `num_direct_entries` and `num_entries` differ. `revalidate_path` changes the lookup order. | One key, the resolved path. `revalidate_path` is not used in lookups. | `num_cached_keys`. Which file a relative include gets after cwd or include_path changes when `revalidate_path=0`. |
| D10 | Time used for checks | `ZCG(request_time)` (`sapi_get_request_time`) for `last_used`, revalidation and `file_update_protection`. | `SystemTime::now()` at each lookup. | `last_used_timestamp`. Whether a file modified during a long request gets cached. |
| D11 | Compiled code storage | Persisted, immutable op arrays, classes and arrays in the segment (`zend_persist.c`). Run-time caches live outside it, per process or thread (`ZEND_MAP_PTR`). | `Rc<CompiledUnit>` on the heap. Run-time caches (`fcall_cache`, `class_cache`, `rt_cache`, `prop_cache`, `method_cache`, tape plans) are `RefCell`s *inside* the op arrays, cleared on every hit (`clear_runtime_caches`). | Memory, and the cost of every cache hit. Cannot be shared across processes or threads as it is. |
| D12 | Preload | Preloaded scripts, classes and functions persist in the segment for all workers. `opcache.preload_user`. `preload_statistics.memory_consumption` is real. | Per thread; with O7 written (not built) the image is shared in the segment and decoded once per process/thread, `preload_user` forks. `memory_consumption` is the image size. | `preload_statistics`. Workers that do not see preloaded code. |
| D13 | Inheritance cache | `zend_accel_inheritance_cache_*`: linked classes stored in the segment. | `crates/php-vm/src/classlink.rs:3828`, per thread. | Same as D1. |
| D14 | JIT buffer | Machine code in a shared executable region of `opcache.jit_buffer_size`. Traces are shared by all processes. | Our tape JIT compiles per thread. `JitBuffer` / `JitTraceTracker` in `php-opcache` are accounting only. | `jit.buffer_free`. Every worker JITs again. |
| D15 | File cache | C's binary format, tied to the build by `system_id`. | Our own format, tied to our build by a fingerprint. | Not a bug: a file cache is only valid for the binary that wrote it, in C too. No change. |

### 1b. Thread safety: what C's ZTS build does, and what we do

| # | State | C ZTS | phprust now | To match C |
|---|---|---|---|---|
| T1 | Build switch | `--enable-zts`. `PHP_ZTS` is `true`, `php -i` shows `Thread Safety => enabled`, and PHPT `SKIPIF` checks see it. | None. | A `zts` Cargo feature. |
| T2 | Request globals (EG, CG, PG, SG, module globals) | TSRM, one copy per thread, initialised per thread (`GINIT`). | Mostly `thread_local!` (193 files use it). Not checked for per-thread first-use set-up. 68 process-wide `static`s (atomics, `Mutex`, `OnceLock`) not yet sorted into "process" and "request" state. | Audit the 68 statics; per-thread init where C has `GINIT`. |
| T3 | Current directory | Virtual CWD per thread (`TSRM/tsrm_virtual_cwd.c`, `VCWD_*`). Shell commands get a `cd` prefix. | `chdir()` calls `std::env::set_current_dir` (`crates/php-vm/src/builtins/core.rs:1597`), which is process-wide. 44 call sites use the process cwd. | Per-thread cwd under `zts`, through every path-taking call. |
| T4 | `max_execution_time` and interrupts | `EG(vm_interrupt)` per thread. Per-thread POSIX timers (`zend_max_execution_timer.c`, `SIGEV_THREAD_ID`). | `INTERRUPT`, `SAFE_POINT`, `TIMED_OUT` are process-wide atomics (`crates/php-vm/src/interrupt.rs`), so one thread's timeout reaches every thread. | Per-thread flags and timers under `zts`. |
| T5 | `setlocale` | **Process-wide in C ZTS too.** `localeconv()` is guarded by `locale_mutex` (`ext/standard/string.c`). | Process-wide (`libc::setlocale`). No mutex. | Add C's mutex; keep it process-wide. (My earlier goal text said `uselocale`, which would differ from C.) |
| T6 | `putenv` / `getenv` | **Process-wide**, guarded by `tsrm_env_lock()`. | Process-wide (`std::env::set_var`). No shared lock. | Add the lock; keep it process-wide. |
| T7 | `umask` | **Process-wide.** `BG(umask)` restores it at request end. | Process-wide. | Check the request-end restore matches; nothing else. |
| T8 | Timezone (`date_default_timezone_set`) | `DATEG(timezone)` per thread. | `thread_local` in php-date (to verify). | Verify only. |
| T9 | Heap / `memory_limit` | A `zend_mm` heap per thread. | Done on branch `single-process-server-pr` (`b8a634e8`, php-memlimit per-thread heaps), not on `master`. | Bring it over. |
| T10 | Opcache under threads | Threads share the segment; readers mutex (`accel_zts_readers_*`). | Per-thread cache (D1). | Falls out of O1 + O7. |

### 1c. Every global, cache and table, by the level C keeps it at

Method: `scratchpad/audit/statics.py` lists every `static` in `crates/php-*/src`, outside tests: **376 thread-locals and 226 process-wide statics**. Of the 226, 110 are constant tables (encodings, vtables, tokens), which C also keeps as static data. The rest were read one by one.

**Group G1: per process in C (MINIT, read-only afterwards), per VM here.** `Vm::with_extensions` (`php-vm/src/ext.rs:854`) runs every extension's full registration for each new `Vm`. Each `Vm` therefore builds its own:
- function, class and constant tables;
- INI registry;
- compile, include and realpath hooks (`php-vm/src/include.rs`);
- stream wrapper registry (`php-streams/src/wrapper.rs`);
- PDO driver registry;
- GC traverse registry;
- extension attribute table;
- DOM and SPL method dispatch tables (`php-ext-dom/src/methods.rs`, `php-ext-spl/src/dispatch.rs`);
- PCRE, intl and openssl one-time state.

C runs MINIT once. In ZTS, each thread gets a shallow copy of the tables whose function and class entries point at the same data (`compiler_globals_ctor`). Behaviour is the same in one process and one thread. In a `zts` build, our MINIT cost and memory would be paid once per thread. Fix: item **Z11**.

**Group G2: in opcache's shared memory in C, per thread here.**
- `GLOBAL_CACHE` and `BLACKLIST` (`php-ext-opcache`);
- `PRELOADED` (`php-vm/src/persistence.rs`);
- `LINKED`, the inheritance cache (`php-vm/src/classlink.rs`);
- `INTERNER`, the permanent interned strings (`php-runtime/src/string.rs`);
- the JIT trace state (`php-vm/src/exec/tape/jit.rs`).

These are D1–D14 above. Fix: items **O1–O8**.

**Group G3: per thread or per request in C, process-wide here.**

| Static | C | Effect here | Fix |
|---|---|---|---|
| `INTERRUPT`, `SAFE_POINT`, `TIMED_OUT`, `TIMER`, `WATCHDOG` (`php-vm/src/interrupt.rs`) | `EG(vm_interrupt)`, `EG(timed_out)`, per-thread timer | One thread's timeout or signal reaches every thread | Z4 |
| `FUNC_TABLE_VERSION` (`php-vm/src/func.rs:21`) | Per-thread run-time cache reset | One thread clearing its caches makes every thread's JIT traces re-check | Z4 |
| `DEFAULT_LOCALE` (`php-intl/src/common.rs:18`) | `INTL_G(default_locale)` per thread, reset per request through the INI | `locale_set_default()` in one thread is seen by others until the request ends | Z2 |
| `ASYNC`, `PENDING` (`php-pcntl/src/signals.rs`) | `PCNTL_G(async_signals)` per thread (signals themselves are process-wide) | `pcntl_async_signals()` in one thread switches every thread | Z2 |
| `CACHE` (`php-date/src/tz/mod.rs:732`) | `DATEG(tzcache)` per thread, freed at RSHUTDOWN | None (the built-in database never changes), apart from memory never freed | Z2, low priority |

**Group G4: per request in C, and reset per request here.** Checked by running the same two requests through C's `php -S` and ours (`scratchpad/audit/req/r.php`): request 1 changes the state, request 2 reports it. The 28 states checked:
- strtok, locale, `putenv`, umask, timezone;
- `mt_rand` and `rand` seeding, INI values, `error_reporting`, error handler, autoloaders;
- `json_last_error`, `preg_last_error`, libxml errors;
- mbstring encoding, substitute character and language; the intl default locale;
- `gc_enable`, constants, cwd;
- the posix, socket and openssl error state, iconv encoding, GMP random state;
- stream wrappers, `error_get_last`, the response code.

**All 28 match php-src master.** `posix_get_last_error()` and `socket_last_error()` keep their value into the next request in 8.5; master clears both in RSHUTDOWN (`ext/posix/posix.c:89`, `ext/sockets/sockets.c:536`), and so do we. No fix needed. Group G4 does not test threads: under `zts`, Z9's stress test repeats this probe with threads running at the same time.

**Group G5: per thread in C, and per thread here.** This is the remaining ~370 thread-locals: extension globals, object store, GC, output, headers, and the streams, phar, DOM, session and mysqli state. Their level matches C. Persistent connections and streams (`PERSISTENT` in `php-ext-pdo`, `php-mysqlnd` `POOL`, `php-curl` share, `php-ext-streams/src/res.rs`) are per thread, as `EG(persistent_list)` is in ZTS.

### 1d. Values that are made up, estimated or approximated

Found by searching for estimate, approximate, hard-coded, "always 0" and "not tracked", and by running the status functions under C and ours on the same script (`scratchpad/audit/probe.php`).

| # | Where | What is made up | C | Measured difference |
|---|---|---|---|---|
| F1 | `opcache_get_status()` (`php-ext-opcache/src/lib.rs` ~1560–1660) | `wasted_memory` 0; `current_wasted_percentage` 0.0; `oom_restarts`, `hash_restarts`, `blacklist_misses` 0; `interned_strings_usage` constant (1024 used, 100 strings); script memory = source length + 1024 | Real shared-memory accounting | See D4–D8. Fix: O1–O6, O9 |
| F2 | `preload_statistics.memory_consumption` (`sync_preload_stats`) | 16384 + scripts + 512 × (functions + classes) | Real bytes | Fix: O7 |
| F3 | `jit` in `opcache_get_status()` | `JitBuffer` / `JitTraceTracker` count bytes the tape JIT never uses | Real JIT buffer | Fix: O8 |
| F4 | `memory_get_usage()`, `memory_get_peak_usage()`, with and without `true` (`php-memlimit/src/counting.rs:271`: "approximates Zend's") | Counted on mimalloc blocks, not Zend MM chunks and bins | `zend_alloc.c` | Same script: C 4336664 / 10485760 / peak 8496632 / 10485760; ours 3874680 / 4194304 / peak 10460336 / 10485760. The point where `memory_limit` is hit therefore differs too. Fix: **M1** |
| F5 | `gc_status()['buffer_size']` | Root buffer growth | `gc_grow_root_buffer` | C 32768, ours 16384 after 20000 cycles. Fix: **M2** |
| F6 | Memory checks before large allocations: mbstring (`php-ext-mbstring/src/mem.rs:36`), xml (`php-ext-xml/src/xml.rs:334`), exif (`php-exif/src/budget.rs`), soap (`php-soap/src/host.rs:232`), `str_repeat`-style helpers (`php-ext-stdstr/src/strings.rs:524`) | Estimated byte counts | The real allocation fails in Zend MM | Which call raises "Allowed memory size exhausted", and at what size. Fix: M1 (with real accounting these become real allocations or exact sizes) |
| F7 | Stack depth limits: `var_dump`/`print_r` (`php-vm/src/builtins/dump.rs:274`), comparisons (`php-vm/src/include.rs:922`), array functions (`php-ext-stdarr/src/stack.rs:17`), `http_build_query` (`php-ext-stdmisc/src/ctx.rs:183`), SPL (`php-ext-spl/src/dispatch.rs:520`), parser (`php-parser/src/parser/mod.rs:144`, `YYMAXDEPTH`) | Bytes per nesting level, estimated | `zend.max_allowed_stack_size` against the real C stack, measured | The nesting depth at which "Maximum call stack size reached" appears. Fix: **M3** |
| F8 | `ctype_*` and case functions under a Latin-1 locale (`php-ctype/src/lib.rs:45`) | An approximation of glibc's tables | glibc's real tables for the active locale | Classes of bytes 0x80–0xFF under non-UTF-8 locales. Fix: **M4** |
| F9 | `php-openssl/src/value.rs:96` | Float to string "approximation" | `smart_str_append_double` | To check: which outputs differ. Fix: M4 |
| F10 | `php-vm/src/interrupt.rs:705` (`zend_fcc_equals` approximated), `php-vm/src/classlink.rs:1168` (`INHERITANCE_UNRESOLVED` approximated), `php-vm/src/fiber.rs:384` (timing on resume), `php-streams/src/value.rs:209` (modular arithmetic) | Approximations of C helpers | The C helper | To check case by case. Fix: M4 |
| F11 | `php-vm/src/reflection/function.rs:71` | Parameter doc comments are not kept by the compiler: `ReflectionParameter::getDocComment()` reads the source file again at call time (`reflection/source.rs`) | C stores `doc_comment` on each parameter at compile time | Wrong once the file has changed or been deleted while opcache still serves the old code. Fix: M4 |
| F12 | `PHP_ZTS`, `PHP_DEBUG` | Registered as `int(0)`, and as `"0"` inside ini files | `REGISTER_BOOL_CONSTANT`: `bool(false)`, and `""` in ini files | **Fixed** on `master`, not yet committed (see Part 5) |

---

## Part 2: the work, as items you can pick

### Opcache

| Item | What | Fixes | Depends on | Estimate | Risk |
|---|---|---|---|---|---|
| **O1** | Shared segment and lock: `mmap` shared anonymous memory at process startup, sized by `memory_consumption`. A shared-globals struct holds counters, restart state and times. A `.ZendSem` lock file in `lockfile_path`. Per-request read lock on byte 1. Freed when the last process exits. Replaces `shared_index.rs`. | D2, D3 | — | 2–3 days | Low (startup only) |
| **O2** | The shared hash table as `zend_accelerator_hash.c`: prime sizes, entries kept until restart, extra keys, `accel_make_persistent_key`, `revalidate_path`. | D9 | O1 | 1–2 days | Low |
| **O3** | Invalidation as C: `corrupted` flag, `timestamp = 0`, wasted memory, `schedule_restart_if_necessary`. Request time for every check. | D4, D10 | O2 | 1 day | Low |
| **O4** | The restart protocol: `restart_pending` and the cache disabled in every process. Restart at a later request start when no process is inside (`F_GETLK`). `force_restart_timeout` and `kill_all_lockers`. OOM, hash and manual reasons and counters. `zend_reset_cache_vars`. `last_restart_time` rules. PCRE cache reset on restart. | D5, D6 | O1–O3 | 1–2 days | Low |
| **O5** | Interned strings in the segment: a shared interned-string table in `interned_strings_buffer` (`accel_new_interned_string`), with permanent strings copied in at startup. `ZStr` already has an uncounted-block tag (`01`, "never touched"), which makes this cheaper than I first thought. | D8 | O1 | 3–5 days | Medium (`ZStr` hot paths) |
| **O6** | Persist compiled scripts into the segment (`zend_persist.c`): op arrays, functions, classes, constant arrays and strings copied in once, immutable, read by every process with no refcount writes. Sub-steps:<br>(a) move the run-time caches out of `OpArray` into per-process/per-thread slots (C's `ZEND_MAP_PTR`), so a cache hit no longer clears them. 30 VM files read these caches: **4–6 days**;<br>(b) immutable arrays (`ZArray` has only the empty one today): **2–3 days**;<br>(c) `Rc`/`RefCell` in `CompiledUnit`, `UserFunction`, `DeclTable` replaced by pointers into the segment for persisted code. php-vm has 850 `Rc<` uses; a fraction are on this path: **5–8 days**;<br>(d) the port itself: `zend_persist.c`, `zend_persist_calc.c`, `zend_shared_alloc.c` (2,960 lines of C), with exact memory accounting from the copy: **3–4 days**;<br>(e) the inheritance cache in the segment: **1–2 days**. | D1, D7, D11, D13 | O1, O5 | **3–4.5 weeks** (15–23 days) | **High**: compiler, `exec.rs`, php-runtime refcounting. Acceptance must be re-measured after each sub-step. |
| **O7** | Preload into the segment: preloaded code for all workers, `opcache.preload_user`, real `preload_statistics`. | D12 | O6 | 3–5 days | Medium |
| **O8** | JIT code in a shared executable region, traces shared across processes, real `jit` status numbers. | D14 | O6 | 1–2 weeks | High (JIT) |
| **O9** | `opcache_get_status()` / `opcache_get_configuration()` fields from the real data, with no constants left. Mostly done by O1–O7 as they land; this is the final sweep. | D6–D8, D12 | O1–O7 | 0.5 day | Low |

### ZTS build

| Item | What | Fixes | Depends on | Estimate | Risk |
|---|---|---|---|---|---|
| **Z1** | A `zts` Cargo feature, off by default. `PHP_ZTS`, `ZEND_THREAD_SAFE`, `php -i`. The PHPT runner able to run with a `zts` binary. | T1 | — | 0.5 day | None (default build unchanged) |
| **Z2** | Move the group G3 statics (intl default locale, pcntl async signals, tz cache) to per-thread state, and give per-thread first use the set-up C does in GINIT. | T2, T8 | Z1 | 2–3 days | Low |
| **Z3** | Virtual CWD under `zts`: `chdir`, `getcwd`, every path-taking call (streams, include, dir functions, `realpath`, `proc_open`, the shell `cd` prefix). | T3 | Z1 | 3–5 days | None in the default build |
| **Z4** | Per-thread interrupt and timeout flags, and per-thread timers, under `zts`. | T4 | Z1 | 2–3 days | None in the default build (behind `cfg`) |
| **Z5** | C's locks for locale, environment and umask, with process-wide behaviour kept as C has it. | T5–T7 | Z1 | 0.5–1 day | None |
| **Z6** | Bring the php-memlimit per-thread heaps over from `single-process-server-pr`. | T9 | — | 0.5 day (already written and tested) | Low |
| **Z7** | Opcache shared between threads: the readers mutex and thread-safe access to the segment. | T10 | O1–O4 (full sharing needs O6) | 2–3 days | Medium |
| **Z8** | A C ZTS oracle: build php-src with `--enable-zts` from a copy in the scratchpad (never in `modules/php-src`). ~1 hour of build at 3 jobs. | Testing | — | 0.5 day | None |
| **Z9** | Stress test: at least 3 threads running mixed scripts (`chdir`, `setlocale`, `putenv`, `umask`, timezones, timeouts, includes with opcache). Each thread's output must match C ZTS for the same scripts. | Testing | Z1–Z5, Z8 | 1 day | None |
| **Z10** | Single-process server with `PHP_THREADS > 1`, using the threading code from PR #47's `c20c8ffd` (removed in `b724a612`). | The server goal | Z1–Z6, Z9 | 0.5 day | None |
| **Z11** | MINIT once per process: the function, class and constant tables, the INI registry and the extension registries built once, then shared read-only by every `Vm` (C's `compiler_globals_ctor` copy), instead of each `Vm` running every extension's registration again (group G1). | G1 | Z1 | 4–6 days | Medium (start-up path, table lookups) |

**Z11 findings (read from the code, no build; to be measured).**

- Module startup already runs once per *thread*, not per request: `php -S` and php-cgi/FastCGI keep one `Vm` per worker thread and `Vm::request_reset` it between requests (`72a3245f`, `c3825834`). A `zts` server with N workers therefore pays N module startups at boot (about 22 M instructions each when `72a3245f` measured it, a few ms), plus N copies of the tables in memory.
- A table shared by every thread cannot be built from today's types. `ZStr` is `!Send` with a non-atomic refcount (`php-runtime/src/string.rs`); `Func::Builtin(Rc<Builtin>)` carries `Cell`/`OnceCell`/`RefCell` caches filled on first call; `Rc<Class>` carries per-request state (`defaults`, `enum_cases`, `StaticProp::cell`, `linked`). Putting any of them in a `static OnceLock<Arc<..>>` is unsound, and making the refcounts atomic would cost the NTS hot paths the plan forbids.
- `Extension::register` writes straight into the `Vm` (`ModuleBuilder` holds `&mut Vm`), and 53 extensions run arbitrary code there (thread-locals, hooks, `vm.ext` state), so a table copied from another `Vm` would skip that work.
- What a later step needs: (1) a `Send + Sync` descriptor split out of `Builtin` (name, flags, handler, stub text), with the parsed `Signature` and its caches per thread; (2) permanently interned (uncounted) `ZStr` names and scalar constants, which are safe to share; (3) `ModuleBuilder` recording its calls into a process-wide `OnceLock<ModuleRegistry>` of such descriptors, replayed into each thread's `NameMap`s, and checked against the extension list; (4) the per-thread `Rc<Class>` instances still built per thread (their state is per request), from shared method-descriptor lists. Function lookup keeps the per-`Vm` `NameMap`, so no hot path gains a hop.
- Done now (safe, no behaviour change): `IniRegistry::register` no longer copies each default to hand it to its own handler, and `register_module` tests the last module first (directives arrive grouped by module); `register_internal_attribute` (the one registry that is already process-wide) skips its write lock when the attribute is already registered, so a thread starting up no longer blocks other threads' compiles.

### Made-up values (Part 1d)


| Item | What | Fixes | Depends on | Estimate | Risk |
|---|---|---|---|---|---|
| **M1** | Memory accounting as `zend_alloc.c`: `memory_get_usage()` and peak with and without `true` from chunks, pages and bins as Zend MM counts them, and the `memory_limit` fatal at the same allocation as C. The estimated checks in mbstring, xml, exif, soap and stdstr become real. | F4, F6 | — | 1–2 weeks | **High** (allocator hot path) |
| **M2** | GC root buffer sizing and growth as `zend_gc.c` (`gc_grow_root_buffer`, `GC_THRESHOLD_*`). | F5 | — | 0.5–1 day | Medium (GC path) |
| **M3** | Stack limits as C: `zend.max_allowed_stack_size` and `zend.reserved_stack_size` against the real stack (`zend_call_stack_overflowed`), with the per-level estimates removed. | F7 | — | 2–4 days | Medium |
| **M4** | The remaining approximations: Latin-1 `ctype` tables from glibc, openssl float formatting, `zend_fcc_equals`, `INHERITANCE_UNRESOLVED`, fiber timing, stream modular arithmetic, parameter doc comments stored at compile time. Each is first checked against C, and fixed where it differs. | F8–F11 | — | 3–5 days | Low |

---

## Part 3: groupings to choose from

| Option | Items | What you get | Estimate |
|---|---|---|---|
| **A. Opcache behaves like C across processes** | O1–O4, O9 | Lifetime, lock, invalidation, restarts and status all match C. Compiled code is still one copy per process. | **6–9 days** |
| **B. Opcache stores like C** | A + O5 + O6 | One compiled copy for all processes; memory and hit cost like C. | A + **3.5–5.5 weeks** |
| **C. All of opcache** | B + O7 + O8 | Preload and JIT shared as well. | B + **2–3 weeks** |
| **D. `zts` build, without a shared opcache** | Z1–Z6, Z8, Z9 | Threads are safe and match C ZTS, but each thread has its own opcache (D1 remains). | **9–14 days** |
| **F. Made-up values** | M1–M4 | Memory numbers, `memory_limit`, GC and stack limits, and the smaller approximations match C. | **3–4.5 weeks** |
| **E. Threaded server** | D + Z7 + Z10, with A (B for full sharing) | `PHP_THREADS > 1` in the single-process server. | D + A + 3 days (+ B for full sharing) |

Suggested order, if you take more than one: **A → D → E (with A only) → B → C**. A is small and fixes the visible process-level behaviour. D is mostly behind `cfg(feature = "zts")`, so it cannot slow the default build. B is the big, risky one, and is best done once the rest is settled.

## Part 4: checks for every item

- `cargo fmt && cargo clippy --all-targets -p <crate> && cargo test -p <crate>`.
- PHPT: `ext/opcache` (1092 tests) plus `scripts/affected.py --phpt`, compared against `phpt-baseline.txt`.
- `scripts/acceptance.sh` after any item marked Medium or High risk.
- New Rust tests for multi-process behaviour (fork, then check status, invalidation and restart in parent and child), with expected values from `/usr/bin/php8.5 -d memory_limit=1G` run with `opcache.enable_cli=1` and `pcntl_fork`. For thread behaviour, the expected values come from the C ZTS build (Z8).

## Decisions for you

1. Which options or items to do, and in what order.
2. T5–T7: match C exactly (locale, environment and umask stay process-wide, with C's locks), or go further than C (`uselocale` per thread)? This plan assumes **match C**.
3. D15 (file cache format): this plan leaves it as it is.

## Part 5: progress log

| Date | Item | State |
|---|---|---|
| 2026-11-30 | Audit 1c, 1d | Done: written above |
| 2026-11-30 | F12 (`PHP_ZTS`, `PHP_DEBUG` booleans) | Fixed: `php-vm/src/builtins/core.rs`, `php-cli/src/config.rs`; tests `ct_constants::build_constants_are_booleans`, `config::tests::boolean_startup_constants_read_as_empty` |
| 2026-11-30 | O1–O4, O9 (Option A: shared SHM segment, lock, hash table + relative keys, invalidation/wasted memory, deferred restart protocol, request_time, real status/config/info) | Done: `php-opcache/src/shm.rs`, `php-ext-opcache/src/lib.rs`, `php-vm/src/{lib,vm,include}.rs`, removed `shared_index.rs`; tests in `shm::tests` + `php-cli/tests/opcache_multiprocess.rs` (`pcntl_fork`, `--repeat`, `revalidate_path`, `max_file_size`, `php -S` pre-forked workers) verified identical to `/usr/bin/php8.5` |
| 2026-11-30 | Z1–Z7, Z9 (`zts` Cargo feature, Group G3 statics per-thread, virtual CWD via `php-support::vcwd`, per-thread interrupts & `CLOCK_BOOTTIME` timers, locale/env/umask mutexes, `php-memlimit` per-thread heaps, opcache SHM `local_readers` refcount, 4-thread stress tests) | Done: `php-support/src/vcwd.rs`, `php-vm/src/{interrupt,func,builtins/core,include}.rs`, `php-streams`, `php-stdmisc`, `php-intl`, `php-pcntl`, `php-date`, `php-memlimit`, `php-opcache/src/shm.rs`, `php-ext-opcache`, `php-cli/tests/zts_threads.rs`; all ZTS & NTS tests pass |
| 2026-11-30 | O5 (shared interned strings: `interned_strings_buffer` region in the segment with hash-chain table of uncounted `ZStr` blocks, `accel_new_interned_string` hook into `php-runtime::string` interner, `accel_copy_permanent_strings` at startup, save/restore state across restarts wiping post-startup strings, real `interned_strings_usage` + phpinfo rows) | Done: `php-runtime/src/string.rs` (uncounted-block helpers + hook), `php-opcache/src/shm.rs` (`intern_string`, `find_interned`, save/restore), `php-ext-opcache/src/lib.rs`; tests `shm::tests::interned_strings_buffer_shares_across_fork_and_restores_on_restart`, `opcache_multiprocess`, ZTS stress all pass |
| 2026-12-01 | M2 (GC root buffer sizing & growth matching `zend_gc.c`: `note_new_slot` `used >= buf_size` boundary + `gc_pass` accounting for garbage objects/arrays and dynamic-property tables `obj->properties` in `GC_G(buf)`) | Done: `php-vm/src/gc.rs`, `php-vm/src/gc/collect.rs`; test `gc::tests::root_buffer_growth_matches_zend_gc` verified against `/usr/bin/php8.5` |
| 2026-12-01 | M4 (F8–F11 approximations: verified `php-ext-ctype` already calls libc `matches_locale` for bytes `>= 0x80` and `interrupt.rs` uses exact `fcc_equals` on resolved calls; replaced `php-openssl` float formatting approximation with `php_runtime::float::format_double_h`; aligned `php-streams` `float_to_long` with `zend_dval_to_lval_slow`; captured `ParamInfo::doc_comment` at compile time + bytecode cache v5, removing `reflection/source.rs` disk re-read) | Done: `php-openssl/src/value.rs`, `php-streams/src/value.rs`, `php-vm/src/{opcode,compiler/decl,reflection/function,reflection/source,bytecode_cache/*}.rs`; tests `php-openssl`, `php-streams`, `reflection_semantics`, `bytecode_cache` all pass |
| 2026-12-03 | O6 (serialized form, not yet the persisted form) | Written, **not built or run yet**: a script cached in the segment carries its bytecode image (`bytecode_cache::encode`, prefixed by the compile fingerprint) in a payload region mapped after the accounted `memory_consumption` bytes (never charged, so every `opcache_get_status()` figure is unchanged; emptied by a restart). Another process or thread that finds the script decodes it instead of compiling the source again (`unit_from_shm_payload`), also for the deleted-file include with `validate_timestamps=0`; no payload (not serializable, region full, other fingerprint, anonymous-class counter differs) falls back to the former per-process compile. Sub-steps (a)–(e) of O6 (immutable shared op arrays with no per-process decode) are still open: each process still holds its own `Rc<CompiledUnit>`. Files: `php-opcache/src/shm.rs` (`set_payload`, `SharedScript::payload`), `php-ext-opcache/src/lib.rs`; tests `shm::tests::a_payload_*`, `opcache_multiprocess::a_script_compiled_by_a_child_is_served_to_the_parent_from_shm` |
| 2026-12-04 | O7 (preload image in the segment) | Written, **not built or run yet**: the declarations an `opcache.preload` script made (`PersistentDeclarations`: functions, classes, aliases, units, halt offsets, listing) are serialized (`bytecode_cache::{encode,decode}_declarations`, prefixed by the compile fingerprint) into the payload region as the *preload image* (`Shm::set_preload`/`preload`; a restart keeps it, never charged). Whoever starts later loads it instead of running the script: `php_vm::{set_shared_preload, publish_shared_preload, Vm::load_shared_preload}` hooks, registered by `php-ext-opcache` after segment startup, so the server crate needs no opcache dependency (`php-server-single` `run_preload`: the first thread runs the script and publishes, later threads decode). `opcache.preload_user` as root now follows `accel_finish_startup_preload_subprocess`: fork, `setgid`/`initgroups`/`setuid` in the child, which preloads and publishes; the parent waits and loads the image (CLI only; the multithreaded server keeps refusing it). `preload_statistics.memory_consumption` is the image size when there is one (F2); aliases are now listed after the classes as php-src does. **Caveat:** the classes are still per-thread `Rc` values, so this is "decode once per process/thread from the segment, install per request", not shared class tables; the image is not charged to `used_memory`. No image (unserializable value, region full, other fingerprint) falls back to running the script per process/thread. Files: `php-opcache/src/shm.rs`, `php-vm/src/{bytecode_cache/*,persistence}.rs`, `php-ext-opcache/src/lib.rs`, `php-cli/src/preload.rs`, `servers/single-process/src/php.rs`; tests `shm::tests::a_preload_image_*`, `preload_persistence::a_serialized_preload_image_installs_like_the_original`, `opcache_multiprocess::preloaded_declarations_are_visible_to_requests_and_forked_children` |
