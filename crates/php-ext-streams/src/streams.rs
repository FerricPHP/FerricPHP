// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ext/standard/streamsfuncs.c`: stream meta functions, contexts and
//! `stream_select()`.

use php_runtime::{KeyRef, Kind, Owned};
use std::rc::Rc;

use php_runtime::{ArrayKey, Resource, Value, ZArray, ZStr};
use php_streams::context::{ContextRef, Notification, Notifier, StreamContext};
use php_streams::file as lib;
use php_streams::stream::CastAs;
use php_streams::{paths, state, transports, wrapper};
use php_vm::ext::{Args, ModuleBuilder, VmResult};
use php_vm::vm::PendingCall;
use php_vm::Vm;

use crate::bridge::{self, bytes};
use crate::files::arg_error;
use crate::res::{self, path_arg, str_arg, stream_arg, with_stream, with_stream_arg};

fn opt_int(a: &Args, n: usize) -> Option<i64> {
    a.opt(n).map(|_| a.int(n))
}

fn stream_get_contents(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let cell = stream_arg(vm, a, 0)?;
    let maxlen = opt_int(a, 1);
    let offset = a.int(2);
    let mut buf = crate::files::StrBuf::default();
    match with_stream(vm, &cell, |s| {
        lib::stream_get_contents_into(s, maxlen, offset, &mut buf)
    })? {
        Some(Ok(true)) => Ok(Value::Str(buf.0.finish_trimmed())),
        Some(Err(e)) => Err(arg_error(vm, a, &e)),
        _ => Ok(Value::Bool(false)),
    }
}

fn stream_get_line(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let len = a.int(1);
    let ending = a.zstr(2);
    let mut buf = crate::files::StrBuf::default();
    match with_stream_arg(vm, a, 0, |s| {
        lib::stream_get_line_into(s, len, ending.as_bytes(), &mut buf)
    })? {
        Some(Ok(true)) => Ok(Value::Str(buf.0.finish_trimmed())),
        Some(Err(e)) => Err(arg_error(vm, a, &e)),
        _ => Ok(Value::Bool(false)),
    }
}

fn stream_copy_to_stream(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let src = stream_arg(vm, a, 0)?;
    let dest = stream_arg(vm, a, 1)?;
    let maxlen = opt_int(a, 2);
    let pos = a.int(3);
    let _ = res::context_arg(vm, a, 4, false)?;
    crate::files::sync_stdio(vm, &dest);
    let r = bridge::run(vm, || {
        if Rc::ptr_eq(&src, &dest) {
            return None;
        }
        let mut s = src.get()?;
        let mut d = dest.get()?;
        lib::stream_copy_to_stream(&mut s, &mut d, maxlen, pos)
    })?;
    Ok(r.map_or(Value::Bool(false), Value::Int))
}

fn stream_get_meta_data(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let cell = stream_arg(vm, a, 0)?;
    let meta = with_stream(vm, &cell, |s| s.meta_data())?.unwrap_or_default();
    let crypto = crate::xport::crypto_hooks()
        .meta
        .and_then(|f| cell.get().and_then(|s| f(&s)));
    let mut arr = ZArray::new();
    let wrapper_data = cell.get().and_then(|s| s.wrapper_object.clone());
    let is_dir = cell
        .get()
        .is_some_and(|s| s.has_flag(php_streams::stream::flags::IS_DIR));
    for (k, v) in meta {
        if is_dir && k == "uri" {
            continue;
        }
        if k == "wrapper_type" {
            if let Some(w) = &wrapper_data {
                arr.make_mut().insert("wrapper_data", w.clone());
            }
        }
        arr.make_mut()
            .insert(ArrayKey::Str(ZStr::from(k.as_str())), bridge::from_lib(&v));
    }
    if let Some(c) = crypto {
        // "crypto" comes first (php_openssl_sockop_set_option adds it
        // before the generic keys).
        let mut first = ZArray::new();
        first.make_mut().insert("crypto", c);
        for (k, v) in &arr {
            first.make_mut().insert(k.clone(), v.clone());
        }
        arr = first;
    }
    Ok(Value::Array(arr))
}

fn stream_set_blocking(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let cell = stream_arg(vm, a, 0)?;
    let enable = a.bool(1);
    let r = with_stream(vm, &cell, |s| lib::stream_set_blocking(s, enable))?;
    Ok(Value::Bool(r.unwrap_or(false)))
}

fn stream_set_timeout(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let cell = stream_arg(vm, a, 0)?;
    let sec = a.int(1);
    let usec = a.int(2);
    let r = with_stream(vm, &cell, |s| lib::stream_set_timeout(s, sec, usec))?;
    Ok(Value::Bool(r.unwrap_or(false)))
}

fn set_buffer(vm: &mut Vm, a: &Args, read: bool) -> VmResult<Value> {
    let cell = stream_arg(vm, a, 0)?;
    let size = a.int(1);
    let r = with_stream(vm, &cell, |s| lib::stream_set_buffer(s, read, size))?;
    Ok(Value::Int(r.unwrap_or(-1)))
}

fn stream_set_write_buffer(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    set_buffer(vm, a, false)
}

fn stream_set_read_buffer(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    set_buffer(vm, a, true)
}

fn stream_set_chunk_size(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let cell = stream_arg(vm, a, 0)?;
    let size = a.int(1);
    match with_stream(vm, &cell, |s| lib::stream_set_chunk_size(s, size))? {
        Some(Ok(n)) => Ok(Value::Int(n)),
        Some(Err(e)) => Err(arg_error(vm, a, &e)),
        None => Ok(Value::Int(-1)),
    }
}

fn stream_is_local(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    match a.at(0).into_owned() {
        Owned::Resource(r) => {
            let cell = res::stream_of_resource(vm, a, &r)?;
            let local = cell.get().is_some_and(|s| lib::stream_is_local(&s));
            Ok(Value::Bool(local))
        }
        v => {
            let s = vm.value_to_string(&Value::from(v))?;
            let _ = res::context_arg(vm, a, 1, false)?;
            let r = bridge::run(vm, || lib::url_is_local(s.as_bytes()))?;
            Ok(Value::Bool(r))
        }
    }
}

fn stream_isatty(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let cell = stream_arg(vm, a, 0)?;
    let r = with_stream(vm, &cell, |s| s.isatty())?;
    Ok(Value::Bool(r.unwrap_or(false)))
}

fn stream_supports_lock(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let cell = stream_arg(vm, a, 0)?;
    let r = with_stream(vm, &cell, |s| s.supports_lock())?;
    Ok(Value::Bool(r.unwrap_or(false)))
}

fn stream_resolve_include_path(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let p = path_arg(vm, a, 0)?;
    let r = bridge::run(vm, || {
        let inc = state::with_settings(|s| s.include_path.clone());
        paths::resolve_path(&p, &inc)
    })?;
    Ok(r.map_or(Value::Bool(false), bytes))
}

fn stream_get_wrappers(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let mut arr = ZArray::new();
    for p in wrapper::protocols() {
        let _ = arr.make_mut().push(bytes(p));
    }
    Ok(Value::Array(arr))
}

fn stream_get_transports(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let mut arr = ZArray::new();
    let mut seen: Vec<String> = Vec::new();
    for p in transports::transports()
        .into_iter()
        .map(str::to_string)
        .chain(crate::xport::schemes())
    {
        if !seen.contains(&p) {
            let _ = arr.make_mut().push(bytes(p.as_bytes()));
            seen.push(p);
        }
    }
    Ok(Value::Array(arr))
}

// ---------------------------------------------------------------------------
// stream_select
// ---------------------------------------------------------------------------

/// The streams of a select array with their keys.
fn select_entries(arr: &ZArray) -> Vec<(ArrayKey, Value, Rc<res::StreamCell>)> {
    let mut out = Vec::new();
    for (k, v) in arr {
        if let Owned::Resource(r) = v.deref().into_owned() {
            if let Some(c) = res::cell_of(&r) {
                if !r.is_closed() && !c.is_closed() {
                    out.push((k.clone(), v.clone(), c));
                }
            }
        }
    }
    out
}

fn select_fd(cell: &res::StreamCell) -> Option<i32> {
    let mut s = cell.get()?;
    s.cast(CastAs::FdForSelect, true).filter(|&fd| fd >= 0)
}

#[allow(clippy::too_many_lines)]
/// `stream_select()`'s timeout as `select()` gets it: `tv_sec = sec + usec /
/// 1000000`, `tv_usec = usec % 1000000` (ext/standard/streamsfuncs.c),
/// for `ppoll()`. Both arguments are non-negative.
fn select_timespec(sec: i64, usec: i64) -> libc::timespec {
    let secs = sec.saturating_add(usec / 1_000_000);
    // `time_t` and `c_long` are `i64` on the 64-bit Linux targets, as C's
    // `(long)` casts assume; the nanoseconds are below 1e9 either way.
    libc::timespec {
        tv_sec: secs as libc::time_t,
        tv_nsec: ((usec % 1_000_000) * 1000) as libc::c_long,
    }
}

/// Whether `poll()`'s `revents` puts a descriptor in `select()`'s read (0),
/// write (1) or except (2) set, as Linux's `select()` maps them
/// (`POLLIN_SET`, `POLLOUT_SET`, `POLLEX_SET` in fs/select.c): a hang-up
/// is readable but not writable.
fn select_hit(set: usize, revents: i16) -> bool {
    let mask = match set {
        0 => libc::POLLIN | libc::POLLHUP | libc::POLLERR,
        1 => libc::POLLOUT | libc::POLLERR,
        _ => libc::POLLPRI,
    };
    revents & mask != 0
}

/// The `pollfd`s of the three sets' descriptors, and for each one its set,
/// its entry in that set and its index in the `pollfd`s.
fn select_pollfds(fds: &[Vec<Option<i32>>]) -> (Vec<libc::pollfd>, Vec<(usize, usize, usize)>) {
    let mut pfds: Vec<libc::pollfd> = Vec::new();
    let events = [libc::POLLIN, libc::POLLOUT, libc::POLLPRI];
    let mut index: Vec<(usize, usize, usize)> = Vec::new();
    for (set, f) in fds.iter().enumerate() {
        for (i, fd) in f.iter().enumerate() {
            if let Some(fd) = fd {
                index.push((set, i, pfds.len()));
                pfds.push(libc::pollfd {
                    fd: *fd,
                    events: events[set],
                    revents: 0,
                });
            }
        }
    }
    (pfds, index)
}

/// Waits for `pfds` (forever when `timeout` is `None`); `ppoll()`'s result.
#[cfg(not(target_os = "emscripten"))]
fn select_poll(pfds: &mut [libc::pollfd], timeout: Option<&libc::timespec>) -> libc::c_int {
    let nfds = libc::nfds_t::try_from(pfds.len()).unwrap_or(0);
    let ts_ptr = timeout.map_or(std::ptr::null(), std::ptr::from_ref::<libc::timespec>);
    // SAFETY: `pfds` is a valid, initialised array of `nfds` pollfd
    // structures that outlives the call; `ts_ptr` is null or points to
    // `timeout`, which outlives it too; a null signal mask keeps the
    // thread's mask, as poll() does.
    unsafe { libc::ppoll(pfds.as_mut_ptr(), nfds, ts_ptr, std::ptr::null()) }
}

/// Waits for `pfds` (forever when `timeout` is `None`); `poll()`'s result.
#[cfg(target_os = "emscripten")]
fn select_poll(pfds: &mut [libc::pollfd], timeout: Option<&libc::timespec>) -> libc::c_int {
    let nfds = libc::nfds_t::try_from(pfds.len()).unwrap_or(0);
    let timeout_ms: libc::c_int = timeout.map_or(-1, |ts| {
        let ms = i64::from(ts.tv_sec)
            .saturating_mul(1000)
            .saturating_add(i64::from(ts.tv_nsec) / 1_000_000);
        libc::c_int::try_from(ms).unwrap_or(libc::c_int::MAX)
    });
    // SAFETY: `pfds` is a valid, initialised array of `nfds` pollfd
    // structures that outlives the call.
    unsafe { libc::poll(pfds.as_mut_ptr(), nfds, timeout_ms) }
}

fn stream_select(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let arrays: Vec<Option<ZArray>> = (0..3)
        .map(|i| match a.at(i).into_owned() {
            Owned::Array(arr) => Some(arr),
            _ => None,
        })
        .collect();
    let sec = opt_int(a, 3);
    let usec = opt_int(a, 4);
    let _ = res::context_arg(vm, a, 5, false)?;
    let entries: Vec<Vec<(ArrayKey, Value, Rc<res::StreamCell>)>> = arrays
        .iter()
        .map(|o| o.as_ref().map(select_entries).unwrap_or_default())
        .collect();
    let fds: Vec<Vec<Option<i32>>> = bridge::run(vm, || {
        entries
            .iter()
            .map(|e| e.iter().map(|(_, _, c)| select_fd(c)).collect())
            .collect()
    })?;
    let sets = fds.iter().filter(|f| f.iter().any(Option::is_some)).count();
    if sets == 0 {
        return Err(vm.throw("ValueError", "No stream arrays were passed"));
    }
    if sec.is_none() && usec.is_some_and(|u| u != 0) {
        return Err(a.value_error(vm, 5, "must be null when argument #4 ($seconds) is null"));
    }
    // C builds a `struct timeval` (`tv_sec = sec + usec / 1000000`,
    // `tv_usec = usec % 1000000`) for select(); ppoll() takes the same
    // microseconds, where poll()'s milliseconds would turn a wait under
    // 1ms into none (an event loop's timer then spins until it is due).
    let timeout: Option<libc::timespec> = match sec {
        None => None,
        Some(s) if s < 0 => {
            return Err(a.value_error(vm, 4, "must be greater than or equal to 0"));
        }
        Some(s) => {
            let u = usec.unwrap_or(0);
            if u < 0 {
                return Err(a.value_error(vm, 5, "must be greater than or equal to 0"));
            }
            Some(select_timespec(s, u))
        }
    };
    // Buffered data counts as readable.
    if arrays[0].is_some() {
        let mut ready = ZArray::new();
        let mut n = 0;
        for (k, v, c) in &entries[0] {
            if c.get().is_some_and(|s| s.unread_bytes() > 0) {
                ready.make_mut().insert(k.clone(), v.clone());
                n += 1;
            }
        }
        if n > 0 {
            a.set_ref(0, Value::Array(ready));
            for (i, arr) in arrays.iter().enumerate().skip(1) {
                if arr.is_some() {
                    a.set_ref(i, Value::Array(ZArray::new()));
                }
            }
            return Ok(Value::Int(n));
        }
    }
    let (mut pfds, index) = select_pollfds(&fds);
    let rc = select_poll(&mut pfds, timeout.as_ref());
    if rc < 0 {
        let e = std::io::Error::last_os_error();
        let errno = e.raw_os_error().unwrap_or(0);
        let max_fd = pfds.iter().map(|p| p.fd).max().unwrap_or(0);
        vm.php_warning(&format!(
            "Unable to select [{errno}]: {} (max_fd={max_fd})",
            php_streams::sys::strerror(errno)
        ))?;
        return Ok(Value::Bool(false));
    }
    // select() counts each ready descriptor once per set, however many
    // entries of the array share it, and returns every such entry
    // (`stream_array_from_fd_set()`).
    let mut total = 0;
    let mut counted: Vec<i32> = Vec::new();
    for set in 0..3 {
        if arrays[set].is_none() {
            continue;
        }
        counted.clear();
        let mut out = ZArray::new();
        for &(s, i, p) in &index {
            if s != set {
                continue;
            }
            if select_hit(set, pfds[p].revents) {
                let (k, v, _) = &entries[set][i];
                out.make_mut().insert(k.clone(), v.clone());
                if !counted.contains(&pfds[p].fd) {
                    counted.push(pfds[p].fd);
                    total += 1;
                }
            }
        }
        a.set_ref(set, Value::Array(out));
    }
    Ok(Value::Int(total))
}

// ---------------------------------------------------------------------------
// Contexts
// ---------------------------------------------------------------------------

/// `parse_context_options`.
fn parse_options(vm: &mut Vm, ctx: &StreamContext, options: &ZArray) -> VmResult<bool> {
    for (wk, wv) in options {
        let wv = wv.deref();
        match (wk.kind(), &wv.kind()) {
            (KeyRef::Str(w), Kind::Array(opts)) => {
                for (ok, ov) in *opts {
                    if let KeyRef::Str(o) = ok.kind() {
                        set_option(ctx, w.as_bytes(), o.as_bytes(), ov.deref());
                    }
                }
            }
            _ => {
                return Err(vm.throw(
                    "ValueError",
                    "Options should have the form [\"wrappername\"][\"optionname\"] = $value",
                ))
            }
        }
    }
    Ok(true)
}

/// `php_stream_context_set_option`.
pub(crate) fn set_option(ctx: &StreamContext, w: &[u8], o: &[u8], v: Value) {
    ctx.set_value(w, o, v);
}

/// `php_stream_context_unset_option`.
pub(crate) fn unset_option(ctx: &StreamContext, w: &[u8], o: &[u8]) {
    let ws = php_runtime::message::text(w).into_owned();
    let os = php_runtime::message::text(o).into_owned();
    ctx.unset(&ws, &os);
}

/// The `notification` callback as `parse_context_params()` keeps it: the
/// call `zend_is_callable()` resolved when it was set (the
/// `zend_fcall_info_cache`), and the callable that call stands for.
struct UserNotifier {
    call: PendingCall,
    callable: Value,
}

impl UserNotifier {
    /// The resolved `notification` callback of `nf`, if it is one.
    fn of(nf: &Notifier) -> Option<Rc<UserNotifier>> {
        let user = nf.func.is_some_and(|f| {
            std::ptr::fn_addr_eq(
                f,
                user_space_stream_notifier as fn(&ContextRef, &Notification),
            )
        });
        if !user {
            return None;
        }
        Rc::clone(nf.ptr.as_ref()?).downcast::<UserNotifier>().ok()
    }
}

/// `zend_get_callable_zval_from_fcc()`: the callable a resolved call
/// stands for (`v`, the value it was resolved from): an object (a closure
/// or one with `__invoke`) itself; a method as `[$object, 'name']`, or
/// `['Class', 'name']` when it is called without an object; a function by
/// its declared name.
fn callable_zval_from_fcc(v: &Value, call: &PendingCall) -> Value {
    if let Kind::Object(_) = v.kind() {
        return v.clone();
    }
    if let Some(o) = call.extra.as_ref().and_then(|e| e.invoked.clone()) {
        return Value::Array(ZArray::from_values([
            Value::Object(o),
            Value::Str(ZStr::from("__invoke")),
        ]));
    }
    // A `__call` trampoline is named as it was called.
    let name = call
        .extra
        .as_ref()
        .and_then(|e| e.magic_name.clone())
        .unwrap_or_else(|| call.func.name().clone());
    let Some(scope) = call.called.as_ref().or(call.scope.as_ref()) else {
        return Value::Str(name);
    };
    let first = match &call.this {
        Some(o) if !call.func.is_static() => Value::Object(o.clone()),
        _ => Value::Str(scope.name.clone()),
    };
    Value::Array(ZArray::from_values([first, Value::Str(name)]))
}

/// `user_space_stream_notifier()`: calls the context's `notification`
/// callback with the notification's six values (`zend_call_known_fcc()`).
fn user_space_stream_notifier(ctx: &ContextRef, n: &Notification) {
    let Some(Some(user)) = ctx.with_notifier(|nf| UserNotifier::of(nf)) else {
        return;
    };
    if bridge::has_pending() {
        return;
    }
    let to_long = |v: u64| i64::from_ne_bytes(v.to_ne_bytes());
    let mut args = [
        Value::Int(n.code),
        Value::Int(n.severity),
        n.message.as_ref().map_or(Value::Null, bytes),
        Value::Int(n.message_code),
        Value::Int(to_long(n.bytes_sofar)),
        Value::Int(to_long(n.bytes_max)),
    ];
    bridge::with_vm(|vm| {
        bridge::flush_diags(vm);
        if let Err(t) = vm.call_prepared(&user.call, &mut args) {
            bridge::set_pending(t);
        }
    });
}

/// `parse_context_params`.
fn parse_params(vm: &mut Vm, a: &Args, ctx: &StreamContext, params: &ZArray) -> VmResult<()> {
    if let Some(n) = params.get_str(b"notification") {
        // The old notifier goes first, whether or not the new one is
        // callable.
        ctx.set_notifier(None);
        let n = n.deref();
        let Ok(call) = vm.resolve_callable(&n)? else {
            let why = callable_error(vm, &n);
            return Err(a.type_error(
                vm,
                1,
                &format!("must be an array with valid callbacks as values, {why}"),
            ));
        };
        let callable = callable_zval_from_fcc(&n, &call);
        let mut nf = Notifier::new();
        nf.func = Some(user_space_stream_notifier);
        nf.ptr = Some(Rc::new(UserNotifier { call, callable }));
        ctx.set_notifier(Some(nf));
    }
    if let Some(o) = params.get_str(b"options") {
        match o.deref().into_owned() {
            Owned::Array(opts) => {
                parse_options(vm, ctx, &opts)?;
            }
            _ => return Err(vm.throw("TypeError", "Invalid stream/context parameter")),
        }
    }
    Ok(())
}

/// The reason `zend_is_callable_ex()` gives for a non-callable value.
fn callable_error(vm: &mut Vm, v: &Value) -> String {
    match v.kind() {
        Kind::Str(s) => {
            let name = s.to_string_lossy();
            if let Some((c, _)) = name.split_once("::") {
                if vm.find_class(c.as_bytes()).is_none() {
                    return format!("class \"{c}\" not found");
                }
                return format!(
                    "class {c} does not have a method \"{}\"",
                    &name[c.len() + 2..]
                );
            }
            format!("function \"{name}\" not found or invalid function name")
        }
        Kind::Array(arr) if arr.len() == 2 => {
            let first = arr.get_int(0).map(Value::deref);
            let second = arr.get_int(1).map(Value::deref);
            match (
                first.as_ref().map(Value::kind),
                second.as_ref().map(Value::kind),
            ) {
                (Some(Kind::Str(c)), Some(Kind::Str(m))) => {
                    let cs = c.to_string_lossy();
                    if vm.find_class(c.as_bytes()).is_none() {
                        format!("class \"{cs}\" not found")
                    } else {
                        format!(
                            "class {cs} does not have a method \"{}\"",
                            m.to_string_lossy()
                        )
                    }
                }
                (Some(Kind::Object(o)), Some(Kind::Str(m))) => format!(
                    "class {} does not have a method \"{}\"",
                    o.class_name().to_string_lossy(),
                    m.to_string_lossy()
                ),
                _ => "first array member is not a valid class name or object".into(),
            }
        }
        Kind::Array(_) => "array must have exactly two members".into(),
        _ => "no array or string given".into(),
    }
}

/// `decode_context_param`: a context, or the context of a stream
/// (created when the stream has none).
fn decode_context(vm: &mut Vm, a: &Args) -> VmResult<ContextRef> {
    let r = res::resource_arg(vm, a, 0)?;
    if let Some(c) = res::ctx_cell_of(&r) {
        return Ok(c);
    }
    if let Some(cell) = res::cell_of(&r).filter(|c| !r.is_closed() && !c.is_closed()) {
        let existing = cell.get().and_then(|s| s.context.clone());
        if let Some(ctx) = existing {
            return Ok(ctx);
        }
        let v = res::new_context(StreamContext::new());
        if let Kind::Resource(cr) = &v.kind() {
            if let Some(c) = res::ctx_cell_of(cr) {
                if let Some(mut s) = cell.get() {
                    s.context = Some(Rc::clone(&c));
                }
                cell.keep_context(v.clone());
                return Ok(c);
            }
        }
    }
    Err(a.type_error(vm, 1, "must be a valid stream/context"))
}

fn ctx_from_value(v: &Value) -> Option<ContextRef> {
    match v.kind() {
        Kind::Resource(r) => res::ctx_cell_of(r),
        _ => None,
    }
}

fn stream_context_create(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let v = res::new_context(StreamContext::new());
    let Some(cell) = ctx_from_value(&v) else {
        return Ok(Value::Bool(false));
    };
    if let Some(Owned::Array(o)) = a.opt(0).map(Value::into_owned) {
        parse_options(vm, &cell, &o)?;
    }
    if let Some(Owned::Array(p)) = a.opt(1).map(Value::into_owned) {
        parse_params(vm, a, &cell, &p)?;
    }
    Ok(v)
}

fn stream_context_get_options(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let c = decode_context(vm, a)?;
    Ok(Value::Array(c.options()))
}

fn stream_context_set_option(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    if !a.has(2) && !a.has(3) {
        vm.raise(
            8192,
            "Calling stream_context_set_option() with 2 arguments is deprecated, use stream_context_set_options() instead",
        )?;
    }
    let c = decode_context(vm, a)?;
    match a.at(1).into_owned() {
        Owned::Array(opts) => {
            if a.opt(2).is_some() {
                return Err(a.value_error(
                    vm,
                    3,
                    "must be null when argument #2 ($wrapper_or_options) is an array",
                ));
            }
            if a.has(3) {
                return Err(a.value_error(
                    vm,
                    4,
                    "cannot be provided when argument #2 ($wrapper_or_options) is an array",
                ));
            }
            parse_options(vm, &c, &opts)?;
        }
        w => {
            let w = vm.value_to_string(&Value::from(w))?;
            let Some(name) = a.opt(2) else {
                return Err(a.value_error(
                    vm,
                    3,
                    "cannot be null when argument #2 ($wrapper_or_options) is a string",
                ));
            };
            if !a.has(3) {
                return Err(a.value_error(
                    vm,
                    4,
                    "must be provided when argument #2 ($wrapper_or_options) is a string",
                ));
            }
            let name = vm.value_to_string(&name)?;
            set_option(&c, w.as_bytes(), name.as_bytes(), a.at(3));
        }
    }
    Ok(Value::Bool(true))
}

fn stream_context_set_options(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let c = decode_context(vm, a)?;
    let opts = a.array(1);
    parse_options(vm, &c, &opts)?;
    Ok(Value::Bool(true))
}

fn stream_context_set_params(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let c = decode_context(vm, a)?;
    let p = a.array(1);
    parse_params(vm, a, &c, &p)?;
    Ok(Value::Bool(true))
}

fn stream_context_get_params(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let c = decode_context(vm, a)?;
    let mut arr = ZArray::init();
    if let Some(Some(user)) = c.with_notifier(|nf| UserNotifier::of(nf)) {
        arr.make_mut().insert("notification", user.callable.clone());
    }
    arr.make_mut().insert("options", Value::Array(c.options()));
    Ok(Value::Array(arr))
}

fn default_cell() -> (Resource, Option<ContextRef>) {
    let r = res::default_context();
    let c = res::ctx_cell_of(&r);
    (r, c)
}

fn stream_context_get_default(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    if let Some(Owned::Array(o)) = a.opt(0).map(Value::into_owned) {
        if crate::errors::has_error_settings(&o) {
            return Err(vm.throw(
                "ValueError",
                "Stream error handling options cannot be set on the default context",
            ));
        }
    }
    let (r, c) = default_cell();
    if let (Some(Kind::Array(o)), Some(c)) = (a.opt(0).as_ref().map(Value::kind), c) {
        parse_options(vm, &c, o)?;
    }
    Ok(Value::Resource(r))
}

fn stream_context_set_default(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let o = a.array(0);
    if crate::errors::has_error_settings(&o) {
        return Err(vm.throw(
            "ValueError",
            "Stream error handling options cannot be set on the default context",
        ));
    }
    let (r, c) = default_cell();
    if let Some(c) = c {
        parse_options(vm, &c, &o)?;
    }
    Ok(Value::Resource(r))
}

/// The library context of a context resource value (for wrappers).
pub fn lib_context(v: &Value) -> Option<ContextRef> {
    ctx_from_value(v)
}

/// `get_resources()` (ref: `Zend/zend_builtin_functions.c`): every entry of
/// the regular list, or those closed (`Unknown`), or those of one
/// registered type.
fn get_resources(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let filter = if a.opt(0).is_some() {
        let s = a.str(0);
        let s = s.as_bytes();
        if s == b"Unknown" {
            Some(s.to_vec())
        } else {
            // `zend_fetch_list_dtor_id()` compares C strings.
            let name = s.split(|&b| b == 0).next().unwrap_or_default();
            if !Resource::type_registered(name) {
                return Err(a.value_error(vm, 1, "must be a valid resource type"));
            }
            Some(name.to_vec())
        }
    } else {
        None
    };
    let mut arr = ZArray::new();
    for (h, ty, v) in res::live_resources() {
        if filter.as_deref().is_none_or(|f| f == ty.as_bytes()) {
            arr.make_mut().insert(h, v);
        }
    }
    Ok(Value::Array(arr))
}

/// Registers the functions of this module.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.function_static("get_resources(?string $type = null): array", get_resources);
    m.function_static(
        "stream_get_contents($stream, ?int $length = null, int $offset = -1): string|false",
        stream_get_contents,
    )
    .function_static(
        "stream_get_line($stream, int $length, string $ending = \"\"): string|false",
        stream_get_line,
    )
    .function_static(
        "stream_copy_to_stream($from, $to, ?int $length = null, int $offset = 0, $context = null): int|false",
        stream_copy_to_stream,
    )
    .function_static("stream_get_meta_data($stream): array", stream_get_meta_data)
    .function_static("socket_get_status($stream): array", stream_get_meta_data)
    .function_static("stream_set_blocking($stream, bool $enable): bool", stream_set_blocking)
    .function_static("socket_set_blocking($stream, bool $enable): bool", stream_set_blocking)
    .function_static(
        "stream_set_timeout($stream, int $seconds, int $microseconds = 0): bool",
        stream_set_timeout,
    )
    .function_static(
        "socket_set_timeout($stream, int $seconds, int $microseconds = 0): bool",
        stream_set_timeout,
    )
    .function_static("stream_set_write_buffer($stream, int $size): int", stream_set_write_buffer)
    .function_static("set_file_buffer($stream, int $size): int", stream_set_write_buffer)
    .function_static("stream_set_read_buffer($stream, int $size): int", stream_set_read_buffer)
    .function_static("stream_set_chunk_size($stream, int $size): int", stream_set_chunk_size)
    .function_static("stream_is_local($stream, $context = null): bool", stream_is_local)
    .function_static("stream_isatty($stream): bool", stream_isatty)
    .function_static("stream_supports_lock($stream): bool", stream_supports_lock)
    .function_static(
        "stream_resolve_include_path(string $filename): string|false",
        stream_resolve_include_path,
    )
    .function_static("stream_get_wrappers(): array", stream_get_wrappers)
    .function_static("stream_get_transports(): array", stream_get_transports)
    .function_static(
        "stream_select(?array &$read, ?array &$write, ?array &$except, ?int $seconds, ?int $microseconds = null, $context = null): int|false",
        stream_select,
    )
    .function_static(
        "stream_context_create(?array $options = null, ?array $params = null)",
        stream_context_create,
    )
    .function_static("stream_context_set_params($context, array $params): true", stream_context_set_params)
    .function_static("stream_context_get_params($context): array", stream_context_get_params)
    .function_static(
        "stream_context_set_option($context, array|string $wrapper_or_options, ?string $option_name = null, mixed $value = UNKNOWN): true",
        stream_context_set_option,
    )
    .function_static("stream_context_set_options($context, array $options): true", stream_context_set_options)
    .function_static("stream_context_get_options($stream_or_context): array", stream_context_get_options)
    .function_static("stream_context_get_default(?array $options = null)", stream_context_get_default)
    .function_static("stream_context_set_default(array $options)", stream_context_set_default);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_timeout_keeps_microseconds() {
        // Revolt's stream_select() loop passes the time to the next timer,
        // often below a millisecond.
        let t = select_timespec(0, 500);
        assert_eq!((t.tv_sec, t.tv_nsec), (0, 500_000));
        // C: tv_sec = sec + usec / 1000000, tv_usec = usec % 1000000.
        let t = select_timespec(1, 2_500_000);
        assert_eq!((t.tv_sec, t.tv_nsec), (3, 500_000_000));
        let t = select_timespec(0, 0);
        assert_eq!((t.tv_sec, t.tv_nsec), (0, 0));
    }

    #[test]
    fn select_sets_follow_linux_select() {
        assert!(select_hit(0, libc::POLLIN));
        assert!(select_hit(0, libc::POLLHUP));
        assert!(select_hit(0, libc::POLLERR));
        assert!(!select_hit(0, libc::POLLOUT));
        assert!(select_hit(1, libc::POLLOUT));
        assert!(select_hit(1, libc::POLLERR | libc::POLLHUP));
        assert!(!select_hit(1, libc::POLLHUP));
        assert!(select_hit(2, libc::POLLPRI));
        assert!(!select_hit(2, libc::POLLIN));
    }
}
