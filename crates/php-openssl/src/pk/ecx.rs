// Derived from OpenSSL 3.0.13 crypto/ec/ecx_key.c, ecx_meth.c and
// providers/implementations/exchange/ecx_exch.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! X25519, X448, Ed25519 and Ed448 keys (`ECX_KEY`): raw keys, the public
//! key from the private one, the shared secret, and pure `EdDSA` signatures,
//! on `x25519-dalek` and `ed25519-dalek` for the 25519 curves and
//! [`super::curve448`] for the 448 ones.

use super::err::{self, lib};

/// Which curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EcxKind {
    X25519,
    X448,
    Ed25519,
    Ed448,
}

impl EcxKind {
    /// The raw key length.
    pub fn key_len(self) -> usize {
        match self {
            EcxKind::X25519 | EcxKind::Ed25519 => 32,
            EcxKind::X448 => 56,
            EcxKind::Ed448 => 57,
        }
    }

    /// The OID contents (RFC 8410).
    pub fn oid(self) -> &'static [u8] {
        match self {
            EcxKind::X25519 => &[0x2b, 0x65, 0x6e],
            EcxKind::X448 => &[0x2b, 0x65, 0x6f],
            EcxKind::Ed25519 => &[0x2b, 0x65, 0x70],
            EcxKind::Ed448 => &[0x2b, 0x65, 0x71],
        }
    }

    /// The kind with this OID.
    pub fn from_oid(oid: &[u8]) -> Option<EcxKind> {
        [
            EcxKind::X25519,
            EcxKind::X448,
            EcxKind::Ed25519,
            EcxKind::Ed448,
        ]
        .into_iter()
        .find(|k| k.oid() == oid)
    }
}

/// An `ECX_KEY`.
#[derive(Debug, Clone)]
pub struct EcxKey {
    pub kind: EcxKind,
    pub pub_key: Vec<u8>,
    pub priv_key: Option<Vec<u8>>,
}

fn not_implemented() {
    // The operation is missing here; libcrypto would perform it.
    err::raise(lib::PROV, err::R_UNSUPPORTED);
}

/// The public key of a private key.
fn public_of(kind: EcxKind, priv_key: &[u8]) -> Option<Vec<u8>> {
    match kind {
        EcxKind::X25519 => {
            let k: [u8; 32] = priv_key.try_into().ok()?;
            let s = x25519_dalek::StaticSecret::from(k);
            Some(x25519_dalek::PublicKey::from(&s).to_bytes().to_vec())
        }
        EcxKind::Ed25519 => {
            let k: [u8; 32] = priv_key.try_into().ok()?;
            let s = ed25519_dalek::SigningKey::from_bytes(&k);
            Some(s.verifying_key().to_bytes().to_vec())
        }
        EcxKind::X448 => super::curve448::x448_public(priv_key),
        EcxKind::Ed448 => super::curve448::ed448_public(priv_key),
    }
}

impl EcxKey {
    /// `ossl_ecx_key_fromdata`/`ecx_key_op`: from raw private and/or
    /// public bytes, the public key derived when only the private is given.
    pub fn from_raw(
        kind: EcxKind,
        priv_key: Option<&[u8]>,
        pub_key: Option<&[u8]>,
    ) -> Option<EcxKey> {
        // ossl_ecx_key_fromdata: a wrong length fails without an error.
        let len = kind.key_len();
        if priv_key.is_some_and(|p| p.len() != len) || pub_key.is_some_and(|p| p.len() != len) {
            return None;
        }
        let pub_key = match (pub_key, priv_key) {
            (Some(p), _) => p.to_vec(),
            (None, Some(k)) => public_of(kind, k)?,
            (None, None) => return None,
        };
        Some(EcxKey {
            kind,
            pub_key,
            priv_key: priv_key.map(<[u8]>::to_vec),
        })
    }

    /// Key generation.
    pub fn generate(kind: EcxKind) -> Option<EcxKey> {
        let mut k = vec![0u8; kind.key_len()];
        getrandom::fill(&mut k).ok()?;
        if kind == EcxKind::X25519 {
            k[0] &= 0xF8;
            k[31] &= 0x7F;
            k[31] |= 0x40;
        }
        let pub_key = public_of(kind, &k)?;
        Some(EcxKey {
            kind,
            pub_key,
            priv_key: Some(k),
        })
    }

    /// `EVP_PKEY_get_bits`.
    pub fn bits(&self) -> u32 {
        match self.kind {
            EcxKind::X25519 => 253,
            EcxKind::Ed25519 => 256,
            EcxKind::X448 => 448,
            EcxKind::Ed448 => 456,
        }
    }

    /// `EVP_PKEY_get_size`.
    pub fn size(&self) -> usize {
        match self.kind {
            EcxKind::X25519 => 32,
            EcxKind::X448 => 56,
            EcxKind::Ed25519 => 64,
            EcxKind::Ed448 => 114,
        }
    }

    /// The X25519/X448 shared secret.
    pub fn derive(&self, peer: &EcxKey) -> Option<Vec<u8>> {
        let Some(k) = &self.priv_key else {
            err::raise(lib::PROV, 128); // PROV_R_MISSING_KEY
            return None;
        };
        let s = match self.kind {
            EcxKind::X25519 => {
                let k: [u8; 32] = k.as_slice().try_into().ok()?;
                let u: [u8; 32] = peer.pub_key.as_slice().try_into().ok()?;
                Some(x25519_dalek::x25519(k, u).to_vec()).filter(|s| s.iter().any(|&b| b != 0))
            }
            EcxKind::X448 => super::curve448::x448(k, &peer.pub_key),
            EcxKind::Ed25519 | EcxKind::Ed448 => {
                not_implemented();
                return None;
            }
        };
        if s.is_none() {
            // ossl_x25519/ossl_x448 refuse an all-zero result.
            err::raise(lib::PROV, 164); // PROV_R_FAILED_DURING_DERIVATION
        }
        s
    }

    /// Pure Ed25519 (`ossl_ed25519_sign`).
    pub fn sign(&self, msg: &[u8]) -> Option<Vec<u8>> {
        use ed25519_dalek::Signer;
        let Some(k) = &self.priv_key else {
            err::raise(lib::PROV, 221); // PROV_R_NOT_A_PRIVATE_KEY
            return None;
        };
        match self.kind {
            EcxKind::Ed25519 => {
                let k: [u8; 32] = k.as_slice().try_into().ok()?;
                let s = ed25519_dalek::SigningKey::from_bytes(&k);
                Some(s.sign(msg).to_bytes().to_vec())
            }
            EcxKind::Ed448 => super::curve448::ed448_sign(k, &self.pub_key, msg),
            EcxKind::X25519 | EcxKind::X448 => {
                not_implemented();
                None
            }
        }
    }

    /// `ossl_ed25519_verify`: 1 or 0.
    pub fn verify(&self, msg: &[u8], sig: &[u8]) -> i32 {
        if self.kind == EcxKind::Ed448 {
            return super::curve448::ed448_verify(&self.pub_key, msg, sig);
        }
        if self.kind != EcxKind::Ed25519 {
            not_implemented();
            return -1;
        }
        let Ok(pk) = <[u8; 32]>::try_from(self.pub_key.as_slice()) else {
            return 0;
        };
        let Ok(vk) = ed25519_dalek::VerifyingKey::from_bytes(&pk) else {
            return 0;
        };
        let Ok(sig) = ed25519_dalek::Signature::from_slice(sig) else {
            return 0;
        };
        i32::from(vk.verify_strict(msg, &sig).is_ok())
    }
}
