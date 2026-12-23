// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `json_decode()` and `json_validate()` (`php_json_decode_ex`,
//! `php_json_validate_ex`).

use crate::error::{DecodeError, ErrorCode, JsonError};
use crate::flags::OBJECT_AS_ARRAY;
use crate::host::JsonHost;
use crate::parser::{ActionError, ParseError, Parser, Scalar, Sink, ValidateSink};
use php_runtime::{ArrayKey, HashTable, KeyRef, Value, ZArray, ZStr};
use std::collections::hash_map::{Entry, HashMap};

/// The decoding sink (`default_parser_methods`).
struct DecodeSink<'h> {
    host: &'h mut dyn JsonHost,
    assoc: bool,
}

/// An object under construction.
enum ObjectBuilder {
    /// `JSON_OBJECT_AS_ARRAY`: a symbol table, and where its integer keys
    /// are once too many collided ([`assoc_update`]).
    Assoc(HashTable, Option<HashMap<i64, u32>>),
    /// A `stdClass` created by the host.
    Std(Value),
}

/// From this many members on, an object's integer keys are checked for
/// collisions: below, walking them all each time costs little.
const COLLISION_CHECK_FROM: usize = 1024;
/// More colliding keys than ordinary ones ever have.
const COLLISION_LIMIT: u32 = 64;

/// `zend_symtable_update()` with a key from the document: numeric keys
/// become integers. An integer key is its own hash, so a document can make
/// all of them collide, and in php-src a megabyte of such keys takes seconds
/// (each is compared with all before it). Once they do, a map with a random
/// hash says which keys are there.
fn assoc_update(
    table: &mut HashTable,
    ints: &mut Option<HashMap<i64, u32>>,
    key: ZStr,
    value: Value,
) {
    let key = ArrayKey::from_zstr_owned(key);
    let k = match key.kind() {
        KeyRef::Int(&k) if table.len() >= COLLISION_CHECK_FROM => k,
        _ => {
            table.insert(key, value);
            return;
        }
    };
    if ints.is_none() && table.int_chain_exceeds(k, COLLISION_LIMIT) {
        *ints = Some(table.int_key_positions().into_iter().collect());
    }
    let Some(ints) = ints else {
        table.insert_int(k, value);
        return;
    };
    match ints.entry(k) {
        Entry::Occupied(at) => {
            table.replace_at(*at.get(), value);
        }
        Entry::Vacant(at) => {
            at.insert(table.add_new_int(k, value));
        }
    }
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
        HashTable::new()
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
            Ok(ObjectBuilder::Assoc(
                HashTable::with_capacity_mixed(8),
                None,
            ))
        } else {
            self.host
                .new_std_class()
                .map(ObjectBuilder::Std)
                .map_err(ActionError::Exception)
        }
    }

    fn object_update(
        &mut self,
        object: &mut ObjectBuilder,
        key: ZStr,
        value: Value,
    ) -> Result<(), ActionError> {
        match object {
            ObjectBuilder::Assoc(table, ints) => {
                assoc_update(table, ints, key, value);
                Ok(())
            }
            ObjectBuilder::Std(obj) => {
                if key.as_bytes().first() == Some(&0) {
                    return Err(ActionError::Json(ErrorCode::InvalidPropertyName));
                }
                self.host
                    .std_class_write(obj, key, value)
                    .map_err(ActionError::Exception)
            }
        }
    }

    fn object_finish(&mut self, object: ObjectBuilder) -> Value {
        match object {
            ObjectBuilder::Assoc(table, _) => Value::Array(ZArray::from_table(table)),
            ObjectBuilder::Std(obj) => obj,
        }
    }

    fn reserve_string(&mut self, bytes: usize) -> bool {
        self.host.json_try_reserve(bytes)
    }

    fn aborted(&mut self) -> bool {
        self.host.json_oom_pending()
    }
}

/// Clamps a `zend_long` depth to the C `int` the parser stores.
fn int_depth(depth: i64) -> i64 {
    depth.clamp(i64::from(i32::MIN), i64::from(i32::MAX))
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
    if input.is_empty() {
        return Err(DecodeError::Json(JsonError::new(ErrorCode::Syntax)));
    }
    let mut options = flags;
    match assoc {
        Some(true) => options |= OBJECT_AS_ARRAY,
        Some(false) => options &= !OBJECT_AS_ARRAY,
        None => {}
    }
    let sink = DecodeSink {
        host,
        assoc: options & OBJECT_AS_ARRAY != 0,
    };
    Parser::new(input, options, int_depth(depth), sink, false)
        .parse()
        .map_err(|e| match e {
            ParseError::Json(j) => DecodeError::Json(j),
            ParseError::Exception(ex) => DecodeError::Exception(ex),
        })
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
mod tests {
    use super::*;

    /// The table is the one plain updates make, whether the collisions are
    /// noticed early, late or repeated, and it takes no quadratic time.
    #[test]
    fn colliding_integer_keys_make_the_same_table() {
        let mut keys: Vec<String> = (1..=1500_i64).map(|i| i.to_string()).collect();
        keys.push("name".into());
        keys.extend((1..=3000_i64).map(|i| (i << 32).to_string()));
        keys.extend((1..=3000_i64).rev().map(|i| (i << 32).to_string()));
        keys.extend(["7".into(), "name".into(), "-5".into(), "007".into()]);
        let (mut a, mut b, mut ints) = (HashTable::new(), HashTable::new(), None);
        for (n, k) in (0_i64..).zip(&keys) {
            let key = || ZStr::from(k.as_str());
            assoc_update(&mut a, &mut ints, key(), Value::Int(n));
            b.insert(ArrayKey::from_zstr_owned(key()), Value::Int(n));
        }
        assert!(ints.is_some());
        let list = |t: HashTable| -> Vec<(ArrayKey, i64)> {
            t.iter()
                .map(|(k, v)| (k.clone(), v.as_int().unwrap()))
                .collect()
        };
        assert_eq!(a.len(), 4503);
        assert_eq!(list(a), list(b));
    }

    #[test]
    fn a_large_document_of_colliding_keys_is_linear() {
        let (mut t, mut ints) = (HashTable::new(), None);
        for i in 0..400_000_i64 {
            assoc_update(
                &mut t,
                &mut ints,
                ZStr::from((i << 32).to_string()),
                Value::Null,
            );
        }
        assert_eq!(t.len(), 400_000);
    }
}
