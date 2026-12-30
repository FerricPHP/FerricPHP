// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `grapheme_*()`, `idn_to_*()` and `Normalizer`.

use php_intl::normalizer::FastNorm;
use php_intl::{grapheme, idn, normalizer};
use php_runtime::{Kind, Owned, Value, ZArray, ZStr};
use php_vm::ext::{Args, NativeFn, VmResult};
use php_vm::Vm;

use crate::core::{self, s};
use crate::locale::path;

fn bytes(v: Vec<u8>) -> Value {
    Value::Str(ZStr::from(v))
}

fn finish<T>(
    vm: &mut Vm,
    a: &Args,
    r: php_intl::Result<T>,
    ok: impl FnOnce(T) -> Value,
    fail: Value,
) -> VmResult<Value> {
    match r {
        Ok(v) => Ok(ok(v)),
        Err(e) => core::fail_with(vm, a, None, e, 0, fail),
    }
}

fn pos_value(p: Option<i64>) -> Value {
    p.map_or(Value::Bool(false), Value::Int)
}

fn strlen(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    core::reset_global();
    let z = a.zstr(0);
    let r = grapheme::strlen(z.as_bytes());
    finish(vm, a, r, Value::Int, Value::Null)
}

type PosFn = fn(&[u8], &[u8], i64, &str) -> php_intl::Result<Option<i64>>;

fn pos_common(vm: &mut Vm, a: &Args, f: PosFn) -> VmResult<Value> {
    core::reset_global();
    let loc = path(vm, a, 3)?;
    let (h, n) = (a.zstr(0), a.zstr(1));
    let r = f(h.as_bytes(), n.as_bytes(), a.int(2), &loc);
    finish(vm, a, r, pos_value, Value::Bool(false))
}

fn strpos(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    pos_common(vm, a, grapheme::strpos)
}

fn stripos(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    pos_common(vm, a, grapheme::stripos)
}

fn strrpos(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    pos_common(vm, a, grapheme::strrpos)
}

fn strripos(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    pos_common(vm, a, grapheme::strripos)
}

fn substr(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    core::reset_global();
    let _loc = path(vm, a, 3)?;
    let len = a.opt_int(2);
    let z = a.zstr(0);
    let r = grapheme::substr(z.as_bytes(), a.int(1), len);
    finish(vm, a, r, bytes, Value::Bool(false))
}

fn strstr_common(vm: &mut Vm, a: &Args, ci: bool) -> VmResult<Value> {
    core::reset_global();
    let loc = path(vm, a, 3)?;
    let (h, n) = (a.zstr(0), a.zstr(1));
    let r = grapheme::strstr(h.as_bytes(), n.as_bytes(), a.bool(2), ci, &loc);
    finish(
        vm,
        a,
        r,
        |v| v.map_or(Value::Bool(false), bytes),
        Value::Bool(false),
    )
}

fn strstr(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    strstr_common(vm, a, false)
}

fn stristr(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    strstr_common(vm, a, true)
}

fn str_split(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    core::reset_global();
    let s = a.zstr(0);
    let r = grapheme::str_split_ends(s.as_bytes(), a.int(1));
    // One string (header + data) and one array slot per part.
    if let Ok(ends) = &r {
        if !core::reserve(56 * ends.len() + s.len()) {
            return Ok(Value::Bool(false));
        }
    }
    finish(
        vm,
        a,
        r,
        |ends| {
            let mut start = 0;
            Value::Array(ZArray::from_values(ends.into_iter().map(|e| {
                let part = bytes(s.as_bytes()[start..e].to_vec());
                start = e;
                part
            })))
        },
        Value::Bool(false),
    )
}

fn levenshtein(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    // No `intl_error_reset()`: master's grapheme_levenshtein leaves an earlier error.
    let loc = path(vm, a, 5)?;
    let (s1, s2) = (a.zstr(0), a.zstr(1));
    // UTF-16 copies of both strings and two `zend_long` rows.
    let (l1, l2) = (s1.len(), s2.len());
    if !core::reserve(2 * (l1 + l2) + 16 * (l2 + 1)) {
        return Ok(Value::Bool(false));
    }
    let r = grapheme::levenshtein(
        s1.as_bytes(),
        s2.as_bytes(),
        a.int(2),
        a.int(3),
        a.int(4),
        &loc,
    );
    finish(vm, a, r, Value::Int, Value::Bool(false))
}

fn strrev(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    // No `intl_error_reset()`: master's grapheme_strrev leaves an earlier error.
    let z = a.zstr(0);
    let r = grapheme::strrev(z.as_bytes());
    finish(vm, a, r, bytes, Value::Bool(false))
}

fn str_pad(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    core::reset_global();
    let input = a.zstr(0);
    let pad_to_length = a.int(1);
    let pad = a.zstr(2);
    // `STR_PAD_RIGHT` is a standard constant the stub parser does not resolve.
    let pad_type = if a.has(3) {
        a.int(3)
    } else {
        grapheme::pad_type::RIGHT
    };
    match grapheme::str_pad_plan(input.as_bytes(), pad_to_length, pad.as_bytes(), pad_type) {
        Ok(grapheme::StrPadPlan::Unchanged) => Ok(Value::Str(input.into_owned())),
        Ok(plan @ grapheme::StrPadPlan::Pad { total_bytes, .. }) => {
            if !core::reserve(total_bytes) {
                return Ok(Value::Bool(false));
            }
            Ok(bytes(grapheme::str_pad_execute(
                input.as_bytes(),
                pad.as_bytes(),
                plan,
            )))
        }
        Err(e) => core::fail_with(vm, a, None, e, 0, Value::Bool(false)),
    }
}

fn extract(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    core::reset_global();
    let z = a.zstr(0);
    let (r, next) = grapheme::extract(z.as_bytes(), a.int(1), a.int(2), a.int(3));
    if a.has(4) {
        if let Some(n) = next {
            a.set_ref(4, Value::Int(n));
        }
    }
    finish(vm, a, r, bytes, Value::Bool(false))
}

fn idn_common(vm: &mut Vm, a: &Args, to_ascii: bool) -> VmResult<Value> {
    core::reset_global();
    let d = a.str(0);
    // An omitted `$flags` is `IDNA_DEFAULT`, ICU's `UIDNA_DEFAULT`.
    let flags = if a.has(1) {
        a.int(1)
    } else {
        php_intl::common::UIDNA_DEFAULT
    };
    let r = if to_ascii {
        idn::to_ascii(d.as_bytes(), flags, a.int(2))
    } else {
        idn::to_utf8(d.as_bytes(), flags, a.int(2))
    };
    // `zend_try_array_init($idna_info)` happens once the arguments are valid.
    if a.has(3)
        && !matches!(
            r,
            Err(php_intl::Error::ArgumentValue { .. } | php_intl::Error::ArgumentType { .. })
        )
    {
        a.set_ref(3, Value::Array(ZArray::init()));
    }
    match r {
        Ok(out) => {
            if a.has(3) {
                if let Some(info) = out.info {
                    let mut arr = ZArray::new();
                    let h = arr.make_mut();
                    h.insert("result", bytes(info.result));
                    h.insert(
                        "isTransitionalDifferent",
                        Value::Bool(info.is_transitional_different),
                    );
                    h.insert("errors", Value::Int(i64::from(info.errors)));
                    a.set_ref(3, Value::Array(arr));
                }
            }
            Ok(out.value.map_or(Value::Bool(false), bytes))
        }
        Err(e) => core::fail_with(vm, a, None, e, 0, Value::Bool(false)),
    }
}

fn idn_to_ascii(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    idn_common(vm, a, true)
}

fn idn_to_utf8(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    idn_common(vm, a, false)
}

/// `Normalizer::normalize($string, $form)` / `normalizer_normalize()`.
///
/// # Observability invariants
/// - **Refcount (`debug_zval_dump()`):** C PHP returns `RETURN_STRINGL` (a
///   fresh string with `refcount = 1`), never `zend_string_copy`. On
///   [`FastNorm::AlreadyPlain`], we steal `a.values[0]` ONLY when `a.values`
///   is owned (`!a.values.is_borrowed()`) and the string is uniquely held
///   (`ZStr::is_unique_counted()`), so `refcount` remains `1` and the
///   temporary dies at call end (invisible even to `debug_zval_dump()`). All
///   other inputs return a fresh `ZStr::new(bytes)`.
/// - **`FORM_KC_CF`:** Never takes the ASCII shortcut (`A..=Z` folds to `a..=z`).
/// - **`memory_limit`:** Skipped on short plain inputs; enforced via
///   `core::reserve(bytes.len())` for large plain copies (`> 64 KiB`) and
///   `core::reserve(bytes.len().saturating_mul(4))` before the UTF-16 slow path.
/// - **Error state & diagnostics:** Resets global error via `ERROR_DIRTY`
///   `Cell<bool>`; preserves exact `ValueError` on invalid form and
///   `U_INVALID_CHAR_FOUND` / `"Error converting input string to UTF-16"` on
///   invalid UTF-8.
fn normalize(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    core::reset_global();
    let form = a.int(1);
    let check = {
        let z = a.zstr(0);
        normalizer::check_plain_utf8(z.as_bytes(), form, false)
    };
    match check {
        Ok(FastNorm::AlreadyPlain) => {
            if !a.values.is_borrowed() {
                if let Some(slot) = a.values.get_mut(0) {
                    let can_steal = matches!(slot.kind(), Kind::Str(z) if z.is_unique_counted());
                    if can_steal {
                        if let Owned::Str(z) = std::mem::replace(slot, Value::Null).into_owned() {
                            z.mark_valid_utf8();
                            return Ok(Value::Str(z));
                        }
                    }
                }
            }
            let z = a.zstr(0);
            z.mark_valid_utf8();
            let b = z.as_bytes();
            if b.len() > 65_536 && !core::reserve(b.len()) {
                return Ok(Value::Bool(false));
            }
            let out = ZStr::new(b);
            out.mark_valid_utf8();
            Ok(Value::Str(out))
        }
        Ok(FastNorm::NeedsNormalize(f)) => {
            let z = a.zstr(0);
            // UTF-16 input and output buffers.
            if !core::reserve(z.len().saturating_mul(4)) {
                return Ok(Value::Bool(false));
            }
            let r = normalizer::normalize_form_to_zstr(z.as_bytes(), f);
            finish(vm, a, r, Value::Str, Value::Bool(false))
        }
        Err(e) => core::fail_with(vm, a, None, e, 0, Value::Bool(false)),
    }
}

fn is_normalized(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    core::reset_global();
    let z = a.zstr(0);
    let form = a.int(1);
    match normalizer::check_plain_utf8(z.as_bytes(), form, true) {
        Ok(FastNorm::AlreadyPlain) => {
            z.mark_valid_utf8();
            Ok(Value::Bool(true))
        }
        Ok(FastNorm::NeedsNormalize(f)) => {
            let r = normalizer::is_normalized_form(z.as_bytes(), f);
            finish(vm, a, r, Value::Bool, Value::Bool(false))
        }
        Err(e) => core::fail_with(vm, a, None, e, 0, Value::Bool(false)),
    }
}

fn raw_decomposition(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    core::reset_global();
    let z = a.zstr(0);
    let r = normalizer::raw_decomposition(z.as_bytes(), a.int(1));
    finish(vm, a, r, |v| v.map_or(Value::Null, s), Value::Null)
}

/// Handlers by stub key.
pub(crate) fn handlers() -> Vec<(&'static str, NativeFn)> {
    vec![
        ("grapheme_strlen", strlen),
        ("grapheme_strpos", strpos),
        ("grapheme_stripos", stripos),
        ("grapheme_strrpos", strrpos),
        ("grapheme_strripos", strripos),
        ("grapheme_substr", substr),
        ("grapheme_strstr", strstr),
        ("grapheme_stristr", stristr),
        ("grapheme_str_split", str_split),
        ("grapheme_levenshtein", levenshtein),
        ("grapheme_strrev", strrev),
        ("grapheme_str_pad", str_pad),
        ("grapheme_extract", extract),
        ("idn_to_ascii", idn_to_ascii),
        ("idn_to_utf8", idn_to_utf8),
        ("Normalizer::normalize", normalize),
        ("Normalizer::isNormalized", is_normalized),
        ("Normalizer::getRawDecomposition", raw_decomposition),
    ]
}
