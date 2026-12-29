// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `array_push`, `array_pop`, `array_shift`, `array_unshift`,
//! `array_splice`.

use crate::util::{cannot_add_element, deref_owned, with_array, with_array_in_place};
use php_runtime::Kind;
use php_runtime::{PhpRef, RtResult, RuntimeContext, Value, ZArray};

fn len_i64(a: &ZArray) -> i64 {
    i64::try_from(a.len()).unwrap_or(i64::MAX)
}

/// `array_push(array &$array, mixed ...$values): int`.
pub fn array_push(array: &PhpRef, values: &[Value]) -> RtResult<i64> {
    array_push_owned(array, values.to_vec())
}

/// [`array_push`] of values the caller owns (the copies of the
/// arguments): each moved into the array, not copied again. The array is
/// written in place ([`with_array_in_place`]).
pub fn array_push_owned(array: &PhpRef, values: Vec<Value>) -> RtResult<i64> {
    with_array_in_place(array, "array_push", 1, "array", |a| {
        if values.is_empty() {
            a.separate_unwritten();
        } else {
            let t = a.make_mut();
            for v in values {
                t.push(v).map_err(|_| cannot_add_element())?;
            }
        }
        Ok(len_i64(a))
    })?
}

/// [`array_push`] of a single owned value: avoids allocating an
/// intermediate `Vec`.
pub fn array_push_one(array: &PhpRef, value: Value) -> RtResult<i64> {
    with_array_in_place(array, "array_push", 1, "array", |a| {
        a.make_mut().push(value).map_err(|_| cannot_add_element())?;
        Ok(len_i64(a))
    })?
}

/// [`array_push`] of non-reference values borrowed from the argument list:
/// avoids allocating an intermediate `Vec`.
///
/// The caller must ensure `values` contains no [`Value::Reference`], which
/// could alias `array` under [`with_array_in_place`].
pub fn array_push_plain(array: &PhpRef, values: &[Value]) -> RtResult<i64> {
    with_array_in_place(array, "array_push", 1, "array", |a| {
        if values.is_empty() {
            a.separate_unwritten();
        } else {
            let t = a.make_mut();
            for v in values {
                let elem = match v.kind() {
                    Kind::Int(i) => Value::Int(*i),
                    _ => v.clone(),
                };
                t.push(elem).map_err(|_| cannot_add_element())?;
            }
        }
        Ok(len_i64(a))
    })?
}

/// `array_pop(array &$array): mixed`.
pub fn array_pop(array: &PhpRef) -> RtResult<Value> {
    let v = with_array_in_place(array, "array_pop", 1, "array", |a| {
        if a.is_empty() {
            return Value::Null;
        }
        a.make_mut().pop().map(|(_, v)| v).unwrap_or_default()
    })?;
    // Read after the borrow ends: the element may be a reference to the
    // array's own variable.
    Ok(deref_owned(v))
}

/// `array_shift(array &$array): mixed`.
pub fn array_shift(array: &PhpRef) -> RtResult<Value> {
    let v = with_array_in_place(array, "array_shift", 1, "array", |a| {
        if a.is_empty() {
            return Value::Null;
        }
        a.make_mut().shift().unwrap_or_default()
    })?;
    Ok(deref_owned(v))
}

/// `array_unshift(array &$array, mixed ...$values): int`.
pub fn array_unshift(array: &PhpRef, values: &[Value]) -> RtResult<i64> {
    array_unshift_owned(array, values.to_vec())
}

/// [`array_unshift`] of values the caller owns: moved in, not copied
/// again; the array written in place ([`with_array_in_place`]).
pub fn array_unshift_owned(array: &PhpRef, values: Vec<Value>) -> RtResult<i64> {
    with_array_in_place(array, "array_unshift", 1, "array", |a| {
        let t = a.make_mut();
        t.unshift(values);
        t.reset();
        len_i64(a)
    })
}

/// [`array_unshift_owned`] of non-reference values borrowed from the
/// argument list: avoids allocating an intermediate `Vec`.
///
/// The caller must ensure `values` contains no [`Value::Reference`], which
/// could alias `array` under [`with_array_in_place`].
pub fn array_unshift_plain(array: &PhpRef, values: &[Value]) -> RtResult<i64> {
    with_array_in_place(array, "array_unshift", 1, "array", |a| {
        let t = a.make_mut();
        t.unshift_iter(values.iter().cloned());
        t.reset();
        len_i64(a)
    })
}

/// `array_splice(array &$array, int $offset, ?int $length = null, mixed $replacement = []): array`.
///
/// `replacement` is converted with `(array)` semantics when given.
pub fn array_splice<C: RuntimeContext + ?Sized>(
    ctx: &mut C,
    array: &PhpRef,
    offset: i64,
    length: Option<i64>,
    replacement: Option<&Value>,
) -> RtResult<ZArray> {
    let repl = match replacement {
        Some(v) => Some(v.to_array(ctx)?),
        None => None,
    };
    with_array(array, "array_splice", 1, "array", |a| {
        let num_in = len_i64(a);
        let length = length.unwrap_or(num_in);
        let removed = a
            .make_mut()
            .splice(offset, length, repl.as_deref(), true)
            .unwrap_or_default();
        Ok(ZArray::from_table(removed))
    })
}
