// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Pure-Rust TLS session representation, serialization (`SSL SESSION PARAMETERS`
//! DER/PEM), client resumption store (`ClientSessionStore`) and server session
//! cache (`StoresServerSessions`) for the rustls TLS path.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{
    ClientSessionMemoryCache, ClientSessionStore, ResolvesClientCert, Tls12ClientSessionValue,
    Tls13ClientSessionValue,
};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::StoresServerSessions;
use rustls::sign::CertifiedKey;
use rustls::{CipherSuite, DigitallySignedStruct, Error, NamedGroup, SignatureScheme};

use super::provider;
use super::verify::ServerVerifier;
use crate::pk::pem;

/// PEM block label used by `Openssl\Session::export()` / `import()`.
const PEM_LABEL: &str = "SSL SESSION PARAMETERS";
/// Distinct magic prefix inside our DER `SEQUENCE { OCTET STRING magic, OCTET STRING body }`
/// so it never collides with OpenSSL's `SSL_SESSION` ASN.1 (whose first child is `INTEGER`).
const DER_MAGIC: &[u8] = b"FERRIC_RTLS_SESS_V1";
/// Maximum number of live client sessions kept for in-process `export`/`import` round-trips.
const MAX_CLIENT_REGISTRY: usize = 64;

/// Callback invoked when a client or server connection produces a new resumable session.
pub type SessionNewCb = Arc<dyn Fn(Arc<RtlsSession>) + Send + Sync>;
/// Callback invoked when a server looks up an external session by its 32-byte ID.
pub type SessionGetCb = Arc<dyn Fn(&[u8]) -> Option<Arc<RtlsSession>> + Send + Sync>;
/// Callback returning the current PHP stream ID (0 when none).
pub type StreamIdFn = Arc<dyn Fn() -> u64 + Send + Sync>;

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn random_id() -> [u8; 32] {
    let mut id = [0u8; 32];
    let _ = getrandom::fill(&mut id);
    id
}

/// Delegating `ServerCertVerifier` whose `Arc` identity can be reused across
/// `ClientConfig`s so rustls's `ClientSessionCommon::compatible_config` accepts
/// sessions resumed via PHP's `session_data` context option, while still running
/// the resuming connection's own `ServerVerifier` on fallback full handshakes.
pub(crate) struct SlotVerifier {
    inner: Mutex<Arc<ServerVerifier>>,
}

impl fmt::Debug for SlotVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SlotVerifier").finish_non_exhaustive()
    }
}

impl SlotVerifier {
    pub(crate) fn new(v: Arc<ServerVerifier>) -> Self {
        Self {
            inner: Mutex::new(v),
        }
    }

    pub(crate) fn set(&self, v: Arc<ServerVerifier>) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = v;
        }
    }

    fn current(&self) -> Arc<ServerVerifier> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl ServerCertVerifier for SlotVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.current().verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        )
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.current().verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.current().verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.current().supported_verify_schemes()
    }
}

/// Delegating `ResolvesClientCert` whose `Arc` identity can be reused across
/// `ClientConfig`s for `session_data` resumption.
pub(crate) struct SlotClientCert {
    inner: Mutex<Option<Arc<CertifiedKey>>>,
}

impl fmt::Debug for SlotClientCert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SlotClientCert").finish_non_exhaustive()
    }
}

impl SlotClientCert {
    pub(crate) fn new(key: Option<Arc<CertifiedKey>>) -> Self {
        Self {
            inner: Mutex::new(key),
        }
    }

    pub(crate) fn set(&self, key: Option<Arc<CertifiedKey>>) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = key;
        }
    }
}

impl ResolvesClientCert for SlotClientCert {
    fn resolve(
        &self,
        _root_hint_subjects: &[&[u8]],
        _sigschemes: &[SignatureScheme],
    ) -> Option<Arc<CertifiedKey>> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn has_certs(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }
}

/// Resumption material carried inside an [`RtlsSession`].
pub(crate) enum SessionPayload {
    /// Encoded `rustls::msgs::persist::ServerSessionValue` bytes.
    Server(Vec<u8>),
    /// Live TLS 1.2 client session captured from `ClientSessionStore::set_tls12_session`.
    ClientTls12 {
        value: Tls12ClientSessionValue,
        verifier: Arc<SlotVerifier>,
        creds: Arc<SlotClientCert>,
    },
    /// Live TLS 1.3 client ticket captured from `ClientSessionStore::insert_tls13_ticket`.
    ClientTls13 {
        value: Arc<Mutex<Option<Tls13ClientSessionValue>>>,
        verifier: Arc<SlotVerifier>,
        creds: Arc<SlotClientCert>,
    },
    /// Client session metadata imported without a matching in-process handle.
    DetachedClient,
    /// Imported OpenSSL `SSL_SESSION` ASN.1 DER (pure-Rust decoded, preserving
    /// original DER bytes for lossless `export()` / `serialize()` round-trips).
    ImportedOpenSsl {
        der: Vec<u8>,
        raw_id: Vec<u8>,
    },
}

impl fmt::Debug for SessionPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Server(b) => write!(f, "Server({} bytes)", b.len()),
            Self::ClientTls12 { .. } => f.write_str("ClientTls12"),
            Self::ClientTls13 { .. } => f.write_str("ClientTls13"),
            Self::DetachedClient => f.write_str("DetachedClient"),
            Self::ImportedOpenSsl { der, .. } => write!(f, "ImportedOpenSsl({} bytes)", der.len()),
        }
    }
}

/// A TLS 1.2 or TLS 1.3 session captured by the rustls backend, exposed to PHP
/// through `Openssl\Session`.
#[derive(Debug)]
pub struct RtlsSession {
    id: [u8; 32],
    protocol_version: i32,
    cipher_name: Option<Vec<u8>>,
    timeout: i64,
    created_at: i64,
    has_ticket: bool,
    ticket_lifetime_hint: u64,
    max_early_data_size: u32,
    sid_ctx: Vec<u8>,
    pub(crate) payload: SessionPayload,
}

impl RtlsSession {
    /// Session identifier.
    #[must_use]
    pub fn id(&self) -> Vec<u8> {
        match &self.payload {
            SessionPayload::ImportedOpenSsl { raw_id, .. } => raw_id.clone(),
            _ => self.id.to_vec(),
        }
    }

    /// `SSL_SESSION_is_resumable`.
    #[must_use]
    pub fn is_resumable(&self) -> bool {
        match &self.payload {
            SessionPayload::Server(b) => !b.is_empty(),
            SessionPayload::ClientTls12 { .. } | SessionPayload::DetachedClient => true,
            SessionPayload::ClientTls13 { value, .. } => {
                value.lock().is_ok_and(|g| g.is_some())
            }
            SessionPayload::ImportedOpenSsl { raw_id, .. } => !raw_id.is_empty() || self.has_ticket,
        }
    }

    /// `SSL_SESSION_get_timeout`.
    #[must_use]
    pub fn timeout(&self) -> i64 {
        self.timeout
    }

    /// `SSL_SESSION_get_time`.
    #[must_use]
    pub fn time(&self) -> i64 {
        self.created_at
    }

    /// `SSL_SESSION_get_protocol_version` (`0x0303` or `0x0304`).
    #[must_use]
    pub fn protocol_version(&self) -> i32 {
        self.protocol_version
    }

    /// `SSL_CIPHER_get_name(SSL_SESSION_get0_cipher(s))`.
    #[must_use]
    pub fn cipher_name(&self) -> Option<Vec<u8>> {
        self.cipher_name.clone()
    }

    /// `SSL_SESSION_has_ticket`.
    #[must_use]
    pub fn has_ticket(&self) -> bool {
        self.has_ticket
    }

    /// `SSL_SESSION_get_ticket_lifetime_hint`.
    #[must_use]
    pub fn ticket_lifetime_hint(&self) -> u64 {
        self.ticket_lifetime_hint
    }

    /// Maximum TLS 1.3 early data size advertised by the server for this ticket.
    #[must_use]
    pub fn max_early_data_size(&self) -> u32 {
        self.max_early_data_size
    }

    /// Server session payload and `session_id_context`, when this is a server session.
    pub(crate) fn server_data(&self) -> Option<(&[u8], &[u8])> {
        match &self.payload {
            SessionPayload::Server(data) => Some((data.as_slice(), self.sid_ctx.as_slice())),
            _ => None,
        }
    }

    /// Shared `SlotVerifier` and `SlotClientCert` for a live client session.
    pub(crate) fn client_slots(&self) -> Option<(Arc<SlotVerifier>, Arc<SlotClientCert>)> {
        match &self.payload {
            SessionPayload::ClientTls12 {
                verifier, creds, ..
            }
            | SessionPayload::ClientTls13 {
                verifier, creds, ..
            } => Some((verifier.clone(), creds.clone())),
            _ => None,
        }
    }

    /// Encodes the session into ASN.1 DER (`SEQUENCE { OCTET STRING magic, OCTET STRING body }`),
    /// or returns the original DER for an imported OpenSSL `SSL_SESSION`.
    #[must_use]
    pub fn to_der(&self) -> Vec<u8> {
        if let SessionPayload::ImportedOpenSsl { der, .. } = &self.payload {
            return der.clone();
        }
        let mut body = Vec::with_capacity(96);
        let (kind, server_bytes): (u8, &[u8]) = match &self.payload {
            SessionPayload::Server(b) => (0, b.as_slice()),
            _ => (1, &[]),
        };
        body.push(kind);
        body.extend_from_slice(&self.id);
        let proto = u16::try_from(self.protocol_version).unwrap_or(0);
        body.extend_from_slice(&proto.to_be_bytes());
        let cipher = self.cipher_name.as_deref().unwrap_or(&[]);
        let clen = u16::try_from(cipher.len()).unwrap_or(0);
        body.extend_from_slice(&clen.to_be_bytes());
        body.extend_from_slice(&cipher[..usize::from(clen)]);
        body.extend_from_slice(&self.timeout.to_be_bytes());
        body.extend_from_slice(&self.created_at.to_be_bytes());
        body.push(u8::from(self.has_ticket));
        body.extend_from_slice(&self.ticket_lifetime_hint.to_be_bytes());
        body.extend_from_slice(&self.max_early_data_size.to_be_bytes());
        let slen = u16::try_from(self.sid_ctx.len()).unwrap_or(0);
        body.extend_from_slice(&slen.to_be_bytes());
        body.extend_from_slice(&self.sid_ctx[..usize::from(slen)]);
        let dlen = u32::try_from(server_bytes.len()).unwrap_or(0);
        body.extend_from_slice(&dlen.to_be_bytes());
        body.extend_from_slice(&server_bytes[..dlen as usize]);

        let mut inner = Vec::with_capacity(DER_MAGIC.len() + body.len() + 10);
        write_der_tlv(&mut inner, 0x04, DER_MAGIC);
        write_der_tlv(&mut inner, 0x04, &body);
        let mut out = Vec::with_capacity(inner.len() + 6);
        write_der_tlv(&mut out, 0x30, &inner);
        out
    }

    /// Decodes a DER-encoded [`RtlsSession`] (both Ferric's rustls format and
    /// OpenSSL's `SSL_SESSION` ASN.1 format).
    #[must_use]
    pub fn from_der(der: &[u8]) -> Option<Arc<Self>> {
        let (tag, inner, rest) = read_der_tlv(der)?;
        if tag != 0x30 || !rest.is_empty() {
            return None;
        }
        let (mtag, magic, rem) = read_der_tlv(inner)?;
        if mtag != 0x04 || magic != DER_MAGIC {
            return parse_openssl_session_der(der);
        }
        let (btag, body, rem2) = read_der_tlv(rem)?;
        if btag != 0x04 || !rem2.is_empty() {
            return None;
        }
        let mut cur = body;
        let kind = take_u8(&mut cur)?;
        let id_slice = take_slice(&mut cur, 32)?;
        let mut id = [0u8; 32];
        id.copy_from_slice(id_slice);
        let proto = i32::from(take_u16(&mut cur)?);
        let clen = usize::from(take_u16(&mut cur)?);
        let cipher = take_slice(&mut cur, clen)?;
        let cipher_name = (!cipher.is_empty()).then(|| cipher.to_vec());
        let timeout = take_i64(&mut cur)?;
        let created_at = take_i64(&mut cur)?;
        let has_ticket = take_u8(&mut cur)? != 0;
        let ticket_lifetime_hint = take_u64(&mut cur)?;
        let max_early_data_size = take_u32(&mut cur)?;
        let slen = usize::from(take_u16(&mut cur)?);
        let sid_ctx = take_slice(&mut cur, slen)?.to_vec();
        let dlen = usize::try_from(take_u32(&mut cur)?).ok()?;
        let server_bytes = take_slice(&mut cur, dlen)?;
        if !cur.is_empty() {
            return None;
        }
        if kind == 1 {
            if let Some(live) = lookup_client_session(&id) {
                return Some(live);
            }
            return Some(Arc::new(Self {
                id,
                protocol_version: proto,
                cipher_name,
                timeout,
                created_at,
                has_ticket,
                ticket_lifetime_hint,
                max_early_data_size,
                sid_ctx,
                payload: SessionPayload::DetachedClient,
            }));
        }
        if kind != 0 {
            return None;
        }
        Some(Arc::new(Self {
            id,
            protocol_version: proto,
            cipher_name,
            timeout,
            created_at,
            has_ticket,
            ticket_lifetime_hint,
            max_early_data_size,
            sid_ctx,
            payload: SessionPayload::Server(server_bytes.to_vec()),
        }))
    }

    /// Encodes the session as PEM (`-----BEGIN SSL SESSION PARAMETERS-----`).
    #[must_use]
    pub fn to_pem(&self) -> Vec<u8> {
        pem::write_block(PEM_LABEL, b"", &self.to_der())
    }

    /// Decodes a PEM-encoded [`RtlsSession`]; returns `None` for invalid PEM.
    #[must_use]
    pub fn from_pem(data: &[u8]) -> Option<Arc<Self>> {
        let mut lines = pem::Lines::new(data);
        while let Some(block) = pem::read_block(&mut lines) {
            if block.name == PEM_LABEL {
                return Self::from_der(&block.data);
            }
        }
        None
    }
}

/// Maps a 2-byte TLS cipher suite id to its OpenSSL cipher name.
fn openssl_cipher_name(id: u16) -> Option<&'static [u8]> {
    Some(match id {
        0x1301 => b"TLS_AES_128_GCM_SHA256",
        0x1302 => b"TLS_AES_256_GCM_SHA384",
        0x1303 => b"TLS_CHACHA20_POLY1305_SHA256",
        0xC02F => b"ECDHE-RSA-AES128-GCM-SHA256",
        0xC02B => b"ECDHE-ECDSA-AES128-GCM-SHA256",
        0xC030 => b"ECDHE-RSA-AES256-GCM-SHA384",
        0xC02C => b"ECDHE-ECDSA-AES256-GCM-SHA384",
        0xCCA8 => b"ECDHE-RSA-CHACHA20-POLY1305",
        0xCCA9 => b"ECDHE-ECDSA-CHACHA20-POLY1305",
        0x002F => b"AES128-SHA",
        0x0035 => b"AES256-SHA",
        0x003C => b"AES128-SHA256",
        0x003D => b"AES256-SHA256",
        0x009C => b"AES128-GCM-SHA256",
        0x009D => b"AES256-GCM-SHA384",
        0x00A8 => b"PSK-AES128-GCM-SHA256",
        0x00A9 => b"PSK-AES256-GCM-SHA384",
        _ => return None,
    })
}

fn read_asn1_int(bytes: &[u8]) -> Option<i64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let mut v: i64 = if bytes[0] & 0x80 != 0 { -1 } else { 0 };
    for &b in bytes {
        v = (v << 8) | i64::from(b);
    }
    Some(v)
}

/// Pure-Rust decoder for OpenSSL's `d2i_SSL_SESSION` ASN.1 DER format.
fn parse_openssl_session_der(der: &[u8]) -> Option<Arc<RtlsSession>> {
    let (tag, mut cur, trailing) = read_der_tlv(der)?;
    if tag != 0x30 || !trailing.is_empty() {
        return None;
    }
    // version INTEGER (must be 1)
    let (t, v, rest) = read_der_tlv(cur)?;
    if t != 0x02 || read_asn1_int(v)? != 1 {
        return None;
    }
    cur = rest;
    // sslVersion INTEGER
    let (t, v, rest) = read_der_tlv(cur)?;
    if t != 0x02 {
        return None;
    }
    let protocol_version = i32::try_from(read_asn1_int(v)?).ok()?;
    cur = rest;
    // cipher OCTET STRING (2 bytes for TLS, 3 bytes for SSLv2)
    let (t, cipher_bytes, rest) = read_der_tlv(cur)?;
    if t != 0x04 || cipher_bytes.len() < 2 {
        return None;
    }
    let cipher_id = u16::from_be_bytes([
        cipher_bytes[cipher_bytes.len() - 2],
        cipher_bytes[cipher_bytes.len() - 1],
    ]);
    let cipher_name = openssl_cipher_name(cipher_id).map(<[u8]>::to_vec);
    cur = rest;
    // session_id OCTET STRING
    let (t, sid, rest) = read_der_tlv(cur)?;
    if t != 0x04 {
        return None;
    }
    let raw_id = sid.to_vec();
    let mut id = [0u8; 32];
    let n = raw_id.len().min(32);
    id[..n].copy_from_slice(&raw_id[..n]);
    cur = rest;
    // master_key OCTET STRING
    let (t, _mk, mut cur) = read_der_tlv(cur)?;
    if t != 0x04 {
        return None;
    }
    let mut created_at = 0i64;
    let mut timeout = 300i64;
    let mut sid_ctx = Vec::new();
    let mut has_ticket = false;
    let mut ticket_lifetime_hint = 0u64;
    let mut max_early_data_size = 0u32;
    while !cur.is_empty() {
        let (ctag, inner, rest) = read_der_tlv(cur)?;
        cur = rest;
        if ctag & 0xE0 != 0xA0 {
            return None;
        }
        match ctag & 0x1F {
            1 => {
                let (it, iv, r) = read_der_tlv(inner)?;
                if it == 0x02 && r.is_empty() {
                    created_at = read_asn1_int(iv)?;
                }
            }
            2 => {
                let (it, iv, r) = read_der_tlv(inner)?;
                if it == 0x02 && r.is_empty() {
                    timeout = read_asn1_int(iv)?;
                }
            }
            4 => {
                let (it, iv, r) = read_der_tlv(inner)?;
                if it == 0x04 && r.is_empty() {
                    sid_ctx = iv.to_vec();
                }
            }
            9 => {
                let (it, iv, r) = read_der_tlv(inner)?;
                if it == 0x02 && r.is_empty() {
                    ticket_lifetime_hint = u64::try_from(read_asn1_int(iv)?).unwrap_or(0);
                }
            }
            10 => {
                let (it, iv, r) = read_der_tlv(inner)?;
                if it == 0x04 && r.is_empty() && !iv.is_empty() {
                    has_ticket = true;
                }
            }
            13 => {
                let (it, iv, r) = read_der_tlv(inner)?;
                if it == 0x02 && r.is_empty() {
                    max_early_data_size = u32::try_from(read_asn1_int(iv)?).unwrap_or(0);
                }
            }
            _ => {}
        }
    }
    Some(Arc::new(RtlsSession {
        id,
        protocol_version,
        cipher_name,
        timeout,
        created_at,
        has_ticket,
        ticket_lifetime_hint,
        max_early_data_size,
        sid_ctx,
        payload: SessionPayload::ImportedOpenSsl {
            der: der.to_vec(),
            raw_id,
        },
    }))
}

fn write_der_tlv(out: &mut Vec<u8>, tag: u8, data: &[u8]) {
    out.push(tag);
    let len = data.len();
    if len < 0x80 {
        #[allow(clippy::cast_possible_truncation)]
        out.push(len as u8);
    } else if len <= 0xff {
        out.push(0x81);
        #[allow(clippy::cast_possible_truncation)]
        out.push(len as u8);
    } else if len <= 0xffff {
        out.push(0x82);
        #[allow(clippy::cast_possible_truncation)]
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0x84);
        #[allow(clippy::cast_possible_truncation)]
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
    out.extend_from_slice(data);
}

fn read_der_tlv(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let &tag = input.first()?;
    let &first = input.get(1)?;
    let (len, header_len) = if first < 0x80 {
        (usize::from(first), 2)
    } else {
        let count = usize::from(first & 0x7f);
        if count == 0 || count > 4 {
            return None;
        }
        let len_bytes = input.get(2..2 + count)?;
        let mut len = 0usize;
        for &b in len_bytes {
            len = (len << 8) | usize::from(b);
        }
        (len, 2 + count)
    };
    let end = header_len.checked_add(len)?;
    let data = input.get(header_len..end)?;
    let rest = input.get(end..)?;
    Some((tag, data, rest))
}

fn take_slice<'a>(cur: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = cur.split_at_checked(n)?;
    *cur = tail;
    Some(head)
}

fn take_u8(cur: &mut &[u8]) -> Option<u8> {
    Some(take_slice(cur, 1)?[0])
}

fn take_u16(cur: &mut &[u8]) -> Option<u16> {
    let b = take_slice(cur, 2)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

fn take_u32(cur: &mut &[u8]) -> Option<u32> {
    let b = take_slice(cur, 4)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn take_u64(cur: &mut &[u8]) -> Option<u64> {
    let b = take_slice(cur, 8)?;
    Some(u64::from_be_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

fn take_i64(cur: &mut &[u8]) -> Option<i64> {
    let b = take_slice(cur, 8)?;
    Some(i64::from_be_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

/// Process-local bounded cache of live client sessions so `export()`/`import()`
/// and `serialize()`/`unserialize()` preserve rustls client resumption state.
struct ClientRegistry {
    order: VecDeque<[u8; 32]>,
    map: HashMap<[u8; 32], Arc<RtlsSession>>,
}

fn client_registry() -> &'static Mutex<ClientRegistry> {
    static REG: OnceLock<Mutex<ClientRegistry>> = OnceLock::new();
    REG.get_or_init(|| {
        Mutex::new(ClientRegistry {
            order: VecDeque::new(),
            map: HashMap::new(),
        })
    })
}

fn register_client_session(session: &Arc<RtlsSession>) {
    if let Ok(mut reg) = client_registry().lock() {
        if !reg.map.contains_key(&session.id) {
            if reg.order.len() >= MAX_CLIENT_REGISTRY {
                if let Some(old) = reg.order.pop_front() {
                    reg.map.remove(&old);
                }
            }
            reg.order.push_back(session.id);
        }
        reg.map.insert(session.id, session.clone());
    }
}

fn lookup_client_session(id: &[u8; 32]) -> Option<Arc<RtlsSession>> {
    client_registry()
        .lock()
        .ok()
        .and_then(|reg| reg.map.get(id).cloned())
}

/// Extracts the OpenSSL cipher name from a `Tls12ClientSessionValue`'s debug output.
fn tls12_cipher_name(value: &Tls12ClientSessionValue) -> Option<Vec<u8>> {
    let dbg = format!("{value:?}");
    let suites = [
        CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
        CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
        CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
        CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
        CipherSuite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256,
        CipherSuite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256,
    ];
    for suite in suites {
        let needle = format!("{suite:?}");
        if dbg.contains(&needle) {
            return provider::suite_info(suite).map(|(n, _)| n.as_bytes().to_vec());
        }
    }
    None
}

/// Parses `(protocol_version, cipher_name)` from rustls's encoded `ServerSessionValue`.
fn parse_server_session_meta(data: &[u8]) -> (i32, Option<Vec<u8>>) {
    let Some(&has_sni) = data.first() else {
        return (0, None);
    };
    let offset = if has_sni == 1 {
        let Some(&sni_len) = data.get(1) else {
            return (0, None);
        };
        2 + usize::from(sni_len)
    } else if has_sni == 0 {
        1
    } else {
        return (0, None);
    };
    let Some(hdr) = data.get(offset..offset + 4) else {
        return (0, None);
    };
    let ver = i32::from(u16::from_be_bytes([hdr[0], hdr[1]]));
    let suite_raw = u16::from_be_bytes([hdr[2], hdr[3]]);
    let cipher = provider::suite_info(CipherSuite::from(suite_raw))
        .map(|(name, _)| name.as_bytes().to_vec());
    (ver, cipher)
}

/// Client-side [`ClientSessionStore`] bridging rustls sessions to PHP's
/// `session_data` and `session_new_cb` context options.
pub(crate) struct ClientStore {
    fallback: ClientSessionMemoryCache,
    initial: Option<Arc<RtlsSession>>,
    on_new: Option<SessionNewCb>,
    verifier: Arc<SlotVerifier>,
    creds: Arc<SlotClientCert>,
    captured_tls13: Mutex<VecDeque<Arc<RtlsSession>>>,
}

impl fmt::Debug for ClientStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientStore").finish_non_exhaustive()
    }
}

impl ClientStore {
    pub(crate) fn new(
        initial: Option<Arc<RtlsSession>>,
        on_new: Option<SessionNewCb>,
        verifier: Arc<SlotVerifier>,
        creds: Arc<SlotClientCert>,
    ) -> Self {
        Self {
            fallback: ClientSessionMemoryCache::new(64),
            initial,
            on_new,
            verifier,
            creds,
            captured_tls13: Mutex::new(VecDeque::new()),
        }
    }
}

impl ClientSessionStore for ClientStore {
    fn set_kx_hint(&self, server_name: ServerName<'static>, group: NamedGroup) {
        self.fallback.set_kx_hint(server_name, group);
    }

    fn kx_hint(&self, server_name: &ServerName<'_>) -> Option<NamedGroup> {
        self.fallback.kx_hint(server_name)
    }

    fn set_tls12_session(
        &self,
        server_name: ServerName<'static>,
        value: Tls12ClientSessionValue,
    ) {
        self.fallback
            .set_tls12_session(server_name, value.clone());
        let cipher_name = tls12_cipher_name(&value);
        let session = Arc::new(RtlsSession {
            id: random_id(),
            protocol_version: 0x0303,
            cipher_name,
            timeout: 300,
            created_at: unix_now(),
            has_ticket: false,
            ticket_lifetime_hint: 0,
            max_early_data_size: 0,
            sid_ctx: Vec::new(),
            payload: SessionPayload::ClientTls12 {
                value,
                verifier: self.verifier.clone(),
                creds: self.creds.clone(),
            },
        });
        register_client_session(&session);
        if let Some(cb) = &self.on_new {
            cb(session);
        }
    }

    fn tls12_session(&self, server_name: &ServerName<'_>) -> Option<Tls12ClientSessionValue> {
        if let Some(init) = &self.initial {
            if let SessionPayload::ClientTls12 { value, .. } = &init.payload {
                return Some(value.clone());
            }
        }
        self.fallback.tls12_session(server_name)
    }

    fn remove_tls12_session(&self, server_name: &ServerName<'static>) {
        self.fallback.remove_tls12_session(server_name);
    }

    fn insert_tls13_ticket(
        &self,
        server_name: ServerName<'static>,
        value: Tls13ClientSessionValue,
    ) {
        let Some(cb) = &self.on_new else {
            self.fallback.insert_tls13_ticket(server_name, value);
            return;
        };
        let cipher_name =
            provider::suite_info(value.suite().common.suite).map(|(n, _)| n.as_bytes().to_vec());
        let max_early_data_size = value.max_early_data_size();
        let session = Arc::new(RtlsSession {
            id: random_id(),
            protocol_version: 0x0304,
            cipher_name,
            timeout: 7200,
            created_at: unix_now(),
            has_ticket: true,
            ticket_lifetime_hint: 86_400,
            max_early_data_size,
            sid_ctx: Vec::new(),
            payload: SessionPayload::ClientTls13 {
                value: Arc::new(Mutex::new(Some(value))),
                verifier: self.verifier.clone(),
                creds: self.creds.clone(),
            },
        });
        register_client_session(&session);
        if let Ok(mut q) = self.captured_tls13.lock() {
            if q.len() >= 16 {
                q.pop_front();
            }
            q.push_back(session.clone());
        }
        cb(session);
    }

    fn take_tls13_ticket(
        &self,
        server_name: &ServerName<'static>,
    ) -> Option<Tls13ClientSessionValue> {
        if let Some(init) = &self.initial {
            if let SessionPayload::ClientTls13 { value, .. } = &init.payload {
                return value.lock().ok().and_then(|mut g| g.take());
            }
            return None;
        }
        if let Some(t) = self.fallback.take_tls13_ticket(server_name) {
            return Some(t);
        }
        if let Ok(mut q) = self.captured_tls13.lock() {
            while let Some(sess) = q.pop_front() {
                if let SessionPayload::ClientTls13 { value, .. } = &sess.payload {
                    if let Some(t) = value.lock().ok().and_then(|mut g| g.take()) {
                        return Some(t);
                    }
                }
            }
        }
        None
    }
}

/// Server-side session caching configuration for [`super::ServerOptions`].
#[derive(Default)]
pub enum ServerCacheMode {
    /// Rustls default in-memory cache (`256` entries), not shared across accepts.
    #[default]
    Default,
    /// `session_cache => false`: no caching and no TLS 1.3 tickets.
    Disabled,
    /// Internal bounded cache with timeout and optional `session_new_cb`.
    Internal {
        cache_size: usize,
        timeout_secs: i64,
        sid_ctx: Vec<u8>,
        on_new: Option<SessionNewCb>,
        explicit_num_tickets: bool,
        stream_id: StreamIdFn,
    },
    /// External cache driven by PHP's `session_new_cb` + `session_get_cb`.
    External {
        timeout_secs: i64,
        sid_ctx: Vec<u8>,
        on_new: SessionNewCb,
        on_get: SessionGetCb,
        explicit_num_tickets: bool,
        stream_id: StreamIdFn,
    },
}

impl fmt::Debug for ServerCacheMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("ServerCacheMode::Default"),
            Self::Disabled => f.write_str("ServerCacheMode::Disabled"),
            Self::Internal {
                cache_size,
                timeout_secs,
                ..
            } => f
                .debug_struct("ServerCacheMode::Internal")
                .field("cache_size", cache_size)
                .field("timeout_secs", timeout_secs)
                .finish_non_exhaustive(),
            Self::External { timeout_secs, .. } => f
                .debug_struct("ServerCacheMode::External")
                .field("timeout_secs", timeout_secs)
                .finish_non_exhaustive(),
        }
    }
}

struct InternalEntry {
    data: Vec<u8>,
    created_at: i64,
}

struct InternalCache {
    capacity: usize,
    order: VecDeque<Vec<u8>>,
    map: HashMap<Vec<u8>, InternalEntry>,
}

impl InternalCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            order: VecDeque::new(),
            map: HashMap::new(),
        }
    }

    fn put(&mut self, key: Vec<u8>, data: Vec<u8>, created_at: i64) {
        if !self.map.contains_key(&key) {
            while self.order.len() >= self.capacity {
                if let Some(old) = self.order.pop_front() {
                    self.map.remove(&old);
                }
            }
            self.order.push_back(key.clone());
        }
        self.map.insert(key, InternalEntry { data, created_at });
    }

    fn get(&mut self, key: &[u8], timeout_secs: i64) -> Option<Vec<u8>> {
        let entry = self.map.get(key)?;
        if timeout_secs > 0 && unix_now().saturating_sub(entry.created_at) > timeout_secs {
            self.map.remove(key);
            return None;
        }
        Some(entry.data.clone())
    }

    fn take(&mut self, key: &[u8], timeout_secs: i64) -> Option<Vec<u8>> {
        let entry = self.map.remove(key)?;
        if timeout_secs > 0 && unix_now().saturating_sub(entry.created_at) > timeout_secs {
            return None;
        }
        Some(entry.data)
    }
}

/// Tracks streams that resumed a TLS 1.3 session so default ticket emission
/// matches OpenSSL's count (2 on full handshake, 1 on resumed handshake).
#[derive(Default)]
struct ResumeTicketTracker {
    resumed: HashSet<u64>,
    emitted_one: HashSet<u64>,
}

impl ResumeTicketTracker {
    fn mark_resumed(&mut self, sid: u64) {
        if sid == 0 {
            return;
        }
        if self.resumed.len() > 256 {
            self.resumed.clear();
            self.emitted_one.clear();
        }
        self.resumed.insert(sid);
        self.emitted_one.remove(&sid);
    }

    /// Returns `false` if this is a second ticket on a resumed TLS 1.3 handshake
    /// where `num_tickets` was not explicitly configured.
    fn allow_put(&mut self, sid: u64, proto: i32, explicit_num_tickets: bool) -> bool {
        if explicit_num_tickets || proto != 0x0304 || sid == 0 {
            return true;
        }
        if !self.resumed.contains(&sid) {
            return true;
        }
        if self.emitted_one.insert(sid) {
            true
        } else {
            self.resumed.remove(&sid);
            self.emitted_one.remove(&sid);
            false
        }
    }
}

/// Custom [`StoresServerSessions`] for [`ServerCacheMode::Internal`] and
/// [`ServerCacheMode::External`].
pub(crate) struct ServerStore {
    kind: ServerStoreKind,
    timeout_secs: i64,
    sid_ctx: Vec<u8>,
    explicit_num_tickets: bool,
    stream_id: StreamIdFn,
    tracker: Mutex<ResumeTicketTracker>,
}

enum ServerStoreKind {
    Internal {
        cache: Mutex<InternalCache>,
        on_new: Option<SessionNewCb>,
    },
    External {
        on_new: SessionNewCb,
        on_get: SessionGetCb,
    },
}

impl fmt::Debug for ServerStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerStore").finish_non_exhaustive()
    }
}

impl ServerStore {
    pub(crate) fn internal(
        cache_size: usize,
        timeout_secs: i64,
        sid_ctx: Vec<u8>,
        on_new: Option<SessionNewCb>,
        explicit_num_tickets: bool,
        stream_id: StreamIdFn,
    ) -> Self {
        Self {
            kind: ServerStoreKind::Internal {
                cache: Mutex::new(InternalCache::new(cache_size)),
                on_new,
            },
            timeout_secs,
            sid_ctx,
            explicit_num_tickets,
            stream_id,
            tracker: Mutex::new(ResumeTicketTracker::default()),
        }
    }

    pub(crate) fn external(
        timeout_secs: i64,
        sid_ctx: Vec<u8>,
        on_new: SessionNewCb,
        on_get: SessionGetCb,
        explicit_num_tickets: bool,
        stream_id: StreamIdFn,
    ) -> Self {
        Self {
            kind: ServerStoreKind::External { on_new, on_get },
            timeout_secs,
            sid_ctx,
            explicit_num_tickets,
            stream_id,
            tracker: Mutex::new(ResumeTicketTracker::default()),
        }
    }

    fn make_session(&self, key: &[u8], value: Vec<u8>, created_at: i64) -> Arc<RtlsSession> {
        let (protocol_version, cipher_name) = parse_server_session_meta(&value);
        let mut id = [0u8; 32];
        let copy_len = key.len().min(32);
        id[..copy_len].copy_from_slice(&key[..copy_len]);
        let has_ticket = protocol_version == 0x0304;
        Arc::new(RtlsSession {
            id,
            protocol_version,
            cipher_name,
            timeout: self.timeout_secs,
            created_at,
            has_ticket,
            ticket_lifetime_hint: if has_ticket { 86_400 } else { 0 },
            max_early_data_size: 0,
            sid_ctx: self.sid_ctx.clone(),
            payload: SessionPayload::Server(value),
        })
    }

    fn external_lookup(&self, on_get: &SessionGetCb, key: &[u8]) -> Option<Vec<u8>> {
        let session = on_get(key)?;
        let (data, sess_sid_ctx) = session.server_data()?;
        if !self.sid_ctx.is_empty() && !sess_sid_ctx.is_empty() && self.sid_ctx != sess_sid_ctx {
            return None;
        }
        if self.timeout_secs > 0
            && unix_now().saturating_sub(session.time()) > self.timeout_secs
        {
            return None;
        }
        Some(data.to_vec())
    }
}

impl StoresServerSessions for ServerStore {
    fn put(&self, key: Vec<u8>, value: Vec<u8>) -> bool {
        let (proto, _) = parse_server_session_meta(&value);
        let sid = (self.stream_id)();
        if let Ok(mut tr) = self.tracker.lock() {
            if !tr.allow_put(sid, proto, self.explicit_num_tickets) {
                return false;
            }
        }
        let now = unix_now();
        match &self.kind {
            ServerStoreKind::Internal { cache, on_new } => {
                if let Ok(mut c) = cache.lock() {
                    c.put(key.clone(), value.clone(), now);
                }
                if let Some(cb) = on_new {
                    cb(self.make_session(&key, value, now));
                }
                true
            }
            ServerStoreKind::External { on_new, .. } => {
                on_new(self.make_session(&key, value, now));
                true
            }
        }
    }

    fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        match &self.kind {
            ServerStoreKind::Internal { cache, .. } => {
                cache.lock().ok()?.get(key, self.timeout_secs)
            }
            ServerStoreKind::External { on_get, .. } => self.external_lookup(on_get, key),
        }
    }

    fn take(&self, key: &[u8]) -> Option<Vec<u8>> {
        let res = match &self.kind {
            ServerStoreKind::Internal { cache, .. } => {
                cache.lock().ok()?.take(key, self.timeout_secs)
            }
            ServerStoreKind::External { on_get, .. } => self.external_lookup(on_get, key),
        };
        if res.is_some() {
            if let Ok(mut tr) = self.tracker.lock() {
                tr.mark_resumed((self.stream_id)());
            }
        }
        res
    }

    fn can_cache(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn der_and_pem_round_trip() {
        let s = Arc::new(RtlsSession {
            id: [0xAB; 32],
            protocol_version: 0x0304,
            cipher_name: Some(b"TLS_AES_256_GCM_SHA384".to_vec()),
            timeout: 300,
            created_at: 1_700_000_000,
            has_ticket: true,
            ticket_lifetime_hint: 86_400,
            max_early_data_size: 16_384,
            sid_ctx: b"test-ctx".to_vec(),
            payload: SessionPayload::Server(vec![0, 3, 4, 0x13, 0x02, 1, 2, 3]),
        });
        let pem = s.to_pem();
        let text = String::from_utf8(pem.clone()).unwrap();
        assert!(text.starts_with("-----BEGIN SSL SESSION PARAMETERS-----\n"));
        assert!(text.ends_with("-----END SSL SESSION PARAMETERS-----\n"));
        let s2 = RtlsSession::from_pem(&pem).expect("pem");
        assert_eq!(s2.id(), vec![0xAB; 32]);
        assert_eq!(s2.protocol_version(), 0x0304);
        assert_eq!(s2.cipher_name().as_deref(), Some(&b"TLS_AES_256_GCM_SHA384"[..]));
        assert_eq!(s2.timeout(), 300);
        assert_eq!(s2.time(), 1_700_000_000);
        assert!(s2.has_ticket());
        assert_eq!(s2.ticket_lifetime_hint(), 86_400);
        assert_eq!(s2.max_early_data_size(), 16_384);
        assert_eq!(s2.server_data(), Some((&[0, 3, 4, 0x13, 0x02, 1, 2, 3][..], &b"test-ctx"[..])));
        let der = s.to_der();
        let s3 = RtlsSession::from_der(&der).expect("der");
        assert_eq!(s3.to_der(), der);
        assert!(RtlsSession::from_pem(b"invalid").is_none());
        assert!(RtlsSession::from_der(b"invalid").is_none());
    }

    #[test]
    fn imports_openssl_session_pem_without_libssl() {
        const SAMPLE: &[u8] = include_bytes!("../ffi/testdata/session_tls12.pem");
        let s = RtlsSession::from_pem(SAMPLE).expect("openssl pem");
        assert_eq!(s.to_pem(), SAMPLE);
        assert_eq!(s.protocol_version(), 0x0303);
        assert_eq!(
            s.cipher_name().as_deref(),
            Some(&b"ECDHE-RSA-AES256-GCM-SHA384"[..])
        );
        assert_eq!(s.timeout(), 7200);
        assert_eq!(s.time(), 1_798_257_468);
        assert!(s.is_resumable());
        assert!(s.has_ticket());
        assert_eq!(s.ticket_lifetime_hint(), 7200);
        assert_eq!(s.id().len(), 32);
    }
}
