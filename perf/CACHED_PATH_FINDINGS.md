# Why a repeat WordPress request costs 3.7x C, and what closes it

Measured 2026-12-03 on `master`. Instruction counts from callgrind, which
counts instructions whatever the load on the box. Times are the fastest of
several warm requests, pinned to one core. Commands are in "How measured" at
the end.

## The numbers

| WordPress home, warm repeat request | C 8.5 | ours | ratio |
|---|---|---|---|
| JIT off on both (C `opcache.jit=disable`, ours `BUZZS_JIT=0`) | 41 ms | 147 ms | 3.6 |
| JIT on on both (C `opcache.jit=tracing`, 64M buffer) | 40 ms | 152 ms | 3.8 |
| instructions, one request, JIT on | 235 M | 773 M | 3.3 |

Neither JIT helps WordPress: it runs thousands of different functions a
few times each per request, so very little gets hot enough to compile.
The apps gap is therefore our interpreter against C's interpreter.

Apps table, last clean run (all four configurations, every page answered
as C's): uncached 2.71x, cached 4.06x with the JIT on both sides.

## The handover's five questions, answered by measurement

1. **Is the compiled script decoded once per VM or on every request?**
   Once. A thread keeps its compiled units (`Rc<CompiledUnit>`) in the
   opcache extension by script; a hit reuses the unit, and nothing is
   re-decoded. A file-cache image is decoded only on the first load into a
   VM. Timestamps are re-checked only when `revalidate_freq` has passed.
   Each hit calls `CompiledUnit::clear_runtime_caches()`: measured at
   about 2 ms for 498 calls in one request, so cheap.
2. **What `include.rs`'s `CachedScript` (9df09b6b) holds.** The unit plus
   the file's mtime and size; a hit costs one `stat`, `install_cached_unit`
   and `declare_hoisted`. Used only when opcache is off. It did not clear
   the run-time caches: request 2 saw request 1's classes (with opcache
   off, WordPress answered 500 from the second request on). Fixed in
   5fa48055, with a regression test.
3. **What `php-server` redoes per request.** The VM is reused:
   `run_request`, then `ini_deactivate`, `request_reset`, memory
   collection, and the preload installed again. The request's functions
   and classes are dropped and the run-time caches cleared on each opcache
   hit. The tape (lowered code) and the JIT traces are kept.
4. **Where the opcache hit is decided.** In `php-ext-opcache`'s
   precompiled and compile hooks, for the main script and for includes.
   `php-server` and `php -S` are web SAPIs: `opcache.enable` turns opcache
   on for them, whatever `opcache.enable_cli` says. The VM's own include
   cache is used only when opcache is off.
5. **The suspects, ranked.**

   | suspect | measured effect |
   |---|---|
   | per-VM decode of the compiled script | none: not happening |
   | per-request recompile of the root script | none: not happening |
   | tape plans rebuilt per request | none: keeping them made no difference |
   | run-time caches refilled per request | none: skipping the clear on every opcache hit (a throwaway switch) served the same page in 175 ms against 172 ms with it, best of 7 warm requests. The first-pass cost seen in micro-benchmarks is not the refill |
   | **per-operation interpreter cost** | **the dominant cause:** 773 M against 235 M instructions per request |

## Where the 773 M instructions go

| category | ours | for comparison |
|---|---|---|
| array operations | 188 M | almost all of C's 235 M request |
| interpreter dispatch (`run_tape`, `step_ext`, `run_vm_op`) | 183 M | C's whole `execute_ex` is 51 M |
| calls and returns | 131 M | |
| GC and refcounting | 49 M | |
| strings and memcpy | 43 M | |
| allocation and freeing | 41 M | |
| properties and objects | 38 M | |
| other | 100 M | |

Per operation, JIT off:

| operation | C | ours |
|---|---|---|
| plain user-function call | 142 instructions | 551 instructions |
| entering a built-in with no shortcut (generic path) | about 150-250 | about 1,200 |
| freeing a small block | about 10-15 | about 60 |

A line-level profile of the plain call shows about 100 lines of 5 to 20
instructions each, with no single line worth more than 20 instructions:
`Option` matches, bounds checks, plan-slot borrows, the observer and depth
checks, the frame's slot set-up (`cv_ptr`, `tmp_ptr`), and the return-type
check. That is the shape of the design, not a bug to patch.

## What reaching 1.10x needs

A redesign of the interpreter's hot structures, in this order (each step
measured with callgrind and `scripts/acceptance.sh`, with PHPT after each):

1. **Frames.** A flat frame with compiled variables and temporaries at
   fixed offsets from one base pointer, not pointer-and-length slices
   behind `Option`s. Target: plain call plus return at 200 instructions or
   less (from 551).
2. **Built-in entry.** Handlers read their arguments in the call frame,
   as C's do, instead of copies in a separate `Args` buffer. A call site
   remembers after its first call that no shortcut applies. Target: the
   generic entry at 300 instructions or less (from about 1,200).
3. ~~**Run-time caches per request.**~~ Measured after this was written:
   not clearing them at all gains nothing on WordPress (see the suspects
   table), so this step is dropped.
4. **Array fast paths.** Element read, write, `isset` and foreach on
   packed and hash tables, measured against C's per-op counts.
5. **The allocator's free path.** Target: 20 instructions or less per
   small free (from about 60).

Estimate: 3-6 weeks in all.

How much each step can gain is the open question. `REDESIGN-FRAMES.md`
("Stage 3.4/3.5", "Estimate") puts the full frame redesign at -2% to -5%
on the apps, because calls are 15-17% of the instructions; step 3 is
measured at zero. Reaching 1.10x from 3.3x means removing 2/3 of all
instructions, so no single step closes it: the per-op cost of every
category in the table above has to come down to C's level.

## Measured on the way: the harness

- timing.py's suite and ops rows compare our trace JIT against C's bare
  interpreter: C runs with opcache and its JIT off. Like for like on
  Zend's own benchmarks, ours is slower: `bench.php` 609 against 215 ms
  with the JIT off on both, 142 against 88 ms with it on on both.
- Short ops inputs are mostly start-up time (C about 22 ms, ours about
  10 ms), so cheap functions look better there than they are per call.
- The apps table now has with-JIT and no-JIT columns, refuses to measure
  on a port another server holds, and allows one apps run at a time.

## How measured

- Per-call instruction counts: `callgrind` of a loop at N and at 0
  iterations, `(Ir(N) - Ir(0)) / N`, for `/usr/bin/php8.5 -d memory_limit=1G`
  and `target/release/php`, both with `-d opcache.enable_cli=0`.
- One request: `valgrind --tool=callgrind --instr-atstart=no` on the
  server, then `callgrind_control -i on`, one warm request, `-i off`.
- Line level: `cargo build --profile profiling -p php-cli`, then
  `callgrind_annotate --auto=yes`.
