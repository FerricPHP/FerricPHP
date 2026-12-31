// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct leaf builtins: more string functions (HTML escaping, trimming,
//! padding, splitting, distances, version comparison).
//!
//! This is the last group: its class ids end at 254 (255 is not a leaf
//! class), so it holds at most `GROUP_SIZE - 1` entries.

use super::strings::{
    default_charset, fits, steal_unique_str, trim_args, trim_args_mut, zstr_size, ELEM_EMPTY,
};
use super::{Entry, MutEntry};
use crate::vm::Vm;
use php_runtime::string::ZStrBuilder;
use php_runtime::Kind;
use php_runtime::{Value, ZArray, ZStr};
use php_stdstr::sink::ByteSink;
use php_stdstr::transform::{self, TrimMode};
use php_stdstr::{analysis, html, search, versioning};
use std::sync::Once;

/// A result built in a `ZStr` directly (ref: the `Out` of `php-ext-stdstr`).
pub(super) struct Out(pub(super) ZStrBuilder);

impl ByteSink for Out {
    #[inline]
    fn init(&mut self, capacity: usize) {
        self.0 = ZStrBuilder::with_capacity(capacity);
    }

    #[inline]
    fn push_byte(&mut self, b: u8) {
        self.0.push(b);
    }

    #[inline]
    fn push_slice(&mut self, s: &[u8]) {
        self.0.push_bytes(s);
    }
}

/// Builds the entity lookup tables once per process, outside the request's
/// memory accounting (they are process memory in php-src).
pub(super) fn warm_tables() {
    static WARM: Once = Once::new();
    WARM.call_once(|| php_memlimit::persistent(html::init_tables));
}

/// Parses an optional `$encoding` argument for direct HTML fast paths:
/// `Some(None)` selects the INI default charset (null / empty string),
/// `Some(Some(Charset::Utf8))` selects explicit `"UTF-8"` (case-insensitive),
/// and `None` declines to the framed handler (other charsets, NUL-truncated
/// hints, or unsupported-charset warnings).
#[inline]
pub(super) fn parse_html_encoding(v: &Value) -> Option<Option<html::Charset>> {
    match v.kind() {
        Kind::Undef | Kind::Null => Some(None),
        Kind::Str(enc) => {
            let eb = enc.as_bytes();
            if eb.is_empty() {
                Some(None)
            } else if eb.eq_ignore_ascii_case(b"utf-8") {
                Some(Some(html::Charset::Utf8))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// `htmlspecialchars(string $string, int $flags = ..., ?string $encoding =
/// null, bool $double_encode = true)` (ref: `ext/standard/html.c`).
///
/// Observability invariants:
/// - Declines (`None`) on non-string `$string`, non-int `$flags`, non-bool
///   `$double_encode`, non-UTF-8 / NUL-containing `$encoding`, or an
///   unsupported INI default charset (so warnings and coercions run in the
///   framed handler).
/// - Empty `$string` returns `ZStr::empty()` before charset lookup (matching
///   `html.c:1590`).
/// - Unchanged inputs mark `F_VALID_UTF8` when UTF-8 was verified and return
///   `s.clone()` (matching `zend_string_copy` at `html.c:1561`).
/// - UTF-8 outputs mark `F_VALID_UTF8` on the freshly built `ZStr`.
fn htmlspecialchars(vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (s, flags, explicit_cs, double) = match *args {
        [a0] => (a0.as_str()?, html::DEFAULT_FLAGS, None, true),
        [a0, a1] => (a0.as_str()?, a1.as_int()?, None, true),
        [a0, a1, a2] => (a0.as_str()?, a1.as_int()?, parse_html_encoding(a2)?, true),
        [a0, a1, a2, a3] => (
            a0.as_str()?,
            a1.as_int()?,
            parse_html_encoding(a2)?,
            a3.as_bool()?,
        ),
        _ => return None,
    };
    if s.is_empty() {
        return Some(Value::Str(ZStr::empty()));
    }
    let cs = explicit_cs.or_else(|| default_charset(vm))?;
    if !double {
        warm_tables();
    }
    let mut out = Out(ZStrBuilder::new());
    let r = html::htmlspecialchars_into_charset(
        s.as_bytes(),
        flags,
        cs,
        double,
        s.is_valid_utf8(),
        &mut out,
    );
    Some(Value::Str(match r.status {
        // `escape_html_entities()`: nothing to encode gives the input
        // itself (`zend_string_copy`, php-src master).
        html::Escaped::Unchanged => {
            if r.valid_utf8 && !s.is_valid_utf8() {
                s.mark_valid_utf8();
            }
            s.clone()
        }
        html::Escaped::Written => {
            let res = out.0.finish();
            if r.valid_utf8 && !res.is_valid_utf8() {
                res.mark_valid_utf8();
            }
            res
        }
        html::Escaped::Empty => ZStr::empty(),
    }))
}

/// Mutable-slot `htmlspecialchars()` (same semantics and observability
/// invariants as [`htmlspecialchars`]): avoids building the `&[&Value]` proxy
/// slice and steals an unchanged `rc == 1` temporary directly without a
/// refcount bump/drop pair.
fn htmlspecialchars_mut(vm: &Vm, args: &mut [Value]) -> Option<Value> {
    let (flags, explicit_cs, double) = match &*args {
        [a0] if a0.is_string() => (html::DEFAULT_FLAGS, None, true),
        [a0, a1] if a0.is_string() => (a1.as_int()?, None, true),
        [a0, a1, a2] if a0.is_string() => (a1.as_int()?, parse_html_encoding(a2)?, true),
        [a0, a1, a2, a3] if a0.is_string() => {
            (a1.as_int()?, parse_html_encoding(a2)?, a3.as_bool()?)
        }
        _ => return None,
    };
    if args[0].as_str()?.is_empty() {
        return Some(Value::Str(ZStr::empty()));
    }
    let cs = explicit_cs.or_else(|| default_charset(vm))?;
    if !double {
        warm_tables();
    }
    let mut out = Out(ZStrBuilder::new());
    let r = {
        let s = args[0].as_str()?;
        let r = html::htmlspecialchars_into_charset(
            s.as_bytes(),
            flags,
            cs,
            double,
            s.is_valid_utf8(),
            &mut out,
        );
        if r.status == html::Escaped::Unchanged && r.valid_utf8 && !s.is_valid_utf8() {
            s.mark_valid_utf8();
        }
        r
    };
    Some(Value::Str(match r.status {
        html::Escaped::Unchanged => steal_unique_str(&mut args[0])
            .unwrap_or_else(|| args[0].as_str().map_or_else(ZStr::empty, ZStr::clone)),
        html::Escaped::Written => {
            let res = out.0.finish();
            if r.valid_utf8 && !res.is_valid_utf8() {
                res.mark_valid_utf8();
            }
            res
        }
        html::Escaped::Empty => ZStr::empty(),
    }))
}

/// `htmlspecialchars_decode(string $string, int $flags = ...)` (ref:
/// `ext/standard/html.c`).
fn htmlspecialchars_decode(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (s, flags) = match *args {
        [a0] => (a0.as_str()?, html::DEFAULT_FLAGS),
        [a0, a1] => (a0.as_str()?, a1.as_int()?),
        _ => return None,
    };
    let Some(first) = search::find_byte(s.as_bytes(), b'&') else {
        return Some(Value::Str(s.clone()));
    };
    let valid_utf8 = s.is_valid_utf8();
    let mut out = Out(ZStrBuilder::new());
    html::htmlspecialchars_decode_from_into(s.as_bytes(), first, flags, &mut out);
    let res = out.0.finish();
    if valid_utf8 && !res.is_valid_utf8() {
        res.mark_valid_utf8();
    }
    Some(Value::Str(res))
}

/// Mutable-slot `htmlspecialchars_decode(string $string, int $flags = ...)`
/// (ref: `ext/standard/html.c` `php_unescape_html_entities()`).
///
/// Observability invariants:
/// - Declines (`None`) before touching any slot on shapes other than
///   `(string)` or `(string, int)`.
/// - When no `&` occurs, returns the input itself (stealing `rc == 1` or
///   cloning `rc >= 2`, matching `zend_string_copy` at `html.c:1071`).
/// - When `&` occurs and `args[0]` is uniquely held (`is_unique_counted()`,
///   `rc == 1`), decodes in place via `make_mut()` + `shrink_in_place()`:
///   every basic entity strictly shrinks (`>= 4` bytes -> 1 ASCII byte),
///   cached hash and `F_LOWER` are invalidated, `F_VALID_UTF8` is preserved,
///   and the resulting `rc == 1` string is indistinguishable from a fresh
///   allocation even to `debug_zval_dump()`.
/// - Shared/interned/inline strings with `&` write into a fresh `ZStrBuilder`,
///   preserving `debug_zval_dump()` refcounts even when no entity is valid.
fn htmlspecialchars_decode_mut(_vm: &Vm, args: &mut [Value]) -> Option<Value> {
    let flags = match &*args {
        [a0] if a0.is_string() => html::DEFAULT_FLAGS,
        [a0, a1] if a0.is_string() => a1.as_int()?,
        _ => return None,
    };
    let Some(first) = search::find_byte(args[0].as_str()?.as_bytes(), b'&') else {
        return Some(Value::Str(steal_unique_str(&mut args[0]).unwrap_or_else(
            || args[0].as_str().map_or_else(ZStr::empty, ZStr::clone),
        )));
    };
    if let Some(mut owned) = steal_unique_str(&mut args[0]) {
        let valid_utf8 = owned.is_valid_utf8();
        let new_len = html::htmlspecialchars_decode_in_place_from(owned.make_mut(), first, flags);
        owned.shrink_in_place(new_len);
        if valid_utf8 && !owned.is_valid_utf8() {
            owned.mark_valid_utf8();
        }
        return Some(Value::Str(owned));
    }
    let s = args[0].as_str()?;
    let valid_utf8 = s.is_valid_utf8();
    let mut out = Out(ZStrBuilder::new());
    html::htmlspecialchars_decode_from_into(s.as_bytes(), first, flags, &mut out);
    let res = out.0.finish();
    if valid_utf8 && !res.is_valid_utf8() {
        res.mark_valid_utf8();
    }
    Some(Value::Str(res))
}

/// `implode()` / `join()` of a list of scalars and nulls (ref:
/// `ext/standard/string.c` `php_implode()`); a reference, array or object
/// piece, a NaN, a glue that is not a string and a result the memory limit
/// may not allow are left to the handler.
pub(crate) fn implode(vm: &Vm, args: &[&Value]) -> Option<Value> {
    let r = implode_join(vm, args)?;
    if let Some(Kind::Array(p)) = args.last().map(|v| v.kind()) {
        crate::gc::implode_released(p);
    }
    Some(r)
}

/// [`implode`]'s join.
fn implode_join(vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (glue, pieces) = match *php_runtime::Kinds::of(args).as_slice() {
        [Kind::Str(g), Kind::Array(p)] => (g.as_bytes(), p),
        [Kind::Array(p)] => (&[][..], p),
        _ => return None,
    };
    let glue_valid = args.len() == 1 || matches!(args[0].kind(), Kind::Str(g) if g.is_valid_utf8());
    let count = pieces.len();
    if count == 0 {
        return Some(Value::Str(ZStr::empty()));
    }
    let mut known = 0usize;
    let mut valid = count == 1 || glue_valid;
    let mut all_str = true;
    let mut all_int = true;
    for v in pieces.values() {
        match v.kind() {
            Kind::Str(s) => {
                known = known.saturating_add(s.len());
                valid &= s.is_valid_utf8();
                all_int = false;
            }
            Kind::Int(n) => {
                known = known.saturating_add(php_runtime::string::long_str_len(*n));
                all_str = false;
            }
            Kind::Float(f) if !f.is_nan() => {
                known = known.saturating_add(24);
                all_str = false;
                all_int = false;
            }
            Kind::Undef | Kind::Null | Kind::Bool(_) => {
                known = known.saturating_add(1);
                all_str = false;
                all_int = false;
            }
            _ => return None,
        }
    }
    if count == 1 {
        if let Some(s) = pieces.values().next().and_then(Value::as_str) {
            return Some(Value::Str(s.clone()));
        }
    }
    let total = known.saturating_add(glue.len().saturating_mul(count - 1));
    if !fits(zstr_size(total)) {
        return None;
    }
    if all_str {
        let strs = pieces.values().map(|v| match v.kind() {
            Kind::Str(s) => s.as_bytes(),
            _ => &[],
        });
        return Some(Value::Str(ZStr::join_exact(glue, total, valid, strs)));
    }
    if all_int {
        // The exact size is known: each number written in place, a
        // one-byte glue (the usual `,`) stored, not copied.
        let out = ZStr::build(total, |out| {
            let mut at = 0;
            for (i, v) in pieces.values().enumerate() {
                if i > 0 {
                    if let [g] = glue {
                        out[at] = *g;
                    } else {
                        out[at..at + glue.len()].copy_from_slice(glue);
                    }
                    at += glue.len();
                }
                if let Kind::Int(n) = v.kind() {
                    let len = php_runtime::string::long_str_len(*n);
                    php_runtime::string::write_long_exact(*n, &mut out[at..at + len]);
                    at += len;
                }
            }
        });
        if valid {
            out.mark_valid_utf8();
        }
        return Some(Value::Str(out));
    }
    let mut out = ZStrBuilder::with_capacity(total);
    for (i, v) in pieces.values().enumerate() {
        if i > 0 {
            out.push_bytes(glue);
        }
        match v.kind() {
            Kind::Str(s) => out.push_bytes(s.as_bytes()),
            Kind::Int(n) => out.push_long(*n),
            Kind::Float(f) => {
                out.push_bytes(
                    php_runtime::float::format_double_zstr(*f, vm.precision, false).as_bytes(),
                );
            }
            Kind::Bool(true) => out.push_bytes(b"1"),
            _ => {}
        }
    }
    let out = out.finish();
    if valid && !out.is_valid_utf8() {
        out.mark_valid_utf8();
    }
    Some(Value::Str(out))
}

/// `ucfirst()`, `lcfirst()` (ref: `ext/standard/string.c`).
fn first_byte_mapped(args: &[&Value], map: fn(&u8) -> u8) -> Option<Value> {
    let &[Kind::Str(s)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    let Some(c) = s.as_bytes().first() else {
        return Some(Value::Str(ZStr::empty()));
    };
    let r = map(c);
    Some(Value::Str(if r == *c {
        s.clone()
    } else {
        ZStr::from_slice_mapped(s.as_bytes(), |b| b[0] = r)
    }))
}

fn ucfirst(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    first_byte_mapped(args, u8::to_ascii_uppercase)
}

fn lcfirst(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    first_byte_mapped(args, u8::to_ascii_lowercase)
}

fn trim(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    trim_args(args, TrimMode::Both)
}

fn ltrim(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    trim_args(args, TrimMode::Left)
}

fn rtrim(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    trim_args(args, TrimMode::Right)
}

/// `str_pad(string $string, int $length, string $pad_string = " ", int
/// $pad_type = STR_PAD_RIGHT)` (ref: `ext/standard/string.c`).
fn str_pad(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (s, len, pad, ty) = match *php_runtime::Kinds::of(args).as_slice() {
        [Kind::Str(s), Kind::Int(l)] => (s, *l, &b" "[..], transform::STR_PAD_RIGHT),
        [Kind::Str(s), Kind::Int(l), Kind::Str(p)] => {
            (s, *l, p.as_bytes(), transform::STR_PAD_RIGHT)
        }
        [Kind::Str(s), Kind::Int(l), Kind::Str(p), Kind::Int(t)] => (s, *l, p.as_bytes(), *t),
        _ => return None,
    };
    let target = usize::try_from(len).unwrap_or(0);
    if target > s.len() && !pad.is_empty() && (0..=2).contains(&ty) {
        if !fits(zstr_size(target)) {
            return None;
        }
        // The result's size is known, and the call cannot fail: it is
        // written into its string, with no builder to grow and trim
        // (`php_str_pad`: the pad bytes cycled on each side).
        // The bytes before the input; the rest go after it.
        let num = target - s.len();
        let left = match ty {
            transform::STR_PAD_LEFT => num,
            transform::STR_PAD_BOTH => num / 2,
            _ => 0,
        };
        // A one-byte pad is a fill; a longer one is written once and then
        // doubled (`memcpy` of the part written so far), not cycled a byte
        // at a time.
        let fill = |dst: &mut [u8]| {
            if let [b] = pad {
                dst.fill(*b);
                return;
            }
            let n = dst.len();
            let first = pad.len().min(n);
            dst[..first].copy_from_slice(&pad[..first]);
            let mut done = first;
            while done < n {
                let k = (done / pad.len() * pad.len()).min(n - done);
                dst.copy_within(..k, done);
                done += k;
            }
        };
        return Some(Value::Str(ZStr::build(target, |dst| {
            let (head, rest) = dst.split_at_mut(left);
            fill(head);
            let (mid, tail) = rest.split_at_mut(s.len());
            mid.copy_from_slice(s.as_bytes());
            fill(tail);
        })));
    }
    let mut out = Out(ZStrBuilder::new());
    match transform::str_pad_into(s.as_bytes(), len, pad, ty, &mut out) {
        Ok(true) => Some(Value::Str(out.0.finish())),
        Ok(false) => Some(Value::Str(s.clone())),
        Err(_) => None,
    }
}

/// `str_split(string $string, int $length = 1)` (ref:
/// `ext/standard/string.c`).
fn str_split(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (s, len) = match *php_runtime::Kinds::of(args).as_slice() {
        [Kind::Str(s)] => (s, 1),
        [Kind::Str(s), Kind::Int(l)] => (s, *l),
        _ => return None,
    };
    let chunk = usize::try_from(len).ok().filter(|&c| c > 0)?;
    let bytes = s.as_bytes();
    // Nothing to split: the shared empty array; one piece: the argument
    // itself (`GC_TRY_ADDREF(str)`).
    if bytes.is_empty() {
        return Some(Value::Array(ZArray::new()));
    }
    if chunk >= bytes.len() {
        return Some(Value::Array(ZArray::from_values([Value::Str(s.clone())])));
    }
    let pieces = bytes.len().div_ceil(chunk);
    if !fits(
        pieces
            .saturating_mul(ELEM_EMPTY)
            .saturating_add(bytes.len()),
    ) {
        return None;
    }
    Some(Value::Array(ZArray::from_list_sized(
        pieces,
        bytes.chunks(chunk).map(|p| Value::Str(ZStr::init_fast(p))),
    )))
}

/// `levenshtein(string $string1, string $string2, int $insertion_cost = 1,
/// int $replacement_cost = 1, int $deletion_cost = 1)` (ref:
/// `ext/standard/levenshtein.c`).
fn levenshtein(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (a, b, ins, rep, del) = match *php_runtime::Kinds::of(args).as_slice() {
        [Kind::Str(a), Kind::Str(b)] => (a, b, 1, 1, 1),
        [Kind::Str(a), Kind::Str(b), Kind::Int(i), Kind::Int(r), Kind::Int(d)] => {
            (a, b, *i, *r, *d)
        }
        _ => return None,
    };
    // The first of the two workspace rows the handler reserves.
    if !a.is_empty() && !b.is_empty() && !fits(b.len().saturating_add(1).saturating_mul(8)) {
        return None;
    }
    Some(Value::Int(analysis::levenshtein(
        a.as_bytes(),
        b.as_bytes(),
        ins,
        rep,
        del,
    )))
}

/// `similar_text(string $string1, string $string2)` without `$percent` (a
/// by-reference parameter) (ref: `ext/standard/string.c`).
fn similar_text(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let &[Kind::Str(a), Kind::Str(b)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    Some(Value::Int(
        analysis::similar_text(a.as_bytes(), b.as_bytes()).0,
    ))
}

/// `version_compare(string $version1, string $version2, ?string $operator =
/// null)` of strings without a null byte (ref: `ext/standard/versioning.c`).
fn version_compare(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (a, b, op) = match php_runtime::Kinds::of(args).as_slice() {
        &[Kind::Str(a), Kind::Str(b)] | &[Kind::Str(a), Kind::Str(b), Kind::Undef | Kind::Null] => {
            (a, b, None)
        }
        &[Kind::Str(a), Kind::Str(b), Kind::Str(op)] => (a, b, Some(op)),
        _ => return None,
    };
    if a.as_bytes().contains(&0) || b.as_bytes().contains(&0) {
        return None;
    }
    match op {
        None => Some(Value::Int(i64::from(versioning::version_compare(
            a.as_bytes(),
            b.as_bytes(),
        )))),
        Some(op) => versioning::version_compare_op(a.as_bytes(), b.as_bytes(), op.as_bytes())
            .ok()
            .map(Value::Bool),
    }
}

/// `str_replace()` of a string subject, without a count (ref:
/// `ext/standard/string.c` `php_str_replace_in_subject`): `$search` and
/// `$replace` strings, or arrays of strings (each search string applied
/// in turn to the result of the one before, paired with the replacement
/// at its position, or `""` past the end of an array). Anything else
/// (another type, which converts, or `$search` a string with an array
/// `$replace`, which throws) is the handler's.
pub(crate) fn str_replace(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    replace_values(args, false)
}

/// Whether `b` is valid UTF-8 (fast ASCII short-circuit).
#[inline]
fn is_valid_utf8_bytes(b: &[u8]) -> bool {
    b.is_ascii() || php_runtime::string::is_utf8(b)
}

/// Mutable-slot [`replace_values`] for `str_replace()` and `str_ireplace()`.
///
/// # Observability invariants
/// - Declines (`None`) before modifying or stealing any argument slot on
///   invalid arity, non-string subject, non-string needle/replacement elements,
///   or `string` `$search` with `array` `$replace` (which throws `TypeError`
///   even on an empty subject).
/// - Unchanged subjects return the input itself (stealing `rc == 1` or cloning
///   `rc >= 2`, matching C's `zend_string_copy`).
/// - Unique (`rc == 1`) subjects with `rb.len() <= sb.len()` mutate in place
///   via `make_mut()` + `shrink_in_place()` (zero heap allocation, `rc` stays
///   1, invisible to `debug_zval_dump()`). Whole-string matches with `!ci`
///   return `ZStr::empty()` / `ZStr::from_byte()` for 0/1-byte replacements
///   (matching C's `zend_string_init_fast`); shrinking to 0 bytes from partial
///   matches or `ci` returns a non-interned empty `ZStr::new(&[])` (matching
///   C's `zend_string_alloc(0, 0)`).
/// - Array `$search` steals `args[2]` only when either there is at most one
///   needle or every replacement satisfies `rlen <= ns.len()` (in which case
///   every sequential pass on `rc == 1` or `<= 7` bytes runs in place/on stack
///   and cannot fail `memory_limit`, so a bailout can never leave a mutated
///   slot behind).
/// - Cached hash and `F_LOWER` are invalidated by `make_mut()` /
///   `shrink_in_place()`; `F_VALID_UTF8` is preserved only when the subject
///   was `F_VALID_UTF8`, `sb` is non-empty valid UTF-8 (boundary-safe under
///   both exact and ASCII case-folded matching), and `rb` is valid UTF-8.
pub(crate) fn replace_values_mut(args: &mut [Value], ci: bool) -> Option<Value> {
    if args.len() != 3 || !args[2].is_string() {
        return None;
    }
    match (args[0].kind(), args[1].kind()) {
        (Kind::Str(_), Kind::Str(_)) => {
            if args[2].as_str()?.is_empty() {
                return Some(Value::Str(ZStr::empty()));
            }
            if args[0].as_str()?.is_empty() {
                return Some(Value::Str(steal_unique_str(&mut args[2]).unwrap_or_else(
                    || args[2].as_str().map_or_else(ZStr::empty, ZStr::clone),
                )));
            }
            if let Some(owned) = steal_unique_str(&mut args[2]) {
                let sb = args[0].as_str()?.as_bytes();
                let rb = args[1].as_str()?.as_bytes();
                return match replace_one_owned(owned, sb, rb, ci) {
                    Ok(res) => Some(Value::Str(res)),
                    Err(orig) => {
                        args[2] = Value::Str(orig);
                        None
                    }
                };
            }
            let sb = args[0].as_str()?.as_bytes();
            let rb = args[1].as_str()?.as_bytes();
            replace_one(args[2].as_str()?, sb, rb, ci).map(Value::Str)
        }
        (Kind::Array(_), Kind::Str(_) | Kind::Array(_)) => {
            if args[2].as_str()?.is_empty() {
                return Some(Value::Str(ZStr::empty()));
            }
            // Validate all needle/replacement elements are strings before
            // mutating/stealing `args[2]`, so declining leaves `args` intact.
            // Steal `args[2]` when there is at most one needle or every
            // non-empty needle satisfies `rlen <= ns.len()` (infallible
            // in-place / stack passes for `rc == 1` and `<= 7`-byte results).
            let needles = args[0].as_array()?;
            let n_count = needles.len();
            let mut all_non_growing = true;
            let mut repl_check = args[1].as_array().map(|a| a.iter());
            let single_len = args[1].as_str().map(ZStr::len);
            for (_, n) in needles {
                let Some(ns) = n.as_str() else {
                    return None;
                };
                let rlen = match &mut repl_check {
                    Some(it) => match it.next() {
                        Some((_, v)) => v.as_str()?.len(),
                        None => 0,
                    },
                    None => single_len.unwrap_or(0),
                };
                if !ns.is_empty() && rlen > ns.len() {
                    all_non_growing = false;
                }
            }
            let can_steal = n_count <= 1 || all_non_growing;
            let mut cur = if can_steal {
                steal_unique_str(&mut args[2])
                    .unwrap_or_else(|| args[2].as_str().map_or_else(ZStr::empty, ZStr::clone))
            } else {
                args[2].as_str()?.clone()
            };
            let needles = args[0].as_array()?;
            let mut repl = args[1].as_array().map(|a| a.iter());
            let single_rep = args[1].as_str().map(ZStr::as_bytes);
            for (_, n) in needles {
                let needle = n.as_str()?;
                let rep = match &mut repl {
                    Some(it) => it
                        .next()
                        .and_then(|(_, v)| v.as_str())
                        .map_or(&[][..], ZStr::as_bytes),
                    None => single_rep.unwrap_or(&[]),
                };
                if needle.is_empty() {
                    continue;
                }
                match replace_one_owned(cur, needle.as_bytes(), rep, ci) {
                    Ok(next) => {
                        cur = next;
                        if cur.is_empty() {
                            break;
                        }
                    }
                    Err(orig) => {
                        if args[2].is_null() {
                            args[2] = Value::Str(orig);
                        }
                        return None;
                    }
                }
            }
            Some(Value::Str(cur))
        }
        _ => None,
    }
}

/// [`replace_one`] taking an owned `subject`: mutates in place when `subject`
/// is uniquely held (`is_unique_counted()`) and `rb.len() <= sb.len()`
/// (same-length overwrite or shrinking compaction via `make_mut()` +
/// `shrink_in_place()`), uses a stack `[u8; 7]` buffer for inline short
/// strings with `rb.len() <= sb.len()`, and returns `subject` untouched when
/// `sb` does not occur. Returns `Err(subject)` if a growing/shared result
/// would exceed `memory_limit`.
#[allow(clippy::too_many_lines)]
pub(crate) fn replace_one_owned(
    mut subject: ZStr,
    sb: &[u8],
    rb: &[u8],
    ci: bool,
) -> Result<ZStr, ZStr> {
    let hay = subject.as_bytes();
    let first = if ci {
        search::memnistr(hay, sb)
    } else {
        search::memnstr(hay, sb)
    };
    let Some(first) = first else {
        return Ok(subject);
    };
    let slen = sb.len();
    let rlen = rb.len();
    let orig_len = hay.len();
    let preserve_utf8 = subject.is_valid_utf8()
        && !sb.is_empty()
        && is_valid_utf8_bytes(sb)
        && is_valid_utf8_bytes(rb);

    if rlen == slen && subject.is_unique_counted() {
        if let (&[from], &[to], false) = (sb, rb, ci) {
            let dst = subject.make_mut();
            for byte in &mut dst[first..] {
                if *byte == from {
                    *byte = to;
                }
            }
        } else if !ci {
            let mut pos = first;
            let dst = subject.make_mut();
            while pos + slen <= dst.len() {
                let Some(rel) = search::memnstr(&dst[pos..], sb) else {
                    break;
                };
                let hit = pos + rel;
                dst[hit..hit + rlen].copy_from_slice(rb);
                pos = hit + slen;
            }
        } else {
            let dst = subject.make_mut();
            dst[first..first + rlen].copy_from_slice(rb);
            let mut pos = first + slen;
            while pos + slen <= dst.len() {
                let Some(rel) = search::memnistr(&dst[pos..], sb) else {
                    break;
                };
                let hit = pos + rel;
                dst[hit..hit + rlen].copy_from_slice(rb);
                pos = hit + slen;
            }
        }
        if preserve_utf8 && !subject.is_valid_utf8() {
            subject.mark_valid_utf8();
        }
        return Ok(subject);
    }

    if rlen < slen && subject.is_unique_counted() {
        if slen == orig_len {
            if !ci {
                return Ok(match *rb {
                    [] => ZStr::empty(),
                    [b] => ZStr::from_byte(b),
                    _ => {
                        let dst = subject.make_mut();
                        dst[..rlen].copy_from_slice(rb);
                        subject.shrink_in_place(rlen);
                        if preserve_utf8 && !subject.is_valid_utf8() {
                            subject.mark_valid_utf8();
                        }
                        subject
                    }
                });
            }
            if rlen == 0 {
                return Ok(ZStr::new(&[]));
            }
            let dst = subject.make_mut();
            dst[..rlen].copy_from_slice(rb);
            subject.shrink_in_place(rlen);
            if preserve_utf8 && !subject.is_valid_utf8() {
                subject.mark_valid_utf8();
            }
            return Ok(subject);
        }
        let dst = subject.make_mut();
        let new_len = if let (&[from], &[], false) = (sb, rb, ci) {
            let mut write = first;
            let mut read = first + 1;
            if orig_len - first <= 64 {
                while read < orig_len {
                    let byte = dst[read];
                    if byte != from {
                        dst[write] = byte;
                        write += 1;
                    }
                    read += 1;
                }
            } else {
                while read < orig_len {
                    match search::find_byte(&dst[read..], from) {
                        Some(rel) => {
                            if rel > 0 {
                                dst.copy_within(read..read + rel, write);
                                write += rel;
                            }
                            read += rel + 1;
                        }
                        None => {
                            dst.copy_within(read..orig_len, write);
                            write += orig_len - read;
                            break;
                        }
                    }
                }
            }
            write
        } else {
            if rlen > 0 {
                dst[first..first + rlen].copy_from_slice(rb);
            }
            let mut write = first + rlen;
            let mut read = first + slen;
            while read + slen <= orig_len {
                let found = if ci {
                    search::memnistr(&dst[read..], sb)
                } else {
                    search::memnstr(&dst[read..], sb)
                };
                let Some(rel) = found else {
                    break;
                };
                if rel > 0 {
                    dst.copy_within(read..read + rel, write);
                    write += rel;
                }
                if rlen > 0 {
                    dst[write..write + rlen].copy_from_slice(rb);
                    write += rlen;
                }
                read += rel + slen;
            }
            if read < orig_len {
                dst.copy_within(read..orig_len, write);
                write += orig_len - read;
            }
            write
        };
        if new_len == 0 {
            return Ok(ZStr::new(&[]));
        }
        subject.shrink_in_place(new_len);
        if preserve_utf8 && !subject.is_valid_utf8() {
            subject.mark_valid_utf8();
        }
        return Ok(subject);
    }

    if rlen <= slen && orig_len <= 7 {
        if slen == orig_len && !ci {
            if rlen == 0 {
                return Ok(ZStr::empty());
            }
            if rlen == 1 {
                return Ok(ZStr::from_byte(rb[0]));
            }
        }
        let hay = subject.as_bytes();
        let mut buf = [0u8; 7];
        buf[..first].copy_from_slice(&hay[..first]);
        if rlen > 0 {
            buf[first..first + rlen].copy_from_slice(rb);
        }
        let mut write = first + rlen;
        let mut read = first + slen;
        while read + slen <= orig_len {
            let found = if ci {
                search::memnistr(&hay[read..], sb)
            } else {
                search::memnstr(&hay[read..], sb)
            };
            let Some(rel) = found else {
                break;
            };
            if rel > 0 {
                buf[write..write + rel].copy_from_slice(&hay[read..read + rel]);
                write += rel;
            }
            if rlen > 0 {
                buf[write..write + rlen].copy_from_slice(rb);
                write += rlen;
            }
            read += rel + slen;
        }
        if read < orig_len {
            let tail = orig_len - read;
            buf[write..write + tail].copy_from_slice(&hay[read..orig_len]);
            write += tail;
        }
        let out = ZStr::new(&buf[..write]);
        if preserve_utf8 && !out.is_valid_utf8() {
            out.mark_valid_utf8();
        }
        return Ok(out);
    }

    match replace_one(&subject, sb, rb, ci) {
        Some(res) => Ok(res),
        None => Err(subject),
    }
}

fn trim_mut(_vm: &Vm, args: &mut [Value]) -> Option<Value> {
    trim_args_mut(args, TrimMode::Both)
}

fn ltrim_mut(_vm: &Vm, args: &mut [Value]) -> Option<Value> {
    trim_args_mut(args, TrimMode::Left)
}

fn rtrim_mut(_vm: &Vm, args: &mut [Value]) -> Option<Value> {
    trim_args_mut(args, TrimMode::Right)
}

fn str_replace_mut(_vm: &Vm, args: &mut [Value]) -> Option<Value> {
    replace_values_mut(args, false)
}

pub(super) const MUT_ENTRIES: &[MutEntry] = &[
    (b"htmlspecialchars", htmlspecialchars_mut),
    (b"htmlspecialchars_decode", htmlspecialchars_decode_mut),
    (b"trim", trim_mut),
    (b"ltrim", ltrim_mut),
    (b"rtrim", rtrim_mut),
    (b"str_replace", str_replace_mut),
];

/// [`str_replace`], and `str_ireplace()` (`ci`).
pub(super) fn replace_values(args: &[&Value], ci: bool) -> Option<Value> {
    let &[search, replace, Kind::Str(subject)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    if subject.is_empty() {
        return Some(Value::Str(subject.clone()));
    }
    match (search, replace) {
        (Kind::Str(needle), Kind::Str(rep)) => {
            if needle.is_empty() {
                return Some(Value::Str(subject.clone()));
            }
            replace_one(subject, needle.as_bytes(), rep.as_bytes(), ci).map(Value::Str)
        }
        (Kind::Array(needles), Kind::Str(_) | Kind::Array(_)) => {
            let mut repl = match replace {
                Kind::Array(r) => Some(r.iter()),
                _ => None,
            };
            let mut cur = subject.clone();
            for (_, n) in needles {
                let Some(needle) = n.as_str() else {
                    return None;
                };
                let rep = match (&mut repl, replace) {
                    (Some(it), _) => match it.next().map(|(_, v)| v.kind()) {
                        Some(Kind::Str(r)) => r.as_bytes(),
                        Some(_) => return None,
                        None => &[][..],
                    },
                    (None, Kind::Str(r)) => r.as_bytes(),
                    _ => return None,
                };
                if needle.is_empty() {
                    continue;
                }
                cur = replace_one(&cur, needle.as_bytes(), rep, ci)?;
            }
            Some(Value::Str(cur))
        }
        _ => None,
    }
}

/// One search string `sb` (not empty) replaced by `rb` in `subject` (not
/// empty): the subject itself when the search string does not occur, else
/// one exactly sized result; `None` when the result would not fit the
/// memory limit.
fn replace_one(subject: &ZStr, sb: &[u8], rb: &[u8], ci: bool) -> Option<ZStr> {
    // The first matches' offsets are kept, so the copy does not search again.
    const KEPT: usize = 32;
    let hay = subject.as_bytes();
    let first = if ci {
        search::memnistr(hay, sb)
    } else {
        search::memnstr(hay, sb)
    };
    let Some(first) = first else {
        return Some(subject.clone());
    };
    if let (&[from], &[to], false) = (sb, rb, ci) {
        // One byte for another (`php_char_to_str_ex()`): the subject
        // copied, and the bytes from the first hit on swapped in one pass.
        return Some(ZStr::from_slice_mapped(hay, |dst| {
            for c in &mut dst[first..] {
                if *c == from {
                    *c = to;
                }
            }
        }));
    }
    // Case-insensitive: looked for in a copy in lower case
    // (`php_str_to_str_i_ex()`), made once.
    let (lowered, folded);
    let (text, needle): (&[u8], &[u8]) = if ci {
        if !fits(zstr_size(hay.len())) {
            return None;
        }
        lowered = hay[first..].to_ascii_lowercase();
        folded = sb.to_ascii_lowercase();
        (&lowered, &folded)
    } else {
        (&hay[first..], sb)
    };
    if rb.len() == sb.len() {
        // Written over in a copy, in one pass.
        return Some(ZStr::from_slice_mapped(hay, |dst| {
            search::for_each_match(text, needle, |r| {
                dst[first + r..first + r + rb.len()].copy_from_slice(rb);
            });
        }));
    }
    let mut at = [0usize; KEPT];
    let mut count = 0usize;
    if let &[b] = needle {
        // One byte: the hits counted eight bytes a step.
        count = search::count_byte(text, b);
    } else {
        search::for_each_match(text, needle, |r| {
            if count < KEPT {
                at[count] = first + r;
            }
            count += 1;
        });
    }
    let size = if rb.len() > sb.len() {
        let grown = hay
            .len()
            .saturating_add(count.saturating_mul(rb.len() - sb.len()));
        // The handler reserves the grown size first (the memory-limit check).
        if !fits(zstr_size(grown)) {
            return None;
        }
        grown
    } else {
        hay.len() - count * (sb.len() - rb.len())
    };
    Some(ZStr::fill_exact(size, false, |w| {
        let mut src = 0;
        let mut put = |w: &mut php_runtime::string::ZStrFill<'_>, m: usize| {
            w.push(&hay[src..m]);
            w.push(rb);
            src = m + sb.len();
        };
        if let (&[b], true) = (needle, count * 16 >= text.len()) {
            // Hits closer than 16 bytes apart on average: found in one pass
            // rather than a search each.
            search::for_each_byte(text, b, |r| put(w, first + r));
        } else if count <= KEPT && needle.len() > 1 {
            for &m in &at[..count] {
                put(w, m);
            }
        } else {
            search::for_each_match(text, needle, |r| put(w, first + r));
        }
        w.push(&hay[src..]);
    }))
}

/// `sscanf($string, $format)` (without variables; a malformed format is the
/// handler's to report).
fn sscanf(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    use php_stdstr::scanf::{self, ScanValue, SscanfResult};
    let &[Kind::Str(s), Kind::Str(f)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    match scanf::sscanf_as(s.as_bytes(), f.as_bytes(), 0, |b: &[u8]| ZStr::new(b)).ok()? {
        SscanfResult::Array(None) => Some(Value::Null),
        SscanfResult::Array(Some(vals)) => Some(Value::Array(ZArray::from_values(
            vals.into_iter().map(|v| match v {
                None => Value::Null,
                Some(ScanValue::Int(i)) => Value::Int(i),
                Some(ScanValue::Float(x)) => Value::Float(x),
                Some(ScanValue::Str(b)) => Value::Str(b),
            }),
        ))),
        SscanfResult::Assigned { .. } => None,
    }
}

/// `preg_replace(string $pattern, string $replacement, string $subject,
/// int $limit = -1)` of a compiled pattern (ref: `ext/pcre/php_pcre.c`):
/// the PCRE extension's in-place hook answers it, or declines.
pub(crate) fn preg_replace(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (p, r, s, limit) = match *php_runtime::Kinds::of(args).as_slice() {
        [Kind::Str(p), Kind::Str(r), Kind::Str(s)] => (p, r, s, -1),
        [Kind::Str(p), Kind::Str(r), Kind::Str(s), Kind::Int(l)] => (p, r, s, *l),
        _ => return None,
    };
    crate::ext::preg_replace_in_place(p, r, s, limit)
}

/// `preg_split(string $pattern, string $subject, int $limit = -1, int
/// $flags = 0)` of a compiled pattern (see [`preg_replace`]).
fn preg_split(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (p, s, limit, flags) = match *php_runtime::Kinds::of(args).as_slice() {
        [Kind::Str(p), Kind::Str(s)] => (p, s, -1, 0),
        [Kind::Str(p), Kind::Str(s), Kind::Int(l)] => (p, s, *l, 0),
        [Kind::Str(p), Kind::Str(s), Kind::Int(l), Kind::Int(f)] => (p, s, *l, *f),
        _ => return None,
    };
    crate::ext::preg_split_in_place(p, s, limit, flags)
}

/// `preg_grep(string $pattern, array $array, int $flags = 0)` of a
/// compiled pattern and an array of strings (see [`preg_replace`]).
fn preg_grep(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (p, a, flags) = match *php_runtime::Kinds::of(args).as_slice() {
        [Kind::Str(p), Kind::Array(a)] => (p, a, 0),
        [Kind::Str(p), Kind::Array(a), Kind::Int(f)] => (p, a, *f),
        _ => return None,
    };
    crate::ext::preg_grep_in_place(p, a, flags)
}

/// `json_encode($value, $flags = 0, $depth = 512)` of a plain value
/// (the JSON extension's hook declines any other shape).
fn json_encode(vm: &Vm, args: &[&Value]) -> Option<Value> {
    // `php_json_encode_array()` runs `php_json_check_stack_limit()` before
    // encoding any array, an empty one included (ext/json/json_encoder.c):
    // a leaf answer for an array is only correct while the native stack
    // provably is not exhausted, so an array takes the framed call — which
    // runs the check — unless the cached stack state says it is not.
    if matches!(args.first().map(|v| v.kind()), Some(Kind::Array(_)))
        && vm.native_stack_exhausted_cached() != Some(false)
    {
        return None;
    }
    crate::ext::json_encode_leaf(args, vm.serialize_precision)
}

/// `http_build_query($data, ...)` of plain data (the `standard`
/// extension's hook declines any other shape).
fn http_build_query(vm: &Vm, args: &[&Value]) -> Option<Value> {
    crate::ext::http_build_query_leaf(vm, args)
}

pub(super) const ENTRIES: &[Entry] = &[
    (b"preg_replace", preg_replace),
    (b"preg_split", preg_split),
    (b"htmlspecialchars", htmlspecialchars),
    (b"htmlspecialchars_decode", htmlspecialchars_decode),
    (b"ucfirst", ucfirst),
    (b"lcfirst", lcfirst),
    (b"trim", trim),
    (b"ltrim", ltrim),
    (b"rtrim", rtrim),
    (b"str_pad", str_pad),
    (b"str_split", str_split),
    (b"levenshtein", levenshtein),
    (b"similar_text", similar_text),
    (b"version_compare", version_compare),
    (b"str_replace", str_replace),
    (b"implode", implode),
    (b"join", implode),
    (b"mb_strwidth", super::mbstring::mb_strwidth),
    (b"mb_encoding_aliases", super::mbstring::mb_encoding_aliases),
    (b"mb_convert_kana", super::mbstring::mb_convert_kana),
    (b"sscanf", sscanf),
    (b"preg_grep", preg_grep),
    (b"json_encode", json_encode),
    (b"date_timezone_set", super::date::date_timezone_set),
    (b"date_time_set", super::date::date_time_set),
    (b"date_date_set", super::date::date_date_set),
    (b"date_isodate_set", super::date::date_isodate_set),
    (b"date_timestamp_set", super::date::date_timestamp_set),
    (b"http_build_query", http_build_query),
];

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};

    fn s(v: &str) -> Value {
        Value::Str(ZStr::from(v))
    }

    fn list(v: &[&str]) -> Value {
        Value::Array(ZArray::from_values(v.iter().map(|x| s(x))))
    }

    fn replaced(search: &Value, replace: &Value, subject: &str) -> Option<String> {
        let subject = s(subject);
        match replace_values(&[search, replace, &subject], false)?.into_owned() {
            Owned::Str(r) => Some(r.to_string_lossy()),
            _ => None,
        }
    }

    // Expected values from php8.5.
    #[test]
    fn array_replace_matches_php() {
        let two = list(&["o", "l"]);
        assert_eq!(
            replaced(&two, &list(&["0", "1"]), "hello world").as_deref(),
            Some("he110 w0r1d")
        );
        assert_eq!(
            replaced(&list(&["a", "b", "c"]), &list(&["b", "c"]), "aabbcc").as_deref(),
            Some("")
        );
        assert_eq!(
            replaced(&list(&["o", "", "l"]), &s("X"), "hello").as_deref(),
            Some("heXXX")
        );
        assert_eq!(
            replaced(&two, &list(&["0"]), "hello").as_deref(),
            Some("he0")
        );
        // A string search with an array replace throws: the handler's.
        assert!(replaced(&s("o"), &list(&["0"]), "hello").is_none());
        assert!(replaced(&list(&["o"]), &Value::Int(1), "hello").is_none());
    }

    #[test]
    fn shrinking_rc1_replace_preserves_hash_and_utf8_invariants() {
        // Unique rc==1 heap string shrunk in place: cached hash must be
        // invalidated and UTF-8 flag preserved only for UTF-8-safe needle/rep.
        let z = ZStr::new(b"hello\r\nworld\r\nfoo\r\nbar");
        z.mark_valid_utf8();
        let old_hash = z.hash_value();
        let out = replace_one_owned(z, b"\r", b"", false).unwrap();
        assert_eq!(out.as_bytes(), b"hello\nworld\nfoo\nbar");
        assert!(out.is_valid_utf8());
        assert_ne!(out.hash_value(), old_hash);
        assert_eq!(
            out.hash_value(),
            ZStr::new(b"hello\nworld\nfoo\nbar").hash_value()
        );

        // Long (>64B) single-byte deletion exercises the `find_byte` path.
        let long = b"abcdefgh-".repeat(16);
        let z_long = ZStr::new(&long);
        z_long.mark_valid_utf8();
        let out_long = replace_one_owned(z_long, b"-", b"", false).unwrap();
        assert_eq!(out_long.as_bytes(), b"abcdefgh".repeat(16).as_slice());
        assert!(out_long.is_valid_utf8());

        // Multi-byte shrinking & case-insensitive shrinking.
        let z_ci = ZStr::new(b"Hello <BR> World <br> End");
        z_ci.mark_valid_utf8();
        let out_ci = replace_one_owned(z_ci, b"<br>", b"\n", true).unwrap();
        assert_eq!(out_ci.as_bytes(), b"Hello \n World \n End");
        assert!(out_ci.is_valid_utf8());

        // Non-UTF-8 needle splits a multi-byte char: MUST clear `F_VALID_UTF8`.
        let z_utf = ZStr::new("caf\u{e9}_0123456789".as_bytes());
        z_utf.mark_valid_utf8();
        let out_bad = replace_one_owned(z_utf, b"\xa9", b"", false).unwrap();
        assert_eq!(out_bad.as_bytes(), b"caf\xc3_0123456789");
        assert!(!out_bad.is_valid_utf8());

        // Non-UTF-8 replacement: MUST clear `F_VALID_UTF8`.
        let z_utf2 = ZStr::new(b"hello_world_0123456789");
        z_utf2.mark_valid_utf8();
        let out_bad2 = replace_one_owned(z_utf2, b"world", b"\xff", false).unwrap();
        assert_eq!(out_bad2.as_bytes(), b"hello_\xff_0123456789");
        assert!(!out_bad2.is_valid_utf8());

        // Sequential array needles on rc==1 unique subject.
        let mut args = [
            list(&["\r", "-", "<br>"]),
            s(""),
            Value::Str(ZStr::new(b"a\r-b<br>c\r-d<br>e")),
        ];
        let res = replace_values_mut(&mut args, true).unwrap();
        assert_eq!(res.as_str().unwrap().as_bytes(), b"abcde");

        // String search + array replace on empty subject must decline for TypeError.
        let mut bad_args = [s("a"), list(&["b"]), Value::Str(ZStr::empty())];
        assert!(replace_values_mut(&mut bad_args, false).is_none());
    }
}
