# Why a repeat WordPress request costs 3.2-4.1x C, and what closes it

Measured 2026-12-04 on `master` at 3cfb0756 (release build, `php -S`).
Instruction counts come
from callgrind, which counts executed instructions whatever the load on
the box. Times are the fastest of 10 warm requests, pinned to one core.
The commands are in "How measured" at the end.

## The numbers

| WordPress home, warm repeat request | C 8.5 | ours | ratio |
|---|---:|---:|---:|
| wall, JIT off on both (C `opcache.jit=disable`, ours `BUZZS_JIT=0`) | 43.4 ms | 162.6 ms | 3.7 |
| wall, JIT on on both (C `opcache.jit=tracing`, 64M buffer) | 36.6 ms | 148.9 ms | 4.1 |
| instructions, one request, JIT off | 234.6 M | 750.7 M | 3.2 |
| instructions, one request, JIT on | 200.3 M | 753.2 M | 3.8 |

C's tracing JIT saves C 15% of its instructions (235 to 200 M); ours saves
nothing on WordPress (751 M off, 753 M on): the page runs thousands of
functions a few times each, and almost no loop gets hot enough to trace.
The gap is our interpreter against C's interpreter.

### The CPU's view (perf stat, 20 warm requests, C JIT off, ours JIT on)

| per request | C | ours | ratio |
|---|---:|---:|---:|
| instructions | 233 M | 754 M | 3.2 |
| cycles | 163 M | 702 M | 4.3 |
| instructions per cycle | 1.43 | 1.07 | |
| L1 instruction-cache misses | 5.5 M | 50.7 M | **9.2** |
| iTLB misses | 24 k | 181 k | 7.4 |
| page faults (whole run of 20) | 1,044 | 227 | |

Two causes multiply: 3.2x the instructions, run at 25% fewer instructions
per cycle. The second comes from code footprint: a request runs through
nine times as many instruction-cache misses as C's. Our hot code is spread
over far more distinct functions and paths (the tape rows, their slow
paths, the specialised `spec::` and `dims::` variants, monomorphised
generics) than C's one `execute_ex` with its handlers. Disk reads and page
faults play no part: the binary is loaded once per server, and ours takes
fewer page faults than C.

## Same work, dearer steps

Call counts from the same callgrind runs show that we do the same amount
of work as C, not more:

| per request | C | ours |
|---|---:|---:|
| array copies (`zend_array_dup` / `HashTable::clone`) | 43,037 | 44,523 |
| allocations (`_emalloc*` / `__rust_alloc`) | about 240 k | 275 k |
| frees (`_efree*` / `__rust_dealloc`) | about 210 k | 249 k |

So no operation is repeated needlessly; each one costs more.

## Where our 753 M instructions go (JIT on)

| category | ours | C, what can be attributed |
|---|---:|---|
| arrays (tables, `dims::`, `foreach`, release) | 202 M | 40 M in `zend_hash_*`/`zend_array_*` (the rest is inline in unnamed handlers) |
| interpreter dispatch (`run_tape`, `step_ext`, `run_vm_op`, `spec::`) | 186 M | 53 M in `execute_ex`; 113 M in handlers the distribution binary leaves unnamed |
| calls and returns | 163 M | inline in the handlers |
| allocation and freeing | 35 M | 15 M |
| strings and memcpy | 26 M | 9 M |
| builtin bodies | 17 M | |
| `global`/`static` binds | 15 M | inline |
| properties and objects | 15 M | 4 M |
| `Value` clone and drop | 11 M | inline |
| other | 82 M | |

The functions that cost most per call (self cost only, this request):

| function | calls | instructions each |
|---|---:|---:|
| `Vm::return_plain` (a user function returns) | 111 k | **300** |
| `calls::call_plain` (a planned user call) | 88 k | 250 |
| `Vm::bind_global_cached` (`global $x`) | 54 k | **167** |
| `spec::write_keys_in` (nested array write) | 71 k | 143 |
| `hot::step_ext` (an op leaving the tape) | 123 k | 96 |
| `tape::run_call` | 127 k | 93 |
| `dims::isset_dim_lean` | 123 k | 66 |
| `__rust_dealloc` | 249 k | 60 (C `_efree` 32, `_efree_56` 17) |
| `__rust_alloc` | 275 k | 48 (C `_emalloc` 43, `_emalloc_56` 27) |
| `gc::release_element` (one array element freed) | 249 k | 33 |

`run_tape`'s own loop is a further 94 M (12.5%).

## Per operation (JIT off, `scripts/percall.sh`)

| operation | C | ours |
|---|---:|---:|
| plain user-function call `g(1)` | 142 | 453 |
| builtin with no shortcut, `gc_enabled()` | 109 | 709 |
| freeing a small block | 17-32 | 60 |

## What closes it

The gap is now two factors: 3.2x the instructions and 1.34x the cycles
per instruction. In the order of what one change can buy:

1. **Returns and calls** (163 M): a return costing 300 instructions of
   its own, more than C's whole call and return (142), is the first thing
   to take apart line by line; then `call_plain` (250).
2. **`global` binds** (167 each, 54 k per WordPress request).
3. **Leaving the tape** (`step_ext`, `run_call`, `run_vm_op`: about 245 k
   exits per request at about 95 each): the ops that leave most
   (`perf/bench/callstats.sh`) get rows.
4. **Array writes and releases**: `write_keys_in` (143 each), the
   per-element release call (33 each, 249 k).
5. **The allocator's free path**: 60 against C's 17-32.
6. **Code footprint**: 9x C's instruction-cache misses. Fewer, denser hot
   paths (one release path, one call path), and cold paths kept out of
   line, raise instructions per cycle on every change above.

## How measured

All against the WordPress install `perf/bench/timing.py --apps` makes
(`target/timing-apps/wordpress`), served by `php -S` with
`timing_apps.SETTINGS` (production values, opcache on), JIT settings as
in the tables. The script is `measure.sh` of this session, steps:

- Wall: `taskset -c 13 php -S`, 3 warm-up requests, then the best
  `curl -w %{time_total}` of 10.
- Instructions: `valgrind --tool=callgrind --smc-check=all
  --instr-atstart=no` on the server, 3 warm-up requests,
  `callgrind_control -i on`, one request, `-i off`. Function costs with
  `callgrind_annotate --inclusive=no`; call counts summed from the
  `calls=` lines of the output file.
- CPU counters: `perf stat -e
  instructions:u,cycles:u,page-faults,L1-icache-load-misses,iTLB-load-misses
  -p <server>` over 20 warm requests.
- Per call: `BUZZS_JIT=0 scripts/percall.sh`.
