// Derived from libsodium 1.0.18 src/libsodium/crypto_core/salsa/ref/core_salsa_ref.c,
//   crypto_core/hsalsa20/ref2/core_hsalsa20_ref2.c, crypto_stream/salsa20/ref/salsa20_ref.c
//   and crypto_stream/xsalsa20/stream_xsalsa20.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
//   (after D. J. Bernstein's public-domain reference code)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! Salsa20 (the 20-round stream and the 8-round core scrypt uses),
//! `HSalsa20` and `XSalsa20`.
//!
//! On x86-64 the stream runs on the `xmm6int` AVX2 or SSE2 kernels
//! ([`xmm6int`]), as libsodium picks them at run time; the reference code
//! below is the fallback.

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod xmm6int;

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

/// The input block of the stream: the nonce, then the 64-bit block
/// counter, little-endian.
fn stream_input(n: [u8; 8], ic: u64) -> [u8; 16] {
    let mut input = [0u8; 16];
    input[..8].copy_from_slice(&n);
    input[8..].copy_from_slice(&ic.to_le_bytes());
    input
}

/// `crypto_stream_salsa20_xor_ic()` in place, on the best kernel the CPU
/// has.
pub fn xor_ic(data: &mut [u8], n: &[u8; 8], ic: u64, k: &[u8; 32]) {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if xmm6int::encrypt_bytes(&mut setup(&stream_input(*n, ic), k), data) {
        return;
    }
    xor_ic_ref(data, *n, ic, k);
}

/// `crypto_stream_salsa20_xor_ic()` from `m` into `c`, as long as `m`, as
/// C calls it with separate buffers.
pub fn xor_ic_into(m: &[u8], c: &mut [u8], n: &[u8; 8], ic: u64, k: &[u8; 32]) {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if xmm6int::xor_bytes(&mut setup(&stream_input(*n, ic), k), m, c) {
        return;
    }
    c.copy_from_slice(m);
    xor_ic_ref(c, *n, ic, k);
}

/// `crypto_stream_salsa20_xor_ic()` of the reference code.
fn xor_ic_ref(data: &mut [u8], n: [u8; 8], ic: u64, k: &[u8; 32]) {
    let mut input = stream_input(n, ic);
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
pub fn xsalsa_subkey(n: &[u8; 24], k: &[u8; 32]) -> ([u8; 32], [u8; 8]) {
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

/// `crypto_stream_xsalsa20_xor_ic()` from `m` into `c`, as long as `m`.
pub fn xsalsa20_xor_ic_into(m: &[u8], c: &mut [u8], n: &[u8; 24], ic: u64, k: &[u8; 32]) {
    let (k2, n2) = xsalsa_subkey(n, k);
    xor_ic_into(m, c, &n2, ic, &k2);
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

    /// `SplitMix64`, for reproducible test inputs.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn bytes<const N: usize>(&mut self) -> [u8; N] {
            core::array::from_fn(|_| self.next() as u8)
        }

        fn vec(&mut self, len: usize) -> Vec<u8> {
            (0..len).map(|_| self.next() as u8).collect()
        }
    }

    /// Every size class of the kernels, then random lengths up to 4 KiB.
    fn lengths(rng: &mut Rng) -> Vec<usize> {
        let mut v = vec![
            0, 1, 2, 15, 16, 17, 31, 63, 64, 65, 127, 128, 129, 191, 192, 255, 256, 257, 319, 320,
            383, 448, 511, 512, 513, 575, 767, 768, 1023, 1024, 1025, 1536, 1599, 2047, 2048, 3071,
            4095, 4096,
        ];
        v.extend((0..120).map(|_| (rng.next() % 4097) as usize));
        v
    }

    /// The `i`th initial counter: zero, small, random, or a few blocks
    /// below the carry from word 8 into 9 or below the 64-bit wrap.
    fn counter(rng: &mut Rng, i: usize) -> u64 {
        let d = rng.next() % 72;
        match i % 6 {
            0 => 0,
            1 => 1 + d,
            2 => rng.next(),
            3 => u64::from(u32::MAX) - d,
            4 => u64::MAX - d,
            _ => (rng.next() << 32) | (u64::from(u32::MAX) - d),
        }
    }

    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    #[test]
    fn simd_kernels_match_portable() {
        let mut rng = Rng(0x5a15_a20e);
        for kernel in [xmm6int::Kernel::Avx2, xmm6int::Kernel::Sse2] {
            for (i, len) in lengths(&mut rng).into_iter().enumerate() {
                let ic = counter(&mut rng, i);
                let (n, k): ([u8; 8], [u8; 32]) = (rng.bytes(), rng.bytes());
                let mut data = rng.vec(len);
                let msg = data.clone();
                let mut want = data.clone();
                xor_ic_ref(&mut want, n, ic, &k);
                let mut j = setup(&stream_input(n, ic), &k);
                let mut copying = j;
                if !xmm6int::encrypt_with(kernel, &mut j, &mut data) {
                    eprintln!("{kernel:?}: not on this CPU");
                    break;
                }
                assert_eq!(data, want, "{kernel:?}, {len} bytes, counter {ic:#x}");
                // From a separate message, over output that is not zero.
                let mut out = vec![0xa5; len];
                assert!(xmm6int::xor_with(kernel, &mut copying, &msg, &mut out));
                assert_eq!(
                    out, want,
                    "{kernel:?} copying, {len} bytes, counter {ic:#x}"
                );
                assert_eq!(copying, j, "{kernel:?} copying, {len} bytes");
                let blocks = (len / 64) as u64;
                let next = setup(&stream_input(n, ic.wrapping_add(blocks)), &k);
                assert_eq!(j, next, "{kernel:?}, {len} bytes, counter {ic:#x}");
            }
        }
    }

    #[test]
    fn xsalsa20_matches_portable() {
        // The public XSalsa20 stream on the dispatched kernel against the
        // reference code under the HSalsa20 subkey.
        let mut rng = Rng(0x0005_a15a);
        for (i, len) in lengths(&mut rng).into_iter().enumerate() {
            let ic = counter(&mut rng, i);
            let (n, k): ([u8; 24], [u8; 32]) = (rng.bytes(), rng.bytes());
            let data = rng.vec(len);
            let mut got = data.clone();
            xsalsa20_xor_ic(&mut got, &n, ic, &k);
            let mut copied = vec![0x5a; len];
            xsalsa20_xor_ic_into(&data, &mut copied, &n, ic, &k);
            assert_eq!(copied, got, "copying, {len} bytes, counter {ic:#x}");
            let (k2, n2) = xsalsa_subkey(&n, &k);
            let mut want = data;
            xor_ic_ref(&mut want, n2, ic, &k2);
            assert_eq!(got, want, "{len} bytes, counter {ic:#x}");
        }
    }

    #[test]
    fn xsalsa20_nacl_stream_4mib() {
        // NaCl tests/stream.c: the SHA-256 of the first 4 MiB of the
        // "firstkey" XSalsa20 stream, through the dispatched kernels.
        use sha2::{Digest, Sha256};
        let k = [
            0x1b, 0x27, 0x55, 0x64, 0x73, 0xe9, 0x85, 0xd4, 0x62, 0xcd, 0x51, 0x19, 0x7a, 0x9a,
            0x46, 0xc7, 0x60, 0x09, 0x54, 0x9e, 0xac, 0x64, 0x74, 0xf2, 0x06, 0xc4, 0xee, 0x08,
            0x44, 0xf6, 0x83, 0x89,
        ];
        let n = [
            0x69, 0x69, 0x6e, 0xe9, 0x55, 0xb6, 0x2b, 0x73, 0xcd, 0x62, 0xbd, 0xa8, 0x75, 0xfc,
            0x73, 0xd6, 0x82, 0x19, 0xe0, 0x03, 0x6b, 0x7a, 0x0b, 0x37,
        ];
        let mut out = vec![0u8; 4 << 20];
        xsalsa20_stream(&mut out, &n, &k);
        assert_eq!(
            bin2hex(&Sha256::digest(&out)),
            b"662b9d0e3463029156069b12f918691a98f7dfb2ca0393c96bbfc6b1fbd630a2"
        );
    }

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
