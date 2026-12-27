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
//!
//! On x86-64 the stream runs on Romain Dolbeau's AVX2 or SSSE3 kernels
//! ([`dolbeau`]) when the CPU has them, as libsodium picks them at run
//! time; the portable code below is the fallback.

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod dolbeau;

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

    /// `chacha20_encrypt_bytes()` in place: `data ^= keystream`, on the
    /// best kernel the CPU has.
    fn xor(&mut self, data: &mut [u8]) {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if dolbeau::encrypt_bytes(&mut self.input, data) {
            return;
        }
        self.xor_portable(data);
    }

    /// `chacha20_encrypt_bytes()` from `m` into `c`, as long as `m`, as C
    /// calls it with separate buffers.
    fn xor_into(&mut self, m: &[u8], c: &mut [u8]) {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if dolbeau::xor_bytes(&mut self.input, m, c) {
            return;
        }
        c.copy_from_slice(m);
        self.xor_portable(c);
    }

    /// `chacha20_encrypt_bytes()` of the reference code.
    fn xor_portable(&mut self, data: &mut [u8]) {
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

/// `crypto_stream_chacha20_xor_ic()` from `m` into `c`, as long as `m`.
pub fn xor_ic_into(m: &[u8], c: &mut [u8], n: &[u8; 8], ic: u64, k: &[u8; 32]) {
    if m.is_empty() {
        return;
    }
    let mut ctx = Ctx::new(k);
    ctx.ivsetup(*n, ic);
    ctx.xor_into(m, c);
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

/// `crypto_stream_chacha20_ietf_ext_xor_ic()` from `m` into `c`, as long
/// as `m`.
pub fn ietf_xor_ic_into(m: &[u8], c: &mut [u8], n: &[u8; 12], ic: u32, k: &[u8; 32]) {
    if m.is_empty() {
        return;
    }
    let mut ctx = Ctx::new(k);
    ctx.ietf_ivsetup(n, ic);
    ctx.xor_into(m, c);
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

/// `crypto_stream_xchacha20_xor_ic()` from `m` into `c`, as long as `m`.
pub fn xchacha20_xor_ic_into(m: &[u8], c: &mut [u8], n: &[u8; 24], ic: u64, k: &[u8; 32]) {
    let (k2, n2) = xchacha_subkey(n, k);
    xor_ic_into(m, c, &n2, ic, &k2);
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

    const SUNSCREEN: &[u8] = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";

    #[test]
    fn rfc8439_block() {
        // RFC 8439 2.4.2: key 00..1f, nonce 000000000000004a00000000, counter 1,
        // through the dispatched path (one whole block and a partial one).
        let k: [u8; 32] = core::array::from_fn(|i| i as u8);
        let n = [0, 0, 0, 0, 0, 0, 0, 0x4a, 0, 0, 0, 0];
        let mut data = SUNSCREEN.to_vec();
        ietf_xor_ic(&mut data, &n, 1, &k);
        assert_eq!(
            bin2hex(&data),
            &b"6e2e359a2568f98041ba0728dd0d6981e97e7aec1d4360c20a27afccfd9fae0b\
               f91b65c5524733ab8f593dabcd62b3571639d624e65152ab8f530c359f0861d8\
               07ca0dbf500d6a6156a38e088a22b65e52bc514d16ccf806818ce91ab7793736\
               5af90bbf74a35be6b40b8eedf2785e42874d"[..]
        );
        let mut portable = Ctx::new(&k);
        portable.ietf_ivsetup(&n, 1);
        let mut want = SUNSCREEN.to_vec();
        portable.xor_portable(&mut want);
        assert_eq!(data, want);
    }

    #[test]
    fn rfc8439_block_function() {
        // RFC 8439 2.3.2: the serialized block for counter 1, nonce
        // 000000090000004a00000000.
        let k: [u8; 32] = core::array::from_fn(|i| i as u8);
        let n = [0, 0, 0, 0x09, 0, 0, 0, 0x4a, 0, 0, 0, 0];
        let mut ks = [0u8; 64];
        ietf_xor_ic(&mut ks, &n, 1, &k);
        assert_eq!(
            bin2hex(&ks),
            &b"10f1e7e4d13b5915500fdd1fa32071c4c7d1f4c733c068030422aa9ac3d46c4e\
               d2826446079faa0914c2d705d98b02a2b5129cd1de164eb9cbd083e8a2503c4e"[..]
        );
    }

    #[test]
    fn rfc8439_aead() {
        // RFC 8439 2.8.2: ChaCha20-Poly1305 (IETF), dispatched kernels for
        // both the cipher and the MAC.
        let k: [u8; 32] = core::array::from_fn(|i| 0x80 + i as u8);
        let n = [7, 0, 0, 0, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47];
        let ad = [
            0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
        ];
        let c = crate::sodium::aead::chacha20poly1305_ietf_encrypt(SUNSCREEN, &ad, &n, &k);
        assert_eq!(
            bin2hex(&c),
            &b"d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d6\
               3dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b36\
               92ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc\
               3ff4def08e4b7a9de576d26586cec64b6116\
               1ae10b594f09e26a7e902ecbd0600691"[..]
        );
        let m = crate::sodium::aead::chacha20poly1305_ietf_decrypt(&c, &ad, &n, &k);
        assert_eq!(m.as_deref(), Some(SUNSCREEN));
    }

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

    /// Every size class of the kernels (empty, odd, around one block, the
    /// 256- and 512-byte strides, 4 KiB), then random lengths up to 4 KiB.
    fn lengths(rng: &mut Rng) -> Vec<usize> {
        let mut v = vec![
            0, 1, 2, 15, 16, 17, 31, 63, 64, 65, 127, 128, 129, 191, 192, 255, 256, 257, 319, 320,
            383, 448, 511, 512, 513, 575, 767, 768, 1023, 1024, 1025, 1536, 1599, 2047, 2048, 3071,
            4095, 4096,
        ];
        v.extend((0..120).map(|_| (rng.next() % 4097) as usize));
        v
    }

    /// The `i`th initial 64-bit counter: zero, small, random, or a few
    /// blocks below the carry from word 12 into 13 or below the 64-bit wrap.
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
        let mut rng = Rng(0x5eed_c4a2);
        for kernel in [dolbeau::Kernel::Avx2, dolbeau::Kernel::Ssse3] {
            for (i, len) in lengths(&mut rng).into_iter().enumerate() {
                let ic = counter(&mut rng, i);
                let mut ctx = Ctx::new(&rng.bytes());
                ctx.ivsetup(rng.bytes(), ic);
                let mut portable = Ctx { input: ctx.input };
                let mut copying = ctx.input;
                let mut data = rng.vec(len);
                let msg = data.clone();
                let mut want = data.clone();
                portable.xor_portable(&mut want);
                if !dolbeau::encrypt_with(kernel, &mut ctx.input, &mut data) {
                    eprintln!("{kernel:?}: not on this CPU");
                    break;
                }
                assert_eq!(data, want, "{kernel:?}, {len} bytes, counter {ic:#x}");
                // From a separate message, over output that is not zero.
                let mut out = vec![0xa5; len];
                assert!(dolbeau::xor_with(kernel, &mut copying, &msg, &mut out));
                assert_eq!(
                    out, want,
                    "{kernel:?} copying, {len} bytes, counter {ic:#x}"
                );
                assert_eq!(copying, ctx.input, "{kernel:?} copying, {len} bytes");
                if len % 64 == 0 {
                    assert_eq!(ctx.input, portable.input, "{kernel:?}, {len} bytes");
                }
            }
        }
    }

    #[test]
    fn streams_match_portable() {
        // The public original, IETF and X forms on the dispatched kernels
        // against the portable code under each one's nonce layout.
        let mut rng = Rng(0x1e7f_0042);
        for (i, len) in lengths(&mut rng).into_iter().enumerate() {
            let k: [u8; 32] = rng.bytes();
            let data = rng.vec(len);
            let ic = counter(&mut rng, i);

            let n8: [u8; 8] = rng.bytes();
            let mut got = data.clone();
            xor_ic(&mut got, &n8, ic, &k);
            let mut copied = vec![0x5a; len];
            xor_ic_into(&data, &mut copied, &n8, ic, &k);
            assert_eq!(
                copied, got,
                "original copying, {len} bytes, counter {ic:#x}"
            );
            let mut want = data.clone();
            let mut ctx = Ctx::new(&k);
            ctx.ivsetup(n8, ic);
            ctx.xor_portable(&mut want);
            assert_eq!(got, want, "original, {len} bytes, counter {ic:#x}");

            let n12: [u8; 12] = rng.bytes();
            let ic32 = ic as u32;
            let mut got = data.clone();
            ietf_xor_ic(&mut got, &n12, ic32, &k);
            let mut copied = vec![0x5a; len];
            ietf_xor_ic_into(&data, &mut copied, &n12, ic32, &k);
            assert_eq!(copied, got, "IETF copying, {len} bytes, counter {ic32:#x}");
            let mut want = data.clone();
            let mut ctx = Ctx::new(&k);
            ctx.ietf_ivsetup(&n12, ic32);
            ctx.xor_portable(&mut want);
            assert_eq!(got, want, "IETF, {len} bytes, counter {ic32:#x}");

            let n24: [u8; 24] = rng.bytes();
            let mut got = data.clone();
            xchacha20_xor_ic(&mut got, &n24, ic, &k);
            let mut copied = vec![0x5a; len];
            xchacha20_xor_ic_into(&data, &mut copied, &n24, ic, &k);
            assert_eq!(copied, got, "X copying, {len} bytes, counter {ic:#x}");
            let (k2, n2) = xchacha_subkey(&n24, &k);
            let mut want = data.clone();
            let mut ctx = Ctx::new(&k2);
            ctx.ivsetup(n2, ic);
            ctx.xor_portable(&mut want);
            assert_eq!(got, want, "X, {len} bytes, counter {ic:#x}");
        }
    }

    /// The fixed workloads behind the instruction counts in TODO.md section
    /// F row 9: run one with `perf stat -e instructions:u <release test
    /// binary> --ignored --exact sodium::chacha20::tests::workload_secretbox_16mib`.
    #[test]
    #[ignore = "fixed workload for perf stat"]
    fn workload_secretbox_16mib() {
        let m = vec![0x5a_u8; 16 << 20];
        let c = crate::sodium::boxes::secretbox_easy(&m, &[7; 24], &[9; 32]);
        assert_eq!(c.len(), m.len() + 16);
        std::hint::black_box(&c);
    }

    /// `xsalsa20_xor_ic_into` over 16 MiB, from the message into a new buffer as
    /// `sodium_crypto_stream_xor()` does: the stream half of
    /// `workload_secretbox_16mib`.
    #[test]
    #[ignore = "fixed workload for perf stat"]
    fn workload_xsalsa20_16mib() {
        let m = vec![0x5a_u8; 16 << 20];
        let mut c = vec![0u8; m.len()];
        crate::sodium::salsa20::xsalsa20_xor_ic_into(&m, &mut c, &[7; 24], 0, &[9; 32]);
        std::hint::black_box(&c);
    }

    /// `xchacha20_xor_ic_into` over 16 MiB, as `workload_xsalsa20_16mib`: the
    /// stream half of `workload_xchacha20poly1305_16mib`.
    #[test]
    #[ignore = "fixed workload for perf stat"]
    fn workload_xchacha20_16mib() {
        let m = vec![0x5a_u8; 16 << 20];
        let mut c = vec![0u8; m.len()];
        xchacha20_xor_ic_into(&m, &mut c, &[7; 24], 0, &[9; 32]);
        std::hint::black_box(&c);
    }

    /// Poly1305 alone over 16 MiB, the MAC half of both AEAD workloads.
    #[test]
    #[ignore = "fixed workload for perf stat"]
    fn workload_poly1305_16mib() {
        let m = vec![0x5a_u8; 16 << 20];
        std::hint::black_box(crate::sodium::poly1305::onetimeauth(&m, &[9; 32]));
    }

    /// `crypto_box_easy()` over 16 MiB (X25519 and `HSalsa20`, then the
    /// secretbox of `workload_secretbox_16mib`), with fixed keys: the
    /// secret key of `sodium_crypto_box_seed_keypair(str_repeat("\1", 32))`
    /// and the public key of the seed `str_repeat("\2", 32)`.
    #[test]
    #[ignore = "fixed workload for perf stat"]
    fn workload_box_16mib() {
        let (sk, pk) = box_keys();
        let m = vec![0x5a_u8; 16 << 20];
        let c = crate::sodium::boxes::box_easy(&m, &[3; 24], &pk, &sk);
        assert_eq!(c.map(|c| c.len()), Some(m.len() + 16));
    }

    /// The keys of `workload_box_16mib`.
    fn box_keys() -> ([u8; 32], [u8; 32]) {
        let key = |h: &str| -> [u8; 32] {
            core::array::from_fn(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap_or(0))
        };
        (
            key("5ce86efb75fa4e2c410f46e16de9f6acae1a1703528651b69bc176c088bef3ee"),
            key("60346e7c911a5f6ba154129174cafe75b294ac3bbd5549632f48cec6266f8410"),
        )
    }

    #[test]
    fn box_matches_libsodium() {
        // `sodium_crypto_box(str_repeat("Z", 1000), str_repeat("\3", 24),
        // $kp)` with the keys of `workload_box_16mib`, from /usr/bin/php8.5.
        use sha2::{Digest, Sha256};
        let (sk, pk) = box_keys();
        let c = crate::sodium::boxes::box_easy(&[b'Z'; 1000], &[3; 24], &pk, &sk);
        let c = c.map(|c| bin2hex(&Sha256::digest(&c)));
        assert_eq!(
            c.as_deref(),
            Some(&b"fb0cc7cf16c6ed5687a4fe4b304845bfcd41b3cb877585cd0075195c0fcb5896"[..])
        );
    }

    /// `f` on a message of `len` bytes, `iters` times: the per-call costs
    /// of the small-message workloads.
    fn repeat(len: usize, iters: usize, f: impl Fn(&[u8]) -> Vec<u8>) {
        let m = vec![0x5a_u8; len];
        let mut acc = 0u8;
        for _ in 0..iters {
            acc ^= f(std::hint::black_box(&m))[0];
        }
        std::hint::black_box(acc);
    }

    /// secretbox of 64 bytes, 100 000 times.
    #[test]
    #[ignore = "fixed workload for perf stat"]
    fn workload_secretbox_64b_x100k() {
        repeat(64, 100_000, |m| {
            crate::sodium::boxes::secretbox_easy(m, &[7; 24], &[9; 32])
        });
    }

    /// secretbox of 1 KiB, 10 000 times.
    #[test]
    #[ignore = "fixed workload for perf stat"]
    fn workload_secretbox_1k_x10k() {
        repeat(1024, 10_000, |m| {
            crate::sodium::boxes::secretbox_easy(m, &[7; 24], &[9; 32])
        });
    }

    /// XChaCha20-Poly1305 of 64 bytes, 100 000 times.
    #[test]
    #[ignore = "fixed workload for perf stat"]
    fn workload_xchacha20poly1305_64b_x100k() {
        repeat(64, 100_000, |m| {
            crate::sodium::aead::xchacha20poly1305_ietf_encrypt(m, b"ad", &[7; 24], &[9; 32])
        });
    }

    /// XChaCha20-Poly1305 of 1 KiB, 10 000 times.
    #[test]
    #[ignore = "fixed workload for perf stat"]
    fn workload_xchacha20poly1305_1k_x10k() {
        repeat(1024, 10_000, |m| {
            crate::sodium::aead::xchacha20poly1305_ietf_encrypt(m, b"ad", &[7; 24], &[9; 32])
        });
    }

    /// The harness and `repeat`'s message alone, to subtract.
    #[test]
    #[ignore = "fixed workload for perf stat"]
    fn workload_nothing() {
        repeat(1024, 0, <[u8]>::to_vec);
    }

    /// XChaCha20-Poly1305 (IETF) over 16 MiB; see `workload_secretbox_16mib`.
    #[test]
    #[ignore = "fixed workload for perf stat"]
    fn workload_xchacha20poly1305_16mib() {
        let m = vec![0x5a_u8; 16 << 20];
        let c = crate::sodium::aead::xchacha20poly1305_ietf_encrypt(&m, b"ad", &[7; 24], &[9; 32]);
        assert_eq!(c.len(), m.len() + 16);
        std::hint::black_box(&c);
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
