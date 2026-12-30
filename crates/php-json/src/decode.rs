// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `json_decode()` and `json_validate()` (`php_json_decode_ex`,
//! `php_json_validate_ex`).

use crate::error::{DecodeError, ErrorCode, JsonError};
use crate::flags::OBJECT_AS_ARRAY;
use crate::host::JsonHost;
use crate::memory::zend_string_size;
use crate::parser::{ActionError, ParseError, Parser, Scalar, Sink, ValidateSink, RESERVE_MIN};
use crate::scanner::{
    column_at, line_at, match_u32, scan_key_fast, scan_number_raw, scan_string_fast, skip_ws,
    zstr_from_ascii, zstr_from_valid_utf8, FastStrErr, ScannedKey, ScannedNumber,
};
use php_runtime::numeric::handle_numeric_str;
use php_runtime::{ArrayKey, HashTable, RuntimeError, Value, ZArray, ZStr};

/// Maximum nesting depth handled by the recursive-descent fast decoder before
/// handing off deeper subtrees to the iterative bison [`Parser`].
const FAST_MAX_DEPTH: i64 = 64;

/// The decoding sink (`default_parser_methods`).
struct DecodeSink<'h> {
    host: &'h mut dyn JsonHost,
    assoc: bool,
}

/// An object under construction.
enum ObjectBuilder {
    /// `JSON_OBJECT_AS_ARRAY`: a symbol table.
    Assoc(HashTable),
    /// A `stdClass` created by the host, with its local property table.
    Std(Value, HashTable),
}

impl Sink for DecodeSink<'_> {
    type Value = Value;
    type Array = HashTable;
    type Object = ObjectBuilder;

    fn scalar(&mut self, s: Scalar) -> Value {
        match s {
            Scalar::Null => Value::Null,
            Scalar::Bool(b) => Value::Bool(b),
            Scalar::Int(i) => Value::Int(i),
            Scalar::Double(d) => Value::Float(d),
            Scalar::Str(s) => Value::Str(s),
        }
    }

    fn empty_array(&mut self) -> Value {
        Value::empty_array()
    }

    fn array_create(&mut self) -> HashTable {
        HashTable::with_capacity_packed(8)
    }

    fn array_append(&mut self, array: &mut HashTable, value: Value) {
        // A decoded array is a list, so the next index can never overflow.
        let _ = array.push(value);
    }

    fn array_finish(&mut self, array: HashTable) -> Value {
        Value::Array(ZArray::from_table(array))
    }

    fn empty_object(&mut self) -> Result<Value, ActionError> {
        if self.assoc {
            Ok(Value::empty_array())
        } else {
            self.host.new_std_class().map_err(ActionError::Exception)
        }
    }

    fn object_create(&mut self) -> Result<ObjectBuilder, ActionError> {
        if self.assoc {
            // `array_init`: a list or a hash by its first key.
            Ok(ObjectBuilder::Assoc(HashTable::new()))
        } else {
            let obj = self.host.new_std_class().map_err(ActionError::Exception)?;
            Ok(ObjectBuilder::Std(obj, HashTable::with_capacity_mixed(8)))
        }
    }

    fn object_update(
        &mut self,
        object: &mut ObjectBuilder,
        key: ZStr,
        value: Value,
    ) -> Result<(), ActionError> {
        match object {
            ObjectBuilder::Assoc(table) => {
                table.insert(ArrayKey::from_zstr_owned(key), value);
                Ok(())
            }
            ObjectBuilder::Std(_, table) => {
                if key.as_bytes().first() == Some(&0) {
                    return Err(ActionError::Json(ErrorCode::InvalidPropertyName));
                }
                table.insert_str_raw(key, value);
                Ok(())
            }
        }
    }

    fn object_finish(&mut self, object: ObjectBuilder) -> Result<Value, ActionError> {
        match object {
            ObjectBuilder::Assoc(table) => Ok(Value::Array(ZArray::from_table(table))),
            ObjectBuilder::Std(obj, table) => {
                self.host
                    .finish_std_class(&obj, table)
                    .map_err(ActionError::Exception)?;
                Ok(obj)
            }
        }
    }

    fn reserve_string(&mut self, bytes: usize) -> bool {
        self.host.json_try_reserve(bytes)
    }

    fn aborted(&mut self) -> bool {
        self.host.json_oom_pending()
    }
}

/// Outcome of the fast recursive-descent decoder when it does not produce a value.
enum FastErr {
    /// Fall back to the iterative bison [`Parser`] for exact error code and location.
    Fallback,
    /// Exact JSON error already computed (OOM or sub-value fallback error).
    Json(JsonError),
    /// Host exception.
    Exception(RuntimeError),
}

#[cold]
fn oom_error(input: &[u8], tok_pos: usize) -> JsonError {
    JsonError::at(
        ErrorCode::Syntax,
        line_at(input, tok_pos),
        column_at(input, tok_pos),
    )
}

#[inline]
fn numeric_key_bytes(b: &[u8]) -> Option<i64> {
    match b.first() {
        Some(&c) if c <= b'9' && (c >= b'0' || c == b'-') => handle_numeric_str(b),
        _ => None,
    }
}

/// Whether the key looks like an integer from its first byte, so that
/// [`numeric_key_bytes`] could take it.
#[inline]
fn may_be_index(key: &ScannedKey<'_>) -> bool {
    let bytes: &[u8] = match key {
        ScannedKey::Ascii(b) | ScannedKey::Utf8(b) => b,
        ScannedKey::Owned(z) => z.as_bytes(),
    };
    bytes.first().is_some_and(|&c| c <= b'9')
}

#[inline]
fn insert_str_bytes(table: &mut HashTable, bytes: &[u8], ascii: bool, value: Value) {
    if bytes.len() > 7 && !table.is_empty() {
        if let Some(slot) = table.get_str_mut(bytes) {
            slot.set(value);
            return;
        }
    }
    let key = if ascii {
        zstr_from_ascii(bytes)
    } else {
        zstr_from_valid_utf8(bytes)
    };
    table.insert_str_raw(key, value);
}

#[inline]
fn insert_object_key<const ASSOC: bool>(
    table: &mut HashTable,
    key: ScannedKey<'_>,
    value: Value,
) -> Result<(), FastErr> {
    if ASSOC {
        match key {
            ScannedKey::Ascii(b) => {
                if let Some(i) = numeric_key_bytes(b) {
                    table.insert_int(i, value);
                } else {
                    insert_str_bytes(table, b, true, value);
                }
            }
            ScannedKey::Utf8(b) => {
                // Non-ASCII UTF-8 bytes can never be a canonical integer key.
                insert_str_bytes(table, b, false, value);
            }
            ScannedKey::Owned(z) => {
                if let Some(i) = numeric_key_bytes(z.as_bytes()) {
                    table.insert_int(i, value);
                } else {
                    table.insert_str_raw(z, value);
                }
            }
        }
        Ok(())
    } else {
        match key {
            ScannedKey::Ascii(b) => insert_str_bytes(table, b, true, value),
            ScannedKey::Utf8(b) => insert_str_bytes(table, b, false, value),
            ScannedKey::Owned(z) => {
                if z.as_bytes().first() == Some(&0) {
                    return Err(FastErr::Fallback);
                }
                table.insert_str_raw(z, value);
            }
        }
        Ok(())
    }
}

/// Monomorphized recursive-descent JSON decoder (bounded to [`FAST_MAX_DEPTH`]).
struct FastDecoder<'a, 'h, const ASSOC: bool, const CHECK_OOM: bool> {
    input: &'a [u8],
    cursor: usize,
    options: i64,
    max_depth: i64,
    host: &'h mut dyn JsonHost,
}

impl<'a, const ASSOC: bool, const CHECK_OOM: bool> FastDecoder<'a, '_, ASSOC, CHECK_OOM> {
    #[inline]
    fn parse_value(&mut self, depth: i64, bison_stack: usize) -> Result<Value, FastErr> {
        let p = skip_ws(self.input, self.cursor);
        self.cursor = p;
        if CHECK_OOM && self.host.json_oom_pending() {
            return Err(FastErr::Json(oom_error(self.input, p)));
        }
        if p >= self.input.len() {
            return Err(FastErr::Fallback);
        }
        self.parse_value_at(p, depth, bison_stack)
    }

    #[inline]
    fn parse_elem(
        &mut self,
        depth: i64,
        bison_stack: usize,
        obj_hint: &mut usize,
    ) -> Result<Value, FastErr> {
        let p = skip_ws(self.input, self.cursor);
        self.cursor = p;
        if CHECK_OOM && self.host.json_oom_pending() {
            return Err(FastErr::Json(oom_error(self.input, p)));
        }
        if p >= self.input.len() {
            return Err(FastErr::Fallback);
        }
        if self.input[p] == b'{' {
            let (val, n) = self.parse_object(depth, bison_stack, *obj_hint)?;
            if n > 0 {
                *obj_hint = n;
            }
            return Ok(val);
        }
        self.parse_value_at(p, depth, bison_stack)
    }

    #[inline]
    fn parse_value_at(
        &mut self,
        p: usize,
        depth: i64,
        bison_stack: usize,
    ) -> Result<Value, FastErr> {
        let s = self.input;
        match s[p] {
            b'"' => self.scan_string_value(p),
            b'{' => Ok(self.parse_object(depth, bison_stack, 8)?.0),
            b'[' => self.parse_array(depth, bison_stack),
            b'-' | b'0'..=b'9' => self.scan_number_value(p),
            b't' if match_u32(s, p, *b"true") => {
                self.cursor = p + 4;
                Ok(Value::Bool(true))
            }
            b'f' if match_u32(s, p + 1, *b"alse") => {
                self.cursor = p + 5;
                Ok(Value::Bool(false))
            }
            b'n' if match_u32(s, p, *b"null") => {
                self.cursor = p + 4;
                Ok(Value::Null)
            }
            _ => Err(FastErr::Fallback),
        }
    }

    #[inline]
    fn scan_string_value(&mut self, quote_pos: usize) -> Result<Value, FastErr> {
        let host = &mut *self.host;
        let (z, next) = scan_string_fast(self.input, quote_pos, self.options, |bytes| {
            host.json_try_reserve(bytes)
        })
        .map_err(|e| match e {
            FastStrErr::Error(_) => FastErr::Fallback,
            FastStrErr::Oom => FastErr::Json(oom_error(self.input, quote_pos)),
        })?;
        self.cursor = next;
        Ok(Value::Str(z))
    }

    #[inline]
    fn scan_key(&mut self, quote_pos: usize) -> Result<ScannedKey<'a>, FastErr> {
        let host = &mut *self.host;
        let (key, next) = scan_key_fast(self.input, quote_pos, self.options, |bytes| {
            host.json_try_reserve(bytes)
        })
        .map_err(|e| match e {
            FastStrErr::Error(_) => FastErr::Fallback,
            FastStrErr::Oom => FastErr::Json(oom_error(self.input, quote_pos)),
        })?;
        self.cursor = next;
        Ok(key)
    }

    #[inline]
    fn expect_colon(&mut self) -> Result<(), FastErr> {
        let p = skip_ws(self.input, self.cursor);
        if p >= self.input.len() || self.input[p] != b':' {
            return Err(FastErr::Fallback);
        }
        self.cursor = p + 1;
        Ok(())
    }

    #[inline]
    fn scan_number_value(&mut self, tok_pos: usize) -> Result<Value, FastErr> {
        let Some((num, next)) = scan_number_raw(self.input, tok_pos, self.options) else {
            return Err(FastErr::Fallback);
        };
        self.cursor = next;
        match num {
            ScannedNumber::Int(i) => Ok(Value::Int(i)),
            ScannedNumber::Double(d) => Ok(Value::Float(d)),
            ScannedNumber::BigInt(start, end) => {
                let n = end - start;
                if n >= RESERVE_MIN && !self.host.json_try_reserve(zend_string_size(n)) {
                    return Err(FastErr::Json(oom_error(self.input, tok_pos)));
                }
                Ok(Value::Str(zstr_from_ascii(&self.input[start..end])))
            }
        }
    }

    fn parse_array(&mut self, depth: i64, bison_stack: usize) -> Result<Value, FastErr> {
        if self.max_depth != 0 && depth >= self.max_depth {
            return Err(FastErr::Fallback);
        }
        if depth >= FAST_MAX_DEPTH {
            return self.parse_subvalue_fallback(self.cursor, depth, bison_stack);
        }
        let p = skip_ws(self.input, self.cursor + 1);
        if p >= self.input.len() {
            return Err(FastErr::Fallback);
        }
        if self.input[p] == b']' {
            self.cursor = p + 1;
            return Ok(Value::empty_array());
        }
        if self.input[p] == b'}' {
            return Err(FastErr::Fallback);
        }
        self.cursor = p;
        let next_depth = depth + 1;
        let mut obj_hint: usize = 8;
        let first = self.parse_elem(next_depth, bison_stack + 2, &mut obj_hint)?;
        let mut arr = HashTable::with_capacity_packed(8);
        let _ = arr.push(first);
        loop {
            let p = skip_ws(self.input, self.cursor);
            if p >= self.input.len() {
                return Err(FastErr::Fallback);
            }
            match self.input[p] {
                b']' => {
                    self.cursor = p + 1;
                    return Ok(Value::Array(ZArray::from_table(arr)));
                }
                b',' => {
                    self.cursor = p + 1;
                    let v = self.parse_elem(next_depth, bison_stack + 4, &mut obj_hint)?;
                    let _ = arr.push(v);
                }
                _ => return Err(FastErr::Fallback),
            }
        }
    }

    fn parse_object(
        &mut self,
        depth: i64,
        bison_stack: usize,
        hint: usize,
    ) -> Result<(Value, usize), FastErr> {
        if self.max_depth != 0 && depth >= self.max_depth {
            return Err(FastErr::Fallback);
        }
        if depth >= FAST_MAX_DEPTH {
            let v = self.parse_subvalue_fallback(self.cursor, depth, bison_stack)?;
            return Ok((v, 0));
        }
        let p = skip_ws(self.input, self.cursor + 1);
        if p >= self.input.len() {
            return Err(FastErr::Fallback);
        }
        if self.input[p] == b'}' {
            self.cursor = p + 1;
            let v = if ASSOC {
                Value::empty_array()
            } else {
                self.host.new_std_class().map_err(FastErr::Exception)?
            };
            return Ok((v, 0));
        }
        if self.input[p] != b'"' {
            return Err(FastErr::Fallback);
        }
        let first_key = self.scan_key(p)?;
        self.expect_colon()?;
        let next_depth = depth + 1;
        let first_val = self.parse_value(next_depth, bison_stack + 4)?;
        if !ASSOC && matches!(&first_key, ScannedKey::Owned(z) if z.as_bytes().first() == Some(&0))
        {
            return Err(FastErr::Fallback);
        }
        let obj_val = if ASSOC {
            Value::Null
        } else {
            self.host.new_std_class().map_err(FastErr::Exception)?
        };
        // `array_init`: an integer key first can make the array a list, and
        // the size decides that, so only a hash is made larger than C's.
        let mut table = if ASSOC && may_be_index(&first_key) {
            HashTable::new()
        } else {
            HashTable::with_capacity_mixed(hint.max(8))
        };
        insert_object_key::<ASSOC>(&mut table, first_key, first_val)?;
        loop {
            let p = skip_ws(self.input, self.cursor);
            if p >= self.input.len() {
                return Err(FastErr::Fallback);
            }
            match self.input[p] {
                b'}' => {
                    self.cursor = p + 1;
                    let n = table.len();
                    if ASSOC {
                        return Ok((Value::Array(ZArray::from_table(table)), n));
                    }
                    self.host
                        .finish_std_class(&obj_val, table)
                        .map_err(FastErr::Exception)?;
                    return Ok((obj_val, n));
                }
                b',' => {
                    let kp = skip_ws(self.input, p + 1);
                    if kp >= self.input.len() || self.input[kp] != b'"' {
                        return Err(FastErr::Fallback);
                    }
                    let key = self.scan_key(kp)?;
                    self.expect_colon()?;
                    let val = self.parse_value(next_depth, bison_stack + 6)?;
                    insert_object_key::<ASSOC>(&mut table, key, val)?;
                }
                _ => return Err(FastErr::Fallback),
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn parse_subvalue_fallback(
        &mut self,
        tok_pos: usize,
        depth: i64,
        bison_stack: usize,
    ) -> Result<Value, FastErr> {
        let sink = DecodeSink {
            host: &mut *self.host,
            assoc: ASSOC,
        };
        match Parser::parse_subvalue(
            self.input,
            tok_pos,
            self.options,
            depth,
            self.max_depth,
            bison_stack,
            sink,
        ) {
            Ok((val, end_pos)) => {
                self.cursor = end_pos;
                Ok(val)
            }
            Err(ParseError::Json(j)) => Err(FastErr::Json(j)),
            Err(ParseError::Exception(ex)) => Err(FastErr::Exception(ex)),
        }
    }
}

fn decode_fast<const ASSOC: bool, const CHECK_OOM: bool>(
    input: &[u8],
    options: i64,
    max_depth: i64,
    host: &mut dyn JsonHost,
) -> Result<Value, FastErr> {
    let mut dec = FastDecoder::<ASSOC, CHECK_OOM> {
        input,
        cursor: 0,
        options,
        max_depth,
        host,
    };
    let val = dec.parse_value(1, 1)?;
    let end = skip_ws(dec.input, dec.cursor);
    if end != dec.input.len() {
        return Err(FastErr::Fallback);
    }
    Ok(val)
}

/// Clamps a `zend_long` depth to the C `int` the parser stores.
fn int_depth(depth: i64) -> i64 {
    depth.clamp(i64::from(i32::MIN), i64::from(i32::MAX))
}

fn decode_with_oom_check<const CHECK_OOM: bool>(
    input: &[u8],
    assoc: Option<bool>,
    depth: i64,
    flags: i64,
    host: &mut dyn JsonHost,
) -> Result<Value, DecodeError> {
    if input.is_empty() {
        return Err(DecodeError::Json(JsonError::new(ErrorCode::Syntax)));
    }
    let mut options = flags;
    match assoc {
        Some(true) => options |= OBJECT_AS_ARRAY,
        Some(false) => options &= !OBJECT_AS_ARRAY,
        None => {}
    }
    let is_assoc = options & OBJECT_AS_ARRAY != 0;
    let max_depth = int_depth(depth);
    let fast = if is_assoc {
        decode_fast::<true, CHECK_OOM>(input, options, max_depth, host)
    } else {
        decode_fast::<false, CHECK_OOM>(input, options, max_depth, host)
    };
    match fast {
        Ok(v) => Ok(v),
        Err(FastErr::Json(j)) => Err(DecodeError::Json(j)),
        Err(FastErr::Exception(ex)) => Err(DecodeError::Exception(ex)),
        Err(FastErr::Fallback) => {
            let sink = DecodeSink {
                host,
                assoc: is_assoc,
            };
            Parser::new(input, options, max_depth, sink, false)
                .parse()
                .map_err(|e| match e {
                    ParseError::Json(j) => DecodeError::Json(j),
                    ParseError::Exception(ex) => DecodeError::Exception(ex),
                })
        }
    }
}

/// Decodes a JSON document (`php_json_decode_ex` behind `json_decode()`).
///
/// * `assoc`: the `$associative` argument; `Some(b)` overrides
///   `JSON_OBJECT_AS_ARRAY` in `flags`, `None` keeps it.
/// * `depth`: the nesting limit: a document whose arrays/objects nest `n`
///   levels deep needs `depth > n` (`"1"` decodes with depth 1, `"[1]"` needs
///   2), otherwise it fails with `JSON_ERROR_DEPTH`. The caller must have rejected `depth <= 0` and
///   `depth > i32::MAX` with the `ValueError`s of `json_decode()` (see
///   [`crate::functions::json_decode`]).
/// * `flags`: `JSON_OBJECT_AS_ARRAY`, `JSON_BIGINT_AS_STRING`,
///   `JSON_INVALID_UTF8_IGNORE`, `JSON_INVALID_UTF8_SUBSTITUTE`
///   (`JSON_THROW_ON_ERROR` is handled by the caller).
///
/// An empty input is a syntax error without location, like `json_decode()`.
pub fn decode(
    input: &[u8],
    assoc: Option<bool>,
    depth: i64,
    flags: i64,
    host: &mut dyn JsonHost,
) -> Result<Value, DecodeError> {
    decode_with_oom_check::<true>(input, assoc, depth, flags, host)
}

/// Like [`decode`], skipping per-value [`JsonHost::json_oom_pending`] checks
/// when the caller has already verified ample `memory_limit` headroom. Large
/// string and big-integer reservations (`>= 4096` bytes) are still checked.
pub fn decode_unchecked_oom(
    input: &[u8],
    assoc: Option<bool>,
    depth: i64,
    flags: i64,
    host: &mut dyn JsonHost,
) -> Result<Value, DecodeError> {
    decode_with_oom_check::<false>(input, assoc, depth, flags, host)
}

/// Validates a JSON document (`php_json_validate_ex` behind
/// `json_validate()`). Returns the error that makes it invalid.
///
/// The only meaningful flag is `JSON_INVALID_UTF8_IGNORE` (`json_validate()`
/// rejects others with a `ValueError`, see
/// [`crate::functions::json_validate`]). An empty input is a syntax error
/// without location.
pub fn validate(input: &[u8], depth: i64, flags: i64) -> Result<(), JsonError> {
    if input.is_empty() {
        return Err(JsonError::new(ErrorCode::Syntax));
    }
    Parser::new(input, flags, int_depth(depth), ValidateSink, true)
        .parse()
        .map_err(|e| match e {
            ParseError::Json(j) => j,
            ParseError::Exception(_) => JsonError::new(ErrorCode::Syntax),
        })
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::many_single_char_names)]
mod tests {
    use super::*;
    use crate::flags::{
        BIGINT_AS_STRING, INVALID_UTF8_IGNORE, INVALID_UTF8_SUBSTITUTE, THROW_ON_ERROR,
    };
    use crate::functions::{json_decode, json_last_error, JsonState};
    use crate::test_host::TestHost;
    use php_runtime::{dump, KeyRef, Kind};

    fn dump_val(h: &mut TestHost, v: &Value) -> String {
        let mut out = Vec::new();
        dump::var_dump(&mut out, v, h).expect("var_dump");
        String::from_utf8(out).expect("utf8")
    }

    fn extract_handles(s: &str) -> Vec<String> {
        s.lines()
            .filter_map(|l| {
                l.find('#')
                    .map(|i| l[i..].split(' ').next().unwrap_or("").to_string())
            })
            .collect()
    }

    fn decode_iterative(
        input: &[u8],
        assoc: bool,
        depth: i64,
        flags: i64,
        host: &mut dyn JsonHost,
    ) -> Result<Value, DecodeError> {
        let mut options = flags;
        if assoc {
            options |= OBJECT_AS_ARRAY;
        } else {
            options &= !OBJECT_AS_ARRAY;
        }
        let sink = DecodeSink { host, assoc };
        Parser::new(input, options, int_depth(depth), sink, false)
            .parse()
            .map_err(|e| match e {
                ParseError::Json(j) => DecodeError::Json(j),
                ParseError::Exception(ex) => DecodeError::Exception(ex),
            })
    }

    #[test]
    fn a_large_document_of_colliding_keys_is_linear() {
        let mut t = HashTable::new();
        for i in 0..400_000_i64 {
            t.insert(
                ArrayKey::from_zstr_owned(ZStr::from((i << 32).to_string())),
                Value::Null,
            );
        }
        assert_eq!(t.len(), 400_000);
    }

    #[test]
    fn empty_string_is_interned_and_non_empty_strings_are_fresh() {
        let mut h = TestHost::new();
        let v = decode(br#""""#, Some(true), 512, 0, &mut h).expect("decode");
        let Kind::Str(s) = v.kind() else {
            panic!("expected string");
        };
        assert!(s.is_empty());
        assert!(s.is_interned());

        // Empty string after INVALID_UTF8_IGNORE is also interned (both fast & iterative).
        for via_iter in [false, true] {
            let v = if via_iter {
                decode_iterative(b"\"\x80\x80\"", true, 512, INVALID_UTF8_IGNORE, &mut h)
            } else {
                decode(
                    b"\"\x80\x80\"",
                    Some(true),
                    512,
                    INVALID_UTF8_IGNORE,
                    &mut h,
                )
            }
            .expect("decode");
            let Kind::Str(s) = v.kind() else {
                panic!("expected string");
            };
            assert!(s.is_empty());
            assert!(s.is_interned());
        }

        // Non-empty strings must not be interned and >= 8-byte strings must not share handles.
        let v = decode(
            br#"["", "a", "abcdefgh", "abcdefgh"]"#,
            Some(true),
            512,
            0,
            &mut h,
        )
        .expect("decode");
        let Kind::Array(a) = v.kind() else {
            panic!("expected array");
        };
        let vals: Vec<&ZStr> = a
            .values()
            .map(|e| match e.kind() {
                Kind::Str(s) => s,
                _ => panic!("expected string"),
            })
            .collect();
        assert!(vals[0].is_interned());
        assert!(!vals[1].is_interned());
        assert!(!vals[2].is_interned());
        assert!(!vals[3].is_interned());
        assert_eq!(vals[2].refcount(), 1);
        assert_eq!(vals[3].refcount(), 1);
        assert!(!ZStr::ptr_eq(vals[2], vals[3]));

        // Sibling objects must never share >= 8-byte key handles.
        let v = decode(
            br#"[{"long_property_key": 1}, {"long_property_key": 2}]"#,
            Some(true),
            512,
            0,
            &mut h,
        )
        .expect("decode");
        let Kind::Array(outer) = v.kind() else {
            panic!("expected array");
        };
        let mut keys = Vec::new();
        for elem in outer.values() {
            let Kind::Array(obj) = elem.kind() else {
                panic!("expected assoc");
            };
            let (k, _) = obj.iter().next().expect("key");
            let KeyRef::Str(ks) = k.kind() else {
                panic!("expected string key");
            };
            assert!(!ks.is_interned());
            assert_eq!(ks.refcount(), 1);
            assert!(ks.is_valid_utf8());
            keys.push(ks.clone());
        }
        assert!(!ZStr::ptr_eq(&keys[0], &keys[1]));
    }

    #[test]
    fn stdclass_handle_ordering_and_depth_gt_64_fallback() {
        let mut h = TestHost::new();
        let v = decode(br#"{"a":{"b":1},"c":{}}"#, None, 512, 0, &mut h).expect("decode");
        assert_eq!(extract_handles(&dump_val(&mut h, &v)), ["#2", "#1", "#3"]);

        let mut h = TestHost::new();
        let v = decode_unchecked_oom(
            br#"{"a":{"b":1},"c":{},"d":[{}],"e":{"f":{}}}"#,
            None,
            512,
            0,
            &mut h,
        )
        .expect("decode");
        assert_eq!(
            extract_handles(&dump_val(&mut h, &v)),
            ["#2", "#1", "#3", "#4", "#6", "#5"]
        );

        // Depth > 64 after earlier sibling objects preserves handle order!
        let deep_arr = format!("[{{}}, {{}}, {}{{}}{}]", "[".repeat(70), "]".repeat(70));
        let mut h = TestHost::new();
        let v = decode(deep_arr.as_bytes(), None, 512, 0, &mut h).expect("decode");
        assert_eq!(extract_handles(&dump_val(&mut h, &v)), ["#1", "#2", "#3"]);

        // Deep nested objects beyond depth 64.
        let deep_obj = format!("{}1{}", "{\"a\":".repeat(70), "}".repeat(70));
        let mut h = TestHost::new();
        assert!(decode(deep_obj.as_bytes(), Some(true), 512, 0, &mut h).is_ok());
        let err = decode(deep_obj.as_bytes(), Some(true), 70, 0, &mut h)
            .unwrap_err()
            .json_error()
            .expect("json err");
        assert_eq!(err.code, ErrorCode::Depth);

        // Bison YYMAXDEPTH exact boundary via parse_subvalue handoff.
        // Drop the 4,998-deep array iteratively (`DeepRelease`) so unoptimized
        // debug builds do not exhaust the 2 MiB test thread stack in `Drop`.
        let arrays = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        let mut h = TestHost::new();
        let deep = decode(arrays(4998).as_bytes(), Some(true), 100_000, 0, &mut h)
            .expect("4998 nested arrays within YYMAXDEPTH");
        php_runtime::array::DeepRelease::new().push(deep);
        assert_eq!(
            decode(arrays(4999).as_bytes(), Some(true), 100_000, 0, &mut h)
                .unwrap_err()
                .json_error()
                .expect("err")
                .code,
            ErrorCode::Syntax
        );
    }

    #[test]
    fn leading_nul_property_error_after_value_parsing() {
        let mut h = TestHost::new();
        let e = decode(br#"{"\u0000": 1}"#, None, 512, 0, &mut h)
            .unwrap_err()
            .json_error()
            .expect("json err");
        assert_eq!(e.code, ErrorCode::InvalidPropertyName);
        assert_eq!((e.line, e.column), (1, 12));

        // Syntax error in value takes precedence over leading NUL key.
        let e = decode(br#"{"\u0000": invalid}"#, None, 512, 0, &mut h)
            .unwrap_err()
            .json_error()
            .expect("json err");
        assert_eq!(e.code, ErrorCode::Syntax);
        assert_eq!((e.line, e.column), (1, 12));

        // In assoc mode, leading NUL key is allowed.
        let v = decode(br#"{"\u0000a": 1}"#, Some(true), 512, 0, &mut h).expect("decode");
        assert_eq!(
            dump_val(&mut h, &v),
            "array(1) {\n  [\"\0a\"]=>\n  int(1)\n}\n"
        );
    }

    #[test]
    fn duplicate_keys_in_assoc_and_stdclass() {
        let input = concat!(
            r#"{"a":1,"long_duplicate_key":2,"日本語の長いキー":3,"0":4,"#,
            r#""a":10,"long_duplicate_key":20,"日本語の長いキー":30,"0":40,"#,
            r#""long_duplicate_\u006bey":200}"#,
        );
        for assoc in [true, false] {
            let mut h1 = TestHost::new();
            let mut h2 = TestHost::new();
            let fast = decode(input.as_bytes(), Some(assoc), 512, 0, &mut h1).expect("fast");
            let iter = decode_iterative(input.as_bytes(), assoc, 512, 0, &mut h2).expect("iter");
            assert_eq!(dump_val(&mut h1, &fast), dump_val(&mut h2, &iter));
        }
    }

    #[test]
    fn numeric_keys_assoc_vs_stdclass() {
        let input = br#"{"0":1,"-5":2,"01":3,"-0":4,"9223372036854775807":5,"9223372036854775808":6,"-9223372036854775808":7,"-9223372036854775809":8}"#;
        let mut h = TestHost::new();
        let v = decode(input, Some(true), 512, 0, &mut h).expect("assoc");
        let Kind::Array(a) = v.kind() else {
            panic!("expected array");
        };
        let keys: Vec<Result<i64, Vec<u8>>> = a
            .keys()
            .map(|k| match k.kind() {
                KeyRef::Int(i) => Ok(*i),
                KeyRef::Str(s) => Err(s.as_bytes().to_vec()),
            })
            .collect();
        assert_eq!(
            keys,
            vec![
                Ok(0),
                Ok(-5),
                Err(b"01".to_vec()),
                Err(b"-0".to_vec()),
                Ok(i64::MAX),
                Err(b"9223372036854775808".to_vec()),
                Ok(i64::MIN),
                Err(b"-9223372036854775809".to_vec()),
            ]
        );

        let mut h1 = TestHost::new();
        let mut h2 = TestHost::new();
        let fast = decode(input, Some(false), 512, 0, &mut h1).expect("std fast");
        let iter = decode_iterative(input, false, 512, 0, &mut h2).expect("std iter");
        assert_eq!(dump_val(&mut h1, &fast), dump_val(&mut h2, &iter));
    }

    #[test]
    fn numbers_bigint_and_clinger_floats() {
        let mut h = TestHost::new();
        // -0 is int(0); -0.0 and -0e0 preserve negative zero sign bit.
        assert!(matches!(
            decode(b"-0", Some(true), 512, 0, &mut h)
                .expect("decode")
                .kind(),
            Kind::Int(0)
        ));
        for neg_zero in [b"-0.0".as_slice(), b"-0e0", b"-0.00e-5"] {
            let v = decode(neg_zero, Some(true), 512, 0, &mut h).expect("decode");
            let Kind::Float(f) = v.kind() else {
                panic!("expected float for {neg_zero:?}");
            };
            assert_eq!(*f, 0.0);
            assert!(f.is_sign_negative());
        }
        let v = decode(b"0.0", Some(true), 512, 0, &mut h).expect("decode");
        assert!(matches!(v.kind(), Kind::Float(f) if *f == 0.0 && f.is_sign_positive()));

        // i64 boundaries & JSON_BIGINT_AS_STRING.
        assert!(matches!(
            decode(b"9223372036854775807", Some(true), 512, 0, &mut h)
                .expect("decode")
                .kind(),
            Kind::Int(&i64::MAX)
        ));
        assert!(matches!(
            decode(b"-9223372036854775808", Some(true), 512, 0, &mut h)
                .expect("decode")
                .kind(),
            Kind::Int(&i64::MIN)
        ));
        let v = decode(
            b"9223372036854775808",
            Some(true),
            512,
            BIGINT_AS_STRING,
            &mut h,
        )
        .expect("decode");
        assert!(matches!(v.kind(), Kind::Str(s) if s == "9223372036854775808"));
        let v = decode(
            b"-9223372036854775809",
            Some(true),
            512,
            BIGINT_AS_STRING,
            &mut h,
        )
        .expect("decode");
        assert!(matches!(v.kind(), Kind::Str(s) if s == "-9223372036854775809"));

        // Exact bit-for-bit parity with str::parse::<f64>() across Clinger & fallback paths.
        for s in [
            "0.0",
            "-0.0",
            "1.5",
            "-1.5",
            "0.00123",
            "123.456789",
            "1e22",
            "-1e22",
            "1e-22",
            "-1e-22",
            "1e23",
            "1e-23",
            "9007199254740991.0",
            "900719925474099.1",
            "9007199254740992.5",
            "0.000000000000000000000000001e30",
            "1.7976931348623157e308",
            "5e-324",
            "1e400",
            "-1e400",
            "1e-400",
            "-1e-400",
        ] {
            let expected: f64 = s.parse().expect("f64");
            let v = decode(s.as_bytes(), Some(true), 512, 0, &mut h).expect("decode");
            let Kind::Float(actual) = v.kind() else {
                panic!("expected float for {s}");
            };
            assert_eq!(actual.to_bits(), expected.to_bits(), "mismatch for {s}");
        }
    }

    #[test]
    fn invalid_utf8_ignore_and_substitute_short_and_long() {
        let mut h = TestHost::new();
        let sample = b"\"a\xc3\xa9\xff\xe0\x80\\n\xf0\x9f\x98\x80\"";
        let v = decode(sample, Some(true), 512, INVALID_UTF8_IGNORE, &mut h).expect("ignore");
        assert!(matches!(v.kind(), Kind::Str(s) if s.as_bytes() == "aé\n😀".as_bytes()));

        let v =
            decode(sample, Some(true), 512, INVALID_UTF8_SUBSTITUTE, &mut h).expect("substitute");
        assert!(
            matches!(v.kind(), Kind::Str(s) if s.as_bytes() == "aé\u{FFFD}\u{FFFD}\u{FFFD}\n😀".as_bytes())
        );

        // Long substituted string exceeding the 1024-byte stack buffer (500 * 3 = 1500 bytes).
        let mut long = vec![0x80u8; 502];
        long[0] = b'"';
        long[501] = b'"';
        let v = decode(&long, Some(true), 512, INVALID_UTF8_SUBSTITUTE, &mut h).expect("long sub");
        let expected = "\u{FFFD}".repeat(500);
        assert!(matches!(v.kind(), Kind::Str(s) if s.as_bytes() == expected.as_bytes()));

        let v = decode(&long, Some(true), 512, INVALID_UTF8_IGNORE, &mut h).expect("long ign");
        assert!(matches!(v.kind(), Kind::Str(s) if s.is_empty() && s.is_interned()));
    }

    #[test]
    fn throw_on_error_leaves_last_error_untouched() {
        let mut h = TestHost::new();
        let mut state = JsonState::new();
        let _ = json_decode(&mut state, &mut h, b"{", Some(true), 512, 0);
        assert_eq!(json_last_error(&state), 4);
        let ok = json_decode(
            &mut state,
            &mut h,
            b"[1,2]",
            Some(true),
            512,
            THROW_ON_ERROR,
        );
        assert!(ok.is_ok());
        assert_eq!(json_last_error(&state), 4);
        let err = json_decode(&mut state, &mut h, b"[1,]", Some(true), 512, THROW_ON_ERROR);
        assert!(err.is_err());
        assert_eq!(json_last_error(&state), 4);
    }

    #[test]
    fn sse2_swar_string_lengths_0_to_64_and_boundaries() {
        let mut h = TestHost::new();
        for len in 0..=64 {
            let body = "a".repeat(len);
            let json = format!("\"{body}\"");
            let v = decode(json.as_bytes(), Some(true), 512, 0, &mut h).expect("plain");
            let Kind::Str(s) = v.kind() else {
                panic!("expected str");
            };
            assert_eq!(s.as_bytes(), body.as_bytes());
            assert!(s.is_valid_utf8());
            assert_eq!(s.is_interned(), len == 0);

            for pos in 0..len {
                let mut esc_json = String::with_capacity(len + 8);
                esc_json.push('"');
                esc_json.push_str(&body[..pos]);
                esc_json.push_str("\\n");
                esc_json.push_str(&body[pos + 1..]);
                esc_json.push('"');
                let v = decode(esc_json.as_bytes(), Some(true), 512, 0, &mut h).expect("esc");
                let mut expected = Vec::with_capacity(len);
                expected.extend_from_slice(&body.as_bytes()[..pos]);
                expected.push(b'\n');
                expected.extend_from_slice(&body.as_bytes()[pos + 1..]);
                assert!(matches!(v.kind(), Kind::Str(s) if s.as_bytes() == expected.as_slice()));

                let mut ctrl = Vec::with_capacity(len + 2);
                ctrl.push(b'"');
                ctrl.extend_from_slice(&body.as_bytes()[..pos]);
                ctrl.push(0x01);
                ctrl.extend_from_slice(&body.as_bytes()[pos + 1..]);
                ctrl.push(b'"');
                let e = decode(&ctrl, Some(true), 512, 0, &mut h)
                    .unwrap_err()
                    .json_error()
                    .expect("ctrl");
                assert_eq!(e.code, ErrorCode::CtrlChar);
            }
        }

        // Stack buffer boundary around 1024 bytes (1022..=1026 and 2000).
        for n in [1022, 1023, 1024, 1025, 1026, 2000] {
            let json = format!("\"{}\\n\"", "x".repeat(n));
            let v = decode(json.as_bytes(), Some(true), 512, 0, &mut h).expect("boundary");
            let mut expected = vec![b'x'; n];
            expected.push(b'\n');
            assert!(matches!(v.kind(), Kind::Str(s) if s.as_bytes() == expected.as_slice()));
        }
    }

    #[test]
    fn escapes_and_surrogate_pairs() {
        let mut h = TestHost::new();
        let v = decode(
            br#""\"\\\/\b\f\n\r\t\u0041\u00e9\u20AC\ud83d\ude00\uD800\uDC00\uDBFF\uDFFF""#,
            Some(true),
            512,
            0,
            &mut h,
        )
        .expect("escapes");
        let expected = "\"\\/\x08\x0c\n\r\tAé€😀\u{10000}\u{10FFFF}";
        assert!(matches!(v.kind(), Kind::Str(s) if s.as_bytes() == expected.as_bytes()));

        for bad in [
            br#""\ud83d""#.as_slice(),
            br#""\ude00""#,
            br#""\ud83d\u0041""#,
        ] {
            let e = decode(bad, Some(true), 512, 0, &mut h)
                .unwrap_err()
                .json_error()
                .expect("utf16");
            assert_eq!(e.code, ErrorCode::Utf16);
        }
        for bad in [br#""\u00g0""#.as_slice(), br#""\u12""#, br#""\x""#] {
            let e = decode(bad, Some(true), 512, 0, &mut h)
                .unwrap_err()
                .json_error()
                .expect("syntax");
            assert_eq!(e.code, ErrorCode::Syntax);
        }
    }

    #[test]
    fn exact_error_parity_with_iterative_parser() {
        let cases: &[(&[u8], i64)] = &[
            (b"-", 512),
            (br#"{"name": "value}"#, 512),
            (br#"{"name" "value"}"#, 512),
            (br#"{"name": "val",}"#, 512),
            (b"[1, 2, 3, 4, 5", 512),
            (b"[1, 2,]", 512),
            (b"[1,, 2]", 512),
            (b"{\"test\": \"\n\"}", 512),
            (b"[1}", 512),
            (br#"{"a":1]"#, 512),
            (b"[}", 512),
            (b"{]", 512),
            (b"{132", 512),
            (b"\n{\"\\u00FF\"_", 512),
            ("\n{\"\u{ff}\"_".as_bytes(), 512),
            (b"\"", 512),
            (br#"{"123": ""#, 512),
            (b"\"\0", 512),
            (b"[1] x", 512),
            (b"[1]\0", 512),
            (b"01", 512),
            (b"1.e5", 512),
            (b"1e+", 512),
            (b"\"\xff\"", 512),
            (b"[[1]]", 2),
            (b"[\x01", 1),
            (br#"[{"key1": 0, "\u1234": 1, "\u0000": 1}]"#, 512),
            (br#"{"a": 1, "\u0000b": [1, 2]}"#, 512),
        ];
        for &(input, depth) in cases {
            for assoc in [true, false] {
                let mut h_fast = TestHost::new();
                let mut h_unchecked = TestHost::new();
                let mut h_iter = TestHost::new();
                let r_fast = decode(input, Some(assoc), depth, 0, &mut h_fast);
                let r_unchecked =
                    decode_unchecked_oom(input, Some(assoc), depth, 0, &mut h_unchecked);
                let r_iter = decode_iterative(input, assoc, depth, 0, &mut h_iter);
                assert_eq!(
                    r_fast.as_ref().err().and_then(DecodeError::json_error),
                    r_iter.as_ref().err().and_then(DecodeError::json_error),
                    "fast parity mismatch for {input:?} assoc={assoc}"
                );
                assert_eq!(
                    r_unchecked.as_ref().err().and_then(DecodeError::json_error),
                    r_iter.as_ref().err().and_then(DecodeError::json_error),
                    "unchecked parity mismatch for {input:?} assoc={assoc}"
                );
            }
        }
    }

    /// `array_init()`: the first key decides between a list, with holes, and
    /// a hash.
    #[test]
    fn an_assoc_object_is_a_list_or_a_hash_by_its_first_key() {
        for (input, packed) in [
            (&br#"{"0":1,"1":2}"#[..], true),
            (br#"{"3":1,"5":2}"#, true),
            (br#"{"12":1}"#, false),
            (br#"{"-1":1}"#, false),
            (br#"{"a":1,"0":2}"#, false),
        ] {
            let mut h = TestHost::new();
            for v in [
                decode(input, Some(true), 512, 0, &mut h),
                decode_iterative(input, true, 512, 0, &mut h),
            ] {
                let v = v.expect("decode");
                let Kind::Array(a) = v.kind() else {
                    panic!("expected array");
                };
                assert_eq!(a.is_packed(), packed, "{input:?}");
            }
        }
    }
}
