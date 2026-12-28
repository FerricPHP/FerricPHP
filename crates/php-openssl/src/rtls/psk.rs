// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Pure-Rust TLS 1.2 PSK (RFC 4279 / RFC 5487 `TLS_PSK_WITH_AES_128_GCM_SHA256`)
//! and TLS 1.3 external PSK (RFC 8446 §4.2.11 `TLS_AES_128_GCM_SHA256` with
//! `psk_dhe_ke` X25519 / `psk_ke`) over this crate's `evp` and `x25519-dalek`
//! primitives.

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

use x25519_dalek::{PublicKey, StaticSecret};

use super::{reason, ssl_err, Code, Error};
use crate::evp::digest::{HmacKey, MdAlg};
use crate::evp::{Cipher, CipherCtx, EVP_CTRL_AEAD_GET_TAG, EVP_CTRL_AEAD_SET_TAG};

/// `TLS_PSK_WITH_AES_128_GCM_SHA256` (RFC 5487).
const SUITE_TLS12_PSK_AES128_GCM: u16 = 0x00A8;
/// `TLS_AES_128_GCM_SHA256` (RFC 8446).
const SUITE_TLS13_AES128_GCM: u16 = 0x1301;
/// NamedGroup::X25519.
const GROUP_X25519: u16 = 0x001D;

const CT_CHANGE_CIPHER_SPEC: u8 = 20;
const CT_ALERT: u8 = 21;
const CT_HANDSHAKE: u8 = 22;
const CT_APPLICATION_DATA: u8 = 23;

const HS_CLIENT_HELLO: u8 = 1;
const HS_SERVER_HELLO: u8 = 2;
const HS_ENCRYPTED_EXTENSIONS: u8 = 8;
const HS_SERVER_HELLO_DONE: u8 = 14;
const HS_CLIENT_KEY_EXCHANGE: u8 = 16;
const HS_FINISHED: u8 = 20;

const ALERT_CLOSE_NOTIFY: u8 = 0;
const ALERT_HANDSHAKE_FAILURE: u8 = 40;
const ALERT_DECRYPT_ERROR: u8 = 51;
const ALERT_PROTOCOL_VERSION: u8 = 70;
const ALERT_UNKNOWN_PSK_IDENTITY: u8 = 115;

/// Client PSK credentials returned by `psk_client_cb`.
#[derive(Clone)]
pub struct PskSecret {
    pub psk: Vec<u8>,
    pub identity: Vec<u8>,
}

impl fmt::Debug for PskSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PskSecret")
            .field("identity_len", &self.identity.len())
            .field("psk_len", &self.psk.len())
            .finish()
    }
}

/// Client PSK callback (`psk_client_cb`): `is_tls13` selects TLS 1.3 vs TLS 1.2
/// length limits; returns `Ok(Some(secret))`, `Ok(None)` (null), or `Err(())`
/// after queueing a PHP exception.
pub type PskClientCb = Arc<dyn Fn(bool) -> Result<Option<PskSecret>, ()> + Send + Sync>;

/// Server PSK callback (`psk_server_cb`): takes `identity` bytes and returns
/// `Ok(Some(psk))`, `Ok(None)` (unknown), or `Err(())` after queueing a PHP exception.
pub type PskServerCb = Arc<dyn Fn(&[u8]) -> Result<Option<Vec<u8>>, ()> + Send + Sync>;

// ---------------------------------------------------------------------------
// Crypto helpers (SHA-256, HMAC-SHA256, TLS 1.2 PRF, TLS 1.3 HKDF, AES-128-GCM)
// ---------------------------------------------------------------------------

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    let _ = getrandom::fill(&mut b);
    b
}

fn sha256(data: &[u8]) -> [u8; 32] {
    let d = MdAlg::Sha256.digest_of(&[data]);
    let mut out = [0u8; 32];
    out.copy_from_slice(&d);
    out
}

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let k = HmacKey::new(MdAlg::Sha256, key).unwrap_or_else(|| unreachable!("SHA-256 is not XOF"));
    let d = k.sign(parts);
    let mut out = [0u8; 32];
    out.copy_from_slice(&d);
    out
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// TLS 1.2 `P_SHA256(secret, label || seed)`.
fn prf_sha256(secret: &[u8], label: &[u8], seed: &[u8], out_len: usize) -> Vec<u8> {
    let mut full_seed = Vec::with_capacity(label.len() + seed.len());
    full_seed.extend_from_slice(label);
    full_seed.extend_from_slice(seed);
    let mut out = Vec::with_capacity(out_len);
    let mut a = hmac_sha256(secret, &[&full_seed]);
    while out.len() < out_len {
        let block = hmac_sha256(secret, &[&a, &full_seed]);
        out.extend_from_slice(&block);
        a = hmac_sha256(secret, &[&a]);
    }
    out.truncate(out_len);
    out
}

fn hkdf_extract(salt: &[u8], ikm: &[u8]) -> [u8; 32] {
    hmac_sha256(salt, &[ikm])
}

fn hkdf_expand_label(secret: &[u8; 32], label: &[u8], context: &[u8], len: usize) -> Vec<u8> {
    debug_assert!(len <= 32);
    let mut info = Vec::with_capacity(2 + 1 + 6 + label.len() + 1 + context.len() + 1);
    #[allow(clippy::cast_possible_truncation)]
    info.extend_from_slice(&(len as u16).to_be_bytes());
    #[allow(clippy::cast_possible_truncation)]
    info.push((6 + label.len()) as u8);
    info.extend_from_slice(b"tls13 ");
    info.extend_from_slice(label);
    #[allow(clippy::cast_possible_truncation)]
    info.push(context.len() as u8);
    info.extend_from_slice(context);
    info.push(0x01);
    hmac_sha256(secret, &[&info])[..len].to_vec()
}

fn derive_secret(secret: &[u8; 32], label: &[u8], transcript_hash: &[u8; 32]) -> [u8; 32] {
    let v = hkdf_expand_label(secret, label, transcript_hash, 32);
    let mut out = [0u8; 32];
    out.copy_from_slice(&v);
    out
}

fn aes128_gcm_seal(key: &[u8; 16], nonce: &[u8; 12], aad: &[u8], plain: &[u8]) -> Option<Vec<u8>> {
    let mark = crate::pk::err::set_mark();
    let res = (|| {
        let mut ctx = CipherCtx::new();
        let cipher = Cipher::by_name_quiet(b"aes-128-gcm");
        if !ctx.init(cipher, Some(key), Some(nonce), true) || !ctx.update_aad(aad) {
            return None;
        }
        let mut out = ctx.update(plain)?;
        if !ctx.finalize(true, &mut out) {
            return None;
        }
        let tag = ctx.ctrl_get_tag(EVP_CTRL_AEAD_GET_TAG, 16)?;
        out.extend_from_slice(&tag);
        Some(out)
    })();
    crate::pk::err::pop_to_mark(mark);
    res
}

fn aes128_gcm_open(
    key: &[u8; 16],
    nonce: &[u8; 12],
    aad: &[u8],
    ct_and_tag: &[u8],
) -> Option<Vec<u8>> {
    if ct_and_tag.len() < 16 {
        return None;
    }
    let (ct, tag) = ct_and_tag.split_at(ct_and_tag.len() - 16);
    let mark = crate::pk::err::set_mark();
    let res = (|| {
        let mut ctx = CipherCtx::new();
        let cipher = Cipher::by_name_quiet(b"aes-128-gcm");
        if !ctx.init(cipher, Some(key), Some(nonce), false) || !ctx.update_aad(aad) {
            return None;
        }
        let mut out = ctx.update(ct)?;
        if ctx.ctrl_set_tag(EVP_CTRL_AEAD_SET_TAG, tag) <= 0 || !ctx.finalize(false, &mut out) {
            return None;
        }
        Some(out)
    })();
    crate::pk::err::pop_to_mark(mark);
    res
}

// ---------------------------------------------------------------------------
// Record cipher state
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum RecordCipher {
    None,
    Tls12Gcm {
        key: [u8; 16],
        iv: [u8; 4],
        seq: u64,
    },
    Tls13Gcm {
        key: [u8; 16],
        iv: [u8; 12],
        seq: u64,
    },
}

impl RecordCipher {
    fn tls13_from_secret(secret: &[u8; 32]) -> Self {
        let k = hkdf_expand_label(secret, b"key", &[], 16);
        let iv = hkdf_expand_label(secret, b"iv", &[], 12);
        let mut key = [0u8; 16];
        key.copy_from_slice(&k);
        let mut iv_arr = [0u8; 12];
        iv_arr.copy_from_slice(&iv);
        Self::Tls13Gcm {
            key,
            iv: iv_arr,
            seq: 0,
        }
    }

    fn encrypt(&mut self, content_type: u8, plain: &[u8]) -> Option<Vec<u8>> {
        match self {
            Self::None => {
                let mut rec = Vec::with_capacity(5 + plain.len());
                rec.push(content_type);
                rec.extend_from_slice(&[0x03, 0x03]);
                #[allow(clippy::cast_possible_truncation)]
                rec.extend_from_slice(&(plain.len() as u16).to_be_bytes());
                rec.extend_from_slice(plain);
                Some(rec)
            }
            Self::Tls12Gcm { key, iv, seq } => {
                let exp_nonce = seq.to_be_bytes();
                let mut nonce = [0u8; 12];
                nonce[..4].copy_from_slice(iv);
                nonce[4..].copy_from_slice(&exp_nonce);
                let mut aad = [0u8; 13];
                aad[..8].copy_from_slice(&exp_nonce);
                aad[8] = content_type;
                aad[9] = 0x03;
                aad[10] = 0x03;
                #[allow(clippy::cast_possible_truncation)]
                aad[11..13].copy_from_slice(&(plain.len() as u16).to_be_bytes());
                let ct = aes128_gcm_seal(key, &nonce, &aad, plain)?;
                *seq += 1;
                let payload_len = 8 + ct.len();
                let mut rec = Vec::with_capacity(5 + payload_len);
                rec.push(content_type);
                rec.extend_from_slice(&[0x03, 0x03]);
                #[allow(clippy::cast_possible_truncation)]
                rec.extend_from_slice(&(payload_len as u16).to_be_bytes());
                rec.extend_from_slice(&exp_nonce);
                rec.extend_from_slice(&ct);
                Some(rec)
            }
            Self::Tls13Gcm { key, iv, seq } => {
                let mut inner = Vec::with_capacity(plain.len() + 1);
                inner.extend_from_slice(plain);
                inner.push(content_type);
                let mut nonce = *iv;
                let sb = seq.to_be_bytes();
                for i in 0..8 {
                    nonce[4 + i] ^= sb[i];
                }
                let outer_len = inner.len() + 16;
                #[allow(clippy::cast_possible_truncation)]
                let hdr = [
                    CT_APPLICATION_DATA,
                    0x03,
                    0x03,
                    (outer_len >> 8) as u8,
                    (outer_len & 0xff) as u8,
                ];
                let ct = aes128_gcm_seal(key, &nonce, &hdr, &inner)?;
                *seq += 1;
                let mut rec = Vec::with_capacity(5 + ct.len());
                rec.extend_from_slice(&hdr);
                rec.extend_from_slice(&ct);
                Some(rec)
            }
        }
    }

    fn decrypt(&mut self, rec_type: u8, rec_ver: [u8; 2], payload: &[u8]) -> Option<(u8, Vec<u8>)> {
        match self {
            Self::None => Some((rec_type, payload.to_vec())),
            Self::Tls12Gcm { key, iv, seq } => {
                if payload.len() < 8 + 16 {
                    return None;
                }
                let (exp_nonce, ct_and_tag) = payload.split_at(8);
                let mut nonce = [0u8; 12];
                nonce[..4].copy_from_slice(iv);
                nonce[4..].copy_from_slice(exp_nonce);
                let plain_len = ct_and_tag.len() - 16;
                let mut aad = [0u8; 13];
                aad[..8].copy_from_slice(&seq.to_be_bytes());
                aad[8] = rec_type;
                aad[9] = rec_ver[0];
                aad[10] = rec_ver[1];
                #[allow(clippy::cast_possible_truncation)]
                aad[11..13].copy_from_slice(&(plain_len as u16).to_be_bytes());
                let plain = aes128_gcm_open(key, &nonce, &aad, ct_and_tag)?;
                *seq += 1;
                Some((rec_type, plain))
            }
            Self::Tls13Gcm { key, iv, seq } => {
                if rec_type == CT_CHANGE_CIPHER_SPEC {
                    return Some((CT_CHANGE_CIPHER_SPEC, payload.to_vec()));
                }
                if rec_type != CT_APPLICATION_DATA {
                    return Some((rec_type, payload.to_vec()));
                }
                let mut nonce = *iv;
                let sb = seq.to_be_bytes();
                for i in 0..8 {
                    nonce[4 + i] ^= sb[i];
                }
                #[allow(clippy::cast_possible_truncation)]
                let hdr = [
                    rec_type,
                    rec_ver[0],
                    rec_ver[1],
                    (payload.len() >> 8) as u8,
                    (payload.len() & 0xff) as u8,
                ];
                let mut inner = aes128_gcm_open(key, &nonce, &hdr, payload)?;
                *seq += 1;
                while inner.last() == Some(&0) {
                    inner.pop();
                }
                let inner_type = inner.pop()?;
                Some((inner_type, inner))
            }
        }
    }
}

fn wrap_handshake(hs_type: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + body.len());
    out.push(hs_type);
    let len = body.len();
    #[allow(clippy::cast_possible_truncation)]
    out.extend_from_slice(&[(len >> 16) as u8, (len >> 8) as u8, (len & 0xff) as u8]);
    out.extend_from_slice(body);
    out
}

// ---------------------------------------------------------------------------
// Handshake state machine
// ---------------------------------------------------------------------------

enum HsState {
    ClientStart {
        cb: PskClientCb,
        tls12: bool,
        tls13: bool,
    },
    ClientTls12WaitServerHello {
        cb: PskClientCb,
        client_random: [u8; 32],
        transcript: Vec<u8>,
        server_random: Option<[u8; 32]>,
    },
    ClientTls12WaitServerCcs {
        master_secret: Vec<u8>,
        transcript: Vec<u8>,
        pending_read: RecordCipher,
    },
    ClientTls12WaitServerFinished {
        master_secret: Vec<u8>,
        transcript: Vec<u8>,
    },
    ClientTls13WaitServerHello {
        psk: Vec<u8>,
        early_secret: [u8; 32],
        x25519_priv: StaticSecret,
        transcript: Vec<u8>,
    },
    ClientTls13WaitEncryptedExtensions {
        master_secret: [u8; 32],
        c_hs_traffic: [u8; 32],
        s_hs_traffic: [u8; 32],
        transcript: Vec<u8>,
    },
    ClientTls13WaitServerFinished {
        master_secret: [u8; 32],
        c_hs_traffic: [u8; 32],
        s_hs_traffic: [u8; 32],
        transcript: Vec<u8>,
    },
    ServerWaitClientHello {
        cb: PskServerCb,
        tls12: bool,
        tls13: bool,
    },
    ServerTls12WaitClientKeyExchange {
        cb: PskServerCb,
        client_random: [u8; 32],
        server_random: [u8; 32],
        transcript: Vec<u8>,
    },
    ServerTls12WaitClientCcs {
        master_secret: Vec<u8>,
        transcript: Vec<u8>,
        pending_read: RecordCipher,
        pending_write: RecordCipher,
    },
    ServerTls12WaitClientFinished {
        master_secret: Vec<u8>,
        transcript: Vec<u8>,
        pending_write: RecordCipher,
    },
    ServerTls13WaitClientFinished {
        c_hs_traffic: [u8; 32],
        c_ap_traffic: [u8; 32],
        transcript: Vec<u8>,
    },
    Established,
}

/// Pure-Rust TLS 1.2 / 1.3 PSK connection matching [`super::Stream`]'s interface.
pub(crate) struct PskConn {
    state: HsState,
    read_cipher: RecordCipher,
    write_cipher: RecordCipher,
    raw_in: Vec<u8>,
    hs_buf: Vec<u8>,
    out_buf: Vec<u8>,
    out_pos: usize,
    plain_in: VecDeque<u8>,
    protocol: Option<u16>,
    eof: bool,
    shut: bool,
    failed: Option<Vec<u64>>,
}

impl fmt::Debug for PskConn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PskConn")
            .field("protocol", &self.protocol)
            .field("established", &matches!(self.state, HsState::Established))
            .finish_non_exhaustive()
    }
}

impl PskConn {
    pub(crate) fn client(cb: PskClientCb, tls12: bool, tls13: bool) -> Self {
        Self {
            state: HsState::ClientStart { cb, tls12, tls13 },
            read_cipher: RecordCipher::None,
            write_cipher: RecordCipher::None,
            raw_in: Vec::new(),
            hs_buf: Vec::new(),
            out_buf: Vec::new(),
            out_pos: 0,
            plain_in: VecDeque::new(),
            protocol: None,
            eof: false,
            shut: false,
            failed: None,
        }
    }

    pub(crate) fn server(cb: PskServerCb, tls12: bool, tls13: bool) -> Self {
        Self {
            state: HsState::ServerWaitClientHello { cb, tls12, tls13 },
            read_cipher: RecordCipher::None,
            write_cipher: RecordCipher::None,
            raw_in: Vec::new(),
            hs_buf: Vec::new(),
            out_buf: Vec::new(),
            out_pos: 0,
            plain_in: VecDeque::new(),
            protocol: None,
            eof: false,
            shut: false,
            failed: None,
        }
    }

    pub(crate) fn is_handshaking(&self) -> bool {
        !matches!(self.state, HsState::Established)
    }

    pub(crate) fn version_str(&self) -> &'static str {
        match self.protocol {
            Some(0x0304) => "TLSv1.3",
            Some(0x0303) => "TLSv1.2",
            _ => "unknown",
        }
    }

    pub(crate) fn cipher(&self) -> Option<(&'static str, i32, &'static str)> {
        match self.protocol {
            Some(0x0304) => Some(("TLS_AES_128_GCM_SHA256", 128, "TLSv1.3")),
            Some(0x0303) => Some(("PSK-AES128-GCM-SHA256", 128, "TLSv1.2")),
            _ => None,
        }
    }

    pub(crate) fn pending(&self) -> usize {
        self.plain_in.len()
    }

    fn queue_record(&mut self, ct: u8, payload: &[u8]) {
        if let Some(rec) = self.write_cipher.encrypt(ct, payload) {
            self.out_buf.extend_from_slice(&rec);
        }
    }

    fn queue_alert(&mut self, level: u8, desc: u8) {
        self.queue_record(CT_ALERT, &[level, desc]);
    }

    fn fail_with(&mut self, sock: &mut TcpStream, alert: Option<u8>, err_code: u64) -> Error {
        if let Some(a) = alert {
            self.queue_alert(2, a);
            let _ = self.flush_out(sock);
        }
        let errors = vec![err_code];
        self.failed = Some(errors.clone());
        Error {
            code: Code::Ssl,
            io: None,
            errors,
        }
    }

    fn flush_out(&mut self, sock: &mut TcpStream) -> io::Result<bool> {
        while self.out_pos < self.out_buf.len() {
            match sock.write(&self.out_buf[self.out_pos..]) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "write zero")),
                Ok(n) => self.out_pos += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        self.out_buf.clear();
        self.out_pos = 0;
        Ok(true)
    }

    fn fill_in(&mut self, sock: &mut TcpStream) -> Result<bool, Error> {
        let mut buf = [0u8; 8192];
        loop {
            match sock.read(&mut buf) {
                Ok(0) => {
                    self.eof = true;
                    return Ok(false);
                }
                Ok(n) => {
                    self.raw_in.extend_from_slice(&buf[..n]);
                    return Ok(true);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    return Err(Error::code(Code::WantRead));
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(Error::io(e)),
            }
        }
    }

    fn next_record(&mut self) -> Result<Option<(u8, Vec<u8>)>, u64> {
        if self.raw_in.len() < 5 {
            return Ok(None);
        }
        let rec_type = self.raw_in[0];
        let rec_ver = [self.raw_in[1], self.raw_in[2]];
        let len = usize::from(u16::from_be_bytes([self.raw_in[3], self.raw_in[4]]));
        if len > 18_432 {
            return Err(ssl_err(reason::DATA_LENGTH_TOO_LONG));
        }
        if self.raw_in.len() < 5 + len {
            return Ok(None);
        }
        let payload = self.raw_in[5..5 + len].to_vec();
        self.raw_in.drain(..5 + len);
        let Some((ct, plain)) = self.read_cipher.decrypt(rec_type, rec_ver, &payload) else {
            return Err(ssl_err(reason::DECRYPTION_FAILED_OR_BAD_RECORD_MAC));
        };
        Ok(Some((ct, plain)))
    }

    fn next_hs_msg(&mut self) -> Option<(u8, Vec<u8>, Vec<u8>)> {
        if self.hs_buf.len() < 4 {
            return None;
        }
        let ty = self.hs_buf[0];
        let len = (usize::from(self.hs_buf[1]) << 16)
            | (usize::from(self.hs_buf[2]) << 8)
            | usize::from(self.hs_buf[3]);
        if self.hs_buf.len() < 4 + len {
            return None;
        }
        let raw = self.hs_buf[..4 + len].to_vec();
        let body = self.hs_buf[4..4 + len].to_vec();
        self.hs_buf.drain(..4 + len);
        Some((ty, body, raw))
    }

    fn start_client(&mut self, sock: &mut TcpStream) -> Result<(), Error> {
        let HsState::ClientStart { cb, tls12, tls13 } =
            std::mem::replace(&mut self.state, HsState::Established)
        else {
            return Ok(());
        };
        if tls13 {
            // TLS 1.3 external PSK: invoke client callback up front to construct binder.
            let secret = match cb(true) {
                Ok(Some(s)) => s,
                Ok(None) | Err(()) => {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::UNEXPECTED_MESSAGE),
                    ));
                }
            };
            let early_secret = hkdf_extract(&[0u8; 32], &secret.psk);
            let binder_key = derive_secret(&early_secret, b"ext binder", &sha256(&[]));
            let fin_key = hkdf_expand_label(&binder_key, b"finished", &[], 32);

            let priv_bytes = random_bytes::<32>();
            let x25519_priv = StaticSecret::from(priv_bytes);
            let x25519_pub = PublicKey::from(&x25519_priv);

            let client_random = random_bytes::<32>();
            let mut body = Vec::with_capacity(256);
            body.extend_from_slice(&[0x03, 0x03]); // legacy_version
            body.extend_from_slice(&client_random);
            body.push(0); // legacy_session_id len = 0
            body.extend_from_slice(&2u16.to_be_bytes()); // cipher_suites len
            body.extend_from_slice(&SUITE_TLS13_AES128_GCM.to_be_bytes());
            body.extend_from_slice(&[1, 0]); // compression methods: [null]

            // Build extensions (pre_shared_key MUST be last).
            let mut exts = Vec::new();
            // supported_versions (0x002b): [0x0304]
            exts.extend_from_slice(&0x002Bu16.to_be_bytes());
            exts.extend_from_slice(&3u16.to_be_bytes());
            exts.extend_from_slice(&[2, 0x03, 0x04]);
            // supported_groups (0x000a): [X25519]
            exts.extend_from_slice(&0x000Au16.to_be_bytes());
            exts.extend_from_slice(&4u16.to_be_bytes());
            exts.extend_from_slice(&2u16.to_be_bytes());
            exts.extend_from_slice(&GROUP_X25519.to_be_bytes());
            // key_share (0x0033): X25519 pubkey
            exts.extend_from_slice(&0x0033u16.to_be_bytes());
            exts.extend_from_slice(&38u16.to_be_bytes());
            exts.extend_from_slice(&36u16.to_be_bytes());
            exts.extend_from_slice(&GROUP_X25519.to_be_bytes());
            exts.extend_from_slice(&32u16.to_be_bytes());
            exts.extend_from_slice(x25519_pub.as_bytes());
            // psk_key_exchange_modes (0x002d): [psk_dhe_ke(1), psk_ke(0)]
            exts.extend_from_slice(&0x002Du16.to_be_bytes());
            exts.extend_from_slice(&3u16.to_be_bytes());
            exts.extend_from_slice(&[2, 1, 0]);
            // pre_shared_key (0x0029)
            let id_entry_len = 2 + secret.identity.len() + 4;
            let identities_len = id_entry_len;
            let binders_len = 1 + 32; // one 32-byte SHA-256 binder
            let psk_ext_len = 2 + identities_len + 2 + binders_len;
            exts.extend_from_slice(&0x0029u16.to_be_bytes());
            #[allow(clippy::cast_possible_truncation)]
            exts.extend_from_slice(&(psk_ext_len as u16).to_be_bytes());
            #[allow(clippy::cast_possible_truncation)]
            exts.extend_from_slice(&(identities_len as u16).to_be_bytes());
            #[allow(clippy::cast_possible_truncation)]
            exts.extend_from_slice(&(secret.identity.len() as u16).to_be_bytes());
            exts.extend_from_slice(&secret.identity);
            exts.extend_from_slice(&0u32.to_be_bytes()); // obfuscated_ticket_age
            #[allow(clippy::cast_possible_truncation)]
            exts.extend_from_slice(&(binders_len as u16).to_be_bytes());
            exts.push(32);
            let binder_offset_in_exts = exts.len();
            exts.extend_from_slice(&[0u8; 32]); // placeholder

            #[allow(clippy::cast_possible_truncation)]
            body.extend_from_slice(&(exts.len() as u16).to_be_bytes());
            body.extend_from_slice(&exts);

            let mut msg = wrap_handshake(HS_CLIENT_HELLO, &body);
            // Truncated ClientHello excludes the binders list (`2 + binders_len` bytes).
            let trunc_len = msg.len() - (2 + binders_len);
            let ch_hash = sha256(&msg[..trunc_len]);
            let binder = hmac_sha256(&fin_key, &[&ch_hash]);
            let msg_binder_pos = msg.len() - 32;
            debug_assert_eq!(msg_binder_pos, 4 + body.len() - exts.len() + binder_offset_in_exts);
            msg[msg_binder_pos..].copy_from_slice(&binder);

            self.queue_record(CT_HANDSHAKE, &msg);
            self.state = HsState::ClientTls13WaitServerHello {
                psk: secret.psk,
                early_secret,
                x25519_priv,
                transcript: msg,
            };
            Ok(())
        } else if tls12 {
            let client_random = random_bytes::<32>();
            let mut body = Vec::with_capacity(64);
            body.extend_from_slice(&[0x03, 0x03]);
            body.extend_from_slice(&client_random);
            body.push(0); // session_id len
            body.extend_from_slice(&2u16.to_be_bytes());
            body.extend_from_slice(&SUITE_TLS12_PSK_AES128_GCM.to_be_bytes());
            body.extend_from_slice(&[1, 0]);
            let msg = wrap_handshake(HS_CLIENT_HELLO, &body);
            self.queue_record(CT_HANDSHAKE, &msg);
            self.state = HsState::ClientTls12WaitServerHello {
                cb,
                client_random,
                transcript: msg,
                server_random: None,
            };
            Ok(())
        } else {
            Err(self.fail_with(
                sock,
                None,
                ssl_err(reason::NO_PROTOCOLS_AVAILABLE),
            ))
        }
    }

    pub(crate) fn connect(&mut self, sock: &mut TcpStream) -> Result<(), Error> {
        if let Some(errors) = &self.failed {
            return Err(Error {
                code: Code::Ssl,
                io: None,
                errors: errors.clone(),
            });
        }
        if matches!(self.state, HsState::ClientStart { .. }) {
            self.start_client(sock)?;
        }
        loop {
            match self.flush_out(sock) {
                Ok(true) => {}
                Ok(false) => return Err(Error::code(Code::WantWrite)),
                Err(e) => return Err(Error::io(e)),
            }
            if matches!(self.state, HsState::Established) {
                return Ok(());
            }
            let rec = match self.next_record() {
                Ok(Some(r)) => r,
                Ok(None) => {
                    if !self.fill_in(sock)? {
                        return Err(Error::code(Code::ZeroReturn));
                    }
                    continue;
                }
                Err(e) => return Err(self.fail_with(sock, Some(ALERT_DECRYPT_ERROR), e)),
            };
            self.handle_record_during_hs(sock, rec.0, &rec.1)?;
        }
    }

    #[allow(clippy::too_many_lines)]
    fn handle_record_during_hs(
        &mut self,
        sock: &mut TcpStream,
        ct: u8,
        payload: &[u8],
    ) -> Result<(), Error> {
        match ct {
            CT_ALERT => {
                if payload.len() >= 2 {
                    let desc = payload[1];
                    if desc == ALERT_CLOSE_NOTIFY {
                        return Err(Error::code(Code::ZeroReturn));
                    }
                    return Err(self.fail_with(
                        sock,
                        None,
                        ssl_err(reason::ALERT_OFFSET + u64::from(desc)),
                    ));
                }
                return Err(self.fail_with(sock, None, ssl_err(reason::UNEXPECTED_RECORD)));
            }
            CT_CHANGE_CIPHER_SPEC => {
                if matches!(self.read_cipher, RecordCipher::Tls13Gcm { .. }) {
                    // RFC 8446 middlebox compatibility dummy CCS: ignore.
                    return Ok(());
                }
                match std::mem::replace(&mut self.state, HsState::Established) {
                    HsState::ClientTls12WaitServerCcs {
                        master_secret,
                        transcript,
                        pending_read,
                    } => {
                        self.read_cipher = pending_read;
                        self.state = HsState::ClientTls12WaitServerFinished {
                            master_secret,
                            transcript,
                        };
                    }
                    HsState::ServerTls12WaitClientCcs {
                        master_secret,
                        transcript,
                        pending_read,
                        pending_write,
                    } => {
                        self.read_cipher = pending_read;
                        self.state = HsState::ServerTls12WaitClientFinished {
                            master_secret,
                            transcript,
                            pending_write,
                        };
                    }
                    other => {
                        self.state = other;
                        // Ignore middlebox CCS before TLS 1.3 read cipher is active.
                    }
                }
                return Ok(());
            }
            CT_HANDSHAKE => {
                self.hs_buf.extend_from_slice(payload);
            }
            _ => {
                return Err(self.fail_with(
                    sock,
                    Some(ALERT_HANDSHAKE_FAILURE),
                    ssl_err(reason::UNEXPECTED_RECORD),
                ));
            }
        }

        while let Some((ty, body, raw)) = self.next_hs_msg() {
            self.handle_hs_msg(sock, ty, &body, &raw)?;
            if matches!(self.state, HsState::Established) {
                break;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn handle_hs_msg(
        &mut self,
        sock: &mut TcpStream,
        ty: u8,
        body: &[u8],
        raw: &[u8],
    ) -> Result<(), Error> {
        let state = std::mem::replace(&mut self.state, HsState::Established);
        match (state, ty) {
            // ---------------- Client TLS 1.2 ----------------
            (
                HsState::ClientTls12WaitServerHello {
                    cb,
                    client_random,
                    mut transcript,
                    server_random: None,
                },
                HS_SERVER_HELLO,
            ) => {
                if body.len() < 38 || body[0] != 0x03 || body[1] != 0x03 {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_PROTOCOL_VERSION),
                        ssl_err(reason::UNSUPPORTED_PROTOCOL),
                    ));
                }
                let mut sr = [0u8; 32];
                sr.copy_from_slice(&body[2..34]);
                let sid_len = usize::from(body[34]);
                if body.len() < 35 + sid_len + 3 {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::LENGTH_MISMATCH),
                    ));
                }
                let suite = u16::from_be_bytes([body[35 + sid_len], body[36 + sid_len]]);
                if suite != SUITE_TLS12_PSK_AES128_GCM {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::WRONG_CIPHER_RETURNED),
                    ));
                }
                transcript.extend_from_slice(raw);
                self.state = HsState::ClientTls12WaitServerHello {
                    cb,
                    client_random,
                    transcript,
                    server_random: Some(sr),
                };
            }
            (
                HsState::ClientTls12WaitServerHello {
                    cb,
                    client_random,
                    mut transcript,
                    server_random: Some(server_random),
                },
                HS_SERVER_HELLO_DONE,
            ) => {
                transcript.extend_from_slice(raw);
                let secret = match cb(false) {
                    Ok(Some(s)) => s,
                    Ok(None) | Err(()) => {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_HANDSHAKE_FAILURE),
                            ssl_err(reason::UNEXPECTED_MESSAGE),
                        ));
                    }
                };
                // ClientKeyExchange: psk_identity<0..2^16-1>
                let mut cke_body = Vec::with_capacity(2 + secret.identity.len());
                #[allow(clippy::cast_possible_truncation)]
                cke_body.extend_from_slice(&(secret.identity.len() as u16).to_be_bytes());
                cke_body.extend_from_slice(&secret.identity);
                let cke = wrap_handshake(HS_CLIENT_KEY_EXCHANGE, &cke_body);
                transcript.extend_from_slice(&cke);
                self.queue_record(CT_HANDSHAKE, &cke);

                let (ms, cw, sr_c) = tls12_psk_keys(&secret.psk, &client_random, &server_random);
                self.queue_record(CT_CHANGE_CIPHER_SPEC, &[1]);
                self.write_cipher = cw;

                let c_hash = sha256(&transcript);
                let vd = prf_sha256(&ms, b"client finished", &c_hash, 12);
                let fin = wrap_handshake(HS_FINISHED, &vd);
                transcript.extend_from_slice(&fin);
                self.queue_record(CT_HANDSHAKE, &fin);

                self.state = HsState::ClientTls12WaitServerCcs {
                    master_secret: ms,
                    transcript,
                    pending_read: sr_c,
                };
            }
            (
                HsState::ClientTls12WaitServerFinished {
                    master_secret,
                    transcript,
                },
                HS_FINISHED,
            ) => {
                let s_hash = sha256(&transcript);
                let expected = prf_sha256(&master_secret, b"server finished", &s_hash, 12);
                if !ct_eq(body, &expected) {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_DECRYPT_ERROR),
                        ssl_err(reason::DECRYPTION_FAILED_OR_BAD_RECORD_MAC),
                    ));
                }
                self.protocol = Some(0x0303);
                self.state = HsState::Established;
            }

            // ---------------- Client TLS 1.3 ----------------
            (
                HsState::ClientTls13WaitServerHello {
                    psk: _,
                    early_secret,
                    x25519_priv,
                    mut transcript,
                },
                HS_SERVER_HELLO,
            ) => {
                let Some((suite, peer_x25519, selected_psk)) = parse_tls13_server_hello(body)
                else {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::UNEXPECTED_MESSAGE),
                    ));
                };
                if suite != SUITE_TLS13_AES128_GCM || selected_psk != Some(0) {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::WRONG_CIPHER_RETURNED),
                    ));
                }
                transcript.extend_from_slice(raw);
                let ch_sh_hash = sha256(&transcript);
                let derived = derive_secret(&early_secret, b"derived", &sha256(&[]));
                let ikm = match peer_x25519 {
                    Some(pub_bytes) => {
                        let shared = x25519_priv.diffie_hellman(&PublicKey::from(pub_bytes));
                        shared.to_bytes()
                    }
                    None => [0u8; 32],
                };
                let hs_secret = hkdf_extract(&derived, &ikm);
                let c_hs_traffic = derive_secret(&hs_secret, b"c hs traffic", &ch_sh_hash);
                let s_hs_traffic = derive_secret(&hs_secret, b"s hs traffic", &ch_sh_hash);
                let derived2 = derive_secret(&hs_secret, b"derived", &sha256(&[]));
                let master_secret = hkdf_extract(&derived2, &[0u8; 32]);
                self.read_cipher = RecordCipher::tls13_from_secret(&s_hs_traffic);
                self.state = HsState::ClientTls13WaitEncryptedExtensions {
                    master_secret,
                    c_hs_traffic,
                    s_hs_traffic,
                    transcript,
                };
            }
            (
                HsState::ClientTls13WaitEncryptedExtensions {
                    master_secret,
                    c_hs_traffic,
                    s_hs_traffic,
                    mut transcript,
                },
                HS_ENCRYPTED_EXTENSIONS,
            ) => {
                transcript.extend_from_slice(raw);
                self.state = HsState::ClientTls13WaitServerFinished {
                    master_secret,
                    c_hs_traffic,
                    s_hs_traffic,
                    transcript,
                };
            }
            (
                HsState::ClientTls13WaitServerFinished {
                    master_secret,
                    c_hs_traffic,
                    s_hs_traffic,
                    mut transcript,
                },
                HS_FINISHED,
            ) => {
                let s_fin_key = hkdf_expand_label(&s_hs_traffic, b"finished", &[], 32);
                let expected = hmac_sha256(&s_fin_key, &[&sha256(&transcript)]);
                if !ct_eq(body, &expected) {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_DECRYPT_ERROR),
                        ssl_err(reason::DECRYPTION_FAILED_OR_BAD_RECORD_MAC),
                    ));
                }
                transcript.extend_from_slice(raw);
                let sf_hash = sha256(&transcript);
                let c_ap_traffic = derive_secret(&master_secret, b"c ap traffic", &sf_hash);
                let s_ap_traffic = derive_secret(&master_secret, b"s ap traffic", &sf_hash);

                self.write_cipher = RecordCipher::tls13_from_secret(&c_hs_traffic);
                let c_fin_key = hkdf_expand_label(&c_hs_traffic, b"finished", &[], 32);
                let c_vd = hmac_sha256(&c_fin_key, &[&sf_hash]);
                let c_fin = wrap_handshake(HS_FINISHED, &c_vd);
                self.queue_record(CT_HANDSHAKE, &c_fin);

                self.write_cipher = RecordCipher::tls13_from_secret(&c_ap_traffic);
                self.read_cipher = RecordCipher::tls13_from_secret(&s_ap_traffic);
                self.protocol = Some(0x0304);
                self.state = HsState::Established;
            }

            // ---------------- Server (TLS 1.2 & TLS 1.3) ----------------
            (HsState::ServerWaitClientHello { cb, tls12, tls13 }, HS_CLIENT_HELLO) => {
                let Some(ch) = parse_client_hello(body, raw) else {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::LENGTH_MISMATCH),
                    ));
                };
                if tls13 && ch.offers_tls13 && ch.suites.contains(&SUITE_TLS13_AES128_GCM) {
                    let Some((identity, binder, binders_total_len)) = ch.psk_first else {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_HANDSHAKE_FAILURE),
                            ssl_err(reason::UNEXPECTED_MESSAGE),
                        ));
                    };
                    let psk = match cb(&identity) {
                        Ok(Some(p)) => p,
                        Ok(None) => {
                            return Err(self.fail_with(
                                sock,
                                Some(ALERT_UNKNOWN_PSK_IDENTITY),
                                ssl_err(reason::UNEXPECTED_MESSAGE),
                            ));
                        }
                        Err(()) => {
                            return Err(self.fail_with(
                                sock,
                                Some(ALERT_HANDSHAKE_FAILURE),
                                ssl_err(reason::UNEXPECTED_MESSAGE),
                            ));
                        }
                    };
                    let early_secret = hkdf_extract(&[0u8; 32], &psk);
                    let binder_key = derive_secret(&early_secret, b"ext binder", &sha256(&[]));
                    let fin_key = hkdf_expand_label(&binder_key, b"finished", &[], 32);
                    let trunc_len = raw.len().saturating_sub(binders_total_len);
                    let expected_binder = hmac_sha256(&fin_key, &[&sha256(&raw[..trunc_len])]);
                    if !ct_eq(&binder, &expected_binder) {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_DECRYPT_ERROR),
                            ssl_err(reason::DECRYPTION_FAILED_OR_BAD_RECORD_MAC),
                        ));
                    }

                    let server_random = random_bytes::<32>();
                    let (server_x25519_pub, ikm) = if let Some(peer_pub) = ch.x25519_key_share {
                        let priv_k = StaticSecret::from(random_bytes::<32>());
                        let pub_k = PublicKey::from(&priv_k);
                        let shared = priv_k.diffie_hellman(&PublicKey::from(peer_pub));
                        (Some(*pub_k.as_bytes()), shared.to_bytes())
                    } else {
                        (None, [0u8; 32])
                    };

                    let mut sh_body = Vec::with_capacity(128);
                    sh_body.extend_from_slice(&[0x03, 0x03]);
                    sh_body.extend_from_slice(&server_random);
                    #[allow(clippy::cast_possible_truncation)]
                    sh_body.push(ch.session_id.len() as u8);
                    sh_body.extend_from_slice(&ch.session_id);
                    sh_body.extend_from_slice(&SUITE_TLS13_AES128_GCM.to_be_bytes());
                    sh_body.push(0); // compression
                    let mut sh_exts = Vec::new();
                    // supported_versions: 0x0304
                    sh_exts.extend_from_slice(&0x002Bu16.to_be_bytes());
                    sh_exts.extend_from_slice(&2u16.to_be_bytes());
                    sh_exts.extend_from_slice(&[0x03, 0x04]);
                    // pre_shared_key: selected_identity = 0
                    sh_exts.extend_from_slice(&0x0029u16.to_be_bytes());
                    sh_exts.extend_from_slice(&2u16.to_be_bytes());
                    sh_exts.extend_from_slice(&0u16.to_be_bytes());
                    if let Some(pk) = server_x25519_pub {
                        sh_exts.extend_from_slice(&0x0033u16.to_be_bytes());
                        sh_exts.extend_from_slice(&36u16.to_be_bytes());
                        sh_exts.extend_from_slice(&GROUP_X25519.to_be_bytes());
                        sh_exts.extend_from_slice(&32u16.to_be_bytes());
                        sh_exts.extend_from_slice(&pk);
                    }
                    #[allow(clippy::cast_possible_truncation)]
                    sh_body.extend_from_slice(&(sh_exts.len() as u16).to_be_bytes());
                    sh_body.extend_from_slice(&sh_exts);
                    let sh = wrap_handshake(HS_SERVER_HELLO, &sh_body);

                    let mut transcript = raw.to_vec();
                    transcript.extend_from_slice(&sh);
                    self.queue_record(CT_HANDSHAKE, &sh);

                    let ch_sh_hash = sha256(&transcript);
                    let derived = derive_secret(&early_secret, b"derived", &sha256(&[]));
                    let hs_secret = hkdf_extract(&derived, &ikm);
                    let c_hs_traffic = derive_secret(&hs_secret, b"c hs traffic", &ch_sh_hash);
                    let s_hs_traffic = derive_secret(&hs_secret, b"s hs traffic", &ch_sh_hash);
                    let derived2 = derive_secret(&hs_secret, b"derived", &sha256(&[]));
                    let master_secret = hkdf_extract(&derived2, &[0u8; 32]);

                    self.write_cipher = RecordCipher::tls13_from_secret(&s_hs_traffic);
                    let ee = wrap_handshake(HS_ENCRYPTED_EXTENSIONS, &[0, 0]);
                    transcript.extend_from_slice(&ee);
                    self.queue_record(CT_HANDSHAKE, &ee);

                    let s_fin_key = hkdf_expand_label(&s_hs_traffic, b"finished", &[], 32);
                    let s_vd = hmac_sha256(&s_fin_key, &[&sha256(&transcript)]);
                    let s_fin = wrap_handshake(HS_FINISHED, &s_vd);
                    transcript.extend_from_slice(&s_fin);
                    self.queue_record(CT_HANDSHAKE, &s_fin);

                    let sf_hash = sha256(&transcript);
                    let c_ap_traffic = derive_secret(&master_secret, b"c ap traffic", &sf_hash);
                    let s_ap_traffic = derive_secret(&master_secret, b"s ap traffic", &sf_hash);
                    self.write_cipher = RecordCipher::tls13_from_secret(&s_ap_traffic);
                    self.read_cipher = RecordCipher::tls13_from_secret(&c_hs_traffic);
                    self.state = HsState::ServerTls13WaitClientFinished {
                        c_hs_traffic,
                        c_ap_traffic,
                        transcript,
                    };
                } else if tls12 && ch.suites.contains(&SUITE_TLS12_PSK_AES128_GCM) {
                    let server_random = random_bytes::<32>();
                    let mut sh_body = Vec::with_capacity(48);
                    sh_body.extend_from_slice(&[0x03, 0x03]);
                    sh_body.extend_from_slice(&server_random);
                    sh_body.push(0); // session_id len
                    sh_body.extend_from_slice(&SUITE_TLS12_PSK_AES128_GCM.to_be_bytes());
                    sh_body.push(0);
                    let sh = wrap_handshake(HS_SERVER_HELLO, &sh_body);
                    let shd = wrap_handshake(HS_SERVER_HELLO_DONE, &[]);

                    let mut transcript = raw.to_vec();
                    transcript.extend_from_slice(&sh);
                    transcript.extend_from_slice(&shd);
                    self.queue_record(CT_HANDSHAKE, &sh);
                    self.queue_record(CT_HANDSHAKE, &shd);
                    self.state = HsState::ServerTls12WaitClientKeyExchange {
                        cb,
                        client_random: ch.random,
                        server_random,
                        transcript,
                    };
                } else {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::UNSUPPORTED_PROTOCOL),
                    ));
                }
            }
            (
                HsState::ServerTls12WaitClientKeyExchange {
                    cb,
                    client_random,
                    server_random,
                    mut transcript,
                },
                HS_CLIENT_KEY_EXCHANGE,
            ) => {
                if body.len() < 2 {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::LENGTH_MISMATCH),
                    ));
                }
                let id_len = usize::from(u16::from_be_bytes([body[0], body[1]]));
                if body.len() != 2 + id_len {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::LENGTH_MISMATCH),
                    ));
                }
                let identity = &body[2..];
                let psk = match cb(identity) {
                    Ok(Some(p)) => p,
                    Ok(None) => {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_UNKNOWN_PSK_IDENTITY),
                            ssl_err(reason::UNEXPECTED_MESSAGE),
                        ));
                    }
                    Err(()) => {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_HANDSHAKE_FAILURE),
                            ssl_err(reason::UNEXPECTED_MESSAGE),
                        ));
                    }
                };
                transcript.extend_from_slice(raw);
                let (ms, cr_c, sw_c) = tls12_psk_keys(&psk, &client_random, &server_random);
                self.state = HsState::ServerTls12WaitClientCcs {
                    master_secret: ms,
                    transcript,
                    pending_read: cr_c,
                    pending_write: sw_c,
                };
            }
            (
                HsState::ServerTls12WaitClientFinished {
                    master_secret,
                    mut transcript,
                    pending_write,
                },
                HS_FINISHED,
            ) => {
                let c_hash = sha256(&transcript);
                let expected = prf_sha256(&master_secret, b"client finished", &c_hash, 12);
                if !ct_eq(body, &expected) {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_DECRYPT_ERROR),
                        ssl_err(reason::DECRYPTION_FAILED_OR_BAD_RECORD_MAC),
                    ));
                }
                transcript.extend_from_slice(raw);
                self.queue_record(CT_CHANGE_CIPHER_SPEC, &[1]);
                self.write_cipher = pending_write;
                let s_hash = sha256(&transcript);
                let s_vd = prf_sha256(&master_secret, b"server finished", &s_hash, 12);
                let s_fin = wrap_handshake(HS_FINISHED, &s_vd);
                self.queue_record(CT_HANDSHAKE, &s_fin);
                self.protocol = Some(0x0303);
                self.state = HsState::Established;
            }
            (
                HsState::ServerTls13WaitClientFinished {
                    c_hs_traffic,
                    c_ap_traffic,
                    transcript,
                },
                HS_FINISHED,
            ) => {
                let c_fin_key = hkdf_expand_label(&c_hs_traffic, b"finished", &[], 32);
                let expected = hmac_sha256(&c_fin_key, &[&sha256(&transcript)]);
                if !ct_eq(body, &expected) {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_DECRYPT_ERROR),
                        ssl_err(reason::DECRYPTION_FAILED_OR_BAD_RECORD_MAC),
                    ));
                }
                self.read_cipher = RecordCipher::tls13_from_secret(&c_ap_traffic);
                self.protocol = Some(0x0304);
                self.state = HsState::Established;
            }
            _ => {
                return Err(self.fail_with(
                    sock,
                    Some(ALERT_HANDSHAKE_FAILURE),
                    ssl_err(reason::UNEXPECTED_MESSAGE),
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn read(&mut self, sock: &mut TcpStream, buf: &mut [u8]) -> Result<usize, Error> {
        if let Some(errors) = &self.failed {
            return Err(Error {
                code: Code::Ssl,
                io: None,
                errors: errors.clone(),
            });
        }
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if !self.plain_in.is_empty() {
                let n = buf.len().min(self.plain_in.len());
                for slot in &mut buf[..n] {
                    *slot = self.plain_in.pop_front().unwrap_or(0);
                }
                return Ok(n);
            }
            if self.eof {
                return Err(Error::code(Code::ZeroReturn));
            }
            match self.next_record() {
                Ok(Some((CT_APPLICATION_DATA, data))) => {
                    self.plain_in.extend(data);
                }
                Ok(Some((CT_ALERT, data))) => {
                    if data.get(1) == Some(&ALERT_CLOSE_NOTIFY) {
                        self.eof = true;
                        return Err(Error::code(Code::ZeroReturn));
                    }
                    let desc = data.get(1).copied().unwrap_or(ALERT_HANDSHAKE_FAILURE);
                    return Err(self.fail_with(
                        sock,
                        None,
                        ssl_err(reason::ALERT_OFFSET + u64::from(desc)),
                    ));
                }
                Ok(Some(_)) => {}
                Ok(None) => {
                    if !self.fill_in(sock)? {
                        return Err(Error::code(Code::ZeroReturn));
                    }
                }
                Err(e) => return Err(self.fail_with(sock, Some(ALERT_DECRYPT_ERROR), e)),
            }
        }
    }

    pub(crate) fn write(&mut self, sock: &mut TcpStream, buf: &[u8]) -> Result<usize, Error> {
        if let Some(errors) = &self.failed {
            return Err(Error {
                code: Code::Ssl,
                io: None,
                errors: errors.clone(),
            });
        }
        if !buf.is_empty() && self.out_buf.is_empty() {
            for chunk in buf.chunks(16_384) {
                self.queue_record(CT_APPLICATION_DATA, chunk);
            }
        }
        match self.flush_out(sock) {
            Ok(true) => Ok(buf.len()),
            Ok(false) => Err(Error::code(Code::WantWrite)),
            Err(e) => Err(Error::io(e)),
        }
    }

    pub(crate) fn alive(&mut self, sock: &mut TcpStream) -> bool {
        if self.failed.is_some() || self.eof {
            return false;
        }
        if !self.plain_in.is_empty() {
            return true;
        }
        let mut b = [0u8; 1];
        match sock.peek(&mut b) {
            Ok(0) => false,
            Ok(_) => true,
            Err(e) => e.kind() == io::ErrorKind::WouldBlock,
        }
    }

    pub(crate) fn shutdown(&mut self, sock: &mut TcpStream) {
        if !self.shut && self.failed.is_none() {
            self.shut = true;
            self.queue_alert(1, ALERT_CLOSE_NOTIFY);
            let _ = self.flush_out(sock);
        }
    }
}

/// Computes `(master_secret, client_write_cipher, server_write_cipher)` for TLS 1.2 PSK.
fn tls12_psk_keys(
    psk: &[u8],
    client_random: &[u8; 32],
    server_random: &[u8; 32],
) -> (Vec<u8>, RecordCipher, RecordCipher) {
    let mut pms = Vec::with_capacity(4 + 2 * psk.len());
    #[allow(clippy::cast_possible_truncation)]
    let n = (psk.len() as u16).to_be_bytes();
    pms.extend_from_slice(&n);
    pms.resize(pms.len() + psk.len(), 0);
    pms.extend_from_slice(&n);
    pms.extend_from_slice(psk);

    let mut ms_seed = [0u8; 64];
    ms_seed[..32].copy_from_slice(client_random);
    ms_seed[32..].copy_from_slice(server_random);
    let ms = prf_sha256(&pms, b"master secret", &ms_seed, 48);

    let mut kb_seed = [0u8; 64];
    kb_seed[..32].copy_from_slice(server_random);
    kb_seed[32..].copy_from_slice(client_random);
    let kb = prf_sha256(&ms, b"key expansion", &kb_seed, 40);

    let mut ck = [0u8; 16];
    let mut sk = [0u8; 16];
    let mut civ = [0u8; 4];
    let mut siv = [0u8; 4];
    ck.copy_from_slice(&kb[0..16]);
    sk.copy_from_slice(&kb[16..32]);
    civ.copy_from_slice(&kb[32..36]);
    siv.copy_from_slice(&kb[36..40]);
    (
        ms,
        RecordCipher::Tls12Gcm {
            key: ck,
            iv: civ,
            seq: 0,
        },
        RecordCipher::Tls12Gcm {
            key: sk,
            iv: siv,
            seq: 0,
        },
    )
}

struct ParsedClientHello {
    random: [u8; 32],
    session_id: Vec<u8>,
    suites: Vec<u16>,
    offers_tls13: bool,
    x25519_key_share: Option<[u8; 32]>,
    psk_first: Option<(Vec<u8>, Vec<u8>, usize)>,
}

fn parse_client_hello(body: &[u8], _raw: &[u8]) -> Option<ParsedClientHello> {
    if body.len() < 35 {
        return None;
    }
    let mut random = [0u8; 32];
    random.copy_from_slice(&body[2..34]);
    let sid_len = usize::from(body[34]);
    let mut pos = 35 + sid_len;
    if body.len() < pos + 2 {
        return None;
    }
    let session_id = body[35..pos].to_vec();
    let cs_len = usize::from(u16::from_be_bytes([body[pos], body[pos + 1]]));
    pos += 2;
    if cs_len % 2 != 0 || body.len() < pos + cs_len + 1 {
        return None;
    }
    let mut suites = Vec::with_capacity(cs_len / 2);
    for c in body[pos..pos + cs_len].chunks_exact(2) {
        suites.push(u16::from_be_bytes([c[0], c[1]]));
    }
    pos += cs_len;
    let comp_len = usize::from(body[pos]);
    pos += 1 + comp_len;
    let mut offers_tls13 = false;
    let mut x25519_key_share = None;
    let mut psk_first = None;
    if pos + 2 <= body.len() {
        let exts_len = usize::from(u16::from_be_bytes([body[pos], body[pos + 1]]));
        pos += 2;
        let end = (pos + exts_len).min(body.len());
        while pos + 4 <= end {
            let et = u16::from_be_bytes([body[pos], body[pos + 1]]);
            let el = usize::from(u16::from_be_bytes([body[pos + 2], body[pos + 3]]));
            pos += 4;
            if pos + el > end {
                break;
            }
            let ed = &body[pos..pos + el];
            pos += el;
            match et {
                0x002B if !ed.is_empty() => {
                    let vl = usize::from(ed[0]);
                    for c in ed.get(1..1 + vl).unwrap_or(&[]).chunks_exact(2) {
                        if c == [0x03, 0x04] {
                            offers_tls13 = true;
                        }
                    }
                }
                0x0033 if ed.len() >= 2 => {
                    let kl = usize::from(u16::from_be_bytes([ed[0], ed[1]]));
                    let mut kp = 2;
                    let kend = (2 + kl).min(ed.len());
                    while kp + 4 <= kend {
                        let g = u16::from_be_bytes([ed[kp], ed[kp + 1]]);
                        let l = usize::from(u16::from_be_bytes([ed[kp + 2], ed[kp + 3]]));
                        kp += 4;
                        if kp + l > kend {
                            break;
                        }
                        if g == GROUP_X25519 && l == 32 {
                            let mut pk = [0u8; 32];
                            pk.copy_from_slice(&ed[kp..kp + 32]);
                            x25519_key_share = Some(pk);
                        }
                        kp += l;
                    }
                }
                0x0029 if ed.len() >= 4 => {
                    let ids_len = usize::from(u16::from_be_bytes([ed[0], ed[1]]));
                    if 2 + ids_len + 2 <= ed.len() {
                        let ids = &ed[2..2 + ids_len];
                        let binders_part = &ed[2 + ids_len..];
                        let binders_len =
                            usize::from(u16::from_be_bytes([binders_part[0], binders_part[1]]));
                        if ids.len() >= 2 && binders_part.len() >= 2 + binders_len {
                            let id_len = usize::from(u16::from_be_bytes([ids[0], ids[1]]));
                            if 2 + id_len <= ids.len() {
                                let identity = ids[2..2 + id_len].to_vec();
                                let bslice = &binders_part[2..2 + binders_len];
                                if !bslice.is_empty() {
                                    let bl = usize::from(bslice[0]);
                                    if 1 + bl <= bslice.len() {
                                        psk_first = Some((
                                            identity,
                                            bslice[1..1 + bl].to_vec(),
                                            2 + binders_len,
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Some(ParsedClientHello {
        random,
        session_id,
        suites,
        offers_tls13,
        x25519_key_share,
        psk_first,
    })
}

fn parse_tls13_server_hello(body: &[u8]) -> Option<(u16, Option<[u8; 32]>, Option<u16>)> {
    if body.len() < 38 {
        return None;
    }
    let sid_len = usize::from(body[34]);
    let mut pos = 35 + sid_len;
    if body.len() < pos + 5 {
        return None;
    }
    let suite = u16::from_be_bytes([body[pos], body[pos + 1]]);
    pos += 3; // suite + compression
    let exts_len = usize::from(u16::from_be_bytes([body[pos], body[pos + 1]]));
    pos += 2;
    let end = (pos + exts_len).min(body.len());
    let mut is_tls13 = false;
    let mut peer_x25519 = None;
    let mut selected_psk = None;
    while pos + 4 <= end {
        let et = u16::from_be_bytes([body[pos], body[pos + 1]]);
        let el = usize::from(u16::from_be_bytes([body[pos + 2], body[pos + 3]]));
        pos += 4;
        if pos + el > end {
            break;
        }
        let ed = &body[pos..pos + el];
        pos += el;
        match et {
            0x002B if ed == [0x03, 0x04] => is_tls13 = true,
            0x0029 if ed.len() == 2 => {
                selected_psk = Some(u16::from_be_bytes([ed[0], ed[1]]));
            }
            0x0033 if ed.len() == 36 => {
                let g = u16::from_be_bytes([ed[0], ed[1]]);
                let l = usize::from(u16::from_be_bytes([ed[2], ed[3]]));
                if g == GROUP_X25519 && l == 32 {
                    let mut pk = [0u8; 32];
                    pk.copy_from_slice(&ed[4..36]);
                    peer_x25519 = Some(pk);
                }
            }
            _ => {}
        }
    }
    is_tls13.then_some((suite, peer_x25519, selected_psk))
}
