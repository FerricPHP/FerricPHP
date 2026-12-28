// Derived from php-src ext/openssl/xp_ssl.c. Similarity metric to original: 6%
//   Copyright © The PHP Group and Contributors.
//   Authors: Wez Furlong <wez@thebrainroom.com>
//            Daniel Lowrey <rdlowrey@php.net>
//            Chris Wright <daverandom@php.net>
//            Jakub Zelenka <bukka@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Server-side renegotiation rate limiting (`reneg_limit`,
//! `reneg_window`, `reneg_limit_callback`): a leaky bucket fed by the
//! `SSL_CB_HANDSHAKE_START` info callback on libssl and by post-handshake
//! client `Handshake` records on rustls (`php_openssl_limit_handshake_reneg`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(feature = "libssl-tls")]
use foreign_types::ForeignTypeRef;
use php_runtime::Value;
use php_streams::diag::StreamErrorCode as Code;
use php_vm::ext::VmResult;
use php_vm::Vm;

use super::opts::SslOpts;
use super::sock::warn;

/// `OPENSSL_DEFAULT_RENEG_LIMIT`.
const DEFAULT_LIMIT: i64 = 2;
/// `OPENSSL_DEFAULT_RENEG_WINDOW`.
const DEFAULT_WINDOW: i64 = 300;
/// `SSL_CB_HANDSHAKE_START`.
#[cfg(feature = "libssl-tls")]
const SSL_CB_HANDSHAKE_START: libc::c_int = 0x10;

#[cfg(feature = "libssl-tls")]
type InfoCb = unsafe extern "C" fn(*const openssl_sys::SSL, libc::c_int, libc::c_int);

#[cfg(feature = "libssl-tls")]
extern "C" {
    fn SSL_set_info_callback(ssl: *mut openssl_sys::SSL, cb: Option<InfoCb>);
}

/// `php_openssl_handshake_bucket_t` plus the callback option.
#[derive(Debug, Clone)]
struct Bucket {
    prev_handshake: i64,
    limit: i64,
    window: i64,
    tokens: f32,
    should_close: bool,
    callback: Option<Value>,
}

thread_local! {
    /// Libssl buckets by `SSL` address.
    #[cfg(feature = "libssl-tls")]
    static BUCKETS: RefCell<HashMap<usize, Bucket>> = RefCell::new(HashMap::new());
    /// Rustls server buckets by PHP stream ID.
    static RTLS_BUCKETS: RefCell<HashMap<u64, Bucket>> = RefCell::new(HashMap::new());
}

/// Forgets this request's renegotiation callbacks ([`super::reset_request`]).
pub(super) fn reset_request() {
    RTLS_BUCKETS.with(|b| b.borrow_mut().clear());
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

fn step_bucket<K: Eq + std::hash::Hash>(map: &mut HashMap<K, Bucket>, key: &K) -> Option<Option<Value>> {
    let bucket = map.get_mut(key)?;
    let t = now();
    if bucket.prev_handshake == 0 {
        bucket.prev_handshake = t;
        return None;
    }
    let elapsed = t - bucket.prev_handshake;
    bucket.prev_handshake = t;
    let rate = if bucket.window == 0 {
        0
    } else {
        bucket.limit / bucket.window
    };
    #[allow(clippy::cast_precision_loss)]
    {
        bucket.tokens -= (elapsed * rate) as f32;
    }
    if bucket.tokens < 0.0 {
        bucket.tokens = 0.0;
    }
    bucket.tokens += 1.0;
    #[allow(clippy::cast_precision_loss)]
    let over = bucket.tokens > bucket.limit as f32;
    if over {
        bucket.should_close = true;
        Some(bucket.callback.clone())
    } else {
        None
    }
}

fn fire_callback(cb: Option<Value>) -> bool {
    let Some(cb) = cb else {
        warn(
            Code::ProtocolError,
            "SSL: client-initiated handshake rate limit exceeded by peer",
        );
        return false;
    };
    php_ext_streams::bridge::with_vm(|vm| {
        if !vm.is_callable(&cb) {
            warn(
                Code::UserspaceCallFailed,
                "SSL: failed invoking reneg limit notification callback",
            );
            return false;
        }
        let stream = super::sess::current_stream();
        match super::sess::call_guarded(vm, &cb, vec![stream]) {
            Ok(v) if v.as_bool() == Some(true) => true,
            Ok(_) => false,
            Err(t) => {
                php_ext_streams::bridge::set_pending(t);
                false
            }
        }
    })
    .unwrap_or(false)
}

/// Initializes server-side renegotiation rate limiting for a rustls stream
/// once its initial handshake has succeeded.
pub(crate) fn init_rtls(vm: &mut Vm, stream_id: u64, opts: &SslOpts) -> VmResult<()> {
    if stream_id == 0 {
        return Ok(());
    }
    let limit = opts.long(vm, "reneg_limit")?.unwrap_or(DEFAULT_LIMIT);
    if limit < 0 {
        return Ok(());
    }
    let window = opts.long(vm, "reneg_window")?.unwrap_or(DEFAULT_WINDOW);
    let callback = opts.get("reneg_limit_callback");
    if callback.is_some() {
        super::sess::note_callbacks();
    }
    RTLS_BUCKETS.with(|b| {
        b.borrow_mut().insert(
            stream_id,
            Bucket {
                prev_handshake: now().max(1),
                limit,
                window,
                tokens: 0.0,
                should_close: false,
                callback,
            },
        );
    });
    Ok(())
}

/// Invoked when a rustls server receives a post-handshake TLS 1.2 `Handshake`
/// record (client-initiated renegotiation). Returns `true` if the connection
/// should be closed.
pub(crate) fn on_rtls_reneg(stream_id: u64) -> bool {
    let fire = RTLS_BUCKETS.with(|b| step_bucket(&mut b.borrow_mut(), &stream_id));
    if let Some(cb) = fire {
        if fire_callback(cb) {
            RTLS_BUCKETS.with(|b| {
                if let Some(bucket) = b.borrow_mut().get_mut(&stream_id) {
                    bucket.should_close = false;
                }
            });
        }
    }
    RTLS_BUCKETS.with(|b| b.borrow().get(&stream_id).is_none_or(|x| x.should_close))
}

/// Forgets the rustls bucket of a closed stream.
pub(crate) fn forget_rtls(stream_id: u64) {
    RTLS_BUCKETS.with(|b| {
        b.borrow_mut().remove(&stream_id);
    });
}

/// `php_openssl_limit_handshake_reneg`.
#[cfg(feature = "libssl-tls")]
fn limit_handshake(key: usize) {
    let fire = BUCKETS.with(|b| step_bucket(&mut b.borrow_mut(), &key));
    let Some(cb) = fire else {
        return;
    };
    if fire_callback(cb) {
        BUCKETS.with(|b| {
            if let Some(bucket) = b.borrow_mut().get_mut(&key) {
                bucket.should_close = false;
            }
        });
    }
}

/// `php_openssl_info_callback`.
#[cfg(feature = "libssl-tls")]
unsafe extern "C" fn info_callback(
    ssl: *const openssl_sys::SSL,
    where_: libc::c_int,
    _ret: libc::c_int,
) {
    if where_ & SSL_CB_HANDSHAKE_START != 0 {
        limit_handshake(ssl as usize);
    }
}

/// `php_openssl_init_server_reneg_limit`.
#[cfg(feature = "libssl-tls")]
pub(crate) fn init(vm: &mut Vm, ssl: &mut openssl::ssl::Ssl, opts: &SslOpts) -> VmResult<()> {
    let limit = opts.long(vm, "reneg_limit")?.unwrap_or(DEFAULT_LIMIT);
    if limit < 0 {
        return Ok(());
    }
    let window = opts.long(vm, "reneg_window")?.unwrap_or(DEFAULT_WINDOW);
    let key = ssl.as_ptr() as usize;
    BUCKETS.with(|b| {
        b.borrow_mut().insert(
            key,
            Bucket {
                prev_handshake: 0,
                limit,
                window,
                tokens: 0.0,
                should_close: false,
                callback: opts.get("reneg_limit_callback"),
            },
        );
    });
    // SAFETY: `ssl` is a live handle; the callback is a plain function.
    unsafe { SSL_set_info_callback(ssl.as_ptr(), Some(info_callback)) };
    Ok(())
}

/// Whether the rate limit asked to close the connection of `ssl`.
#[cfg(feature = "libssl-tls")]
pub(crate) fn should_close(ssl: &openssl::ssl::SslRef) -> bool {
    let key = ssl.as_ptr() as usize;
    BUCKETS.with(|b| b.borrow().get(&key).is_some_and(|x| x.should_close))
}

/// Forgets the bucket of a closed handle.
#[cfg(feature = "libssl-tls")]
pub(crate) fn forget(ssl: &openssl::ssl::SslRef) {
    let key = ssl.as_ptr() as usize;
    BUCKETS.with(|b| {
        b.borrow_mut().remove(&key);
    });
}
