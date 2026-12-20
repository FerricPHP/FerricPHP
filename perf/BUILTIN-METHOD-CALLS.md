# Builtin method calls: design for a C-like call path

buzzs-rust-php-project - design note, 20 Dec 2026 (branch `perf/builtins-1220`).

## Why

A call of a builtin (internal) method from C's ops costs 100-190 ns against
C's 8-25 ns (`target/tmp/meth.php`, taskset -c 2). Plain builtin *functions*
are near C (`zend_icall_direct_ex`). Instructions per `$s->top()` on an
`SplStack` (callgrind, JIT off, after the commits of 20 Dec):

| part | instr/call |
|---|---|
| `InitMethodCallFull` (site cache hit, builds a `PendingCall`) | ~260 |
| `zend_do_fcall_prepared` (unboxes `PreparedCall`, sets `This`, copies args) | ~285 |
| `PendingCall`/`PreparedCall` moves (`memcpy` x3), box, drops | ~150 |
| `call_builtin_method_framed` own (checks, `hargs`, Rc clones) | ~390 |
| old `Frame`: `push_builtin` ~230 + `pop_frames_to` ~200 | ~430 |
| the method itself incl. SPL dispatch | ~400 |
| **total** | **~2,150** (C ~150) |

Two independent costs: the **call protocol** (`PendingCall` -> boxed
`PreparedCall` -> `call_builtin_method_framed`, ~700) and the **old
`Frame`** the handler runs in (~430 plus the arg copies into it).

## How C does it

`INIT_METHOD_CALL` pushes a call frame whose `func` is the
`zend_internal_function` (its `common.scope` set) with `This` in the frame
(`ZEND_CALL_HAS_THIS`); `DO_FCALL` calls `fbc->internal_function.handler`
with that frame as `EG(current_execute_data)`. Nothing else is built.

## Proposed design

### Stage 1 - lean call record (protocol, ~-500 instr/call, low risk)

1. `InternalFunction` gains `scope: Option<Rc<Class>>` (C's
   `common.scope`). A per-`Method` record is made once and cached (as
   `internal_function()` caches one per function; the `Method` owns it or a
   map keyed by the `Method` pointer does).
2. A site-cache hit in `zend_init_method_call_handler` (the tag-2 cache of
   20 Dec) pushes the call frame with that record as `func`, `This` set
   (`HAS_THIS | RELEASE_THIS`), **no `PendingCall`, no `PreparedCall`**.
3. `DO_FCALL` on a `ZEND_INTERNAL_FUNCTION` with `scope` set calls
   `call_builtin_method_framed` with the args read from the frame's slots
   (the handler still runs in an old `Frame`: nothing else changes).
   Anything the fast path declines (named args, coercion, deprecations,
   observers, Generator/Fiber scope) builds the `PendingCall` from the
   frame at that point and takes today's path.
4. Readers of call frames that must learn the new shape (each checked
   against its `PREPARED_CALL` arm):
   - the 21 `PREPARED_CALL` sites: backtraces of unfinished calls
     (`debug_backtrace` inside an argument), `cleanup_unfinished_calls`
     (an exception while sending args), `#[\SensitiveParameter]` arg info
     (`zend_execute.rs` ~23570), `frame_user_this` (an internal method
     frame is skipped, as a running `PreparedCall` with `call: None` is);
   - the 19 `InternalFunction` casts: a method record must read as
     `Class::method` (backtrace `class`/`type` = `->`), not as a function.
   - `frame_scope_ptr` / `frame_called` / `frame_strict`: an internal frame
     falls in the skip arm today; it must stay skipped (this keeps
     `vm.scope()`, `called_scope()`, `caller_scope()` exactly as now).

### Stage 2 - no old `Frame` (~-430 instr/call, the risky part)

Run the handler with the call frame as its only frame, as
`zend_icall_direct_ex` does for functions (`zend_direct_icall_ex` marker,
`Args::borrowed_on_stack` over the slots, `this`/`called`/`func` set on the
stack `Args`). What must then answer from the `ExecuteData` instead of the
top old `Frame`:

- `zend_internal_on_top()` users (9: `errors.rs` x7, `ext.rs`,
  `builtins/classes.rs`): name (`Class::method`), strict types of the
  caller, "called directly from user code", the current arg list for
  traces. Today they read `InternalFunction.builtin.name`: add the scope.
- `builtins/util.rs::builtin_display` (the `Class::method(): Argument #n`
  prefix of ValueError/TypeError) reads `frames.last()` builtin name +
  scope: must fall back to the internal frame's record.
- The 65 `FrameKind::Builtin` sites: ~45 only *skip* builtin frames to find
  user code (unaffected: one frame fewer to skip). The ones that *read*
  the builtin frame: `exceptions.rs` 307-520 (trace building: the entry
  of the running builtin comes from the frame - must come from the
  `ExecuteData` as for functions, `zend_first_old_frame`), `errors.rs`
  240/262/312/373, `zend_builtin_call_is_dynamic`,
  `fsc_forward_called_scope` (`forward_static_call` reads the builtin
  frame's scope), `exceptions::with_scope` (sets the *user* frame's
  scope: unaffected), `fiber.rs` 372/1169 (GC traversal of builtin frame
  args), `observer.rs` (observers: keep stage 2 off while observers run).
- Handlers that call back into PHP (`call_user_func` family, SPL's
  `count()` overrides, `ArrayAccess` methods, destructors run at the end
  of the call: `run_pending_destructors` only when `frames.len() == live+1`
  today) must see the same frame depth semantics; the function path's
  handling (`zend_old_base` arithmetic) is the template.
- Generator/Fiber methods switch stacks inside the handler: excluded, as in
  the stage-0 fast path.

### Not in scope
The SPL dispatcher (`php-ext-spl/src/dispatch.rs`) is separate; its
state-only readers are done (`php_spl::QuickRead`).

## Test plan

- Oracle scripts `target/tmp/r9_oracle.php` (backtraces through builtin
  methods, SPL, DateTime, Exception), `r10` (site-cache edge cases),
  `r13`-`r15` (SPL) must stay byte-identical to `/usr/bin/php8.5`.
- New oracle for stage 1/2: `debug_backtrace()`/`getTraceAsString()` from a
  callback called by a builtin method (`ArrayIterator` + `iterator_apply`,
  `usort` via `ArrayObject::uasort`), an exception thrown while sending the
  args of a builtin method call (`$o->m(throw ...)`), `#[\SensitiveParameter]`,
  `forward_static_call` from a builtin, `func_get_args` absence,
  `strict_types` TypeErrors raised by builtin methods (message prefix and
  "called in" location), `__destruct` running at the end of a builtin call
  and throwing, nested `Closure::fromCallable([$o, 'builtin'])`.
- Gates: php-cli `suite` (same 49 upstream failures), PHPT `Zend/tests`,
  `ext/spl`, `ext/date`, `ext/reflection`, `ext/standard/tests`,
  `ext/intl`, `ext/dom`, `ext/pdo*`, `ext/sqlite3`; `BUZZS_JIT=0` and the
  default; acceptance (`perf/bench/acceptance.py`) for no regressions.

## Expected result

Stage 1: ~2,150 -> ~1,650 instr per builtin method call (-25%);
stage 2: -> ~1,200 (-45% overall), i.e. roughly 100-120 ns -> 55-70 ns for
SPL/DateTime readers. Getting to C's ~150 would also need the SPL
dispatcher and `Args` setup cut; not planned.

## Order of work
Stage 1 first, landed and gated on its own; stage 2 only after it, behind
the same tests. Each stage is one commit series on its own branch.
