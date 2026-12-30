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

---

## 7. Next 20 Candidates (#8–#27): Pushing Hot Paths to ≤ 0.50× C & Eliminating > 1.00× C Drags

> **Selection criteria (30 Dec 2026, baseline `db6e2d806` — PHPT 22,533/22,548 pass, release runtime `0.896× C`):**
> Target places currently measuring **> 0.50× C** in `TODO.md`, `perf/app-function-audit.md`, `ALIGNING_DATA.md`, and `28-DEC-2026.full-test-run.log` — both the worst **> 1.00× C** drags and high-volume subsystems we can push to **≤ 0.50× C** (2×–10× faster than C PHP 8.5) to offset areas where Rust cannot easily beat C. Every candidate follows the 4-part contract in §2 (documented observability invariants, boundary oracle tests, differential randomized fuzzer vs `/usr/bin/php8.5 -n -d memory_limit=1G`, and micro + whole-app L1i/IPC `perf stat` gate).

| # | Candidate & Crates | Current Measured vs C | Target vs C | Primary Mechanism | Status |
|---:|---|---:|---:|---|---|
| **8** | `in_array()` & `array_search()` (`php-vm`, `php-runtime`) | WP **3.28–3.58M/req**; `array_search` **1.13×** | **0.10×–0.35×** | O(1) lazy side-index for `IMMUTABLE_TAG` arrays + SSE2 packed scan | `[~]` Verified and timed: **0.24–0.60×** C; target met by 1 of 3 operations (§8) |
| **9** | `json_encode()` (`php-json`, `php-ext-json`, `php-vm`) | **2.70×** (46 calls/req) | **0.40×–0.50×** | `zend_icall_json_encode`, SSE2 escape, `THROW_ON_ERROR`/plain objs, drop double UTF-8 pass | `[~]` Verified and timed: **0.09–0.92×** C; target met by 1 of 2 operations (§8) |
| **10** | `htmlspecialchars` / `htmlentities` / decode (`php-stdstr`, `php-vm`) | **2.23×** (4,120 MW calls) | **0.25×–0.40×** | SSE2 16B scan, `F_VALID_UTF8` skip, `zend_icall`, `rc == 1` in-place decode | `[~]` Verified and timed: **0.01–0.77×** C; target met by 2 of 3 operations (§8) |
| **11** | `sprintf`/`printf`/`fprintf` + `number_format` + `ROPE_END` (`php-support`, `php-vm`, `php-ext-streams`) | **3.04×** (125 calls/req) | **0.45×–0.50×** | `FormatSink`→`ZStrBuilder`, lazy args (`%N$`/`%f`/`>256B`), `memchr('%')`, `ROPE` in-place | `[~]` Verified and timed: **0.44–1.46×** C; target met by 1 of 4 operations (§8) |
| **12** | `serialize()` (`php-vm`) | **2.75×** (11 calls/req) | **0.45×–0.55×** | Direct `ZStrBuilder` + acyclic packed-list & plain-object serializer (skip `props_for`/`AddrMap`) | `[~]` Verified and timed: **0.75–0.79×** C; target met by 0 of 2 operations (§8) |
| **13** | `php-mbstring` + `direct::mbstring` (`php-mbstring`, `php-vm`) | `mb_check_encoding` **2.79×** (155/req); `mb_strtolower` **4.00×** | **0.35×–0.45×** | Lock-free `INTERNAL_IS_UTF8`, `DirectMutFn` `rc == 1` ASCII in-place, zero-alloc `stripos`/`trim`/`substr_count` | `[~]` Verified and timed: **0.03–3.71×** C; target met by 2 of 5 operations (§8) |
| **14** | `ob_start` / `echo` / `ob_get_clean` (`php-support`, `php-vm`) | Core of `page_render` & WP (**1.20×–1.62×**) | **≤ 0.30×** (OB) | `Handler.buffer: ZStrBuilder` (O(1) zero-copy `ob_get_clean`), `Cow` name, stack-int `echo` | `[~]` Verified and timed: **1.12×** C; target met by 0 of 1 operations (§8) |
| **15** | Slow string builtins: `strcspn`/`strspn`, `str_replace`, `strtr`, `wordwrap`, `parse_url`, `strip_tags`, `pack` (`php-stdstr`, `php-ext-stdstr`, `php-vm`) | `strcspn` **5.29×**, `str_replace` **3.57×** (2,125/req), `wordwrap` **1.23×**, `parse_url` **1.21×** | **0.35×–0.55×** | Shrinking `rc == 1` `str_replace`, zero-`Vec` `strtr`/`pack`, in-place `wordwrap`/`strip_tags`, SSE2 `str*spn`/`parse_url` | `[~]` Verified and timed: **0.21–1.09×** C; target met by 2 of 7 operations (§8) |
| **16** | Slow array builtins: `array_filter`, `array_unique`, `array_replace*`, `array_change_key_case`, `array_count_values`, `array_merge`, string `sort` (`php-stdarr`, `php-runtime`, `php-vm`) | `filter` **4.38×**, `unique` **3.10×**, `replace_recursive` **1.64×–2.53×**, `count_values` **1.20×**, `merge` **1.19×** | **0.40×–0.60×** | `rc == 1` in-place `merge`/`replace`/`filter`/`case`, single-probe `count_values`, int-set `unique`, string `sort` | `[~]` Verified and timed: **0.34–1.63×** C; target met by 1 of 5 operations (§8) |
| **17** | `php-date` formatting, ISO parsing, & `DateTime` `QuickCall`s (`php-date`, `php-ext-date`, `php-vm`) | `createFromFormat` **1.59×–2.00×**, `format` **1.31×**, `date_diff`/`tz_get` **1.18×** | **0.35×–0.45×** | Stack `[u8; 64]` `format_date_into` + `zone_at()`, ASCII ISO fast parser, `DateTime` `QuickCall`s | `[~]` Verified and timed: **0.34–0.52×** C; target met by 3 of 4 operations (§8) |
| **18** | `php-hash`: `hash()`, `hash_hmac()`, `hash_pbkdf2()`, `sha1()` (`php-hash`, `php-vm`) | `md5` **1.50×**, `hash` **1.26×** (60/req), `hmac` **1.23×** | **0.25×–0.45×** | Stack monomorphic hash/HMAC (0 `Box`), pre-hashed PBKDF2 pads, x86 SHA-1 NI, SSSE3 hex | `[~]` Verified and timed: **0.74–1.07×** C; target met by 0 of 4 operations (§8) |
| **19** | `php-intl`: `Normalizer`, `grapheme_*`, `Collator`, `BreakIterator` (`php-intl`, `php-ext-intl`) | `normalizer_normalize` **6.00×** (1,018 MW), `Collator` **2.28×**, `BreakIter` **1.66×** | **0.25×–0.40×** (`Norm`) | Direct UTF-8 SWAR+BMP `Normalizer` (`rc == 1` steal, 0 UTF-16), zero-alloc `grapheme_*`, UTF-8 `Collator`, `DirectMcallFn` | `[~]` Verified and timed: **0.23–0.70×** C; target met by 1 of 2 operations (§8) |
| **20** | `php-stdmisc` parsers: `parse_str()` & `get_browser()` (`php-stdmisc`, `php-ext-stdmisc`, `php-vm`) | `parse_str` **13.00×** (39/req), `get_browser` **2.5×–4.0×** | **0.25×–0.55×** | Direct `parse_str` (`memchr` + `ZStr::build`); pre-lowercased first-byte-indexed `browscap` | `[x]` Verified and timed: **0.50×** C; target met by 1 of 1 operations (§8) |
| **21** | `php-spl` containers & methods (`php-spl`, `php-ext-spl`) | `SplFileInfo::__toString` **32×** (768 vs 24 ns); per-node `Rc<RefCell>` | **≤ 0.35×** (stack/queue) | Contiguous `VecDeque` fast mode for `SplDoublyLinkedList`/`SplStack`/`SplQueue` + missing `QuickRead`/`QuickCall`s | `[~]` Verified and timed: **1.36–1.82×** C; target met by 0 of 3 operations (§8) |
| **22** | `php-lexer` + `php-ext-tokenizer` + `run_top_level` (`php-lexer`, `php-ext-tokenizer`, `php-vm`) | `eval` **7.42×** (+5.01 ms/req), uncached **1.35×** | **≤ 0.50×** (`token_get_all`) | Zero-alloc numeric/string literals, `memchr` scans, 1-copy `Rc<[u8]>`, single-pass `TOKEN_PARSE` & direct `PhpToken` slots | `[~]` Verified and timed: **0.88–5.02×** C; target met by 0 of 2 operations (§8) |
| **23** | One-shot `php-zlib` (`gz*`) & `php-bz2` compressor (`php-zlib`, `php-ext-zlib`, `php-bz2`) | `gzdeflate` **4.00×**, `gzinflate` **1.20×**, `bzcompress` **1.11×–1.22×** | **0.45×–0.50×** (`gz*`) | Direct-to-`ZStr` output, drop input copy, pooled `DeflateState`, AVX2/SSE2 `longest_match` & `main_gt_u` | `[~]` Verified and timed: **0.96–1.29×** C; target met by 0 of 2 operations (§8) |
| **24** | DB row fetching (`php-mysqlnd`, `php-ext-mysqli`, `php-pdo`, `php-sqlite`) | `mysqli_fetch_object` **4.38×** (77/req), `fetch_array` **2.64×**, `query` **1.36×** | **0.45×–0.55×** | Pre-hashed row `HashTable` templates, zero-`Vec` cell decode, O(1) `stdClass.dynamic` attach | `[~]` Verified and timed: **0.94–1.01×** C; target met by 0 of 3 operations (§8) |
| **25** | Streams lifecycle & filesystem `stat`/`realpath` (`php-streams`, `php-ext-streams`, `php-runtime`, `php-ext-opcache`, `php-vm`) | `realpath` **3.43×** (54/req), `file_get_contents` **2.65×**, stream loop **2.58×**, `is_file` **2.12×**, `file_exists` **1.78×** | **0.45×–0.85×** | 8 KiB `readbuf` pool, direct `StreamCell` borrow, zero-copy `fgets`/`file`/`*csv`, frameless `realpath`/`stat` + request-epoch cache | `[~]` Verified and timed: **0.81–1.64×** C; target met by 1 of 4 operations (§8) |
| **26** | VM array runtime core & opcache `pass1` (`php-runtime`, `php-vm`) | **~32M instr/req** WP (`free_array` 10.5M, `FeFetchR` 8.4M, `separate` 6.0M, `FetchDim` 5.0M) | **-3M–6M/req**; **~0.50×** nested dim | `ALL_UNCOUNTED_VALS` O(1) free, `separate_unwritten`, hole-free `FeFetchR`, `FETCH_CLASS_CONSTANT` fold & `FETCH_DIM_R2` fusion | `[~]` Verified and timed: **0.41–0.85×** C; target met by 1 of 4 operations (§8) |
| **27** | XML / XSL / DOM / SimpleXML / XMLReader / SAX (`php-libxml`, `php-dom`, `php-simplexml`, `php-xmlreader`, `php-ext-xml`) | `xsl` **11.01×**, `xmlreader` **3.21×**, `xml_parse` **2.55×**, `dom_build` **2.37×**, `simplexml` **2.35×**, DOM methods **2.8×–8.3×** | **0.50×–1.15×** (**8×–12×** on XSL) | Precompiled XSLT (`inst->psvi`), lazy `XmlTextReader`, raw-ptr `SimpleXML`, DOM `fast_method` + `ZStrBuilder` save, borrowed SAX | `[~]` Verified and timed: **0.48–2.69×** C; target met by 3 of 9 operations (§8) |

### Detailed Notes for Candidates #8–#27

- **#8 (`in_array` / `array_search`):** `crates/php-vm/src/special.rs:1136-1235`, `crates/php-runtime/src/array.rs:5709-5920`, `crates/php-vm/src/direct/arrays.rs:584-664`. Add a 64-slot thread-local direct-mapped side-index (under `php_memlimit::persistent` so invisible to `memory_get_usage()`), keyed by `(haystack.addr(), cache_epoch)`, lazily built on the 2nd lookup against any `is_immutable()` array (`len >= 8`) mapping cached `ZStr::hash_value()` → first key + `ZStr` (and int set), with full byte equality on probe (SHM vs request-interned safety), separate strict int/str tables, and non-numeric guard for loose mode; add const-stride SSE2 scan for non-immutable/`len < 8` packed arrays.
- **#9 (`json_encode`):** `crates/php-ext-json/src/lib.rs:96-174`, `crates/php-json/src/plain.rs:26-210`, `crates/php-json/src/encode.rs:209-840`. SSE2 16-byte string escaping (mirroring `scanner.rs::scan_plain_ascii`), accept `JSON_THROW_ON_ERROR` and plain `stdClass`/DTOs in `encode_plain`, replace `MAX_OUTPUT = 16 KiB` with `php_memlimit::would_fit`, delete eager `check_value_utf8()` tree pre-walk (mark `F_VALID_UTF8` lazily), enter `json_protect` lazily on first container child, stack `[u8; 64]` float formatting, and trap `0xE2` (U+2028/U+2029) unless `JSON_UNESCAPED_LINE_TERMINATORS`.
- **#10 (`htmlspecialchars` / `htmlentities` / decode):** `crates/php-stdstr/src/html.rs:1134-1525`, `crates/php-stdstr/src/blocks.rs`, `crates/php-vm/src/direct/extra.rs:52-99`, `crates/php-vm/src/direct/strings.rs:482-556`. SSE2 16-byte scan for `{&, <, >, ", '}` skipping UTF-8 decode when `s.is_valid_utf8() && charset == Utf8 && !all && (flags & ENT_DISALLOWED) == 0`, skip `row_index`/`unescape_inverse_map` when `!all && double_encode`, return `s.clone()` on unchanged (matching C's `zend_string_copy`), switch `direct::htmlentities` to `htmlentities_into` + `ZStrBuilder`, and decode `htmlspecialchars_decode`/`html_entity_decode` in place (`make_mut` + `shrink_in_place`) when `rc == 1`.
- **#11 (`sprintf` / `vsprintf` / `printf` / `fprintf` + `number_format` + `ROPE_END`):** `crates/php-support/src/fmt/{printf.rs:613-654,number.rs:220-340}`, `crates/php-vm/src/direct/ext_ops.rs:282-427`, `crates/php-vm/src/builtins/output.rs:19-155`, `crates/php-ext-streams/src/files.rs:1045-1113`, `crates/php-vm/src/direct/math.rs:391-412`, `crates/php-vm/src/zend_execute.rs:1888-1947`. `FormatSink` for `ZStrBuilder` / `[MaybeUninit<u8>; 512]`, `memchr(b'%')`, lazy `FormatArg` borrowing `&[Value]` (eliminating eager triple-conversion `FArg`/`PArg` and `a.values[1..].to_vec()`), inline `%N$`/`%f`/`%.Ns` in `format_plain`, stack-buffered `number_format`, and `ROPE_END` in-place append into `rc == 1` `parts[0]` + `F_VALID_UTF8` propagation.
- **#12 (`serialize`):** `crates/php-vm/src/builtins/serial.rs:293-810`, `crates/php-vm/src/direct/misc.rs:359-483`. Direct `ZStrBuilder` acyclic serializer (mirroring `builtins/serial/direct.rs`), hoisted `serialize_precision`, specialized packed hole-free array loops, plain-object serialization directly from `slots` + `dynamic` (zero `props_for` table alloc), inline `[usize; 8]` object-address check, bailing `#[cold]` only on nested `SER`, `rc >= 2` refs, cycles, magic methods, or hooks.
- **#13 (`php-mbstring` + `direct::mbstring`):** `crates/php-mbstring/src/{state.rs:19-47,strings.rs:48-1097,unicode.rs:402-414}`, `crates/php-vm/src/direct/{mbstring.rs:101-719,mod.rs:105-112}`. Lock-free `Cell<bool> INTERNAL_IS_UTF8`, `mb_check_encoding` fast path via `s.is_valid_utf8()` / SIMD + `mark_valid_utf8()`, `mbstring::MUT_ENTRIES` (`DirectMutFn`) for `rc == 1` in-place ASCII `mb_strtolower`/`mb_strtoupper`/`mb_trim`/`mb_convert_encoding`, zero-alloc ASCII `memnistr` in `mb_stripos`, `count_matches_valid_utf8` in `direct::mb_substr_count`, SWAR/SSE2 `fast_strlen_utf8`.
- **#14 (`ob_start` / `echo` / `ob_get_clean`):** `crates/php-support/src/output/mod.rs:112-1362`, `crates/php-vm/src/builtins/output.rs:209-213`, `crates/php-vm/src/zend_execute.rs:18554-18595`. `Handler.buffer: ZStrBuilder` + `Handler.name: Cow<'static, [u8]>` for O(1) zero-copy `ob_get_clean()`, stack `[u8; 21]` `echo $int`, inline top-buffer append with `#[cold]` SAPI flush.
- **#15 (Slow string builtins):** `crates/php-vm/src/direct/{extra.rs:420-567,strings.rs:564-721,misc.rs:488-606}`, `crates/php-stdstr/src/{transform.rs:318-753,url.rs:528-748,search.rs:747-764,pack.rs:377-385}`, `crates/php-ext-stdstr/src/strings.rs:1103-1128`. Shrinking `rc == 1` `str_replace`/`str_ireplace` (and array needles), in-place/zero-`Vec` `strtr`/`wordwrap`/`strip_tags`, SSE2/SSSE3 `strspn`/`strcspn`, `parse_url` (`with_capacity_mixed`, interned `"fragment"`, single SSE2 control-char scan), stack `[u8; 8]` `pack` into `ZStrBuilder`.
- **#16 (Slow array builtins):** `crates/php-vm/src/zend_execute.rs:21740-23257`, `crates/php-stdarr/src/{basic.rs:509-554,setops.rs:56-84,merge.rs:97-424}`, `crates/php-vm/src/direct/arrays.rs:563-765`, `crates/php-runtime/src/array.rs:6265-6899`. Steal `rc == 1` arg 0 in `array_merge`/`array_replace`/`array_filter`/`array_change_key_case`, single-probe `zend_icall_array_count_values`, int-set `zend_icall_array_unique`, all-string `sort`/`asort` in `zend_icall_sort`.
- **#17 (`php-date`):** `crates/php-date/src/{api.rs:171-845,format.rs:120-383,time.rs:283-402,tz/mod.rs:642-672,parse/strtotime.rs:1385-1439,parse/from_format.rs:148-250}`, `crates/php-ext-date/src/datetime.rs:198-524`. Stack `[u8; 64]` `format_date_into` borrowing `tz.zone_at(ts)` once, ASCII ISO / `!Y-m-d H:i:s` / `U` fast parser (wired into `direct::` for `strtotime`), `DateTime`/`DateTimeImmutable`/`DateTimeZone` `quick_methods`/`quick_calls`.
- **#18 (`php-hash`):** `crates/php-hash/src/{lib.rs:932-1175,algo/sha1.rs:34-100}`, `crates/php-vm/src/direct/math.rs:302-372`. Stack monomorphic `hash_plain`/`hmac_plain` (0 `Box`), pre-hashed stack `ipad`/`opad` in `hash_pbkdf2`/`hash_hkdf`, runtime-detected x86 SHA-1 NI, SSSE3 `pshufb` hex encoder into `ZStr::build`.
- **#19 (`php-intl`):** `crates/php-intl/src/{normalizer.rs:42-63,norm/mod.rs:228-324,grapheme.rs:215-329,icu4x/collator.rs:952-1000}`, `crates/php-ext-intl/src/{text.rs:248-262,breakiter.rs:112-131}`. `DirectMutFn` direct-UTF-8 SWAR+BMP `Normalizer` (`rc == 1` steal, 0 UTF-16, guarding `FORM_KC_CF`), zero-alloc `grapheme_*`, UTF-8 `Collator` + zero-CCC block skip, `DirectMcallFn` for `IntlBreakIterator`.
- **#20 (`php-stdmisc` parsers):** `crates/php-stdmisc/src/{query.rs:696-1149,browscap.rs:129-431}`, `crates/php-ext-stdmisc/src/{text.rs:478-488,browscap.rs:105-157}`. Direct ref-aware `parse_str` (`memchr` pre-size + direct-to-`ZStr::build`/stack decode); pre-lowercased first-byte-indexed `browscap` writing directly into `HashTable`/`stdClass.dynamic`.
- **#21 (`php-spl`):** `crates/php-spl/src/{dllist.rs:33-160,lib.rs:100-312}`, `crates/php-ext-spl/src/dispatch.rs:734-950`. Contiguous `VecDeque<Value>` fast mode for `SplDoublyLinkedList`/`SplStack`/`SplQueue` (lazy node materialization only on structural mutation during active iteration) + missing `QuickRead`/`QuickCall`s (`SplFileInfo::__toString`, iterators, `SplFixedArray`, `SplObjectStorage`, `ArrayObject`).
- **#22 (`php-lexer` + `php-ext-tokenizer` + `run_top_level`):** `crates/php-lexer/src/{literal.rs:81-395,lexer.rs:742-2322}`, `crates/php-vm/src/include.rs:1703-1732`, `crates/php-ext-tokenizer/src/lib.rs:106-264`. Stack int/float parsing, `Cow` escape-free strings, `memchr` inline HTML/comments/heredocs, single `Rc<[u8]>` in `run_top_level`, static 1-byte `ZStr`s + single-pass `TOKEN_PARSE` + direct `PhpToken` slots `0..4`.
- **#23 (One-shot `php-zlib` & `php-bz2`):** `crates/php-zlib/src/{codec.rs:48-214,zlib/deflate.rs:100-903}`, `crates/php-ext-zlib/src/codec.rs:24-74`, `crates/php-bz2/src/bzip2/blocksort.rs:380-458`. Direct `ZStr::from_block_buffer` output, drop `decode_raw` input copy, TLS-pooled `DeflateState`/`InflateState`, AVX2/SSE2 `longest_match` & bzip2 `main_gt_u`.
- **#24 (DB row fetching):** `crates/php-mysqlnd/src/{result.rs:289-485,codec.rs:403-485}`, `crates/php-ext-mysqli/src/result.rs:171-267`, `crates/php-pdo/src/fetch.rs:337-512`, `crates/php-sqlite/src/{sqlite3.rs:1394-1471,conv.rs:62-77,ffi.rs:8167-8190}`. Pre-hashed `ASSOC`/`BOTH`/`NUM` `HashTable` templates per result set, direct cell decode without intermediate `Vec<Value>`/`Vec<u8>`, O(1) `stdClass.dynamic` attach.
- **#25 (Streams lifecycle & `realpath`/`stat`):** `crates/php-streams/src/{stream.rs:521-1824,file.rs:235-304,vcwd.rs:148-512}`, `crates/php-ext-streams/src/{files.rs:256-969,stat.rs:16-29}`, `crates/php-runtime/src/value.rs:3443-3452`, `crates/php-stdstr/src/csv.rs:255-423`, `crates/php-ext-opcache/src/lib.rs:2134-2142`. TLS 8 KiB `readbuf` pool, `Resource::with_rc_static` direct borrow + direct stream hooks, single-slice `get_line_into`/streaming `file()`/borrowed `str_getcsv_with`, frameless `realpath`/`file_exists`/`is_file`/`is_dir`/`filesize`/`filemtime` with request-epoch `vcwd` probe and `tsrm_realpath` in opcache.
- **#26 (VM array core & opcache `pass1`):** `crates/php-runtime/src/array.rs:2750-9555`, `crates/php-vm/src/{zend_execute.rs:27935-28020,zend_opt.rs:506-917,include.rs:2576-2630}`. Sticky-clear `ALL_UNCOUNTED_VALS` O(1) `free_array_with` + single-`memcpy` `dup_into`, `separate_unwritten()`, const-stride loop + deduplicate `PlainRelease`, hole-free `FeFetchR`, `pass1` `FETCH_CLASS_CONSTANT` folding & `FETCH_DIM_R2` fusion (strict L1i gate).
- **#27 (XML / XSL / DOM / SimpleXML / XMLReader / SAX):** `crates/php-libxml/src/libxml2/{xslt/transform/mod.rs:1134-4019,xml/reader/mod.rs:1250-1775}`, `crates/php-xmlreader/src/reader.rs:43-797`, `crates/php-simplexml/src/xnode.rs:155-283`, `crates/php-ext-dom/src/{methods.rs:49-393,hooks.rs:148-177}`, `crates/php-dom/src/save.rs:15-116`, `crates/php-libxml/src/xml.rs:738-1206`, `crates/php-ext-xml/src/xml.rs:124-171`. Precompiled XSLT (`CompiledInst` in `inst->psvi` + borrowed NS + no O(N²) dedup), lazy `XmlTextReader`, raw-ptr `SimpleXML`, extended DOM `fast_method` + stack CStr + `ZStrBuilder` save, borrowed zero-copy SAX.

### Runners-Up Audited (Ready for #28+)
- **`php-filter` & `php-uri`**: Zero-alloc ASCII `FILTER_VALIDATE_EMAIL` (currently ~36 heap allocs/call, `crates/php-filter/src/email.rs:93-305`) + `filter_var_leaf` (**0.15×–0.25× C**); immutable `Rc` + lazy `OnceCell` normalized view for `Uri\Rfc3986\Uri` / `WhatWg\Url` (currently 2–8 deep-clones/getter, `crates/php-ext-uri/src/rfc3986.rs:43-287`, **0.30×–0.40× C**).
- **`php-session`**: Single-buffer direct `session_encode` + `direct.rs`-backed zero-`PhpRef` `session_decode` (`crates/php-session/src/{serializer.rs:151-475,state.rs:454-620}`, **0.45×–0.55× C**).
- **Remaining Candidate 1B (`php-vm` generic dispatch)**: Merge `zend_icall_direct_ex`/`zend_icall_run`, inline `f.quick_call` out of `zend_do_fcall_method_general`, combine `call_dirty` bit (`crates/php-vm/src/{call.rs:1796-1955,zend_execute.rs:9608-10060}`, **-35%–55%** generic call overhead).
- **Server framing & opcache cold/hydration**: Zero-copy `Msg::Head`/`Bytes` POST bodies (`php-server`/`php-cli-server`/FastCGI), direct `OpBlock::new_uninit` + SHM string cache (`bytecode_cache`), borrowed `ct_constants()`/`zend_internal_lookup()` views (**-208 KiB** cold startup, **2×–5×** framing/hydration).

---

## 8. Measured Results of Candidates #8–#27 (31 Dec 2026)

Measured on `8f39cc7a7`, one `cargo build --release`, against `/usr/bin/php8.5`, on core 8 with other work on the machine (load about 6), opcache off. `python3 perf/bench/zero_copy.py` runs the operations; the last two columns are two separate runs of it, the times are the first run's.

- **70 operations, geometric mean 0.72×**: 47 faster than C, 18 at 0.50× or less.
- **20 of 70 operations meet their candidate's target** (the upper end of the target column in §7). A candidate is `[x]` only if all of its operations do.
- **More than 1.10× C, so the next places to work on:** eval 5.02× (#22), mb_check_encoding 3.71× (#13), DOM build 2.69× (#27), DOM walk 2.65× (#27), XMLReader 2.60× (#27), DOM load 2.21× (#27), SimpleXML read 1.94× (#27), SplStack push pop 1.82× (#21), xml_parse 1.81× (#27), SplQueue 1.73× (#21), fopen fgets loop 1.64× (#25), array_merge 1.63× (#16), sprintf %05.2f 1.46× (#11), SplFileInfo string 1.36× (#21), mb_strtolower utf8 1.31× (#13), gzinflate 1.29× (#23), ob_start echo get_clean 1.12× (#14).

| # | Operation | C (ns) | Ours (ns) | Ours / C, run 1 | run 2 |
|---:|---|---:|---:|---:|---:|
| 8 | in_array string | 600 | 145 | 0.24× | 0.25× |
| 8 | in_array int loose | 161 | 97 | 0.60× | 0.60× |
| 8 | array_search string | 610 | 224 | 0.37× | 0.38× |
| 9 | json_encode rows | 16,521 | 15,347 | 0.93× | 0.91× |
| 9 | json_encode text | 2,416 | 213 | 0.09× | 0.09× |
| 10 | htmlspecialchars markup | 7,053 | 2,426 | 0.34× | 0.33× |
| 10 | htmlspecialchars plain | 9,179 | 141 | 0.02× | 0.01× |
| 10 | html_entity_decode | 4,625 | 3,573 | 0.77× | 0.77× |
| 11 | sprintf %s %d | 70 | 61 | 0.87× | 0.86× |
| 11 | sprintf %05.2f | 402 | 601 | 1.49× | 1.42× |
| 11 | number_format | 279 | 126 | 0.45× | 0.43× |
| 11 | interpolation | 60 | 51 | 0.84× | 0.82× |
| 12 | serialize rows | 14,247 | 11,328 | 0.80× | 0.78× |
| 12 | unserialize rows | 19,975 | 14,826 | 0.74× | 0.76× |
| 13 | mb_check_encoding | 271 | 1,005 | 3.71× | 3.70× |
| 13 | mb_strtolower ascii | 6,031 | 179 | 0.03× | 0.03× |
| 13 | mb_strtolower utf8 | 4,374 | 5,745 | 1.31× | 1.30× |
| 13 | mb_substr | 370 | 215 | 0.58× | 0.59× |
| 13 | mb_strlen | 987 | 47 | 0.05× | 0.05× |
| 14 | ob_start echo get_clean | 218 | 252 | 1.16× | 1.08× |
| 15 | str_replace | 421 | 467 | 1.11× | 1.07× |
| 15 | str_replace array | 1,096 | 1,125 | 1.03× | 1.02× |
| 15 | strtr pairs | 3,328 | 3,507 | 1.05× | 1.08× |
| 15 | strcspn | 655 | 134 | 0.21× | 0.20× |
| 15 | wordwrap | 3,199 | 2,577 | 0.81× | 0.86× |
| 15 | parse_url | 278 | 246 | 0.88× | 0.92× |
| 15 | strip_tags | 1,869 | 764 | 0.41× | 0.41× |
| 16 | array_filter | 1,678 | 1,144 | 0.68× | 0.67× |
| 16 | array_unique strings | 3,219 | 2,914 | 0.91× | 0.89× |
| 16 | array_merge | 1,362 | 2,221 | 1.63× | 1.63× |
| 16 | array_count_values | 2,797 | 1,749 | 0.63× | 0.62× |
| 16 | sort strings | 24,677 | 8,608 | 0.35× | 0.34× |
| 17 | date | 409 | 137 | 0.33× | 0.34× |
| 17 | DateTime format | 348 | 118 | 0.34× | 0.36× |
| 17 | new DateTime iso | 715 | 375 | 0.52× | 0.52× |
| 17 | createFromFormat | 771 | 313 | 0.41× | 0.43× |
| 18 | hash sha256 | 6,084 | 6,011 | 0.99× | 0.92× |
| 18 | hash_hmac sha1 short | 713 | 521 | 0.73× | 0.75× |
| 18 | md5 short | 129 | 137 | 1.07× | 1.07× |
| 18 | sha1 | 3,402 | 2,920 | 0.86× | 0.88× |
| 19 | normalizer_normalize | 4,087 | 949 | 0.23× | 0.24× |
| 19 | grapheme_strlen | 22,492 | 15,660 | 0.70× | 0.70× |
| 20 | parse_str | 923 | 449 | 0.49× | 0.51× |
| 21 | SplStack push pop | 89 | 167 | 1.88× | 1.77× |
| 21 | SplQueue | 49 | 83 | 1.70× | 1.77× |
| 21 | SplFileInfo string | 31 | 42 | 1.35× | 1.38× |
| 22 | token_get_all | 244,830 | 209,396 | 0.86× | 0.90× |
| 22 | eval | 1,914 | 9,658 | 5.05× | 4.99× |
| 23 | gzdeflate | 8,815 | 8,641 | 0.98× | 0.95× |
| 23 | gzinflate | 2,805 | 3,648 | 1.30× | 1.27× |
| 24 | mysqli fetch_assoc | 164,435 | 160,472 | 0.98× | 1.04× |
| 24 | mysqli fetch_object | 174,748 | 187,203 | 1.07× | 0.92× |
| 24 | mysqli fetch_all | 152,140 | 151,096 | 0.99× | 0.88× |
| 25 | is_file file_exists | 1,149 | 1,226 | 1.07× | 1.05× |
| 25 | realpath | 163 | 152 | 0.93× | 0.91× |
| 25 | file_get_contents | 3,375 | 2,762 | 0.82× | 0.81× |
| 25 | fopen fgets loop | 11,013 | 18,380 | 1.67× | 1.61× |
| 26 | foreach rows | 1,029 | 900 | 0.87× | 0.84× |
| 26 | nested dim | 33 | 25 | 0.75× | 0.72× |
| 26 | nested dim offset | 22 | 17 | 0.80× | 0.81× |
| 26 | copy and write | 232 | 96 | 0.41× | 0.41× |
| 27 | DOM load | 81,484 | 179,396 | 2.20× | 2.23× |
| 27 | DOM save | 31,554 | 15,264 | 0.48× | 0.48× |
| 27 | DOM build | 13,044 | 34,434 | 2.64× | 2.73× |
| 27 | DOM walk | 11,255 | 29,979 | 2.66× | 2.64× |
| 27 | DOMXPath query | 30,164 | 22,892 | 0.76× | 0.70× |
| 27 | SimpleXML read | 26,261 | 51,033 | 1.94× | 1.94× |
| 27 | XMLReader | 108,089 | 290,035 | 2.68× | 2.52× |
| 27 | xml_parse | 109,302 | 197,392 | 1.81× | 1.81× |
| 27 | XSLT | 103,193 | 70,661 | 0.68× | 0.68× |

### Whole programs (`CORES=8 perf/bench/timing.py --no-build --apps`)

| Workload | C | Ours | Ours / C |
|---|---:|---:|---:|
| `bench.php` | 0.344 s | 0.309 s | 0.90× |
| `micro_bench.php` | 1.752 s | 1.480 s | 0.84× |
| All benchmark inputs (criterion ≤ 1.10×: met) | 14.164 s | 12.189 s | **0.86×** |
| WordPress + MediaWiki, first visit, JIT on in C | 2,542.5 ms | 2,487.4 ms | **0.98×** |
| WordPress + MediaWiki, second visit, JIT on in C | 1,395.0 ms | 1,473.1 ms | **1.06×** |

The app criterion (average ≤ 1.10×) is met at 1.017×, with every page answered as C answers it. Two pages carry much of that: C needs 240 ms for the first WordPress page and ours 76 ms, and MediaWiki's `load-startup` comes from our response cache on the second visit (0.5 ms against 128.6 ms). Without those two pages the totals are 1.04× on the first visit and 1.18× on the second.
