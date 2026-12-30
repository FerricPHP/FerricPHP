// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A frameless fast-path `json_encode()` for plain acyclic values: a port of
//! the same `ext/json/json_encoder.c` (`php_json_encode_zval`,
//! `php_json_escape_string`) as [`crate::encode`], covering `null`, booleans,
//! integers, finite floats, valid UTF-8 strings, arrays of these, and (through
//! [`PlainHost`]) plain acyclic objects without hooks, custom handlers,
//! `JsonSerializable`, enums, lazy state, or cycles.
//!
//! # Observability Invariants
//!
//! [`encode_plain_with`] answers `true` **only** when its output and side
//! effects are byte-for-byte indistinguishable from the full encoder:
//! - **Flags:** accepts [`PLAIN_FLAGS`] only (rejects `JSON_PRETTY_PRINT`,
//!   `JSON_NUMERIC_CHECK`, `JSON_PARTIAL_OUTPUT_ON_ERROR`,
//!   `JSON_INVALID_UTF8_IGNORE`, `JSON_INVALID_UTF8_SUBSTITUTE`, and any
//!   unknown bits).
//! - **`JSON_THROW_ON_ERROR`:** accepted on success; callers must leave
//!   `json_last_error()` untouched when `JSON_THROW_ON_ERROR` is set (matching
//!   `ext/json/json.c`) and clear it otherwise. On *any* encoding error
//!   (invalid UTF-8, `INF`/`NAN`, depth, resource, cycle, unsupported object),
//!   this encoder returns `false` so the caller falls back to the framed
//!   handler, ensuring `JsonException` captures the exact PHP stack trace.
//! - **`memory_limit`:** every buffer growth beyond spare capacity delegates
//!   to [`PlainHost::reserve`] / [`PlainHost::reserve_exact`]; if headroom is
//!   insufficient, it returns `false` without allocating past the limit so the
//!   framed encoder raises the exact out-of-memory fatal.
//! - **Recursion & nesting:** arrays without references cannot form cycles on
//!   their own; objects are cycle-checked by [`PlainHost::encode_object`], and
//!   nesting beyond [`MAX_LEVEL`] (or `depth`) bails to the full encoder (with
//!   its native stack-limit check). Callers must also bail whenever an
//!   enclosing `json_encode()` holds active guards
//!   ([`crate::host::has_active_guards`]).
//! - **UTF-8 caching:** every string that completes cleanly without invalid
//!   UTF-8 is marked valid via `ZStr::mark_valid_utf8()`.

use crate::encode::{
    escaped_len, next_utf8_char, scan_unescaped, select_scan_mode, u_escape, with_formatted_double,
    EXACT_RESERVE_MIN,
};
use crate::flags::{
    FORCE_OBJECT, HEX_AMP, HEX_APOS, HEX_QUOT, HEX_TAG, PRESERVE_ZERO_FRACTION, THROW_ON_ERROR,
    UNESCAPED_LINE_TERMINATORS, UNESCAPED_SLASHES, UNESCAPED_UNICODE,
};
use php_runtime::string::{format_long, ZStrBuilder, LONG_MAX_LEN};
use php_runtime::{KeyRef, Kind};
use php_runtime::{Obj, Value, ZArray, ZStr};

/// The flags [`encode_plain`] and [`encode_plain_with`] answer.
pub const PLAIN_FLAGS: i64 = HEX_TAG
    | HEX_AMP
    | HEX_APOS
    | HEX_QUOT
    | FORCE_OBJECT
    | UNESCAPED_SLASHES
    | UNESCAPED_UNICODE
    | PRESERVE_ZERO_FRACTION
    | UNESCAPED_LINE_TERMINATORS
    | THROW_ON_ERROR;

/// The deepest nesting answered (deeper is the full encoder's, with its
/// stack-limit check).
pub const MAX_LEVEL: usize = 64;

const MAX_LEVEL_I64: i64 = 64;

/// Heuristic initial [`ZStrBuilder`] capacity for `value`, eliminating repeated
/// small doubling reallocations while keeping the estimate bounded.
#[inline]
#[must_use]
pub fn estimate_capacity(value: &Value) -> usize {
    match value.kind() {
        Kind::Str(s) => s.len().saturating_add(2),
        Kind::Array(a) => {
            let n = a.len();
            if n == 0 {
                2
            } else if a.is_list() {
                n.saturating_mul(8).clamp(32, 64 * 1024)
            } else {
                n.saturating_mul(24).clamp(64, 64 * 1024)
            }
        }
        Kind::Object(_) => 128,
        Kind::Int(_) | Kind::Float(_) => 24,
        Kind::Null | Kind::Bool(_) | Kind::Undef => 8,
        _ => 32,
    }
}

/// Static-dispatch host hooks for [`encode_plain_with`]: buffer-growth checks
/// (`memory_limit`) and plain acyclic object encoding.
pub trait PlainHost {
    /// Called only when `buf` lacks spare capacity for `additional` bytes.
    /// Returning `false` aborts [`encode_plain_with`] so the caller can fall
    /// back to the full framed encoder.
    #[inline]
    fn reserve(&mut self, buf: &mut ZStrBuilder, additional: usize) -> bool {
        if buf.len().checked_add(additional).is_none() {
            return false;
        }
        buf.reserve(additional);
        true
    }

    /// Exact reservation for a large (`>= 256 KiB`) escaped string whose
    /// encoded length `exact` (quotes included) was precomputed. Returning
    /// `false` aborts to the full encoder.
    #[inline]
    fn reserve_exact(&mut self, buf: &mut ZStrBuilder, exact: usize) -> bool {
        if buf.len().checked_add(exact).is_none() {
            return false;
        }
        buf.reserve_exact(exact);
        true
    }

    /// Encodes a plain acyclic object `obj` at nesting depth `level`
    /// (`1 <= level <= max_depth` and `level <= MAX_LEVEL`) into `enc`.
    /// Returning `false` aborts to the full encoder.
    #[inline]
    fn encode_object(&mut self, _enc: &mut PlainEncoder<'_>, _obj: &Obj, _level: i64) -> bool {
        false
    }
}

/// Default host with unconstrained buffer growth and no object support.
struct NoHost;

impl PlainHost for NoHost {}

/// Encoding state passed to [`PlainHost::encode_object`] so a VM host can
/// emit object syntax, keys, and child values without borrow conflicts.
#[derive(Debug)]
pub struct PlainEncoder<'b> {
    buf: &'b mut ZStrBuilder,
    flags: i64,
    max_depth: i64,
    precision: i64,
}

/// Appends the JSON of `value` to `buf` without object or memory-limit hooks.
/// `false` means the value or flags are not ones this encoder answers (or the
/// encoding is an error): `buf` is then unspecified and the full encoder must
/// be used. Every string it passes is marked as valid UTF-8, which it has
/// proved.
pub fn encode_plain(
    buf: &mut ZStrBuilder,
    value: &Value,
    flags: i64,
    depth: i64,
    precision: i64,
) -> bool {
    let mut host = NoHost;
    encode_plain_with(buf, value, flags, depth, precision, &mut host)
}

/// Appends the JSON of `value` to `buf` using static-dispatch `host` hooks
/// for `memory_limit`-checked buffer growth and plain acyclic objects.
/// `false` means the caller must fall back to the full framed encoder.
pub fn encode_plain_with<H: PlainHost>(
    buf: &mut ZStrBuilder,
    value: &Value,
    flags: i64,
    depth: i64,
    precision: i64,
    host: &mut H,
) -> bool {
    if flags & !PLAIN_FLAGS != 0 {
        return false;
    }
    let mut enc = PlainEncoder {
        buf,
        flags,
        max_depth: depth,
        precision,
    };
    enc.encode_value(host, value, 0)
}

impl PlainEncoder<'_> {
    /// Active encode flags.
    #[inline]
    #[must_use]
    pub fn flags(&self) -> i64 {
        self.flags
    }

    /// Maximum allowed nesting depth.
    #[inline]
    #[must_use]
    pub fn max_depth(&self) -> i64 {
        self.max_depth
    }

    #[inline(always)]
    #[allow(clippy::inline_always)]
    fn reserve<H: PlainHost>(&mut self, host: &mut H, additional: usize) -> bool {
        if additional <= self.buf.capacity() - self.buf.len() {
            return true;
        }
        host.reserve(self.buf, additional)
    }

    /// Appends one byte after checking capacity via `host`.
    #[inline]
    pub fn push_byte<H: PlainHost>(&mut self, host: &mut H, b: u8) -> bool {
        if !self.reserve(host, 1) {
            return false;
        }
        self.buf.push(b);
        true
    }

    /// Appends a slice after checking capacity via `host`.
    #[inline]
    pub fn push_bytes<H: PlainHost>(&mut self, host: &mut H, bytes: &[u8]) -> bool {
        if !self.reserve(host, bytes.len()) {
            return false;
        }
        self.buf.push_bytes(bytes);
        true
    }

    /// Encodes a string object property key.
    #[inline]
    pub fn encode_key_str<H: PlainHost>(&mut self, host: &mut H, key: &ZStr) -> bool {
        self.string(host, key, self.flags)
    }

    /// Encodes an integer object property key as a JSON string (`"123"`).
    #[inline]
    pub fn encode_key_int<H: PlainHost>(&mut self, host: &mut H, i: i64) -> bool {
        let mut digits = [0u8; LONG_MAX_LEN];
        let ds = format_long(i, &mut digits);
        if !self.reserve(host, ds.len() + 2) {
            return false;
        }
        self.buf.push(b'"');
        self.buf.push_bytes(ds);
        self.buf.push(b'"');
        true
    }

    /// Encodes `v` at current container nesting depth `level`.
    pub fn encode_value<H: PlainHost>(&mut self, host: &mut H, v: &Value, level: i64) -> bool {
        match v.kind() {
            Kind::Int(i) => self.long(host, *i),
            Kind::Str(s) => self.string(host, s, self.flags),
            Kind::Array(a) => self.array(host, a, level + 1),
            Kind::Object(o) => {
                let next = level + 1;
                if next > self.max_depth || next > MAX_LEVEL_I64 {
                    return false;
                }
                host.encode_object(self, o, next)
            }
            Kind::Null => self.push_bytes(host, b"null"),
            Kind::Bool(true) => self.push_bytes(host, b"true"),
            Kind::Bool(false) => self.push_bytes(host, b"false"),
            Kind::Float(d) if d.is_finite() => {
                with_formatted_double(*d, self.precision, self.flags, |bytes| {
                    self.push_bytes(host, bytes)
                })
            }
            _ => false,
        }
    }

    #[inline]
    fn long<H: PlainHost>(&mut self, host: &mut H, i: i64) -> bool {
        let mut digits = [0u8; LONG_MAX_LEN];
        self.push_bytes(host, format_long(i, &mut digits))
    }

    fn array<H: PlainHost>(&mut self, host: &mut H, a: &ZArray, level: i64) -> bool {
        // An array deeper than `$depth` fails (`JSON_ERROR_DEPTH`).
        if level > self.max_depth || level > MAX_LEVEL_I64 {
            return false;
        }
        let as_object = self.flags & FORCE_OBJECT != 0 || !a.is_list();
        if a.is_empty() {
            return self.push_bytes(host, if as_object { b"{}" } else { b"[]" });
        }
        if !self.push_byte(host, if as_object { b'{' } else { b'[' }) {
            return false;
        }
        let mut first = true;
        if as_object {
            for (key, data) in a {
                if !std::mem::take(&mut first) && !self.push_byte(host, b',') {
                    return false;
                }
                match key.kind() {
                    KeyRef::Str(k) => {
                        if !self.string(host, k, self.flags) || !self.push_byte(host, b':') {
                            return false;
                        }
                    }
                    KeyRef::Int(i) => {
                        let mut digits = [0u8; LONG_MAX_LEN];
                        let ds = format_long(*i, &mut digits);
                        if !self.reserve(host, ds.len() + 3) {
                            return false;
                        }
                        self.buf.push(b'"');
                        self.buf.push_bytes(ds);
                        self.buf.push_bytes(b"\":");
                    }
                }
                if !self.encode_value(host, data, level) {
                    return false;
                }
            }
        } else {
            for data in a.values() {
                if !std::mem::take(&mut first) && !self.push_byte(host, b',') {
                    return false;
                }
                if !self.encode_value(host, data, level) {
                    return false;
                }
            }
        }
        self.push_byte(host, if as_object { b'}' } else { b']' })
    }

    /// `php_json_escape_string` for valid UTF-8 (any invalid sequence is
    /// an error: `false`).
    #[allow(clippy::too_many_lines)]
    fn string<H: PlainHost>(&mut self, host: &mut H, z: &ZStr, options: i64) -> bool {
        let s = z.as_bytes();
        if s.is_empty() {
            return self.push_bytes(host, b"\"\"");
        }
        // Only check `z.is_valid_utf8()` up front when `UNESCAPED_UNICODE` can
        // take the UTF-8 SIMD fast path; otherwise every byte >= 0x80 must be
        // escaped regardless.
        let valid_utf8 = options & UNESCAPED_UNICODE != 0 && z.is_valid_utf8();
        let mode = select_scan_mode(options, valid_utf8);
        let first = scan_unescaped(mode, s, 0);
        if first == s.len() {
            // Pure clean run: one reservation, copy straight into `ZStrBuilder`.
            let Some(need) = s.len().checked_add(2) else {
                return false;
            };
            if !self.reserve(host, need) {
                return false;
            }
            self.buf.push(b'"');
            self.buf.push_bytes(s);
            self.buf.push(b'"');
            // When `!valid_utf8`, `mode` traps every byte >= 0x80, so
            // `first == s.len()` proves pure ASCII (valid UTF-8).
            if !valid_utf8 {
                z.mark_valid_utf8();
            }
            return true;
        }
        if s.len() >= EXACT_RESERVE_MIN {
            let Some(exact) = escaped_len(s, options, valid_utf8) else {
                return false;
            };
            if exact > self.buf.capacity() - self.buf.len() && !host.reserve_exact(self.buf, exact)
            {
                return false;
            }
        } else {
            let Some(need) = s.len().checked_add(2) else {
                return false;
            };
            if !self.reserve(host, need) {
                return false;
            }
        }
        self.buf.push(b'"');
        let mut pos = first;
        if pos > 0 {
            self.buf.push_bytes(&s[..pos]);
        }
        loop {
            let us = s[pos];
            if us >= 0x80 {
                let (cp, n) = next_utf8_char(&s[pos..]);
                let Some(mut cp) = cp else { return false };
                if options & UNESCAPED_UNICODE != 0
                    && (options & UNESCAPED_LINE_TERMINATORS != 0
                        || !(0x2028..=0x2029).contains(&cp))
                {
                    if !self.push_bytes(host, &s[pos..pos + n]) {
                        return false;
                    }
                } else {
                    if cp >= 0x10000 {
                        cp -= 0x10000;
                        if !self.push_bytes(host, &u_escape(0xD800 | (cp >> 10))) {
                            return false;
                        }
                        cp = 0xDC00 | (cp & 0x3FF);
                    }
                    if !self.push_bytes(host, &u_escape(cp)) {
                        return false;
                    }
                }
                pos += n;
            } else {
                pos += 1;
                let ok = match us {
                    b'"' if options & HEX_QUOT != 0 => self.push_bytes(host, b"\\u0022"),
                    b'"' => self.push_bytes(host, b"\\\""),
                    b'\\' => self.push_bytes(host, b"\\\\"),
                    b'/' if options & UNESCAPED_SLASHES != 0 => self.push_byte(host, b'/'),
                    b'/' => self.push_bytes(host, b"\\/"),
                    0x08 => self.push_bytes(host, b"\\b"),
                    0x0C => self.push_bytes(host, b"\\f"),
                    b'\n' => self.push_bytes(host, b"\\n"),
                    b'\r' => self.push_bytes(host, b"\\r"),
                    b'\t' => self.push_bytes(host, b"\\t"),
                    b'<' if options & HEX_TAG != 0 => self.push_bytes(host, b"\\u003C"),
                    b'>' if options & HEX_TAG != 0 => self.push_bytes(host, b"\\u003E"),
                    b'&' if options & HEX_AMP != 0 => self.push_bytes(host, b"\\u0026"),
                    39 if options & HEX_APOS != 0 => self.push_bytes(host, b"\\u0027"),
                    b'<' | b'>' | b'&' | 39 => self.push_byte(host, us),
                    _ => self.push_bytes(host, &u_escape(u32::from(us))),
                };
                if !ok {
                    return false;
                }
            }
            if pos >= s.len() {
                break;
            }
            let next = scan_unescaped(mode, s, pos);
            if next > pos {
                if !self.push_bytes(host, &s[pos..next]) {
                    return false;
                }
                pos = next;
                if pos >= s.len() {
                    break;
                }
            }
        }
        if !self.push_byte(host, b'"') {
            return false;
        }
        if !valid_utf8 {
            z.mark_valid_utf8();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flags::{DEFAULT_DEPTH, NUMERIC_CHECK, PARTIAL_OUTPUT_ON_ERROR, PRETTY_PRINT};
    use crate::test_host::{Kind as TestObjKind, TestHost, TestObject};
    use php_runtime::{ArrayKey, CollectingContext, PhpRef};

    fn array_of(entries: Vec<(ArrayKey, Value)>) -> Value {
        Value::Array(ZArray::from_pairs(entries))
    }

    fn s(text: &str) -> Value {
        Value::Str(ZStr::from(text))
    }

    /// What the full encoder says (`None` for an error).
    fn full(v: &Value, flags: i64, depth: i64) -> Option<Vec<u8>> {
        crate::encode::encode(v, flags, depth, &mut CollectingContext::new()).ok()
    }

    fn plain(v: &Value, flags: i64, depth: i64) -> Option<Vec<u8>> {
        let mut buf = ZStrBuilder::with_capacity(estimate_capacity(v));
        encode_plain(&mut buf, v, flags, depth, -1).then(|| buf.as_bytes().to_vec())
    }

    #[test]
    fn matches_the_full_encoder() {
        let nested = array_of(vec![
            (ArrayKey::Str(ZStr::from("a")), Value::Int(1)),
            (
                ArrayKey::Str(ZStr::from("b")),
                array_of(vec![
                    (ArrayKey::Int(0), Value::Int(2)),
                    (ArrayKey::Int(1), Value::Float(2.5)),
                ]),
            ),
            (ArrayKey::Str(ZStr::from("c")), s("hello")),
            (ArrayKey::Int(7), Value::Null),
            (ArrayKey::Str(ZStr::from("")), Value::Bool(true)),
        ]);
        let strings = [
            "",
            "plain",
            "plain ascii longer than 32 bytes for SSE2 and SWAR paths",
            "a/b/c/d/e/f/g/h/i/j/k/l/m/n/o/p/q/r/s",
            "q\"uote\\ and more text past 16-byte SIMD lane boundary",
            "tab\tnl\n\r\u{8}\u{c}\u{1}",
            "<a href='x'>&</a>",
            "caf\u{e9} and \u{20AC} euro sign past sixteen bytes",
            "prefix0123456789\u{2028}mid0123456789\u{2029}suffix",
            "\u{1F600}\u{1F601}\u{1F602}\u{1F603}\u{1F604}",
            "\u{7f}",
        ];
        let mut values = vec![
            nested,
            Value::empty_array(),
            Value::Int(i64::MIN),
            Value::Float(0.1),
            Value::Float(3.0),
            Value::Float(-0.0),
            Value::Float(1e20),
            Value::Float(1e-5),
        ];
        values.extend(strings.iter().map(|t| s(t)));
        let mut flags = vec![0, FORCE_OBJECT, PLAIN_FLAGS, THROW_ON_ERROR];
        flags.extend([
            HEX_TAG | HEX_AMP | HEX_APOS | HEX_QUOT,
            HEX_QUOT,
            HEX_QUOT | UNESCAPED_SLASHES,
            UNESCAPED_SLASHES,
            UNESCAPED_SLASHES | UNESCAPED_UNICODE,
            UNESCAPED_UNICODE,
            UNESCAPED_UNICODE | UNESCAPED_LINE_TERMINATORS,
            UNESCAPED_UNICODE | UNESCAPED_SLASHES | UNESCAPED_LINE_TERMINATORS,
            PRESERVE_ZERO_FRACTION,
        ]);
        for v in &values {
            for &f in &flags {
                assert_eq!(
                    plain(v, f, DEFAULT_DEPTH),
                    full(v, f, DEFAULT_DEPTH),
                    "flags={f:#x}"
                );
            }
        }
    }

    #[test]
    fn declines_what_it_does_not_answer() {
        let bad_utf8 = Value::Str(ZStr::new(b"0123456789abcdef\xfftail"));
        assert_eq!(plain(&bad_utf8, 0, 512), None);
        assert!(!bad_utf8.as_str().expect("str").is_valid_utf8());
        assert_eq!(plain(&Value::Float(f64::NAN), 0, 512), None);
        assert_eq!(plain(&Value::Float(f64::INFINITY), 0, 512), None);
        assert_eq!(plain(&s("x"), PRETTY_PRINT, 512), None);
        assert_eq!(plain(&s("1"), NUMERIC_CHECK, 512), None);
        assert_eq!(plain(&s("x"), PARTIAL_OUTPUT_ON_ERROR, 512), None);
        let r = Value::Reference(PhpRef::new(Value::Int(1)));
        assert_eq!(plain(&r, 0, 512), None);
        // Nested deeper than $depth is the full encoder's error.
        let deep = array_of(vec![(ArrayKey::Int(0), Value::empty_array())]);
        assert_eq!(plain(&deep, 0, 1), None);
        assert_eq!(plain(&deep, 0, 2), Some(b"[[]]".to_vec()));
        // Depth 0 declines even an empty array.
        assert_eq!(plain(&Value::empty_array(), 0, 0), None);
    }

    #[test]
    fn marks_valid_utf8_on_ascii_and_multibyte_strings() {
        let ascii = ZStr::new(b"clean ascii string over sixteen bytes long");
        assert!(!ascii.is_valid_utf8());
        let mut buf = ZStrBuilder::new();
        assert!(encode_plain(
            &mut buf,
            &Value::Str(ascii.clone()),
            0,
            512,
            -1
        ));
        assert!(ascii.is_valid_utf8());

        let utf8 = ZStr::new("caf\u{e9} and more text".as_bytes());
        assert!(!utf8.is_valid_utf8());
        let mut buf = ZStrBuilder::new();
        assert!(encode_plain(
            &mut buf,
            &Value::Str(utf8.clone()),
            0,
            512,
            -1
        ));
        assert!(utf8.is_valid_utf8());

        // Pre-marked valid UTF-8 with UNESCAPED_UNICODE must still escape U+2028/U+2029.
        let lt = ZStr::from("0123456789abcdef\u{2028}mid\u{2029}end");
        lt.mark_valid_utf8();
        assert_eq!(
            plain(&Value::Str(lt.clone()), UNESCAPED_UNICODE, 512),
            Some(br#""0123456789abcdef\u2028mid\u2029end""#.to_vec())
        );
        assert_eq!(
            plain(
                &Value::Str(lt),
                UNESCAPED_UNICODE | UNESCAPED_LINE_TERMINATORS,
                512
            ),
            Some(
                "\"0123456789abcdef\u{2028}mid\u{2029}end\""
                    .as_bytes()
                    .to_vec()
            )
        );
    }

    #[test]
    fn encodes_payloads_larger_than_16_kib() {
        // 32 KiB clean ASCII string.
        let big_ascii = Value::Str(ZStr::from("a".repeat(32 * 1024)));
        assert_eq!(
            plain(&big_ascii, 0, DEFAULT_DEPTH),
            full(&big_ascii, 0, DEFAULT_DEPTH)
        );
        // ~45 KiB array of strings and ints (well above the old 16 KiB cap).
        let big_arr = Value::Array(ZArray::from_values(
            (0..3000)
                .map(|i| {
                    if i % 2 == 0 {
                        Value::Int(i)
                    } else {
                        Value::Str(ZStr::from(format!("item/{i}/\"quoted\"")))
                    }
                })
                .collect::<Vec<_>>(),
        ));
        let got = plain(&big_arr, THROW_ON_ERROR, DEFAULT_DEPTH).expect("plain >16KiB");
        assert!(got.len() > 32 * 1024);
        assert_eq!(Some(got), full(&big_arr, THROW_ON_ERROR, DEFAULT_DEPTH));

        // > 256 KiB escaped string exercises `EXACT_RESERVE_MIN` exact-length preallocation.
        let huge_escaped = Value::Str(ZStr::from("ab\"c/".repeat(60_000)));
        assert_eq!(
            plain(&huge_escaped, 0, DEFAULT_DEPTH),
            full(&huge_escaped, 0, DEFAULT_DEPTH)
        );
        // > 256 KiB string with invalid UTF-8 at the end cleanly bails.
        let mut bad_huge = vec![b'x'; 260 * 1024];
        bad_huge.push(b'"');
        bad_huge.push(0xFF);
        assert_eq!(
            plain(&Value::Str(ZStr::new(&bad_huge)), 0, DEFAULT_DEPTH),
            None
        );
    }

    #[test]
    fn reserve_limit_in_plain_host_bails_cleanly() {
        struct BudgetHost {
            limit: usize,
        }
        impl PlainHost for BudgetHost {
            fn reserve(&mut self, buf: &mut ZStrBuilder, additional: usize) -> bool {
                if buf.len().saturating_add(additional) > self.limit {
                    return false;
                }
                buf.reserve(additional);
                true
            }
            fn reserve_exact(&mut self, buf: &mut ZStrBuilder, exact: usize) -> bool {
                if buf.len().saturating_add(exact) > self.limit {
                    return false;
                }
                buf.reserve_exact(exact);
                true
            }
        }
        let val = Value::Str(ZStr::from("a".repeat(200)));
        let mut buf = ZStrBuilder::new();
        let mut tight = BudgetHost { limit: 64 };
        assert!(!encode_plain_with(&mut buf, &val, 0, 512, -1, &mut tight));
        let mut roomy = BudgetHost { limit: 512 };
        let mut buf2 = ZStrBuilder::new();
        assert!(encode_plain_with(&mut buf2, &val, 0, 512, -1, &mut roomy));
        assert_eq!(buf2.len(), 202);
    }

    struct ObjPlainHost {
        open: [usize; MAX_LEVEL],
        open_len: usize,
    }

    impl PlainHost for ObjPlainHost {
        fn encode_object(&mut self, enc: &mut PlainEncoder<'_>, obj: &Obj, level: i64) -> bool {
            let Some(t) = obj.downcast_ref::<TestObject>() else {
                return false;
            };
            if !matches!(t.kind, TestObjKind::Plain) {
                return false;
            }
            let addr = obj.addr();
            if self.open_len >= self.open.len() || self.open[..self.open_len].contains(&addr) {
                return false;
            }
            let idx = self.open_len;
            self.open[idx] = addr;
            self.open_len = idx + 1;
            let ok = {
                let props = t.props.borrow();
                let mut ok = enc.push_byte(self, b'{');
                if ok {
                    let mut first = true;
                    for (k, v) in props.iter() {
                        match k.kind() {
                            KeyRef::Str(ks) => {
                                if ks.as_bytes().first() == Some(&0) {
                                    continue;
                                }
                                if !first && !enc.push_byte(self, b',') {
                                    ok = false;
                                    break;
                                }
                                first = false;
                                if !enc.encode_key_str(self, ks) {
                                    ok = false;
                                    break;
                                }
                            }
                            KeyRef::Int(i) => {
                                if !first && !enc.push_byte(self, b',') {
                                    ok = false;
                                    break;
                                }
                                first = false;
                                if !enc.encode_key_int(self, *i) {
                                    ok = false;
                                    break;
                                }
                            }
                        }
                        if !enc.push_byte(self, b':') || !enc.encode_value(self, v, level) {
                            ok = false;
                            break;
                        }
                    }
                    ok = ok && enc.push_byte(self, b'}');
                }
                ok
            };
            self.open_len = idx;
            ok
        }
    }

    #[test]
    fn plain_host_encodes_acyclic_objects_and_bails_on_cycles() {
        let mut th = TestHost::new();
        let inner = th.object(
            "stdClass",
            TestObjKind::Plain,
            &[(b"x", Value::Int(1)), (b"\0priv", Value::Int(99))],
        );
        let outer = th.object(
            "stdClass",
            TestObjKind::Plain,
            &[
                (b"a", inner.clone()),
                (b"b", inner),
                (b"s", Value::from("hi")),
            ],
        );
        let mut buf = ZStrBuilder::new();
        let mut ph = ObjPlainHost {
            open: [0; MAX_LEVEL],
            open_len: 0,
        };
        assert!(encode_plain_with(&mut buf, &outer, 0, 512, -1, &mut ph));
        assert_eq!(buf.as_bytes(), br#"{"a":{"x":1},"b":{"x":1},"s":"hi"}"#);
        assert_eq!(ph.open_len, 0);

        // Self-cycle bails cleanly.
        let cyc = th.object("stdClass", TestObjKind::Plain, &[]);
        TestHost::set_prop(&cyc, b"self", cyc.clone());
        let mut buf2 = ZStrBuilder::new();
        assert!(!encode_plain_with(&mut buf2, &cyc, 0, 512, -1, &mut ph));
        assert_eq!(ph.open_len, 0);
        TestHost::set_prop(&cyc, b"self", Value::Null);
    }

    #[test]
    fn float_precisions_match_full_encoder() {
        for prec in [-1, 0, 1, 2, 14, 17, 20, 100] {
            for d in [0.0, -0.0, 1.0, 1.5, 0.1, 1e20, 1e-5, -1.25e-10] {
                for flags in [0, PRESERVE_ZERO_FRACTION, THROW_ON_ERROR] {
                    let v = Value::Float(d);
                    let mut buf = ZStrBuilder::new();
                    assert!(encode_plain(&mut buf, &v, flags, DEFAULT_DEPTH, prec));
                    let mut host = TestHost::new();
                    host.serialize_precision = Some(prec);
                    let want = crate::encode::encode(&v, flags, DEFAULT_DEPTH, &mut host)
                        .expect("full encode");
                    assert_eq!(
                        buf.as_bytes(),
                        want.as_slice(),
                        "d={d} prec={prec} flags={flags:#x}"
                    );
                }
            }
        }
    }
}
