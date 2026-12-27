// Derived from libsodium 1.0.18 src/libsodium/crypto_auth/hmacsha512256/auth_hmacsha512256.c,
//   crypto_auth/hmacsha512/auth_hmacsha512.c and crypto_auth/hmacsha256/auth_hmacsha256.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! SHA-256/SHA-512 (the `sha2` crate's cores, as libsodium's are Colin
//! Percival's plain implementations of the same functions) and the HMACs
//! built on them: `crypto_auth` (HMAC-SHA-512-256) and the HMAC-SHA-256
//! of scrypt's PBKDF2.

use sha2::{Digest, Sha256, Sha512};

/// `crypto_hash_sha512()`.
pub fn sha512(m: &[u8]) -> [u8; 64] {
    Sha512::digest(m).into()
}

/// `crypto_hash_sha256()`.
pub fn sha256(m: &[u8]) -> [u8; 32] {
    Sha256::digest(m).into()
}

/// A streaming SHA-512 (`crypto_hash_sha512_state`).
#[derive(Debug)]
pub struct Sha512State(Sha512);

impl Default for Sha512State {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha512State {
    pub fn new() -> Self {
        Self(Sha512::new())
    }
    pub fn update(&mut self, m: &[u8]) {
        self.0.update(m);
    }
    pub fn finalize(self) -> [u8; 64] {
        self.0.finalize().into()
    }
}

/// HMAC over a block-`B` hash `H`: `crypto_auth_hmacsha{256,512}_init()`
/// (a key longer than the block is hashed first), update and final.
macro_rules! hmac {
    ($name:ident, $hash:ty, $block:expr, $out:expr) => {
        #[derive(Debug, Clone)]
        pub struct $name {
            ictx: $hash,
            octx: $hash,
        }

        impl $name {
            pub fn new(key: &[u8]) -> Self {
                let mut pad = [0u8; $block];
                if key.len() > $block {
                    let khash: [u8; $out] = <$hash>::digest(key).into();
                    pad[..$out].copy_from_slice(&khash);
                } else {
                    pad[..key.len()].copy_from_slice(key);
                }
                let mut ipad = [0x36u8; $block];
                let mut opad = [0x5cu8; $block];
                for i in 0..$block {
                    ipad[i] ^= pad[i];
                    opad[i] ^= pad[i];
                }
                let mut ictx = <$hash>::new();
                ictx.update(ipad);
                let mut octx = <$hash>::new();
                octx.update(opad);
                Self { ictx, octx }
            }

            pub fn update(&mut self, m: &[u8]) {
                self.ictx.update(m);
            }

            pub fn finalize(self) -> [u8; $out] {
                let ihash: [u8; $out] = self.ictx.finalize().into();
                let mut octx = self.octx;
                octx.update(ihash);
                octx.finalize().into()
            }
        }
    };
}

hmac!(HmacSha256, Sha256, 64, 32);
hmac!(HmacSha512, Sha512, 128, 64);

/// `crypto_auth_hmacsha512256()`: HMAC-SHA-512 truncated to 32 bytes.
pub fn auth(m: &[u8], k: &[u8; 32]) -> [u8; 32] {
    let mut h = HmacSha512::new(k);
    h.update(m);
    let full = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&full[..32]);
    out
}

/// `crypto_auth_hmacsha512256_verify()`: 0 when `tag` authenticates `m`.
pub fn auth_verify(tag: &[u8], m: &[u8], k: &[u8; 32]) -> i32 {
    let correct = auth(m, k);
    super::utils::verify(tag, &correct) | super::utils::memcmp(&correct, tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sodium::utils::bin2hex;

    #[test]
    fn rfc4231_case2() {
        let mut h = HmacSha256::new(b"Jefe");
        h.update(b"what do ya want for nothing?");
        assert_eq!(
            bin2hex(&h.finalize()),
            b"5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        let mut h = HmacSha512::new(b"Jefe");
        h.update(b"what do ya want for nothing?");
        assert_eq!(
            &bin2hex(&h.finalize())[..32],
            b"164b7a7bfcf819e2e395fbe73b56e0a3"
        );
    }
}
