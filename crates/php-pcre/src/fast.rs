// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Compile-time PCRE2 bytecode classifier and zero-overhead fast paths.
//!
//! At pattern compile time we inspect the compiled PCRE2 bytecode (`RealCode`)
//! directly — never the raw regex text — so every modifier (`/i`, `/m`, `/s`,
//! `/x`, `/A`, `/D`, `/U`), inline option (`(?i)`), in-pattern verb (`(*UTF)`,
//! `(*UCP)`, `(*NO_START_OPT)`, `(*LIMIT_*)`, `(*NOTEMPTY)`), and
//! auto-possessification has already been resolved by PCRE2's compiler.
//!
//! Two things are computed once per compiled [`crate::Regex`]:
//! 1. `has_mark`: whether any `OP_MARK` / `OP_*_ARG` verb appears anywhere in
//!    the bytecode, letting match loops skip `MatchData::mark` when false.
//! 2. `Option<FastMatcher>`: either an exact SIMD/bitmap matcher for simple
//!    8-bit patterns without captures or marks (`ByteClass`, `AnchoredClass`,
//!    `Literal`), or a `memmem` `PrefixFilter` for general single-branch
//!    patterns (including `/u` and captures) that start with a `>= 2`-byte
//!    case-sensitive literal prefix.
//!
//! Every fast path enforces strict `pcre.backtrack_limit`,
//! `pcre.recursion_limit`, and `/u` UTF-8 validation guards so observable
//! behaviour matches C PHP 8.5 (`pcre.jit=0`) byte-for-byte.

use std::cell::Cell;

use memchr::memmem::Finder;
use pcre2_oxide::raw::config::LINK_SIZE;
use pcre2_oxide::raw::internal::{
    valid_utf, Header, RealCode, CBITS_OFFSET, CBIT_DIGIT, CBIT_SPACE, CBIT_WORD, CLASS_MAP_SIZE,
    DEFAULT_TABLES, FCC_OFFSET, OP_BRA, OP_CHAR, OP_CHARI, OP_CIRC, OP_CLASS, OP_COMMIT_ARG,
    OP_CRPLUS, OP_CRPOSPLUS, OP_CRPOSSTAR, OP_CRSTAR, OP_DIGIT, OP_DOLL, OP_END, OP_EOD, OP_EODN,
    OP_KET, OP_MARK, OP_NCLASS, OP_NOT, OP_NOTI, OP_NOTPLUS, OP_NOTPLUSI, OP_NOTPOSPLUS,
    OP_NOTPOSPLUSI, OP_NOTPOSSTAR, OP_NOTPOSSTARI, OP_NOTSTAR, OP_NOTSTARI, OP_NOT_DIGIT,
    OP_NOT_WHITESPACE, OP_NOT_WORDCHAR, OP_PLUS, OP_PLUSI, OP_POSPLUS, OP_POSPLUSI, OP_POSSTAR,
    OP_POSSTARI, OP_PRUNE_ARG, OP_SKIP_ARG, OP_SOD, OP_STAR, OP_STARI, OP_THEN_ARG, OP_TYPEPLUS,
    OP_TYPEPOSPLUS, OP_TYPEPOSSTAR, OP_TYPESTAR, OP_WHITESPACE, OP_WORDCHAR, PCRE2_NE_ATST_SET,
    PCRE2_NOTEMPTY_SET, PCRE2_OPTIM_START_OPTIMIZE,
};
use pcre2_oxide::raw::{
    reader, PCRE2_ANCHORED, PCRE2_DOLLAR_ENDONLY, PCRE2_ENDANCHORED, PCRE2_FIRSTLINE,
    PCRE2_MATCH_INVALID_UTF, PCRE2_NEWLINE_LF, PCRE2_UCP, PCRE2_USE_OFFSET_LIMIT, PCRE2_UTF,
};

use crate::cache::MatchConfig;
use crate::error::PregError;
use crate::replace::ReplaceSplit;
use crate::{PREG_SPLIT_NO_EMPTY, PREG_SPLIT_OFFSET_CAPTURE};

/// Exact byte set for [`FastMatcher::ByteClass`] when the 256-bit bitmap has
/// 1..=3 bits set, enabling SIMD `memchr` / `memchr2` / `memchr3` scanning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SmallBytes {
    One(u8),
    Two(u8, u8),
    Three(u8, u8, u8),
    Many,
}

/// Outcome of attempting a [`FastMatcher`] fast path.
#[derive(Debug)]
pub(crate) enum FastOutcome<T> {
    /// The fast path produced the complete, exact result.
    Done(T),
    /// The fast path declined (e.g. tight limit, prefix hit, or unsupported
    /// feature); caller must fall back to PCRE2.
    Fallback,
}

/// Compile-time classified bytecode fast-path matcher or pre-filter.
#[derive(Debug)]
pub(crate) enum FastMatcher {
    /// Unanchored single character class or `+`-repeated character class
    /// (8-bit, non-UTF, non-UCP, no captures, no marks).
    ByteClass {
        map: [u8; 32],
        repeat_plus: bool,
        exact_bytes: SmallBytes,
    },
    /// Anchored `^(class)+$` / `^(class)*$` (or `\A...\z` / `\Z`),
    /// 8-bit, non-UTF, non-UCP, no captures, no marks.
    AnchoredClass {
        map: [u8; 32],
        min_one: bool,
        dollar_allows_trailing_lf: bool,
        /// True when the quantifier opcode is possessive (including PCRE2
        /// auto-possessified), meaning PCRE2 performs zero backtracking on
        /// mismatch so `backtrack_limit >= 2` suffices.
        possessive: bool,
    },
    /// Exact non-empty case-sensitive literal byte sequence, optionally
    /// anchored at start (`^`/`\A`) and/or end (`$`/`\z`/`\Z`),
    /// 8-bit, non-UTF, non-UCP, no captures, no marks.
    Literal {
        finder: Finder<'static>,
        bytes: Box<[u8]>,
        anchored_start: bool,
        anchored_end: bool,
        dollar_allows_trailing_lf: bool,
    },
    /// General single-branch pattern starting with a `>= 2`-byte case-sensitive
    /// literal sequence of `OP_CHAR`s (even under `/u` and with captures or
    /// quantifiers). Used purely as a no-match short-circuit before touching
    /// PCRE2 or `MatchData`.
    PrefixFilter {
        finder: Finder<'static>,
        anchored_start: bool,
        max_lookbehind: u16,
    },
}

/// Quantifier shape of a single class atom.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RepeatKind {
    Once,
    Plus { possessive: bool },
    Star { possessive: bool },
}

/// Inspects a compiled PCRE2 pattern once at compile time and returns
/// `(has_mark, fast_matcher)`.
pub(crate) fn analyze(real: RealCode<'_, u8>, custom_tables: bool) -> (bool, Option<FastMatcher>) {
    let header = real.header;
    let code = real.code;
    let utf_overall = header.overall_options & PCRE2_UTF != 0;
    let has_mark = scan_has_mark(code, utf_overall);
    let fast = classify(header, code, utf_overall, has_mark, custom_tables);
    (has_mark, fast)
}

/// Walks compiled bytecode to detect any `(*MARK)` or named backtracking verb.
fn scan_has_mark(code: &[u8], utf: bool) -> bool {
    let mut idx = 0;
    while idx < code.len() {
        match code[idx] {
            OP_END => break,
            OP_MARK | OP_PRUNE_ARG | OP_SKIP_ARG | OP_THEN_ARG | OP_COMMIT_ARG => return true,
            _ => {
                let next = reader::next_item(code, idx, utf);
                if next <= idx {
                    // Defensive: never loop infinitely on unexpected bytecode.
                    return true;
                }
                idx = next;
            }
        }
    }
    false
}

/// Classifies compiled bytecode into a [`FastMatcher`] if all soundness
/// preconditions hold.
fn classify(
    header: &Header,
    code: &[u8],
    utf_overall: bool,
    has_mark: bool,
    custom_tables: bool,
) -> Option<FastMatcher> {
    if custom_tables
        || header.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE == 0
        || header.limit_match != u32::MAX
        || header.limit_depth != u32::MAX
        || header.limit_heap != u32::MAX
        || header.overall_options
            & (PCRE2_ENDANCHORED
                | PCRE2_FIRSTLINE
                | PCRE2_MATCH_INVALID_UTF
                | PCRE2_USE_OFFSET_LIMIT)
            != 0
        || header.flags & (PCRE2_NOTEMPTY_SET | PCRE2_NE_ATST_SET) != 0
    {
        return None;
    }

    // Must be a single top-level branch: `OP_BRA <link> <body> OP_KET <link> OP_END`.
    let bra_len = 1 + LINK_SIZE;
    if code.len() < 2 * bra_len + 1 || code[0] != OP_BRA {
        return None;
    }
    let ket = reader::link(code, 1);
    if ket < bra_len || ket + bra_len >= code.len() {
        return None;
    }
    if code[ket] != OP_KET || code[ket + bra_len] != OP_END {
        return None;
    }
    let body = &code[bra_len..ket];
    if body.is_empty() {
        return None;
    }

    let ucp = header.overall_options & PCRE2_UCP != 0;
    let explicit_anchored = header.compile_options & PCRE2_ANCHORED != 0;

    // Exact 8-bit matchers: non-UTF, non-UCP, no marks, no captures, no `/A`.
    if !utf_overall && !ucp && !has_mark && header.top_bracket == 0 && !explicit_anchored {
        if let Some(m) = classify_byte_class(body) {
            return Some(m);
        }
        if let Some(m) = classify_anchored_class(body, header) {
            return Some(m);
        }
        if let Some(m) = classify_literal(body, header) {
            return Some(m);
        }
    }

    // General single-branch literal prefix pre-filter (works with `/u`,
    // captures, quantifiers, marks, etc.).
    classify_prefix_filter(code, bra_len, ket, utf_overall, header.max_lookbehind)
}

/// Attempts to classify `body` as [`FastMatcher::ByteClass`].
fn classify_byte_class(body: &[u8]) -> Option<FastMatcher> {
    let (map, repeat, consumed) = parse_class_atom(body, false)?;
    if consumed != body.len() {
        return None;
    }
    let repeat_plus = match repeat {
        RepeatKind::Once => false,
        RepeatKind::Plus { .. } => true,
        RepeatKind::Star { .. } => return None,
    };
    let exact_bytes = small_bytes_from_map(&map);
    Some(FastMatcher::ByteClass {
        map,
        repeat_plus,
        exact_bytes,
    })
}

/// Attempts to classify `body` as [`FastMatcher::AnchoredClass`].
fn classify_anchored_class(body: &[u8], header: &Header) -> Option<FastMatcher> {
    if body.len() < 3 || !matches!(body[0], OP_CIRC | OP_SOD) {
        return None;
    }
    let (map, repeat, consumed) = parse_class_atom(&body[1..], true)?;
    let (min_one, possessive) = match repeat {
        RepeatKind::Plus { possessive } => (true, possessive),
        RepeatKind::Star { possessive } => (false, possessive),
        RepeatKind::Once => return None,
    };
    let rest = &body[1 + consumed..];
    if rest.len() != 1 {
        return None;
    }
    let dollar_allows_trailing_lf = parse_end_anchor(rest[0], header)?;
    Some(FastMatcher::AnchoredClass {
        map,
        min_one,
        dollar_allows_trailing_lf,
        possessive,
    })
}

/// Attempts to classify `body` as [`FastMatcher::Literal`].
fn classify_literal(body: &[u8], header: &Header) -> Option<FastMatcher> {
    let mut p = 0;
    let anchored_start = if matches!(body.first(), Some(&OP_CIRC | &OP_SOD)) {
        p = 1;
        true
    } else {
        false
    };
    let mut lit = Vec::new();
    while p + 1 < body.len() && body[p] == OP_CHAR {
        lit.push(body[p + 1]);
        p += 2;
    }
    if lit.is_empty() {
        return None;
    }
    let (anchored_end, dollar_allows_trailing_lf) = match body.len() - p {
        0 => (false, false),
        1 => (true, parse_end_anchor(body[p], header)?),
        _ => return None,
    };
    let finder = Finder::new(&lit).into_owned();
    Some(FastMatcher::Literal {
        finder,
        bytes: lit.into_boxed_slice(),
        anchored_start,
        anchored_end,
        dollar_allows_trailing_lf,
    })
}

/// Attempts to extract a `>= 2`-byte case-sensitive literal prefix from the
/// start of a single-branch pattern for [`FastMatcher::PrefixFilter`].
fn classify_prefix_filter(
    code: &[u8],
    bra_len: usize,
    ket: usize,
    utf_overall: bool,
    max_lookbehind: u16,
) -> Option<FastMatcher> {
    let mut p = bra_len;
    let anchored_start = if p < ket && matches!(code[p], OP_CIRC | OP_SOD) {
        p += 1;
        true
    } else {
        false
    };
    let mut prefix = Vec::new();
    while p < ket && code[p] == OP_CHAR {
        let next = reader::next_item(code, p, utf_overall);
        if next <= p + 1 || next > ket {
            break;
        }
        prefix.extend_from_slice(&code[p + 1..next]);
        p = next;
    }
    if prefix.len() < 2 {
        return None;
    }
    let finder = Finder::new(&prefix).into_owned();
    Some(FastMatcher::PrefixFilter {
        finder,
        anchored_start,
        max_lookbehind,
    })
}

/// Parses an end-of-subject anchor opcode (`OP_DOLL`, `OP_EOD`, `OP_EODN`).
/// Returns `Some(dollar_allows_trailing_lf)` when exact under LF newline rules.
fn parse_end_anchor(op: u8, header: &Header) -> Option<bool> {
    let is_lf = u32::from(header.newline_convention) == PCRE2_NEWLINE_LF;
    match op {
        OP_EOD => Some(false),
        OP_DOLL => {
            if header.overall_options & PCRE2_DOLLAR_ENDONLY != 0 {
                Some(false)
            } else if is_lf {
                Some(true)
            } else {
                None
            }
        }
        OP_EODN => is_lf.then_some(true),
        _ => None,
    }
}

/// Parses a single 8-bit character class / literal / shorthand atom and its
/// optional greedy or possessive `+` (or `*` when `allow_star`) quantifier.
/// Returns `(bitmap, repeat_kind, bytes_consumed)`.
#[allow(clippy::too_many_lines)]
fn parse_class_atom(body: &[u8], allow_star: bool) -> Option<([u8; 32], RepeatKind, usize)> {
    let &op = body.first()?;
    match op {
        OP_CLASS | OP_NCLASS => {
            if body.len() < 1 + CLASS_MAP_SIZE {
                return None;
            }
            let mut map = [0u8; 32];
            map.copy_from_slice(&body[1..=CLASS_MAP_SIZE]);
            let next = body.get(1 + CLASS_MAP_SIZE).copied();
            match next {
                Some(OP_CRPLUS) => Some((
                    map,
                    RepeatKind::Plus { possessive: false },
                    2 + CLASS_MAP_SIZE,
                )),
                Some(OP_CRPOSPLUS) => Some((
                    map,
                    RepeatKind::Plus { possessive: true },
                    2 + CLASS_MAP_SIZE,
                )),
                Some(OP_CRSTAR) if allow_star => Some((
                    map,
                    RepeatKind::Star { possessive: false },
                    2 + CLASS_MAP_SIZE,
                )),
                Some(OP_CRPOSSTAR) if allow_star => Some((
                    map,
                    RepeatKind::Star { possessive: true },
                    2 + CLASS_MAP_SIZE,
                )),
                _ => Some((map, RepeatKind::Once, 1 + CLASS_MAP_SIZE)),
            }
        }
        OP_CHAR => {
            let &b = body.get(1)?;
            Some((single_map(b, false, false), RepeatKind::Once, 2))
        }
        OP_CHARI => {
            let &b = body.get(1)?;
            Some((single_map(b, true, false), RepeatKind::Once, 2))
        }
        OP_NOT => {
            let &b = body.get(1)?;
            Some((single_map(b, false, true), RepeatKind::Once, 2))
        }
        OP_NOTI => {
            let &b = body.get(1)?;
            Some((single_map(b, true, true), RepeatKind::Once, 2))
        }
        OP_PLUS | OP_POSPLUS => {
            let &b = body.get(1)?;
            Some((
                single_map(b, false, false),
                RepeatKind::Plus {
                    possessive: op == OP_POSPLUS,
                },
                2,
            ))
        }
        OP_STAR | OP_POSSTAR if allow_star => {
            let &b = body.get(1)?;
            Some((
                single_map(b, false, false),
                RepeatKind::Star {
                    possessive: op == OP_POSSTAR,
                },
                2,
            ))
        }
        OP_PLUSI | OP_POSPLUSI => {
            let &b = body.get(1)?;
            Some((
                single_map(b, true, false),
                RepeatKind::Plus {
                    possessive: op == OP_POSPLUSI,
                },
                2,
            ))
        }
        OP_STARI | OP_POSSTARI if allow_star => {
            let &b = body.get(1)?;
            Some((
                single_map(b, true, false),
                RepeatKind::Star {
                    possessive: op == OP_POSSTARI,
                },
                2,
            ))
        }
        OP_NOTPLUS | OP_NOTPOSPLUS => {
            let &b = body.get(1)?;
            Some((
                single_map(b, false, true),
                RepeatKind::Plus {
                    possessive: op == OP_NOTPOSPLUS,
                },
                2,
            ))
        }
        OP_NOTSTAR | OP_NOTPOSSTAR if allow_star => {
            let &b = body.get(1)?;
            Some((
                single_map(b, false, true),
                RepeatKind::Star {
                    possessive: op == OP_NOTPOSSTAR,
                },
                2,
            ))
        }
        OP_NOTPLUSI | OP_NOTPOSPLUSI => {
            let &b = body.get(1)?;
            Some((
                single_map(b, true, true),
                RepeatKind::Plus {
                    possessive: op == OP_NOTPOSPLUSI,
                },
                2,
            ))
        }
        OP_NOTSTARI | OP_NOTPOSSTARI if allow_star => {
            let &b = body.get(1)?;
            Some((
                single_map(b, true, true),
                RepeatKind::Star {
                    possessive: op == OP_NOTPOSSTARI,
                },
                2,
            ))
        }
        OP_DIGIT | OP_NOT_DIGIT | OP_WHITESPACE | OP_NOT_WHITESPACE | OP_WORDCHAR
        | OP_NOT_WORDCHAR => Some((shorthand_map(op)?, RepeatKind::Once, 1)),
        OP_TYPEPLUS | OP_TYPEPOSPLUS => {
            let &ctype = body.get(1)?;
            Some((
                shorthand_map(ctype)?,
                RepeatKind::Plus {
                    possessive: op == OP_TYPEPOSPLUS,
                },
                2,
            ))
        }
        OP_TYPESTAR | OP_TYPEPOSSTAR if allow_star => {
            let &ctype = body.get(1)?;
            Some((
                shorthand_map(ctype)?,
                RepeatKind::Star {
                    possessive: op == OP_TYPEPOSSTAR,
                },
                2,
            ))
        }
        _ => None,
    }
}

/// Builds a 32-byte class bitmap for a single byte (optionally ASCII-caseless
/// and/or negated), matching `DEFAULT_TABLES`.
fn single_map(b: u8, caseless: bool, negated: bool) -> [u8; 32] {
    let mut map = [if negated { 0xFF } else { 0x00 }; 32];
    let flip = DEFAULT_TABLES[FCC_OFFSET + usize::from(b)];
    if negated {
        clear_bit(&mut map, b);
        if caseless {
            clear_bit(&mut map, flip);
        }
    } else {
        set_bit(&mut map, b);
        if caseless {
            set_bit(&mut map, flip);
        }
    }
    map
}

/// Builds a 32-byte class bitmap for `\d`/`\D`/`\s`/`\S`/`\w`/`\W` straight
/// from PCRE2's C-locale `DEFAULT_TABLES`.
fn shorthand_map(op: u8) -> Option<[u8; 32]> {
    let (offset, invert) = match op {
        OP_DIGIT => (CBIT_DIGIT, false),
        OP_NOT_DIGIT => (CBIT_DIGIT, true),
        OP_WHITESPACE => (CBIT_SPACE, false),
        OP_NOT_WHITESPACE => (CBIT_SPACE, true),
        OP_WORDCHAR => (CBIT_WORD, false),
        OP_NOT_WORDCHAR => (CBIT_WORD, true),
        _ => return None,
    };
    let mut map = [0u8; 32];
    let src = &DEFAULT_TABLES[CBITS_OFFSET + offset..CBITS_OFFSET + offset + 32];
    if invert {
        for (dst, &byte) in map.iter_mut().zip(src) {
            *dst = !byte;
        }
    } else {
        map.copy_from_slice(src);
    }
    Some(map)
}

#[inline]
fn set_bit(map: &mut [u8; 32], b: u8) {
    map[usize::from(b >> 3)] |= 1 << (b & 7);
}

#[inline]
fn clear_bit(map: &mut [u8; 32], b: u8) {
    map[usize::from(b >> 3)] &= !(1 << (b & 7));
}

#[inline(always)]
#[allow(clippy::inline_always)]
fn in_map(map: &[u8; 32], b: u8) -> bool {
    map[usize::from(b >> 3)] & (1 << (b & 7)) != 0
}

/// Extracts `SmallBytes` when the bitmap has 1..=3 bits set.
fn small_bytes_from_map(map: &[u8; 32]) -> SmallBytes {
    let mut found = [0u8; 3];
    let mut count = 0usize;
    for (chunk_idx, &word) in map.iter().enumerate() {
        let mut bits = word;
        while bits != 0 {
            if count == 3 {
                return SmallBytes::Many;
            }
            let tz = bits.trailing_zeros() as usize;
            #[allow(clippy::cast_possible_truncation)]
            {
                found[count] = (chunk_idx * 8 + tz) as u8;
            }
            count += 1;
            bits &= bits - 1;
        }
    }
    match count {
        1 => SmallBytes::One(found[0]),
        2 => SmallBytes::Two(found[0], found[1]),
        3 => SmallBytes::Three(found[0], found[1], found[2]),
        _ => SmallBytes::Many,
    }
}

#[inline]
fn find_class_byte(map: &[u8; 32], exact_bytes: SmallBytes, haystack: &[u8]) -> Option<usize> {
    match exact_bytes {
        SmallBytes::One(b) => memchr::memchr(b, haystack),
        SmallBytes::Two(b1, b2) => memchr::memchr2(b1, b2, haystack),
        SmallBytes::Three(b1, b2, b3) => memchr::memchr3(b1, b2, b3, haystack),
        SmallBytes::Many => haystack.iter().position(|&b| in_map(map, b)),
    }
}

#[inline]
fn extend_class_run(
    map: &[u8; 32],
    exact_bytes: SmallBytes,
    subject: &[u8],
    start: usize,
) -> usize {
    let mut end = start + 1;
    let len = subject.len();
    match exact_bytes {
        SmallBytes::One(b) => {
            while end < len && subject[end] == b {
                end += 1;
            }
        }
        SmallBytes::Two(b1, b2) => {
            while end < len && (subject[end] == b1 || subject[end] == b2) {
                end += 1;
            }
        }
        SmallBytes::Three(b1, b2, b3) => {
            while end < len && (subject[end] == b1 || subject[end] == b2 || subject[end] == b3) {
                end += 1;
            }
        }
        SmallBytes::Many => {
            while end < len && in_map(map, subject[end]) {
                end += 1;
            }
        }
    }
    end
}

/// Validates UTF-8 rules for `PrefixFilter` when a `/u` pattern is about to
/// return a guaranteed no-match.
///
/// Only called AFTER the prefix search proved no match exists, so hits never
/// validate UTF-8 twice.
fn validate_utf_for_no_match(
    cfg: &MatchConfig,
    subject: &[u8],
    start: usize,
    max_lookbehind: u16,
) -> FastOutcome<Result<(), PregError>> {
    // Even with `known_valid_utf8`, a start offset inside a multi-byte UTF-8
    // character must report `PREG_BAD_UTF8_OFFSET_ERROR`.
    if start < subject.len() && subject[start] & 0xC0 == 0x80 {
        return FastOutcome::Done(Err(if start > 0 {
            PregError::BadUtf8Offset
        } else {
            PregError::BadUtf8
        }));
    }
    if !cfg.known_valid_utf8 {
        if start > 0 && max_lookbehind > 0 {
            // Let PCRE2 back up `max_lookbehind` characters before validating.
            return FastOutcome::Fallback;
        }
        if valid_utf(&subject[start..]).is_err() {
            return FastOutcome::Done(Err(PregError::BadUtf8));
        }
    }
    FastOutcome::Done(Ok(()))
}

impl FastMatcher {
    /// Checks `pcre.backtrack_limit` and `pcre.recursion_limit` before running
    /// any fast path; tight limits fall back to PCRE2 for exact limit errors.
    #[inline]
    pub(crate) fn limits_allow(&self, cfg: &MatchConfig, subject_len: usize) -> bool {
        if cfg.recursion_limit < 4 {
            return false;
        }
        let anchored_only = matches!(
            self,
            Self::AnchoredClass {
                possessive: true,
                ..
            } | Self::Literal {
                anchored_start: true,
                ..
            } | Self::PrefixFilter {
                anchored_start: true,
                ..
            }
        );
        if anchored_only {
            cfg.backtrack_limit >= 2
        } else {
            u64::from(cfg.backtrack_limit) > (subject_len as u64).saturating_add(2)
        }
    }

    /// Runs `PrefixFilter` as a no-match short-circuit.
    /// Returns `Done(Ok(()))` on guaranteed no-match, `Done(Err(e))` on UTF-8
    /// error, or `Fallback` if the prefix matched (run PCRE2).
    #[inline]
    fn check_prefix(
        finder: &Finder<'static>,
        anchored_start: bool,
        max_lookbehind: u16,
        is_utf: bool,
        cfg: &MatchConfig,
        subject: &[u8],
        start: usize,
    ) -> FastOutcome<Result<(), PregError>> {
        let absent = if anchored_start {
            start > 0 || !subject.starts_with(finder.needle())
        } else {
            finder.find(&subject[start..]).is_none()
        };
        if !absent {
            return FastOutcome::Fallback;
        }
        if is_utf {
            validate_utf_for_no_match(cfg, subject, start, max_lookbehind)
        } else {
            FastOutcome::Done(Ok(()))
        }
    }

    /// Finds the next exact match `(start, end)` at or after `pos` for
    /// `ByteClass`, `AnchoredClass`, or `Literal`.
    #[inline]
    fn find_exact(&self, subject: &[u8], pos: usize) -> Option<(usize, usize)> {
        match self {
            Self::ByteClass {
                map,
                repeat_plus,
                exact_bytes,
            } => {
                let rel = find_class_byte(map, *exact_bytes, &subject[pos..])?;
                let s = pos + rel;
                let e = if *repeat_plus {
                    extend_class_run(map, *exact_bytes, subject, s)
                } else {
                    s + 1
                };
                Some((s, e))
            }
            Self::AnchoredClass {
                map,
                min_one,
                dollar_allows_trailing_lf,
                ..
            } => {
                if pos != 0 {
                    return None;
                }
                let len = subject.len();
                let mut end = 0;
                while end < len && in_map(map, subject[end]) {
                    end += 1;
                }
                if end == len
                    || (*dollar_allows_trailing_lf && end + 1 == len && subject[end] == b'\n')
                {
                    (!*min_one || end >= 1).then_some((0, end))
                } else {
                    None
                }
            }
            Self::Literal {
                finder,
                bytes,
                anchored_start,
                anchored_end,
                dollar_allows_trailing_lf,
            } => {
                let len = subject.len();
                let blen = bytes.len();
                if *anchored_start {
                    if pos != 0 {
                        return None;
                    }
                    if *anchored_end {
                        if len == blen && subject == &**bytes {
                            return Some((0, blen));
                        }
                        if *dollar_allows_trailing_lf
                            && len == blen + 1
                            && subject[blen] == b'\n'
                            && subject[..blen] == **bytes
                        {
                            return Some((0, blen));
                        }
                        None
                    } else {
                        subject.starts_with(bytes).then_some((0, blen))
                    }
                } else if *anchored_end {
                    // Check the earlier end (`len - 1` before trailing `\n`)
                    // first because PCRE2 returns the leftmost match.
                    if *dollar_allows_trailing_lf && subject.last() == Some(&b'\n') {
                        let end = len - 1;
                        if end >= blen {
                            let s = end - blen;
                            if s >= pos && subject[s..end] == **bytes {
                                return Some((s, end));
                            }
                        }
                    }
                    if len >= blen {
                        let s = len - blen;
                        if s >= pos && subject[s..len] == **bytes {
                            return Some((s, len));
                        }
                    }
                    None
                } else {
                    let rel = finder.find(&subject[pos..])?;
                    let s = pos + rel;
                    Some((s, s + blen))
                }
            }
            Self::PrefixFilter { .. } => None,
        }
    }

    /// Fast path for single-match (`preg_match` / `match_first_at`).
    #[inline]
    pub(crate) fn try_match_first(
        &self,
        is_utf: bool,
        cfg: &MatchConfig,
        subject: &[u8],
        start: usize,
    ) -> FastOutcome<Result<Option<(usize, usize)>, PregError>> {
        if !self.limits_allow(cfg, subject.len()) {
            return FastOutcome::Fallback;
        }
        if let Self::PrefixFilter {
            finder,
            anchored_start,
            max_lookbehind,
        } = self
        {
            return match Self::check_prefix(
                finder,
                *anchored_start,
                *max_lookbehind,
                is_utf,
                cfg,
                subject,
                start,
            ) {
                FastOutcome::Done(Ok(())) => FastOutcome::Done(Ok(None)),
                FastOutcome::Done(Err(e)) => FastOutcome::Done(Err(e)),
                FastOutcome::Fallback => FastOutcome::Fallback,
            };
        }
        FastOutcome::Done(Ok(self.find_exact(subject, start)))
    }

    /// Fast path for `preg_match_all` appending `(start, end)` pairs to `flat`.
    pub(crate) fn try_match_all_flat(
        &self,
        is_utf: bool,
        cfg: &MatchConfig,
        subject: &[u8],
        start: usize,
        flat: &mut Vec<usize>,
    ) -> FastOutcome<(usize, PregError)> {
        if !self.limits_allow(cfg, subject.len()) {
            return FastOutcome::Fallback;
        }
        match self {
            Self::PrefixFilter {
                finder,
                anchored_start,
                max_lookbehind,
            } => match Self::check_prefix(
                finder,
                *anchored_start,
                *max_lookbehind,
                is_utf,
                cfg,
                subject,
                start,
            ) {
                FastOutcome::Done(Ok(())) => FastOutcome::Done((0, PregError::NoError)),
                FastOutcome::Done(Err(e)) => FastOutcome::Done((0, e)),
                FastOutcome::Fallback => FastOutcome::Fallback,
            },
            Self::ByteClass {
                map,
                repeat_plus,
                exact_bytes,
            } => {
                let mut pos = start;
                let mut matched = 0usize;
                while let Some(rel) = find_class_byte(map, *exact_bytes, &subject[pos..]) {
                    let s = pos + rel;
                    let e = if *repeat_plus {
                        extend_class_run(map, *exact_bytes, subject, s)
                    } else {
                        s + 1
                    };
                    flat.push(s);
                    flat.push(e);
                    matched += 1;
                    pos = e;
                }
                FastOutcome::Done((matched, PregError::NoError))
            }
            Self::AnchoredClass { .. } => {
                if let Some((s, e)) = self.find_exact(subject, start) {
                    flat.push(s);
                    flat.push(e);
                    FastOutcome::Done((1, PregError::NoError))
                } else {
                    FastOutcome::Done((0, PregError::NoError))
                }
            }
            Self::Literal {
                finder,
                bytes,
                anchored_start: false,
                anchored_end: false,
                ..
            } => {
                let blen = bytes.len();
                let mut pos = start;
                let mut matched = 0usize;
                while let Some(rel) = finder.find(&subject[pos..]) {
                    let s = pos + rel;
                    let e = s + blen;
                    flat.push(s);
                    flat.push(e);
                    matched += 1;
                    pos = e;
                }
                FastOutcome::Done((matched, PregError::NoError))
            }
            Self::Literal { .. } => {
                let mut pos = start;
                let mut matched = 0usize;
                while let Some((s, e)) = self.find_exact(subject, pos) {
                    flat.push(s);
                    flat.push(e);
                    matched += 1;
                    pos = e;
                }
                FastOutcome::Done((matched, PregError::NoError))
            }
        }
    }

    /// Zero-allocation fast path for count-only `preg_match_all`.
    pub(crate) fn try_match_all_count(
        &self,
        is_utf: bool,
        cfg: &MatchConfig,
        subject: &[u8],
        start: usize,
    ) -> FastOutcome<(usize, PregError)> {
        if !self.limits_allow(cfg, subject.len()) {
            return FastOutcome::Fallback;
        }
        match self {
            Self::PrefixFilter {
                finder,
                anchored_start,
                max_lookbehind,
            } => match Self::check_prefix(
                finder,
                *anchored_start,
                *max_lookbehind,
                is_utf,
                cfg,
                subject,
                start,
            ) {
                FastOutcome::Done(Ok(())) => FastOutcome::Done((0, PregError::NoError)),
                FastOutcome::Done(Err(e)) => FastOutcome::Done((0, e)),
                FastOutcome::Fallback => FastOutcome::Fallback,
            },
            Self::ByteClass {
                map,
                repeat_plus: false,
                exact_bytes,
            } => {
                let hay = &subject[start..];
                let count = match *exact_bytes {
                    SmallBytes::One(b) => memchr::memchr_iter(b, hay).count(),
                    SmallBytes::Two(b1, b2) => memchr::memchr2_iter(b1, b2, hay).count(),
                    SmallBytes::Three(b1, b2, b3) => memchr::memchr3_iter(b1, b2, b3, hay).count(),
                    SmallBytes::Many => hay.iter().filter(|&&b| in_map(map, b)).count(),
                };
                FastOutcome::Done((count, PregError::NoError))
            }
            Self::ByteClass {
                map,
                repeat_plus: true,
                exact_bytes,
            } => {
                let mut pos = start;
                let mut matched = 0usize;
                while let Some(rel) = find_class_byte(map, *exact_bytes, &subject[pos..]) {
                    pos = extend_class_run(map, *exact_bytes, subject, pos + rel);
                    matched += 1;
                }
                FastOutcome::Done((matched, PregError::NoError))
            }
            Self::AnchoredClass { .. } => {
                let count = usize::from(self.find_exact(subject, start).is_some());
                FastOutcome::Done((count, PregError::NoError))
            }
            Self::Literal {
                finder,
                anchored_start: false,
                anchored_end: false,
                ..
            } => FastOutcome::Done((
                finder.find_iter(&subject[start..]).count(),
                PregError::NoError,
            )),
            Self::Literal { .. } => {
                let mut pos = start;
                let mut matched = 0usize;
                while let Some((_, e)) = self.find_exact(subject, pos) {
                    matched += 1;
                    pos = e;
                }
                FastOutcome::Done((matched, PregError::NoError))
            }
        }
    }

    /// Fast path for `replace_loop` (pre-filter for all substitutions;
    /// single-pass replacement when `plain_literal` is `Some(repl)`).
    ///
    /// Caller must have already handled `limit == 0`.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn try_replace(
        &self,
        is_utf: bool,
        cfg: &MatchConfig,
        subject: &[u8],
        mut limit: usize,
        plain_literal: Option<&[u8]>,
        spare: &Cell<Vec<u8>>,
    ) -> FastOutcome<ReplaceSplit> {
        if !self.limits_allow(cfg, subject.len()) {
            return FastOutcome::Fallback;
        }
        if let Self::PrefixFilter {
            finder,
            anchored_start,
            max_lookbehind,
        } = self
        {
            return match Self::check_prefix(
                finder,
                *anchored_start,
                *max_lookbehind,
                is_utf,
                cfg,
                subject,
                0,
            ) {
                FastOutcome::Done(Ok(())) => FastOutcome::Done(ReplaceSplit {
                    result: Ok(None),
                    count: 0,
                }),
                FastOutcome::Done(Err(e)) => FastOutcome::Done(ReplaceSplit {
                    result: Err(e),
                    count: 0,
                }),
                FastOutcome::Fallback => FastOutcome::Fallback,
            };
        }

        // Exact matcher: check first match first (0-match skips even callbacks
        // and complex replacement parsing).
        let Some((first_s, first_e)) = self.find_exact(subject, 0) else {
            return FastOutcome::Done(ReplaceSplit {
                result: Ok(None),
                count: 0,
            });
        };
        let Some(repl) = plain_literal else {
            return FastOutcome::Fallback;
        };

        let mut buf = spare.take();
        buf.clear();
        let new_len = first_s.saturating_add(repl.len());
        buf.reserve(new_len.saturating_mul(2));
        buf.extend_from_slice(&subject[..first_s]);
        if !repl.is_empty() {
            buf.extend_from_slice(repl);
        }
        let mut replaced = 1usize;
        let mut last_end = first_e;
        limit -= 1;

        match self {
            Self::AnchoredClass { .. } => {}
            Self::ByteClass {
                map,
                repeat_plus,
                exact_bytes,
            } => {
                while limit > 0 {
                    let Some(offset) = find_class_byte(map, *exact_bytes, &subject[last_end..])
                    else {
                        break;
                    };
                    let s = last_end + offset;
                    let e = if *repeat_plus {
                        extend_class_run(map, *exact_bytes, subject, s)
                    } else {
                        s + 1
                    };
                    buf.extend_from_slice(&subject[last_end..s]);
                    if !repl.is_empty() {
                        buf.extend_from_slice(repl);
                    }
                    replaced += 1;
                    last_end = e;
                    limit -= 1;
                }
            }
            Self::Literal {
                finder,
                bytes,
                anchored_start: false,
                anchored_end: false,
                ..
            } => {
                let blen = bytes.len();
                while limit > 0 {
                    let Some(offset) = finder.find(&subject[last_end..]) else {
                        break;
                    };
                    let s = last_end + offset;
                    buf.extend_from_slice(&subject[last_end..s]);
                    if !repl.is_empty() {
                        buf.extend_from_slice(repl);
                    }
                    replaced += 1;
                    last_end = s + blen;
                    limit -= 1;
                }
            }
            Self::Literal { .. } => {
                while limit > 0 {
                    let Some((s, e)) = self.find_exact(subject, last_end) else {
                        break;
                    };
                    buf.extend_from_slice(&subject[last_end..s]);
                    if !repl.is_empty() {
                        buf.extend_from_slice(repl);
                    }
                    replaced += 1;
                    last_end = e;
                    limit -= 1;
                }
            }
            Self::PrefixFilter { .. } => unreachable!(),
        }

        FastOutcome::Done(ReplaceSplit {
            result: Ok(Some((buf, last_end))),
            count: replaced,
        })
    }

    /// Fast path for `split_spans` when `run == true` (`limit_val == -1` or
    /// `limit_val > 1`).
    #[allow(clippy::too_many_lines)]
    pub(crate) fn try_split_spans(
        &self,
        is_utf: bool,
        cfg: &MatchConfig,
        subject: &[u8],
        limit_val: i64,
        flags: i64,
        out: &mut Vec<(usize, usize)>,
    ) -> FastOutcome<Result<bool, PregError>> {
        if !self.limits_allow(cfg, subject.len()) {
            return FastOutcome::Fallback;
        }
        let no_empty = flags & PREG_SPLIT_NO_EMPTY != 0;
        let offset_capture = flags & PREG_SPLIT_OFFSET_CAPTURE != 0;

        match self {
            Self::PrefixFilter {
                finder,
                anchored_start,
                max_lookbehind,
            } => match Self::check_prefix(
                finder,
                *anchored_start,
                *max_lookbehind,
                is_utf,
                cfg,
                subject,
                0,
            ) {
                FastOutcome::Done(Ok(())) => {
                    let mut whole_tail = false;
                    if !no_empty || !subject.is_empty() {
                        out.push((0, subject.len()));
                        whole_tail = !offset_capture;
                    }
                    FastOutcome::Done(Ok(whole_tail))
                }
                FastOutcome::Done(Err(e)) => FastOutcome::Done(Err(e)),
                FastOutcome::Fallback => FastOutcome::Fallback,
            },
            Self::AnchoredClass { .. } => FastOutcome::Fallback,
            Self::ByteClass {
                map,
                repeat_plus,
                exact_bytes,
            } => {
                let mut rem = limit_val;
                let mut last_match = 0usize;
                while rem == -1 || rem > 1 {
                    let Some(rel) = find_class_byte(map, *exact_bytes, &subject[last_match..])
                    else {
                        break;
                    };
                    let s = last_match + rel;
                    let e = if *repeat_plus {
                        extend_class_run(map, *exact_bytes, subject, s)
                    } else {
                        s + 1
                    };
                    if !no_empty || s != last_match {
                        out.push((last_match, s));
                        if rem != -1 {
                            rem -= 1;
                        }
                    }
                    last_match = e;
                }
                let mut whole_tail = false;
                if !no_empty || last_match < subject.len() {
                    out.push((last_match, subject.len()));
                    whole_tail = last_match == 0 && !offset_capture;
                }
                FastOutcome::Done(Ok(whole_tail))
            }
            Self::Literal {
                finder,
                bytes,
                anchored_start: false,
                anchored_end: false,
                ..
            } => {
                let blen = bytes.len();
                let mut rem = limit_val;
                let mut last_match = 0usize;
                while rem == -1 || rem > 1 {
                    let Some(rel) = finder.find(&subject[last_match..]) else {
                        break;
                    };
                    let s = last_match + rel;
                    if !no_empty || s != last_match {
                        out.push((last_match, s));
                        if rem != -1 {
                            rem -= 1;
                        }
                    }
                    last_match = s + blen;
                }
                let mut whole_tail = false;
                if !no_empty || last_match < subject.len() {
                    out.push((last_match, subject.len()));
                    whole_tail = last_match == 0 && !offset_capture;
                }
                FastOutcome::Done(Ok(whole_tail))
            }
            Self::Literal { .. } => {
                let mut rem = limit_val;
                let mut last_match = 0usize;
                while rem == -1 || rem > 1 {
                    let Some((s, e)) = self.find_exact(subject, last_match) else {
                        break;
                    };
                    if !no_empty || s != last_match {
                        out.push((last_match, s));
                        if rem != -1 {
                            rem -= 1;
                        }
                    }
                    last_match = e;
                }
                let mut whole_tail = false;
                if !no_empty || last_match < subject.len() {
                    out.push((last_match, subject.len()));
                    whole_tail = last_match == 0 && !offset_capture;
                }
                FastOutcome::Done(Ok(whole_tail))
            }
        }
    }

    /// Fast path for `preg_grep` testing a single subject.
    #[inline]
    pub(crate) fn try_grep_one(
        &self,
        is_utf: bool,
        cfg: &MatchConfig,
        subject: &[u8],
    ) -> FastOutcome<Result<bool, PregError>> {
        match self.try_match_first(is_utf, cfg, subject, 0) {
            FastOutcome::Done(Ok(opt)) => FastOutcome::Done(Ok(opt.is_some())),
            FastOutcome::Done(Err(e)) => FastOutcome::Done(Err(e)),
            FastOutcome::Fallback => FastOutcome::Fallback,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{self, MatchContext, MatchData};
    use crate::matching::{
        match_all_count, match_all_flat, match_all_spans, match_first_at, MatchFailure,
    };
    use crate::regex::Regex;
    use crate::replace::{replace_split, replace_split_with, Replacement};
    use crate::split::{grep, grep_batch, split_spans};
    use crate::{PREG_SPLIT_DELIM_CAPTURE, PREG_SPLIT_NO_EMPTY, PREG_SPLIT_OFFSET_CAPTURE};

    /// Runs PCRE2 directly (bypassing `FastMatcher`) for single match at `start`.
    fn oracle_first(
        re: &Regex,
        cfg: &MatchConfig,
        subject: &[u8],
        start: usize,
    ) -> Result<Option<(usize, usize)>, PregError> {
        let mut md = MatchData::acquire(re.capture_count() + 1).unwrap();
        let ctx = MatchContext::new(cfg.backtrack_limit, cfg.recursion_limit);
        let skip_utf = !re.is_utf()
            || (cfg.known_valid_utf8
                && (start == subject.len()
                    || subject.get(start).is_some_and(|b| b & 0xC0 != 0x80)));
        let opts = if skip_utf {
            engine::PCRE2_NO_UTF_CHECK
        } else {
            0
        };
        let rc = md.run(re.code(), subject, start, opts, &ctx);
        if rc >= 0 {
            let ov = md.ovector();
            Ok(Some((ov[0], ov[1])))
        } else if rc == engine::PCRE2_ERROR_NOMATCH {
            Ok(None)
        } else {
            Err(PregError::from_pcre2(rc))
        }
    }

    /// Runs PCRE2 directly for global matches `(s, e)` from `start`.
    fn oracle_all(
        re: &Regex,
        cfg: &MatchConfig,
        subject: &[u8],
        start: usize,
    ) -> (Vec<(usize, usize)>, PregError) {
        let mut md = MatchData::acquire(re.capture_count() + 1).unwrap();
        let ctx = MatchContext::new(cfg.backtrack_limit, cfg.recursion_limit);
        let mut out = Vec::new();
        let mut pos = start;
        let skip_utf = !re.is_utf()
            || (cfg.known_valid_utf8
                && (pos == subject.len() || subject.get(pos).is_some_and(|b| b & 0xC0 != 0x80)));
        let mut opts = if skip_utf {
            engine::PCRE2_NO_UTF_CHECK
        } else {
            0
        };
        loop {
            let mut rc = md.run(re.code(), subject, pos, opts, &ctx);
            opts = engine::PCRE2_NO_UTF_CHECK;
            if rc < 0 {
                let err = if rc == engine::PCRE2_ERROR_NOMATCH {
                    PregError::NoError
                } else {
                    PregError::from_pcre2(rc)
                };
                return (out, err);
            }
            loop {
                let (s, e) = (md.ovector()[0], md.ovector()[1]);
                out.push((s, e));
                pos = e;
                if e != s {
                    break;
                }
                rc = md.run(
                    re.code(),
                    subject,
                    pos,
                    engine::PCRE2_NO_UTF_CHECK
                        | engine::PCRE2_NOTEMPTY_ATSTART
                        | engine::PCRE2_ANCHORED,
                    &ctx,
                );
                if rc < 0 {
                    if rc != engine::PCRE2_ERROR_NOMATCH || pos >= subject.len() {
                        let err = if rc == engine::PCRE2_ERROR_NOMATCH {
                            PregError::NoError
                        } else {
                            PregError::from_pcre2(rc)
                        };
                        return (out, err);
                    }
                    pos += re.unit_length(subject, pos);
                    break;
                }
            }
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn classifies_all_expected_variants() {
        // ByteClass: Bytes1, Bytes2, Bytes3, Many
        let re = Regex::compile(b"/a/").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::ByteClass {
                repeat_plus: false,
                exact_bytes: SmallBytes::One(b'a'),
                ..
            })
        ));
        let re = Regex::compile(b"/a+/").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::ByteClass {
                repeat_plus: true,
                exact_bytes: SmallBytes::One(b'a'),
                ..
            })
        ));
        let re = Regex::compile(b"/a/i").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::ByteClass {
                repeat_plus: false,
                exact_bytes: SmallBytes::Two(b'A', b'a'),
                ..
            })
        ));
        let re = Regex::compile(b"/[,;:]+/").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::ByteClass {
                repeat_plus: true,
                exact_bytes: SmallBytes::Three(b',', b':', b';'),
                ..
            })
        ));
        let re = Regex::compile(b"/\\s+/").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::ByteClass {
                repeat_plus: true,
                exact_bytes: SmallBytes::Many,
                ..
            })
        ));
        let re = Regex::compile(b"/[^a-z]+/").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::ByteClass {
                repeat_plus: true,
                exact_bytes: SmallBytes::Many,
                ..
            })
        ));

        // AnchoredClass with and without /D
        let re = Regex::compile(b"/^\\d+$/").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::AnchoredClass {
                min_one: true,
                dollar_allows_trailing_lf: true,
                ..
            })
        ));
        let re = Regex::compile(b"/^[a-z]*$/D").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::AnchoredClass {
                min_one: false,
                dollar_allows_trailing_lf: false,
                ..
            })
        ));
        let re = Regex::compile(b"/\\A\\w+\\z/").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::AnchoredClass {
                min_one: true,
                dollar_allows_trailing_lf: false,
                ..
            })
        ));

        // Literal: unanchored, start-anchored, end-anchored, both
        let re = Regex::compile(b"/hello/").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::Literal {
                anchored_start: false,
                anchored_end: false,
                ..
            })
        ));
        let re = Regex::compile(b"/^hello/").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::Literal {
                anchored_start: true,
                anchored_end: false,
                ..
            })
        ));
        let re = Regex::compile(b"/hello$/").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::Literal {
                anchored_start: false,
                anchored_end: true,
                dollar_allows_trailing_lf: true,
                ..
            })
        ));
        let re = Regex::compile(b"/^hello$/D").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::Literal {
                anchored_start: true,
                anchored_end: true,
                dollar_allows_trailing_lf: false,
                ..
            })
        ));

        // PrefixFilter (including /u and captures)
        let re = Regex::compile(b"/foo(\\w+)/u").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::PrefixFilter {
                anchored_start: false,
                ..
            })
        ));
        let re = Regex::compile(b"/^https?:\\/\\//").unwrap();
        assert!(matches!(
            re.fast(),
            Some(FastMatcher::PrefixFilter {
                anchored_start: true,
                ..
            })
        ));

        // Disqualified patterns: alternation, NO_START_OPT, LIMIT_MATCH, lazy
        assert!(Regex::compile(b"/foo|bar/").unwrap().fast().is_none());
        assert!(Regex::compile(b"/(*NO_START_OPT)foo/")
            .unwrap()
            .fast()
            .is_none());
        assert!(Regex::compile(b"/(*LIMIT_MATCH=10)foo/")
            .unwrap()
            .fast()
            .is_none());
        assert!(Regex::compile(b"/(*LIMIT_DEPTH=10)foo/")
            .unwrap()
            .fast()
            .is_none());
        assert!(Regex::compile(b"/[a-z]+?/").unwrap().fast().is_none());
        assert!(Regex::compile(b"/ab+/").unwrap().fast().is_none());
        assert!(Regex::compile(b"/^\\d+$/m").unwrap().fast().is_none());

        // has_mark detection
        assert!(!Regex::compile(b"/foo(\\w+)/").unwrap().has_mark());
        assert!(Regex::compile(b"/(*MARK:x)foo/").unwrap().has_mark());
        assert!(Regex::compile(b"/foo(*PRUNE:y)bar/").unwrap().has_mark());
        assert!(Regex::compile(b"/foo(*SKIP:z)bar/").unwrap().has_mark());
        assert!(Regex::compile(b"/foo(*THEN:t)bar/").unwrap().has_mark());
        assert!(Regex::compile(b"/foo(*COMMIT:c)bar/").unwrap().has_mark());
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn exact_matchers_agree_with_pcre2_oracle() {
        let patterns: &[&[u8]] = &[
            b"/a/",
            b"/a+/",
            b"/a/i",
            b"/a+/i",
            b"/[,;:]+/",
            b"/\\d/",
            b"/\\d+/",
            b"/\\D+/",
            b"/\\s+/",
            b"/\\S+/",
            b"/\\w+/",
            b"/\\W+/",
            b"/[a-z0-9_]+/",
            b"/[^a-z]+/",
            b"/^\\d+$/",
            b"/^\\d+$/D",
            b"/^\\d*$/",
            b"/^\\d*$/D",
            b"/^\\s+$/",
            b"/^\\s*$/",
            b"/\\A[a-z]+\\z/",
            b"/\\A[a-z]+\\Z/",
            b"/hello/",
            b"/^hello/",
            b"/hello$/",
            b"/hello$/D",
            b"/^hello$/",
            b"/^hello$/D",
            b"/\\n$/",
            b"/^\\n$/",
            b"/^\\n$/D",
            b"/foo(\\w+)/",
            b"/^foo(\\w+)/",
        ];
        let subjects: &[&[u8]] = &[
            b"",
            b"\n",
            b"\n\n",
            b"a",
            b"aaa",
            b"AaA",
            b"12345",
            b"12345\n",
            b"12345\n\n",
            b"   \t\x0b\x0c\r\n",
            b"   \n",
            b"hello",
            b"hello\n",
            b"hello\n\n",
            b"xxhelloyyhello",
            b"xxhello\n",
            b"a,b;;c:::d",
            b"foo_bar baz foo123",
            b"no match here",
        ];
        let cfg = MatchConfig::default();

        for &pat in patterns {
            let re = Regex::compile(pat).unwrap();
            assert!(re.fast().is_some(), "expected FastMatcher for {pat:?}");
            for &subj in subjects {
                // Test first match at several offsets.
                for start in [0, 1, subj.len().saturating_sub(1), subj.len()] {
                    if start > subj.len() {
                        continue;
                    }
                    let expected = oracle_first(&re, &cfg, subj, start);
                    let got =
                        match_first_at(&re, &cfg, subj, true, i64::try_from(start).unwrap(), |m| {
                            m.span(0)
                        })
                        .unwrap();
                    match expected {
                        Ok(Some(span)) => {
                            assert_eq!(got.result, Ok(1), "{pat:?} {subj:?} @{start}");
                            assert_eq!(got.visited, Some(Some(span)), "{pat:?} {subj:?} @{start}");
                            assert_eq!(got.last_error, PregError::NoError);
                        }
                        Ok(None) => {
                            assert_eq!(got.result, Ok(0), "{pat:?} {subj:?} @{start}");
                            assert_eq!(got.visited, None);
                            assert_eq!(got.last_error, PregError::NoError);
                        }
                        Err(e) => {
                            assert_eq!(got.last_error, e);
                        }
                    }
                }

                // Test match_all_flat and match_all_count against oracle_all.
                let (exp_spans, exp_err) = oracle_all(&re, &cfg, subj, 0);
                let mut flat = Vec::new();
                let (got_n, got_err) = match_all_flat(&re, &cfg, subj, &mut flat).unwrap();
                assert_eq!(
                    (got_n, got_err),
                    (exp_spans.len(), exp_err),
                    "{pat:?} {subj:?}"
                );
                let width = 2 * (re.capture_count() + 1);
                for (i, &(es, ee)) in exp_spans.iter().enumerate() {
                    assert_eq!(
                        (flat[i * width], flat[i * width + 1]),
                        (es, ee),
                        "{pat:?} {subj:?} match {i}"
                    );
                }

                let (cnt, cnt_err, _) = match_all_count(&re, &cfg, subj).unwrap();
                assert_eq!(
                    (cnt, cnt_err),
                    (exp_spans.len(), exp_err),
                    "{pat:?} {subj:?}"
                );

                // Test match_all_spans agrees too.
                let sp = match_all_spans(&re, &cfg, subj, true, 0, 0);
                assert_eq!(sp.result(), Ok(exp_spans.len()), "{pat:?} {subj:?}");
            }
        }
    }

    #[test]
    fn prefix_filter_utf8_and_continuation_offset() {
        let re = Regex::compile(b"/foo(\\w+)/u").unwrap();
        assert!(matches!(re.fast(), Some(FastMatcher::PrefixFilter { .. })));
        let base = MatchConfig::default();
        let hinted = base.with_known_valid_utf8(true);

        // Invalid UTF-8 without prefix must still report BadUtf8 when unhinted.
        let got = match_first_at(&re, &base, b"bar\xffbaz", false, 0, |_| ()).unwrap();
        assert_eq!(got.last_error, PregError::BadUtf8);
        assert_eq!(got.result, Err(MatchFailure::Failed));
        assert!(!got.subject_valid_utf8);

        // Valid UTF-8 without prefix sets subject_valid_utf8 when start == 0.
        let s = "héllo world".as_bytes();
        let got = match_first_at(&re, &base, s, false, 0, |_| ()).unwrap();
        assert_eq!(got.result, Ok(0));
        assert_eq!(got.last_error, PregError::NoError);
        assert!(got.subject_valid_utf8);

        // Start offset on a continuation byte (offset 2 inside 'é' at bytes 1..3)
        // must report BadUtf8Offset even when known_valid_utf8 is true!
        for cfg in [base, hinted] {
            let got = match_first_at(&re, &cfg, s, false, 2, |_| ()).unwrap();
            assert_eq!(got.last_error, PregError::BadUtf8Offset);
            assert_eq!(got.result, Err(MatchFailure::Failed));
        }

        // Start offset 0 on leading continuation byte reports BadUtf8.
        let got = match_first_at(&re, &base, b"\x80abc", false, 0, |_| ()).unwrap();
        assert_eq!(got.last_error, PregError::BadUtf8);

        // Valid match still goes through PCRE2 and captures group 1.
        let got = match_first_at(&re, &base, "é foo_bar".as_bytes(), true, 0, |m| {
            m.group(1).map(<[u8]>::to_vec)
        })
        .unwrap();
        assert_eq!(got.result, Ok(1));
        assert_eq!(got.visited, Some(Some(b"_bar".to_vec())));
        assert!(got.subject_valid_utf8);
    }

    #[test]
    fn tight_backtrack_and_recursion_limits_bail_to_pcre2() {
        let re = Regex::compile(b"/hello/").unwrap();
        assert!(matches!(re.fast(), Some(FastMatcher::Literal { .. })));

        // backtrack_limit = 0 must trigger BacktrackLimit via PCRE2.
        let tight_bt = MatchConfig {
            backtrack_limit: 0,
            recursion_limit: 100_000,
            known_valid_utf8: false,
        };
        let got = match_first_at(&re, &tight_bt, b"hello", false, 0, |_| ()).unwrap();
        assert_eq!(
            (got.last_error, oracle_first(&re, &tight_bt, b"hello", 0)),
            (PregError::BacktrackLimit, Err(PregError::BacktrackLimit))
        );

        // recursion_limit = 0 must trigger RecursionLimit via PCRE2.
        let tight_rec = MatchConfig {
            backtrack_limit: 1_000_000,
            recursion_limit: 0,
            known_valid_utf8: false,
        };
        let got = match_first_at(&re, &tight_rec, b"hello", false, 0, |_| ()).unwrap();
        assert_eq!(
            (got.last_error, oracle_first(&re, &tight_rec, b"hello", 0)),
            (PregError::RecursionLimit, Err(PregError::RecursionLimit))
        );

        // Non-possessive AnchoredClass (/^\s+$/ where \n is in \s) with tight
        // backtrack_limit must bail and match PCRE2's exact BacktrackLimit!
        let ws = Regex::compile(b"/^\\s+$/").unwrap();
        let small_bt = MatchConfig {
            backtrack_limit: 3,
            recursion_limit: 100_000,
            known_valid_utf8: false,
        };
        let subj = b"          x";
        let expected = oracle_first(&ws, &small_bt, subj, 0);
        let got = match_first_at(&ws, &small_bt, subj, false, 0, |_| ()).unwrap();
        match expected {
            Err(e) => assert_eq!(got.last_error, e),
            Ok(Some(_)) => assert_eq!(got.result, Ok(1)),
            Ok(None) => assert_eq!(got.result, Ok(0)),
        }
    }

    #[test]
    fn replace_fast_paths_and_limit_zero() {
        let cfg = MatchConfig::default();

        // limit == 0 returns Ok(None) even on invalid UTF-8 and backtrack_limit = 0!
        let utf_re = Regex::compile(b"/a/u").unwrap();
        let tight = MatchConfig {
            backtrack_limit: 0,
            recursion_limit: 0,
            known_valid_utf8: false,
        };
        let out = replace_split(&utf_re, &tight, b"\xffa", &Replacement::parse(b"b"), 0);
        assert_eq!(out.result, Ok(None));
        assert_eq!(out.count, 0);

        // Fast literal and ByteClass replacements (empty and non-empty, with limits).
        type ReplaceCase<'a> = (&'a [u8], &'a [u8], &'a [u8], usize, &'a [u8], usize);
        let spare = Cell::new(Vec::new());
        let cases: &[ReplaceCase<'_>] = &[
            (b"/\\s+/", b"a   b\t\nc", b" ", usize::MAX, b"a b c", 2),
            (b"/[^a-z]/", b"a1b2c3", b"", usize::MAX, b"abc", 3),
            (b"/[^a-z]/", b"abc", b"", usize::MAX, b"abc", 0),
            (
                b"/foo/",
                b"foo bar foo baz foo",
                b"X",
                2,
                b"X bar X baz foo",
                2,
            ),
            (b"/^\\d+$/", b"123\n", b"N", usize::MAX, b"N\n", 1),
            (b"/^\\d+$/D", b"123\n", b"N", usize::MAX, b"123\n", 0),
            (
                b"/foo(\\w+)/u",
                b"nothing here",
                b"$1",
                usize::MAX,
                b"nothing here",
                0,
            ),
        ];
        for &(pat, subj, repl, limit, expected, exp_count) in cases {
            let re = Regex::compile(pat).unwrap();
            let split = replace_split_with(&re, &cfg, subj, repl, limit, &spare);
            assert_eq!(split.count, exp_count, "{pat:?} {subj:?}");
            let out = split.into_outcome(subj);
            assert_eq!(out.result.unwrap(), expected, "{pat:?} {subj:?}");
        }
    }

    #[test]
    fn split_fast_paths_handle_limit_and_flags() {
        let cfg = MatchConfig::default();
        let patterns: &[&[u8]] = &[b"/,/", b"/[\\s,]+/", b"/--/", b"/foo(\\w+)/"];
        let subjects: &[&[u8]] = &[
            b"",
            b",",
            b",a,,b,c,",
            b"a  , b  c",
            b"x--y----z--",
            b"no delim",
        ];
        let flag_combos = [
            0,
            PREG_SPLIT_NO_EMPTY,
            PREG_SPLIT_OFFSET_CAPTURE,
            PREG_SPLIT_DELIM_CAPTURE,
            PREG_SPLIT_NO_EMPTY | PREG_SPLIT_OFFSET_CAPTURE,
            PREG_SPLIT_NO_EMPTY | PREG_SPLIT_DELIM_CAPTURE | PREG_SPLIT_OFFSET_CAPTURE,
        ];
        for &pat in patterns {
            let re = Regex::compile(pat).unwrap();
            // Compare against a non-fast-path copy (NO_START_OPT disables FastMatcher).
            let mut no_opt_pat = b"/(*NO_START_OPT)".to_vec();
            no_opt_pat.extend_from_slice(&pat[1..]);
            let ref_re = Regex::compile(&no_opt_pat).unwrap();
            assert!(ref_re.fast().is_none());

            for &subj in subjects {
                for limit in [-2, -1, 0, 1, 2, 3, 10] {
                    for flags in flag_combos {
                        let mut got = Vec::new();
                        let got_tail = split_spans(&re, &cfg, subj, limit, flags, &mut got);
                        let mut exp = Vec::new();
                        let exp_tail = split_spans(&ref_re, &cfg, subj, limit, flags, &mut exp);
                        assert_eq!(
                            (got_tail, got),
                            (exp_tail, exp),
                            "pat={pat:?} subj={subj:?} limit={limit} flags={flags}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn grep_batch_matches_grep() {
        let cfg = MatchConfig::default();
        let re = Regex::compile(b"/^\\d+$/").unwrap();
        let items: [&[u8]; 4] = [b"123", b"abc", b"456\n", b""];
        assert_eq!(grep(&re, &cfg, items, false).unwrap(), vec![0, 2]);
        assert_eq!(grep(&re, &cfg, items, true).unwrap(), vec![1, 3]);

        let utf_re = Regex::compile(b"/foo(\\w+)/u").unwrap();
        let batch = [(b"foo1".as_slice(), true), (b"bar".as_slice(), true)];
        assert_eq!(grep_batch(&utf_re, &cfg, batch, false).unwrap(), vec![0]);
        assert_eq!(grep_batch(&utf_re, &cfg, batch, true).unwrap(), vec![1]);

        let bad_batch = [(b"bar".as_slice(), false), (b"\xff".as_slice(), false)];
        assert_eq!(
            grep_batch(&utf_re, &cfg, bad_batch, false),
            Err(PregError::BadUtf8)
        );
    }
}
