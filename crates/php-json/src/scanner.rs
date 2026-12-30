// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The JSON tokenizer: a hand-written port of the re2c scanner in
//! `ext/json/json_scanner.re`, including its exact error classification.
//!
//! * Whitespace is `[ \t\r\n]`; every `\n` starts a new line (for error
//!   locations).
//! * Numbers follow the scanner grammar exactly (`-?(0|[1-9][0-9]*)`,
//!   optional `.DIGITS`, optional exponent); integers with too many digits
//!   become floats (or strings with `JSON_BIGINT_AS_STRING`).
//! * A NUL byte before the end of input is a control-character error; the end
//!   of input is the `EOI` token.
//! * Outside strings, any other valid UTF-8 character is a syntax error and an
//!   invalid byte is a UTF-8 error.
//! * Strings: control characters are errors, escapes are validated
//!   (`\uXXXX` lone surrogates are UTF-16 errors), invalid UTF-8 is an error
//!   unless `JSON_INVALID_UTF8_IGNORE`/`SUBSTITUTE` is set, in which case each
//!   invalid byte is dropped or replaced by U+FFFD.

use crate::error::ErrorCode;
use crate::flags::{BIGINT_AS_STRING, INVALID_UTF8_IGNORE, INVALID_UTF8_SUBSTITUTE};
use crate::memory::zend_string_size;
use crate::parser::RESERVE_MIN;
use php_runtime::string::ZStrBuilder;
use php_runtime::ZStr;
use std::mem::MaybeUninit;

/// A token produced by the scanner.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token {
    /// `{`
    LBrace,
    /// `}`
    RBrace,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// `:`
    Colon,
    /// `,`
    Comma,
    /// `null`
    Null,
    /// `true`
    True,
    /// `false`
    False,
    /// An integer that fits in `i64`.
    Int(i64),
    /// A float (or a big integer without `JSON_BIGINT_AS_STRING`).
    Double(f64),
    /// A string (or a big integer with `JSON_BIGINT_AS_STRING`). Empty when
    /// the scanner runs in validation mode.
    Str(ZStr),
    /// A valid string whose value is `len` bytes long, not built yet: the
    /// parser turns it into [`Token::Str`] with [`Scanner::string_value`]
    /// once the memory for it is reserved (php-src's scanner allocates the
    /// string with `zend_string_falloc` between its two passes).
    StrLen(usize),
    /// End of input (`PHP_JSON_T_EOI`).
    Eoi,
    /// A scanner error (`PHP_JSON_T_ERROR` with `errcode`).
    Error(ErrorCode),
}

/// `MAX_LENGTH_OF_LONG - 1` on 64-bit platforms.
const INT_MAX_LENGTH: usize = 19;
/// `2^53 - 1`: largest integer exactly representable in IEEE 754 `f64`.
const MAX_EXACT_MANT: u64 = (1u64 << 53) - 1;
/// Exact powers of 10 representable in IEEE 754 `f64` (`10^0` through `10^22`).
const EXACT_POW10: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];
/// Lookup table mapping ASCII hex digits to `0..=15`, and all other bytes to `0xFF`.
#[allow(clippy::cast_possible_truncation)]
const HEX_LUT: [u8; 256] = {
    let mut t = [0xFFu8; 256];
    let mut i = 0usize;
    while i < 10 {
        t[b'0' as usize + i] = i as u8;
        i += 1;
    }
    let mut j = 0usize;
    while j < 6 {
        t[b'a' as usize + j] = (10 + j) as u8;
        t[b'A' as usize + j] = (10 + j) as u8;
        j += 1;
    }
    t
};
/// Capacity of the stack buffer for single-pass unescaping of short strings.
const STACK_STR_CAP: usize = 1024;

/// Builds a `ZStr` from bytes known to be pure ASCII, returning the interned
/// empty string when empty (`ZSTR_EMPTY_ALLOC()`).
#[inline]
pub(crate) fn zstr_from_ascii(bytes: &[u8]) -> ZStr {
    if bytes.is_empty() {
        ZStr::empty()
    } else {
        ZStr::from_ascii(bytes)
    }
}

/// Builds a `ZStr` from bytes known to be valid UTF-8, returning the interned
/// empty string when empty (`ZSTR_EMPTY_ALLOC()`).
#[inline]
pub(crate) fn zstr_from_valid_utf8(bytes: &[u8]) -> ZStr {
    if bytes.is_empty() {
        ZStr::empty()
    } else {
        ZStr::fill_exact(bytes.len(), true, |w| w.push(bytes))
    }
}

/// Fast-skips JSON ASCII whitespace (` `, `\t`, `\r`, `\n`).
#[inline]
pub(crate) fn skip_ws(s: &[u8], mut p: usize) -> usize {
    const WS_MASK: u64 = (1u64 << b' ') | (1u64 << b'\t') | (1u64 << b'\r') | (1u64 << b'\n');
    let len = s.len();
    if p < len && s[p] > b' ' {
        return p;
    }
    while p < len {
        let b = s[p];
        if b <= b' ' && (WS_MASK & (1u64 << b)) != 0 {
            p += 1;
        } else {
            break;
        }
    }
    p
}

/// Compares 4 bytes at `s[p..p + 4]` against `expected` using a single `u32` load.
#[inline]
pub(crate) fn match_u32(s: &[u8], p: usize, expected: [u8; 4]) -> bool {
    if p + 4 > s.len() {
        return false;
    }
    // SAFETY: `p + 4 <= s.len()`, unaligned 4-byte read from input slice.
    let w = unsafe { s.as_ptr().add(p).cast::<[u8; 4]>().read_unaligned() };
    u32::from_ne_bytes(w) == u32::from_ne_bytes(expected)
}

/// Advances `pos` past contiguous safe plain ASCII string bytes
/// (`0x20..=0x7F`, excluding `"` and `\`).
#[inline]
pub(crate) fn scan_plain_ascii(input: &[u8], mut pos: usize) -> usize {
    let len = input.len();
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{
            __m128i, _mm_cmpeq_epi8, _mm_cmpgt_epi8, _mm_loadu_si128, _mm_movemask_epi8,
            _mm_or_si128, _mm_set1_epi8,
        };
        // SAFETY: SSE2 is part of the baseline x86_64 ABI; every `_mm_loadu_si128`
        // is guarded by `pos + 16 <= len`.
        unsafe {
            let v_20 = _mm_set1_epi8(0x20);
            let v_quote = _mm_set1_epi8(0x22);
            let v_bs = _mm_set1_epi8(0x5C);
            while pos + 16 <= len {
                #[allow(clippy::cast_ptr_alignment)] // `_mm_loadu_si128` is explicitly unaligned
                let chunk = _mm_loadu_si128(input.as_ptr().add(pos).cast::<__m128i>());
                // Signed `0x20 > chunk` matches both `< 0x20` (`0..31`) and
                // `>= 0x80` (`-128..-1`).
                let ctrl_or_hi = _mm_cmpgt_epi8(v_20, chunk);
                let eq_q = _mm_cmpeq_epi8(chunk, v_quote);
                let eq_bs = _mm_cmpeq_epi8(chunk, v_bs);
                let mask = _mm_movemask_epi8(_mm_or_si128(_mm_or_si128(ctrl_or_hi, eq_q), eq_bs));
                if mask != 0 {
                    return pos + (mask.trailing_zeros() as usize);
                }
                pos += 16;
            }
        }
    }
    // Portable 8-byte SWAR (also handles the 8..15-byte tail after SSE2).
    while pos + 8 <= len {
        // SAFETY: `pos + 8 <= len`, unaligned load from input slice.
        let word = u64::from_ne_bytes(unsafe {
            input.as_ptr().add(pos).cast::<[u8; 8]>().read_unaligned()
        });
        let hi = word & 0x8080_8080_8080_8080;
        // When `hi == 0`, subtracting 0x20 per byte sets bit 7 on the lowest
        // byte < 0x20 (with zero borrow from bytes >= 0x20).
        let ctrl = word.wrapping_sub(0x2020_2020_2020_2020) & 0x8080_8080_8080_8080;
        let quote_xor = word ^ 0x2222_2222_2222_2222;
        let has_q =
            quote_xor.wrapping_sub(0x0101_0101_0101_0101) & !quote_xor & 0x8080_8080_8080_8080;
        let bs = word ^ 0x5C5C_5C5C_5C5C_5C5C;
        let has_bs = bs.wrapping_sub(0x0101_0101_0101_0101) & !bs & 0x8080_8080_8080_8080;
        let mask = hi | ctrl | has_q | has_bs;
        if mask != 0 {
            #[cfg(target_endian = "little")]
            {
                return pos + (mask.trailing_zeros() >> 3) as usize;
            }
            #[cfg(not(target_endian = "little"))]
            {
                break;
            }
        }
        pos += 8;
    }
    while pos < len {
        let byte = input[pos];
        if (0x20..0x80).contains(&byte) && byte != b'"' && byte != b'\\' {
            pos += 1;
        } else {
            break;
        }
    }
    pos
}

/// 1-based line number of byte offset `pos` in `input`, computed lazily on error.
#[cold]
#[allow(clippy::naive_bytecount)] // cold error-only path
pub(crate) fn line_at(input: &[u8], pos: usize) -> u64 {
    let end = pos.min(input.len());
    1 + input[..end].iter().filter(|&&b| b == b'\n').count() as u64
}

/// 1-based UTF-8 column of byte offset `pos` in `input`
/// (`php_json_compute_error_column`), computed lazily on error.
#[cold]
pub(crate) fn column_at(input: &[u8], pos: usize) -> u64 {
    let prefix = &input[..pos.min(input.len())];
    let start = prefix
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    let n = prefix[start..]
        .iter()
        .filter(|&&b| b & 0xC0 != 0x80)
        .count();
    1 + n as u64
}

/// Result of scanning a JSON number token.
pub(crate) enum ScannedNumber {
    Int(i64),
    Double(f64),
    /// A big integer (`JSON_BIGINT_AS_STRING`) spanning `start..end`.
    BigInt(usize, usize),
}

/// A scanned object key: borrowed from the input slice when unescaped and
/// shorter than `RESERVE_MIN`, otherwise an owned `ZStr`.
pub(crate) enum ScannedKey<'a> {
    /// Pure ASCII unescaped bytes (`< RESERVE_MIN`).
    Ascii(&'a [u8]),
    /// Valid UTF-8 unescaped bytes containing non-ASCII (`< RESERVE_MIN`).
    Utf8(&'a [u8]),
    /// Materialized `ZStr` (escaped, invalid-UTF-8-modified, or `>= RESERVE_MIN`).
    Owned(ZStr),
}

/// Error from [`scan_string_fast`] / [`scan_key_fast`].
pub(crate) enum FastStrErr {
    Error(#[allow(dead_code)] ErrorCode),
    Oom,
}

enum ScannedStr {
    Utf8Slice(usize, usize, usize),
    Owned(ZStr, usize),
}

struct StackBuf {
    buf: [MaybeUninit<u8>; STACK_STR_CAP],
    len: usize,
}

impl StackBuf {
    #[inline]
    fn new() -> Self {
        StackBuf {
            buf: [const { MaybeUninit::uninit() }; STACK_STR_CAP],
            len: 0,
        }
    }

    #[inline]
    fn push_bytes(&mut self, b: &[u8]) -> bool {
        let n = b.len();
        if n > STACK_STR_CAP - self.len {
            return false;
        }
        // SAFETY: `self.len + n <= STACK_STR_CAP`, and `b` is a valid
        // non-overlapping slice of `n` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(
                b.as_ptr(),
                self.buf.as_mut_ptr().add(self.len).cast::<u8>(),
                n,
            );
        }
        self.len += n;
        true
    }

    #[inline]
    fn push_byte(&mut self, b: u8) -> bool {
        if self.len >= STACK_STR_CAP {
            return false;
        }
        self.buf[self.len].write(b);
        self.len += 1;
        true
    }

    #[inline]
    fn push_code_point(&mut self, cp: u32) -> bool {
        let mut tmp = [0u8; 4];
        let n = encode_utf8(cp, &mut tmp);
        self.push_bytes(&tmp[..n])
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        // SAFETY: `self.buf[..self.len]` was initialized by `push_bytes`/`push_byte`.
        unsafe { std::slice::from_raw_parts(self.buf.as_ptr().cast::<u8>(), self.len) }
    }
}

#[inline]
fn finish_int(
    s: &[u8],
    start: usize,
    end: usize,
    negative: bool,
    int_len: usize,
    mant: u64,
    options: i64,
) -> ScannedNumber {
    const I64_MAX_U64: u64 = i64::MAX.unsigned_abs();
    const I64_MIN_ABS: u64 = I64_MAX_U64 + 1;
    if int_len <= INT_MAX_LENGTH {
        if !negative && mant <= I64_MAX_U64 {
            #[allow(clippy::cast_possible_wrap)]
            return ScannedNumber::Int(mant as i64);
        }
        if negative && mant <= I64_MIN_ABS {
            #[allow(clippy::cast_possible_wrap)]
            return ScannedNumber::Int(0i64.wrapping_sub(mant as i64));
        }
    }
    if options & BIGINT_AS_STRING != 0 {
        ScannedNumber::BigInt(start, end)
    } else {
        ScannedNumber::Double(parse_double(&s[start..end]))
    }
}

/// Scans a JSON number starting at `start` (`s[start]` is `b'-'` or `b'0'..=b'9'`)
/// in a single pass with Clinger's fast path for exact `f64` floats.
/// Returns `None` if no number matches (a lone `-`).
#[inline]
pub(crate) fn scan_number_raw(
    s: &[u8],
    start: usize,
    options: i64,
) -> Option<(ScannedNumber, usize)> {
    let len = s.len();
    let mut p = start;
    let negative = s[p] == b'-';
    if negative {
        p += 1;
        if p >= len {
            return None;
        }
    }
    let int_start = p;
    let mut mant: u64 = 0;
    let c0 = s[p];
    if c0 == b'0' {
        p += 1;
    } else if (b'1'..=b'9').contains(&c0) {
        mant = u64::from(c0 - b'0');
        p += 1;
        while p < len {
            let d = s[p].wrapping_sub(b'0');
            if d > 9 {
                break;
            }
            if p - int_start < INT_MAX_LENGTH {
                mant = mant * 10 + u64::from(d);
            }
            p += 1;
        }
    } else {
        return None;
    }
    let int_len = p - int_start;
    if p >= len || (s[p] != b'.' && s[p] != b'e' && s[p] != b'E') {
        return Some((finish_int(s, start, p, negative, int_len, mant, options), p));
    }
    Some(scan_number_float_or_int(
        s, start, p, negative, int_len, mant, options,
    ))
}

fn scan_number_float_or_int(
    input: &[u8],
    start: usize,
    mut pos: usize,
    negative: bool,
    int_len: usize,
    mut mant: u64,
    options: i64,
) -> (ScannedNumber, usize) {
    let len = input.len();
    let mut is_float = false;
    let mut frac_digits: i32 = 0;
    let mut exact_mant = int_len <= INT_MAX_LENGTH && mant <= MAX_EXACT_MANT;
    if pos + 1 < len && input[pos] == b'.' && input[pos + 1].is_ascii_digit() {
        is_float = true;
        pos += 1;
        while pos < len {
            let digit = input[pos].wrapping_sub(b'0');
            if digit > 9 {
                break;
            }
            if exact_mant {
                let next = mant * 10 + u64::from(digit);
                if next <= MAX_EXACT_MANT && frac_digits < 1000 {
                    mant = next;
                    frac_digits += 1;
                } else {
                    exact_mant = false;
                }
            }
            pos += 1;
        }
    }
    let mut exp: i32 = 0;
    if pos < len && (input[pos] == b'e' || input[pos] == b'E') {
        let mut exp_pos = pos + 1;
        let mut exp_neg = false;
        if exp_pos < len {
            if input[exp_pos] == b'-' {
                exp_neg = true;
                exp_pos += 1;
            } else if input[exp_pos] == b'+' {
                exp_pos += 1;
            }
        }
        if exp_pos < len && input[exp_pos].is_ascii_digit() {
            is_float = true;
            let mut exp_val: i32 = 0;
            while exp_pos < len {
                let digit = input[exp_pos].wrapping_sub(b'0');
                if digit > 9 {
                    break;
                }
                if exp_val < 10_000 {
                    exp_val = exp_val * 10 + i32::from(digit);
                }
                exp_pos += 1;
            }
            exp = if exp_neg { -exp_val } else { exp_val };
            pos = exp_pos;
        }
    }
    if !is_float {
        return (
            finish_int(input, start, pos, negative, int_len, mant, options),
            pos,
        );
    }
    if exact_mant {
        if mant == 0 {
            return (
                ScannedNumber::Double(if negative { -0.0 } else { 0.0 }),
                pos,
            );
        }
        let exp10 = exp - frac_digits;
        if (-22..=22).contains(&exp10) {
            #[allow(clippy::cast_precision_loss)]
            let mant_f64 = mant as f64;
            let pow = EXACT_POW10[exp10.unsigned_abs() as usize];
            let abs_val = if exp10 >= 0 {
                mant_f64 * pow
            } else {
                mant_f64 / pow
            };
            return (
                ScannedNumber::Double(if negative { -abs_val } else { abs_val }),
                pos,
            );
        }
    }
    (ScannedNumber::Double(parse_double(&input[start..pos])), pos)
}

/// Fast string value scanner for `decode_fast` (`quote_pos` is the opening `"`).
#[inline]
pub(crate) fn scan_string_fast(
    input: &[u8],
    quote_pos: usize,
    options: i64,
    mut reserve: impl FnMut(usize) -> bool,
) -> Result<(ZStr, usize), FastStrErr> {
    let start = quote_pos + 1;
    let pos = scan_plain_ascii(input, start);
    if pos < input.len() && input[pos] == b'"' {
        let str_len = pos - start;
        if str_len >= RESERVE_MIN && !reserve(zend_string_size(str_len)) {
            return Err(FastStrErr::Oom);
        }
        return Ok((zstr_from_ascii(&input[start..pos]), pos + 1));
    }
    match scan_string_slow_fast(input, start, pos, options, reserve)? {
        ScannedStr::Utf8Slice(lo, hi, next) => Ok((zstr_from_valid_utf8(&input[lo..hi]), next)),
        ScannedStr::Owned(val, next) => Ok((val, next)),
    }
}

/// Fast object key scanner for `decode_fast` (`quote_pos` is the opening `"`).
/// Keeps unescaped keys shorter than `RESERVE_MIN` borrowed from `input`.
#[inline]
pub(crate) fn scan_key_fast(
    input: &[u8],
    quote_pos: usize,
    options: i64,
    mut reserve: impl FnMut(usize) -> bool,
) -> Result<(ScannedKey<'_>, usize), FastStrErr> {
    let start = quote_pos + 1;
    let pos = scan_plain_ascii(input, start);
    if pos < input.len() && input[pos] == b'"' {
        let key_len = pos - start;
        if key_len < RESERVE_MIN {
            return Ok((ScannedKey::Ascii(&input[start..pos]), pos + 1));
        }
        if !reserve(zend_string_size(key_len)) {
            return Err(FastStrErr::Oom);
        }
        return Ok((
            ScannedKey::Owned(zstr_from_ascii(&input[start..pos])),
            pos + 1,
        ));
    }
    match scan_string_slow_fast(input, start, pos, options, reserve)? {
        ScannedStr::Utf8Slice(lo, hi, next) => {
            if hi - lo < RESERVE_MIN {
                Ok((ScannedKey::Utf8(&input[lo..hi]), next))
            } else {
                Ok((
                    ScannedKey::Owned(zstr_from_valid_utf8(&input[lo..hi])),
                    next,
                ))
            }
        }
        ScannedStr::Owned(val, next) => Ok((ScannedKey::Owned(val), next)),
    }
}

#[cold]
#[inline(never)]
fn scan_string_slow_fast(
    input: &[u8],
    start: usize,
    initial_pos: usize,
    options: i64,
    mut reserve: impl FnMut(usize) -> bool,
) -> Result<ScannedStr, FastStrErr> {
    let len = input.len();
    let ignore_or_subst = options & (INVALID_UTF8_IGNORE | INVALID_UTF8_SUBSTITUTE) != 0;
    let substitute = options & INVALID_UTF8_SUBSTITUTE != 0;
    let mut pos = initial_pos;
    let mut run = start;
    let mut copy = false;
    let mut stack_buf = StackBuf::new();
    // Single-pass stack-buffered scan for short escaped strings (`<= 1024`
    // output bytes) and any-length valid non-ASCII unescaped UTF-8 strings.
    // Escaped/substituted strings longer than 1024 output bytes bail out
    // immediately to the 2-pass `ZStrBuilder` path below.
    'stack: loop {
        if pos >= len {
            return Err(FastStrErr::Error(ErrorCode::Syntax));
        }
        match input[pos] {
            b'"' => {
                let next_cursor = pos + 1;
                if !copy {
                    let str_len = pos - start;
                    if str_len >= RESERVE_MIN && !reserve(zend_string_size(str_len)) {
                        return Err(FastStrErr::Oom);
                    }
                    return Ok(ScannedStr::Utf8Slice(start, pos, next_cursor));
                }
                if !stack_buf.push_bytes(&input[run..pos]) {
                    break 'stack;
                }
                return Ok(ScannedStr::Owned(
                    zstr_from_valid_utf8(stack_buf.as_slice()),
                    next_cursor,
                ));
            }
            0x00..=0x1F => return Err(FastStrErr::Error(ErrorCode::CtrlChar)),
            b'\\' => {
                if !stack_buf.push_bytes(&input[run..pos]) {
                    break 'stack;
                }
                copy = true;
                match decode_escape(input, pos) {
                    Ok(Escaped::Byte(byte, next)) => {
                        if !stack_buf.push_byte(byte) {
                            break 'stack;
                        }
                        pos = next;
                        run = next;
                    }
                    Ok(Escaped::CodePoint(cp, next)) => {
                        if !stack_buf.push_code_point(cp) {
                            break 'stack;
                        }
                        pos = next;
                        run = next;
                    }
                    Err((code, _)) => return Err(FastStrErr::Error(code)),
                }
                pos = scan_plain_ascii(input, pos);
            }
            _ => {
                loop {
                    if let Some(seq_len) = utf8_sequence_len(&input[pos..]) {
                        pos += seq_len;
                    } else if ignore_or_subst {
                        if !stack_buf.push_bytes(&input[run..pos]) {
                            break 'stack;
                        }
                        if substitute && !stack_buf.push_bytes("\u{FFFD}".as_bytes()) {
                            break 'stack;
                        }
                        copy = true;
                        pos += 1;
                        run = pos;
                    } else {
                        return Err(FastStrErr::Error(ErrorCode::Utf8));
                    }
                    if pos >= len || input[pos] < 0x80 {
                        break;
                    }
                }
                pos = scan_plain_ascii(input, pos);
            }
        }
    }
    // 2-pass fallback for escaped/substituted strings exceeding 1024 output bytes.
    scan_string_two_pass(input, start, initial_pos, options, reserve)
}

#[cold]
#[inline(never)]
fn scan_string_two_pass(
    s: &[u8],
    start: usize,
    initial_p: usize,
    options: i64,
    mut reserve: impl FnMut(usize) -> bool,
) -> Result<ScannedStr, FastStrErr> {
    let mut sc = Scanner::new_at(s, start, options, false);
    let mut out_len = 0usize;
    let did_copy = sc
        .string_body_from(start, initial_p, &mut out_len)
        .map_err(FastStrErr::Error)?;
    let next_cursor = sc.cursor;
    if out_len >= RESERVE_MIN && !reserve(zend_string_size(out_len)) {
        return Err(FastStrErr::Oom);
    }
    if out_len == 0 {
        return Ok(ScannedStr::Owned(ZStr::empty(), next_cursor));
    }
    if !did_copy {
        return Ok(ScannedStr::Owned(
            zstr_from_valid_utf8(&s[start..next_cursor - 1]),
            next_cursor,
        ));
    }
    let mut out = ZStrBuilder::with_capacity(out_len);
    sc.cursor = start;
    let second = sc.string_body_from(start, start, &mut out);
    debug_assert!(second.is_ok() && sc.cursor == next_cursor && out.len() == out_len);
    let z = out.finish();
    z.mark_valid_utf8();
    Ok(ScannedStr::Owned(z, next_cursor))
}

/// The scanner state.
#[derive(Debug)]
pub(crate) struct Scanner<'a> {
    input: &'a [u8],
    cursor: usize,
    /// Start of the current (last scanned) token.
    token: usize,
    options: i64,
    /// Whether string contents are discarded (`json_validate`).
    validate: bool,
    /// The string last returned as [`Token::StrLen`].
    pending: PendingStr,
}

/// Where the string of a [`Token::StrLen`] is: `input[start..end]` between
/// the quotes, and whether its value differs from those bytes.
#[derive(Debug, Clone, Copy, Default)]
struct PendingStr {
    start: usize,
    end: usize,
    copy: bool,
}

/// The output of a pass over a string body: a byte count (the first pass,
/// `STR_P1`) or the value itself (the second, `STR_P2`).
trait StrOut {
    /// Appends literal bytes.
    fn bytes(&mut self, b: &[u8]);
    /// Appends one byte.
    fn byte(&mut self, b: u8);
    /// Appends the UTF-8 encoding of a code point.
    fn code_point(&mut self, cp: u32);
}

impl StrOut for usize {
    #[inline]
    fn bytes(&mut self, b: &[u8]) {
        *self += b.len();
    }
    #[inline]
    fn byte(&mut self, _: u8) {
        *self += 1;
    }
    #[inline]
    fn code_point(&mut self, cp: u32) {
        *self += match cp {
            0..0x80 => 1,
            0x80..0x800 => 2,
            0x800..0x10000 => 3,
            _ => 4,
        };
    }
}

impl StrOut for ZStrBuilder {
    #[inline]
    fn bytes(&mut self, b: &[u8]) {
        self.push_bytes(b);
    }
    #[inline]
    fn byte(&mut self, b: u8) {
        self.push(b);
    }
    #[inline]
    fn code_point(&mut self, cp: u32) {
        let mut buf = [0u8; 4];
        let n = encode_utf8(cp, &mut buf);
        self.push_bytes(&buf[..n]);
    }
}

#[inline]
fn parse_hex4(s: &[u8], at: usize) -> Option<u32> {
    if at + 6 > s.len() || s[at] != b'\\' || s[at + 1] != b'u' {
        return None;
    }
    let h0 = HEX_LUT[usize::from(s[at + 2])];
    let h1 = HEX_LUT[usize::from(s[at + 3])];
    let h2 = HEX_LUT[usize::from(s[at + 4])];
    let h3 = HEX_LUT[usize::from(s[at + 5])];
    if (h0 | h1 | h2 | h3) & 0xF0 != 0 {
        return None;
    }
    Some((u32::from(h0) << 12) | (u32::from(h1) << 8) | (u32::from(h2) << 4) | u32::from(h3))
}

enum Escaped {
    Byte(u8, usize),
    CodePoint(u32, usize),
}

#[inline]
fn decode_escape(s: &[u8], p: usize) -> Result<Escaped, (ErrorCode, usize)> {
    let simple = match s.get(p + 1) {
        Some(b'"') => Some(b'"'),
        Some(b'\\') => Some(b'\\'),
        Some(b'/') => Some(b'/'),
        Some(b'b') => Some(0x08),
        Some(b'f') => Some(0x0C),
        Some(b'n') => Some(b'\n'),
        Some(b'r') => Some(b'\r'),
        Some(b't') => Some(b'\t'),
        _ => None,
    };
    if let Some(b) = simple {
        return Ok(Escaped::Byte(b, p + 2));
    }
    let Some(cp) = parse_hex4(s, p) else {
        // ESCPREF alone.
        return Err((ErrorCode::Syntax, p + 1));
    };
    if (0xD800..0xDC00).contains(&cp) {
        if let Some(lo) = parse_hex4(s, p + 6).filter(|lo| (0xDC00..0xE000).contains(lo)) {
            let full = ((cp & 0x3FF) << 10) + (lo & 0x3FF) + 0x10000;
            return Ok(Escaped::CodePoint(full, p + 12));
        }
        return Err((ErrorCode::Utf16, p + 6));
    }
    if (0xDC00..0xE000).contains(&cp) {
        return Err((ErrorCode::Utf16, p + 6));
    }
    Ok(Escaped::CodePoint(cp, p + 6))
}

#[inline]
fn is_utf8_tail(c: u8) -> bool {
    (c & 0xC0) == 0x80
}

/// Length of the valid UTF-8 sequence starting at `s[0]` according to the
/// scanner's `UTF8` definition (`UTF8_1` … `UTF8_4`), or `None` if the bytes
/// do not form one.
#[inline]
fn utf8_sequence_len(s: &[u8]) -> Option<usize> {
    let c = *s.first()?;
    if c < 0x80 {
        return Some(1);
    }
    match c {
        0xC2..=0xDF => (s.len() >= 2 && is_utf8_tail(s[1])).then_some(2),
        0xE0 => (s.len() >= 3 && (0xA0..=0xBF).contains(&s[1]) && is_utf8_tail(s[2])).then_some(3),
        0xE1..=0xEC | 0xEE..=0xEF => {
            (s.len() >= 3 && is_utf8_tail(s[1]) && is_utf8_tail(s[2])).then_some(3)
        }
        0xED => (s.len() >= 3 && (0x80..=0x9F).contains(&s[1]) && is_utf8_tail(s[2])).then_some(3),
        0xF0 => (s.len() >= 4
            && (0x90..=0xBF).contains(&s[1])
            && is_utf8_tail(s[2])
            && is_utf8_tail(s[3]))
        .then_some(4),
        0xF1..=0xF3 => {
            (s.len() >= 4 && is_utf8_tail(s[1]) && is_utf8_tail(s[2]) && is_utf8_tail(s[3]))
                .then_some(4)
        }
        0xF4 => (s.len() >= 4
            && (0x80..=0x8F).contains(&s[1])
            && is_utf8_tail(s[2])
            && is_utf8_tail(s[3]))
        .then_some(4),
        _ => None,
    }
}

#[inline]
#[allow(clippy::cast_possible_truncation)]
fn encode_utf8(cp: u32, buf: &mut [u8; 4]) -> usize {
    if cp < 0x80 {
        buf[0] = cp as u8;
        1
    } else if cp < 0x800 {
        buf[0] = (0xC0 | (cp >> 6)) as u8;
        buf[1] = (0x80 | (cp & 0x3F)) as u8;
        2
    } else if cp < 0x10000 {
        buf[0] = (0xE0 | (cp >> 12)) as u8;
        buf[1] = (0x80 | ((cp >> 6) & 0x3F)) as u8;
        buf[2] = (0x80 | (cp & 0x3F)) as u8;
        3
    } else {
        buf[0] = (0xF0 | (cp >> 18)) as u8;
        buf[1] = (0x80 | ((cp >> 12) & 0x3F)) as u8;
        buf[2] = (0x80 | ((cp >> 6) & 0x3F)) as u8;
        buf[3] = (0x80 | (cp & 0x3F)) as u8;
        4
    }
}

impl<'a> Scanner<'a> {
    /// `php_json_scanner_init`.
    pub(crate) fn new(input: &'a [u8], options: i64, validate: bool) -> Self {
        Self::new_at(input, 0, options, validate)
    }

    /// Initializes a scanner at byte offset `cursor` within `input`, so error
    /// locations (`line`/`column`) remain relative to the whole document.
    pub(crate) fn new_at(input: &'a [u8], cursor: usize, options: i64, validate: bool) -> Self {
        Scanner {
            input,
            cursor,
            token: cursor,
            options,
            validate,
            pending: PendingStr::default(),
        }
    }

    /// Current cursor byte offset in `input`.
    #[inline]
    pub(crate) fn cursor(&self) -> usize {
        self.cursor
    }

    /// The current line (1-based), computed lazily on error.
    #[cold]
    pub(crate) fn line(&self) -> u64 {
        line_at(self.input, self.token)
    }

    /// `php_json_compute_error_column`: the 1-based column of the last token,
    /// counting UTF-8 characters (continuation bytes are folded), computed
    /// lazily on error.
    #[cold]
    pub(crate) fn column(&self) -> u64 {
        column_at(self.input, self.token)
    }

    /// `php_json_scan`: returns the next token.
    pub(crate) fn scan(&mut self) -> Token {
        let s = self.input;
        let len = s.len();
        let p = skip_ws(s, self.cursor);
        self.cursor = p;
        self.token = p;
        if p >= len {
            // The terminating NUL of the zend_string, read past the limit.
            return Token::Eoi;
        }
        let c = s[p];
        match c {
            b'{' => self.single(Token::LBrace),
            b'}' => self.single(Token::RBrace),
            b'[' => self.single(Token::LBracket),
            b']' => self.single(Token::RBracket),
            b':' => self.single(Token::Colon),
            b',' => self.single(Token::Comma),
            b'n' if match_u32(s, p, *b"null") => {
                self.cursor = p + 4;
                Token::Null
            }
            b't' if match_u32(s, p, *b"true") => {
                self.cursor = p + 4;
                Token::True
            }
            b'f' if match_u32(s, p + 1, *b"alse") => {
                self.cursor = p + 5;
                Token::False
            }
            b'-' | b'0'..=b'9' => {
                if let Some(tok) = self.number() {
                    return tok;
                }
                // A lone '-' is matched by the UTF8 rule.
                self.cursor += 1;
                Token::Error(ErrorCode::Syntax)
            }
            b'"' => {
                self.cursor += 1;
                self.string()
            }
            0x00..=0x1F => {
                // A NUL before the end of input or another control char.
                self.cursor += 1;
                Token::Error(ErrorCode::CtrlChar)
            }
            _ => {
                // Any other valid UTF-8 character is a syntax error, an
                // invalid byte a UTF-8 error.
                if let Some(n) = utf8_sequence_len(&self.input[self.cursor..]) {
                    self.cursor += n;
                    Token::Error(ErrorCode::Syntax)
                } else {
                    self.cursor += 1;
                    Token::Error(ErrorCode::Utf8)
                }
            }
        }
    }

    fn single(&mut self, tok: Token) -> Token {
        self.cursor += 1;
        tok
    }

    /// Scans `INT`, `FLOAT` or `EXP` at the cursor. Returns `None` (cursor
    /// untouched) if no number matches (a lone `-`).
    fn number(&mut self) -> Option<Token> {
        let (num, next) = scan_number_raw(self.input, self.cursor, self.options)?;
        self.cursor = next;
        Some(match num {
            ScannedNumber::Int(i) => Token::Int(i),
            ScannedNumber::Double(d) => Token::Double(d),
            ScannedNumber::BigInt(start, end) => {
                if self.validate {
                    return Some(Token::Str(ZStr::empty()));
                }
                self.pending = PendingStr {
                    start,
                    end,
                    copy: false,
                };
                Token::StrLen(end - start)
            }
        })
    }

    /// Scans a string body (the cursor is after the opening quote): the
    /// first pass of php-src's scanner (`STR_P1`), which validates the
    /// string and computes the exact length of its value.
    ///
    /// Returns [`Token::StrLen`]: the parser reserves that many bytes
    /// against `memory_limit` and then calls [`Scanner::string_value`],
    /// which builds the value in one exactly sized allocation (`STR_P2`).
    /// In validation mode no value is built and the token is an empty
    /// [`Token::Str`].
    fn string(&mut self) -> Token {
        let s = self.input;
        let start = self.cursor;
        let p = scan_plain_ascii(s, start);
        if p < s.len() && s[p] == b'"' {
            self.cursor = p + 1;
            if self.validate {
                return Token::Str(ZStr::empty());
            }
            let n = p - start;
            if n < RESERVE_MIN {
                return Token::Str(zstr_from_ascii(&s[start..p]));
            }
            self.pending = PendingStr {
                start,
                end: p,
                copy: false,
            };
            return Token::StrLen(n);
        }
        self.string_slow(start, p)
    }

    #[cold]
    #[inline(never)]
    fn string_slow(&mut self, start: usize, p: usize) -> Token {
        let mut len = 0usize;
        match self.string_body_from(start, p, &mut len) {
            Ok(copy) => {
                if self.validate {
                    return Token::Str(ZStr::empty());
                }
                self.pending = PendingStr {
                    start,
                    end: self.cursor - 1,
                    copy,
                };
                Token::StrLen(len)
            }
            Err(code) => Token::Error(code),
        }
    }

    /// The value of the string [`Scanner::string`] just measured as
    /// `len` bytes (`STR_P2`): a copy of the input when it holds neither
    /// escapes nor invalid UTF-8, otherwise the second pass over it.
    ///
    /// Built in its final block, as php-src builds the `zend_string`: a
    /// `Vec` copied into a string afterwards would hold the value twice
    /// at its peak, which `memory_limit` counts.
    pub(crate) fn string_value(&mut self, len: usize) -> ZStr {
        if len == 0 {
            return ZStr::empty();
        }
        let PendingStr { start, end, copy } = self.pending;
        if !copy {
            return zstr_from_valid_utf8(&self.input[start..end]);
        }
        let mut out = ZStrBuilder::with_capacity(len);
        let resume = self.cursor;
        self.cursor = start;
        let second = self.string_body_from(start, start, &mut out);
        debug_assert!(second.is_ok() && self.cursor == resume && out.len() == len);
        self.cursor = resume;
        let z = out.finish();
        z.mark_valid_utf8();
        z
    }

    /// One pass over a string body, starting at `p` (with `run..p` already
    /// verified as safe ASCII), writing the value to `out`. Returns whether the
    /// value differs from the input bytes (escapes or replaced/dropped invalid
    /// UTF-8: php-src's `str_esc || utf8_invalid`), or the error.
    fn string_body_from<O: StrOut>(
        &mut self,
        mut run: usize,
        mut p: usize,
        out: &mut O,
    ) -> Result<bool, ErrorCode> {
        let s = self.input;
        let len = s.len();
        let ignore_or_subst = self.options & (INVALID_UTF8_IGNORE | INVALID_UTF8_SUBSTITUTE) != 0;
        let substitute = self.options & INVALID_UTF8_SUBSTITUTE != 0;
        let mut copy = false;
        loop {
            p = scan_plain_ascii(s, p);
            if p >= len {
                // EOI inside a string: unterminated.
                self.cursor = p;
                return Err(ErrorCode::Syntax);
            }
            match s[p] {
                b'"' => {
                    out.bytes(&s[run..p]);
                    self.cursor = p + 1;
                    return Ok(copy);
                }
                0x00..=0x1F => {
                    self.cursor = p + 1;
                    return Err(ErrorCode::CtrlChar);
                }
                b'\\' => {
                    out.bytes(&s[run..p]);
                    copy = true;
                    match self.escape(p, out) {
                        Ok(next) => {
                            p = next;
                            run = next;
                        }
                        Err((code, next)) => {
                            self.cursor = next;
                            return Err(code);
                        }
                    }
                }
                _ => {
                    // Tight loop over contiguous multi-byte UTF-8 sequences without
                    // bouncing back to ASCII SSE2/SWAR on every character.
                    loop {
                        if let Some(n) = utf8_sequence_len(&s[p..]) {
                            p += n;
                        } else if ignore_or_subst {
                            out.bytes(&s[run..p]);
                            if substitute {
                                out.bytes("\u{FFFD}".as_bytes());
                            }
                            copy = true;
                            p += 1;
                            run = p;
                        } else {
                            self.cursor = p + 1;
                            return Err(ErrorCode::Utf8);
                        }
                        if p >= len || s[p] < 0x80 {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Handles an escape sequence starting with the backslash at `p`.
    /// Returns the position after it, or the error and the cursor position.
    fn escape<O: StrOut>(&self, p: usize, out: &mut O) -> Result<usize, (ErrorCode, usize)> {
        match decode_escape(self.input, p)? {
            Escaped::Byte(b, next) => {
                out.byte(b);
                Ok(next)
            }
            Escaped::CodePoint(cp, next) => {
                out.code_point(cp);
                Ok(next)
            }
        }
    }
}

/// `zend_strtod` on a token that matches the JSON number grammar.
fn parse_double(text: &[u8]) -> f64 {
    std::str::from_utf8(text)
        .ok()
        .and_then(|t| t.parse::<f64>().ok())
        .unwrap_or(0.0)
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    fn scan_all(input: &[u8], options: i64) -> Vec<Token> {
        let mut s = Scanner::new(input, options, false);
        let mut out = Vec::new();
        loop {
            let t = match s.scan() {
                Token::StrLen(len) => Token::Str(s.string_value(len)),
                t => t,
            };
            let stop = matches!(t, Token::Eoi | Token::Error(_));
            out.push(t);
            if stop {
                return out;
            }
        }
    }

    fn one(input: &[u8]) -> Token {
        scan_all(input, 0).remove(0)
    }

    #[test]
    fn punctuation_and_keywords() {
        assert_eq!(
            scan_all(b" {}[]:, null true false\r\n\t", 0),
            vec![
                Token::LBrace,
                Token::RBrace,
                Token::LBracket,
                Token::RBracket,
                Token::Colon,
                Token::Comma,
                Token::Null,
                Token::True,
                Token::False,
                Token::Eoi
            ]
        );
        assert_eq!(one(b"nul"), Token::Error(ErrorCode::Syntax));
        assert_eq!(one(b"True"), Token::Error(ErrorCode::Syntax));
    }

    #[test]
    fn numbers() {
        assert_eq!(one(b"0"), Token::Int(0));
        assert_eq!(one(b"-0"), Token::Int(0));
        assert_eq!(one(b"-0.0"), Token::Double(-0.0));
        assert!(matches!(one(b"-0.0"), Token::Double(d) if d.is_sign_negative()));
        assert_eq!(one(b"123"), Token::Int(123));
        assert_eq!(one(b"1.5e3"), Token::Double(1500.0));
        assert_eq!(one(b"1E-2"), Token::Double(0.01));
        assert_eq!(one(b"9223372036854775807"), Token::Int(i64::MAX));
        assert_eq!(one(b"-9223372036854775808"), Token::Int(i64::MIN));
        assert_eq!(
            one(b"9223372036854775808"),
            Token::Double(9_223_372_036_854_775_808.0)
        );
        assert_eq!(
            scan_all(b"-9223372036854775809", BIGINT_AS_STRING)[0],
            Token::Str(ZStr::from(b"-9223372036854775809".to_vec()))
        );
        assert_eq!(
            scan_all(b"01", 0),
            vec![Token::Int(0), Token::Int(1), Token::Eoi]
        );
        assert_eq!(
            scan_all(b"1.e5", 0),
            vec![Token::Int(1), Token::Error(ErrorCode::Syntax)]
        );
        assert_eq!(
            scan_all(b"1e+", 0),
            vec![Token::Int(1), Token::Error(ErrorCode::Syntax)]
        );
        assert_eq!(one(b"-"), Token::Error(ErrorCode::Syntax));
        assert_eq!(one(b"+1"), Token::Error(ErrorCode::Syntax));
        assert_eq!(one(b".5"), Token::Error(ErrorCode::Syntax));
        assert_eq!(one(b"1e400"), Token::Double(f64::INFINITY));
    }

    #[test]
    fn strings() {
        assert_eq!(one(br#""abc""#), Token::Str(ZStr::from(b"abc".to_vec())));
        assert_eq!(one(br#""""#), Token::Str(ZStr::empty()));
        assert_eq!(
            one(br#""\"\\\/\b\f\n\r\t""#),
            Token::Str(ZStr::from(b"\"\\/\x08\x0c\n\r\t".to_vec()))
        );
        assert_eq!(
            one(br#""\u0041\u00e9\u20AC\ud83d\ude00""#),
            Token::Str(ZStr::from("Aé€😀".as_bytes().to_vec()))
        );
        assert_eq!(one(br#""\u0000""#), Token::Str(ZStr::from(vec![0])));
        assert_eq!(one(br#""\ud83d""#), Token::Error(ErrorCode::Utf16));
        assert_eq!(one(br#""\ude00""#), Token::Error(ErrorCode::Utf16));
        assert_eq!(one(br#""\ud83d\u0041""#), Token::Error(ErrorCode::Utf16));
        assert_eq!(one(br#""\u12""#), Token::Error(ErrorCode::Syntax));
        assert_eq!(one(br#""\x""#), Token::Error(ErrorCode::Syntax));
        assert_eq!(one(b"\"abc"), Token::Error(ErrorCode::Syntax));
        assert_eq!(one(b"\"a\nb\""), Token::Error(ErrorCode::CtrlChar));
        assert_eq!(one(b"\"a\x00b\""), Token::Error(ErrorCode::CtrlChar));
        assert_eq!(one(b"\"\xff\""), Token::Error(ErrorCode::Utf8));
        assert_eq!(
            scan_all(b"\"a\xffb\xe0\x80\"", INVALID_UTF8_IGNORE)[0],
            Token::Str(ZStr::from(b"ab".to_vec()))
        );
        assert_eq!(
            scan_all(b"\"a\xffb\xe0\x80\"", INVALID_UTF8_SUBSTITUTE)[0],
            Token::Str(ZStr::from("a\u{FFFD}b\u{FFFD}\u{FFFD}".as_bytes().to_vec()))
        );
        assert_eq!(
            scan_all(b"\"\xc3\xa9\xf0\x9f\x98\x80\"", 0)[0],
            Token::Str(ZStr::from("é😀".as_bytes().to_vec()))
        );
    }

    #[test]
    fn outside_strings() {
        assert_eq!(one(b"\x00"), Token::Error(ErrorCode::CtrlChar));
        assert_eq!(one(b"\x01"), Token::Error(ErrorCode::CtrlChar));
        assert_eq!(one(b"\x7f"), Token::Error(ErrorCode::Syntax));
        assert_eq!(one("é".as_bytes()), Token::Error(ErrorCode::Syntax));
        assert_eq!(one(b"\xff"), Token::Error(ErrorCode::Utf8));
        assert_eq!(one(b""), Token::Eoi);
    }

    #[test]
    fn locations() {
        let mut s = Scanner::new(b"\n  [\r\n  \"\xc3\xa9\" x", 0, false);
        assert_eq!(s.scan(), Token::LBracket);
        assert_eq!((s.line(), s.column()), (2, 3));
        assert_eq!(s.scan(), Token::StrLen(2));
        assert_eq!((s.line(), s.column()), (3, 3));
        assert_eq!(s.scan(), Token::Error(ErrorCode::Syntax));
        assert_eq!((s.line(), s.column()), (3, 7));
    }

    /// The first pass measures exactly the value the second builds, so the
    /// reservation and the allocation are one exactly sized block.
    #[test]
    fn string_length_is_exact() {
        let cases: &[(&[u8], i64)] = &[
            (&br#""plain""#[..], 0),
            (&br#""a\"\\\/\b\f\n\r\tz""#[..], 0),
            (&br#""\u0041\u00e9\u20ac\ud83d\ude00""#[..], 0),
            ("\"\u{e9}\u{1F600}\"".as_bytes(), 0),
            (&b"\"a\xffb\xe0\x80c\""[..], INVALID_UTF8_IGNORE),
            (&b"\"a\xffb\xe0\x80c\""[..], INVALID_UTF8_SUBSTITUTE),
            (&b"\"\x80\x80\x80\""[..], INVALID_UTF8_SUBSTITUTE),
            (&b"\"\x80\\n\x80\""[..], INVALID_UTF8_SUBSTITUTE),
        ];
        for &(input, options) in cases {
            let mut s = Scanner::new(input, options, false);
            match s.scan() {
                Token::StrLen(len) => {
                    let value = s.string_value(len);
                    assert_eq!(value.len(), len, "{input:?}");
                }
                Token::Str(value) => {
                    assert_eq!(value.len(), input.len() - 2, "{input:?}");
                }
                other => panic!("not a string ({other:?}): {input:?}"),
            }
            // The cursor is after the closing quote either way.
            assert_eq!(s.scan(), Token::Eoi, "{input:?}");
        }
        let mut s = Scanner::new(b"\"\x80\x80\"", INVALID_UTF8_SUBSTITUTE, false);
        assert_eq!(s.scan(), Token::StrLen(6));
        let mut s = Scanner::new(b"\"\x80\x80\"", INVALID_UTF8_IGNORE, false);
        assert_eq!(s.scan(), Token::StrLen(0));
        let mut s = Scanner::new(br#""\ud83d\ude00\u20ac\n""#, 0, false);
        assert_eq!(s.scan(), Token::StrLen(4 + 3 + 1));
        // Validation builds nothing.
        let mut s = Scanner::new(br#""a\nb""#, 0, true);
        assert_eq!(s.scan(), Token::Str(ZStr::empty()));
    }

    #[test]
    fn utf8_table() {
        assert_eq!(utf8_sequence_len(b"\xc2\x80"), Some(2));
        assert_eq!(utf8_sequence_len(b"\xc1\x80"), None);
        assert_eq!(utf8_sequence_len(b"\xe0\x9f\x80"), None);
        assert_eq!(utf8_sequence_len(b"\xed\xa0\x80"), None);
        assert_eq!(utf8_sequence_len(b"\xf4\x90\x80\x80"), None);
        assert_eq!(utf8_sequence_len(b"\xf4\x8f\xbf\xbf"), Some(4));
        assert_eq!(utf8_sequence_len(b"\xf5"), None);
    }
}
