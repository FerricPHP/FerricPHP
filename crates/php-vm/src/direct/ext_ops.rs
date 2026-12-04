// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct leaf builtins: `is_callable()`, `get_cfg_var()`, `getopt()`,
//! `http_get_last_response_headers()`, date timezone/errors, and intl
//! timezone factory functions.

use crate::ext::{http_last_headers, intl_fn, intl_in_place};
use crate::func::flags;
use crate::object;
use crate::vm::Vm;
use php_runtime::Kind;
use php_runtime::{Value, ZArray};

use super::Entry;

/// `is_callable($value)` without `$syntax_only` or `$callable_name` for
/// shapes that never autoload, deprecate, or throw.
fn is_callable(vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [v] = args else {
        return None;
    };
    match v.kind() {
        Kind::Undef
        | Kind::Null
        | Kind::Bool(_)
        | Kind::Int(_)
        | Kind::Float(_)
        | Kind::Resource(_) => Some(Value::Bool(false)),
        Kind::Str(s) => {
            let b = s.as_bytes();
            if b.is_empty() || b.contains(&b':') || b[0] == b'\\' {
                return None;
            }
            Some(Value::Bool(crate::classlink::with_lc(b, |lc| {
                vm.functions.contains_key(lc)
            })))
        }
        Kind::Object(o) => {
            let cls = object::class_of(o);
            if crate::typecheck::is_closure_class(cls) {
                return Some(Value::Bool(true));
            }
            match &cls.magic.invoke {
                None => Some(Value::Bool(false)),
                Some(m) if m.flags & (flags::PRIVATE | flags::PROTECTED) == 0 => {
                    Some(Value::Bool(true))
                }
                Some(_) => None,
            }
        }
        _ => None,
    }
}

/// `get_cfg_var(string $option)`.
fn get_cfg_var(vm: &Vm, args: &[&Value]) -> Option<Value> {
    let &[Kind::Str(name)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    Some(
        vm.configuration_value(name.as_bytes())
            .unwrap_or(Value::Bool(false)),
    )
}

/// `getopt(string $short_options)` when `$_SERVER['argv']` (or `$argv`) is
/// already materialised, holds only strings, and has no leading `-x` option
/// argument (`php_getopt()` returns EOF immediately at `optind = 1`).
fn getopt(vm: &Vm, args: &[&Value]) -> Option<Value> {
    let &[Kind::Str(_)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    // Only answer when `$_SERVER` is already materialised (otherwise the
    // framed handler triggers `is_auto_global("_SERVER")`).
    let mut globals = vm.globals.try_borrow_mut().ok()?;
    let server_idx = globals.find(b"_SERVER")?;
    let argv_idx = globals.find(b"argv");
    let server = globals.slots.get(server_idx as usize)?.as_opt()?;
    let argv = match server.kind() {
        Kind::Array(s) => s.get_str(b"argv"),
        _ => None,
    }
    .or_else(|| argv_idx.and_then(|i| globals.slots.get(i as usize)?.as_opt()))?;
    let Some(arg_list) = argv.as_array() else {
        return None;
    };
    let mut iter = arg_list.values();
    let Some(first) = iter.next() else {
        return Some(Value::Array(ZArray::new()));
    };
    if !first.ty_in(php_runtime::tymask::STRING) {
        return None;
    }
    let Some(second) = iter.next() else {
        return Some(Value::Array(ZArray::new()));
    };
    let Some(s1) = second.as_str() else {
        return None;
    };
    let b1 = s1.as_bytes();
    // `php_getopt()` stops at EOF on arg[1] when `ch(1, 0) != '-'` or
    // `ch(1, 1) == 0` (empty, NUL-terminated, or bare "-").
    if b1.first().copied() == Some(b'-') && b1.get(1).copied().is_some_and(|c| c != 0) {
        return None;
    }
    if !iter.all(|v| v.ty_in(php_runtime::tymask::STRING)) {
        return None;
    }
    Some(Value::Array(ZArray::new()))
}

/// `intltz_get_gmt()`.
fn intltz_get_gmt(vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !args.is_empty() {
        return None;
    }
    intl_in_place(vm, intl_fn::TZ_GET_GMT, args)
}

/// `intltz_get_unknown()`.
fn intltz_get_unknown(vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !args.is_empty() {
        return None;
    }
    intl_in_place(vm, intl_fn::TZ_GET_UNKNOWN, args)
}

/// `intltz_get_tz_data_version()`.
fn intltz_get_tz_data_version(vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !args.is_empty() {
        return None;
    }
    intl_in_place(vm, intl_fn::TZ_GET_DATA_VERSION, args)
}

/// `http_get_last_response_headers()`.
fn http_get_last_response_headers(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !args.is_empty() {
        return None;
    }
    http_last_headers()
}

pub(super) const ENTRIES: &[Entry] = &[
    (b"is_callable", is_callable),
    (b"get_cfg_var", get_cfg_var),
    (b"getopt", getopt),
    (b"date_timezone_get", super::date::date_timezone_get),
    (b"timezone_name_get", super::date::timezone_name_get),
    (b"date_get_last_errors", super::date::date_get_last_errors),
    (b"intltz_get_gmt", intltz_get_gmt),
    (b"intltz_get_unknown", intltz_get_unknown),
    (b"intltz_get_tz_data_version", intltz_get_tz_data_version),
    (
        b"http_get_last_response_headers",
        http_get_last_response_headers,
    ),
    // (String functions past the strings group's size.)
    (b"addcslashes", super::strings::addcslashes),
    (b"convert_uuencode", super::strings::convert_uuencode),
];
