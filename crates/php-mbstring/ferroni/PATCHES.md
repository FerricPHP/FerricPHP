# ferroni, vendored for php-mbstring

This directory is ferroni 2.9.2 from crates.io (<https://github.com/sebastian-software/ferroni>,
BSD-2-Clause, `LICENSE`), a Rust port of Oniguruma 6.9.10 by Sebastian Software GmbH, on which
php-mbstring runs ext/mbstring's `mb_ereg*` functions (`../src/onig.rs`). C PHP links Oniguruma
6.9.9, and PHP passes encodings ferroni does not ship, so the copy carries the changes below. Each
is marked `PATCH (php-mbstring, PATCHES.md n)` in the source.

Only the library is kept: `src/`, `LICENSE`, `README.md` and `rustfmt.toml`. `Cargo.toml` is
rewritten: no tests, benches, examples or build script (it only set the `coverage_nightly` and
`ferroni_guide_docs` cfgs, now declared as expected cfgs), and no default features (the
`dfa-prefilter` feature serves the TextMate scanner, which PHP does not use). The unit tests in
`src/` need the benchmark grammars and fixtures the crate does not ship, so their `cfg(test)` is
`cfg(all(test, ferroni_tests))`, a cfg nothing sets: `cargo clippy --all-targets` builds the
library's test target as the library. php-mbstring's own tests (`../src/onig.rs`) test the engine
against C PHP.

## 1. Case-insensitive classes in encodings that are not Unicode

`src/regparse.rs`, `fold_cclass` and the new `fold_cclass_by_encoding`.

Ferroni expands a case-insensitive character class (`(?i)[...]`) through its Unicode case-fold
tables for every encoding. In EUC-JP, Shift_JIS, Big5, EUC-KR, EUC-CN, EUC-TW, KOI8-R and the
ISO-8859 family the codes are not Unicode code points, so those tables add wrong partners (in
ISO-8859-5, `[\xB0]` would gain Latin-1's `\xE0`; in EUC-JP, `[\xA7\xA1]` would gain Unicode's
U+A7A0). For an encoding without `ENC_FLAG_UNICODE` the class is now expanded as C's
`i_apply_case_fold` does it (regparse.c, with `CASE_FOLD_IS_APPLIED_INSIDE_NEGATIVE_CCLASS`):
through the encoding's own `apply_all_case_fold`, adding a fold to the class's set when its
source is in the set, and turning a fold of several characters into an alternative of a positive
class.

## 2. `onig_new` with C's error info

`src/regcomp.rs` (`onig_new_with_einfo`, `OnigNewError`, `onig_new_with_choices_raw`),
`src/regparse.rs` (`set_error_string`) and `src/regparse_types.rs` (`ParseEnv::error_at`).

PHP prints `onig_error_code_to_str(code, einfo)` after "mbregex compile err: ". Ferroni's public
`onig_new` returns a `RegexError` with an English message; the new `onig_new_with_einfo`
returns C's error code and `einfo->par`, the name the message quotes, with the name's place in
the pattern (C's `einfo->par` points into the pattern, and its UTF-16 and UTF-32 decoders read
the pattern past the name's end). php-mbstring formats the text itself (`../src/onig_error.rs`,
a port of 6.9.9's `regerror.c`).

## 3. C's instructions only

`src/regcomp.rs` (`RustOnlyCompile::php_onig`, `php_onig`, and the places that test it)
and `src/regparse.rs` (the `\X` group). `php_onig` also selects patches 5 and 6: it means "as the
Oniguruma 6.9.9 that C PHP links".

Ferroni compiles some shapes to instructions of its own (ADR-008): one lazy backtrack entry for a
whole `[class]*`, `\w*` or `c*` run, counted loops for `{n,m}`, a trie for literal alternations,
`\X` as one instruction, fused look-behinds, guarded pushes, and possessive stars beyond C's
`tune_next`. They find the same matches but hold fewer entries on the backtrack stack and count
fewer retries than C's code, and PHP limits both (`mbstring.regex_stack_limit`, default 100000,
and `mbstring.regex_retry_limit`): on 30000 spaces `\s+$` stops at C's stack limit of 10000 and
ran to a match in ferroni. `onig_new_with_einfo` compiles with `php_onig`, which takes C's
branch at each of those places: C's loops, C's `.*` rule (`is_anychar_infinite_greedy` without
ferroni's exclusion of patterns with back-references, and C's expansion limit for `{n,}`), C's
`backtrack_mem` (every back-referenced group pushes its captures), none of the Rust-only
tree passes, and C's choice of search optimizer (no extra start map where C has none: every
failed attempt counts a retry, so with `mbstring.regex_retry_limit=0` C fails `a|\s+$` on
`xa`). The other search-level shortcuts stay: ferroni turns them off itself under a stack limit
or a retry limit that could see them.

## 4. `PUSH_OR_JUMP_EXACT1` under a stack limit

`src/regexec.rs`, `OpCode::PushOrJumpExact1`.

Under a match stack limit ferroni pushes the alternative of every `PushOrJumpExact1`, so that a
push its guards (`guard_backtrack_pushes`) leave out is still counted. C's own instruction
(`skipped_retries` 0) pushes only when the next character is its byte, so ferroni held one
entry more at the end of a loop: ` +$` on 3000 spaces stopped at a stack limit of 3000, where C
matches. The forced push is now kept to the guards.

## 5. No built-in callouts

`src/regparse.rs`, `prs_callout_of_name`.

C PHP initialises Oniguruma with the deprecated `onig_init()`, which is `onig_initialize(0, 0)`
and runs no encoding's `init` function, and those (`ascii.c`, `utf16_be.c`, `utf16_le.c`)
register the built-in callout names. So in C PHP `(*FAIL)`, `(*MAX{2})`, `(*COUNT)` and the rest
are "undefined callout name" (with the Perl syntax, the only one of PHP's that reads them).
Ferroni has them built in; with `php_onig` it has none.

## 6. 6.9.9's parser

`src/regparse.rs`, `prs_exp` and `check_quantifier`.

Two 6.9.10 parser changes reach PHP's syntaxes, and are undone with `php_onig`:

- An interval with no target in a syntax with `\{n,m\}` intervals (GNU regex, grep, Emacs,
  POSIX basic) became a literal with its backslashes removed; 6.9.9 keeps the pattern's bytes
  (`goto tk_byte`), so `\{3\}x` finds `{3\}x`.
- A repeat of an invalid target (`^*`, `\b*`, `$*`) in a syntax without both
  `CONTEXT_INDEP_REPEAT_OPS` and `CONTEXT_INVALID_REPEAT_OPS` was left as it is; 6.9.9 fails it
  with "target of repeat operator is invalid" in every syntax.

`(*SKIP)` (`USE_SKIP_SEARCH`, new in 6.9.10) is one of the callouts of patch 5. The other
differences of 6.9.10 do not reach PHP: the retry limit, which `../src/onig.rs` passes as
limit + 1; the syntax tables, which it passes as 6.9.9's; and search loops that differ only
past the end of an invalid subject, which PHP does not search.

## 7. Unicode 15.1

`src/unicode/property_data.rs`, `fold_data.rs`, `egcb_data.rs` and `wb_data.rs`, written by
`../gen/gen_ferroni_unicode.py`.

Ferroni's tables are generated from the Unicode 18.0.0 data; 6.9.9's are Unicode 15.1.0, and PHP
can see the difference in property names (`\p{Garay}` is an error in C PHP), in what the
classes and properties hold, in case folding and in `\X` and word breaks. The four tables are
rewritten from php-mbstring's own 6.9.9 tables (checked against libonig by its `onig-oracle`
tests) and from 6.9.9's `unicode_egcb_data.c` and `unicode_wb_data.c`.

## 8. Map searches in the VM under PHP's limits

`src/regexec.rs`, `capture_map_search`, `onig_search_inner_core`, `map_search_chars` and
`match_at_impl`.

PHP sets a match stack limit on every search (`mbstring.regex_stack_limit`, 100000 by default).
Ferroni's search of a pattern whose optimizer is a start-character map at distance 0 makes its
attempts inside the VM, one after another, instead of one call per attempt; it did so only with
no stack limit, only for patterns with groups, and not when the pattern also has a bytecode start
map. Now:

- A stack limit stops it only where the pattern has push captures: the attempts after the first
  run untracked, which leaves out those stack entries and no others (`match_at` keeps them
  tracked for the same reason).
- The bytecode start map does not stop it: only the optimizer windows of a finite distance other
  than 0 and the loop of an unbounded distance read it.
- A forward search of a pattern without groups or callouts goes the same way.

The attempts, their order and their retry and stack counts are the optimizer loop's. The map's
character loop and the VM read the encoding's ASCII compatibility once per call, not once or
twice per character: php-mbstring's encodings give it through a virtual call. Likewise the
character loop steps over a multibyte character by the encoding's length table, read once per
call through `Encoding::mbc_enc_len_table` (`src/regenc.rs`, `None` by default; php-mbstring's
EUC and Shift_JIS-family encodings give C's `EncLen_*`), not by a virtual `mbc_enc_len` per
character; ferroni's own UTF-8 and ASCII skip it.

## 9. A tighter VM loop

`src/regexec.rs`, `match_at_impl` and `capture_map_search`.

The VM loop checked the match stack limit at the top of every instruction: four instructions and
a register given over to the error code, on each of the millions of instructions a search runs.
C checks it in `STACK_PUSH`, where the stack grows. Now:

- Every push of the loop checks the limit right after it (`stack_push!`), and stops the match at
  the push that needs one entry more than the cap, as C does. The helpers given `stack_cap`
  already checked before each of their pushes; the two Rust-only instructions whose helpers push
  without it (`DecimalTailPrefix`, `AltLiterals`) check once they return.
- `PUSH` and `PUSH_SUPER` have one arm each, so the hot `PUSH` stores a constant instead of
  comparing its opcode.
- C's loops of one single-byte class run inside the `PUSH` arm, one dispatch per run instead of
  three or four per character. `[a-z]+` compiles to a `CCLASS` and one of two loops. The greedy
  one, `PUSH; CCLASS; JUMP` back to the `PUSH`, pushes the same entry before each character it
  takes. The possessive one that 6.9.9 makes where the next character cannot be in the class
  (`[a-z]+@`), `PUSH; CCLASS; POP; JUMP`, pushes and pops it again for each character, so it
  leaves the stack as it found it until the last `PUSH`. In both, the `CCLASS` that fails goes to
  the fail path with that last push on top, as in C, which counts the retry and pops it.
- A `CCLASS` that holds an ASCII byte of an ASCII-compatible encoding steps one byte, as C's
  `s++` does, without the clamp to the end that a multibyte step needs.
- The map search of a pattern with groups but no push captures records the captures in every
  attempt, as C does, instead of running the attempts untracked and the one that matches a
  second time. A tracked attempt of such a pattern costs only the stores of its groups' bounds,
  while `mb_ereg_replace` makes one search per match, so the second pass cost more than the
  attempts saved.

C's instructions, the attempts, their retry counts and the push that trips the stack limit are
unchanged.

## 10. C's stack capacity under a match stack limit

`src/regexec.rs`, `MatchArg`, `match_at_impl` and `onig_search_inner_two_pass`.

C checks the match stack limit only when a push finds its stack full (`stack_double`), so where a
limit stops a search depends on how the stack grew before. A search's first attempt starts with
`INIT_MATCH_STACK_SIZE` (160) entries on the C stack, which double to the heap without a check
(on the heap from the start where the capture arrays are too many for `alloca`). Every attempt
after it starts with the heap stack the one before left (`STACK_SAVE`), which doubles while that
stays within the limit, takes the limit as its capacity where doubling would exceed it (even
below the entries it holds, when the doubling without a check passed the limit: that push still
succeeds and the next fails), and fails once it holds the limit. Ferroni had one cap per limit, the
first attempt's (321 entries under a limit below 320), and completed searches that C stops in a
later attempt. Now `MatchArg` keeps C's capacity for the search, and the VM grows it as C does at
each push that finds it full (`c_stack_grow`), after the pushes of its helpers
(`c_stack_fit`), and between the attempts it makes itself. The helpers check against the room the
capacity leaves (`c_stack_room`). The second pass of a two-pass search, which repeats an
attempt that already held its entries, runs without the limit, as it already runs without the
retry limits.

## 11. What a differential fuzz against C found

`src/regexec.rs`, `src/regcomp.rs` and `src/regparse.rs`. Random patterns, run through C PHP 8.5
(libonig 6.9.9) and through ferroni in UTF-8, EUC-JP, SJIS, ISO-8859-1 and UTF-16LE, gave these
differences, each fixed to C:

- UTF-16 and UTF-32 are not ASCII-compatible: a byte below 0x80 is half of a character. The
  VM's and the compiler's ASCII fast paths (word tests and boundaries, `CCLASS_MB`/`CCLASS_MIX`
  steps, `WORD_ASCII`, `single_op_end`, `look_behind_ascii_end`, `detect_cclass_ascii_fast`) now
  run only where `onigenc_is_ascii_compatible_encoding` holds, and decode the character elsewhere.
- A conditional's then-part is parsed as a group head (`prs_branch(..., TRUE)`), and an
  option-only group there (`(?(1)(?i)b|c)`) takes the rest of the branch, `|` included, as its
  body: `prs_options` leaves `env->options` as they are and `prs_conditional` restores them.
- `add_ctype_to_cc` for an encoding without ctype ranges (EUC-JP, SJIS and the other CJK
  encodings) is C's switch: word, graph and print take every multibyte character, the other
  types take them when negated.
- `list_reduce_in_look_behind` returns 1 when every element of the list reduces, and
  `tune_look_behind` returns that, so `onig_new` fails with code 1, "undefined error code"
  (`(?<!a*b?)`).
- `\x` and `\u` at the end of the pattern are the letters (`if (PEND) break;` in `fetch_token`
  and `fetch_token_cc`).
- `is_posix_bracket_start` and `prs_posix_bracket` read characters, not bytes
  (`onigenc_with_ascii_strncmp`), count a leading `^`, and stop at any character that is not a
  letter, so `[[:a1:]]` is a nested class and `[[:t:]` in UTF-16 an invalid POSIX bracket type.
- `and_cclass` and `or_cclass` combine the multibyte ranges in every encoding that is not single
  byte (`ONIGENC_IS_SINGLEBYTE`), not only in Unicode ones, so `[[^a]]` in EUC-JP matches a
  multibyte character.
- C's range arithmetic is unsigned, wraps included: `not_code_range_buf` of ranges from 0 gives
  every code from `MBCODE_START_POS` on (`pre <= from - 1`), and `and_code_range1` wraps the
  same way. A range from a byte to a multibyte character keeps its start in the code ranges
  (`cc_char_next`), so `[[^\x00-\x{e9}]]` matches é in UTF-8, and `[[^\W]]` a space in UTF-16.
- `\R` puts `\n`-`\r` in code ranges where a newline is wider than a byte, and U+0085 and
  U+2028-2029 in Unicode encodings only (`node_new_general_newline`).
- Shift_JIS and Big5 are ASCII-compatible, but their second bytes include 0x40-0x7E, so a byte
  below 0x80 there may end a character. The previous character head before such a byte
  (`prev_char_head`, `left_adjust_char_head`) is the encoding's to find (`ascii_byte_is_head`),
  `slow_search` steps by characters as C's does, and ferroni's own jumps and runs
  (`leading_run.rs`) leave those encodings alone and step by characters in the EUC ones.
  `map_search`'s byte search stands only where the bytes it skipped line up: valid UTF-8 in
  UTF-8, ASCII in the other ASCII-compatible encodings, never in UTF-16 and UTF-32.
- An end anchor's start moves to the next character head (`onigenc_get_right_adjust_char_head`),
  and `$`'s newline before the end is the character one step back (`ONIGENC_IS_MBC_NEWLINE`),
  with C's `goto end_buf` only from a start up to it.
- A literal `-` in a class (`[-c]`, `[c-]`, `[a-b-]`) is sized in the encoding as C's `val_entry`
  sizes it: a code range in UTF-16 and UTF-32, where ferroni put it in the single-byte bits.
- 6.9.9's group head: only an absent group's body and a conditional's branches start with one
  (`prs_alts(..., TRUE)`), not the top level or `(?:`; there a group is wrapped in a one-element
  list (`node_new_group`), which `is_invalid_quantifier_target` never refuses, so `(?~(?:\b)?)`
  compiles while `(?:(?:\b)?)` does not. Ferroni's group head, which 6.9.10's whole options
  need and no PHP syntax has, is C's under `php_onig()`.
- A code the encoding cannot hold ends a range in a class only as C's `val_entry` allows it
  (`ONIG_SYN_ALLOW_INVALID_CODE_END_OF_RANGE_IN_CC`, from 0x100, in a multibyte encoding), and
  the error is the one `ONIGENC_CODE_TO_MBCLEN` returned.
- The never-ending recursion check looks only at the groups C marks called: those a call outside
  a zero repeat reaches (`tune_call2`), and the groups their bodies call (`tune_call2_call`), so
  `((?:\g<1>){0})` compiles. Ferroni marks every called group for its compiler, which stays so.
- In that check a back-reference is as long as the shortest of its groups, measured there and
  then under the check's MARK1 guard, as C's `node_min_byte_len` does (ferroni read a table not
  yet filled, so 0): `((:)|(?=\2\g<0>))` compiles, `((:?)|(?=\2\g<0>))` and
  `(a|\k<1>\g<1>)` are never-ending recursion.

- Under ignore-case a positive class gains one alternative for each source of a multi-character
  fold it holds, as C's `i_apply_case_fold` adds them, once the single-character folds are in the
  class: ß and ẞ both give "ss", as do the Greek iota-subscript pairs, ΐ, ΰ and ſt/st. Ferroni's
  `fold_cclass` gave one per fold, so `(?~[[^q]])` under `i` counted 75 retries on "abc ABC" where
  C counts 106, and "İstanbul ı i I" stayed under the default retry limit where C goes over it.

After these, none of the 156,000 result lines (12,000 patterns from 3 seeds, each under up to 5
option sets over 9 subjects) differs from C.
