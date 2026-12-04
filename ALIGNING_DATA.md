# Aligning our data with C's

A warm WordPress request runs 3.2x C 8.5's instructions (753 M against
235 M, `perf/CACHED_PATH_FINDINGS.md`), with the same number of array
copies, allocations and frees. The work is the same; each step of it costs
more, because the executor's data is shaped differently from C's and every
operation pays for the difference.

This spec makes the hot data structures C's: the same fields, sizes,
offsets and ownership, and the code over them ported from the C functions
that use them. Semantics are already C's; this is about layout.

## The rule

For each structure below:

1. **Fields and layout are C's.** The Rust type has the C struct's fields
   in C's order, with C's sizes. `#[repr(C)]` and `const` asserts of size
   and offsets pin it, as `HashTable` (40 bytes, `zend_array`'s fields)
   and `Bucket` (32 bytes) already do.
2. **Ownership is C's.** Where C holds a raw pointer whose lifetime another
   structure guarantees (a frame's `func`, an object's `ce`), so do we:
   `NonNull`/`*const` with the invariant in a `// SAFETY:` comment, not
   `Rc` clones or `RefCell` borrows. `unsafe` is confined to the
   structure's module and justified there (CLAUDE.md's rule).
3. **The hot code is ported, not reinvented.** The functions that build,
   read and release the structure follow the C function they replace
   (named in a `ref:` line), keeping its order of tests and its fast and
   slow paths, with `php_runtime::hint` where C has
   `EXPECTED()`/`UNEXPECTED()` and `#[cold]` where C has `ZEND_COLD`.
4. **Measured, against C, per step.** `scripts/percall.sh` for the
   operation, a callgrind of one warm WordPress request, the CPU front-end
   counters (`perf stat`), `scripts/acceptance.sh`, and the PHPT gate
   (Zend/tests, tests/, ext/standard, ext/spl, ext/reflection, ext/opcache)
   with no result changed.
5. **The file headers carry the C notices** of the files each port draws
   on (CLAUDE.md, "Licensing and attribution").

## Where each structure stands

| C structure | Ours | Aligned | What differs |
|---|---|---|---|
| `zval` (16 bytes: value, `u1` type info, `u2`) | `Value`, a 16-byte enum; `Option<Value>` 16 bytes, `None` as `IS_UNDEF` | mostly | no `u2` word (C keeps `next`, `cache_slot`, `num_args`, `fe_pos`, `fe_iter_idx`, `property_guard` there); the release is Rust drop glue called out of line (10.9 M instructions a request) instead of C's inline `Z_REFCOUNTED` test and `GC_DELREF` |
| `zend_refcounted_h` (refcount, type info) | `count: Cell<u32>`, `gc: Cell<u32>` on `ArrBox`, `RefBox`, the string header | yes | |
| `zend_string` (refcount, flags, hash, len, bytes) | `ZStr`: a tagged word over a 24-byte `zend_string` header, the bytes and a NUL; short strings inline in the word | yes | inline short strings are ours (C interns them instead) |
| `zend_array` / `Bucket` | `HashTable` (40 bytes, `zend_array`'s fields), `Bucket` (32 bytes), packed lists of 16-byte values | yes | the last release goes through the GC's root bookkeeping (`gc::release_rooted_value`, 261 instructions for a two-element array) before the destroy; C's `zend_array_destroy` is 99 |
| `zend_reference` | `RefBox`: count, GC info, value, typed sources | mostly | a borrow-state word C does not have |
| `zend_object` (gc, handle, `ce`, handlers, `properties`, `properties_table[]`) | `ObjectData`: handle, `class: Rc<Class>`, inline slots, `dynamic: RefCell<Option<Box<HashTable>>>`, `internal: RefCell<Option<Box<dyn Any>>>`, flags | partly | the class is a counted `Rc`, not a pointer; dynamic properties and internal state behind `RefCell`s (a borrow-flag write per access) |
| `zend_execute_data` (`opline`, `call`, `return_value`, `func`, `This` with `num_args` and `call_info`, `prev_execute_data`, `symbol_table`, `run_time_cache`) followed by the CVs and temporaries | `Frame`: 34 fields, slots in separate `Vec`s (`FrameSlots`), `iters`, `fins`, `calls`, `args` vectors, `Rc<RefCell<VarStore>>`, pooled in `FrameStack` | no | the largest gap: a planned call costs 250 instructions, a return 300; C's call and return together 142 |
| the VM stack (`zend_vm_stack`: pages, a top pointer) | `FrameStack`: `Vec<Box<Frame>>` with a reuse pool | no | a call is readying a pooled frame, not a bump of the top pointer |
| `EG(symbol_table)` with `IS_INDIRECT` entries pointing at the main script's CV slots | `VarStore` (names and slots) of the global scope, kept in step with the main frame's own CVs | no | a `global $x` bind proves the two agree with a dozen tests (167 instructions); C binds through one cached slot |
| `zend_op` (handler pointer, three operands with types, 32 bytes) and the generated, type-specialised handlers of `zend_vm_execute.h` | `Op` enum, lowered to the tape's 32-byte `Inst` rows; ops without a row leave the tape (`hot::step_ext`, `run_vm_op`) | partly | about 245,000 tape exits a WordPress request at about 95 instructions each |
| the run-time cache (`run_time_cache`: one `void*` array per op array, slot offsets in the ops) | `Code`'s caches: `fcall_cache`, `class_cache`, `rt_cache`, `prop_cache`, `method_cache`, each a `RefCell<Vec<_>>` | partly | five separate vectors behind borrow flags; C indexes one array |
| `zend_class_entry` | `Class`, held by `Rc`, with `RefCell`/`ResetCell` state | partly | counted handles instead of pointers |

The value layer (`php-runtime`: strings, arrays, buckets, references) is
C's already. The executor layer (`php-vm`: frames, the stack, the symbol
table, dispatch, the run-time cache) is not, and that is where the
instructions go: calls and returns 163 M, dispatch 186 M, of 753 M.

## The steps, in order of payoff

Each step lists the C it ports, the target layout, and when it is done.

### 1. The frame and the VM stack (`zend_execute_data`, `zend_vm_stack`)

- **C:** `Zend/zend_compile.h` (`struct _zend_execute_data`),
  `Zend/zend_execute.h` (`zend_vm_stack_push_call_frame`,
  `zend_vm_stack_free_call_frame`), `Zend/zend_execute.c`
  (`i_init_func_execute_data`, `i_free_compiled_variables`),
  `Zend/zend_vm_def.h` (`ZEND_INIT_FCALL`, `ZEND_DO_UCALL`, `ZEND_RETURN`,
  `zend_leave_helper`).
- **Layout:** one block per call on a paged VM stack: a header with C's
  fields (`opline`, `call`, `return_value`, `func`, `This` with
  `num_args` and `call_info`, `prev_execute_data`, `symbol_table`,
  `run_time_cache`), then the CVs, then the temporaries, as 16-byte
  values at fixed offsets from the frame pointer. What C keeps elsewhere
  (named-argument tables, the generator, extra arguments) stays behind
  one pointer allocated when used. `perf/REDESIGN-FRAMES.md`, "Stage
  3.4/3.5", has the block layout and the stack's method mapping.
- **Calls and returns:** `i_init_func_execute_data` and
  `zend_leave_helper` as C has them: the caller's result address stored
  at the call, one `call_info` word tested at the return, the CVs freed
  in one loop, no loop over temporaries (the compiler frees them, as
  C's does), the frame popped by lowering the stack top.
- **Done when:** a plain call and return within 1.10x C's 142
  instructions (`percall.sh`), and WordPress's calls and returns within
  1.10x of C's share of a request.

### 2. Releasing a value (`i_zval_ptr_dtor`, `zend_array_destroy`)

- **C:** `Zend/zend_variables.h` (`i_zval_ptr_dtor`), `Zend/zend_hash.c`
  (`zend_array_destroy`), `Zend/zend_gc.h` (`gc_check_possible_root`).
- **Layout:** the release inline at the call site: a refcounted test, the
  decrement, then the destroy (out of line, cold) at zero or the
  possible-root check otherwise. The destroy walks and frees the table
  without the root bookkeeping C does not do there.
- **Done when:** no out-of-line drop-glue call on the hot paths, and
  freeing a small array within 1.10x C's 99 instructions.

### 3. The global symbol table (`IS_INDIRECT`)

- **C:** `Zend/zend_execute_API.c` (`zend_attach_symbol_table`,
  `zend_detach_symbol_table`), `Zend/zend_vm_def.h` (`ZEND_BIND_GLOBAL`,
  `ZEND_FETCH_R` of a global).
- **Layout:** the global table's entries for the main script's
  variables are indirect slots pointing at the main frame's CVs, so the
  two are one store; `global $x` binds through the cached bucket.
- **Done when:** a `global $x` bind within 1.10x C's instructions, and
  the main-frame synchronisation code (`attach_globals_symbol_table`'s
  copies, `global_main_cv`, `bind_global_cached`'s checks) is gone.

### 4. Ops that leave the tape (`zend_vm_execute.h`'s specialised handlers)

- **C:** the handlers in `Zend/zend_vm_def.h` for the ops
  `perf/bench/callstats.sh` lists as leaving the tape most (on WordPress:
  `Send`/`InitFCall`, about 71,000 a request, then nested
  `isset`/`unset`/`Fetch`/`Assign`).
- **Layout:** a row per op and operand-type combination, as C's
  specialiser generates (`CONST`, `TMP`, `CV`), with the handler's fast
  path in the row and its slow path cold.
- **Done when:** fewer than 10,000 tape exits a WordPress request.

### 5. The run-time cache (`run_time_cache`)

- **C:** `Zend/zend_compile.c` (cache-slot allocation),
  `Zend/zend_execute.h` (`CACHE_ADDR`, `CACHED_PTR`, `CACHE_PTR`).
- **Layout:** one array of pointer-sized slots per op array, slot offsets
  stored in the ops at compile time; no `RefCell`.
- **Done when:** every cache read is one indexed load, and `Code` holds
  one cache array instead of five vectors.

### 6. Objects and classes (`zend_object`, `zend_class_entry`)

- **C:** `Zend/zend_types.h` (`struct _zend_object`),
  `Zend/zend_objects.c`, `Zend/zend_object_handlers.c`
  (`zend_std_read_property`, `zend_std_write_property`).
- **Layout:** the class as a pointer the class table keeps alive (not an
  `Rc` counted per object), dynamic properties as a plain table pointer,
  internal state through C's offset convention (`XtOffsetOf`) instead of
  a `RefCell<Box<dyn Any>>`.
- **Done when:** a declared-property read and write within 1.10x C's
  instructions (`percall.sh`).

### 7. The `zval` `u2` word

- **C:** `Zend/zend_types.h` (`struct _zval_struct`, `u2`).
- **Layout:** `Value` keeps its 16 bytes; the spare bytes of its tag word
  carry what C keeps in `u2` (`fe_pos`, `num_args`, `cache_slot`), where
  that saves a side table.
- **Done when:** `foreach` positions and argument counts are read from
  the value or frame slot as C reads them, with no side table.

## What stays ours

- **Strings' inline short form and the interned table:** already measured
  cheaper than C's on our workloads.
- **The trace JIT** (`exec/tape/jit.rs`): not part of C's interpreter; it
  follows the frame and slot layout this spec sets.
- **The allocator** (`php-memlimit`): ported from `zend_alloc.c`
  separately; step 2 uses it as it is.
- **Behaviour:** nothing here changes what a PHP program sees. Every step
  keeps the PHPT gate unchanged.

## Measuring

- Per operation: `BUZZS_JIT=0 scripts/percall.sh NAME 'SETUP' 'CALL'`,
  C against ours.
- Per request: callgrind of one warm WordPress request (method in
  `perf/CACHED_PATH_FINDINGS.md`), split by function.
- CPU front end: `perf stat -e
  instructions:u,cycles,L1-icache-load-misses,idq_uops_not_delivered.core`
  over 20 warm requests; frontend-bound share = idq / (4 x cycles).
- Regressions: `scripts/acceptance.sh` and the PHPT gate after each step.
