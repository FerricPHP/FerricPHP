// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Pure-Rust TLS 1.0 (RFC 2246) and TLS 1.1 (RFC 4346) client and server
//! support, plus multi-version client negotiation (TLS 1.0–1.3) and server
//! ClientHello peeking that upgrades TLS 1.2/1.3 connections seamlessly to
//! `rustls::ServerConnection`.
//!
//! Only used when `tls10 || tls11` is enabled (which requires
//! `security_level < 2`). Default `security_level >= 2` connections stay
//! exclusively on `rustls`.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use rustls::client::danger::ServerCertVerifier as _;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::sign::SigningKey as _;
use rustls::{ServerConfig, ServerConnection, SignatureScheme};
use x25519_dalek::{PublicKey, StaticSecret};

use super::{provider, reason, ssl_err, verify, Code, Error};
use crate::evp::digest::{HmacKey, MdAlg};
use crate::evp::{Cipher, CipherCtx, EVP_CTRL_AEAD_GET_TAG, EVP_CTRL_AEAD_SET_TAG};
use crate::pk::{rsa, Key, Pkey};

const VER_TLS10: u16 = 0x0301;
const VER_TLS11: u16 = 0x0302;
const VER_TLS12: u16 = 0x0303;
const VER_TLS13: u16 = 0x0304;

/// `TLS_RSA_WITH_AES_128_CBC_SHA` (RFC 3268).
const SUITE_RSA_AES128_SHA: u16 = 0x002F;
/// `TLS_RSA_WITH_AES_256_CBC_SHA` (RFC 3268).
const SUITE_RSA_AES256_SHA: u16 = 0x0035;
/// `TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256` (RFC 5289).
const SUITE_ECDHE_RSA_AES128_GCM: u16 = 0xC02F;
/// `TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256` (RFC 5289).
const SUITE_ECDHE_ECDSA_AES128_GCM: u16 = 0xC02B;
/// `TLS_AES_128_GCM_SHA256` (RFC 8446).
const SUITE_TLS13_AES128_GCM: u16 = 0x1301;

const GROUP_X25519: u16 = 0x001D;

const CT_CHANGE_CIPHER_SPEC: u8 = 20;
const CT_ALERT: u8 = 21;
const CT_HANDSHAKE: u8 = 22;
const CT_APPLICATION_DATA: u8 = 23;

const HS_CLIENT_HELLO: u8 = 1;
const HS_SERVER_HELLO: u8 = 2;
const HS_NEW_SESSION_TICKET: u8 = 4;
const HS_ENCRYPTED_EXTENSIONS: u8 = 8;
const HS_CERTIFICATE: u8 = 11;
const HS_SERVER_KEY_EXCHANGE: u8 = 12;
const HS_CERTIFICATE_REQUEST: u8 = 13;
const HS_SERVER_HELLO_DONE: u8 = 14;
const HS_CERTIFICATE_VERIFY: u8 = 15;
const HS_CLIENT_KEY_EXCHANGE: u8 = 16;
const HS_FINISHED: u8 = 20;

const ALERT_CLOSE_NOTIFY: u8 = 0;
const ALERT_UNEXPECTED_MESSAGE: u8 = 10;
const ALERT_BAD_RECORD_MAC: u8 = 20;
const ALERT_HANDSHAKE_FAILURE: u8 = 40;
const ALERT_DECRYPT_ERROR: u8 = 51;
const ALERT_PROTOCOL_VERSION: u8 = 70;

/// Result of driving a [`LegacyConn`] handshake step.
pub(crate) enum LegacyStep {
    /// Handshake finished on the legacy engine.
    Done,
    /// Server negotiated TLS 1.2 or TLS 1.3 and fed the buffered
    /// `ClientHello` into `rustls::ServerConnection`.
    UpgradeToRustls(Box<ServerConnection>),
}

/// Configuration for a legacy-capable client connection.
pub(crate) struct LegacyClientInit {
    pub tls10: bool,
    pub tls11: bool,
    pub tls12: bool,
    pub tls13: bool,
    pub sni: Option<String>,
    pub alpn: Vec<Vec<u8>>,
    pub verifier: Arc<verify::ServerVerifier>,
    pub cert: Option<(Vec<Vec<u8>>, Vec<u8>)>,
}

/// Configuration for a legacy-capable server connection.
pub(crate) struct LegacyServerInit {
    pub tls10: bool,
    pub tls11: bool,
    pub tls12: bool,
    pub tls13: bool,
    pub alpn: Vec<Vec<u8>>,
    pub default_cert: Option<(Vec<Vec<u8>>, Vec<u8>)>,
    pub sni_certs: Vec<(String, (Vec<Vec<u8>>, Vec<u8>))>,
    pub rustls_config: Arc<ServerConfig>,
}

// ---------------------------------------------------------------------------
// Crypto helpers
// ---------------------------------------------------------------------------

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    let _ = getrandom::fill(&mut b);
    b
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

fn md5(data: &[u8]) -> [u8; 16] {
    let d = MdAlg::Md5.digest_of(&[data]);
    let mut out = [0u8; 16];
    out.copy_from_slice(&d);
    out
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let d = MdAlg::Sha1.digest_of(&[data]);
    let mut out = [0u8; 20];
    out.copy_from_slice(&d);
    out
}

fn sha256(data: &[u8]) -> [u8; 32] {
    let d = MdAlg::Sha256.digest_of(&[data]);
    let mut out = [0u8; 32];
    out.copy_from_slice(&d);
    out
}

fn hmac_md5(key: &[u8], parts: &[&[u8]]) -> [u8; 16] {
    let k = HmacKey::new(MdAlg::Md5, key).unwrap_or_else(|| unreachable!("MD5 is not XOF"));
    let d = k.sign(parts);
    let mut out = [0u8; 16];
    out.copy_from_slice(&d);
    out
}

fn hmac_sha1(key: &[u8], parts: &[&[u8]]) -> [u8; 20] {
    let k = HmacKey::new(MdAlg::Sha1, key).unwrap_or_else(|| unreachable!("SHA-1 is not XOF"));
    let d = k.sign(parts);
    let mut out = [0u8; 20];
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

/// TLS 1.0 / 1.1 `P_MD5(S1, label||seed) XOR P_SHA1(S2, label||seed)`.
fn prf_tls10(secret: &[u8], label: &[u8], seed: &[u8], out_len: usize) -> Vec<u8> {
    let half = secret.len().div_ceil(2);
    let s1 = &secret[..half];
    let s2 = &secret[secret.len() - half..];
    let mut full_seed = Vec::with_capacity(label.len() + seed.len());
    full_seed.extend_from_slice(label);
    full_seed.extend_from_slice(seed);

    let mut md5_out = Vec::with_capacity(out_len + 16);
    let mut a = hmac_md5(s1, &[&full_seed]);
    while md5_out.len() < out_len {
        md5_out.extend_from_slice(&hmac_md5(s1, &[&a, &full_seed]));
        a = hmac_md5(s1, &[&a]);
    }
    md5_out.truncate(out_len);

    let mut sha_out = Vec::with_capacity(out_len + 20);
    let mut a = hmac_sha1(s2, &[&full_seed]);
    while sha_out.len() < out_len {
        sha_out.extend_from_slice(&hmac_sha1(s2, &[&a, &full_seed]));
        a = hmac_sha1(s2, &[&a]);
    }
    for (m, s) in md5_out.iter_mut().zip(sha_out.iter()) {
        *m ^= *s;
    }
    md5_out
}

/// TLS 1.2 `P_SHA256(secret, label||seed)`.
fn prf_tls12(secret: &[u8], label: &[u8], seed: &[u8], out_len: usize) -> Vec<u8> {
    let mut full_seed = Vec::with_capacity(label.len() + seed.len());
    full_seed.extend_from_slice(label);
    full_seed.extend_from_slice(seed);
    let mut out = Vec::with_capacity(out_len + 32);
    let mut a = hmac_sha256(secret, &[&full_seed]);
    while out.len() < out_len {
        out.extend_from_slice(&hmac_sha256(secret, &[&a, &full_seed]));
        a = hmac_sha256(secret, &[&a]);
    }
    out.truncate(out_len);
    out
}

fn prf(version: u16, secret: &[u8], label: &[u8], seed: &[u8], out_len: usize) -> Vec<u8> {
    if version >= VER_TLS12 {
        prf_tls12(secret, label, seed, out_len)
    } else {
        prf_tls10(secret, label, seed, out_len)
    }
}

fn finished_verify_data(version: u16, master: &[u8], label: &[u8], transcript: &[u8]) -> [u8; 12] {
    let v = if version >= VER_TLS12 {
        let h = sha256(transcript);
        prf_tls12(master, label, &h, 12)
    } else {
        let mut h = [0u8; 36];
        h[..16].copy_from_slice(&md5(transcript));
        h[16..].copy_from_slice(&sha1(transcript));
        prf_tls10(master, label, &h, 12)
    };
    let mut out = [0u8; 12];
    out.copy_from_slice(&v);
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

#[derive(Clone)]
enum AesKey {
    Aes128(aes::Aes128),
    Aes256(aes::Aes256),
}

impl AesKey {
    fn new(key: &[u8]) -> Option<Self> {
        match key.len() {
            16 => Some(Self::Aes128(aes::Aes128::new_from_slice(key).ok()?)),
            32 => Some(Self::Aes256(aes::Aes256::new_from_slice(key).ok()?)),
            _ => None,
        }
    }

    fn encrypt_cbc(&self, iv: &[u8; 16], data: &mut [u8]) -> [u8; 16] {
        let mut prev = *iv;
        for chunk in data.chunks_exact_mut(16) {
            for (b, p) in chunk.iter_mut().zip(prev.iter()) {
                *b ^= *p;
            }
            let block = GenericArray::from_mut_slice(chunk);
            match self {
                Self::Aes128(c) => c.encrypt_block(block),
                Self::Aes256(c) => c.encrypt_block(block),
            }
            prev.copy_from_slice(chunk);
        }
        prev
    }

    fn decrypt_cbc(&self, iv: &[u8; 16], data: &mut [u8]) -> [u8; 16] {
        let mut prev = *iv;
        for chunk in data.chunks_exact_mut(16) {
            let mut ct_block = [0u8; 16];
            ct_block.copy_from_slice(chunk);
            let block = GenericArray::from_mut_slice(chunk);
            match self {
                Self::Aes128(c) => c.decrypt_block(block),
                Self::Aes256(c) => c.decrypt_block(block),
            }
            for (b, p) in chunk.iter_mut().zip(prev.iter()) {
                *b ^= *p;
            }
            prev = ct_block;
        }
        prev
    }
}

// ---------------------------------------------------------------------------
// Record cipher layer (Plain, TLS 1.0/1.1/1.2 AES-CBC-SHA, TLS 1.2/1.3 GCM)
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum RecordCipher {
    None {
        record_ver: [u8; 2],
    },
    CbcSha {
        record_ver: [u8; 2],
        explicit_iv: bool,
        mac_key: [u8; 20],
        aes: AesKey,
        iv: [u8; 16],
        seq: u64,
    },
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
    fn plain(ver: u16) -> Self {
        let rv = if ver >= VER_TLS12 {
            [0x03, 0x03]
        } else {
            ver.to_be_bytes()
        };
        Self::None { record_ver: rv }
    }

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
            Self::None { record_ver } => {
                let mut rec = Vec::with_capacity(5 + plain.len());
                rec.push(content_type);
                rec.extend_from_slice(record_ver);
                #[allow(clippy::cast_possible_truncation)]
                rec.extend_from_slice(&(plain.len() as u16).to_be_bytes());
                rec.extend_from_slice(plain);
                Some(rec)
            }
            Self::CbcSha {
                record_ver,
                explicit_iv,
                mac_key,
                aes,
                iv,
                seq,
            } => {
                #[allow(clippy::cast_possible_truncation)]
                let plain_len_be = (plain.len() as u16).to_be_bytes();
                let seq_be = seq.to_be_bytes();
                let mac = hmac_sha1(
                    mac_key,
                    &[&seq_be, &[content_type], record_ver, &plain_len_be, plain],
                );
                let body_len = plain.len() + 20;
                let rem = (body_len + 1) % 16;
                let pad_len = (16 - rem) % 16;
                let mut buf = Vec::with_capacity(body_len + pad_len + 1);
                buf.extend_from_slice(plain);
                buf.extend_from_slice(&mac);
                #[allow(clippy::cast_possible_truncation)]
                buf.resize(body_len + pad_len + 1, pad_len as u8);

                let (prefix_iv, use_iv) = if *explicit_iv {
                    let fresh = random_bytes::<16>();
                    (Some(fresh), fresh)
                } else {
                    (None, *iv)
                };
                let next_iv = aes.encrypt_cbc(&use_iv, &mut buf);
                if !*explicit_iv {
                    *iv = next_iv;
                }
                *seq += 1;

                let payload_len = buf.len() + if prefix_iv.is_some() { 16 } else { 0 };
                let mut rec = Vec::with_capacity(5 + payload_len);
                rec.push(content_type);
                rec.extend_from_slice(record_ver);
                #[allow(clippy::cast_possible_truncation)]
                rec.extend_from_slice(&(payload_len as u16).to_be_bytes());
                if let Some(piv) = prefix_iv {
                    rec.extend_from_slice(&piv);
                }
                rec.extend_from_slice(&buf);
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
                let mut rec = Vec::with_capacity(5 + 8 + ct.len());
                rec.push(content_type);
                rec.extend_from_slice(&[0x03, 0x03]);
                #[allow(clippy::cast_possible_truncation)]
                rec.extend_from_slice(&((8 + ct.len()) as u16).to_be_bytes());
                rec.extend_from_slice(&exp_nonce);
                rec.extend_from_slice(&ct);
                Some(rec)
            }
            Self::Tls13Gcm { key, iv, seq } => {
                let mut inner = Vec::with_capacity(plain.len() + 1);
                inner.extend_from_slice(plain);
                inner.push(content_type);
                let total_len = inner.len() + 16;
                let mut nonce = *iv;
                let seq_b = seq.to_be_bytes();
                for i in 0..8 {
                    nonce[4 + i] ^= seq_b[i];
                }
                #[allow(clippy::cast_possible_truncation)]
                let len_b = (total_len as u16).to_be_bytes();
                let aad = [CT_APPLICATION_DATA, 0x03, 0x03, len_b[0], len_b[1]];
                let ct = aes128_gcm_seal(key, &nonce, &aad, &inner)?;
                *seq += 1;
                let mut rec = Vec::with_capacity(5 + ct.len());
                rec.extend_from_slice(&aad);
                rec.extend_from_slice(&ct);
                Some(rec)
            }
        }
    }

    fn decrypt(&mut self, content_type: u8, payload: &[u8]) -> Option<(u8, Vec<u8>)> {
        match self {
            Self::None { .. } => Some((content_type, payload.to_vec())),
            Self::CbcSha {
                record_ver,
                explicit_iv,
                mac_key,
                aes,
                iv,
                seq,
            } => {
                if payload.len() % 16 != 0 {
                    return None;
                }
                let (use_iv, mut buf) = if *explicit_iv {
                    if payload.len() < 32 {
                        return None;
                    }
                    let mut eiv = [0u8; 16];
                    eiv.copy_from_slice(&payload[..16]);
                    (eiv, payload[16..].to_vec())
                } else {
                    if payload.len() < 32 {
                        return None;
                    }
                    (*iv, payload.to_vec())
                };
                let next_iv = aes.decrypt_cbc(&use_iv, &mut buf);
                if !*explicit_iv {
                    *iv = next_iv;
                }
                let pad_val = usize::from(*buf.last()?);
                let pad_total = pad_val + 1;
                if pad_total + 20 > buf.len() {
                    return None;
                }
                // Verify all padding bytes equal pad_val.
                let pad_start = buf.len() - pad_total;
                #[allow(clippy::cast_possible_truncation)]
                let pad_byte = pad_val as u8;
                let mut pad_bad = 0u8;
                for &b in &buf[pad_start..] {
                    pad_bad |= b ^ pad_byte;
                }
                if pad_bad != 0 {
                    return None;
                }
                let plain_len = pad_start - 20;
                let (plain, mac) = buf[..pad_start].split_at(plain_len);
                #[allow(clippy::cast_possible_truncation)]
                let plain_len_be = (plain_len as u16).to_be_bytes();
                let seq_be = seq.to_be_bytes();
                let expected = hmac_sha1(
                    mac_key,
                    &[&seq_be, &[content_type], record_ver, &plain_len_be, plain],
                );
                if !ct_eq(mac, &expected) {
                    return None;
                }
                *seq += 1;
                Some((content_type, plain.to_vec()))
            }
            Self::Tls12Gcm { key, iv, seq } => {
                if payload.len() < 8 + 16 {
                    return None;
                }
                let (exp_nonce, ct) = payload.split_at(8);
                let mut nonce = [0u8; 12];
                nonce[..4].copy_from_slice(iv);
                nonce[4..].copy_from_slice(exp_nonce);
                let plain_len = ct.len() - 16;
                let mut aad = [0u8; 13];
                aad[..8].copy_from_slice(&seq.to_be_bytes());
                aad[8] = content_type;
                aad[9] = 0x03;
                aad[10] = 0x03;
                #[allow(clippy::cast_possible_truncation)]
                aad[11..13].copy_from_slice(&(plain_len as u16).to_be_bytes());
                let plain = aes128_gcm_open(key, &nonce, &aad, ct)?;
                *seq += 1;
                Some((content_type, plain))
            }
            Self::Tls13Gcm { key, iv, seq } => {
                if content_type != CT_APPLICATION_DATA {
                    return Some((content_type, payload.to_vec()));
                }
                let mut nonce = *iv;
                let seq_b = seq.to_be_bytes();
                for i in 0..8 {
                    nonce[4 + i] ^= seq_b[i];
                }
                #[allow(clippy::cast_possible_truncation)]
                let len_b = (payload.len() as u16).to_be_bytes();
                let aad = [CT_APPLICATION_DATA, 0x03, 0x03, len_b[0], len_b[1]];
                let mut inner = aes128_gcm_open(key, &nonce, &aad, payload)?;
                *seq += 1;
                while inner.last() == Some(&0) {
                    inner.pop();
                }
                let inner_ct = inner.pop()?;
                Some((inner_ct, inner))
            }
        }
    }
}

fn cbc_sha_keys(
    version: u16,
    suite: u16,
    pms: &[u8],
    client_random: &[u8; 32],
    server_random: &[u8; 32],
) -> Option<(Vec<u8>, RecordCipher, RecordCipher)> {
    let mut ms_seed = [0u8; 64];
    ms_seed[..32].copy_from_slice(client_random);
    ms_seed[32..].copy_from_slice(server_random);
    let ms = prf(version, pms, b"master secret", &ms_seed, 48);

    let key_len = match suite {
        SUITE_RSA_AES128_SHA => 16usize,
        SUITE_RSA_AES256_SHA => 32usize,
        _ => return None,
    };
    let kb_len = 2 * (20 + key_len + 16);
    let mut kb_seed = [0u8; 64];
    kb_seed[..32].copy_from_slice(server_random);
    kb_seed[32..].copy_from_slice(client_random);
    let kb = prf(version, &ms, b"key expansion", &kb_seed, kb_len);

    let mut pos = 0;
    let mut c_mac = [0u8; 20];
    c_mac.copy_from_slice(&kb[pos..pos + 20]);
    pos += 20;
    let mut s_mac = [0u8; 20];
    s_mac.copy_from_slice(&kb[pos..pos + 20]);
    pos += 20;
    let c_aes = AesKey::new(&kb[pos..pos + key_len])?;
    pos += key_len;
    let s_aes = AesKey::new(&kb[pos..pos + key_len])?;
    pos += key_len;
    let mut c_iv = [0u8; 16];
    c_iv.copy_from_slice(&kb[pos..pos + 16]);
    pos += 16;
    let mut s_iv = [0u8; 16];
    s_iv.copy_from_slice(&kb[pos..pos + 16]);

    let record_ver = version.to_be_bytes();
    let explicit_iv = version >= VER_TLS11;
    Some((
        ms,
        RecordCipher::CbcSha {
            record_ver,
            explicit_iv,
            mac_key: c_mac,
            aes: c_aes,
            iv: c_iv,
            seq: 0,
        },
        RecordCipher::CbcSha {
            record_ver,
            explicit_iv,
            mac_key: s_mac,
            aes: s_aes,
            iv: s_iv,
            seq: 0,
        },
    ))
}

fn tls12_gcm_keys(
    pms: &[u8],
    client_random: &[u8; 32],
    server_random: &[u8; 32],
) -> (Vec<u8>, RecordCipher, RecordCipher) {
    let mut ms_seed = [0u8; 64];
    ms_seed[..32].copy_from_slice(client_random);
    ms_seed[32..].copy_from_slice(server_random);
    let ms = prf_tls12(pms, b"master secret", &ms_seed, 48);

    let mut kb_seed = [0u8; 64];
    kb_seed[..32].copy_from_slice(server_random);
    kb_seed[32..].copy_from_slice(client_random);
    let kb = prf_tls12(&ms, b"key expansion", &kb_seed, 40);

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

// ---------------------------------------------------------------------------
// Handshake message helpers & parsers
// ---------------------------------------------------------------------------

fn wrap_handshake(hs_type: u8, body: &[u8]) -> Vec<u8> {
    let len = body.len();
    let mut out = Vec::with_capacity(4 + len);
    out.push(hs_type);
    #[allow(clippy::cast_possible_truncation)]
    {
        out.push(((len >> 16) & 0xFF) as u8);
        out.push(((len >> 8) & 0xFF) as u8);
        out.push((len & 0xFF) as u8);
    }
    out.extend_from_slice(body);
    out
}

fn push_u24(dst: &mut Vec<u8>, n: usize) {
    #[allow(clippy::cast_possible_truncation)]
    {
        dst.push(((n >> 16) & 0xFF) as u8);
        dst.push(((n >> 8) & 0xFF) as u8);
        dst.push((n & 0xFF) as u8);
    }
}

fn read_u24(b: &[u8]) -> usize {
    (usize::from(b[0]) << 16) | (usize::from(b[1]) << 8) | usize::from(b[2])
}

/// Checks whether `in_buf` holds enough TLS handshake records to form the full
/// first `ClientHello` message without consuming `in_buf`.
/// Returns `Ok(Some(raw_ch_msg))` when complete, `Ok(None)` when more bytes
/// are needed, or `Err(alert)` on malformed/non-handshake record.
fn peek_client_hello_message(in_buf: &[u8]) -> Result<Option<Vec<u8>>, u8> {
    let mut pos = 0usize;
    let mut hs_bytes = Vec::new();
    let mut target_len: Option<usize> = None;
    loop {
        if pos + 5 > in_buf.len() {
            return Ok(None);
        }
        let ct = in_buf[pos];
        let rec_len = usize::from(u16::from_be_bytes([in_buf[pos + 3], in_buf[pos + 4]]));
        if ct != CT_HANDSHAKE {
            return Err(ALERT_UNEXPECTED_MESSAGE);
        }
        if rec_len > 16_384 + 2048 {
            return Err(ALERT_HANDSHAKE_FAILURE);
        }
        if pos + 5 + rec_len > in_buf.len() {
            return Ok(None);
        }
        hs_bytes.extend_from_slice(&in_buf[pos + 5..pos + 5 + rec_len]);
        pos += 5 + rec_len;
        if target_len.is_none() && hs_bytes.len() >= 4 {
            if hs_bytes[0] != HS_CLIENT_HELLO {
                return Err(ALERT_UNEXPECTED_MESSAGE);
            }
            target_len = Some(4 + read_u24(&hs_bytes[1..4]));
        }
        if let Some(need) = target_len {
            if hs_bytes.len() >= need {
                hs_bytes.truncate(need);
                return Ok(Some(hs_bytes));
            }
        }
    }
}

struct ParsedClientHello {
    legacy_version: u16,
    random: [u8; 32],
    session_id: Vec<u8>,
    suites: Vec<u16>,
    supported_versions: Option<Vec<u16>>,
    sni: Option<String>,
    alpn: Vec<Vec<u8>>,
    reneg_info: bool,
}

fn parse_client_hello(body: &[u8]) -> Option<ParsedClientHello> {
    if body.len() < 35 {
        return None;
    }
    let legacy_version = u16::from_be_bytes([body[0], body[1]]);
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

    let mut supported_versions = None;
    let mut sni = None;
    let mut alpn = Vec::new();
    let mut reneg_info = suites.contains(&0x00FF);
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
                // server_name (SNI)
                0x0000 if ed.len() >= 5 => {
                    let list_len = usize::from(u16::from_be_bytes([ed[0], ed[1]]));
                    let mut sp = 2;
                    let send = (2 + list_len).min(ed.len());
                    while sp + 3 <= send {
                        let name_type = ed[sp];
                        let name_len = usize::from(u16::from_be_bytes([ed[sp + 1], ed[sp + 2]]));
                        sp += 3;
                        if sp + name_len > send {
                            break;
                        }
                        if name_type == 0 {
                            if let Ok(s) = std::str::from_utf8(&ed[sp..sp + name_len]) {
                                sni = Some(s.to_string());
                            }
                        }
                        sp += name_len;
                    }
                }
                // ALPN
                0x0010 if ed.len() >= 2 => {
                    let list_len = usize::from(u16::from_be_bytes([ed[0], ed[1]]));
                    let mut ap = 2;
                    let aend = (2 + list_len).min(ed.len());
                    while ap < aend {
                        let l = usize::from(ed[ap]);
                        ap += 1;
                        if ap + l > aend {
                            break;
                        }
                        alpn.push(ed[ap..ap + l].to_vec());
                        ap += l;
                    }
                }
                // supported_versions
                0x002B if !ed.is_empty() => {
                    let vl = usize::from(ed[0]);
                    let mut vs = Vec::new();
                    for c in ed.get(1..1 + vl).unwrap_or(&[]).chunks_exact(2) {
                        vs.push(u16::from_be_bytes([c[0], c[1]]));
                    }
                    supported_versions = Some(vs);
                }
                // renegotiation_info (RFC 5746)
                0xFF01 => {
                    reneg_info = true;
                }
                _ => {}
            }
        }
    }
    Some(ParsedClientHello {
        legacy_version,
        random,
        session_id,
        suites,
        supported_versions,
        sni,
        alpn,
        reneg_info,
    })
}

struct ParsedServerHello {
    version: u16,
    random: [u8; 32],
    suite: u16,
    x25519_key_share: Option<[u8; 32]>,
    alpn: Option<Vec<u8>>,
}

fn parse_server_hello(body: &[u8]) -> Option<ParsedServerHello> {
    if body.len() < 38 {
        return None;
    }
    let mut version = u16::from_be_bytes([body[0], body[1]]);
    let mut random = [0u8; 32];
    random.copy_from_slice(&body[2..34]);
    let sid_len = usize::from(body[34]);
    let mut pos = 35 + sid_len;
    if body.len() < pos + 3 {
        return None;
    }
    let suite = u16::from_be_bytes([body[pos], body[pos + 1]]);
    let comp = body[pos + 2];
    if comp != 0 {
        return None;
    }
    pos += 3;
    let mut x25519_key_share = None;
    let mut alpn = None;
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
                0x002B if ed.len() == 2 => {
                    version = u16::from_be_bytes([ed[0], ed[1]]);
                }
                0x0033 if ed.len() == 36 => {
                    let g = u16::from_be_bytes([ed[0], ed[1]]);
                    let l = usize::from(u16::from_be_bytes([ed[2], ed[3]]));
                    if g == GROUP_X25519 && l == 32 {
                        let mut pk = [0u8; 32];
                        pk.copy_from_slice(&ed[4..36]);
                        x25519_key_share = Some(pk);
                    }
                }
                0x0010 if ed.len() >= 3 => {
                    let list_len = usize::from(u16::from_be_bytes([ed[0], ed[1]]));
                    if 2 + list_len <= ed.len() && list_len >= 1 {
                        let pl = usize::from(ed[2]);
                        if 3 + pl <= ed.len() {
                            alpn = Some(ed[3..3 + pl].to_vec());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Some(ParsedServerHello {
        version,
        random,
        suite,
        x25519_key_share,
        alpn,
    })
}

fn parse_alpn_from_ee(body: &[u8]) -> Option<Vec<u8>> {
    if body.len() < 2 {
        return None;
    }
    let exts_len = usize::from(u16::from_be_bytes([body[0], body[1]]));
    let mut pos = 2;
    let end = (2 + exts_len).min(body.len());
    while pos + 4 <= end {
        let et = u16::from_be_bytes([body[pos], body[pos + 1]]);
        let el = usize::from(u16::from_be_bytes([body[pos + 2], body[pos + 3]]));
        pos += 4;
        if pos + el > end {
            break;
        }
        let ed = &body[pos..pos + el];
        pos += el;
        if et == 0x0010 && ed.len() >= 3 {
            let pl = usize::from(ed[2]);
            if 3 + pl <= ed.len() {
                return Some(ed[3..3 + pl].to_vec());
            }
        }
    }
    None
}

fn parse_tls12_cert_chain(body: &[u8]) -> Option<Vec<Vec<u8>>> {
    if body.len() < 3 {
        return None;
    }
    let total = read_u24(&body[..3]);
    if 3 + total > body.len() {
        return None;
    }
    let mut pos = 3;
    let end = 3 + total;
    let mut chain = Vec::new();
    while pos < end {
        if pos + 3 > end {
            return None;
        }
        let clen = read_u24(&body[pos..pos + 3]);
        pos += 3;
        if pos + clen > end {
            return None;
        }
        chain.push(body[pos..pos + clen].to_vec());
        pos += clen;
    }
    Some(chain)
}

fn parse_tls13_cert_chain(body: &[u8]) -> Option<Vec<Vec<u8>>> {
    if body.is_empty() {
        return None;
    }
    let ctx_len = usize::from(body[0]);
    let mut pos = 1 + ctx_len;
    if pos + 3 > body.len() {
        return None;
    }
    let total = read_u24(&body[pos..pos + 3]);
    pos += 3;
    let end = pos + total;
    if end > body.len() {
        return None;
    }
    let mut chain = Vec::new();
    while pos < end {
        if pos + 3 > end {
            return None;
        }
        let clen = read_u24(&body[pos..pos + 3]);
        pos += 3;
        if pos + clen + 2 > end {
            return None;
        }
        chain.push(body[pos..pos + clen].to_vec());
        pos += clen;
        let elen = usize::from(u16::from_be_bytes([body[pos], body[pos + 1]]));
        pos += 2;
        if pos + elen > end {
            return None;
        }
        pos += elen;
    }
    Some(chain)
}

fn is_rustls_tls13_suite(s: u16) -> bool {
    matches!(s, 0x1301 | 0x1302 | 0x1303)
}

fn is_rustls_tls12_suite(s: u16) -> bool {
    matches!(s, 0xC02F | 0xC02B | 0xC030 | 0xC02C | 0xCCA9 | 0xCCA8)
}

fn rsa_key_from_cert(der: &[u8]) -> Option<rsa::RsaKey> {
    let mark = crate::pk::err::set_mark();
    let k = crate::cert::decode_canonical(der)
        .and_then(|c| crate::cert::verify::get0_pubkey(&c))
        .and_then(|p| match p.key() {
            Key::Rsa(r) => Some(r.clone()),
            _ => None,
        });
    crate::pk::err::pop_to_mark(mark);
    k
}

fn rsa_key_from_pkcs8(pkcs8: &[u8]) -> Option<rsa::RsaKey> {
    let mark = crate::pk::err::set_mark();
    let k = Pkey::from_pkcs8(pkcs8).and_then(|p| match p.key() {
        Key::Rsa(r) => Some(r.clone()),
        _ => None,
    });
    crate::pk::err::pop_to_mark(mark);
    k
}

// ---------------------------------------------------------------------------
// Connection state machine
// ---------------------------------------------------------------------------

enum Handshake {
    ClientStart(ClientStartState),
    ClientWaitServerHello {
        tls10: bool,
        tls11: bool,
        tls12: bool,
        tls13: bool,
        ch_legacy_ver: u16,
        client_random: [u8; 32],
        x25519_sec: Option<StaticSecret>,
        verifier: Arc<verify::ServerVerifier>,
        cert: Option<(Vec<Vec<u8>>, Vec<u8>)>,
        transcript: Vec<u8>,
    },
    /// TLS 1.0 / 1.1 / 1.2 after ServerHello: waiting for Certificate,
    /// optional ServerKeyExchange / CertificateRequest, and ServerHelloDone.
    ClientLegacyWaitDone {
        version: u16,
        suite: u16,
        ch_legacy_ver: u16,
        client_random: [u8; 32],
        server_random: [u8; 32],
        verifier: Arc<verify::ServerVerifier>,
        cert: Option<(Vec<Vec<u8>>, Vec<u8>)>,
        transcript: Vec<u8>,
        server_chain: Vec<Vec<u8>>,
        server_ecdhe_x25519: Option<[u8; 32]>,
        cert_requested: bool,
    },
    ClientLegacyWaitCcs {
        version: u16,
        master: Vec<u8>,
        pending_read: RecordCipher,
        transcript: Vec<u8>,
    },
    ClientLegacyWaitFinished {
        version: u16,
        master: Vec<u8>,
        transcript: Vec<u8>,
    },
    /// TLS 1.3 after ServerHello: reading EncryptedExtensions,
    /// optional CertificateRequest, Certificate, CertificateVerify, Finished.
    ClientTls13WaitServerFlight {
        c_hs: [u8; 32],
        s_hs: [u8; 32],
        hs_secret: [u8; 32],
        verifier: Arc<verify::ServerVerifier>,
        cert: Option<(Vec<Vec<u8>>, Vec<u8>)>,
        transcript: Vec<u8>,
        server_chain: Vec<Vec<u8>>,
        got_ee: bool,
        got_cert: bool,
        got_cv: bool,
        cert_req_context: Option<Vec<u8>>,
    },
    /// Server waiting for the complete first ClientHello record(s).
    ServerPeekClientHello {
        init: Box<LegacyServerInit>,
    },
    /// Server handling TLS 1.0 / 1.1 / 1.2 RSA-CBC-SHA: waiting for ClientKeyExchange.
    ServerWaitCke {
        version: u16,
        suite: u16,
        ch_legacy_ver: u16,
        client_random: [u8; 32],
        server_random: [u8; 32],
        rsa_key: rsa::RsaKey,
        transcript: Vec<u8>,
    },
    ServerWaitCcs {
        version: u16,
        master: Vec<u8>,
        pending_read: RecordCipher,
        pending_write: RecordCipher,
        transcript: Vec<u8>,
    },
    ServerWaitFinished {
        version: u16,
        master: Vec<u8>,
        pending_write: RecordCipher,
        transcript: Vec<u8>,
    },
    Established,
}

struct ClientStartState {
    tls10: bool,
    tls11: bool,
    tls12: bool,
    tls13: bool,
    sni: Option<String>,
    alpn: Vec<Vec<u8>>,
    verifier: Arc<verify::ServerVerifier>,
    cert: Option<(Vec<Vec<u8>>, Vec<u8>)>,
}

/// Pure-Rust TLS 1.0 / 1.1 (and multi-version) connection state.
pub(crate) struct LegacyConn {
    state: Handshake,
    read_cipher: RecordCipher,
    write_cipher: RecordCipher,
    in_buf: Vec<u8>,
    hs_buf: Vec<u8>,
    out_buf: VecDeque<u8>,
    plain_in: VecDeque<u8>,
    negotiated_version: Option<u16>,
    negotiated_suite: Option<u16>,
    negotiated_alpn: Option<Vec<u8>>,
    peer_chain: Vec<Vec<u8>>,
    failed: Option<Vec<u64>>,
    eof: bool,
    shut: bool,
}

impl LegacyConn {
    pub(crate) fn client(init: LegacyClientInit) -> Self {
        Self {
            state: Handshake::ClientStart(ClientStartState {
                tls10: init.tls10,
                tls11: init.tls11,
                tls12: init.tls12,
                tls13: init.tls13,
                sni: init.sni,
                alpn: init.alpn,
                verifier: init.verifier,
                cert: init.cert,
            }),
            read_cipher: RecordCipher::plain(VER_TLS10),
            write_cipher: RecordCipher::plain(VER_TLS10),
            in_buf: Vec::new(),
            hs_buf: Vec::new(),
            out_buf: VecDeque::new(),
            plain_in: VecDeque::new(),
            negotiated_version: None,
            negotiated_suite: None,
            negotiated_alpn: None,
            peer_chain: Vec::new(),
            failed: None,
            eof: false,
            shut: false,
        }
    }

    pub(crate) fn server(init: LegacyServerInit) -> Self {
        Self {
            state: Handshake::ServerPeekClientHello {
                init: Box::new(init),
            },
            read_cipher: RecordCipher::plain(VER_TLS10),
            write_cipher: RecordCipher::plain(VER_TLS10),
            in_buf: Vec::new(),
            hs_buf: Vec::new(),
            out_buf: VecDeque::new(),
            plain_in: VecDeque::new(),
            negotiated_version: None,
            negotiated_suite: None,
            negotiated_alpn: None,
            peer_chain: Vec::new(),
            failed: None,
            eof: false,
            shut: false,
        }
    }

    pub(crate) fn is_handshaking(&self) -> bool {
        !matches!(self.state, Handshake::Established)
    }

    pub(crate) fn version_str(&self) -> &'static str {
        match self.negotiated_version {
            Some(VER_TLS10) => "TLSv1",
            Some(VER_TLS11) => "TLSv1.1",
            Some(VER_TLS12) => "TLSv1.2",
            Some(VER_TLS13) => "TLSv1.3",
            _ => "unknown",
        }
    }

    pub(crate) fn cipher(&self) -> Option<(&'static str, i32, &'static str)> {
        match self.negotiated_suite? {
            SUITE_RSA_AES128_SHA => Some(("AES128-SHA", 128, "SSLv3")),
            SUITE_RSA_AES256_SHA => Some(("AES256-SHA", 256, "SSLv3")),
            SUITE_ECDHE_RSA_AES128_GCM => Some(("ECDHE-RSA-AES128-GCM-SHA256", 128, "TLSv1.2")),
            SUITE_ECDHE_ECDSA_AES128_GCM => Some(("ECDHE-ECDSA-AES128-GCM-SHA256", 128, "TLSv1.2")),
            SUITE_TLS13_AES128_GCM => Some(("TLS_AES_128_GCM_SHA256", 128, "TLSv1.3")),
            _ => None,
        }
    }

    pub(crate) fn alpn(&self) -> Option<&[u8]> {
        self.negotiated_alpn.as_deref()
    }

    pub(crate) fn peer_chain(&self) -> Vec<Vec<u8>> {
        self.peer_chain.clone()
    }

    pub(crate) fn pending(&self) -> usize {
        self.plain_in.len()
    }

    fn fail_with(&mut self, sock: &mut TcpStream, alert: Option<u8>, err_code: u64) -> Error {
        if let Some(desc) = alert {
            self.queue_alert(2, desc);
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

    fn queue_alert(&mut self, level: u8, desc: u8) {
        self.queue_record(CT_ALERT, &[level, desc]);
    }

    fn queue_record(&mut self, ct: u8, plain: &[u8]) {
        if let Some(rec) = self.write_cipher.encrypt(ct, plain) {
            self.out_buf.extend(rec);
        }
    }

    fn queue_plain_ccs(&mut self, ver: u16) {
        let rv = if ver >= VER_TLS12 {
            [0x03, 0x03]
        } else {
            ver.to_be_bytes()
        };
        self.out_buf
            .extend([CT_CHANGE_CIPHER_SPEC, rv[0], rv[1], 0x00, 0x01, 0x01]);
    }

    fn flush_out(&mut self, sock: &mut TcpStream) -> io::Result<bool> {
        while !self.out_buf.is_empty() {
            let (front, _) = self.out_buf.as_slices();
            match sock.write(front) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "write zero on TLS socket",
                    ));
                }
                Ok(n) => {
                    self.out_buf.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }

    fn fill_in(&mut self, sock: &mut TcpStream) -> Result<bool, Error> {
        let mut buf = [0u8; 16_384];
        loop {
            match sock.read(&mut buf) {
                Ok(0) => {
                    self.eof = true;
                    return Ok(false);
                }
                Ok(n) => {
                    self.in_buf.extend_from_slice(&buf[..n]);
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
        if self.in_buf.len() < 5 {
            return Ok(None);
        }
        let ct = self.in_buf[0];
        let rec_len = usize::from(u16::from_be_bytes([self.in_buf[3], self.in_buf[4]]));
        if rec_len > 16_384 + 2048 {
            return Err(ssl_err(reason::DATA_LENGTH_TOO_LONG));
        }
        if self.in_buf.len() < 5 + rec_len {
            return Ok(None);
        }
        let payload: Vec<u8> = self.in_buf[5..5 + rec_len].to_vec();
        self.in_buf.drain(..5 + rec_len);
        // Never decrypt a plaintext CCS record in TLS 1.3.
        if ct == CT_CHANGE_CIPHER_SPEC && matches!(self.read_cipher, RecordCipher::Tls13Gcm { .. })
        {
            return Ok(Some((CT_CHANGE_CIPHER_SPEC, payload)));
        }
        self.read_cipher
            .decrypt(ct, &payload)
            .map(Some)
            .ok_or_else(|| ssl_err(reason::DECRYPTION_FAILED_OR_BAD_RECORD_MAC))
    }

    fn next_hs_msg(&mut self) -> Option<(u8, Vec<u8>, Vec<u8>)> {
        if self.hs_buf.len() < 4 {
            return None;
        }
        let mlen = read_u24(&self.hs_buf[1..4]);
        if self.hs_buf.len() < 4 + mlen {
            return None;
        }
        let raw: Vec<u8> = self.hs_buf.drain(..4 + mlen).collect();
        let mtype = raw[0];
        let body = raw[4..].to_vec();
        Some((mtype, body, raw))
    }

    fn verify_peer_certs(
        &mut self,
        sock: &mut TcpStream,
        verifier: &Arc<verify::ServerVerifier>,
        chain: &[Vec<u8>],
    ) -> Result<(), Error> {
        if chain.is_empty() {
            return Err(self.fail_with(
                sock,
                Some(ALERT_HANDSHAKE_FAILURE),
                ssl_err(reason::UNEXPECTED_MESSAGE),
            ));
        }
        let leaf = CertificateDer::from(chain[0].as_slice());
        let inters: Vec<CertificateDer<'_>> = chain[1..]
            .iter()
            .map(|c| CertificateDer::from(c.as_slice()))
            .collect();
        let sname = ServerName::IpAddress(std::net::Ipv4Addr::UNSPECIFIED.into());
        let res = verifier.verify_server_cert(&leaf, &inters, &sname, &[], UnixTime::now());
        if let Err(e) = res {
            let vfail = verifier.take_failure();
            let alert = if vfail {
                u8::from(verify::x509err2alert(verifier.result()))
            } else {
                ALERT_HANDSHAKE_FAILURE
            };
            return Err(self.fail_with(sock, Some(alert), super::queued(&e, vfail)));
        }
        self.peer_chain = chain.to_vec();
        Ok(())
    }

    fn build_client_hello(&mut self, st: ClientStartState) -> Handshake {
        let ch_legacy_ver = if st.tls12 || st.tls13 {
            VER_TLS12
        } else if st.tls11 {
            VER_TLS11
        } else {
            VER_TLS10
        };
        let client_random = random_bytes::<32>();
        let session_id = if st.tls13 {
            random_bytes::<32>().to_vec()
        } else {
            Vec::new()
        };

        let mut suites: Vec<u16> = Vec::new();
        if st.tls13 {
            suites.push(SUITE_TLS13_AES128_GCM);
        }
        if st.tls12 {
            suites.push(SUITE_ECDHE_RSA_AES128_GCM);
            suites.push(SUITE_ECDHE_ECDSA_AES128_GCM);
        }
        suites.push(SUITE_RSA_AES128_SHA);
        suites.push(SUITE_RSA_AES256_SHA);
        suites.push(0x00FF); // TLS_EMPTY_RENEGOTIATION_INFO_SCSV (RFC 5746)

        let (x25519_sec, x25519_pub) = if st.tls13 {
            let sec = StaticSecret::from(random_bytes::<32>());
            let pk = PublicKey::from(&sec);
            (Some(sec), Some(pk.to_bytes()))
        } else {
            (None, None)
        };

        // Build extensions.
        let mut exts = Vec::new();
        // SNI (0x0000)
        if let Some(name) = &st.sni {
            if super::sends_sni(name) {
                let nb = name.as_bytes();
                let mut e = Vec::with_capacity(5 + nb.len());
                #[allow(clippy::cast_possible_truncation)]
                {
                    e.extend_from_slice(&((3 + nb.len()) as u16).to_be_bytes());
                    e.push(0); // host_name
                    e.extend_from_slice(&(nb.len() as u16).to_be_bytes());
                }
                e.extend_from_slice(nb);
                exts.extend_from_slice(&0x0000u16.to_be_bytes());
                #[allow(clippy::cast_possible_truncation)]
                exts.extend_from_slice(&(e.len() as u16).to_be_bytes());
                exts.extend_from_slice(&e);
            }
        }
        // ALPN (0x0010)
        if !st.alpn.is_empty() {
            let mut list = Vec::new();
            for p in &st.alpn {
                if let Ok(len) = u8::try_from(p.len()) {
                    list.push(len);
                    list.extend_from_slice(p);
                }
            }
            if !list.is_empty() {
                exts.extend_from_slice(&0x0010u16.to_be_bytes());
                #[allow(clippy::cast_possible_truncation)]
                {
                    exts.extend_from_slice(&((2 + list.len()) as u16).to_be_bytes());
                    exts.extend_from_slice(&(list.len() as u16).to_be_bytes());
                }
                exts.extend_from_slice(&list);
            }
        }
        // supported_groups (0x000A) + ec_point_formats (0x000B) + signature_algorithms (0x000D)
        if st.tls12 || st.tls13 {
            // supported_groups: X25519
            exts.extend_from_slice(&0x000Au16.to_be_bytes());
            exts.extend_from_slice(&4u16.to_be_bytes());
            exts.extend_from_slice(&2u16.to_be_bytes());
            exts.extend_from_slice(&GROUP_X25519.to_be_bytes());

            // ec_point_formats: uncompressed (0)
            exts.extend_from_slice(&0x000Bu16.to_be_bytes());
            exts.extend_from_slice(&2u16.to_be_bytes());
            exts.push(1);
            exts.push(0);

            // signature_algorithms
            const SIGALGS: [u16; 9] = [
                0x0804, // rsa_pss_rsae_sha256
                0x0805, // rsa_pss_rsae_sha384
                0x0806, // rsa_pss_rsae_sha512
                0x0401, // rsa_pkcs1_sha256
                0x0501, // rsa_pkcs1_sha384
                0x0601, // rsa_pkcs1_sha512
                0x0403, // ecdsa_secp256r1_sha256
                0x0503, // ecdsa_secp384r1_sha384
                0x0807, // ed25519
            ];
            let slen = SIGALGS.len() * 2;
            exts.extend_from_slice(&0x000Du16.to_be_bytes());
            #[allow(clippy::cast_possible_truncation)]
            {
                exts.extend_from_slice(&((2 + slen) as u16).to_be_bytes());
                exts.extend_from_slice(&(slen as u16).to_be_bytes());
            }
            for s in SIGALGS {
                exts.extend_from_slice(&s.to_be_bytes());
            }
        }
        // supported_versions (0x002B) when TLS 1.3 is enabled (matches OpenSSL 3)
        if st.tls13 {
            let mut vers: Vec<u16> = Vec::new();
            vers.push(VER_TLS13);
            if st.tls12 {
                vers.push(VER_TLS12);
            }
            if st.tls11 {
                vers.push(VER_TLS11);
            }
            if st.tls10 {
                vers.push(VER_TLS10);
            }
            let vbytes = vers.len() * 2;
            exts.extend_from_slice(&0x002Bu16.to_be_bytes());
            #[allow(clippy::cast_possible_truncation)]
            {
                exts.extend_from_slice(&((1 + vbytes) as u16).to_be_bytes());
                exts.push(vbytes as u8);
            }
            for v in vers {
                exts.extend_from_slice(&v.to_be_bytes());
            }
        }
        // key_share (0x0033) for TLS 1.3 X25519
        if let Some(pk) = x25519_pub {
            exts.extend_from_slice(&0x0033u16.to_be_bytes());
            exts.extend_from_slice(&38u16.to_be_bytes());
            exts.extend_from_slice(&36u16.to_be_bytes());
            exts.extend_from_slice(&GROUP_X25519.to_be_bytes());
            exts.extend_from_slice(&32u16.to_be_bytes());
            exts.extend_from_slice(&pk);
        }

        let mut body = Vec::new();
        body.extend_from_slice(&ch_legacy_ver.to_be_bytes());
        body.extend_from_slice(&client_random);
        #[allow(clippy::cast_possible_truncation)]
        body.push(session_id.len() as u8);
        body.extend_from_slice(&session_id);
        #[allow(clippy::cast_possible_truncation)]
        body.extend_from_slice(&((suites.len() * 2) as u16).to_be_bytes());
        for s in suites {
            body.extend_from_slice(&s.to_be_bytes());
        }
        body.push(1); // compression methods length
        body.push(0); // null compression
        if !exts.is_empty() {
            #[allow(clippy::cast_possible_truncation)]
            body.extend_from_slice(&(exts.len() as u16).to_be_bytes());
            body.extend_from_slice(&exts);
        }

        let ch_msg = wrap_handshake(HS_CLIENT_HELLO, &body);
        self.write_cipher = RecordCipher::plain(VER_TLS10);
        self.queue_record(CT_HANDSHAKE, &ch_msg);

        Handshake::ClientWaitServerHello {
            tls10: st.tls10,
            tls11: st.tls11,
            tls12: st.tls12,
            tls13: st.tls13,
            ch_legacy_ver,
            client_random,
            x25519_sec,
            verifier: st.verifier,
            cert: st.cert,
            transcript: ch_msg,
        }
    }

    pub(crate) fn connect(&mut self, sock: &mut TcpStream) -> Result<LegacyStep, Error> {
        if let Some(errors) = &self.failed {
            return Err(Error {
                code: Code::Ssl,
                io: None,
                errors: errors.clone(),
            });
        }
        loop {
            match self.flush_out(sock) {
                Ok(true) => {}
                Ok(false) => return Err(Error::code(Code::WantWrite)),
                Err(e) => return Err(Error::io(e)),
            }

            if matches!(self.state, Handshake::Established) {
                return Ok(LegacyStep::Done);
            }

            // ClientStart emits ClientHello immediately without waiting for input.
            if matches!(self.state, Handshake::ClientStart(_)) {
                let Handshake::ClientStart(st) =
                    std::mem::replace(&mut self.state, Handshake::Established)
                else {
                    unreachable!();
                };
                self.state = self.build_client_hello(st);
                continue;
            }

            // ServerPeekClientHello inspects raw in_buf without draining until
            // we know whether to upgrade to rustls or handle TLS 1.0/1.1 here.
            if matches!(self.state, Handshake::ServerPeekClientHello { .. }) {
                match peek_client_hello_message(&self.in_buf) {
                    Ok(None) => {
                        if !self.fill_in(sock)? {
                            return Err(Error::code(Code::ZeroReturn));
                        }
                        continue;
                    }
                    Err(alert) => {
                        return Err(self.fail_with(
                            sock,
                            Some(alert),
                            ssl_err(reason::UNEXPECTED_RECORD),
                        ));
                    }
                    Ok(Some(raw_ch)) => {
                        let Handshake::ServerPeekClientHello { init } =
                            std::mem::replace(&mut self.state, Handshake::Established)
                        else {
                            unreachable!();
                        };
                        if let Some(sc) = self.handle_server_client_hello(sock, *init, &raw_ch)? {
                            return Ok(LegacyStep::UpgradeToRustls(sc));
                        }
                        continue;
                    }
                }
            }

            // Process buffered handshake messages first before reading more records.
            if !self.hs_buf.is_empty() && !matches!(self.state, Handshake::ClientLegacyWaitCcs { .. } | Handshake::ServerWaitCcs { .. }) {
                if let Some((mtype, body, raw)) = self.next_hs_msg() {
                    self.process_hs_msg(sock, mtype, &body, &raw)?;
                    continue;
                }
            }

            // Pull next TLS record from in_buf (or read from socket).
            match self.next_record() {
                Ok(Some((CT_HANDSHAKE, data))) => {
                    self.hs_buf.extend_from_slice(&data);
                }
                Ok(Some((CT_CHANGE_CIPHER_SPEC, data))) => {
                    self.process_ccs(sock, &data)?;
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
                Ok(Some((CT_APPLICATION_DATA, _))) => {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_UNEXPECTED_MESSAGE),
                        ssl_err(reason::UNEXPECTED_RECORD),
                    ));
                }
                Ok(Some(_)) => {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_UNEXPECTED_MESSAGE),
                        ssl_err(reason::UNEXPECTED_RECORD),
                    ));
                }
                Ok(None) => {
                    if !self.fill_in(sock)? {
                        return Err(Error::code(Code::ZeroReturn));
                    }
                }
                Err(code) => {
                    return Err(self.fail_with(sock, Some(ALERT_BAD_RECORD_MAC), code));
                }
            }
        }
    }

    fn handle_server_client_hello(
        &mut self,
        sock: &mut TcpStream,
        init: LegacyServerInit,
        raw_ch: &[u8],
    ) -> Result<Option<Box<ServerConnection>>, Error> {
        let Some(ch) = parse_client_hello(&raw_ch[4..]) else {
            return Err(self.fail_with(
                sock,
                Some(ALERT_HANDSHAKE_FAILURE),
                ssl_err(reason::LENGTH_MISMATCH),
            ));
        };

        let client_offers = |ver: u16| -> bool {
            if let Some(vs) = &ch.supported_versions {
                vs.contains(&ver)
            } else {
                ver <= VER_TLS12 && ver <= ch.legacy_version
            }
        };

        let candidates = [
            (VER_TLS13, init.tls13),
            (VER_TLS12, init.tls12),
            (VER_TLS11, init.tls11),
            (VER_TLS10, init.tls10),
        ];

        let mut picked_ver = None;
        for (v, enabled) in candidates {
            if enabled && client_offers(v) {
                picked_ver = Some(v);
                break;
            }
        }
        let Some(version) = picked_ver else {
            return Err(self.fail_with(
                sock,
                Some(ALERT_PROTOCOL_VERSION),
                ssl_err(reason::UNSUPPORTED_PROTOCOL),
            ));
        };

        // Upgrade TLS 1.3 or TLS 1.2 (with a rustls-compatible cipher suite) to rustls!
        let upgrade = (version == VER_TLS13 && ch.suites.iter().any(|&s| is_rustls_tls13_suite(s)))
            || (version == VER_TLS12 && ch.suites.iter().any(|&s| is_rustls_tls12_suite(s)));
        if upgrade {
            let Ok(mut sc) = ServerConnection::new(init.rustls_config) else {
                return Err(self.fail_with(
                    sock,
                    Some(ALERT_HANDSHAKE_FAILURE),
                    ssl_err(reason::UNEXPECTED_MESSAGE),
                ));
            };
            let mut cursor = io::Cursor::new(self.in_buf.as_slice());
            while (cursor.position() as usize) < self.in_buf.len() {
                match sc.read_tls(&mut cursor) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            self.in_buf.clear();
            return Ok(Some(Box::new(sc)));
        }

        // Consume the ClientHello records from in_buf so subsequent reads start cleanly.
        let mut drained = 0usize;
        let mut collected = 0usize;
        while collected < raw_ch.len() && drained + 5 <= self.in_buf.len() {
            let rlen = usize::from(u16::from_be_bytes([
                self.in_buf[drained + 3],
                self.in_buf[drained + 4],
            ]));
            drained += 5 + rlen;
            collected += rlen;
        }
        self.in_buf.drain(..drained.min(self.in_buf.len()));

        // Pick RSA CBC-SHA suite for TLS 1.0 / 1.1 (or RSA-only TLS 1.2).
        let suite = if ch.suites.contains(&SUITE_RSA_AES128_SHA) {
            SUITE_RSA_AES128_SHA
        } else if ch.suites.contains(&SUITE_RSA_AES256_SHA) {
            SUITE_RSA_AES256_SHA
        } else {
            return Err(self.fail_with(
                sock,
                Some(ALERT_HANDSHAKE_FAILURE),
                ssl_err(reason::UNSUPPORTED_PROTOCOL),
            ));
        };

        // Resolve server certificate (SNI first, then default).
        let cert_pair = ch
            .sni
            .as_deref()
            .and_then(|name| {
                init.sni_certs
                    .iter()
                    .find(|(pat, _)| crate::tls::matches_wildcard_name(name, pat))
                    .map(|(_, pair)| pair.clone())
            })
            .or(init.default_cert);
        let Some((chain, pkcs8)) = cert_pair else {
            return Err(self.fail_with(
                sock,
                Some(ALERT_HANDSHAKE_FAILURE),
                ssl_err(reason::UNEXPECTED_MESSAGE),
            ));
        };
        let Some(rsa_key) = rsa_key_from_pkcs8(&pkcs8) else {
            return Err(self.fail_with(
                sock,
                Some(ALERT_HANDSHAKE_FAILURE),
                ssl_err(reason::UNSUPPORTED_PROTOCOL),
            ));
        };

        // Negotiate ALPN if both sides offered a match.
        let selected_alpn = init
            .alpn
            .iter()
            .find(|p| ch.alpn.iter().any(|c| c == *p))
            .cloned();

        self.negotiated_version = Some(version);
        self.negotiated_suite = Some(suite);
        self.negotiated_alpn = selected_alpn.clone();
        self.read_cipher = RecordCipher::plain(version);
        self.write_cipher = RecordCipher::plain(version);

        let server_random = random_bytes::<32>();
        let mut sh_body = Vec::new();
        sh_body.extend_from_slice(&version.to_be_bytes());
        sh_body.extend_from_slice(&server_random);
        #[allow(clippy::cast_possible_truncation)]
        sh_body.push(ch.session_id.len().min(32) as u8);
        sh_body.extend_from_slice(&ch.session_id[..ch.session_id.len().min(32)]);
        sh_body.extend_from_slice(&suite.to_be_bytes());
        sh_body.push(0); // null compression
        let mut sh_exts = Vec::new();
        if ch.reneg_info {
            // Empty renegotiation_info extension (RFC 5746 §3.6).
            sh_exts.extend_from_slice(&[0xFF, 0x01, 0x00, 0x01, 0x00]);
        }
        if let Some(proto) = &selected_alpn {
            if let Ok(pl) = u8::try_from(proto.len()) {
                let ext_data_len = 2 + 1 + proto.len();
                #[allow(clippy::cast_possible_truncation)]
                {
                    sh_exts.extend_from_slice(&0x0010u16.to_be_bytes());
                    sh_exts.extend_from_slice(&(ext_data_len as u16).to_be_bytes());
                    sh_exts.extend_from_slice(&((1 + proto.len()) as u16).to_be_bytes());
                }
                sh_exts.push(pl);
                sh_exts.extend_from_slice(proto);
            }
        }
        if !sh_exts.is_empty() {
            #[allow(clippy::cast_possible_truncation)]
            sh_body.extend_from_slice(&(sh_exts.len() as u16).to_be_bytes());
            sh_body.extend_from_slice(&sh_exts);
        }
        let sh_msg = wrap_handshake(HS_SERVER_HELLO, &sh_body);

        // Certificate message.
        let mut certs_raw = Vec::new();
        for der in &chain {
            push_u24(&mut certs_raw, der.len());
            certs_raw.extend_from_slice(der);
        }
        let mut cert_body = Vec::with_capacity(3 + certs_raw.len());
        push_u24(&mut cert_body, certs_raw.len());
        cert_body.extend_from_slice(&certs_raw);
        let cert_msg = wrap_handshake(HS_CERTIFICATE, &cert_body);

        // ServerHelloDone message.
        let shd_msg = wrap_handshake(HS_SERVER_HELLO_DONE, &[]);

        let mut transcript = Vec::with_capacity(
            raw_ch.len() + sh_msg.len() + cert_msg.len() + shd_msg.len(),
        );
        transcript.extend_from_slice(raw_ch);
        transcript.extend_from_slice(&sh_msg);
        transcript.extend_from_slice(&cert_msg);
        transcript.extend_from_slice(&shd_msg);

        self.queue_record(CT_HANDSHAKE, &sh_msg);
        self.queue_record(CT_HANDSHAKE, &cert_msg);
        self.queue_record(CT_HANDSHAKE, &shd_msg);

        self.state = Handshake::ServerWaitCke {
            version,
            suite,
            ch_legacy_ver: ch.legacy_version,
            client_random: ch.random,
            server_random,
            rsa_key,
            transcript,
        };
        Ok(None)
    }

    fn process_ccs(&mut self, sock: &mut TcpStream, data: &[u8]) -> Result<(), Error> {
        if data != [1] {
            return Err(self.fail_with(
                sock,
                Some(ALERT_UNEXPECTED_MESSAGE),
                ssl_err(reason::UNEXPECTED_MESSAGE),
            ));
        }
        // TLS 1.3 middlebox compatibility CCS: ignore.
        if matches!(self.state, Handshake::ClientTls13WaitServerFlight { .. }) {
            return Ok(());
        }
        match std::mem::replace(&mut self.state, Handshake::Established) {
            Handshake::ClientLegacyWaitCcs {
                version,
                master,
                pending_read,
                transcript,
            } => {
                self.read_cipher = pending_read;
                self.state = Handshake::ClientLegacyWaitFinished {
                    version,
                    master,
                    transcript,
                };
                Ok(())
            }
            Handshake::ServerWaitCcs {
                version,
                master,
                pending_read,
                pending_write,
                transcript,
            } => {
                self.read_cipher = pending_read;
                self.state = Handshake::ServerWaitFinished {
                    version,
                    master,
                    pending_write,
                    transcript,
                };
                Ok(())
            }
            other => {
                self.state = other;
                Err(self.fail_with(
                    sock,
                    Some(ALERT_UNEXPECTED_MESSAGE),
                    ssl_err(reason::UNEXPECTED_RECORD),
                ))
            }
        }
    }

    fn process_hs_msg(
        &mut self,
        sock: &mut TcpStream,
        mtype: u8,
        body: &[u8],
        raw: &[u8],
    ) -> Result<(), Error> {
        match std::mem::replace(&mut self.state, Handshake::Established) {
            Handshake::ClientWaitServerHello {
                tls10,
                tls11,
                tls12,
                tls13,
                ch_legacy_ver,
                client_random,
                x25519_sec,
                verifier,
                cert,
                mut transcript,
            } => {
                if mtype != HS_SERVER_HELLO {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_UNEXPECTED_MESSAGE),
                        ssl_err(reason::UNEXPECTED_MESSAGE),
                    ));
                }
                let Some(sh) = parse_server_hello(body) else {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::LENGTH_MISMATCH),
                    ));
                };
                let allowed = match sh.version {
                    VER_TLS10 => tls10,
                    VER_TLS11 => tls11,
                    VER_TLS12 => tls12,
                    VER_TLS13 => tls13,
                    _ => false,
                };
                if !allowed {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_PROTOCOL_VERSION),
                        ssl_err(reason::UNSUPPORTED_PROTOCOL),
                    ));
                }
                transcript.extend_from_slice(raw);
                self.negotiated_version = Some(sh.version);
                self.negotiated_suite = Some(sh.suite);
                if let Some(alpn) = sh.alpn {
                    self.negotiated_alpn = Some(alpn);
                }

                if sh.version == VER_TLS13 {
                    if sh.suite != SUITE_TLS13_AES128_GCM {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_HANDSHAKE_FAILURE),
                            ssl_err(reason::WRONG_CIPHER_RETURNED),
                        ));
                    }
                    let (Some(sec), Some(peer_pk)) = (x25519_sec, sh.x25519_key_share) else {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_HANDSHAKE_FAILURE),
                            ssl_err(reason::NO_SUITABLE_KEY_SHARE),
                        ));
                    };
                    let shared = sec.diffie_hellman(&PublicKey::from(peer_pk)).to_bytes();
                    let early_secret = hkdf_extract(&[0u8; 32], &[0u8; 32]);
                    let empty_hash = sha256(&[]);
                    let derived = derive_secret(&early_secret, b"derived", &empty_hash);
                    let hs_secret = hkdf_extract(&derived, &shared);
                    let ch_sh_hash = sha256(&transcript);
                    let c_hs = derive_secret(&hs_secret, b"c hs traffic", &ch_sh_hash);
                    let s_hs = derive_secret(&hs_secret, b"s hs traffic", &ch_sh_hash);
                    self.read_cipher = RecordCipher::tls13_from_secret(&s_hs);
                    self.state = Handshake::ClientTls13WaitServerFlight {
                        c_hs,
                        s_hs,
                        hs_secret,
                        verifier,
                        cert,
                        transcript,
                        server_chain: Vec::new(),
                        got_ee: false,
                        got_cert: false,
                        got_cv: false,
                        cert_req_context: None,
                    };
                    return Ok(());
                }

                // TLS 1.0 / 1.1 / 1.2
                let suite_ok = match sh.version {
                    VER_TLS10 | VER_TLS11 => {
                        matches!(sh.suite, SUITE_RSA_AES128_SHA | SUITE_RSA_AES256_SHA)
                    }
                    VER_TLS12 => matches!(
                        sh.suite,
                        SUITE_ECDHE_RSA_AES128_GCM
                            | SUITE_ECDHE_ECDSA_AES128_GCM
                            | SUITE_RSA_AES128_SHA
                            | SUITE_RSA_AES256_SHA
                    ),
                    _ => false,
                };
                if !suite_ok {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::WRONG_CIPHER_RETURNED),
                    ));
                }
                self.read_cipher = RecordCipher::plain(sh.version);
                self.write_cipher = RecordCipher::plain(sh.version);
                self.state = Handshake::ClientLegacyWaitDone {
                    version: sh.version,
                    suite: sh.suite,
                    ch_legacy_ver,
                    client_random,
                    server_random: sh.random,
                    verifier,
                    cert,
                    transcript,
                    server_chain: Vec::new(),
                    server_ecdhe_x25519: None,
                    cert_requested: false,
                };
                Ok(())
            }

            Handshake::ClientLegacyWaitDone {
                version,
                suite,
                ch_legacy_ver,
                client_random,
                server_random,
                verifier,
                cert,
                mut transcript,
                mut server_chain,
                mut server_ecdhe_x25519,
                mut cert_requested,
            } => {
                transcript.extend_from_slice(raw);
                match mtype {
                    HS_CERTIFICATE => {
                        let Some(chain) = parse_tls12_cert_chain(body) else {
                            return Err(self.fail_with(
                                sock,
                                Some(ALERT_HANDSHAKE_FAILURE),
                                ssl_err(reason::LENGTH_MISMATCH),
                            ));
                        };
                        self.verify_peer_certs(sock, &verifier, &chain)?;
                        server_chain = chain;
                        self.state = Handshake::ClientLegacyWaitDone {
                            version,
                            suite,
                            ch_legacy_ver,
                            client_random,
                            server_random,
                            verifier,
                            cert,
                            transcript,
                            server_chain,
                            server_ecdhe_x25519,
                            cert_requested,
                        };
                        Ok(())
                    }
                    HS_SERVER_KEY_EXCHANGE => {
                        if !matches!(
                            suite,
                            SUITE_ECDHE_RSA_AES128_GCM | SUITE_ECDHE_ECDSA_AES128_GCM
                        ) {
                            return Err(self.fail_with(
                                sock,
                                Some(ALERT_UNEXPECTED_MESSAGE),
                                ssl_err(reason::UNEXPECTED_MESSAGE),
                            ));
                        }
                        if body.len() < 4 + 32 + 4
                            || body[0] != 3
                            || u16::from_be_bytes([body[1], body[2]]) != GROUP_X25519
                            || body[3] != 32
                        {
                            return Err(self.fail_with(
                                sock,
                                Some(ALERT_HANDSHAKE_FAILURE),
                                ssl_err(reason::BAD_KEY_SHARE),
                            ));
                        }
                        let mut pk = [0u8; 32];
                        pk.copy_from_slice(&body[4..36]);
                        let scheme =
                            SignatureScheme::from(u16::from_be_bytes([body[36], body[37]]));
                        let sig_len = usize::from(u16::from_be_bytes([body[38], body[39]]));
                        if 40 + sig_len > body.len() || server_chain.is_empty() {
                            return Err(self.fail_with(
                                sock,
                                Some(ALERT_HANDSHAKE_FAILURE),
                                ssl_err(reason::LENGTH_MISMATCH),
                            ));
                        }
                        let mut signed = Vec::with_capacity(64 + 36);
                        signed.extend_from_slice(&client_random);
                        signed.extend_from_slice(&server_random);
                        signed.extend_from_slice(&body[..36]);
                        if let Err(e) = verify::verify_signature_raw(
                            &signed,
                            &server_chain[0],
                            scheme,
                            &body[40..40 + sig_len],
                            false,
                        ) {
                            return Err(self.fail_with(
                                sock,
                                Some(ALERT_DECRYPT_ERROR),
                                super::queued(&e, false),
                            ));
                        }
                        server_ecdhe_x25519 = Some(pk);
                        self.state = Handshake::ClientLegacyWaitDone {
                            version,
                            suite,
                            ch_legacy_ver,
                            client_random,
                            server_random,
                            verifier,
                            cert,
                            transcript,
                            server_chain,
                            server_ecdhe_x25519,
                            cert_requested,
                        };
                        Ok(())
                    }
                    HS_CERTIFICATE_REQUEST => {
                        cert_requested = true;
                        self.state = Handshake::ClientLegacyWaitDone {
                            version,
                            suite,
                            ch_legacy_ver,
                            client_random,
                            server_random,
                            verifier,
                            cert,
                            transcript,
                            server_chain,
                            server_ecdhe_x25519,
                            cert_requested,
                        };
                        Ok(())
                    }
                    HS_SERVER_HELLO_DONE => {
                        if server_chain.is_empty() {
                            return Err(self.fail_with(
                                sock,
                                Some(ALERT_UNEXPECTED_MESSAGE),
                                ssl_err(reason::UNEXPECTED_MESSAGE),
                            ));
                        }

                        // Send client Certificate if requested.
                        let mut sent_client_key: Option<Vec<u8>> = None;
                        if cert_requested {
                            let mut certs_raw = Vec::new();
                            if let Some((cchain, pkcs8)) = cert {
                                for der in &cchain {
                                    push_u24(&mut certs_raw, der.len());
                                    certs_raw.extend_from_slice(der);
                                }
                                sent_client_key = Some(pkcs8);
                            }
                            let mut cbody = Vec::with_capacity(3 + certs_raw.len());
                            push_u24(&mut cbody, certs_raw.len());
                            cbody.extend_from_slice(&certs_raw);
                            let cmsg = wrap_handshake(HS_CERTIFICATE, &cbody);
                            transcript.extend_from_slice(&cmsg);
                            self.queue_record(CT_HANDSHAKE, &cmsg);
                        }

                        // Compute key exchange & ClientKeyExchange message.
                        let (cke_body, master, c_write, s_read) = if matches!(
                            suite,
                            SUITE_ECDHE_RSA_AES128_GCM | SUITE_ECDHE_ECDSA_AES128_GCM
                        ) {
                            let Some(spub) = server_ecdhe_x25519 else {
                                return Err(self.fail_with(
                                    sock,
                                    Some(ALERT_UNEXPECTED_MESSAGE),
                                    ssl_err(reason::UNEXPECTED_MESSAGE),
                                ));
                            };
                            let sec = StaticSecret::from(random_bytes::<32>());
                            let cpub = PublicKey::from(&sec).to_bytes();
                            let pms = sec.diffie_hellman(&PublicKey::from(spub)).to_bytes();
                            let mut cke = Vec::with_capacity(33);
                            cke.push(32);
                            cke.extend_from_slice(&cpub);
                            let (ms, cw, sr) = tls12_gcm_keys(&pms, &client_random, &server_random);
                            (cke, ms, cw, sr)
                        } else {
                            let Some(rkey) = rsa_key_from_cert(&server_chain[0]) else {
                                return Err(self.fail_with(
                                    sock,
                                    Some(ALERT_HANDSHAKE_FAILURE),
                                    ssl_err(reason::BAD_SIGNATURE),
                                ));
                            };
                            let mut pms = [0u8; 48];
                            pms[..2].copy_from_slice(&ch_legacy_ver.to_be_bytes());
                            pms[2..].copy_from_slice(&random_bytes::<46>());
                            let mark = crate::pk::err::set_mark();
                            let enc = rkey.public_encrypt(&pms, rsa::padding::PKCS1, None);
                            crate::pk::err::pop_to_mark(mark);
                            let Some(enc) = enc else {
                                return Err(self.fail_with(
                                    sock,
                                    Some(ALERT_HANDSHAKE_FAILURE),
                                    ssl_err(reason::BAD_SIGNATURE),
                                ));
                            };
                            let mut cke = Vec::with_capacity(2 + enc.len());
                            #[allow(clippy::cast_possible_truncation)]
                            cke.extend_from_slice(&(enc.len() as u16).to_be_bytes());
                            cke.extend_from_slice(&enc);
                            let Some((ms, cw, sr)) =
                                cbc_sha_keys(version, suite, &pms, &client_random, &server_random)
                            else {
                                return Err(self.fail_with(
                                    sock,
                                    Some(ALERT_HANDSHAKE_FAILURE),
                                    ssl_err(reason::UNEXPECTED_MESSAGE),
                                ));
                            };
                            (cke, ms, cw, sr)
                        };

                        let cke_msg = wrap_handshake(HS_CLIENT_KEY_EXCHANGE, &cke_body);
                        transcript.extend_from_slice(&cke_msg);
                        self.queue_record(CT_HANDSHAKE, &cke_msg);

                        // Optional client CertificateVerify (TLS 1.2).
                        if let Some(pkcs8) = sent_client_key {
                            if version >= VER_TLS12 {
                                const TLS12_CLIENT_SCHEMES: [SignatureScheme; 6] = [
                                    SignatureScheme::RSA_PSS_SHA256,
                                    SignatureScheme::RSA_PKCS1_SHA256,
                                    SignatureScheme::ECDSA_NISTP256_SHA256,
                                    SignatureScheme::ECDSA_NISTP384_SHA384,
                                    SignatureScheme::ED25519,
                                    SignatureScheme::RSA_PKCS1_SHA384,
                                ];
                                if let Some(signer) = provider::SignKey::new(&pkcs8)
                                    .and_then(|k| k.choose_scheme(&TLS12_CLIENT_SCHEMES))
                                {
                                    if let Ok(sig) = signer.sign(&transcript) {
                                        let mut cv = Vec::with_capacity(4 + sig.len());
                                        cv.extend_from_slice(
                                            &u16::from(signer.scheme()).to_be_bytes(),
                                        );
                                        #[allow(clippy::cast_possible_truncation)]
                                        cv.extend_from_slice(&(sig.len() as u16).to_be_bytes());
                                        cv.extend_from_slice(&sig);
                                        let cv_msg = wrap_handshake(HS_CERTIFICATE_VERIFY, &cv);
                                        transcript.extend_from_slice(&cv_msg);
                                        self.queue_record(CT_HANDSHAKE, &cv_msg);
                                    }
                                }
                            }
                        }

                        // Send ChangeCipherSpec and switch write cipher.
                        self.queue_plain_ccs(version);
                        self.write_cipher = c_write;

                        // Send client Finished.
                        let verify_data =
                            finished_verify_data(version, &master, b"client finished", &transcript);
                        let fin_msg = wrap_handshake(HS_FINISHED, &verify_data);
                        transcript.extend_from_slice(&fin_msg);
                        self.queue_record(CT_HANDSHAKE, &fin_msg);

                        self.state = Handshake::ClientLegacyWaitCcs {
                            version,
                            master,
                            pending_read: s_read,
                            transcript,
                        };
                        Ok(())
                    }
                    _ => Err(self.fail_with(
                        sock,
                        Some(ALERT_UNEXPECTED_MESSAGE),
                        ssl_err(reason::UNEXPECTED_MESSAGE),
                    )),
                }
            }

            Handshake::ClientLegacyWaitFinished {
                version,
                master,
                transcript,
            } => {
                if mtype != HS_FINISHED || body.len() != 12 {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_UNEXPECTED_MESSAGE),
                        ssl_err(reason::UNEXPECTED_MESSAGE),
                    ));
                }
                let expected =
                    finished_verify_data(version, &master, b"server finished", &transcript);
                if !ct_eq(body, &expected) {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_DECRYPT_ERROR),
                        ssl_err(reason::DECRYPTION_FAILED_OR_BAD_RECORD_MAC),
                    ));
                }
                self.state = Handshake::Established;
                Ok(())
            }

            Handshake::ClientTls13WaitServerFlight {
                c_hs,
                s_hs,
                hs_secret,
                verifier,
                cert,
                mut transcript,
                mut server_chain,
                mut got_ee,
                mut got_cert,
                mut got_cv,
                mut cert_req_context,
            } => match mtype {
                HS_ENCRYPTED_EXTENSIONS if !got_ee => {
                    if let Some(alpn) = parse_alpn_from_ee(body) {
                        self.negotiated_alpn = Some(alpn);
                    }
                    transcript.extend_from_slice(raw);
                    got_ee = true;
                    self.state = Handshake::ClientTls13WaitServerFlight {
                        c_hs,
                        s_hs,
                        hs_secret,
                        verifier,
                        cert,
                        transcript,
                        server_chain,
                        got_ee,
                        got_cert,
                        got_cv,
                        cert_req_context,
                    };
                    Ok(())
                }
                HS_CERTIFICATE_REQUEST if got_ee && !got_cert => {
                    if body.is_empty() {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_HANDSHAKE_FAILURE),
                            ssl_err(reason::LENGTH_MISMATCH),
                        ));
                    }
                    let ctx_len = usize::from(body[0]);
                    if 1 + ctx_len > body.len() {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_HANDSHAKE_FAILURE),
                            ssl_err(reason::LENGTH_MISMATCH),
                        ));
                    }
                    cert_req_context = Some(body[1..1 + ctx_len].to_vec());
                    transcript.extend_from_slice(raw);
                    self.state = Handshake::ClientTls13WaitServerFlight {
                        c_hs,
                        s_hs,
                        hs_secret,
                        verifier,
                        cert,
                        transcript,
                        server_chain,
                        got_ee,
                        got_cert,
                        got_cv,
                        cert_req_context,
                    };
                    Ok(())
                }
                HS_CERTIFICATE if got_ee && !got_cert => {
                    let Some(chain) = parse_tls13_cert_chain(body) else {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_HANDSHAKE_FAILURE),
                            ssl_err(reason::LENGTH_MISMATCH),
                        ));
                    };
                    self.verify_peer_certs(sock, &verifier, &chain)?;
                    server_chain = chain;
                    transcript.extend_from_slice(raw);
                    got_cert = true;
                    self.state = Handshake::ClientTls13WaitServerFlight {
                        c_hs,
                        s_hs,
                        hs_secret,
                        verifier,
                        cert,
                        transcript,
                        server_chain,
                        got_ee,
                        got_cert,
                        got_cv,
                        cert_req_context,
                    };
                    Ok(())
                }
                HS_CERTIFICATE_VERIFY if got_cert && !got_cv => {
                    if body.len() < 4 || server_chain.is_empty() {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_HANDSHAKE_FAILURE),
                            ssl_err(reason::LENGTH_MISMATCH),
                        ));
                    }
                    let scheme = SignatureScheme::from(u16::from_be_bytes([body[0], body[1]]));
                    let sig_len = usize::from(u16::from_be_bytes([body[2], body[3]]));
                    if 4 + sig_len != body.len() {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_HANDSHAKE_FAILURE),
                            ssl_err(reason::LENGTH_MISMATCH),
                        ));
                    }
                    let thash = sha256(&transcript);
                    let mut content = Vec::with_capacity(64 + 34 + 32);
                    content.extend_from_slice(&[0x20u8; 64]);
                    content.extend_from_slice(b"TLS 1.3, server CertificateVerify\0");
                    content.extend_from_slice(&thash);
                    if let Err(e) = verify::verify_signature_raw(
                        &content,
                        &server_chain[0],
                        scheme,
                        &body[4..],
                        true,
                    ) {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_DECRYPT_ERROR),
                            super::queued(&e, false),
                        ));
                    }
                    transcript.extend_from_slice(raw);
                    got_cv = true;
                    self.state = Handshake::ClientTls13WaitServerFlight {
                        c_hs,
                        s_hs,
                        hs_secret,
                        verifier,
                        cert,
                        transcript,
                        server_chain,
                        got_ee,
                        got_cert,
                        got_cv,
                        cert_req_context,
                    };
                    Ok(())
                }
                HS_FINISHED if got_cv => {
                    let s_fin_key = hkdf_expand_label(&s_hs, b"finished", &[], 32);
                    let expected = hmac_sha256(&s_fin_key, &[&sha256(&transcript)]);
                    if !ct_eq(body, &expected) {
                        return Err(self.fail_with(
                            sock,
                            Some(ALERT_DECRYPT_ERROR),
                            ssl_err(reason::DECRYPTION_FAILED_OR_BAD_RECORD_MAC),
                        ));
                    }
                    transcript.extend_from_slice(raw);

                    // Compute application traffic secrets from transcript through server Finished.
                    let sf_hash = sha256(&transcript);
                    let derived2 = derive_secret(&hs_secret, b"derived", &sha256(&[]));
                    let master_secret = hkdf_extract(&derived2, &[0u8; 32]);
                    let c_ap = derive_secret(&master_secret, b"c ap traffic", &sf_hash);
                    let s_ap = derive_secret(&master_secret, b"s ap traffic", &sf_hash);

                    // Send middlebox-compatibility CCS, then encrypted client flight.
                    self.queue_plain_ccs(VER_TLS13);
                    self.write_cipher = RecordCipher::tls13_from_secret(&c_hs);

                    if let Some(req_ctx) = cert_req_context {
                        let mut cbody = Vec::new();
                        #[allow(clippy::cast_possible_truncation)]
                        cbody.push(req_ctx.len() as u8);
                        cbody.extend_from_slice(&req_ctx);
                        let mut list = Vec::new();
                        let mut pkcs8_opt = None;
                        if let Some((cchain, pkcs8)) = cert {
                            for der in &cchain {
                                push_u24(&mut list, der.len());
                                list.extend_from_slice(der);
                                list.extend_from_slice(&0u16.to_be_bytes());
                            }
                            pkcs8_opt = Some(pkcs8);
                        }
                        push_u24(&mut cbody, list.len());
                        cbody.extend_from_slice(&list);
                        let cmsg = wrap_handshake(HS_CERTIFICATE, &cbody);
                        transcript.extend_from_slice(&cmsg);
                        self.queue_record(CT_HANDSHAKE, &cmsg);

                        if let Some(pkcs8) = pkcs8_opt {
                            const TLS13_CLIENT_SCHEMES: [SignatureScheme; 7] = [
                                SignatureScheme::RSA_PSS_SHA256,
                                SignatureScheme::RSA_PSS_SHA384,
                                SignatureScheme::RSA_PSS_SHA512,
                                SignatureScheme::ECDSA_NISTP256_SHA256,
                                SignatureScheme::ECDSA_NISTP384_SHA384,
                                SignatureScheme::ECDSA_NISTP521_SHA512,
                                SignatureScheme::ED25519,
                            ];
                            let Some(signer) = provider::SignKey::new(&pkcs8)
                                .and_then(|k| k.choose_scheme(&TLS13_CLIENT_SCHEMES))
                            else {
                                return Err(self.fail_with(
                                    sock,
                                    Some(ALERT_HANDSHAKE_FAILURE),
                                    ssl_err(reason::BAD_SIGNATURE),
                                ));
                            };
                            let mut content = Vec::with_capacity(64 + 34 + 32);
                            content.extend_from_slice(&[0x20u8; 64]);
                            content.extend_from_slice(b"TLS 1.3, client CertificateVerify\0");
                            content.extend_from_slice(&sha256(&transcript));
                            let Ok(sig) = signer.sign(&content) else {
                                return Err(self.fail_with(
                                    sock,
                                    Some(ALERT_HANDSHAKE_FAILURE),
                                    ssl_err(reason::BAD_SIGNATURE),
                                ));
                            };
                            let mut cv = Vec::with_capacity(4 + sig.len());
                            cv.extend_from_slice(&u16::from(signer.scheme()).to_be_bytes());
                            #[allow(clippy::cast_possible_truncation)]
                            cv.extend_from_slice(&(sig.len() as u16).to_be_bytes());
                            cv.extend_from_slice(&sig);
                            let cv_msg = wrap_handshake(HS_CERTIFICATE_VERIFY, &cv);
                            transcript.extend_from_slice(&cv_msg);
                            self.queue_record(CT_HANDSHAKE, &cv_msg);
                        }
                    }

                    let c_fin_key = hkdf_expand_label(&c_hs, b"finished", &[], 32);
                    let c_verify = hmac_sha256(&c_fin_key, &[&sha256(&transcript)]);
                    let fin_msg = wrap_handshake(HS_FINISHED, &c_verify);
                    self.queue_record(CT_HANDSHAKE, &fin_msg);

                    self.write_cipher = RecordCipher::tls13_from_secret(&c_ap);
                    self.read_cipher = RecordCipher::tls13_from_secret(&s_ap);
                    self.state = Handshake::Established;
                    Ok(())
                }
                _ => Err(self.fail_with(
                    sock,
                    Some(ALERT_UNEXPECTED_MESSAGE),
                    ssl_err(reason::UNEXPECTED_MESSAGE),
                )),
            },

            Handshake::ServerWaitCke {
                version,
                suite,
                ch_legacy_ver,
                client_random,
                server_random,
                rsa_key,
                mut transcript,
            } => {
                if mtype != HS_CLIENT_KEY_EXCHANGE || body.len() < 2 {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_UNEXPECTED_MESSAGE),
                        ssl_err(reason::UNEXPECTED_MESSAGE),
                    ));
                }
                let elen = usize::from(u16::from_be_bytes([body[0], body[1]]));
                if 2 + elen != body.len() {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::LENGTH_MISMATCH),
                    ));
                }
                let mark = crate::pk::err::set_mark();
                let dec = rsa_key.private_decrypt(&body[2..], rsa::padding::PKCS1, None);
                crate::pk::err::pop_to_mark(mark);
                // RFC 5246 §7.4.7.1: substitute random 48-byte PMS on bad decrypt
                // or version mismatch to avoid Bleichenbacher oracles.
                let pms = match dec {
                    Some(p) if p.len() == 48 && p[..2] == ch_legacy_ver.to_be_bytes() => p,
                    _ => random_bytes::<48>().to_vec(),
                };
                transcript.extend_from_slice(raw);
                let Some((master, c_read, s_write)) =
                    cbc_sha_keys(version, suite, &pms, &client_random, &server_random)
                else {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_HANDSHAKE_FAILURE),
                        ssl_err(reason::UNEXPECTED_MESSAGE),
                    ));
                };
                self.state = Handshake::ServerWaitCcs {
                    version,
                    master,
                    pending_read: c_read,
                    pending_write: s_write,
                    transcript,
                };
                Ok(())
            }

            Handshake::ServerWaitFinished {
                version,
                master,
                pending_write,
                mut transcript,
            } => {
                if mtype != HS_FINISHED || body.len() != 12 {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_UNEXPECTED_MESSAGE),
                        ssl_err(reason::UNEXPECTED_MESSAGE),
                    ));
                }
                let expected =
                    finished_verify_data(version, &master, b"client finished", &transcript);
                if !ct_eq(body, &expected) {
                    return Err(self.fail_with(
                        sock,
                        Some(ALERT_DECRYPT_ERROR),
                        ssl_err(reason::DECRYPTION_FAILED_OR_BAD_RECORD_MAC),
                    ));
                }
                transcript.extend_from_slice(raw);

                self.queue_plain_ccs(version);
                self.write_cipher = pending_write;

                let s_verify =
                    finished_verify_data(version, &master, b"server finished", &transcript);
                let fin_msg = wrap_handshake(HS_FINISHED, &s_verify);
                self.queue_record(CT_HANDSHAKE, &fin_msg);

                self.state = Handshake::Established;
                Ok(())
            }

            other => {
                self.state = other;
                Err(self.fail_with(
                    sock,
                    Some(ALERT_UNEXPECTED_MESSAGE),
                    ssl_err(reason::UNEXPECTED_MESSAGE),
                ))
            }
        }
    }

    pub(crate) fn read(&mut self, sock: &mut TcpStream, buf: &mut [u8]) -> Result<usize, Error> {
        if let Some(errors) = &self.failed {
            return Err(Error {
                code: Code::Ssl,
                io: None,
                errors: errors.clone(),
            });
        }
        loop {
            if !self.plain_in.is_empty() {
                let n = self.plain_in.len().min(buf.len());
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
                Ok(Some((CT_HANDSHAKE, data))) => {
                    // Ignore TLS 1.3 post-handshake NewSessionTicket messages.
                    if self.negotiated_version == Some(VER_TLS13)
                        && data.first() == Some(&HS_NEW_SESSION_TICKET)
                    {
                        continue;
                    }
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
                Err(e) => return Err(self.fail_with(sock, Some(ALERT_BAD_RECORD_MAC), e)),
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
