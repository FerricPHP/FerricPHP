// Derived from php-src ext/standard/formatted_print.c. Similarity metric to original: 40%
//   Copyright © The PHP Group and Contributors. Author: Stig Sæther Bakken <ssb@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The `sprintf()` family engine — a port of `php_formatted_print()` from
//! `ext/standard/formatted_print.c`.
//!
//! Arguments are accessed through the [`FormatArg`] trait so the VM can
//! plug in its own value type; implementations are provided for the common
//! Rust scalar and string types (handy for tests and internal callers).

use std::borrow::Cow;
use std::convert::Infallible;
use std::fmt;
use std::mem::MaybeUninit;

use php_runtime::string::ZStrBuilder;

use super::double::{conv_fp_fixed_stack, php_conv_fp, zend_gcvt, FIXED_BUF};
use crate::diag::{Diagnostic, DiagnosticSink, ErrorLevel};
use crate::numeric::{scan_numeric, NumericValue};

/// Stack buffer size for [`format_fixed_float_stack`].
pub const FIXED_FLOAT_BUF: usize = FIXED_BUF;

/// Allocation-free fixed-point float formatting (`%f`/`%F` with `.` decimal
/// point) into `buf`: returns `Some((len, is_negative))` when `num` is finite
/// and its scaled value fits a `u64` (`precision <= 19`), else `None`.
#[inline]
#[must_use]
pub fn format_fixed_float_stack(
    num: f64,
    precision: i32,
    always_sign: bool,
    buf: &mut [u8; FIXED_FLOAT_BUF],
) -> Option<(usize, bool)> {
    conv_fp_fixed_stack(num, precision, b'.', always_sign, buf)
}

/// Byte sink for [`php_formatted_print_into`], [`php_formatted_print_with`],
/// and [`super::number_format_into`].
///
/// Implemented for `Vec<u8>`, [`ZStrBuilder`] (eliminating intermediate
/// `Vec<u8> -> ZStr` copies), and [`StackSink`] (zero-allocation stack path
/// for `printf` / `fprintf` outputs up to `N` bytes).
pub trait FormatSink {
    /// Appends a single byte.
    fn push_byte(&mut self, b: u8);
    /// Appends a slice of bytes.
    fn push_bytes(&mut self, bytes: &[u8]);
    /// Appends `count` copies of `byte`.
    fn push_repeated(&mut self, byte: u8, count: usize);
    /// Ensures capacity for at least `additional` more bytes.
    fn reserve(&mut self, additional: usize);
    /// Number of bytes written so far.
    fn len(&self) -> usize;
    /// Whether no bytes have been written yet.
    #[inline]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl FormatSink for Vec<u8> {
    #[inline]
    fn push_byte(&mut self, b: u8) {
        self.push(b);
    }

    #[inline]
    fn push_bytes(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }

    #[inline]
    fn push_repeated(&mut self, byte: u8, count: usize) {
        self.resize(self.len() + count, byte);
    }

    #[inline]
    fn reserve(&mut self, additional: usize) {
        Vec::reserve(self, additional);
    }

    #[inline]
    fn len(&self) -> usize {
        Vec::len(self)
    }
}

impl FormatSink for ZStrBuilder {
    #[inline]
    fn push_byte(&mut self, b: u8) {
        self.push(b);
    }

    #[inline]
    fn push_bytes(&mut self, bytes: &[u8]) {
        ZStrBuilder::push_bytes(self, bytes);
    }

    #[inline]
    fn push_repeated(&mut self, byte: u8, count: usize) {
        if count == 0 {
            return;
        }
        ZStrBuilder::reserve(self, count);
        let spare = self.spare();
        debug_assert!(spare.len() >= count);
        // SAFETY: `ZStrBuilder::reserve(count)` guarantees `spare.len() >= count`;
        // `write_bytes` initializes all `count` bytes in `spare` before
        // `advance(count)` exposes them.
        unsafe {
            std::ptr::write_bytes(spare.as_mut_ptr().cast::<u8>(), byte, count);
            self.advance(count);
        }
    }

    #[inline]
    fn reserve(&mut self, additional: usize) {
        ZStrBuilder::reserve(self, additional);
    }

    #[inline]
    fn len(&self) -> usize {
        ZStrBuilder::len(self)
    }
}

/// A stack-first [`FormatSink`] storing up to `N` bytes in an uninitialized
/// stack array before spilling seamlessly into a heap `Vec<u8>`.
///
/// Used by `printf`/`vprintf`/`fprintf`/`vfprintf`, which consume the
/// formatted `&[u8]` slice immediately without constructing a `ZStr`: outputs
/// up to `N` bytes perform zero heap allocations, are 100% re-entrant, and
/// leave `memory_get_usage()` untouched.
pub struct StackSink<const N: usize = 512> {
    stack: [MaybeUninit<u8>; N],
    len: usize,
    heap: Option<Vec<u8>>,
}

impl<const N: usize> fmt::Debug for StackSink<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StackSink")
            .field("len", &self.len())
            .field("spilled", &self.heap.is_some())
            .finish()
    }
}

impl<const N: usize> Default for StackSink<N> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> StackSink<N> {
    /// Creates an empty stack-backed sink without zero-initializing `stack`.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            stack: [MaybeUninit::uninit(); N],
            len: 0,
            heap: None,
        }
    }

    /// Returns all bytes written so far.
    #[inline]
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        if let Some(ref v) = self.heap {
            v.as_slice()
        } else {
            // SAFETY: `self.stack[..self.len]` is initialized and `self.len <= N`.
            unsafe { std::slice::from_raw_parts(self.stack.as_ptr().cast::<u8>(), self.len) }
        }
    }

    #[cold]
    #[inline(never)]
    fn spill(&mut self, additional: usize) -> &mut Vec<u8> {
        let cap = self.len.saturating_add(additional).max(N.saturating_mul(2));
        let mut v = Vec::with_capacity(cap);
        // SAFETY: `self.stack[..self.len]` is initialized and `self.len <= N`.
        let init =
            unsafe { std::slice::from_raw_parts(self.stack.as_ptr().cast::<u8>(), self.len) };
        v.extend_from_slice(init);
        self.heap.insert(v)
    }
}

impl<const N: usize> FormatSink for StackSink<N> {
    #[inline]
    fn push_byte(&mut self, b: u8) {
        if let Some(ref mut v) = self.heap {
            v.push(b);
            return;
        }
        if self.len < N {
            self.stack[self.len].write(b);
            self.len += 1;
        } else {
            self.spill(1).push(b);
        }
    }

    #[inline]
    fn push_bytes(&mut self, bytes: &[u8]) {
        if let Some(ref mut v) = self.heap {
            v.extend_from_slice(bytes);
            return;
        }
        let Some(new_len) = self.len.checked_add(bytes.len()) else {
            self.spill(bytes.len()).extend_from_slice(bytes);
            return;
        };
        if new_len <= N {
            // SAFETY: `self.len + bytes.len() <= N`, so destination lies inside
            // `self.stack` and does not overlap `bytes`.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    self.stack.as_mut_ptr().add(self.len).cast::<u8>(),
                    bytes.len(),
                );
            }
            self.len = new_len;
        } else {
            self.spill(bytes.len()).extend_from_slice(bytes);
        }
    }

    #[inline]
    fn push_repeated(&mut self, byte: u8, count: usize) {
        if count == 0 {
            return;
        }
        if let Some(ref mut v) = self.heap {
            v.resize(v.len() + count, byte);
            return;
        }
        let Some(new_len) = self.len.checked_add(count) else {
            let v = self.spill(count);
            v.resize(v.len() + count, byte);
            return;
        };
        if new_len <= N {
            // SAFETY: `self.len + count <= N`, so destination lies inside
            // `self.stack` and is writable.
            unsafe {
                std::ptr::write_bytes(
                    self.stack.as_mut_ptr().add(self.len).cast::<u8>(),
                    byte,
                    count,
                );
            }
            self.len = new_len;
        } else {
            let v = self.spill(count);
            v.resize(v.len() + count, byte);
        }
    }

    #[inline]
    fn reserve(&mut self, additional: usize) {
        if let Some(ref mut v) = self.heap {
            v.reserve(additional);
        } else if additional > N - self.len {
            let _ = self.spill(additional);
        }
    }

    #[inline]
    fn len(&self) -> usize {
        self.heap.as_ref().map_or(self.len, Vec::len)
    }
}

/// `memchr()`: offset of the first `needle` byte in `hay`, matching C's
/// `memchr(format, '%', format_len)` in `ext/standard/formatted_print.c`.
#[inline]
fn find_byte(hay: &[u8], needle: u8) -> Option<usize> {
    if hay.is_empty() {
        return None;
    }
    // SAFETY: `hay` is a valid slice of `hay.len()` readable bytes; `memchr`
    // reads at most `hay.len()` bytes and returns null or a pointer inside `hay`.
    let p = unsafe { libc::memchr(hay.as_ptr().cast(), libc::c_int::from(needle), hay.len()) };
    if p.is_null() {
        None
    } else {
        Some(p as usize - hay.as_ptr() as usize)
    }
}

/// Error returned by [`php_formatted_print_with`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatPrintError<E> {
    /// A format-string, argument-count, or field-width error from the engine.
    Format(FormatError),
    /// An error raised while converting an argument or reporting a diagnostic
    /// (e.g. a PHP exception thrown by `__toString()` or a custom error handler).
    Arg(E),
}

/// On-demand argument provider for [`php_formatted_print_with`].
///
/// Unlike `&[&dyn FormatArg]`, methods take `&mut self` and return `Result`,
/// allowing the VM to convert each argument lazily only to the type required
/// by the active format specifier, in exact PHP format-string order, without
/// pre-allocating conversion tables or copying `ZStr` bytes.
pub trait FormatArgs {
    /// Error type produced by argument conversions or diagnostics.
    type Error;

    /// Total number of arguments.
    fn len(&self) -> usize;

    /// Whether no arguments were provided.
    #[inline]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `IS_LONG` after dereferencing, used for `*` width/precision (never coerced).
    fn exact_int(&mut self, index: usize) -> Result<Option<i64>, Self::Error>;

    /// `zval_get_long()` for argument `index`.
    fn get_int(&mut self, index: usize) -> Result<i64, Self::Error>;

    /// `zval_get_double()` for argument `index`.
    fn get_float(&mut self, index: usize) -> Result<f64, Self::Error>;

    /// `zval_get_tmp_string()` for argument `index`, passing the bytes to `f`
    /// without copying `ZStr` payloads or heap-allocating integer digits.
    fn with_str<R>(&mut self, index: usize, f: impl FnOnce(&[u8]) -> R) -> Result<R, Self::Error>;

    /// Reports a printf diagnostic (e.g. precision truncation notice) in exact
    /// format-string order.
    fn report_diagnostic(&mut self, diag: Diagnostic) -> Result<(), Self::Error>;
}

const FLOAT_PRECISION: i32 = 6;
const MAX_FLOAT_PRECISION: i32 = 53;
const INT_MAX: i64 = i32::MAX as i64;

/// A `sprintf()` argument.  The conversions must behave like
/// `zval_get_long()`, `zval_get_double()` and `zval_get_string()`.
pub trait FormatArg {
    /// `zval_get_long()`.
    fn as_int(&self) -> i64;
    /// `zval_get_double()`.
    fn as_float(&self) -> f64;
    /// `zval_get_string()` (may emit warnings or throw inside the VM; the
    /// formatter carries on like PHP and the caller discards the result if
    /// an exception is pending).
    fn as_str(&self) -> Cow<'_, [u8]>;
    /// [`as_str`](Self::as_str) that may render into `scratch` instead of
    /// allocating (an integer's digits).
    fn as_str_in<'a>(&'a self, scratch: &'a mut [u8; 21]) -> Cow<'a, [u8]> {
        let _ = scratch;
        self.as_str()
    }
    /// `Some(n)` only when the value *is* an integer (`IS_LONG` after
    /// dereferencing), used for `*` width/precision arguments, which are
    /// never coerced.
    fn exact_int(&self) -> Option<i64>;
}

impl FormatArg for i64 {
    fn as_int(&self) -> i64 {
        *self
    }
    #[allow(clippy::cast_precision_loss)]
    fn as_float(&self) -> f64 {
        *self as f64
    }
    fn as_str(&self) -> Cow<'_, [u8]> {
        Cow::Owned(self.to_string().into_bytes())
    }
    fn exact_int(&self) -> Option<i64> {
        Some(*self)
    }
}

impl FormatArg for i32 {
    fn as_int(&self) -> i64 {
        i64::from(*self)
    }
    fn as_float(&self) -> f64 {
        f64::from(*self)
    }
    fn as_str(&self) -> Cow<'_, [u8]> {
        Cow::Owned(self.to_string().into_bytes())
    }
    fn exact_int(&self) -> Option<i64> {
        Some(i64::from(*self))
    }
}

/// `zend_dval_to_lval()` without the out-of-range warning: non-finite
/// values become 0, out-of-range values wrap modulo 2^64
/// (`zend_dval_to_lval_slow()`), others truncate toward zero.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
pub(crate) fn dval_to_lval(d: f64) -> i64 {
    const TWO_POW_64: f64 = 18_446_744_073_709_551_616.0;
    if !d.is_finite() {
        0
    } else if (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&d) {
        d as i64
    } else {
        let mut m = d % TWO_POW_64;
        if m < 0.0 {
            m += TWO_POW_64;
        }
        i64::from_ne_bytes((m as u64).to_ne_bytes())
    }
}

impl FormatArg for f64 {
    fn as_int(&self) -> i64 {
        dval_to_lval(*self)
    }
    fn as_float(&self) -> f64 {
        *self
    }
    fn as_str(&self) -> Cow<'_, [u8]> {
        Cow::Owned(super::format_double(*self, 14, super::DoubleMode::Plain).into_bytes())
    }
    fn exact_int(&self) -> Option<i64> {
        None
    }
}

impl FormatArg for bool {
    fn as_int(&self) -> i64 {
        i64::from(*self)
    }
    fn as_float(&self) -> f64 {
        f64::from(u8::from(*self))
    }
    fn as_str(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(if *self { b"1" } else { b"" })
    }
    fn exact_int(&self) -> Option<i64> {
        None
    }
}

fn bytes_as_int(s: &[u8]) -> i64 {
    match scan_numeric(s, true).map(|r| r.value) {
        Some(NumericValue::Long(l)) => l,
        Some(NumericValue::Double(d)) => dval_to_lval(d),
        None => 0,
    }
}

fn bytes_as_float(s: &[u8]) -> f64 {
    match scan_numeric(s, true).map(|r| r.value) {
        #[allow(clippy::cast_precision_loss)]
        Some(NumericValue::Long(l)) => l as f64,
        Some(NumericValue::Double(d)) => d,
        None => 0.0,
    }
}

impl FormatArg for [u8] {
    fn as_int(&self) -> i64 {
        bytes_as_int(self)
    }
    fn as_float(&self) -> f64 {
        bytes_as_float(self)
    }
    fn as_str(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(self)
    }
    fn exact_int(&self) -> Option<i64> {
        None
    }
}

impl FormatArg for str {
    fn as_int(&self) -> i64 {
        bytes_as_int(self.as_bytes())
    }
    fn as_float(&self) -> f64 {
        bytes_as_float(self.as_bytes())
    }
    fn as_str(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(self.as_bytes())
    }
    fn exact_int(&self) -> Option<i64> {
        None
    }
}

impl FormatArg for String {
    fn as_int(&self) -> i64 {
        self.as_str().as_int()
    }
    fn as_float(&self) -> f64 {
        self.as_str().as_float()
    }
    fn as_str(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(self.as_bytes())
    }
    fn exact_int(&self) -> Option<i64> {
        None
    }
}

/// Renders `n` in decimal into `buf` and returns the digits (with `-`).
pub fn i64_digits(buf: &mut [u8; 21], n: i64) -> &[u8] {
    let mut start = write_u64_rev(buf, n.unsigned_abs());
    if n < 0 {
        start -= 1;
        buf[start] = b'-';
    }
    &buf[start..]
}

impl<T: FormatArg + ?Sized> FormatArg for &T {
    fn as_str_in<'a>(&'a self, scratch: &'a mut [u8; 21]) -> Cow<'a, [u8]> {
        (**self).as_str_in(scratch)
    }
    fn as_int(&self) -> i64 {
        (**self).as_int()
    }
    fn as_float(&self) -> f64 {
        (**self).as_float()
    }
    fn as_str(&self) -> Cow<'_, [u8]> {
        (**self).as_str()
    }
    fn exact_int(&self) -> Option<i64> {
        (**self).exact_int()
    }
}

/// An error that aborts formatting (PHP throws and returns nothing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// A `ValueError` with this message.
    ValueError(String),
    /// An `ArgumentCountError` with this message.
    ArgumentCountError(String),
    /// A fatal `E_ERROR` ("Field width %zd is too long").
    Fatal(String),
}

impl FormatError {
    /// The exception/error message.
    pub fn message(&self) -> &str {
        match self {
            Self::ValueError(m) | Self::ArgumentCountError(m) | Self::Fatal(m) => m,
        }
    }
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self {
            Self::ValueError(_) => "ValueError",
            Self::ArgumentCountError(_) => "ArgumentCountError",
            Self::Fatal(_) => "Fatal error",
        };
        write!(f, "{kind}: {}", self.message())
    }
}

impl std::error::Error for FormatError {}

/// Where the arguments come from, which decides the error raised when
/// there are too few of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgSource {
    /// Variadic arguments following `n` fixed parameters (1 for
    /// `sprintf`/`printf`, 2 for `fprintf`): too few arguments raise
    /// `ArgumentCountError("%d arguments are required, %d given")`.
    Variadic(usize),
    /// An array (`vsprintf`, `vprintf`, `vfprintf`): too few elements raise
    /// `ValueError("The arguments array must contain %d items, %d given")`.
    Array,
}

/// Options for [`php_formatted_print`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatOptions {
    /// Argument origin (controls the missing-argument error).
    pub source: ArgSource,
    /// `localeconv()->decimal_point`, used by `%f`, `%g` and `%G`
    /// (`%F`, `%e`, `%E`, `%h` and `%H` always use `.`). Bindings pass
    /// [`super::locale::decimal_point`]; the default is `.` (C locale).
    pub decimal_point: u8,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            source: ArgSource::Variadic(1),
            decimal_point: b'.',
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Right,
}

/// Writes the decimal digits of `n` right-aligned into `buf` (at least 20
/// bytes, `u64::MAX` has 20 digits) and returns the index of the first.
fn write_u64_rev(buf: &mut [u8; 21], mut n: u64) -> usize {
    let mut i = buf.len();
    loop {
        i -= 1;
        #[allow(clippy::cast_possible_truncation)]
        let digit = (n % 10) as u8;
        buf[i] = b'0' + digit;
        n /= 10;
        if n == 0 {
            return i;
        }
    }
}

struct Out<'a, S: FormatSink + ?Sized> {
    buf: &'a mut S,
}

impl<S: FormatSink + ?Sized> Out<'_, S> {
    /// `php_sprintf_appendstring()`.
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    fn append_string(
        &mut self,
        add: &[u8],
        min_width: usize,
        max_width: usize,
        padding: u8,
        alignment: Align,
        neg: bool,
        expprec: bool,
        always_sign: bool,
    ) -> Result<(), FormatError> {
        let len = add.len();
        let mut copy_len = if expprec { max_width.min(len) } else { len };
        let npad = min_width.saturating_sub(copy_len);
        let m_width = min_width.max(copy_len);
        let limit = usize::try_from(INT_MAX).unwrap_or(usize::MAX);
        if m_width > limit.saturating_sub(self.buf.len()).saturating_sub(1) {
            return Err(FormatError::Fatal(format!(
                "Field width {m_width} is too long"
            )));
        }
        self.buf.reserve(m_width);
        let mut add = add;
        if alignment == Align::Right {
            if (neg || always_sign) && padding == b'0' {
                self.buf.push_byte(if neg { b'-' } else { b'+' });
                add = add.get(1..).unwrap_or_default();
                copy_len = copy_len.saturating_sub(1);
            }
            self.buf.push_repeated(padding, npad);
        }
        self.buf.push_bytes(&add[..copy_len.min(add.len())]);
        if alignment == Align::Left {
            self.buf.push_repeated(padding, npad);
        }
        Ok(())
    }

    /// `php_sprintf_appendint()`.
    fn append_int(
        &mut self,
        number: i64,
        width: usize,
        padding: u8,
        alignment: Align,
        always_sign: bool,
    ) -> Result<(), FormatError> {
        let padding = if alignment == Align::Left && padding == b'0' {
            b' '
        } else {
            padding
        };
        let neg = number < 0;
        let mut buf = [0u8; 21];
        let mut start = write_u64_rev(&mut buf, number.unsigned_abs());
        if neg {
            start -= 1;
            buf[start] = b'-';
        } else if always_sign {
            start -= 1;
            buf[start] = b'+';
        }
        self.append_string(
            &buf[start..],
            width,
            0,
            padding,
            alignment,
            neg,
            false,
            always_sign,
        )
    }

    /// `php_sprintf_appenduint()`.
    fn append_uint(
        &mut self,
        number: u64,
        width: usize,
        padding: u8,
        alignment: Align,
    ) -> Result<(), FormatError> {
        let padding = if alignment == Align::Left && padding == b'0' {
            b' '
        } else {
            padding
        };
        let mut buf = [0u8; 21];
        let start = write_u64_rev(&mut buf, number);
        self.append_string(
            &buf[start..],
            width,
            0,
            padding,
            alignment,
            false,
            false,
            false,
        )
    }

    /// `php_sprintf_append2n()`.
    #[allow(clippy::too_many_arguments)]
    fn append_2n(
        &mut self,
        number: i64,
        width: usize,
        padding: u8,
        alignment: Align,
        bits: u32,
        upper: bool,
        expprec: bool,
    ) -> Result<(), FormatError> {
        let table: &[u8; 16] = if upper {
            b"0123456789ABCDEF"
        } else {
            b"0123456789abcdef"
        };
        let mask = (1u64 << bits) - 1;
        #[allow(clippy::cast_sign_loss)]
        let mut num = number as u64;
        let mut s = [0u8; 64];
        let mut start = s.len();
        loop {
            start -= 1;
            #[allow(clippy::cast_possible_truncation)]
            {
                s[start] = table[(num & mask) as usize];
            }
            num >>= bits;
            if num == 0 {
                break;
            }
        }
        // NB: the precision is passed as max_width 0 with expprec — a quirk of
        // the C code, which therefore prints nothing for e.g. "%.2x".
        self.append_string(
            &s[start..],
            width,
            0,
            padding,
            alignment,
            false,
            expprec,
            false,
        )
    }

    /// `php_sprintf_appenddouble()`.
    #[allow(clippy::too_many_arguments)]
    fn append_double(
        &mut self,
        number: f64,
        width: usize,
        padding: u8,
        alignment: Align,
        precision: i32,
        fmt: u8,
        always_sign: bool,
        decimal_point: u8,
    ) -> Result<(), FormatError> {
        if number.is_nan() {
            return self.append_string(b"NaN", 3, 0, padding, alignment, false, false, always_sign);
        }
        if number.is_infinite() {
            let neg = number < 0.0;
            let s: &[u8] = if neg { b"-INF" } else { b"INF" };
            return self.append_string(s, s.len(), 0, padding, alignment, neg, false, always_sign);
        }
        if matches!(fmt, b'f' | b'F') {
            let dp = if fmt == b'f' { decimal_point } else { b'.' };
            let mut stack = [0u8; FIXED_BUF];
            if let Some((len, neg)) =
                conv_fp_fixed_stack(number, precision, dp, always_sign, &mut stack)
            {
                return self.append_string(
                    &stack[..len],
                    width,
                    0,
                    padding,
                    alignment,
                    neg,
                    false,
                    always_sign,
                );
            }
        }
        let (s, is_negative) = match fmt {
            b'e' | b'E' | b'f' | b'F' => {
                let conv = if fmt == b'f' { b'F' } else { fmt };
                let dp = if fmt == b'f' { decimal_point } else { b'.' };
                let (digits, neg) = php_conv_fp(conv, number, false, precision, dp);
                let mut s = Vec::with_capacity(digits.len() + 1);
                if neg {
                    s.push(b'-');
                } else if always_sign {
                    s.push(b'+');
                }
                s.extend_from_slice(digits.as_bytes());
                (s, neg)
            }
            _ => {
                let precision = if precision == 0 { 1 } else { precision };
                let dp = if matches!(fmt, b'g' | b'G') {
                    decimal_point
                } else {
                    b'.'
                };
                let exp_char = if matches!(fmt, b'G' | b'H') {
                    b'E'
                } else {
                    b'e'
                };
                let digits = zend_gcvt(number, precision, dp, exp_char);
                let neg = digits.starts_with('-');
                let mut s = Vec::with_capacity(digits.len() + 1);
                if !neg && always_sign {
                    s.push(b'+');
                }
                s.extend_from_slice(digits.as_bytes());
                (s, neg)
            }
        };
        self.append_string(
            &s,
            width,
            0,
            padding,
            alignment,
            is_negative,
            false,
            always_sign,
        )
    }
}

/// Result of `php_sprintf_get_argnum()`.
enum ArgNum {
    Next,
    Index(usize),
}

/// `php_sprintf_getnumber()`: parses decimal digits (as `strtol` would),
/// returning -1 when the value is `>= INT_MAX`.
fn get_number(format: &[u8], pos: &mut usize) -> i64 {
    let start = *pos;
    let mut acc: i64 = 0;
    while let Some(&c) = format.get(*pos) {
        if !c.is_ascii_digit() {
            break;
        }
        acc = acc.saturating_mul(10).saturating_add(i64::from(c - b'0'));
        *pos += 1;
    }
    if *pos == start {
        return 0;
    }
    if acc >= INT_MAX {
        -1
    } else {
        acc
    }
}

/// `php_sprintf_get_argnum()`.
fn get_argnum(format: &[u8], pos: &mut usize) -> Result<ArgNum, FormatError> {
    let at = |i: usize| format.get(i).copied().unwrap_or(0);
    let mut temp = *pos;
    while at(temp).is_ascii_digit() {
        temp += 1;
    }
    if at(temp) != b'$' {
        return Ok(ArgNum::Next);
    }
    if temp == *pos {
        return Err(FormatError::ValueError(
            "Argument number specifier must not be empty".into(),
        ));
    }
    let argnum = get_number(format, pos);
    if argnum <= 0 {
        return Err(FormatError::ValueError(format!(
            "Argument number specifier must be greater than zero and less than {INT_MAX}"
        )));
    }
    *pos += 1; // skip '$'
    Ok(ArgNum::Index(
        usize::try_from(argnum - 1).unwrap_or(usize::MAX),
    ))
}

/// Adapts `&[&dyn FormatArg]` + `&mut dyn DiagnosticSink` to [`FormatArgs`].
struct SliceArgs<'a, 'b> {
    args: &'a [&'a dyn FormatArg],
    diag: &'b mut dyn DiagnosticSink,
}

impl FormatArgs for SliceArgs<'_, '_> {
    type Error = Infallible;

    #[inline]
    fn len(&self) -> usize {
        self.args.len()
    }

    #[inline]
    fn exact_int(&mut self, index: usize) -> Result<Option<i64>, Self::Error> {
        Ok(self.args[index].exact_int())
    }

    #[inline]
    fn get_int(&mut self, index: usize) -> Result<i64, Self::Error> {
        Ok(self.args[index].as_int())
    }

    #[inline]
    fn get_float(&mut self, index: usize) -> Result<f64, Self::Error> {
        Ok(self.args[index].as_float())
    }

    #[inline]
    fn with_str<R>(&mut self, index: usize, f: impl FnOnce(&[u8]) -> R) -> Result<R, Self::Error> {
        let mut scratch = [0u8; 21];
        let s = self.args[index].as_str_in(&mut scratch);
        Ok(f(&s))
    }

    #[inline]
    fn report_diagnostic(&mut self, diag: Diagnostic) -> Result<(), Self::Error> {
        self.diag.report(diag);
        Ok(())
    }
}

/// `php_formatted_print()`: formats `format` with `args`.
///
/// Notices (precision truncation) are sent to `diag` as docref
/// diagnostics.  On error nothing is returned, as PHP throws.
pub fn php_formatted_print(
    format: &[u8],
    args: &[&dyn FormatArg],
    options: FormatOptions,
    diag: &mut dyn DiagnosticSink,
) -> Result<Vec<u8>, FormatError> {
    let mut buf = Vec::with_capacity(format.len() + 16);
    php_formatted_print_into(&mut buf, format, args, options, diag)?;
    Ok(buf)
}

/// [`php_formatted_print`] appending directly into any [`FormatSink`]
/// (`Vec<u8>`, [`ZStrBuilder`], or [`StackSink`]); `buf` holds partial output
/// after an error.
pub fn php_formatted_print_into<S: FormatSink + ?Sized>(
    buf: &mut S,
    format: &[u8],
    args: &[&dyn FormatArg],
    options: FormatOptions,
    diag: &mut dyn DiagnosticSink,
) -> Result<(), FormatError> {
    let mut provider = SliceArgs { args, diag };
    match php_formatted_print_with(buf, format, &mut provider, options) {
        Ok(()) => Ok(()),
        Err(FormatPrintError::Format(e)) => Err(e),
        Err(FormatPrintError::Arg(never)) => match never {},
    }
}

/// Core `php_formatted_print()` engine writing directly into any [`FormatSink`]
/// and evaluating arguments lazily on demand via [`FormatArgs`] in exact PHP
/// format-string order.
///
/// # Observability invariant
/// - Arguments are converted strictly when consumed by a specifier (`%s` calls
///   `with_str`, `%d`/`%u`/`%c`/`%o`/`%x`/`%X`/`%b` call `get_int`, float
///   specifiers call `get_float`, and `*` width/precision call `exact_int`).
/// - Unused arguments are never touched; repeated positional references
///   (`%1$s %1$s`) re-evaluate the argument each time, matching C PHP.
/// - For float specifiers, `get_float` runs before emitting the precision
///   truncation `E_NOTICE` (`> 53`), matching C's call-argument evaluation
///   order in `php_sprintf_appenddouble(..., zval_get_double(tmp), ...)`.
/// - Literal runs are scanned with `libc::memchr(b'%')` and appended in bulk.
#[allow(clippy::too_many_lines)]
pub fn php_formatted_print_with<S: FormatSink + ?Sized, A: FormatArgs>(
    buf: &mut S,
    format: &[u8],
    args: &mut A,
    options: FormatOptions,
) -> Result<(), FormatPrintError<A::Error>> {
    let at = |i: usize| format.get(i).copied().unwrap_or(0);
    let n_args = args.len();
    let mut out = Out { buf };
    let mut pos = 0usize;
    let mut currarg = 0usize;
    let mut max_missing: Option<usize> = None;
    let missing = |m: &mut Option<usize>, n: usize| *m = Some(m.map_or(n, |x| x.max(n)));

    while pos < format.len() {
        let Some(off) = find_byte(&format[pos..], b'%') else {
            out.buf.push_bytes(&format[pos..]);
            break;
        };
        if off > 0 {
            out.buf.push_bytes(&format[pos..pos + off]);
        }
        pos += off + 1; // skip '%'

        if at(pos) == b'%' {
            out.buf.push_byte(b'%');
            pos += 1;
            continue;
        }

        let mut alignment = Align::Right;
        let mut adjust_precision = false;
        let mut padding = b' ';
        let mut always_sign = false;
        let mut expprec = false;
        let mut width: i64 = 0;
        let mut precision: i64 = 0;
        let argnum;

        if at(pos).is_ascii_alphabetic() {
            argnum = ArgNum::Next;
        } else {
            argnum = get_argnum(format, &mut pos).map_err(FormatPrintError::Format)?;
            // Modifiers.
            loop {
                match at(pos) {
                    c @ (b' ' | b'0') => padding = c,
                    b'-' => alignment = Align::Left,
                    b'+' => always_sign = true,
                    b'\'' => {
                        if format.len() - pos > 1 {
                            pos += 1;
                            padding = at(pos);
                        } else {
                            return Err(FormatPrintError::Format(FormatError::ValueError(
                                "Missing padding character".into(),
                            )));
                        }
                    }
                    _ => break,
                }
                pos += 1;
            }
            // Width.
            if at(pos) == b'*' {
                pos += 1;
                let width_argnum =
                    match get_argnum(format, &mut pos).map_err(FormatPrintError::Format)? {
                        ArgNum::Next => {
                            currarg += 1;
                            currarg - 1
                        }
                        ArgNum::Index(i) => i,
                    };
                if width_argnum >= n_args {
                    missing(&mut max_missing, width_argnum);
                    continue;
                }
                let Some(w) = args
                    .exact_int(width_argnum)
                    .map_err(FormatPrintError::Arg)?
                else {
                    return Err(FormatPrintError::Format(FormatError::ValueError(
                        "Width must be an integer".into(),
                    )));
                };
                if !(0..=INT_MAX).contains(&w) {
                    return Err(FormatPrintError::Format(FormatError::ValueError(format!(
                        "Width must be between 0 and {INT_MAX}"
                    ))));
                }
                width = w;
            } else if at(pos).is_ascii_digit() {
                width = get_number(format, &mut pos);
                if width < 0 {
                    return Err(FormatPrintError::Format(FormatError::ValueError(format!(
                        "Width must be between 0 and {INT_MAX}"
                    ))));
                }
            }
            // Precision.
            if at(pos) == b'.' {
                pos += 1;
                adjust_precision = true;
                if at(pos) == b'*' {
                    pos += 1;
                    let prec_argnum =
                        match get_argnum(format, &mut pos).map_err(FormatPrintError::Format)? {
                            ArgNum::Next => {
                                currarg += 1;
                                currarg - 1
                            }
                            ArgNum::Index(i) => i,
                        };
                    if prec_argnum >= n_args {
                        missing(&mut max_missing, prec_argnum);
                        continue;
                    }
                    let Some(p) = args.exact_int(prec_argnum).map_err(FormatPrintError::Arg)?
                    else {
                        return Err(FormatPrintError::Format(FormatError::ValueError(
                            "Precision must be an integer".into(),
                        )));
                    };
                    if !(-1..=INT_MAX).contains(&p) {
                        return Err(FormatPrintError::Format(FormatError::ValueError(format!(
                            "Precision must be between -1 and {INT_MAX}"
                        ))));
                    }
                    precision = p;
                    expprec = true;
                } else if at(pos).is_ascii_digit() {
                    precision = get_number(format, &mut pos);
                    if precision < 0 {
                        return Err(FormatPrintError::Format(FormatError::ValueError(format!(
                            "Precision must be between 0 and {INT_MAX}"
                        ))));
                    }
                    expprec = true;
                }
            }
        }

        if at(pos) == b'l' {
            pos += 1;
        }

        let argnum = match argnum {
            ArgNum::Next => {
                currarg += 1;
                currarg - 1
            }
            ArgNum::Index(i) => i,
        };
        if argnum >= n_args {
            missing(&mut max_missing, argnum);
            continue;
        }

        let spec = at(pos);
        if expprec && precision == -1 && !matches!(spec, b'g' | b'G' | b'h' | b'H') {
            return Err(FormatPrintError::Format(FormatError::ValueError(
                "Precision -1 is only supported for %g, %G, %h and %H".into(),
            )));
        }

        let width_u = usize::try_from(width).unwrap_or(0);
        let prec_u = usize::try_from(precision).unwrap_or(0);
        match spec {
            b's' => {
                args.with_str(argnum, |s| {
                    out.append_string(
                        s, width_u, prec_u, padding, alignment, false, expprec, false,
                    )
                })
                .map_err(FormatPrintError::Arg)?
                .map_err(FormatPrintError::Format)?;
            }
            b'd' => {
                let n = args.get_int(argnum).map_err(FormatPrintError::Arg)?;
                out.append_int(n, width_u, padding, alignment, always_sign)
                    .map_err(FormatPrintError::Format)?;
            }
            b'u' => {
                let n = args.get_int(argnum).map_err(FormatPrintError::Arg)?;
                #[allow(clippy::cast_sign_loss)]
                let u = n as u64;
                out.append_uint(u, width_u, padding, alignment)
                    .map_err(FormatPrintError::Format)?;
            }
            b'e' | b'E' | b'f' | b'F' | b'g' | b'G' | b'h' | b'H' => {
                let number = args.get_float(argnum).map_err(FormatPrintError::Arg)?;
                #[allow(clippy::cast_possible_truncation)]
                let mut p = precision as i32;
                if !adjust_precision {
                    p = FLOAT_PRECISION;
                } else if p > MAX_FLOAT_PRECISION {
                    args.report_diagnostic(Diagnostic::docref(
                        ErrorLevel::NOTICE,
                        format!(
                            "Requested precision of {p} digits was truncated to PHP maximum of {MAX_FLOAT_PRECISION} digits"
                        ),
                    ))
                    .map_err(FormatPrintError::Arg)?;
                    p = MAX_FLOAT_PRECISION;
                }
                out.append_double(
                    number,
                    width_u,
                    padding,
                    alignment,
                    p,
                    spec,
                    always_sign,
                    options.decimal_point,
                )
                .map_err(FormatPrintError::Format)?;
            }
            b'c' => {
                let n = args.get_int(argnum).map_err(FormatPrintError::Arg)?;
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                out.buf.push_byte(n as u8);
            }
            b'o' => {
                let n = args.get_int(argnum).map_err(FormatPrintError::Arg)?;
                out.append_2n(n, width_u, padding, alignment, 3, false, expprec)
                    .map_err(FormatPrintError::Format)?;
            }
            b'x' => {
                let n = args.get_int(argnum).map_err(FormatPrintError::Arg)?;
                out.append_2n(n, width_u, padding, alignment, 4, false, expprec)
                    .map_err(FormatPrintError::Format)?;
            }
            b'X' => {
                let n = args.get_int(argnum).map_err(FormatPrintError::Arg)?;
                out.append_2n(n, width_u, padding, alignment, 4, true, expprec)
                    .map_err(FormatPrintError::Format)?;
            }
            b'b' => {
                let n = args.get_int(argnum).map_err(FormatPrintError::Arg)?;
                out.append_2n(n, width_u, padding, alignment, 1, false, expprec)
                    .map_err(FormatPrintError::Format)?;
            }
            b'%' => out.buf.push_byte(b'%'),
            0 if pos >= format.len() => {
                return Err(FormatPrintError::Format(FormatError::ValueError(
                    "Missing format specifier at end of string".into(),
                )));
            }
            c => {
                return Err(FormatPrintError::Format(FormatError::ValueError(format!(
                    "Unknown format specifier \"{}\"",
                    php_runtime::message::text(&[c])
                ))));
            }
        }
        pos += 1;
    }

    if let Some(m) = max_missing {
        return Err(FormatPrintError::Format(match options.source {
            ArgSource::Array => FormatError::ValueError(format!(
                "The arguments array must contain {} items, {n_args} given",
                m + 1
            )),
            ArgSource::Variadic(extra) => FormatError::ArgumentCountError(format!(
                "{} arguments are required, {} given",
                m + extra + 1,
                n_args + extra
            )),
        }));
    }
    Ok(())
}

/// `sprintf($format, ...$args)`.
pub fn sprintf(
    format: &[u8],
    args: &[&dyn FormatArg],
    diag: &mut dyn DiagnosticSink,
) -> Result<Vec<u8>, FormatError> {
    php_formatted_print(format, args, FormatOptions::default(), diag)
}

/// `vsprintf($format, $array)` (also `vprintf`, `vfprintf`).
pub fn vsprintf(
    format: &[u8],
    args: &[&dyn FormatArg],
    diag: &mut dyn DiagnosticSink,
) -> Result<Vec<u8>, FormatError> {
    php_formatted_print(
        format,
        args,
        FormatOptions {
            source: ArgSource::Array,
            ..FormatOptions::default()
        },
        diag,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp(format: &str, args: &[&dyn FormatArg]) -> String {
        let mut d: Vec<Diagnostic> = Vec::new();
        let r = sprintf(format.as_bytes(), args, &mut d).unwrap();
        assert!(d.is_empty(), "unexpected diagnostics {d:?}");
        String::from_utf8_lossy(&r).into_owned()
    }

    fn err(format: &str, args: &[&dyn FormatArg]) -> FormatError {
        let mut d: Vec<Diagnostic> = Vec::new();
        sprintf(format.as_bytes(), args, &mut d).unwrap_err()
    }

    // All expectations below were produced by /usr/bin/php (8.3) unless
    // noted as a master-branch behaviour change.

    #[test]
    fn literal_and_percent() {
        assert_eq!(sp("hello", &[]), "hello");
        assert_eq!(sp("100%%", &[]), "100%");
        assert_eq!(sp("%5%|", &[&1]), "%|");
        assert_eq!(sp("", &[]), "");
    }

    #[test]
    fn integers() {
        assert_eq!(sp("%d", &[&42]), "42");
        assert_eq!(sp("%d", &[&-42]), "-42");
        assert_eq!(sp("%+d|%+d", &[&5, &-5]), "+5|-5");
        assert_eq!(sp("%5d|%-5d|%05d", &[&42, &42, &42]), "   42|42   |00042");
        assert_eq!(sp("%05d|%-05d", &[&-3, &-3]), "-0003|-3   ");
        assert_eq!(sp("%+05d", &[&3]), "+0003");
        assert_eq!(sp("%+05d", &[&0]), "+0000");
        assert_eq!(sp("%'*8d", &[&42]), "******42");
        assert_eq!(sp("%-'x8d", &[&42]), "42xxxxxx");
        assert_eq!(sp("%d", &[&i64::MIN]), "-9223372036854775808");
        assert_eq!(sp("%u", &[&-1]), "18446744073709551615");
        assert_eq!(sp("%5u", &[&3]), "    3");
        assert_eq!(sp("%ld", &[&7]), "7");
        assert_eq!(sp("%d", &[&"12abc"]), "12");
        assert_eq!(sp("%d", &[&"abc"]), "0");
        assert_eq!(sp("%d", &[&3.99]), "3");
        assert_eq!(sp("%d", &[&true]), "1");
        assert_eq!(sp("%d", &[&1e25]), "1590897979265384448");
        assert_eq!(sp("%d", &[&-1e19]), "8446744073709551616");
        assert_eq!(sp("%d", &[&f64::NAN]), "0");
        assert_eq!(sp("%.2d", &[&5]), "5");
    }

    #[test]
    fn bases_and_chars() {
        assert_eq!(sp("%b", &[&5]), "101");
        assert_eq!(sp("%o", &[&8]), "10");
        assert_eq!(sp("%x|%X", &[&255, &255]), "ff|FF");
        assert_eq!(sp("%x", &[&-1]), "ffffffffffffffff");
        assert_eq!(sp("%08b", &[&5]), "00000101");
        assert_eq!(sp("%-8x|", &[&255]), "ff      |");
        assert_eq!(sp("%c%c", &[&65, &322]), "AB");
        assert_eq!(sp("%5c", &[&65]), "A");
        // Quirk: a precision on %x/%o/%b truncates to zero characters.
        assert_eq!(sp("[%.2x]", &[&255]), "[]");
        assert_eq!(sp("[%5.1x]", &[&255]), "[     ]");
    }

    #[test]
    fn strings() {
        assert_eq!(sp("%s", &[&"abc"]), "abc");
        assert_eq!(sp("[%10s]", &[&"abc"]), "[       abc]");
        assert_eq!(sp("[%-10s]", &[&"abc"]), "[abc       ]");
        assert_eq!(sp("[%010s]", &[&"abc"]), "[0000000abc]");
        assert_eq!(sp("[%'#10s]", &[&"abc"]), "[#######abc]");
        assert_eq!(sp("[%.2s]", &[&"abcdef"]), "[ab]");
        assert_eq!(sp("[%5.2s]", &[&"abcdef"]), "[   ab]");
        assert_eq!(sp("[%-5.2s]", &[&"abcdef"]), "[ab   ]");
        assert_eq!(sp("[%.0s]", &[&"abc"]), "[]");
        assert_eq!(sp("[%.s]", &[&"abc"]), "[abc]");
        assert_eq!(sp("[%2s]", &[&"abcdef"]), "[abcdef]");
        assert_eq!(sp("[%s]", &[&1.5]), "[1.5]");
        assert_eq!(sp("[%s]", &[&false]), "[]");
        assert_eq!(sp("[%05s]", &[&"-3"]), "[000-3]");
        assert_eq!(sp("%s", &[&String::from("x")]), "x");
    }

    #[test]
    fn argnum() {
        assert_eq!(sp("%2$s %1$s", &[&"a", &"b"]), "b a");
        assert_eq!(sp("%1$s %1$'x5s", &[&"a"]), "a xxxxa");
        assert_eq!(sp("%1$s %s", &[&"a", &"b"]), "a a");
        assert_eq!(sp("%1$05d", &[&7]), "00007");
    }

    #[test]
    fn floats() {
        assert_eq!(sp("%f", &[&1.5]), "1.500000");
        assert_eq!(sp("%F", &[&1.5]), "1.500000");
        assert_eq!(sp("%.2f", &[&1.005]), "1.00");
        assert_eq!(sp("%.2f", &[&0.125]), "0.12");
        assert_eq!(sp("%.0f", &[&0.5]), "0");
        assert_eq!(sp("%.0f", &[&1.5]), "2");
        assert_eq!(sp("%.0f", &[&2.5]), "2");
        assert_eq!(sp("%.2f", &[&-0.001]), "-0.00");
        assert_eq!(sp("%.2f", &[&-0.0]), "0.00");
        assert_eq!(sp("%10.3f|", &[&3.14158]), "     3.142|");
        assert_eq!(sp("%-10.3f|", &[&3.14158]), "3.142     |");
        assert_eq!(sp("%010.3f", &[&-3.14158]), "-00003.142");
        assert_eq!(sp("%+.1f|%+.1f", &[&2.0, &-2.0]), "+2.0|-2.0");
        assert_eq!(sp("%+010.2f", &[&2.5]), "+000002.50");
        assert_eq!(sp("%.1e", &[&10]), "1.0e+1");
        assert_eq!(sp("%e", &[&10]), "1.000000e+1");
        assert_eq!(sp("%.0e", &[&10]), "1e+1");
        assert_eq!(sp("%E", &[&0.000_123]), "1.230000E-4");
        assert_eq!(sp("%.2e", &[&0]), "0.00e+0");
        assert_eq!(sp("%.3e", &[&-1234.5678]), "-1.235e+3");
        assert_eq!(sp("%g", &[&0.000_012_3]), "1.23e-5");
        assert_eq!(sp("%g", &[&123_456_789.0]), "1.23457e+8");
        assert_eq!(sp("%G", &[&123_456_789.0]), "1.23457E+8");
        assert_eq!(sp("%g", &[&100_000.0]), "100000");
        assert_eq!(sp("%g", &[&1_000_000.0]), "1.0e+6");
        assert_eq!(sp("%.3g", &[&3.14158]), "3.14");
        assert_eq!(sp("%.0g", &[&3.14158]), "3");
        assert_eq!(sp("%g", &[&-0.0]), "-0");
        assert_eq!(sp("%010g", &[&-1.5]), "-0000001.5");
        assert_eq!(sp("%+g", &[&1.5]), "+1.5");
        assert_eq!(sp("%h|%H", &[&1e20, &1e20]), "1.0e+20|1.0E+20");
        assert_eq!(sp("%.*H", &[&-1, &0.1]), "0.1");
        assert_eq!(sp("%.*g", &[&-1, &(0.1 + 0.2)]), "0.30000000000000004");
        assert_eq!(sp("%f", &[&"1.5abc"]), "1.500000");
        assert_eq!(sp("%.15f", &[&0.1]), "0.100000000000000");
        assert_eq!(sp("%.20f", &[&0.1]), "0.10000000000000000555");
        assert_eq!(sp("%f", &[&1e15]), "1000000000000000.000000");
    }

    #[test]
    fn non_finite() {
        assert_eq!(sp("[%10f]", &[&f64::INFINITY]), "[INF]");
        // php-src master prints "-INF" (8.3 printed "INF").
        assert_eq!(sp("[%-10F]", &[&f64::NEG_INFINITY]), "[-INF]");
        assert_eq!(sp("[%010.2e]", &[&f64::NAN]), "[NaN]");
        assert_eq!(sp("[%+f]", &[&f64::INFINITY]), "[INF]");
        assert_eq!(sp("[%5.1g]", &[&f64::NAN]), "[NaN]");
        // The '0' padding sign quirk eats the first character.
        assert_eq!(sp("[%+05f]", &[&f64::INFINITY]), "[+NF]");
        assert_eq!(sp("[%05f]", &[&f64::NEG_INFINITY]), "[-INF]");
    }

    #[test]
    fn star_width_precision() {
        assert_eq!(sp("[%*d]", &[&5, &42]), "[   42]");
        assert_eq!(sp("[%-*d]", &[&5, &42]), "[42   ]");
        assert_eq!(sp("[%.*f]", &[&2, &3.14158]), "[3.14]");
        assert_eq!(sp("[%*.*f]", &[&8, &2, &3.14158]), "[    3.14]");
        assert_eq!(sp("[%3$*1$.*2$f]", &[&8, &2, &3.14158]), "[    3.14]");
        assert_eq!(
            err("%*d", &[&"5", &1]),
            FormatError::ValueError("Width must be an integer".into())
        );
        assert_eq!(
            err("%.*f", &[&1.5, &1]),
            FormatError::ValueError("Precision must be an integer".into())
        );
        assert_eq!(
            err("%*d", &[&-1, &1]),
            FormatError::ValueError("Width must be between 0 and 2147483647".into())
        );
        assert_eq!(
            err("%.*f", &[&-2, &1.0]),
            FormatError::ValueError("Precision must be between -1 and 2147483647".into())
        );
        assert_eq!(
            err("%.*f", &[&-1, &1.0]),
            FormatError::ValueError("Precision -1 is only supported for %g, %G, %h and %H".into())
        );
        assert_eq!(
            err("%*d", &[&5]),
            FormatError::ArgumentCountError("3 arguments are required, 2 given".into())
        );
    }

    #[test]
    fn errors() {
        assert_eq!(
            err("%y", &[&1]),
            FormatError::ValueError("Unknown format specifier \"y\"".into())
        );
        assert_eq!(
            err("%", &[&1]),
            FormatError::ValueError("Missing format specifier at end of string".into())
        );
        assert_eq!(
            err("%5", &[&1]),
            FormatError::ValueError("Missing format specifier at end of string".into())
        );
        assert_eq!(
            err("%", &[]),
            FormatError::ArgumentCountError("2 arguments are required, 1 given".into())
        );
        assert_eq!(
            err("%d", &[]),
            FormatError::ArgumentCountError("2 arguments are required, 1 given".into())
        );
        assert_eq!(
            err("%d %d %d", &[&1]),
            FormatError::ArgumentCountError("4 arguments are required, 2 given".into())
        );
        assert_eq!(
            err("%3$d", &[&1]),
            FormatError::ArgumentCountError("4 arguments are required, 2 given".into())
        );
        assert_eq!(
            err("%0$d", &[&1]),
            FormatError::ValueError(
                "Argument number specifier must be greater than zero and less than 2147483647"
                    .into()
            )
        );
        assert_eq!(
            err("%$d", &[&1]),
            FormatError::ValueError("Argument number specifier must not be empty".into())
        );
        assert_eq!(
            err("%'", &[&1]),
            FormatError::ValueError("Missing padding character".into())
        );
        assert_eq!(
            err("%9999999999d", &[&1]),
            FormatError::ValueError("Width must be between 0 and 2147483647".into())
        );
        assert_eq!(
            err("%.9999999999f", &[&1]),
            FormatError::ValueError("Precision must be between 0 and 2147483647".into())
        );
        assert_eq!(
            err("a\0b%\0", &[&1]),
            FormatError::ValueError("Unknown format specifier \"\0\"".into())
        );
        let mut d: Vec<Diagnostic> = Vec::new();
        assert_eq!(
            vsprintf(b"%d %d", &[&1], &mut d),
            Err(FormatError::ValueError(
                "The arguments array must contain 2 items, 1 given".into()
            ))
        );
        assert_eq!(
            php_formatted_print(
                b"%d",
                &[],
                FormatOptions {
                    source: ArgSource::Variadic(2),
                    decimal_point: b'.'
                },
                &mut d
            ),
            Err(FormatError::ArgumentCountError(
                "3 arguments are required, 2 given".into()
            ))
        );
        assert_eq!(
            err("%y", &[&1]).to_string(),
            "ValueError: Unknown format specifier \"y\""
        );
    }

    #[test]
    fn precision_notice() {
        let mut d: Vec<Diagnostic> = Vec::new();
        let r = sprintf(b"%.60f", &[&1.0], &mut d).unwrap();
        assert_eq!(r.len(), 2 + 53);
        assert_eq!(d.len(), 1);
        assert_eq!(
            d[0].render(Some("sprintf")),
            "sprintf(): Requested precision of 60 digits was truncated to PHP maximum of 53 digits"
        );
        assert_eq!(d[0].level, ErrorLevel::NOTICE);
    }

    #[test]
    fn locale_decimal_point() {
        let mut d: Vec<Diagnostic> = Vec::new();
        let opts = FormatOptions {
            decimal_point: b',',
            ..FormatOptions::default()
        };
        let r = php_formatted_print(
            b"%.2f %.2F %g %e %H",
            &[&1.5, &1.5, &1.5, &1.5, &1.5],
            opts,
            &mut d,
        )
        .unwrap();
        assert_eq!(r, b"1,50 1.50 1,5 1.500000e+0 1.5");
    }

    #[test]
    fn zstr_builder_format_sink() {
        let checked: &[(&[u8], &[&dyn FormatArg], &[u8])] = &[
            (b"", &[], b""),
            (b"%d", &[&42], b"42"),
            (b"hello", &[], b"hello"),
            (b"100%% ok", &[], b"100% ok"),
            (
                b"%2$s: %1$+08d | %-6.3s | %3$10.2f | %3$10.2F",
                &[&42, &"label", &3.14158],
                b"label: +0000042 | 42     |       3.14 |       3.14",
            ),
            (
                b"%2$s: %-6.3s | %2$.3s",
                &[&"abcdef", &"world"],
                b"world: abc    | wor",
            ),
            (
                b"[%'#12s][%-8s][%06d]",
                &[&"abc", &"xy", &-7],
                b"[#########abc][xy      ][-00007]",
            ),
        ];
        for &(fmt, args, expected) in checked {
            let mut d = Vec::new();
            let mut zb = ZStrBuilder::new();
            php_formatted_print_into(&mut zb, fmt, args, FormatOptions::default(), &mut d).unwrap();
            assert!(d.is_empty());
            let z = zb.finish();
            assert_eq!(z.as_bytes(), expected);

            let mut v = Vec::new();
            php_formatted_print_into(&mut v, fmt, args, FormatOptions::default(), &mut d).unwrap();
            assert_eq!(z.as_bytes(), v.as_slice());
        }

        // >512B literal + repeated specifiers via ZStrBuilder and memchr.
        let prefix = "A".repeat(600);
        let suffix = "Z".repeat(700);
        let fmt = format!("{prefix}%1$s-%2$05d-%.4s{suffix}");
        let mut d = Vec::new();
        let mut zb = ZStrBuilder::with_capacity(fmt.len());
        php_formatted_print_into(
            &mut zb,
            fmt.as_bytes(),
            &[&"hello", &7],
            FormatOptions::default(),
            &mut d,
        )
        .unwrap();
        let z = zb.finish();
        assert_eq!(
            z.as_bytes(),
            format!("{prefix}hello-00007-hell{suffix}").as_bytes()
        );
    }

    #[test]
    fn stack_sink_inline_and_spill() {
        // Exactly N bytes stays on stack.
        let mut s = StackSink::<16>::new();
        assert!(s.is_empty());
        s.push_bytes(b"0123456789");
        s.push_repeated(b'x', 5);
        s.push_byte(b'!');
        assert_eq!(s.len(), 16);
        assert!(s.heap.is_none());
        assert_eq!(s.as_bytes(), b"0123456789xxxxx!");

        // One more byte spills seamlessly preserving content.
        s.push_byte(b'?');
        assert_eq!(s.len(), 17);
        assert!(s.heap.is_some());
        assert_eq!(s.as_bytes(), b"0123456789xxxxx!?");

        // Spill via push_repeated and via reserve.
        let mut s2 = StackSink::<8>::new();
        s2.push_bytes(b"ab");
        s2.push_repeated(b'0', 10);
        assert!(s2.heap.is_some());
        assert_eq!(s2.as_bytes(), b"ab0000000000");

        let mut s3 = StackSink::<8>::new();
        s3.push_bytes(b"hi");
        s3.reserve(32);
        assert!(s3.heap.is_some());
        s3.push_bytes(b" there");
        assert_eq!(s3.as_bytes(), b"hi there");

        // Formatting >512B through StackSink<512>.
        let big = "x".repeat(600);
        let mut out = StackSink::<512>::new();
        let mut d = Vec::new();
        php_formatted_print_into(
            &mut out,
            b"[%s|%010d]",
            &[&big, &42],
            FormatOptions::default(),
            &mut d,
        )
        .unwrap();
        assert!(out.heap.is_some());
        assert_eq!(out.as_bytes(), format!("[{big}|0000000042]").as_bytes());
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn lazy_format_args_order_and_precedence() {
        #[derive(Debug, Clone, PartialEq, Eq)]
        enum Ev {
            Int(usize),
            Float(usize),
            Str(usize),
            Exact(usize),
            Diag(String),
        }

        struct SpyArgs {
            len: usize,
            calls: Vec<Ev>,
            str_counter: usize,
            fail_on: Option<usize>,
        }

        impl FormatArgs for SpyArgs {
            type Error = &'static str;

            fn len(&self) -> usize {
                self.len
            }

            fn exact_int(&mut self, index: usize) -> Result<Option<i64>, Self::Error> {
                self.calls.push(Ev::Exact(index));
                Ok(Some(5))
            }

            fn get_int(&mut self, index: usize) -> Result<i64, Self::Error> {
                self.calls.push(Ev::Int(index));
                if self.fail_on == Some(index) {
                    return Err("int_fail");
                }
                Ok(i64::try_from(index + 10).unwrap())
            }

            fn get_float(&mut self, index: usize) -> Result<f64, Self::Error> {
                self.calls.push(Ev::Float(index));
                if self.fail_on == Some(index) {
                    return Err("float_fail");
                }
                Ok(1.5)
            }

            fn with_str<R>(
                &mut self,
                index: usize,
                f: impl FnOnce(&[u8]) -> R,
            ) -> Result<R, Self::Error> {
                self.calls.push(Ev::Str(index));
                if self.fail_on == Some(index) {
                    return Err("str_fail");
                }
                self.str_counter += 1;
                let s = format!("v{index}_{}", self.str_counter);
                Ok(f(s.as_bytes()))
            }

            fn report_diagnostic(&mut self, diag: Diagnostic) -> Result<(), Self::Error> {
                self.calls.push(Ev::Diag(diag.message));
                Ok(())
            }
        }

        // 1. Unused arg 2 is never touched; %2$s %1$d %1$s evaluates strictly in format order;
        //    repeated %2$s re-evaluates!
        let mut spy = SpyArgs {
            len: 3,
            calls: Vec::new(),
            str_counter: 0,
            fail_on: None,
        };
        let mut zb = ZStrBuilder::new();
        php_formatted_print_with(
            &mut zb,
            b"%2$s %1$d %2$s",
            &mut spy,
            FormatOptions::default(),
        )
        .unwrap();
        assert_eq!(zb.finish().as_bytes(), b"v1_1 10 v1_2");
        assert_eq!(spy.calls, vec![Ev::Str(1), Ev::Int(0), Ev::Str(1)]);

        // 2. Float conversion runs BEFORE precision > 53 notice (matching C PHP).
        let mut spy2 = SpyArgs {
            len: 2,
            calls: Vec::new(),
            str_counter: 0,
            fail_on: None,
        };
        let mut out2 = Vec::new();
        php_formatted_print_with(&mut out2, b"%.60f %s", &mut spy2, FormatOptions::default())
            .unwrap();
        assert_eq!(spy2.calls.len(), 3);
        assert_eq!(spy2.calls[0], Ev::Float(0));
        assert!(matches!(spy2.calls[1], Ev::Diag(_)));
        assert_eq!(spy2.calls[2], Ev::Str(1));

        // 3. Conversion error aborts immediately and does NOT touch later args.
        let mut spy3 = SpyArgs {
            len: 2,
            calls: Vec::new(),
            str_counter: 0,
            fail_on: Some(0),
        };
        let mut out3 = Vec::new();
        let err3 =
            php_formatted_print_with(&mut out3, b"%s %s", &mut spy3, FormatOptions::default())
                .unwrap_err();
        assert_eq!(err3, FormatPrintError::Arg("str_fail"));
        assert_eq!(spy3.calls, vec![Ev::Str(0)]);

        // 4. First specifier converts before later missing arg raises ArgumentCountError.
        let mut spy4 = SpyArgs {
            len: 1,
            calls: Vec::new(),
            str_counter: 0,
            fail_on: None,
        };
        let mut out4 = Vec::new();
        let err4 =
            php_formatted_print_with(&mut out4, b"%s %99$d", &mut spy4, FormatOptions::default())
                .unwrap_err();
        assert_eq!(spy4.calls, vec![Ev::Str(0)]);
        assert_eq!(
            err4,
            FormatPrintError::Format(FormatError::ArgumentCountError(
                "100 arguments are required, 2 given".into()
            ))
        );

        // 5. Invalid %0$d fails before touching any arg.
        let mut spy5 = SpyArgs {
            len: 1,
            calls: Vec::new(),
            str_counter: 0,
            fail_on: Some(0),
        };
        let mut out5 = Vec::new();
        let err5 =
            php_formatted_print_with(&mut out5, b"%0$d", &mut spy5, FormatOptions::default())
                .unwrap_err();
        assert!(spy5.calls.is_empty());
        assert!(matches!(
            err5,
            FormatPrintError::Format(FormatError::ValueError(_))
        ));

        // 6. Star width evaluates exact_int before formatting the value.
        let mut spy6 = SpyArgs {
            len: 2,
            calls: Vec::new(),
            str_counter: 0,
            fail_on: None,
        };
        let mut out6 = Vec::new();
        php_formatted_print_with(&mut out6, b"%*d", &mut spy6, FormatOptions::default()).unwrap();
        assert_eq!(out6, b"   11");
        assert_eq!(spy6.calls, vec![Ev::Exact(0), Ev::Int(1)]);
    }

    #[test]
    fn format_fixed_float_stack_cases() {
        let mut buf = [0u8; FIXED_FLOAT_BUF];
        let (n, neg) = format_fixed_float_stack(3.14158, 2, false, &mut buf).unwrap();
        assert_eq!((&buf[..n], neg), (&b"3.14"[..], false));

        let (n, neg) = format_fixed_float_stack(-0.0, 2, false, &mut buf).unwrap();
        assert_eq!((&buf[..n], neg), (&b"0.00"[..], false));

        let (n, neg) = format_fixed_float_stack(-0.0, 2, true, &mut buf).unwrap();
        assert_eq!((&buf[..n], neg), (&b"+0.00"[..], false));

        let (n, neg) = format_fixed_float_stack(-0.001, 2, false, &mut buf).unwrap();
        assert_eq!((&buf[..n], neg), (&b"-0.00"[..], true));

        assert!(format_fixed_float_stack(f64::NAN, 2, false, &mut buf).is_none());
        assert!(format_fixed_float_stack(f64::INFINITY, 2, false, &mut buf).is_none());
        assert!(format_fixed_float_stack(1.5, 20, false, &mut buf).is_none());
        assert!(format_fixed_float_stack(1e25, 2, false, &mut buf).is_none());
    }
}
