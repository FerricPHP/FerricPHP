// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `sodium_crypto_core_ristretto255_*` and
//! `sodium_crypto_scalarmult_ristretto255*`.

use crate::error::{arg, check_len, exc, internal, Result};
use crate::fixed;
use crate::sodium::{ed25519 as ed, randombytes_buf};

const BYTES: usize = 32;
const HASHBYTES: usize = 64;
const SCALARBYTES: usize = 32;
const NONREDUCEDSCALARBYTES: usize = 64;

const P: &str = "sodium_crypto_core_ristretto255";
const POINT: &str = "SODIUM_CRYPTO_CORE_RISTRETTO255_BYTES";
const SCALAR: &str = "SODIUM_CRYPTO_CORE_RISTRETTO255_SCALARBYTES";

fn binary(
    name: &str,
    (n1, n2): (&str, &str),
    x: &[u8],
    y: &[u8],
    (len, konst): (usize, &str),
    op: impl FnOnce(&[u8; 32], &[u8; 32]) -> Option<[u8; 32]>,
) -> Result<Vec<u8>> {
    let f = format!("{P}_{name}");
    check_len(&f, 1, n1, x, len, konst)?;
    check_len(&f, 2, n2, y, len, konst)?;
    op(&fixed(x)?, &fixed(y)?)
        .map(|r| r.to_vec())
        .ok_or_else(internal)
}

fn unary<const N: usize>(
    name: &str,
    s: &[u8],
    konst: &str,
    op: impl FnOnce(&[u8; N]) -> Option<[u8; 32]>,
) -> Result<Vec<u8>> {
    check_len(&format!("{P}_{name}"), 1, "s", s, N, konst)?;
    op(&fixed(s)?).map(|r| r.to_vec()).ok_or_else(internal)
}

/// `sodium_crypto_core_ristretto255_add($p, $q)`.
pub fn add(p: &[u8], q: &[u8]) -> Result<Vec<u8>> {
    binary("add", ("p", "q"), p, q, (BYTES, POINT), ed::ristretto_add)
}

/// `sodium_crypto_core_ristretto255_sub($p, $q)`.
pub fn sub(p: &[u8], q: &[u8]) -> Result<Vec<u8>> {
    binary("sub", ("p", "q"), p, q, (BYTES, POINT), ed::ristretto_sub)
}

/// `sodium_crypto_core_ristretto255_from_hash($s)`.
pub fn from_hash(s: &[u8]) -> Result<Vec<u8>> {
    unary(
        "from_hash",
        s,
        "SODIUM_CRYPTO_CORE_RISTRETTO255_HASHBYTES",
        |h: &[u8; HASHBYTES]| Some(ed::ristretto_from_hash(h)),
    )
}

/// `sodium_crypto_core_ristretto255_is_valid_point($s)`.
pub fn is_valid_point(s: &[u8]) -> Result<bool> {
    check_len(&format!("{P}_is_valid_point"), 1, "s", s, BYTES, POINT)?;
    Ok(ed::ristretto_is_valid_point(&fixed(s)?))
}

/// `sodium_crypto_core_ristretto255_random()`.
pub fn random() -> Vec<u8> {
    // crypto_core_ristretto255_random(): the point of 64 random bytes.
    let mut h = [0u8; HASHBYTES];
    randombytes_buf(&mut h);
    ed::ristretto_from_hash(&h).to_vec()
}

/// `sodium_crypto_core_ristretto255_scalar_random()`.
pub fn scalar_random() -> Vec<u8> {
    ed::scalar_random(&mut randombytes_buf).to_vec()
}

/// `sodium_crypto_core_ristretto255_scalar_add($x, $y)`.
pub fn scalar_add(x: &[u8], y: &[u8]) -> Result<Vec<u8>> {
    binary(
        "scalar_add",
        ("x", "y"),
        x,
        y,
        (SCALARBYTES, SCALAR),
        |a, b| Some(ed::scalar_add(a, b)),
    )
}

/// `sodium_crypto_core_ristretto255_scalar_sub($x, $y)`.
pub fn scalar_sub(x: &[u8], y: &[u8]) -> Result<Vec<u8>> {
    binary(
        "scalar_sub",
        ("x", "y"),
        x,
        y,
        (SCALARBYTES, SCALAR),
        |a, b| Some(ed::scalar_sub(a, b)),
    )
}

/// `sodium_crypto_core_ristretto255_scalar_mul($x, $y)`.
pub fn scalar_mul(x: &[u8], y: &[u8]) -> Result<Vec<u8>> {
    binary(
        "scalar_mul",
        ("x", "y"),
        x,
        y,
        (SCALARBYTES, SCALAR),
        |a, b| Some(ed::sc_mul(a, b)),
    )
}

/// `sodium_crypto_core_ristretto255_scalar_invert($s)`.
pub fn scalar_invert(s: &[u8]) -> Result<Vec<u8>> {
    unary("scalar_invert", s, SCALAR, |a: &[u8; SCALARBYTES]| {
        let (r, rc) = ed::scalar_invert(a);
        (rc == 0).then_some(r)
    })
}

/// `sodium_crypto_core_ristretto255_scalar_negate($s)`.
pub fn scalar_negate(s: &[u8]) -> Result<Vec<u8>> {
    unary("scalar_negate", s, SCALAR, |a: &[u8; SCALARBYTES]| {
        Some(ed::scalar_negate(a))
    })
}

/// `sodium_crypto_core_ristretto255_scalar_complement($s)`.
pub fn scalar_complement(s: &[u8]) -> Result<Vec<u8>> {
    unary("scalar_complement", s, SCALAR, |a: &[u8; SCALARBYTES]| {
        Some(ed::scalar_complement(a))
    })
}

/// `sodium_crypto_core_ristretto255_scalar_reduce($s)`.
pub fn scalar_reduce(s: &[u8]) -> Result<Vec<u8>> {
    unary(
        "scalar_reduce",
        s,
        "SODIUM_CRYPTO_CORE_RISTRETTO255_NONREDUCEDSCALARBYTES",
        |a: &[u8; NONREDUCEDSCALARBYTES]| Some(ed::sc_reduce(a)),
    )
}

/// `sodium_crypto_scalarmult_ristretto255($n, $p)`.
pub fn scalarmult(n: &[u8], p: &[u8]) -> Result<Vec<u8>> {
    let f = "sodium_crypto_scalarmult_ristretto255";
    check_len(
        f,
        1,
        "n",
        n,
        SCALARBYTES,
        "SODIUM_CRYPTO_SCALARMULT_RISTRETTO255_SCALARBYTES",
    )?;
    check_len(
        f,
        2,
        "p",
        p,
        BYTES,
        "SODIUM_CRYPTO_SCALARMULT_RISTRETTO255_BYTES",
    )?;
    ed::scalarmult_ristretto255(&fixed(n)?, &fixed(p)?)
        .map(|q| q.to_vec())
        .ok_or_else(|| exc("Result is identity element"))
}

/// `sodium_crypto_scalarmult_ristretto255_base($n)`.
pub fn scalarmult_base(n: &[u8]) -> Result<Vec<u8>> {
    let f = "sodium_crypto_scalarmult_ristretto255_base";
    check_len(
        f,
        1,
        "n",
        n,
        SCALARBYTES,
        "SODIUM_CRYPTO_SCALARMULT_RISTRETTO255_SCALARBYTES",
    )?;
    ed::scalarmult_ristretto255_base(&fixed(n)?)
        .map(|q| q.to_vec())
        .ok_or_else(|| arg(f, 1, "n", "must not be zero"))
}
