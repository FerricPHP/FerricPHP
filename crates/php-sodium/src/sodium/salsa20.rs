// Derived from libsodium 1.0.18 src/libsodium/crypto_core/salsa/ref/core_salsa_ref.c,
//   crypto_core/hsalsa20/ref2/core_hsalsa20_ref2.c, crypto_stream/salsa20/ref/salsa20_ref.c
//   and crypto_stream/xsalsa20/stream_xsalsa20.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
//   (after D. J. Bernstein's public-domain reference code)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! Salsa20 (the 20-round stream and the 8-round core scrypt uses),
//! `HSalsa20` and `XSalsa20`.

fn load32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

const SIGMA: [u32; 4] = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574];

/// The Salsa20 double rounds over `x`, `rounds` rounds in all.
pub(crate) fn rounds(x: &mut [u32; 16], rounds: usize) {
    for _ in (0..rounds).step_by(2) {
        x[4] ^= x[0].wrapping_add(x[12]).rotate_left(7);
        x[8] ^= x[4].wrapping_add(x[0]).rotate_left(9);
        x[12] ^= x[8].wrapping_add(x[4]).rotate_left(13);
        x[0] ^= x[12].wrapping_add(x[8]).rotate_left(18);
        x[9] ^= x[5].wrapping_add(x[1]).rotate_left(7);
        x[13] ^= x[9].wrapping_add(x[5]).rotate_left(9);
        x[1] ^= x[13].wrapping_add(x[9]).rotate_left(13);
        x[5] ^= x[1].wrapping_add(x[13]).rotate_left(18);
        x[14] ^= x[10].wrapping_add(x[6]).rotate_left(7);
        x[2] ^= x[14].wrapping_add(x[10]).rotate_left(9);
        x[6] ^= x[2].wrapping_add(x[14]).rotate_left(13);
        x[10] ^= x[6].wrapping_add(x[2]).rotate_left(18);
        x[3] ^= x[15].wrapping_add(x[11]).rotate_left(7);
        x[7] ^= x[3].wrapping_add(x[15]).rotate_left(9);
        x[11] ^= x[7].wrapping_add(x[3]).rotate_left(13);
        x[15] ^= x[11].wrapping_add(x[7]).rotate_left(18);
        x[1] ^= x[0].wrapping_add(x[3]).rotate_left(7);
        x[2] ^= x[1].wrapping_add(x[0]).rotate_left(9);
        x[3] ^= x[2].wrapping_add(x[1]).rotate_left(13);
        x[0] ^= x[3].wrapping_add(x[2]).rotate_left(18);
        x[6] ^= x[5].wrapping_add(x[4]).rotate_left(7);
        x[7] ^= x[6].wrapping_add(x[5]).rotate_left(9);
        x[4] ^= x[7].wrapping_add(x[6]).rotate_left(13);
        x[5] ^= x[4].wrapping_add(x[7]).rotate_left(18);
        x[11] ^= x[10].wrapping_add(x[9]).rotate_left(7);
        x[8] ^= x[11].wrapping_add(x[10]).rotate_left(9);
        x[9] ^= x[8].wrapping_add(x[11]).rotate_left(13);
        x[10] ^= x[9].wrapping_add(x[8]).rotate_left(18);
        x[12] ^= x[15].wrapping_add(x[14]).rotate_left(7);
        x[13] ^= x[12].wrapping_add(x[15]).rotate_left(9);
        x[14] ^= x[13].wrapping_add(x[12]).rotate_left(13);
        x[15] ^= x[14].wrapping_add(x[13]).rotate_left(18);
    }
}

/// The input block of `crypto_core_salsa()`.
fn setup(input: &[u8; 16], k: &[u8; 32]) -> [u32; 16] {
    let mut x = [0u32; 16];
    x[0] = SIGMA[0];
    x[5] = SIGMA[1];
    x[10] = SIGMA[2];
    x[15] = SIGMA[3];
    for i in 0..4 {
        x[1 + i] = load32(&k[i * 4..]);
        x[11 + i] = load32(&k[16 + i * 4..]);
        x[6 + i] = load32(&input[i * 4..]);
    }
    x
}

/// `crypto_core_salsa20()`.
fn core(input: &[u8; 16], k: &[u8; 32]) -> [u8; 64] {
    let j = setup(input, k);
    let mut x = j;
    rounds(&mut x, 20);
    let mut out = [0u8; 64];
    for i in 0..16 {
        out[i * 4..i * 4 + 4].copy_from_slice(&x[i].wrapping_add(j[i]).to_le_bytes());
    }
    out
}

/// `crypto_core_hsalsa20()` with the default constants.
pub fn hsalsa20(input: &[u8; 16], k: &[u8; 32]) -> [u8; 32] {
    let mut x = setup(input, k);
    rounds(&mut x, 20);
    let mut out = [0u8; 32];
    for (i, &w) in [x[0], x[5], x[10], x[15], x[6], x[7], x[8], x[9]]
        .iter()
        .enumerate()
    {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

/// `crypto_stream_salsa20_xor_ic()` in place.
pub fn xor_ic(data: &mut [u8], n: &[u8; 8], mut ic: u64, k: &[u8; 32]) {
    let mut input = [0u8; 16];
    input[..8].copy_from_slice(n);
    for b in &mut input[8..] {
        *b = ic as u8;
        ic >>= 8;
    }
    for chunk in data.chunks_mut(64) {
        let block = core(&input, k);
        for (d, b) in chunk.iter_mut().zip(block.iter()) {
            *d ^= b;
        }
        let mut u: u32 = 1;
        for b in &mut input[8..] {
            u += u32::from(*b);
            *b = u as u8;
            u >>= 8;
        }
    }
}

/// `HSalsa20` subkey and 8-byte nonce of `XSalsa20` for a 24-byte nonce.
fn xsalsa_subkey(n: &[u8; 24], k: &[u8; 32]) -> ([u8; 32], [u8; 8]) {
    let mut n16 = [0u8; 16];
    n16.copy_from_slice(&n[..16]);
    let mut n8 = [0u8; 8];
    n8.copy_from_slice(&n[16..]);
    (hsalsa20(&n16, k), n8)
}

/// `crypto_stream_xsalsa20_xor_ic()` in place.
pub fn xsalsa20_xor_ic(data: &mut [u8], n: &[u8; 24], ic: u64, k: &[u8; 32]) {
    let (k2, n2) = xsalsa_subkey(n, k);
    xor_ic(data, &n2, ic, &k2);
}

/// `crypto_stream_xsalsa20()`: the keystream into `out`.
pub fn xsalsa20_stream(out: &mut [u8], n: &[u8; 24], k: &[u8; 32]) {
    out.fill(0);
    xsalsa20_xor_ic(out, n, 0, k);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sodium::utils::bin2hex;

    #[test]
    fn xsalsa20_nacl_vector() {
        // NaCl tests/stream3: the first 32 bytes of the "firstkey" stream.
        let k = [
            0x1b, 0x27, 0x55, 0x64, 0x73, 0xe9, 0x85, 0xd4, 0x62, 0xcd, 0x51, 0x19, 0x7a, 0x9a,
            0x46, 0xc7, 0x60, 0x09, 0x54, 0x9e, 0xac, 0x64, 0x74, 0xf2, 0x06, 0xc4, 0xee, 0x08,
            0x44, 0xf6, 0x83, 0x89,
        ];
        let n = [
            0x69, 0x69, 0x6e, 0xe9, 0x55, 0xb6, 0x2b, 0x73, 0xcd, 0x62, 0xbd, 0xa8, 0x75, 0xfc,
            0x73, 0xd6, 0x82, 0x19, 0xe0, 0x03, 0x6b, 0x7a, 0x0b, 0x37,
        ];
        let mut out = [0u8; 32];
        xsalsa20_stream(&mut out, &n, &k);
        assert_eq!(
            bin2hex(&out),
            b"eea6a7251c1e72916d11c2cb214d3c252539121d8e234e652d651fa4c8cff880"
        );
    }
}
