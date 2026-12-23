// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Request state shared by the date functions and classes (`DATEG()`),
//! value conversion helpers and small utilities.

use std::cell::RefCell;
use std::sync::Arc;

use php_date::api;
use php_date::parse::Errors;
use php_date::time::{Time, ZoneType, FIRST_DAY_OF_MONTH, SPECIAL_WEEKDAY};
use php_date::tz::{self, TzInfo};
use php_date::UNSET;
use php_runtime::{ArrayKey, Value, ZArray, ZStr};
use php_vm::ext::VmResult;
use php_vm::Vm;

/// `E_WARNING`.
pub(crate) const E_WARNING: i64 = 2;
/// `E_DEPRECATED`.
pub(crate) const E_DEPRECATED: i64 = 8192;

thread_local! {
    /// `DATEG(last_errors)`, with the array `date_get_last_errors()` returns
    /// for it once built (the same value on every call until the next parse).
    static LAST_ERRORS: RefCell<Option<(Errors, Option<Value>)>> = const { RefCell::new(None) };
}

/// Clears the per-request state (`RSHUTDOWN`).
pub(crate) fn reset_request_state() {
    php_date::state::reset();
    LAST_ERRORS.with(|e| *e.borrow_mut() = None);
}

/// Worker mode: a client's request leaves neither its
/// `date_default_timezone_set()` nor its `date_get_last_errors()`; a zone
/// the worker script set before stays.
pub(crate) fn worker_request(phase: php_vm::ext::WorkerPhase) {
    use php_vm::ext::WorkerPhase;
    thread_local! {
        static BEFORE: RefCell<Option<String>> = const { RefCell::new(None) };
    }
    match phase {
        WorkerPhase::Begin => BEFORE.set(php_date::state::override_name()),
        WorkerPhase::End => {
            php_date::state::restore_override(BEFORE.take());
            LAST_ERRORS.with(|e| *e.borrow_mut() = None);
        }
        WorkerPhase::IniRestored => {}
    }
}

/// Sets `DATEG(timezone)`.
pub(crate) fn set_tz_override(name: &str) {
    php_date::state::set_override(name);
}

/// `update_errors_warnings()`: remembers the parse messages for
/// `date_get_last_errors()` (only when there are any).
pub(crate) fn update_errors(e: Errors) {
    let v = if e.is_empty() { None } else { Some((e, None)) };
    LAST_ERRORS.with(|l| *l.borrow_mut() = v);
}

/// Forgets the last parse messages.
#[cfg(test)]
pub(crate) fn clear_errors() {
    LAST_ERRORS.with(|l| *l.borrow_mut() = None);
}

/// The `date_get_last_errors()` array for `DATEG(last_errors)`; `None` when
/// there were no messages.
pub(crate) fn last_errors_value() -> Option<Value> {
    LAST_ERRORS.with(|l| {
        let mut l = l.borrow_mut();
        let (e, cached) = l.as_mut()?;
        if cached.is_none() {
            *cached = api::last_errors(e).map(|v| to_php(&v));
        }
        cached.clone()
    })
}

/// `guess_timezone()`: the override, else a valid `date.timezone`, else UTC.
pub(crate) fn default_tz_name(vm: &Vm) -> String {
    if let Some(n) = php_date::state::override_name() {
        if !n.is_empty() {
            return n;
        }
    }
    if let Some(v) = vm.ini_string("date.timezone") {
        if let Ok(s) = std::str::from_utf8(&v) {
            if !s.is_empty() && tz::is_valid_id(s) {
                return s.to_string();
            }
        }
    }
    "UTC".to_string()
}

/// `get_timezone_info()`.
pub(crate) fn default_tz(vm: &mut Vm) -> VmResult<Arc<TzInfo>> {
    match php_date::state::default_tz_at(vm.ini.generation(), || vm.ini.get("date.timezone")) {
        Some(t) => Ok(t),
        None => Err(vm.throw(
            "DateError",
            "Timezone database is corrupt. Please file a bug report as this should never happen",
        )),
    }
}

pub(crate) use php_date::state::now;

/// `php_time()`.
pub(crate) fn php_time() -> i64 {
    php_date::state::php_time()
}

/// Converts a `php-date` result tree into a PHP value.
pub(crate) fn to_php(v: &api::Value) -> Value {
    match v {
        api::Value::Null => Value::Null,
        api::Value::Bool(b) => Value::Bool(*b),
        api::Value::Int(i) => Value::Int(*i),
        api::Value::Float(f) => Value::Float(*f),
        api::Value::Str(s) => Value::Str(ZStr::from(s.as_str())),
        api::Value::Array(items) => {
            let mut a = ZArray::new();
            let t = a.make_mut();
            for (k, v) in items {
                let key = match k {
                    api::Key::Int(i) => ArrayKey::Int(*i),
                    api::Key::Str(s) => ArrayKey::Str(ZStr::from(s.as_str())),
                };
                t.insert(key, to_php(v));
            }
            Value::Array(a)
        }
    }
}

/// `php_date_do_return_parsed_time()`: the `date_parse()` array built in
/// place (the same entries as [`api::parsed_time_value`] converted by
/// [`to_php`], without the intermediate tree).
#[allow(clippy::cast_precision_loss)]
pub(crate) fn parsed_time_to_php(t: &Time, e: &Errors) -> Value {
    fn long_or_false(v: i64) -> Value {
        if v == UNSET {
            Value::Bool(false)
        } else {
            Value::Int(v)
        }
    }
    fn messages(msgs: &[php_date::parse::Message]) -> Value {
        if msgs.is_empty() {
            // `array_init(&element)`, nothing added.
            return Value::Array(ZArray::init());
        }
        let mut a = ZArray::with_capacity(msgs.len());
        let h = a.make_mut();
        for m in msgs {
            h.insert(ArrayKey::Int(m.position), Value::Str(ZStr::from(m.message)));
        }
        Value::Array(a)
    }
    let mut v = ZArray::with_capacity(16);
    let h = v.make_mut();
    let mut put = |k: &str, val: Value| h.add_new_str(ZStr::from(k), val);
    put("year", long_or_false(t.y));
    put("month", long_or_false(t.m));
    put("day", long_or_false(t.d));
    put("hour", long_or_false(t.h));
    put("minute", long_or_false(t.i));
    put("second", long_or_false(t.s));
    put(
        "fraction",
        if t.us == UNSET {
            Value::Bool(false)
        } else {
            Value::Float(t.us as f64 / 1_000_000.0)
        },
    );
    put(
        "warning_count",
        Value::Int(i64::try_from(e.warnings.len()).unwrap_or(0)),
    );
    put("warnings", messages(&e.warnings));
    put(
        "error_count",
        Value::Int(i64::try_from(e.errors.len()).unwrap_or(0)),
    );
    put("errors", messages(&e.errors));
    put("is_localtime", Value::Bool(t.is_localtime));
    if t.is_localtime {
        put("zone_type", long_or_false(t.zone_type.as_i64()));
        match t.zone_type {
            ZoneType::Offset => {
                put("zone", long_or_false(t.z));
                put("is_dst", Value::Bool(t.dst != 0));
            }
            ZoneType::Id => {
                if let Some(a) = &t.tz_abbr {
                    put("tz_abbr", Value::Str(ZStr::from(a.as_str())));
                }
                if let Some(tz) = &t.tz_info {
                    put("tz_id", Value::Str(ZStr::from(tz.name.as_str())));
                }
            }
            ZoneType::Abbr => {
                put("zone", long_or_false(t.z));
                put("is_dst", Value::Bool(t.dst != 0));
                put(
                    "tz_abbr",
                    Value::Str(ZStr::from(t.tz_abbr.as_deref().unwrap_or_default())),
                );
            }
            ZoneType::None => {}
        }
    }
    if t.have_relative {
        let r = &t.relative;
        let mut rel = ZArray::with_capacity(8);
        {
            let h = rel.make_mut();
            let mut put = |k: &str, val: Value| h.add_new_str(ZStr::from(k), val);
            put("year", Value::Int(r.y));
            put("month", Value::Int(r.m));
            put("day", Value::Int(r.d));
            put("hour", Value::Int(r.h));
            put("minute", Value::Int(r.i));
            put("second", Value::Int(r.s));
            if r.have_weekday_relative {
                put("weekday", Value::Int(i64::from(r.weekday)));
            }
            if r.have_special_relative && r.special_type == SPECIAL_WEEKDAY {
                put("weekdays", Value::Int(r.special_amount));
            }
            if r.first_last_day_of != 0 {
                let key = if r.first_last_day_of == FIRST_DAY_OF_MONTH {
                    "first_day_of_month"
                } else {
                    "last_day_of_month"
                };
                put(key, Value::Bool(true));
            }
        }
        put("relative", Value::Array(rel));
    }
    Value::Array(v)
}

/// Lossy UTF-8 view of bytes for messages.
pub(crate) fn lossy(b: &[u8]) -> String {
    php_runtime::message::text(b).into_owned()
}

/// A string-keyed lookup in a PHP array.
pub(crate) fn get_str<'a>(a: &'a ZArray, key: &str) -> Option<&'a Value> {
    a.get(&ArrayKey::Str(ZStr::from(key)))
}

/// Inserts `key => v` (string key, `zend_hash_str_update`).
pub(crate) fn set_str(a: &mut ZArray, key: &str, v: Value) {
    a.make_mut().insert(ArrayKey::Str(ZStr::from(key)), v);
}

/// `zend_strtod` on an INI string (leading float, 0 when none).
pub(crate) fn strtod(s: &[u8]) -> f64 {
    let s = std::str::from_utf8(s).unwrap_or("").trim_start();
    let b = s.as_bytes();
    let mut end = 0;
    let mut seen_digit = false;
    if end < b.len() && (b[end] == b'+' || b[end] == b'-') {
        end += 1;
    }
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
        seen_digit = true;
    }
    if end < b.len() && b[end] == b'.' {
        end += 1;
        while end < b.len() && b[end].is_ascii_digit() {
            end += 1;
            seen_digit = true;
        }
    }
    if seen_digit && end < b.len() && (b[end] == b'e' || b[end] == b'E') {
        let mut e = end + 1;
        if e < b.len() && (b[e] == b'+' || b[e] == b'-') {
            e += 1;
        }
        if e < b.len() && b[e].is_ascii_digit() {
            while e < b.len() && b[e].is_ascii_digit() {
                e += 1;
            }
            end = e;
        }
    }
    if !seen_digit {
        return 0.0;
    }
    s[..end].parse().unwrap_or(0.0)
}

/// `zend_dval_to_lval()`: warns about non-representable floats and wraps
/// like the engine does.
pub(crate) fn dval_to_lval(vm: &mut Vm, d: f64) -> VmResult<i64> {
    use php_runtime::convert::{double_fits_long, dval_to_lval_silent};
    if !d.is_finite() || !double_fits_long(d) {
        vm.raise(
            E_WARNING,
            &format!(
                "The float {} is not representable as an int, cast occurred",
                php_runtime::float::format_double_h(d, -1)
            ),
        )?;
    }
    Ok(dval_to_lval_silent(d))
}

/// An INI value as a float (`zend_ini_double`).
pub(crate) fn ini_double(vm: &Vm, name: &str) -> f64 {
    vm.ini_string(name).map_or(0.0, |v| strtod(&v))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};

    #[test]
    fn strtod_prefixes() {
        assert!((strtod(b"31.7667") - 31.7667).abs() < 1e-12);
        assert!((strtod(b"90.833333") - 90.833_333).abs() < 1e-12);
        assert!((strtod(b"-1.5e2x") + 150.0).abs() < 1e-12);
        assert!(strtod(b"abc").abs() < f64::EPSILON);
    }

    #[test]
    fn errors_state() {
        clear_errors();
        assert!(last_errors_value().is_none());
        let (_, e) = php_date::parse::strtotime(b"foo");
        update_errors(e);
        assert!(last_errors_value().is_some());
        update_errors(Errors::default());
        assert!(last_errors_value().is_none());
    }

    #[test]
    fn parsed_time_matches_tree() {
        for s in [
            "2006-12-12 10:00:00.5 +1 week",
            "foo bar",
            "next monday 12:00 Europe/Amsterdam",
            "last day of next month CEST",
            "2006-12-12 +02:00",
            "10 weekdays",
            "",
        ] {
            let (t, e) = php_date::parse::strtotime(s.as_bytes());
            assert_eq!(
                parsed_time_to_php(&t, &e),
                to_php(&api::date_parse(s.as_bytes())),
                "{s}"
            );
        }
    }

    #[test]
    fn conversion() {
        let v = api::date_parse(b"2006-12-12");
        let Owned::Array(a) = to_php(&v).into_owned() else {
            panic!("array expected")
        };
        assert!(matches!(
            get_str(&a, "year").map(Value::kind),
            Some(Kind::Int(2006))
        ));
    }
}
