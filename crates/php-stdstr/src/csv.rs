// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! CSV parsing and formatting — ports of `php_fgetcsv()` and
//! `php_fputcsv()` from `ext/standard/file.c`, and the argument handling
//! of `str_getcsv()`, `fgetcsv()` and `fputcsv()`.
//!
//! The parser is locale-sensitive in C (it walks the line with `mbrlen()`).
//! PHP resets `LC_CTYPE` to `C.UTF-8` at startup, so this port uses glibc's
//! UTF-8 `mbrlen()` semantics: valid sequences of 2–6 bytes (no overlongs,
//! no UTF-16 surrogates, values up to `0x7FFFFFFF`) are stepped over as a
//! unit; any other byte counts as a single (invalid) character.

use std::borrow::Cow;

use crate::error::{Notice, Notices, StdError, StdResult};
use crate::search::find_byte;

/// Delimiter/enclosure/escape configuration of a CSV call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CsvOptions {
    /// Field separator (default `,`).
    pub delimiter: u8,
    /// Enclosure character (default `"`).
    pub enclosure: u8,
    /// Escape character; `None` is `PHP_CSV_NO_ESCAPE` (an empty `$escape`).
    pub escape: Option<u8>,
}

impl Default for CsvOptions {
    fn default() -> Self {
        Self {
            delimiter: b',',
            enclosure: b'"',
            escape: Some(b'\\'),
        }
    }
}

/// Validates the `$separator`, `$enclosure` and `$escape` arguments of
/// `str_getcsv()`, `fgetcsv()`, `fputcsv()` (and `SplFileObject`'s CSV
/// methods).
///
/// * `func` — PHP function name used in messages;
/// * `first_arg` — the 1-based position of `$separator` (2 for
///   `str_getcsv`, 3 for `fgetcsv`/`fputcsv`); `$enclosure` and `$escape`
///   follow it;
/// * each argument is `None` when it was not passed.
///
/// Throws `ValueError` "Argument #N ($separator) must be a single
/// character", "... ($enclosure) must be a single character" or "...
/// ($escape) must be empty or a single character".  When `$escape` is not
/// passed, pushes php-src master's (8.4+) deprecation "the $escape
/// parameter must be provided as its default value will change" and uses
/// `\`.  (The VM must turn the deprecation into an exception-aware emit:
/// if a user error handler throws, the call must abort.)
pub fn csv_options(
    func: &'static str,
    first_arg: u32,
    delimiter: Option<&[u8]>,
    enclosure: Option<&[u8]>,
    escape: Option<&[u8]>,
    notices: &mut Notices,
) -> StdResult<CsvOptions> {
    let mut opts = CsvOptions::default();
    if let Some(d) = delimiter {
        let [c] = d else {
            return Err(StdError::arg_value(
                func,
                first_arg,
                "separator",
                "must be a single character",
            ));
        };
        opts.delimiter = *c;
    }
    if let Some(e) = enclosure {
        let [c] = e else {
            return Err(StdError::arg_value(
                func,
                first_arg + 1,
                "enclosure",
                "must be a single character",
            ));
        };
        opts.enclosure = *c;
    }
    opts.escape = csv_escape_argument(func, first_arg + 2, escape, notices)?;
    Ok(opts)
}

/// `php_csv_handle_escape_argument()`: `Ok(None)` is `PHP_CSV_NO_ESCAPE`.
pub fn csv_escape_argument(
    func: &'static str,
    arg_num: u32,
    escape: Option<&[u8]>,
    notices: &mut Notices,
) -> StdResult<Option<u8>> {
    match escape {
        Some(e) if e.len() > 1 => Err(StdError::arg_value(
            func,
            arg_num,
            "escape",
            "must be empty or a single character",
        )),
        Some(e) => Ok(e.first().copied()),
        None => {
            notices.push(Notice::deprecated(
                func,
                "the $escape parameter must be provided as its default value will change",
            ));
            Ok(Some(b'\\'))
        }
    }
}

/// `fgetcsv()`'s `$length` handling: `None`/`0` mean "whole line"
/// (`Ok(None)`); otherwise the line must be read with
/// `php_stream_get_line(stream, buf, length + 1)`, i.e. at most `length`
/// bytes.  Throws `fgetcsv(): Argument #2 ($length) must be between 0 and
/// 9223372036854775806` for negative values.  Must be called after
/// [`csv_options`] to keep PHP's error order.
pub fn fgetcsv_length(length: Option<i64>) -> StdResult<Option<u64>> {
    match length {
        None | Some(0) => Ok(None),
        Some(l) if !(0..=i64::MAX - 1).contains(&l) => Err(StdError::arg_value(
            "fgetcsv",
            2,
            "length",
            &format!("must be between 0 and {}", i64::MAX - 1),
        )),
        Some(l) => Ok(u64::try_from(l).ok()),
    }
}

/// glibc `mbrlen()` in a UTF-8 locale, collapsed to what `php_fgetcsv`
/// distinguishes: the length of a valid character, or `-1` for an invalid
/// or incomplete sequence (`-1` and `-2` are handled identically).
fn mblen(s: &[u8]) -> isize {
    let Some(&b0) = s.first() else { return 0 };
    let (n, min) = match b0 {
        0x00..=0x7f => return 1,
        0xc2..=0xdf => (2usize, 0x80u32),
        0xe0..=0xef => (3, 0x800),
        0xf0..=0xf7 => (4, 0x1_0000),
        0xf8..=0xfb => (5, 0x20_0000),
        0xfc..=0xfd => (6, 0x400_0000),
        _ => return -1,
    };
    if s.len() < n {
        return -1;
    }
    let lead_bits = 0x7f_u32 >> n;
    let mut v = u32::from(b0) & lead_bits;
    for &c in &s[1..n] {
        if c & 0xc0 != 0x80 {
            return -1;
        }
        v = (v << 6) | u32::from(c & 0x3f);
    }
    if v < min || (0xd800..=0xdfff).contains(&v) {
        return -1;
    }
    isize::try_from(n).unwrap_or(-1)
}

/// `isspace()` in the C/C.UTF-8 locale for a single byte.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `php_fgetcsv_lookup_trailing_spaces()`: the index where a trailing
/// `"\r"`, `"\n"` or `"\r\n"` begins (despite the name it strips nothing
/// else).
fn lookup_trailing_spaces(s: &[u8]) -> usize {
    let mut last = [0u8; 2];
    let mut ptr = 0usize;
    while ptr < s.len() {
        let inc = if s[ptr] == 0 { 1 } else { mblen(&s[ptr..]) };
        let inc = if inc < 0 {
            1
        } else {
            last[0] = last[1];
            last[1] = s[ptr];
            inc.unsigned_abs()
        };
        ptr += inc;
    }
    match last[1] {
        b'\n' if last[0] == b'\r' => ptr - 2,
        b'\n' | b'\r' => ptr - 1,
        _ => ptr,
    }
}

/// Strips a single trailing ASCII `\r\n`, `\n`, or `\r`.
#[inline]
fn strip_ascii_eol(s: &[u8]) -> &[u8] {
    if let Some(rest) = s.strip_suffix(b"\r\n") {
        rest
    } else if let Some(rest) = s.strip_suffix(b"\n").or_else(|| s.strip_suffix(b"\r")) {
        rest
    } else {
        s
    }
}

/// Whether every byte in `s` is ASCII (`< 0x80`) and none is `enclosure`,
/// `\r`, or `\n` (SWAR 8 bytes at a step).
#[inline]
fn is_plain_unquoted_ascii(s: &[u8], enclosure: u8) -> bool {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let p_enc = LO * u64::from(enclosure);
    let p_cr = LO * u64::from(b'\r');
    let p_lf = LO * u64::from(b'\n');
    let (chunks, rest) = s.as_chunks::<8>();
    for &c in chunks {
        let w = u64::from_le_bytes(c);
        if w & HI != 0 {
            return false;
        }
        let w_enc = w ^ p_enc;
        let w_cr = w ^ p_cr;
        let w_lf = w ^ p_lf;
        let hit = ((w_enc.wrapping_sub(LO) & !w_enc)
            | (w_cr.wrapping_sub(LO) & !w_cr)
            | (w_lf.wrapping_sub(LO) & !w_lf))
            & HI;
        if hit != 0 {
            return false;
        }
    }
    for &b in rest {
        if b >= 0x80 || b == enclosure || b == b'\r' || b == b'\n' {
            return false;
        }
    }
    true
}

/// The record `s` without its end of line, if none of the parser's special
/// cases can come up in it: every byte is ASCII and none is the enclosure, `\r`
/// or `\n`, and neither is the delimiter.
///
/// Each byte is a character then in any locale, spaces lead to no enclosure, the
/// escape character has no meaning, there is no end of line to cut from a field
/// and no further line to read: the fields are what lies between delimiters.
fn plain_record<'a>(s: &'a [u8], opts: &CsvOptions) -> Option<&'a [u8]> {
    if !opts.delimiter.is_ascii()
        || !opts.enclosure.is_ascii()
        || matches!(opts.delimiter, b'\r' | b'\n' | 0)
        || opts.enclosure == 0
    {
        return None;
    }
    let record = strip_ascii_eol(s);
    is_plain_unquoted_ascii(record, opts.enclosure).then_some(record)
}

/// [`fgetcsv_parse_with`] of a line that needs no parser: `None`, nothing
/// emitted, for a line that has an enclosure, another line end or a byte that
/// is not ASCII.
pub fn plain_record_with(
    line: &[u8],
    opts: &CsvOptions,
    mut emit: impl FnMut(&[u8]),
) -> Option<bool> {
    let mut rest = plain_record(line, opts)?;
    if rest.is_empty() {
        return Some(false);
    }
    while let Some(end) = find_byte(rest, opts.delimiter) {
        emit(&rest[..end]);
        rest = &rest[end + 1..];
    }
    emit(rest);
    Some(true)
}

/// The current line buffer of the parser (`buf`, with a virtual NUL terminator
/// at `buf.len()` matching C's NUL-terminated buffer without copying).
struct Line<'a> {
    buf: Cow<'a, [u8]>,
    limit: usize,
    eol_len: usize,
}

impl<'a> Line<'a> {
    fn from_slice(buf: &'a [u8]) -> Self {
        let limit = lookup_trailing_spaces(buf);
        let eol_len = buf.len() - limit;
        Self {
            buf: Cow::Borrowed(buf),
            limit,
            eol_len,
        }
    }

    fn from_owned(buf: Vec<u8>) -> Self {
        let limit = lookup_trailing_spaces(&buf);
        let eol_len = buf.len() - limit;
        Self {
            buf: Cow::Owned(buf),
            limit,
            eol_len,
        }
    }

    /// `*ptr` (reads past the end see the virtual NUL terminator).
    #[inline]
    fn at(&self, i: usize) -> u8 {
        self.buf.get(i).copied().unwrap_or(0)
    }

    /// `bptr < limit ? (*bptr == '\0' ? 1 : php_mblen(bptr, limit - bptr)) : 0`
    #[inline]
    fn inc_len(&self, bptr: usize) -> isize {
        if bptr < self.limit {
            if self.buf[bptr] == 0 {
                1
            } else {
                mblen(&self.buf[bptr..self.limit])
            }
        } else {
            0
        }
    }

    /// Appends `from..to` (clamped to `buf.len() + 1`, where index `buf.len()`
    /// is the virtual NUL terminator C's parser can copy when `$escape` is
    /// `"\0"`, GH-12151) into `out`.
    fn push_slice(&self, from: usize, to: usize, out: &mut Vec<u8>) {
        let len = self.buf.len();
        let to = to.min(len + 1);
        if from >= to {
            return;
        }
        let real_to = to.min(len);
        if from < real_to {
            out.extend_from_slice(&self.buf[from..real_to]);
        }
        if to > len {
            out.push(0);
        }
    }
}

fn step(inc: isize) -> usize {
    inc.unsigned_abs()
}

/// The parser of `php_fgetcsv()`, for any line and options.
#[allow(clippy::too_many_lines)] // mirrors the single C function
fn parse_general_with(
    line: &[u8],
    opts: &CsvOptions,
    next_line: &mut dyn FnMut() -> Option<Vec<u8>>,
    emit: &mut dyn FnMut(&[u8]),
) -> bool {
    let CsvOptions {
        delimiter,
        enclosure,
        escape,
    } = *opts;
    let mut ln = Line::from_slice(line);
    let mut bptr = 0usize;
    let mut first_field = true;
    let mut temp: Vec<u8> = Vec::new();
    loop {
        let mut inc_len = ln.inc_len(bptr);
        if inc_len == 1 {
            let mut ws = bptr;
            while ln.at(ws) != delimiter && is_space(ln.at(ws)) {
                ws += 1;
            }
            if ln.at(ws) == enclosure && ws < ln.limit {
                bptr = ws;
            }
        }
        if first_field && bptr == ln.limit {
            return false;
        }
        first_field = false;
        if inc_len != 0 && ln.at(bptr) == enclosure {
            // 2A. enclosure-delimited field
            temp.clear();
            let mut state = 0u8;
            bptr += 1;
            let mut hunk = bptr;
            loop {
                match inc_len {
                    0 => {
                        if state == 2 {
                            ln.push_slice(hunk, bptr - 1, &mut temp);
                            hunk = bptr;
                            break;
                        }
                        if state == 1 {
                            ln.push_slice(hunk, bptr, &mut temp);
                            hunk = bptr;
                        }
                        if hunk != ln.limit {
                            ln.push_slice(hunk, bptr, &mut temp);
                            hunk = bptr;
                        }
                        // add the embedded line end to the field
                        ln.push_slice(ln.limit, ln.limit + ln.eol_len, &mut temp);
                        if let Some(nb) = next_line() {
                            ln = Line::from_owned(nb);
                            bptr = 0;
                            hunk = 0;
                            state = 0;
                        } else {
                            // unterminated enclosure: the rest is the field
                            if bptr > ln.limit {
                                if hunk == bptr {
                                    hunk -= 1;
                                }
                                bptr -= 1;
                            }
                            break;
                        }
                    }
                    1 | -1 | -2 => match state {
                        1 => {
                            // escaped
                            bptr += 1;
                            state = 0;
                        }
                        2 => {
                            if ln.at(bptr) != enclosure {
                                // real enclosure
                                ln.push_slice(hunk, bptr - 1, &mut temp);
                                hunk = bptr;
                                break;
                            }
                            // embedded (doubled) enclosure
                            ln.push_slice(hunk, bptr, &mut temp);
                            bptr += 1;
                            hunk = bptr;
                            state = 0;
                        }
                        _ => {
                            let c = ln.at(bptr);
                            if c == enclosure {
                                state = 2;
                            } else if escape == Some(c) {
                                state = 1;
                            }
                            bptr += 1;
                        }
                    },
                    n => match state {
                        2 => {
                            ln.push_slice(hunk, bptr - 1, &mut temp);
                            hunk = bptr;
                            break;
                        }
                        1 => {
                            bptr += step(n);
                            ln.push_slice(hunk, bptr, &mut temp);
                            hunk = bptr;
                            state = 0;
                        }
                        _ => bptr += step(n),
                    },
                }
                inc_len = ln.inc_len(bptr);
            }
            // look for the delimiter
            inc_len = seek_delimiter(&ln, &mut bptr, inc_len, delimiter);
            ln.push_slice(hunk, bptr, &mut temp);
            bptr += step(inc_len);
            emit(&temp);
        } else {
            // 2B. non-enclosed field (borrowed directly from `ln.buf`)
            let hunk = bptr;
            inc_len = seek_delimiter(&ln, &mut bptr, inc_len, delimiter);
            let field = ln.buf.get(hunk..bptr).unwrap_or_default();
            let comp_end = lookup_trailing_spaces(field);
            emit(&field[..comp_end]);
            if ln.at(bptr) == delimiter {
                bptr += 1;
            }
        }
        if inc_len <= 0 {
            break;
        }
    }
    true
}

/// `php_fgetcsv()`: parses one CSV record starting with `line`, passing each
/// field to `emit`; `false`, nothing emitted, for a blank line (PHP's
/// `[null]`). `next_line` is as [`fgetcsv_parse`]'s.
pub fn fgetcsv_parse_with(
    line: &[u8],
    opts: &CsvOptions,
    next_line: &mut dyn FnMut() -> Option<Vec<u8>>,
    mut emit: impl FnMut(&[u8]),
) -> bool {
    plain_record_with(line, opts, &mut emit)
        .unwrap_or_else(|| parse_general_with(line, opts, next_line, &mut emit))
}

/// `php_fgetcsv()`: parses one CSV record starting with `line`.
///
/// `line` is the raw line as read by `fgets` (including its line
/// terminator).  When an enclosed field spans the end of the line,
/// `next_line` is called to fetch the following raw line (return `None` at
/// EOF); `str_getcsv()` passes a closure that always returns `None`.
///
/// Returns `None` for a blank line — PHP then returns `[null]` (see
/// `php_bc_fgetcsv_empty_line()`).  Fields are returned in order.
#[allow(clippy::needless_pass_by_value)] // the callers have read the line into a `Vec`
pub fn fgetcsv_parse(
    line: Vec<u8>,
    opts: &CsvOptions,
    next_line: &mut dyn FnMut() -> Option<Vec<u8>>,
) -> Option<Vec<Vec<u8>>> {
    let mut values = Vec::new();
    fgetcsv_parse_with(&line, opts, next_line, |f| values.push(f.to_vec())).then_some(values)
}

/// The "look up for a delimiter" loops (`quit_loop_3` / `quit_loop_4`):
/// advances `bptr` to the delimiter or the end and returns the final
/// `inc_len` (1 at a delimiter, 0 at the end).
fn seek_delimiter(ln: &Line<'_>, bptr: &mut usize, mut inc_len: isize, delimiter: u8) -> isize {
    loop {
        match inc_len {
            0 => return 0,
            1 | -1 | -2 => {
                inc_len = 1;
                if ln.at(*bptr) == delimiter {
                    return 1;
                }
            }
            _ => {}
        }
        *bptr += step(inc_len);
        inc_len = ln.inc_len(*bptr);
    }
}

/// [`str_getcsv`], passing each field to `emit`; `false`, nothing emitted, for
/// blank input (PHP's `[null]`).
pub fn str_getcsv_with(s: &[u8], opts: &CsvOptions, emit: impl FnMut(&[u8])) -> bool {
    fgetcsv_parse_with(s, opts, &mut || None, emit)
}

/// `str_getcsv(string $string, string $separator = ",", string $enclosure =
/// "\"", string $escape = "\\"): array`.
///
/// Parses `s` as a single record (embedded newlines inside enclosures are
/// kept).  `None` means PHP's `[null]` (blank input).  Validate the
/// arguments first with [`csv_options`]`("str_getcsv", 2, …)`.
pub fn str_getcsv(s: &[u8], opts: &CsvOptions) -> Option<Vec<Vec<u8>>> {
    let mut values = Vec::new();
    str_getcsv_with(s, opts, |f| values.push(f.to_vec())).then_some(values)
}

/// `php_fputcsv()` line formatting — backs `fputcsv()` (and
/// `SplFileObject::fputcsv()`).
///
/// The VM converts every array element to string first
/// (`zval_get_string`, which may warn/throw).  A field is enclosed when it
/// contains the delimiter, the enclosure, the escape character, `\n`,
/// `\r`, `\t` or a space; inside it, enclosure characters are doubled
/// unless they directly follow the escape character.  The line ends with
/// `eol` (default `"\n"`).  `fputcsv()` returns the number of bytes
/// written.
pub fn fputcsv_line<F: AsRef<[u8]>>(
    fields: &[F],
    opts: &CsvOptions,
    eol: Option<&[u8]>,
) -> Vec<u8> {
    let CsvOptions {
        delimiter,
        enclosure,
        escape,
    } = *opts;
    let eol_bytes = eol.unwrap_or(b"\n");
    let cap: usize = fields
        .iter()
        .map(|f| f.as_ref().len())
        .sum::<usize>()
        .saturating_add(fields.len())
        .saturating_add(eol_bytes.len());
    let mut out = Vec::with_capacity(cap);
    for (i, f) in fields.iter().enumerate() {
        let f = f.as_ref();
        let needs = f.iter().any(|&c| {
            c == delimiter
                || c == enclosure
                || escape == Some(c)
                || matches!(c, b'\n' | b'\r' | b'\t' | b' ')
        });
        if needs {
            out.push(enclosure);
            let mut escaped = false;
            for &c in f {
                if escape == Some(c) {
                    escaped = true;
                } else if !escaped && c == enclosure {
                    out.push(enclosure);
                } else {
                    escaped = false;
                }
                out.push(c);
            }
            out.push(enclosure);
        } else {
            out.extend_from_slice(f);
        }
        if i + 1 != fields.len() {
            out.push(delimiter);
        }
    }
    out.extend_from_slice(eol_bytes);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> CsvOptions {
        CsvOptions::default()
    }

    fn strs(v: &[&str]) -> Vec<Vec<u8>> {
        v.iter().map(|s| s.as_bytes().to_vec()).collect()
    }

    #[test]
    fn basic_parse() {
        assert_eq!(str_getcsv(b"a,b,c", &opts()), Some(strs(&["a", "b", "c"])));
        assert_eq!(str_getcsv(b"", &opts()), None);
        assert_eq!(
            str_getcsv(b"\"a,b\",\"c\"\"d\",e\n", &opts()),
            Some(strs(&["a,b", "c\"d", "e"]))
        );
        assert_eq!(str_getcsv(b"\"a\nb\"", &opts()), Some(strs(&["a\nb"])));
        assert_eq!(str_getcsv(b"a,", &opts()), Some(strs(&["a", ""])));
    }

    /// Expectations from php-src master's `fgetcsv.phpt` / `str_getcsv_001.phpt`.
    #[test]
    fn phpt_expectations() {
        let o = opts();
        assert_eq!(
            str_getcsv(b"aaa,\"bbb\n", &o),
            Some(strs(&["aaa", "bbb\n"]))
        );
        assert_eq!(str_getcsv(b"aaa,\"bbb", &o), Some(strs(&["aaa", "bbb"])));
        assert_eq!(
            str_getcsv(b"aaa\"\\\"a\",\"bbb\"", &o),
            Some(strs(&["aaa\"\\\"a\"", "bbb"]))
        );
        let o = CsvOptions {
            delimiter: b'.',
            enclosure: b'|',
            escape: Some(b'-'),
        };
        assert_eq!(
            str_getcsv(b"|f.|.|bar|.|-|-.|", &o),
            Some(strs(&["f.", "bar", "-|-."]))
        );
        let o = CsvOptions {
            delimiter: b' ',
            enclosure: b'.',
            escape: None,
        };
        assert_eq!(
            str_getcsv(b".foo  . .  bar  .", &o),
            Some(strs(&["foo  ", "  bar  "]))
        );
    }

    #[test]
    fn multi_line() {
        let mut lines = vec![b"c\"\n".to_vec(), b"x\n".to_vec()].into_iter();
        let r = fgetcsv_parse(b"a,\"b\n".to_vec(), &opts(), &mut || lines.next());
        assert_eq!(r, Some(strs(&["a", "b\nc"])));
        assert_eq!(lines.next(), Some(b"x\n".to_vec()));
    }

    #[test]
    fn put() {
        assert_eq!(
            fputcsv_line(&["a", "b c", "d\"e", "f\\\"g"], &opts(), None),
            b"a,\"b c\",\"d\"\"e\",\"f\\\"g\"\n"
        );
        assert_eq!(fputcsv_line::<&str>(&[], &opts(), Some(b"\r\n")), b"\r\n");
    }

    #[test]
    fn options() {
        let mut n = Vec::new();
        let e = csv_options("str_getcsv", 2, Some(b""), None, Some(b""), &mut n).unwrap_err();
        assert_eq!(
            e.to_string(),
            "str_getcsv(): Argument #2 ($separator) must be a single character"
        );
        let e = csv_options("fputcsv", 3, None, None, Some(b"ab"), &mut n).unwrap_err();
        assert_eq!(
            e.to_string(),
            "fputcsv(): Argument #5 ($escape) must be empty or a single character"
        );
        assert!(n.is_empty());
        let o = csv_options("str_getcsv", 2, None, None, None, &mut n).unwrap_or_default();
        assert_eq!(o.escape, Some(b'\\'));
        assert_eq!(
            n[0].to_string(),
            "str_getcsv(): the $escape parameter must be provided as its default value will change"
        );
        assert!(fgetcsv_length(Some(-1)).is_err());
        assert_eq!(fgetcsv_length(Some(0)), Ok(None));
    }

    #[test]
    fn mb() {
        assert_eq!(mblen(b"\xc3\xa9"), 2);
        assert_eq!(mblen(b"\xed\xa0\x80"), -1);
        assert_eq!(mblen(b"\xf4\x90\x80\x80"), 4);
        assert_eq!(mblen(b"\xf8\x88\x80\x80\x80"), 5);
        assert_eq!(mblen(b"\xe0\x80\x80"), -1);
        assert_eq!(mblen(b"\xc3"), -1);
    }

    /// Runs `parse_general_with` directly so tests can assert 100% parity
    /// between the unquoted ASCII fast path (`str_getcsv_with`) and the
    /// general parser across every boundary case.
    fn general_str_getcsv(s: &[u8], o: &CsvOptions) -> Option<Vec<Vec<u8>>> {
        let mut out = Vec::new();
        parse_general_with(s, o, &mut || None, &mut |f| out.push(f.to_vec())).then_some(out)
    }

    #[test]
    fn str_getcsv_with_fast_and_general_parity() {
        let default = opts();
        let cases: &[(&[u8], CsvOptions, bool)] = &[
            // (input, options, expects_fast_path)
            (b"", default, true),
            (b"\n", default, true),
            (b"\r", default, true),
            (b"\r\n", default, true),
            (b"a,b,c", default, true),
            (b"a,b,c\n", default, true),
            (b"a,b,c\r\n", default, true),
            (b"a,b,c\r", default, true),
            (b"a,b,", default, true),
            (b",", default, true),
            (b",,,", default, true),
            (b"   \n", default, true),
            (b"  hello , world \t \r\n", default, true),
            (b"abcdefgh,ijklmnop,qrstuvwx,yz0123456789\n", default, true),
            // Backslash in unquoted field stays literal in fast path too
            (b"a\\b,c\\d,e\\\n", default, true),
            // Quoted / doubled / escaped -> general path
            (b"\"a,b\",\"c\"\"d\",e\n", default, false),
            (b"  \"quoted\",plain", default, false),
            (b"\"a\\\",b\",c", default, false),
            (b"\"line1\nline2\",b", default, false),
            // Embedded CR/LF inside unquoted field -> general path
            (b"a\n,b\n", default, false),
            (b"a\r,b\r\n", default, false),
            (b"a\r\r\n", default, false),
            // Multibyte UTF-8 & invalid UTF-8 -> general path
            ("café,naïve,日本語\n".as_bytes(), default, false),
            (b"\xc3\xa9,\"\xc3\xa9,\xc3\xa0\",z\r\n", default, false),
            (b"a\xff,b\r\xff\n", default, false),
            // NUL escape (GH-12151)
            (
                b"\"abc\0",
                CsvOptions {
                    delimiter: b',',
                    enclosure: b'"',
                    escape: Some(0),
                },
                false,
            ),
            // Custom delimiter/enclosure
            (
                b"one;two;three\n",
                CsvOptions {
                    delimiter: b';',
                    enclosure: b'\'',
                    escape: None,
                },
                true,
            ),
            (
                b"a b c\n",
                CsvOptions {
                    delimiter: b' ',
                    enclosure: b'"',
                    escape: None,
                },
                true,
            ),
            (
                b"a\nb\n",
                CsvOptions {
                    delimiter: b'\n',
                    enclosure: b'"',
                    escape: None,
                },
                false,
            ),
            (
                b"a\x80b",
                CsvOptions {
                    delimiter: 0x80,
                    enclosure: b'"',
                    escape: None,
                },
                false,
            ),
        ];
        for (input, o, expect_fast) in cases {
            assert_eq!(
                plain_record(input, o).is_some(),
                *expect_fast,
                "fast-path classification mismatch for {input:?} with {o:?}"
            );
            let mut streamed = Vec::new();
            let got = str_getcsv_with(input, o, |f| streamed.push(f.to_vec())).then_some(streamed);
            let expected = general_str_getcsv(input, o);
            assert_eq!(got, expected, "parity mismatch for {input:?} with {o:?}");
        }
    }

    #[test]
    fn fgetcsv_parse_with_streams_single_and_multiline() {
        // Fast unquoted single-line never invokes continuation closure.
        let mut called = false;
        let mut out = Vec::new();
        let ok = fgetcsv_parse_with(
            b"col1,col2,col3\r\n",
            &opts(),
            &mut || {
                called = true;
                None
            },
            |f| out.push(f.to_vec()),
        );
        assert!(ok);
        assert!(!called);
        assert_eq!(out, strs(&["col1", "col2", "col3"]));

        // Quoted multi-line streams via continuation closure without Vec<Vec<u8>>.
        let mut lines = vec![b"line2\",tail\n".to_vec()].into_iter();
        let mut out2 = Vec::new();
        let ok2 = fgetcsv_parse_with(b"head,\"line1\n", &opts(), &mut || lines.next(), |f| {
            out2.push(f.to_vec());
        });
        assert!(ok2);
        assert_eq!(out2, strs(&["head", "line1\nline2", "tail"]));
    }
}
