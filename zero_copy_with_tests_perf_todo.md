# Zero-Copy Fast Paths with Differential Correctness Testing — Performance TODO

Strategy and prioritized backlog for applying the **"fast no-copy / in-place path guarded by exact observability checks + differential oracle testing"** architecture across FerricPHP to achieve 2×–10× speedups over C PHP on targeted operations while keeping byte-for-byte PHP parity and protecting whole-app L1i/IPC.

> **Reference baseline:** `master` `452418e0f` (30 Dec 2026) and `TODO.md` §A measurements (`6dc5c71a8`, 26 Dec 2026: `timing.py` ops+suite **0.81× C**, cached WordPress/MediaWiki **1.20× C** instructions / **1.62× C** cycles / **2.18×–2.84× C** L1i misses / IPC **0.50** vs C's **0.69**).

---

## 1. The Architectural Pattern

C PHP buys correctness cheaply in code by doing **eager general-case work** upfront: `SEPARATE_ARRAY` before checking if a key exists, building `var_hash` tables before seeing a backreference, allocating frames/copies before checking whether anything changes.

The pattern flips that into four steps:

1. **Zero-copy / in-place common path:** Skip allocations, copies, and bookkeeping when the common case needs none (e.g., mutating a uniquely held `rc == 1` buffer/array in place, reading arguments directly from `ExecuteData` slots, or skipping separation on a no-op write).
2. **Exact observability guard (1–3 instructions):** Enumerate *every* way a PHP program can observe the shortcut and guard on it before taking the fast path.
   - **Proven examples already in FerricPHP:**
     - `unserialize()` (`crates/php-vm/src/builtins/serial/direct.rs`): skips `var_hash` tracking and builds values once, bailing to `places.rs` on `r:`/`R:` or errors (**2–3× slower than C → 0.54–0.75× C**).
     - PR #201 `separate_unwritten()` / `HashTable::copy_differs()`: avoids `SEPARATE_ARRAY` on no-op writes (`unset($a['missing'])`, `$a + $a`, 0-arg `array_push()`, 1-element `asort()`) except when `pos >= used` or a hash has holes (`array_rand()`), giving **~251 vs ~729 instr** on `$h + $h`.
     - `ZArray::make_mut` / `ZStr::make_mut` (`crates/php-runtime/src/string.rs:2475`): in-place mutation when `is_counted() && refcount() == 1`.
   - **Critical observability rule (`debug_zval_dump()` — commit `699f1eca5`):** Returning `s.clone()` (refcount bump) where C returns a fresh string (`ZStr::new`) is **observable via `debug_zval_dump()`** when the caller still holds a reference (`rc >= 2`). However:
     - Returning `s.clone()` *is* C-identical wherever C uses `zend_string_copy` (`trim`/`ltrim`/`rtrim`/`chop`, `addslashes`, `nl2br`, `htmlspecialchars`, `html_entity_decode`, `strtr`, `strtolower`/`strtoupper` unchanged).
     - **Stealing or mutating a uniquely held temporary (`rc == 1`) in place is 100% invisible even to `debug_zval_dump()`**, because `rc` remains `1` and the temporary dies at call end.
3. **`#[cold] #[inline(never)]` slow-path fallback:** Keep every edge-case path out of line so hot `.text` stays compact in L1i.
4. **L1i / whole-app discipline:** Because cached WordPress/MediaWiki cycles are currently bottlenecked by L1i misses (**2.18×–2.84× C**), fast paths inside **builtins** (`php-stdstr`, `php-stdarr`, `php-json`, `php-pcre`, `php-sqlite`) are almost pure upside, whereas fast paths inside the **VM dispatch loop** (`zend_execute.rs`) must never bloat hot handler `.text` and must be verified with `perf stat` (cycles + L1i misses), not just microbenchmark instructions.

---

## 2. Four-Part Correctness & Safety Contract

Every fast path added under this strategy **must** satisfy all four gates before landing:

1. **Documented observability invariant:** A doc comment listing *every* observable PHP channel checked by the guard:
   - refcount / separation (`debug_zval_dump()`, copy-on-write),
   - internal array pointer (`key()`, `current()`),
   - hash holes (`array_rand()` with fixed seed),
   - GC root counts & destructor timing (`gc_status()['roots']`, `__destruct()` order),
   - aliasing via references (`&$x`, `$a += $a`, `$a['x']['y'] += $a`),
   - exceptions, warnings/deprecations, `strict_types` coercions, `memory_limit`, observers, and `debug_backtrace()`.
2. **Targeted boundary oracle tests:** Deterministic PHP scripts run against `/usr/bin/php8.5 -d memory_limit=1G` (or `modules/php-src` master where they differ) that explicitly exercise every guard boundary and bailout edge case.
3. **Differential randomized fuzzer:** A small generator (matching PR #201's 20,000 random array programs and PR #203's 1,500 random GC programs) running randomized combinations of temporaries, shared variables, references, exceptions, destructors, and `debug_zval_dump()` against `/usr/bin/php8.5 -d memory_limit=1G` to catch leaks human-written tests miss.
4. **Dual performance gate (before & after on release builds):**
   - Micro / targeted workload instruction counts (`perf/bench/acceptance.py` and targeted scripts via `perf stat -e instructions:u`), **and**
   - Whole-app cached instruction count + cycles + L1i misses (`perf/bench/timing.py` / `perf stat`) to confirm zero L1i regression.

---

## 3. Prioritized Candidate Table

| Priority | Area / Candidate | Current State & Cost vs C | Zero-Copy / In-Place Opportunity | Observability Guards | Expected Gain | Status |
|---|---|---|---|---|---|---|
| **1 (Top)** | **Builtin function & method call dispatch** (`php-vm`: `zend_icall_direct_ex`, `zend_do_fcall_method`, `zend_do_mcall_lean`, `Generator::send`) | Direct internal call **~265 vs ~50 instr**; method call **~400–2,150 vs ~150**; `Generator::send()` **4.9× C** (`TODO.md:75,114`, `perf/BUILTIN-METHOD-CALLS.md`). `Generator`/`Fiber`/`Closure` excluded from `record_frame_class()` (`zend_execute.rs:9210`); handlers re-parse `Args` already checked by VM. | **1A:** In-place fast path for `Generator::send()`/`next()`/`valid()`/`current()`/`key()` bypassing `PendingCall`/`PreparedCall`/`ParamInfo` clones & old `Frame` on plain yielded generators (reusing `gen_step()`). **1B:** Shrink/streamline `zend_icall_direct_ex` & `zend_do_mcall_lean` (single pre-check bitmask, eliminate duplicate ZPP checks for hot builtins, extend `quick_call` to hot stream/SPL/std methods). | Observers enabled, `DEPRECATED`/`NODISCARD`, named args, by-ref params, type coercions, exceptions/backtraces (materialized lazily `#[cold]`), generator states other than `GenState::Yielded` or delegated/running. | **3×–5×** per call (`Generator::send` **~4×–5×**; general builtins & streams/SPL/WordPress/MediaWiki) | `[~]` **1A done** (`gen_iter_methods` **-49.4%**, `gen_send` **-34.3%**, `inflate_add_basic.phpt` **-15.9%**); 1B general ZPP/stream methods still open |
| **2 (Top)** | **Unique-temporary (`rc == 1`) in-place & zero-copy string and array builtins** (`php-runtime`, `php-stdstr`, `php-stdarr`, `php-vm/src/direct/`) | `direct::` takes immutable `&[&Value]` (`zend_icall_direct_fn`), and `flf_strtolower_1` takes `*const Value`, so `rc == 1` temporaries are always copied + freed. Several `php-stdstr` calls also build intermediate `Vec<u8>` (`str_rot13`, `stripslashes`, `stripcslashes`, `quoted_printable_decode`, `htmlentities`, `dirname`, `wordwrap`, `parse_url`). Outliers: `chop` **1.24×**, `array_slice` **1.24×**, `wordwrap` **1.23×**, `parse_url` **1.21×**, `array_count_values` **1.20×**, `array_merge`/`array_keys` **1.19×**. | **2A (Strings):** Allow stealing/mutating `rc == 1` non-interned `ZStr` slots in place (`ZStr::make_mut` / `ZStr::truncate` / direct return on unchanged no-ops) for `strtolower`, `strtoupper`, `ucfirst`, `lcfirst`, `ucwords`, `strrev`, `str_rot13`, `stripslashes`, `stripcslashes`, `urldecode`, `rawurldecode`, `urlencode`, `rawurlencode`, `basename`, `rtrim`/`chop`, `str_replace`; eliminate `Vec<u8>`→`ZStr` copies (`ZStr::build`/`ZStrBuilder`). **2B (Arrays):** Steal/mutate `rc == 1` temporaries in place for `array_slice`, `array_reverse`, `array_merge`, `array_replace` (4+ args / recursive), `array_pad`, `array_change_key_case`, `array_filter`, plus fast paths for `array_count_values` & `in_array_identical` (**3.28M instr/req** on WordPress). | `is_counted() && refcount() == 1` (never mutate interned/shared strings or arrays; preserves `debug_zval_dump()` refcounts identically); `memory_limit` budget; internal array pointer & hash holes (`copy_differs()`), references (`ty::REFERENCE`), aliasing between arg slots, `GC` root marks / destructors on overwritten elements. | **2×–10×** on temporary-heavy & no-op string/array pipelines; cuts alloc/free churn | `[~]` **2A + core 2B done** (`str_temp_transform` **-37.8% / 0.62× C**, `arr_temp_ops` **-18.8% / 0.63× C**, `str_temp_case` **-15.8% / 0.95× C**, `str_temp_shrink` **-10.6% / 1.05× C**); remaining 2B (`array_merge`/`array_count_values`/`in_array_identical`) open after PR #201 |
| **3** | **JSON scanner & decoder (`php-json` `Scanner::scan`)** | **2.78M instr/req** on cached apps (`TODO.md:74`); eager string/key allocations during scanning. | Dual-path like `unserialize()` `direct.rs`: SWAR/SIMD scan for `"`/`\`/control bytes; zero-copy borrow of unescaped ASCII strings directly into `ZStr`, interning/reusing repeated object keys, bailing to general unescaper only when `\` or multi-byte/malformed input appears. | Escape sequences (`\uXXXX`, surrogates), invalid UTF-8 flags (`JSON_INVALID_UTF8_*`), `JSON_BIGINT_AS_STRING`, max depth, associative vs `stdClass` flags, duplicate keys. | **1.5×–3×** on JSON-heavy workloads | `[x]` **Done** (`json_decode_obj` **-38.8% / 0.48× C**, `json_decode_utf8_esc` **-30.1% / 0.59× C**, `json_decode_assoc` **-25.5% / 0.48× C**, `json_decode_throw` **-25.6% / 0.48× C**) |
| **4** | **Regex literal/prefix pre-filters & zero-copy wrappers (`php-pcre`)** | **+22.0M instr/req** on WordPress (30.4M vs C's 8.4M); `preg_split` **1.29×**, `preg_match_all` **1.27×** (`TODO.md:68,74`). | Literal/prefix/byte-class `memchr`/`memmem` pre-filter before invoking matcher; zero-copy return of input `ZStr` on 0-match `preg_replace` (matching C's `zend_string_copy`); skip building `$matches` arrays when caller omits the out-param. | Pattern modifiers (`/i`, `/u`, `/m`, `/s`), `$offset`, `PREG_OFFSET_CAPTURE`, `PREG_UNMATCHED_AS_NULL`, `$count` out-param, `preg_last_error()` reset, backtrack/recursion limits. | **2×–10×** on non-matching & literal-anchored patterns | `[x]` **Done** (`preg_wp_class` **-39.6% / 0.64× C**, `preg_split_comma` **-35.0% / 0.89× C**, `preg_match_all_nom` **-25.6%**, `preg_prefix_nomatch` **-14.7% / 1.06× C**, `preg_grep_arr` **-11.9%**) |
| **5** | **VM function return & CV teardown (`LeaveFast` + `zend_leave_resume_cvs`)** | **10.9M instr/req** combined on cached WordPress (`TODO.md:68,73`). | Precompute an op-array flag bit at compile time ("no refcounted/ref CVs, no generators, no `finally`, no dynamic symbol table") to skip CV teardown loops in a single branch; keep slow teardown `#[cold] #[inline(never)]`. | Variables dynamically created via `$$var`/`extract`/`compact`, references bound to CVs, active destructors, `finally` blocks, generators, `func_get_args()` / extra args, observers. | **1.5×–2×** on hot leaf returns + lower L1i pressure | `[x]` **Done** (`vm_ret_hotspots` **-9.6% / 0.97× C**, `vm_leaf_scalars` **-6.6% / 0.88× C**, `ops:closure` **-6.0% / 0.96× C**, `suite:calls` **-4.3% / 0.84× C**, `suite:fib` **-0.9% / 1.09× C**) |
| **6** | **Zero-copy stream filter buffers (`php-zlib`, `php-streams`)** | `zlib.*` inflate **1.29× C** (`ZStream::run` + `memmove` on filter read path, `TODO.md:115`). | Ring/cursor slice over stream filter buffer instead of `memmove`-shifting unread bytes every chunk; zero-copy passthrough when no filter is attached. | Partial multi-byte/compressed chunks, `fseek`/rewind buffer invalidation, bucket brigade boundaries, EOF/flush semantics, memory limit. | **1.2×–1.5×** on large streamed I/O | `[x]` **Done** (`zlib_inflate_mixed` **-3.3%**, `stream_fread_loop` **-3.2% / 0.99× C**, `zlib_inflate_filter` **-1.3% / 0.78× C**, `zlib_deflate_filter` **0.75× C**) |
| **7** | **Long-running worker `Vm::request_reset` reuse (`php -S`, FPM, FastCGI)** | Rebuilds `CallBufs`, `ExtState`, and per-request tables on every request (`TODO.md:123`). | Clear & reuse pre-allocated buffers/maps in place across requests while guarding against leaked user state, globals, INI changes, and request-scoped static/extension state. | All php-src test scripts run sequentially on one persistent worker vs fresh process per script must match byte-for-byte. | **2×–5×** on small/empty worker requests | `[x]` **Done** (`cgi_reset_empty_200` **-82.0% / 5.6× faster**, `cgi_reset_work_200` **-83.4% / 6.0× faster**) |

---

## 4. Implementation Plan for the Top Two Candidates (Real-World Assessment)

### Candidate 1 — In-Place Builtin Method & Function Call Dispatch

**Goal:** Prove the zero-copy call-frame strategy on our worst real-world call outlier (**4.9× C** on `Generator::send()`) and trim general builtin/method dispatch overhead (`zend_do_fcall_method` / `zend_icall_direct_ex`) without growing hot `.text`.

- **Step 1.1 — Baseline measurement (before edits):**
  - Benchmark `Generator::send()` loop (`ext/zlib/tests/inflate_add_basic.phpt` or focused generator-coroutine loop), general builtin function calls (`perf/bench/timing.py` / `scripts/percall.sh`), and SPL/method calls (`$s->top()`, `$s->push()`).
  - Record user-space instruction counts (`perf stat -e instructions:u`) vs `/usr/bin/php8.5 -d memory_limit=1G`.
- **Step 1.2 — Candidate 1A: Fast in-place `Generator::send()` (and `next`/`valid`/`current`/`key`) dispatch:**
  - Investigate why `record_frame_class()` (`crates/php-vm/src/zend_execute.rs:9210`) excludes `Generator` and add a guarded `quick_call` / lean direct dispatch for `Generator::send()` (and sibling iterator methods) that handles the common `GenState::Yielded` case directly in place on `ExecuteData` slots via `gen_continue()` — zero `PendingCall`, zero `PreparedCall`, zero `ParamInfo` clone, zero old `Frame` push/pop, zero `ObjectData::extra_entry` lookup where avoidable.
  - Bail `#[cold]` to the full framed path on: observers enabled, uninitialized/finished/running/delegated generators, named args, wrong arg count, exceptions/backtraces, or `memory_limit`/interrupts.
- **Step 1.3 — Candidate 1B: Trim general `zend_do_fcall_method` / `zend_icall_direct_ex` hot path:**
  - Profile the ~265 instr (`zend_icall_direct_ex`) and ~400 instr (`zend_do_fcall_method` / `zend_do_mcall_lean`) breakdown.
  - Collapse multiple per-call checks (`observer`, `checked_callable`, `magic_call_name`, `safe_point_due`, `DEPRECATED`/`NODISCARD`) into fewer branches / single flag checks and eliminate avoidable per-call `Rc` clones or double arg-validation work where safe.
- **Step 1.4 — Correctness & differential tests:**
  - Oracle tests against `/usr/bin/php8.5 -d memory_limit=1G`: `Generator::send()` with exceptions thrown inside/outside, `yield from` delegation, `debug_backtrace()` from inside a generator resumed by `send()`, `send()` on uninitialized/closed/running generator, `send()` with ref/by-value/temp values, destructors triggered during `send()`, `#[\SensitiveParameter]`, strict `TypeError` locations/messages, and randomized generator state-machine sequences.
- **Step 1.5 — Re-measure & verify:**
  - Confirm speedup on `Generator::send()` + general builtin calls + `acceptance.py` + cached app `perf stat` (cycles & L1i misses).

---

### Candidate 2 — Unique-Temporary (`rc == 1`) In-Place & Zero-Copy String + Array Builtins

**Goal:** Prove the `rc == 1` ownership-stealing + zero-intermediate-allocation pattern across hot string and array builtins, backed by a reusable differential fuzzer against `/usr/bin/php8.5 -d memory_limit=1G`.

- **Step 2.1 — Baseline measurement (before edits):**
  - Benchmark hot string/array pipelines with temporaries and unchanged inputs (`strtolower`/`strtoupper`/`ucfirst`/`lcfirst`/`ucwords`/`strrev`/`str_rot13`/`stripslashes`/`urldecode`/`urlencode`/`rtrim`/`chop`/`wordwrap`, `array_slice`/`array_reverse`/`array_merge`/`array_replace`/`array_count_values`/`in_array`) against `/usr/bin/php8.5 -d memory_limit=1G`.
- **Step 2.2 — Candidate 2A: Mutable-slot direct string dispatch (`rc == 1` in-place + zero `Vec<u8>` copies):**
  - Extend `zend_icall_direct_fn` (or add an owned/mut-slot direct table `DirectMutFn = fn(&Vm, *mut Value, usize) -> Option<Value>`) and `flf_strtolower_1` / `flf_strtoupper_1` so direct builtins can inspect `slots[0]` and **take/mutate uniquely held `ZStr`s (`is_counted() && refcount() == 1`) in place**:
    - In-place same-length transforms: `strtolower`, `strtoupper`, `ucfirst`, `lcfirst`, `ucwords`, `strrev`, `str_rot13`.
    - In-place shrinking transforms (via `ZStr::make_mut` + `ZStr::truncate`): `rtrim`/`chop`, `stripslashes`, `stripcslashes`, `urldecode`, `rawurldecode`, `quoted_printable_decode`.
    - Zero-copy unchanged return when `rc == 1` (invisible to `debug_zval_dump()` because `rc` stays `1`!): `urlencode`, `rawurlencode`, `stripslashes`, `stripcslashes`, `quoted_printable_decode`, `basename`, `addcslashes`.
    - Eliminate intermediate `Vec<u8>` → `ZStr` copies on shared inputs (`str_rot13`, `stripslashes`, `stripcslashes`, `quoted_printable_decode`, `htmlentities`, `dirname`, `wordwrap`, `parse_url`).
- **Step 2.3 — Candidate 2B: `rc == 1` in-place & fast-path array builtins:**
  - *(Note: coordinate with open PR #201 before editing `crates/php-stdarr` / `crates/php-vm/src/direct/arrays.rs` so work builds cleanly on PR #201 rather than conflicting.)*
  - Apply the same mutable-slot `rc == 1` ownership-transfer pattern to `array_reverse`, `array_slice`, `array_merge` (append into unique arg 0), `array_replace` (4+ args & recursive), `array_pad`, `array_change_key_case`, and `array_filter`.
  - Optimize `array_count_values` (1.20× C), `array_keys` (1.19× C), and `in_array_identical` (3.28M instr/req on WordPress) with packed/typed fast paths.
- **Step 2.4 — Correctness & differential fuzzer:**
  - Explicit boundary oracle tests (including `debug_zval_dump()` on both shared variables and temporaries, interned literals, inline short strings `<= 7` bytes, empty strings, invalid UTF-8 / `F_VALID_UTF8` & `F_LOWER` flag clearing, cached string hash invalidation when mutated string is later used as an array key!, `memory_limit`, array pointers, `array_rand()` holes, references, and `gc_status()['roots']`).
  - Reusable randomized differential fuzz test (thousands of random chained string/array expressions with shared vars, temporaries, `&$refs`, array-key lookups, and `debug_zval_dump()`) compared byte-for-byte against `/usr/bin/php8.5 -d memory_limit=1G`.
- **Step 2.5 — Re-measure & verify:**
  - Confirm speedup on targeted string/array benchmarks, `acceptance.py`, and cached app `perf stat` (instructions, cycles, L1i misses, allocation counts).

---

## 5. Measured Real-World Results (30 Dec 2026 — Candidates 1A + 2A/2B Prototype)

Measured on `master` `452418e0f` with `cargo build --profile release-fast -p php-cli`, P-core pinned `perf stat -e cpu_core/instructions/u`, `-n -d memory_limit=1G -d opcache.enable_cli=0` against `/usr/bin/php8.5`:

| Workload | C PHP 8.5 | Baseline (`452418e0f`) | Candidate 1+2 | Delta vs Baseline | Baseline/C | New/C |
|---|---:|---:|---:|---:|---:|---:|
| `gen_iter_methods` (`valid`/`key`/`current`/`next`) | 182,608,599 | 403,296,364 | **204,089,084** | **-49.39%** | 2.21× | **1.12×** |
| `str_temp_transform` (`strrev`/`rot13`/`slashes`/`url*`/`rtrim`/`str_replace`) | 1,294,677,351 | 1,292,877,651 | **804,776,491** | **-37.75%** | 1.00× | **0.62×** |
| `gen_send` (`Generator::send()` tight loop) | 126,409,076 | 233,289,395 | **153,286,172** | **-34.29%** | 1.85× | **1.21×** |
| `gen_send_str` (string-chunk coroutine) | 78,747,651 | 110,061,198 | **83,838,800** | **-23.83%** | 1.40× | **1.06×** |
| `arr_temp_ops` (`array_slice`/`reverse`/`pad` on `rc == 1`) | 876,447,390 | 681,805,264 | **553,914,594** | **-18.76%** | 0.78× | **0.63×** |
| `inflate_add_basic.phpt` (upstream php-src test) | 3,775,295,219 | 5,903,895,165 | **4,963,796,193** | **-15.92%** | 1.56× | **1.31×** |
| `str_temp_case` (`strtolower`/`upper`/`ucfirst`/`lcfirst`/`ucwords`) | 501,407,039 | 565,077,523 | **475,673,360** | **-15.82%** | 1.13× | **0.95×** |
| `str_temp_shrink` (`stripslashes`/`urldecode`/`rtrim` shrinking) | 789,403,903 | 925,576,338 | **827,573,449** | **-10.59%** | 1.17× | **1.05×** |
| `str_shared_vec` (`rc >= 2` zero-`Vec` streaming) | 852,688,119 | 911,626,263 | **888,797,626** | **-2.50%** | 1.07× | **1.04×** |

### Non-targeted neutrality (`perf/bench/acceptance.py`, `ops,suite`)
- Every `suite:*` workload except `suite:builtins` was **0.00%** delta (`array_rw`, `arrays`, `calls`, `fib`, `float_math`, `int_loop`, `objects`, `page_render`, `props`, `strings`).
- `suite:builtins` is **+0.32%** (`374.3M → 375.5M`, **0.86× C**) after switching `FlfHandler`'s 5th argument from a computed `owned: u8` bitmask (which had regressed `suite:builtins` by `+3.37%`!) to `opline: *const ZendOp` (already live in a register).
- All `ops:*` micro-ops remained flat or slightly faster (`ops:method` `208 → 207`).

### Verification & Practical Lessons Learned
- **Verification:** 100% byte-for-byte parity on `crates/php-cli/tests/in_place_and_generator_fast_paths.rs` vs `/usr/bin/php8.5 -n -d memory_limit=1G`; 2,800 differential fuzz trials (1,500 string pipelines + 1,000 array pipelines + 300 generator state machines) matched 100%; `cargo clippy --all-targets` clean on all edited code; all unit tests (`php-runtime`, `php-stdstr`, `php-stdarr`, 531 `php-vm --lib`, 41 `php-cli` suite) and **1,737 / 1,737 (100.0%)** scoped `.phpt` tests (`Zend/tests/generators`, `ext/standard/tests/{strings,array}`, `ext/zlib/tests/inflate_add_basic.phpt`) passed with 0 baseline regressions.
- **Key implementation takeaways for Candidates 3–7:**
  1. **Keep `InternalFunction` at 64 bytes:** Sharing the 8-byte `DirectEntry` union across `ro` (`DirectFn`), `rw` (`DirectMutFn`), and `mcall` (`DirectMcallFn`) preserved the 1-cache-line layout assertion.
  2. **Avoid `realloc` on small in-place shrinks:** `ZStr::shrink_in_place` initially delegated to `ZStr::realloc`, which called `std::alloc::realloc` whenever a binned block had `k == 0` or crossed a bin — making `str_temp_shrink` flat (`+0.02%`). Keeping size-class blocks in place within 2× of `exact_size(len)` flipped `str_temp_shrink` to **-10.59%** (`stripslashes` **-15.2%**, `dirname` **-16.9%**, `urldecode` **-7.8%**).
  3. **Zero setup cost on non-participating hot paths:** Packing an `owned` bitmask in `flf_quick` hurt non-stealing frameless calls (`strpos`/`max`/`substr`/`in_array`) by 9–12 insns each (`+3.37%` on `suite:builtins`). Passing the already-live `opline` pointer pushed the check exclusively into the 10 stealing handlers and brought `suite:builtins` back to `+0.32%`.
  4. **Measure with both targeted microbenchmarks AND `acceptance.py`:** Both the `shrink_in_place` miss and the `flf_quick` `owned`-mask cost were caught immediately by running both suites.

---

## 6. Measured Real-World Results (30 Dec 2026 — Candidates 3–7)

Measured on `master` `e4f9ff63f` with `cargo build --profile release-fast -p php-cli`, `taskset -c 0 perf stat -e instructions:u` (median of 3 runs), `-n` against `/usr/bin/php8.5 -n -d memory_limit=1G -d opcache.enable_cli=0`:

| Candidate | Workload | C PHP 8.5 | Baseline (`e4f9ff63f`) | New C3–7 | Delta vs Baseline | New/C |
|---|---|---:|---:|---:|---:|---:|
| **3 (JSON)** | `json_decode_obj` (`stdClass` decode) | 400,951,511 | 317,040,447 | **194,129,920** | **-38.8%** | **0.48×** |
| **3 (JSON)** | `json_decode_utf8_esc` (UTF-8 + escapes) | 169,501,884 | 143,021,248 | **100,010,450** | **-30.1%** | **0.59×** |
| **3 (JSON)** | `json_decode_throw` (`JSON_THROW_ON_ERROR`) | 370,515,791 | 236,569,137 | **176,089,084** | **-25.6%** | **0.48×** |
| **3 (JSON)** | `json_decode_assoc` (associative arrays) | 370,498,961 | 236,441,815 | **176,071,480** | **-25.5%** | **0.48×** |
| **4 (PCRE)** | `preg_wp_class` (WordPress class/literal mix) | 333,269,482 | 354,647,648 | **214,030,093** | **-39.6%** | **0.64×** |
| **4 (PCRE)** | `preg_split_comma` (`preg_split('/,+/', ...)`) | 244,454,056 | 333,132,672 | **216,691,271** | **-35.0%** | **0.89×** |
| **4 (PCRE)** | `preg_match_all_nom` (2-arg count-only) | 177,399,791 | 278,984,428 | **207,565,084** | **-25.6%** | **1.17×** |
| **4 (PCRE)** | `preg_prefix_nomatch` (HTML prefix filter) | 241,308,333 | 298,970,050 | **255,064,093** | **-14.7%** | **1.06×** |
| **4 (PCRE)** | `preg_grep_arr` (`preg_grep` 100-elem array) | 89,064,344 | 148,667,975 | **130,948,576** | **-11.9%** | **1.47×** |
| **4 (PCRE)** | `preg_match_all_cap` (3-arg capture loop) | 383,079,290 | 447,824,337 | **447,445,886** | **-0.1%** | **1.17×** |
| **5 (VM)** | `vm_ret_hotspots` (globals/`&$x`/early/obj) | 425,805,687 | 457,269,364 | **413,523,764** | **-9.6%** | **0.97×** |
| **5 (VM)** | `vm_leaf_scalars` (scalar-typed leaf calls) | 231,976,169 | 218,157,920 | **203,709,994** | **-6.6%** | **0.88×** |
| **5 (VM)** | `vm_leaf_mixed` (mixed string/array/int leaf) | 194,773,349 | 196,708,721 | **194,761,860** | **-1.0%** | **1.00×** |
| **6 (Streams/Zlib)** | `zlib_inflate_mixed` (high-entropy deflate) | 619,851,648 | 715,049,338 | **691,796,766** | **-3.3%** | **1.12×** |
| **6 (Streams/Zlib)** | `stream_fread_loop` (regular file STDIO) | 27,172,703 | 27,712,974 | **26,816,790** | **-3.2%** | **0.99×** |
| **6 (Streams/Zlib)** | `zlib_inflate_filter` (4 MiB text filter) | 258,319,609 | 203,233,443 | **200,550,130** | **-1.3%** | **0.78×** |
| **6 (Streams/Zlib)** | `zlib_deflate_filter` (2 MiB write filter) | 235,516,440 | 175,935,148 | **177,435,034** | **+0.9%** | **0.75×** |
| **7 (Reset)** | `cgi_reset_empty_200` (`php-cgi -T` per req) | n/a | 362,699 | **65,166** | **-82.0%** | n/a |
| **7 (Reset)** | `cgi_reset_work_200` (`php-cgi -T` per req) | n/a | 428,084 | **71,092** | **-83.4%** | n/a |

### Non-targeted neutrality & wins (`perf/bench/acceptance.py`, `ops,suite`)
- Every single call workload improved over baseline with zero regressions elsewhere:
  - `suite:calls`: `348.0M → 333.1M` (**-4.3%**, **0.84× C**)
  - `suite:fib`: `589.7M → 584.4M` (**-0.9%**, **1.09× C**, ok)
  - `suite:objects`: `1,326.2M → 1,323.2M` (**-0.2%**, **1.02× C**, ok)
  - `ops:closure`: `251 → 236` (**-6.0%**, **0.96× C**, ok)
  - `ops:userfunc_typed`: `172 → 170` (**-1.2%**, **0.93× C**, ok)
  - `ops:method`: `207 → 205` (**-1.0%**, down from `1.11×` to `1.10× C`)
  - `ops:userfunc`: `147 → 146`, `ops:static_method`: `177 → 176`, `ops:new_obj`: `726 → 726` (**1.09× C**, ok)
- All remaining `suite:*` and `ops:*` workloads remained flat (`0.0%` delta).

### Verification & Practical Lessons Learned
- **Verification:**
  - **1,368 / 1,368** Rust unit tests passed across all 12 affected library/extension/server crates (`php-runtime`, `php-support`, `php-vm`, `php-json`, `php-ext-json`, `php-pcre`, `php-ext-pcre`, `php-streams`, `php-zlib`, `php-ext-streams`, `php-ext-session`, `php-cli-server`), exercising `LeaveFast`'s `#[cfg(debug_assertions)]` check on `live_rc_cv_end` bounds on every return.
  - **37 / 37** `php-cli` integration tests passed, including the new permanent oracle suite `crates/php-cli/tests/candidates_3_to_7_fast_paths.rs` (100% byte-for-byte vs `/usr/bin/php8.5 -n -d memory_limit=1G`, php-src master `preg_grep` invalid UTF-8 parity, and `php-cgi -T` preload preservation + uncaught-exception bailout recovery), plus `in_place_and_generator_fast_paths`, `frames_left`, `preload_declared_classes`, `cgi_*`, and all 15 `fpm_worker_requests` tests.
  - **7,425 / 7,425 (100.0%)** scoped upstream `.phpt` tests passed with 0 baseline regressions across `Zend/tests` (5,724), `ext/json` (110), `ext/pcre` (170), `ext/standard/tests/{streams,file}` (831), `ext/zlib` (159), `ext/opcache/tests/preload*.phpt` (38), `ext/session` (276), and `sapi/cli` (117; `std_streams.phpt` matches baseline and `/usr/bin/php8.5` under harness stdout redirection).
  - `cargo clippy --all-targets` across all 13 affected crates clean with 0 warnings on touched lines.
- **Key implementation takeaways from Candidates 3–7:**
  1. **Register pressure in `tc::<LeaveFast>` (`preserve_none`):** Adding a second GOT-loaded call (`free_cv_string`) inside `LeaveFast`'s CV loop forced LLVM LICM to hoist a second function pointer and spill `%r12` (`vm`) to the stack (`sub $0x10,%rsp` + store/reload + `add $0x10,%rsp`), costing +5 instructions on *every* PHP function return (even `left == 0`!). Keeping the single `release_cv_counted` call (which already fast-paths `rc == 1` `ty::STRING` frees) and early-return branching in `is_buffered_root` eliminated the spill and flipped `suite:fib`, `ops:userfunc`, `ops:method`, `ops:closure`, and `ops:new_obj` all faster than baseline.
  2. **Avoid per-object-alloc bookkeeping for shutdown short-circuits:** Tracking `ObjectStore::live_count` on every `put`/`push_free` cost instructions in `ops:new_obj`, whereas `s.objects.is_empty()` is already O(1) on empty requests with zero allocation overhead.
  3. **Branchless 64-bit bit-buffer refill in `inflate_fast`:** A naive `if bits <= 32` + 4-byte refill + 6-arm inlined `copy_overlap` initially regressed `zlib_inflate_mixed` by `+2.6%`; switching to a branchless 64-bit refill (Fabian Giesen Variant 4, refilling only at `bits < 15` and `bits < 33` with zero mid-symbol checks) and moving overlapping copies (`dist < len`) to `#[cold] #[inline(never)]` swung `zlib_inflate_mixed` by **-41.6M instructions** (`+2.6% → -3.3%`).
  4. **C PHP 8.5 parity bug caught by Candidate 5:** `PhpRef::holds_collectable()` previously checked `ty::ARRAY` rather than `IS_TYPE_COLLECTABLE`, causing `&$empty_arr` to wrongly buffer a GC root (`1` vs C PHP's `0`); checking `Value::is_collectable()` fixed GC root parity with C PHP 8.5.
