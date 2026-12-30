// Derived from php-src Zend/zend_language_scanner.l. Similarity metric to original: 20%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Marcus Boerger <helly@php.net>
//            Nuno Lopes <nlopess@php.net>
//            Scott MacVicar <scottmac@php.net>
//            Flex version authors:
//            Andi Gutmans <andi@php.net>
//            Zeev Suraski <zeev@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Literal value processing: numeric literals, escape sequences and heredoc
//! indentation removal, following `Zend/zend_language_scanner.l`.

use crate::token::TokenValue;
use std::borrow::Cow;

/// A non-fatal diagnostic raised while scanning (PHP's `E_COMPILE_WARNING` /
/// `E_DEPRECATED` from the scanner).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LexWarning {
    /// Severity of the diagnostic.
    pub kind: WarningKind,
    /// Message text, without the "Warning: " prefix.
    pub message: String,
    /// Line on which the diagnostic is reported.
    pub line: u32,
}

/// Severity of a [`LexWarning`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarningKind {
    /// `E_COMPILE_WARNING`.
    CompileWarning,
    /// `E_DEPRECATED`.
    Deprecated,
}

/// Whether `c` may start a label (`[a-zA-Z_\x80-\xff]`).
pub const fn is_label_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c >= 0x80
}

/// Whether `c` may continue a label (`[a-zA-Z0-9_\x80-\xff]`).
pub const fn is_label_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

/// Counts newlines the way `HANDLE_NEWLINES` does: every `\n`, and every `\r`
/// that is not followed by `\n` (looking past the end of `range` into `src`).
pub fn count_newlines(src: &[u8], start: usize, end: usize) -> u32 {
    let s = &src[start..end];
    // One vectorised search for both line-break bytes (doc comments are
    // most of the bytes counted: a byte-wise count and a separate `\r`
    // test cost some 3 instructions a byte); only a run with a `\r` needs
    // the per-byte rule for a lone `\r`.
    let mut lf = 0usize;
    let mut cr = false;
    for at in memchr::memchr2_iter(b'\n', b'\r', s) {
        if s[at] == b'\r' {
            cr = true;
            break;
        }
        lf += 1;
    }
    if !cr {
        return u32::try_from(lf).unwrap_or(u32::MAX);
    }
    let lf = memchr::memchr_iter(b'\n', s).count();
    let mut n = u32::try_from(lf).unwrap_or(u32::MAX);
    {
        for (k, &c) in s.iter().enumerate() {
            // A `\r` not followed by `\n` (looking past `end`, into the
            // rest of `src`) is a line break of its own.
            if c == b'\r' && src.get(start + k + 1) != Some(&b'\n') {
                n = n.saturating_add(1);
            }
        }
    }
    n
}

/// Overflowing prefixed literal to float, rounding step by step like
/// `zend_hex_strtod` / `zend_oct_strtod` / `zend_bin_strtod`
/// (`Zend/zend_strtod.c`). The octal and binary loops compute
/// `value * base + c - '0'`, i.e. add the ASCII code before subtracting
/// `'0'`, which rounds differently once `value` exceeds 2^53.
///
/// Underscores (`b'_'`) are skipped in place with zero heap allocation.
fn accumulate_float(digits: &[u8], radix: u32) -> f64 {
    let mut value = 0f64;
    for &c in digits {
        if c == b'_' {
            continue;
        }
        let Some(d) = char::from(c).to_digit(radix) else {
            break;
        };
        value = if radix == 16 {
            value * 16.0 + f64::from(d)
        } else {
            (value * f64::from(radix) + f64::from(c)) - f64::from(b'0')
        };
    }
    value
}

/// Parses an unsigned integer in `radix` directly from `digits`, skipping
/// `b'_'` separators in place with zero heap allocation. Returns `None` on
/// overflow past `i64::MAX` or on any non-digit byte.
fn parse_i64_radix(digits: &[u8], radix: u32) -> Option<i64> {
    let mut value: i64 = 0;
    let base = i64::from(radix);
    for &c in digits {
        if c == b'_' {
            continue;
        }
        let d = char::from(c).to_digit(radix)?;
        value = value.checked_mul(base)?.checked_add(i64::from(d))?;
    }
    Some(value)
}

#[cold]
#[inline(never)]
fn parse_float_heap(text: &[u8]) -> f64 {
    let mut buf = Vec::with_capacity(text.len());
    for &c in text {
        if c != b'_' {
            buf.push(c);
        }
    }
    std::str::from_utf8(&buf)
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0)
}

/// Parses a decimal float literal (`DNUM` / `EXPONENT_DNUM`), underscores
/// allowed.
///
/// # Observability invariant
///
/// Underscore-free literals parse straight from `text` with zero allocation;
/// literals with `b'_'` strip underscores into a 64-byte stack buffer (falling
/// back to a heap `Vec<u8>` only when more than 64 non-underscore bytes are
/// present). Rust's `f64::from_str` accepts `.5`, `1.`, and `1.e3` directly
/// with identical IEEE-754 rounding, so results are bit-for-bit identical to
/// normalizing into a heap `String`.
pub fn parse_float_literal(text: &[u8]) -> f64 {
    if memchr::memchr(b'_', text).is_none() {
        return std::str::from_utf8(text)
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
    }
    let mut buf = [0u8; 64];
    let mut len = 0usize;
    for &c in text {
        if c == b'_' {
            continue;
        }
        if len == buf.len() {
            return parse_float_heap(text);
        }
        buf[len] = c;
        len += 1;
    }
    std::str::from_utf8(&buf[..len])
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0)
}

/// Result of scanning a decimal integer literal (`LNUM`).
#[derive(Clone, Debug, PartialEq)]
pub struct LnumResult {
    /// The value (an integer or, on overflow, a float).
    pub value: TokenValue,
    /// Whether the literal was an invalid octal literal (contains 8 or 9).
    pub invalid_octal: bool,
}

/// Parses a decimal (or legacy octal) integer literal, overflowing to float
/// like the Zend scanner.
///
/// # Observability invariant
///
/// Skips `b'_'` separators in place with zero heap allocation, preserving
/// exact legacy octal truncation at the first `8`/`9` (`invalid_octal`),
/// `i64::MAX` overflow to `f64` via `zend_oct_strtod` / decimal float parsing,
/// and `TokenKind::LNumber` vs `TokenKind::DNumber` classification.
pub fn parse_lnum(text: &[u8]) -> LnumResult {
    if text.len() == 1 {
        let c = text[0];
        if c.is_ascii_digit() {
            return LnumResult {
                value: TokenValue::Int(i64::from(c - b'0')),
                invalid_octal: false,
            };
        }
    }
    if text.first() == Some(&b'0') {
        let mut invalid_octal = false;
        let mut trunc = text.len();
        for (i, &c) in text.iter().enumerate() {
            if c == b'8' || c == b'9' {
                invalid_octal = true;
                trunc = i;
                break;
            }
        }
        let digits = &text[..trunc];
        let value = match parse_i64_radix(digits, 8) {
            Some(v) => TokenValue::Int(v),
            None => TokenValue::Float(accumulate_float(digits, 8)),
        };
        return LnumResult {
            value,
            invalid_octal,
        };
    }
    let mut value: i64 = 0;
    for &c in text {
        if c == b'_' {
            continue;
        }
        if !c.is_ascii_digit() {
            return LnumResult {
                value: TokenValue::Float(parse_float_literal(text)),
                invalid_octal: false,
            };
        }
        match value
            .checked_mul(10)
            .and_then(|v| v.checked_add(i64::from(c - b'0')))
        {
            Some(v) => value = v,
            None => {
                return LnumResult {
                    value: TokenValue::Float(parse_float_literal(text)),
                    invalid_octal: false,
                };
            }
        }
    }
    LnumResult {
        value: TokenValue::Int(value),
        invalid_octal: false,
    }
}

/// Parses a prefixed integer literal (`0x`, `0o` or `0b`, prefix included),
/// overflowing to float like the Zend scanner.
///
/// # Observability invariant
///
/// Skips leading zeros and `b'_'` separators in place with zero heap
/// allocation, overflowing past `i64::MAX` through `accumulate_float` to
/// match `zend_hex_strtod` / `zend_oct_strtod` / `zend_bin_strtod` bit-for-bit.
pub fn parse_prefixed_int(text: &[u8], radix: u32) -> TokenValue {
    let body = &text[2..];
    let start = body
        .iter()
        .position(|&c| c != b'0' && c != b'_')
        .unwrap_or(body.len());
    let tail = &body[start..];
    if tail.is_empty() {
        return TokenValue::Int(0);
    }
    match parse_i64_radix(tail, radix) {
        Some(v) => TokenValue::Int(v),
        None => TokenValue::Float(accumulate_float(tail, radix)),
    }
}

/// Processes the contents of a single-quoted string: only `\\` and `\'` are
/// escapes.
///
/// Returns `Cow::Borrowed(body)` with zero allocation when `body` contains no
/// backslash.
pub fn unescape_single_quoted(body: &[u8]) -> Cow<'_, [u8]> {
    let Some(first) = memchr::memchr(b'\\', body) else {
        return Cow::Borrowed(body);
    };
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0;
    let mut bs = first;
    // Copy each run up to the next backslash in one piece.
    loop {
        out.extend_from_slice(&body[i..bs]);
        let Some(&n) = body.get(bs + 1) else {
            // A trailing lone backslash is kept.
            out.push(b'\\');
            return Cow::Owned(out);
        };
        if n != b'\\' && n != b'\'' {
            out.push(b'\\');
        }
        out.push(n);
        i = bs + 2;
        match memchr::memchr(b'\\', &body[i..]) {
            Some(k) => bs = i + k,
            None => break,
        }
    }
    out.extend_from_slice(&body[i..]);
    Cow::Owned(out)
}

/// Error from [`unescape_double_quoted`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EscapeError {
    /// PHP's error message.
    pub message: &'static str,
    /// Number of newlines that were counted before the error.
    pub newlines_before: u32,
}

/// Output of [`unescape_double_quoted`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unescaped<'a> {
    /// The processed bytes (`Cow::Borrowed` when no backslash was present).
    pub bytes: Cow<'a, [u8]>,
    /// Octal overflow warnings: (message, newlines before the escape).
    pub warnings: Vec<(String, u32)>,
}

fn is_hex(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

fn is_oct(c: u8) -> bool {
    (b'0'..=b'7').contains(&c)
}

/// Resolves escape sequences in double-quoted, backtick and heredoc string
/// content (`zend_scan_escape_string`). `quote` is `b'"'`, `` b'`' `` or 0 for
/// heredocs.
///
/// # Observability invariant
///
/// When `s` contains no backslash, no escape sequence, octal overflow warning,
/// or `\u{...}` error can occur, so `Unescaped { bytes: Cow::Borrowed(s),
/// warnings: Vec::new() }` is returned with zero allocation.
#[allow(clippy::too_many_lines)]
pub fn unescape_double_quoted(
    s: &[u8],
    quote: u8,
    warn_octal: bool,
) -> Result<Unescaped<'_>, EscapeError> {
    let Some(first_bs) = memchr::memchr(b'\\', s) else {
        return Ok(Unescaped {
            bytes: Cow::Borrowed(s),
            warnings: Vec::new(),
        });
    };
    let at = |i: usize| -> u8 { s.get(i).copied().unwrap_or(0) };
    let mut out = Vec::with_capacity(s.len());
    let mut warnings = Vec::new();
    let mut newlines = 0u32;
    let end = s.len();
    let mut i = first_bs;
    if first_bs > 0 {
        out.extend_from_slice(&s[..first_bs]);
        if memchr::memchr2(b'\n', b'\r', &s[..first_bs]).is_some() {
            newlines += count_newlines(s, 0, first_bs);
        }
    }
    while i < end {
        if s[i] == b'\\' {
            i += 1;
            if i >= end {
                out.push(b'\\');
                break;
            }
            let c = s[i];
            match c {
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'f' => out.push(0x0c),
                b'v' => out.push(0x0b),
                b'e' => out.push(0x1b),
                b'"' | b'`' if c != quote => {
                    out.push(b'\\');
                    out.push(c);
                }
                b'"' | b'`' | b'\\' | b'$' => out.push(c),
                b'x' | b'X' => {
                    if is_hex(at(i + 1)) {
                        i += 1;
                        let mut v = char::from(s[i]).to_digit(16).unwrap_or(0);
                        if is_hex(at(i + 1)) {
                            i += 1;
                            v = v * 16 + char::from(s[i]).to_digit(16).unwrap_or(0);
                        }
                        out.push((v & 0xff) as u8);
                    } else {
                        out.push(b'\\');
                        out.push(c);
                    }
                }
                b'u' => {
                    if at(i + 1) == b'{' {
                        let start = i + 2;
                        let mut j = start;
                        let mut valid = true;
                        while at(j) != b'}' {
                            if !is_hex(at(j)) {
                                valid = false;
                                break;
                            }
                            j += 1;
                        }
                        if j == start {
                            valid = false;
                        }
                        if !valid {
                            return Err(EscapeError {
                                message: "Invalid UTF-8 codepoint escape sequence",
                                newlines_before: newlines,
                            });
                        }
                        let digits = &s[start..j];
                        let cp = digits.iter().try_fold(0u64, |acc, &d| {
                            acc.checked_mul(16)
                                .and_then(|a| a.checked_add(u64::from(char::from(d).to_digit(16)?)))
                        });
                        let cp = match cp {
                            Some(cp) if cp <= 0x10_FFFF => cp,
                            _ => return Err(EscapeError {
                                message:
                                    "Invalid UTF-8 codepoint escape sequence: Codepoint too large",
                                newlines_before: newlines,
                            }),
                        };
                        encode_utf8(cp, &mut out);
                        i = j;
                    } else {
                        out.push(b'\\');
                        out.push(b'u');
                    }
                }
                _ => {
                    if is_oct(c) {
                        let mut buf = [c, 0, 0];
                        let mut buf_len = 1usize;
                        if is_oct(at(i + 1)) {
                            i += 1;
                            buf[buf_len] = s[i];
                            buf_len += 1;
                            if is_oct(at(i + 1)) {
                                i += 1;
                                buf[buf_len] = s[i];
                                buf_len += 1;
                            }
                        }
                        let oct = &buf[..buf_len];
                        if buf_len == 3 && buf[0] > b'3' && warn_octal {
                            warnings.push((
                                format!(
                                    "Octal escape sequence overflow \\{} is greater than \\377",
                                    String::from_utf8_lossy(oct)
                                ),
                                newlines,
                            ));
                        }
                        let v = oct
                            .iter()
                            .fold(0u32, |acc, &d| acc * 8 + u32::from(d - b'0'));
                        out.push((v & 0xff) as u8);
                    } else {
                        out.push(b'\\');
                        out.push(c);
                    }
                }
            }
            let c = at(i);
            if c == b'\n' || (c == b'\r' && at(i + 1) != b'\n') {
                newlines += 1;
            }
            i += 1;
        } else {
            let next = memchr::memchr(b'\\', &s[i..]).map_or(end, |k| i + k);
            out.extend_from_slice(&s[i..next]);
            if memchr::memchr2(b'\n', b'\r', &s[i..next]).is_some() {
                newlines += count_newlines(s, i, next);
            }
            i = next;
        }
    }
    Ok(Unescaped {
        bytes: Cow::Owned(out),
        warnings,
    })
}

fn encode_utf8(cp: u64, out: &mut Vec<u8>) {
    // The casts below are lossless because of the range checks.
    #[allow(clippy::cast_possible_truncation)]
    {
        if cp < 0x80 {
            out.push(cp as u8);
        } else if cp <= 0x7FF {
            out.push(((cp >> 6) + 0xC0) as u8);
            out.push(((cp & 0x3F) + 0x80) as u8);
        } else if cp <= 0xFFFF {
            out.push(((cp >> 12) + 0xE0) as u8);
            out.push((((cp >> 6) & 0x3F) + 0x80) as u8);
            out.push(((cp & 0x3F) + 0x80) as u8);
        } else {
            out.push(((cp >> 18) + 0xF0) as u8);
            out.push((((cp >> 12) & 0x3F) + 0x80) as u8);
            out.push((((cp >> 6) & 0x3F) + 0x80) as u8);
            out.push(((cp & 0x3F) + 0x80) as u8);
        }
    }
}

/// Error from [`strip_indentation`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndentError {
    /// PHP's error message.
    pub message: String,
    /// Newlines counted before the error (added to the line number).
    pub newlines_before: u32,
}

fn next_newline(s: &[u8], from: usize) -> Option<(usize, usize)> {
    let k = memchr::memchr2(b'\r', b'\n', &s[from..])?;
    let i = from + k;
    let len = if s[i] == b'\r' && s.get(i + 1) == Some(&b'\n') {
        2
    } else {
        1
    };
    Some((i, len))
}

/// Removes the closing-marker indentation from a heredoc/nowdoc body segment
/// (`strip_multiline_string_indentation`).
pub fn strip_indentation(
    s: &[u8],
    indentation: usize,
    using_spaces: bool,
    newline_at_start: bool,
    newline_at_end: bool,
) -> Result<Vec<u8>, IndentError> {
    if indentation == 0 {
        return Ok(s.to_vec());
    }
    let end = s.len();
    let mut out: Vec<u8> = Vec::with_capacity(s.len());
    let mut newline_count = 0u32;
    let mut str_pos;
    // `nl` mirrors the C pointer: None == NULL.
    let mut nl: Option<usize>;

    if newline_at_start {
        str_pos = 0;
        nl = Some(0);
    } else {
        match next_newline(s, 0) {
            None => return Ok(s.to_vec()),
            Some((p, len)) => {
                out.extend_from_slice(&s[..p + len]);
                str_pos = p + len;
                nl = Some(p);
                newline_count += 1;
            }
        }
    }

    while str_pos <= end && nl.is_some() {
        let mut newline_len = 0;
        nl = match next_newline(s, str_pos) {
            Some((p, len)) => {
                newline_len = len;
                Some(p)
            }
            None => None,
        };
        if nl.is_none() && newline_at_end {
            nl = Some(end);
        }

        let mut skip = 0;
        while skip < indentation {
            if Some(str_pos) == nl {
                break;
            }
            if str_pos == end || (s[str_pos] != b' ' && s[str_pos] != b'\t') {
                return Err(IndentError {
                    message: format!(
                        "Invalid body indentation level (expecting an indentation level of at least {indentation})"
                    ),
                    newlines_before: newline_count,
                });
            }
            if (!using_spaces && s[str_pos] == b' ') || (using_spaces && s[str_pos] == b'\t') {
                return Err(IndentError {
                    message: "Invalid indentation - tabs and spaces cannot be mixed".to_owned(),
                    newlines_before: newline_count,
                });
            }
            skip += 1;
            str_pos += 1;
        }

        if str_pos == end {
            break;
        }

        let len = match nl {
            Some(p) => p - str_pos + newline_len,
            None => end - str_pos,
        };
        out.extend_from_slice(&s[str_pos..str_pos + len]);
        str_pos += len;
        newline_count += 1;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lnum() {
        assert_eq!(parse_lnum(b"123").value, TokenValue::Int(123));
        assert_eq!(parse_lnum(b"1_000").value, TokenValue::Int(1000));
        assert_eq!(parse_lnum(b"0777").value, TokenValue::Int(511));
        assert_eq!(
            parse_lnum(b"9223372036854775807").value,
            TokenValue::Int(i64::MAX)
        );
        assert_eq!(
            parse_lnum(b"9223372036854775808").value,
            TokenValue::Float(9_223_372_036_854_775_808.0)
        );
        let r = parse_lnum(b"08");
        assert!(r.invalid_octal);
        assert_eq!(r.value, TokenValue::Int(0));
        assert!(matches!(
            parse_lnum(b"0177777777777777777777787").value,
            TokenValue::Float(_)
        ));
    }

    #[test]
    fn prefixed() {
        assert_eq!(parse_prefixed_int(b"0x1A", 16), TokenValue::Int(26));
        assert_eq!(parse_prefixed_int(b"0b101", 2), TokenValue::Int(5));
        assert_eq!(parse_prefixed_int(b"0o17", 8), TokenValue::Int(15));
        assert_eq!(parse_prefixed_int(b"0x0", 16), TokenValue::Int(0));
        assert_eq!(
            parse_prefixed_int(b"0x7FFFFFFFFFFFFFFF", 16),
            TokenValue::Int(i64::MAX)
        );
        assert_eq!(
            parse_prefixed_int(b"0x8000000000000000", 16),
            TokenValue::Float(9_223_372_036_854_775_808.0)
        );
    }

    #[test]
    fn prefixed_overflow_rounds_like_zend_strtod() {
        // zend_bin_strtod adds the ASCII digit then subtracts '0': 64 ones
        // give 2^64 - 2048, not 2^64 (Zend/tests/binary.phpt).
        let ones = [b"0b".as_slice(), &[b'1'; 64]].concat();
        assert_eq!(
            parse_prefixed_int(&ones, 2),
            TokenValue::Float(18_446_744_073_709_549_568.0)
        );
        let sevens = [b"0o".as_slice(), &[b'7'; 25]].concat();
        assert_eq!(
            parse_prefixed_int(&sevens, 8),
            TokenValue::Float(3.777_893_186_295_716e22)
        );
    }

    #[test]
    fn floats() {
        assert!((parse_float_literal(b"1.5") - 1.5).abs() < f64::EPSILON);
        assert!((parse_float_literal(b".5") - 0.5).abs() < f64::EPSILON);
        assert!((parse_float_literal(b"1.") - 1.0).abs() < f64::EPSILON);
        assert!((parse_float_literal(b"1_0.0_1e1_0") - 10.01e10).abs() < 1.0);
        assert!((parse_float_literal(b"1.e3") - 1000.0).abs() < f64::EPSILON);
        assert!(parse_float_literal(b"1e999").is_infinite());
    }

    #[test]
    fn escapes() {
        let r = unescape_double_quoted(br"a\nb\x41\101\u{1F600}\$\q\", b'"', true).unwrap();
        assert!(matches!(r.bytes, Cow::Owned(_)));
        assert_eq!(r.bytes.as_ref(), b"a\nbAA\xF0\x9F\x98\x80$\\q\\");
        let r = unescape_double_quoted(br#"\"\`"#, b'`', true).unwrap();
        assert_eq!(r.bytes.as_ref(), br#"\"`"#);
        assert!(unescape_double_quoted(br"\u{}", b'"', true).is_err());
        assert!(unescape_double_quoted(br"\u{110000}", b'"', true).is_err());
        let r = unescape_double_quoted(br"\400", b'"', true).unwrap();
        assert_eq!(r.bytes.as_ref(), b"\0");
        assert_eq!(r.warnings.len(), 1);
        assert_eq!(unescape_single_quoted(br"a\'b\\c\d").as_ref(), br"a'b\c\d");
    }

    #[test]
    fn integer_literals_zero_alloc_edges() {
        // Single-digit and decimal fast paths + underscores + i64::MAX boundary.
        for d in 0..=9u8 {
            let b = [b'0' + d];
            let r = parse_lnum(&b);
            assert!(!r.invalid_octal);
            assert_eq!(r.value, TokenValue::Int(i64::from(d)));
        }
        assert_eq!(
            parse_lnum(b"1_000_000_000").value,
            TokenValue::Int(1_000_000_000)
        );
        assert_eq!(
            parse_lnum(b"9_223_372_036_854_775_807").value,
            TokenValue::Int(i64::MAX)
        );
        assert_eq!(
            parse_lnum(b"9_223_372_036_854_775_808").value,
            TokenValue::Float(9_223_372_036_854_775_808.0)
        );

        // Legacy octal with underscores, overflow, and invalid 8/9 truncation.
        let r = parse_lnum(b"0_7_7_7");
        assert!(!r.invalid_octal);
        assert_eq!(r.value, TokenValue::Int(511));
        let r = parse_lnum(b"0777777777777777777777");
        assert!(!r.invalid_octal);
        assert_eq!(r.value, TokenValue::Int(i64::MAX));
        let r = parse_lnum(b"01000000000000000000000");
        assert!(!r.invalid_octal);
        assert_eq!(r.value, TokenValue::Float(9_223_372_036_854_775_808.0));
        let r = parse_lnum(b"0_8_9");
        assert!(r.invalid_octal);
        assert_eq!(r.value, TokenValue::Int(0));
        let r = parse_lnum(b"0_10000000000000000000009");
        assert!(r.invalid_octal);
        assert_eq!(r.value, TokenValue::Float(9_223_372_036_854_775_808.0));

        // Prefixed hex, binary, octal with leading zeros, underscores, and overflow.
        assert_eq!(parse_prefixed_int(b"0x00_00", 16), TokenValue::Int(0));
        assert_eq!(parse_prefixed_int(b"0b0_0_0", 2), TokenValue::Int(0));
        assert_eq!(parse_prefixed_int(b"0o0_0_0", 8), TokenValue::Int(0));
        assert_eq!(
            parse_prefixed_int(b"0x0000_7FFF_FFFF_FFFF_FFFF", 16),
            TokenValue::Int(i64::MAX)
        );
        assert_eq!(
            parse_prefixed_int(b"0x8000_0000_0000_0000", 16),
            TokenValue::Float(9_223_372_036_854_775_808.0)
        );
        let bin_max = format!("0b00_{}", "1".repeat(63));
        assert_eq!(
            parse_prefixed_int(bin_max.as_bytes(), 2),
            TokenValue::Int(i64::MAX)
        );
        // C's zend_bin_strtod adds `value * 2 + c - '0'` in double arithmetic and
        // so ends one step below 2^63 (checked with PHP 8.5: 0x43dfffffffffffff).
        let bin_over = format!("0b1_{}", "0".repeat(63));
        assert_eq!(
            parse_prefixed_int(bin_over.as_bytes(), 2),
            TokenValue::Float(f64::from_bits(0x43df_ffff_ffff_ffff))
        );
        assert_eq!(
            parse_prefixed_int(b"0o777_777_777_777_777_777_777", 8),
            TokenValue::Int(i64::MAX)
        );
        assert_eq!(
            parse_prefixed_int(b"0o1_000_000_000_000_000_000_000", 8),
            TokenValue::Float(9_223_372_036_854_775_808.0)
        );
    }

    #[test]
    fn float_literals_stack_and_heap_paths() {
        // Floats: <= 64B (direct & stack buffer) and > 64B (heap fallback).
        assert_eq!(parse_float_literal(b"3.25").to_bits(), 3.25f64.to_bits());
        assert_eq!(parse_float_literal(b".5_0").to_bits(), 0.5f64.to_bits());
        assert_eq!(parse_float_literal(b"1_0.").to_bits(), 10.0f64.to_bits());
        assert_eq!(
            parse_float_literal(b"1_0.e3").to_bits(),
            10_000.0f64.to_bits()
        );
        // > 64 bytes without underscores (direct borrow).
        let long_plain = format!("1.{}5", "0".repeat(70));
        assert_eq!(
            parse_float_literal(long_plain.as_bytes()).to_bits(),
            1.0f64.to_bits()
        );
        // > 64 non-underscore bytes WITH underscores (exercises heap fallback).
        let long_underscored = format!("1_2.{}e2", "0_0".repeat(40));
        assert_eq!(
            parse_float_literal(long_underscored.as_bytes()).to_bits(),
            1200.0f64.to_bits()
        );
        // > 64 input bytes whose stripped form fits in the 64-byte stack buffer.
        let stack_fit = format!("1.{}e0", "_0".repeat(35));
        assert_eq!(
            parse_float_literal(stack_fit.as_bytes()).to_bits(),
            1.0f64.to_bits()
        );
    }

    #[test]
    fn cow_borrowed_escape_free_and_owned_escaped_strings() {
        let plain = b"hello world without escapes\nline2\rline3\r\n";
        let sq = unescape_single_quoted(plain);
        assert!(matches!(sq, Cow::Borrowed(_)));
        assert_eq!(sq.as_ref(), plain);

        let sq_esc = unescape_single_quoted(br"it\'s \\ fine");
        assert!(matches!(sq_esc, Cow::Owned(_)));
        assert_eq!(sq_esc.as_ref(), br"it's \ fine");

        let dq = unescape_double_quoted(plain, b'"', true).unwrap();
        assert!(matches!(dq.bytes, Cow::Borrowed(_)));
        assert_eq!(dq.bytes.as_ref(), plain);
        assert_eq!(dq.warnings, []);

        // Multiline octal warning line counting with `\n`, `\r\n`, and lone `\r`.
        let dq_oct = unescape_double_quoted(b"a\nb\r\nc\rd\\400tail", b'"', true).unwrap();
        assert!(matches!(dq_oct.bytes, Cow::Owned(_)));
        assert_eq!(dq_oct.bytes.as_ref(), b"a\nb\r\nc\rd\x00tail");
        assert_eq!(dq_oct.warnings.len(), 1);
        assert_eq!(dq_oct.warnings[0].1, 3);

        // Escaped `\r` followed by `\n` must count only 1 line break before error.
        let err = unescape_double_quoted(b"\\\r\n\\u{zz}", b'"', true).unwrap_err();
        assert_eq!(err.newlines_before, 1);
        // Escaped lone `\r` must count 1 line break before error.
        let err = unescape_double_quoted(b"\\\rx\\u{zz}", b'"', true).unwrap_err();
        assert_eq!(err.newlines_before, 1);
    }

    #[test]
    fn indentation() {
        assert_eq!(
            strip_indentation(b"  a\n  b", 2, true, true, true).unwrap(),
            b"a\nb".to_vec()
        );
        assert_eq!(
            strip_indentation(b"  a\n\n  b", 2, true, true, true).unwrap(),
            b"a\n\nb".to_vec()
        );
        assert!(strip_indentation(b"  a\n b", 2, true, true, true).is_err());
        assert!(strip_indentation(b" a\n", 1, true, true, false).is_err());
    }
}

#[cfg(test)]
mod scan_helper_tests {
    use super::{count_newlines, unescape_single_quoted};

    #[test]
    fn single_quoted_escapes() {
        assert_eq!(unescape_single_quoted(b"plain").as_ref(), b"plain");
        assert_eq!(unescape_single_quoted(b"").as_ref(), b"");
        assert_eq!(
            unescape_single_quoted(br"a\'b\\c\nd").as_ref(),
            br"a'b\c\nd"
        );
        assert_eq!(unescape_single_quoted(br"end\").as_ref(), br"end\");
        assert_eq!(unescape_single_quoted(br"\\\\").as_ref(), br"\\");
        assert_eq!(unescape_single_quoted(br"\x").as_ref(), br"\x");
    }

    #[test]
    fn newline_counting() {
        assert_eq!(count_newlines(b"a\nb\nc", 0, 5), 2);
        assert_eq!(count_newlines(b"a\r\nb\rc", 0, 6), 2);
        // A `\r` at the end of the range followed by `\n` past it is not
        // a break of its own.
        assert_eq!(count_newlines(b"a\r\n", 0, 2), 0);
        assert_eq!(count_newlines(b"a\r", 0, 2), 1);
        assert_eq!(count_newlines(b"\n\n", 1, 2), 1);
    }
}

#[cfg(test)]
mod count_newlines_tests {
    use super::count_newlines;

    /// Every mix of `\n`, `\r`, `\r\n` and other bytes, against the rule
    /// byte by byte (a lone `\r` is a break, looking past the end).
    #[test]
    fn counts_as_the_bytewise_rule() {
        let naive = |src: &[u8], a: usize, b: usize| {
            (a..b)
                .filter(|&i| src[i] == b'\n' || (src[i] == b'\r' && src.get(i + 1) != Some(&b'\n')))
                .count()
        };
        let alphabet = b"\n\rx";
        for len in 0..7u32 {
            let len_us = len as usize;
            for code in 0..3usize.pow(len) {
                let mut c = code;
                let src: Vec<u8> = (0..len_us)
                    .map(|_| {
                        let b = alphabet[c % 3];
                        c /= 3;
                        b
                    })
                    .collect();
                for a in 0..=len_us {
                    for b in a..=len_us {
                        let n = usize::try_from(count_newlines(&src, a, b)).unwrap_or(0);
                        assert_eq!(n, naive(&src, a, b), "{src:?} {a}..{b}");
                    }
                }
            }
        }
        let long: Vec<u8> = b"/**\n * doc\n */".repeat(100);
        assert_eq!(count_newlines(&long, 0, long.len()), 200);
    }
}
