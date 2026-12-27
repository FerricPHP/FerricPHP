// Derived from php-src ext/openssl/xp_ssl.c. Similarity metric to original: 7%
//   Copyright © The PHP Group and Contributors.
//   Authors: Wez Furlong <wez@thebrainroom.com>
//            Daniel Lowrey <rdlowrey@php.net>
//            Chris Wright <daverandom@php.net>
//            Jakub Zelenka <bukka@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The libssl half of [`super`] (the `libssl-tls` feature): `SSL` handles
//! on the `openssl` crate, made from a fresh `SSL_CTX` or a session
//! stream's, and what the policy and `stream_get_meta_data()` read of them.

use std::net::TcpStream;

use openssl::ssl::{Ssl, SslContext, SslStream};
use php_runtime::{Value, ZArray, ZStr};
use php_streams::diag::StreamErrorCode as Code;
use php_vm::ext::VmResult;
use php_vm::Vm;

use super::opts::SslOpts;
use super::sock::{warn, Conn, TlsOps};
use super::{ctx, early, reneg, sess, Peer, SessionParent};

/// Attaches a new `SSL` handle to the socket.
fn attach(ops: &mut TlsOps, ssl: Ssl) -> bool {
    let Conn::Plain(tcp) = std::mem::replace(&mut ops.conn, Conn::None) else {
        warn(Code::CreateFailed, "SSL handle creation failure");
        return false;
    };
    if let Ok(s) = SslStream::new(ssl, tcp) {
        ops.early_state = early::initial_state(&s, ops.is_client, ops.early_send.is_some());
        ops.conn = Conn::Tls(s);
        true
    } else {
        warn(Code::CreateFailed, "SSL handle creation failure");
        false
    }
}

/// Prepares a fresh `SSL` handle: client SNI and connect/accept state
/// (`state_set` in `php_openssl_enable_crypto`).
fn prepare_ssl(vm: &mut Vm, ops: &TlsOps, opts: &SslOpts, ssl: &mut Ssl) -> VmResult<bool> {
    if ops.is_client {
        if !sess::apply_client_data(vm, ssl, opts)? {
            return Ok(false);
        }
        if let Some(n) = ctx::client_sni(vm, opts, ops.url_name.as_deref())? {
            let _ = ssl.set_hostname(&n);
        }
        ssl.set_connect_state();
    } else {
        reneg::init(vm, ssl, opts)?;
        ssl.set_accept_state();
    }
    Ok(true)
}

/// `php_openssl_setup_crypto` with a session stream on libssl: a handle
/// made from its `SSL_CTX`, a client's resuming its session.
pub(super) fn setup_from_parent(
    vm: &mut Vm,
    ops: &mut TlsOps,
    opts: &SslOpts,
    parent: &SessionParent,
    ctx: &SslContext,
) -> VmResult<bool> {
    let Ok(mut ssl) = Ssl::new(ctx) else {
        warn(Code::CreateFailed, "SSL handle creation failure");
        return Ok(false);
    };
    if ops.is_client {
        match &parent.session {
            // SAFETY: the session comes from a connection made with the
            // same SSL_CTX as `ssl`.
            Some(sess) if unsafe { ssl.set_session(sess) }.is_ok() => {}
            _ => warn(
                Code::CreateFailed,
                "SSL session copying failed creation failure",
            ),
        }
    }
    if !prepare_ssl(vm, ops, opts, &mut ssl)? {
        return Ok(false);
    }
    ops.ctx = Some(ctx.clone());
    Ok(attach(ops, ssl))
}

/// `php_openssl_setup_crypto` with a fresh `SSL_CTX`.
pub(super) fn setup_new(
    vm: &mut Vm,
    ops: &mut TlsOps,
    opts: &SslOpts,
    method_flags: i64,
) -> VmResult<bool> {
    let Some(ctx) = ctx::create_ctx(vm, opts, ops.is_client, method_flags, ops.persistent)? else {
        return Ok(false);
    };
    ops.callbacks = sess::callbacks_set();
    if ops.is_client {
        match early::client_payload(vm, opts) {
            Ok(p) => ops.early_send = p,
            Err(()) => return Ok(false),
        }
    }
    let Ok(mut ssl) = Ssl::new(&ctx) else {
        warn(Code::CreateFailed, "SSL handle creation failure");
        return Ok(false);
    };
    if !prepare_ssl(vm, ops, opts, &mut ssl)? {
        return Ok(false);
    }
    ops.ctx = Some(ctx);
    Ok(attach(ops, ssl))
}

/// The session parent of a connection a libssl server accepted: the
/// listener's shared `SSL_CTX`.
pub(super) fn listener_parent(lops: &TlsOps) -> Option<SessionParent> {
    lops.ctx.clone().map(|ctx| SessionParent {
        is_tls: true,
        ctx: Some(ctx),
        rctx: None,
        sctx: None,
        early_cb_id: None,
        session: None,
        has_handle: true,
        callbacks: lops.callbacks,
    })
}

/// What the policy and capture read of a libssl connection.
pub(super) fn peer(s: &SslStream<TcpStream>) -> Peer {
    Peer {
        leaf: s.ssl().peer_certificate().and_then(|c| c.to_der().ok()),
        chain: ctx::peer_chain(s.ssl()),
        verify_result: s.ssl().verify_result().as_raw(),
    }
}

/// `stream_get_meta_data()["crypto"]` of a libssl connection.
pub(super) fn meta(ops: &TlsOps) -> Option<Value> {
    let tls = ops.tls()?;
    let ssl = tls.ssl();
    let mut arr = ZArray::new();
    let t = arr.make_mut();
    let proto = match ssl.version_str() {
        v @ ("TLSv1.3" | "TLSv1.2" | "TLSv1.1" | "TLSv1" | "SSLv3") => v,
        _ => "UNKNOWN",
    };
    t.insert(ZStr::from("protocol"), Value::string(proto));
    if let Some(c) = ssl.current_cipher() {
        t.insert(ZStr::from("cipher_name"), Value::string(c.name()));
        t.insert(
            ZStr::from("cipher_bits"),
            Value::Int(i64::from(c.bits().secret)),
        );
        t.insert(ZStr::from("cipher_version"), Value::string(c.version()));
    }
    t.insert(
        ZStr::from("session_reused"),
        Value::Bool(ssl.session_reused()),
    );
    if ops.early_state == early::State::Done {
        t.insert(ZStr::from("early_data"), Value::string(early::status(tls)));
    }
    if let Some(p) = ssl.selected_alpn_protocol() {
        t.insert(ZStr::from("alpn_protocol"), Value::Str(ZStr::from(p)));
    }
    Some(Value::Array(arr))
}
