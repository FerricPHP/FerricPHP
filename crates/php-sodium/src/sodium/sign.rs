// Derived from libsodium 1.0.18 src/libsodium/crypto_sign/ed25519/ref10/keypair.c,
//   crypto_sign/ed25519/ref10/sign.c, crypto_sign/ed25519/ref10/open.c and
//   crypto_sign/ed25519/sign_ed25519.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! Ed25519 signatures (`crypto_sign`), deterministic as libsodium builds
//! them by default, with its strict verification (canonical S, no
//! small-order R or public key, canonical public key).

use super::ed25519::{
    p3_tobytes, pk_to_curve25519, sc_muladd, sc_reduce, scalarmult_base, signature_acceptable,
    verify_with_hash,
};
use super::hmac::{sha512, Sha512State};

fn clamp(k: &mut [u8; 32]) {
    k[0] &= 0xf8;
    k[31] &= 0x7f;
    k[31] |= 0x40;
}

/// `crypto_sign_ed25519_seed_keypair()`: (pk, sk), sk = seed ‖ pk.
pub fn seed_keypair(seed: &[u8; 32]) -> ([u8; 32], [u8; 64]) {
    let h = sha512(seed);
    let mut a = [0u8; 32];
    a.copy_from_slice(&h[..32]);
    clamp(&mut a);
    let pk = p3_tobytes(&scalarmult_base(&a));
    let mut sk = [0u8; 64];
    sk[..32].copy_from_slice(seed);
    sk[32..].copy_from_slice(&pk);
    (pk, sk)
}

/// `crypto_sign_ed25519_detached()`.
pub fn detached(m: &[u8], sk: &[u8; 64]) -> [u8; 64] {
    let az = sha512(&sk[..32]);
    let mut hs = Sha512State::new();
    hs.update(&az[32..]);
    hs.update(m);
    let nonce = sc_reduce(&hs.finalize());
    let mut sig = [0u8; 64];
    sig[..32].copy_from_slice(&p3_tobytes(&scalarmult_base(&nonce)));
    sig[32..].copy_from_slice(&sk[32..]);
    let mut hs = Sha512State::new();
    hs.update(&sig);
    hs.update(m);
    let hram = sc_reduce(&hs.finalize());
    let mut a = [0u8; 32];
    a.copy_from_slice(&az[..32]);
    clamp(&mut a);
    sig[32..].copy_from_slice(&sc_muladd(&hram, &a, &nonce));
    sig
}

/// `crypto_sign_ed25519_verify_detached()`: whether `sig` signs `m`.
pub fn verify_detached(sig: &[u8; 64], m: &[u8], pk: &[u8; 32]) -> bool {
    if !signature_acceptable(sig, pk) {
        return false;
    }
    let mut hs = Sha512State::new();
    hs.update(&sig[..32]);
    hs.update(pk);
    hs.update(m);
    let h = sc_reduce(&hs.finalize());
    verify_with_hash(sig, pk, &h)
}

/// `crypto_sign_ed25519()`: signature ‖ message.
pub fn sign(m: &[u8], sk: &[u8; 64]) -> Vec<u8> {
    let sig = detached(m, sk);
    let mut sm = Vec::with_capacity(64 + m.len());
    sm.extend_from_slice(&sig);
    sm.extend_from_slice(m);
    sm
}

/// `crypto_sign_ed25519_open()`: the message, or `None`.
pub fn open(sm: &[u8], pk: &[u8; 32]) -> Option<Vec<u8>> {
    if sm.len() < 64 {
        return None;
    }
    let mut sig = [0u8; 64];
    sig.copy_from_slice(&sm[..64]);
    verify_detached(&sig, &sm[64..], pk).then(|| sm[64..].to_vec())
}

/// `crypto_sign_ed25519_pk_to_curve25519()`.
pub fn pk_to_x25519(pk: &[u8; 32]) -> Option<[u8; 32]> {
    pk_to_curve25519(pk)
}

/// `crypto_sign_ed25519_sk_to_curve25519()`.
pub fn sk_to_x25519(sk: &[u8; 64]) -> [u8; 32] {
    let h = sha512(&sk[..32]);
    let mut out = [0u8; 32];
    out.copy_from_slice(&h[..32]);
    clamp(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sodium::utils::bin2hex;

    #[test]
    fn rfc8032_test1() {
        let mut seed = [0u8; 32];
        let d = crate::sodium::utils::hex2bin(
            32,
            b"9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
            None,
        );
        seed.copy_from_slice(&d.bin);
        let (pk, sk) = seed_keypair(&seed);
        assert_eq!(
            bin2hex(&pk),
            b"d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
        );
        let sig = detached(b"", &sk);
        assert_eq!(
            bin2hex(&sig),
            b"e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155\
              5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
                .as_slice()
        );
        assert!(verify_detached(&sig, b"", &pk));
        assert!(!verify_detached(&sig, b"x", &pk));
        let sm = sign(b"msg", &sk);
        assert_eq!(open(&sm, &pk).unwrap(), b"msg");
        let x = pk_to_x25519(&pk).unwrap();
        assert_eq!(crate::sodium::ed25519::x25519_base(&sk_to_x25519(&sk)), x);
    }
}
