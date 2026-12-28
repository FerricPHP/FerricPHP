// Derived from php-src ext/openssl/openssl.c. Similarity metric to original: 0%
//   Copyright © The PHP Group and Contributors.
//   Authors: Stig Venaas <venaas@php.net>
//            Wez Furlong <wez@thebrainroom.com>
//            Sascha Kettler <kettler@gmx.net>
//            Pierre-Alain Joye <pierre@php.net>
//            Marc Delling <delling@silpion.de> (PKCS12 functions)
//            Jakub Zelenka <bukka@php.net>
//            Eliot Lear <lear@ofcourseimright.com>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The `Openssl` namespace classes of php-src master: `OpensslException`,
//! `Psk` (a validated pre-shared key value object) and `Session` (an
//! exported/imported TLS session, `SSL_SESSION`).
//!
//! Sessions are produced by the TLS stream callbacks of libssl (the
//! `libssl-tls` feature); on rustls, which keeps no PHP-visible sessions
//! (TODO.md row 15), only `Session::import()` and unserialization make
//! them. Either way the `SSL_SESSION` is libssl's
//! ([`php_openssl::ffi::ssl::Session`], which loads libssl on first use
//! without `libssl-tls`), so every method behaves as C's.

use std::sync::Arc;

use php_openssl::constants::{OPENSSL_ENCODING_DER, OPENSSL_ENCODING_PEM};
#[cfg(feature = "libssl-tls")]
use php_openssl::ffi::ssl::Session as SslSession;
use php_openssl::rtls::RtlsSession;
use php_runtime::{Kind, Owned};
use php_runtime::{Obj, Value, ZArray, ZStr};
use php_vm::ext::{acc, class_flags, Args, ClassBuilder, ClassHooks, ModuleBuilder, VmResult};
use php_vm::{object, Vm};

use crate::convert::bytes;

/// `Openssl\OpensslException`.
const EXCEPTION: &str = "Openssl\\OpensslException";
/// `Openssl\Session`.
const SESSION: &str = "Openssl\\Session";
/// `PHP_OPENSSL_PSK_MAX_PSK_LEN`.
const MAX_PSK_LEN: usize = 256;
/// `PHP_OPENSSL_PSK_MAX_IDENTITY_LEN`.
const MAX_IDENTITY_LEN: usize = 128;
/// `ZEND_ACC_NO_DYNAMIC_PROPERTIES` (see `objects.rs`).
const NO_DYNAMIC_PROPERTIES: u32 = 1 << 14;

/// Underlying TLS session state of an `Openssl\Session` object.
#[derive(Clone)]
pub(crate) enum SessionData {
    /// An OpenSSL `SSL_SESSION` (when `libssl-tls` is enabled).
    #[cfg(feature = "libssl-tls")]
    Libssl(SslSession),
    /// A rustls (or pure-Rust imported OpenSSL) TLS session.
    Rtls(Arc<RtlsSession>),
}

impl SessionData {
    fn from_der(der: &[u8]) -> Option<Self> {
        if let Some(s) = RtlsSession::from_der(der) {
            return Some(Self::Rtls(s));
        }
        #[cfg(feature = "libssl-tls")]
        {
            return SslSession::from_der(der).map(Self::Libssl);
        }
        #[cfg(not(feature = "libssl-tls"))]
        None
    }

    fn from_pem(pem: &[u8]) -> Option<Self> {
        if let Some(s) = RtlsSession::from_pem(pem) {
            return Some(Self::Rtls(s));
        }
        #[cfg(feature = "libssl-tls")]
        {
            return SslSession::from_pem(pem).map(Self::Libssl);
        }
        #[cfg(not(feature = "libssl-tls"))]
        None
    }

    fn to_der(&self) -> Option<Vec<u8>> {
        match self {
            #[cfg(feature = "libssl-tls")]
            Self::Libssl(s) => s.to_der(),
            Self::Rtls(s) => Some(s.to_der()),
        }
    }

    fn to_pem(&self) -> Option<Vec<u8>> {
        match self {
            #[cfg(feature = "libssl-tls")]
            Self::Libssl(s) => s.to_pem(),
            Self::Rtls(s) => Some(s.to_pem()),
        }
    }

    fn id(&self) -> Vec<u8> {
        match self {
            #[cfg(feature = "libssl-tls")]
            Self::Libssl(s) => s.id(),
            Self::Rtls(s) => s.id(),
        }
    }

    fn is_resumable(&self) -> bool {
        match self {
            #[cfg(feature = "libssl-tls")]
            Self::Libssl(s) => s.is_resumable(),
            Self::Rtls(s) => s.is_resumable(),
        }
    }

    fn timeout(&self) -> i64 {
        match self {
            #[cfg(feature = "libssl-tls")]
            Self::Libssl(s) => s.timeout(),
            Self::Rtls(s) => s.timeout(),
        }
    }

    fn time(&self) -> i64 {
        match self {
            #[cfg(feature = "libssl-tls")]
            Self::Libssl(s) => s.time(),
            Self::Rtls(s) => s.time(),
        }
    }

    fn protocol_version(&self) -> i32 {
        match self {
            #[cfg(feature = "libssl-tls")]
            Self::Libssl(s) => s.protocol_version(),
            Self::Rtls(s) => s.protocol_version(),
        }
    }

    fn cipher_name(&self) -> Option<Vec<u8>> {
        match self {
            #[cfg(feature = "libssl-tls")]
            Self::Libssl(s) => s.cipher_name(),
            Self::Rtls(s) => s.cipher_name(),
        }
    }

    fn has_ticket(&self) -> bool {
        match self {
            #[cfg(feature = "libssl-tls")]
            Self::Libssl(s) => s.has_ticket(),
            Self::Rtls(s) => s.has_ticket(),
        }
    }

    fn ticket_lifetime_hint(&self) -> u64 {
        match self {
            #[cfg(feature = "libssl-tls")]
            Self::Libssl(s) => s.ticket_lifetime_hint(),
            Self::Rtls(s) => s.ticket_lifetime_hint(),
        }
    }
}

/// The session of a libssl callback as the class holds it.
#[cfg(feature = "libssl-tls")]
pub(crate) fn from_libssl(s: &openssl::ssl::SslSessionRef) -> Option<SessionData> {
    use foreign_types::ForeignTypeRef;
    // SAFETY: a live session of the libssl both crates bind.
    unsafe { SslSession::from_ptr_ref(s.as_ptr().cast()) }.map(SessionData::Libssl)
}

/// The class's session as libssl's TLS path takes it.
#[cfg(feature = "libssl-tls")]
pub(crate) fn to_libssl(s: &SessionData) -> Option<openssl::ssl::SslSession> {
    use foreign_types::ForeignType;
    let SessionData::Libssl(s) = s else {
        return None;
    };
    let p = s.clone().into_ptr();
    // SAFETY: `p` is a live session whose reference `into_ptr` handed over.
    (!p.is_null()).then(|| unsafe { openssl::ssl::SslSession::from_ptr(p.cast()) })
}

/// Native state of an `Openssl\Session` (`None` until initialised).
#[derive(Default)]
struct SessionObj(Option<SessionData>);

impl std::fmt::Debug for SessionObj {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SessionObj")
            .field(&self.0.is_some())
            .finish()
    }
}

fn create(_vm: &mut Vm, o: &Obj) -> VmResult<()> {
    object::set_internal(o, SessionObj::default());
    Ok(())
}

fn exception(vm: &mut Vm, msg: &str) -> php_vm::ext::Throw {
    vm.throw(EXCEPTION, msg)
}

/// `PHP_OPENSSL_SESSION_CHECK`: runs `f` on the session of `$this`.
fn with_session<R>(vm: &mut Vm, a: &Args, f: impl FnOnce(&SessionData) -> R) -> VmResult<R> {
    let o = a.this_obj();
    object::internal::<SessionObj, _>(&o, |s| s.0.as_ref().map(f))
        .flatten()
        .ok_or_else(|| exception(vm, "Session is not valid"))
}

/// Installs `session` in `o` and fills the `id` property.
fn init(vm: &mut Vm, o: &Obj, session: SessionData) {
    let id = bytes(session.id());
    object::set_internal(o, SessionObj(Some(session)));
    vm.set_property_raw(o, "id", id);
}

/// A new `Openssl\\Session` object wrapping `session`
/// (`php_openssl_session_object_init`).
pub(crate) fn session_value(vm: &mut Vm, session: SessionData) -> VmResult<Value> {
    let Some(cls) = vm.find_class(SESSION.as_bytes()) else {
        return Err(vm.throw("Error", "Class \"Openssl\\Session\" not found"));
    };
    let o = vm.new_object(&cls)?;
    init(vm, &o, session);
    Ok(Value::Object(o))
}

/// A new `Openssl\\Session` object wrapping a rustls [`RtlsSession`].
pub(crate) fn rtls_session_value(vm: &mut Vm, session: Arc<RtlsSession>) -> VmResult<Value> {
    session_value(vm, SessionData::Rtls(session))
}

/// For an `Openssl\\Session` object: its session (`None` when the object
/// was never initialised). `None` for any other value.
#[allow(clippy::option_option)]
pub(crate) fn session_of(v: &Value) -> Option<Option<SessionData>> {
    let Kind::Object(o) = v.kind() else {
        return None;
    };
    object::internal::<SessionObj, _>(o, |s| s.0.clone())
}

fn session_ctor(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Err(vm.throw(
        "Error",
        "Cannot directly construct Openssl\\Session, use Openssl\\Session::import() or TLS session callbacks",
    ))
}

/// `zend_argument_value_error` for a method (the VM helper only knows
/// the bare method name).
fn method_value_error(
    vm: &mut Vm,
    method: &str,
    arg: usize,
    name: &str,
    msg: &str,
) -> php_vm::ext::Throw {
    vm.throw(
        "ValueError",
        &format!("{method}(): Argument #{arg} (${name}) {msg}"),
    )
}

fn format_arg(a: &Args, n: usize) -> i64 {
    match a.get(n).map(Value::into_owned) {
        Some(Owned::Int(i)) => i,
        _ => OPENSSL_ENCODING_PEM,
    }
}

fn export(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let format = format_arg(a, 0);
    let r = with_session(vm, a, |s| match format {
        OPENSSL_ENCODING_DER => Some(s.to_der()),
        OPENSSL_ENCODING_PEM => Some(s.to_pem()),
        _ => None,
    })?;
    match r {
        Some(Some(data)) => Ok(bytes(data)),
        Some(None) if format == OPENSSL_ENCODING_DER => {
            Err(exception(vm, "Failed to export session"))
        }
        Some(None) => Err(exception(vm, "Failed to export session as PEM")),
        None => Err(method_value_error(
            vm,
            "Openssl\\Session::export",
            1,
            "format",
            "must be OPENSSL_ENCODING_DER or OPENSSL_ENCODING_PEM",
        )),
    }
}

fn import(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let data = a.str(0);
    let session = match format_arg(a, 1) {
        OPENSSL_ENCODING_DER => SessionData::from_der(data.as_bytes()),
        OPENSSL_ENCODING_PEM => SessionData::from_pem(data.as_bytes()),
        _ => {
            return Err(method_value_error(
                vm,
                "Openssl\\Session::import",
                2,
                "format",
                "must be OPENSSL_ENCODING_DER or OPENSSL_ENCODING_PEM",
            ))
        }
    };
    let Some(session) = session else {
        return Err(exception(vm, "Failed to import session data"));
    };
    session_value(vm, session)
}

fn is_resumable_m(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(Value::Bool(with_session(
        vm,
        a,
        SessionData::is_resumable,
    )?))
}

fn get_timeout(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(Value::Int(with_session(vm, a, SessionData::timeout)?))
}

fn get_created_at(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(Value::Int(with_session(vm, a, SessionData::time)?))
}

fn get_protocol(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let v = with_session(vm, a, SessionData::protocol_version)?;
    Ok(match v {
        0x0304 => Value::string("TLSv1.3"),
        0x0303 => Value::string("TLSv1.2"),
        0x0302 => Value::string("TLSv1.1"),
        0x0301 => Value::string("TLSv1.0"),
        _ => Value::Null,
    })
}

fn get_cipher(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(with_session(vm, a, SessionData::cipher_name)?.map_or(Value::Null, bytes))
}

fn has_ticket_m(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(Value::Bool(with_session(vm, a, SessionData::has_ticket)?))
}

fn get_ticket_lifetime_hint(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let r = with_session(vm, a, |s| s.has_ticket().then(|| s.ticket_lifetime_hint()))?;
    Ok(r.map_or(Value::Null, |h| {
        Value::Int(i64::try_from(h).unwrap_or(i64::MAX))
    }))
}

fn serialize(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let Some(pem) = with_session(vm, a, SessionData::to_pem)? else {
        return Err(exception(vm, "Failed to serialize session"));
    };
    let mut out = ZArray::new();
    out.make_mut().insert(ZStr::from("pem"), bytes(pem));
    Ok(Value::Array(out))
}

fn unserialize(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let o = a.this_obj();
    let initialised = object::internal::<SessionObj, _>(&o, |s| s.0.is_some()).unwrap_or(false);
    if initialised {
        return Err(vm.throw(
            "Error",
            "Cannot call Openssl\\Session::__unserialize() on an already-initialized session",
        ));
    }
    let data = a.array(0);
    let Some(Owned::Str(pem)) = data
        .get_str(b"pem")
        .map(Value::deref)
        .map(Value::into_owned)
    else {
        return Err(exception(vm, "Invalid serialization data"));
    };
    let Some(session) = SessionData::from_pem(pem.as_bytes()) else {
        return Err(exception(vm, "Failed to unserialize session"));
    };
    init(vm, &o, session);
    Ok(Value::Null)
}

fn psk_ctor(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    const CTOR: &str = "Openssl\\Psk::__construct";
    let psk = a.str(0);
    let identity = match a.opt(1).map(Value::into_owned) {
        Some(Owned::Str(s)) => Some(s),
        _ => None,
    };
    if psk.is_empty() {
        return Err(method_value_error(vm, CTOR, 1, "psk", "must not be empty"));
    }
    if psk.len() > MAX_PSK_LEN {
        let msg = format!("must not exceed {MAX_PSK_LEN} bytes");
        return Err(method_value_error(vm, CTOR, 1, "psk", &msg));
    }
    if identity
        .as_ref()
        .is_some_and(|i| i.len() > MAX_IDENTITY_LEN)
    {
        let msg = format!("must not exceed {MAX_IDENTITY_LEN} bytes");
        return Err(method_value_error(vm, CTOR, 2, "identity", &msg));
    }
    let o = a.this_obj();
    vm.set_property_raw(&o, "psk", Value::Str(psk));
    vm.set_property_raw(&o, "identity", identity.map_or(Value::Null, Value::Str));
    Ok(Value::Null)
}

/// Registers `Openssl\OpensslException`, `Openssl\Psk` and `Openssl\Session`.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    let vm = m.vm();
    ClassBuilder::new(EXCEPTION)
        .extends(vm, "Exception")
        .register(vm);
    let strict = class_flags::FINAL | NO_DYNAMIC_PROPERTIES;
    let ro = acc::PUBLIC | acc::READONLY;
    let psk_max = i64::try_from(MAX_PSK_LEN).unwrap_or(0);
    let id_max = i64::try_from(MAX_IDENTITY_LEN).unwrap_or(0);
    ClassBuilder::new("Openssl\\Psk")
        .flags(strict)
        .constant("MAX_PSK_LEN", Value::Int(psk_max))
        .constant("MAX_IDENTITY_LEN", Value::Int(id_max))
        .prop("psk", ro, Some("string"), None)
        .prop("identity", ro, Some("?string"), None)
        .method(
            "__construct(string $psk, ?string $identity = null)",
            acc::PUBLIC,
            psk_ctor,
        )
        .register(vm);
    ClassBuilder::new(SESSION)
        .flags(strict)
        .prop("id", ro, Some("string"), None)
        .method("__construct()", acc::PUBLIC, session_ctor)
        .method(
            "export(int $format = OPENSSL_ENCODING_PEM): string",
            acc::PUBLIC,
            export,
        )
        .method(
            "import(string $data, int $format = OPENSSL_ENCODING_PEM): Openssl\\Session",
            acc::PUBLIC | acc::STATIC,
            import,
        )
        .method("isResumable(): bool", acc::PUBLIC, is_resumable_m)
        .method("getTimeout(): int", acc::PUBLIC, get_timeout)
        .method("getCreatedAt(): int", acc::PUBLIC, get_created_at)
        .method("getProtocol(): ?string", acc::PUBLIC, get_protocol)
        .method("getCipher(): ?string", acc::PUBLIC, get_cipher)
        .method("hasTicket(): bool", acc::PUBLIC, has_ticket_m)
        .method(
            "getTicketLifetimeHint(): ?int",
            acc::PUBLIC,
            get_ticket_lifetime_hint,
        )
        .method("__serialize(): array", acc::PUBLIC, serialize)
        .method("__unserialize(array $data): void", acc::PUBLIC, unserialize)
        .hooks(ClassHooks {
            create: Some(create),
            ..ClassHooks::default()
        })
        .register(vm);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pem_garbage_is_rejected() {
        assert!(SessionData::from_pem(b"invalid").is_none());
        let fake =
            b"-----BEGIN SSL SESSION PARAMETERS-----\nAAAA\n-----END SSL SESSION PARAMETERS-----\n";
        assert!(SessionData::from_pem(fake).is_none());
    }
}
