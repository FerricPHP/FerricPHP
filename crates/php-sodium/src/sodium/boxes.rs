// Derived from libsodium 1.0.18 src/libsodium/crypto_secretbox/crypto_secretbox_easy.c,
//   crypto_box/crypto_box_easy.c, crypto_box/crypto_box_seal.c,
//   crypto_box/curve25519xsalsa20poly1305/box_curve25519xsalsa20poly1305.c and
//   crypto_shorthash/siphash24/ref/shorthash_siphash24_ref.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! `crypto_secretbox` (XSalsa20-Poly1305), `crypto_box`
//! (X25519-XSalsa20-Poly1305) with its sealed form, and
//! `crypto_shorthash` (SipHash-2-4).

use super::{blake2b, ed25519, hmac, poly1305, salsa20};

pub const MACBYTES: usize = 16;

/// `crypto_secretbox_detached()`: encrypts `m` into `c`, as long as `m`,
/// and returns the tag.
fn secretbox_detached(m: &[u8], c: &mut [u8], n: &[u8; 24], k: &[u8; 32]) -> [u8; 16] {
    // The first 32 keystream bytes are the Poly1305 key; the message is
    // XORed with the keystream from byte 32 on.
    let (subkey, n8) = salsa20::xsalsa_subkey(n, k);
    let mut block0 = [0u8; 64];
    let mlen0 = m.len().min(32);
    block0[32..32 + mlen0].copy_from_slice(&m[..mlen0]);
    salsa20::xor_ic(&mut block0[..32 + mlen0], &n8, 0, &subkey);
    let mut polykey = [0u8; 32];
    polykey.copy_from_slice(&block0[..32]);
    c[..mlen0].copy_from_slice(&block0[32..32 + mlen0]);
    if m.len() > mlen0 {
        salsa20::xor_ic_into(&m[mlen0..], &mut c[mlen0..], &n8, 1, &subkey);
    }
    poly1305::onetimeauth(c, &polykey)
}

/// `crypto_secretbox_easy()` into `out`, `MACBYTES` longer than `m`:
/// MAC ‖ ciphertext.
fn secretbox_easy_into(m: &[u8], n: &[u8; 24], k: &[u8; 32], out: &mut [u8]) {
    let (mac, c) = out.split_at_mut(MACBYTES);
    mac.copy_from_slice(&secretbox_detached(m, c, n, k));
}

/// `crypto_secretbox_easy()`: MAC ‖ ciphertext.
pub fn secretbox_easy(m: &[u8], n: &[u8; 24], k: &[u8; 32]) -> Vec<u8> {
    let mut out = vec![0u8; MACBYTES + m.len()];
    secretbox_easy_into(m, n, k, &mut out);
    out
}

/// `crypto_secretbox_open_easy()`: `None` when the tag does not verify.
pub fn secretbox_open_easy(c: &[u8], n: &[u8; 24], k: &[u8; 32]) -> Option<Vec<u8>> {
    if c.len() < MACBYTES {
        return None;
    }
    let (mac, ct) = c.split_at(MACBYTES);
    let (subkey, n8) = salsa20::xsalsa_subkey(n, k);
    let mut polykey = [0u8; 32];
    salsa20::xor_ic(&mut polykey, &n8, 0, &subkey);
    if poly1305::onetimeauth_verify(mac, ct, &polykey) != 0 {
        return None;
    }
    let mut block0 = [0u8; 64];
    let mlen0 = ct.len().min(32);
    block0[32..32 + mlen0].copy_from_slice(&ct[..mlen0]);
    salsa20::xor_ic(&mut block0[..32 + mlen0], &n8, 0, &subkey);
    let mut m = vec![0u8; ct.len()];
    m[..mlen0].copy_from_slice(&block0[32..32 + mlen0]);
    if ct.len() > mlen0 {
        salsa20::xor_ic_into(&ct[mlen0..], &mut m[mlen0..], &n8, 1, &subkey);
    }
    Some(m)
}

/// `crypto_box_seed_keypair()`: (pk, sk).
pub fn box_seed_keypair(seed: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    let hash = hmac::sha512(seed);
    let mut sk = [0u8; 32];
    sk.copy_from_slice(&hash[..32]);
    (ed25519::x25519_base(&sk), sk)
}

/// `crypto_box_beforenm()`: `None` when the shared point is unusable.
pub fn box_beforenm(pk: &[u8; 32], sk: &[u8; 32]) -> Option<[u8; 32]> {
    let s = ed25519::x25519(sk, pk)?;
    Some(salsa20::hsalsa20(&[0; 16], &s))
}

/// `crypto_box_easy()`.
pub fn box_easy(m: &[u8], n: &[u8; 24], pk: &[u8; 32], sk: &[u8; 32]) -> Option<Vec<u8>> {
    let k = box_beforenm(pk, sk)?;
    Some(secretbox_easy(m, n, &k))
}

/// `crypto_box_open_easy()`.
pub fn box_open_easy(c: &[u8], n: &[u8; 24], pk: &[u8; 32], sk: &[u8; 32]) -> Option<Vec<u8>> {
    let k = box_beforenm(pk, sk)?;
    secretbox_open_easy(c, n, &k)
}

/// `_crypto_box_seal_nonce()`: BLAKE2b-192(pk1 ‖ pk2).
fn seal_nonce(pk1: &[u8; 32], pk2: &[u8; 32]) -> [u8; 24] {
    let mut st = blake2b::State::new(24, &[], None, None);
    st.update(pk1);
    st.update(pk2);
    let mut nonce = [0u8; 24];
    st.finalize(&mut nonce);
    nonce
}

/// `crypto_box_seal()` with the ephemeral secret key `esk` (random in
/// libsodium; the caller draws it).
pub fn box_seal(m: &[u8], pk: &[u8; 32], esk: &[u8; 32]) -> Option<Vec<u8>> {
    let epk = ed25519::x25519_base(esk);
    let nonce = seal_nonce(&epk, pk);
    // `crypto_box_easy()` straight after the ephemeral public key.
    let k = box_beforenm(pk, esk)?;
    let mut c = vec![0u8; 32 + MACBYTES + m.len()];
    c[..32].copy_from_slice(&epk);
    secretbox_easy_into(m, &nonce, &k, &mut c[32..]);
    Some(c)
}

/// `crypto_box_seal_open()`.
pub fn box_seal_open(c: &[u8], pk: &[u8; 32], sk: &[u8; 32]) -> Option<Vec<u8>> {
    if c.len() < 32 + MACBYTES {
        return None;
    }
    let mut epk = [0u8; 32];
    epk.copy_from_slice(&c[..32]);
    let nonce = seal_nonce(&epk, pk);
    box_open_easy(&c[32..], &nonce, &epk, sk)
}

/// `crypto_shorthash_siphash24()`.
pub fn shorthash(input: &[u8], k: &[u8; 16]) -> [u8; 8] {
    let (kw, _) = k.as_chunks::<8>();
    let k0 = u64::from_le_bytes(kw[0]);
    let k1 = u64::from_le_bytes(kw[1]);
    let mut v0 = 0x736f_6d65_7073_6575_u64 ^ k0;
    let mut v1 = 0x646f_7261_6e64_6f6d_u64 ^ k1;
    let mut v2 = 0x6c79_6765_6e65_7261_u64 ^ k0;
    let mut v3 = 0x7465_6462_7974_6573_u64 ^ k1;
    macro_rules! sipround {
        () => {
            v0 = v0.wrapping_add(v1);
            v1 = v1.rotate_left(13);
            v1 ^= v0;
            v0 = v0.rotate_left(32);
            v2 = v2.wrapping_add(v3);
            v3 = v3.rotate_left(16);
            v3 ^= v2;
            v0 = v0.wrapping_add(v3);
            v3 = v3.rotate_left(21);
            v3 ^= v0;
            v2 = v2.wrapping_add(v1);
            v1 = v1.rotate_left(17);
            v1 ^= v2;
            v2 = v2.rotate_left(32);
        };
    }
    let (chunks, rest) = input.as_chunks::<8>();
    for c in chunks {
        let m = u64::from_le_bytes(*c);
        v3 ^= m;
        sipround!();
        sipround!();
        v0 ^= m;
    }
    let mut b = (input.len() as u64) << 56;
    for (i, &byte) in rest.iter().enumerate() {
        b |= u64::from(byte) << (8 * i);
    }
    v3 ^= b;
    sipround!();
    sipround!();
    v0 ^= b;
    v2 ^= 0xff;
    sipround!();
    sipround!();
    sipround!();
    sipround!();
    (v0 ^ v1 ^ v2 ^ v3).to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secretbox_round_trip() {
        let k = [7u8; 32];
        let n = [9u8; 24];
        for len in [0usize, 1, 31, 32, 33, 64, 100, 1000] {
            let m: Vec<u8> = (0..len).map(|i| i as u8).collect();
            let c = secretbox_easy(&m, &n, &k);
            assert_eq!(c.len(), len + 16);
            assert_eq!(secretbox_open_easy(&c, &n, &k), Some(m.clone()));
            let mut bad = c.clone();
            bad[0] ^= 1;
            assert_eq!(secretbox_open_easy(&bad, &n, &k), None);
        }
    }

    #[test]
    fn box_and_seal() {
        let (apk, ask) = box_seed_keypair(&[1; 32]);
        let (bpk, bsk) = box_seed_keypair(&[2; 32]);
        let n = [3u8; 24];
        let c = box_easy(b"hi", &n, &bpk, &ask).unwrap();
        assert_eq!(box_open_easy(&c, &n, &apk, &bsk).unwrap(), b"hi");
        let s = box_seal(b"sealed", &bpk, &[5; 32]).unwrap();
        assert_eq!(box_seal_open(&s, &bpk, &bsk).unwrap(), b"sealed");
    }

    #[test]
    fn siphash_vector() {
        // SipHash-2-4 reference: key 00..0f, message 00..0e.
        let k: [u8; 16] = core::array::from_fn(|i| i as u8);
        let m: Vec<u8> = (0..15u8).collect();
        assert_eq!(u64::from_le_bytes(shorthash(&m, &k)), 0xa129_ca61_49be_45e5);
    }
}
