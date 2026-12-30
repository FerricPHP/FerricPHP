// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `json_encode()`: a port of `ext/json/json_encoder.c`.

use crate::error::{EncodeError, ErrorCode, JsonError};
use crate::flags::{
    FORCE_OBJECT, HEX_AMP, HEX_APOS, HEX_QUOT, HEX_TAG, INVALID_UTF8_IGNORE,
    INVALID_UTF8_SUBSTITUTE, NUMERIC_CHECK, PARTIAL_OUTPUT_ON_ERROR, PRESERVE_ZERO_FRACTION,
    PRETTY_PRINT, UNESCAPED_LINE_TERMINATORS, UNESCAPED_SLASHES, UNESCAPED_UNICODE,
};
use crate::host::{GuardKey, JsonHost};
use php_runtime::float::zend_gcvt;
use php_runtime::numeric::{is_numeric_string, Number};
use php_runtime::string::ZStrBuilder;
use php_runtime::{KeyRef, Kind, Lent};
use php_runtime::{Obj, RtResult, Value, ZArray, ZStr};

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// The bitmap of bytes `php_json_escape_string` must look at: control
/// characters, `"`, `&`, `'`, `/`, `<`, `>`, `\` and all bytes `>= 0x80`.
const CHARMAP: [u32; 8] = [
    0xffff_ffff,
    0x5000_80c4,
    0x1000_0000,
    0x0000_0000,
    0xffff_ffff,
    0xffff_ffff,
    0xffff_ffff,
    0xffff_ffff,
];

/// [`CHARMAP`] expanded to one entry per byte (all special chars including
/// `<`, `>`, `&`, `'`, `/`, controls, `"`, `\`, and `>= 0x80`).
static NEEDS_ESCAPE: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = CHARMAP[i >> 5] & (1 << (i & 31)) != 0;
        i += 1;
    }
    t
};

/// Escape-scan mode selected from `(options, valid_utf8)`.
///
/// `JSON_HEX_QUOT` needs no dedicated scan mode because `"` (`0x22`) is
/// already trapped by every mode; only `JSON_HEX_TAG | JSON_HEX_AMP |
/// JSON_HEX_APOS` require [`ScanMode::HexFallback`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScanMode {
    /// Default ASCII: trap `< 0x20`, `"`, `\`, `/`, and `>= 0x80`.
    AsciiSlash,
    /// `JSON_UNESCAPED_SLASHES` ASCII: trap `< 0x20`, `"`, `\`, and `>= 0x80`.
    AsciiNoSlash,
    /// Already-validated UTF-8 with `JSON_UNESCAPED_UNICODE` (escaping `/`):
    /// trap `< 0x20`, `"`, `\`, `/`, and `0xE2` (which can start U+2028
    /// `\xe2\x80\xa8` or U+2029 `\xe2\x80\xa9`).
    Utf8Slash,
    /// Already-validated UTF-8 with `JSON_UNESCAPED_UNICODE |
    /// JSON_UNESCAPED_SLASHES`: trap `< 0x20`, `"`, `\`, and `0xE2`.
    Utf8NoSlash,
    /// Fallback when any of `JSON_HEX_TAG | JSON_HEX_AMP | JSON_HEX_APOS` is
    /// set: traps every byte in [`NEEDS_ESCAPE`].
    HexFallback,
}

#[inline(always)]
#[allow(clippy::inline_always)]
pub(crate) fn select_scan_mode(options: i64, valid_utf8: bool) -> ScanMode {
    if options & (HEX_TAG | HEX_AMP | HEX_APOS) != 0 {
        ScanMode::HexFallback
    } else if options & UNESCAPED_SLASHES != 0 {
        if valid_utf8 && options & UNESCAPED_UNICODE != 0 {
            ScanMode::Utf8NoSlash
        } else {
            ScanMode::AsciiNoSlash
        }
    } else if valid_utf8 && options & UNESCAPED_UNICODE != 0 {
        ScanMode::Utf8Slash
    } else {
        ScanMode::AsciiSlash
    }
}

/// Advances `pos` past contiguous ASCII bytes that need no JSON escaping when
/// `/` is escaped (`0x20..=0x7F`, excluding `"`, `\`, and `/`).
#[inline]
fn scan_ascii_slash(input: &[u8], mut pos: usize) -> usize {
    let len = input.len();
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{
            __m128i, _mm_cmpeq_epi8, _mm_cmpgt_epi8, _mm_loadu_si128, _mm_movemask_epi8,
            _mm_or_si128, _mm_set1_epi8,
        };
        // SAFETY: SSE2 is part of the baseline x86_64 ABI; every
        // `_mm_loadu_si128` is guarded by `pos + 16 <= len`.
        unsafe {
            let v_20 = _mm_set1_epi8(0x20);
            let v_quote = _mm_set1_epi8(0x22);
            let v_bs = _mm_set1_epi8(0x5C);
            let v_sl = _mm_set1_epi8(0x2F);
            while pos + 16 <= len {
                #[allow(clippy::cast_ptr_alignment)] // `_mm_loadu_si128` is explicitly unaligned
                let chunk = _mm_loadu_si128(input.as_ptr().add(pos).cast::<__m128i>());
                // Signed `0x20 > chunk` matches both `< 0x20` (`0..31`) and
                // `>= 0x80` (`-128..-1`).
                let ctrl_or_hi = _mm_cmpgt_epi8(v_20, chunk);
                let eq_q = _mm_cmpeq_epi8(chunk, v_quote);
                let eq_bs = _mm_cmpeq_epi8(chunk, v_bs);
                let eq_sl = _mm_cmpeq_epi8(chunk, v_sl);
                let mask = _mm_movemask_epi8(_mm_or_si128(
                    _mm_or_si128(ctrl_or_hi, eq_q),
                    _mm_or_si128(eq_bs, eq_sl),
                ));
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
        let word = u64::from_le_bytes(unsafe {
            input.as_ptr().add(pos).cast::<[u8; 8]>().read_unaligned()
        });
        let hi = word & 0x8080_8080_8080_8080;
        // When `hi == 0` in all lower lanes, subtracting 0x20 per byte sets
        // bit 7 on the lowest byte < 0x20 with zero borrow from >= 0x20 bytes.
        let ctrl = word.wrapping_sub(0x2020_2020_2020_2020) & 0x8080_8080_8080_8080;
        let q = word ^ 0x2222_2222_2222_2222;
        let has_q = q.wrapping_sub(0x0101_0101_0101_0101) & !q & 0x8080_8080_8080_8080;
        let bs = word ^ 0x5C5C_5C5C_5C5C_5C5C;
        let has_bs = bs.wrapping_sub(0x0101_0101_0101_0101) & !bs & 0x8080_8080_8080_8080;
        let sl = word ^ 0x2F2F_2F2F_2F2F_2F2F;
        let has_sl = sl.wrapping_sub(0x0101_0101_0101_0101) & !sl & 0x8080_8080_8080_8080;
        let mask = hi | ctrl | has_q | has_bs | has_sl;
        if mask != 0 {
            return pos + (mask.trailing_zeros() >> 3) as usize;
        }
        pos += 8;
    }
    while pos < len {
        let byte = input[pos];
        if (0x20..0x80).contains(&byte) && byte != b'"' && byte != b'\\' && byte != b'/' {
            pos += 1;
        } else {
            break;
        }
    }
    pos
}

/// Advances `pos` past contiguous bytes of an already-validated UTF-8 string
/// that need no JSON escaping under `JSON_UNESCAPED_UNICODE`: permits all
/// bytes `>= 0x20` except `"`, `\`, optional `/`, and `0xE2` (which can start
/// U+2028 `\xe2\x80\xa8` or U+2029 `\xe2\x80\xa9`).
#[inline]
fn scan_utf8<const TRAP_SLASH: bool>(input: &[u8], mut pos: usize) -> usize {
    let len = input.len();
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{
            __m128i, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_min_epu8, _mm_movemask_epi8,
            _mm_or_si128, _mm_set1_epi8,
        };
        // SAFETY: SSE2 is part of the baseline x86_64 ABI; every
        // `_mm_loadu_si128` is guarded by `pos + 16 <= len`.
        unsafe {
            let v_1f = _mm_set1_epi8(0x1F);
            let v_quote = _mm_set1_epi8(0x22);
            let v_bs = _mm_set1_epi8(0x5C);
            let v_sl = _mm_set1_epi8(0x2F);
            let v_e2 = _mm_set1_epi8(i8::from_ne_bytes([0xE2]));
            while pos + 16 <= len {
                #[allow(clippy::cast_ptr_alignment)] // `_mm_loadu_si128` is explicitly unaligned
                let chunk = _mm_loadu_si128(input.as_ptr().add(pos).cast::<__m128i>());
                // Unsigned `chunk <= 0x1F`: matches `< 0x20` without trapping
                // valid UTF-8 bytes `>= 0x80`.
                let ctrl = _mm_cmpeq_epi8(chunk, _mm_min_epu8(chunk, v_1f));
                let eq_q = _mm_cmpeq_epi8(chunk, v_quote);
                let eq_bs = _mm_cmpeq_epi8(chunk, v_bs);
                let eq_e2 = _mm_cmpeq_epi8(chunk, v_e2);
                let mut m = _mm_or_si128(_mm_or_si128(ctrl, eq_q), _mm_or_si128(eq_bs, eq_e2));
                if TRAP_SLASH {
                    m = _mm_or_si128(m, _mm_cmpeq_epi8(chunk, v_sl));
                }
                let mask = _mm_movemask_epi8(m);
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
        let word = u64::from_le_bytes(unsafe {
            input.as_ptr().add(pos).cast::<[u8; 8]>().read_unaligned()
        });
        // Per-lane unsigned `< 0x20` with zero cross-lane carry: `lo7` is at
        // most `0x7F`, so `lo7 + 0x60 <= 0xDF` never carries across lanes.
        // Bit 7 of `(lo7 + 0x60) | word` is 0 iff `b < 0x20`.
        let lo7 = word & 0x7F7F_7F7F_7F7F_7F7F;
        let ctrl = !(lo7.wrapping_add(0x6060_6060_6060_6060) | word) & 0x8080_8080_8080_8080;
        let q = word ^ 0x2222_2222_2222_2222;
        let has_q = q.wrapping_sub(0x0101_0101_0101_0101) & !q & 0x8080_8080_8080_8080;
        let bs = word ^ 0x5C5C_5C5C_5C5C_5C5C;
        let has_bs = bs.wrapping_sub(0x0101_0101_0101_0101) & !bs & 0x8080_8080_8080_8080;
        let e2 = word ^ 0xE2E2_E2E2_E2E2_E2E2;
        let has_e2 = e2.wrapping_sub(0x0101_0101_0101_0101) & !e2 & 0x8080_8080_8080_8080;
        let mut mask = ctrl | has_q | has_bs | has_e2;
        if TRAP_SLASH {
            let sl = word ^ 0x2F2F_2F2F_2F2F_2F2F;
            let has_sl = sl.wrapping_sub(0x0101_0101_0101_0101) & !sl & 0x8080_8080_8080_8080;
            mask |= has_sl;
        }
        if mask != 0 {
            return pos + (mask.trailing_zeros() >> 3) as usize;
        }
        pos += 8;
    }
    while pos < len {
        let byte = input[pos];
        if byte < 0x20
            || byte == b'"'
            || byte == b'\\'
            || byte == 0xE2
            || (TRAP_SLASH && byte == b'/')
        {
            break;
        }
        pos += 1;
    }
    pos
}

/// Fallback scanner when any of `JSON_HEX_TAG | JSON_HEX_AMP | JSON_HEX_APOS`
/// is set.
#[inline]
fn scan_hex_fallback(input: &[u8], mut pos: usize) -> usize {
    while pos < input.len() && !NEEDS_ESCAPE[usize::from(input[pos])] {
        pos += 1;
    }
    pos
}

/// Advances `pos` past contiguous bytes that need no escaping under `mode`.
#[inline]
pub(crate) fn scan_unescaped(mode: ScanMode, input: &[u8], pos: usize) -> usize {
    match mode {
        ScanMode::AsciiSlash => scan_ascii_slash(input, pos),
        ScanMode::AsciiNoSlash => crate::scanner::scan_plain_ascii(input, pos),
        ScanMode::Utf8Slash => scan_utf8::<true>(input, pos),
        ScanMode::Utf8NoSlash => scan_utf8::<false>(input, pos),
        ScanMode::HexFallback => scan_hex_fallback(input, pos),
    }
}

/// Port of `php_next_utf8_char` (`get_next_char_utf8` in
/// `ext/standard/html.c`): decodes one character at the start of `s`.
/// Returns the code point (or `None` for an invalid sequence) and the number
/// of bytes consumed, following UTR #36 strategy 2 for invalid sequences.
pub(crate) fn next_utf8_char(s: &[u8]) -> (Option<u32>, usize) {
    let lead = |c: u8| c < 0x80 || (0xC2..=0xF4).contains(&c);
    let trail = |c: u8| (0x80..=0xBF).contains(&c);
    let at = |i: usize| s.get(i).copied();
    let c = s[0];
    let avail = s.len();
    if c < 0x80 {
        return (Some(u32::from(c)), 1);
    }
    if c < 0xC2 {
        return (None, 1);
    }
    if c < 0xE0 {
        let Some(c1) = at(1) else { return (None, 1) };
        if !trail(c1) {
            return (None, if lead(c1) { 1 } else { 2 });
        }
        let cp = (u32::from(c & 0x1F) << 6) | u32::from(c1 & 0x3F);
        if cp < 0x80 {
            return (None, 2);
        }
        return (Some(cp), 2);
    }
    if c < 0xF0 {
        if avail < 3 || !trail(s[1]) || !trail(s[2]) {
            let n = if avail < 2 || lead(s[1]) {
                1
            } else if avail < 3 || lead(s[2]) {
                2
            } else {
                3
            };
            return (None, n);
        }
        let cp =
            (u32::from(c & 0x0F) << 12) | (u32::from(s[1] & 0x3F) << 6) | u32::from(s[2] & 0x3F);
        if cp < 0x800 || (0xD800..=0xDFFF).contains(&cp) {
            return (None, 3);
        }
        return (Some(cp), 3);
    }
    if c < 0xF5 {
        if avail < 4 || !trail(s[1]) || !trail(s[2]) || !trail(s[3]) {
            let n = if avail < 2 || lead(s[1]) {
                1
            } else if avail < 3 || lead(s[2]) {
                2
            } else if avail < 4 || lead(s[3]) {
                3
            } else {
                4
            };
            return (None, n);
        }
        let cp = (u32::from(c & 0x07) << 18)
            | (u32::from(s[1] & 0x3F) << 12)
            | (u32::from(s[2] & 0x3F) << 6)
            | u32::from(s[3] & 0x3F);
        if !(0x10000..=0x10_FFFF).contains(&cp) {
            return (None, 4);
        }
        return (Some(cp), 4);
    }
    (None, 1)
}

/// Builds `\uXXXX` with lowercase hex digits.
pub(crate) fn u_escape(us: u32) -> [u8; 6] {
    let mut out = *b"\\u0000";
    for (index, shift) in [12, 8, 4, 0].into_iter().enumerate() {
        out[index + 2] = HEX_DIGITS[((us >> shift) & 0xF) as usize];
    }
    out
}

/// Formats a finite double like `php_json_encode_double` (`zend_gcvt` with
/// `serialize_precision`, lowercase `e`, optional `.0`) into a stack buffer
/// without heap allocation for the common `serialize_precision` values (`-1`
/// and `1..=17`), invoking `f` with the formatted ASCII bytes.
///
/// Falls back out-of-line for `serialize_precision == 0` (where `zend_gcvt`
/// emits `1.0e+0` rather than `1.0`) and for precisions `> 17`.
#[inline]
pub(crate) fn with_formatted_double<R>(
    d: f64,
    precision: i64,
    options: i64,
    f: impl FnOnce(&[u8]) -> R,
) -> R {
    // `(int) PG(serialize_precision)`, as php-src passes it.
    let p = php_runtime::float::precision_digits(precision);
    if p != 0 && p <= 17 {
        let mut dbuf = php_runtime::float::DoubleBuf::new();
        if let Some(bytes) = php_runtime::float::format_double_buf(
            d,
            precision,
            options & PRESERVE_ZERO_FRACTION != 0,
            &mut dbuf,
        ) {
            if let Some(e_pos) = bytes.iter().position(|&b| b == b'E') {
                let mut stack = [0u8; 64];
                let n = bytes.len();
                stack[..n].copy_from_slice(bytes);
                stack[e_pos] = b'e';
                return f(&stack[..n]);
            }
            return f(bytes);
        }
    }
    format_double_slow(d, p, options, f)
}

#[cold]
#[inline(never)]
fn format_double_slow<R>(d: f64, p: i32, options: i64, f: impl FnOnce(&[u8]) -> R) -> R {
    let mut s = zend_gcvt(d, p, b'.', b'e');
    if options & PRESERVE_ZERO_FRACTION != 0 && !s.contains('.') {
        s.push_str(".0");
    }
    f(s.as_bytes())
}

/// Lazy recursion guard for an array being encoded: checked once at entry via
/// [`JsonHost::json_is_protected`] and inserted via [`JsonHost::json_protect`]
/// only when the first container child (`Array`/`Object`/`Reference`) is
/// encountered.
struct LazyGuard {
    key: GuardKey,
    protected: bool,
}

/// The encoder state (`php_json_encoder`).
pub(crate) struct Encoder<'h> {
    host: &'h mut dyn JsonHost,
    /// Current depth (`encoder->depth`), also the pretty-print indent level.
    depth: i64,
    max_depth: i64,
    /// `encoder->error_code`: the last error recorded.
    pub(crate) error: ErrorCode,
    /// Number of currently open arrays/objects (for the stack-limit check).
    nesting: usize,
    precision: i64,
    /// Cached `host.json_oom_pending()` state: initialized at start and
    /// refreshed on buffer growth or host callbacks that can allocate, so
    /// encoding scalars in already-reserved buffer capacity never makes a
    /// virtual host call per element.
    oom_pending: bool,
}

/// `zend_result`-like outcome of the encoding functions: `Ok(true)` is
/// `SUCCESS`, `Ok(false)` is `FAILURE`; `Err` is a thrown exception.
type Step = RtResult<bool>;

impl<'h> Encoder<'h> {
    /// `php_json_encode_init` with `encoder.max_depth = max_depth`.
    pub(crate) fn new(host: &'h mut dyn JsonHost, max_depth: i64) -> Self {
        let precision = host.serialize_precision();
        let oom_pending = host.json_oom_pending();
        Encoder {
            host,
            depth: 0,
            max_depth,
            error: ErrorCode::None,
            nesting: 0,
            precision,
            oom_pending,
        }
    }

    /// The host is asked only when `buf` must grow (its memory check and
    /// the growth): what fits in the spare capacity is written at once,
    /// without a dynamic call per piece.
    #[inline]
    fn reserve_output(&mut self, buf: &mut ZStrBuilder, additional: usize) -> RtResult<()> {
        if additional <= buf.capacity() - buf.len() {
            return Ok(());
        }
        self.host.json_reserve(buf, additional)?;
        if self.host.json_oom_pending() {
            self.oom_pending = true;
        }
        Ok(())
    }

    /// Appends the decimal digits of `i` (`smart_str_append_long`).
    fn append_long(&mut self, buf: &mut ZStrBuilder, i: i64) -> RtResult<()> {
        let mut digits = [0u8; php_runtime::string::LONG_MAX_LEN];
        self.append_output(buf, php_runtime::string::format_long(i, &mut digits))
    }

    fn append_output(&mut self, buf: &mut ZStrBuilder, bytes: &[u8]) -> RtResult<()> {
        self.reserve_output(buf, bytes.len())?;
        buf.push_bytes(bytes);
        Ok(())
    }

    fn push_output(&mut self, buf: &mut ZStrBuilder, byte: u8) -> RtResult<()> {
        self.reserve_output(buf, 1)?;
        buf.push(byte);
        Ok(())
    }

    fn pretty_char(&mut self, buf: &mut ZStrBuilder, options: i64, c: u8) -> RtResult<()> {
        if options & PRETTY_PRINT != 0 {
            self.push_output(buf, c)?;
        }
        Ok(())
    }

    fn pretty_indent(&mut self, buf: &mut ZStrBuilder, options: i64) -> RtResult<()> {
        if options & PRETTY_PRINT != 0 {
            for _ in 0..self.depth {
                self.append_output(buf, b"    ")?;
            }
        }
        Ok(())
    }

    /// `php_json_encode_zval`. Nothing more is encoded once a delayed
    /// out-of-memory fatal is pending (`ZEND_HAS_OOM()`): the output would
    /// otherwise grow on to the hard limit.
    pub(crate) fn encode_zval(&mut self, buf: &mut ZStrBuilder, val: &Value, options: i64) -> Step {
        if self.oom_pending {
            return Ok(false);
        }
        match val.kind() {
            Kind::Undef | Kind::Null => self.append_output(buf, b"null")?,
            Kind::Bool(true) => self.append_output(buf, b"true")?,
            Kind::Bool(false) => self.append_output(buf, b"false")?,
            Kind::Int(i) => self.append_long(buf, *i)?,
            Kind::Float(d) => {
                if d.is_finite() {
                    with_formatted_double(*d, self.precision, options, |bytes| {
                        self.append_output(buf, bytes)
                    })?;
                } else {
                    self.error = ErrorCode::InfOrNan;
                    self.push_output(buf, b'0')?;
                }
            }
            Kind::Str(s) => return self.escape_zstr(buf, s, options),
            Kind::Object(o) => {
                if self.host.is_json_serializable(o) {
                    return self.encode_serializable_object(buf, o, options);
                }
                if JsonHost::is_enum(self.host, o) {
                    return self.encode_serializable_enum(buf, o, options);
                }
                return self.encode_array(buf, val, options);
            }
            Kind::Array(_) => return self.encode_array(buf, val, options),
            Kind::Reference(r) => {
                let inner = r.get();
                return self.encode_zval(buf, &inner, options);
            }
            Kind::Resource(_) => {
                self.error = ErrorCode::UnsupportedType;
                if options & PARTIAL_OUTPUT_ON_ERROR != 0 {
                    self.append_output(buf, b"null")?;
                }
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `php_json_encode_serializable_object`.
    fn encode_serializable_object(
        &mut self,
        buf: &mut ZStrBuilder,
        obj: &Obj,
        options: i64,
    ) -> Step {
        let guard = GuardKey::json_serialize(obj);
        if !self.host.json_protect(guard) {
            self.error = ErrorCode::Recursion;
            if options & PARTIAL_OUTPUT_ON_ERROR != 0 {
                self.append_output(buf, b"null")?;
            }
            return Ok(false);
        }
        let retval = match self.host.json_serialize(obj) {
            Ok(v) => v,
            Err(e) => {
                self.host.json_unprotect(guard);
                return Err(e);
            }
        };
        if self.host.json_oom_pending() {
            self.oom_pending = true;
        }
        if let Kind::Object(r) = retval.kind() {
            if Obj::ptr_eq(r, obj) {
                // `return $this;`: encode the properties directly.
                self.host.json_unprotect(guard);
                return self.encode_array(buf, &retval, options);
            }
        }
        let result = self.encode_zval(buf, &retval, options);
        self.host.json_unprotect(guard);
        result
    }

    /// `php_json_encode_serializable_enum`.
    fn encode_serializable_enum(&mut self, buf: &mut ZStrBuilder, obj: &Obj, options: i64) -> Step {
        match self.host.enum_backing_value(obj) {
            None => {
                self.error = ErrorCode::NonBackedEnum;
                self.push_output(buf, b'0')?;
                Ok(false)
            }
            Some(v) => self.encode_zval(buf, &v, options),
        }
    }

    /// `php_json_encode_array` for arrays and (non-serializable) objects.
    #[allow(clippy::too_many_lines)]
    fn encode_array(&mut self, buf: &mut ZStrBuilder, val: &Value, options: i64) -> Step {
        let partial = options & PARTIAL_OUTPUT_ON_ERROR != 0;
        if self.host.json_stack_limit_reached(self.nesting) {
            self.error = ErrorCode::Depth;
            if partial {
                self.append_output(buf, b"null")?;
            }
            return Ok(false);
        }
        let native = match val.kind() {
            Kind::Object(o) => {
                let n = self.host.json_native_properties(o)?;
                if self.host.json_oom_pending() {
                    self.oom_pending = true;
                }
                n
            }
            _ => None,
        };
        let (guard, encode_as_object, is_object) = match val.kind() {
            Kind::Array(a) => (
                GuardKey::array(a),
                options & FORCE_OBJECT != 0 || !a.is_list(),
                false,
            ),
            Kind::Object(o) => (
                native
                    .as_ref()
                    .map_or_else(|| GuardKey::object(o), |(_, key)| *key),
                true,
                true,
            ),
            _ => unreachable!("encode_array on a scalar"),
        };
        if is_object {
            if !self.host.json_protect(guard) {
                self.error = ErrorCode::Recursion;
                self.append_output(buf, b"null")?;
                return Ok(false);
            }
        } else if self.host.json_is_protected(guard) {
            // Lazy cycle protection for arrays: check once at entry (one TLS
            // load when no guards are active) so back-edges emit `null` before
            // `[`/`{`, and insert the guard lazily only if a container child
            // (`Array`/`Object`/`Reference`) is encountered. Flat scalar arrays
            // pay neither an upfront O(N) element scan nor guard-table writes.
            self.error = ErrorCode::Recursion;
            self.append_output(buf, b"null")?;
            return Ok(false);
        }
        if let (Kind::Object(o), None) = (val.kind(), &native) {
            if let Some(n) = self.host.json_declared(o) {
                self.nesting += 1;
                let result = self.encode_declared(buf, o, n, options);
                self.nesting -= 1;
                self.host.json_unprotect(guard);
                return match result? {
                    Some(empty) => self.end_table(buf, options, empty, true),
                    None => Ok(false),
                };
            }
        }
        // Lent: php-src looks at the object's own table, and
        // `zend_release_properties` takes a count from it.
        let owned_table: Option<Lent<ZArray>> = match (val.kind(), native) {
            (_, Some((table, _))) => Some(Lent::new(table)),
            (Kind::Array(_), _) => None,
            (Kind::Object(o), _) => match self.host.json_properties(o) {
                Ok(t) => {
                    if self.host.json_oom_pending() {
                        self.oom_pending = true;
                    }
                    t.map(Lent::new)
                }
                Err(e) => {
                    self.host.json_unprotect(guard);
                    return Err(e);
                }
            },
            _ => None,
        };
        let table_ref: Option<&ZArray> = match (&owned_table, val.kind()) {
            (Some(t), _) => Some(t),
            (None, Kind::Array(a)) => Some(a),
            _ => None,
        };
        let mut array_guard = LazyGuard {
            key: guard,
            protected: false,
        };
        self.nesting += 1;
        let result = self.encode_table(
            buf,
            table_ref,
            options,
            encode_as_object,
            (!is_object).then_some(&mut array_guard),
        );
        self.nesting -= 1;
        if is_object || array_guard.protected {
            self.host.json_unprotect(guard);
        }
        match result? {
            Some(empty) => self.end_table(buf, options, empty, encode_as_object),
            None => Ok(false),
        }
    }

    /// The end of `php_json_encode_array`: the depth check and the closing
    /// bracket.
    fn end_table(
        &mut self,
        buf: &mut ZStrBuilder,
        options: i64,
        empty: bool,
        encode_as_object: bool,
    ) -> Step {
        if self.depth > self.max_depth {
            self.error = ErrorCode::Depth;
            if options & PARTIAL_OUTPUT_ON_ERROR == 0 {
                return Ok(false);
            }
        }
        self.depth -= 1;
        if !empty && options & PRETTY_PRINT != 0 {
            self.push_output(buf, b'\n')?;
            self.pretty_indent(buf, options)?;
        }
        self.push_output(buf, if encode_as_object { b'}' } else { b']' })?;
        Ok(true)
    }

    /// The members of an object with nothing but its `n` declared
    /// properties ([`JsonHost::json_declared`]), read one by one as they are
    /// written: what a `jsonSerialize()` called for one changes in a later
    /// one is seen. The answer is [`encode_table`](Self::encode_table)'s.
    fn encode_declared(
        &mut self,
        buf: &mut ZStrBuilder,
        obj: &Obj,
        n: usize,
        options: i64,
    ) -> RtResult<Option<bool>> {
        let partial = options & PARTIAL_OUTPUT_ON_ERROR != 0;
        let pretty = options & PRETTY_PRINT != 0;
        self.push_output(buf, b'{')?;
        self.depth += 1;
        for i in 0..n {
            let Some((name, value)) = self.host.json_declared_at(obj, i) else {
                continue;
            };
            if pretty {
                self.push_output(buf, b'\n')?;
                self.pretty_indent(buf, options)?;
            }
            if !self.escape_zstr(buf, &name, options & !NUMERIC_CHECK)? {
                if !partial || self.oom_pending {
                    return Ok(None);
                }
                // Replace the `null` written on error with an empty string.
                buf.truncate(buf.len() - 4);
                self.append_output(buf, b"\"\"")?;
            }
            self.push_output(buf, b':')?;
            if pretty {
                self.push_output(buf, b' ')?;
            }
            if !self.encode_zval(buf, &value, options)? && !partial {
                return Ok(None);
            }
            self.push_output(buf, b',')?;
        }
        let empty = buf.as_bytes().last() != Some(&b',');
        if !empty {
            // Drop the trailing comma.
            buf.pop();
        }
        Ok(Some(empty))
    }

    /// Encodes one element of a table, lazily entering `lazy_guard` before the
    /// first container child (`Array`, `Object`, or `Reference`).
    #[inline(always)]
    #[allow(clippy::inline_always)]
    fn encode_table_elem(
        &mut self,
        buf: &mut ZStrBuilder,
        data: &Value,
        options: i64,
        lazy_guard: &mut Option<&mut LazyGuard>,
    ) -> Step {
        if let Some(g) = lazy_guard.as_deref_mut() {
            if !g.protected
                && data.ty_in(
                    php_runtime::tymask::ARRAY
                        | php_runtime::tymask::OBJECT
                        | php_runtime::tymask::REFERENCE,
                )
            {
                let ok = self.host.json_protect(g.key);
                debug_assert!(ok, "lazy array guard unexpectedly already present");
                g.protected = true;
            }
        }
        self.encode_zval(buf, data, options)
    }

    /// The body of `php_json_encode_array` between the recursion guards:
    /// writes the opening bracket and the members. Returns `Some(empty)` on
    /// success and `None` on a failure that aborts the encoding.
    ///
    /// `lazy_guard` is `Some` for arrays (lazily protected on the first
    /// container child) and `None` for objects (already protected by the
    /// caller, and requiring NUL-prefixed private/protected keys to be
    /// skipped).
    fn encode_table(
        &mut self,
        buf: &mut ZStrBuilder,
        table: Option<&ZArray>,
        options: i64,
        encode_as_object: bool,
        mut lazy_guard: Option<&mut LazyGuard>,
    ) -> RtResult<Option<bool>> {
        self.push_output(buf, if encode_as_object { b'{' } else { b'[' })?;
        self.depth += 1;
        let Some(table) = table.filter(|t| !t.is_empty()) else {
            return Ok(Some(true));
        };
        if options & PRETTY_PRINT != 0 {
            return self.encode_table_pretty(buf, table, options, encode_as_object, lazy_guard);
        }
        let partial = options & PARTIAL_OUTPUT_ON_ERROR != 0;
        if !encode_as_object {
            for data in table.values() {
                if !self.encode_table_elem(buf, data, options, &mut lazy_guard)? && !partial {
                    return Ok(None);
                }
                self.push_output(buf, b',')?;
            }
            let empty = buf.as_bytes().last() != Some(&b',');
            if !empty {
                buf.pop();
            }
            return Ok(Some(empty));
        }
        let is_object = lazy_guard.is_none();
        let key_opts = options & !NUMERIC_CHECK;
        for (key, data) in table {
            match key.kind() {
                KeyRef::Str(k) => {
                    if is_object && k.as_bytes().first() == Some(&0) {
                        continue;
                    }
                    if !self.escape_zstr(buf, k, key_opts)? {
                        if !partial || self.oom_pending {
                            return Ok(None);
                        }
                        buf.truncate(buf.len() - 4);
                        self.append_output(buf, b"\"\"")?;
                    }
                }
                KeyRef::Int(i) => {
                    let mut digits = [0u8; php_runtime::string::LONG_MAX_LEN];
                    let ds = php_runtime::string::format_long(*i, &mut digits);
                    self.reserve_output(buf, ds.len() + 3)?;
                    buf.push(b'"');
                    buf.push_bytes(ds);
                    buf.push_bytes(b"\":");
                    if !self.encode_table_elem(buf, data, options, &mut lazy_guard)? && !partial {
                        return Ok(None);
                    }
                    self.push_output(buf, b',')?;
                    continue;
                }
            }
            self.push_output(buf, b':')?;
            if !self.encode_table_elem(buf, data, options, &mut lazy_guard)? && !partial {
                return Ok(None);
            }
            self.push_output(buf, b',')?;
        }
        let empty = buf.as_bytes().last() != Some(&b',');
        if !empty {
            buf.pop();
        }
        Ok(Some(empty))
    }

    /// Pretty-printed half of [`encode_table`](Self::encode_table), kept out
    /// of line so compact encoding stays tight in L1i.
    #[cold]
    #[inline(never)]
    fn encode_table_pretty(
        &mut self,
        buf: &mut ZStrBuilder,
        table: &ZArray,
        options: i64,
        encode_as_object: bool,
        mut lazy_guard: Option<&mut LazyGuard>,
    ) -> RtResult<Option<bool>> {
        let partial = options & PARTIAL_OUTPUT_ON_ERROR != 0;
        if !encode_as_object {
            for data in table.values() {
                self.pretty_char(buf, options, b'\n')?;
                self.pretty_indent(buf, options)?;
                if !self.encode_table_elem(buf, data, options, &mut lazy_guard)? && !partial {
                    return Ok(None);
                }
                self.push_output(buf, b',')?;
            }
            let empty = buf.as_bytes().last() != Some(&b',');
            if !empty {
                // Drop the trailing comma.
                buf.pop();
            }
            return Ok(Some(empty));
        }
        let is_object = lazy_guard.is_none();
        let key_opts = options & !NUMERIC_CHECK;
        for (key, data) in table {
            match key.kind() {
                KeyRef::Str(k) => {
                    if is_object && k.as_bytes().first() == Some(&0) {
                        // Skip protected and private members.
                        continue;
                    }
                    self.pretty_char(buf, options, b'\n')?;
                    self.pretty_indent(buf, options)?;
                    if !self.escape_zstr(buf, k, key_opts)? {
                        if !partial || self.oom_pending {
                            return Ok(None);
                        }
                        // Replace the `null` written on error with an empty string.
                        buf.truncate(buf.len() - 4);
                        self.append_output(buf, b"\"\"")?;
                    }
                }
                KeyRef::Int(i) => {
                    self.pretty_char(buf, options, b'\n')?;
                    self.pretty_indent(buf, options)?;
                    self.push_output(buf, b'"')?;
                    self.append_long(buf, *i)?;
                    self.push_output(buf, b'"')?;
                }
            }
            self.push_output(buf, b':')?;
            self.pretty_char(buf, options, b' ')?;
            if !self.encode_table_elem(buf, data, options, &mut lazy_guard)? && !partial {
                return Ok(None);
            }
            self.push_output(buf, b',')?;
        }
        let empty = buf.as_bytes().last() != Some(&b',');
        if !empty {
            // Drop the trailing comma.
            buf.pop();
        }
        Ok(Some(empty))
    }

    /// `php_json_escape_string`. Returns `false` on failure (invalid UTF-8),
    /// in which case nothing is appended unless `JSON_PARTIAL_OUTPUT_ON_ERROR`
    /// is set (then `null` is).
    /// A large string with escapes: its encoded length up front, so the
    /// output grows once to its size (php-src's huge block grows in place
    /// page by page; doubling here showed in the peak usage). Skipped when
    /// it would not fit: the growth then fails as php-src's does.
    fn reserve_escaped(&mut self, buf: &mut ZStrBuilder, s: &[u8], options: i64, valid_utf8: bool) {
        if let Some(exact) = escaped_len(s, options, valid_utf8) {
            let room = buf.capacity() - buf.len();
            if exact > room && self.host.json_would_fit(exact - room) {
                buf.reserve_exact(exact);
                if self.host.json_oom_pending() {
                    self.oom_pending = true;
                }
            }
        }
    }

    pub(crate) fn escape_string(
        &mut self,
        buf: &mut ZStrBuilder,
        s: &[u8],
        options: i64,
    ) -> RtResult<bool> {
        self.escape_string_inner(buf, s, options, false, None)
    }

    /// Escapes `z` and lazily marks `z` as valid UTF-8 once the single
    /// encoding pass finishes with zero invalid UTF-8 sequences.
    #[inline]
    fn escape_zstr(&mut self, buf: &mut ZStrBuilder, z: &ZStr, options: i64) -> RtResult<bool> {
        // Only check `z.is_valid_utf8()` up front when `UNESCAPED_UNICODE` can
        // take the UTF-8 SIMD fast path; otherwise every byte >= 0x80 must be
        // escaped regardless.
        let valid_utf8 = options & UNESCAPED_UNICODE != 0 && z.is_valid_utf8();
        self.escape_string_inner(buf, z.as_bytes(), options, valid_utf8, Some(z))
    }

    #[allow(clippy::too_many_lines)]
    fn escape_string_inner(
        &mut self,
        buf: &mut ZStrBuilder,
        s: &[u8],
        options: i64,
        valid_utf8: bool,
        z: Option<&ZStr>,
    ) -> RtResult<bool> {
        if s.is_empty() {
            self.append_output(buf, b"\"\"")?;
            return Ok(true);
        }
        if options & NUMERIC_CHECK != 0 {
            match is_numeric_string(s, false) {
                Some(Number::Int(i)) => {
                    self.append_long(buf, i)?;
                    if let Some(z) = z.filter(|_| !valid_utf8) {
                        z.mark_valid_utf8();
                    }
                    return Ok(true);
                }
                Some(Number::Float(d)) if d.is_finite() => {
                    with_formatted_double(d, self.precision, options, |bytes| {
                        self.append_output(buf, bytes)
                    })?;
                    if let Some(z) = z.filter(|_| !valid_utf8) {
                        z.mark_valid_utf8();
                    }
                    return Ok(true);
                }
                _ => {}
            }
        }
        let mode = select_scan_mode(options, valid_utf8);
        let first = scan_unescaped(mode, s, 0);
        if first == s.len() {
            // Nothing to escape: one reservation, three appends.
            self.reserve_output(buf, s.len().saturating_add(2))?;
            if self.oom_pending {
                return Ok(false);
            }
            buf.push(b'"');
            buf.push_bytes(s);
            buf.push(b'"');
            // When `!valid_utf8`, `mode` is ASCII/HexFallback and traps every
            // byte >= 0x80, so `first == s.len()` proves pure ASCII (valid UTF-8).
            if let Some(z) = z.filter(|_| !valid_utf8) {
                z.mark_valid_utf8();
            }
            return Ok(true);
        }
        let checkpoint = buf.len();
        self.reserve_output(buf, s.len().saturating_add(2))?;
        if !self.oom_pending && s.len() >= EXACT_RESERVE_MIN {
            self.reserve_escaped(buf, s, options, valid_utf8);
        }
        buf.push(b'"');
        let mut pos = first;
        if pos > 0 {
            buf.push_bytes(&s[..pos]);
        }
        let mut saw_invalid_utf8 = false;
        loop {
            // An escaped byte can append six.
            if self.oom_pending {
                buf.truncate(checkpoint);
                return Ok(false);
            }
            let us = s[pos];
            if us >= 0x80 {
                let (cp, n) = next_utf8_char(&s[pos..]);
                match cp {
                    None => {
                        saw_invalid_utf8 = true;
                        if options & INVALID_UTF8_IGNORE != 0 {
                            // Drop the invalid sequence.
                        } else if options & INVALID_UTF8_SUBSTITUTE != 0 {
                            if options & UNESCAPED_UNICODE != 0 {
                                self.append_output(buf, "\u{FFFD}".as_bytes())?;
                            } else {
                                self.append_output(buf, b"\\ufffd")?;
                            }
                        } else {
                            buf.truncate(checkpoint);
                            self.error = ErrorCode::Utf8;
                            if options & PARTIAL_OUTPUT_ON_ERROR != 0 {
                                self.append_output(buf, b"null")?;
                            }
                            return Ok(false);
                        }
                    }
                    Some(cp)
                        if options & UNESCAPED_UNICODE != 0
                            && (options & UNESCAPED_LINE_TERMINATORS != 0
                                || !(0x2028..=0x2029).contains(&cp)) =>
                    {
                        self.append_output(buf, &s[pos..pos + n])?;
                    }
                    Some(mut cp) => {
                        if cp >= 0x10000 {
                            cp -= 0x10000;
                            self.append_output(buf, &u_escape(0xD800 | (cp >> 10)))?;
                            cp = 0xDC00 | (cp & 0x3FF);
                        }
                        self.append_output(buf, &u_escape(cp))?;
                    }
                }
                pos += n;
            } else {
                pos += 1;
                match us {
                    b'"' => {
                        if options & HEX_QUOT != 0 {
                            self.append_output(buf, b"\\u0022")?;
                        } else {
                            self.append_output(buf, b"\\\"")?;
                        }
                    }
                    b'\\' => self.append_output(buf, b"\\\\")?,
                    b'/' => {
                        if options & UNESCAPED_SLASHES != 0 {
                            self.push_output(buf, us)?;
                        } else {
                            self.append_output(buf, b"\\/")?;
                        }
                    }
                    0x08 => self.append_output(buf, b"\\b")?,
                    0x0C => self.append_output(buf, b"\\f")?,
                    b'\n' => self.append_output(buf, b"\\n")?,
                    b'\r' => self.append_output(buf, b"\\r")?,
                    b'\t' => self.append_output(buf, b"\\t")?,
                    b'<' if options & HEX_TAG != 0 => self.append_output(buf, b"\\u003C")?,
                    b'>' if options & HEX_TAG != 0 => self.append_output(buf, b"\\u003E")?,
                    b'&' if options & HEX_AMP != 0 => self.append_output(buf, b"\\u0026")?,
                    39 if options & HEX_APOS != 0 => self.append_output(buf, b"\\u0027")?,
                    b'<' | b'>' | b'&' | 39 => self.push_output(buf, us)?,
                    _ => self.append_output(buf, &u_escape(u32::from(us)))?,
                }
            }
            if pos >= s.len() {
                break;
            }
            let next = scan_unescaped(mode, s, pos);
            if next > pos {
                self.append_output(buf, &s[pos..next])?;
                pos = next;
                if pos >= s.len() {
                    break;
                }
            }
        }
        self.push_output(buf, b'"')?;
        if let Some(z) = z.filter(|_| !saw_invalid_utf8 && !valid_utf8) {
            z.mark_valid_utf8();
        }
        Ok(true)
    }
}

/// Strings at least this long have their encoded length worked out before
/// they are encoded ([`escaped_len`]).
pub(crate) const EXACT_RESERVE_MIN: usize = 256 << 10;

/// The length [`Encoder::escape_string`] writes for `s` (quotes included),
/// `None` when it stops at invalid UTF-8.
pub(crate) fn escaped_len(s: &[u8], options: i64, valid_utf8: bool) -> Option<usize> {
    let mode = select_scan_mode(options, valid_utf8);
    let mut n = 2usize;
    let mut pos = 0;
    while pos < s.len() {
        let next = scan_unescaped(mode, s, pos);
        if next > pos {
            n += next - pos;
            pos = next;
            if pos >= s.len() {
                break;
            }
        }
        let b = s[pos];
        if b >= 0x80 {
            let (cp, len) = next_utf8_char(&s[pos..]);
            n += match cp {
                None if options & INVALID_UTF8_IGNORE != 0 => 0,
                None if options & INVALID_UTF8_SUBSTITUTE != 0 => {
                    if options & UNESCAPED_UNICODE != 0 {
                        3
                    } else {
                        6
                    }
                }
                None => return None,
                Some(cp)
                    if options & UNESCAPED_UNICODE != 0
                        && (options & UNESCAPED_LINE_TERMINATORS != 0
                            || !(0x2028..=0x2029).contains(&cp)) =>
                {
                    len
                }
                Some(cp) if cp >= 0x10000 => 12,
                Some(_) => 6,
            };
            pos += len;
            continue;
        }
        pos += 1;
        n += match b {
            b'"' if options & HEX_QUOT != 0 => 6,
            b'/' if options & UNESCAPED_SLASHES != 0 => 1,
            b'"' | b'\\' | b'/' | 0x08 | 0x0C | b'\n' | b'\r' | b'\t' => 2,
            b'<' | b'>' if options & HEX_TAG != 0 => 6,
            b'&' if options & HEX_AMP != 0 => 6,
            39 if options & HEX_APOS != 0 => 6,
            b'<' | b'>' | b'&' | 39 => 1,
            _ => 6,
        };
    }
    Some(n)
}

/// Clamps a `zend_long` depth to the C `int` stored in the encoder.
fn int_depth(depth: i64) -> i64 {
    depth.clamp(i64::from(i32::MIN), i64::from(i32::MAX))
}

/// Encodes a value as JSON (`php_json_encode_zval` behind `json_encode()`).
///
/// * `flags`: any combination of the encode `JSON_*` flags
///   (`JSON_THROW_ON_ERROR` is handled by the caller, see
///   [`crate::functions::json_encode`]).
/// * `depth`: the maximum nesting depth; a value nested deeper fails with
///   `JSON_ERROR_DEPTH` (`json_encode()` rejects values outside the C `int`
///   range with a `ValueError` first).
///
/// On a JSON error, [`EncodeError::Json`] carries the last error code and,
/// with `JSON_PARTIAL_OUTPUT_ON_ERROR`, the partial output (with `null` or
/// `0` in place of the failing values) that `json_encode()` returns.
/// Exceptions thrown by `jsonSerialize()` or the host abort the encoding with
/// [`EncodeError::Exception`].
pub fn encode(
    value: &Value,
    flags: i64,
    depth: i64,
    host: &mut dyn JsonHost,
) -> Result<Vec<u8>, EncodeError> {
    let mut out = ZStrBuilder::new();
    let mut encoder = Encoder::new(host, int_depth(depth));
    if let Err(e) = encoder.encode_zval(&mut out, value, flags) {
        return Err(EncodeError::Exception(e));
    }
    let buf = out.as_bytes().to_vec();
    if encoder.error == ErrorCode::None {
        Ok(buf)
    } else {
        Err(EncodeError::Json {
            error: JsonError::new(encoder.error),
            partial_output: (flags & PARTIAL_OUTPUT_ON_ERROR != 0).then_some(buf),
        })
    }
}

/// `php_json_encode_string`: encodes one string with the given options, or
/// `None` if it is not valid UTF-8 (and no `INVALID_UTF8_*` flag is set).
/// Uses the default `serialize_precision` (-1) for `JSON_NUMERIC_CHECK`.
pub fn encode_string(s: &[u8], flags: i64) -> Option<Vec<u8>> {
    let mut host = php_runtime::CollectingContext::new();
    let mut buf = ZStrBuilder::new();
    let mut encoder = Encoder::new(&mut host, crate::flags::DEFAULT_DEPTH);
    let encoded = encoder
        .escape_string(&mut buf, s, flags & !PARTIAL_OUTPUT_ON_ERROR)
        .ok()?;
    encoded.then(|| buf.as_bytes().to_vec())
}

#[cfg(test)]
mod precision_tests {
    use super::{with_formatted_double, PRESERVE_ZERO_FRACTION};

    fn format_double(d: f64, precision: i64, options: i64) -> String {
        with_formatted_double(d, precision, options, |b| {
            String::from_utf8(b.to_vec()).expect("ascii float")
        })
    }

    /// `(int) PG(serialize_precision)`: `json_encode(0.1)` with
    /// `serialize_precision` at `i64::MAX` (99999999999999999999 saturated)
    /// is -1 in C, the shortest form; values from PHP 8.5.
    #[test]
    fn serialize_precision_converts_like_c_int() {
        assert_eq!(format_double(0.1, i64::MAX, 0), "0.1");
        assert_eq!(format_double(0.1, 4_294_967_296, 0), "0.1");
        assert_eq!(format_double(0.1, 17, 0), "0.10000000000000001");
    }

    /// Stack-buffered float formatting matches `/usr/bin/php8.5` across
    /// `serialize_precision` values (`-1`, `0`, `1`, `2`, `14`, `17`, `20`, `100`),
    /// negative zero, exponents (lowercase `e`), and `JSON_PRESERVE_ZERO_FRACTION`.
    #[test]
    fn stack_float_formatting_matches_php85() {
        let pzf = PRESERVE_ZERO_FRACTION;
        assert_eq!(format_double(0.0, -1, 0), "0");
        assert_eq!(format_double(0.0, -1, pzf), "0.0");
        assert_eq!(format_double(-0.0, -1, 0), "-0");
        assert_eq!(format_double(-0.0, -1, pzf), "-0.0");
        assert_eq!(format_double(1.0, -1, 0), "1");
        assert_eq!(format_double(1.0, -1, pzf), "1.0");
        assert_eq!(format_double(1.5, -1, pzf), "1.5");
        assert_eq!(format_double(1e20, -1, 0), "1.0e+20");
        assert_eq!(format_double(1e20, -1, pzf), "1.0e+20");
        assert_eq!(format_double(1e-5, -1, 0), "1.0e-5");
        assert_eq!(format_double(-1.25e-10, -1, pzf), "-1.25e-10");
        // serialize_precision = 0 keeps `zend_gcvt(..., 0, '.', 'e')` behaviour.
        assert_eq!(format_double(1.0, 0, pzf), "1.0e+0");
        assert_eq!(format_double(-0.0, 0, 0), "-0.0e+0");
        assert_eq!(format_double(-0.0, 0, pzf), "-0.0e+0");
        assert_eq!(format_double(1.5, 0, 0), "2.0e+0");
        assert_eq!(format_double(0.1, 0, 0), "0.1");
        // serialize_precision = 1, 2, 14, 17, 20, 100.
        assert_eq!(format_double(1.5, 1, 0), "2");
        assert_eq!(format_double(1.0, 1, pzf), "1.0");
        assert_eq!(format_double(1.5, 2, 0), "1.5");
        assert_eq!(format_double(0.1, 14, 0), "0.1");
        assert_eq!(format_double(0.1, 20, 0), "0.10000000000000000555");
        assert_eq!(
            format_double(0.1, 100, 0),
            "0.1000000000000000055511151231257827021181583404541015625"
        );
        assert_eq!(format_double(1e20, 100, 0), "100000000000000000000");
        assert_eq!(format_double(1e20, 100, pzf), "100000000000000000000.0");
    }
}

#[cfg(test)]
mod escaped_len_tests {
    use super::*;

    /// `escaped_len` is the length `escape_string` writes, for every
    /// escaping flag and invalid-UTF-8 handling.
    #[test]
    fn escaped_len_matches_the_encoder() {
        let samples: [&[u8]; 6] = [
            b"plain ascii",
            "\u{e9}t\u{e9} \u{2028}\u{1F600} </a> & 'q' \"x\" \\ /".as_bytes(),
            b"ctl \x00\x01\x08\x0c\n\r\t\x1f\x7f",
            b"bad \x80\xff\xc3 end",
            b"",
            "\u{FFFD}\u{10FFFF}".as_bytes(),
        ];
        let flag_bits = [
            HEX_QUOT,
            HEX_TAG,
            HEX_AMP,
            HEX_APOS,
            UNESCAPED_SLASHES,
            UNESCAPED_UNICODE,
            UNESCAPED_LINE_TERMINATORS,
            INVALID_UTF8_IGNORE,
            INVALID_UTF8_SUBSTITUTE,
        ];
        for s in samples {
            let valid_utf8 = std::str::from_utf8(s).is_ok();
            for mask in 0u32..(1 << flag_bits.len()) {
                let flags = flag_bits
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask & (1 << i) != 0)
                    .fold(0, |f, (_, b)| f | b);
                let want = if s.is_empty() {
                    Some(2)
                } else {
                    encode_string(s, flags).map(|v| v.len())
                };
                assert_eq!(
                    escaped_len(s, flags, false),
                    want,
                    "{s:?} flags {flags:#x} (unmarked)"
                );
                if valid_utf8 {
                    assert_eq!(
                        escaped_len(s, flags, true),
                        want,
                        "{s:?} flags {flags:#x} (valid_utf8)"
                    );
                }
            }
        }
    }

    fn expected_trapped(mode: ScanMode, b: u8) -> bool {
        match mode {
            ScanMode::AsciiSlash => {
                !(0x20..0x80).contains(&b) || b == b'"' || b == b'\\' || b == b'/'
            }
            ScanMode::AsciiNoSlash => !(0x20..0x80).contains(&b) || b == b'"' || b == b'\\',
            ScanMode::Utf8Slash => b < 0x20 || b == b'"' || b == b'\\' || b == b'/' || b == 0xE2,
            ScanMode::Utf8NoSlash => b < 0x20 || b == b'"' || b == b'\\' || b == 0xE2,
            ScanMode::HexFallback => NEEDS_ESCAPE[usize::from(b)],
        }
    }

    /// Every byte `0x00..=0xFF` at every offset `0..=40` (covering SSE2
    /// 16-byte chunks, 8-byte SWAR chunks, and the 0..7-byte tail) is
    /// classified identically to the scalar reference across all 5 `ScanMode`s.
    #[test]
    fn simd_and_swar_scanners_match_reference_all_bytes_and_offsets() {
        let modes = [
            ScanMode::AsciiSlash,
            ScanMode::AsciiNoSlash,
            ScanMode::Utf8Slash,
            ScanMode::Utf8NoSlash,
            ScanMode::HexFallback,
        ];
        for mode in modes {
            // Test every byte value at every offset inside buffers spanning
            // SSE2 (16B), SWAR (8B), and tail (<8B) positions.
            let mut buf = [b'a'; 41];
            for b in 0u8..=255 {
                let trapped = expected_trapped(mode, b);
                for pos in 0..buf.len() {
                    buf[pos] = b;
                    let got = scan_unescaped(mode, &buf, 0);
                    let want = if trapped { pos } else { buf.len() };
                    assert_eq!(got, want, "mode={mode:?} byte={b:#04x} pos={pos}");
                    // Also test non-zero start offset to exercise unaligned loads.
                    if pos >= 3 {
                        let got_off = scan_unescaped(mode, &buf, 3);
                        assert_eq!(
                            got_off, want,
                            "mode={mode:?} byte={b:#04x} pos={pos} start=3"
                        );
                    }
                    buf[pos] = b'a';
                }
            }
            // Buffer filled with high non-0xE2 UTF-8 bytes (`0xC3 0xA9` = 'é'):
            // Utf8* modes must skip all of it in SSE2/SWAR without trapping,
            // while Ascii* and HexFallback must trap at byte 0.
            let utf8_long = "é".repeat(25); // 50 bytes
            let got = scan_unescaped(mode, utf8_long.as_bytes(), 0);
            let want = match mode {
                ScanMode::Utf8Slash | ScanMode::Utf8NoSlash => utf8_long.len(),
                ScanMode::AsciiSlash | ScanMode::AsciiNoSlash | ScanMode::HexFallback => 0,
            };
            assert_eq!(got, want, "utf8_long mode={mode:?}");
        }
    }

    /// U+2028, U+2029, and non-line-terminator `0xE2` characters (`€`, U+20AC)
    /// are handled identically whether `ZStr` is pre-marked valid UTF-8 or not.
    #[test]
    fn line_terminators_and_0xe2_with_valid_utf8_flag() {
        let text = format!(
            "{}\u{2028}{}\u{2029}{}\u{20AC}{}",
            "a".repeat(20),
            "é".repeat(12),
            "b".repeat(18),
            "c".repeat(10),
        );
        for flags in [
            0,
            UNESCAPED_UNICODE,
            UNESCAPED_UNICODE | UNESCAPED_SLASHES,
            UNESCAPED_UNICODE | UNESCAPED_LINE_TERMINATORS,
            UNESCAPED_UNICODE | UNESCAPED_SLASHES | UNESCAPED_LINE_TERMINATORS,
        ] {
            let unmarked = ZStr::from(text.as_str());
            let marked = ZStr::from(text.as_str());
            marked.mark_valid_utf8();
            let mut h = php_runtime::CollectingContext::new();
            let out_unmarked =
                encode(&Value::Str(unmarked.clone()), flags, 512, &mut h).expect("encode unmarked");
            let out_marked =
                encode(&Value::Str(marked), flags, 512, &mut h).expect("encode marked");
            assert_eq!(out_unmarked, out_marked, "flags={flags:#x}");
            assert!(unmarked.is_valid_utf8());
            let s = String::from_utf8(out_marked).expect("utf8");
            if flags & UNESCAPED_UNICODE != 0 && flags & UNESCAPED_LINE_TERMINATORS == 0 {
                assert!(s.contains("\\u2028"), "must escape U+2028: {s}");
                assert!(s.contains("\\u2029"), "must escape U+2029: {s}");
                assert!(s.contains('\u{20AC}'), "must keep U+20AC unescaped: {s}");
            } else if flags & UNESCAPED_UNICODE != 0 {
                assert!(s.contains('\u{2028}'), "must keep U+2028: {s}");
                assert!(s.contains('\u{2029}'), "must keep U+2029: {s}");
                assert!(s.contains('\u{20AC}'), "must keep U+20AC: {s}");
            } else {
                assert!(s.contains("\\u2028"));
                assert!(s.contains("\\u2029"));
                assert!(s.contains("\\u20ac"));
            }
        }
    }

    /// Lazy UTF-8 marking in `Encoder`: marks pure ASCII and valid multi-byte
    /// UTF-8 `ZStr`s, but never marks strings containing invalid UTF-8 (even
    /// under `JSON_INVALID_UTF8_IGNORE` or `JSON_INVALID_UTF8_SUBSTITUTE`).
    #[test]
    fn encoder_marks_valid_utf8_lazily_and_never_marks_invalid() {
        let mut h = php_runtime::CollectingContext::new();
        let ascii = ZStr::new(b"hello world 0123456789abcdef");
        assert!(!ascii.is_valid_utf8());
        let out = encode(&Value::Str(ascii.clone()), 0, 512, &mut h).expect("ascii");
        assert_eq!(out, b"\"hello world 0123456789abcdef\"");
        assert!(ascii.is_valid_utf8());

        let utf8 = ZStr::new("caf\u{e9} \u{1F600} long string here".as_bytes());
        assert!(!utf8.is_valid_utf8());
        let _ = encode(&Value::Str(utf8.clone()), 0, 512, &mut h).expect("utf8");
        assert!(utf8.is_valid_utf8());

        let bad_ign = ZStr::new(b"bad \xff bytes here!");
        assert!(!bad_ign.is_valid_utf8());
        let out = encode(
            &Value::Str(bad_ign.clone()),
            INVALID_UTF8_IGNORE,
            512,
            &mut h,
        )
        .expect("ignore");
        assert_eq!(out, b"\"bad  bytes here!\"");
        assert!(!bad_ign.is_valid_utf8());

        let bad_sub = ZStr::new(b"bad \xff bytes here!");
        let out = encode(
            &Value::Str(bad_sub.clone()),
            INVALID_UTF8_SUBSTITUTE,
            512,
            &mut h,
        )
        .expect("substitute");
        assert_eq!(out, b"\"bad \\ufffd bytes here!\"");
        assert!(!bad_sub.is_valid_utf8());

        let bad_err = ZStr::new(b"bad \xff bytes here!");
        assert!(encode(&Value::Str(bad_err.clone()), 0, 512, &mut h).is_err());
        assert!(!bad_err.is_valid_utf8());
    }

    /// Lazy `json_protect`: flat scalar arrays never touch the guard table,
    /// while self-referential and mutually-recursive arrays detect recursion
    /// identically and leave zero leaked guards behind.
    #[test]
    fn lazy_json_protect_handles_flat_and_cyclic_arrays() {
        let mut h = php_runtime::CollectingContext::new();
        let flat = Value::Array(ZArray::from_values(
            (0..200).map(Value::Int).collect::<Vec<_>>(),
        ));
        assert!(!crate::host::has_active_guards());
        let out = encode(&flat, 0, 512, &mut h).expect("flat array");
        assert!(!out.is_empty());
        assert!(!crate::host::has_active_guards());

        // Mutual recursion: $a = [1, &$b]; $b = [2, &$a];
        let mut a_val = Value::Array(ZArray::from_values(vec![Value::Int(1)]));
        let mut b_val = Value::Array(ZArray::from_values(vec![Value::Int(2)]));
        let ra = a_val.make_ref();
        let rb = b_val.make_ref();
        {
            let mut ia = ra.borrow_mut();
            let _ = ia
                .as_array_mut()
                .expect("a")
                .push(Value::Reference(rb.clone()));
            let mut ib = rb.borrow_mut();
            let _ = ib
                .as_array_mut()
                .expect("b")
                .push(Value::Reference(ra.clone()));
        }
        let err = encode(&a_val, 0, 512, &mut h).unwrap_err();
        assert!(matches!(
            err,
            EncodeError::Json { error, .. } if error.code == ErrorCode::Recursion
        ));
        assert!(!crate::host::has_active_guards());

        let err_partial = encode(&a_val, PARTIAL_OUTPUT_ON_ERROR, 512, &mut h).unwrap_err();
        match err_partial {
            EncodeError::Json {
                error,
                partial_output: Some(bytes),
            } => {
                assert_eq!(error.code, ErrorCode::Recursion);
                assert_eq!(bytes, b"[1,[2,null]]");
            }
            other => panic!("expected partial recursion output, got {other:?}"),
        }
        assert!(!crate::host::has_active_guards());

        // Break cycle so test does not leak.
        ra.set(Value::Null);
        rb.set(Value::Null);
    }
}
