// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! TLS connections on rustls, with the crypto of this crate
//! ([`provider`]) and libcrypto's certificate verification as ported in
//! [`crate::cert::vfy`] ([`verify`]), behind the calls `xp_ssl.c` makes on
//! an `SSL`: [`Stream::connect`], [`Stream::read`], [`Stream::write`],
//! [`Stream::shutdown`], each failing with the `SSL_get_error` code and
//! the OpenSSL error codes libssl would have queued.
//!
//! [`ENABLED`] is the one switch: on unless the `libssl-tls` feature is
//! (TODO.md row 15). The module is built and tested either way. A [`Stream`] is a
//! client ([`ClientCtx`]) or a server ([`ServerCtx`], with one
//! certificate, requesting none of the client); [`Blocking`] is the client
//! over a blocking transport, for ext/ftp and mysqlnd.
//!
//! What this does not do, its callers ignore (TODO.md row 15 lists it):
//! client certificates, SNI certificates of a server, sessions and PSK,
//! early data, cipher strings, security levels, renegotiation, and TLS
//! 1.0/1.1, whose handshake fails as libssl's does at security level 2
//! (`SSL_R_NO_PROTOCOLS_AVAILABLE`).

pub mod legacy;
pub mod provider;
pub mod psk;
pub mod session;
pub mod verify;

#[cfg(test)]
mod tests;

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

use rustls::client::Resumption;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::server::{NoServerSessionStorage, ResolvesServerCert, ServerSessionMemoryCache};
use rustls::sign::CertifiedKey;
use rustls::{
    ClientConfig, ClientConnection, Connection, InvalidMessage, PeerMisbehaved, ServerConfig,
    ServerConnection,
};

pub use psk::{PskClientCb, PskSecret, PskServerCb};
pub use session::{RtlsSession, ServerCacheMode, SessionGetCb, SessionNewCb, StreamIdFn};
pub use verify::{Trust, TrustStore, VerifySettings};

/// Whether TLS clients and servers run on rustls: unless the `libssl-tls`
/// feature is on.
pub const ENABLED: bool = cfg!(not(feature = "libssl-tls"));

/// `SSL_ERROR_*`, as `SSL_get_error` reports a failed call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// `SSL_ERROR_SSL`: the error queue says why.
    Ssl = 1,
    /// `SSL_ERROR_WANT_READ`.
    WantRead = 2,
    /// `SSL_ERROR_WANT_WRITE`.
    WantWrite = 3,
    /// `SSL_ERROR_SYSCALL`: a socket error, or EOF with an empty queue.
    Syscall = 5,
    /// `SSL_ERROR_ZERO_RETURN`: the peer closed the connection.
    ZeroReturn = 6,
    /// Client-initiated TLS 1.2 renegotiation record received after handshake.
    Renegotiation = 7,
}

/// A failed call.
#[derive(Debug)]
pub struct Error {
    /// `SSL_get_error`.
    pub code: Code,
    /// The socket error of [`Code::Syscall`].
    pub io: Option<io::Error>,
    /// The packed codes libssl would have queued, oldest first.
    pub errors: Vec<u64>,
}

impl Error {
    fn code(code: Code) -> Error {
        Error {
            code,
            io: None,
            errors: Vec::new(),
        }
    }

    fn io(e: io::Error) -> Error {
        Error {
            code: Code::Syscall,
            io: Some(e),
            errors: Vec::new(),
        }
    }

    /// `ERR_error_string_n` of each queued code.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        self.errors
            .iter()
            .map(|&e| crate::errstr::error_string_n(e))
            .collect()
    }
}

/// `ERR_PACK(ERR_LIB_SSL, 0, reason)`.
const fn ssl_err(reason: u64) -> u64 {
    0x0A00_0000 | reason
}

/// `SSL_R_*` reasons.
mod reason {
    pub const BAD_SIGNATURE: u64 = 123;
    pub const CERTIFICATE_VERIFY_FAILED: u64 = 134;
    pub const DATA_LENGTH_TOO_LONG: u64 = 146;
    pub const LENGTH_MISMATCH: u64 = 159;
    pub const NO_SUITABLE_KEY_SHARE: u64 = 101;
    pub const BAD_KEY_SHARE: u64 = 108;
    pub const UNEXPECTED_MESSAGE: u64 = 244;
    pub const UNEXPECTED_RECORD: u64 = 245;
    pub const WRONG_CIPHER_RETURNED: u64 = 261;
    pub const WRONG_VERSION_NUMBER: u64 = 267;
    pub const UNSUPPORTED_PROTOCOL: u64 = 258;
    pub const DECRYPTION_FAILED_OR_BAD_RECORD_MAC: u64 = 281;
    pub const NO_PROTOCOLS_AVAILABLE: u64 = 191;
    pub const WRONG_SIGNATURE_TYPE: u64 = 370;
    /// `SSL_AD_REASON_OFFSET`: a received alert's reason is this plus its
    /// description.
    pub const ALERT_OFFSET: u64 = 1000;
}

/// The error libssl queues where rustls fails with `e`: the reason
/// `SSLfatal` raises for the same fault, or for a received alert
/// `SSL_R_SSLV3_ALERT_*`/`SSL_R_TLSV1_ALERT_*`.
fn queued(e: &rustls::Error, verify_failed: bool) -> u64 {
    use rustls::Error as E;
    let r = match e {
        E::AlertReceived(a) => reason::ALERT_OFFSET + u64::from(u8::from(*a)),
        E::InvalidCertificate(_) if verify_failed => reason::CERTIFICATE_VERIFY_FAILED,
        E::InvalidCertificate(_) => reason::BAD_SIGNATURE,
        E::InvalidMessage(
            InvalidMessage::InvalidContentType | InvalidMessage::UnknownProtocolVersion,
        ) => reason::WRONG_VERSION_NUMBER,
        E::InvalidMessage(InvalidMessage::MessageTooLarge) | E::PeerSentOversizedRecord => {
            reason::DATA_LENGTH_TOO_LONG
        }
        E::InvalidMessage(_) => reason::LENGTH_MISMATCH,
        E::DecryptError => reason::DECRYPTION_FAILED_OR_BAD_RECORD_MAC,
        E::InappropriateMessage { .. } => reason::UNEXPECTED_RECORD,
        E::PeerIncompatible(_) => reason::UNSUPPORTED_PROTOCOL,
        E::PeerMisbehaved(m) => match m {
            PeerMisbehaved::SelectedUnofferedCipherSuite => reason::WRONG_CIPHER_RETURNED,
            PeerMisbehaved::InvalidKeyShare => reason::BAD_KEY_SHARE,
            PeerMisbehaved::WrongGroupForKeyShare => reason::NO_SUITABLE_KEY_SHARE,
            PeerMisbehaved::SignedHandshakeWithUnadvertisedSigScheme => {
                reason::WRONG_SIGNATURE_TYPE
            }
            _ => reason::UNEXPECTED_MESSAGE,
        },
        _ => reason::UNEXPECTED_MESSAGE,
    };
    ssl_err(r)
}

/// What a client context needs beyond the defaults.
#[derive(Default)]
pub struct ClientOptions {
    /// The ALPN protocols, in order.
    pub alpn: Vec<Vec<u8>>,
    /// Peer verification (`verify_peer`) and its store; `None` verifies
    /// nothing.
    pub verify: Option<(VerifySettings, TrustStore)>,
    /// Client certificate chain (DER, leaf first) and PKCS#8 private key
    /// for mTLS (`local_cert` / `local_pk`).
    pub cert: Option<(Vec<Vec<u8>>, Vec<u8>)>,
    /// TLS 1.0 may be negotiated (`security_level < 2`).
    pub tls10: bool,
    /// TLS 1.1 may be negotiated (`security_level < 2`).
    pub tls11: bool,
    /// TLS 1.2 may be negotiated.
    pub tls12: bool,
    /// TLS 1.3 may be negotiated.
    pub tls13: bool,
    /// Explicit session to resume (`session_data`).
    pub session_data: Option<Arc<RtlsSession>>,
    /// Callback invoked when the connection establishes a new resumable session (`session_new_cb`).
    pub on_new_session: Option<SessionNewCb>,
    /// Enable TLS 1.3 early data (0-RTT) when resuming a session that permits it (`early_data`).
    pub enable_early_data: bool,
    /// Client external PSK callback (`psk_client_cb`).
    pub psk_client: Option<PskClientCb>,
}

impl std::fmt::Debug for ClientOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientOptions")
            .field("alpn", &self.alpn)
            .field("tls10", &self.tls10)
            .field("tls11", &self.tls11)
            .field("tls12", &self.tls12)
            .field("tls13", &self.tls13)
            .field("has_session_data", &self.session_data.is_some())
            .field("has_on_new_session", &self.on_new_session.is_some())
            .field("enable_early_data", &self.enable_early_data)
            .field("has_psk_client", &self.psk_client.is_some())
            .finish_non_exhaustive()
    }
}

/// A client TLS context (`SSL_CTX`): the configuration and the trust
/// store its connections verify with.
pub struct ClientCtx {
    config: Arc<ClientConfig>,
    verifier: Arc<verify::ServerVerifier>,
    /// The error every handshake fails with: no protocol version left.
    refuse: Option<u64>,
    psk_client: Option<PskClientCb>,
    tls10: bool,
    tls11: bool,
    tls12: bool,
    tls13: bool,
    alpn: Vec<Vec<u8>>,
    legacy_cert: Option<(Vec<Vec<u8>>, Vec<u8>)>,
}

impl std::fmt::Debug for ClientCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientCtx").finish_non_exhaustive()
    }
}

/// Whether rustls sends `name` as SNI as libssl does: a DNS name rustls
/// accepts, without the trailing dot rustls removes. libssl also sends an
/// IP literal, which rustls never does.
#[must_use]
pub fn sends_sni(name: &str) -> bool {
    !name.ends_with('.') && matches!(ServerName::try_from(name), Ok(ServerName::DnsName(_)))
}

fn make_certified_key(chain: Vec<Vec<u8>>, pkcs8: &[u8]) -> Option<Arc<CertifiedKey>> {
    let k = provider::SignKey::new(pkcs8)?;
    let chain = chain.into_iter().map(CertificateDer::from).collect();
    Some(Arc::new(CertifiedKey::new(chain, Arc::new(k))))
}

impl ClientCtx {
    /// The context of `opts`. With no protocol version left, every
    /// handshake fails as libssl's does (`ssl_get_min_max_version`).
    #[must_use]
    pub fn new(opts: ClientOptions) -> Option<ClientCtx> {
        let (versions, refuse) = versions(opts.tls10, opts.tls11, opts.tls12, opts.tls13);
        let verifier = Arc::new(verify::ServerVerifier::new(opts.verify));
        let legacy_cert = if opts.tls10 || opts.tls11 {
            opts.cert.clone()
        } else {
            None
        };
        let client_key = opts
            .cert
            .and_then(|(chain, pkcs8)| make_certified_key(chain, &pkcs8));
        let (slot_verifier, slot_creds) = match opts
            .session_data
            .as_deref()
            .and_then(RtlsSession::client_slots)
        {
            Some((sv, sc)) => {
                sv.set(verifier.clone());
                sc.set(client_key);
                (sv, sc)
            }
            None => (
                Arc::new(session::SlotVerifier::new(verifier.clone())),
                Arc::new(session::SlotClientCert::new(client_key)),
            ),
        };
        let mut config = ClientConfig::builder_with_provider(Arc::new(provider::provider()))
            .with_protocol_versions(&versions)
            .ok()?
            .dangerous()
            .with_custom_certificate_verifier(slot_verifier.clone())
            .with_client_cert_resolver(slot_creds.clone());
        config.alpn_protocols.clone_from(&opts.alpn);
        config.enable_early_data = opts.enable_early_data;
        let store = Arc::new(session::ClientStore::new(
            opts.session_data,
            opts.on_new_session,
            slot_verifier,
            slot_creds,
        ));
        config.resumption = Resumption::store(store);
        Some(ClientCtx {
            config: Arc::new(config),
            verifier,
            refuse,
            psk_client: opts.psk_client,
            tls10: opts.tls10,
            tls11: opts.tls11,
            tls12: opts.tls12,
            tls13: opts.tls13,
            alpn: opts.alpn,
            legacy_cert,
        })
    }

    fn refused(&self) -> Option<Error> {
        self.refuse.map(|e| Error {
            code: Code::Ssl,
            io: None,
            errors: vec![e],
        })
    }
}

/// The protocol versions of a context, and the error every handshake
/// fails with when none is left (`ssl_get_min_max_version`).
fn versions(
    tls10: bool,
    tls11: bool,
    tls12: bool,
    tls13: bool,
) -> (Vec<&'static rustls::SupportedProtocolVersion>, Option<u64>) {
    let mut v: Vec<&'static rustls::SupportedProtocolVersion> = Vec::new();
    if tls13 {
        v.push(&rustls::version::TLS13);
    }
    if tls12 {
        v.push(&rustls::version::TLS12);
    }
    if v.is_empty() {
        let refuse = (!tls10 && !tls11).then_some(ssl_err(reason::NO_PROTOCOLS_AVAILABLE));
        return (vec![&rustls::version::TLS13], refuse);
    }
    (v, None)
}

/// The name rustls connects to: peers are verified here, not by name, so
/// the name only decides the SNI extension, and a name that is not a DNS
/// name sends none.
fn server_name(sni: Option<&str>) -> ServerName<'static> {
    sni.and_then(|n| ServerName::try_from(n.to_owned()).ok())
        .unwrap_or(ServerName::IpAddress(
            std::net::Ipv4Addr::UNSPECIFIED.into(),
        ))
}

/// Peer verifier attached to a [`Stream`] (server verifier for a client
/// connection, client verifier for a server connection with mTLS enabled).
enum PeerVerifier {
    Server(Arc<verify::ServerVerifier>),
    Client(Arc<verify::ClientVerifier>),
}

impl PeerVerifier {
    fn take_failure(&self) -> bool {
        match self {
            PeerVerifier::Server(v) => v.take_failure(),
            PeerVerifier::Client(v) => v.take_failure(),
        }
    }

    fn last_chain(&self) -> Vec<Vec<u8>> {
        match self {
            PeerVerifier::Server(v) => v.last_chain(),
            PeerVerifier::Client(v) => v.last_chain(),
        }
    }

    fn result(&self) -> i32 {
        match self {
            PeerVerifier::Server(v) => v.result(),
            PeerVerifier::Client(v) => v.result(),
        }
    }
}

/// Underlying TLS engine of a [`Stream`].
enum ConnKind {
    Rustls(Connection),
    Psk(Box<psk::PskConn>),
    Legacy(Box<legacy::LegacyConn>),
}

impl ConnKind {
    fn is_handshaking(&self) -> bool {
        match self {
            ConnKind::Rustls(c) => c.is_handshaking(),
            ConnKind::Psk(p) => p.is_handshaking(),
            ConnKind::Legacy(l) => l.is_handshaking(),
        }
    }
}

/// A TLS connection over a non-blocking socket (`SSL` with its socket BIO).
pub struct Stream {
    conn: ConnKind,
    sock: TcpStream,
    /// The peer certificate verifier for this connection.
    verifier: Option<PeerVerifier>,
    /// Bytes of the buffer of a `write` that wanted to write which rustls
    /// took: the retry (with the same buffer, as `SSL_write` wants) goes
    /// on from there.
    unsent: Option<usize>,
    /// The fatal error, reported again by every later call.
    failed: Option<(Code, Vec<u64>)>,
    /// `SSL_shutdown` was called.
    shut: bool,
    /// Server configured with `max_early_data_size > 0`.
    early_data_enabled: bool,
    /// Client actually offered TLS 1.3 early data during the handshake.
    early_attempted: bool,
    /// Server or client saw TLS 1.3 early data accepted.
    early_accepted: bool,
    /// Plaintext bytes of client `early_data` already submitted to rustls.
    early_offset: usize,
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stream")
            .field("handshaking", &self.conn.is_handshaking())
            .finish_non_exhaustive()
    }
}

impl Stream {
    /// `SSL_new` + `SSL_set_fd` + `SSL_set_tlsext_host_name(sni)` +
    /// `SSL_set_connect_state`.
    ///
    /// # Errors
    ///
    /// The socket back when rustls refuses the connection.
    pub fn client(
        ctx: &ClientCtx,
        sni: Option<&str>,
        sock: TcpStream,
    ) -> Result<Stream, TcpStream> {
        if let Some(cb) = &ctx.psk_client {
            return Ok(Stream {
                conn: ConnKind::Psk(Box::new(psk::PskConn::client(
                    cb.clone(),
                    ctx.tls12,
                    ctx.tls13,
                ))),
                sock,
                verifier: None,
                unsent: None,
                failed: ctx.refused().map(|e| (e.code, e.errors)),
                shut: false,
                early_data_enabled: false,
                early_attempted: false,
                early_accepted: false,
                early_offset: 0,
            });
        }
        if ctx.tls10 || ctx.tls11 {
            return Ok(Stream {
                conn: ConnKind::Legacy(Box::new(legacy::LegacyConn::client(
                    legacy::LegacyClientInit {
                        tls10: ctx.tls10,
                        tls11: ctx.tls11,
                        tls12: ctx.tls12,
                        tls13: ctx.tls13,
                        sni: sni.map(str::to_string),
                        alpn: ctx.alpn.clone(),
                        verifier: ctx.verifier.clone(),
                        cert: ctx.legacy_cert.clone(),
                    },
                ))),
                sock,
                verifier: Some(PeerVerifier::Server(ctx.verifier.clone())),
                unsent: None,
                failed: ctx.refused().map(|e| (e.code, e.errors)),
                shut: false,
                early_data_enabled: false,
                early_attempted: false,
                early_accepted: false,
                early_offset: 0,
            });
        }
        match ClientConnection::new(ctx.config.clone(), server_name(sni)) {
            Ok(conn) => Ok(Stream {
                conn: ConnKind::Rustls(Connection::Client(conn)),
                sock,
                verifier: Some(PeerVerifier::Server(ctx.verifier.clone())),
                unsent: None,
                failed: ctx.refused().map(|e| (e.code, e.errors)),
                shut: false,
                early_data_enabled: false,
                early_attempted: false,
                early_accepted: false,
                early_offset: 0,
            }),
            Err(_) => Err(sock),
        }
    }

    /// `SSL_new` + `SSL_set_fd` + `SSL_set_accept_state`.
    ///
    /// # Errors
    ///
    /// The socket back when rustls refuses the connection.
    pub fn server(ctx: &ServerCtx, sock: TcpStream) -> Result<Stream, TcpStream> {
        if let Some(cb) = &ctx.psk_server {
            return Ok(Stream {
                conn: ConnKind::Psk(Box::new(psk::PskConn::server(
                    cb.clone(),
                    ctx.tls12,
                    ctx.tls13,
                ))),
                sock,
                verifier: None,
                unsent: None,
                failed: ctx.refuse.map(|e| (Code::Ssl, vec![e])),
                shut: false,
                early_data_enabled: false,
                early_attempted: false,
                early_accepted: false,
                early_offset: 0,
            });
        }
        if ctx.tls10 || ctx.tls11 {
            return Ok(Stream {
                conn: ConnKind::Legacy(Box::new(legacy::LegacyConn::server(
                    legacy::LegacyServerInit {
                        tls10: ctx.tls10,
                        tls11: ctx.tls11,
                        tls12: ctx.tls12,
                        tls13: ctx.tls13,
                        alpn: ctx.alpn.clone(),
                        default_cert: ctx.legacy_default_cert.clone(),
                        sni_certs: ctx.legacy_sni_certs.clone(),
                        rustls_config: ctx.config.clone(),
                    },
                ))),
                sock,
                verifier: ctx.verifier.clone().map(PeerVerifier::Client),
                unsent: None,
                failed: ctx.refuse.map(|e| (Code::Ssl, vec![e])),
                shut: false,
                early_data_enabled: ctx.early_data_enabled,
                early_attempted: false,
                early_accepted: false,
                early_offset: 0,
            });
        }
        match ServerConnection::new(ctx.config.clone()) {
            Ok(conn) => Ok(Stream {
                conn: ConnKind::Rustls(Connection::Server(conn)),
                sock,
                verifier: ctx.verifier.clone().map(PeerVerifier::Client),
                unsent: None,
                failed: ctx.refuse.map(|e| (Code::Ssl, vec![e])),
                shut: false,
                early_data_enabled: ctx.early_data_enabled,
                early_attempted: false,
                early_accepted: false,
                early_offset: 0,
            }),
            Err(_) => Err(sock),
        }
    }

    /// The socket.
    #[must_use]
    pub fn get_ref(&self) -> &TcpStream {
        &self.sock
    }

    /// The socket.
    pub fn get_mut(&mut self) -> &mut TcpStream {
        &mut self.sock
    }

    fn fail(&mut self, e: &rustls::Error) -> Error {
        let verify_failed = self.verifier.as_ref().is_some_and(PeerVerifier::take_failure);
        let errors = vec![queued(e, verify_failed)];
        // The alert rustls queued goes out before the call returns, as
        // libssl's does.
        let _ = self.flush();
        self.failed = Some((Code::Ssl, errors.clone()));
        Error {
            code: Code::Ssl,
            io: None,
            errors,
        }
    }

    fn failed(&self) -> Option<Error> {
        self.failed.as_ref().map(|(c, e)| Error {
            code: *c,
            io: None,
            errors: e.clone(),
        })
    }

    /// Sends what rustls has queued; `Ok(false)` when the socket would
    /// block first.
    fn flush(&mut self) -> io::Result<bool> {
        let ConnKind::Rustls(conn) = &mut self.conn else {
            return Ok(true);
        };
        while conn.wants_write() {
            match conn.write_tls(&mut self.sock) {
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }

    /// Reads one batch of records and processes them: `Ok(false)` at EOF.
    fn fill(&mut self) -> Result<bool, Error> {
        let ConnKind::Rustls(conn) = &mut self.conn else {
            return Ok(false);
        };
        let is_tls12_server_traffic = !conn.is_handshaking()
            && matches!(conn, Connection::Server(_))
            && conn.protocol_version() == Some(rustls::ProtocolVersion::TLSv1_2);
        let saw_handshake_record = if is_tls12_server_traffic {
            let mut b = [0u8; 1];
            matches!(self.sock.peek(&mut b), Ok(1) if b[0] == 0x16)
        } else {
            false
        };
        loop {
            match conn.read_tls(&mut self.sock) {
                Ok(0) => return Ok(false),
                Ok(_) => break,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    return Err(Error::code(Code::WantRead))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(Error::io(e)),
            }
        }
        let had_write = conn.wants_write();
        if let Err(e) = conn.process_new_packets() {
            if is_tls12_server_traffic
                && (saw_handshake_record
                    || matches!(
                        &e,
                        rustls::Error::InappropriateMessage {
                            got_type: rustls::ContentType::Handshake,
                            ..
                        }
                    ))
            {
                let _ = self.flush();
                self.failed = Some((Code::ZeroReturn, Vec::new()));
                return Err(Error::code(Code::Renegotiation));
            }
            return Err(self.fail(&e));
        }
        if saw_handshake_record && !had_write && conn.wants_write() {
            return Err(Error::code(Code::Renegotiation));
        }
        Ok(true)
    }

    /// `SSL_connect` or `SSL_accept` (the handshake part of
    /// `SSL_do_handshake`).
    ///
    /// # Errors
    ///
    /// As `SSL_get_error` reports it.
    pub fn connect(&mut self) -> Result<(), Error> {
        self.connect_with_early_data(None, None)
    }

    /// Handshake with optional client TLS 1.3 early data payload (`early_send`)
    /// and server early data callback (`on_early_data`).
    ///
    /// # Errors
    ///
    /// As `SSL_get_error` reports it.
    pub fn connect_with_early_data(
        &mut self,
        early_send: Option<&[u8]>,
        mut on_early_data: Option<&mut dyn FnMut(&[u8])>,
    ) -> Result<(), Error> {
        if let Some(e) = self.failed() {
            return Err(e);
        }
        if let ConnKind::Psk(psk) = &mut self.conn {
            return psk.connect(&mut self.sock);
        }
        if let ConnKind::Legacy(leg) = &mut self.conn {
            match leg.connect(&mut self.sock)? {
                legacy::LegacyStep::Done => return Ok(()),
                legacy::LegacyStep::UpgradeToRustls(mut sc) => {
                    if let Err(e) = sc.process_new_packets() {
                        self.conn = ConnKind::Rustls(Connection::Server(*sc));
                        return Err(self.fail(&e));
                    }
                    self.conn = ConnKind::Rustls(Connection::Server(*sc));
                    self.drain_server_early_data(&mut on_early_data);
                }
            }
        }
        // Client 0-RTT: queue early data right after ClientHello (before waiting
        // for ServerHello), flushing incrementally so large payloads don't stall.
        if let Some(payload) = early_send {
            while self.early_offset < payload.len() {
                let wrote = match &mut self.conn {
                    ConnKind::Rustls(Connection::Client(cc)) => match cc.early_data() {
                        Some(mut ed) => {
                            self.early_attempted = true;
                            let end = (self.early_offset + 16_384).min(payload.len());
                            ed.write(&payload[self.early_offset..end]).unwrap_or(0)
                        }
                        None => {
                            self.early_offset = payload.len();
                            break;
                        }
                    },
                    _ => break,
                };
                if wrote == 0 {
                    self.early_offset = payload.len();
                    break;
                }
                self.early_offset += wrote;
                match self.flush() {
                    Ok(true) => {}
                    Ok(false) => return Err(Error::code(Code::WantWrite)),
                    Err(e) => return Err(Error::io(e)),
                }
            }
        }
        loop {
            match self.flush() {
                Ok(true) => {}
                Ok(false) => return Err(Error::code(Code::WantWrite)),
                Err(e) => return Err(Error::io(e)),
            }
            if !self.conn.is_handshaking() {
                self.drain_server_early_data(&mut on_early_data);
                if let ConnKind::Rustls(Connection::Client(cc)) = &self.conn {
                    if self.early_attempted {
                        self.early_accepted = cc.is_early_data_accepted();
                    }
                }
                return Ok(());
            }
            // SSL_OP_IGNORE_UNEXPECTED_EOF: EOF is a close.
            if !self.fill()? {
                return Err(Error::code(Code::ZeroReturn));
            }
            self.drain_server_early_data(&mut on_early_data);
        }
    }

    fn drain_server_early_data(&mut self, on_early_data: &mut Option<&mut dyn FnMut(&[u8])>) {
        if let ConnKind::Rustls(Connection::Server(sc)) = &mut self.conn {
            if let Some(mut ed) = sc.early_data() {
                self.early_accepted = true;
                let mut buf = [0u8; 16_384];
                loop {
                    match ed.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if let Some(cb) = on_early_data.as_deref_mut() {
                                cb(&buf[..n]);
                            }
                        }
                    }
                }
            }
        }
    }

    /// `SSL_get_early_data_status` for `stream_get_meta_data()["crypto"]["early_data"]`.
    #[must_use]
    pub fn early_data_status(&self) -> Option<&'static str> {
        match &self.conn {
            ConnKind::Rustls(Connection::Server(_)) => {
                self.early_data_enabled.then_some(if self.early_accepted {
                    "accepted"
                } else {
                    "not_sent"
                })
            }
            ConnKind::Rustls(Connection::Client(_)) => {
                self.early_attempted.then_some(if self.early_accepted {
                    "accepted"
                } else {
                    "rejected"
                })
            }
            ConnKind::Psk(_) | ConnKind::Legacy(_) => None,
        }
    }

    /// `SSL_read`.
    ///
    /// # Errors
    ///
    /// As `SSL_get_error` reports it.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if let Some(e) = self.failed() {
            return Err(e);
        }
        if let ConnKind::Psk(psk) = &mut self.conn {
            return psk.read(&mut self.sock, buf);
        }
        if let ConnKind::Legacy(leg) = &mut self.conn {
            return leg.read(&mut self.sock, buf);
        }
        loop {
            let read_res = match &mut self.conn {
                ConnKind::Rustls(c) => c.reader().read(buf),
                ConnKind::Psk(_) | ConnKind::Legacy(_) => unreachable!(),
            };
            match read_res {
                Ok(0) if !buf.is_empty() => return Err(Error::code(Code::ZeroReturn)),
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                // SSL_OP_IGNORE_UNEXPECTED_EOF.
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    return Err(Error::code(Code::ZeroReturn))
                }
                Err(e) => return Err(Error::io(e)),
            }
            let more = self.fill();
            // Answers to what came in (key updates, alerts) go out now.
            let _ = self.flush();
            if !more? {
                // EOF: the reader reports it (UnexpectedEof or a close).
                let eof_res = match &mut self.conn {
                    ConnKind::Rustls(c) => c.reader().read(buf),
                    ConnKind::Psk(_) | ConnKind::Legacy(_) => unreachable!(),
                };
                if let Ok(0) | Err(_) = eof_res {
                    return Err(Error::code(Code::ZeroReturn));
                }
            }
        }
    }

    /// `SSL_peek` of one byte for `PHP_STREAM_OPTION_CHECK_LIVENESS`:
    /// whether the connection is alive (data, or nothing yet).
    pub fn alive(&mut self) -> bool {
        if self.failed.is_some() {
            return false;
        }
        if let ConnKind::Psk(psk) = &mut self.conn {
            return psk.alive(&mut self.sock);
        }
        if let ConnKind::Legacy(leg) = &mut self.conn {
            return leg.alive(&mut self.sock);
        }
        loop {
            let status = match &mut self.conn {
                ConnKind::Rustls(c) => match std::io::BufRead::fill_buf(&mut c.reader()) {
                    Ok(b) if !b.is_empty() => Some(true),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => None,
                    Ok(_) | Err(_) => Some(false),
                },
                ConnKind::Psk(_) | ConnKind::Legacy(_) => unreachable!(),
            };
            if let Some(alive) = status {
                return alive;
            }
            match self.fill() {
                Ok(true) => {}
                Ok(false) => return false,
                Err(e) => return matches!(e.code, Code::WantRead | Code::WantWrite),
            }
        }
    }

    /// `SSL_pending`: decrypted bytes not yet read.
    pub fn pending(&mut self) -> usize {
        match &mut self.conn {
            ConnKind::Rustls(c) => {
                std::io::BufRead::fill_buf(&mut c.reader()).map_or(0, <[u8]>::len)
            }
            ConnKind::Psk(p) => p.pending(),
            ConnKind::Legacy(l) => l.pending(),
        }
    }

    /// `SSL_write` of all of `buf` (no `SSL_MODE_ENABLE_PARTIAL_WRITE`).
    ///
    /// # Errors
    ///
    /// As `SSL_get_error` reports it; a `WantWrite` call is repeated with
    /// the same buffer.
    pub fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        if let Some(e) = self.failed() {
            return Err(e);
        }
        if let ConnKind::Psk(psk) = &mut self.conn {
            return psk.write(&mut self.sock, buf);
        }
        if let ConnKind::Legacy(leg) = &mut self.conn {
            return leg.write(&mut self.sock, buf);
        }
        let mut n = self.unsent.take().unwrap_or(0).min(buf.len());
        while n < buf.len() {
            let write_res = match &mut self.conn {
                ConnKind::Rustls(c) => c.writer().write(&buf[n..]),
                ConnKind::Psk(_) | ConnKind::Legacy(_) => unreachable!(),
            };
            match write_res {
                // rustls' buffer is full: send, then go on.
                Ok(0) => match self.flush() {
                    Ok(true) => {}
                    Ok(false) => {
                        self.unsent = Some(n);
                        return Err(Error::code(Code::WantWrite));
                    }
                    Err(e) => return Err(Error::io(e)),
                },
                Ok(k) => n += k,
                Err(e) => return Err(Error::io(e)),
            }
        }
        match self.flush() {
            Ok(true) => Ok(n),
            Ok(false) => {
                self.unsent = Some(n);
                Err(Error::code(Code::WantWrite))
            }
            Err(e) => Err(Error::io(e)),
        }
    }

    /// `SSL_shutdown` once: the `close_notify` alert, sent if the socket
    /// takes it.
    pub fn shutdown(&mut self) {
        if !self.shut && self.failed.is_none() {
            self.shut = true;
            match &mut self.conn {
                ConnKind::Rustls(c) => {
                    c.send_close_notify();
                    let _ = self.flush();
                }
                ConnKind::Psk(p) => p.shutdown(&mut self.sock),
                ConnKind::Legacy(l) => l.shutdown(&mut self.sock),
            }
        }
    }

    /// `SSL_get_version`.
    #[must_use]
    pub fn version_str(&self) -> &'static str {
        match &self.conn {
            ConnKind::Rustls(c) => match c.protocol_version() {
                Some(rustls::ProtocolVersion::TLSv1_3) => "TLSv1.3",
                Some(rustls::ProtocolVersion::TLSv1_2) => "TLSv1.2",
                _ => "unknown",
            },
            ConnKind::Psk(p) => p.version_str(),
            ConnKind::Legacy(l) => l.version_str(),
        }
    }

    /// `SSL_CIPHER_get_name`, `SSL_CIPHER_get_bits` and
    /// `SSL_CIPHER_get_version` of the current cipher.
    #[must_use]
    pub fn cipher(&self) -> Option<(&'static str, i32, &'static str)> {
        match &self.conn {
            ConnKind::Rustls(c) => {
                let s = c.negotiated_cipher_suite()?;
                let (name, bits) = provider::suite_info(s.suite())?;
                let version = match s {
                    rustls::SupportedCipherSuite::Tls13(_) => "TLSv1.3",
                    rustls::SupportedCipherSuite::Tls12(_) => "TLSv1.2",
                };
                Some((name, bits, version))
            }
            ConnKind::Psk(p) => p.cipher(),
            ConnKind::Legacy(l) => l.cipher(),
        }
    }

    /// `SSL_session_reused`.
    #[must_use]
    pub fn session_reused(&self) -> bool {
        match &self.conn {
            ConnKind::Rustls(c) => c.handshake_kind() == Some(rustls::HandshakeKind::Resumed),
            ConnKind::Psk(_) | ConnKind::Legacy(_) => false,
        }
    }

    /// `SSL_get0_alpn_selected`.
    #[must_use]
    pub fn alpn(&self) -> Option<&[u8]> {
        match &self.conn {
            ConnKind::Rustls(c) => c.alpn_protocol(),
            ConnKind::Psk(_) => None,
            ConnKind::Legacy(l) => l.alpn(),
        }
    }

    /// The peer's certificates as sent, the leaf first
    /// (`SSL_get_peer_cert_chain` of a client), also after a handshake
    /// that failed once they came.
    #[must_use]
    pub fn peer_chain(&self) -> Vec<Vec<u8>> {
        match &self.conn {
            ConnKind::Rustls(c) => match c.peer_certificates() {
                Some(chain) => chain.iter().map(|d| d.as_ref().to_vec()).collect(),
                None => self
                    .verifier
                    .as_ref()
                    .map(PeerVerifier::last_chain)
                    .unwrap_or_default(),
            },
            ConnKind::Psk(_) => Vec::new(),
            ConnKind::Legacy(l) => {
                let c = l.peer_chain();
                if !c.is_empty() {
                    c
                } else {
                    self.verifier
                        .as_ref()
                        .map(PeerVerifier::last_chain)
                        .unwrap_or_default()
                }
            }
        }
    }

    /// `SSL_get_verify_result`.
    #[must_use]
    pub fn verify_result(&self) -> i32 {
        self.verifier.as_ref().map_or(0, PeerVerifier::result)
    }
}

/// A TLS client over a blocking transport (`SSL_connect` and
/// `SSL_read`/`SSL_write` on a blocking socket), as ext/ftp and mysqlnd
/// use one; reading and writing are those of [`rustls::Stream`].
pub struct Blocking<S: Read + Write> {
    conn: ClientConnection,
    sock: S,
    verifier: Arc<verify::ServerVerifier>,
}

impl<S: Read + Write> std::fmt::Debug for Blocking<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Blocking").finish_non_exhaustive()
    }
}

impl<S: Read + Write> Blocking<S> {
    /// The handshake, sending `sni`, to its end.
    ///
    /// # Errors
    ///
    /// As `SSL_get_error` reports it, with the codes libssl would have
    /// queued.
    pub fn connect(ctx: &ClientCtx, sni: Option<&str>, mut sock: S) -> Result<Self, Error> {
        if let Some(e) = ctx.refused() {
            return Err(e);
        }
        let Ok(mut conn) = ClientConnection::new(ctx.config.clone(), server_name(sni)) else {
            return Err(Error::code(Code::Ssl));
        };
        while conn.is_handshaking() {
            match conn.complete_io(&mut sock) {
                Ok((0, 0)) if conn.is_handshaking() => return Err(Error::code(Code::ZeroReturn)),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => {
                    let tls = e
                        .get_ref()
                        .and_then(|i| i.downcast_ref::<rustls::Error>())
                        .cloned();
                    return Err(match tls {
                        Some(t) => Error {
                            code: Code::Ssl,
                            io: None,
                            errors: vec![queued(&t, ctx.verifier.take_failure())],
                        },
                        None if e.kind() == io::ErrorKind::UnexpectedEof => {
                            Error::code(Code::ZeroReturn)
                        }
                        None => Error::io(e),
                    });
                }
            }
        }
        Ok(Blocking {
            conn,
            sock,
            verifier: ctx.verifier.clone(),
        })
    }

    /// The transport.
    pub fn get_ref(&self) -> &S {
        &self.sock
    }

    /// The transport.
    pub fn get_mut(&mut self) -> &mut S {
        &mut self.sock
    }

    /// `SSL_pending`: decrypted bytes not yet read.
    pub fn pending(&mut self) -> usize {
        std::io::BufRead::fill_buf(&mut self.conn.reader()).map_or(0, <[u8]>::len)
    }

    /// `SSL_shutdown` once: the `close_notify` alert, sent.
    ///
    /// # Errors
    ///
    /// The transport's.
    pub fn shutdown(&mut self) -> io::Result<()> {
        self.conn.send_close_notify();
        while self.conn.wants_write() {
            self.conn.write_tls(&mut self.sock)?;
        }
        self.sock.flush()
    }

    /// The peer's certificate, as sent.
    #[must_use]
    pub fn peer_leaf(&self) -> Option<Vec<u8>> {
        self.conn
            .peer_certificates()
            .and_then(|c| c.first())
            .map(|d| d.as_ref().to_vec())
    }

    /// `SSL_get_verify_result`.
    #[must_use]
    pub fn verify_result(&self) -> i32 {
        self.verifier.result()
    }
}

impl<S: Read + Write> Read for Blocking<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match rustls::Stream::new(&mut self.conn, &mut self.sock).read(buf) {
            // A close without close_notify ends the data too.
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(0),
            r => r,
        }
    }
}

impl<S: Read + Write> Write for Blocking<S> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        rustls::Stream::new(&mut self.conn, &mut self.sock).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        rustls::Stream::new(&mut self.conn, &mut self.sock).flush()
    }
}

/// What a server context needs.
#[derive(Default)]
pub struct ServerOptions {
    /// The ALPN protocols, in the server's order of preference.
    pub alpn: Vec<Vec<u8>>,
    /// TLS 1.0 may be negotiated (`security_level < 2`).
    pub tls10: bool,
    /// TLS 1.1 may be negotiated (`security_level < 2`).
    pub tls11: bool,
    /// TLS 1.2 may be negotiated.
    pub tls12: bool,
    /// TLS 1.3 may be negotiated.
    pub tls13: bool,
    /// The default certificate chain (DER, the leaf first) and its private
    /// key (PKCS#8). Without one (and without a matching SNI entry), every
    /// handshake fails, as libssl's does without a certificate.
    pub cert: Option<(Vec<Vec<u8>>, Vec<u8>)>,
    /// Per-hostname certificates selected via TLS SNI (`SNI_server_certs`),
    /// matched with [`crate::tls::matches_wildcard_name`].
    #[allow(clippy::type_complexity)]
    pub sni_certs: Vec<(String, (Vec<Vec<u8>>, Vec<u8>))>,
    /// Optional client certificate verification (mTLS, `verify_peer` on).
    pub verify: Option<(VerifySettings, TrustStore)>,
    /// `SSL_OP_CIPHER_SERVER_PREFERENCE` (`honor_cipher_order`).
    pub server_order: bool,
    /// Session cache strategy (`session_cache`, `session_new_cb`, `session_get_cb`).
    pub session_cache: ServerCacheMode,
    /// Explicit TLS 1.3 ticket count (`num_tickets`); `None` uses OpenSSL's default (2).
    pub num_tickets: Option<usize>,
    /// Maximum TLS 1.3 early data size (`max_early_data`); 0 disables 0-RTT.
    pub max_early_data_size: u32,
    /// Server external PSK callback (`psk_server_cb`).
    pub psk_server: Option<PskServerCb>,
}

impl std::fmt::Debug for ServerOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerOptions")
            .field("alpn", &self.alpn)
            .field("tls10", &self.tls10)
            .field("tls11", &self.tls11)
            .field("tls12", &self.tls12)
            .field("tls13", &self.tls13)
            .field("server_order", &self.server_order)
            .field("num_tickets", &self.num_tickets)
            .field("max_early_data_size", &self.max_early_data_size)
            .field("has_psk_server", &self.psk_server.is_some())
            .finish_non_exhaustive()
    }
}

/// A server TLS context (`SSL_CTX`).
pub struct ServerCtx {
    config: Arc<ServerConfig>,
    verifier: Option<Arc<verify::ClientVerifier>>,
    refuse: Option<u64>,
    early_data_enabled: bool,
    psk_server: Option<PskServerCb>,
    tls10: bool,
    tls11: bool,
    tls12: bool,
    tls13: bool,
    alpn: Vec<Vec<u8>>,
    legacy_default_cert: Option<(Vec<Vec<u8>>, Vec<u8>)>,
    #[allow(clippy::type_complexity)]
    legacy_sni_certs: Vec<(String, (Vec<Vec<u8>>, Vec<u8>))>,
}

impl std::fmt::Debug for ServerCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerCtx").finish_non_exhaustive()
    }
}

/// Server certificate resolver supporting SNI host matching and fallback to a
/// default certificate.
#[derive(Debug)]
struct ServerCertResolver {
    default: Option<Arc<CertifiedKey>>,
    sni: Vec<(String, Arc<CertifiedKey>)>,
}

impl ResolvesServerCert for ServerCertResolver {
    fn resolve(&self, hello: rustls::server::ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        if let Some(name) = hello.server_name() {
            for (pattern, key) in &self.sni {
                if crate::tls::matches_wildcard_name(name, pattern) {
                    return Some(key.clone());
                }
            }
        }
        self.default.clone()
    }
}

/// Whether rustls signs with the PKCS#8 private key `pkcs8`.
#[must_use]
pub fn signs_with(pkcs8: &[u8]) -> bool {
    provider::SignKey::new(pkcs8).is_some()
}

impl ServerCtx {
    /// The context of `opts`, with optional SNI certificates and client
    /// certificate verification.
    #[must_use]
    pub fn new(opts: ServerOptions) -> Option<ServerCtx> {
        let (versions, refuse) = versions(opts.tls10, opts.tls11, opts.tls12, opts.tls13);
        let legacy_default_cert = if opts.tls10 || opts.tls11 {
            opts.cert.clone()
        } else {
            None
        };
        let legacy_sni_certs = if opts.tls10 || opts.tls11 {
            opts.sni_certs.clone()
        } else {
            Vec::new()
        };
        let default = opts
            .cert
            .and_then(|(chain, pkcs8)| make_certified_key(chain, &pkcs8));
        let sni = opts
            .sni_certs
            .into_iter()
            .filter_map(|(host, (chain, pkcs8))| {
                make_certified_key(chain, &pkcs8).map(|k| (host, k))
            })
            .collect();
        let resolver = Arc::new(ServerCertResolver { default, sni });
        let builder = ServerConfig::builder_with_provider(Arc::new(provider::provider()))
            .with_protocol_versions(&versions)
            .ok()?;
        let (mut config, verifier) = match opts.verify {
            Some((set, ts)) => {
                let v = Arc::new(verify::ClientVerifier::new(set, ts));
                let cfg = builder
                    .with_client_cert_verifier(v.clone())
                    .with_cert_resolver(resolver);
                (cfg, Some(v))
            }
            None => (
                builder.with_no_client_auth().with_cert_resolver(resolver),
                None,
            ),
        };
        config.alpn_protocols.clone_from(&opts.alpn);
        config.ignore_client_order = opts.server_order;
        config.max_early_data_size = opts.max_early_data_size;
        let disabled = matches!(opts.session_cache, ServerCacheMode::Disabled);
        config.session_storage = match opts.session_cache {
            ServerCacheMode::Default => ServerSessionMemoryCache::new(256),
            ServerCacheMode::Disabled => Arc::new(NoServerSessionStorage {}),
            ServerCacheMode::Internal {
                cache_size,
                timeout_secs,
                sid_ctx,
                on_new,
                explicit_num_tickets,
                stream_id,
            } => Arc::new(session::ServerStore::internal(
                cache_size,
                timeout_secs,
                sid_ctx,
                on_new,
                explicit_num_tickets,
                stream_id,
            )),
            ServerCacheMode::External {
                timeout_secs,
                sid_ctx,
                on_new,
                on_get,
                explicit_num_tickets,
                stream_id,
            } => Arc::new(session::ServerStore::external(
                timeout_secs,
                sid_ctx,
                on_new,
                on_get,
                explicit_num_tickets,
                stream_id,
            )),
        };
        config.send_tls13_tickets = if disabled {
            0
        } else {
            opts.num_tickets.unwrap_or(2)
        };
        Some(ServerCtx {
            config: Arc::new(config),
            verifier,
            refuse,
            early_data_enabled: opts.max_early_data_size > 0,
            psk_server: opts.psk_server,
            tls10: opts.tls10,
            tls11: opts.tls11,
            tls12: opts.tls12,
            tls13: opts.tls13,
            alpn: opts.alpn,
            legacy_default_cert,
            legacy_sni_certs,
        })
    }
}
