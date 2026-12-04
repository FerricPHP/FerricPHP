// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A host-free `json_encode()` of plain values: a port of the same
//! `ext/json/json_encoder.c` (`php_json_encode_zval`,
//! `php_json_escape_string`) as [`crate::encode`], for values that hold only
//! `null`, booleans, integers, finite floats, strings and arrays of these,
//! under flags that cannot make the encoding fail or print differently
//! (no pretty print, numeric check, partial output or invalid-UTF-8 flags).
//!
//! Such a value can reach nothing the host serves (no object, no
//! reference, so no recursion and no user code), and the output is a pure
//! function of it. The encoder answers `false` for anything else, any
//! error (invalid UTF-8, depth) and any large output; the caller then runs
//! the full encoder, which reports the error or accounts for the memory.

use crate::encode::{format_double, needs_escape, next_utf8_char};
use crate::flags::{
    FORCE_OBJECT, HEX_AMP, HEX_APOS, HEX_QUOT, HEX_TAG, NUMERIC_CHECK, PRESERVE_ZERO_FRACTION,
    UNESCAPED_LINE_TERMINATORS, UNESCAPED_SLASHES, UNESCAPED_UNICODE,
};
use php_runtime::string::{format_long, ZStrBuilder, LONG_MAX_LEN};
use php_runtime::{KeyRef, Kind};
use php_runtime::{Value, ZArray, ZStr};

/// The flags [`encode_plain`] answers.
pub const PLAIN_FLAGS: i64 = HEX_TAG
    | HEX_AMP
    | HEX_APOS
    | HEX_QUOT
    | FORCE_OBJECT
    | UNESCAPED_SLASHES
    | UNESCAPED_UNICODE
    | PRESERVE_ZERO_FRACTION
    | UNESCAPED_LINE_TERMINATORS;

/// The deepest nesting answered (deeper is the full encoder's, with its
/// stack-limit check).
const MAX_LEVEL: i64 = 64;

/// The longest output answered: larger ones go through the full encoder,
/// which checks `memory_limit` as the buffer grows.
const MAX_OUTPUT: usize = 16 * 1024;

struct Plain<'b> {
    buf: &'b mut ZStrBuilder,
    flags: i64,
    max_depth: i64,
    precision: i64,
}

/// Appends the JSON of `value` to `buf`. `false` means the value or flags
/// are not ones this encoder answers (or the encoding is an error):
/// `buf` is then unspecified and the full encoder must be used. Every
/// string it passes is marked as valid UTF-8, which it has proved.
pub fn encode_plain(
    buf: &mut ZStrBuilder,
    value: &Value,
    flags: i64,
    depth: i64,
    precision: i64,
) -> bool {
    if flags & !PLAIN_FLAGS != 0 {
        return false;
    }
    let mut e = Plain {
        buf,
        flags,
        max_depth: depth,
        precision,
    };
    e.value(value, 0)
}

impl Plain<'_> {
    fn value(&mut self, v: &Value, level: i64) -> bool {
        match v.kind() {
            Kind::Int(i) => self.long(*i),
            Kind::Str(s) => return self.string(s, self.flags),
            Kind::Array(a) => return self.array(a, level + 1),
            Kind::Null => self.buf.push_bytes(b"null"),
            Kind::Bool(true) => self.buf.push_bytes(b"true"),
            Kind::Bool(false) => self.buf.push_bytes(b"false"),
            Kind::Float(d) if d.is_finite() => {
                let s = format_double(*d, self.precision, self.flags);
                self.buf.push_bytes(s.as_bytes());
            }
            _ => return false,
        }
        true
    }

    #[inline]
    fn long(&mut self, i: i64) {
        let mut digits = [0u8; LONG_MAX_LEN];
        self.buf.push_bytes(format_long(i, &mut digits));
    }

    fn array(&mut self, a: &ZArray, level: i64) -> bool {
        // An array deeper than `$depth` fails (`JSON_ERROR_DEPTH`).
        if level > self.max_depth || level > MAX_LEVEL {
            return false;
        }
        let as_object = self.flags & FORCE_OBJECT != 0 || !a.is_list();
        if a.is_empty() {
            self.buf.push_bytes(if as_object { b"{}" } else { b"[]" });
            return true;
        }
        self.buf.push(if as_object { b'{' } else { b'[' });
        let mut first = true;
        if as_object {
            for (key, data) in a {
                if !std::mem::take(&mut first) {
                    self.buf.push(b',');
                }
                match key.kind() {
                    KeyRef::Str(k) => {
                        if !self.string(k, self.flags & !NUMERIC_CHECK) {
                            return false;
                        }
                    }
                    KeyRef::Int(i) => {
                        self.buf.push(b'"');
                        self.long(*i);
                        self.buf.push(b'"');
                    }
                }
                self.buf.push(b':');
                if !self.value(data, level) || self.buf.len() > MAX_OUTPUT {
                    return false;
                }
            }
        } else {
            for data in a.values() {
                if !std::mem::take(&mut first) {
                    self.buf.push(b',');
                }
                if !self.value(data, level) || self.buf.len() > MAX_OUTPUT {
                    return false;
                }
            }
        }
        self.buf.push(if as_object { b'}' } else { b']' });
        true
    }

    /// `php_json_escape_string` for valid UTF-8 (any invalid sequence is
    /// an error: `false`).
    fn string(&mut self, z: &ZStr, options: i64) -> bool {
        let s = z.as_bytes();
        if s.is_empty() {
            self.buf.push_bytes(b"\"\"");
            return true;
        }
        if s.len() > MAX_OUTPUT {
            return false;
        }
        let buf = &mut *self.buf;
        buf.push(b'"');
        let mut pos = 0;
        while pos < s.len() {
            let run = s[pos..]
                .iter()
                .position(|&b| needs_escape(b))
                .unwrap_or(s.len() - pos);
            buf.push_bytes(&s[pos..pos + run]);
            pos += run;
            let Some(&us) = s.get(pos) else { break };
            if us >= 0x80 {
                let (cp, n) = next_utf8_char(&s[pos..]);
                let Some(mut cp) = cp else { return false };
                if options & UNESCAPED_UNICODE != 0
                    && (options & UNESCAPED_LINE_TERMINATORS != 0
                        || !(0x2028..=0x2029).contains(&cp))
                {
                    buf.push_bytes(&s[pos..pos + n]);
                } else {
                    if cp >= 0x10000 {
                        cp -= 0x10000;
                        u_escape(buf, 0xD800 | (cp >> 10));
                        cp = 0xDC00 | (cp & 0x3FF);
                    }
                    u_escape(buf, cp);
                }
                pos += n;
                continue;
            }
            pos += 1;
            match us {
                b'"' if options & HEX_QUOT != 0 => buf.push_bytes(b"\\u0022"),
                b'"' => buf.push_bytes(b"\\\""),
                b'\\' => buf.push_bytes(b"\\\\"),
                b'/' if options & UNESCAPED_SLASHES != 0 => buf.push(b'/'),
                b'/' => buf.push_bytes(b"\\/"),
                0x08 => buf.push_bytes(b"\\b"),
                0x0C => buf.push_bytes(b"\\f"),
                b'\n' => buf.push_bytes(b"\\n"),
                b'\r' => buf.push_bytes(b"\\r"),
                b'\t' => buf.push_bytes(b"\\t"),
                b'<' if options & HEX_TAG != 0 => buf.push_bytes(b"\\u003C"),
                b'>' if options & HEX_TAG != 0 => buf.push_bytes(b"\\u003E"),
                b'&' if options & HEX_AMP != 0 => buf.push_bytes(b"\\u0026"),
                39 if options & HEX_APOS != 0 => buf.push_bytes(b"\\u0027"),
                b'<' | b'>' | b'&' | 39 => buf.push(us),
                _ => u_escape(buf, u32::from(us)),
            }
        }
        buf.push(b'"');
        z.mark_valid_utf8();
        true
    }
}

/// Appends `\uXXXX` with lowercase hex digits.
fn u_escape(buf: &mut ZStrBuilder, us: u32) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    buf.push_bytes(&[
        b'\\',
        b'u',
        HEX[((us >> 12) & 0xF) as usize],
        HEX[((us >> 8) & 0xF) as usize],
        HEX[((us >> 4) & 0xF) as usize],
        HEX[(us & 0xF) as usize],
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flags::DEFAULT_DEPTH;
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
        let mut buf = ZStrBuilder::new();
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
            "a/b",
            "q\"uote\\",
            "tab\tnl\n\r\u{8}\u{c}\u{1}",
            "<a href='x'>&</a>",
            "caf\u{e9}",
            "\u{2028}\u{2029}",
            "\u{1F600}",
            "\u{7f}",
        ];
        let mut values = vec![
            nested,
            Value::empty_array(),
            Value::Int(i64::MIN),
            Value::Float(0.1),
            Value::Float(3.0),
            Value::Float(-0.0),
        ];
        values.extend(strings.iter().map(|t| s(t)));
        let mut flags = vec![0, FORCE_OBJECT, PLAIN_FLAGS];
        flags.extend([
            HEX_TAG | HEX_AMP | HEX_APOS | HEX_QUOT,
            UNESCAPED_SLASHES | UNESCAPED_UNICODE,
            UNESCAPED_UNICODE | UNESCAPED_LINE_TERMINATORS,
            PRESERVE_ZERO_FRACTION,
        ]);
        for v in &values {
            for &f in &flags {
                assert_eq!(plain(v, f, DEFAULT_DEPTH), full(v, f, DEFAULT_DEPTH));
            }
        }
    }

    #[test]
    fn declines_what_it_does_not_answer() {
        let bad_utf8 = Value::Str(ZStr::from(&b"\xff"[..]));
        assert_eq!(plain(&bad_utf8, 0, 512), None);
        assert_eq!(plain(&Value::Float(f64::NAN), 0, 512), None);
        assert_eq!(plain(&s("x"), crate::flags::PRETTY_PRINT, 512), None);
        assert_eq!(plain(&s("1"), NUMERIC_CHECK, 512), None);
        let r = Value::Reference(PhpRef::new(Value::Int(1)));
        assert_eq!(plain(&r, 0, 512), None);
        // Nested deeper than $depth is the full encoder's error.
        let deep = array_of(vec![(ArrayKey::Int(0), Value::empty_array())]);
        assert_eq!(plain(&deep, 0, 1), None);
        assert_eq!(plain(&deep, 0, 2), Some(b"[[]]".to_vec()));
    }

    #[test]
    fn marks_the_strings_it_passes() {
        let z = ZStr::from("caf\u{e9} and more text");
        let mut buf = ZStrBuilder::new();
        assert!(encode_plain(&mut buf, &Value::Str(z.clone()), 0, 512, -1));
        assert!(z.is_valid_utf8());
    }
}
