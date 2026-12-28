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
//! `session_timeout` and `session_id_context` options for both rustls
//! and (with the `libssl-tls` feature) [`libssl`].

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use php_openssl::rtls::{self, RtlsSession, ServerCacheMode, SessionGetCb, SessionNewCb};
use php_runtime::{Kind, Value, ZStr};
use php_streams::diag::StreamErrorCode as Code;
use php_vm::ext::{Throw, VmResult};
use php_vm::Vm;

use super::opts::SslOpts;
use super::sock::warn;
use crate::session::SessionData;

#[cfg(feature = "libssl-tls")]
mod libssl;
#[cfg(feature = "libssl-tls")]
pub(crate) use libssl::{apply_client_data, setup_client, setup_server};

/// The PHP session callbacks of one rustls TLS context.
#[allow(clippy::struct_field_names)]
#[derive(Debug, Default, Clone)]
struct RtlsCallbacks {
    new_cb: Option<Value>,
    get_cb: Option<Value>,
    remove_cb: Option<Value>,
}

thread_local! {
    /// The id of the stream whose handshake or I/O is running.
    static CURRENT: Cell<u64> = const { Cell::new(0) };
    /// An exception raised while configuring (`zend_type_error` & co.):
    /// thrown once the transport has reported its failure.
    static PENDING: RefCell<Option<Throw>> = const { RefCell::new(None) };
    /// A PHP callback was installed in the context being built.
    static CALLBACKS_SET: Cell<bool> = const { Cell::new(false) };
    /// Per-context PHP session callbacks for rustls contexts (cleared on RSHUTDOWN).
    static RTLS_REGISTRY: RefCell<Vec<RtlsCallbacks>> = const { RefCell::new(Vec::new()) };
}

fn register_rtls(cbs: RtlsCallbacks) -> usize {
    RTLS_REGISTRY.with(|r| {
        let mut r = r.borrow_mut();
        r.push(cbs);
        r.len() - 1
    })
}

fn rtls_cb(id: usize, pick: fn(&RtlsCallbacks) -> Option<Value>) -> Option<Value> {
    RTLS_REGISTRY.with(|r| r.borrow().get(id).and_then(pick))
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

/// The current stream id (0 when none).
pub(crate) fn current_stream_id() -> u64 {
    CURRENT.with(Cell::get)
}

/// The stream resource of the running operation (`stream->res`).
pub(crate) fn current_stream() -> Value {
    let id = CURRENT.with(Cell::get);
    php_ext_streams::res::stream_value_by_id(id).unwrap_or(Value::Null)
}

/// Calls a PHP callback of the running operation with
/// `PHP_STREAM_FLAG_NO_FCLOSE` set on its stream: `fclose()` refuses the
/// stream the callback gets (it is in use).
pub(crate) fn call_guarded(vm: &mut Vm, cb: &Value, args: Vec<Value>) -> VmResult<Value> {
    let id = CURRENT.with(Cell::get);
    php_streams::user::without_fclose(id, || vm.call_value(cb, args))
}

/// Calls a PHP callback with the lent VM and `PHP_STREAM_FLAG_NO_FCLOSE`;
/// exceptions become pending in the bridge.
pub(crate) fn call_no_fclose(cb: &Value, args: Vec<Value>) -> Option<Value> {
    php_ext_streams::bridge::with_vm(|vm| match call_guarded(vm, cb, args) {
        Ok(v) => Some(v),
        Err(t) => {
            php_ext_streams::bridge::set_pending(t);
            None
        }
    })
    .flatten()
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
    RTLS_REGISTRY.with(|r| r.borrow_mut().clear());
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

fn make_new_cb(id: usize) -> SessionNewCb {
    Arc::new(move |session: Arc<RtlsSession>| {
        let Some(cb) = rtls_cb(id, |c| c.new_cb.clone()) else {
            return;
        };
        let stream = current_stream();
        let obj = php_ext_streams::bridge::with_vm(|vm| {
            crate::session::rtls_session_value(vm, session).ok()
        })
        .flatten();
        if let Some(obj) = obj {
            let _ = call_no_fclose(&cb, vec![stream, obj]);
        }
    })
}

fn make_get_cb(id: usize) -> SessionGetCb {
    Arc::new(move |sid: &[u8]| {
        let cb = rtls_cb(id, |c| c.get_cb.clone())?;
        let stream = current_stream();
        let sid_val = Value::Str(ZStr::from(sid));
        let ret = call_no_fclose(&cb, vec![stream, sid_val])?;
        if let Some(s) = crate::session::session_of(&ret) {
            match s {
                Some(SessionData::Rtls(rs)) => Some(rs),
                _ => None,
            }
        } else {
            if !ret.is_null() {
                php_ext_streams::bridge::with_vm(|vm| {
                    let t = vm.throw(
                        "TypeError",
                        "session_get_cb return type must be null or Openssl\\Session",
                    );
                    php_ext_streams::bridge::set_pending(t);
                });
            }
            None
        }
    })
}

/// Client session setup for rustls (`session_data`, `session_new_cb`).
pub(crate) struct RtlsClientSetup {
    pub(crate) session_data: Option<Arc<RtlsSession>>,
    pub(crate) on_new_session: Option<SessionNewCb>,
}

/// `php_openssl_setup_client_session` for a rustls client; `Ok(None)` on error.
pub(crate) fn setup_rtls_client(
    vm: &mut Vm,
    opts: &SslOpts,
    persistent: bool,
) -> VmResult<Option<RtlsClientSetup>> {
    let mut session_data = None;
    if let Some(v) = opts.get("session_data") {
        match crate::session::session_of(&v) {
            Some(Some(SessionData::Rtls(s))) => session_data = Some(s),
            #[cfg(feature = "libssl-tls")]
            Some(Some(SessionData::Libssl(_))) => {
                warn(
                    Code::ResumptionFailed,
                    "Failed to set session for resumption, falling back to full handshake",
                );
            }
            Some(None) => {
                warn(
                    Code::Generic,
                    "Invalid Openssl\\Session object, falling back to full handshake",
                );
            }
            None if v.is_null() => {}
            None => {
                set_pending(vm.throw(
                    "TypeError",
                    "session_data must be an Openssl\\Session instance",
                ));
                return Ok(None);
            }
        }
    }
    let mut on_new_session = None;
    if let Some(v) = opts.get("session_new_cb") {
        let Some(cb) = validate(vm, "session_new_cb", &v, persistent) else {
            return Ok(None);
        };
        let id = register_rtls(RtlsCallbacks {
            new_cb: Some(cb),
            ..RtlsCallbacks::default()
        });
        note_callbacks();
        on_new_session = Some(make_new_cb(id));
    }
    Ok(Some(RtlsClientSetup {
        session_data,
        on_new_session,
    }))
}

/// `php_openssl_setup_server_session` for a rustls server; `Ok(None)` on error.
#[allow(clippy::too_many_lines)]
pub(crate) fn setup_rtls_server(
    vm: &mut Vm,
    opts: &SslOpts,
    persistent: bool,
    verify_peer: bool,
    early_enabled: bool,
    explicit_num_tickets: bool,
) -> VmResult<Option<ServerCacheMode>> {
    let mut cbs = RtlsCallbacks::default();
    if let Some(v) = opts.get("session_get_cb") {
        let Some(cb) = validate(vm, "session_get_cb", &v, persistent) else {
            return Ok(None);
        };
        cbs.get_cb = Some(cb);
    }
    let mut sid_ctx = Vec::new();
    let mut has_sid_ctx = false;
    if let Some(v) = opts.get("session_id_context") {
        let Kind::Str(s) = v.kind() else {
            set_pending(vm.throw("TypeError", "session_id_context must be a non empty string"));
            return Ok(None);
        };
        if s.is_empty() {
            set_pending(vm.throw("TypeError", "session_id_context must be a non empty string"));
            return Ok(None);
        }
        sid_ctx = s.as_bytes().to_vec();
        has_sid_ctx = true;
    }
    if let Some(v) = opts.get("session_new_cb") {
        let Some(cb) = validate(vm, "session_new_cb", &v, persistent) else {
            return Ok(None);
        };
        cbs.new_cb = Some(cb);
        if !has_sid_ctx && verify_peer {
            set_pending(vm.throw(
                "ValueError",
                "session_id_context must be set if session_new_cb is set",
            ));
            return Ok(None);
        }
    }
    if cbs.get_cb.is_some() && cbs.new_cb.is_none() {
        set_pending(vm.throw(
            "ValueError",
            "session_new_cb is required when session_get_cb is provided",
        ));
        return Ok(None);
    }
    if let Some(v) = opts.get("session_remove_cb") {
        let Some(cb) = validate(vm, "session_remove_cb", &v, persistent) else {
            return Ok(None);
        };
        cbs.remove_cb = Some(cb);
    }
    let has_get = cbs.get_cb.is_some();
    let has_new = cbs.new_cb.is_some();
    let has_remove = cbs.remove_cb.is_some();
    let id = register_rtls(cbs);
    if has_get || has_new || has_remove {
        note_callbacks();
    }
    let stream_id: rtls::StreamIdFn = Arc::new(current_stream_id);
    if has_get {
        if opts.bool(vm, "no_ticket")? == Some(false) {
            set_pending(vm.throw(
                "ValueError",
                "Session tickets cannot be enabled when session_get_cb is set",
            ));
        }
        let timeout_secs = match opts.long(vm, "session_timeout")? {
            Some(t) if t > 0 => t,
            _ => 300,
        };
        return Ok(Some(ServerCacheMode::External {
            timeout_secs,
            sid_ctx,
            on_new: make_new_cb(id),
            on_get: make_get_cb(id),
            explicit_num_tickets,
            stream_id,
        }));
    }
    if cache_enabled(vm, opts, true)? {
        if !has_sid_ctx && verify_peer {
            set_pending(vm.throw(
                "ValueError",
                "session_id_context must be set for internal session cache",
            ));
        }
        let cache_size = match opts.long(vm, "session_cache_size")? {
            Some(n) if n > 0 => usize::try_from(n).unwrap_or(20480),
            Some(_) => {
                set_pending(vm.throw("ValueError", "session_cache_size must be positive"));
                20480
            }
            None => 20480,
        };
        let timeout_secs = match opts.long(vm, "session_timeout")? {
            Some(t) if t > 0 => t,
            Some(_) => {
                set_pending(vm.throw("ValueError", "session_timeout must be positive"));
                300
            }
            None => 300,
        };
        return Ok(Some(ServerCacheMode::Internal {
            cache_size,
            timeout_secs,
            sid_ctx,
            on_new: has_new.then(|| make_new_cb(id)),
            explicit_num_tickets,
            stream_id,
        }));
    }
    if early_enabled {
        return Ok(Some(ServerCacheMode::Internal {
            cache_size: 20480,
            timeout_secs: 300,
            sid_ctx,
            on_new: has_new.then(|| make_new_cb(id)),
            explicit_num_tickets,
            stream_id,
        }));
    }
    if opts.bool(vm, "session_cache")? == Some(false) {
        return Ok(Some(ServerCacheMode::Disabled));
    }
    if has_new {
        return Ok(Some(ServerCacheMode::Internal {
            cache_size: 256,
            timeout_secs: 300,
            sid_ctx,
            on_new: Some(make_new_cb(id)),
            explicit_num_tickets,
            stream_id,
        }));
    }
    Ok(Some(ServerCacheMode::Default))
}

/// `php_openssl_is_session_cache_enabled`.
pub(crate) fn cache_enabled(vm: &mut Vm, opts: &SslOpts, internal_only: bool) -> VmResult<bool> {
    if let Some(v) = opts.bool(vm, "session_cache")? {
        return Ok(v);
    }
    Ok(!internal_only && opts.get("session_get_cb").is_some())
}
