// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `sodium_crypto_secretbox*` (XSalsa20-Poly1305) and
//! `sodium_crypto_stream*` (`XSalsa20` and `XChaCha20` keystreams).

use crate::error::{arg, check_len, overflow, Result};
use crate::sodium::{boxes, chacha20, salsa20};
use crate::{fixed, random, ZSTR_MAX_LEN};

const KEYBYTES: usize = 32;
const NONCEBYTES: usize = 24;
const MACBYTES: usize = 16;

/// `sodium_crypto_secretbox($message, $nonce, $key)`.
pub fn secretbox(msg: &[u8], nonce: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    let f = "sodium_crypto_secretbox";
    check_len(
        f,
        2,
        "nonce",
        nonce,
        NONCEBYTES,
        "SODIUM_CRYPTO_SECRETBOX_NONCEBYTES",
    )?;
    check_len(
        f,
        3,
        "key",
        key,
        KEYBYTES,
        "SODIUM_CRYPTO_SECRETBOX_KEYBYTES",
    )?;
    if ZSTR_MAX_LEN - msg.len() <= MACBYTES {
        return Err(overflow());
    }
    Ok(boxes::secretbox_easy(msg, &fixed(nonce)?, &fixed(key)?))
}

/// `sodium_crypto_secretbox_open($ciphertext, $nonce, $key)`.
pub fn secretbox_open(ct: &[u8], nonce: &[u8], key: &[u8]) -> Result<Option<Vec<u8>>> {
    let f = "sodium_crypto_secretbox_open";
    check_len(
        f,
        2,
        "nonce",
        nonce,
        NONCEBYTES,
        "SODIUM_CRYPTO_SECRETBOX_NONCEBYTES",
    )?;
    check_len(
        f,
        3,
        "key",
        key,
        KEYBYTES,
        "SODIUM_CRYPTO_SECRETBOX_KEYBYTES",
    )?;
    if ct.len() < MACBYTES {
        return Ok(None);
    }
    Ok(boxes::secretbox_open_easy(ct, &fixed(nonce)?, &fixed(key)?))
}

/// `sodium_crypto_secretbox_keygen()`.
pub fn secretbox_keygen() -> Vec<u8> {
    random(KEYBYTES)
}

/// A keystream XOR from block counter 0 (over zeros: the keystream).
type XorFn = fn(&mut [u8], &[u8; NONCEBYTES], u64, &[u8; KEYBYTES]);
type XorIntoFn = fn(&[u8], &mut [u8], &[u8; NONCEBYTES], u64, &[u8; KEYBYTES]);

fn keystream(
    f: &str,
    konst: &str,
    length: i64,
    nonce: &[u8],
    key: &[u8],
    gen: XorFn,
) -> Result<Vec<u8>> {
    let len = usize::try_from(length)
        .ok()
        .filter(|&l| l > 0 && l < ZSTR_MAX_LEN);
    let Some(len) = len else {
        return Err(arg(f, 1, "length", "must be greater than 0"));
    };
    check_len(
        f,
        2,
        "nonce",
        nonce,
        NONCEBYTES,
        &format!("{konst}_NONCEBYTES"),
    )?;
    check_len(f, 3, "key", key, KEYBYTES, &format!("{konst}_KEYBYTES"))?;
    let mut out = vec![0u8; len];
    gen(&mut out, &fixed(nonce)?, 0, &fixed(key)?);
    Ok(out)
}

fn xor(
    f: &str,
    konst: &str,
    msg: &[u8],
    nonce: &[u8],
    key: &[u8],
    op: XorIntoFn,
) -> Result<Vec<u8>> {
    check_len(
        f,
        2,
        "nonce",
        nonce,
        NONCEBYTES,
        &format!("{konst}_NONCEBYTES"),
    )?;
    check_len(f, 3, "key", key, KEYBYTES, &format!("{konst}_KEYBYTES"))?;
    let mut out = vec![0u8; msg.len()];
    op(msg, &mut out, &fixed(nonce)?, 0, &fixed(key)?);
    Ok(out)
}

/// `sodium_crypto_stream($length, $nonce, $key)` (`XSalsa20`).
pub fn stream(length: i64, nonce: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    keystream(
        "sodium_crypto_stream",
        "SODIUM_CRYPTO_STREAM",
        length,
        nonce,
        key,
        salsa20::xsalsa20_xor_ic,
    )
}

/// `sodium_crypto_stream_xor($message, $nonce, $key)`.
pub fn stream_xor(msg: &[u8], nonce: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    xor(
        "sodium_crypto_stream_xor",
        "SODIUM_CRYPTO_STREAM",
        msg,
        nonce,
        key,
        salsa20::xsalsa20_xor_ic_into,
    )
}

/// `sodium_crypto_stream_keygen()`.
pub fn stream_keygen() -> Vec<u8> {
    random(KEYBYTES)
}

/// `sodium_crypto_stream_xchacha20($length, $nonce, $key)`.
pub fn stream_xchacha20(length: i64, nonce: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    keystream(
        "sodium_crypto_stream_xchacha20",
        "SODIUM_CRYPTO_STREAM_XCHACHA20",
        length,
        nonce,
        key,
        chacha20::xchacha20_xor_ic,
    )
}

/// `sodium_crypto_stream_xchacha20_xor($message, $nonce, $key)`.
pub fn stream_xchacha20_xor(msg: &[u8], nonce: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    xor(
        "sodium_crypto_stream_xchacha20_xor",
        "SODIUM_CRYPTO_STREAM_XCHACHA20",
        msg,
        nonce,
        key,
        chacha20::xchacha20_xor_ic_into,
    )
}

/// `sodium_crypto_stream_xchacha20_xor_ic($message, $nonce, $counter, $key)`.
///
/// PHP reports a bad key as argument #3 (`$counter`); that quirk is kept.
pub fn stream_xchacha20_xor_ic(
    msg: &[u8],
    nonce: &[u8],
    counter: i64,
    key: &[u8],
) -> Result<Vec<u8>> {
    let f = "sodium_crypto_stream_xchacha20_xor_ic";
    check_len(
        f,
        2,
        "nonce",
        nonce,
        NONCEBYTES,
        "SODIUM_CRYPTO_STREAM_XCHACHA20_NONCEBYTES",
    )?;
    // php-src master names the key as argument #4 (it was #3, `$counter`).
    check_len(
        f,
        4,
        "key",
        key,
        KEYBYTES,
        "SODIUM_CRYPTO_STREAM_XCHACHA20_KEYBYTES",
    )?;
    let mut out = vec![0u8; msg.len()];
    #[allow(clippy::cast_sign_loss)]
    let ic = counter as u64;
    chacha20::xchacha20_xor_ic_into(msg, &mut out, &fixed(nonce)?, ic, &fixed(key)?);
    Ok(out)
}

/// `sodium_crypto_stream_xchacha20_keygen()`.
pub fn stream_xchacha20_keygen() -> Vec<u8> {
    random(KEYBYTES)
}
