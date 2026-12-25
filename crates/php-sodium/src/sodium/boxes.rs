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

/// `crypto_secretbox_detached()`: encrypts `buf` in place, returns the tag.
fn secretbox_detached(buf: &mut [u8], n: &[u8; 24], k: &[u8; 32]) -> [u8; 16] {
    // The first 32 keystream bytes are the Poly1305 key; the message is
    // XORed with the keystream from byte 32 on.
    let mut block0 = [0u8; 64];
    let mlen0 = buf.len().min(32);
    block0[32..32 + mlen0].copy_from_slice(&buf[..mlen0]);
    salsa20::xsalsa20_xor_ic(&mut block0, n, 0, k);
    let mut polykey = [0u8; 32];
    polykey.copy_from_slice(&block0[..32]);
    buf[..mlen0].copy_from_slice(&block0[32..32 + mlen0]);
    if buf.len() > mlen0 {
        salsa20::xsalsa20_xor_ic(&mut buf[mlen0..], n, 1, k);
    }
    poly1305::onetimeauth(buf, &polykey)
}

/// `crypto_secretbox_easy()`: MAC ‖ ciphertext.
pub fn secretbox_easy(m: &[u8], n: &[u8; 24], k: &[u8; 32]) -> Vec<u8> {
    let mut out = vec![0u8; MACBYTES + m.len()];
    out[MACBYTES..].copy_from_slice(m);
    let mac = secretbox_detached(&mut out[MACBYTES..], n, k);
    out[..MACBYTES].copy_from_slice(&mac);
    out
}

/// `crypto_secretbox_open_easy()`: `None` when the tag does not verify.
pub fn secretbox_open_easy(c: &[u8], n: &[u8; 24], k: &[u8; 32]) -> Option<Vec<u8>> {
    if c.len() < MACBYTES {
        return None;
    }
    let (mac, ct) = c.split_at(MACBYTES);
    let mut block0 = [0u8; 32];
    salsa20::xsalsa20_stream(&mut block0, n, k);
    if poly1305::onetimeauth_verify(mac, ct, &block0) != 0 {
        return None;
    }
    let mut block = [0u8; 64];
    let mlen0 = ct.len().min(32);
    block[32..32 + mlen0].copy_from_slice(&ct[..mlen0]);
    salsa20::xsalsa20_xor_ic(&mut block, n, 0, k);
    let mut m = ct.to_vec();
    m[..mlen0].copy_from_slice(&block[32..32 + mlen0]);
    if m.len() > mlen0 {
        salsa20::xsalsa20_xor_ic(&mut m[mlen0..], n, 1, k);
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
    let boxed = box_easy(m, &nonce, pk, esk)?;
    let mut c = Vec::with_capacity(32 + boxed.len());
    c.extend_from_slice(&epk);
    c.extend_from_slice(&boxed);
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
