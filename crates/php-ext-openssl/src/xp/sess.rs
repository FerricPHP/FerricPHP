// Derived from php-src ext/openssl/xp_ssl.c. Similarity metric to original: 6%
//   Copyright © The PHP Group and Contributors.
//   Authors: Wez Furlong <wez@thebrainroom.com>
//            Daniel Lowrey <rdlowrey@php.net>
//            Chris Wright <daverandom@php.net>
//            Jakub Zelenka <bukka@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! TLS session resumption: the `session_data`, `session_new_cb`,
//! `session_get_cb`, `session_remove_cb`, `session_cache*`,
//! `session_timeout` and `session_id_context` options. On rustls only C's
//! checks of the options run (TODO.md row 15); TLS on libssl sets them in
//! [`libssl`].

use php_runtime::Kind;
use std::cell::{Cell, RefCell};

use php_runtime::Value;
use php_streams::diag::StreamErrorCode as Code;
use php_vm::ext::{Throw, VmResult};
use php_vm::Vm;

use super::opts::SslOpts;
use super::sock::warn;

#[cfg(feature = "libssl-tls")]
mod libssl;
#[cfg(feature = "libssl-tls")]
pub(crate) use libssl::{
    apply_client_data, call_guarded, current_stream, setup_client, setup_server,
};

thread_local! {
    /// The id of the stream whose handshake or I/O is running.
    static CURRENT: Cell<u64> = const { Cell::new(0) };
    /// An exception raised while configuring (`zend_type_error` & co.):
    /// thrown once the transport has reported its failure.
    static PENDING: RefCell<Option<Throw>> = const { RefCell::new(None) };
    /// A PHP callback was installed in the context being built.
    static CALLBACKS_SET: Cell<bool> = const { Cell::new(false) };
}

/// Notes that a PHP callback (session, PSK or early data) was installed
/// in the context being built.
pub(crate) fn note_callbacks() {
    CALLBACKS_SET.with(|c| c.set(true));
}

/// Whether a callback was installed since the last call (which resets it).
pub(crate) fn callbacks_set() -> bool {
    CALLBACKS_SET.with(|c| c.replace(false))
}

/// Records the stream id for callbacks fired during I/O on it.
pub(crate) fn set_current(id: u64) {
    CURRENT.with(|c| c.set(id));
}

/// Remembers a configuration exception.
pub(crate) fn set_pending(t: Throw) {
    PENDING.with(|p| {
        let mut p = p.borrow_mut();
        if p.is_none() {
            *p = Some(t);
        }
    });
}

/// Takes the configuration exception, if any.
pub(crate) fn take_pending() -> Option<Throw> {
    PENDING.with(|p| p.borrow_mut().take())
}

/// Forgets this request's callables ([`super::reset_request`]).
pub(super) fn reset_request() {
    #[cfg(feature = "libssl-tls")]
    libssl::reset_request();
    CURRENT.with(|c| c.set(0));
}

/// `php_openssl_validate_and_allocate_session_callback`.
fn validate(vm: &mut Vm, name: &str, cb: &Value, persistent: bool) -> Option<Value> {
    if persistent {
        warn(
            Code::PersistentNotSupported,
            format!("{name} is not supported for persistent streams"),
        );
        return None;
    }
    if !vm.is_callable(cb) {
        let detail = match cb.kind() {
            Kind::Str(s) => format!(
                "function \"{}\" not found or invalid function name",
                s.to_string_lossy()
            ),
            Kind::Array(_) => "array callback must have exactly two members".to_string(),
            _ => "no array or string given".to_string(),
        };
        let t = vm.throw(
            "TypeError",
            &format!("{name} must be a valid callback, {detail}"),
        );
        set_pending(t);
        return None;
    }
    Some(cb.clone())
}

/// The checks of `php_openssl_setup_client_session` for a client on
/// rustls, which takes no session options (TODO.md row 15): C's
/// exceptions for values it refuses; `false` after one.
pub(crate) fn check_client(vm: &mut Vm, opts: &SslOpts, persistent: bool) -> VmResult<bool> {
    if let Some(v) = opts.get("session_data") {
        if crate::session::session_of(&v).is_none() && !v.is_null() {
            set_pending(vm.throw(
                "TypeError",
                "session_data must be an Openssl\\Session instance",
            ));
            return Ok(false);
        }
    }
    if let Some(v) = opts.get("session_new_cb") {
        if validate(vm, "session_new_cb", &v, persistent).is_none() {
            return Ok(false);
        }
        note_callbacks();
    }
    Ok(true)
}

/// The checks of `php_openssl_setup_server_session` for a server on
/// rustls, which takes no session options (TODO.md row 15): C's
/// exceptions for values it refuses; `false` where C fails.
pub(crate) fn check_server(
    vm: &mut Vm,
    opts: &SslOpts,
    persistent: bool,
    verify_peer: bool,
) -> VmResult<bool> {
    let mut has_get = false;
    if let Some(v) = opts.get("session_get_cb") {
        if validate(vm, "session_get_cb", &v, persistent).is_none() {
            return Ok(false);
        }
        has_get = true;
    }
    let mut has_sid_ctx = false;
    if let Some(v) = opts.get("session_id_context") {
        if !matches!(v.kind(), Kind::Str(s) if !s.is_empty()) {
            set_pending(vm.throw("TypeError", "session_id_context must be a non empty string"));
            return Ok(false);
        }
        has_sid_ctx = true;
    }
    let mut has_new = false;
    if let Some(v) = opts.get("session_new_cb") {
        if validate(vm, "session_new_cb", &v, persistent).is_none() {
            return Ok(false);
        }
        has_new = true;
        if !has_sid_ctx && verify_peer {
            set_pending(vm.throw(
                "ValueError",
                "session_id_context must be set if session_new_cb is set",
            ));
            return Ok(false);
        }
    }
    if has_get && !has_new {
        set_pending(vm.throw(
            "ValueError",
            "session_new_cb is required when session_get_cb is provided",
        ));
        return Ok(false);
    }
    let mut has_remove = false;
    if let Some(v) = opts.get("session_remove_cb") {
        if validate(vm, "session_remove_cb", &v, persistent).is_none() {
            return Ok(false);
        }
        has_remove = true;
    }
    if has_get || has_new || has_remove {
        note_callbacks();
    }
    if has_get {
        if opts.bool(vm, "no_ticket")? == Some(false) {
            set_pending(vm.throw(
                "ValueError",
                "Session tickets cannot be enabled when session_get_cb is set",
            ));
        }
    } else if cache_enabled(vm, opts, true)? {
        if !has_sid_ctx && verify_peer {
            set_pending(vm.throw(
                "ValueError",
                "session_id_context must be set for internal session cache",
            ));
        }
        if opts.long(vm, "session_cache_size")?.is_some_and(|n| n <= 0) {
            set_pending(vm.throw("ValueError", "session_cache_size must be positive"));
        }
        if opts.long(vm, "session_timeout")?.is_some_and(|t| t <= 0) {
            set_pending(vm.throw("ValueError", "session_timeout must be positive"));
        }
    }
    Ok(true)
}

/// `php_openssl_is_session_cache_enabled`.
pub(crate) fn cache_enabled(vm: &mut Vm, opts: &SslOpts, internal_only: bool) -> VmResult<bool> {
    if let Some(v) = opts.bool(vm, "session_cache")? {
        return Ok(v);
    }
    Ok(!internal_only && opts.get("session_get_cb").is_some())
}
