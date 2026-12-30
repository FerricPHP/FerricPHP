// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The procedural `date_*()` functions on date objects and the methods they
//! are aliases of, run without a call frame (`php_vm::ext::DateInPlaceFn`,
//! `QuickMethodFn` and `QuickCallFn`).
//!
//! Each of them answers only the calls the framed handler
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
use php_vm::ext::{date_fn as op, QuickCallFn, QuickMethodFn};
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
pub(crate) fn call(_vm: &Vm, function: u8, args: &[&Value]) -> Option<Value> {
    run(function, php_runtime::Kinds::of(args).as_slice())
}

/// Method `F` ([`php_vm::ext::date_fn`]) of `o`: its function with the object
/// as the first argument.
fn method<const F: u8>(o: &Obj, args: &[Value]) -> Option<Value> {
    // `setTime()` takes the most arguments, four.
    let mut kinds = [Kind::Object(o); 5];
    for (kind, arg) in kinds.get_mut(1..=args.len())?.iter_mut().zip(args) {
        *kind = arg.kind();
    }
    run(F, &kinds[..=args.len()])
}

/// The date extension's [`php_vm::ext::QuickMethodResolverFn`]: the getters.
/// (The name `getName()` and a timestamp keep in the object are caches.)
pub(crate) fn quick_method(class: &[u8], name: &[u8]) -> Option<QuickMethodFn> {
    match (class, name) {
        (b"DateTime" | b"DateTimeImmutable", b"getTimestamp") => {
            Some(|o| method::<{ op::TIMESTAMP_GET }>(o, &[]))
        }
        (b"DateTime" | b"DateTimeImmutable", b"getOffset") => {
            Some(|o| method::<{ op::OFFSET_GET }>(o, &[]))
        }
        (b"DateTime" | b"DateTimeImmutable", b"getMicrosecond") => {
            Some(|o| with_date(o, |t| Value::Int(t.us)))
        }
        (b"DateTime" | b"DateTimeImmutable", b"getTimezone") => {
            Some(|o| method::<{ op::TIMEZONE_GET }>(o, &[]))
        }
        (b"DateTimeZone", b"getName") => Some(|o| method::<{ op::TIMEZONE_NAME_GET }>(o, &[])),
        _ => None,
    }
}

/// The date extension's [`php_vm::ext::QuickCallResolverFn`]: `format()`,
/// `diff()` and the setters of `DateTime`. Those of `DateTimeImmutable` are
/// `#[\NoDiscard]`, which the VM always gives a frame.
pub(crate) fn quick_call(class: &[u8], name: &[u8]) -> Option<QuickCallFn> {
    match (class, name) {
        (b"DateTime" | b"DateTimeImmutable", b"format") => Some(method::<{ op::FORMAT }>),
        (b"DateTime" | b"DateTimeImmutable", b"diff") => Some(method::<{ op::DIFF }>),
        (b"DateTime", b"setTimezone") => Some(method::<{ op::TIMEZONE_SET }>),
        (b"DateTime", b"setTimestamp") => Some(method::<{ op::TIMESTAMP_SET }>),
        (b"DateTime", b"setTime") => Some(method::<{ op::TIME_SET }>),
        (b"DateTime", b"setDate") => Some(method::<{ op::DATE_SET }>),
        _ => None,
    }
}

/// `function` ([`php_vm::ext::date_fn`]) of `args`.
fn run(function: u8, args: &[Kind<'_>]) -> Option<Value> {
    match (function, args) {
        (op::FORMAT, &[Kind::Object(o), Kind::Str(f)]) => {
            let s = with_date(o, |t| api::format_zstr(t, f.as_bytes()))?;
            Some(Value::Str(s))
        }
        (op::TIMESTAMP_GET, &[Kind::Object(o)]) => with_date(o, api::timestamp).map(Value::Int),
        (op::OFFSET_GET, &[Kind::Object(o)]) => with_date(o, |t| api::offset(t)).map(Value::Int),
        (op::TIMEZONE_GET, &[Kind::Object(o)]) => {
            let z = with_date(o, |t| api::timezone_of(t))?;
            Some(match z {
                Some(z) => Value::Object(new_tz_direct(z)?),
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
                    update_errors(e);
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
            Some(Value::Object(new_interval_direct(iv)?))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_with_a_quick_form() {
        for class in [&b"DateTime"[..], b"DateTimeImmutable"] {
            for name in [
                &b"getTimestamp"[..],
                b"getOffset",
                b"getMicrosecond",
                b"getTimezone",
            ] {
                assert!(quick_method(class, name).is_some());
            }
            for name in [&b"format"[..], b"diff"] {
                assert!(quick_call(class, name).is_some());
            }
            for name in [&b"setTimezone"[..], b"setTimestamp", b"setTime", b"setDate"] {
                assert_eq!(quick_call(class, name).is_some(), class == b"DateTime");
            }
            assert!(quick_method(class, b"modify").is_none());
            assert!(quick_call(class, b"modify").is_none());
        }
        assert!(quick_method(b"DateTimeZone", b"getName").is_some());
    }
}
