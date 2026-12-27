// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `sodium_crypto_sign*` (Ed25519) and the Ed25519→X25519 conversions.

use crate::error::{check_len, exc, overflow, Result};
use crate::sodium::{random_array, sign as core};
use crate::{fixed, ZSTR_MAX_LEN};

const BYTES: usize = 64;
const SEEDBYTES: usize = 32;
const PK: usize = 32;
const SK: usize = 64;
const KEYPAIR: usize = SK + PK;

fn keypair_of(seed: &[u8; SEEDBYTES]) -> Vec<u8> {
    let (pk, sk) = core::seed_keypair(seed);
    [&sk[..], &pk[..]].concat()
}

/// `sodium_crypto_sign_keypair()`: secret key (64) ‖ public key (32)
/// (`crypto_sign_keypair()`: the key pair of a random seed).
pub fn sign_keypair() -> Result<Vec<u8>> {
    Ok(keypair_of(&random_array()))
}

/// `sodium_crypto_sign_seed_keypair($seed)`.
pub fn sign_seed_keypair(seed: &[u8]) -> Result<Vec<u8>> {
    check_len(
        "sodium_crypto_sign_seed_keypair",
        1,
        "seed",
        seed,
        SEEDBYTES,
        "SODIUM_CRYPTO_SIGN_SEEDBYTES",
    )?;
    Ok(keypair_of(&fixed(seed)?))
}

/// `sodium_crypto_sign_keypair_from_secretkey_and_publickey($secret_key, $public_key)`.
pub fn sign_keypair_from_secretkey_and_publickey(sk: &[u8], pk: &[u8]) -> Result<Vec<u8>> {
    let f = "sodium_crypto_sign_keypair_from_secretkey_and_publickey";
    check_len(
        f,
        1,
        "secret_key",
        sk,
        SK,
        "SODIUM_CRYPTO_SIGN_SECRETKEYBYTES",
    )?;
    check_len(
        f,
        2,
        "public_key",
        pk,
        PK,
        "SODIUM_CRYPTO_SIGN_PUBLICKEYBYTES",
    )?;
    Ok([sk, pk].concat())
}

/// `sodium_crypto_sign_publickey_from_secretkey($secret_key)`.
pub fn sign_publickey_from_secretkey(sk: &[u8]) -> Result<Vec<u8>> {
    check_len(
        "sodium_crypto_sign_publickey_from_secretkey",
        1,
        "secret_key",
        sk,
        SK,
        "SODIUM_CRYPTO_SIGN_SECRETKEYBYTES",
    )?;
    // crypto_sign_ed25519_sk_to_pk(): the second half of the secret key.
    Ok(sk[SEEDBYTES..].to_vec())
}

/// `sodium_crypto_sign_secretkey($key_pair)`.
pub fn sign_secretkey(kp: &[u8]) -> Result<Vec<u8>> {
    check_len(
        "sodium_crypto_sign_secretkey",
        1,
        "key_pair",
        kp,
        KEYPAIR,
        "SODIUM_CRYPTO_SIGN_KEYPAIRBYTES",
    )?;
    Ok(kp[..SK].to_vec())
}

/// `sodium_crypto_sign_publickey($key_pair)`.
pub fn sign_publickey(kp: &[u8]) -> Result<Vec<u8>> {
    check_len(
        "sodium_crypto_sign_publickey",
        1,
        "key_pair",
        kp,
        KEYPAIR,
        "SODIUM_CRYPTO_SIGN_KEYPAIRBYTES",
    )?;
    Ok(kp[SK..].to_vec())
}

/// `sodium_crypto_sign($message, $secret_key)`: signature ‖ message.
pub fn sign(msg: &[u8], sk: &[u8]) -> Result<Vec<u8>> {
    check_len(
        "sodium_crypto_sign",
        2,
        "secret_key",
        sk,
        SK,
        "SODIUM_CRYPTO_SIGN_SECRETKEYBYTES",
    )?;
    if ZSTR_MAX_LEN - msg.len() <= BYTES {
        return Err(overflow());
    }
    Ok(core::sign(msg, &fixed(sk)?))
}

/// `sodium_crypto_sign_open($signed_message, $public_key)`.
pub fn sign_open(signed: &[u8], pk: &[u8]) -> Result<Option<Vec<u8>>> {
    check_len(
        "sodium_crypto_sign_open",
        2,
        "public_key",
        pk,
        PK,
        "SODIUM_CRYPTO_SIGN_PUBLICKEYBYTES",
    )?;
    if signed.len() >= ZSTR_MAX_LEN {
        return Err(overflow());
    }
    Ok(core::open(signed, &fixed(pk)?))
}

/// `sodium_crypto_sign_detached($message, $secret_key)`.
pub fn sign_detached(msg: &[u8], sk: &[u8]) -> Result<Vec<u8>> {
    check_len(
        "sodium_crypto_sign_detached",
        2,
        "secret_key",
        sk,
        SK,
        "SODIUM_CRYPTO_SIGN_SECRETKEYBYTES",
    )?;
    Ok(core::detached(msg, &fixed(sk)?).to_vec())
}

/// `sodium_crypto_sign_verify_detached($signature, $message, $public_key)`.
pub fn sign_verify_detached(sig: &[u8], msg: &[u8], pk: &[u8]) -> Result<bool> {
    let f = "sodium_crypto_sign_verify_detached";
    check_len(f, 1, "signature", sig, BYTES, "SODIUM_CRYPTO_SIGN_BYTES")?;
    check_len(
        f,
        3,
        "public_key",
        pk,
        PK,
        "SODIUM_CRYPTO_SIGN_PUBLICKEYBYTES",
    )?;
    Ok(core::verify_detached(&fixed(sig)?, msg, &fixed(pk)?))
}

/// `sodium_crypto_sign_ed25519_sk_to_curve25519($secret_key)`.
pub fn sign_ed25519_sk_to_curve25519(sk: &[u8]) -> Result<Vec<u8>> {
    check_len(
        "sodium_crypto_sign_ed25519_sk_to_curve25519",
        1,
        "secret_key",
        sk,
        SK,
        "SODIUM_CRYPTO_SIGN_SECRETKEYBYTES",
    )?;
    Ok(core::sk_to_x25519(&fixed(sk)?).to_vec())
}

/// `sodium_crypto_sign_ed25519_pk_to_curve25519($public_key)`.
pub fn sign_ed25519_pk_to_curve25519(pk: &[u8]) -> Result<Vec<u8>> {
    check_len(
        "sodium_crypto_sign_ed25519_pk_to_curve25519",
        1,
        "public_key",
        pk,
        PK,
        "SODIUM_CRYPTO_SIGN_PUBLICKEYBYTES",
    )?;
    core::pk_to_x25519(&fixed(pk)?)
        .map(|x| x.to_vec())
        .ok_or_else(|| exc("conversion failed"))
}
