// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `MessageFormatter` and the `msgfmt_*()` functions.

use php_intl::calendar::{IntlCalendar, PhpDateTime};
use php_intl::msgformat::{
    self as lib, ArgKind, MessageFormatter, MsgKey, MsgParsed, MsgValue, PreparedArg,
};
use php_runtime::{ArrayKey, Obj, Value, ZArray, ZStr};
#[allow(unused_imports)]
use php_runtime::{KeyOwned, KeyRef, Kind, KindMut};
use php_vm::ext::{Args, NativeFn, VmResult};
use php_vm::Vm;

use crate::core::{self, s};
use crate::dt;
use crate::locale::text;

/// `msgfmt_ctor`: the global error is reset before the arguments are
/// parsed (they are `@unchecked`, see `registry::sig_override`).
fn ctor(vm: &mut Vm, a: &Args, o: &Obj) -> VmResult<bool> {
    core::reset_global();
    let loc = text(&core::zpp_string(vm, a, 0)?);
    let pat = core::zpp_string(vm, a, 1)?;
    match MessageFormatter::new(&loc, pat.as_bytes()) {
        Ok(f) => {
            core::set_data(o, f);
            Ok(true)
        }
        Err(e) => {
            core::fail(vm, a, Some(o), e, 0)?;
            Ok(false)
        }
    }
}

fn construct(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let o = a.this_obj();
    core::in_ctor(|| ctor(vm, a, &o))?;
    Ok(Value::Null)
}

fn create(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let o = core::instantiate(vm, "MessageFormatter")?;
    if ctor(vm, a, &o)? {
        Ok(Value::Object(o))
    } else {
        Ok(Value::Null)
    }
}

fn fetch(vm: &mut Vm, a: &Args) -> VmResult<(Obj, usize)> {
    let (o, off) = core::target(a);
    core::reset_both(&o);
    if !core::is_constructed::<MessageFormatter>(&o) {
        return Err(core::unconstructed(vm, "MessageFormatter"));
    }
    Ok((o, off))
}

/// An owned `$values` element.
enum Owned {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(ZStr),
    DateTime(PhpDateTime),
    Calendar(IntlCalendar),
    Object(String, Option<ZStr>),
    Array(bool),
    Other,
}

fn owned_for_kind(vm: &mut Vm, v: &Value, kind: ArgKind) -> VmResult<Owned> {
    Ok(match v.deref().into_owned() {
        php_runtime::Owned::Undef | php_runtime::Owned::Null => Owned::Null,
        php_runtime::Owned::Bool(b) => Owned::Bool(b),
        php_runtime::Owned::Int(i) => Owned::Int(i),
        php_runtime::Owned::Float(f) => Owned::Float(f),
        php_runtime::Owned::Str(z) => Owned::Str(z),
        php_runtime::Owned::Array(arr) => Owned::Array(!arr.is_empty()),
        php_runtime::Owned::Object(o) => {
            if kind == ArgKind::Date {
                if dt::instance_of(&o, "DateTimeInterface") {
                    match dt::php_datetime_checked(vm, &o)? {
                        dt::DateTimeResult::Ok(p) => Owned::DateTime(p),
                        dt::DateTimeResult::Uninitialized(cls) => Owned::Object(cls, None),
                    }
                } else if dt::instance_of(&o, "IntlCalendar") {
                    match crate::calendar::require(&o) {
                        Some(c) => Owned::Calendar(c),
                        None => Owned::Object("IntlCalendar".into(), None),
                    }
                } else {
                    let class = php_vm::object::class_of(&o).name.to_string_lossy();
                    Owned::Object(class, None)
                }
            } else if matches!(kind, ArgKind::String | ArgKind::Object) {
                let class = php_vm::object::class_of(&o).name.to_string_lossy();
                let as_string = if crate::collator::has_to_string(&o) {
                    Some(vm.value_to_string(&Value::Object(o))?)
                } else {
                    None
                };
                Owned::Object(class, as_string)
            } else {
                let class = php_vm::object::class_of(&o).name.to_string_lossy();
                Owned::Object(class, None)
            }
        }
        _ => Owned::Other,
    })
}

fn view(o: &Owned) -> MsgValue<'_> {
    match o {
        Owned::Null => MsgValue::Null,
        Owned::Bool(b) => MsgValue::Bool(*b),
        Owned::Int(i) => MsgValue::Int(*i),
        Owned::Float(f) => MsgValue::Float(*f),
        Owned::Str(z) => MsgValue::Str(z.as_bytes()),
        Owned::DateTime(d) => MsgValue::DateTime(d),
        Owned::Calendar(c) => MsgValue::Calendar(c),
        Owned::Object(class, z) => MsgValue::Object {
            class,
            as_string: z.as_ref().map(ZStr::as_bytes),
        },
        Owned::Array(n) => MsgValue::Array { non_empty: *n },
        Owned::Other => MsgValue::Other,
    }
}

fn msg_key(k: &ArrayKey) -> MsgKey<'_> {
    match k.kind() {
        KeyRef::Int(i) => MsgKey::Index(*i),
        KeyRef::Str(z) => MsgKey::Name(z.as_bytes()),
    }
}

fn parsed_array(v: Vec<MsgParsed>) -> Value {
    Value::Array(ZArray::from_values(v.into_iter().map(|p| match p {
        MsgParsed::Int(i) => Value::Int(i),
        MsgParsed::Float(f) => Value::Float(f),
        MsgParsed::Str(t) => s(t),
    })))
}

fn format(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (o, off) = fetch(vm, a)?;
    let arr = a.array(off);
    let raw_args: Vec<(ArrayKey, Value)> =
        arr.iter().map(|(k, v)| (k.clone(), v.deref())).collect();
    match core::with::<MessageFormatter, _>(&o, MessageFormatter::prepare_types) {
        Some(Ok(())) => {}
        Some(Err(e)) => return core::fail_with(vm, a, Some(&o), e, off, Value::Bool(false)),
        None => return Ok(Value::Bool(false)),
    }
    let mut prepared: Vec<PreparedArg> = Vec::with_capacity(raw_args.len());
    for (k, v) in &raw_args {
        let (key_u, kind) = match core::with::<MessageFormatter, _>(&o, |f| {
            f.lookup_arg_type(msg_key(k))
        }) {
            Some(Ok(x)) => x,
            Some(Err(e)) => return core::fail_with(vm, a, Some(&o), e, off, Value::Bool(false)),
            None => return Ok(Value::Bool(false)),
        };
        let owned_val = owned_for_kind(vm, v, kind)?;
        match lib::convert_prepared_arg(kind, view(&owned_val), key_u) {
            Ok(p) => prepared.push(p),
            Err(e) => return core::fail_with(vm, a, Some(&o), e, off, Value::Bool(false)),
        }
    }
    let tz = dt::default_tz_name(vm)?;
    let r = core::with::<MessageFormatter, _>(&o, |f| f.format_prepared(&prepared, &tz));
    match r {
        Some(Ok(v)) => Ok(s(v)),
        Some(Err(e)) => core::fail_with(vm, a, Some(&o), e, off, Value::Bool(false)),
        None => Ok(Value::Bool(false)),
    }
}

fn format_message(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    core::reset_global();
    let loc = text(&a.str(0));
    let pat = a.str(1);
    let mut mf = match lib::build_for_format_message(&loc, pat.as_bytes()) {
        Ok(f) => f,
        Err(e) => return core::fail_with(vm, a, None, e, 0, Value::Bool(false)),
    };
    let rescope = |e| php_intl::timezone::rescope(e, php_intl::Scope::Global);
    if let Err(e) = mf.prepare_types().map_err(rescope) {
        return core::fail_with(vm, a, None, e, 0, Value::Bool(false));
    }
    let arr = a.array(2);
    let raw_args: Vec<(ArrayKey, Value)> =
        arr.iter().map(|(k, v)| (k.clone(), v.deref())).collect();
    let mut prepared: Vec<PreparedArg> = Vec::with_capacity(raw_args.len());
    for (k, v) in &raw_args {
        let (key_u, kind) = match mf.lookup_arg_type(msg_key(k)).map_err(rescope) {
            Ok(x) => x,
            Err(e) => return core::fail_with(vm, a, None, e, 0, Value::Bool(false)),
        };
        let owned_val = owned_for_kind(vm, v, kind)?;
        match lib::convert_prepared_arg(kind, view(&owned_val), key_u).map_err(rescope) {
            Ok(p) => prepared.push(p),
            Err(e) => return core::fail_with(vm, a, None, e, 0, Value::Bool(false)),
        }
    }
    let tz = dt::default_tz_name(vm)?;
    match mf.format_prepared(&prepared, &tz).map_err(rescope) {
        Ok(v) => Ok(s(v)),
        Err(e) => core::fail_with(vm, a, None, e, 0, Value::Bool(false)),
    }
}

fn parse(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (o, off) = fetch(vm, a)?;
    let src = a.str(off);
    let tz = dt::default_tz_name(vm)?;
    match core::with::<MessageFormatter, _>(&o, |f| f.parse(src.as_bytes(), &tz)) {
        Some(Ok(v)) => Ok(parsed_array(v)),
        Some(Err(e)) => core::fail_with(vm, a, Some(&o), e, off, Value::Bool(false)),
        None => Ok(Value::Bool(false)),
    }
}

fn parse_message(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    core::reset_global();
    let tz = dt::default_tz_name(vm)?;
    match lib::parse_message(
        &text(&a.str(0)),
        a.str(1).as_bytes(),
        a.str(2).as_bytes(),
        &tz,
    ) {
        Ok(v) => Ok(parsed_array(v)),
        Err(e) => core::fail_with(vm, a, None, e, 0, Value::Bool(false)),
    }
}

fn set_pattern(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (o, off) = fetch(vm, a)?;
    let p = a.str(off);
    match core::with::<MessageFormatter, _>(&o, |f| f.set_pattern(p.as_bytes())) {
        Some(Ok(())) => Ok(Value::Bool(true)),
        Some(Err(e)) => core::fail_with(vm, a, Some(&o), e, off, Value::Bool(false)),
        None => Ok(Value::Bool(false)),
    }
}

fn get_pattern(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (o, _) = fetch(vm, a)?;
    Ok(
        core::with::<MessageFormatter, _>(&o, |f| Value::Str(ZStr::from(f.pattern())))
            .unwrap_or(Value::Bool(false)),
    )
}

fn get_locale(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (o, _) = fetch(vm, a)?;
    Ok(core::with::<MessageFormatter, _>(&o, |f| s(f.locale())).unwrap_or(Value::Bool(false)))
}

/// `clone_obj`.
pub(crate) fn clone(vm: &mut Vm, old: &Obj, new: &Obj) -> VmResult<()> {
    core::create(vm, new)?;
    match core::with::<MessageFormatter, _>(old, |f| f.try_clone()) {
        Some(Ok(f)) => core::set_data(new, f),
        Some(Err(_)) => return Err(vm.throw("Error", "Failed to clone MessageFormatter")),
        None => return Err(vm.throw("Error", "Cannot clone uninitialized MessageFormatter")),
    }
    Ok(())
}

/// Handlers by stub key.
pub(crate) fn handlers() -> Vec<(&'static str, NativeFn)> {
    vec![
        ("MessageFormatter::__construct", construct),
        ("MessageFormatter::create", create),
        ("MessageFormatter::format", format),
        ("MessageFormatter::formatMessage", format_message),
        ("MessageFormatter::parse", parse),
        ("MessageFormatter::parseMessage", parse_message),
        ("MessageFormatter::setPattern", set_pattern),
        ("MessageFormatter::getPattern", get_pattern),
        ("MessageFormatter::getLocale", get_locale),
        ("MessageFormatter::getErrorCode", core::get_error_code),
        ("MessageFormatter::getErrorMessage", core::get_error_message),
    ]
}
