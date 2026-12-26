// Derived from php-src ext/openssl/xp_ssl.c. Similarity metric to original: 0%
//   Copyright © The PHP Group and Contributors.
//   Authors: Wez Furlong <wez@thebrainroom.com>
//            Daniel Lowrey <rdlowrey@php.net>
//            Chris Wright <daverandom@php.net>
//            Jakub Zelenka <bukka@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! TLS 1.3 early data (0-RTT): the client `early_data` payload and the
//! server `max_early_data` / `early_data_cb` options. On rustls only C's
//! checks of the options run (TODO.md row 15); TLS on libssl uses them in
//! [`libssl`].

use php_runtime::{Owned, Value};
use php_streams::diag::StreamErrorCode as Code;
use php_vm::ext::VmResult;
use php_vm::Vm;

use super::opts::SslOpts;
use super::sock::warn;

#[cfg(feature = "libssl-tls")]
mod libssl;
#[cfg(feature = "libssl-tls")]
pub(crate) use libssl::{handshake, initial_state, server_enabled, setup_server, status, State};

/// Forgets this request's callables ([`super::reset_request`]).
pub(super) fn reset_request() {
    #[cfg(feature = "libssl-tls")]
    libssl::reset_request();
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

/// The checks of `php_openssl_setup_server_early_data` for a server on
/// rustls, which takes no early data (TODO.md row 15): C's exceptions and
/// warning for values it refuses; `false` after one.
pub(crate) fn check_server(vm: &mut Vm, opts: &SslOpts, persistent: bool) -> VmResult<bool> {
    if let Some(m) = opts.long(vm, "max_early_data")? {
        if !(0..=i64::from(u32::MAX)).contains(&m) {
            super::sess::set_pending(vm.throw(
                "ValueError",
                &format!("max_early_data must be between 0 and {}", u32::MAX),
            ));
            return Ok(false);
        }
    }
    if let Some(cb) = opts.get("early_data_cb") {
        if persistent {
            warn(
                Code::PersistentNotSupported,
                "early_data_cb is not supported for persistent streams",
            );
            return Ok(false);
        }
        if !vm.is_callable(&cb) {
            let t = vm.throw(
                "TypeError",
                "early_data_cb must be a valid callback, no array or string given",
            );
            super::sess::set_pending(t);
            return Ok(false);
        }
        super::sess::note_callbacks();
    }
    Ok(true)
}
