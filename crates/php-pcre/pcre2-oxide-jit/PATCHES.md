# pcre2-oxide-jit in php-pcre

This is `crates/pcre2-jit` of github.com/BrineStorm/pcre2-oxide at commit
`3fc13ce2`, the commit that pcre2-oxide 0.1.5 (vendored beside it, in
`../pcre2-oxide`) was published from. It is not on crates.io. It turns the
compiled code of common 8-bit patterns, in UTF mode too (a change, below),
into machine code with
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
- `src/emit/group.rs` makes the code of the assertions that the program
  of pcre2-oxide has (`assert()`, `assert_ket()` and `reverse()`), and
  `src/emit/mod.rs` that of `OP_FAIL`, which the original leaves to the
  interpreter. The frames are counted as the original C counts them: each
  branch of an assertion makes a point of a group, which keeps the depth
  before it. A positive assertion that matches goes on in the frame of its
  end, at its depth, and the points inside it give way to one that only
  fails back to the depth before the assertion (`Resume::Cut`), as
  `Fback_frame` in pcre2_match.c passes over those frames. A negative one
  that matches fails at its start. The second scheme makes them too
  (`assertion()` in `src/emit/two.rs`): the places inside an assertion are
  gone once it is over, so what they need stays in variables inside a
  repeated group as well, and `(?<=.)/+`, which `wp_normalize_path()` runs
  thousands of times a page, takes the short call without a stack. Three
  tests
  compare them with the interpreter, under each limit
  (`assertions_match_as_in_the_interpreter`,
  `the_limits_stop_assertions_where_they_stop_the_interpreter`,
  `random_assertions_match_as_in_the_interpreter`), and
  `a_pattern_without_a_program_stays_on_the_interpreter` in `src/lib.rs`
  takes `(?(?=(a))a|b)c`, with a capture inside a condition, in place of
  `(?=a)b`.
- The second scheme makes the code of atomic, possessive and conditional
  groups (`once()`, `possessive()` and `cond()` in `src/emit/two.rs`) and
  of captures inside assertions, which the original leaves to the
  interpreter. Nothing goes back into such a group once it matched, so its
  state stays in variables, and a failure behind it puts the captures and
  the stack back to those before it (`Cut`, `enter()`, `leave()`,
  `put_back()`). The interpreter keeps the frames of the branch of an atomic
  group or of a positive assertion that matched, so the words of the
  repeated groups inside stay on the stack, where their number bounds that
  of the frames; an iteration of a possessive group, a negative assertion
  and a condition give their frames back. The first scheme has no code for
  them (`assert()` in `src/emit/group.rs` looks for captures), so a program
  with one may have up to 400 instructions in the second (`MOST_ALONE`), and
  one whose searches never take the direct way stays on the interpreter.
  WordPress's `wp_html_split()` and its block parser, and MediaWiki's
  RemexHtml, have such patterns. Tests:
  `groups_without_a_way_back_match_as_in_the_interpreter`,
  `the_limits_stop_groups_without_a_way_back_where_they_stop_the_interpreter`
  and `random_groups_match_as_in_the_interpreter`, and patterns of them in
  the tests of code with and without a stack.
- The second scheme makes the code of back references (`reference()`) and
  of lazy groups (`optional_lazily()` and `repeated_lazily()`), which the
  original leaves to the interpreter and to the first scheme. A pattern
  that reads its captures undoes each of them after a failed try
  (`Two::reads`), and skips no starts by its leading run, as a later start
  gives a capture another text. WordPress's `shortcode_unautop()` has a
  back reference in a lookahead inside a lazy group. The tests of the groups
  above have patterns of them, and `a_pattern_without_a_program_stays_on_the_interpreter`
  takes `(a)\1+` in place of `(a)\1`.
- Native code leaves a match to the interpreter where it comes to the call
  of a group (`(?1)`, `(?R)`): `Inst::Leave` turns back like a limit
  (`seq()` in `src/emit/two.rs`), and the interpreter takes the match from
  its beginning. The original has no code for a pattern with one. When the
  group has one branch, which starts with a character, the call fails
  without that character in the native code (`call_of()`). WordPress's
  `safecss_filter_attr()` looks for forty names of CSS functions with
  `(\((?:[^()]|(?1))*\))` after them, which needs the interpreter for
  brackets inside of brackets alone. A pattern that calls a group in every
  match stays on the interpreter. The tests of the groups above have
  patterns with calls.
- The code is smaller, so Cranelift takes less time to make it, which a
  pattern pays for inside the search that makes it hot (WordPress's
  plugins page makes the code of fourteen `get_file_data()` header
  patterns in its requests):
  - `literal()` in `src/emit/two.rs` takes caseless characters into its
    runs (`masked()`). A letter whose two cases differ in one bit is
    compared with that bit set in the word of the subject and in the one
    it must equal, so `Plugin Name:` is two compares of words in place of
    twelve tests of a unit. `caseless_runs_match_as_in_the_interpreter`
    compares them with the interpreter, on units that differ from a
    character in its case bit alone and are not its other case.
  - The maps of the classes, of the first code units and of the runs are
    tables of a byte for each code unit (`Ctx::classes`, `in_map()` in
    `src/emit/char.rs`), so that a test is a load and a mask in place of a
    load, two shifts and two masks. Eight maps share a table, each with a
    bit of the bytes.
  - `drop_dead_loads()` in `src/emit/mod.rs` removes the loads whose
    values nothing uses, the fields of the `Ctx` that the entry reads for
    every pattern, as Cranelift makes code for every load.
  - `assemble()` in `src/codegen.rs` keeps one Cranelift `Context` for each
    thread.
  - `end()` in `src/emit/two.rs` drops two compares of a condition with
    zero.

  On 33 patterns of WordPress, 14 of them header patterns, the code takes
  21% fewer instructions to make (the header patterns 30%), and it runs in
  the same time or less. `the_code_of_common_patterns_stays_small` bounds
  the code of four patterns. The code calls nothing on its paths that run
  often: a call to a search in Rust in place of the vector loops makes
  every function save registers, and made `/needle/i` 3.6 times slower to
  run. Cranelift's single-pass register allocator takes 28% less time and
  made `/\s*,\s*/` 1.9 times slower.
- Native code reads UTF-8 in UTF mode (the original makes none for UTF
  patterns): `test_char()` in `src/emit/char.rs` tests a unit below 0x80
  on its fast path, a first byte below 0xC4 (a code point below 256; a
  stray continuation byte is a character of its own, as the interpreter's
  `get_char_inc()` reads it) in a cold block, and any other character in a
  second cold block, which gives the answer of its `Wide` or calls
  `wide()` (`src/call.rs`) to run its `WideTest`. `Ctx` gains that call
  and the tests (`Ctx::wide`, `Ctx::tests`), which `JitCode` keeps.
  Repeats step by characters (`least_chars()`, `run_chars()` and
  `give_back()` in `src/emit/rep.rs`) and give back one at a time to the
  start of their run, the next start moves on by a character (`across()`),
  a lookbehind moves back by characters (`reverse_chars()` in
  `src/emit/group.rs`), and `boundary()` in `src/emit/char.rs` makes the
  code of the word boundaries. A character of several code units is a
  test of each, after a check that the subject has room for all of them
  (`short()`), as in the original, which reads none of them otherwise.
  A repeat of `Item::Chars` compares the code units of its character, or
  else those of its other case, each where the subject has room for them
  (`test_chars()` in `src/emit/char.rs`), and a failed test passes
  nothing, as `memcmp()` in the original. In UTF mode a failed test of a
  caseless negation in a repeat notes the character after it as used,
  since the original reads it whole there (`advance_min()` and
  `advance_step()` in `src/emit/rep.rs`). A pattern of UTF mode with the newline
  convention ANY stays on the interpreter (`function()` in
  `src/emit/mod.rs`), and the second scheme leaves UTF patterns and
  boundaries to the first. Native code looks back to the start of the
  subject where the interpreter stops at `check_subject`; for the matches
  PHP makes that is the same place, as the check starts the longest
  lookbehind before the offset (a word boundary counts as one character)
  and a pattern with `PCRE2_MATCH_INVALID_UTF` has no program. Tests:
  `utf_patterns_match_as_in_the_interpreter` (43 patterns on 23 subjects,
  under five sets of options, three newline conventions and four options
  of a match, at each offset that starts a character),
  `the_limits_stop_utf_repeats_where_they_stop_the_interpreter`,
  `caseless_and_repeated_characters_above_127_match_as_in_the_interpreter`
  (21 patterns on 15 subjects, cases of two and three code units among
  them, under four sets of options),
  `utf_mode_reads_text_that_is_not_utf_inside_the_subject` (pages that
  fault on both sides of the subject, `PCRE2_NO_UTF_CHECK`), and
  `a_pattern_without_a_program_stays_on_the_interpreter` takes `a\C` of
  UTF mode.
- The code of a pattern starts in its first page where the code made
  before it ended (`NEXT` in `src/exec.rs`), in place of the start of the
  page. The cache of instructions has only a few places for the lines at
  the same offset of all pages, and the first lines of the code of all
  patterns shared them. The pages are written and made read-and-execute as
  before. `Needs` and `JitCode` (`src/call.rs`) have the fields that
  `quick()` reads next to each other. Test:
  `codes_start_at_different_lines`.
- The code of an anchored pattern has no search for a later start, for the
  code unit that a match must have or for the run of a failed try, as a
  match has one start (`Two::single` in `src/emit/two.rs`). Code for one
  start may stop there with any last start: the caller goes on after it.
- The function that the emitter fills and the context of its builder are
  those of the last pattern of the thread (`Parts` in `src/emit/mod.rs`),
  whose buffers are used again.
- The states of three constructs of a pattern stay in registers in place of
  six (`IN_REGISTERS` in `src/emit/two.rs`). Over the 644 patterns that
  WordPress and MediaWiki search their pages with, making the code takes
  2.5% fewer instructions, and the searches take as many as before.
- `plain_searches_answer_as_the_interpreter` in `src/lib.rs` compares the
  short way of plain matches in pcre2-oxide (`run_plain()` there) with the
  interpreter, at each offset, under limits and with too few offsets for the
  captures. `JitCode::run_plain()` in `src/call.rs` runs them: it checks that
  the starts are in the subject and that the code has no stack, and calls it.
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
