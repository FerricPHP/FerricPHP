// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `DateInterval` and `date_interval_*()`.

use php_date::api::{self, DateStringIntervalError, Interval, IntervalKind};
use php_date::{RelTime, UNSET};
use php_runtime::{Kind, Owned};
use php_runtime::{Obj, PropertyPurpose, Value, ZArray, ZStr};
use php_vm::ext::{acc, Args, ClassBuilder, ClassHooks, ModuleBuilder, PropCtx, VmResult};
use php_vm::object;
use php_vm::Vm;

use crate::common::{dval_to_lval, get_str, lossy, to_php};
use crate::datetime::{
    add_common_properties, clone_hook, obj_arg, restore_custom, wakeup_deprecation,
};
use crate::objects::{
    class, instantiate, interval_of, new_interval, require_interval, set_interval, std_props,
    sync_interval_props, IntervalObj,
};

/// The properties backed by the native interval.
const INTERNAL_PROPS: [&str; 11] = [
    "date_string",
    "from_string",
    "y",
    "m",
    "d",
    "h",
    "i",
    "s",
    "f",
    "invert",
    "days",
];

fn construct(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let s = a.str(0);
    match api::interval_from_iso(s.as_bytes()) {
        Ok(iv) => {
            set_interval(&a.this_obj(), Some(iv));
            Ok(Value::Null)
        }
        Err(m) => Err(vm.throw("DateMalformedIntervalStringException", &lossy(&m))),
    }
}

fn create_from_date_string(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let s = a.str(0);
    match api::interval_from_date_string(s.as_bytes()) {
        Ok(iv) => Ok(Value::Object(new_interval(vm, iv)?)),
        Err(DateStringIntervalError::BadFormat(m) | DateStringIntervalError::NonRelative(m)) => {
            Err(vm.throw("DateMalformedIntervalStringException", &lossy(&m)))
        }
    }
}

fn date_interval_create_from_date_string(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let s = a.str(0);
    match api::interval_from_date_string(s.as_bytes()) {
        Ok(iv) => Ok(Value::Object(new_interval(vm, iv)?)),
        Err(DateStringIntervalError::BadFormat(m) | DateStringIntervalError::NonRelative(m)) => {
            vm.php_warning(&lossy(&m))?;
            Ok(Value::Bool(false))
        }
    }
}

fn format(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (o, n) = match &a.this {
        Some(o) => (o.clone(), 0),
        None => (obj_arg(a, 0).unwrap_or_else(|| a.this_obj()), 1),
    };
    let f = a.str(n);
    let iv = require_interval(vm, &o)?;
    Ok(Value::Str(ZStr::from(iv.format(f.as_bytes()))))
}

/// `date_interval_object_to_hash()`.
fn add_interval_props(props: &mut ZArray, iv: &Interval) {
    if let Owned::Array(d) = to_php(&iv.props()).into_owned() {
        for (k, v) in &d {
            props.make_mut().insert(k.clone(), v.clone());
        }
    }
}

/// `zval_get_long()` for the hash restore (silent).
fn get_long(vm: &mut Vm, v: &Value) -> VmResult<i64> {
    vm.value_to_int(v)
}

/// Whether `v`'s type is at most `IS_STRING` (scalar or null).
fn scalar(v: &Value) -> bool {
    matches!(
        v.kind(),
        Kind::Undef | Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Float(_) | Kind::Str(_)
    )
}

/// `strtoll()` of the string form of `v` (`DATE_A64I`).
fn a64i(vm: &mut Vm, v: &Value) -> VmResult<i64> {
    let s = vm.value_to_string(v)?;
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let neg = i < b.len() && b[i] == b'-';
    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
        i += 1;
    }
    let mut n: i64 = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        let digit = i64::from(b[i] - b'0');
        n = if neg {
            n.saturating_mul(10).saturating_sub(digit)
        } else {
            n.saturating_mul(10).saturating_add(digit)
        };
        i += 1;
    }
    Ok(n)
}

/// `php_date_interval_initialize_from_hash()`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn from_hash(vm: &mut Vm, h: &ZArray) -> VmResult<Interval> {
    if let Some(Owned::Str(s)) = get_str(h, "date_string").cloned().map(Value::into_owned) {
        return match Interval::from_date_string_property(s.as_bytes()) {
            Ok(iv) => Ok(iv),
            Err(m) => Err(vm.throw("Error", &lossy(&m))),
        };
    }
    let mut r = RelTime::default();
    let long = |vm: &mut Vm, key: &str, def: i64| -> VmResult<i64> {
        match get_str(h, key).cloned() {
            Some(v) if scalar(&v) => get_long(vm, &v),
            _ => Ok(def),
        }
    };
    r.y = long(vm, "y", -1)?;
    r.m = long(vm, "m", -1)?;
    r.d = long(vm, "d", -1)?;
    r.h = long(vm, "h", -1)?;
    r.i = long(vm, "i", -1)?;
    r.s = long(vm, "s", -1)?;
    if let Some(v) = get_str(h, "f").map(Value::deref) {
        let f = vm.value_to_float(&v)? * 1_000_000.0;
        r.us = dval_to_lval(vm, f)?;
    }
    r.weekday = long(vm, "weekday", -1)? as i32;
    r.weekday_behavior = long(vm, "weekday_behavior", -1)? as i32;
    r.first_last_day_of = long(vm, "first_last_day_of", -1)? as i32;
    r.invert = long(vm, "invert", 0)? as i32;
    r.days = match get_str(h, "days") {
        Some(v) if v.as_bool() == Some(false) => UNSET,
        Some(v) if scalar(v) => a64i(vm, v)?,
        _ => -1,
    };
    r.special_type = long(vm, "special_type", 0)? as u32;
    r.special_amount = match get_str(h, "special_amount").cloned() {
        Some(v) if scalar(&v) => a64i(vm, &v)?,
        _ => -1,
    };
    r.have_weekday_relative = long(vm, "have_weekday_relative", 0)? as u32 != 0;
    r.have_special_relative = long(vm, "have_special_relative", 0)? as u32 != 0;
    let kind = match get_str(h, "civil_or_wall").map(Value::deref) {
        Some(v) if get_long(vm, &v)? == 2 => IntervalKind::Wall,
        _ => IntervalKind::Civil,
    };
    Ok(Interval {
        rel: r,
        kind,
        from_string: false,
        date_string: None,
    })
}

fn set_state(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let h = a.array(0);
    let cls = class(vm, "DateInterval");
    let o = instantiate(vm, &cls)?;
    let iv = from_hash(vm, &h)?;
    set_interval(&o, Some(iv));
    Ok(Value::Object(o))
}

fn serialize(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let o = a.this_obj();
    let iv = require_interval(vm, &o)?;
    let mut out = ZArray::new();
    add_interval_props(&mut out, &iv);
    add_common_properties(&mut out, &o);
    Ok(Value::Array(out))
}

fn unserialize(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let o = a.this_obj();
    let h = a.array(0);
    let iv = from_hash(vm, &h)?;
    set_interval(&o, Some(iv));
    restore_custom(vm, &o, &h, &INTERNAL_PROPS)?;
    Ok(Value::Null)
}

fn wakeup(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    wakeup_deprecation(vm, "DateInterval")?;
    let o = a.this_obj();
    let h = std_props(&o);
    let iv = from_hash(vm, &h)?;
    set_interval(&o, Some(iv));
    Ok(Value::Null)
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

fn create_hook(_vm: &mut Vm, o: &Obj) -> VmResult<()> {
    object::set_internal(o, IntervalObj::default());
    Ok(())
}

/// `date_object_get_properties_interval()`.
fn properties_for(_vm: &mut Vm, o: &Obj, purpose: PropertyPurpose) -> VmResult<Option<ZArray>> {
    // php-src: only DatePeriod answers ZEND_PROP_PURPOSE_GET_OBJECT_VARS;
    // everything else falls back to `get_properties`.
    if purpose == PropertyPurpose::GetObjectVars {
        return Ok(None);
    }
    if purpose == PropertyPurpose::Debug && object::class_of(o).magic.debug_info.is_some() {
        return Ok(None);
    }
    // php-src's default `get_properties_for` runs `get_properties`, which
    // leaves the table filled for later property reads.
    sync_interval_props(o);
    let mut props = std_props(o);
    if let Some(iv) = interval_of(o) {
        add_interval_props(&mut props, &iv);
    }
    Ok(Some(props))
}

/// `date_object_get_properties_interval()`: fills the property table with
/// the interval's fields, then lets the standard handling read it.
#[allow(clippy::unnecessary_wraps)] // ClassHooks::get_properties signature
fn get_properties(_vm: &mut Vm, o: &Obj) -> VmResult<Option<ZArray>> {
    sync_interval_props(o);
    Ok(None)
}

/// `date_interval_read_property()`.
fn read_property(_vm: &mut Vm, o: &Obj, name: &ZStr) -> VmResult<Option<Value>> {
    // The names the interval answers for, told by their bytes (checking
    // every name for UTF-8 first cost more than the read: Carbon reads
    // these a thousand times a page).
    let n = match name.as_bytes() {
        b"y" => "y",
        b"m" => "m",
        b"d" => "d",
        b"h" => "h",
        b"i" => "i",
        b"s" => "s",
        b"f" => "f",
        b"invert" => "invert",
        b"days" => "days",
        _ => return Ok(None),
    };
    // Read in place: the interval is not cloned for one field.
    Ok(
        object::internal::<IntervalObj, _>(o, |s| s.iv.as_ref().and_then(|iv| iv.read_prop(n)))
            .flatten()
            .map(|v| to_php(&v)),
    )
}

/// `date_interval_write_property()`.
fn write_property(vm: &mut Vm, o: &Obj, name: &ZStr, v: &Value) -> VmResult<bool> {
    let Some(mut iv) = interval_of(o) else {
        return Ok(false);
    };
    let n = name.as_bytes();
    if n == b"f" {
        let f = vm.value_to_float(v)? * 1_000_000.0;
        iv.rel.us = dval_to_lval(vm, f)?;
    } else if matches!(n, b"y" | b"m" | b"d" | b"h" | b"i" | b"s" | b"invert") {
        let i = vm.value_to_int(v)?;
        iv.write_prop(&lossy(n), i);
    } else {
        return Ok(false);
    }
    set_interval(o, Some(iv));
    Ok(true)
}

/// `date_interval_has_property()`.
fn has_property(vm: &mut Vm, o: &Obj, name: &ZStr, check_empty: bool) -> VmResult<Option<bool>> {
    let Some(v) = read_property(vm, o, name)? else {
        return Ok(None);
    };
    if vm.property_context() == PropCtx::Exists {
        return Ok(Some(true));
    }
    if check_empty {
        Ok(Some(vm.value_to_bool(&v)?))
    } else {
        Ok(Some(!v.is_null()))
    }
}

/// `date_interval_compare_objects()`.
fn compare(vm: &mut Vm, a: &Value, b: &Value) -> VmResult<Option<i32>> {
    let (Kind::Object(x), Kind::Object(y)) = (a.kind(), b.kind()) else {
        return Ok(None);
    };
    if !object::has_internal::<IntervalObj>(x) || !object::has_internal::<IntervalObj>(y) {
        return Ok(None);
    }
    crate::timezone::warn(vm, api::messages::CANNOT_COMPARE_INTERVALS)?;
    Ok(Some(1))
}

/// Registers `DateInterval` and its functions.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    let vm = m.vm();
    let p = acc::PUBLIC;
    let ps = acc::PUBLIC | acc::STATIC;
    ClassBuilder::new("DateInterval")
        .method("__construct(string $duration)", p, construct)
        .method(
            "createFromDateString(string $datetime): DateInterval",
            ps,
            create_from_date_string,
        )
        .method("format(string $format): string", p, format)
        .method("__serialize(): array", p, serialize)
        .method("__unserialize(array $data): void", p, unserialize)
        .method("__wakeup(): void", p, wakeup)
        .method("__set_state(array $array): static", ps, set_state)
        .hooks(ClassHooks {
            create: Some(create_hook),
            clone: Some(clone_hook),
            properties_for: Some(properties_for),
            get_properties: Some(get_properties),
            read_property: Some(read_property),
            write_property: Some(write_property),
            has_property: Some(has_property),
            compare: Some(compare),
            ..ClassHooks::default()
        })
        .register(vm);

    m.function_static(
        "date_interval_create_from_date_string(string $datetime): DateInterval|false",
        date_interval_create_from_date_string,
    )
    .function_static(
        "date_interval_format(DateInterval $object, string $format): string",
        format,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use php_vm::VmOptions;

    #[test]
    fn restore_signed_i64_fields() {
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        for (s, expected) in [
            (&b"-9223372036854775808"[..], i64::MIN),
            (&b"-9223372036854775809"[..], i64::MIN),
            (&b"-999999999999999999999999"[..], i64::MIN),
            (&b"9223372036854775807"[..], i64::MAX),
            (&b"9223372036854775808"[..], i64::MAX),
            (&b"\x0b-9223372036854775808tail"[..], i64::MIN),
            (&b"\r\n\t\x0c +12.5"[..], 12),
            (&b"--1"[..], 0),
            (&b"\0-12"[..], 0),
            (&b"1e3"[..], 1),
        ] {
            let mut h = ZArray::new();
            crate::common::set_str(&mut h, "days", Value::Str(ZStr::from(s)));
            crate::common::set_str(&mut h, "special_amount", Value::Str(ZStr::from(s)));
            let iv = from_hash(&mut vm, &h).unwrap();
            assert_eq!(iv.rel.days, expected, "{s:?}");
            assert_eq!(iv.rel.special_amount, expected, "{s:?}");
        }
    }

    #[test]
    fn restore_unsigned_relative_fields() {
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        for (value, narrowed, enabled) in [
            (0, 0, false),
            (-1, u32::MAX, true),
            (4_294_967_296, 0, false),
            (4_294_967_297, 1, true),
            (-4_294_967_295, 1, true),
            (i64::MIN, 0, false),
            (i64::MAX, u32::MAX, true),
        ] {
            let mut h = ZArray::new();
            for name in [
                "special_type",
                "have_weekday_relative",
                "have_special_relative",
            ] {
                crate::common::set_str(&mut h, name, Value::Int(value));
            }
            let iv = from_hash(&mut vm, &h).unwrap();
            assert_eq!(iv.rel.special_type, narrowed);
            assert_eq!(iv.rel.have_weekday_relative, enabled);
            assert_eq!(iv.rel.have_special_relative, enabled);
        }
    }
}
