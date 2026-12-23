// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The per-request `MBSTRG(...)` state and the glue that turns
//! `php-mbstring` results into VM values, warnings and exceptions.
//!
//! The VM is single-threaded, so the [`MbState`] lives in a thread-local
//! (in `php-mbstring`, so the VM's direct calls can read it).
//! It is only borrowed for the duration of one library call — never across
//! a call back into the VM — so user callbacks and error handlers may
//! re-enter `mb_*` functions freely.

use php_runtime::Owned;

use php_mbstring::{Level, MbError, MbResult, MbState};
use php_runtime::{Value, ZArray, ZStr};
use php_vm::ext::{Args, VmResult};
use php_vm::Vm;

/// Runs `f` with the request's [`MbState`].
pub(crate) fn with<R>(f: impl FnOnce(&mut MbState) -> R) -> R {
    php_mbstring::state::with_request(f)
}

/// Replaces the request state (MINIT/RINIT).
pub(crate) fn replace(st: MbState) {
    php_mbstring::state::replace_request(st);
}

/// Worker mode: `mb_internal_encoding()`, `mb_substitute_character()`,
/// `mb_detect_order()` and the like of one client's request, and the
/// subject of its `mb_ereg_search()`, do not reach the next; what the
/// worker script set before stays. After the INI directives went back, as
/// their handlers set the current encodings too.
pub(crate) fn worker_request(phase: php_vm::ext::WorkerPhase) {
    use php_vm::ext::WorkerPhase;
    thread_local! {
        static BEFORE: std::cell::RefCell<Option<MbState>> =
            const { std::cell::RefCell::new(None) };
    }
    match phase {
        WorkerPhase::Begin => BEFORE.set(Some(with(|s| s.clone()))),
        WorkerPhase::End => crate::regex::forget_search(),
        WorkerPhase::IniRestored => {
            if let Some(st) = BEFORE.take() {
                replace(st);
            }
        }
    }
}

/// The cached `mb_list_encodings()` array.
pub(crate) fn all_encodings() -> ZArray {
    php_vm::mb_all_encodings_cached()
}

/// Whether `arr` is the very array returned by `mb_list_encodings()`.
pub(crate) fn is_all_encodings(arr: &ZArray) -> bool {
    php_vm::mb_is_all_encodings_cached(arr)
}

/// Raises the diagnostics queued by the library, prefixed with the running
/// function's name.
pub(crate) fn flush_diagnostics(vm: &mut Vm) -> VmResult<()> {
    let diags = with(MbState::take_diagnostics);
    for d in diags {
        match d.level {
            Level::Warning => vm.php_warning(&d.message)?,
            Level::Notice => vm.php_notice(&d.message)?,
            Level::Deprecated => vm.php_deprecated(&d.message)?,
        }
    }
    Ok(())
}

/// The name of the running native function (for exception messages).
pub(crate) fn func_name(a: &Args) -> String {
    a.func
        .as_ref()
        .map_or_else(String::new, |f| f.name.to_string_lossy())
}

/// Converts a library error into a thrown exception.
pub(crate) fn throw(vm: &mut Vm, a: &Args, e: &MbError) -> php_vm::Throw {
    let msg = e.message_for(&func_name(a));
    vm.throw(e.class(), &msg)
}

/// Raises pending diagnostics, then maps `r`'s error to an exception.
pub(crate) fn finish<T>(vm: &mut Vm, a: &Args, r: MbResult<T>) -> VmResult<T> {
    flush_diagnostics(vm)?;
    r.map_err(|e| throw(vm, a, &e))
}

/// Runs a library call with the state, then [`finish`]es it.
pub(crate) fn call<T>(
    vm: &mut Vm,
    a: &Args,
    f: impl FnOnce(&mut MbState) -> MbResult<T>,
) -> VmResult<T> {
    let r = with(f);
    finish(vm, a, r)
}

/// A byte string value.
pub(crate) fn bytes(v: impl Into<Vec<u8>>) -> Value {
    let v = v.into();
    // The result's own buffer crossed `memory_limit` already: no copy of it
    // (which could cross the hard ceiling first); the VM raises the
    // pending "Allowed memory size" fatal at its next safe point, as
    // php-src fails the allocation of the result.
    if php_memlimit::is_pending() {
        return Value::Null;
    }
    Value::Str(ZStr::new(v))
}

/// `?string` argument `n` (passed and not null).
pub(crate) fn opt_str(a: &Args, n: usize) -> Option<ZStr> {
    match a.opt(n).map(Value::into_owned) {
        Some(Owned::Str(s)) => Some(s),
        _ => None,
    }
}

/// A list of strings as a PHP array.
pub(crate) fn str_list<S: AsRef<[u8]>>(items: impl IntoIterator<Item = S>) -> Value {
    Value::Array(ZArray::from_values(
        items
            .into_iter()
            .map(|s| Value::Str(ZStr::from(s.as_ref()))),
    ))
}

/// Converts a `php-runtime` error (from `php-stdmisc` helpers) into a VM
/// throw; bailouts parked in [`Vm::pending_throw`] come back out.
pub(crate) fn rt_throw(vm: &mut Vm, e: php_runtime::RuntimeError) -> php_vm::Throw {
    use php_runtime::RuntimeError as E;
    if let Some(t) = vm.pending_throw.take() {
        return t;
    }
    let class = e.builtin_class();
    match e {
        E::Thrown(v) => match v.try_into_obj() {
            Ok(o) => php_vm::Throw::Exception(o),
            Err(_) => php_vm::Throw::Fatal,
        },
        E::Fatal(m) => vm.fatal(&m),
        E::Custom { class, message } => vm.throw(&class.to_string_lossy(), &message),
        E::Error(m)
        | E::TypeError(m)
        | E::ValueError(m)
        | E::ArithmeticError(m)
        | E::DivisionByZeroError(m)
        | E::ArgumentCountError(m) => vm.throw(class, &m),
    }
}
