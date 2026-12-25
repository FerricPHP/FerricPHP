// Derived from libsodium 1.0.18 src/libsodium/crypto_aead/chacha20poly1305/sodium/aead_chacha20poly1305.c,
//   crypto_aead/xchacha20poly1305/sodium/aead_xchacha20poly1305.c and
//   crypto_aead/aes256gcm/aesni/aead_aes256gcm_aesni.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! The AEAD constructions: ChaCha20-Poly1305 (original and IETF),
//! XChaCha20-Poly1305 (IETF), and AES-256-GCM.
//!
//! libsodium's AES-256-GCM is AES-NI/PCLMUL code only, available when the
//! CPU has both; here the block cipher is the `aes` crate and GHASH the
//! `ghash` crate, with the same availability rule.

use super::{chacha20, poly1305, utils};
use aes::cipher::{BlockEncrypt, KeyInit};
use ghash::universal_hash::UniversalHash;

pub const ABYTES: usize = 16;

/// The Poly1305 tag of the original construction: ad ‖ len(ad) ‖ c ‖ len(c).
fn tag_orig(polykey: &[u8; 32], ad: &[u8], c: &[u8]) -> [u8; 16] {
    let mut st = poly1305::State::new(polykey);
    st.update(ad);
    st.update(&(ad.len() as u64).to_le_bytes());
    st.update(c);
    st.update(&(c.len() as u64).to_le_bytes());
    st.finish()
}

/// The Poly1305 tag of the IETF construction, with zero padding to 16.
fn tag_ietf(polykey: &[u8; 32], ad: &[u8], c: &[u8]) -> [u8; 16] {
    const PAD0: [u8; 16] = [0; 16];
    let mut st = poly1305::State::new(polykey);
    st.update(ad);
    st.update(&PAD0[..(0x10 - (ad.len() & 0xf)) & 0xf]);
    st.update(c);
    st.update(&PAD0[..(0x10 - (c.len() & 0xf)) & 0xf]);
    st.update(&(ad.len() as u64).to_le_bytes());
    st.update(&(c.len() as u64).to_le_bytes());
    st.finish()
}

fn polykey_orig(npub: [u8; 8], k: &[u8; 32]) -> [u8; 32] {
    let mut block0 = [0u8; 32];
    chacha20::stream(&mut block0, &npub, k);
    block0
}

fn polykey_ietf(npub: &[u8; 12], k: &[u8; 32]) -> [u8; 32] {
    let mut block0 = [0u8; 32];
    chacha20::ietf_stream(&mut block0, npub, k);
    block0
}

/// `crypto_aead_chacha20poly1305_encrypt()`: ciphertext ‖ tag.
pub fn chacha20poly1305_encrypt(m: &[u8], ad: &[u8], npub: &[u8; 8], k: &[u8; 32]) -> Vec<u8> {
    let mut out = vec![0u8; m.len() + ABYTES];
    let (c, tag) = out.split_at_mut(m.len());
    chacha20::xor_ic_into(m, c, npub, 1, k);
    tag.copy_from_slice(&tag_orig(&polykey_orig(*npub, k), ad, c));
    out
}

/// `crypto_aead_chacha20poly1305_decrypt()`.
pub fn chacha20poly1305_decrypt(
    c: &[u8],
    ad: &[u8],
    npub: &[u8; 8],
    k: &[u8; 32],
) -> Option<Vec<u8>> {
    let split = c.len().checked_sub(ABYTES)?;
    let (ct, mac) = c.split_at(split);
    let computed = tag_orig(&polykey_orig(*npub, k), ad, ct);
    if utils::verify(&computed, mac) != 0 {
        return None;
    }
    let mut m = vec![0u8; ct.len()];
    chacha20::xor_ic_into(ct, &mut m, npub, 1, k);
    Some(m)
}

/// `crypto_aead_chacha20poly1305_ietf_encrypt()`.
pub fn chacha20poly1305_ietf_encrypt(
    m: &[u8],
    ad: &[u8],
    npub: &[u8; 12],
    k: &[u8; 32],
) -> Vec<u8> {
    let mut out = vec![0u8; m.len() + ABYTES];
    let (c, tag) = out.split_at_mut(m.len());
    chacha20::ietf_xor_ic_into(m, c, npub, 1, k);
    tag.copy_from_slice(&tag_ietf(&polykey_ietf(npub, k), ad, c));
    out
}

/// `crypto_aead_chacha20poly1305_ietf_decrypt()`.
pub fn chacha20poly1305_ietf_decrypt(
    c: &[u8],
    ad: &[u8],
    npub: &[u8; 12],
    k: &[u8; 32],
) -> Option<Vec<u8>> {
    let split = c.len().checked_sub(ABYTES)?;
    let (ct, mac) = c.split_at(split);
    let computed = tag_ietf(&polykey_ietf(npub, k), ad, ct);
    if utils::verify(&computed, mac) != 0 {
        return None;
    }
    let mut m = vec![0u8; ct.len()];
    chacha20::ietf_xor_ic_into(ct, &mut m, npub, 1, k);
    Some(m)
}

/// The subkey and 12-byte nonce of XChaCha20-Poly1305.
fn xchacha_ietf_params(npub: &[u8; 24], k: &[u8; 32]) -> ([u8; 32], [u8; 12]) {
    let mut n16 = [0u8; 16];
    n16.copy_from_slice(&npub[..16]);
    let k2 = chacha20::hchacha20(&n16, k);
    let mut npub2 = [0u8; 12];
    npub2[4..].copy_from_slice(&npub[16..]);
    (k2, npub2)
}

/// `crypto_aead_xchacha20poly1305_ietf_encrypt()`.
pub fn xchacha20poly1305_ietf_encrypt(
    m: &[u8],
    ad: &[u8],
    npub: &[u8; 24],
    k: &[u8; 32],
) -> Vec<u8> {
    let (k2, npub2) = xchacha_ietf_params(npub, k);
    chacha20poly1305_ietf_encrypt(m, ad, &npub2, &k2)
}

/// `crypto_aead_xchacha20poly1305_ietf_decrypt()`.
pub fn xchacha20poly1305_ietf_decrypt(
    c: &[u8],
    ad: &[u8],
    npub: &[u8; 24],
    k: &[u8; 32],
) -> Option<Vec<u8>> {
    let (k2, npub2) = xchacha_ietf_params(npub, k);
    chacha20poly1305_ietf_decrypt(c, ad, &npub2, &k2)
}

/// `crypto_aead_aes256gcm_is_available()`: AES-NI and PCLMULQDQ, as
/// libsodium's `sodium_runtime_has_aesni() & sodium_runtime_has_pclmul()`.
pub fn aes256gcm_is_available() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("aes")
            && std::arch::is_x86_feature_detected!("pclmulqdq")
    }
    #[cfg(target_arch = "aarch64")]
    {
        std::arch::is_aarch64_feature_detected!("aes")
            && std::arch::is_aarch64_feature_detected!("pmull")
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        false
    }
}

/// GCM's counter blocks: `E(J0)` for the tag, then the keystream from
/// `inc32(J0)`, XOR-ed into `data`.
fn gcm_ctr(cipher: &aes::Aes256, npub: &[u8; 12], data: &mut [u8]) -> [u8; 16] {
    let mut j0 = [0u8; 16];
    j0[..12].copy_from_slice(npub);
    j0[15] = 1;
    let mut ej0 = aes::Block::from(j0);
    cipher.encrypt_block(&mut ej0);
    let mut counter: u32 = 2;
    for chunk in data.chunks_mut(16) {
        let mut cb = [0u8; 16];
        cb[..12].copy_from_slice(npub);
        cb[12..].copy_from_slice(&counter.to_be_bytes());
        let mut ks = aes::Block::from(cb);
        cipher.encrypt_block(&mut ks);
        for (d, k) in chunk.iter_mut().zip(ks.iter()) {
            *d ^= k;
        }
        counter = counter.wrapping_add(1);
    }
    ej0.into()
}

/// GCM's tag over the AD and the ciphertext.
fn gcm_tag(cipher: &aes::Aes256, ej0: &[u8; 16], ad: &[u8], c: &[u8]) -> [u8; 16] {
    let mut h = aes::Block::default();
    cipher.encrypt_block(&mut h);
    let mut g = ghash::GHash::new(&h);
    g.update_padded(ad);
    g.update_padded(c);
    let mut lens = [0u8; 16];
    lens[..8].copy_from_slice(&((ad.len() as u64) * 8).to_be_bytes());
    lens[8..].copy_from_slice(&((c.len() as u64) * 8).to_be_bytes());
    g.update(&[ghash::Block::from(lens)]);
    let s = g.finalize();
    let mut tag = [0u8; 16];
    for i in 0..16 {
        tag[i] = s[i] ^ ej0[i];
    }
    tag
}

/// `crypto_aead_aes256gcm_encrypt()`: the AES-NI kernel when the CPU has
/// one, else the portable code.
pub fn aes256gcm_encrypt(m: &[u8], ad: &[u8], npub: &[u8; 12], k: &[u8; 32]) -> Vec<u8> {
    if let Some(c) = super::aes256gcm::encrypt(m, ad, npub, k) {
        return c;
    }
    aes256gcm_encrypt_portable(m, ad, npub, k)
}

/// `crypto_aead_aes256gcm_encrypt()` on the `aes` and `ghash` crates.
pub(super) fn aes256gcm_encrypt_portable(
    m: &[u8],
    ad: &[u8],
    npub: &[u8; 12],
    k: &[u8; 32],
) -> Vec<u8> {
    let cipher = aes::Aes256::new(k.into());
    let mut c = m.to_vec();
    let ej0 = gcm_ctr(&cipher, npub, &mut c);
    let tag = gcm_tag(&cipher, &ej0, ad, &c);
    c.extend_from_slice(&tag);
    c
}

/// `crypto_aead_aes256gcm_decrypt()`: the AES-NI kernel when the CPU has
/// one, else the portable code.
pub fn aes256gcm_decrypt(c: &[u8], ad: &[u8], npub: &[u8; 12], k: &[u8; 32]) -> Option<Vec<u8>> {
    if let Some(m) = super::aes256gcm::decrypt(c, ad, npub, k) {
        return m;
    }
    aes256gcm_decrypt_portable(c, ad, npub, k)
}

/// `crypto_aead_aes256gcm_decrypt()` on the `aes` and `ghash` crates.
pub(super) fn aes256gcm_decrypt_portable(
    c: &[u8],
    ad: &[u8],
    npub: &[u8; 12],
    k: &[u8; 32],
) -> Option<Vec<u8>> {
    let split = c.len().checked_sub(ABYTES)?;
    let (ct, mac) = c.split_at(split);
    let cipher = aes::Aes256::new(k.into());
    let mut m = ct.to_vec();
    let ej0 = gcm_ctr(&cipher, npub, &mut m);
    let tag = gcm_tag(&cipher, &ej0, ad, ct);
    if utils::verify(&tag, mac) != 0 {
        return None;
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sodium::utils::bin2hex;

    #[test]
    fn gcm_test_case_14() {
        // McGrew & Viega test case 14: zero key, zero IV, one zero block.
        let c = aes256gcm_encrypt(&[0; 16], &[], &[0; 12], &[0; 32]);
        assert_eq!(
            bin2hex(&c),
            b"cea7403d4d606b6e074ec5d3baf39d18d0d1c8a799996bf0265b98b5d48ab919"
        );
        assert_eq!(
            aes256gcm_decrypt(&c, &[], &[0; 12], &[0; 32]).unwrap(),
            [0; 16]
        );
    }

    #[test]
    fn round_trips() {
        let k = [1u8; 32];
        let m = b"attack at dawn, attack at dawn!!!";
        let c = chacha20poly1305_encrypt(m, b"ad", &[2; 8], &k);
        assert_eq!(chacha20poly1305_decrypt(&c, b"ad", &[2; 8], &k).unwrap(), m);
        assert!(chacha20poly1305_decrypt(&c, b"ae", &[2; 8], &k).is_none());
        let c = xchacha20poly1305_ietf_encrypt(m, b"", &[3; 24], &k);
        assert_eq!(
            xchacha20poly1305_ietf_decrypt(&c, b"", &[3; 24], &k).unwrap(),
            m
        );
        assert!(chacha20poly1305_ietf_decrypt(&c[..10], b"", &[3; 12], &k).is_none());
    }
}
