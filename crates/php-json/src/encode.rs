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
use php_runtime::{Obj, RtResult, Value, ZArray};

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

/// Fast escape table when `HEX_TAG | HEX_AMP | HEX_APOS == 0` and
/// `UNESCAPED_SLASHES == 0`: only controls (`< 0x20`), `"`, `\`, `/`, `>= 0x80`.
static ESC_PLAIN: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = i < 0x20
            || i >= 0x80
            || i == b'"' as usize
            || i == b'\\' as usize
            || i == b'/' as usize;
        i += 1;
    }
    t
};

/// Fast escape table when `HEX_TAG | HEX_AMP | HEX_APOS == 0` and
/// `UNESCAPED_SLASHES != 0`: only controls (`< 0x20`), `"`, `\`, `>= 0x80`.
static ESC_PLAIN_NO_SLASH: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = i < 0x20 || i >= 0x80 || i == b'"' as usize || i == b'\\' as usize;
        i += 1;
    }
    t
};

/// Fast escape table for already-validated UTF-8 strings with
/// `UNESCAPED_UNICODE` and `HEX_TAG | HEX_AMP | HEX_APOS == 0` and
/// `UNESCAPED_SLASHES != 0`: only controls, `"`, `\`, and `0xE2` (which can
/// start U+2028/U+2029 unless `UNESCAPED_LINE_TERMINATORS` is set).
static ESC_UTF8_NO_SLASH: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = i < 0x20 || i == b'"' as usize || i == b'\\' as usize || i == 0xE2;
        i += 1;
    }
    t
};

/// Fast escape table for already-validated UTF-8 strings with
/// `UNESCAPED_UNICODE` and `HEX_TAG | HEX_AMP | HEX_APOS == 0` and
/// `UNESCAPED_SLASHES == 0`: controls, `"`, `\`, `/`, and `0xE2`.
static ESC_UTF8_SLASH: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = i < 0x20
            || i == b'"' as usize
            || i == b'\\' as usize
            || i == b'/' as usize
            || i == 0xE2;
        i += 1;
    }
    t
};

#[inline(always)]
fn select_esc_table(options: i64, valid_utf8: bool) -> &'static [bool; 256] {
    if options & (HEX_TAG | HEX_AMP | HEX_APOS) == 0 {
        if options & UNESCAPED_SLASHES != 0 {
            if valid_utf8 && options & UNESCAPED_UNICODE != 0 {
                &ESC_UTF8_NO_SLASH
            } else {
                &ESC_PLAIN_NO_SLASH
            }
        } else if valid_utf8 && options & UNESCAPED_UNICODE != 0 {
            &ESC_UTF8_SLASH
        } else {
            &ESC_PLAIN
        }
    } else {
        &NEEDS_ESCAPE
    }
}

#[inline(always)]
pub(crate) fn needs_escape(b: u8) -> bool {
    NEEDS_ESCAPE[usize::from(b)]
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
fn u_escape(us: u32) -> [u8; 6] {
    let mut out = *b"\\u0000";
    for (index, shift) in [12, 8, 4, 0].into_iter().enumerate() {
        out[index + 2] = HEX_DIGITS[((us >> shift) & 0xF) as usize];
    }
    out
}

/// Formats a double like `php_json_encode_double` (`zend_gcvt` with
/// `serialize_precision`, lowercase `e`, optional `.0`).
pub(crate) fn format_double(d: f64, precision: i64, options: i64) -> String {
    // `(int) PG(serialize_precision)`, as php-src passes it.
    let p = php_runtime::float::precision_digits(precision);
    let mut s = zend_gcvt(d, p, b'.', b'e');
    if options & PRESERVE_ZERO_FRACTION != 0 && !s.contains('.') {
        s.push_str(".0");
    }
    s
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
}

/// `zend_result`-like outcome of the encoding functions: `Ok(true)` is
/// `SUCCESS`, `Ok(false)` is `FAILURE`; `Err` is a thrown exception.
type Step = RtResult<bool>;

impl<'h> Encoder<'h> {
    /// `php_json_encode_init` with `encoder.max_depth = max_depth`.
    pub(crate) fn new(host: &'h mut dyn JsonHost, max_depth: i64) -> Self {
        let precision = host.serialize_precision();
        Encoder {
            host,
            depth: 0,
            max_depth,
            error: ErrorCode::None,
            nesting: 0,
            precision,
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
        self.host.json_reserve(buf, additional)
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
        if self.host.json_oom_pending() {
            return Ok(false);
        }
        match val.kind() {
            Kind::Undef | Kind::Null => self.append_output(buf, b"null")?,
            Kind::Bool(true) => self.append_output(buf, b"true")?,
            Kind::Bool(false) => self.append_output(buf, b"false")?,
            Kind::Int(i) => self.append_long(buf, *i)?,
            Kind::Float(d) => {
                if d.is_finite() {
                    self.append_output(buf, format_double(*d, self.precision, options).as_bytes())?;
                } else {
                    self.error = ErrorCode::InfOrNan;
                    self.push_output(buf, b'0')?;
                }
            }
            Kind::Str(s) => {
                return self.escape_string_with(buf, s.as_bytes(), options, s.is_valid_utf8())
            }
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
            Kind::Object(o) => self.host.json_native_properties(o)?,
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
        // An array holding only scalars can neither reach itself nor run
        // code while it is written, so its recursion guard is never seen.
        let guarded = match val.kind() {
            Kind::Array(a) => a.values().any(|v| {
                v.ty_in(
                    php_runtime::tymask::ARRAY
                        | php_runtime::tymask::OBJECT
                        | php_runtime::tymask::REFERENCE,
                )
            }),
            _ => true,
        };
        if guarded && !self.host.json_protect(guard) {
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
                Ok(t) => t.map(Lent::new),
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
        self.nesting += 1;
        let result = self.encode_table(buf, table_ref, options, encode_as_object, is_object);
        self.nesting -= 1;
        if guarded {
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
            let (kb, valid) = (name.as_bytes(), name.is_valid_utf8());
            if !self.escape_string_with(buf, kb, options & !NUMERIC_CHECK, valid)? {
                if !partial {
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

    /// The body of `php_json_encode_array` between the recursion guards:
    /// writes the opening bracket and the members. Returns `Some(empty)` on
    /// success and `None` on a failure that aborts the encoding.
    fn encode_table(
        &mut self,
        buf: &mut ZStrBuilder,
        table: Option<&ZArray>,
        options: i64,
        encode_as_object: bool,
        is_object: bool,
    ) -> RtResult<Option<bool>> {
        let partial = options & PARTIAL_OUTPUT_ON_ERROR != 0;
        self.push_output(buf, if encode_as_object { b'{' } else { b'[' })?;
        self.depth += 1;
        let Some(table) = table.filter(|t| !t.is_empty()) else {
            return Ok(Some(true));
        };
        if options & PRETTY_PRINT == 0 {
            if !encode_as_object {
                for data in table.values() {
                    if !self.encode_zval(buf, data, options)? && !partial {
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
            let key_opts = options & !NUMERIC_CHECK;
            for (key, data) in table {
                match key.kind() {
                    KeyRef::Str(k) => {
                        let kb = k.as_bytes();
                        if is_object && kb.first() == Some(&0) {
                            continue;
                        }
                        if !self.escape_string_with(buf, kb, key_opts, k.is_valid_utf8())? {
                            if !partial || self.host.json_oom_pending() {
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
                        if !self.encode_zval(buf, data, options)? && !partial {
                            return Ok(None);
                        }
                        self.push_output(buf, b',')?;
                        continue;
                    }
                }
                self.push_output(buf, b':')?;
                if !self.encode_zval(buf, data, options)? && !partial {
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
        if !encode_as_object {
            for data in table.values() {
                self.pretty_char(buf, options, b'\n')?;
                self.pretty_indent(buf, options)?;
                if !self.encode_zval(buf, data, options)? && !partial {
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
        let key_opts = options & !NUMERIC_CHECK;
        for (key, data) in table {
            match key.kind() {
                KeyRef::Str(k) => {
                    let kb = k.as_bytes();
                    if is_object && kb.first() == Some(&0) {
                        // Skip protected and private members.
                        continue;
                    }
                    self.pretty_char(buf, options, b'\n')?;
                    self.pretty_indent(buf, options)?;
                    if !self.escape_string_with(buf, kb, key_opts, k.is_valid_utf8())? {
                        if !partial || self.host.json_oom_pending() {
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
            if !self.encode_zval(buf, data, options)? && !partial {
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
    fn reserve_escaped(&mut self, buf: &mut ZStrBuilder, s: &[u8], options: i64) {
        if let Some(exact) = escaped_len(s, options) {
            let room = buf.capacity() - buf.len();
            if exact > room && self.host.json_would_fit(exact - room) {
                buf.reserve_exact(exact);
            }
        }
    }

    pub(crate) fn escape_string(
        &mut self,
        buf: &mut ZStrBuilder,
        s: &[u8],
        options: i64,
    ) -> RtResult<bool> {
        self.escape_string_with(buf, s, options, false)
    }

    pub(crate) fn escape_string_with(
        &mut self,
        buf: &mut ZStrBuilder,
        s: &[u8],
        options: i64,
        valid_utf8: bool,
    ) -> RtResult<bool> {
        if s.is_empty() {
            self.append_output(buf, b"\"\"")?;
            return Ok(true);
        }
        if options & NUMERIC_CHECK != 0 {
            match is_numeric_string(s, false) {
                Some(Number::Int(i)) => {
                    self.append_long(buf, i)?;
                    return Ok(true);
                }
                Some(Number::Float(d)) if d.is_finite() => {
                    self.append_output(buf, format_double(d, self.precision, options).as_bytes())?;
                    return Ok(true);
                }
                _ => {}
            }
        }
        let esc = select_esc_table(options, valid_utf8);
        let first = s.iter().position(|&b| esc[usize::from(b)]);
        if first.is_none() {
            // Nothing to escape: one reservation, three appends.
            self.reserve_output(buf, s.len().saturating_add(2))?;
            buf.push(b'"');
            buf.push_bytes(s);
            buf.push(b'"');
            return Ok(true);
        }
        let checkpoint = buf.len();
        self.reserve_output(buf, s.len().saturating_add(2))?;
        if s.len() >= EXACT_RESERVE_MIN {
            self.reserve_escaped(buf, s, options);
        }
        buf.push(b'"');
        let mut pos = first.unwrap_or(0);
        buf.push_bytes(&s[..pos]);
        while pos < s.len() {
            // Copy the run of bytes that need no escaping.
            let run = s[pos..]
                .iter()
                .position(|&b| esc[usize::from(b)])
                .unwrap_or(s.len() - pos);
            if run > 0 {
                self.append_output(buf, &s[pos..pos + run])?;
                pos += run;
            }
            let Some(&us) = s.get(pos) else { break };
            // An escaped byte can append six.
            if self.host.json_oom_pending() {
                buf.truncate(checkpoint);
                return Ok(false);
            }
            if us >= 0x80 {
                let (cp, n) = next_utf8_char(&s[pos..]);
                match cp {
                    None => {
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
                continue;
            }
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
        self.push_output(buf, b'"')?;
        Ok(true)
    }
}

/// Strings at least this long have their encoded length worked out before
/// they are encoded ([`escaped_len`]).
const EXACT_RESERVE_MIN: usize = 256 << 10;

/// The length [`Encoder::escape_string`] writes for `s` (quotes included),
/// `None` when it stops at invalid UTF-8.
fn escaped_len(s: &[u8], options: i64) -> Option<usize> {
    let mut n = 2usize;
    let mut pos = 0;
    while pos < s.len() {
        let b = s[pos];
        if !needs_escape(b) {
            n += 1;
            pos += 1;
            continue;
        }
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
    use super::format_double;

    /// `(int) PG(serialize_precision)`: `json_encode(0.1)` with
    /// `serialize_precision` at `i64::MAX` (99999999999999999999 saturated)
    /// is -1 in C, the shortest form; values from PHP 8.5.
    #[test]
    fn serialize_precision_converts_like_c_int() {
        assert_eq!(format_double(0.1, i64::MAX, 0), "0.1");
        assert_eq!(format_double(0.1, 4_294_967_296, 0), "0.1");
        assert_eq!(format_double(0.1, 17, 0), "0.10000000000000001");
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
                assert_eq!(escaped_len(s, flags), want, "{s:?} flags {flags:#x}");
            }
        }
    }
}
