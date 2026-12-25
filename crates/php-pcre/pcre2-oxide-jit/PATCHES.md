# pcre2-oxide-jit in php-pcre

This is `crates/pcre2-jit` of github.com/BrineStorm/pcre2-oxide at commit
`3fc13ce2`, the commit that pcre2-oxide 0.1.5 (vendored beside it, in
`../pcre2-oxide`) was published from. It is not on crates.io. It turns the
compiled code of common 8-bit, non-UTF patterns into machine code with
Cranelift (x86-64 and ARM64), through the native-code hook of
pcre2-oxide's matcher (`src/match/native.rs` there). A pattern it does not
cover, and any match it does not cover, stays on the interpreter.

The native code keeps its backtracking points in the interpreter's frame
buffer and counts them as the interpreter counts its frames, so
`pcre.backtrack_limit` and `pcre.recursion_limit` stop a match where they
stop the interpreter (C PHP with `pcre.jit=0`), and every result is the
interpreter's.

Changes:

- `Cargo.toml` writes out the fields the original inherits from its
  workspace (edition 2021, rust-version 1.97, the licence and the
  repository), points `pcre2-oxide` at `../pcre2-oxide`, and has a
  `[lints.rust]` table of its own (`unsafe_op_in_unsafe_fn = "deny"`, as
  `lib.rs` says), so that cargo does not ask the crate to take this
  workspace's lints.
- `jit_when_hot()` leaves out only a pattern of at most one character
  (`literal()` in `src/lib.rs`); the original leaves out any string of
  characters, on the ground that the interpreter finds its first character
  and checks the rest. That holds only where the first character is rare.
  On 4 KiB of English words, `/needle/` took the interpreter 80,000
  instructions a search and native code 4,300, `/needle/i` 102,000 and
  5,600 (C PHP's JIT: 4,000), and `/NEEDLE/`, whose first character comes
  once, 3,500 and 7,100. The test of the rule is changed to match
  (`one_character_never_gets_native_code`).
- `anchor()` in `src/emit/char.rs` makes the code of `^` and `$` of
  multiline (`OP_CIRCM`, `OP_DOLLM`), with `newline_before()` for the
  newline before a place (`WAS_NEWLINE` of the original C), as the
  original leaves such a pattern to the interpreter. WordPress's
  `get_file_data()` searches file headers with two of them, 7% of its
  pcre time. The anchor test has ten patterns of multiline more.
- `examples/jit_race.rs` is left out.
- The tests of hotness in `src/lib.rs` count each search for 64 code units
  besides its text, as pcre2-oxide's matcher does in php-pcre
  (`CALL_TEXT`), and `the_counts_of_the_tests_are_the_crates` checks that
  their constants are the crate's.
- The test `patterns_of_the_original_tests_compile_and_match_as_in_the_interpreter`
  is `#[ignore]`d: it reads `tests/original_code.txt` (1.4 MB) of the
  original repository, which is not vendored.

`LICENCE.md` and `AUTHORS.md` are the repository's. The licence is
BSD-3-Clause WITH PCRE2-exception; Cranelift, a dependency from crates.io,
is Apache-2.0 WITH LLVM-exception. The `unsafe` code is the crate's own, in
`src/exec.rs` (executable pages, written read-write, then made
read-and-execute, never both) and `src/call.rs` (the call of the code),
each block with its safety comment.
