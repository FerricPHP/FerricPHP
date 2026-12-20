// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The procedural `date_*()` functions on date objects, run without a call
//! frame (`php_vm::ext::DateInPlaceFn`).
//!
//! Each function answers only the calls the framed handler
//! ([`crate::datetime`]) completes without a warning or an exception:
//! every value has the exact type its parameter takes (anything to be
//! coerced, rejected or counted is the framed call's), the objects are
//! initialised instances of the classes the parameters name, and the
//! operation succeeds. A call it cannot answer is declined before any
//! change is made, so the framed call that follows sees the object as it
//! was.
//!
//! ref: `ext/date/php_date.c` (`PHP_FUNCTION(date_format)`, `date_modify`,
//! `date_add`, `date_sub`, `date_timezone_set`, `date_time_set`,
//! `date_date_set`, `date_isodate_set`, `date_timestamp_set`,
//! `date_timestamp_get`, `date_offset_get`)

use php_date::api;
use php_date::Time;
use php_runtime::Kind;
use php_runtime::{Obj, Value, ZStr};
use php_vm::ext::date_fn as op;
use php_vm::object;
use php_vm::Vm;

use crate::common::{last_errors_value, update_errors};
use crate::objects::{
    new_interval_direct, new_tz_direct, with_time_interval, with_two_times, DateObj, TzObj,
};

/// Runs `f` on the time of `o`; `None` when `o` is not an initialised
/// date object.
fn with_date<R>(o: &Obj, f: impl FnOnce(&mut Time) -> R) -> Option<R> {
    object::internal::<DateObj, _>(o, |d| d.time.as_mut().map(f)).flatten()
}

/// Whether `o` is a `DateTime` (or a subclass of it): what the mutating
/// functions' `DateTime $object` takes, not a `DateTimeImmutable`.
fn is_mutable(o: &Obj) -> bool {
    object::class_of(o).instance_of_name(b"datetime")
}

/// `f` applied to the time of the `DateTime` `o`, which is the result.
fn mutate(o: &Obj, f: impl FnOnce(&mut Time)) -> Option<Value> {
    if !is_mutable(o) {
        return None;
    }
    with_date(o, f)?;
    Some(Value::Object(o.clone()))
}

/// [`php_vm::ext::DateInPlaceFn`].
pub(crate) fn call(vm: &Vm, function: u8, args: &[&Value]) -> Option<Value> {
    let kinds = php_runtime::Kinds::of(args);
    match (function, kinds.as_slice()) {
        (op::FORMAT, &[Kind::Object(o), Kind::Str(f)]) => {
            let s = with_date(o, |t| api::format(t, f.as_bytes()))?;
            Some(Value::Str(ZStr::from(s)))
        }
        (op::TIMESTAMP_GET, &[Kind::Object(o)]) => with_date(o, api::timestamp).map(Value::Int),
        (op::OFFSET_GET, &[Kind::Object(o)]) => with_date(o, |t| api::offset(t)).map(Value::Int),
        (op::TIMEZONE_GET, &[Kind::Object(o)]) => {
            let z = with_date(o, |t| api::timezone_of(t))?;
            Some(match z {
                Some(z) => Value::Object(new_tz_direct(vm, z)),
                None => Value::Bool(false),
            })
        }
        (op::TIMEZONE_NAME_GET, &[Kind::Object(o)]) => {
            let name = object::internal::<TzObj, _>(o, |s| {
                let z = s.tz.as_ref()?;
                Some(s.name.get_or_insert_with(|| ZStr::from(z.name())).clone())
            })
            .flatten()?;
            Some(Value::Str(name))
        }
        (op::GET_LAST_ERRORS, &[]) => Some(last_errors_value().unwrap_or(Value::Bool(false))),
        (op::MODIFY, &[Kind::Object(o), Kind::Str(s)]) => {
            if !is_mutable(o) {
                return None;
            }
            // A parse error leaves the time as it was; the framed call
            // warns.
            match with_date(o, |t| api::modify(t, s.as_bytes()))? {
                Ok(e) => {
                    update_errors(&e);
                    Some(Value::Object(o.clone()))
                }
                Err(_) => None,
            }
        }
        (op::ADD, &[Kind::Object(o), Kind::Object(iv)]) => {
            if !is_mutable(o) {
                return None;
            }
            with_time_interval(o, iv, api::add_assign)?;
            Some(Value::Object(o.clone()))
        }
        (op::SUB, &[Kind::Object(o), Kind::Object(iv)]) => {
            if !is_mutable(o) {
                return None;
            }
            // Subtracting a special relative interval warns, with the
            // time untouched (`sub_assign`): the framed call's.
            with_time_interval(o, iv, api::sub_assign)?.ok()?;
            Some(Value::Object(o.clone()))
        }
        (op::TIMEZONE_SET, &[Kind::Object(o), Kind::Object(z)]) => {
            if !is_mutable(o) || Obj::ptr_eq(o, z) {
                return None;
            }
            object::internal::<DateObj, _>(o, |d| {
                let t = d.time.as_mut()?;
                object::internal::<TzObj, _>(z, |s| {
                    s.tz.as_ref().map(|zone| api::set_timezone(t, zone))
                })
                .flatten()
            })
            .flatten()?;
            Some(Value::Object(o.clone()))
        }
        (op::TIME_SET, &[Kind::Object(o), Kind::Int(h), Kind::Int(i), ref rest @ ..]) => {
            let (s, us) = match rest {
                [] => (0, 0),
                &[Kind::Int(s)] => (*s, 0),
                &[Kind::Int(s), Kind::Int(us)] => (*s, *us),
                _ => return None,
            };
            mutate(o, |t| api::set_time(t, *h, *i, s, us))
        }
        (op::DATE_SET, &[Kind::Object(o), Kind::Int(y), Kind::Int(m), Kind::Int(d)]) => {
            mutate(o, |t| api::set_date(t, *y, *m, *d))
        }
        (op::ISODATE_SET, &[Kind::Object(o), Kind::Int(y), Kind::Int(w), ref rest @ ..]) => {
            let d = match rest {
                [] => 1,
                &[Kind::Int(d)] => *d,
                _ => return None,
            };
            mutate(o, |t| api::set_isodate(t, *y, *w, d))
        }
        (op::TIMESTAMP_SET, &[Kind::Object(o), Kind::Int(ts)]) => {
            mutate(o, |t| api::set_timestamp(t, *ts))
        }
        (op::DIFF, &[Kind::Object(o), Kind::Object(other), ref rest @ ..]) => {
            let absolute = match rest {
                [] => false,
                &[Kind::Bool(b)] => *b,
                _ => return None,
            };
            // Two distinct initialised date objects (the same one twice is
            // the framed call's).
            let iv = with_two_times(o, other, |t1, t2| api::diff(t1, t2, absolute))?;
            Some(Value::Object(new_interval_direct(vm, iv)))
        }
        _ => None,
    }
}
