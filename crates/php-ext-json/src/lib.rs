// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ext/json` for the FerricPHP VM: binds the `php-json` library through the
//! `php_vm::ext` extension API.
//!
//! * `json_encode`, `json_decode`, `json_validate`, `json_last_error`,
//!   `json_last_error_msg` with php-src's exact `ValueError`s and
//!   `JSON_THROW_ON_ERROR` handling (all in [`php_json::functions`]).
//! * The `JSON_*` constants.
//! * `JsonSerializable` / `JsonException` (registered here only when the VM
//!   does not already provide them).
//!
//! The per-request last-error state (`JSON_G(error_details)`) lives in a
//! thread-local [`JsonState`], reset at request shutdown.

#![forbid(unsafe_code)]

mod host;

use host::VmJsonHost;
use php_json::flags::{DEFAULT_DEPTH, FORCE_OBJECT, THROW_ON_ERROR};
use php_json::plain::{
    encode_plain_with, estimate_capacity, PlainEncoder, PlainHost, MAX_LEVEL, PLAIN_FLAGS,
};
use php_json::{functions, JsonState};
use php_runtime::string::{format_long, ZStrBuilder, LONG_MAX_LEN};
use php_runtime::{KeyRef, Kind, Obj, Value, ZArray, ZStr};
use php_vm::class::InternalKind;
use php_vm::ext::{acc, class_flags, Args, ClassBuilder, Extension, ModuleBuilder, VmResult};
use php_vm::object::{self, oflags, ObjectData};
use php_vm::Vm;
use std::cell::RefCell;

thread_local! {
    /// `JSON_G(error_details)` of the running request.
    static STATE: RefCell<JsonState> = RefCell::new(JsonState::new());
    /// Cached static `ZStr` messages for the 12 `ErrorCode` variants (zero
    /// allocation on repeated `json_last_error_msg()` calls without location).
    static ERROR_MSGS: RefCell<[Option<ZStr>; 12]> = const { RefCell::new([const { None }; 12]) };
}

fn direct_last_error_msg() -> Value {
    let err = STATE.with(|s| s.borrow().last_error);
    if err.line == 0 || err.column == 0 {
        let idx = err.code as usize;
        if idx < 12 {
            let z = ERROR_MSGS.with(|c| {
                let mut arr = c.borrow_mut();
                if let Some(s) = &arr[idx] {
                    s.clone()
                } else {
                    let s = ZStr::from(err.code.message());
                    arr[idx] = Some(s.clone());
                    s
                }
            });
            return Value::Str(z);
        }
    }
    Value::from(err.msg())
}

/// Runs `f` with the request's [`JsonState`] taken out of the thread-local
/// slot, so that nested `json_*` calls made from `jsonSerialize()` see (and
/// update) a consistent state.
fn with_state<R>(f: impl FnOnce(&mut JsonState) -> R) -> R {
    let mut st = STATE.with(|s| *s.borrow());
    let r = f(&mut st);
    STATE.with(|s| *s.borrow_mut() = st);
    r
}

/// The `json` extension.
#[derive(Debug, Clone, Copy, Default)]
pub struct Json;

/// Object flags disqualifying an object from the frameless plain fast path.
const BAD_OBJ_FLAGS: u32 = oflags::LAZY
    | oflags::PROP_ORDER
    | oflags::STALE_PROPS
    | oflags::EXTRA
    | oflags::TAIL_STATE
    | oflags::INLINE_NATIVE;

/// Static-dispatch [`PlainHost`] for [`json_encode_leaf`]: checks
/// `memory_limit` headroom on buffer growth and encodes plain acyclic
/// `stdClass` / public-declared DTO objects directly from [`ObjectData`].
struct VmPlainHost {
    check_mem: bool,
    open_objs: [usize; MAX_LEVEL],
    open_len: usize,
}

impl VmPlainHost {
    fn encode_dynamic_props(
        &mut self,
        enc: &mut PlainEncoder<'_>,
        table: &ZArray,
        level: i64,
        first: &mut bool,
    ) -> bool {
        for (key, data) in table {
            match key.kind() {
                KeyRef::Str(k) => {
                    if k.as_bytes().first() == Some(&0) {
                        continue;
                    }
                    if !*first && !enc.push_byte(self, b',') {
                        return false;
                    }
                    *first = false;
                    if !enc.encode_key_str(self, k) {
                        return false;
                    }
                }
                KeyRef::Int(i) => {
                    if !*first && !enc.push_byte(self, b',') {
                        return false;
                    }
                    *first = false;
                    if !enc.encode_key_int(self, *i) {
                        return false;
                    }
                }
            }
            if !enc.push_byte(self, b':') || !enc.encode_value(self, data, level) {
                return false;
            }
        }
        true
    }

    fn encode_plain_object_body(
        &mut self,
        enc: &mut PlainEncoder<'_>,
        d: &ObjectData,
        level: i64,
    ) -> bool {
        if d.class.props.is_empty() {
            let Ok(dyn_guard) = d.dynamic.try_borrow() else {
                return false;
            };
            let Some(table) = dyn_guard.as_ref() else {
                return enc.push_bytes(self, b"{}");
            };
            if table.is_empty() {
                return enc.push_bytes(self, b"{}");
            }
            if !enc.push_byte(self, b'{') {
                return false;
            }
            let mut first = true;
            if !self.encode_dynamic_props(enc, table, level, &mut first) {
                return false;
            }
            return enc.push_byte(self, b'}');
        }
        if !enc.push_byte(self, b'{') {
            return false;
        }
        let mut first = true;
        {
            let Ok(slots) = d.slots.try_borrow() else {
                return false;
            };
            for pi in &d.class.props {
                if pi.visibility() != acc::PUBLIC {
                    continue;
                }
                let Some(val) = slots.get(pi.slot as usize).and_then(Value::as_opt) else {
                    continue;
                };
                if !first && !enc.push_byte(self, b',') {
                    return false;
                }
                first = false;
                if !enc.encode_key_str(self, &pi.name)
                    || !enc.push_byte(self, b':')
                    || !enc.encode_value(self, val, level)
                {
                    return false;
                }
            }
        }
        let Ok(dyn_guard) = d.dynamic.try_borrow() else {
            return false;
        };
        if let Some(table) = dyn_guard.as_ref() {
            if !self.encode_dynamic_props(enc, table, level, &mut first) {
                return false;
            }
        }
        enc.push_byte(self, b'}')
    }
}

impl PlainHost for VmPlainHost {
    #[inline]
    fn reserve(&mut self, buf: &mut ZStrBuilder, additional: usize) -> bool {
        if !self.check_mem {
            if buf.len().checked_add(additional).is_none() {
                return false;
            }
            buf.reserve(additional);
            return true;
        }
        match php_json::memory::grow_output(
            buf.capacity(),
            buf.len(),
            additional,
            php_memlimit::would_fit,
        ) {
            Ok(cap) => {
                buf.reserve_exact(cap - buf.len());
                !php_vm::oom_pending()
            }
            Err(_) => false,
        }
    }

    #[inline]
    fn reserve_exact(&mut self, buf: &mut ZStrBuilder, exact: usize) -> bool {
        let Some(needed) = buf.len().checked_add(exact) else {
            return false;
        };
        if !self.check_mem {
            buf.reserve_exact(exact);
            return true;
        }
        let room = buf.capacity() - buf.len();
        if exact <= room {
            return true;
        }
        let delta = php_json::memory::smart_str_size(needed).saturating_sub(buf.capacity());
        if !php_memlimit::would_fit(delta) {
            return false;
        }
        buf.reserve_exact(exact);
        !php_vm::oom_pending()
    }

    fn encode_object(&mut self, enc: &mut PlainEncoder<'_>, obj: &Obj, level: i64) -> bool {
        let addr = obj.addr();
        if self.open_len >= self.open_objs.len() || self.open_objs[..self.open_len].contains(&addr)
        {
            return false;
        }
        let d = object::data(obj);
        let cls = &d.class;
        if cls.is_enum()
            || cls.hooks.is_some()
            || cls.internal != InternalKind::None
            || cls.magic.debug_info.is_some()
            || d.flags.get() & BAD_OBJ_FLAGS != 0
            || (!cls.interfaces.is_empty() && cls.instance_of_name(b"jsonserializable"))
            || (!cls.props.is_empty()
                && cls
                    .props
                    .iter()
                    .any(|p| p.hooks.is_some() || p.is_virtual()))
        {
            return false;
        }
        let idx = self.open_len;
        self.open_objs[idx] = addr;
        self.open_len = idx + 1;
        let ok = self.encode_plain_object_body(enc, d, level);
        self.open_len = idx;
        ok
    }
}

/// Estimates initial output buffer capacity for `value`, inspecting plain
/// object property counts when `value` is a top-level object.
#[inline]
fn estimate_leaf_capacity(value: &Value) -> usize {
    if let Kind::Object(o) = value.kind() {
        let d = object::data(o);
        let dyn_len = d
            .dynamic
            .try_borrow()
            .ok()
            .map_or(0, |g| g.as_ref().map_or(0, |t| t.len()));
        let total = d.class.props.len().saturating_add(dyn_len);
        if total == 0 {
            return 2;
        }
        return total.saturating_mul(24).clamp(64, 64 * 1024);
    }
    estimate_capacity(value)
}

#[inline]
fn finish_leaf(flags: i64, out: ZStr) -> Value {
    // `ext/json/json.c`: when `JSON_THROW_ON_ERROR` is set (and
    // `JSON_PARTIAL_OUTPUT_ON_ERROR` is not — `PLAIN_FLAGS` excludes it),
    // `JSON_G(error_details)` is left untouched on both success and error.
    if flags & THROW_ON_ERROR == 0 {
        STATE.with(|s| s.borrow_mut().clear());
    }
    Value::Str(out)
}

/// The frameless `json_encode()` fast path ([`php_vm::ext::JsonEncodeLeafFn`]).
///
/// # Observability Invariants
///
/// Returns `Some(Value::Str(out))` only when output and all observable VM state
/// match framed [`json_encode`] byte-for-byte:
/// - **Argument types & range:** exact arity 1..=3 with `int` `$flags`/`$depth`
///   and `$depth` inside C `int` (`i32::MIN..=i32::MAX`); otherwise bails to
///   the framed handler for ZPP coercion / `TypeError` / `ValueError`.
/// - **Flags & `json_last_error()`:** only [`PLAIN_FLAGS`] (including
///   `JSON_THROW_ON_ERROR`, excluding `JSON_PARTIAL_OUTPUT_ON_ERROR`); clears
///   `STATE.last_error` iff `JSON_THROW_ON_ERROR` is clear (matching
///   `ext/json/json.c:261-278`), and bails on *any* error so `JsonException`
///   captures the full PHP stack trace.
/// - **`memory_limit` & pending OOM:** bails immediately if `oom_pending()` is
///   set, checks `php_memlimit::would_fit` before pre-sizing and on every
///   buffer growth beyond spare capacity, and trims buffers `> 16 KiB` with
///   `finish_trimmed()` so `memory_get_usage()` matches C's `smart_str_extract`.
/// - **Recursion & nested `json_encode()`:** bails immediately if an enclosing
///   `json_encode()` holds active guards (`has_active_guards()`), rejects
///   `Value::Reference`, tracks open object identities in a stack array for
///   cycle detection, and caps nesting at [`MAX_LEVEL`] (`64`).
/// - **Objects:** handles only plain acyclic `stdClass` / user objects with no
///   `JsonSerializable`, not an enum, no custom `ClassHooks`, `InternalKind::None`,
///   no `__debugInfo`, no `LAZY | PROP_ORDER | STALE_PROPS | EXTRA | TAIL_STATE
///   | INLINE_NATIVE`, no property hooks or virtual properties, skipping
///   non-public/uninitialized declared slots and `\0`-prefixed dynamic keys.
/// - **UTF-8:** marks every clean input string and the returned JSON `ZStr`
///   valid UTF-8 (`F_VALID_UTF8`); never modifies refcounts or GC root buffers.
fn json_encode_leaf(args: &[&Value], precision: i64) -> Option<Value> {
    let int_at = |i: usize| args.get(i).and_then(|v| v.as_int());
    let (value, flags, depth) = match (args, int_at(1), int_at(2)) {
        ([v], _, _) => (*v, 0, DEFAULT_DEPTH),
        ([v, _], Some(f), _) => (*v, f, DEFAULT_DEPTH),
        ([v, _, _], Some(f), Some(d)) => (*v, f, d),
        _ => return None,
    };
    if flags & !PLAIN_FLAGS != 0 {
        return None;
    }
    // A depth outside the C `int` is the handler's `ValueError`.
    if !(i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&depth) {
        return None;
    }
    if php_vm::oom_pending() || php_json::host::has_active_guards() {
        return None;
    }
    // Zero-allocation inline shortcuts for tiny top-level values.
    match value.kind() {
        Kind::Null => return Some(finish_leaf(flags, ZStr::from_ascii(b"null"))),
        Kind::Bool(true) => return Some(finish_leaf(flags, ZStr::from_ascii(b"true"))),
        Kind::Bool(false) => return Some(finish_leaf(flags, ZStr::from_ascii(b"false"))),
        Kind::Int(i) => {
            let mut digits = [0u8; LONG_MAX_LEN];
            return Some(finish_leaf(
                flags,
                ZStr::from_ascii(format_long(*i, &mut digits)),
            ));
        }
        Kind::Str(s) if s.is_empty() => return Some(finish_leaf(flags, ZStr::from_ascii(b"\"\""))),
        Kind::Array(a) if a.is_empty() => {
            if depth < 1 {
                return None;
            }
            let text: &[u8] = if flags & FORCE_OBJECT != 0 {
                b"{}"
            } else {
                b"[]"
            };
            return Some(finish_leaf(flags, ZStr::from_ascii(text)));
        }
        _ => {}
    }
    let est = estimate_leaf_capacity(value);
    if est > (usize::MAX >> 2) {
        return None;
    }
    let unlimited = php_memlimit::is_unlimited();
    if !unlimited && est > 7 && !php_memlimit::would_fit(php_json::memory::smart_str_size(est)) {
        return None;
    }
    let mut out = if est > 256 * 1024 {
        let mut b = ZStrBuilder::new();
        b.reserve_exact(est);
        b
    } else if est > 7 {
        ZStrBuilder::with_capacity(est)
    } else {
        ZStrBuilder::new()
    };
    let mut host = VmPlainHost {
        check_mem: !unlimited,
        open_objs: [0; MAX_LEVEL],
        open_len: 0,
    };
    if !encode_plain_with(&mut out, value, flags, depth, precision, &mut host) {
        return None;
    }
    if php_vm::oom_pending() {
        return None;
    }
    let out = if out.capacity() > 16 * 1024 {
        out.finish_trimmed()
    } else {
        out.finish()
    };
    out.mark_valid_utf8();
    Some(finish_leaf(flags, out))
}

fn json_encode(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let value = a.at(0);
    let flags = if a.has(1) { a.int(1) } else { 0 };
    let depth = if a.has(2) { a.int(2) } else { DEFAULT_DEPTH };
    let mut st = STATE.with(|s| *s.borrow());
    let r = {
        let mut h = VmJsonHost::new(vm);
        functions::json_encode(&mut st, &mut h, &value, flags, depth)
    };
    STATE.with(|s| *s.borrow_mut() = st);
    if r.is_err() && php_vm::oom_pending() {
        // The output did not fit in `memory_limit`: the VM raises the
        // fatal after the call (`RETURN_OOM()`).
        return Ok(Value::Null);
    }
    let r = r.map_err(|e| host::rt_throw(vm, e))?;
    if let Kind::Str(out) = r.kind() {
        out.mark_valid_utf8();
    }
    Ok(r)
}

fn json_decode(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let json = a.str(0);
    let assoc = a.opt(1).map(|v| matches!(v.kind(), Kind::Bool(true)));
    let depth = if a.has(2) { a.int(2) } else { DEFAULT_DEPTH };
    let flags = if a.has(3) { a.int(3) } else { 0 };
    let mut st = STATE.with(|s| *s.borrow());
    let r = {
        let mut h = VmJsonHost::new(vm);
        functions::json_decode(&mut st, &mut h, json.as_bytes(), assoc, depth, flags)
    };
    STATE.with(|s| *s.borrow_mut() = st);
    if php_vm::oom_pending() {
        // `RETURN_OOM()`: the VM raises the memory-limit fatal after the
        // call, even with `JSON_THROW_ON_ERROR`.
        return Ok(Value::Null);
    }
    let r = r.map_err(|e| host::rt_throw(vm, e))?;
    Ok(r)
}

/// [`php_vm::ext::JsonDecodeLeafFn`]: `json_decode($json[, $assoc[, $depth[, $flags]]])`
/// run straight from `DO_ICALL` without `Args` framing when arguments already have
/// their exact PHP types and no `JSON_THROW_ON_ERROR` exception or OOM occurs.
fn json_decode_leaf(vm: &mut Vm, args: &[&Value]) -> Option<Value> {
    if args.is_empty() || args.len() > 4 {
        return None;
    }
    let Kind::Str(json) = args[0].kind() else {
        return None;
    };
    let assoc = match args.get(1).map(|v| v.kind()) {
        None | Some(Kind::Null) => None,
        Some(Kind::Bool(b)) => Some(*b),
        _ => return None,
    };
    let depth = match args.get(2).map(|v| v.kind()) {
        None => DEFAULT_DEPTH,
        Some(Kind::Int(d)) if *d > 0 && *d <= 0x7fff_ffff => *d,
        _ => return None,
    };
    let flags = match args.get(3).map(|v| v.kind()) {
        None => 0,
        Some(Kind::Int(f)) => *f,
        _ => return None,
    };
    let bytes = json.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let skip_oom = php_memlimit::is_unlimited()
        || php_memlimit::would_fit(bytes.len().saturating_mul(128).saturating_add(1 << 16));
    if !skip_oom && !php_memlimit::would_fit(bytes.len().saturating_mul(16).saturating_add(1 << 16))
    {
        return None;
    }
    if php_vm::oom_pending() {
        return None;
    }
    let throw = flags & THROW_ON_ERROR != 0;
    let r = {
        let mut h = VmJsonHost::new(vm);
        if skip_oom {
            php_json::decode::decode_unchecked_oom(bytes, assoc, depth, flags, &mut h)
        } else {
            php_json::decode::decode(bytes, assoc, depth, flags, &mut h)
        }
    };
    if php_vm::oom_pending() {
        return None;
    }
    match r {
        Ok(val) => {
            if !throw {
                STATE.with(|s| s.borrow_mut().clear());
            }
            Some(val)
        }
        Err(php_json::DecodeError::Json(e)) => {
            if throw {
                // Leave JSON_THROW_ON_ERROR failures to the framed handler so
                // exception backtraces include the `json_decode` frame cleanly.
                None
            } else {
                STATE.with(|s| s.borrow_mut().last_error = e);
                Some(Value::Null)
            }
        }
        Err(php_json::DecodeError::Exception(_)) => None,
    }
}

fn json_validate(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let json = a.str(0);
    let depth = if a.has(1) { a.int(1) } else { DEFAULT_DEPTH };
    let flags = if a.has(2) { a.int(2) } else { 0 };
    with_state(|st| functions::json_validate(st, json.as_bytes(), depth, flags))
        .map(Value::Bool)
        .map_err(|e| host::rt_throw(vm, e))
}

#[allow(clippy::unnecessary_wraps)] // native handler signature
fn json_last_error(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Int(with_state(|st| functions::json_last_error(st))))
}

#[allow(clippy::unnecessary_wraps)] // native handler signature
fn json_last_error_msg(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(direct_last_error_msg())
}

impl Extension for Json {
    fn name(&self) -> &'static str {
        "json"
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        php_vm::ext::set_json_last_error_msg_hook(direct_last_error_msg);
        for (name, value) in php_json::flags::CONSTANTS {
            m.constant(name, Value::Int(*value));
        }
        m.function_static(
            "json_encode(mixed $value, int $flags = 0, int $depth = 512): string|false",
            json_encode,
        )
        .function_static(
            "json_decode(string $json, ?bool $associative = null, int $depth = 512, int $flags = 0): mixed",
            json_decode,
        )
        .function_static(
            "json_validate(string $json, int $depth = 512, int $flags = 0): bool",
            json_validate,
        )
        .function_static("json_last_error(): int", json_last_error)
        .function_static("json_last_error_msg(): string", json_last_error_msg);

        let vm = m.vm();
        if vm.find_class(b"jsonserializable").is_none() {
            ClassBuilder::new(php_json::JSON_SERIALIZABLE_INTERFACE)
                .flags(class_flags::INTERFACE)
                .abstract_method("jsonSerialize(): mixed", acc::PUBLIC)
                .register(vm);
        }
        if vm.find_class(b"jsonexception").is_none() {
            ClassBuilder::new(php_json::JSON_EXCEPTION_CLASS)
                .extends(vm, "Exception")
                .register(vm);
        }
        php_vm::ext::set_json_encode_hook(json_encode_leaf);
        php_vm::ext::set_json_decode_hook(json_decode_leaf);
        m.on_request_shutdown(|_| STATE.with(|s| s.borrow_mut().clear()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_round_trip() {
        with_state(|st| st.last_error = php_json::JsonError::new(php_json::ErrorCode::Syntax));
        assert_eq!(with_state(|st| functions::json_last_error(st)), 4);
        with_state(JsonState::clear);
        assert_eq!(with_state(|st| functions::json_last_error(st)), 0);
    }

    #[test]
    fn constants_complete() {
        let names: Vec<&str> = php_json::flags::CONSTANTS.iter().map(|c| c.0).collect();
        assert!(names.contains(&"JSON_THROW_ON_ERROR"));
        assert!(names.contains(&"JSON_ERROR_NON_BACKED_ENUM"));
    }

    #[test]
    fn leaf_throw_on_error_leaves_last_error_untouched_and_bails_on_error() {
        with_state(|st| st.last_error = php_json::JsonError::new(php_json::ErrorCode::Syntax));
        let val = Value::Str(ZStr::new(b"hello world 0123456789"));
        let flags = Value::Int(THROW_ON_ERROR);
        let out = json_encode_leaf(&[&val, &flags], -1).expect("leaf throw_on_error ok");
        assert!(matches!(out.kind(), Kind::Str(s) if s == "\"hello world 0123456789\""));
        assert!(out.as_str().expect("str").is_valid_utf8());
        assert!(val.as_str().expect("str").is_valid_utf8());
        // `JSON_THROW_ON_ERROR` leaves prior `json_last_error()` untouched.
        assert_eq!(with_state(|st| functions::json_last_error(st)), 4);

        // Encoding without `JSON_THROW_ON_ERROR` clears `json_last_error()`.
        let out2 = json_encode_leaf(&[&val], -1).expect("leaf default ok");
        assert!(matches!(out2.kind(), Kind::Str(s) if s == "\"hello world 0123456789\""));
        assert_eq!(with_state(|st| functions::json_last_error(st)), 0);

        // Invalid UTF-8 under `JSON_THROW_ON_ERROR` bails to framed handler.
        let bad = Value::Str(ZStr::new(b"bad \xff bytes"));
        assert!(json_encode_leaf(&[&bad, &flags], -1).is_none());
        assert!(!bad.as_str().expect("str").is_valid_utf8());
    }

    #[test]
    fn leaf_handles_large_payloads_and_active_guards_bailout() {
        let big = Value::Str(ZStr::from("x".repeat(32 * 1024)));
        let out = json_encode_leaf(&[&big], -1).expect("leaf >16KiB");
        let s = out.as_str().expect("str");
        assert_eq!(s.len(), 32 * 1024 + 2);
        assert!(s.is_valid_utf8());

        // Active outer guard forces bailout so framed encoder sees outer guards.
        let k = php_json::GuardKey::Object(0xDEAD_BEEF);
        assert!(php_json::host::default_protect(k));
        assert!(json_encode_leaf(&[&Value::Int(1)], -1).is_none());
        php_json::host::default_unprotect(k);
        assert!(json_encode_leaf(&[&Value::Int(1)], -1).is_some());
    }
}
