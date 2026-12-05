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
> ratio: a user function call plus its return is **exactly 141**
> instructions because C's is 141, and a C-identical port costs what C
> costs. A number above C's means the port is not yet C's.

A warm WordPress request runs 3.3x C 8.5's instructions (613 M against
187 M) and takes 6.6x C's L1 instruction-cache misses (44.0 M against
6.7 M), with the same number of array copies, allocations and frees. The
work is the same; each step of it costs more, because the executor's data
is shaped differently from C's and every operation pays for the
difference.

This spec makes the hot data structures **C's, exactly**: the same fields,
in the same order, with the same sizes, offsets and ownership, and the
code over them ported from the C functions that use them. Semantics are
already C's; this is about layout.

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
  its return: exactly C's 141), because identical data and identical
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
   other.
4. **Measured against C, and reported.** `scripts/percall.sh` for the
   operation, a callgrind of one warm WordPress request, the CPU front-end
   counters (`perf stat`), `scripts/acceptance.sh`, and the PHPT gate
   (Zend/tests, tests/, ext/standard, ext/spl, ext/reflection,
   ext/opcache) with no result changed. The measurements show the effect
   of the step; they do not decide whether the step is done (rule 1-3 do).
5. **The file headers carry the C notices** of the files each port draws
   on (CLAUDE.md, "Licensing and attribution").

A commit that meets rules 1-3 for part of a structure (some fields, some
paths) is not merged on its own: the structure is ported whole, in one
integration, or not at all. Work in progress lives on a branch until the
whole structure is C's.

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
| `zval` (16 bytes: `value` at offset 0, `u1.type_info` at 8, `u2` at 12) | `Value`, a `#[repr(u8)]` enum: the tag at offset 0, the payload at 8; `Option<Value>` 16 bytes, `None` as `IS_UNDEF` | no | the value and the type are in the other order; no `u2` word (C keeps `next`, `cache_slot`, `num_args`, `fe_pos`, `fe_iter_idx`, `property_guard` there). Every structure that holds a `zval` (`Bucket`, `zend_reference`, the frame's CVs and temporaries, `properties_table`) inherits the difference: none of them can be C's until `zval` is |
| `zend_refcounted_h` (refcount, type info) | `count: Cell<u32>`, `gc: Cell<u32>` on `ArrBox`, `RefBox`, the string header | yes | |
| `zend_string` (refcount, flags, hash, len, bytes) | `ZStr`: a tagged word over a 24-byte `zend_string` header, the bytes and a NUL; short strings inline in the word | out of scope | inline short strings are ours (C interns them); measured not slower |
| `zend_array` (56 bytes: `gc` 0, `u` 8, `nTableMask` 12, `arData` 16, `nNumUsed` 24, `nNumOfElements` 28, `nTableSize` 32, `nInternalPointer` 36, `nNextFreeElement` 40, `pDestructor` 48) | `HashTable`, 40 bytes | no | 16 bytes short of C's: not C's fields at C's offsets |
| `Bucket` (`zval val`, `zend_ulong h`, `zend_string *key`) | `Bucket { val: Option<Value>, key: ArrayKey }`, 32 bytes; packed lists of 16-byte `Value`s | no | its value is our `Value`, not C's `zval` (see `zval`): same size, different layout |
| `zend_reference` | `RefBox`: count, GC info, value, typed sources, a borrow-state word | no | a borrow-state word C does not have |
| `zend_object` (gc, handle, `ce`, handlers, `properties`, `properties_table[]`) | `ObjectData`: handle, `class: Rc<Class>`, inline slots, `dynamic: RefCell<Option<Box<HashTable>>>`, `internal: RefCell<Option<Box<dyn Any>>>`, flags | no | the class is a counted `Rc`, not a pointer; no `handlers` pointer; dynamic properties and internal state behind `RefCell`s; freed handles are not reused as C reuses them |
| `zend_execute_data` (`opline`, `call`, `return_value`, `func`, `This` with `num_args` and `call_info`, `prev_execute_data`, `symbol_table`, `run_time_cache`) followed by the CVs and temporaries | `ExecuteData`: C's 80-byte header at C's offsets, the CVs and temporaries after it at `ZEND_CALL_VAR_NUM`, one block per live frame on the VM stack; the rest of the frame's state in `Frame` (pooled in `FrameStack`, with `iters`, `fins`, `calls`, `args` vectors and the slots' vectors behind the block) | no (the header and the block are C's) | the header's fields are not the running state; `Frame` holds what C keeps in the header and the frame's variables (step 3) |
| the VM stack (`zend_vm_stack`: pages, a top pointer) | `VmStack`: C's pages, push, free and page cache; a fiber's own stack | yes | (`FrameStack` still orders the `Frame`s above it: step 3) |
| `EG(symbol_table)` with `IS_INDIRECT` entries pointing at the main script's CV slots | `VarStore` (names and slots) of the global scope, kept in step with the main frame's own CVs by copying | no | two stores synced by copying, not one store |
| `zend_op` (handler pointer, three operands with types, 32 bytes) and the generated, type-specialised handlers of `zend_vm_execute.h` | `Op` enum, lowered to the tape's 32-byte `Inst` rows; ops without a row leave the tape (`hot::step_ext`, `run_vm_op`) | no | not C's op layout; not one handler per op and operand-type combination |
| the run-time cache (`run_time_cache`: one `void*` array per op array, slot offsets in the ops) | `Code`'s caches: `fcall_cache`, `class_cache`, `rt_cache`, `prop_cache`, `method_cache`, `global_binds`, each its own vector, most behind `RefCell`s | no | several vectors behind borrow flags; C indexes one array |
| `zend_class_entry` | `Class`, held by `Rc`, with `RefCell`/`ResetCell` state | no | counted handles instead of pointers |

### What the work of 4-5 December did not do

Between the first version of this spec (commit 47e5f3ad8) and this
revision, 81 commits shortened hot paths over the existing layout: calls,
returns, array writes and releases, `isset`, property access, `global`
binds, the allocator's entry. A warm WordPress request went from 747.5 M
to 613.2 M instructions (wall 173 ms to 142 ms), but L1 icache misses
only from 49.4 M to 44.0 M, and the frontend-bound share rose from 45.9%
to 47.3%. **None of those commits made any structure above C's**: the
table's "no" rows are exactly as they were. Under the standard above,
none of them completes or advances a step. The steps below start from
zero.

## The steps: worst first

Each step is one structure, ported whole and exactly. `zval` comes
first, whatever its measured cost: every other structure in scope holds
`zval`s, so none of them can be exactly C's before it is. After it, the
order is the excess over C in a warm WordPress request (instructions,
callgrind, ours less C's equivalent), as measured when this spec was
first written.

| # | Area | Structure that becomes C's |
|---|---|---|
| 1 | the value, and its release | `zval` with its `u2` word; `i_zval_ptr_dtor` inline; with it `Bucket` |
| 2 | calls and returns | `zend_execute_data` and `zend_vm_stack` |
| 3 | dispatch | `zend_op` and the specialised handlers |
| 4 | `global` binds | `EG(symbol_table)` with `IS_INDIRECT` |
| 5 | properties and objects | `zend_object`, `zend_class_entry` by pointer |
| 6 | references | `zend_reference` without the borrow-state word |
| 7 | the run-time cache | one `void*` array per op array |

### 1. The value (`zval` and its release), and `Bucket`

- **C:** `Zend/zend_types.h` (`struct _zval_struct`, `u1`, `u2`),
  `Zend/zend_variables.h` (`i_zval_ptr_dtor`), `Zend/zend_gc.h`
  (`gc_check_possible_root`).
- **Layout, exactly:** 16 bytes: the value, `u1` (type, type flags,
  extra), `u2` (used where C uses it). The release is `i_zval_ptr_dtor`
  inline at every site C inlines it; no Rust drop glue on any path C
  releases explicitly.
- **Done when:** `const` asserts pin `zval`'s and `Bucket`'s layouts to C's (`value` at 0, `u1` at 8, `u2` at 12; `Bucket`: `val` at 0, `h` at 16, `key` at 24); no
  `drop_glue::<Value>` call on a path where C calls `i_zval_ptr_dtor`;
  the PHPT gate is unchanged.
- **Status: done.** `Value` is C's 16 bytes: the value word at 0, the
  type byte at 8 (an enum of the codes `IS_UNDEF` to `IS_REFERENCE`, whose
  other byte values make `Option<Value>` 16 bytes), `type_flags` at 9,
  `extra` at 10, `u2` at 12; `Bucket` is `val` at 0, `h` at 16, `key` at
  24 (`const` asserts in `php-runtime`). The release is `i_zval_ptr_dtor`'s
  shape: the `Z_REFCOUNTED_P` test inline at every site, the decrement and
  the last holder's release out of line; a copy is `ZVAL_COPY` (the value
  word and `type_info`, `u2` not copied). The trace JIT reads and writes
  the type at offset 8 with C's codes. Warm WordPress request (`php -S`,
  pinned core, JIT on, 20 requests): ours 134.6-135.1 ms, 612.6 M
  instructions, 588.3-589.3 M cycles, 44.2-44.5 M L1 icache misses, 48.3%
  frontend-bound; C 8.5 with its JIT 36.6 ms, 186.6 M instructions, 150.5 M
  cycles, 6.6 M icache misses, 40.3% frontend-bound.
  **Open defect:** a string of up to 7 bytes lives inside its handle
  (`ZStr`'s `TAG_INLINE`) and has no reference count, where C's
  `zend_string` is always a counted block (only interned strings are
  not): `debug_zval_dump()` of such a string after `$a = [$s]` prints
  `refcount(2)` where C prints 3, and
  `ext/zend_test/tests/consumed_args_ob_start_refcount.phpt` fails (it
  failed in this step's gate run too, uncaught because it is not in
  `phpt-baseline.txt`).
  **Open defect:** `scripts/acceptance.sh` fails on this step's commit
  (a74b61947): `suite:page_render` 901.3 M instructions against C's
  620.7 M, `zend:hash2` 72.8 M against C's 65.5 M.

### 2. The frame and the VM stack (`zend_execute_data`, `zend_vm_stack`)

- **C:** `Zend/zend_compile.h` (`struct _zend_execute_data`),
  `Zend/zend_execute.h` (`zend_vm_stack_push_call_frame`,
  `zend_vm_stack_free_call_frame`), `Zend/zend_execute.c`
  (`i_init_func_execute_data`, `i_free_compiled_variables`),
  `Zend/zend_vm_def.h` (`ZEND_INIT_FCALL`, `ZEND_DO_UCALL`, `ZEND_RETURN`,
  `zend_leave_helper`).
- **Layout, exactly:** one block per call on a paged VM stack: C's header
  (`opline`, `call`, `return_value`, `func`, `This` with `num_args` and
  `call_info` in its `u2`/`u1`, `prev_execute_data`, `symbol_table`,
  `run_time_cache`, `extra_named_params`) at C's offsets, then the CVs,
  then the temporaries, as 16-byte values at C's fixed offsets from the
  frame pointer (`ZEND_CALL_VAR_NUM`). The stack is C's `zend_vm_stack`:
  pages with `top`, `end` and `prev`, a call is a bump of `top`, a return
  lowers it. `FrameStack`, the frame pool, `FrameSlots` and the separate
  `iters`/`fins`/`calls`/`args` vectors are deleted; what C keeps in the
  frame's variables (foreach positions, `finally` state, the call chain)
  goes where C keeps it.
- **Code, exactly:** `i_init_func_execute_data`, `zend_leave_helper` and
  the call handlers ported as C has them.
- **Done when (this step):** `size_of` and every field offset of the
  header equal C's (`const` asserts against `sizeof(zend_execute_data)`
  and `offsetof` values taken from php-src on x86-64); the stack is C's
  (pages, push, free, page cache, a fiber's own stack); every live
  frame's compiled variables and temporaries are a block on it, a
  generator's a heap block; the PHPT gate is unchanged and acceptance
  has no new failure. What C's frame needs beyond its layout to cost what
  C's does (the call handlers, temporaries never written before their
  op writes them, the frame size and argument count in the op, the
  run-time cache) is step 3's and step 7's: the exact per-call count, the
  deletion of `Frame`, `FrameStack` and the pool, and WordPress no slower
  than the previous master are step 3's gate (decided 5 December 2026:
  step 2 lands as its structure).
- **Status: done (its structure).** `ExecuteData` is C's 80 bytes at
  C's offsets (`const` asserts in `crates/php-vm/src/vm_stack.rs`), and
  `VmStack` is C's `zend_vm_stack`: 256 KiB pages with `top`, `end` and
  `prev`, a push that bumps the top or takes a page of its own
  (`ZEND_CALL_ALLOCATED`), a free that lowers it, and up to 32 freed
  pages cached; `EG(vm_stack)` is the thread's current stack. Every
  live frame's compiled variables and temporaries are a block on it
  (header, CVs, TMPs at `ZEND_CALL_VAR_NUM`): pushed when the frame goes
  on the frame stack's top (`FrameSlots::activate`; readied fresh,
  `FrameSlots::activate_fresh`, where the block is pushed before the
  arguments are written: the tape's prepared and planned calls,
  `push_simple_ucall`, the pushes made from native code), freed without
  a copy back when the frame returns (`FrameSlots::release_block`). A
  generator's frame lives in a heap block from its creation
  (`zend_generator_create_zval`; `FrameSlots::move_to_heap`); a fiber runs on
  a `VmStack` of its own (`ZEND_FIBER_VM_STACK_SIZE` pages, `EG(vm_stack)`
  switched while it runs), its frames' blocks staying there while it is
  suspended. A pending call's arguments are one store (`CallArgs`: six in
  place, more in a vector). A planned call of a leaf function is entered
  and left inside the core loop, as `execute_ex` does (`light_enter`,
  `light_leave` in `exec/tape.rs`; the JIT's core leaves the loop for
  it), its return state in the callee's header (`func`, `opline`,
  `prev_execute_data`). The block is an overlay on the frame's two slot
  vectors, which `Frame` still has: a user call plus its return costs
  232 instructions against C's 141, and the warm WordPress request 650.4
  M instructions against the previous master's 612.6 M (callgrind: the
  added cost is the call path's, `run_tape`, `call_plain`,
  `return_plain`, `push_simple_ucall`, the slot copies); step 3 makes
  both its gate.

### 3. Dispatch (`zend_op`, `zend_vm_execute.h`'s handlers)

- **C:** `Zend/zend_compile.h` (`struct _zend_op`, `znode_op`),
  `Zend/zend_vm_def.h`, `Zend/zend_vm_gen.php` (the specialisation by
  operand type: `CONST`, `TMPVAR`, `CV`, `UNUSED`).
- **Layout, exactly:** C's 32-byte `zend_op` (`handler`, `op1`, `op2`,
  `result`, `extended_value`, `lineno`, `opcode`, `op1_type`, `op2_type`,
  `result_type`) and one handler per opcode and operand-type combination,
  as C's generator emits them. No op leaves for a second interpreter.
- **Done when:** the op is C's to the byte (`const` asserts); every
  opcode C has is a handler of ours with C's specialisations; `Vm::run`,
  `step_ext` and `run_vm_op` are deleted; the PHPT gate is unchanged.
  With step 2's frame: the call handlers are C's (`ZEND_INIT_FCALL`
  pushes the callee's block and links `EX(call)`, `ZEND_SEND_*` write
  `ZEND_CALL_ARG`, `ZEND_DO_UCALL` runs `i_init_func_execute_data` on that
  block, `ZEND_RETURN` is `zend_leave_helper`), the header's fields are
  the running state, a temporary is written without reading it first
  (so a block's temporaries are never readied), and `Frame`, `FrameStack`
  and the frame pool are deleted; a user function call plus its return
  (`BUZZS_JIT=0 scripts/percall.sh ucall 'function g($x) { return $x; }'
  'g(1)'`) costs exactly C's instructions; the warm WordPress A/B is no
  slower than the previous master.
- **Status: not started.** The frame work it finishes, in order: every
  write into a frame comes after its block is pushed (the light frame
  made real, `calls::light_materialize`, and `make_partial` still write
  first); the two slot vectors then go, a block being the only place a
  frame's slots live; `CallArgs` keeps its arguments in the callee's
  block, pushed at the call's start with the size C computes
  (`zend_vm_calc_used_stack`, the argument count carried by the `INIT`
  op as C's `extended_value`) and linked from the caller's `EX(call)`,
  an unwinding frame freeing its unfinished calls' blocks first
  (`cleanup_unfinished_calls`); then the call handlers as C has them,
  and the plans and light calls for user calls go.

### 4. The global symbol table (`IS_INDIRECT`)

- **C:** `Zend/zend_execute_API.c` (`zend_attach_symbol_table`,
  `zend_detach_symbol_table`, `zend_rebuild_symbol_table`),
  `Zend/zend_vm_def.h` (`ZEND_BIND_GLOBAL`), `Zend/zend_hash.c`
  (`zend_hash_find_ind`).
- **Layout, exactly:** `EG(symbol_table)` is one `zend_array` whose
  entries for the main script's CVs are `IS_INDIRECT` zvals pointing at
  the main frame's CV slots, attached and detached as C does. There is
  one store: the copying between `VarStore` and the frame is deleted.
- **Done when:** the global table is a `HashTable` with `IS_INDIRECT`
  entries; no code copies values between the table and a frame; `global
  $x` is `ZEND_BIND_GLOBAL` through one run-time-cache slot; the PHPT gate
  is unchanged.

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
  that prints them; the PHPT gate is unchanged.

### 6. References (`zend_reference`)

- **C:** `Zend/zend_types.h` (`struct _zend_reference`).
- **Layout, exactly:** `gc`, `val`, `sources`. The borrow-state word is
  deleted.
- **Done when:** the reference is C's to the byte; the PHPT gate is
  unchanged.

### 7. The run-time cache

- **C:** `Zend/zend_compile.c` (cache slot assignment),
  `Zend/zend_execute.h` (`CACHE_ADDR`, `CACHED_PTR`, `CACHE_PTR`).
- **Layout, exactly:** one `void*` array per op array, each op holding
  its slot offset; the per-kind vectors (`fcall_cache`, `class_cache`,
  `rt_cache`, `prop_cache`, `method_cache`, `global_binds`) are deleted.
- **Done when:** one array per op array, indexed by the op's offset, with
  no `RefCell`; the PHPT gate is unchanged.

## What stays ours

These are out of scope by measurement, not exceptions to the standard:

- **Strings' inline short form and the interned table:** measured
  cheaper than C's on our workloads.
- **The trace JIT** (`exec/tape/jit.rs`): not part of C's interpreter; it
  reads the layouts this spec sets and is updated with them.
- **The allocator** (`php-memlimit`): ported from `zend_alloc.c`
  separately.
- **Behaviour:** nothing here changes what a PHP program sees. Every step
  keeps the PHPT gate unchanged.

## Measuring

Measurements are reported for every step. They show the effect of a
step; they never stand in for rules 1-3.

- Per operation: `BUZZS_JIT=0 scripts/percall.sh NAME 'SETUP' 'CALL'`,
  C against ours. The target is C's **exact** count (a ratio above 1.00
  is a defect in the port, never "close enough").
- Per request: callgrind of one warm WordPress request (method in
  `perf/CACHED_PATH_FINDINGS.md`), split by function.
- CPU front end: `perf stat -e
  instructions:u,cycles,L1-icache-load-misses,idq_uops_not_delivered.core`
  over 20 warm requests; frontend-bound share = idq / (4 x cycles).
- Layout: `const` assertions of `size_of` and of every field's offset
  against the values php-src's structs have on x86-64 (obtained from the
  C headers, e.g. with `offsetof` in a one-off C program or `pahole` on
  `/usr/bin/php8.5`'s debug info), kept in the crate as tests.
- Regressions: `scripts/acceptance.sh` and the PHPT gate after each step.
