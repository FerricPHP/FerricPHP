// Derived from php-src ext/openssl/xp_ssl.c. Similarity metric to original: 0%
//   Copyright © The PHP Group and Contributors.
//   Authors: Wez Furlong <wez@thebrainroom.com>
//            Daniel Lowrey <rdlowrey@php.net>
//            Chris Wright <daverandom@php.net>
//            Jakub Zelenka <bukka@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! TLS 1.3 early data (0-RTT): the client `early_data` payload and the
//! server `max_early_data` / `early_data_cb` options for both rustls and
//! (with the `libssl-tls` feature) [`libssl`].

use std::cell::RefCell;

use php_runtime::{Owned, Value, ZStr};
use php_streams::diag::StreamErrorCode as Code;
use php_vm::ext::VmResult;
use php_vm::Vm;

use super::opts::SslOpts;
use super::sock::warn;

#[cfg(feature = "libssl-tls")]
mod libssl;
#[cfg(feature = "libssl-tls")]
pub(crate) use libssl::{handshake, initial_state, setup_server, status, State};

/// `PHP_OPENSSL_EARLY_DATA_CHUNK` (default `max_early_data` when only `early_data_cb` is set).
const CHUNK: i64 = 16384;

thread_local! {
    /// Server `early_data_cb` callables for rustls contexts (cleared on RSHUTDOWN).
    static RTLS_CBS: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}

/// Forgets this request's callables ([`super::reset_request`]).
pub(super) fn reset_request() {
    #[cfg(feature = "libssl-tls")]
    libssl::reset_request();
    RTLS_CBS.with(|c| c.borrow_mut().clear());
}

/// Whether the server context enables early data.
pub(crate) fn server_enabled(vm: &mut Vm, opts: &SslOpts) -> VmResult<bool> {
    if opts.get("early_data_cb").is_some() {
        return Ok(true);
    }
    Ok(opts.long(vm, "max_early_data")?.is_some_and(|m| m > 0))
}

/// `php_openssl_setup_client_early_data`: the payload, or `Err(())` after
/// queueing the `TypeError`.
pub(crate) fn client_payload(vm: &mut Vm, opts: &SslOpts) -> Result<Option<Vec<u8>>, ()> {
    match opts.get("early_data").map(Value::into_owned) {
        None => Ok(None),
        Some(Owned::Str(s)) => Ok((!s.is_empty()).then(|| s.as_bytes().to_vec())),
        Some(_) => {
            super::sess::set_pending(vm.throw("TypeError", "early_data must be a string"));
            Err(())
        }
    }
}

/// `php_openssl_setup_server_early_data` for a rustls server: validates
/// `max_early_data` and `early_data_cb`, returning `Some((max_bytes, cb_id))`
/// or `None` after queueing an exception / warning.
pub(crate) fn setup_rtls_server(
    vm: &mut Vm,
    opts: &SslOpts,
    persistent: bool,
) -> VmResult<Option<(u32, Option<usize>)>> {
    let mut max = 0i64;
    if let Some(m) = opts.long(vm, "max_early_data")? {
        if !(0..=i64::from(u32::MAX)).contains(&m) {
            super::sess::set_pending(vm.throw(
                "ValueError",
                &format!("max_early_data must be between 0 and {}", u32::MAX),
            ));
            return Ok(None);
        }
        max = m;
    }
    let mut cb_id = None;
    if let Some(cb) = opts.get("early_data_cb") {
        if persistent {
            warn(
                Code::PersistentNotSupported,
                "early_data_cb is not supported for persistent streams",
            );
            return Ok(None);
        }
        if !vm.is_callable(&cb) {
            let t = vm.throw(
                "TypeError",
                "early_data_cb must be a valid callback, no array or string given",
            );
            super::sess::set_pending(t);
            return Ok(None);
        }
        let id = RTLS_CBS.with(|c| {
            let mut c = c.borrow_mut();
            c.push(cb);
            c.len() - 1
        });
        super::sess::note_callbacks();
        cb_id = Some(id);
        if max == 0 {
            max = CHUNK;
        }
    }
    Ok(Some((u32::try_from(max).unwrap_or(u32::MAX), cb_id)))
}

/// Invokes a registered rustls server `early_data_cb` with a received chunk.
pub(crate) fn invoke_rtls_cb(cb_id: usize, chunk: &[u8]) {
    let cb = RTLS_CBS.with(|c| c.borrow().get(cb_id).cloned());
    let Some(cb) = cb else {
        return;
    };
    let data = Value::Str(ZStr::from(chunk));
    let stream = super::sess::current_stream();
    let _ = super::sess::call_no_fclose(&cb, vec![stream, data]);
}
