// Derived from php-src ext/openssl/xp_ssl.c. Similarity metric to original: 0%
//   Copyright © The PHP Group and Contributors.
//   Authors: Wez Furlong <wez@thebrainroom.com>
//            Daniel Lowrey <rdlowrey@php.net>
//            Chris Wright <daverandom@php.net>
//            Jakub Zelenka <bukka@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Pre-shared keys: the `psk_client_cb` / `psk_server_cb` options for both
//! pure-Rust TLS (`php_openssl::rtls::psk`) and (with the `libssl-tls`
//! feature) [`libssl`].

use std::cell::RefCell;
use std::sync::Arc;

use php_openssl::rtls::{self, PskClientCb, PskSecret, PskServerCb};
use php_runtime::{Kind, Value, ZStr};
use php_streams::diag::StreamErrorCode as Code;
use php_vm::Vm;

use super::opts::SslOpts;
use super::sock::warn;

#[cfg(feature = "libssl-tls")]
mod libssl;
#[cfg(feature = "libssl-tls")]
pub(crate) use libssl::{setup_client, setup_server};

/// `PHP_OPENSSL_PSK_MAX_IDENTITY_LEN` / OpenSSL `PSK_MAX_IDENTITY_LEN`.
const MAX_IDENTITY_LEN: usize = 128;
/// OpenSSL `PSK_MAX_PSK_LEN`.
const MAX_PSK_LEN: usize = 256;

thread_local! {
    /// Per-context PHP PSK callables for pure-Rust TLS (cleared on RSHUTDOWN).
    static RTLS_REGISTRY: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}

fn register_rtls(cb: Value) -> usize {
    RTLS_REGISTRY.with(|r| {
        let mut r = r.borrow_mut();
        r.push(cb);
        r.len() - 1
    })
}

fn rtls_cb(id: usize) -> Option<Value> {
    RTLS_REGISTRY.with(|r| r.borrow().get(id).cloned())
}

/// Forgets this request's callables and identities ([`super::reset_request`]).
pub(super) fn reset_request() {
    #[cfg(feature = "libssl-tls")]
    libssl::reset_request();
    RTLS_REGISTRY.with(|r| r.borrow_mut().clear());
}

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
        super::sess::set_pending(t);
        return None;
    }
    Some(cb.clone())
}

struct PskValue {
    psk: Option<Vec<u8>>,
    identity: Option<Vec<u8>>,
}

fn pending_err(class: &str, msg: &str) {
    php_ext_streams::bridge::with_vm(|vm| {
        let t = vm.throw(class, msg);
        php_ext_streams::bridge::set_pending(t);
    });
}

fn call_rtls_psk_cb(id: usize, identity: Option<&[u8]>) -> Result<Option<PskValue>, ()> {
    let Some(cb) = rtls_cb(id) else {
        return Ok(None);
    };
    php_ext_streams::bridge::with_vm(|vm| {
        let stream = super::sess::current_stream();
        let mut args = vec![stream];
        if let Some(id_bytes) = identity {
            args.push(Value::Str(ZStr::from(id_bytes)));
        }
        let ret = match super::sess::call_guarded(vm, &cb, args) {
            Ok(v) => v,
            Err(t) => {
                php_ext_streams::bridge::set_pending(t);
                return Err(());
            }
        };
        match ret.kind() {
            Kind::Undef | Kind::Null => Ok(None),
            Kind::Object(o) if php_vm::object::class_of(o).name.as_bytes() == b"Openssl\\Psk" => {
                let get = |vm: &mut Vm, name: &str| match vm
                    .get_property(o, name)
                    .map(Value::try_into_str)
                {
                    Ok(Ok(s)) => Some(s.as_bytes().to_vec()),
                    _ => None,
                };
                let psk = get(vm, "psk");
                let identity = get(vm, "identity");
                Ok(Some(PskValue { psk, identity }))
            }
            _ => {
                let t = vm.throw("TypeError", "PSK callback must return Openssl\\Psk or null");
                php_ext_streams::bridge::set_pending(t);
                Err(())
            }
        }
    })
    .unwrap_or(Err(()))
}

/// Validates and registers `psk_client_cb` for a pure-Rust TLS client context.
pub(crate) fn setup_rtls_client(
    vm: &mut Vm,
    opts: &SslOpts,
    persistent: bool,
) -> Result<Option<PskClientCb>, ()> {
    let Some(v) = opts.get("psk_client_cb") else {
        return Ok(None);
    };
    let Some(cb) = validate(vm, "psk_client_cb", &v, persistent) else {
        return Err(());
    };
    super::sess::note_callbacks();
    let id = register_rtls(cb);
    let cb: PskClientCb = Arc::new(move |is_tls13: bool| -> Result<Option<PskSecret>, ()> {
        let Some(v) = call_rtls_psk_cb(id, None)? else {
            return Ok(None);
        };
        let Some(psk) = v.psk else {
            return Err(());
        };
        let Some(identity) = v.identity else {
            pending_err(
                "ValueError",
                "Client PSK callback must return Openssl\\Psk with a non-null identity",
            );
            return Err(());
        };
        if is_tls13 {
            if identity.len() > MAX_IDENTITY_LEN {
                pending_err(
                    "ValueError",
                    &format!("PSK identity must not exceed {MAX_IDENTITY_LEN} bytes"),
                );
                return Err(());
            }
        } else {
            if identity.len() >= MAX_IDENTITY_LEN {
                pending_err(
                    "ValueError",
                    &format!("PSK identity must be shorter than {MAX_IDENTITY_LEN} bytes"),
                );
                return Err(());
            }
            if psk.len() > MAX_PSK_LEN {
                pending_err(
                    "ValueError",
                    &format!("PSK key must not exceed {MAX_PSK_LEN} bytes"),
                );
                return Err(());
            }
        }
        Ok(Some(rtls::PskSecret { psk, identity }))
    });
    Ok(Some(cb))
}

/// Validates and registers `psk_server_cb` for a pure-Rust TLS server context.
pub(crate) fn setup_rtls_server(
    vm: &mut Vm,
    opts: &SslOpts,
    persistent: bool,
) -> Result<Option<PskServerCb>, ()> {
    let Some(v) = opts.get("psk_server_cb") else {
        return Ok(None);
    };
    let Some(cb) = validate(vm, "psk_server_cb", &v, persistent) else {
        return Err(());
    };
    super::sess::note_callbacks();
    let id = register_rtls(cb);
    let cb: PskServerCb = Arc::new(move |identity: &[u8]| -> Result<Option<Vec<u8>>, ()> {
        let Some(v) = call_rtls_psk_cb(id, Some(identity))? else {
            return Ok(None);
        };
        let Some(psk) = v.psk else {
            return Err(());
        };
        if psk.len() > MAX_PSK_LEN {
            pending_err(
                "ValueError",
                &format!("PSK key must not exceed {MAX_PSK_LEN} bytes"),
            );
            return Err(());
        }
        Ok(Some(psk))
    });
    Ok(Some(cb))
}
