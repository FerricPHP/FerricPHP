// Derived from php-src ext/openssl/xp_ssl.c. Similarity metric to original: 0%
//   Copyright © The PHP Group and Contributors.
//   Authors: Wez Furlong <wez@thebrainroom.com>
//            Daniel Lowrey <rdlowrey@php.net>
//            Chris Wright <daverandom@php.net>
//            Jakub Zelenka <bukka@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Pre-shared keys: the `psk_client_cb` / `psk_server_cb` options. On
//! rustls only C's checks of the callbacks run (TODO.md row 15); TLS on
//! libssl installs them in [`libssl`].

use php_runtime::{Kind, Value};
use php_streams::diag::StreamErrorCode as Code;
use php_vm::Vm;

use super::opts::SslOpts;
use super::sock::warn;

#[cfg(feature = "libssl-tls")]
mod libssl;
#[cfg(feature = "libssl-tls")]
pub(crate) use libssl::{setup_client, setup_server};

/// Forgets this request's callables and identities ([`super::reset_request`]).
pub(super) fn reset_request() {
    #[cfg(feature = "libssl-tls")]
    libssl::reset_request();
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

/// The checks of `php_openssl_setup_client_psk` or
/// `php_openssl_setup_server_psk` (`name` is `psk_client_cb` or
/// `psk_server_cb`) for a context on rustls, which takes no PSK (TODO.md
/// row 15): C's exception for a callback it refuses; `false` after one.
pub(crate) fn check(vm: &mut Vm, opts: &SslOpts, name: &str, persistent: bool) -> bool {
    let Some(v) = opts.get(name) else {
        return true;
    };
    if validate(vm, name, &v, persistent).is_none() {
        return false;
    }
    super::sess::note_callbacks();
    true
}
