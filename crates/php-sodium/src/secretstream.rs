// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `sodium_crypto_secretstream_xchacha20poly1305_*`.  The stream state is
//! the raw 52-byte `crypto_secretstream_xchacha20poly1305_state`, carried
//! in a PHP string that the push/pull/rekey functions update in place.

use crate::error::{arg, check_len, exc, Result};
use crate::sodium::{random_array, secretstream as core};
use crate::{fixed, random, ZSTR_MAX_LEN};

/// `sizeof(crypto_secretstream_xchacha20poly1305_state)`.
pub const STATE_BYTES: usize = 52;
const ABYTES: usize = 17;
const HEADERBYTES: usize = 24;
const KEYBYTES: usize = 32;
const MESSAGEBYTES_MAX: u64 = 274_877_906_816;

const F: &str = "sodium_crypto_secretstream_xchacha20poly1305";

/// `..._keygen()`.
pub fn keygen() -> Vec<u8> {
    random(KEYBYTES)
}

/// `..._init_push($key)`: `[state, header]`.
pub fn init_push(key: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    check_len(
        &format!("{F}_init_push"),
        1,
        "key",
        key,
        KEYBYTES,
        "SODIUM_CRYPTO_SECRETSTREAM_XCHACHA20POLY1305_KEYBYTES",
    )?;
    let header: [u8; HEADERBYTES] = random_array();
    let mut state = [0u8; STATE_BYTES];
    core::init(&mut state, &header, &fixed(key)?);
    Ok((state.to_vec(), header.to_vec()))
}

/// `..._push(&$state, $message, $additional_data = "", $tag = TAG_MESSAGE)`.
pub fn push(state: &mut [u8], msg: &[u8], ad: &[u8], tag: i64) -> Result<Vec<u8>> {
    let f = format!("{F}_push");
    if state.len() != STATE_BYTES {
        return Err(arg(&f, 1, "state", "must have a correct length"));
    }
    if msg.len() as u64 > MESSAGEBYTES_MAX || msg.len() > ZSTR_MAX_LEN - ABYTES {
        return Err(arg(
            &f,
            2,
            "message",
            "must be at most SODIUM_CRYPTO_SECRETSTREAM_XCHACHA20POLY1305_MESSAGEBYTES_MAX bytes long",
        ));
    }
    let Ok(tag) = u8::try_from(tag) else {
        return Err(arg(&f, 4, "tag", "must be in the range of 0-255"));
    };
    let mut st: [u8; STATE_BYTES] = fixed(state)?;
    let out = core::push(&mut st, msg, ad, tag);
    state.copy_from_slice(&st);
    Ok(out)
}

/// `..._init_pull($header, $key)`: the state.
pub fn init_pull(header: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    let f = format!("{F}_init_pull");
    check_len(
        &f,
        1,
        "header",
        header,
        HEADERBYTES,
        "SODIUM_CRYPTO_SECRETSTREAM_XCHACHA20POLY1305_HEADERBYTES",
    )?;
    check_len(
        &f,
        2,
        "key",
        key,
        KEYBYTES,
        "SODIUM_CRYPTO_SECRETSTREAM_XCHACHA20POLY1305_KEYBYTES",
    )?;
    let mut state = [0u8; STATE_BYTES];
    core::init(&mut state, &fixed(header)?, &fixed(key)?);
    Ok(state.to_vec())
}

/// `..._pull(&$state, $ciphertext, $additional_data = "")`:
/// `[message, tag]`, or `None` (PHP's `false`) when authentication fails.
pub fn pull(state: &mut [u8], ct: &[u8], ad: &[u8]) -> Result<Option<(Vec<u8>, i64)>> {
    if state.len() != STATE_BYTES {
        return Err(exc("incorrect state length"));
    }
    if ct.len() < ABYTES {
        return Ok(None);
    }
    let mut st: [u8; STATE_BYTES] = fixed(state)?;
    let Some((out, tag)) = core::pull(&mut st, ct, ad) else {
        return Ok(None);
    };
    state.copy_from_slice(&st);
    Ok(Some((out, i64::from(tag))))
}

/// `..._rekey(&$state)`.
pub fn rekey(state: &mut [u8]) -> Result<()> {
    if state.len() != STATE_BYTES {
        return Err(exc("incorrect state length"));
    }
    let mut st: [u8; STATE_BYTES] = fixed(state)?;
    core::rekey(&mut st);
    state.copy_from_slice(&st);
    Ok(())
}
