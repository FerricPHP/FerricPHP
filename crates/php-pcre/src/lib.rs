// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! PHP's `ext/pcre` (`preg_*`) semantics on top of the PCRE2 engine.
//!
//! This crate reproduces `ext/pcre/php_pcre.c` — pattern delimiter and
//! modifier parsing with PHP's exact warnings, the compiled-pattern cache,
//! `pcre.*` INI limits, the empty-match advancement loop, capture array
//! shapes, replacement string parsing and the `preg_last_error()` codes —
//! while staying independent of the VM's value types:
//!
//! * [`Pcre`] is the per-request state (cache, INI settings, last error).
//!   [`Pcre::compile`] returns a cheap-to-clone [`Regex`] or a
//!   [`CompileError`] whose [`CompileError::message`] is the warning text.
//! * The operations are free functions taking `&Regex` and a copied
//!   [`MatchConfig`], so user callbacks may re-enter the extension:
//!   [`match_one`], [`match_all`], [`replace`], [`replace_callback`],
//!   [`replace_array`], [`split`], [`grep`], [`quote`].
//! * Matching can be split in two phases for `memory_limit` accounting:
//!   [`match_one_spans`] / [`match_all_spans`] record only offsets (see
//!   [`MatchSpans::captured_bytes`] and [`MatchSpans::matches`]), and
//!   [`MatchSpans::into_outcome`] then copies the captures.
//! * [`MatchConfig::with_known_valid_utf8`] lets the caller skip PCRE2's
//!   UTF-8 validation for subjects it knows are valid (PHP's
//!   `IS_STR_VALID_UTF8` flag); [`MatchOutcome::subject_valid_utf8`] reports
//!   when a match established validity.
//! * Arrays come back as [`MatchArray`] (insertion-ordered [`Key`] →
//!   [`Value`]) which maps 1:1 onto PHP arrays.
//!
//! The engine is pcre2-oxide, a port of PCRE2 to safe Rust (`engine`), so
//! no C runs in a match. It has no JIT compiler: this is php-src built
//! against a PCRE2 without one (`PCRE_JIT_SUPPORT` false, no `pcre.jit`).
//! The error message texts (`pcre2_get_error_message`) are php-src master's
//! bundled 10.44's, and the locale character tables (`pcre2_maketables`)
//! are built here from the C library's `<ctype.h>`.
//!
//! Composition notes for the VM:
//! * `preg_replace()` with a string pattern: compile, then [`replace`] with
//!   [`Replacement::parse`]; with an array pattern use [`replace_array`].
//!   For array subjects repeat per element, summing counts; `preg_filter()`
//!   keeps an element only when its own count is non-zero.
//! * `preg_replace_callback_array()`: for each `pattern => callback` pair in
//!   order, compile and run [`replace_callback`] on the running subject(s);
//!   stop with `null` at the first failure.
//! * `preg_last_error()`: every outcome documents what to store.

mod cache;
mod ctype;
mod engine;
mod error;
mod exec;
mod fast;
mod matching;
mod regex;
mod replace;
mod split;
mod tables;
mod value;

pub use cache::{last_error, pattern_hash, MatchConfig, Pcre, RegexCache, PCRE_CACHE_SIZE};
pub use error::{CompileError, PregError};
pub use matching::{
    flat_span, match_all, match_all_count, match_all_flat, match_all_flat_at, match_all_spans,
    match_first, match_first_at, match_one, match_one_spans, FirstMatch, MatchFailure,
    MatchOutcome, MatchRef, MatchSpans,
};
pub use regex::{parse_pattern, ParsedPattern, Regex};
pub use replace::{
    limit_from_php, replace, replace_array, replace_callback, replace_callback_ref_split,
    replace_callback_split, replace_split, replace_split_with, ReplaceOutcome, ReplaceSplit,
    Replacement, ReplacementPiece, Replacements,
};
pub use split::{
    grep, grep_batch, grep_one, quote, quote_if_needed, quote_into, quote_single_pass, quoted_len,
    split, split_spans, split_with_tail, BufferTooSmall, GrepMatcher, UNSET_SPAN,
};
pub use value::{Key, MatchArray, Value};

/// `PREG_PATTERN_ORDER`
pub const PREG_PATTERN_ORDER: i64 = 1;
/// `PREG_SET_ORDER`
pub const PREG_SET_ORDER: i64 = 2;
/// `PREG_OFFSET_CAPTURE`
pub const PREG_OFFSET_CAPTURE: i64 = 1 << 8;
/// `PREG_UNMATCHED_AS_NULL`
pub const PREG_UNMATCHED_AS_NULL: i64 = 1 << 9;
/// `PREG_SPLIT_NO_EMPTY`
pub const PREG_SPLIT_NO_EMPTY: i64 = 1;
/// `PREG_SPLIT_DELIM_CAPTURE`
pub const PREG_SPLIT_DELIM_CAPTURE: i64 = 1 << 1;
/// `PREG_SPLIT_OFFSET_CAPTURE`
pub const PREG_SPLIT_OFFSET_CAPTURE: i64 = 1 << 2;
/// `PREG_GREP_INVERT`
pub const PREG_GREP_INVERT: i64 = 1;
/// `PREG_NO_ERROR`
pub const PREG_NO_ERROR: i64 = 0;
/// `PREG_INTERNAL_ERROR`
pub const PREG_INTERNAL_ERROR: i64 = 1;
/// `PREG_BACKTRACK_LIMIT_ERROR`
pub const PREG_BACKTRACK_LIMIT_ERROR: i64 = 2;
/// `PREG_RECURSION_LIMIT_ERROR`
pub const PREG_RECURSION_LIMIT_ERROR: i64 = 3;
/// `PREG_BAD_UTF8_ERROR`
pub const PREG_BAD_UTF8_ERROR: i64 = 4;
/// `PREG_BAD_UTF8_OFFSET_ERROR`
pub const PREG_BAD_UTF8_OFFSET_ERROR: i64 = 5;
/// `PREG_JIT_STACKLIMIT_ERROR`
pub const PREG_JIT_STACKLIMIT_ERROR: i64 = 6;

/// Frees what the calling thread keeps for the next pattern the JIT compiles,
/// at the end of a request: a worker of a server soon has all its patterns.
/// Whether there was anything.
pub fn release_jit_buffers() -> bool {
    pcre2_oxide_jit::release_buffers()
}

/// `PCRE_VERSION`: the engine's version string, e.g. `"10.44 2024-06-07"`.
pub fn pcre_version() -> String {
    engine::version()
}

/// `(PCRE_VERSION_MAJOR, PCRE_VERSION_MINOR)` parsed from [`pcre_version`].
pub fn version_numbers() -> (i64, i64) {
    let v = pcre_version();
    let num = v.split_whitespace().next().unwrap_or("");
    let mut it = num.split('.');
    let major = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = it
        .next()
        .map(|s| s.trim_end_matches(|c: char| !c.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (major, minor)
}

/// `PCRE_JIT_SUPPORT` (php-src's `HAVE_PCRE_JIT_SUPPORT`): whether the
/// engine has a JIT compiler. pcre2-oxide has none.
pub const fn jit_support() -> bool {
    false
}

/// "PCRE Unicode Version" from `phpinfo()`.
pub fn unicode_version() -> String {
    engine::unicode_version()
}

#[cfg(test)]
mod tests;
