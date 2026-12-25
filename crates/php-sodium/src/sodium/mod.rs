// Derived from libsodium 1.0.18 src/libsodium/randombytes/randombytes.c,
//   randombytes/sysrandom/randombytes_sysrandom.c and sodium/version.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! libsodium 1.0.18, the parts PHP's ext/sodium calls, in safe Rust.
//!
//! SHA-2 comes from the `sha2` crate and the AES block cipher and GHASH
//! from `aes`/`ghash`; everything else is ported file by file, keeping
//! libsodium's byte layouts where PHP exposes them (the generichash and
//! secretstream states) and its quirks where a PHP program can see them.
//!
//! The port keeps C's fixed-width arithmetic: field and scalar limbs are
//! split off wider products, bytes taken out of words, and constant-time
//! masks built from wrapped subtractions, all truncating on purpose; and
//! the round functions name their words as the papers do (`a`..`d`,
//! `x0`..`x15`).
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names
)]

pub mod aead;
mod aes256gcm;
pub mod argon2;
pub mod blake2b;
pub mod boxes;
pub mod chacha20;
pub mod ed25519;
mod ed25519_tables;
pub mod hmac;
pub mod poly1305;
pub mod salsa20;
pub mod scrypt;
pub mod secretstream;
pub mod sign;
pub mod utils;

/// `SODIUM_VERSION_STRING`.
pub const VERSION_STRING: &str = "1.0.18";
/// `SODIUM_LIBRARY_VERSION_MAJOR`.
pub const LIBRARY_VERSION_MAJOR: i64 = 10;
/// `SODIUM_LIBRARY_VERSION_MINOR`.
pub const LIBRARY_VERSION_MINOR: i64 = 3;

/// `randombytes_buf()`: the sysrandom implementation reads `getrandom(2)`
/// (falling back to `/dev/urandom`), and aborts the process when the
/// kernel's generator fails, as libsodium does (`sodium_misuse()`).
pub fn randombytes_buf(buf: &mut [u8]) {
    if buf.is_empty() {
        return;
    }
    if getrandom::fill(buf).is_err() {
        std::process::abort();
    }
}

/// `randombytes_buf()` into a fresh array.
#[must_use]
pub fn random_array<const N: usize>() -> [u8; N] {
    let mut a = [0u8; N];
    randombytes_buf(&mut a);
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_differs() {
        let a: [u8; 32] = random_array();
        let b: [u8; 32] = random_array();
        assert_ne!(a, b);
    }
}
