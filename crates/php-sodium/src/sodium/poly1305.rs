// Derived from libsodium 1.0.18 src/libsodium/crypto_onetimeauth/poly1305/donna/poly1305_donna.c
//   and poly1305_donna64.h
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
//   (after Andrew Moon's public-domain poly1305-donna)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! Poly1305 (`crypto_onetimeauth_poly1305`): donna's 44/44/42-bit limbs,
//! and on x86-64 the SSE2 code ([`sse2`]) that libsodium picks there.

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod sse2;

const BLOCK: usize = 16;

fn load64(b: &[u8]) -> u64 {
    let mut w = [0u8; 8];
    w.copy_from_slice(&b[..8]);
    u64::from_le_bytes(w)
}

/// A Poly1305 stream (`crypto_onetimeauth_poly1305_state`) on the
/// implementation `_crypto_onetimeauth_poly1305_pick_best_implementation()`
/// picks.
#[derive(Debug)]
pub struct State(Imp);

#[derive(Debug)]
enum Imp {
    Donna(Donna),
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    Sse2(sse2::State),
}

impl State {
    /// `crypto_onetimeauth_poly1305_init()`.
    pub fn new(key: &[u8; 32]) -> Self {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if let Some(cpu) = sse2::Sse2::detect() {
            return State(Imp::Sse2(sse2::State::new(cpu, key, 0)));
        }
        State(Imp::Donna(Donna::new(key)))
    }

    /// `crypto_onetimeauth_poly1305_update()`.
    pub fn update(&mut self, m: &[u8]) {
        match &mut self.0 {
            Imp::Donna(st) => st.update(m),
            #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
            Imp::Sse2(st) => st.update(m),
        }
    }

    /// `crypto_onetimeauth_poly1305_final()`. Inline, as the state moved
    /// into an out-of-line call is copied first.
    #[inline]
    pub fn finish(mut self) -> [u8; 16] {
        match &mut self.0 {
            Imp::Donna(st) => st.finish(),
            #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
            Imp::Sse2(st) => st.finish(),
        }
    }
}

/// donna's `poly1305_state_internal_t`.
#[derive(Debug)]
struct Donna {
    r: [u64; 3],
    h: [u64; 3],
    pad: [u64; 2],
    leftover: usize,
    buffer: [u8; BLOCK],
    last: bool,
}

impl Donna {
    /// `poly1305_init()`.
    fn new(key: &[u8; 32]) -> Self {
        let t0 = load64(&key[0..]);
        let t1 = load64(&key[8..]);
        Donna {
            r: [
                t0 & 0xffc_0fff_ffff,
                ((t0 >> 44) | (t1 << 20)) & 0xfff_ffc0_ffff,
                (t1 >> 24) & 0x00f_ffff_fc0f,
            ],
            h: [0; 3],
            pad: [load64(&key[16..]), load64(&key[24..])],
            leftover: 0,
            buffer: [0; BLOCK],
            last: false,
        }
    }

    /// `poly1305_blocks()` over whole blocks of `m`.
    fn blocks(&mut self, m: &[u8]) {
        let hibit: u64 = if self.last { 0 } else { 1 << 40 };
        let [r0, r1, r2] = self.r;
        let [mut h0, mut h1, mut h2] = self.h;
        let s1 = r1 * (5 << 2);
        let s2 = r2 * (5 << 2);
        let mul = |a: u64, b: u64| u128::from(a) * u128::from(b);
        for blk in m.as_chunks::<BLOCK>().0 {
            let t0 = load64(&blk[0..]);
            let t1 = load64(&blk[8..]);
            h0 += t0 & 0xfff_ffff_ffff;
            h1 += ((t0 >> 44) | (t1 << 20)) & 0xfff_ffff_ffff;
            h2 += ((t1 >> 24) & 0x3ff_ffff_ffff) | hibit;
            let d0 = mul(h0, r0) + mul(h1, s2) + mul(h2, s1);
            let mut d1 = mul(h0, r1) + mul(h1, r0) + mul(h2, s2);
            let mut d2 = mul(h0, r2) + mul(h1, r1) + mul(h2, r0);
            let mut c = (d0 >> 44) as u64;
            h0 = (d0 as u64) & 0xfff_ffff_ffff;
            d1 += u128::from(c);
            c = (d1 >> 44) as u64;
            h1 = (d1 as u64) & 0xfff_ffff_ffff;
            d2 += u128::from(c);
            c = (d2 >> 42) as u64;
            h2 = (d2 as u64) & 0x3ff_ffff_ffff;
            h0 += c * 5;
            c = h0 >> 44;
            h0 &= 0xfff_ffff_ffff;
            h1 += c;
        }
        self.h = [h0, h1, h2];
    }

    /// `poly1305_update()`.
    fn update(&mut self, mut m: &[u8]) {
        if self.leftover != 0 {
            let want = (BLOCK - self.leftover).min(m.len());
            self.buffer[self.leftover..self.leftover + want].copy_from_slice(&m[..want]);
            m = &m[want..];
            self.leftover += want;
            if self.leftover < BLOCK {
                return;
            }
            let buf = self.buffer;
            self.blocks(&buf);
            self.leftover = 0;
        }
        if m.len() >= BLOCK {
            let want = m.len() & !(BLOCK - 1);
            self.blocks(&m[..want]);
            m = &m[want..];
        }
        if !m.is_empty() {
            self.buffer[self.leftover..self.leftover + m.len()].copy_from_slice(m);
            self.leftover += m.len();
        }
    }

    /// `poly1305_finish()`.
    fn finish(&mut self) -> [u8; 16] {
        if self.leftover != 0 {
            let i = self.leftover;
            self.buffer[i] = 1;
            self.buffer[i + 1..].fill(0);
            self.last = true;
            let buf = self.buffer;
            self.blocks(&buf);
        }
        let [mut h0, mut h1, mut h2] = self.h;
        let mut c = h1 >> 44;
        h1 &= 0xfff_ffff_ffff;
        h2 += c;
        c = h2 >> 42;
        h2 &= 0x3ff_ffff_ffff;
        h0 += c * 5;
        c = h0 >> 44;
        h0 &= 0xfff_ffff_ffff;
        h1 += c;
        c = h1 >> 44;
        h1 &= 0xfff_ffff_ffff;
        h2 += c;
        c = h2 >> 42;
        h2 &= 0x3ff_ffff_ffff;
        h0 += c * 5;
        c = h0 >> 44;
        h0 &= 0xfff_ffff_ffff;
        h1 += c;

        let mut g0 = h0 + 5;
        c = g0 >> 44;
        g0 &= 0xfff_ffff_ffff;
        let mut g1 = h1 + c;
        c = g1 >> 44;
        g1 &= 0xfff_ffff_ffff;
        let mut g2 = (h2 + c).wrapping_sub(1 << 42);

        let mut mask = (g2 >> 63).wrapping_sub(1);
        g0 &= mask;
        g1 &= mask;
        g2 &= mask;
        mask = !mask;
        h0 = (h0 & mask) | g0;
        h1 = (h1 & mask) | g1;
        h2 = (h2 & mask) | g2;

        let [t0, t1] = self.pad;
        h0 += t0 & 0xfff_ffff_ffff;
        c = h0 >> 44;
        h0 &= 0xfff_ffff_ffff;
        h1 += (((t0 >> 44) | (t1 << 20)) & 0xfff_ffff_ffff) + c;
        c = h1 >> 44;
        h1 &= 0xfff_ffff_ffff;
        h2 += ((t1 >> 24) & 0x3ff_ffff_ffff) + c;
        h2 &= 0x3ff_ffff_ffff;

        let lo = h0 | (h1 << 44);
        let hi = (h1 >> 20) | (h2 << 24);
        let mut mac = [0u8; 16];
        mac[..8].copy_from_slice(&lo.to_le_bytes());
        mac[8..].copy_from_slice(&hi.to_le_bytes());
        mac
    }
}

/// `crypto_onetimeauth_poly1305()`.
pub fn onetimeauth(m: &[u8], key: &[u8; 32]) -> [u8; 16] {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if let Some(tag) = sse2::onetimeauth(m, key) {
        return tag;
    }
    let mut st = Donna::new(key);
    st.update(m);
    st.finish()
}

/// `crypto_onetimeauth_poly1305_verify()`: 0 when `h` is the tag of `m`.
pub fn onetimeauth_verify(h: &[u8], m: &[u8], key: &[u8; 32]) -> i32 {
    crate::sodium::utils::verify(h, &onetimeauth(m, key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sodium::utils::bin2hex;

    #[test]
    fn rfc8439_vector() {
        let key: [u8; 32] = [
            0x85, 0xd6, 0xbe, 0x78, 0x57, 0x55, 0x6d, 0x33, 0x7f, 0x44, 0x52, 0xfe, 0x42, 0xd5,
            0x06, 0xa8, 0x01, 0x03, 0x80, 0x8a, 0xfb, 0x0d, 0xb2, 0xfd, 0x4a, 0xbf, 0xf6, 0xaf,
            0x41, 0x49, 0xf5, 0x1b,
        ];
        let tag = onetimeauth(b"Cryptographic Forum Research Group", &key);
        assert_eq!(bin2hex(&tag), b"a8061dc1305136c6c22b8baf0c0127a9");
        let mut st = State::new(&key);
        for c in b"Cryptographic Forum Research Group".chunks(5) {
            st.update(c);
        }
        assert_eq!(st.finish(), tag);
    }

    fn unhex(h: &str) -> Vec<u8> {
        (0..h.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
            .collect()
    }

    fn donna(m: &[u8], key: &[u8; 32]) -> [u8; 16] {
        let mut st = Donna::new(key);
        st.update(m);
        st.finish()
    }

    #[test]
    fn rfc8439_edge_vectors() {
        // RFC 8439 A.3 #1 and #5..#11, the carry and reduction edge cases,
        // through the dispatched one-shot and stream paths and donna.
        let ff = "ffffffffffffffffffffffffffffffff";
        let zero = "00000000000000000000000000000000";
        let r1 = "01000000000000000000000000000000";
        let r2 = "02000000000000000000000000000000";
        let r10 = "01000000000000000400000000000000";
        let m10 = "e33594d7505e43b900000000000000003394d7505e4379cd0100000000000000\
                   0000000000000000000000000000000001000000000000000000000000000000";
        let cases: [(&str, &str, String, &str); 8] = [
            (zero, zero, "00".repeat(64), zero),
            (r2, zero, ff.into(), "03000000000000000000000000000000"),
            (
                r2,
                ff,
                "02000000000000000000000000000000".into(),
                "03000000000000000000000000000000",
            ),
            (
                r1,
                zero,
                format!("{ff}f0ffffffffffffffffffffffffffffff11000000000000000000000000000000"),
                "05000000000000000000000000000000",
            ),
            (
                r1,
                zero,
                format!("{ff}fbfefefefefefefefefefefefefefefe01010101010101010101010101010101"),
                zero,
            ),
            (
                r2,
                zero,
                "fdffffffffffffffffffffffffffffff".into(),
                "faffffffffffffffffffffffffffffff",
            ),
            (r10, zero, m10.into(), "14000000000000005500000000000000"),
            (
                r10,
                zero,
                m10[..96].into(),
                "13000000000000000000000000000000",
            ),
        ];
        for (r, s, m, tag) in cases {
            let key: [u8; 32] = unhex(&format!("{r}{s}")).try_into().unwrap();
            let m = unhex(&m);
            let tag = unhex(tag);
            assert_eq!(donna(&m, &key)[..], tag[..], "donna, {} bytes", m.len());
            assert_eq!(onetimeauth(&m, &key)[..], tag[..], "{} bytes", m.len());
            let mut st = State::new(&key);
            for c in m.chunks(7) {
                st.update(c);
            }
            assert_eq!(st.finish()[..], tag[..], "stream, {} bytes", m.len());
        }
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
    }

    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    #[test]
    fn sse2_matches_donna() {
        // Every length to 200 (the 16/32/64-byte steps and the one-shot's
        // r^2 and r^4 thresholds), then random ones to 4 KiB; random keys
        // and messages, every fourth one all ones (the largest limbs), each
        // one-shot and as a stream cut at random.
        let mut rng = Rng(0x0001_3051);
        let lengths = (0..=200).chain((0..150).map(|_| (rng.next() % 4097) as usize));
        for (i, len) in lengths.collect::<Vec<_>>().into_iter().enumerate() {
            let ones = i % 4 == 3;
            let key: [u8; 32] =
                core::array::from_fn(|_| if ones { 0xff } else { rng.next() as u8 });
            let m: Vec<u8> = (0..len)
                .map(|_| if ones { 0xff } else { rng.next() as u8 })
                .collect();
            let want = donna(&m, &key);
            assert_eq!(sse2::onetimeauth(&m, &key), Some(want), "{len} bytes");
            let mut st = sse2::State::new(sse2::Sse2::detect().unwrap(), &key, 0);
            let mut rest = &m[..];
            while !rest.is_empty() {
                let n = ((rng.next() % 80) as usize).min(rest.len());
                st.update(&rest[..n]);
                rest = &rest[n..];
            }
            assert_eq!(st.finish(), want, "stream, {len} bytes");
        }
    }

    #[test]
    fn constructions_match_libsodium() {
        // secretbox, XChaCha20-Poly1305 (IETF) and ChaCha20-Poly1305 over
        // 1000 and 4099 bytes, against the SHA-256 of their output from
        // /usr/bin/php8.5 with libsodium 1.0.18 (its SIMD kernels): every
        // kernel stride of the streams and of Poly1305.
        use sha2::{Digest, Sha256};
        let k: [u8; 32] = unhex("1b27556473e985d462cd51197a9a46c76009549eac6474f206c4ee0844f68389")
            .try_into()
            .unwrap();
        let n: [u8; 24] = unhex("69696ee955b62b73cd62bda875fc73d68219e0036b7a0b37")
            .try_into()
            .unwrap();
        let n8: [u8; 8] = n[..8].try_into().unwrap();
        let cases = [
            (
                1000,
                "1d320bf68d0e35574ecde9e4aaaa24262ad0d5e8d66f23ee295e138997681287",
                "d711398e1cc7de77a4b172b8f234fbecdb45a4529fe4fea0e11fe1facd024f89",
                "1271d1d6c489b8abd4534c0baaad68b7c33d1fbf23f5755e3bf7323d10f66ee5",
            ),
            (
                4099,
                "6dad6d295cd5319c50393fc8b31466c3318ef8a425dbec409029e50a3dc3b990",
                "50f1c7cb527d790644857f1c0ca899c94c5333a40756ca459deb1575fc706aa2",
                "70b41050f4faf8ee2e67516bd547cbc99f29feed72ad08fc2ec7542ff92fd2e3",
            ),
        ];
        for (len, secretbox, xchacha, chacha) in cases {
            let m: Vec<u8> = (0..len).map(|i| (i * 7 + 3) as u8).collect();
            let sha = |b: &[u8]| bin2hex(&Sha256::digest(b));
            let c = crate::sodium::boxes::secretbox_easy(&m, &n, &k);
            assert_eq!(sha(&c), secretbox.as_bytes(), "secretbox, {len} bytes");
            let opened = crate::sodium::boxes::secretbox_open_easy(&c, &n, &k);
            assert_eq!(
                opened.as_deref(),
                Some(&m[..]),
                "secretbox open, {len} bytes"
            );
            let c = crate::sodium::aead::xchacha20poly1305_ietf_encrypt(&m, b"ad", &n, &k);
            assert_eq!(
                sha(&c),
                xchacha.as_bytes(),
                "XChaCha20-Poly1305, {len} bytes"
            );
            let opened = crate::sodium::aead::xchacha20poly1305_ietf_decrypt(&c, b"ad", &n, &k);
            assert_eq!(
                opened.as_deref(),
                Some(&m[..]),
                "XChaCha20-Poly1305 open, {len} bytes"
            );
            let c = crate::sodium::aead::chacha20poly1305_encrypt(&m, b"ad", &n8, &k);
            assert_eq!(sha(&c), chacha.as_bytes(), "ChaCha20-Poly1305, {len} bytes");
            let opened = crate::sodium::aead::chacha20poly1305_decrypt(&c, b"ad", &n8, &k);
            assert_eq!(
                opened.as_deref(),
                Some(&m[..]),
                "ChaCha20-Poly1305 open, {len} bytes"
            );
        }
    }
}
