// Derived from libsodium 1.0.18 src/libsodium/crypto_stream/chacha20/ref/chacha20_ref.c,
//   crypto_stream/chacha20/stream_chacha20.c, crypto_core/hchacha20/core_hchacha20.c
//   and crypto_stream/xchacha20/stream_xchacha20.c
//   chacha-merged.c version 20080118, D. J. Bernstein, public domain
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! `ChaCha20` (the original 64-bit-nonce form and the IETF 96-bit-nonce
//! form), `HChaCha20` and `XChaCha20`.
//!
//! As in libsodium's reference code, the block counter carries from word
//! 12 into word 13 in both forms.

/// `chacha_ctx`.
struct Ctx {
    input: [u32; 16],
}

fn load32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

macro_rules! qr {
    ($x:ident, $a:expr, $b:expr, $c:expr, $d:expr) => {
        $x[$a] = $x[$a].wrapping_add($x[$b]);
        $x[$d] = ($x[$d] ^ $x[$a]).rotate_left(16);
        $x[$c] = $x[$c].wrapping_add($x[$d]);
        $x[$b] = ($x[$b] ^ $x[$c]).rotate_left(12);
        $x[$a] = $x[$a].wrapping_add($x[$b]);
        $x[$d] = ($x[$d] ^ $x[$a]).rotate_left(8);
        $x[$c] = $x[$c].wrapping_add($x[$d]);
        $x[$b] = ($x[$b] ^ $x[$c]).rotate_left(7);
    };
}

/// Ten double rounds over `x`.
fn rounds(x: &mut [u32; 16]) {
    for _ in 0..10 {
        qr!(x, 0, 4, 8, 12);
        qr!(x, 1, 5, 9, 13);
        qr!(x, 2, 6, 10, 14);
        qr!(x, 3, 7, 11, 15);
        qr!(x, 0, 5, 10, 15);
        qr!(x, 1, 6, 11, 12);
        qr!(x, 2, 7, 8, 13);
        qr!(x, 3, 4, 9, 14);
    }
}

impl Ctx {
    /// `chacha_keysetup()`.
    fn new(k: &[u8; 32]) -> Self {
        let mut input = [0u32; 16];
        input[0] = 0x6170_7865;
        input[1] = 0x3320_646e;
        input[2] = 0x7962_2d32;
        input[3] = 0x6b20_6574;
        for i in 0..8 {
            input[4 + i] = load32(&k[i * 4..]);
        }
        Ctx { input }
    }

    /// `chacha_ivsetup()`: 8-byte nonce, 64-bit counter.
    fn ivsetup(&mut self, iv: [u8; 8], counter: u64) {
        self.input[12] = counter as u32;
        self.input[13] = (counter >> 32) as u32;
        self.input[14] = load32(&iv[0..]);
        self.input[15] = load32(&iv[4..]);
    }

    /// `chacha_ietf_ivsetup()`: 12-byte nonce, 32-bit counter.
    fn ietf_ivsetup(&mut self, iv: &[u8; 12], counter: u32) {
        self.input[12] = counter;
        self.input[13] = load32(&iv[0..]);
        self.input[14] = load32(&iv[4..]);
        self.input[15] = load32(&iv[8..]);
    }

    /// `chacha20_encrypt_bytes()` in place: `data ^= keystream`.
    fn xor(&mut self, data: &mut [u8]) {
        for chunk in data.chunks_mut(64) {
            let mut x = self.input;
            rounds(&mut x);
            for (i, w) in x.iter_mut().enumerate() {
                *w = w.wrapping_add(self.input[i]);
            }
            let mut ks = [0u8; 64];
            for (i, w) in x.iter().enumerate() {
                ks[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
            }
            for (d, k) in chunk.iter_mut().zip(ks.iter()) {
                *d ^= k;
            }
            self.input[12] = self.input[12].wrapping_add(1);
            if self.input[12] == 0 {
                self.input[13] = self.input[13].wrapping_add(1);
            }
        }
    }
}

/// `crypto_stream_chacha20_xor_ic()` in place.
pub fn xor_ic(data: &mut [u8], n: &[u8; 8], ic: u64, k: &[u8; 32]) {
    if data.is_empty() {
        return;
    }
    let mut ctx = Ctx::new(k);
    ctx.ivsetup(*n, ic);
    ctx.xor(data);
}

/// `crypto_stream_chacha20()`: the keystream into `out`.
pub fn stream(out: &mut [u8], n: &[u8; 8], k: &[u8; 32]) {
    out.fill(0);
    xor_ic(out, n, 0, k);
}

/// `crypto_stream_chacha20_ietf_ext_xor_ic()` in place.
pub fn ietf_xor_ic(data: &mut [u8], n: &[u8; 12], ic: u32, k: &[u8; 32]) {
    if data.is_empty() {
        return;
    }
    let mut ctx = Ctx::new(k);
    ctx.ietf_ivsetup(n, ic);
    ctx.xor(data);
}

/// `crypto_stream_chacha20_ietf_ext()`: the keystream into `out`.
pub fn ietf_stream(out: &mut [u8], n: &[u8; 12], k: &[u8; 32]) {
    out.fill(0);
    ietf_xor_ic(out, n, 0, k);
}

/// `crypto_core_hchacha20()` with the default constants.
pub fn hchacha20(input: &[u8; 16], k: &[u8; 32]) -> [u8; 32] {
    let mut x = Ctx::new(k).input;
    for i in 0..4 {
        x[12 + i] = load32(&input[i * 4..]);
    }
    rounds(&mut x);
    let mut out = [0u8; 32];
    for (i, &w) in [x[0], x[1], x[2], x[3], x[12], x[13], x[14], x[15]]
        .iter()
        .enumerate()
    {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

/// The subkey and the 8-byte nonce of `XChaCha20` for a 24-byte nonce.
pub fn xchacha_subkey(n: &[u8; 24], k: &[u8; 32]) -> ([u8; 32], [u8; 8]) {
    let mut n16 = [0u8; 16];
    n16.copy_from_slice(&n[..16]);
    let mut n8 = [0u8; 8];
    n8.copy_from_slice(&n[16..]);
    (hchacha20(&n16, k), n8)
}

/// `crypto_stream_xchacha20_xor_ic()` in place.
pub fn xchacha20_xor_ic(data: &mut [u8], n: &[u8; 24], ic: u64, k: &[u8; 32]) {
    let (k2, n2) = xchacha_subkey(n, k);
    xor_ic(data, &n2, ic, &k2);
}

/// `crypto_stream_xchacha20()`: the keystream into `out`.
pub fn xchacha20_stream(out: &mut [u8], n: &[u8; 24], k: &[u8; 32]) {
    out.fill(0);
    xchacha20_xor_ic(out, n, 0, k);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sodium::utils::bin2hex;

    #[test]
    fn rfc8439_block() {
        // RFC 8439 2.4.2: key 00..1f, nonce 000000000000004a00000000, counter 1.
        let k: [u8; 32] = core::array::from_fn(|i| i as u8);
        let n = [0, 0, 0, 0, 0, 0, 0, 0x4a, 0, 0, 0, 0];
        let mut data = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.".to_vec();
        ietf_xor_ic(&mut data, &n, 1, &k);
        assert_eq!(&bin2hex(&data)[..32], b"6e2e359a2568f98041ba0728dd0d6981");
    }

    #[test]
    fn hchacha20_vector() {
        // draft-irtf-cfrg-xchacha 2.2.1.
        let k: [u8; 32] = core::array::from_fn(|i| i as u8);
        let n = [
            0, 0, 0, 0x09, 0, 0, 0, 0x4a, 0, 0, 0, 0, 0x31, 0x41, 0x59, 0x27,
        ];
        assert_eq!(
            bin2hex(&hchacha20(&n, &k)),
            b"82413b4227b27bfed30e42508a877d73a0f9e4d58a74a853c12ec41326d3ecdc"
        );
    }
}
