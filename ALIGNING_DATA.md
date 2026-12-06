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
   covers equals C's exact count (`BUZZS_JIT=0 scripts/percall.sh`; a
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
C's ops (the default; `BUZZS_ZEND_OPS=0` turns them off), exercised by the PHPT directories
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
  `BUZZS_JIT=0 scripts/percall.sh ucall 'function g($x) { return $x; }'
  'g(1)'`), and the full gate passes.
- **A. Ops not yet compiled to C's ops** (a script containing any of
  these runs on the old executor):
  1. `$$name` (variable variables).
  2. `compact()`, `extract()`, `get_defined_vars()` (the frame's symbol
     table).
  3. `include`/`require`/`eval` inside a function (only from the main
     script now).
  4. `isset($GLOBALS['x'])` / `empty(...)`: `ZEND_ISSET_ISEMPTY_VAR`.
  5. `goto`.
  6. The pipe operator `|>`.
  7. A constant whose value is a constant expression.
  8. By-reference list elements, `[&$a, &$b] = …`: `ZEND_FETCH_LIST_W`.
  9. `=&` to a static property: `ZEND_ASSIGN_STATIC_PROP_REF`.
  10. A by-reference function with a return type; by-reference
      generators.
  11. User functions with `#[\Deprecated]` or `#[\NoDiscard]`.
  12. Partial application (`f(?, 1)`).
  13. Generator closures, and generators with `finally`.
  14. `ZEND_JMP_FRAMELESS` (a namespaced call to a frameless function).
  14a. The other opcodes without a handler: `JMP_NULL` (nullsafe `?->`),
      `CALLABLE_CONVERT`/`CALLABLE_CONVERT_PARTIAL` (first-class callables
      `f(...)`), `DECLARE_FUNCTION` (a function declared at run time),
      `DECLARE_CLASS_DELAYED`, `DECLARE_ATTRIBUTED_CONST`, `TICKS`
      (`declare(ticks)`), `FETCH_GLOBALS` (`$GLOBALS` whole), `FETCH_W`/
      `FETCH_RW`/`FETCH_UNSET`/`FETCH_FUNC_ARG`/`UNSET_VAR` (`$$name`),
      `FETCH_STATIC_PROP_W`/`_RW`/`_UNSET`/`_FUNC_ARG`,
      `UNSET_STATIC_PROP`, `ASSIGN_STATIC_PROP_REF` (`A::$p =& $v`),
      `ISSET_ISEMPTY_THIS`,
      `INIT_PARENT_PROPERTY_HOOK_CALL`, `CALL_TRAMPOLINE`, `CHECK_VAR`,
      `SEPARATE`, `TYPE_ASSERT`, `SEND_VAR_NO_REF`, `SEND_PLACEHOLDER`,
      `FRAMELESS_ICALL_0`, `EXT_STMT`/`EXT_FCALL_BEGIN`/`EXT_FCALL_END`/
      `EXT_NOP` (debuggers), `USER_OPCODE`.
- **B. C's ops are not the only executor:**
  15. A script that does not compile whole to C's ops runs on the old
      executor (C's ops are the default; `BUZZS_ZEND_OPS=0` turns them off).
  16. With opcache on, scripts run on the old ops (opcache caches the old
      unit): opcache caches C's op arrays.
  17. With observers on, scripts run on the old ops.
  18. The old executor is deleted: `Op`, the tape, `Vm::run`, `step_ext`,
      `run_vm_op`, `Frame`, `FrameStack`, the frame pool, `FrameSlots`.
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
- **F. Counts and the gate:**
  27. Every workload at or below C's count (17 of 82 over 1.10x now; the
      count above 1.00x not yet measured).
  28. The full PHPT suite with C's ops as the default: no new failure.
  29. `scripts/acceptance.sh`: no new failure.
  30. The warm WordPress A/B against the previous master and C 8.5: no
      slower than the previous master.
- **G. The owner's decision:**
  31. Whether 2b moves the trace JIT onto C's ops. It runs only on the
      old executor, so deleting that executor (18) removes it otherwise.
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
- **The trace JIT** (`exec/tape/jit.rs`): not part of C's interpreter; it
  reads the layouts this spec sets. Whether it moves onto C's ops in step
  2b is the open question there (item 31).
- **The allocator** (`php-memlimit`): ported from `zend_alloc.c`
  separately.
- **Behaviour:** nothing here changes what a PHP program sees.

## Measuring

Measurements are reported for every step. They show the effect of a
step; they never stand in for rules 1-3.

- Per operation: `BUZZS_JIT=0 scripts/percall.sh NAME 'SETUP' 'CALL'`,
  C against ours. The target is C's **exact** count (a ratio above 1.00
  is a defect in the port, never "close enough").
- Per workload: `scripts/acceptance.sh` (`BUZZS_ZEND_OPS=1` for C's ops),
  each workload's count against C's recorded count; the script's own
  pass mark (1.10x) is not this spec's: above 1.00x is a defect.
- Per request: callgrind of one warm WordPress request (method in
  `perf/CACHED_PATH_FINDINGS.md`), split by function.
- CPU front end: `perf stat -e
  instructions:u,cycles,L1-icache-load-misses,idq_uops_not_delivered.core`
  over 20 warm requests; frontend-bound share = idq / (4 x cycles).
- Layout: `const` assertions of `size_of` and of every field's offset
  against the values `scripts/c_layout.c` measures from php-src's
  headers on x86-64, kept in the crate as tests.
