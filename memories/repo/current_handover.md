# CURRENT HANDOVER — read first if continuing this work

12 Dec 2026. HEAD `22776126a` on master, 172 commits ahead of `davidbuzz/master`
(**never push**). The uncommitted bundle described below is committed as of this
writing; everything after it is backlog.

## Where we are
- Branch `master`, no push ever.
- **Committed this session** (the 11-file bundle on top of `22776126a`):
  - `str_repeat` memory-limit parity: bare builtin (`crates/php-vm/src/
    builtins/string.rs`) mirrors C's `zend_string_safe_falloc` shape —
    `try_reserve(len * times + 32, aligned to 8)` refused *before* building,
    `take()` to swallow the recorded violation so the post-call poll does not
    raise it twice, then one in-place allocation via `ZStr::fill_exact`
    (`php-runtime/src/string.rs`, new `fill_rest` for the 1-byte memset path);
    result carries the input's valid-UTF-8 flag (`ZSTR_COPY_CONCAT_PROPERTIES`).
    Leaf (`direct/misc.rs`) declines >256 bytes. `times < 0` → `vm.std_err`.
  - `times == 1` shortcuts REMOVED everywhere (leaf + builtin): C 8.5 always
    allocates; handing the input back would keep an interned one interned.
  - `htmlspecialchars`/`htmlentities` always allocate: C 8.5
    `php_escape_html_entities_ex` is `zend_string_alloc(maxlen, 0)` even when
    nothing is escaped. Three sites build copies (`ZStr::new(input.as_bytes())`):
    bare builtin, leaf (`direct/extra.rs`), ext (`php-ext-stdstr/src/html.rs
    ::finish_escaped`). `htmlspecialchars_decode` keeps its `s.clone()` fast
    path (C has the `memchr('&')` → `zend_string_copy` path).
  - `native_stack_exhausted_cached()` (`exec.rs`): read-only cached check for
    frameless call sites + adoption of the real 8 MiB stack size for the
    default (explicit 0 stays 0).
  - `json_encode` leaf declines array args unless the cached stack state says
    it is not exhausted (C's `php_json_check_stack_limit()` runs before any
    array encode, empty included).
  - php-ext-json test isolation: `php_memlimit::attach_thread()` at the top of
    `run()`/`run_configured()` (per-thread pool allocator; a thread that never
    attached shares the process GLOBAL one) so memory-limit tests do not
    contaminate each other when mounted beside the suite. Comment updated:
    under 8M `str_repeat`'s own reservation fails first, php8.5 reports
    9441280 under both 8M and 16M.
  - Test updates: `string_semantics.rs` (`bare_string_adapters_rebuild_
    unchanged_results`, `repeat_one_is_a_new_string_and_zero_and_empty_are_
    interned_but_negative_counts_fail` — first line `refcount(1)`),
    `php-ext-stdstr/tests/script.rs` (`unchanged_htmlspecialchars_builds_a_
    new_string` refcount(2) ×3, `htmlspecialchars_verbatim_prefix` refcount(2)
    pin — C 8.5 oracle: fresh block + sent arg slot; 8.3's `''` → refcount(1)
    is a quirk, pin to 8.5).
  - `ALIGNING_DATA.md`: removed the now-passing baseline entries
    `concat_empty_literal` (2 tests) + `str_repeat_one_is_a_new_string_of_
    the_same_size` (lines ~152-153).
- Verified: targeted suite run 38 passed / 1 failed — the failure is
  `concat_with_empty_operand_shares_only_for_non_literals`, PRE-EXISTING
  (fails identically at HEAD via stash), tracked as "string_semantics (1)" in
  ALIGNING_DATA.md:181. Probes vs oracles byte-identical: `str_repeat_probe`,
  `html_probe`, `html_probe2`, `verbatim_probe`, and all 9 `memlimit_probe`
  modes (tried-bytes figures match C exactly: 9441280 / 31461376 / 18878464 /
  4198400; only diffs are C's `fatal_error_backtraces` frames, which phprust
  does not print — TODO row ~393, not resolved by this bundle).

## Oracle facts (php8.5.13 -n)
- Literals interned; `str_repeat($s,1)` → `refcount(1)`;
  `htmlspecialchars`/`htmlentities` unchanged → `refcount(2)`;
  `htmlspecialchars_decode` → interned; unchanged-case dumps → `refcount(2)`.
- 8.3 quirk: `htmlspecialchars('')` → `refcount(1)` not interned — pin to 8.5.
- ptr_eq assertions only meaningful for block-based inputs (>7 bytes;
  `INLINE_MAX = 7`).

## Backlog (in priority order)
1. **PHPT PFA family — 124 of 207 failures**: placeholder arms of
   `compile_args_unknown` (`zend_compile.rs:8216-8254`). Correct PFA is `?` or
   `f(...)` alone. This is the dominant family; biggest single win available.
2. **wp-mixes** design redo or defer (see memories/).
3. **MAGIC_CALL v2** (~1.7-2.2× C).
4. Unexplored: `suite.rs:49 mod json_memory_limit;` (php-cli's own
   `tests/json_memory_limit.rs` — covers usage that adds up through the real
   `php` binary; never mounted/run).
5. Pre-existing `concat_with_empty_operand_shares_only_for_non_literals`:
   empty non-literal operand should share the other operand, interned stays
   interned (`php-vm/tests/string_semantics.rs:202`).

## Testing
- `cargo test -p php-cli --test suite -- <filter1> <filter2>` (~19s
  incremental). php-cli has only 3 test targets: suite, memlimit_suite,
  alloc_count_suite; php-vm/php-ext-* tests mount via `#[path]` in suite.rs
  (string_semantics :709, ext-stdstr :231, concat_empty_literal :35,
  json_memory_limit :49 unexplored).
- Probes: /tmp/opencode/{str_repeat,memlimit,html,html2,verbatim}_probe.php +
  `cmp3.py` (strips stack frames / file-line context, compares rust debug php
  vs php8.5 -n -d extension=mbstring -d memory_limit=1G vs php 8.3).
- Build check before bench: `pgrep -af "timing.py|cargo|php-server|php -S|
  ops_bench|rerun"`.