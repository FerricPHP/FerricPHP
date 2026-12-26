// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The rustls crypto provider of [`super`], on this crate's primitives:
//! AES-GCM and ChaCha20-Poly1305 record protection (RFC 8446 §5.2,
//! RFC 5288, RFC 7905) over [`crate::evp::CipherCtx`], SHA-256/SHA-384
//! and HMAC over [`crate::evp::digest`], ECDHE over [`crate::pk::ec`] and
//! [`crate::pk::ecx`], randomness from the system.
//!
//! The suites and groups are those of OpenSSL 3.0.13's client hello under
//! PHP's default `ciphers` (`OPENSSL_DEFAULT_STREAM_CIPHERS`), in its order,
//! restricted to what rustls negotiates: the TLS 1.3 suites, then the
//! ECDHE AEAD suites of TLS 1.2.

use std::sync::Arc;

use rustls::crypto::cipher::{
    make_tls12_aad, make_tls13_aad, AeadKey, InboundOpaqueMessage, InboundPlainMessage, Iv,
    KeyBlockShape, MessageDecrypter, MessageEncrypter, Nonce, OutboundOpaqueMessage,
    OutboundPlainMessage, PrefixedPayload, Tls12AeadAlgorithm, Tls13AeadAlgorithm,
    UnsupportedOperationError, NONCE_LEN,
};
use rustls::crypto::{
    hash, hmac, tls12::PrfUsingHmac, tls13::HkdfUsingHmac, ActiveKeyExchange, CipherSuiteCommon,
    CryptoProvider, GetRandomFailed, KeyExchangeAlgorithm, KeyProvider, SecureRandom, SharedSecret,
    SupportedKxGroup, WebPkiSupportedAlgorithms,
};
use rustls::pki_types::PrivateKeyDer;
use rustls::sign::{Signer, SigningKey};
use rustls::{
    CipherSuite, ConnectionTrafficSecrets, ContentType, Error, NamedGroup, PeerMisbehaved,
    ProtocolVersion, SignatureAlgorithm, SignatureScheme, SupportedCipherSuite, Tls12CipherSuite,
    Tls13CipherSuite,
};

use crate::evp::digest::{HmacKey, MdAlg, Running};
use crate::evp::{Cipher, CipherCtx, EVP_CTRL_AEAD_GET_TAG, EVP_CTRL_AEAD_SET_TAG};
use crate::pk::{bn, ec, ecx, err, rsa, Key, Pkey};

/// The AEAD tag length of every suite here.
const TAG_LEN: usize = 16;
/// [`TAG_LEN`] as `EVP_CIPHER_CTX_ctrl` takes it.
const TAG_LEN_C: i32 = 16;
/// The explicit nonce of TLS 1.2 AES-GCM records (RFC 5288 §3).
const GCM_EXPLICIT_LEN: usize = 8;
/// `SSL3_RT_MAX_PLAIN_LENGTH`.
const MAX_FRAGMENT_LEN: usize = 16384;

// ---------------------------------------------------------------------------
// Hashes and HMAC
// ---------------------------------------------------------------------------

/// SHA-256 or SHA-384.
#[derive(Debug)]
struct Hash(MdAlg, hash::HashAlgorithm);

static SHA256: Hash = Hash(MdAlg::Sha256, hash::HashAlgorithm::SHA256);
static SHA384: Hash = Hash(MdAlg::Sha384, hash::HashAlgorithm::SHA384);

impl hash::Hash for Hash {
    fn start(&self) -> Box<dyn hash::Context> {
        Box::new(HashContext(
            Running::new(self.0).unwrap_or_else(|| unreachable!("SHA-2 is not an XOF")),
        ))
    }

    fn hash(&self, data: &[u8]) -> hash::Output {
        hash::Output::new(&self.0.digest_of(&[data]))
    }

    fn output_len(&self) -> usize {
        self.0.size()
    }

    fn algorithm(&self) -> hash::HashAlgorithm {
        self.1
    }
}

struct HashContext(Running);

impl hash::Context for HashContext {
    fn fork_finish(&self) -> hash::Output {
        hash::Output::new(&self.0.clone().finish())
    }

    fn fork(&self) -> Box<dyn hash::Context> {
        Box::new(HashContext(self.0.clone()))
    }

    fn finish(self: Box<Self>) -> hash::Output {
        hash::Output::new(&self.0.finish())
    }

    fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }
}

/// HMAC with SHA-256 or SHA-384.
struct Hmac(MdAlg);

static HMAC_SHA256: Hmac = Hmac(MdAlg::Sha256);
static HMAC_SHA384: Hmac = Hmac(MdAlg::Sha384);

impl hmac::Hmac for Hmac {
    fn with_key(&self, key: &[u8]) -> Box<dyn hmac::Key> {
        Box::new(HmacKeyed(
            HmacKey::new(self.0, key).unwrap_or_else(|| unreachable!("SHA-2 is not an XOF")),
            self.0.size(),
        ))
    }

    fn hash_output_len(&self) -> usize {
        self.0.size()
    }
}

struct HmacKeyed(HmacKey, usize);

impl hmac::Key for HmacKeyed {
    fn sign_concat(&self, first: &[u8], middle: &[&[u8]], last: &[u8]) -> hmac::Tag {
        let mut parts = Vec::with_capacity(middle.len() + 2);
        parts.push(first);
        parts.extend_from_slice(middle);
        parts.push(last);
        hmac::Tag::new(&self.0.sign(&parts))
    }

    fn tag_len(&self) -> usize {
        self.1
    }
}

static HKDF_SHA256: HkdfUsingHmac<'static> = HkdfUsingHmac(&HMAC_SHA256);
static HKDF_SHA384: HkdfUsingHmac<'static> = HkdfUsingHmac(&HMAC_SHA384);
static PRF_SHA256: PrfUsingHmac<'static> = PrfUsingHmac(&HMAC_SHA256);
static PRF_SHA384: PrfUsingHmac<'static> = PrfUsingHmac(&HMAC_SHA384);

// ---------------------------------------------------------------------------
// Record protection
// ---------------------------------------------------------------------------

/// An AEAD of the suites here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aead {
    Aes128Gcm,
    Aes256Gcm,
    ChaCha20Poly1305,
}

impl Aead {
    fn cipher_name(self) -> &'static [u8] {
        match self {
            Aead::Aes128Gcm => b"aes-128-gcm",
            Aead::Aes256Gcm => b"aes-256-gcm",
            Aead::ChaCha20Poly1305 => b"chacha20-poly1305",
        }
    }

    fn key_len(self) -> usize {
        match self {
            Aead::Aes128Gcm => 16,
            Aead::Aes256Gcm | Aead::ChaCha20Poly1305 => 32,
        }
    }

    fn secrets(self, key: AeadKey, iv: Iv) -> ConnectionTrafficSecrets {
        match self {
            Aead::Aes128Gcm => ConnectionTrafficSecrets::Aes128Gcm { key, iv },
            Aead::Aes256Gcm => ConnectionTrafficSecrets::Aes256Gcm { key, iv },
            Aead::ChaCha20Poly1305 => ConnectionTrafficSecrets::Chacha20Poly1305 { key, iv },
        }
    }
}

/// One direction's AEAD: the key set once, a nonce per record.
struct Keyed {
    ctx: CipherCtx,
}

impl Keyed {
    fn new(aead: Aead, key: &AeadKey, enc: bool) -> Keyed {
        let mut ctx = CipherCtx::new();
        let mark = err::set_mark();
        let cipher = Cipher::by_name_quiet(aead.cipher_name());
        let ok = ctx.init(cipher, Some(key.as_ref()), None, enc);
        err::pop_to_mark(mark);
        debug_assert!(ok, "AEAD key set-up");
        Keyed { ctx }
    }

    /// `data` encrypted in place, the tag returned.
    fn seal(&mut self, nonce: &[u8; NONCE_LEN], aad: &[u8], data: &mut [u8]) -> Option<Vec<u8>> {
        let mark = err::set_mark();
        let r = (|| {
            let c = &mut self.ctx;
            if !c.init(None, None, Some(nonce), true) || !c.update_aad(aad) {
                return None;
            }
            let mut out = c.update(data)?;
            if !c.finalize(true, &mut out) || out.len() != data.len() {
                return None;
            }
            data.copy_from_slice(&out);
            let tag = c.ctrl_get_tag(EVP_CTRL_AEAD_GET_TAG, TAG_LEN_C)?;
            Some(tag)
        })();
        err::pop_to_mark(mark);
        r
    }

    /// `data` (the ciphertext without its tag) decrypted in place when
    /// `tag` authenticates it.
    fn open(&mut self, nonce: &[u8; NONCE_LEN], aad: &[u8], data: &mut [u8], tag: &[u8]) -> bool {
        let mark = err::set_mark();
        let r = (|| {
            let c = &mut self.ctx;
            if !c.init(None, None, Some(nonce), false) || !c.update_aad(aad) {
                return None;
            }
            let mut out = c.update(data)?;
            if c.ctrl_set_tag(EVP_CTRL_AEAD_SET_TAG, tag) <= 0
                || !c.finalize(false, &mut out)
                || out.len() != data.len()
            {
                return None;
            }
            data.copy_from_slice(&out);
            Some(())
        })();
        err::pop_to_mark(mark);
        r.is_some()
    }
}

/// The TLS 1.3 record protection of an AEAD.
struct Tls13Aead(Aead);

static TLS13_AES_128_GCM: Tls13Aead = Tls13Aead(Aead::Aes128Gcm);
static TLS13_AES_256_GCM: Tls13Aead = Tls13Aead(Aead::Aes256Gcm);
static TLS13_CHACHA20_POLY1305: Tls13Aead = Tls13Aead(Aead::ChaCha20Poly1305);

struct Tls13Protect {
    keyed: Keyed,
    iv: Iv,
}

impl Tls13AeadAlgorithm for Tls13Aead {
    fn encrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageEncrypter> {
        Box::new(Tls13Protect {
            keyed: Keyed::new(self.0, &key, true),
            iv,
        })
    }

    fn decrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageDecrypter> {
        Box::new(Tls13Protect {
            keyed: Keyed::new(self.0, &key, false),
            iv,
        })
    }

    fn key_len(&self) -> usize {
        self.0.key_len()
    }

    fn extract_keys(
        &self,
        key: AeadKey,
        iv: Iv,
    ) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        Ok(self.0.secrets(key, iv))
    }
}

impl MessageEncrypter for Tls13Protect {
    fn encrypt(
        &mut self,
        msg: OutboundPlainMessage<'_>,
        seq: u64,
    ) -> Result<OutboundOpaqueMessage, Error> {
        let total = self.encrypted_payload_len(msg.payload.len());
        let mut data = Vec::with_capacity(total);
        msg.payload.copy_to_vec(&mut data);
        data.push(u8::from(msg.typ));
        let nonce = Nonce::new(&self.iv, seq).0;
        let tag = self
            .keyed
            .seal(&nonce, &make_tls13_aad(total), &mut data)
            .ok_or(Error::EncryptError)?;
        let mut payload = PrefixedPayload::with_capacity(total);
        payload.extend_from_slice(&data);
        payload.extend_from_slice(&tag);
        Ok(OutboundOpaqueMessage::new(
            ContentType::ApplicationData,
            ProtocolVersion::TLSv1_2,
            payload,
        ))
    }

    fn encrypted_payload_len(&self, payload_len: usize) -> usize {
        payload_len + 1 + TAG_LEN
    }
}

impl MessageDecrypter for Tls13Protect {
    fn decrypt<'a>(
        &mut self,
        mut msg: InboundOpaqueMessage<'a>,
        seq: u64,
    ) -> Result<InboundPlainMessage<'a>, Error> {
        let len = msg.payload.len();
        if len < TAG_LEN {
            return Err(Error::DecryptError);
        }
        let nonce = Nonce::new(&self.iv, seq).0;
        let aad = make_tls13_aad(len);
        let (data, tag) = msg.payload.split_at_mut(len - TAG_LEN);
        if !self.keyed.open(&nonce, &aad, data, tag) {
            return Err(Error::DecryptError);
        }
        msg.payload.truncate(len - TAG_LEN);
        msg.into_tls13_unpadded_message()
    }
}

/// The TLS 1.2 record protection of an AEAD.
struct Tls12Aead(Aead);

static TLS12_AES_128_GCM: Tls12Aead = Tls12Aead(Aead::Aes128Gcm);
static TLS12_AES_256_GCM: Tls12Aead = Tls12Aead(Aead::Aes256Gcm);
static TLS12_CHACHA20_POLY1305: Tls12Aead = Tls12Aead(Aead::ChaCha20Poly1305);

/// TLS 1.2 AES-GCM: a 4-byte salt and an explicit 8-byte nonce per record
/// (the sequence number xor the key block's extra bytes).
struct GcmProtect {
    keyed: Keyed,
    iv: Iv,
}

/// TLS 1.2 ChaCha20-Poly1305: the IV xor the sequence number.
struct ChaChaProtect {
    keyed: Keyed,
    iv: Iv,
}

impl Tls12AeadAlgorithm for Tls12Aead {
    fn encrypter(&self, key: AeadKey, iv: &[u8], extra: &[u8]) -> Box<dyn MessageEncrypter> {
        let keyed = Keyed::new(self.0, &key, true);
        let mut full = [0u8; NONCE_LEN];
        if self.0 == Aead::ChaCha20Poly1305 {
            full.copy_from_slice(iv);
            return Box::new(ChaChaProtect {
                keyed,
                iv: Iv::new(full),
            });
        }
        full[..4].copy_from_slice(iv);
        full[4..].copy_from_slice(extra);
        Box::new(GcmProtect {
            keyed,
            iv: Iv::new(full),
        })
    }

    fn decrypter(&self, key: AeadKey, iv: &[u8]) -> Box<dyn MessageDecrypter> {
        let keyed = Keyed::new(self.0, &key, false);
        let mut full = [0u8; NONCE_LEN];
        if self.0 == Aead::ChaCha20Poly1305 {
            full.copy_from_slice(iv);
            return Box::new(ChaChaProtect {
                keyed,
                iv: Iv::new(full),
            });
        }
        full[..4].copy_from_slice(iv);
        Box::new(GcmProtect {
            keyed,
            iv: Iv::new(full),
        })
    }

    fn key_block_shape(&self) -> KeyBlockShape {
        match self.0 {
            Aead::ChaCha20Poly1305 => KeyBlockShape {
                enc_key_len: 32,
                fixed_iv_len: 12,
                explicit_nonce_len: 0,
            },
            a => KeyBlockShape {
                enc_key_len: a.key_len(),
                fixed_iv_len: 4,
                explicit_nonce_len: GCM_EXPLICIT_LEN,
            },
        }
    }

    fn extract_keys(
        &self,
        key: AeadKey,
        iv: &[u8],
        explicit: &[u8],
    ) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        let mut full = [0u8; NONCE_LEN];
        if self.0 == Aead::ChaCha20Poly1305 {
            full.copy_from_slice(iv);
        } else {
            full[..4].copy_from_slice(iv);
            full[4..].copy_from_slice(explicit);
        }
        Ok(self.0.secrets(key, Iv::new(full)))
    }
}

impl MessageEncrypter for GcmProtect {
    fn encrypt(
        &mut self,
        msg: OutboundPlainMessage<'_>,
        seq: u64,
    ) -> Result<OutboundOpaqueMessage, Error> {
        let nonce = Nonce::new(&self.iv, seq).0;
        let aad = make_tls12_aad(seq, msg.typ, msg.version, msg.payload.len());
        let mut data = msg.payload.to_vec();
        let tag = self
            .keyed
            .seal(&nonce, &aad, &mut data)
            .ok_or(Error::EncryptError)?;
        let mut payload = PrefixedPayload::with_capacity(self.encrypted_payload_len(data.len()));
        payload.extend_from_slice(&nonce[4..]);
        payload.extend_from_slice(&data);
        payload.extend_from_slice(&tag);
        Ok(OutboundOpaqueMessage::new(msg.typ, msg.version, payload))
    }

    fn encrypted_payload_len(&self, payload_len: usize) -> usize {
        payload_len + GCM_EXPLICIT_LEN + TAG_LEN
    }
}

impl MessageDecrypter for GcmProtect {
    fn decrypt<'a>(
        &mut self,
        mut msg: InboundOpaqueMessage<'a>,
        seq: u64,
    ) -> Result<InboundPlainMessage<'a>, Error> {
        let len = msg.payload.len();
        if len < GCM_EXPLICIT_LEN + TAG_LEN {
            return Err(Error::DecryptError);
        }
        let mut nonce = [0u8; NONCE_LEN];
        nonce[..4].copy_from_slice(&self.iv.as_ref()[..4]);
        nonce[4..].copy_from_slice(&msg.payload[..GCM_EXPLICIT_LEN]);
        let plain = len - GCM_EXPLICIT_LEN - TAG_LEN;
        let aad = make_tls12_aad(seq, msg.typ, msg.version, plain);
        let (head, tag) = msg.payload.split_at_mut(len - TAG_LEN);
        if !self
            .keyed
            .open(&nonce, &aad, &mut head[GCM_EXPLICIT_LEN..], tag)
        {
            return Err(Error::DecryptError);
        }
        if plain > MAX_FRAGMENT_LEN {
            return Err(Error::PeerSentOversizedRecord);
        }
        msg.payload
            .copy_within(GCM_EXPLICIT_LEN..GCM_EXPLICIT_LEN + plain, 0);
        msg.payload.truncate(plain);
        Ok(msg.into_plain_message())
    }
}

impl MessageEncrypter for ChaChaProtect {
    fn encrypt(
        &mut self,
        msg: OutboundPlainMessage<'_>,
        seq: u64,
    ) -> Result<OutboundOpaqueMessage, Error> {
        let nonce = Nonce::new(&self.iv, seq).0;
        let aad = make_tls12_aad(seq, msg.typ, msg.version, msg.payload.len());
        let mut data = msg.payload.to_vec();
        let tag = self
            .keyed
            .seal(&nonce, &aad, &mut data)
            .ok_or(Error::EncryptError)?;
        let mut payload = PrefixedPayload::with_capacity(self.encrypted_payload_len(data.len()));
        payload.extend_from_slice(&data);
        payload.extend_from_slice(&tag);
        Ok(OutboundOpaqueMessage::new(msg.typ, msg.version, payload))
    }

    fn encrypted_payload_len(&self, payload_len: usize) -> usize {
        payload_len + TAG_LEN
    }
}

impl MessageDecrypter for ChaChaProtect {
    fn decrypt<'a>(
        &mut self,
        mut msg: InboundOpaqueMessage<'a>,
        seq: u64,
    ) -> Result<InboundPlainMessage<'a>, Error> {
        let len = msg.payload.len();
        if len < TAG_LEN {
            return Err(Error::DecryptError);
        }
        let plain = len - TAG_LEN;
        let nonce = Nonce::new(&self.iv, seq).0;
        let aad = make_tls12_aad(seq, msg.typ, msg.version, plain);
        let (data, tag) = msg.payload.split_at_mut(plain);
        if !self.keyed.open(&nonce, &aad, data, tag) {
            return Err(Error::DecryptError);
        }
        if plain > MAX_FRAGMENT_LEN {
            return Err(Error::PeerSentOversizedRecord);
        }
        msg.payload.truncate(plain);
        Ok(msg.into_plain_message())
    }
}

// ---------------------------------------------------------------------------
// Cipher suites
// ---------------------------------------------------------------------------

/// Messages a key may protect: 2^24 for AES-GCM (rustls' bound), no
/// limit for ChaCha20-Poly1305.
const GCM_LIMIT: u64 = 1 << 24;

const fn tls13(
    suite: CipherSuite,
    hash: &'static Hash,
    hkdf: &'static HkdfUsingHmac<'static>,
    aead: &'static Tls13Aead,
    limit: u64,
) -> Tls13CipherSuite {
    Tls13CipherSuite {
        common: CipherSuiteCommon {
            suite,
            hash_provider: hash,
            confidentiality_limit: limit,
        },
        hkdf_provider: hkdf,
        aead_alg: aead,
        quic: None,
    }
}

static TLS13_AES_256_GCM_SHA384: Tls13CipherSuite = tls13(
    CipherSuite::TLS13_AES_256_GCM_SHA384,
    &SHA384,
    &HKDF_SHA384,
    &TLS13_AES_256_GCM,
    GCM_LIMIT,
);
static TLS13_CHACHA20_POLY1305_SHA256: Tls13CipherSuite = tls13(
    CipherSuite::TLS13_CHACHA20_POLY1305_SHA256,
    &SHA256,
    &HKDF_SHA256,
    &TLS13_CHACHA20_POLY1305,
    u64::MAX,
);
static TLS13_AES_128_GCM_SHA256: Tls13CipherSuite = tls13(
    CipherSuite::TLS13_AES_128_GCM_SHA256,
    &SHA256,
    &HKDF_SHA256,
    &TLS13_AES_128_GCM,
    GCM_LIMIT,
);

/// The schemes an RSA server key signs ECDHE parameters with.
static RSA_SCHEMES: [SignatureScheme; 6] = [
    SignatureScheme::RSA_PSS_SHA512,
    SignatureScheme::RSA_PSS_SHA384,
    SignatureScheme::RSA_PSS_SHA256,
    SignatureScheme::RSA_PKCS1_SHA512,
    SignatureScheme::RSA_PKCS1_SHA384,
    SignatureScheme::RSA_PKCS1_SHA256,
];

/// The schemes an ECDSA or `EdDSA` server key signs ECDHE parameters with.
static ECDSA_SCHEMES: [SignatureScheme; 5] = [
    SignatureScheme::ED25519,
    SignatureScheme::ED448,
    SignatureScheme::ECDSA_NISTP521_SHA512,
    SignatureScheme::ECDSA_NISTP384_SHA384,
    SignatureScheme::ECDSA_NISTP256_SHA256,
];

const fn tls12(
    suite: CipherSuite,
    hash: &'static Hash,
    prf: &'static PrfUsingHmac<'static>,
    sign: &'static [SignatureScheme],
    aead: &'static Tls12Aead,
    limit: u64,
) -> Tls12CipherSuite {
    Tls12CipherSuite {
        common: CipherSuiteCommon {
            suite,
            hash_provider: hash,
            confidentiality_limit: limit,
        },
        prf_provider: prf,
        kx: KeyExchangeAlgorithm::ECDHE,
        sign,
        aead_alg: aead,
    }
}

static ECDHE_RSA_AES128_GCM_SHA256: Tls12CipherSuite = tls12(
    CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
    &SHA256,
    &PRF_SHA256,
    &RSA_SCHEMES,
    &TLS12_AES_128_GCM,
    GCM_LIMIT,
);
static ECDHE_ECDSA_AES128_GCM_SHA256: Tls12CipherSuite = tls12(
    CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
    &SHA256,
    &PRF_SHA256,
    &ECDSA_SCHEMES,
    &TLS12_AES_128_GCM,
    GCM_LIMIT,
);
static ECDHE_RSA_AES256_GCM_SHA384: Tls12CipherSuite = tls12(
    CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
    &SHA384,
    &PRF_SHA384,
    &RSA_SCHEMES,
    &TLS12_AES_256_GCM,
    GCM_LIMIT,
);
static ECDHE_ECDSA_AES256_GCM_SHA384: Tls12CipherSuite = tls12(
    CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
    &SHA384,
    &PRF_SHA384,
    &ECDSA_SCHEMES,
    &TLS12_AES_256_GCM,
    GCM_LIMIT,
);
static ECDHE_ECDSA_CHACHA20_POLY1305: Tls12CipherSuite = tls12(
    CipherSuite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256,
    &SHA256,
    &PRF_SHA256,
    &ECDSA_SCHEMES,
    &TLS12_CHACHA20_POLY1305,
    u64::MAX,
);
static ECDHE_RSA_CHACHA20_POLY1305: Tls12CipherSuite = tls12(
    CipherSuite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256,
    &SHA256,
    &PRF_SHA256,
    &RSA_SCHEMES,
    &TLS12_CHACHA20_POLY1305,
    u64::MAX,
);

/// The suites, in the order OpenSSL 3.0.13 offers them under PHP's
/// default cipher list: TLS 1.3's (`TLS_DEFAULT_CIPHERSUITES`), then those
/// of `OPENSSL_DEFAULT_STREAM_CIPHERS` rustls negotiates.
pub(super) static CIPHER_SUITES: [SupportedCipherSuite; 9] = [
    SupportedCipherSuite::Tls13(&TLS13_AES_256_GCM_SHA384),
    SupportedCipherSuite::Tls13(&TLS13_CHACHA20_POLY1305_SHA256),
    SupportedCipherSuite::Tls13(&TLS13_AES_128_GCM_SHA256),
    SupportedCipherSuite::Tls12(&ECDHE_RSA_AES128_GCM_SHA256),
    SupportedCipherSuite::Tls12(&ECDHE_ECDSA_AES128_GCM_SHA256),
    SupportedCipherSuite::Tls12(&ECDHE_RSA_AES256_GCM_SHA384),
    SupportedCipherSuite::Tls12(&ECDHE_ECDSA_AES256_GCM_SHA384),
    SupportedCipherSuite::Tls12(&ECDHE_ECDSA_CHACHA20_POLY1305),
    SupportedCipherSuite::Tls12(&ECDHE_RSA_CHACHA20_POLY1305),
];

/// `SSL_CIPHER_get_name` and `SSL_CIPHER_get_bits` of a suite here.
#[must_use]
pub fn suite_info(suite: CipherSuite) -> Option<(&'static str, i32)> {
    Some(match suite {
        CipherSuite::TLS13_AES_256_GCM_SHA384 => ("TLS_AES_256_GCM_SHA384", 256),
        CipherSuite::TLS13_CHACHA20_POLY1305_SHA256 => ("TLS_CHACHA20_POLY1305_SHA256", 256),
        CipherSuite::TLS13_AES_128_GCM_SHA256 => ("TLS_AES_128_GCM_SHA256", 128),
        CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256 => ("ECDHE-RSA-AES128-GCM-SHA256", 128),
        CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256 => {
            ("ECDHE-ECDSA-AES128-GCM-SHA256", 128)
        }
        CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384 => ("ECDHE-RSA-AES256-GCM-SHA384", 256),
        CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384 => {
            ("ECDHE-ECDSA-AES256-GCM-SHA384", 256)
        }
        CipherSuite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256 => {
            ("ECDHE-ECDSA-CHACHA20-POLY1305", 256)
        }
        CipherSuite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256 => {
            ("ECDHE-RSA-CHACHA20-POLY1305", 256)
        }
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Key exchange
// ---------------------------------------------------------------------------

/// A named group of the ECDHE key exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    X25519,
    X448,
    /// A prime curve by its NID.
    Prime(i32, NamedGroup),
}

impl Group {
    fn named(self) -> NamedGroup {
        match self {
            Group::X25519 => NamedGroup::X25519,
            Group::X448 => NamedGroup::X448,
            Group::Prime(_, n) => n,
        }
    }
}

#[derive(Debug)]
struct KxGroup(Group);

static X25519: KxGroup = KxGroup(Group::X25519);
static SECP256R1: KxGroup = KxGroup(Group::Prime(415, NamedGroup::secp256r1));
static X448: KxGroup = KxGroup(Group::X448);
static SECP521R1: KxGroup = KxGroup(Group::Prime(716, NamedGroup::secp521r1));
static SECP384R1: KxGroup = KxGroup(Group::Prime(715, NamedGroup::secp384r1));

/// The groups in OpenSSL 3.0.13's default order (`DEFAULT_GROUPS`),
/// without the finite-field ones.
pub(super) static KX_GROUPS: [&dyn SupportedKxGroup; 5] =
    [&X25519, &SECP256R1, &X448, &SECP521R1, &SECP384R1];

/// The private half of a key share.
enum Secret {
    Ecx(ecx::EcxKey),
    Prime(bn::Bn),
}

struct KeyShare {
    group: Group,
    secret: Secret,
    public: Vec<u8>,
}

impl SupportedKxGroup for KxGroup {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let mark = err::set_mark();
        let share = match self.0 {
            Group::X25519 | Group::X448 => {
                let kind = if self.0 == Group::X25519 {
                    ecx::EcxKind::X25519
                } else {
                    ecx::EcxKind::X448
                };
                ecx::EcxKey::generate(kind).map(|k| KeyShare {
                    group: self.0,
                    public: k.pub_key.clone(),
                    secret: Secret::Ecx(k),
                })
            }
            Group::Prime(nid, _) => ec::Group::by_nid(nid).and_then(|g| {
                let k = ec::EcKey::generate(g.clone())?;
                let public = g.encode_point(k.pub_key.as_ref()?, false);
                Some(KeyShare {
                    group: self.0,
                    public,
                    secret: Secret::Prime(k.priv_key?),
                })
            }),
        };
        err::pop_to_mark(mark);
        share
            .map(|s| Box::new(s) as Box<dyn ActiveKeyExchange>)
            .ok_or(Error::FailedToGetRandomBytes)
    }

    fn name(&self) -> NamedGroup {
        self.0.named()
    }
}

impl ActiveKeyExchange for KeyShare {
    fn complete(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        let mark = err::set_mark();
        let shared = match (&self.secret, self.group) {
            (Secret::Ecx(k), _) => {
                ecx::EcxKey::from_raw(k.kind, None, Some(peer)).and_then(|p| k.derive(&p))
            }
            (Secret::Prime(d), Group::Prime(nid, _)) => ec::Group::by_nid(nid).and_then(|g| {
                // An uncompressed point only (RFC 8446 §4.2.8.2).
                if peer.first() != Some(&4) {
                    return None;
                }
                let pt = g.decode_point(peer)?;
                let key = ec::EcKey {
                    group: g,
                    pub_key: None,
                    priv_key: Some(d.clone()),
                    conv_form: 4,
                };
                key.derive(&pt)
            }),
            (Secret::Prime(_), _) => None,
        };
        err::pop_to_mark(mark);
        shared
            .map(SharedSecret::from)
            .ok_or(Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))
    }

    fn pub_key(&self) -> &[u8] {
        &self.public
    }

    fn group(&self) -> NamedGroup {
        self.group.named()
    }
}

// ---------------------------------------------------------------------------
// Randomness and keys
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Random;

impl SecureRandom for Random {
    fn fill(&self, buf: &mut [u8]) -> Result<(), GetRandomFailed> {
        getrandom::fill(buf).map_err(|_| GetRandomFailed)
    }
}

/// Keys are given to rustls ready made ([`super::sign`]); this loads none.
#[derive(Debug)]
struct NoKeys;

impl KeyProvider for NoKeys {
    fn load_private_key(&self, _key: PrivateKeyDer<'static>) -> Result<Arc<dyn SigningKey>, Error> {
        Err(Error::General("no key loading".into()))
    }
}

/// The provider: the verifiers of [`super::verify`] check signatures
/// themselves, so no webpki algorithms are listed.
pub(super) fn provider() -> CryptoProvider {
    CryptoProvider {
        cipher_suites: CIPHER_SUITES.to_vec(),
        kx_groups: KX_GROUPS.to_vec(),
        signature_verification_algorithms: WebPkiSupportedAlgorithms {
            all: &[],
            mapping: &[],
        },
        secure_random: &Random,
        key_provider: &NoKeys,
    }
}

/// `NID_X9_62_prime256v1`, `NID_secp384r1` and `NID_secp521r1`.
const NID_X9_62_PRIME256V1: i32 = 415;
const NID_SECP384R1: i32 = 715;
const NID_SECP521R1: i32 = 716;

/// The kind of server key [`SignKey`] signs with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyKind {
    Rsa,
    /// ECDSA on the named curve whose scheme this is.
    Ecdsa(SignatureScheme),
    Ed25519,
    Ed448,
}

/// The schemes an RSA server key signs with, in libssl's order
/// (`tls12_sigalgs`): RSA-PSS, then PKCS#1, SHA-256 first.
static RSA_SIGN: [SignatureScheme; 6] = [
    SignatureScheme::RSA_PSS_SHA256,
    SignatureScheme::RSA_PSS_SHA384,
    SignatureScheme::RSA_PSS_SHA512,
    SignatureScheme::RSA_PKCS1_SHA256,
    SignatureScheme::RSA_PKCS1_SHA384,
    SignatureScheme::RSA_PKCS1_SHA512,
];

/// A server's private key as rustls signs with it: RSA, ECDSA on P-256,
/// P-384 or P-521, Ed25519 or Ed448. [`Pkey`] is not `Send`, so the key
/// is kept as PKCS#8 and read again for each signature.
#[derive(Debug)]
pub(super) struct SignKey {
    pkcs8: Arc<[u8]>,
    kind: KeyKind,
}

impl SignKey {
    /// The key of `pkcs8`; `None` for a kind rustls cannot sign with.
    pub(super) fn new(pkcs8: &[u8]) -> Option<SignKey> {
        let mark = err::set_mark();
        let k = Pkey::from_pkcs8(pkcs8);
        err::pop_to_mark(mark);
        let kind = match k?.key() {
            Key::Rsa(_) => KeyKind::Rsa,
            Key::Ec {
                key,
                explicit: false,
            } => KeyKind::Ecdsa(match key.group.nid {
                NID_X9_62_PRIME256V1 => SignatureScheme::ECDSA_NISTP256_SHA256,
                NID_SECP384R1 => SignatureScheme::ECDSA_NISTP384_SHA384,
                NID_SECP521R1 => SignatureScheme::ECDSA_NISTP521_SHA512,
                _ => return None,
            }),
            Key::Ecx(x) if x.kind == ecx::EcxKind::Ed25519 => KeyKind::Ed25519,
            Key::Ecx(x) if x.kind == ecx::EcxKind::Ed448 => KeyKind::Ed448,
            _ => return None,
        };
        Some(SignKey {
            pkcs8: pkcs8.into(),
            kind,
        })
    }
}

impl SigningKey for SignKey {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn Signer>> {
        let ours: &[SignatureScheme] = match &self.kind {
            KeyKind::Rsa => &RSA_SIGN,
            KeyKind::Ecdsa(s) => std::slice::from_ref(s),
            KeyKind::Ed25519 => &[SignatureScheme::ED25519],
            KeyKind::Ed448 => &[SignatureScheme::ED448],
        };
        let scheme = *ours.iter().find(|s| offered.contains(s))?;
        Some(Box::new(Signing {
            pkcs8: self.pkcs8.clone(),
            scheme,
        }))
    }

    fn algorithm(&self) -> SignatureAlgorithm {
        match self.kind {
            KeyKind::Rsa => SignatureAlgorithm::RSA,
            KeyKind::Ecdsa(_) => SignatureAlgorithm::ECDSA,
            KeyKind::Ed25519 => SignatureAlgorithm::ED25519,
            KeyKind::Ed448 => SignatureAlgorithm::ED448,
        }
    }
}

/// One signature of a handshake ([`SignKey::choose_scheme`]).
#[derive(Debug)]
struct Signing {
    pkcs8: Arc<[u8]>,
    scheme: SignatureScheme,
}

impl Signing {
    fn sign_here(&self, msg: &[u8]) -> Option<Vec<u8>> {
        use SignatureScheme as S;
        let k = Pkey::from_pkcs8(&self.pkcs8)?;
        let md = match self.scheme {
            S::RSA_PSS_SHA256 | S::RSA_PKCS1_SHA256 | S::ECDSA_NISTP256_SHA256 => {
                Some(MdAlg::Sha256)
            }
            S::RSA_PSS_SHA384 | S::RSA_PKCS1_SHA384 | S::ECDSA_NISTP384_SHA384 => {
                Some(MdAlg::Sha384)
            }
            S::RSA_PSS_SHA512 | S::RSA_PKCS1_SHA512 | S::ECDSA_NISTP521_SHA512 => {
                Some(MdAlg::Sha512)
            }
            _ => None,
        };
        let pss = matches!(
            self.scheme,
            S::RSA_PSS_SHA256 | S::RSA_PSS_SHA384 | S::RSA_PSS_SHA512
        );
        match (k.key(), md) {
            // RSA_PSS_SALTLEN_DIGEST, as libssl signs.
            (Key::Rsa(r), Some(md)) if pss => {
                r.sign_pss(md, &md.digest_of(&[msg]), rsa::saltlen::DIGEST)
            }
            (Key::Rsa(r), Some(md)) => r.sign_pkcs1(md, &md.digest_of(&[msg])),
            (Key::Ec { key, .. }, Some(md)) => key.sign(&md.digest_of(&[msg])),
            (Key::Ecx(x), None) => x.sign(msg),
            _ => None,
        }
    }
}

impl Signer for Signing {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        let mark = err::set_mark();
        let sig = self.sign_here(message);
        err::pop_to_mark(mark);
        sig.ok_or_else(|| Error::General("signing failed".into()))
    }

    fn scheme(&self) -> SignatureScheme {
        self.scheme
    }
}
