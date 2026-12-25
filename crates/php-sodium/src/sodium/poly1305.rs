// Derived from libsodium 1.0.18 src/libsodium/crypto_onetimeauth/poly1305/donna/poly1305_donna.c
//   and poly1305_donna64.h
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
//   (after Andrew Moon's public-domain poly1305-donna)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! Poly1305 (`crypto_onetimeauth_poly1305`) in 44/44/42-bit limbs.

const BLOCK: usize = 16;

fn load64(b: &[u8]) -> u64 {
    let mut w = [0u8; 8];
    w.copy_from_slice(&b[..8]);
    u64::from_le_bytes(w)
}

/// `poly1305_state_internal_t`.
#[derive(Debug)]
pub struct State {
    r: [u64; 3],
    h: [u64; 3],
    pad: [u64; 2],
    leftover: usize,
    buffer: [u8; BLOCK],
    last: bool,
}

impl State {
    /// `poly1305_init()`.
    pub fn new(key: &[u8; 32]) -> Self {
        let t0 = load64(&key[0..]);
        let t1 = load64(&key[8..]);
        State {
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
    pub fn update(&mut self, mut m: &[u8]) {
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
    pub fn finish(mut self) -> [u8; 16] {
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
    let mut st = State::new(key);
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
}
