# Aligning our data with C's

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

A warm WordPress request (`php -S`, pinned core, JIT on, 20 requests)
runs 3.3x C 8.5's instructions (612.6 M against 186.6 M) and takes 6.7x
C's L1 instruction-cache misses (44.2 M against 6.6 M), with the same
number of array copies, allocations and frees. The work is the same; each
step of it costs more, because the executor's data is shaped differently
from C's and every operation pays for the difference.

This spec makes the hot data structures **C's, exactly**: the same fields,
in the same order, with the same sizes, offsets and ownership, and the
code over them ported from the C functions that use them. Semantics are
already C's; this is about layout.

## TODO

What the user experiences is WordPress and MediaWiki: their pages, timed
and profiled by `perf/bench/timing.py --apps` and `--profile`, are the
measure of every item below. The micro-benchmarks (`Zend/bench.php`,
`micro_bench.php`, the suite, the op loops) only guard against an
accidental deterioration of ~10x somewhere; no item is decided by them.

There is one interpreter: C's `zend_op`s and the handlers ported from
`zend_vm_def.h` (`zend_compile.rs`, `zend_execute.rs`), without a JIT.
The old one (our `Op`s, the tape and the trace JIT on top of it) was
deleted on 2026-12-11 (2b, item 18); "the old interpreter" below is what
a measurement was taken against, not something that still runs. The old
compiler still compiles every file first (declarations, compile-time
errors, constant expressions); nothing runs the ops it makes.

### Why this work continues

Measured 2026-12-07, at e00d60c0a, with C 8.5 in the same runs.

1. **The pages are faster with this work than without it.** An A/B of
   7c264407e (the commit before this work) and e00d60c0a, `timing.py
   --apps`, 3 rounds, one pinned core, against C 8.5:

   | | 7c264407e | e00d60c0a |
   |---|---:|---:|
   | WordPress, first request | 2.89x C | 2.63x C |
   | WordPress, cached request | 4.00x C | 3.61x C |
   | MediaWiki, first request | 2.60x C | 2.54x C |
   | MediaWiki, cached request | 4.06x C | 4.02x C |

   24 of the 25 pages are faster in both columns. All of it comes from
   the 73 commits that make the old interpreter and the runtime work as
   C's does (inline value release, `zend_array_destroy`, `zend_mm` small
   allocations, call and return as `zend_leave_helper`, property caches,
   branch hints, hot/cold splitting, `Value` and `Bucket` in C's layout):
   the apps never run on the new interpreter (next item).
2. **The new interpreter runs the apps, and every page answers as C's
   does,** with opcache on as the apps run (Faster, items 1-3). By
   `BUZZS_ZEND_OPS_LOG` over the files the 25 pages load, every one
   compiles whole to C's ops, MediaWiki's 1,529 and WordPress's 564, and
   so does every method of their classes; at run time, by
   `BUZZS_CALL_STATS`, the pages hand the old interpreter no user code but
   two of MediaWiki's autoloader calls, made before a frame on C's ops is
   current (Faster, item 3). The old interpreter is deleted (2b, item
   18): a file, method or constant expression that does not compile to
   C's ops stops with a fatal error naming it. Nothing below was measured
   again after that.
   Measured 2026-12-08, at the commit of this entry, `timing.py --apps`, 3
   rounds, against C 8.5: first requests 2.13x C (4,203 ms against 1,975
   ms, all 25 pages), cached ones 2.87x C (3,117 ms against 1,086 ms).
3. **There is no JIT, and the apps lose nothing by it.** The trace JIT
   ran on the old ops and was deleted with them. It compiled only loops
   made entirely of jumps, `++`/`--`, small integer assignments and
   integer compare-and-arithmetic; every loop in WordPress and MediaWiki
   holds a call, an array, a string or an object, so the pages took the
   same time with it on and off (5,075 and 5,061 ms, all 25 first
   requests). The micro-benchmarks are where it counted: `Zend/bench.php`
   0.315 s on C's ops, 0.138 s on the old interpreter with the JIT, C
   0.295 s.
4. **The micro-benchmark guardrail shows one ~10x deterioration, and it
   is a fixed per-call cost.** A builtin with a by-reference argument
   costs about 20x C per call on C's ops: 40,000 `array_push` and
   `array_pop` calls take 10.1 ms, against 0.5 ms for C and 1.9 ms on the
   old interpreter, the same at 10 and 10,000 elements (not a copy).
   Plain builtin calls are not affected (1.3 ms, old interpreter 1.5 ms,
   C 0.6 ms). Every op script at 3x C or worse calls a builtin that takes
   its array by reference, except `key_exists`.
5. **Where the counts were taken, C's layout gives C's counts.** On C's
   ops: a call and its return 140 instructions (C 142), a method call 179
   (C 186), a property read and write 126 (C 144), an element read and
   write 139 (C 178) (2a, item 35).
6. **The gap that matters is in what both interpreters share.** Cached
   pages are 3.6x C (WordPress) and 4.0x C (MediaWiki) on both builds:
   objects, internal calls and hash tables, which steps 5 and 7 and 2b's
   items 19-21 make C's.

What it costs, against that:

- `php` has 7.7 MB more code (text 29.7 MB at 7c264407e, 37.4 MB at
  e00d60c0a; `php-server` +7.9 MB). The new compiler's and interpreter's
  own symbols are about 1.5 MB of it; the rest is not traced.
- The build needs nightly Rust (`rust-toolchain.toml`, for `become`);
  7c264407e built on stable.
- 2a has not passed the gate, and nothing was tested or measured after
  the old interpreter was deleted: the owner's instruction for that work
  was to skip the tests (2b, F).

### Faster: WordPress and MediaWiki

1. **Fix the crash** of item 2: run the 25 pages with
   `APPS_OURS_SETTINGS='-d opcache.enable=0'` until every page answers as
   C's does, twice. The run-time caches of C's ops start each request
   empty when the request is activated (`Vm::activate`, as
   `zend_activate` clears the `map_ptr` area); php-server's warm VM
   activates without `request_startup`, which alone did it, so an op
   array it handed back to the next request kept `FETCH_CONSTANT`'s
   cached value, a string freed with the request before
   (`WP_PLUGIN_DIR` in `wp-admin/menu-header.php`).
   The new interpreter's other corners, from the full PHPT suite and the
   Rust tests on C's ops (each passes on the old interpreter):
   - PHPT:
     `ext/session/tests/user_session_module/session_set_save_handler_class_013.phpt`;
   - php-vm: `call::method_site_cache_tests::implicit_this_receivers_match_fetch_this`,
     `closure::tests::get_current_and_invoke_trampoline`,
     `exec::spec::props::tests::new_with_constructor_matches_php`,
     `exec::tape::tests::functions_that_cannot_run_natively_are_settled_at_once`,
     `exec::tape::tests::global_bind_cache_slot_names_the_main_op_array`
     (the old interpreter's `global` cache, whose script now runs on C's
     ops),
     `gc::tests::closure_call_buffers_the_closure`,
     `gc::tests::returning_this_is_buffered_once_and_again_after_a_collection`,
     `gc::tests::this_method_call_buffers_no_root`,
     `place::tests::missing_properties_and_keys_with_a_throwing_handler`,
     `place::tests::throwing_handler_stops_the_walk_where_php_src_does`,
     `rtcache::tests::catch_looks_classes_up_once_found`,
     `typecheck::tests::array_key_exists_namespace_shadow_and_float_fallback`,
     `typecheck::tests::array_key_exists_native_parity_and_side_effects`
     (the last four fail when run alone);
   - the integration suites:
     `alloc_count_suite`'s `concat_assign_place` (2 tests) and
     `string_build::concat_assign_on_cv_extends_in_place`,
     `interpolation_converts_parts_in_php_order` (`$s .= $x` allocates a
     new string each time instead of extending `$s` in place);
     `memlimit_suite`'s
     `builtin_arg_differential::array_key_exists_literal_and_dynamic_illegal_keys`
     (`array_key_exists(...[[], []])` panics, "phprust object"),
     `delayed_oom::delayed_oom_is_raised_at_interrupt_points` (a delayed
     `memory_limit` fatal raised after the script names "Unknown on line
     0": the site where the limit was crossed is not recorded; C records
     it then, and, as on C's ops, prints the `echo` after the call, which
     this test's expectation, the old interpreter's, leaves out) and
     `object_reuse` (5 tests: `new` never makes an object in a freed
     object's block);
     `suite`'s `php_vm_tests`, 32 tests: `builtin_call_buffers` (1),
     `compiler_notices` (1), `corpus`,
     `fiber_traces::backtraces_show_only_string_coercions_of_internal_arguments`
     (an `int` parameter's argument converted in place),
     `frameless_calls` (2), `intval_base` (1), `lazy_object_iteration` (1),
     `list_assign_lines`, `multiline_member_lines` and `prefix_op_lines`
     (lines), `nan_coercion` (2), `native_callbacks` (1),
     `native_dim_write_after_throw` (an `ArrayObject` append after the
     warning's handler threw), `native_nx_rows` (1),
     `object_as_array_errors` (1), `object_creation` (1), `observer` (1),
     `preload_persistence` (1), `property_semantics` (2),
     `ref_and_named_vars` (1: `$a[$a] = 1` reads the offset before making
     `$a` an array), `special_ops` (1), `static_visibility` (1),
     `string_semantics` (1), `tape_value_rows` (1), `ucalls` (1),
     `unused_return_release` (1), `variable_access` (3).
   The `suite` binary stops at `php_ext_zlib_tests::script::memory_limit_model`
   (an allocation of 8 MiB fails and aborts, on both interpreters) and at a
   test's hard execution timeout, before `php_vm_tests` runs: run that
   module alone (`suite php_vm_tests::`).
   Of the 22,194 PHPT tests that run, 18,365 (82.7%) run on C's ops,
   1,342 (6.0%) fall back to the old interpreter at 80 distinct refusal
   sites (`BUZZS_ZEND_OPS_LOG`), and the rest compile nothing to C's ops
   (parse errors, `FILE_EXTERNAL`; before item 2, opcache on).
2. **Opcache keeps C's op arrays** (2b, item 16). A script the script
   cache takes in is compiled to C's ops as it is cached, from the parse
   the old compiler's compile of it kept (`Vm::keep_next_parse_for_cache`),
   the way opcache compiles one (other files' classes unknown, and the
   internal ones too when `opcache.file_cache` is set; no constant
   substitution; every class statement `ZEND_DECLARE_CLASS`:
   `Vm::compile_zend_ops_for_cache`), and its op arrays are kept with the
   cached unit, the main code's with the unit and each function's,
   method's and closure's on the unit's own declaration of it
   (`zend_execute::attach_unit_op_arrays`), as opcache keeps them with the
   persistent script. They are part of the unit's image, the form the
   shared segment and the file cache hold (`bytecode_cache`, as
   `zend_file_cache_serialize_op_array` stores them): the ops as
   `pass_two` left them, each given its handler again when read back,
   every operand, jump and range checked against its op array first. So
   every way the cache hands a script back runs them: this thread's own
   cache, the shared segment's image (a php-server thread, or a process,
   that did not compile the script), the file cache, `file_cache_only`;
   and a preloaded function or method keeps its op array in the preload
   image. A script opcache does not cache (blacklisted, written within
   `file_update_protection`, its segment full) is compiled to C's ops as
   without opcache (`accelerator_orig_compile_file`). Their run-time
   caches start empty each request (item 1). C's optimizer is not ported:
   cached op arrays run unoptimized, but for the one thing its dead code
   elimination removes that a script can see, the bind of a `static`
   nothing reads (`ZendCompile::dce_unused_statics`, passes 6 and 14,
   `optimize_static_002`).
   With ext/opcache's tests on C's ops, these corners are C's now:
   `$c[] = $undef` holds the container across the warning
   (`assign_dim_015`); a string container an offset warning's handler
   released reads as null, an interned one never is
   (`fetch_dim_is_string_offset_004`,
   `fetch_dim_is_undef_offset_frees_string`, `str_offset_005`);
   `ZEND_FETCH_DIM_RW` goes on after its handler threw, the exception
   pending as `EG(exception)` (`fetch_dim_rw_004`); `$this` sent by
   reference (`send_ref_001`); a binary op is on its last operand's line
   (`shift_right_004`); an out-of-memory fatal's backtrace stops after one
   frame (`gh18847`, `gh17727`); a call by name of an internal function has
   its result set to null before it runs, which the unwinding of a
   fiber destroyed inside it frees (`ReflectionFiber_notrace_2`).
   `timing.py --apps`' php-server runs one PHP thread, which never reads
   a script back; one that does
   runs C's ops as fast as the thread that compiled it: `Zend/bench.php`
   on php-server with two PHP threads, 0.32 s on each, and read back from
   `opcache.file_cache` 0.33 s (C's ops without opcache 0.31 s, the old
   ops 0.76 s; release build, the JIT off). The compile to C's ops, and
   keeping them in the image, are part of a first request's work: on
   MediaWiki's main page, uncached, ours 3,950 M instructions against C's
   1,863 M (callgrind, `profile_apps.py`): the old compiler's compile of
   its files 2,486 M (its optimizer 1,496 M, the parse 622 M), their
   compile to C's ops 309 M, their images for the shared segment 505 M
   (`store_shm_payload`; the encoding 454 M); its cached request 576 M
   against C's 149 M. The compile to C's ops takes the internal functions
   and classes it knows from tables built once and rebuilt only when an
   internal one enters or leaves (`Vm::zend_internal_lookup`,
   `Vm::internal_class_names`), not from the whole function and class
   tables each file.
3. **Compile what the apps run, by the log.** `BUZZS_ZEND_OPS_LOG` names
   each refused file and method, with the line and the compiler's site.
   Every file and method the 25 pages load compiles whole to C's ops:
   MediaWiki's 1,529 files, WordPress's 564, none refused. Trait methods
   compile with their scope unknown, as C compiles them
   (`zend_is_scope_known`: `__CLASS__` and `self::class` found at run
   time, no call bound at compile time), and each class using a trait runs
   its own copy of the trait's op array, made at its first call: the same
   ops, the class as its scope, a run-time cache and static variables of
   its own (`zend_add_trait_method`; `Code::zend_op_array_of`). A function
   has its own symbol table once something needs one
   (`zend_rebuild_symbol_table`: `$$name`, `compact()`, `extract()`,
   `get_defined_vars()`, an `include`): every variable by name, a compiled
   variable's value in the frame (C's `IS_INDIRECT` entry), any other in
   the table, which `compact()` and `extract()` read and write in place
   and the frame releases after its compiled variables. An `include` in a
   function runs on that table (`zend_attach_symbol_table`,
   `zend_detach_symbol_table`), and so does `eval()` (`zend_compile_string`'s
   op array, compiled to C's ops from the parse its compile kept, its end
   returning null): on C's ops when the file or code compiles whole, its
   frame with its includer's scope and `$this` (C's
   `new_op_array->scope = EX(func)->op_array.scope`); otherwise on the old
   ops, its frame's variables the table, as a call made from C's. An
   `eval()`'s top level using `$this`, `self::`, `func_get_args()` or
   `static` does not compile whole yet.
   At run time, `BUZZS_CALL_STATS` counts each call handed from C's ops to
   the old interpreter, with the function and why
   (`oldcall:<reason>:<function>`). Over the 19 pages
   `perf/bench/callstats.sh` requests (two requests each), WordPress hands
   it none and MediaWiki two calls of `AutoLoader::autoload` and two of
   `ClassLoader::loadClass`, made while no frame on C's ops is current.
   C's ops take every other call: one a builtin makes with more arguments
   than the function declares (`zend_call_function`, the extra ones after
   its temporaries, `zend_copy_extra_args`: WordPress's actions give every
   callback at least one), a `__call`/`__callStatic` trampoline (made the
   magic method's call with the name and the arguments packed, as
   `ZEND_CALL_TRAMPOLINE` makes it: MediaWiki's `StubObject`), a method of
   a class declared inside a statement or a function (`if
   (!class_exists(...))`: WordPress's translations) or of an anonymous
   class, and `eval()`'d code (MediaWiki's templates). A constant
   expression is compiled to an op array of C's ops when the old compiler
   creates it, and called in its class's scope (`Vm::eval_const_expr`),
   where C evaluates the AST.
4. **Decided by the owner on 2026-12-11:** the old interpreter goes
   (2b, item 18), without an A/B of the pages on the two. The 25 pages on
   C's ops alone are still to be timed against C (`timing.py --apps`).
5. **By-reference builtin calls on C's ops** (item 4 above): C's cost
   per call.
6. **Profile, then work the largest share of the gap first.**
   `timing.py --profile` (`perf/bench/profile_apps.py`) counts every
   page's two requests under callgrind, C and ours: instructions by area
   and each area's share of the gap, the costliest functions with calls
   and instructions per call, and `perf stat`'s cycles, instructions per
   cycle and L1 instruction-cache misses. How to run it and read it:
   "Measuring", "Profiling WordPress and MediaWiki". What it shows now:
   - WordPress, cached requests: the VM is 87% of the gap (517 M
     instructions per request against C's 138 M; ours: calls and returns
     192 M, element ops 102 M, property ops 25 M, dispatch and other
     handlers 198 M).
   - MediaWiki, cached requests (measured at the commit of this entry):
     536 M instructions per request against C's 158 M (3.40x C; the
     pages' wall time 3.65x C). The VM is 80% of the gap (400 M against
     96 M; ours: calls and returns 175 M, dispatch and other handlers
     174 M, element ops 26 M, property ops 26 M); builtins 7%, strings
     7%, code loading 3% (16 M against 5 M). Work C does not repeat is no
     longer repeated:
     - eval'd code is compiled unoptimized, as C's opcache optimizes only
       the scripts it caches (MediaWiki `eval()`s its Mustache templates,
       `TemplateParser.php`, on every request, as C does: 18 M on the
       article page, 60 M more while it was optimized);
     - class links are kept and handed back whatever the loaders did:
       linking fetches the parent, the traits, then the interfaces first
       (`zend_do_link_class`'s order, autoloading them), then asks for the
       kept link, kept at any depth (`Vm::link_class` 1.2 M on the
       article page, 78 M while a class whose dependencies were
       autoloaded was linked and variance-checked afresh every request);
     - the streams include opener remembers per INI generation whether
       `include_path` names a wrapper (it searched the whole path on every
       include; MediaWiki's holds its PEAR packages' directories);
     - constant lookups are C's two probes, not a scan (2026-12-11):
       `zend_register_constant` keys the constant table by the name with
       its namespace lowercased, for every constant internal ones included,
       while `c->name` keeps the declared spelling and a redeclare warning
       names the lowercased form; ours canonicalizes the same way at
       `Vm::declare_constant` (`constant_table_key`), and every
       registration site does too (`Ext::constant`/`constant_deprecated`,
       `builtins::constant`, the ATTR path's `const_attributes`).
       `find_global_constant` is C's `zend_get_constant_ex` — the direct
       probe, then the canonical one — and the name-comparing scan
       (`find_constant_ns_ci`) is deleted: on the MediaWiki main page it
       was 11.8 M of 469 M instructions per cached request (208 calls at
       56,898 each). After the change the page profiles at 479.5 M against
       C's 152.8 M (3.14x, against the 3.16x before, both sides carrying
       the same machine load) with the function gone from the profile, and
       the ops table is unchanged (median +0.000 over the 264 ops both runs
       share). Namespace matching stays case-insensitive, the constant-name
       part case-sensitive, as C's.
      - `isset`/`empty` on an absent dynamic property answers inline
        (2026-12-11): C's `zend_std_has_property` miss tail, past the
        lazy-proxy guard, has a class without `__isset` answer the miss
        `result = false`, and the VM's `ISEMPTY ^ has_property` turns that
        into `isset` false / `empty` true with no property-table walk.
        `prop_cache_isset_dyn` answers that inline for a plain class (a lazy
        object, `__isset`, property hooks or a mangled name still take the
        slow path, and a `NULL` property table skips the lookup as C's
        does); on the standalone bench `isset-prop` drops from the design's
        99.5 ms to 40.8 ms, 1.14x C 8.5's 35.7 ms.
      - writing an existing dynamic property is one table walk
        (2026-12-12): C's dynamic branch of `zend_std_write_property` does
        one `zend_hash_find` for an existing name and assigns in place —
        no `__set` dispatch, no creation check; ours walked the table four
        times (`contains_key` for existence, then `dynamic_typed_ref`,
        then `get_mut`, then `insert`). `write_property_ex` now looks the
        name up once (`get_str_pos`) and an existing non-reference value
        is replaced in its bucket (`Slot::replace`, which keeps the
        collision chain link in `u2`), the old value's destructor running
        after the table's borrow guard drops, as a `__destruct` may write
        this object's table. Absent, reference and undefined values fall
        into the unchanged cold path, so `check_dynamic_creation` still
        fires only on a nonexistent-to-exists transition and reference
        writes still go through the typed-reference path. Cross-checked
        against `/usr/bin/php` (8.3.6) and `/usr/bin/php8.5` (8.5.13) on:
        - repeated writes and reads of a handful of dynamic names
          returning the written values (the bench shape);
        - exactly one "Creation of dynamic property" deprecation per
          distinct new name on a plain class under `E_ALL`, and none on
          rewriting an existing name;
        - a replaced value's `__destruct` writing the same object's
          dynamic table, the write landing;
        - a write to a dynamic property holding a reference writing
          through the reference, a later write to the referent visible
          through the property;
        - a `__set` class dispatching `__set` for a write of a name it
          never stores, the write not kept as a dynamic property;
        - a mangled (`\0`-prefixed) name write behaving as C;
        - a readonly class and an enum throwing on a dynamic write, with
          C's messages;
        - a replaced value's `__destruct` reading the object being written
          reentrantly, the read seeing the current value;
        - a write over an untyped dynamic reference keeping the
          reference's write-through semantics.
        Measured on the bench's dynamic-write shape (2 M write+read
        iterations on four names, `perf stat -e instructions`, startup
        subtracted, three runs each, counts stable to ±0.04%): the merge
        cut the loop from 8680 M to 8051 M instructions — 314 fewer per
        iteration, the four walks' worth. C 8.5 does the same loop in
        4786 M; ours is still 1.68x C against the 1.10x goal, so the
        remaining 1633 instructions per iteration are an open error,
        not a result (tracked in TODO.md, section B). The bench script
        runs its loop twice per invocation while the difference method
        counts one run, so both figures are likely twice the true
        per-iteration cost; the ratio stands.
      - an empty class skips the property-info ladder (2026-12-12): C's
        `zend_get_property_offset` tests `num_elements == 0`
        (`Zend/zend_object_handlers.c`) — a class without declared
        properties answers a guaranteed miss without probing any
        property-info map. Ours hashed the empty `prop_map` twice an
        access (read and write) and probed the static maps in the
        undeclared-name check. `read_property` and `write_property_ex`
        now skip `lookup_prop` when the class's own map is empty, and
        `undeclared_prop_check` answers false without probing when the
        instance and static maps are both empty; the skip is scoped —
        it fires only when the executing scope cannot reach
        parent-private instance or static properties (no scope, the
        class itself, or a scope whose map is empty), because
        `lookup_prop` also probes the scope's map for those. The
        plain-slot test takes the caller's own dynamic-table test
        (`plain_property_slot`'s `dyn_exists`, read through
        `dynamic_peek` without marking the cell's borrow counter): C
        answers the same question with one pointer test. Cross-checked
        against `/usr/bin/php` (8.3.6) and `/usr/bin/php8.5` (8.5.13),
        byte-identical on: private and static property reads from a
        parent scope (the scope-map probe the guard must not skip),
        dynamic writes and reads on a plain class, and `isset`/`empty`
        and `__get`/`__set` misses. Measured on the dynamic read+write
        bench (2 M iterations, the difference method, startup
        subtracted): 8051 M down to 7774 M instructions over the
        difference run — 3875 against 2389 an iteration (C 8.5), 1.68x
        down to 1.62x. The remaining 1486 instructions an iteration are
        still an open error, not a result (TODO.md, section B); the
        traced candidates are the direct-write path's place machinery,
        `scope()`'s frame walk (twice an access) and the read path's Rc
        clone traffic.
      - a direct write to an object the op holds skips the place
        machinery, and the scope walk leaves the undeclared-name check
        (2026-12-12): C's `ZEND_ASSIGN_OBJ` handler, with one property
        segment and no error handler set, clones the object handle and
        calls `zend_std_write_property` — C has no place walk. Ours ran
        `$o->dyn = v` through the generic walk (`descend_slot` →
        `descend` → `finish_step` → `obj_walk`), building the segment,
        the diagnostics vector and the walk state for one handle clone
        and one write. `zend_assign_obj_to` now answers that case
        directly: with no error handler set and the op's variable
        holding an object, it clones the handle, calls
        `write_property_walk` — the write the walk's final step performs,
        with the caller-temps count `check_dynamic_creation`'s
        released-while-assigning check expects — and flushes deferred
        reference assignments as `descend_slot` does. The slot is re-read
        at the fast path rather than reusing the handle read from before
        the name was computed: the name's conversion (`__toString`) could
        have replaced the op's variable since. Every other case keeps the
        generic walk (an error handler set, a const name's cached-slot
        path, a non-object container, a mangled name). The undeclared-name
        check also takes the scope as an argument now: its four callers
        each already compute the scope for their own lookup, and the
        check ran the frame walk a second time an access. Cross-checked
        against `/usr/bin/php` (8.3.6) and `/usr/bin/php8.5` (8.5.13),
        byte-identical on: private and static property reads from a
        parent scope, dynamic writes and reads on a plain class,
        `isset`/`empty` and `__get`/`__set` misses, and the write probe's
        `__toString`, reference, deprecation and readonly shapes.
        Measured on the dynamic read+write bench (2 M iterations, the
        difference method, startup subtracted): 3875 down to 3042
        instructions an iteration against C 8.5's 2389 — 1.62x down to
        1.27x. The remaining 653 instructions an iteration are still an
        open error, not a result (TODO.md, section B); the traced
        candidate is the read path's Rc clone traffic (three pairs an
        read against C's zero — `lazy_object_for`'s handle clone,
        `class_of`'s Rc clone, and the dynamic-table lookup cloning the
        name into an `ArrayKey` where the write path probes the same
        table by borrow).
      - the property paths compute the scope only where a value for it
        can change the outcome, and borrow the class and name
        (2026-12-12): C computes the calling scope inside
        `zend_get_property_offset` only when the name is found in
        `properties_info` with CHANGED|PRIVATE|PROTECTED flags, never
        on a miss (`Zend/zend_object_handlers.c`). Ours computed it on
        every property read and write — twice an iteration on the
        dynamic bench, each a frame walk — cloned the class's `Rc`,
        and cloned the name into an `ArrayKey` for the read side's
        dynamic-table probes where the write side probed the same
        table by borrow. `read_property` and `write_property_ex` now
        compute the scope only when the object's class has a
        non-empty property map or a parent. Both probes that consult
        a scope — `lookup_prop`'s parent-private instance probe and
        `undeclared_prop_check`'s parent-private static probe —
        require the scope to be a strict ancestor of the object's
        class (`is_subclass_of`): with no parent the ancestry walk is
        empty, and the one other way the test can hold, a scope that
        is an interface the class implements, can carry no property —
        PHP rejects properties and property-hook bodies in interfaces,
        on both engines (verified). A parentless class with an empty
        map therefore misses both probes for every possible scope,
        and the walk is waste. The class is borrowed rather than
        cloned (`class_of` already returns a reference), and five
        read-side dynamic-table probes and fetches borrow the name
        via `get_str` instead of cloning it into an `ArrayKey`,
        matching the write path. Cross-checked against `/usr/bin/php`
        (8.3.6) and `/usr/bin/php8.5` (8.5.13), byte-identical on:
        parent-scope private and static property reads and writes,
        dynamic writes and reads on a plain class, `isset`/`empty`
        and `__get`/`__set`/`__isset` misses, mangled names, reference
        values, deprecations and readonly shapes. Measured on the
        dynamic read+write bench (2 M iterations, the difference
        method, startup subtracted): 3042 down to 2798 instructions an
        iteration against C 8.5's 2389 — 1.27x down to 1.17x. The
        remaining 409 instructions an iteration are still an open
        error, not a result (TODO.md, section B); the traced
        candidates are the last read-path clone pair
        (`lazy_object_for`'s handle clone) and `FetchObjFull`'s cold
        placement (8.98% of the 12 Dec profile's samples).
      - a dynamic property skips the plain-slot ladder, and the
        deferred-flush emptiness test skips its TLS traffic (2026-12-12):
        C's `zend_get_property_offset` runs the property-info lookup only
        when the instance's dynamic table is empty (`num_elements == 0`,
        `Zend/zend_object_handlers.c`) — once a dynamic property exists
        the declared maps cannot change the outcome, and the table alone
        answers. Ours probed the declared map on every access with a
        dynamic name, even when the caller had already found a dynamic
        table: `read_property` and `write_property_ex` now wrap the
        `plain_property_slot` ladder in `dyn_exists` — when the instance
        has a dynamic table, that ladder's own `dyn_exists` clause ends
        with a miss and no side effects, so skipping the call is exactly
        equivalent — mirroring C's `num_elements == 0` test. The
        deferred reference-assigns flush, which every write calls, now
        tests its vec for emptiness before the TLS access and take: plain
        dynamic writes never defer (only `apply_final`'s walk-borrowed
        reference pushes), and the take stays outside the borrow so a
        destructor run by the writes can still defer again.
        Cross-checked against `/usr/bin/php` (8.3.6) and
        `/usr/bin/php8.5` (8.5.13), byte-identical on: private and static
        property reads from a parent scope, dynamic writes and reads on a
        plain class, `isset`/`empty` and `__get`/`__set`/`__isset`
        misses, reference, deprecation and readonly shapes, and lazy
        ghost and proxy objects (a new probe against C 8.5). Measured on
        the dynamic read+write bench (2 M iterations, the difference
        method, startup subtracted): 2798 down to 2526 instructions an
        iteration against C 8.5's 2390 — 1.17x down to 1.06x, inside the
        1.10x goal. The remaining 136 instructions an iteration are still
        an open error, not a result (TODO.md, section B); the traced
        candidate is the last read-path clone pair (`lazy_object_for`'s
        handle clone), then `FetchObjFull`'s cold placement.
      - the lazy-object init is gated on the LAZY flag, and a non-lazy
        object keeps no handle (2026-12-12): C's VM tests one flag
        before the lazy-object init — `zend_lazy_object_must_init` is
        `zend_object_is_lazy` (`Zend/zend_lazy_objects.h`), and
        `zend_lazy_object_init` asserts the flag is set — and the
        property handlers take a raw `zend_object *`, never a handle.
        Ours ran `lazy_object_for`/`lazy_object_for_write` on every
        access; with the LAZY flag clear the lazy state is stably
        `None` (every writer brackets its change with the flag:
        `set_info` sets it before storing the state and clears it only
        after the old state drops), so the calls could only clone the
        handle and return it. `read_property` and `write_property_ex`
        now take the magic ladder and the init only when the flag is
        set, and the two `temps` counts drop `lazy_target` when it does
        not exist. Cross-checked against `/usr/bin/php` (8.3.6) and
        `/usr/bin/php8.5` (8.5.13), byte-identical on the three
        property probes and the lazy ghost/proxy probe; the 7
        lazy-object property tests pass in a debug build, which
        exercises the flag/state invariant assert. Measured on the
        dynamic read+write bench (2 M iterations, the difference
        method, startup subtracted): 2526 down to 2401 instructions an
        iteration against C 8.5's 2389 — 1.06x down to 1.005x. The
        remaining 12 instructions an iteration are still an open error,
        not a result (TODO.md, section B); they are below the
        profiler's resolution, so the next cut starts by localizing
        where they live.
      - the existing-name dynamic write is one table lookup
        (2026-12-12): the write fast path in `write_property_ex`'s
        NotFound branch walked the property table twice —
        `get_str_pos` (a hash walk) to find the value, then
        `entry_at_str_mut` (a second hash walk plus position and key
        rechecks) to replace it — against C's one `zend_hash_find`
        and in-place assignment (`Zend/zend_object_handlers.c`'s
        dynamic-property write). The lookup already compares the key
        by identity or content (`find_str`), under the same borrow
        with no user code between, so the found slot is the property
        and the rechecks were redundant; the branch now does one
        `get_str_mut`, keeps the `ty != UNDEF/REFERENCE` gate (which
        subsumes the old liveness check — `as_opt` is `None` only for
        `IS_UNDEF`) and replaces in place with `Slot::replace`, which
        keeps the collision chain link in `u2`. Cross-checked against
        `/usr/bin/php8.5` (8.5.13), byte-identical on the three
        property probes plus a new reference/UNDEF/repeat-write probe
        (assign-through a reference, repeated plain writes, an
        object-value replace with the old drop, a rewrite after
        unset). Measured on the dynamic read+write bench (2 M
        iterations, the difference method, startup subtracted): 2401
        down to 2351 instructions an iteration against C 8.5's 2390 —
        1.005x down to 0.984x; the write-only variant 1232 down to
        1182 against 1196 (0.988x), the whole 50-instruction cut in
        the write path, as the read/write localization predicted. The
        error is closed: the bench is under C 8.5 on both variants.
      - a magic class's declared-property writes fill the offset cache
        (2026-12-12): `prop_cache_fill_at`'s Found-write branch declined
        the fill when the class had `__set`, so every `$this->d[$k] = $v`
        inside a `__set` body — a `FETCH_OBJ_W` on the declared `d` —
        re-walked the slow property-address path on every access. C
        fills regardless: `zend_fetch_property_address`'s miss goes to
        `zend_std_get_property_ptr_ptr`
        (`Zend/zend_object_handlers.c`), which calls
        `zend_get_property_offset` and returns the declared slot without
        consulting `__set` — the magic is only the `read_property`
        fallback for dynamic offsets and the UNDEF-slot / readonly /
        asymmetric edges (the `silent` argument only suppresses the
        bad-name/bad-access notices). The decline is gone (the hooks,
        readonly and set-visibility declines stay; the NotFound branch's
        `MAGIC_WRITE_WORD` caching stays). Measured on the split bench
        (2 M iterations, the difference method, startup subtracted): the
        `__set`-body mode — the body writes the declared `$this->d` —
        4415 down to 3024 instructions an iteration against C 8.5's
        1483, 2.98x down to 2.04x; the trivial-body dispatch mode
        (1976 against 1150, 1.72x) and the direct-call mode (1340
        against 600, 2.23x) are unchanged, as only the declared-property
        write access moves. A paired probe (an empty `__set` body vs one
        writing `$this->d[$k]`; the per-iteration delta) puts the
        `FETCH_OBJ_W` + dim-assign cost at 2232 down to 841 against C
        8.5's 173 — the 1391 cut matches the body mode's exactly, and
        the empty-body mode is identical before and after (the fix only
        touches property writes). Cross-checked against
        `/usr/bin/php8.5` (8.5.13), byte-identical on the 27-case,
        12-class, 45-assertion magic probe (declared/undeclared/
        rematerialized writes, readonly, uninit typed, refs,
        polymorphic, throwing magic, a dim-write in the body, compound
        assigns, hooked properties) and the readonly phpt. The
        remaining 841-vs-173 is our dim-assign machinery, a separate
        known area.
      - the by-ref array builtins are answered without a frame
        (2026-12-12): `array_pop`/`array_shift`/`array_push`/
        `array_unshift` on a reference to an array ran the full call
        protocol — frame, argument block, parameter parsing — for one
        in-place mutation. C runs these four through a call frame
        too: they are not among its frameless functions — the
        `ZEND_FRAMELESS_FUNCTION` registrations in `ext/standard`
        cover exactly the 37 name/arity pairs of our `FLF_FUNCTIONS`
        (min/max/clamp, the in_array/trim-family/implode/strtoupper/
        strtolower/dirname/strstr/strpos/str_*-family/substr/strtr/
        str_replace functions, dechex, is_numeric, property_exists,
        class_exists, preg_match/preg_replace, dl_test_frameless) and
        no array mutator — so the frameless fast path is ours to take
        when the answer cannot differ. `byref_leaf` answers them where
        the frame would have been made — the array mutated in place
        through the reference
        (the same `php_stdarr::stack` mutators the framed call runs),
        the frame made the caller's again, the arguments released and
        the block popped, the result in the op's result slot if used
        (released if not). The declines keep the general call, which
        runs the same function and raises the same error: a target
        that is no reference or no array, a pushed value that could
        alias the target (a reference or an array —
        `array_unshift($a, $a)`), another arity, a deprecated or
        observed call, a mutation that failed on memory.
        Cross-checked against `/usr/bin/php8.5` (8.5.13),
        byte-identical on the 55-case probe (pop/shift/push/unshift
        through refs, properties, elements, foreach, params, globals,
        statics; chained aliases and separation copies; one-arg push
        and wrong arities; self-referencing and aliased push values;
        every value type incl. INF/NAN; dynamic calls; named args;
        spread; mutation visibility). Measured on the push/pop bench
        (2 M and 200 K iterations, the difference method, startup
        subtracted): `array_push` in a loop 2757 down to 462
        instructions an iteration against C 8.5's 308 — a 6.0x cut,
        1.50x of C; `array_pop` plus an append 2624 down to 491
        against 394 — a 5.3x cut, 1.25x of C; the plain `strlen`
        control is unchanged at 90 against 74, the call-protocol
        baseline, as expected — only the by-ref array leaf moves. The
        remaining 1.50x is the shared array machinery (the separation
        check, growth and the epilogue), the same area as the
        dim-assign residual above. No acceptance workload uses these
        four builtins; the win is app-tests (laravel/doctrine push,
        pop and unshift in loops) and alignment.
      - the frameless quick call is answered on the operands where
        they stand (2026-12-12): a `ZEND_FRAMELESS_ICALL_2/3` copied
        every operand onto the stack, resolved the function by name
        through the frameless table's thread-local, and only then
        asked `quick_eval_n` — for every call, quick or not. C's
        frameless handlers run on the operands themselves. Now every
        frameless function has one entry in a process-wide table
        (`FLF_ENTRIES`, filled once from the names of
        `zend_flf_functions`: the quick ids and the `class_exists`
        flag are properties of the name, not of the function table);
        the handler reads the entry, takes the operands' addresses
        with `get_zval_ptr` and — when no operand is an undefined
        variable or a reference — calls `quick_eval_n` on `&*ps[i]`
        directly: nothing copied, nothing released, no name compare,
        no `flf_func` thread-local read. The copy path (warn about an
        undefined variable, deref a reference, copy the rest) stays
        verbatim below for everything the quick path declines: a
        shape `quick_eval_n` does not answer, a reference operand, an
        observed call, `class_exists`'s table answer. The per-thread
        `flf_quick` cache is gone with the copy path's name compare.
        Cross-checked against `/usr/bin/php8.5` (8.5.13) and
        `/usr/bin/php` (8.3.6), byte-identical on the quick-shape
        probe (strpos/substr/max/min/in_array both arities, the trim
        family, the coercion fallbacks, `class_exists`
        hit/miss/interface/trait/variable, reference operands,
        undefined variables, non-quick frameless calls, `strstr`'s
        general path). Measured on the per-builtin probe (2 M and
        200 K iterations, the difference method, startup subtracted),
        the per-call cost against C 8.5: `in_array` 504 down to 398
        (C 305), `substr` 481 to 389 (C 300), `ord` over `substr`
        598 to 506 (C 375), `max` 363 to 312 (C 188), `strpos` 412
        to 363 (C 231); `strlen`, `count`, `abs` and `is_int`
        unchanged, as they are not frameless or carry no quick id.
        `suite:builtins` 680.9 M down to 591.5 M instructions. The
        remaining +89–132 per quick call is the handler's shell —
        the operand pre-pass, the interrupt check and the free loop —
        not the lookup or the copy; that is the next gap.
      - the handler shell is split (2026-12-12): the frameless quick
        call was one function that copied the operands, answered them
        and freed them all in one body — the hot quick path and the
        cold copy path shared its register allocation, and the
        compiler's own hot/cold split could not tell them apart
        inside one function. `zend_frameless_icall_handler` is now a
        dispatcher: it sets `(*ex).opline`, tries `flf_quick::<N>`
        (both helpers `#[inline(never)]`; at the time N=1 skipped the
        quick path entirely — no frameless builtin of one argument had
        a quick id then; the quick1 bullet below lifts that) and
        tail-calls `flf_copy_path::<N>` when quick declines.
        `flf_quick` decodes the operands with `flf_opnd` (the third
        in the `OP_DATA` op), plain-checks each (an undefined CV or a
        reference declines), answers with `quick_eval_n` on
        `&*ps[i]`, then C's order: the result written to the slot
        first, the free loop, the interrupt/OOM/destructor polls.
        `flf_copy_path` is the committed code verbatim. Measured on
        the per-builtin probe against C 8.5: `strpos` 363 down to
        335 (C 231), `max` 312 to 284 (C 188), `substr` 389 to 374
        (C 300), `in_array` 398 to 383 (C 305), `ord` over `substr`
        506 to 491 (C 375); `strlen`, `count`, `abs`, `is_int`
        unchanged. `suite:builtins` 591.5 M down to 565.7 M
        instructions. The remaining +74–116 per quick call is the
        shell's own body — the operand decode and plain-check pass,
        the three polls — against C's handler that compiles to a
        handful of loads and one indirect call.
      - the quick table's eager fill is made cold (2026-12-12):
        `flf_entry` read the `FLF_ENTRIES` `OnceLock` with
        `map_or(flf_entries_fill(), …)` — `map_or` evaluates its
        default eagerly, so every frameless call ran the table's
        `get_or_init` (an atomic state load and a call into the
        initializer) instead of only the first. `map_or_else` keeps
        the fill in the cold branch; the disassembly confirms the
        unconditional fill call is gone from `flf_quick::<N>`'s hot
        path. Measured on the per-builtin probe against C 8.5:
        `strpos` 335 down to 327 (C 231), `max` 284 to 276 (C 188),
        `substr` 374 to 366 (C 300), `in_array` 383 to 375 (C 305),
        `ord` over `substr` 491 to 483 (C 375) — the same ~8
        instructions on every quick builtin, the fill having been on
        all their hot paths. `strlen`, `count`, `abs` and `is_int`
        unchanged, as they are not frameless. The remaining +66–108
        per quick call is the shell's own body and the destructor
        poll — the next gap.
      - the destructor poll re-checks after the release handlers
        (2026-12-12): a stream close that let an object's last handle
        go queued that object's destructor, but `poll_destructors` ran
        its destructor pass before the close's release handlers, so the
        re-queued destructor waited for the next safe point. (The
        executor's safe-point drain — Jump/EnterEx, loop entry,
        fast-ret — already ran it before the next observable output, so
        this is hygiene, not a behavior change: the re-queue probe
        matches C 8.5 and 8.3 before and after.) The three sites that
        followed a release — the frameless quick path's two tails and
        `zend_assign_dim_to` — each carried a second `poll_destructors`
        to catch it. The check now lives in `poll_destructors` itself,
        after the handlers: a close that queued a destructor runs it
        there, where C's synchronous release would have, and every poll
        site is covered by the one check. (A close that released
        another stream does not defer again: each close runs under
        `bridge::run`, so a nested drop closes at once, and
        `close_deferred` loops to a fixed point.) The three redundant
        second polls are dropped — `poll_oom` ends with the destructor
        poll. Measured on the per-builtin probe against C 8.5:
        `strpos` 327 down to 320 (C 231), `max` 276 to 269 (C 188),
        `substr` 366 to 359 (C 300), `in_array` 375 to 368 (C 305),
        `ord` over `substr` 483 to 476 (C 375) — the ~7 instructions
        of the dropped second poll on every quick call. `strlen`,
        `count`, `abs` and `is_int` unchanged, as they are not
        frameless. The remaining +59–101 per quick call is the shell's
        own body — the next gap.
      - the read path's hook call is gated on the class having hooks
        (2026-12-12): `read_property` called `native_read_property`
        unconditionally on every read that reached it — the call, its
        `hooks.read_property` test and the `prop_ctx` save/restore ran
        for plain classes too, where the function can only return
        None. C's `FETCH_OBJ_R` dispatches through the class's handler
        table, and for a plain class that handler *is*
        `zend_std_read_property` — the lookup that follows here — so
        only a hooked class's call can produce a value; hooked classes
        never reach the slot cache either (`prop_cache_fill_at` bails
        on a `read_property` hook), so the call is now made only when
        `cls.hooks` is Some. The save/restore stays as it is: SPL's
        `read_property` reads `vm.property_context()`, and nested hook
        calls depend on it. Measured on the dyn-name read probe
        (dynamic-name reads on a plain class, the reads that reach
        this path) against the pre-gate binary: 1236 down to 1190
        instructions per read. The read probes — plain, parent, typed
        and dynamic reads, `__get`/`__isset`, DateInterval,
        `__PHP_Incomplete_Class`, ArrayObject, `property_exists` —
        are byte-identical before and after and match C 8.5 (the one
        differing line is the `BcMath\Number` branch, present in our
        build and not loaded by the reference); the frameless sem gate
        is IDENTICAL on 8.5 and 8.3, and the prop-isset scope/write
        probes still match their C ground truth.
      - the frameless quick path covers one-argument calls (2026-12-12):
        `flf_quick::<1>` skipped N=1 entirely, so every one-argument
        frameless call (`dechex`, one-argument `trim`, `strtoupper`,
        `is_numeric`, …) ran the whole copy path — operands copied onto
        the stack args, the function resolved through `flf_func`'s
        thread-local table, the handler called on the copies, the
        copies freed — while C's frameless handlers run on the operands
        themselves (frameless calls landed in 8.4.0, php-src
        `631bc816072`, so 8.5 runs them there too). Each `FlfEntry` now
        carries a `quick1` — `quick_id_n` of the name with one
        argument — the handler's `N >= 2` guard is gone, and
        `flf_quick::<1>` reads `e.quick1` and answers with `quick_eval`
        on `&*ps[0]`. (N=0 needs no case: the dispatch table maps only
        `FRAMELESS_ICALL_1..3`.) The responders are the seven
        one-argument frameless names `quick_id_n` answers — trim,
        ltrim, rtrim, strtoupper, strtolower, dechex, is_numeric
        (`class_exists`, `implode`, `dirname` and `dl_test_frameless`
        get quick1 = 0; the trim/case arms decline a non-string via
        `?`, the `QUICK_FAST` arm declines a reference and then
        delegates to the same `fast_eval` a layer down in
        `zend_icall_direct_ex`). The copy path's quick retry stays at
        N≥2: it re-answers dereferenced reference operands, and a
        one-argument reference operand keeps today's handler path.
        Measured on the per-builtin probe against C 8.5 (the 2 M/200 K
        difference method), per call: `dechex` 313 (C 326),
        `strtoupper` 485 (C 481), `trim` 317 (C 242), `is_numeric` 264
        (C 171) — the trim/`is_numeric` residuals sit inside the
        +74–116 handler-shell band of the bullet above, not new cost.
        The acceptance workload `zend:hash1` (100 K `dechex` results
        used as array keys) 71.6 M down to 45.7 M instructions,
        1.49× of the 48,115,041 goal down to 0.95×; `zend:hash2`
        0.98×; `suite:builtins` 565.7 M down to 546.5 M, still over
        goal from the Strings item. Byte-identical before and after
        across `/usr/bin/php8.5`, `/usr/bin/php` and the new binary on
        the one-argument probe (stdout and stderr), the builtin
        semantics gate IDENTICAL on all three, and the prop-isset
        probes still match their C ground truth.
      - `data(o)` is hoisted to one call per property ladder (2026-12-12):
        `read_property` and `write_property_ex` dereferenced the object
        four times each (the class-of check, the magic-flag check, the
        declared-slot probe) and the `class_of(o)` helper did a fourth;
        `object::data` is a pure type-check plus offset, so the calls
        were hoisted into one `let mut data = object::data(o)` at the top
        of each, with `data` re-derived at the two rebind sites (the lazy
        target of `lazy_object_for`/`lazy_object_for_write`, the hooked
        backing of `lazy_backing`), `cls = &data.class`, and the helper
        signatures narrowed to `&ObjectData` (`plain_property_slot`,
        `reads_through_magic`; `place.rs`'s `plain_prop_concat` updated).
        Cross-checked against `/usr/bin/php` (8.3.6) and `/usr/bin/php8.5`
        (8.5.13): the three prop-isset probes and `dyn_semantic.php` /
        `dynprop_dep.php` byte-identical, the builtin semantics gate
        identical on all three engines. `en_dyn2`/`en_dyn4`
        (`EN::A->dyn = 1;`, `C::K->x = 1;`) differ identically before and
        after — ours raises the runtime dynamic-property error where C
        raises the compile-time "Cannot use temporary expression in write
        context" (the gh10497 family; the rule is not implemented and is
        unrelated to this change). Measured on the dynamic read+write
        bench (2 M iterations, the difference method, startup subtracted):
        2351 down to 2221 instructions an iteration against C 8.5's
        2390 — 0.984x down to 0.929x. The declared-prop `prop_read.php`
        bench is unaffected (83 vs C 82, noise): `FETCH_OBJ_R` on a
        const name hits the prop cache (`prop_cache_read`) and never
        reaches `read_property`.
      - the frameless quick write is a raw write (2026-12-12):
        `flf_quick` wrote its result with a Rust dropping assignment,
        but C's frameless handlers raw-write — `ZVAL_NULL(result)` then
        the handler's write, neither dropping the slot's old value. The
        slot can hold a stale duplicate: a `ZEND_ASSIGN` that consumed a
        temp source leaves the temp's bits in place
        (`zend_copy_to_variable` of `IS_TMP_VAR` is `ZVAL_COPY_VALUE`,
        no clear, no addref), and the compiler reuses the slot across
        statements. The dropping assignment released the block the
        consuming variable still owns, and the variable's own release
        later decremented a freed block's refcount field — the
        free-list link's low half: heap corruption, and on the repro
        (`foreach` over two strings with `strtolower`/`strtoupper` in
        the body) a segfault in the allocator. The write is now a raw
        `ptr::write`, matching C. Verified: the repro runs clean, the
        five probes (`ccE`, `case_conv`, `cc1`–`cc3`) are byte-identical
        against `/usr/bin/php8.5` before and after, the crash sweep is
        clean, and a ~60-shape semantics probe (try/catch,
        `set_error_handler`, the deprecation and warning texts of
        `trim`, `in_array`, `dirname`, `strpos`, `chr`, `ord`) is
        byte-identical on 8.5 and the fixed binary. Two tests pinned
        pre-quick-path routing and are updated to the verified routing
        (quick rows, the direct leaves, the frameless handler, the
        coercion shapes); the trace-fidelity test — C's ground truth for
        the throwing/warning shapes — is unchanged and still passes.
7. (Void: the old interpreter is deleted.)
8. **The JIT:** deleted with the old interpreter (2b, item 31). One on
   C's ops would be a port of `ext/opcache/jit`.

### Smaller

1. **One interpreter** (2b, item 18): the executor, the tape and the JIT
   are deleted (85,143 lines of `php-vm`; the debug `php` 199.6 MB before,
   184.0 MB after). The old compiler, `Op` and `Frame`/`FrameStack` are
   still to go.
2. **Find the 7.7 MB** before adding code: symbol sizes per crate,
   7c264407e against e00d60c0a.
3. **Objects in C's flat layout** (step 5): no `Rc<Class>`, `RefCell` or
   `Box<dyn Any>` in each object.
4. **Memory per page against C:** not measured yet; the measure of
   "smaller" that drives cache misses.
5. **`HashTable` against `zend_array`:** ours 40 bytes, C's 56. Exact
   C makes it bigger; decide whether it is in scope.

### More like C

1. **Opcache caches C's op arrays** (2b, item 16), with `zend_op_array`
   in C's layout (2b, item 25).
2. **Every construct the apps use compiled to C's ops** (2b, A), in the
   order the log of Faster, item 3 gives.
3. **Builtins as C's handlers on the call frame** (2b, items 19-21).
4. **Objects and class entries by pointer** (step 5). On C's ops `new`
   is 1.8x C and the property-heavy suite script 2.2x C.
5. **The old compiler, `Op` and the old frames deleted** (2b, item 18),
   then steps 4, 7 and 6.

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
JIT on, `perf stat` over 20 requests: wall, instructions, cycles, L1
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
| `zval` (16 bytes: `value` 0, `u1.type_info` 8, `u2` 12) | `Value`: the value word at 0, the type byte at 8, `type_flags` 9, `extra` 10, `u2` 12 (`const` asserts in `php-runtime`) | yes | step 1's open defects (see step 1) |
| `Bucket` (`val` 0, `h` 16, `key` 24) | `Bucket`, at C's offsets | yes | |
| `zend_refcounted_h` (refcount, type info) | `count: Cell<u32>`, `gc: Cell<u32>` on `ArrBox`, `RefBox`, the string header | yes | |
| `zend_string` (refcount, flags, hash, len, bytes) | `ZStr`: a tagged word over a 24-byte `zend_string` header, the bytes and a NUL; strings of up to 7 bytes inline in the word | out of scope | inline short strings are ours (C interns them); measured not slower; their missing reference count is step 1's open defect |
| `zend_array` (56 bytes: `gc` 0, `u` 8, `nTableMask` 12, `arData` 16, `nNumUsed` 24, `nNumOfElements` 28, `nTableSize` 32, `nInternalPointer` 36, `nNextFreeElement` 40, `pDestructor` 48) | `HashTable`, 40 bytes | no | not C's fields at C's offsets; no step names it yet |
| `zend_execute_data` (80 bytes) followed by the CVs and temporaries | `ExecuteData`: C's header at C's offsets, the CVs and temporaries after it at `ZEND_CALL_VAR_NUM`, one block per frame on the VM stack | the header and the block: yes | on C's ops the header is the running state; the old executor still keeps `Frame`/`FrameStack` beside it (step 2b) |
| the VM stack (`zend_vm_stack`) | `VmStack`: C's pages, push, free, page cache; a fiber's own stack | yes | |
| `zend_op` (32 bytes) and `zend_vm_execute.h`'s handlers | `ZendOp`, C's 32 bytes at C's offsets; handlers ported from `zend_vm_def.h`, specialised by operand type | the op: yes; the handlers: no | handlers still reach the old protocols (internal calls, prepared calls, callbacks into PHP) and fast paths of our own; the old executor (`Op`, the tape) is not deleted (step 2b) |
| `zend_op_array` | `zend_execute::OpArray`: the block of ops and literals, `last_var`, `T`, the names, `arg_info`, a run-time cache array, and `return_mask`, `scope_ptr`, `cache_epoch`, `closure_data`, `closure_obj` | no | not C's fields or offsets, and fields C does not have; no step names it yet (to decide: step 2b or step 7) |
| `EG(symbol_table)` with `IS_INDIRECT` entries | `VarStore` of the global scope; the main frame's CVs moved into it and back while old-ops code runs | no | two stores, moved between, not one (step 4) |
| `zend_object` (gc, handle, `ce`, handlers, `properties`, `properties_table[]`) | `ObjectData`: handle, `class: Rc<Class>`, inline slots, `dynamic: RefCell<..>`, `internal: RefCell<Box<dyn Any>>`, flags | no | the class a counted `Rc`; no `handlers` pointer; `RefCell`s; freed handles not reused as C reuses them (step 5) |
| `zend_class_entry` | `Class`, held by `Rc`, with `RefCell`/`ResetCell` state | no | counted handles instead of pointers (step 5) |
| `zend_reference` | `RefBox`: count, GC info, value, typed sources, a borrow-state word | no | the borrow-state word (step 6) |
| the run-time cache (one `void*` array per op array, slot offsets in the ops) | on C's ops: one array of words per `OpArray`, cleared once a request; on the old ops: `Code`'s per-kind vectors | no | entries of our own shape (values, markers) where C caches pointers; the old vectors still exist (step 7) |

## The steps: worst first

Each step is one structure, ported whole and exactly. `zval` comes
first: every other structure in scope holds `zval`s, so none of them can
be exactly C's before it is. After it, the order is the excess over C in
a warm WordPress request (instructions, callgrind, ours less C's
equivalent), as measured when this spec was first written.

| # | Area | Structure that becomes C's | Status |
|---|---|---|---|
| 1 | the value, and its release | `zval` with its `u2` word; `i_zval_ptr_dtor` inline; with it `Bucket` | landed (a74b61947); not done: two open defects |
| 2a | calls, returns and dispatch | the completed work listed in section 2a (items 1-36) | complete; the uncommitted part not yet through the gate |
| 2b | calls, returns and dispatch | the 33 items of section 2b (one executor, internal functions, exact counts, ...) | not started as a whole |
| 4 | `global` binds | `EG(symbol_table)` with `IS_INDIRECT` | not started |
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
- **Status: landed (a74b61947), not done.** `Value` is C's 16 bytes: the
  value word at 0, the type byte at 8 (an enum of the codes `IS_UNDEF` to
  `IS_REFERENCE`, whose other byte values make `Option<Value>` 16
  bytes), `type_flags` at 9, `extra` at 10, `u2` at 12; `Bucket` is `val`
  at 0, `h` at 16, `key` at 24 (`const` asserts in `php-runtime`). The
  release is `i_zval_ptr_dtor`'s shape: the `Z_REFCOUNTED_P` test inline
  at every site, the decrement and the last holder's release out of line;
  a copy is `ZVAL_COPY` (the value word and `type_info`, `u2` not copied).
  The trace JIT reads and writes the type at offset 8 with C's codes. Two
  defects keep it open:
  - a string of up to 7 bytes lives inside its handle (`ZStr`'s
    `TAG_INLINE`) with no reference count, where C's `zend_string` is
    always a counted block (only interned strings are not):
    `debug_zval_dump()` of such a string after `$a = [$s]` prints
    `refcount(2)` where C prints 3, and
    `ext/zend_test/tests/consumed_args_ob_start_refcount.phpt` fails (not
    in `phpt-baseline.txt`);
  - `scripts/acceptance.sh` failed on the commit itself:
    `suite:page_render` 901.3 M instructions against C's 620.7 M,
    `zend:hash2` 72.8 M against C's 65.5 M.

### 2. Frame, stack and dispatch: split into 2a and 2b

Step 2 (`zend_execute_data`, `zend_vm_stack`) and the dispatch work on top
of it (`zend_op` and its handlers, formerly step 3) are one deliverable
split in two: **2a** is the work completed now, listed item by item in
its section (commit d7e63caa9 and the completed parts of the uncommitted
working tree); **2b** is the work still to deliver, listed item by item in
its section. Step 3 no longer exists as its own step.

### 2a. The work completed now

Each item below is done and working as of this revision (built, run on
C's ops, exercised by the PHPT directories
named under "Verified"). Nothing outside this list belongs to 2a.

- **Committed (d7e63caa9).**
  1. `ExecuteData`: C's 80-byte `zend_execute_data` header at C's
     offsets (`const` asserts in `crates/php-vm/src/vm_stack.rs`), the
     CVs and temporaries after it at `ZEND_CALL_VAR_NUM`.
  2. `VmStack`: C's `zend_vm_stack` (256 KiB pages with `top`, `end`,
     `prev`; a push that bumps `top` or takes a page of its own,
     `ZEND_CALL_ALLOCATED`; a free that lowers it; 32 freed pages cached);
     `EG(vm_stack)` the thread's current stack; a fiber's own stack.
- **The op (uncommitted).**
  3. `ZendOp` (`crates/php-vm/src/zend_op.rs`): C's 32-byte `zend_op` at
     C's offsets (`const` asserts), C's opcode numbers and operand types
     (`Zend/zend_vm_opcodes.h`), each `znode_op` a 32-bit word (constant:
     byte offset from the op; variable: byte offset from the frame; jump:
     byte offset).
- **The compiler (uncommitted; `crates/php-vm/src/zend_compile.rs`,
  ported from `zend_compile.c`).** Emits C's ops, checked op for op
  against opcache's dump before the optimizer; 30 748 of the 33 687
  scripts a full PHPT run compiles compile whole (`BUZZS_ZEND_OPS_LOG`,
  `BUZZS_ZEND_OPS_WHY`). Compiled:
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
     arrow functions (bodies compiled, `use` by `ZEND_BIND_STATIC`),
     generators (`yield`, `yield from`), `func_get_args`/`func_num_args`/
     `func_get_arg`, `strict_types`.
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
- **`pass_two` (uncommitted; `crates/php-vm/src/zend_opcode.rs`).**
  14. The ops and the 16-byte-aligned literals in one block; operands and
      jumps as byte offsets; `BRK`/`CONT` resolved; commutative operands
      swapped (`SPEC_RULE_COMMUTATIVE`); live ranges
      (`zend_calc_live_ranges`); a generator's `RETURN` as
      `GENERATOR_RETURN`.
- **The executor (uncommitted; `crates/php-vm/src/zend_execute.rs`).**
  15. php-src's TAILCALL VM kind: each handler tail-calls the next
      (`become`, `preserve_none`; `rust-toolchain.toml` pins
      `nightly-2026-11-25`); slow paths as cold handlers on the same op
      (`ZEND_VM_DISPATCH_TO_HELPER`); `SPEC(SMART_BRANCH)` and
      `SPEC(RETVAL)`; handlers generic over operand types.
  16. Handlers for 174 of C's opcodes: `ADD`, `SUB`, `MUL`, `DIV`, `MOD`,
      `POW`, `SL`, `SR`, `BW_*`, `BOOL*`, `CONCAT`, `FAST_CONCAT`,
      `ROPE_*`, `IS_*` comparisons, `SPACESHIP`, `CASE`, `CASE_STRICT`,
      `CAST`, `QM_ASSIGN`, `COPY_TMP`, `ASSIGN*` (all but `ASSIGN_STATIC_PROP_REF`),
      `PRE_/POST_INC/DEC` (all forms), `FETCH_DIM_*` (R, IS, W, RW,
      UNSET, FUNC_ARG), `FETCH_OBJ_*` (same), `FETCH_LIST_R`, `FETCH_R`,
      `FETCH_IS`, `FETCH_THIS`, `FETCH_CLASS`, `FETCH_CLASS_NAME`,
      `FETCH_CLASS_CONSTANT`, `FETCH_CONSTANT`, `FETCH_STATIC_PROP_R`/`_IS`,
      `ISSET_ISEMPTY_*` (CV, DIM_OBJ, PROP_OBJ, STATIC_PROP), `UNSET_*`
      (CV, DIM, OBJ), the `JMP*` family (not `JMP_NULL`), `JMP_SET`, `COALESCE`, `MATCH`,
      `MATCH_ERROR`, `SWITCH_*`, `INIT_*` (FCALL, FCALL_BY_NAME,
      NS_FCALL_BY_NAME, DYNAMIC_CALL, USER_CALL, METHOD_CALL,
      STATIC_METHOD_CALL), `NEW`, `CLONE`, the `SEND_*` family (not
      `SEND_VAR_NO_REF`, `SEND_PLACEHOLDER`), `CHECK_*`,
      `DO_FCALL`, `DO_FCALL_BY_NAME`, `DO_ICALL`, `DO_UCALL`,
      `FRAMELESS_ICALL_1..3`, `RECV*`, `RETURN`, `RETURN_BY_REF`,
      `VERIFY_RETURN_TYPE`, `VERIFY_NEVER_TYPE`, `GENERATOR_*`, `YIELD`,
      `YIELD_FROM`, `FE_*`, `INIT_ARRAY`, `ADD_ARRAY_*`, `IN_ARRAY`,
      `ARRAY_KEY_EXISTS`, `COUNT`, `STRLEN`, `TYPE_CHECK`, `GET_TYPE`,
      `GET_CLASS`, `GET_CALLED_CLASS`, `DEFINED`, `FUNC_*_ARGS`,
      `INSTANCEOF`, `THROW`, `CATCH`, `FAST_CALL`, `FAST_RET`,
      `DISCARD_EXCEPTION`, `BEGIN_/END_SILENCE`, `BIND_*`, `MAKE_REF`,
      `DECLARE_CLASS`, `DECLARE_ANON_CLASS`, `DECLARE_CONST`,
      `DECLARE_LAMBDA_FUNCTION`, `INCLUDE_OR_EVAL`, `ECHO`, `FREE`,
      `NOP`, `OP_DATA`, `ASSERT_CHECK`.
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
      callbacks, fibers, shutdown functions; `CLOSURES_FROM_RUST_ON_ZEND`
      on).
  23. An internal method's call frame holding its `$this` with
      `ZEND_CALL_RELEASE_THIS`, as C's does.
  24. The main script on C's ops attached to the global table
      (`zend_attach_symbol_table`/`zend_detach_symbol_table`), its
      variables moved to the table and back while old-ops code runs
      (interim until step 4).
  25. Interop with the old executor for what 2a does not compile: a
      function or method without C's ops runs on the old frames
      (`Vm::zend_bridges`), internal functions and internal classes'
      methods through the old builtin protocol (`PreparedCall`,
      `Vm::call_pending`), `EG(current_execute_data)` kept right across
      both.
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
      the direct functions; frameless functions' handlers run bare
      through `Args` (`Vm::zend_bare_icall`), their table resolved once;
      inline fast paths for element writes, compound assignment, `DIV`,
      string-and-long concatenation, `JMP_SET`, `QM_ASSIGN`.
- **Fixes in shared code (uncommitted), each matching C.**
  31. The serialize direct function's buffer no longer counted by
      `memory_get_usage()`.
  32. Extra named arguments kept in an internal call's frame until it
      returns (backtraces show them).
  33. A trait's static property never cached (each access deprecated).
  34. `ASSIGN_OBJ_OP` reads its cache slot from its `OP_DATA`.
- **Measured.**
  35. A user call plus its return 140 instructions against C 8.5's 142
      (same script, callgrind, JIT off); a method call 179 against 186; a
      property read and write 126 against 144; an element read and write
      139 against 178.
  36. `BUZZS_ZEND_OPS=1 BUZZS_JIT=0 scripts/acceptance.sh`: 65 of 82
      workloads at or below 1.10x C's count (how many at or below 1.00x
      is not measured); the other 17 are listed in 2b, item 27.
- **Verified.** With C's ops on: `Zend/tests/fibers`,
  `Zend/tests/generators`, `Zend/tests/gc`, `Zend/tests/closures`,
  `ext/standard/tests/assert` on the current tree, and `Zend/tests`,
  `tests`, `ext/standard`, `ext/spl`, `ext/reflection`, `ext/mbstring`
  before the last two fixes (items 26's shutdown and collection order):
  no new failure against the baseline. Not done for 2a: `cargo fmt` (885
  files' diffs pending), `cargo clippy`, `cargo test`, the full PHPT
  suite, `scripts/acceptance.sh` and the WordPress A/B on this tree; the
  stray file `1` at the repository root is not part of it.

### 2b. What 2a does not deliver

- **Done when:** every item below is delivered: C's `zend_execute_data`
  and `zend_op` as the only executor's, every opcode C has a handler of
  ours with C's specialisations, internal functions as C's
  `zend_internal_function` handlers on their call frame, every
  per-operation count C's exact count (a user call plus its return:
  `scripts/percall.sh ucall 'function g($x) { return $x; }'
  'g(1)'`), and the full gate passes.
- **A. Ops not yet compiled to C's ops** (a script, function or
  constant expression containing any of these stops with a fatal error
  naming it and where the compiler refused). The last compile log over
  the full PHPT suite (2026-12-11, before the work of that day) had
  20,064 of the 22,193 tests that run (90.4%) whole on C's ops and 894
  scripts that fell back. Those 894 run one by one on 2026-12-11 after
  that work (a smoke run for the refusal, not the suite): 710 run on C's
  ops and 184 stop, about 113 of them on partial application, 17 on a
  compound assignment, `++`, `??=` or `=&` of a property named by an
  expression (`$o->$p += 1`), 9 on a call's result written through
  (`assert($x)[$k] ??= $v`), 7 on a property of a constant's object
  written (`C::O->p = 1`), 6 on a class constant named by an expression
  (`A::{$n}`), and one or two each on a dozen more. Of 46 one-construct
  scripts, 45 print what C 8.5 prints; the one left is partial
  application. What that work compiled is compiled the smallest way that
  runs, where noted not as C compiles it, and none of it has been run
  against the suite (items 6, 7, 9-11, 13, 14a, 14b: what is marked
  delivered there was checked with a script against C 8.5, and by the
  ten PHPT directories of item 30a).
  1. Delivered: `$$name` (`ZEND_FETCH_*` with `ZEND_FETCH_LOCAL`, on the
     frame's symbol table), `global $$name`.
  2. Delivered: `compact()`, `extract()`, `get_defined_vars()` (the
     frame's symbol table, `zend_rebuild_symbol_table`).
  3. Delivered: `include`/`require` and `eval()` inside a function, the
     frame with the includer's scope and `$this`, and `eval()` from the
     main script. An `eval()`'s top level using `$this`, `self::`,
     `func_get_args()` or `static` runs on the old ops.
  4. Delivered: `isset($GLOBALS['x'])` / `empty(...)`
     (`ZEND_ISSET_ISEMPTY_VAR`), `$GLOBALS[name]` and the auto globals
     written by name.
  5. Delivered: `goto`.
  6. Delivered: the pipe operator `|>` as `zend_compile_pipe` compiles
     it: the operand first, copied to a temporary, then the call with it
     (item 13a).
  7. Delivered: `const X = expr` is `ZEND_DECLARE_CONST`. A value that
     does not fold is compiled to ops and the op takes their result,
     where C keeps the constant AST as the op's literal and evaluates it
     in the handler; the lines are C's (the declaration on the name's
     line, an error of the evaluation on its node's).
     With attributes it is `ZEND_DECLARE_ATTRIBUTED_CONST` and a
     `ZEND_OP_DATA` naming them (their number in the unit's table, which
     the old compiler fills; C's literal is the attributes' table), and
     a constant the op registers has them
     (`zend_constant_add_attributes`).
  8. Delivered: by-reference list elements (`ZEND_FETCH_LIST_W`,
     `zend_propagate_list_refs`), in `foreach` too.
  9. `=&` to a static property: the slot fetched for writing and
     `ZEND_ASSIGN_REF` on it, where C emits
     `ZEND_ASSIGN_STATIC_PROP_REF`.
  10. Delivered: a generator declared by reference yields references
      (`ZEND_YIELD` of a function with `ZEND_ACC_RETURN_REFERENCE`); what
      is no variable is yielded by value with C's notice.
  11. Delivered: a call of a user function, method or closure with
      `#[\Deprecated]` or `#[\NoDiscard]` raises its notice before the
      call (`zend_deprecated_function`, `zend_nodiscard_function`); such a
      callee is called by `ZEND_DO_FCALL` or `ZEND_DO_FCALL_BY_NAME`,
      never `ZEND_DO_UCALL` (`zend_get_call_op`), and its flags are on
      the op array (`fn_flags`).
  12. Delivered: partial application (`f(?, 1)`, `f(b: ?)`, `f(1, ...)`)
      on C's ops. Every call form compiles to its sends,
      `ZEND_SEND_PLACEHOLDER` for each `?` and `ZEND_CALLABLE_CONVERT_PARTIAL`
      where the call would be (`zend_compile_args_ex`'s `is_call_partial`,
      `zend_compile_call_partial`, the PFA's name and `named_positions`
      literals, two cache slots and the `ZEND_PARTIAL_*` flags), constant
      expressions included (a static method's `INIT_STATIC_METHOD_CALL`
      carries `CONST_EXPR_FCC` OR'ed with its count). The op hands the
      pending call to `Vm::zend_partial_create` (`pfa.rs`, all of
      `zend_partial.c`): the arguments' check, the parameters' order and
      required count, `zp_assign_names`, then the closure php-src builds as
      an AST, rendered as that AST's source (types fully qualified,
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
      their type check. Zend/tests/partial_application: 136 of 138 (debug
      build); `const_arg_opt` needs C's inlining of a literal-returning
      call (`f(g(), ?)`), and `map_ptr_last` exceeds the memory limit
      compiling 4096 functions in a forked child (not PFA's).
  13. Delivered: generator closures run on C's ops, and a generator
      destroyed before it ends runs the `finally` around the yield it is
      suspended at, then the enclosing ones, and nothing else
      (`zend_generator_dtor_storage`: the frame resumed at the `finally`
      with `ZEND_GENERATOR_FORCED_CLOSE`, `ZEND_FAST_RET` going on to the
      enclosing ones with no exception and leaving the frame).
  14. Delivered: `ZEND_JMP_FRAMELESS`, trait methods, `assert()` in a
      namespace, `Cls::$name()`, static properties and `$this` as
      containers written through, `instanceof` an expression.
  13a. Delivered (2026-12-11), each ported from C after its tests were
      found failing: a closure in a constant expression
      (`zend_compile_const_expr_closure`, `ZEND_AST_OP_ARRAY`); a class
      constant named by an expression (`A::{$n}`:
      `ZEND_FETCH_CLASS_CONSTANT` with a name that is no literal); the
      pipe operator as `zend_compile_pipe` compiles it (the operand
      first, as a compiled node; item 6 is closed by it); a constant
      expression's rules where they differ from the op's: the executed
      location is the expression's (`EG(filename_override)`), a trace
      shows `[constant expression]()` instead of a frame, a class
      constant fetched from one is marked while it is evaluated and named
      as written (`zend_get_class_constant_ex`), and a first-class
      callable of a static method is resolved without `__callStatic`
      and checked against the evaluating class
      (`zend_ast_evaluate`'s `ZEND_AST_STATIC_CALL`; the op carries a mark
      of ours for it, `CONST_EXPR_FCC`).
  14a. Delivered: `ZEND_CALLABLE_CONVERT` (a first-class callable
      `f(...)`: the call's `INIT` op, then the conversion of its frame,
      `zend_closure_from_frame`; a function called by name has one closure
      a request, `EG(callable_convert_cache)`, remembered at the site).
      The other opcodes without a handler: `DECLARE_CLASS_DELAYED`,
      `ASSIGN_STATIC_PROP_REF`
      (item 9), `CALL_TRAMPOLINE` (a trampoline's call runs the magic
      method on C's ops through `Vm::call_pending_ex`, not this op),
      `CHECK_VAR`, `TYPE_ASSERT`, `FRAMELESS_ICALL_0`,
      `EXT_STMT`/`EXT_FCALL_BEGIN`/`EXT_FCALL_END`/`EXT_NOP` (debuggers),
      `USER_OPCODE`; and `ASSIGN_OBJ_OP`, the `*_INC_OBJ`/`*_DEC_OBJ` ops
      and `ASSIGN_OBJ_REF` with a property name that is not a literal,
      `FETCH_CLASS_CONSTANT` with a constant name that is not one.
  14b. Delivered on 2026-12-11, each with a script against C 8.5 and
      none against the suite: nullsafe `?->` (`ZEND_JMP_NULL`,
      `zend_short_circuiting_commit`); property hooks (each hook's body
      the method it is, `ZEND_INIT_PARENT_PROPERTY_HOOK_CALL`; a hook
      declared in a trait runs in the scope of the class using it);
      `declare(ticks=N)` (`ZEND_TICKS` after each statement and each item
      of an `echo`, `global`, `static` or `unset` list, the tick functions
      run by `php_run_ticks`); `isset($this)`;
      `unset(A::$p)`; `A::${expr}`; `@$var`; `__halt_compiler()` and
      `__COMPILER_HALT_OFFSET__`; `${var}` in strings; `$this` where it
      is not guaranteed; named arguments in a call a builtin makes; a
      static variable at file scope; a literal callee (`'f'()`: the
      function by name, as C compiles it; `'C::m'()` is resolved by
      `ZEND_INIT_DYNAMIC_CALL` where C emits
      `ZEND_INIT_STATIC_METHOD_CALL`); `&A::$p` as a reference's source; return types that are intersections, DNF
      types or `static`; `goto` and `return` by reference with a
      `finally`; a value that is no variable to a parameter taken by
      reference; a method call on a literal; `f($a[])`; `self::class`,
      `parent::class` and `static::class` where the scope is not known
      at compile time.
- **B. C's ops are not the only executor:**
  15. Delivered: there is no old executor. `Vm::execute` is the fatal
      error for what did not compile to C's ops: a script, method,
      included file, `eval()`'d code or constant expression, named with
      the compiler's refusal; `BUZZS_OLD_OPS` and `BUZZS_ZEND_OPS` are
      gone. The old compiler still compiles every file first
      (declarations, compile-time errors, constant expressions), without
      its optimizer.
  16. Delivered: opcache keeps C's op arrays, in every form it hands a
      script back (Faster, item 2); a script that does not compile whole
      is a fatal error (item 15).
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
      `prev_observed_frame` in C), one per fiber context; internal
      functions are still observed through their old frames.
  18. Delivered in part (2026-12-11): `Vm::run`, the tape, the trace JIT,
      the frame-local fast paths, the old ops' run-time cache, partial
      application's run time and what only they used are deleted, with
      their unit tests: 85,143 lines of `php-vm`. Still to go: the old
      compiler and `Op` (the front end; its ops are compiled and never
      run), `Frame`, `FrameStack`, the frame pool and `FrameSlots`
      (builtins' frames, items 19-20).
- **C. Internal functions are not C's:**
  19. Builtins take our `Args` protocol, not C's handler on the call frame
      (`zend_internal_function` with ZPP reading `ZEND_CALL_ARG`): every
      builtin entry point in C's shape.
  20. A `ZEND_DO_ICALL` builtin still pushes an old `Frame`; about 60
      reads of the old frames outside the old executor (the name in
      diagnostics, caller lookups) depend on it.
  21. Internal-class methods, and calls the compiler cannot bind, go
      through a `PreparedCall` record and `Vm::call_pending`, not C's call
      path.
- **D. Callbacks into PHP from Rust:**
  22. Closures called from builtins, fibers and shutdown functions on
      C's ops: on disk in 2a with `Zend/tests/fibers/destructors_012` and
      `ext/standard/tests/assert/gh22671` passing; the broad PHPT run
      over it is still to be completed.
- **E. Our own mechanisms replaced by C's design:**
  23. The constant and class-constant caches hold the value's words; C
      holds a pointer to the constant (our constant table can move
      values: it changes too).
  24. The static-property cache holds a marker word, not C's pointers.
  25. `OpArray` has fields C's `zend_op_array` lacks (`return_mask`,
      `scope_ptr`, `cache_epoch`, `closure_data`, `closure_obj`); a
      closure finds its object through `closure_obj` where C uses
      `ZEND_CLOSURE_OBJECT`'s offset.
  26. Internal calls answered by `fast_eval`, the quick evaluations and
      the direct functions, and frameless functions run bare through
      `Args` (`Vm::zend_bare_icall`), instead of C's frameless handlers.
- **F. Counts and the gate** (none of 27-30 was run after items 15 and
  18: the suite, the Rust tests, `acceptance.sh` and the apps are all to
  be run on the one interpreter; the last full PHPT run, before the old
  executor was turned off, had 5 failures from 2026-12-10's commits:
  `Zend/tests/bug30820`, `Zend/tests/function_arguments/gh20435_2`,
  `ext/soap/tests/gh15711`, and timeouts in
  `Zend/tests/dynamic_properties/dynamic_prop_deprecation` and
  `tests/classes/clone_006`):
  27. Every workload at or below C's count (the workloads that had the
      trace JIT run without it now; not measured).
  28. The full PHPT suite on C's ops: no new failure.
  29. `scripts/acceptance.sh`: no new failure.
  30. The warm WordPress A/B against the previous master and C 8.5: no
      slower than the previous master.
  30a. Run on the one interpreter (2026-12-11), on their own: the ten
      PHPT directories nearest that day's work,
      `Zend/tests/{attributes,closures,constants,declare,fibers,first_class_callable,generators,pipe_operator,try}`
      and `ext/zend_test/tests`: all 1,151 tests that run pass (two more
      are out of scope, one skips). php-src's 63 observer tests all pass.
      Nine more directories run with them, 1,831 tests:
      `Zend/tests/{property_hooks,return_types,traits}` pass whole; in
      `Zend/tests/{coalesce,functions,lsb,magic_methods,type_declarations}`
      and `ext/reflection/tests` 16 fail, every one of them passing on
      4 December:
      - references to typed static properties accept a value of the
        wrong type: `Foo::$i = &expr` (`ZEND_ASSIGN_STATIC_PROP_REF`) is
        not ported, and `$x =& Foo::$i` does not give the reference the
        property's type (`ZEND_FETCH_REF` in
        `zend_fetch_static_property_address`)
        (`type_declarations/typed_properties_068`, `_069`, `_079`,
        `_082`, `_102`; `ext/reflection/tests/ReflectionProperty_typed_static`,
        `ReflectionClass_setStaticPropertyValue_003`);
      - a property named by an expression is refused as the target of a
        reference assignment (`$o->{$k} = &$v`: `typed_properties_076`,
        `_093`, `magic_methods/bug80037`), of a compound assignment
        (`$this->$v /= 0`: `magic_methods/bug76667`) and of `++`/`--`
        (`$t->$x--`: `typed_properties_086`);
      - `foreach ($this as $k => &$v)` is refused
        (`typed_properties_045`); so is a static call on a class given
        by a constant expression (`(self::class)::test()`:
        `lsb/lsb_021`);
      - a static property named by a variable has no handler as the
        target of `??=` (`Test::$$name ??= v`:
        `coalesce/assign_coalesce_001`);
      - `array_map()` of a first-class callable is not compiled to a
        loop (`zend_compile_func_array_map`), so a trace still has
        `array_map()`'s frame
        (`functions/zend_call_function_deprecated_frame`).
      The rest of the suite has not been run on the one interpreter.
- **G. The owner's decision:**
  31. Decided: the trace JIT is deleted with the old executor (18).
- **H. Carried from step 1 (landed, reopened):**
  32. Strings of up to 7 bytes have no reference count:
      `debug_zval_dump` differs from C and
      `ext/zend_test/tests/consumed_args_ob_start_refcount.phpt` fails.
  33. `scripts/acceptance.sh` failed on step 1's commit.
- **Status: not started as a whole;** item 22 is on disk (see 2a).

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
- **Status: not started.**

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
  its slot offset, each entry what C stores there; the old ops' per-kind
  vectors (`fcall_cache`, `class_cache`, `rt_cache`, `prop_cache`,
  `method_cache`, `global_binds`) are deleted.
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

The pages on the new interpreter: with opcache on, as the apps run, every
page runs on the old one (TODO, "Why this work continues", item 2).
`APPS_OURS_SETTINGS` gives our server extra arguments (in the apps table
and in the profile), and `BUZZS_ZEND_OPS_LOG` makes our server write one
line per file it compiles: `whole`, or the line and the construct it
refused:

```sh
APPS_OURS_SETTINGS='-d opcache.enable=0' BUZZS_ZEND_OPS_LOG=target/timing-apps/zops.log \
    python3 perf/bench/timing.py --profile-only target/release/php
```
