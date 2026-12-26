# Aligning our data with C's

The VM architecture specification, C-layout alignment reference, and WordPress/MediaWiki performance profiling log that tracks how we drive runtime performance past C PHP. Companion docs: **`TODO.md`** is the single priority-ordered work queue deciding what gets worked on next across the entire project (currently Track 1: exceed C on WordPress/MediaWiki & `timing.py`), and **`FEATURE_GAP.md`** is the factual per-area completion scorecard (`%` pass rates and status).

**Owner, 26 Dec 2026 16:31:** a structure is not ported to make `memory_get_usage()` match C; that "is not an important deliverable, at all". The `zend_op_array`, `zend_closure` and 56-byte `zend_array` rebuilds will not start for memory's sake. A port goes ahead only for speed, measured in instructions against C. **Owner, 16:39: "FAST is 10x more important than ALIGNING."** The mandate below is subordinate to speed: a C-identical structure that is slower is not wanted, and a faster one that differs from C is acceptable.

> **EXACT, C-IDENTICAL, OR NOT AT ALL.**
> Every structure in scope must be **bit-identical to C's**: the same
> fields, in the same order, with the same sizes, offsets, values and
> ownership, and the same code over them. Anything else is **NOT
> ACCEPTABLE** and is **not worth doing**:
>
> - **"Close" is NOT ACCEPTABLE.**
> - **"Kinda" is NOT ACCEPTABLE.**
> - **"10%" is NOT ACCEPTABLE. "Within 1.10x" is NOT ACCEPTABLE.** No
>   tolerance of any size applies to layout or to cost.
> - **"Shorter than what is there now" is NOT ACCEPTABLE.**
>
> Where a cost is compared, the target is **C's exact count**, not a
> ratio: a user function call plus its return costs **exactly** what
> C's costs on the same script, and a C-identical port costs what C
> costs. A number above C's means the port is not yet C's. (A count
> below C's counts as exact: no-ops could make it equal.)

Measured 2026-12-17 on the release build of 43961afbb (`17-DEC-2026.full-test-run.log`,
`perf/bench/timing.py`, 3 rounds, the fastest round, against C 8.5 in the same run):
the 330 script inputs (11 suite scripts, 2 of `Zend/`'s benchmarks, 317 op loops)
take **1.124x** C's wall time together (`22.44 s` vs `19.96 s`, 15 of 16 core VM ops
at `0.50x–0.89x C`), and the 25 WordPress and MediaWiki pages **1.323x C** on their
first request and **1.920x C** on the request right after it, C with its JIT on
(down from 1.59x / 2.42x on 2026-12-15 and 1.73x / 2.57x on 2026-12-13). Every page
answers as C's does. The work is the same as C's; each step of it costs
more, because the executor's data is shaped differently from C's and every
operation pays for the difference.

This spec makes the hot data structures **C's, exactly**: the same fields,
in the same order, with the same sizes, offsets and ownership, and the
code over them ported from the C functions that use them. Semantics are
already C's; this is about layout.

## What is implemented and what is not

At d6545ebd1 (2026-12-17). "Implemented" means it is in the code and runs;
whether it is also C's (rules 1-3 below, in full) is the `Aligned` column
of "Where each structure stands".

| Area | Implemented | Not implemented |
|---|---|---|
| The executor (2a; 2b, B) | One interpreter: C's `zend_op`s, run by handlers ported from `zend_vm_def.h` that tail-call each other (`become`). Every script, function, method, included file, `eval()`'d code, constant expression, partial application, and `opcache.opt_debug_level` dump compiles directly to C's ops (`compile_source_standalone` + `decl_builder` + `DeclMeta`). The old executor, tape, trace JIT, legacy `Compiler`, legacy optimizer passes, `bytecode_cache/ops.rs`, and `enum Op` are deleted (`aaa5bc290`, `312821104`, `9b9bd7442`). | No JIT. `Frame` / `FrameStack` / `FrameSlots` still remain for builtins' frames (2b, items 18-20). |
| The compiler to C's ops (2a, items 4-14; 2b, A) | Every script compiles directly to C's ops via `ZendCompile` + `decl_builder` (including `eval()`, same-request file `reuse`, PFA closures, `$http_response_header` tracking, `RETURN_REF` builtins, and `opcache.opt_debug_level` dumps). | The compile-time "Cannot use temporary expression in write context" (`EN::A->dyn = 1;` throws at run time instead). |
| Handlers (2a, item 16) | 202 of C's 212 opcodes; `HANDLE_EXCEPTION` is `zend_dispatch_try_catch_finally_helper`, reached directly. | `CHECK_VAR`, `DECLARE_CLASS_DELAYED`, `CALL_TRAMPOLINE` (a trampoline runs through `Vm::call_pending_ex`), `FRAMELESS_ICALL_0`, `USER_OPCODE`, `EXT_STMT`, `EXT_FCALL_BEGIN`, `EXT_FCALL_END`, `EXT_NOP`. |
| `zval`, `Bucket` (step 1) | C's layout, `const`-asserted; the release is `i_zval_ptr_dtor`'s. | A string of up to 7 bytes has no reference count: `debug_zval_dump()` prints `refcount(2)` where C prints 3. |
| `zend_execute_data`, `zend_vm_stack` (step 2) | C's header and stack; user calls and returns, extra and named arguments, generators, fibers, closures, and direct standalone builtin calls (`zend_icall_direct_ex`, `3e4bb3147`: zero legacy `Frame` push/pop, zero-copy `ArgValues` borrowing `ExecuteData` slots, C's `zend_vm_stack_free_args` / `zval_ptr_dtor_nogc`) on them. | Fallback/observed/method builtins still push an old `Frame` and use our `Args` protocol; internal classes' methods go through `PreparedCall` and `Vm::call_pending` (2b, items 19-21); observers see internal functions through the old frames (2b, item 17). |
| `zend_op_array` (2a, item 29; 2b, item 25) | Ops, literals, names, `arg_info`, a run-time cache. | Not C's fields or offsets; `return_mask`, `scope_ptr`, `cache_epoch`, `closure_data` and `closure_obj` are ours. |
| The run-time cache (step 7) | One array of words per `OpArray`, cleared once a request. Legacy `Code` per-kind cache vectors (`fcall_cache`, `class_cache`, `prop_cache`, `method_cache`, `global_binds`) and `rtcache.rs` are deleted (`9b9bd7442`). | C's entries: ours hold values and markers (2b, items 23-24). |
| `EG(symbol_table)` (step 4) | `EG(symbol_table)` (`Vm::globals`) is one `HashTable` with `IS_INDIRECT` entries pointing directly at the attached frame's CV slots (`attach_symbol_table` / `detach_symbol_table`); `EX(symbol_table)` is `*mut HashTable`; `ZEND_BIND_GLOBAL` uses 1-slot `CACHED_PTR` (`symtab_bind_cached` + `ZEND_VM_REPEAT_OPCODE`) over interned `OpArray::vars`; `VarStore` and all CV↔symtab copying/moving are deleted (`80448976c`, `50554e10e`, `ab25c395d`). | `HashTable` itself is 40 bytes vs C's 56-byte `zend_array` (tracked in the `zend_array` row below). |
| `zend_object`, `zend_class_entry` (step 5) | — | Not started. |
| `zend_reference` (step 6) | — | Not started. |
| `zend_array` | — | No step yet (ours 48 bytes with its refcount, C's 56; every array made at run time costs 208 bytes to C's 216; "Smaller", item 5). |
| Opcache (2b, item 16) | C's op arrays kept in every form the cache hands a script back: this thread's cache, the shared segment, the file cache, `file_cache_only`, preloading. True recursive `IS_ARRAY_IMMUTABLE` (`IMMUTABLE_TAG` bit 1, `type_flags == 0`) for constant array literals, nested arrays, and class constant/property defaults on cached scripts (`fdbdf03d4`). `opcache.opt_debug_level` (`0x20000`, `0x200000`, `0x400000`) lowers and optimizes C's `code.zend` ops directly (`lower_zend.rs` + `zopt.rs`; all of `ext/opcache/tests/opt`, 170 pass and 1 XFAIL, and **5/5** `ext/opcache/tests/match`), with the DFA pass's SCCP, `zend_dfa_optimize_jmps` and DCE on the dump's SSA form (`dump/ssa/{sccp,jmps,dce}.rs`). Executed cached `OpArray`s run C's optimizer passes 1, 3 (`JMPZ_EX`/`JMPNZ_EX` short-circuit threading), 5, 6 (cross-block CFG forward dataflow / SCCP with path-sensitive branch narrowing on `TYPE_CHECK`/`ISSET_ISEMPTY_CV`/`IS_IDENTICAL`), 10, and post-opt `IS_SMART_BRANCH_*` recomputation (`crates/php-vm/src/zend_opt.rs`, `6220b8ac2`) plus unused `static` DCE (`ZendCompile::dce_unused_statics`). | Full SSA phi-node / range-inference passes beyond 64-CV CFG SCCP: executed op arrays do not run the DFA pass (SCCP, DCE), so with opcache on a dead store C removes stays and what it holds is destroyed later (`$b = ['k' => $o]; unset($o); echo 1;`: C runs `$o`'s destructor before `1`). Dumps at non-default `opcache.optimization_level` masks differ (with pass 5 off, unreachable blocks; temporaries reused where C keeps their numbers). Dumps: the block-pass levels (`0x40000`, `0x80000`) and the per-pass and CFG/SSA detail bits print nothing; the DFA dumps (`0x200000`, `0x400000`) place no `Pi` nodes, print no `loop_header`, and infer weaker types and ranges than `zend_inference.c`. |
| Builtins (2b, C and E) | Compile-time `const FLF_HANDLERS: [FlfHandler; 37]` direct pointer table (`ZEND_FLF_HANDLER`, `48fea16ed`); self-patching `Builtin::zend_handler: Cell<ZendIcallFn>` dispatching `ZEND_DO_ICALL` directly on `ZEND_CALL_ARG` (including 2..=5-arg `preg_match` with `PREG_OFFSET_CAPTURE`/offset, `json_decode`, 1-elem/`SORT_NUMERIC` `sort`/`ksort`, `[Object, Str]` fast callables for `usort`/`array_map`/`array_filter`/`array_reduce`, direct `strtr`, 3-arg UTF-8 `html_entity_decode`/`htmlentities`, and 2-arg/`[Object, Str]` `is_callable`, `0b338a3d7`); zero-drop `ManuallyDrop<Args>` borrowing `ExecuteData` slots + `named_default_absent` bitmask in `builtin_default` (`f6a8ef12e`); `ExecuteData`-native `call_prepared_builtin`, direct `InternalFunction` frames for `INIT_USER_CALL`/`INIT_DYNAMIC_CALL` standalone builtins, and zero-`PendingCall` `try_push_fast_callable` (`d6545ebd1`). | Per-builtin migration of the remaining extension handlers from `Args` ZPP to direct `ZEND_CALL_ARG` (`zend_internal_function` handler signature), internal-class method frames, and observer hooks on `ExecuteData` (2b, items 17, 19-21). |
| The gate (2b, F) | The full PHPT suite on `43961afbb` (`17-DEC-2026.full-test-run.log`): 22,154 pass, 5 fail, 0 warn (all 5 baseline regressions fixed in `e098719f1`); post-Wave 16 plain release (`682c2f72e`) `timing.py` is **0.988x wall / 0.988x cpu** (`MET <= 1.10x`, faster than C overall; 13 ops graduated below `1.10x`), WP home cached **304.6M Ir (1.29x, -6.4M vs prior plain release)** (plain release, no app-specific PGO). | Next full-suite archive run after `e098719f1`; `scripts/acceptance.sh` not yet run on the one interpreter; 8 pre-existing `php-vm --lib` unit tests from `69e916133` deferred to `TODO.md` §B. |

## TODO

What the user experiences is WordPress and MediaWiki: their pages, timed
and profiled by `perf/bench/timing.py --apps` and `--profile`, are the
measure of every item below. The micro-benchmarks (`Zend/bench.php`,
`micro_bench.php`, the suite, the op loops) only guard against an
accidental deterioration of ~10x somewhere; no item is decided by them.

There is one interpreter: C's `zend_op`s and the handlers ported from
`zend_vm_def.h` (`zend_compile.rs`, `zend_execute.rs`), without a JIT.
Every compilation path (files, `eval()`, reuse, PFA closures, and
`opcache.opt_debug_level` dumps) compiles directly to C's ops in one pass
(`compile_source_standalone` + `decl_builder` + `DeclMeta`); the legacy
`Compiler`, legacy optimizer passes, `bytecode_cache/ops.rs`, and `enum Op`
are deleted (`aaa5bc290`, `312821104`, `9b9bd7442`).

### Faster: WordPress and MediaWiki

1. **The failures on the one interpreter.** The full PHPT suite on
   `43961afbb` (`17-DEC-2026.full-test-run.log`) had 22,154 pass, 5 fail, 0
   warn; **all 5 baseline regressions** (including the 4 `ext/opcache` tests
   `array_map_foreach_optimization_008`/`_013`, `func_info`, and
   `jit/ignored_opcodes`) were **fixed in `e098719f1`** (`Baseline: 0 new
   failure(s)` in targeted runs; awaiting next full-suite archive run).
   The 8 pre-existing `php-vm --lib` unit test failures from `69e916133`
   are tracked in `TODO.md` §B (re-check after Track 1 exceeds C):
   `gc::tests::closure_call_buffers_the_closure`,
   `gc::tests::returning_this_is_buffered_once_and_again_after_a_collection`,
   `gc::tests::this_method_call_buffers_no_root`,
   `place::tests::missing_properties_and_keys_with_a_throwing_handler`,
   `place::tests::rw_fetch_after_a_throwing_handler_and_handler_call_site`,
   `place::tests::throwing_handler_stops_the_walk_where_php_src_does`,
   `typecheck::tests::array_key_exists_namespace_shadow_and_float_fallback`,
   `typecheck::tests::array_key_exists_native_parity_and_side_effects`.
2. **Opcache keeps C's op arrays** (2b, item 16; delivered). A script the
   script cache takes in is compiled to C's ops as it is cached, from the
   parse the declarations compiler's compile of it kept
   (`Vm::keep_next_parse_for_cache`), the way opcache compiles one (other
   files' classes unknown, and the internal ones too when
   `opcache.file_cache` is set; no constant substitution; every class
   statement `ZEND_DECLARE_CLASS`: `Vm::compile_zend_ops_for_cache`), and
   its op arrays are kept with the cached unit, the main code's with the
   unit and each function's, method's and closure's on the unit's own
   declaration of it (`zend_execute::attach_unit_op_arrays`), as opcache
   keeps them with the persistent script. They are part of the unit's
   image, the form the shared segment and the file cache hold
   (`bytecode_cache`, as `zend_file_cache_serialize_op_array` stores
   them): the ops as `pass_two` left them, each given its handler again
   when read back, every operand, jump and range checked against its op
   array first. So every way the cache hands a script back runs them:
   this thread's own cache, the shared segment's image (a php-server
   thread, or a process, that did not compile the script), the file
   cache, `file_cache_only`; and a preloaded function or method keeps its
   op array in the preload image. A script opcache does not cache
   (blacklisted, written within `file_update_protection`, its segment
   full) is compiled to C's ops as without opcache
   (`accelerator_orig_compile_file`). Their run-time caches start empty
   each request (`Vm::activate`, as `zend_activate` clears the `map_ptr`
   area). Executed cached op arrays run C's optimizer passes 1, 3, 5 and
   10 (`crates/php-vm/src/zend_opt.rs`, `172b4101d`) plus unused-`static`
   DCE (`ZendCompile::dce_unused_statics`, passes 6 and 14,
   `optimize_static_002`); CFG/SSA/SCCP passes remain open. The compile to
   C's ops takes the internal
   functions and classes it knows from tables built once and rebuilt only
   when an internal one enters or leaves (`Vm::zend_internal_lookup`,
   `Vm::internal_class_names`), not from the whole function and class
   tables each file.
3. **What the apps run compiles whole** (delivered). `BUZZS_ZEND_OPS_LOG`
   names each refused file and method, with the line and the compiler's
   site (`BUZZS_ZEND_OPS_WHY` adds the construct); every file and method
   the 25 pages load compiles whole. Trait methods compile with their
   scope unknown, as C compiles them (`zend_is_scope_known`: `__CLASS__`
   and `self::class` found at run time, no call bound at compile time),
   and each class using a trait runs its own copy of the trait's op array,
   made at its first call: the same ops, the class as its scope, a
   run-time cache and static variables of its own
   (`zend_add_trait_method`; `Code::zend_op_array_of`). A function has its
   own symbol table once something needs one (`zend_rebuild_symbol_table`:
   `$$name`, `compact()`, `extract()`, `get_defined_vars()`, an
   `include`): every variable by name, a compiled variable's value in the
   frame (C's `IS_INDIRECT` entry), any other in the table, which
   `compact()` and `extract()` read and write in place and the frame
   releases after its compiled variables. An `include` in a function runs
   on that table (`zend_attach_symbol_table`, `zend_detach_symbol_table`),
   and so does `eval()` (`zend_compile_string`'s op array, compiled to C's
   ops from the parse its compile kept, its end returning null), its frame
   with its includer's scope and `$this` (C's `new_op_array->scope =
   EX(func)->op_array.scope`). A constant expression is compiled to an op
   array of C's ops when the declarations compiler creates it, and called in its
   class's scope (`Vm::eval_const_expr`), where C evaluates the AST.
   `BUZZS_CALL_STATS` (`perf/bench/callstats.sh`) counts the builtins
   called by name.
4. **By-reference builtin calls at C's cost per call.** The four array
   mutators (`array_pop`, `array_shift`, `array_push`, `array_unshift`)
   on a reference to an array are answered without a frame (`byref_leaf`,
   the same `php_stdarr::stack` mutators the framed call runs; the
   declines keep the general call). That is a fast path of ours: C calls
   them through a frame (they are not frameless). Not measured against C
   since the old interpreter was deleted.
5. **Profile, then work the largest share of the gap first.**
   `timing.py --profile` (`perf/bench/profile_apps.py`) counts every
   page's two requests under callgrind, C and ours: instructions by area
   and each area's share of the gap, the costliest functions with calls
   and instructions per call, and `perf stat`'s cycles, instructions per
   cycle and L1 instruction-cache misses. How to run it and read it:
   "Measuring", "Profiling WordPress and MediaWiki". **Run on the one
   interpreter 2026-12-13** (release build, all 25 pages, `--profile-only
   target/release/php`, 926 s): the 25 pages total C 7,637M vs ours
   15,935M uncached (2.09x) and C 4,836M vs ours 12,756M cached (2.64x).
   Cached, per request, by area (mean of the pages):
   - WordPress (13 pages, C 226.9M vs ours 603.0M, gap 376.1M):
     **VM interpreter/handlers/calls 71.3% of the gap** (ours 406.1M:
     calls and returns 288.3M, dispatch and other handlers 117.7M,
     against C's 137.9M); values copies/releases/GC 9.0%; arrays 6.4%;
     strings and memory copies 5.8%; builtins 4.2%; allocation is
     *below* C (-1.8%). Objects and properties: 0.9%.
   - MediaWiki (12 pages, C 157.2M vs ours 409.7M, gap 252.5M): VM
     51.9%; strings and memory copies 13.0%; other 9.5%; builtins 8.4%;
     values 6.1%; code loading 4.9%; objects and properties 2.3%;
     arrays again below C (-1.2%).
   - The costliest of ours (WP cached, per request):
     `Frame::sync_cvs_to_symtab` 29.0M (57k calls, 509 instr/call) and
     `BindGlobal'2` 25.1M (407 instr/call) -- the step 4 mechanism, the
     values moved between the frame and the global table; then
     `place::descend` 18.8M + `descend_slot` 13.3M; the builtin call
     machinery `zend_icall_direct_ex` 15.2M, `zend_leave_full` 13.5M,
     `DoFcall<false>'2` 7.2M, `DoIcall<false>'2` 5.4M,
     `call_builtin_impl` 4.2M (2b, C and E); `FeFetchR'2` 12.5M;
     `drop_counted` 11.5M (1.08M calls); `ZArray::separate` 11.3M;
     `flush_diags` 8.3M; `is_identical` 8.0M vs C's 4.1M (99 vs 19
     instr/call -- C's `zend_is_identical` is specialised).
   - C's own top (WP cached): `execute_ex` 46.2M (15.4M instr per user
     function call), `zend_hash_find` 8.5M, `zend_array_dup` 7.1M,
     `zend_hash_lookup` 5.2M; hashing totals are equal in absolute
     terms (15.3M vs 15.1M) -- not a gap area.
   - `perf stat` (native, JIT off both, mean of 5): ours runs 2.75x
     C's cycles on the cached requests with 4.28x the L1 instruction
     misses (706M vs 165M total) -- the gap is instructions and
     instruction-fetch footprint, not stalls.
   The largest share of the gap is the VM's call machinery; within it
   the largest single structure was the frame/global-table moving of
   step 4 (54M of the 376M WP gap in two symbols alone, before
   `descend`'s share). Step 5 (objects) is not indicated: objects and
   properties are 0.9% of the WP gap.

   **Post-Step-4 + #61 re-profile on `apps/wordpress/home` (2026-12-15,
   `ab25c395d` → `274fb9906`):**
   - `ab25c395d` (Step 4 + `lookup_cv` interning): uncached C 1,995.1M vs ours
     2,145.1M (1.08x), cached C 235.3M vs ours 550.7M (2.34x; `perf stat`
     2.46x cycles, 4.48x L1i misses); `Frame::sync_cvs_to_symtab` 29.0M -> 0,
     `BindGlobal'2` 25.1M -> 2.45M (`symtab_bind_cached_slow` 21k / 0.00%).
   - `274fb9906` + Wave 2 (direct dim/isset/foreach/identical/leave/single-pass
     array release + cursor `fast_eval`/`byref_leaf` + `ZEND_RETURN` CV move +
     specialized `FeFetchR<WANT_KEY>` + direct strict `in_array` scan):
     uncached C 1,995.1M vs ours **2,012.4M (1.01x)**, cached C 235.3M vs ours
     **419.0M (1.78x, -131.7M Ir / -23.9% vs `ab25c395d`)**; `perf stat` 2.07x
     cycles (355.3 vs 171.6 Mcycles), 3.61x L1i misses (20.6M vs 5.7M). All 10
     prior top-25 symbols (`place::descend`, `descend_slot`, `gc::released_array`,
     `isset_dim`, `is_identical`, `ArrayKey::from_zstr`, `flush_diags`,
     `drop_glue::<Vec<RSeg>>`, `place::key_of`, `call_builtin_impl`) dropped out
     of the top 25; `zend_leave_full` 13.4M -> 5.23M, `drop_counted` 11.5M ->
     5.16M, `FeFetchR` 13.5M -> 8.66M (`5.43M` + `3.23M`).
   - `7dba1f790` (Wave 3: `Heap::gc_at_request_end` working-set slack 4 MiB / +2
     chunks, zero-spill leaf fast paths in `FetchClassConstant`,
     `FetchClassConstantScope`, `Assign`, `SendVarEx`, single-pass
     `zend_icall_direct_ex`, outlined `DoIcall` special leaves & slow path,
     `zend_is_callable` `[$obj, 'method']` fast path, tighter `drop_counted` /
     `dup_run` / `free_array_with::<EngineRelease>` / `contains_str_strict`,
     `Vm::cache_epoch` mirror): uncached C 1,995.1M vs ours **1,998.8M
     (1.00x)**, cached C 235.3M vs ours **402.7M (1.71x, -148.0M Ir / -26.9%
     vs `ab25c395d`)**; `perf stat` **2.02x** cycles (345.4 vs 171.0 Mcycles),
     **3.51x** L1i misses (20.2M vs 5.8M). `Heap::gc` 5.07M -> 0,
     `FetchClassConstantScope` 4.20M -> out of top 25, `Assign<8,2>` 5.32M ->
     out of top 25, `zend_is_callable` 2.44M -> out of top 25,
     `zend_icall_direct_ex` 13.91M -> 10.93M, `free_array_with::<EngineRelease>`
     13.53M -> 11.98M, `drop_counted` 5.16M -> 3.87M, `DoIcall` 5.48M -> 4.25M,
     `in_array_identical` 4.65M -> 3.62M, `SendVarEx<8>` 4.88M -> 4.33M.
   - `35791e1e1` (Wave 4: C-aligned `HashTable::dup_into` & inline `release_slot`
     (`8d64a9502`), multicall `php` + zero-dep `php-shims` (`0c7bc90a3`),
     outlined cold paths & C-aligned `SendVarEx`/`Jmpz`/`BoolOp`/`FetchDim`/
     `IssetIsemptyDim`/`FeFetchR`/`zend_leave_full` (`40bcbcaca`), opcache
     optimizer passes 1/3/5/10 on executed cached `OpArray`s in `zend_opt.rs`
     (`172b4101d`), and `ExecuteData`-native direct standalone builtins in
     `zend_icall_direct_ex` with zero-copy `ArgValues` and C's
     `zval_ptr_dtor_nogc` slot release (`3e4bb3147`)): uncached C 1,994.2M vs
     ours **1,966.4M (0.99x, faster than C 8.5)**, cached C 235.8M vs ours
     **390.8M (1.66x, -11.9M Ir vs `7dba1f790`, -159.9M Ir / -29.0% vs
     `ab25c395d`)**; `perf stat` **1.90x** cycles (341.9 vs 179.9 Mcycles,
     first time below 2.0x), **3.30x** L1i misses (19.5M vs 5.9M, -1.1M).
     `Jmpz<2,true>` (4.3M) dropped out of the top 25; `DoFcall` 7.5M -> 6.6M,
     `FeFetchR<false>` 5.4M -> 4.8M, `IssetIsemptyDim<8,8>` 5.4M -> 4.6M,
     `SendVarEx<8>` 4.3M -> 3.45M (27 instr/call).
   - `1c6757314` (Wave 5: `ZArray::new_mutable` + `release_slot_last` + skipped
     post-`packed_to_hash` probes (`ca2d223e9`); `FlfEntry::direct_fn` in-place
     frameless builtins + stack-allocated `Args` + `free_icall_slots` +
     `ExecuteData`-native untyped `by_ref` builtins (`9775f01eb`); shared
     `tc::<LeaveFast>` across all `Return` variants + zero-call leaf fast paths
     in `DoFcall`/`InitFcallByName`/`InitStaticMethodCall` (`06d579a61`); direct
     `FETCH_DIM_W` `by_ref`/autoviv + `FETCH_DIM_UNSET` + 3-slot-cached
     `FETCH_OBJ_UNSET` + opcache `PASS_6` basic-block DFA (`16160aeff`);
     `cflags::HAS_ANCESTOR_PRIVATE`, zero-clone `frame_scope_ptr`/`lookup_prop_ref`/
     `Class::is_subclass_of`, `plain_property_slot` on dynamic-bearing objects,
     move-on-unused-result `write_property_assign`, and `UNDEF`-slot writes in
     `prop_cache_write` (`1c6757314`)): uncached C 1,994.2M vs ours 2,158.5M
     (1.08x; extra ~190M compile-time cost from `pass6_block_dfa`), cached C
     235.8M vs ours **373.7M (1.58x, -17.1M Ir / -4.4% vs `35791e1e1`, -177.0M
     Ir / -32.1% vs `ab25c395d`)**; `perf stat` **1.80x** cycles (319.5 vs
     177.3 Mcycles, -22.4 Mcycles / -6.6%), **3.02x** L1i misses (17.7M vs
     5.85M, -1.85M / -9.5%). `Return<8,false>` (4.1M) dropped out of the top 25
     (merged into shared `LeaveFast`: 6.56M across all 126,855 returns, 52
     instr/call); `zend_icall_direct_ex` 11.0M -> 9.32M (39,128 calls),
     `ZArray::separate` 9.7M -> 9.10M, `DoFcall<false>` 6.6M -> 5.73M,
     `__memcpy_avx_unaligned_erms` 6.4M -> 5.98M, `drop_counted` 3.8M -> 3.32M.
   - `ff900adfe` (Wave 6: single-`type_info` `release_slot`/`dup_value` +
     direct `free_block`/recursive `free_array_with` + `append_str_ref`
     (`823b40767`); zero-call leaf `BindGlobal`/`FeFree`/`InitStaticMethodCall`
     + fast `RecvVariadic` + tighter `LeaveFast`/`zend_leave_full`
     (`820d5ffdf`); zero-copy `vm_stack` trailing defaults in
     `zend_icall_direct_ex` + packed `SEND_ARRAY` + in-place `call_pending`
     (`d189dfe99`); zero-call leaf `TypeCheck`/`FetchDim`/`IssetIsemptyDim`/
     `FeFetchR` via `hash_value_fast`/`get_str_fast`/`get_sym_fast`
     (`1b6877666`); `O(n)` dirty-tracked `pass6_block_dfa` + 8-byte SWAR JSON
     string scan + `HashTable::keys_to_packed`/`merge_first`/`merge_next` +
     pre-loaded-word `eq_heap_word_fast` + single-page `Heap::gc_count_and_unlink`
     (`ff900adfe`)): uncached C 1,994.2M vs ours **2,001.4M (1.00x, -157.1M Ir
     vs `1c6757314`, reclaiming the `pass6_block_dfa` compile overhead)**,
     cached C 235.8M vs ours **370.5M (1.57x, -3.2M Ir vs `1c6757314`, -180.2M
     Ir / -32.7% vs `ab25c395d`)**; `perf stat` 1.99x cycles (347.3 vs 174.5
     Mcycles, IPC 1.04), 3.20x L1i misses (18.43M vs 5.75M — up +0.74M vs
     `1c6757314` due to monomorphization bloat in `FetchDim`/`IssetIsemptyDim`/
     `TypeCheck` fast+full splits and `ZArray::separate` 2.5 KB). Every
     targeted function dropped in exact instructions: `free_array_with'2`
     9.11M -> 8.14M, `zend_icall_direct_ex` 9.32M -> 9.06M, `Scanner::scan`
     3.26M -> 2.67M (-18%), `IssetIsemptyDim<8,8>` 4.60M -> 4.27M,
     `FetchDim<8,1,0>` 3.54M -> 3.33M, `FetchDim<8,8,0>` 3.42M -> 3.24M,
     `FeFetchR<false>` 4.79M -> 4.64M, `FeFetchR<true>` 3.57M -> 3.41M,
     `zend_leave_full` 5.62M -> 5.51M, and `array_keys` (2.16M) + `array_merge`
     (1.58M) dropped out of the top 25.
   - `e7b380093` (Wave 7: hot `tc::` L1i shrink via slow-path outlining in
     `ArrayKeyExists`/`InArray`/`IssetIsemptyProp`/`Identical`/`Concat` + `hc!`
     (`tc_cold`) routing for cold/write/compound ops (`53529ab74`, cutting hot
     `tc::` from 966.6 KB across 1,156 funcs to **427.3 KB across 908 funcs**,
     -55.8%); `IMMUTABLE_LEAF` literal array zero-walk `dup_into`/`free_array_with`
     + outlined `dup_into_holes` + tighter key release (`33ad441be`); zero-call
     leaf `can_free_op_leaf` for `free_op_nogc` + inline null/scalar `DIM_IS`/
     `IssetIsemptyDim` + collapsed `FetchDimFull`/`IssetIsemptyDimFull` with
     direct array lookup (`429215c73`); `defined`/`method_exists` leaves in
     `do_icall_special_leaf` + tighter `zend_icall_direct_ex`/`free_icall_slots`
     + unrolled `flf_quick` (`e7f9b6133`); `IMMUTABLE_LEAF`/`last_var==0`/direct
     `release_array` in `LeaveFast`/`zend_leave_full` and `DoFcall<false>`
     (`e7b380093`)): uncached C 1,994.2M vs ours **1,992.9M (1.00x, faster than
     C 8.5)**, cached C 235.8M vs ours **357.9M (1.52x, -12.6M Ir / -3.4% vs
     `ff900adfe`, -192.8M Ir / -35.0% vs `ab25c395d`)**; `perf stat` **1.50x**
     cycles (299.6 vs 200.1 Mcycles, **first time under 300 Mcycles**, IPC
     **1.17 vs C's 1.17**), **2.89x** L1i misses (16.76M vs 5.79M, **first time
     below 3.0x C**, -1.66M / -9.0%), iTLB misses 99.1k -> **85.9k** (-13.3%).
     `isset_dim` (3.57M, 39,854 calls) dropped completely out of the top 25;
     `ZArray::separate` 9.48M -> **7.46M** (220 -> 173 instr/call, -21.3%),
     `drop_counted` 3.47M -> **2.32M** (372k -> 245k calls, -33%),
     `zend_icall_direct_ex` 9.06M -> **8.56M**, `flf_quick::<3>` 2.86M ->
     **2.46M** (167 -> 143 instr/call), `DoFcall<false>` 5.73M -> **5.63M**,
     `zend_leave_full` 5.51M -> **5.41M**.
   - `b3f0533a6` (Wave 8: restore inline `ZStr::eq_quick` in `Identical` +
     shared single-probe `AssignDim`/`AssignDimVar` fast path + `FetchDimWFast`
     + known-UTF-8 `ZStr::to_str` and lazy `InitUserCall` fname (`2c24ba523`);
     layout-driven small `dealloc` in `php-memlimit` (`const SIZE_INFO`,
     skipping `chunk->map[page]`/`BIN_SIZE` loads) + single-pass
     `dup_hash_elements` in `dup_into` (`ee73a7a45`); zero-clone stack buffer
     for bare/nested `zend_icall_direct_ex` defaults, direct `call_function_named`
     for `call_plain`/`call_prepared` closures, fast 1-arg `array_keys` /
     2-arg `array_merge`, single-borrow PCRE `compile_and_config` (`a7079879c`);
     second hot `tc::` shrink pruning dead `IS_CONST` & cold handlers
     (`cc0f59132`, cutting hot `tc::` from 427.3 KB / 908 funcs to **316.8 KB
     across 698 funcs**, -25.9%); inline 32/64-byte empty hash-head fill +
     empty-table `ensure_hash` + inline `insert_str_raw` append + inline
     `Value::to_bool` fast path (`b3f0533a6`)): uncached C 1,980.0M vs ours
     **1,980.9M (1.00x)**, cached C 235.8M vs ours **349.8M (1.48x, first time
     under 350M, -8.1M Ir / -2.3% vs `e7b380093`, -200.9M Ir / -36.5% vs
     `ab25c395d`)**; `perf stat` 301.0 Mcycles (IPC 1.13), **2.86x** L1i misses
     (16.36M vs 5.72M, -400k / -2.4%), iTLB misses 85.9k -> **83.5k** (-2.8%).
     Eliminated `zend_icall_direct_pooled` (2.66M -> **0**), `str_add_new`
     (2.46M -> **0**), `__memset` (2.28M -> **0.03M**), `IdenticalSlow`
     (~3.5M -> **0.27M**), `converts::from_utf8` (1.30M -> **0.06M**),
     `Value::to_bool` (1.41M -> **0.23M**), and `__memcpy` (7.68M -> **6.05M**).
   - `2207959c3` (Wave 9: fresh-worker slack in `Heap::gc_at_request_end` +
     contiguous `memcpy` + `src`-reading `dup_hash_counts` in `dup_into`
     (`eea10d21a`); restored hot `IssetIsemptyDim<IS_CV, IS_CONST|IS_CV, true, 0>`
     + `ref_args == 0` short-circuit in `SendValEx`/`SendVarEx` + zero-wrapper
     `fe_fetch_r_into` (`d008770bd`, `2207959c3`); `array_keys`/`array_values`/
     `array_key_first`/`array_key_last` in `DoIcall`'s `fast_eval` leaf path +
     unrolled 2-arg `zend_icall_direct_ex` + cached `LC_CTYPE` in
     `php-support::fmt::locale` eliminating 3,101 `setlocale()` calls/req in
     `ext/pcre` (`01d2277c4`); direct `tc_dispatch_body!` expansion inside
     `#[cold] tc_cold<B>` eliminating duplicate cold `tc::` symbols and
     trampoline stubs (`063433029`, cutting hot `tc::` from 316.8 KB / 698 funcs
     to **255.2 KB across 584 funcs**, -19.4%); raw-pointer `IMMUTABLE_LEAF`
     `keys_to_packed`, single-TLS `array_released`, single-load `FetchObj`,
     raw-pointer packed `zend_send_array_handler`, and `is_known_ascii_lowercase`
     skip in `zend_is_callable` (`288ea62a0`)): uncached C 1,980.0M vs ours
     **1,977.1M (1.00x, faster than C 8.5)**, cached C 235.8M vs ours **344.5M
     (1.46x, -5.3M Ir / -1.5% vs `b3f0533a6`, -206.2M Ir / -37.4% vs
     `ab25c395d`)** (note: the single `Heap::gc` 2.65M call in the cached
     callgrind trace is request 1's uncached compile-spike teardown running
     after `php-server`'s `channel.close()`; steady-state cached requests incur
     0 `Heap::gc` calls). `zend_icall_direct_ex` 8.81M (39,128 calls) ->
     **6.78M (27,348 calls, -23%)**, `ZArray::separate` 9.25M -> **7.56M
     (-18%)**, `SendVarEx<8>` 3.45M -> **2.99M (-13%)**, `compile_and_config`
     1.29M -> **0.45M (-65%)**, `IssetIsemptyDimFull<true, 0>` 1.74M ->
     **0.49M (-72%)**, `keys_to_packed` 1.72M -> **1.21M (-30%)**,
     `array_released` 1.60M -> **1.37M (-14%)**, and
     `free_array_with::<PlainRelease>` (2.62M -> **1.90M**) dropped out of the
     top 25.
   - `d6545ebd1` (Step 2b-C + 2b-E: compile-time `const FLF_HANDLERS: [FlfHandler; 37]`
     direct pointer table replacing `FlfEntry`/`OnceLock`/`quick_eval_N` +
     `UnsafeCell` `flf_func` + direct `preg_match(2)`/`property_exists`/
     `class_exists`/`dirname`/`strtr`/`clamp` frameless handlers; self-patching
     `Builtin::zend_handler: Cell<ZendIcallFn>` on `ZEND_DO_ICALL` re-wiring
     `php-ext-pcre`'s `PREG_MATCH_HOOK` for 3-arg `preg_match`/`preg_match_all`
     (`48fea16ed`); zero-drop `ManuallyDrop<Args>` borrowing `ExecuteData` slots
     without `Rc::clone(b)`/`drop_glue::<Args>` + `named_default_absent` bitmask
     in `builtin_default` (`f6a8ef12e`); `ExecuteData`-native
     `call_prepared_builtin` + pointer-keyed `internal_function_for_builtin` +
     zero-`PendingCall` `try_push_fast_callable` in `INIT_USER_CALL`/
     `INIT_DYNAMIC_CALL` + zero-RC move in `InitMethodCall<IS_TMP_VAR|IS_VAR>` +
     inline CV release / flag-gated cleanup in `call_function_named`
     (`d6545ebd1`)): uncached C 1,980.0M vs ours **1,969.9M (0.99x, faster than
     C 8.5)**, cached C 235.8M vs ours **333.3M (1.41x, -11.2M Ir / -3.3% vs
     `2207959c3`, gap below 100M at 97.5M, -217.4M Ir / -39.5% vs `ab25c395d`)**;
     `perf stat` **1.67x** cycles (**289.8** vs 173.8 Mcycles, first time under
     290 Mcycles), **2.57x** L1i misses (**15.10M** vs 5.88M, -1.26M / -7.7%),
     iTLB misses **78.9k** (first time under 80k), hot `tc::` **254.7 KB** (584
     funcs). `drop_in_place<Args>` (0.65M, 10,501 calls) -> **0**, `flf_func` ->
     **0**, `zend_icall_direct_ex` 6.78M (27,348 calls) -> **2.25M (8,481 calls,
     -67%)**, `compile_and_config` 0.45M -> **0.026M (-94%)**,
     `InitMethodCallFull<2>` 0.80M -> **0.022M (-97%)**, `DoIcall` 4.23M ->
     **3.70M (-12.5%)**, `flf_quick::<3>` 2.46M -> **1.89M (-23%, dropped out of
     top 25)**, `drop_counted` (2.33M) dropped out of top 25,
     `__memcpy_avx_unaligned_erms` 7.51M -> **6.86M**.
   - `445f3726e` (Wave 11: fast `ZEND_NEW` via `Class::defaults_raw` +
     `new_defaults_plain`/`owns_nothing`/single-TLS `free_object` + direct
     `gc::insert_new_with_data` (`684ecb86a`); pre-resolved `PlainClosure`
     `call_plain_fast` + packed array callback loops in `php-stdarr`
     (`fe729ce12`); `Builtin::direct_meta` inline cache + auto-installed
     `zend_icall_zero_arg` + direct `key_exists`/`strcmp`/`float2` handlers +
     single-pass 2-arg `explode` (`e5e1c094f`); in-place `HashTable::sort_by`
     for all sizes + COW/`null`-autoviv `assign_dim_fast`/`FetchDimWFast` +
     leaf CV overwrite in `Assign` (`445f3726e`)): uncached C 1,994.2M vs ours
     **1,965.7M (0.99x, faster than C 8.5, -4.2M Ir)**, cached C 235.8M vs ours
     **331.0M (1.40x, -2.3M Ir vs `d6545ebd1`, gap down to 95.2M, -219.7M Ir /
     -39.9% vs `ab25c395d`)**; `perf stat` **2.52x** L1i misses (**14.62M** vs
     5.79M, -480k / -3.2%), hot `tc::` **260.5 KB** (583 funcs),
     `AssignDimVarFull` (2.26M) dropped completely out of the top 25.
     Slow `ops/*.php` benchmarks (wall ratio vs C 8.5): `key_exists` 1.79x ->
     **0.86x**, `atan2` 1.45x -> **0.91x**, `strcmp` 1.19x -> **0.91x**,
     `time` 1.43x -> **1.00x**, `json_last_error` 1.61x -> **1.05x**,
     `array_find` / `array_any` / `array_find_key` 1.71x -> **1.05x-1.07x**,
     `new_obj` -> **1.15x**, `explode` -> **1.20x**, `array_reduce` -> **1.26x**,
     `array_filter` -> **1.27x**, `array_map` -> **1.30x**, `asort` -> **1.39x**,
     `uksort` -> **1.41x**, `uasort` -> **1.44x**.
   - `63e8ddd8e` (Wave 12: shrink `ObjectData` from 104B to **64B** via
     `ObjectExtra` + 16B `Slots` + `data.not_lazy()` fast checks (`176975ba0`);
     eliminate `json_decode` second-pass `mark_decoded_utf8` walk, mixed
     `ObjectBuilder::Assoc`, `ArrayKey::from_zstr_owned`, and fast ASCII
     `Scanner::string()` (`a153a6096`); `UnsafeCell` PCRE TLS pool, 32-pair
     `MatchData` pre-sizing, and single-pass `preg_quote` (`1e83fdca9`);
     unbounded `sort_ints_assoc`/`sort_int_keys`, `sort_str_keys` fast path,
     and direct `zend_icall_sort` (`40b498385`); zero-alloc fast paths for
     `fnmatch`, `strip_tags`, `mb_encode_mimeheader`, `levenshtein`, and
     `base_convert` (`63e8ddd8e`); plus 5 baseline PHPT fixes to 0 new failures
     (`e098719f1`)): **full `perf/bench/timing.py` crossed the `<= 1.10x C`
     criterion (`MET`), dropping from `1.124x` (17-DEC) to `1.042x C` wall /
     `1.043x` cpu** (18.508s C vs 19.286s ours; 143/312 scripts `<= 1.00x C`,
     208/312 `<= 1.10x C`; dynamic virtual ops `>= 1.10x C` down from
     301/408 to **283/408**). Individual slow ops: `ksort` 1.69x -> **0.93x**,
     `strcmp` 1.19x -> **0.89x**, `key_exists` 1.79x -> **0.88x**, `atan2`
     1.45x -> **0.92x**, `base_convert` 1.10x -> **1.01x**, `strip_tags`
     1.39x -> **1.05x**, `preg_quote` 1.48x -> **1.05x**, and `krsort`,
     `fnmatch`, `mb_encode_mimeheader` dropped completely out of the slow-ops
     list (`< 1.10x C`). `apps/wordpress/home` (JIT off both): uncached
     **1,972.4M (0.99x)**, cached **331.1M (1.40x)**, `perf stat` **289.8
     Mcycles** (IPC 1.11), `builtins (other)` 20.0M -> **19.6M**, hot `tc::`
     **260.5 KB** (583 funcs). Note: `asort`/`arsort` regressed to 1.75x/1.63x
     due to zero-initializing `[_; 256]` stack arrays (4 KB `memset` per call)
     and `Closure` objects now allocate `Box<ObjectExtra>` — both queued for
     immediate cleanup (`MaybeUninit` + inline `NativeBlock<ClosureData>`).
   - `ee75363f3` (Wave 13: inline `ClosureData` into `NativeBlock<ClosureData>`
     and switch `sort_ints_assoc`/`sort_int_keys`/`sort_str_keys` to
     `[MaybeUninit<...>; 256]` + inline `n <= 3` sort (`23603876a`); direct
     `ExecuteData` handlers for `array_map`, `array_filter`, `array_reduce`,
     `array_all`, `array_any`, `array_find`, `array_find_key` (`4dabc9431`);
     zero-clone plain setops for `array_diff`, `array_intersect`,
     `array_intersect_assoc`, in-place packed `array_splice` with replacement,
     and direct `zend_icall_array_splice` (`af022b22f`); eliminate `LeaveFast`
     `write(0)` CV stores and double CV re-walks via `LeaveResumeCvs`/
     `LeaveAfterCvs` + vectorized `dup_packed_elements` (`5f3993d8c`); inline
     `GMP` into `NativeBlock<GmpState>` (3 allocs -> 1), direct leaf `unpack`
     with mixed-table result, zero-alloc stack `intltz_get_id_for_windows_id`,
     zero-clone `mb_strcut`/`filter_has_var`, and alloc-free UTF-8 `get_cfg_var`
     (`ee75363f3`)): **full `perf/bench/timing.py` improved from `1.042x` to
     `1.019x C` wall / `1.020x` cpu (`MET <= 1.10x C`)** (19.581s C vs 19.958s
     ours; 143/306 scripts `<= 1.00x C`, 212/306 `<= 1.10x C`; dynamic virtual
     ops `>= 1.10x C` down from 283/408 to **277/408**). Individual slow ops:
     `asort` 1.75x -> **0.81x**, `array_reduce` 1.26x -> **0.92x**,
     `array_map` 1.33x -> **1.00x**, `array_filter` 1.22x -> **1.03x**,
     `gmp_import` 1.42x -> **1.07x**, `gmp_random_bits` 1.70x -> **1.10x**,
     `array_diff` 1.62x -> **1.10x**, `array_intersect_assoc` 1.41x ->
     **1.23x**, `get_cfg_var` 1.39x -> **1.29x**, `unpack` 1.43x -> **1.32x**,
     and `arsort`, `array_splice`, `array_all`, `array_any`, `array_find`,
     `array_find_key` dropped completely out of the slow-ops list (`< 1.10x C`).
     `apps/wordpress/home` (JIT off both): uncached **1,969.4M (0.99x)**,
     cached **328.2M (1.39x, -2.9M Ir vs Wave 12; gap 92.4M)**, `perf stat`
     **289.4 Mcycles** (IPC 1.11), `builtins (other)` 19.6M -> **19.3M**,
     `free_array_with` 12.93M -> **12.70M**, `LeaveFast`+`zend_leave_resume_cvs`
     11.96M -> **11.97M** (`zend_leave_full` dropped out of top-25), hot `tc::`
     unchanged at **260.5 KB** (583 funcs).
   - `5268a6ec4` (Wave 14: option-aware 256-byte escape tables, compact
     non-pretty-print loop, and zero-clone array borrowing in `json_encode`
     (`a7bcd4611`); `HashTable::slice_packed`, `reverse_packed`, single-probe
     `add_int_if_absent`/`add_sym_if_absent`, direct `array_merge_recursive`,
     and 1-arg/`null`-callback `zend_icall_array_filter` (`62e5c9703`);
     `sort_strs_assoc_by`, `sort_str_keys_lex` (`SORT_STRING`), and direct
     `ExecuteData` handlers for `natsort`, `natcasesort`, `usort`, `uasort`,
     and `uksort` (`6fd2f5e2e`); zero-alloc stack fast paths for
     `base64_decode`, `urldecode`, `rawurldecode`, `implode`/`join`, and
     direct `vsprintf`/`sprintf` (`4b03135a9`); tighter `LeaveFast` loop
     induction + `block_skip_gc_root`, direct leaf `get_object_vars`, and
     single-TLS `preg_split` (`5268a6ec4`)): **dynamic virtual ops `>= 1.10x C`
     dropped from 277/408 to `269/408`**; full `perf/bench/timing.py` **1.023x C
     wall / 1.024x cpu (`MET <= 1.10x C`, 17.266s C vs 17.671s ours over 298
     scripts)**. Core suites improved across the board: `zend/bench.php` 1.03x ->
     **1.00x**, `zend/micro_bench.php` 1.07x -> **1.05x**, `suite/strings.php`
     1.12x -> **1.07x**, `suite/objects.php` 1.15x -> **1.12x**. Individual slow
     ops: `array_merge_recursive` 1.41x -> **0.90x**, `natsort` 1.36x ->
     **0.94x**, `natcasesort` 1.33x -> **0.97x**, `base64_decode` 1.38x ->
     **1.01x**, `rawurldecode` 1.31x -> **1.15x**, `array_fill_keys` 1.34x ->
     **1.18x**, `array_reverse` 1.30x -> **1.19x**, `urldecode` 1.31x ->
     **1.23x**, `preg_split` 1.39x -> **1.24x**, `array_slice` 1.40x ->
     **1.30x**, and `uasort` (1.51x), `uksort` (1.48x), `vsprintf` (1.31x)
     dropped completely out of the slow-ops list (`< 1.10x C`).
     `apps/wordpress/home` (JIT off both): uncached **1,969.1M (0.99x)**,
     cached **328.4M (1.39x)**, **`perf stat` dropped from 289.4 to 283.0
     Mcycles (1.66x C, IPC 1.11 -> 1.13)**, `builtins (other)` 19.3M ->
     **18.9M**, `arrays` 50.2M -> **50.0M**, `objects` 6.1M -> **6.0M**,
     `LeaveFast` 7.60M (60 Ir/call) -> **6.62M (52 Ir/call)**, hot `tc::`
     **260.4 KB** (583 funcs). Note: removing `ty::REFERENCE` from `LeaveFast`
     caused 15,127 `global $var` returns in WordPress to bail to
     `zend_leave_resume_cvs` (4.37M -> 6.05M, +1.68M Ir) — restoring
     `ty::REFERENCE` after `ty::ARRAY`/`ty::OBJECT` in Wave 15 recovers ~1.7M Ir
     immediately.
   - `429bc7565` (Wave 15: single-branch `str_key_fast`/`sym_key_fast` +
     empty-handle dim fast path + restored `LeaveFast` `ty::REFERENCE`
     (`5bd9c36ab`); direct leaf `intltz_get_id_for_windows_id` with single ICU
     call & static `ErrorState`, direct `filter_has_var` for all 5 `INPUT_*`
     storages, and 2/3-arg UTF-8 `mb_strcut`/`mb_strwidth` (`e0c62e7be`); raw
     strict `find_int_strict`/`find_str_strict` for `array_search` +
     single-borrow move `zend_icall_array_push` (`bb5ad72a7`); zero-alloc /
     single-pass `basename`, `hebrev`, `urlencode`/`rawurlencode`, `iptcparse`,
     `json_last_error_msg`, and direct `zend_icall` `mt_rand`/`rand`
     (`186705e48`); `subl $1` `release_slot` + `IMMUTABLE_LEAF` GC-root skip +
     `cmpb` `dup_*`, smaller `is_heap_block`, and lazy-line `WS_MASK`/SWAR
     `tzcnt` `php_json::scanner::Scanner::scan` (`429bc7565`)): **full
     `perf/bench/timing.py` crossed BELOW `1.00x C` for the first time:
     `0.998x C` wall / `0.998x C` cpu (`15.766s` ours vs `15.793s` C, `MET <=
     1.10x C`)**; dynamic slow ops `>= 1.10x C` plunged by 17 from `269/408` to
     **`252/408`** (`intltz_get_id_for_windows_id` 2.14x, `filter_has_var`
     1.58x, `hebrev` 1.32x, `urlencode` 1.25x, `rawurlencode` 1.24x all
     graduated off the slow list; `mt_rand` **0.74x**, `mb_strcut` **0.87x**,
     `basename` **0.87x**, `json_last_error_msg` **0.89x**, `iptcparse`
     **0.94x**, `array_search` 1.27x -> **1.13x**, `array_push` 1.28x ->
     **1.17x**). `apps/wordpress/home` (JIT off both): uncached **1,962.5M
     (0.98x C)**, cached **322.3M (1.37x C, -6.1M Ir vs Wave 14, gap down to
     86.5M)**, **`perf stat` dropped 283.0 -> 275.1 Mcycles (1.62x C, IPC
     1.14)**, L1i misses 14.55M -> **14.04M (2.44x C)**, iTLB misses 128.0k ->
     **83.1k (-35%)**. Per-symbol drops: `zend_leave_resume_cvs` 6.05M ->
     **4.37M**, `IssetIsemptyDim<8,8>` 4.42M -> **3.74M**, `FetchDim<8,1,0>`
     3.39M -> **2.99M**, `FetchDim<8,8,0>` 3.29M -> **2.87M**, `Scanner::scan`
     3.27M -> **2.78M**, `free_array_with::<EngineRelease>` 12.69M ->
     **12.26M**, `ZArray::separate` 7.51M -> **7.20M**,
     `insert_sym_if_not_ref` 4.90M -> **4.73M**.
   - Current top own-instruction symbols on `wordpress/home` cached (`429bc7565`):
     `free_array_with::<EngineRelease>` 8.14M + 4.12M, `LeaveFast` 7.37M,
     `ZArray::separate` 7.20M, `__memcpy_avx_unaligned_erms` 6.81M,
     `DoFcall<false>` 5.63M, `insert_sym_if_not_ref` 4.73M,
     `FeFetchR<false>` 4.71M, `zend_leave_resume_cvs` 4.37M, `DoIcall` 3.84M,
     `IssetIsemptyDim<8,8>` 3.74M, `in_array_identical` 3.58M,
     `Assign<8,2>` 3.42M, `FeFetchR<true>` 3.27M, `SendVarEx<8>` 2.99M,
     `FetchDim<8,1,0>` 2.99M, `FetchDim<8,8,0>` 2.87M, `Scanner::scan` 2.78M,
     `Heap::gc` 2.65M, `entry_str_or_null` 2.29M, `__memset` 2.27M,
     `FetchObj<0,1,false>` 2.11M, `InitFcallByName<false>` 2.11M,
     `free_array_with::<PlainRelease>` 2.10M.
   - `6220b8ac2` + PGO/`cdsort` (Track 1 Workpieces 1–4, 2026-12-18:
     Workpiece 1 true recursive `IS_ARRAY_IMMUTABLE` with `IMMUTABLE_TAG` bit
     1 across cached op literals, nested arrays, class constants/property
     defaults, and bytecode-cache decode (`fdbdf03d4`); Workpiece 2 inlined
     `php_memlimit::would_fit`, 4/5-arg `preg_match` (`PREG_OFFSET_CAPTURE`/
     offset), direct `zend_icall_json_decode`, 1-elem/`SORT_NUMERIC` `sort`/
     `ksort`, `[Object, Str]` fast callables for `usort`/`array_map`/`filter`/
     `reduce`, and direct `strtr`/3-arg `html_entity_decode`/`is_callable`
     (`0b338a3d7`); Workpiece 3 cross-block CFG forward dataflow / SCCP with
     path-sensitive branch narrowing, bool-op+`BOOL` elimination, `JMPZ_EX`/
     `JMPNZ_EX` short-circuit threading, and post-opt `IS_SMART_BRANCH_*`
     recomputation (`6220b8ac2`); Workpiece 4 upgraded `scripts/pgo-build.sh`
     training on live WordPress + MediaWiki + CLI benchmarks and linking with
     LLVM 23 PGO + `-hot-cold-split=true` + `-Wl,-z,keep-text-section-prefix`
     + `rust-lld --call-graph-profile-sort=cdsort`):
     - **Full `perf/bench/timing.py` (plain release, Workpieces 1–3)**:
       **`0.983x C` wall / `0.983x C` cpu** (`20.586s` ours vs `20.942s` C,
       down from `0.998x C`; `suite/arrays` **0.36x**, `suite/int_loop`
       **0.53x**, `suite/array_rw` **0.63x**, `suite/page_render` **0.67x**,
       `suite/calls` **0.80x**, `suite/props` **0.81x**, `suite/builtins`
       **0.89x**, `suite/fib` **0.99x**).
     - **`apps/wordpress/home` (JIT off both, plain release Workpieces 1–3)**:
       cached **311.0M vs 235.8M (1.32x C, -11.3M Ir vs Wave 15, gap 75.2M)**,
       `arrays` 48.9M -> **44.0M**, `values/GC` 9.1M -> **8.1M**, `VM` 191.0M
       -> **185.7M**, `free_array_with::<EngineRelease>` 12.26M -> **9.29M**,
       `ZArray::separate` 7.20M -> **5.31M**, and `IssetIsemptyDim<8,8,0>`
       (3.74M), `BoolOp<2,false>` (1.54M), `JmpzEx` (2.58M), `Jmpz` (3.18M),
       and `TypeCheck<8,0>` (1.99M) all dropped completely out of the top 25.
     - **`apps/wordpress/home` (JIT off both, PGO + `cdsort`, Workpieces 1–4)**:
       uncached **1,973.2M vs 1,980.0M (1.00x C)**, cached **307.4M vs 235.8M
       (1.30x C, -14.9M Ir vs Wave 15, gap down to 71.6M)**, **`perf stat`
       dropped 275.1 -> 254.0 Mcycles (1.51x C, -21.1 Mcycles / -7.7%, IPC
       1.14 -> 1.18 vs C 1.39)**, iTLB misses 83.1k -> **74.8k (-10.0%)**;
       arrays (`26.9M` vs `40.0M`), allocation (`6.0M` vs `14.7M`), operators
       (`0.3M` vs `5.5M`), and objects (`4.4M` vs `5.1M`) are now all **below
       C** (`strings` 20.6M -> **15.6M**, `values/GC` 9.1M -> **7.1M**,
       `builtins (other)` 18.4M -> **16.3M**).
   - `6865a7aed`..`682c2f72e` (Wave 16 general-purpose VM/optimizer/stdlib
     wave, plain release, 2026-12-18; app-specific WP/MW PGO training and
     `-hot-cold-split=true` reverted in `d9bb83fb4` per owner rule that WP/MW
     are measurement benchmarks only, not PGO tuning targets):
     - Fixed `pass6_cfg_sccp` `IS_CV` byte-offset indexing (`cv_index` via
       `ex_var_to_num`, unlocking cross-block CFG/SCCP across all user
       functions), fused `FE_FETCH_R -> CV($k)`, inlined `ty::REFERENCE`
       release in `release_cvs_range`, raised `Heap::gc_at_request_end` slack
       to 64 MiB (`16384` pages / `32` chunks), added `ISSET_ISEMPTY_DIM2`
       chained dim/isset superinstruction, made `FetchDimWFast` a zero-call
       leaf via `ZArray::table_mut_if_unique`, propagated `IMMUTABLE_LEAF`
       across `to_list`/`concat_lists`/`pad_packed`/`fill_repeated`/`explode`,
       fast-pathed `flf_budget_ok` for unlimited memory, optimized
       `in_array_identical` (`<= 8` / `<= 16` byte leaf loops), single-row
       `MaybeUninit` `levenshtein`, stack `soundex_bytes`, packed
       `single_int_one` `unpack`, immutable persistent `mb_list_encodings`/
       `mb_encoding_aliases` caches, and 40+ direct `zend_icall_*` handlers
       (`array_slice`, `array_pad`, `array_reverse`, `array_replace`,
       `array_flip_plain`, `array_column_plain`, `array_is_list`,
       `array_first`/`last`/`key_first`/`key_last`, `array_diff_key`/
       `intersect_key`/`diff_assoc`/`intersect_assoc`, `strcasecmp`,
       `strncmp`/`strncasecmp`, `stripos`/`strrpos`/`strripos`, `strspn`/
       `strcspn`, `substr_compare`, `lcfirst`/`ucfirst`, `urldecode`/
       `rawurldecode`, `explode`, `implode`/`join`, `hrtime`, `get_cfg_var`,
       `mb_ord`, `ip2long`, `date_get_last_errors`, `get_mangled_object_vars`).
     - **`apps/wordpress/home` (JIT off both, plain release — no PGO)**:
       cached **304.6M vs 235.8M (1.29x C, -6.4M Ir vs prior plain release
       `311.0M`, gap down to 68.8M)**; `Heap::gc_count_and_unlink` (`2.72M`)
       and `IssetIsemptyDim<2,8>` (`1.55M`) eliminated, `Assign<8,2>` down by
       `-46,040` calls, `zend_leave_resume_cvs` `4.26M -> 3.77M`.
     - **Full `perf/bench/timing.py` (plain release, no PGO)**: **`0.988x C`
       wall / `0.988x C` cpu** (`15.578s` vs `15.774s` C, faster than C
       overall; worst single op down `1.37x -> 1.29x`; `>= 1.12x` ops down
       `49 -> 42`; 13 ops graduated below `1.10x` including `array_replace`,
       `array_diff_key`, `array_diff_assoc`, `array_intersect_assoc`,
       `levenshtein`, `mb_encoding_aliases`, `ip2long`, `soundex`; `mb_ord`
       `0.76x`, `strspn` `0.82x`, `mb_list_encodings` `0.88x`,
       `get_mangled_object_vars` `0.89x`, `strncmp` `0.90x`, `array_column`
       `0.92x`, `strcasecmp` `0.92x`, `unpack` `1.05x`).
6. **Implemented on the property and builtin paths, as fast paths of our
   own design** (they are not C's structures, so none counts toward a
   step: rule 3):
   - constant lookups are C's two probes (`zend_get_constant_ex`): the
     constant table keyed by the name with its namespace lowercased, at
     `Vm::declare_constant` (`constant_table_key`) and at every
     registration site (`Ext::constant`/`constant_deprecated`,
     `builtins::constant`, `const_attributes`); `find_global_constant`
     probes the name as given, then the canonical one;
   - `isset`/`empty` on an absent dynamic property of a plain class is
     answered inline (`prop_cache_isset_dyn`, C's `zend_std_has_property`
     miss tail);
   - a write to an existing dynamic property is one table lookup and an
     in-place replace (`write_property_ex`: `get_str_mut`,
     `Slot::replace`), as C's dynamic branch of `zend_std_write_property`;
   - a class without declared properties skips the property-info lookup
     (`zend_get_property_offset`'s `num_elements == 0`), and an instance
     with a dynamic table skips the declared-slot ladder;
   - the scope is computed only when the class has declared properties or
     a parent (C computes it only for a found private, protected or
     changed property); the class and the name are borrowed;
   - a write to the object an op holds skips the place machinery
     (`zend_assign_obj_to` calls `write_property_walk`);
   - the lazy-object init is gated on the object's LAZY flag
     (`zend_lazy_object_must_init`); `object::data` is read once per
     property access; `native_read_property` is called only for a class
     with hooks;
   - a magic class's declared-property writes fill the offset cache
     (`prop_cache_fill_at`), as `zend_std_get_property_ptr_ptr` returns
     the declared slot without consulting `__set`;
   - a frameless call is answered on its operands where they stand
     (`zend_frameless_icall_handler`: `flf_quick::<N>` for one to three
     arguments, the entry from `FLF_ENTRIES`, filled once from the names
     of `zend_flf_functions`, `quick_eval_n` on the operands, the result
     written raw as C's handlers write it; `flf_copy_path` copies the
     operands and calls the builtin for everything the quick path
     declines);
   - the destructor poll checks again after a stream close's release
     handlers (`poll_destructors`).
7. **The JIT.** There is none. One on C's ops would be a port of
   `ext/opcache/jit`.

### Smaller

1. **One interpreter** (2b, item 18): the old executor, the tape, the
   trace JIT, the legacy `Compiler`, and `enum Op` are deleted.
   `Frame`/`FrameStack` are still to go (remaining fallback/observed/method
   builtin frames).
2. **Code size:** `php`'s text is 33.9 MB (release build of 6e33e0afa).
3. **Objects in C's flat layout** (step 5): no `Rc<Class>`, `RefCell` or
   `Box<dyn Any>` in each object.
4. **Memory per page against C:** not measured yet; the measure of
   "smaller" that drives cache misses.
5. **`HashTable` against `zend_array`:** ours 48 bytes (`ArrBox`: the
   refcount and `GC_INFO`, then the 40-byte `HashTable`), C's 56. Ours
   has C's fields in another order (`arData` at 8 where C has `u.flags`,
   the flags at 36 with `nIteratorsCount` in their bits 2-7, flag bits of
   its own) and no `pDestructor`. So every array made at run time costs 8
   bytes less than C's: `[$a, $b]`, `range(1, 2)` and `array_map()`'s
   result are 208 bytes to C's 216 (`memory_get_usage()` deltas against
   php8.5 `-n`), and a dynamic-properties table (step 5) is 8 bytes
   smaller. Exact C makes it bigger; decide whether it is in scope.
   **Estimate:** about 8 h at 1 CPU. 3 h of edits in php-runtime's
   `array.rs`: the refcount and `GC_INFO` move into the table, so every
   `HashTable`, the embedded ones too, is the 56-byte `zend_array`; C's
   field order and flag bits, with `u.v.flags` and `nIteratorsCount` as
   bytes; `pDestructor`, set where `zend_hash_init` sets it and called for
   each element destroyed, as `zend_hash_destroy` and
   `_zend_hash_del_el_ex` call it; `const` offset asserts. The ~330 sites
   outside `array.rs` that make or embed a table keep compiling, as its
   fields are private. 5 h of builds and the gate: a php-runtime change
   rebuilds the workspace (about 45 min at 1 CPU), every memory figure
   that includes an array moves by 8 bytes (the whole PHPT suite and the
   php-cli suite's memory asserts), and acceptance, as the table is the
   hottest structure and each element destroyed would pay C's indirect
   call.

### More like C

1. **`zend_op_array` in C's layout** (2b, item 25): C's is 256 bytes.
   (Opcache caching C's op arrays, 2b, item 16, is delivered.) Closures
   wait on it (step 5, "Closures"). **Estimate:** about 40 h at 1 CPU,
   give or take 10. `OpArray` and `UserFunction` become one 256-byte
   `zend_op_array` at C's offsets (`const` asserts). The `Vec`s (`vars`,
   `try_catch`, `live_range`, the run-time cache, the block of ops and
   literals) become C's pointer and count pairs; `return_mask`,
   `has_type_hints`, `strict_types` and `returns_ref` become `fn_flags`
   bits and `arg_info[-1]`; `scope_ptr` and `scope_lc` become `scope`;
   `decls` (170 uses) becomes `dynamic_func_defs`; `cache_epoch`,
   `statics_of`, `closure_data` and `closure_obj` go; the opcache image
   (`bytecode_cache/graph.rs`) persists the pointers as `zend_persist.c`
   does. That is about 400 field uses in php-vm and php-ext-opcache (186
   mentions of `OpArray` in `zend_execute.rs` alone): about 28 h of
   edits, and 12 h of builds and gates (some 40 php-vm rebuilds of 5 min
   each at 1 CPU; then the whole PHPT suite, the php-cli suite, and a
   release build with acceptance, as the executor reads these fields on
   every call). `scope`, `prototype`, `arg_info` and `prop_info` point at
   our class, function, parameter and property records until those are
   ported (step 5 for `zend_class_entry`; `zend_arg_info` with
   `zend_type`, about 10 h more, has no step).
2. **Builtins as C's handlers on the call frame** (2b, items 19-21).
3. **Objects and class entries by pointer** (step 5).
4. **The remaining old frames deleted** (2b, item 18 — legacy `Compiler`
   and `Op` are deleted), then steps 5, 6 and 7 (step 4 is landed).

## The standard: exact, or not at all

**The only acceptable result for a structure in scope is C's layout,
exactly.** Not close to it. Not most of it. Not a faster or shorter
version of what is there now. A change either makes the structure
identical to C's, or it is not done and does not merge.

There is no partial credit:

- **"Close" is not acceptable.** A frame with 30 of C's 34 header
  fields, a stack that is "nearly" a bump allocator, a symbol table that
  is "mostly" indirect: each of these is a failure, not progress.
- **"Kinda" is not acceptable.** A structure that behaves like C's in
  the common case and differently elsewhere is not C's structure.
- **"Shorter than what is there now" is not acceptable.** Removing
  instructions from a path that still runs over our layout is not this
  project's work, however many instructions it saves. A hot path made
  faster on a non-C layout does not count as a step done, does not count
  as progress on a step, and is not merged under this spec.
- **"Within 10%" or "within 1.10x of C's instructions" is NOT
  ACCEPTABLE.** There is no tolerance. A step is done when its structure
  is C's, bit for bit; its instruction counts, measured and reported for
  every step (see Measuring), are then **C's exact counts** (a call plus
  its return: exactly C's), because identical data and identical
  code execute identical instructions. A count above C's is a defect in
  the port, to be fixed in the port; a non-C layout is not done however
  fast it is.
- **"C's logic on our layout" is not acceptable.** Porting the order of
  C's tests onto a Rust structure C does not have is not porting C.

## The rule

For each structure in scope, all five, every time:

1. **Fields and layout are C's, exactly.** The Rust type has every field
   of the C struct, in C's order, with C's sizes, and nothing C does not
   have. `#[repr(C)]` and `const` assertions pin the total size and the
   offset of every field to C's values on x86-64, as measured from
   php-src's own headers by `scripts/c_layout.c`.
   A field C has and we lack, or a field we have and C lacks, fails the
   step.
2. **Ownership is C's, exactly.** Where C holds a raw pointer whose
   lifetime another structure guarantees (a frame's `func`, an object's
   `ce`, a `This` the caller holds), so do we: `NonNull`/`*const` with
   the invariant in a `// SAFETY:` comment. No `Rc` clone, `Weak`, or
   `RefCell` borrow where C has a plain pointer or a plain field. Where C
   counts a reference, we count it; where C does not, we do not.
3. **The code over the structure is ported, not reinvented.** Every
   function that builds, reads, writes or releases the structure follows
   the C function it replaces (named in a `ref:` line), with C's order of
   tests and its fast and slow paths, `php_runtime::hint` where C has
   `EXPECTED()`/`UNEXPECTED()` and `#[cold]` where C has `ZEND_COLD`. The
   old Rust structure and every path over it are deleted in the same
   step; nothing keeps a second copy of the data or syncs one to the
   other. A fast path of our own design (a cache of our shape, a shortcut
   C does not take) does not count toward a step.
4. **Measured against C, exactly.** Every per-operation count the step
   covers equals C's exact count (`scripts/percall.sh`; a
   count below C's counts as exact). `scripts/acceptance.sh` reports
   each workload against C's count; any workload above 1.00x is a
   defect, whatever the script's own 1.10x mark says.
5. **The file headers carry the C notices** of the files each port draws
   on (CLAUDE.md, "Licensing and attribution").

A commit that meets rules 1-3 for part of a structure (some fields, some
paths) is not merged on its own: the structure is ported whole, in one
integration, or not at all. Work in progress lives on disk until the
whole structure is C's.

**How a step lands.** The work stays uncommitted in the master working
tree (no branch, no stash) until the structure is C's whole and every
count it covers is C's; then it lands as one commit, which the agent
never pushes. Before that commit the full gate runs: `cargo fmt`, `cargo
clippy` and the affected crates' tests; the full PHPT suite with no new
failure against `phpt-baseline.txt`; `scripts/acceptance.sh` with no new
failure; and the warm WordPress A/B (`php -S`, home page, pinned core,
C's JIT on, `perf stat` over 20 requests: wall, instructions, cycles, L1
icache misses, frontend-bound) against the previous master's binary and
C 8.5 in the same run, no slower than the previous master. A landed step
is reported as one row: structure, `const`-assert result, per-operation
counts against C, WordPress numbers against C, PHPT and acceptance
results, commit hash.

## Scope: which structures, and only those

A structure is in scope when ours is measured slower than C's for the
work over it. A structure in scope is ported exactly, by the standard
above. A structure out of scope is left as it is and is not touched under
this spec. There is no third case: nothing is "partly in scope", and a
structure in scope is never "improved" short of exact.

## Where each structure stands

"Aligned" is yes only when rules 1-3 hold in full. Everything else is no,
however much faster its paths have become.

| C structure | Ours | Aligned | What differs |
|---|---|---|---|
| `zval` (16 bytes: `value` 0, `u1.type_info` 8, `u2` 12) | `Value`: the value word at 0, the type byte at 8, `type_flags` 9, `extra` 10, `u2` 12 (`const` asserts in `php-runtime`) | yes | step 1's open defect (see step 1) |
| `Bucket` (`val` 0, `h` 16, `key` 24) | `Bucket`, at C's offsets | yes | |
| `zend_refcounted_h` (refcount, type info) | `count: Cell<u32>`, `gc: Cell<u32>` on `ArrBox`, `RefBox`, the string header | yes | |
| `zend_string` (refcount, flags, hash, len, bytes) | `ZStr`: a tagged word over a 24-byte `zend_string` header, the bytes and a NUL; strings of up to 7 bytes inline in the word | out of scope | inline short strings are ours (C interns them); measured not slower; their missing reference count is step 1's open defect |
| `zend_array` (56 bytes: `gc` 0, `u` 8, `nTableMask` 12, `arData` 16, `nNumUsed` 24, `nNumOfElements` 28, `nTableSize` 32, `nInternalPointer` 36, `nNextFreeElement` 40, `pDestructor` 48) | `ArrBox`, 48 bytes: the refcount 0, `GC_INFO` 4, then the 40-byte `HashTable` (`arData` 8, `nTableMask` 16, `nTableSize` 20, `nNumUsed` 24, `nNumOfElements` 28, `nInternalPointer` 32, the flags with `nIteratorsCount` 36, `nNextFreeElement` 40) | no | not C's fields at C's offsets, and no `pDestructor`; every array made at run time costs 208 bytes to C's 216 (`[$a, $b]`, `range(1, 2)`, `array_map()`'s result); no step names it yet ("Smaller", item 5) |
| `zend_execute_data` (80 bytes) followed by the CVs and temporaries | `ExecuteData`: C's header at C's offsets, the CVs and temporaries after it at `ZEND_CALL_VAR_NUM`, one block per frame on the VM stack | the header and the block: yes | the header is the running state (including direct standalone builtin calls since `3e4bb3147`); the old `Frame`/`FrameStack` still exist beside it for fallback/observed/method builtins (2b, items 17-20) |
| the VM stack (`zend_vm_stack`) | `VmStack`: C's pages, push, free, page cache; a fiber's own stack | yes | |
| `zend_op` (32 bytes) and `zend_vm_execute.h`'s handlers | `ZendOp`, C's 32 bytes at C's offsets; handlers ported from `zend_vm_def.h`, specialised by operand type | the op: yes; the handlers: no | handlers still reach our protocols (builtins through `Args`, prepared calls, callbacks into PHP) and fast paths of our own (TODO, Faster, item 6); the legacy `Op` is deleted (`9b9bd7442`) |
| `zend_op_array` (256 bytes) | `zend_execute::OpArray`: the block of ops and literals, `last_var`, `T`, the names, `arg_info`, a run-time cache array, and `return_mask`, `scope_ptr`, `cache_epoch`, `closure_data`, `closure_obj` | no | not C's fields or offsets, and fields C does not have; no step names it yet (to decide: step 2b or step 7) |
| `EG(symbol_table)` with `IS_INDIRECT` entries | `Vm::globals` (`HashTable`) and `EX(symbol_table)` (`*mut HashTable`), attached/detached via `IS_INDIRECT` entries pointing directly at CV slots; `ZEND_BIND_GLOBAL` uses 1-slot `CACHED_PTR` over interned `OpArray::vars`; `VarStore` deleted (`80448976c`, `50554e10e`, `ab25c395d`). | yes | `HashTable` itself is 40 bytes vs C's 56-byte `zend_array` (tracked in the `zend_array` row above) |
| `zend_object` (gc, handle, `ce`, handlers, `properties`, `properties_table[]`) | the 16-byte `Obj` header (counts, metadata pointer) and the 48-byte `ObjectData`: handle, flags, `class: Rc<Class>`, the `Slots` descriptor, `dynamic: RefCell<..>`; the slots inline after it; internal state in a side table (`oflags::EXTRA`) | no | the class a counted `Rc`; no `handlers` pointer; `RefCell`s; freed handles not reused as C reuses them (step 5). An object with one declared property takes 80 bytes where C's takes 56: the `Slots` descriptor (borrow flag, length, first pointer) is +16, as C counts `properties_table` by `ce->default_properties_count`, and the `RefCell` around `dynamic` is +8 over C's `HashTable *properties` (measured 26 Dec 2026 on a user stream wrapper's object) |
| `zend_closure` (336 bytes in the 384 bin: `std` 0, `func` 56, `this_ptr` 312, `called_scope` 320, `orig_internal_handler` 328), made with the closure | `NativeBlock<ClosureData>` (the 64-byte object header and `ClosureData`, 192 bin) made with the closure, and `ClosureOpArray` (384 bin) made at its first call | no | two blocks where C has one, the second at the first call; waits on `zend_op_array` ("More like C", item 1; step 5, "Closures") |
| `zend_class_entry` | `Class`, held by `Rc`, with `RefCell`/`ResetCell` state | no | counted handles instead of pointers (step 5) |
| `zend_reference` | `RefBox`: count, GC info, value, typed sources, a borrow-state word | no | the borrow-state word (step 6) |
| `zend_resource` (32 bytes: `gc` 0, `handle` 8, `type` 16, `ptr` 24) | `ResBox`, 32 bytes: the count 0, a word 4 holding the type's index, the closed bit, the payload's tag and its borrow state, `handle` 8, the payload 16 (a `Box`, `Rc` or `Weak` of `dyn Any`) | no | C's size, not C's fields: the type shares a word with state C does not have (the borrow state, the tag), and the payload is a fat pointer where C has `void *ptr` |
| `php_stream_context` (32 bytes: `notifier` 0, `options` 8, a zval, `res` 24), with its `zend_resource` and its options `zend_array`; `php_stream_notifier` (48 bytes) | `php_streams::context::StreamContext`, the context resource's `Rc` payload, one block: `notifier` (`Option<Box<Notifier>>`), `options` (the one `ZArray`, no second copy), `res` (the resource's number); 24 bytes and the `Rc`'s two counts, so 40. `Notifier` is C's 48 bytes (`func`, `dtor`, `ptr`, `mask`, `progress`, `progress_max`) | no | the block is 40 to C's 32: the `Rc`'s counts (+16, where C's context has no count, its resource freeing it) against `options` as an 8-byte array handle where C has a 16-byte zval (-8); `res` is a number, not a pointer. The `zend_array` row's 48 against 56 offsets the 8, so a context costs C's 120 (below). The notifier's `ptr` is the callback as a boxed value (16), where C allocates a `zend_fcall_info_cache` (40), so `stream_context_get_params()` returns the callable as given, not `zend_get_callable_zval_from_fcc()`'s canonical form |

`stream_context_create()`, 20 contexts in a row (`memory_get_usage()`
deltas, php8.5 `-n`; resource numbers 4 to 23; the steps at 8 and 16 are
`EG(regular_list)` growing, and the first context's 32 is a measuring
artefact both show). "Before" is the context as two blocks of ours beside
C's (a `CtxCell` with a second, VM-side copy of the options, a
`RefCell<StreamContext>` behind an `Rc`, and a table from one to the
other); "after" is the one block above.

| resource | 4 | 5-7 | 8 | 9-15 | 16 | 17-23 |
|---|---|---|---|---|---|---|
| C | 152 | 120 | 280 | 120 | 440 | 120 |
| ours, before | 320 | 288 | 448 | 288 | 608 | 288 |
| ours, after | 152 | 120 | 280 | 120 | 440 | 120 |

| one operation | C | ours, before | ours, after |
|---|---|---|---|
| `stream_context_create([], ['notification' => 'cb'])` | 208 | 288 | 184 |
| `stream_context_set_params($c, ['notification' => 'cb'])` | 88 | 0 | 64 |
| `stream_context_create(['http' => ['method' => 'POST']])` | 1040 | 1696 | 968 |
| `stream_context_set_option()` on options shared with a copy | 816 | 1296 | 736 |
| `fopen('php://memory', 'r', false, $ctx)`, the request's first | 296 | 392 | 392 |
| `fopen('php://memory', 'r')` | 296 | 328 | 328 |

Ours is below C where C allocates a string for every option name it
stores (`zend_hash_str_update()`) and ours keeps names of up to 7 bytes in
the key itself. A plain `fopen()`'s 32 above C is the stream's own (C's
`php_stream` takes the 224 bin; ours, two blocks, 256). The first
explicit-context `fopen()` of a request adds 64 more: the stack of
operation contexts (`php-ext-streams` `bridge.rs`) is a `Vec` its first
push allocates, where C keeps its operations in a pool of 8 inside the
stream error state (`operation_pool`).
| the run-time cache (one `void*` array per op array, slot offsets in the ops) | one array of words per `OpArray`, cleared once a request (`Code`'s legacy per-kind vectors and `rtcache.rs` deleted in `9b9bd7442`) | no | entries of our own shape (values, markers) where C caches pointers (step 7) |

## Active vs Parked Open Items (Steering: Track 1, 18 Dec 2026)

To avoid chasing low-ROI structural changes while user-experienced performance is still above C on cached WordPress/MediaWiki pages, the remaining open items in this spec are split into two buckets (scheduled in `TODO.md` §A):

- **Active / High-ROI (Track 1 — exceed C on WordPress/MediaWiki & `timing.py`, no JIT):**
  1. **True recursive `IS_ARRAY_IMMUTABLE`** (constant/literal arrays with `IS_TYPE_REFCOUNTED = 0`, including nested constant arrays): attacks `+16.6M Ir` arrays + GC gap.
  2. **Step 2b-B/C on remaining WP-hot builtins**: migrate WP-hot `builtins (other)` (`+18.4M Ir`) directly onto `ExecuteData` and delete remaining legacy `Frame`/`FrameStack` overhead.
  3. **Cross-block opcache optimizer (CFG/SSA/SCCP) + superinstructions**: fuse WordPress's dominant 2–3 opcode sequences + cross-block const/type propagation & DCE (`+48.9M Ir` VM gap).
  4. **PGO + BOLT / hot-code layout** (`Smaller #2`): slash `2.52×` L1i misses & `4.85×` iTLB misses (~35–55 Mcycles on WP cached).
- **Parked / Low-ROI (revisit only after Track 1 exceeds C):**
  - **The JIT (`ext/opcache/jit` port)**: explicitly parked per owner decision (18 Dec); Track 1 beats C in the interpreter + optimizer + PGO.
  - **Step 5** (`zend_object`, `zend_class_entry` raw pointers): objects are 1.0% of the WP cached gap (`6.0M` Ir); an empty object is 64 bytes against C's 40.
  - **Step 6** (`zend_reference` borrow-state word) & **Step 7** (pointer-only run-time cache entries) & **2b-E** (`OpArray` exact C fields): structural purity, not top WP bottlenecks.
  - **`zend_array` (48 B with its refcount vs C's 56 B)** and **Step 1 inline short-string refcount (`<= 7B`)**: our representation is smaller/faster than C's.
  - **Remaining 10/212 rare opcodes**.

## The steps: worst first

Each step is one structure, ported whole and exactly. `zval` comes
first: every other structure in scope holds `zval`s, so none of them can
be exactly C's before it is. After it, the order is the excess over C in
a warm WordPress request (instructions, callgrind, ours less C's
equivalent), as measured when this spec was first written. The fresh
profile of 2026-12-13 (Faster item 5) re-measures it on the one
interpreter: the VM's call machinery is the largest share of the gap
(71.3% of WordPress's cached-request gap), and within it the largest
single structure is step 4's frame/global-table moving (the two
costliest symbols of ours are `sync_cvs_to_symtab` and `BindGlobal`,
54M of the 376M gap); step 5 (objects and properties) is 0.9% of the
gap and is not indicated next. The order below stands; the profile
confirms step 4 as the next step and deprioritises step 5.

| # | Area | Structure that becomes C's | Status |
|---|---|---|---|
| 1 | the value, and its release | `zval` with its `u2` word; `i_zval_ptr_dtor` inline; with it `Bucket` | landed (82e419c53); not done: one open defect |
| 2a | calls, returns and dispatch | the completed work listed in section 2a (items 1-34) | complete and committed; not through the gate (2b, F) |
| 2b | calls, returns and dispatch | the items of section 2b (one executor, internal functions, exact counts, ...) | in part: A, B (but item 18), D and G delivered; C, E, F and H open |
| 4 | `global` binds | `EG(symbol_table)` with `IS_INDIRECT` | landed (`80448976c`, `50554e10e`, `ab25c395d`) |
| 5 | properties and objects | `zend_object`, `zend_class_entry` by pointer | not started |
| 6 | references | `zend_reference` without the borrow-state word | not started |
| 7 | the run-time cache | one `void*` array per op array | not started |

### 1. The value (`zval` and its release), and `Bucket`

- **C:** `Zend/zend_types.h` (`struct _zval_struct`, `u1`, `u2`),
  `Zend/zend_variables.h` (`i_zval_ptr_dtor`), `Zend/zend_gc.h`
  (`gc_check_possible_root`).
- **Layout, exactly:** 16 bytes: the value, `u1` (type, type flags,
  extra), `u2` (used where C uses it). The release is `i_zval_ptr_dtor`
  inline at every site C inlines it; no Rust drop glue on any path C
  releases explicitly.
- **Done when:** `const` asserts pin `zval`'s and `Bucket`'s layouts to
  C's (`value` at 0, `u1` at 8, `u2` at 12; `Bucket`: `val` at 0, `h` at
  16, `key` at 24); no `drop_glue::<Value>` call on a path where C calls
  `i_zval_ptr_dtor`; the full gate passes.
- **Status: landed (82e419c53), not done.** `Value` is C's 16 bytes: the
  value word at 0, the type byte at 8 (an enum of the codes `IS_UNDEF` to
  `IS_REFERENCE`, whose other byte values make `Option<Value>` 16
  bytes), `type_flags` at 9, `extra` at 10, `u2` at 12; `Bucket` is `val`
  at 0, `h` at 16, `key` at 24 (`const` asserts in `php-runtime`). The
  release is `i_zval_ptr_dtor`'s shape: the `Z_REFCOUNTED_P` test inline
  at every site, the decrement and the last holder's release out of line;
  a copy is `ZVAL_COPY` (the value word and `type_info`, `u2` not copied).
  One defect keeps it open: a string of up to 7 bytes lives inside its
  handle (`ZStr`'s `TAG_INLINE`) with no reference count, where C's
  `zend_string` is always a counted block (only interned strings are
  not): `debug_zval_dump()` of such a string after `$a = [$s]` prints
  `refcount(2)` where C prints 3. The gate has not run on it since
  (`scripts/acceptance.sh` failed on the commit itself).

### 2. Frame, stack and dispatch: split into 2a and 2b

Step 2 (`zend_execute_data`, `zend_vm_stack`) and the dispatch work on top
of it (`zend_op` and its handlers, formerly step 3) are one deliverable
split in two: **2a** is the work completed and committed, listed item by
item in its section; **2b** is the rest, listed item by item in its
section with what of it is delivered. Step 3 no longer exists as its own
step.

### 2a. The work completed

Each item below is done, committed and working (built, run on C's ops,
exercised by the full PHPT run of "TODO", Faster, item 1). Nothing outside
this list belongs to 2a.

- **The frame and the stack.**
  1. `ExecuteData`: C's 80-byte `zend_execute_data` header at C's
     offsets (`const` asserts in `crates/php-vm/src/vm_stack.rs`), the
     CVs and temporaries after it at `ZEND_CALL_VAR_NUM`.
  2. `VmStack`: C's `zend_vm_stack` (256 KiB pages with `top`, `end`,
     `prev`; a push that bumps `top` or takes a page of its own,
     `ZEND_CALL_ALLOCATED`; a free that lowers it; 32 freed pages cached);
     `EG(vm_stack)` the thread's current stack; a fiber's own stack.
- **The op.**
  3. `ZendOp` (`crates/php-vm/src/zend_op.rs`): C's 32-byte `zend_op` at
     C's offsets (`const` asserts), C's opcode numbers and operand types
     (`Zend/zend_vm_opcodes.h`), each `znode_op` a 32-bit word (constant:
     byte offset from the op; variable: byte offset from the frame; jump:
     byte offset).
- **The compiler (`crates/php-vm/src/zend_compile.rs`, ported from
  `zend_compile.c`).** Emits C's ops, checked op for op against opcache's
  dump before the optimizer. Compiled:
  4. Literals, compiled variables, assignment, `=&` between variables,
     elements and properties, compound assignment (to variables, elements,
     properties, static properties), `++`/`--` (variables, elements,
     properties, static properties), `??` and `??=` (memoized), `?:`,
     the full ternary, `&&`/`||`/`xor`, `!`, casts, unary `-`/`+`, every
     binary operator, constant folding (`zend_try_ct_eval_binary_op`).
  5. Strings: interpolation (`ROPE_*`, `FAST_CONCAT`), `.=` in place,
     `sprintf`/`printf` of a constant format.
  6. Arrays: literals (constant ones built at compile time), spread,
     by-reference elements, reads (`FETCH_DIM_R`/`_IS`), nested writes
     (`FETCH_DIM_W`/`_RW` with `IS_INDIRECT`), `list()`/`[...]` (read),
     `unset`, `isset`/`empty`, `in_array` of a constant haystack,
     `count`, `array_key_exists`.
  7. Control flow: `if`, `while`, `do`, `for`, `foreach` (by value and by
     reference, over arrays and objects, into a list, a property or an
     element), `switch` (with `SWITCH_LONG`/`SWITCH_STRING` tables),
     `match`, `break`/`continue`, `try`/`catch`/`finally`, `throw`,
     `return` (by value and by reference), `@`, `(void)`.
  8. Functions: declarations at the top level, parameters (typed,
     defaults including constant expressions, variadic, by reference,
     promoted), return types, `static` variables, `global`, closures and
     arrow functions (bodies compiled, `use` by `ZEND_BIND_STATIC`; `$this`
     guaranteed as `this_guaranteed_exists` decides), generators (`yield`,
     `yield from`), `func_get_args`/`func_num_args`/`func_get_arg`,
     `strict_types`.
  9. Calls: by name known at compile time (`INIT_FCALL`), by name not
     known (`INIT_FCALL_BY_NAME`, `INIT_NS_FCALL_BY_NAME`), dynamic
     (`INIT_DYNAMIC_CALL`), `call_user_func`/`call_user_func_array`
     (`INIT_USER_CALL`, `SEND_USER`, `SEND_ARRAY`), named and unpacked
     arguments, internal functions (`DO_ICALL`), the special functions
     (`strlen`, the `is_*` type checks, `boolval`/`intval`/`floatval`/
     `strval`, `gettype`, `get_class`, `get_called_class`, `defined`,
     `count`, `assert`), the frameless functions
     (`FRAMELESS_ICALL_1..3`).
  10. Classes and objects: class declarations (early-bound and at run
      time), anonymous classes, methods, `new` (named, `self`/`parent`/
      `static`, `new $class`), `clone`, method calls (literal and dynamic
      names), static calls (named class and `self`/`parent`/`static`),
      properties (read, write, `isset`, `unset`, dynamic names), static
      properties (read, `isset`, assign, compound assign, `++`/`--`),
      class constants, `X::class`/`static::class`/`$obj::class`,
      `instanceof`, `__CLASS__`/`__METHOD__`/`__FUNCTION__`.
  11. Globals: auto globals (`$_GET` ... `$_SESSION`) and
      `$GLOBALS[name]` reads (`FETCH_R`/`FETCH_IS` with
      `ZEND_FETCH_GLOBAL`).
  12. Constants: `FETCH_CONSTANT`, namespaced constants, `const`
      declarations (`DECLARE_CONST`), namespaces and `use` tables.
  13. `include`/`require`/`eval` from the main script; inline HTML;
      `echo`/`print`.
- **`pass_two` (`crates/php-vm/src/zend_opcode.rs`).**
  14. The ops and the 16-byte-aligned literals in one block; operands and
      jumps as byte offsets; `BRK`/`CONT` resolved; commutative operands
      swapped (`SPEC_RULE_COMMUTATIVE`); live ranges
      (`zend_calc_live_ranges`); a generator's `RETURN` as
      `GENERATOR_RETURN`.
- **The executor (`crates/php-vm/src/zend_execute.rs`).**
  15. php-src's TAILCALL VM kind: each handler tail-calls the next
      (`become`, `preserve_none`; `rust-toolchain.toml` pins
      `nightly-2026-11-25`); slow paths as cold handlers on the same op
      (`ZEND_VM_DISPATCH_TO_HELPER`); `SPEC(SMART_BRANCH)` and
      `SPEC(RETVAL)`; handlers generic over operand types.
  16. Handlers for 202 of C's 212 opcodes
      (`zend_vm_get_opcode_handler_func`); `HANDLE_EXCEPTION` is
      `zend_dispatch_try_catch_finally_helper`, reached directly. No
      handler: `CHECK_VAR`, `DECLARE_CLASS_DELAYED`, `CALL_TRAMPOLINE`,
      `FRAMELESS_ICALL_0`, `USER_OPCODE` and the debuggers' `EXT_STMT`,
      `EXT_FCALL_BEGIN`, `EXT_FCALL_END`, `EXT_NOP`.
  17. Calls and returns as C has them: `i_init_func_execute_data`,
      `zend_leave_helper`, `zend_vm_calc_used_stack`, extra arguments
      (`zend_copy_extra_args`), named arguments (`zend_handle_named_arg`,
      `zend_vm_stack_extend_call_frame`, `EX(extra_named_params)`,
      `zend_handle_undef_args`), the call trampoline of
      `__call`/`__callStatic`, the frame header as the running state.
  18. Exceptions: `ZEND_HANDLE_EXCEPTION`
      (`zend_dispatch_try_catch_finally_helper`), `cleanup_live_vars`,
      `cleanup_unfinished_calls`, `finally`, destructors run while
      unwinding with the exception set aside and chained.
  19. Backtraces and error locations: `zend_fetch_debug_backtrace` over
      the `prev_execute_data` chain (internal frames, frameless calls,
      `include` pseudo-frames), `zend_get_executed_lineno`.
  20. Generators on C's frames: `ZEND_GENERATOR_CREATE` (the frame copied
      to a heap block), resume, `yield from` delegation, frozen calls
      (`zend_generator_freeze_call_stack`).
  21. Fibers over C's frames: `zend_fiber_function` bottom frame, the
      C-ops state and `EG(vm_stack)` swapped at each switch, a suspended
      fiber's frames offered to the collector (`zend_fiber_object_gc`,
      `zend_unfinished_execution_gc_ex`, running generators' frames
      included), an internal fiber function's call frame
      (`gc_destructor_fiber()` in backtraces), `ReflectionFiber`'s
      executing file and line.
  22. Closures on C's ops: each closure's own copy of its op array
      (`zend_create_closure_ex`), `zend_init_dynamic_call_object` with
      `ZEND_CALL_CLOSURE`, released by `zend_leave_helper` and
      `cleanup_unfinished_calls`, also when called from Rust (builtins'
      callbacks, fibers, shutdown functions; `CLOSURES_FROM_RUST_ON_ZEND`).
  23. An internal method's call frame holding its `$this` with
      `ZEND_CALL_RELEASE_THIS`, as C's does.
  24. The main script attached to the global table
      (`zend_attach_symbol_table`/`zend_detach_symbol_table`), its
      variables moved to the table and back (interim until step 4).
  25. Internal functions and internal classes' methods called through our
      builtin protocol (`PreparedCall`, `Vm::call_pending`),
      `EG(current_execute_data)` kept right across it (interim until 2b,
      items 19-21).
  26. Destructors and collection: destructors queued by releases run
      where C's releases run them (frees, assignments, after calls, a
      frame's return, while unwinding), before the shutdown functions,
      and ahead of a collection that became due while they were queued;
      `gc_check_possible_root` at C's releases.
  27. The run-time cache: one array of words per `OpArray`, cleared the
      first time a new request enters it, used by `INIT_FCALL`,
      `INIT_STATIC_METHOD_CALL`, `NEW`, property and static-property
      fetches, `FETCH_CONSTANT`, `FETCH_CLASS_CONSTANT`.
- **Completed, but ours and not C's design (each replaced in 2b, items
  23-26).**
  28. Constant and class-constant caches holding the value's words;
      static-property caches holding a marker word.
  29. `OpArray` fields C's `zend_op_array` lacks: `return_mask`,
      `scope_ptr`, `cache_epoch`, `closure_data`, `closure_obj`.
  30. Internal calls answered by `fast_eval`, the quick evaluations and
      the direct functions; a frameless function answered on its
      operands (`flf_quick`, `quick_eval_n`) or its builtin called
      through `Args` (`flf_copy_path`), its table entry resolved once
      (`FLF_ENTRIES`); inline fast paths for element writes, compound
      assignment, `DIV`, string-and-long concatenation, `JMP_SET`,
      `QM_ASSIGN`.
- **Fixes in shared code, each matching C.**
  31. The serialize direct function's buffer no longer counted by
      `memory_get_usage()`.
  32. Extra named arguments kept in an internal call's frame until it
      returns (backtraces show them).
  33. A trait's static property never cached (each access deprecated).
  34. `ASSIGN_OBJ_OP` reads its cache slot from its `OP_DATA`.
- **Not measured on this tree:** the per-operation counts against C
  (`scripts/percall.sh`) and `scripts/acceptance.sh` (2b, F).

### 2b. What 2a does not deliver

- **Done when:** every item below is delivered: C's `zend_execute_data`
  and `zend_op` as the only executor's, every opcode C has a handler of
  ours with C's specialisations, internal functions as C's
  `zend_internal_function` handlers on their call frame, every
  per-operation count C's exact count (a user call plus its return:
  `scripts/percall.sh ucall 'function g($x) { return $x; }'
  'g(1)'`), and the full gate passes.
- **A. Ops compiled to C's ops** (a script, function or constant
  expression containing a construct the compiler refuses stops with a
  fatal error naming it and where the compiler refused). In the full PHPT
  run of "TODO", Faster, item 1, two scripts stop on a refusal:
  `ext/opcache/tests/func_info.phpt` (`zend_test_forward_reference`,
  compiler site 2851) and `ext/opcache/tests/gh17422/002.phpt` (a function
  of `warning.inc`; the latter now passes — a compile warning whose handler
  throws converts to C's ops before the exception propagates, as php-src
  does). Every item below is delivered.
  1. `$$name` (`ZEND_FETCH_*` with `ZEND_FETCH_LOCAL`, on the frame's
     symbol table), `global $$name`, and `global` of an auto global
     (`global $GLOBALS;`, `global $_SERVER;`: the global fetched by name,
     `ZEND_FETCH_GLOBAL_LOCK` then `ZEND_FETCH_GLOBAL`, as
     `zend_compile_global_var` does when `zend_try_compile_cv` fails).
  2. `compact()`, `extract()`, `get_defined_vars()` (the frame's symbol
     table, `zend_rebuild_symbol_table`).
  3. `include`/`require` and `eval()` inside a function, the frame with
     the includer's scope and `$this`, and `eval()` from the main script,
     its top level included (`$this`, `self::`, `static::`,
     `func_get_args()`, `static`).
  4. `isset($GLOBALS['x'])` / `empty(...)` (`ZEND_ISSET_ISEMPTY_VAR`),
     `$GLOBALS[name]` and the auto globals written by name.
  5. `goto`.
  6. The pipe operator `|>` as `zend_compile_pipe` compiles it: the
     operand first, as a compiled node, then the call with it.
  7. `const X = expr` is `ZEND_DECLARE_CONST`. A value that does not fold
     is compiled to ops and the op takes their result, where C keeps the
     constant AST as the op's literal and evaluates it in the handler;
     the lines are C's (the declaration on the name's line, an error of
     the evaluation on its node's). With attributes it is
     `ZEND_DECLARE_ATTRIBUTED_CONST`, its `extended_value` the offset of
     the constant's attributes among those of the file's constants, as
     in C (which keeps them all in the main op_array's attributes table;
     here the unit's table has one list a statement, which the
     declarations compiler fills), and a constant the op registers has
     them (`zend_constant_add_attributes`).
  8. By-reference list elements (`ZEND_FETCH_LIST_W`,
     `zend_propagate_list_refs`), in `foreach` too.
  9. `=&` to a static property: `ZEND_ASSIGN_STATIC_PROP_REF`; `$x =&
     Foo::$i` gives the reference the property's type.
  10. A generator declared by reference yields references (`ZEND_YIELD` of
      a function with `ZEND_ACC_RETURN_REFERENCE`); what is no variable is
      yielded by value with C's notice.
  11. A call of a user function, method or closure with `#[\Deprecated]`
      or `#[\NoDiscard]` raises its notice before the call
      (`zend_deprecated_function`, `zend_nodiscard_function`; a closure's
      notice names its scope, "Method K::{closure:...}()"); such a callee
      is called by `ZEND_DO_FCALL` or `ZEND_DO_FCALL_BY_NAME`, never
      `ZEND_DO_UCALL` (`zend_get_call_op`), and its flags are on the op
      array (`fn_flags`).
  12. Partial application (`f(?, 1)`, `f(b: ?)`, `f(1, ...)`) on C's ops.
      Every call form compiles to its sends, `ZEND_SEND_PLACEHOLDER` for
      each `?` and `ZEND_CALLABLE_CONVERT_PARTIAL` where the call would be
      (`zend_compile_args_ex`'s `is_call_partial`,
      `zend_compile_call_partial`, the PFA's name and `named_positions`
      literals, two cache slots and the `ZEND_PARTIAL_*` flags), constant
      expressions included (a static method's `INIT_STATIC_METHOD_CALL`
      carries `CONST_EXPR_FCC` OR'ed with its count). The op hands the
      pending call to `Vm::zend_partial_create` (`pfa.rs`, all of
      `zend_partial.c`): the arguments' check, the parameters' order and
      required count, `zp_assign_names`, then the closure php-src builds
      as an AST, rendered as that AST's source (types fully qualified,
      defaults from `ParamInfo::default_text` in the function's namespace,
      `#[\SensitiveParameter]` and `#[\NoDiscard]` carried over, the
      `func_num_args()` split that forwards superfluous arguments) and
      compiled as code of the declaring file under the PFA's name
      (`Vm::compile_pfa_closure`, its compile warnings emitted), kept for
      the request by its source (`EG(partial_function_application_cache)`,
      cleared at request end); then `zend_create_partial_closure` and
      `zp_bind` (pre-bound arguments type-checked and coerced under the
      creating frame's `strict_types`). The targets: functions, methods,
      closures (`$fn`, rebound with the partial closure), `__call`/
      `__callStatic` trampolines (`mixed ...$arguments`) and
      `Closure::__invoke` (no default known). opcache's call-graph DFA
      pass (passes 6 and 7, the script cache's compile) marks literal
      positional arguments `const_args`, burned into the closure after
      their type check; a call to a function that returns a literal
      (`f(g(), ?)`) is replaced by that literal before the marking
      (`pfa_inline_literal`, a port of `zend_try_inline_call`).
      `Zend/tests/partial_application`: all 138; `map_ptr_last`
      (compiling 4,096 functions in a forked child) passes since the
      declared-function table is shared by `Rc` instead of cloned.
  13. Generator closures run on C's ops, and a generator destroyed before
      it ends runs the `finally` around the yield it is suspended at,
      then the enclosing ones, and nothing else
      (`zend_generator_dtor_storage`: the frame resumed at the `finally`
      with `ZEND_GENERATOR_FORCED_CLOSE`, `ZEND_FAST_RET` going on to the
      enclosing ones with no exception and leaving the frame).
  14. `ZEND_JMP_FRAMELESS`, trait methods, `assert()` in a namespace,
      `Cls::$name()`, static properties and `$this` as containers written
      through, `instanceof` an expression.
  14a. A closure in a constant expression
      (`zend_compile_const_expr_closure`, `ZEND_AST_OP_ARRAY`); a class
      constant named by an expression (`A::{$n}`:
      `ZEND_FETCH_CLASS_CONSTANT` with a name that is no literal); a
      constant expression's rules where they differ from the op's: the
      executed location is the expression's (`EG(filename_override)`), a
      trace shows `[constant expression]()` instead of a frame, a class
      constant fetched from one is marked while it is evaluated and named
      as written (`zend_get_class_constant_ex`), and a first-class
      callable of a static method is resolved without `__callStatic` and
      checked against the evaluating class (`zend_ast_evaluate`'s
      `ZEND_AST_STATIC_CALL`; the op carries a mark of ours for it,
      `CONST_EXPR_FCC`).
  14b. `ZEND_CALLABLE_CONVERT` (a first-class callable `f(...)`: the
      call's `INIT` op, then the conversion of its frame,
      `zend_closure_from_frame`; a function called by name has one
      closure a request, `EG(callable_convert_cache)`, remembered at the
      site; `$this?->m(...)` too, as `$this` is never null); `ASSIGN_OBJ_OP`,
      the `*_INC_OBJ`/`*_DEC_OBJ` ops and `ASSIGN_OBJ_REF` with a property
      name that is not a literal; `ZEND_TYPE_ASSERT`.
  14c. Nullsafe `?->` (`ZEND_JMP_NULL`, `zend_short_circuiting_commit`);
      property hooks (each hook's body the method it is,
      `ZEND_INIT_PARENT_PROPERTY_HOOK_CALL`; a hook declared in a trait
      runs in the scope of the class using it); `declare(ticks=N)`
      (`ZEND_TICKS` after each statement and each item of an `echo`,
      `global`, `static` or `unset` list, the tick functions run by
      `php_run_ticks`); `isset($this)`; `unset(A::$p)`; `A::${expr}`;
      `@$var`; `__halt_compiler()` and `__COMPILER_HALT_OFFSET__`;
      `${var}` in strings; `$this` where it is not guaranteed
      (`ZEND_FETCH_THIS`); named arguments in a call a builtin makes; a
      static variable at file scope; a literal callee (`'f'()`: the
      function by name, as C compiles it; `'C::m'()` is resolved by
      `ZEND_INIT_DYNAMIC_CALL` where C emits
      `ZEND_INIT_STATIC_METHOD_CALL`); `&A::$p` as a reference's source;
      return types that are intersections, DNF types or `static`; `goto`
      and `return` by reference with a `finally`; a value that is no
      variable to a parameter taken by reference; a method call on a
      literal; `f($a[])`; `self::class`, `parent::class` and
      `static::class` where the scope is not known at compile time.
- **B. C's ops as the only executor:**
  15. Delivered: there is no old executor. `Vm::execute` is the fatal
      error for what did not compile to C's ops: a script, method,
      included file, `eval()`'d code or constant expression, named with
      the compiler's refusal. Every compilation path (files, `eval()`,
      reuse, PFA closures, and `opcache.opt_debug_level` dumps) compiles
      directly to C's ops (`compile_source_standalone` + `decl_builder` +
      `DeclMeta`; legacy `Compiler` and `enum Op` deleted in `9b9bd7442`).
  16. Delivered: opcache keeps C's op arrays, in every form it hands a
      script back (TODO, Faster, item 2).
  17. Observers are called from code on C's ops as C calls them
      (`Zend/zend_observer.c`): with observers registered, an op array's
      call and return ops get their `SPEC(OBSERVER)` handlers
      (`ZEND_DO_UCALL`, `ZEND_DO_FCALL`, `ZEND_DO_FCALL_BY_NAME`,
      `ZEND_RETURN`, `ZEND_RETURN_BY_REF`, `ZEND_GENERATOR_RETURN`), so
      code without observers pays nothing; `zend_observer_fcall_begin` is
      also `zend_execute`'s and `zend_call_function`'s, a generator's
      resume and yield are `zend_observer_generator_resume` and
      `zend_observer_fcall_end`, an exception leaving a frame ends it
      without a value, and what a bailout leaves open is ended at request
      shutdown (`zend_observer_fcall_end_all`). The chain of open observed
      calls is a list (`EG(current_observed_frame)` and each frame's
      `prev_observed_frame` in C), one per fiber context. Not done:
      internal functions are observed through their old frames.
  18. Delivered in part: `Vm::run`, the tape, the trace JIT, the
      frame-local fast paths, the old ops' run-time cache, the legacy
      `Compiler` emitter (`expr.rs`, `stmt.rs`, `specialise.rs`), the
      legacy optimizer passes (`pass1`/`pass3`/`block_pass`/`sccp`/`dce`/`compact`,
      `dump/lower.rs`), `bytecode_cache/ops.rs`, `rtcache.rs`, `enum Op`,
      and `Code`'s old per-kind cache vectors (`fcall_cache`, `class_cache`,
      `prop_cache`, `method_cache`, `global_binds`) are all deleted
      (`aaa5bc290`, `312821104`, `9b9bd7442`).
      Still to go: `Frame`, `FrameStack`, the frame pool
      (`Frame::new_pooled`) and `FrameSlots` (builtins' frames, items
      19-20).
- **C. Internal functions (in progress — dispatch & frame path aligned in `48fea16ed`–`d6545ebd1`):**
  19. Delivered in part: `Builtin::zend_handler: Cell<ZendIcallFn>` dispatches
      `ZEND_DO_ICALL` directly on `ZEND_CALL_ARG` (`48fea16ed`), with hot
      builtins (`preg_match`, `preg_match_all`, `array_keys`, `array_values`,
      `array_merge`, `defined`, `function_exists`, `class_exists`,
      `method_exists`, `property_exists`, `array_pop`/`shift`/`push`/`unshift`,
      `next`/`prev`/`reset`/`end`, `direct::*`, `fast_eval`) running directly on
      `ExecuteData` slots, and generic builtins borrowing `ExecuteData` slots
      through zero-drop `ManuallyDrop<Args>` (`f6a8ef12e`). Still to go:
      migrating the remaining extension handlers off `Args` ZPP to direct
      `ZEND_CALL_ARG`.
  20. Delivered in part: direct standalone builtin calls (`zend_icall_direct_ex`),
      callback builtin calls (`call_prepared_builtin`), and `INIT_USER_CALL`/
      `INIT_DYNAMIC_CALL` standalone builtins (`d6545ebd1`) all run natively on
      `ExecuteData` (`ZEND_INTERNAL_FUNCTION`) without pushing a legacy `Frame`.
      Still to go: coerced/observed/method fallback builtin calls still push an
      old `Frame` (`FrameStack::push_builtin`).
  21. Delivered in part: `INIT_USER_CALL`/`INIT_DYNAMIC_CALL` closures, plain
      functions, standalone builtins, and public user methods bypass
      `PreparedCall` and `Vm::call_pending` (`try_push_fast_callable`,
      `d6545ebd1`). Still to go: internal-class methods and non-public/trampoline
      calls still use `PreparedCall` and `Vm::call_pending`.
- **D. Callbacks into PHP from Rust:**
  22. Delivered: closures called from builtins, fibers and shutdown
      functions run on C's ops (`CLOSURES_FROM_RUST_ON_ZEND`).
- **E. Our own mechanisms replaced by C's design:**
  23. The constant and class-constant caches hold the value's words; C
      holds a pointer to the constant (our constant table can move
      values: it changes too).
  24. The static-property cache holds a marker word, not C's pointers.
  25. `OpArray` has fields C's `zend_op_array` lacks (`return_mask`,
      `scope_ptr`, `cache_epoch`, `closure_data`, `closure_obj`); a
      closure finds its object through `closure_obj` where C uses
      `ZEND_CLOSURE_OBJECT`'s offset.
  26. Delivered in part: frameless functions now dispatch through C's static
      `const FLF_HANDLERS: [FlfHandler; 37]` direct pointer table
      (`ZEND_FLF_HANDLER`, `48fea16ed`, replacing `FlfEntry`/`OnceLock`/
      `quick_eval_N`), and `ZEND_DO_ICALL` dispatches through
      `Builtin::zend_handler`. Still to go: replacing the remaining `fast_eval`/
      `direct::*` wrappers with full C `zend_internal_function` handlers.
- **F. Counts and the gate:**
  27. Every workload at or below C's count: not measured on the one
      interpreter.
  28. The full PHPT suite on C's ops with no new failure against
      `phpt-baseline.txt`: not met; the 4 `ext/opcache` failures of
      "TODO", Faster, item 1 are not in it.
  29. `scripts/acceptance.sh` with no new failure: not run on the one
      interpreter.
  30. The warm WordPress A/B against the previous master and C 8.5, no
      slower than the previous master: not run; the 25 pages are timed
      against C (the figures at the top).
- **G. The owner's decision:**
  31. Decided: the trace JIT is deleted with the old executor (18).
- **H. Carried from step 1 (landed, reopened):**
  32. Strings of up to 7 bytes have no reference count: `debug_zval_dump`
      differs from C.
  33. `scripts/acceptance.sh` failed on step 1's commit, and has not run
      since.
- **Status:** A, B (but items 17 and 18), D and G delivered; C, E, F and
  H open.

### 4. The global symbol table (`IS_INDIRECT`)

- **C:** `Zend/zend_execute_API.c` (`zend_attach_symbol_table`,
  `zend_detach_symbol_table`, `zend_rebuild_symbol_table`),
  `Zend/zend_vm_def.h` (`ZEND_BIND_GLOBAL`, `ZEND_FETCH_R` with
  `ZEND_FETCH_GLOBAL`), `Zend/zend_hash.c` (`zend_hash_find_ind`).
- **Layout, exactly:** `EG(symbol_table)` is one `zend_array` whose
  entries for the main script's CVs are `IS_INDIRECT` zvals pointing at
  the main frame's CV slots, attached and detached as C does. There is
  one store: the moving of values between `VarStore` and the frame is
  deleted.
- **Done when:** the global table is a `HashTable` with `IS_INDIRECT`
  entries; no code moves values between the table and a frame; `global
  $x` is `ZEND_BIND_GLOBAL` through one run-time-cache slot; the full gate
  passes.
- **Status: landed (`80448976c`, `50554e10e`, `ab25c395d`).**
  `EG(symbol_table)` (`Vm::globals`) is one `HashTable` with `IS_INDIRECT`
  entries pointing directly at the attached frame's CV slots
  (`attach_symbol_table` / `detach_symbol_table`), and `EX(symbol_table)` is
  `*mut HashTable`. `VarStore`, `VarNames`, `SharedNames`, `Frame::vars_store`,
  `FrameStack::global_top`, and all CV↔symtab copying/moving are deleted
  (-2,314 net lines in `80448976c`). Every write through a symbol-table bucket
  pointer preserves `Bucket` `u2` (`b_next`) via `Slot::from_mut`.
  `ZEND_BIND_GLOBAL` uses C's 1-slot `CACHED_PTR` (`symtab_bind_cached` with
  `ZEND_VM_REPEAT_OPCODE` and C's `zend_vm_def.h:8797` fallback) over interned
  `OpArray::vars` (`lookup_cv` + `bytecode_cache` decode).
  Measured (`ab25c395d`): `percall.sh` `symtab_bind_cached_slow` = 0/call
  (`bind_global` 328 vs C 180, `bind_global_long` 327 vs C 180, `bind_global_3`
  1049 vs C 483, `fetch_global` 282 vs C 197 — remaining excess is call/return
  and `zend_leave_full` / `arith`); on `apps/wordpress/home` cached,
  `Frame::sync_cvs_to_symtab` 29.0M -> 0 and `BindGlobal'2` 25.1M -> 2.45M
  (-90.2%, `symtab_bind_cached_slow` 21k / 0.00%). Note: `HashTable` itself
  remains 40 bytes vs C's 56-byte `zend_array` (tracked separately).

### 5. Objects (`zend_object`, `zend_class_entry`)

- **C:** `Zend/zend_types.h` (`struct _zend_object`),
  `Zend/zend_objects.c`, `Zend/zend_objects_API.c` (the handle store and
  its free list), `Zend/zend_object_handlers.c`.
- **Layout, exactly:** `zend_object`'s fields at C's offsets (`gc`,
  `handle`, `ce` as a pointer the class table keeps alive, `handlers`,
  `properties` as a plain table pointer, `properties_table[]` inline),
  internal state through C's `XtOffsetOf` convention. Handles allocated
  and reused through C's `objects_store` free list, so a freed handle is
  reused as C reuses it.
- **Done when:** the object is C's to the byte (`const` asserts); no
  `Rc<Class>`, no `RefCell` in it; handles match C's in every PHPT test
  that prints them; the full gate passes.
- **Measured** (`memory_get_usage()` deltas, release build, against
  `/usr/bin/php8.5 -n`). "In a list": 10,000 objects appended to a list,
  so each also pays its share of the list (16,384 slots of 16 bytes) and
  of the handle store. "Block": the object's own allocation, the list and
  the store grown beforehand:

  | objects | C, in a list | ours, in a list | C, block | ours, block |
  |---|---|---|---|---|
  | empty class | 78.9 | 102.9 | 40 | 64 |
  | 1 declared property | | | 56 | 80 |
  | 3 declared properties | 134.9 | 150.9 | 96 | 112 |
  | 8 declared properties | | | 192 | 192 |
  | class with `__get` | | | 56 | 64 |
  | `stdClass`, 2 dynamic properties | 454.9 | 470.9 | 416 | 432 |
  | 3 declared properties, after one `var_dump` or `foreach` | | | 472 | 112 |

  C's block is `sizeof(zend_object)` (56) plus 16 bytes per declared
  property beyond the first, so 40 bytes plus 16 per property (one more
  slot for a class using guards, `ZEND_ACC_USE_GUARDS`), rounded up to
  the allocator's bin. Ours is the 16-byte `Obj` header (two 4-byte
  counts and one pointer to the type's static metadata: vtable, `TypeId`,
  size and alignment), the 48-byte `ObjectData` (handle, flags, class,
  `Slots`, `dynamic`) and 16 bytes per slot: 64 plus 16 per property.
  The 24 bytes more than C are the `Slots` descriptor (borrow state, count
  and pointer: 16; C finds the table at a fixed offset and its count in
  the class) and the `RefCell` flag on `dynamic` (8). The flag that a
  slot was `unset()` lives in the slot's `u2`, where C keeps
  `IS_PROP_UNINIT`; an object's internal or lazy-object state
  (`ObjectExtra`) lives in a side table keyed by the object's address,
  marked by the `oflags::EXTRA` bit, and only that state's own box is
  counted in `memory_get_usage()`, as C counts it inside the object. The
  handle store threads its free list through the freed slots, as C's
  does: 8 bytes a slot, 10.4 bytes an object at 100,000 objects under
  both. A dynamic-properties table costs 8 bytes less than C's.
- **`properties` (`zobj->properties`):** C builds it with an `IS_INDIRECT`
  entry per declared slot (`rebuild_object_properties_internal`) the first
  time `zend_std_get_properties` runs: `var_dump`, `foreach`,
  `get_object_vars`, a comparison where either side has one, the first
  dynamic property, clone, many SPL paths. About 85 sites in Zend/,
  ext/standard, spl, json, reflection, date and pdo decide whether to build
  it or take a path that skips it (serialize, `json_encode` and the array
  cast skip it for plain objects). Ours holds a table for dynamic
  properties only, so what that table costs (376 bytes for 3 declared
  properties) is missing from `memory_get_usage()`, and the roots a
  comparison or `serialize()` buffers through it are missing from
  `gc_status()`.
- **Closures (`zend_closure`):** C allocates one block when a closure is
  made (`zend_create_closure_ex`): the object with the op array copy
  `func` inside it, then `this_ptr`, `called_scope` and
  `orig_internal_handler`, 336 bytes in the 384 bin. It copies the bound
  variables into the copy's `static_variables` with `zend_array_dup()`,
  and allocates nothing at the first call. Ours allocates the object
  (`NativeBlock<ClosureData>`: the 64-byte header and `ClosureData`, 97 to
  128 bytes, in the 192 bin) when the closure is made, and the op array
  copy (`ClosureOpArray`, 384 bin) at its first call. `memory_get_usage()`
  deltas, against `/usr/bin/php8.5 -n`:

  | closure | C, made | C, first call | ours, made | ours, first call |
  |---|---|---|---|---|
  | plain, or `static` | 384 | 0 | 192 | 384 |
  | `use ($x)`, or an arrow function that captures | 760 | 0 | 288 | 384 |
  | `use (&$x)` | 792 | | 328 | |
  | `bindTo()` of a made closure | 400 | 0 | 360 | 400 |
  | with a `static` variable | 760 | 32 | 240 | 456 |
  | `strlen(...)` | 384 | | 392 | |

  C's extra 376 bytes with bound variables are the `zend_array_dup()`.
  The copy cannot move into our object at C's size: the header,
  `ClosureData` and an `OpArray` copy (321 to 384 bytes, against C's 256)
  come to at least 489 bytes, past the 384 bin. **Waits on** "More like
  C", item 1 (`zend_op_array` in C's 256-byte layout). Then the closure
  becomes `zend_closure`'s fields in one block made with it: the bound
  variables in the copy's `static_variables`, as C duplicates them; the
  statics behind `static_variables_ptr`; `this` and `called` as
  `this_ptr` and `called_scope`; the scope in `func.common.scope`; `fake`
  as `ZEND_ACC_FAKE_CLOSURE`; `closure_data` and `closure_obj` leave the
  op array, as C finds the closure at `ZEND_CLOSURE_OBJECT`'s offset.
  With our 64-byte object header that block is 344 bytes, in C's 384 bin;
  `func` at C's offset 56 needs this step's 56-byte `zend_object`.
  **Estimate:** about 9 h at 1 CPU once item 1 is done: 6 h of edits
  (`closure.rs`; `Closure::bind`, `call`, `fromCallable` and `__invoke`;
  reflection's and generators' closure paths; the 35 uses of
  `closure_data`), and 3 h of builds and the gate (php-vm, the php-cli
  suite, Zend/tests, ext/reflection, ext/opcache, acceptance). Not
  started.
- **Status: not started.**

### 6. References (`zend_reference`)

- **C:** `Zend/zend_types.h` (`struct _zend_reference`).
- **Layout, exactly:** `gc`, `val`, `sources`. The borrow-state word is
  deleted.
- **Done when:** the reference is C's to the byte; the full gate passes.
- **Status: not started.**

### 7. The run-time cache

- **C:** `Zend/zend_compile.c` (cache slot assignment),
  `Zend/zend_execute.h` (`CACHE_ADDR`, `CACHED_PTR`, `CACHE_PTR`).
- **Layout, exactly:** one `void*` array per op array, each op holding
  its slot offset, each entry what C stores there (the legacy `Code`
  per-kind vectors `fcall_cache`, `class_cache`, `prop_cache`,
  `method_cache`, `global_binds` and `rtcache.rs` are already deleted as
  of `9b9bd7442`).
- **Done when:** one array per op array, indexed by the op's offset,
  with C's entries and no `RefCell`; the full gate passes.
- **Status: not started.**

## What stays ours

These are out of scope by measurement, not exceptions to the standard:

- **Strings' inline short form and the interned table:** measured
  cheaper than C's on our workloads (the inline form's missing reference
  count is step 1's open defect).
- **The allocator** (`php-memlimit`): ported from `zend_alloc.c`
  separately.
- **Behaviour:** nothing here changes what a PHP program sees.

## Measuring

Measurements are reported for every step. They show the effect of a
step; they never stand in for rules 1-3.

- Per operation: `scripts/percall.sh NAME 'SETUP' 'CALL'`,
  C against ours. The target is C's **exact** count (a ratio above 1.00
  is a defect in the port, never "close enough").
- Per workload: `scripts/acceptance.sh`, each workload's count
  against C's recorded count; the script's own pass mark (1.10x) is not
  this spec's: above 1.00x is a defect.
- Per page of WordPress and MediaWiki: the apps profile, C against ours,
  function by function (below).
- CPU front end: `perf stat -e
  instructions:u,cycles,L1-icache-load-misses,idq_uops_not_delivered.core`
  over 20 warm requests; frontend-bound share = idq / (4 x cycles).
- Layout: `const` assertions of `size_of` and of every field's offset
  against the values `scripts/c_layout.c` measures from php-src's
  headers on x86-64, kept in the crate as tests.

### Profiling WordPress and MediaWiki

`perf/bench/profile_apps.py`, run by `perf/bench/timing.py`, counts where
each page's work goes, C 8.5 against ours. Each engine serves the app as
the apps table serves it (one fresh server, the same login, the pages in
the same order, two requests per page: the first, uncached, and the one
right after it, cached), under callgrind, and each request is counted on
its own: the instructions it executed (exact, all threads) and the
functions they went to. A second pass, on servers not under callgrind,
counts the cached requests with `perf stat`. C's JIT is off (it does
not change these pages; ours has none). Under callgrind both servers run
without an execution time limit (`max_execution_time=0`): a request runs
about 50 times slower there, and the slower engine's would end at it.

Before a run:

- the apps fetched: `app-tests/run-all-app-tests.sh --fetch-only
  wordpress mediawiki`;
- MariaDB running (`sudo systemctl start mariadb`; the `phptest` user of
  CLAUDE.md, "Test services");
- `valgrind` (with `callgrind_control`) and `perf` installed, and
  `kernel.perf_event_paranoid` at 1 or lower, so that `perf stat`
  attaches to the servers without sudo;
- no other apps run going: runs share `target/timing-apps` and take its
  lock.

```sh
# The profile only, of a binary already built (its php-server serves the pages):
python3 perf/bench/timing.py --profile-only target/release/php

# Some pages only; --filter matches apps/<app>/<page>, as the tables print them:
python3 perf/bench/timing.py --profile-only --filter 'wordpress/(home|admin-dashboard)$' target/release/php

# The whole timing run (build, the inputs, the apps table), then the profile:
python3 perf/bench/timing.py --profile

# The profiler alone: --no-cpu skips perf stat; --reuse-install serves the
# installs the last run left (quicker; their databases keep what earlier runs wrote):
python3 perf/bench/profile_apps.py target/release/php --filter 'mediawiki/' --reuse-install

# The last profile's tables again, measuring nothing:
python3 perf/bench/profile_apps.py --report

# One request, function by function: own instructions, then with callees:
callgrind_annotate --inclusive=no target/timing-apps/profile/ours-wordpress-home-cached.callgrind | head -40
callgrind_annotate --inclusive=yes target/timing-apps/profile/ours-wordpress-home-cached.callgrind | head -40
```

`CORES` (default 8) pins the servers, as for the rest of `timing.py`.
Under callgrind a request runs about 50 times slower: two pages take
about 2 minutes, all 25 pages of both apps about 17. Our server runs with
its response cache off (`--response-cache 0`), so every counted request
runs PHP, as on C's `php -S`.

What it prints:

1. Per page, both requests' instructions, C and ours, and the ratios;
   `PROFILE TOTAL`.
2. The CPU on the cached requests: cycles, instructions per cycle, L1
   instruction-cache and iTLB misses per request (the mean of the five
   requests after each page's first).
3. Per app, the cached requests' instructions by area, per request, with
   each area's share of the gap. C's handlers do their call, element and
   property work inside `execute_ex` and in code the distribution's
   `php8.5` leaves without a symbol, so the VM is one area for both
   engines, and ours is broken into its parts beneath it (calls and
   returns, element ops, property ops, dispatch and other handlers).
4. Per app and engine, the 25 functions with the most own instructions
   per cached request, with their calls and instructions per call.

Files, in `target/timing-apps/`:

- `profile/<C|ours>-<app>-<page>-<uncached|cached>.callgrind`: one per
  request, for `callgrind_annotate` (or `kcachegrind`);
- `profile/index.json`: what `--report` reads;
- `profile-<app>.log`: the servers' and installers' output.

Reading it:

- Code in no object file is the PCRE JIT's; it is counted under regular
  expressions.
- C's `(no symbol) /usr/bin/php8.5` is its VM handlers and its static
  helpers together, so C's VM area is a little too large and its other
  areas a little too small.
- A server that dies loses its app from the run (the output names it),
  not the run.

`APPS_OURS_SETTINGS` gives our server extra arguments (in the apps table
and in the profile), and `BUZZS_ZEND_OPS_LOG` makes our server write one
line per file it compiles: `whole`, or the line and the construct it
refused (a refused file stops with a fatal error):

```sh
APPS_OURS_SETTINGS='-d opcache.enable=0' BUZZS_ZEND_OPS_LOG=target/timing-apps/zops.log \
    python3 perf/bench/timing.py --profile-only target/release/php
```

