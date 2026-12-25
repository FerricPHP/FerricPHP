# ferroni, vendored for php-mbstring

This directory is ferroni 2.9.2 from crates.io (<https://github.com/sebastian-software/ferroni>,
BSD-2-Clause, `LICENSE`), a Rust port of Oniguruma 6.9.10 by Sebastian Software GmbH, on which
php-mbstring runs ext/mbstring's `mb_ereg*` functions (`../src/onig.rs`). C PHP links Oniguruma
6.9.9, and PHP passes encodings ferroni does not ship, so the copy carries the changes below. Each
is marked `PATCH (php-mbstring, PATCHES.md n)` in the source.

Only the library is kept: `src/`, `LICENSE`, `README.md` and `rustfmt.toml`. `Cargo.toml` is
rewritten: no tests, benches, examples or build script (it only set the `coverage_nightly` and
`ferroni_guide_docs` cfgs, now declared as expected cfgs), and no default features (the
`dfa-prefilter` feature serves the TextMate scanner, which PHP does not use).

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

`src/regcomp.rs` (`RustOnlyCompile::upstream_ops`, `upstream_ops`, and the places that test it)
and `src/regparse.rs` (the `\X` group).

Ferroni compiles some shapes to instructions of its own (ADR-008): one lazy backtrack entry for a
whole `[class]*`, `\w*` or `c*` run, counted loops for `{n,m}`, a trie for literal alternations,
`\X` as one instruction, fused look-behinds, guarded pushes, and possessive stars beyond C's
`tune_next`. They find the same matches but hold fewer entries on the backtrack stack and count
fewer retries than C's code, and PHP limits both (`mbstring.regex_stack_limit`, default 100000,
and `mbstring.regex_retry_limit`): on 30000 spaces `\s+$` stops at C's stack limit of 10000 and
ran to a match in ferroni. `onig_new_with_einfo` compiles with `upstream_ops`, which takes C's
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
