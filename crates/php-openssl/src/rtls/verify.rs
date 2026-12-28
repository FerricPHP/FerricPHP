// Derived from OpenSSL 3.0.13 ssl/ssl_cert.c, ssl/statem/statem_lib.c,
// ssl/statem/statem_clnt.c and ssl/t1_lib.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
//   Copyright (c) 2002, Oracle and/or its affiliates. All rights reserved
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! The rustls client's checks of the server: `ssl_verify_cert_chain`
//! (the `ssl_server` parameters, security level 2, PHP's
//! `verify_callback`) on [`crate::cert::vfy`], or on libcrypto where that
//! port declines; the alert `ssl_x509err2alert` picks for a failure; and
//! the handshake signatures, in the schemes and order libssl offers at
//! security level 2 (`tls12_sigalgs` less what the level forbids).
//!
//! The trust store is not `Send`, so it is kept per thread, by the
//! verifier's id: rustls calls the verifier on the thread that drives the
//! handshake.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    AlertDescription, CertificateError, DigitallySignedStruct, DistinguishedName, Error,
    OtherError, PeerMisbehaved, SignatureScheme,
};

use crate::args::Location;
use crate::cert::vfy::{self, code};
use crate::evp::digest::MdAlg;
use crate::pk::{err, id, Key, Pkey};

/// `SSL_get_security_level` of a default context on Ubuntu's OpenSSL.
pub const SECURITY_LEVEL: i32 = 2;

/// `X509_PURPOSE_SSL_CLIENT`, whose trust is `X509_TRUST_SSL_CLIENT`.
const PURPOSE_SSL_CLIENT: (i32, i32) = (1, 2);
/// `X509_PURPOSE_SSL_SERVER`, whose trust is `X509_TRUST_SSL_SERVER`.
const PURPOSE_SSL_SERVER: (i32, i32) = (2, 3);

/// PHP's verify callback options (`verify_peer` on).
#[derive(Debug, Clone, Copy)]
pub struct VerifySettings {
    /// `allow_self_signed`.
    pub allow_self_signed: bool,
    /// `verify_depth`.
    pub depth: i64,
}

/// The trust store's locations: `SSL_CTX_load_verify_locations(cafile,
/// capath)`, or with neither `SSL_CTX_set_default_verify_paths`.
#[derive(Debug, Clone, Default)]
pub struct Trust {
    /// `cafile`.
    pub cafile: Option<Vec<u8>>,
    /// `capath`.
    pub capath: Option<Vec<u8>>,
}

/// A trust store loaded from its locations
/// (`SSL_CTX_load_verify_locations` succeeding).
#[derive(Debug)]
pub struct TrustStore {
    store: vfy::Store,
    trust: Trust,
}

impl TrustStore {
    /// An empty trust store (used by a server when no `cafile`/`capath` is
    /// configured, matching `php_openssl_enable_peer_verification` on servers).
    #[must_use]
    pub fn empty() -> TrustStore {
        TrustStore {
            store: vfy::Store::new(),
            trust: Trust::default(),
        }
    }

    /// DER-encoded CA subject names from the certificates in this store.
    #[must_use]
    pub fn subjects(&self) -> Vec<DistinguishedName> {
        self.store
            .subject_ders()
            .into_iter()
            .map(DistinguishedName::from)
            .collect()
    }

    /// The store of `trust`, read here; `None` when the `cafile` given
    /// cannot be read (`SSL_CTX_load_verify_locations` failing, which
    /// `php_openssl_enable_peer_verification` ignores without a cafile).
    /// The default locations load what they can, as
    /// `X509_STORE_set_default_paths` does.
    #[must_use]
    pub fn load(trust: Trust) -> Option<TrustStore> {
        let mark = err::set_mark();
        let mut store = vfy::Store::new();
        let ok = trust.locations().iter().all(|l| {
            store.add(l).is_ok() || matches!(l, Location::File(None) | Location::Dir(None))
        });
        err::pop_to_mark(mark);
        (ok || trust.cafile.is_none()).then_some(TrustStore { store, trust })
    }

    /// The store of a `cafile` read through a stream (`pem`, its
    /// contents) and `capath`: `php_openssl_load_stream_cafile` after
    /// `SSL_CTX_load_verify_locations` failed. `None` when no certificate
    /// decodes.
    #[must_use]
    pub fn from_pem(trust: Trust, pem: &[u8]) -> Option<TrustStore> {
        let mark = err::set_mark();
        let mut store = vfy::Store::new();
        let added = store.add_pem(pem);
        if let Some(d) = &trust.capath {
            let _ = store.add(&Location::Dir(Some(d.clone())));
        }
        err::pop_to_mark(mark);
        (added > 0).then_some(TrustStore { store, trust })
    }
}

impl Trust {
    /// The store's lookups, as libcrypto adds them.
    fn locations(&self) -> Vec<Location> {
        if self.cafile.is_none() && self.capath.is_none() {
            return vec![Location::File(None), Location::Dir(None)];
        }
        let mut v = Vec::new();
        if let Some(f) = &self.cafile {
            v.push(Location::File(Some(f.clone())));
        }
        if let Some(d) = &self.capath {
            v.push(Location::Dir(Some(d.clone())));
        }
        v
    }
}

thread_local! {
    /// The stores of this thread's verifiers, by id.
    static STORES: RefCell<Vec<(u64, vfy::Store)>> = const { RefCell::new(Vec::new()) };
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// `ssl_x509err2alert`: the `x509table` of `X509_V_ERR_*` codes.
#[must_use]
pub fn x509err2alert(e: i32) -> AlertDescription {
    use AlertDescription as A;
    match e {
        // APPLICATION_VERIFICATION
        50 => A::HandshakeFailure,
        // CA_KEY_TOO_SMALL, EC_KEY_EXPLICIT_PARAMS, CA_MD_TOO_WEAK,
        // CERT_NOT_YET_VALID, CERT_REJECTED, CERT_UNTRUSTED,
        // CRL_NOT_YET_VALID, DANE_NO_MATCH, EE_KEY_TOO_SMALL,
        // EMAIL_MISMATCH, ERROR_IN_CERT_NOT_AFTER/BEFORE_FIELD,
        // ERROR_IN_CRL_LAST/NEXT_UPDATE_FIELD, HOSTNAME_MISMATCH,
        // IP_ADDRESS_MISMATCH, UNABLE_TO_DECODE_ISSUER_PUBLIC_KEY,
        // UNABLE_TO_DECRYPT_CERT/CRL_SIGNATURE
        67 | 94 | 68 | 9 | 28 | 27 | 11 | 65 | 66 | 63 | 14 | 13 | 15 | 16 | 62 | 64 | 6 | 4
        | 5 => A::BadCertificate,
        // CERT_CHAIN_TOO_LONG, DEPTH_ZERO_SELF_SIGNED_CERT, INVALID_CA,
        // PATH_LENGTH_EXCEEDED, SELF_SIGNED_CERT_IN_CHAIN,
        // UNABLE_TO_GET_CRL, UNABLE_TO_GET_CRL_ISSUER,
        // UNABLE_TO_GET_ISSUER_CERT(_LOCALLY),
        // UNABLE_TO_VERIFY_LEAF_SIGNATURE
        22 | 18 | 79 | 25 | 19 | 3 | 33 | 2 | 20 | 21 => A::UnknownCA,
        // CERT_HAS_EXPIRED, CRL_HAS_EXPIRED
        10 | 12 => A::CertificateExpired,
        // CERT_REVOKED
        23 => A::CertificateRevoked,
        // CERT_SIGNATURE_FAILURE, CRL_SIGNATURE_FAILURE
        7 | 8 => A::DecryptError,
        // INVALID_PURPOSE
        26 => A::UnsupportedCertificate,
        // INVALID_CALL, OUT_OF_MEM, STORE_LOOKUP, UNSPECIFIED
        69 | 17 | 70 | 1 => A::InternalError,
        _ => A::CertificateUnknown,
    }
}

/// The verifier error that makes rustls send `alert`.
fn error_for_alert(alert: AlertDescription) -> Error {
    #[derive(Debug)]
    struct Unknown;
    impl std::fmt::Display for Unknown {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("certificate verify failed")
        }
    }
    impl std::error::Error for Unknown {}
    use AlertDescription as A;
    Error::InvalidCertificate(match alert {
        A::BadCertificate => CertificateError::BadEncoding,
        A::UnknownCA => CertificateError::UnknownIssuer,
        A::CertificateExpired => CertificateError::Expired,
        A::CertificateRevoked => CertificateError::Revoked,
        A::DecryptError => CertificateError::BadSignature,
        A::UnsupportedCertificate => CertificateError::InvalidPurpose,
        A::CertificateUnknown => CertificateError::Other(OtherError(Arc::new(Unknown))),
        // A handshake failure (and an internal error, which rustls cannot
        // send for a certificate) comes of any other error.
        _ => return Error::General("certificate verify failed".into()),
    })
}

/// The server certificate verifier of one context.
#[derive(Debug)]
pub struct ServerVerifier {
    id: u64,
    /// `None`: `SSL_VERIFY_NONE`.
    settings: Option<VerifySettings>,
    trust: Trust,
    /// `SSL_get_verify_result`.
    result: AtomicI32,
    /// The handshake failed on verification.
    failed: AtomicBool,
    /// The chain the peer sent, the leaf first, kept from a handshake
    /// that failed after it (libssl's session holds it then too).
    chain: Mutex<Vec<Vec<u8>>>,
}

impl ServerVerifier {
    /// The verifier of `verify` (`None`: `SSL_VERIFY_NONE`), its store
    /// kept on this thread.
    pub(super) fn new(verify: Option<(VerifySettings, TrustStore)>) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let (settings, trust) = match verify {
            Some((set, ts)) => {
                STORES.with(|s| s.borrow_mut().push((id, ts.store)));
                (Some(set), ts.trust)
            }
            None => (None, Trust::default()),
        };
        ServerVerifier {
            id,
            settings,
            trust,
            result: AtomicI32::new(code::OK),
            failed: AtomicBool::new(false),
            chain: Mutex::new(Vec::new()),
        }
    }

    /// `SSL_get_verify_result`.
    pub(super) fn result(&self) -> i32 {
        self.result.load(Ordering::Relaxed)
    }

    /// Whether the last failure was verification's, cleared.
    pub(super) fn take_failure(&self) -> bool {
        self.failed.swap(false, Ordering::Relaxed)
    }

    /// The chain of the last certificate message.
    pub(super) fn last_chain(&self) -> Vec<Vec<u8>> {
        self.chain.lock().map(|c| c.clone()).unwrap_or_default()
    }

    /// `X509_verify_cert` as `ssl_verify_cert_chain` runs it: here, or
    /// on libcrypto.
    fn verify_chain(&self, chain: &[&[u8]], set: VerifySettings) -> (i32, i32) {
        verify_chain_with(self.id, &self.trust, chain, set, PURPOSE_SSL_SERVER)
    }
}

/// Shared `X509_verify_cert` execution for both server and client certificate
/// verification.
fn verify_chain_with(
    id: u64,
    trust: &Trust,
    chain: &[&[u8]],
    set: VerifySettings,
    purpose: (i32, i32),
) -> (i32, i32) {
    let mut cb = |ok: bool, e: &mut i32, depth: usize| {
        let mut ret = ok;
        if *e == code::DEPTH_ZERO_SELF_SIGNED_CERT && set.allow_self_signed {
            ret = true;
        }
        // (zend_ulong)depth > allowed_depth: a negative depth is huge.
        if set.depth >= 0 && i64::try_from(depth).unwrap_or(i64::MAX) > set.depth {
            ret = false;
            *e = code::CERT_CHAIN_TOO_LONG;
        }
        ret
    };
    let mark = err::set_mark();
    let here = STORES.with(|s| {
        let mut stores = s.borrow_mut();
        let store = stores.iter_mut().find(|(i, _)| *i == id).map(|(_, s)| s)?;
        let entries: Vec<vfy::Entry> = chain
            .iter()
            .map(|d| vfy::Entry::from_der(d))
            .collect::<Result<_, _>>()
            .ok()?;
        let (leaf, cache) = entries.first()?.parts();
        vfy::verify_cert_with(
            store,
            leaf,
            cache,
            Some(&entries),
            purpose,
            crate::cert::newcert::now(),
            SECURITY_LEVEL,
            Some(&mut cb),
        )
        .ok()
    });
    err::pop_to_mark(mark);
    if let Some(v) = here {
        return (v.result, v.error);
    }
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    for l in trust.locations() {
        match l {
            Location::File(f) => files.push(f),
            Location::Dir(d) => dirs.push(d),
        }
    }
    let mark = err::set_mark();
    let r = crate::ffi::ssl_server_verify(
        &files,
        &dirs,
        chain,
        SECURITY_LEVEL,
        Some(crate::ffi::PhpVerifyCb {
            allow_self_signed: set.allow_self_signed,
            depth: set.depth,
        }),
    );
    crate::ffi::err_clear();
    err::pop_to_mark(mark);
    r.unwrap_or((0, code::UNSPECIFIED))
}

/// The client certificate verifier of one server context (mTLS).
#[derive(Debug)]
pub struct ClientVerifier {
    id: u64,
    settings: VerifySettings,
    trust: Trust,
    subjects: Vec<DistinguishedName>,
    result: AtomicI32,
    failed: AtomicBool,
    chain: Mutex<Vec<Vec<u8>>>,
}

impl ClientVerifier {
    pub(super) fn new(settings: VerifySettings, ts: TrustStore) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let subjects = ts.subjects();
        STORES.with(|s| s.borrow_mut().push((id, ts.store)));
        ClientVerifier {
            id,
            settings,
            trust: ts.trust,
            subjects,
            result: AtomicI32::new(code::OK),
            failed: AtomicBool::new(false),
            chain: Mutex::new(Vec::new()),
        }
    }

    /// `SSL_get_verify_result`.
    pub(super) fn result(&self) -> i32 {
        self.result.load(Ordering::Relaxed)
    }

    /// Whether the last failure was verification's, cleared.
    pub(super) fn take_failure(&self) -> bool {
        self.failed.swap(false, Ordering::Relaxed)
    }

    /// The chain of the last client certificate message.
    pub(super) fn last_chain(&self) -> Vec<Vec<u8>> {
        self.chain.lock().map(|c| c.clone()).unwrap_or_default()
    }
}

impl Drop for ClientVerifier {
    fn drop(&mut self) {
        let id = self.id;
        let _ = STORES.try_with(|s| s.borrow_mut().retain(|(i, _)| *i != id));
    }
}

impl ClientCertVerifier for ClientVerifier {
    fn offer_client_auth(&self) -> bool {
        true
    }

    // Matches OpenSSL SSL_VERIFY_PEER without SSL_VERIFY_FAIL_IF_NO_PEER_CERT:
    // clients without a cert still finish the handshake, then PHP's
    // apply_policy enforces verify_peer when explicitly requested.
    fn client_auth_mandatory(&self) -> bool {
        false
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &self.subjects
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        let chain: Vec<&[u8]> = std::iter::once(end_entity.as_ref())
            .chain(intermediates.iter().map(AsRef::as_ref))
            .collect();
        if let Ok(mut c) = self.chain.lock() {
            *c = chain.iter().map(|d| d.to_vec()).collect();
        }
        let (result, error) =
            verify_chain_with(self.id, &self.trust, &chain, self.settings, PURPOSE_SSL_CLIENT);
        self.result.store(error, Ordering::Relaxed);
        if result <= 0 {
            self.failed.store(true, Ordering::Relaxed);
            return Err(error_for_alert(x509err2alert(error)));
        }
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_signature(message, cert, dss, false)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_signature(message, cert, dss, true)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        SCHEMES.to_vec()
    }
}

impl Drop for ServerVerifier {
    fn drop(&mut self) {
        let id = self.id;
        let _ = STORES.try_with(|s| s.borrow_mut().retain(|(i, _)| *i != id));
    }
}

/// The schemes libssl offers at security level 2, in its order: those of
/// `tls12_sigalgs` but the SHA-1 ones.
static SCHEMES: [SignatureScheme; 20] = [
    SignatureScheme::ECDSA_NISTP256_SHA256,
    SignatureScheme::ECDSA_NISTP384_SHA384,
    SignatureScheme::ECDSA_NISTP521_SHA512,
    SignatureScheme::ED25519,
    SignatureScheme::ED448,
    SignatureScheme::Unknown(0x0809),
    SignatureScheme::Unknown(0x080a),
    SignatureScheme::Unknown(0x080b),
    SignatureScheme::RSA_PSS_SHA256,
    SignatureScheme::RSA_PSS_SHA384,
    SignatureScheme::RSA_PSS_SHA512,
    SignatureScheme::RSA_PKCS1_SHA256,
    SignatureScheme::RSA_PKCS1_SHA384,
    SignatureScheme::RSA_PKCS1_SHA512,
    SignatureScheme::Unknown(0x0303),
    SignatureScheme::Unknown(0x0301),
    SignatureScheme::Unknown(0x0302),
    SignatureScheme::Unknown(0x0402),
    SignatureScheme::Unknown(0x0502),
    SignatureScheme::Unknown(0x0602),
];

/// The key type, digest and padding of a scheme (`SIGALG_LOOKUP`), and
/// whether TLS 1.3 allows it.
#[derive(Debug, Clone, Copy)]
struct Lookup {
    key: i32,
    md: Option<MdAlg>,
    /// RSASSA-PSS with a salt of the digest's length.
    pss: bool,
    /// The curve of an ECDSA scheme in TLS 1.3.
    curve: Option<i32>,
    tls13: bool,
}

fn lookup(scheme: SignatureScheme) -> Option<Lookup> {
    use MdAlg::{Sha224, Sha256, Sha384, Sha512};
    let l = |key, md, pss, curve, tls13| Lookup {
        key,
        md,
        pss,
        curve,
        tls13,
    };
    Some(match u16::from(scheme) {
        0x0403 => l(id::EC, Some(Sha256), false, Some(415), true),
        0x0503 => l(id::EC, Some(Sha384), false, Some(715), true),
        0x0603 => l(id::EC, Some(Sha512), false, Some(716), true),
        0x0807 => l(id::ED25519, None, false, None, true),
        0x0808 => l(id::ED448, None, false, None, true),
        0x0809 => l(id::RSA_PSS, Some(Sha256), true, None, true),
        0x080a => l(id::RSA_PSS, Some(Sha384), true, None, true),
        0x080b => l(id::RSA_PSS, Some(Sha512), true, None, true),
        0x0804 => l(id::RSA, Some(Sha256), true, None, true),
        0x0805 => l(id::RSA, Some(Sha384), true, None, true),
        0x0806 => l(id::RSA, Some(Sha512), true, None, true),
        0x0401 => l(id::RSA, Some(Sha256), false, None, false),
        0x0501 => l(id::RSA, Some(Sha384), false, None, false),
        0x0601 => l(id::RSA, Some(Sha512), false, None, false),
        0x0303 => l(id::EC, Some(Sha224), false, None, false),
        0x0301 => l(id::RSA, Some(Sha224), false, None, false),
        0x0302 => l(id::DSA, Some(Sha224), false, None, false),
        0x0402 => l(id::DSA, Some(Sha256), false, None, false),
        0x0502 => l(id::DSA, Some(Sha384), false, None, false),
        0x0602 => l(id::DSA, Some(Sha512), false, None, false),
        _ => return None,
    })
}

/// The public key of a certificate: decoded here, else by libcrypto.
fn peer_key(cert: &[u8]) -> Option<Pkey> {
    let mark = err::set_mark();
    let k = crate::cert::decode_canonical(cert)
        .and_then(|c| crate::cert::verify::get0_pubkey(&c))
        .or_else(|| {
            let x = crate::ffi::X509Cert::from_der(cert)?;
            Pkey::from_spki(&x.public_key()?.public_der()?)
        });
    err::pop_to_mark(mark);
    k
}

/// `tls12_check_peer_sigalg` and the signature check of
/// `tls_process_key_exchange` / `tls_process_cert_verify`.
pub(super) fn verify_signature_raw(
    message: &[u8],
    cert: &[u8],
    scheme: SignatureScheme,
    sig: &[u8],
    tls13: bool,
) -> Result<HandshakeSignatureValid, Error> {
    let misbehaved =
        || Error::PeerMisbehaved(PeerMisbehaved::SignedHandshakeWithUnadvertisedSigScheme);
    let lk = lookup(scheme).ok_or_else(misbehaved)?;
    if tls13 && !lk.tls13 {
        return Err(misbehaved());
    }
    let key = peer_key(cert).ok_or(Error::InvalidCertificate(CertificateError::BadEncoding))?;
    // rsa_pss_rsae_* are signed by rsaEncryption keys, rsa_pss_pss_* by
    // RSASSA-PSS keys.
    if key.id() != lk.key {
        return Err(misbehaved());
    }
    if let (true, Some(curve), Key::Ec { key: ec, .. }) = (tls13, lk.curve, key.key()) {
        if ec.group.nid != curve {
            return Err(misbehaved());
        }
    }
    let mark = err::set_mark();
    let ok = match (key.key(), lk.md) {
        (Key::Rsa(k), Some(md)) if lk.pss => {
            let h = md.digest_of(&[message]);
            k.verify_pss(md, &h, sig, i32::try_from(md.size()).unwrap_or(0))
        }
        (Key::Rsa(k), Some(md)) => k.verify_pkcs1(md, &md.digest_of(&[message]), sig),
        _ => crate::asym::digest_verify(lk.md, &key, sig, message, None) == 1,
    };
    err::pop_to_mark(mark);
    if ok {
        Ok(HandshakeSignatureValid::assertion())
    } else {
        Err(Error::InvalidCertificate(CertificateError::BadSignature))
    }
}

fn verify_signature(
    message: &[u8],
    cert: &[u8],
    dss: &DigitallySignedStruct,
    tls13: bool,
) -> Result<HandshakeSignatureValid, Error> {
    verify_signature_raw(message, cert, dss.scheme, dss.signature(), tls13)
}

impl ServerCertVerifier for ServerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let chain: Vec<&[u8]> = std::iter::once(end_entity.as_ref())
            .chain(intermediates.iter().map(AsRef::as_ref))
            .collect();
        if let Ok(mut c) = self.chain.lock() {
            *c = chain.iter().map(|d| d.to_vec()).collect();
        }
        // SSL_VERIFY_NONE: libssl's verification has no callback, and
        // nothing reads its result.
        let Some(set) = self.settings else {
            return Ok(ServerCertVerified::assertion());
        };
        let (result, error) = self.verify_chain(&chain, set);
        self.result.store(error, Ordering::Relaxed);
        if result <= 0 {
            self.failed.store(true, Ordering::Relaxed);
            return Err(error_for_alert(x509err2alert(error)));
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_signature(message, cert, dss, false)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_signature(message, cert, dss, true)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        SCHEMES.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alerts_are_ssl_x509err2alert() {
        use AlertDescription as A;
        // ssl/statem/statem_lib.c x509table.
        for (e, a) in [
            (50, A::HandshakeFailure),
            (67, A::BadCertificate),
            (22, A::UnknownCA),
            (10, A::CertificateExpired),
            (9, A::BadCertificate),
            (23, A::CertificateRevoked),
            (7, A::DecryptError),
            (18, A::UnknownCA),
            (26, A::UnsupportedCertificate),
            (20, A::UnknownCA),
            (1, A::InternalError),
            (0, A::CertificateUnknown),
            (999, A::CertificateUnknown),
        ] {
            assert_eq!(x509err2alert(e), a, "error {e}");
        }
    }
}
