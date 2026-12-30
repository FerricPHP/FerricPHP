// Derived from zlib 1.3 adler32.c and crc32.c.
//   adler32.c: Copyright (C) 1995-2011, 2016 Mark Adler
//   crc32.c: Copyright (C) 1995-2022 Mark Adler
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Zlib
//! Adler-32 and CRC-32, the check values of the zlib and gzip wrappers
//! (ref: zlib adler32.c, crc32.c). The CRC is computed eight bytes at a
//! time from tables built at compile time.

/// Largest prime smaller than 65536.
const BASE: u32 = 65_521;
/// Largest n such that 255n(n+1)/2 + (n+1)(BASE-1) <= 2^32-1.
const NMAX: usize = 5552;

/// `adler32(adler, buf, len)`. `adler32(0, NULL, 0)` is 1.
pub fn adler32(adler: u32, buf: &[u8]) -> u32 {
    let mut a = adler & 0xffff;
    let mut b = adler >> 16;
    for chunk in buf.chunks(NMAX) {
        let (blocks, rest) = chunk.as_chunks::<16>();
        for block in blocks {
            a += u32::from(block[0]);
            b += a;
            a += u32::from(block[1]);
            b += a;
            a += u32::from(block[2]);
            b += a;
            a += u32::from(block[3]);
            b += a;
            a += u32::from(block[4]);
            b += a;
            a += u32::from(block[5]);
            b += a;
            a += u32::from(block[6]);
            b += a;
            a += u32::from(block[7]);
            b += a;
            a += u32::from(block[8]);
            b += a;
            a += u32::from(block[9]);
            b += a;
            a += u32::from(block[10]);
            b += a;
            a += u32::from(block[11]);
            b += a;
            a += u32::from(block[12]);
            b += a;
            a += u32::from(block[13]);
            b += a;
            a += u32::from(block[14]);
            b += a;
            a += u32::from(block[15]);
            b += a;
        }
        for &c in rest {
            a += u32::from(c);
            b += a;
        }
        a %= BASE;
        b %= BASE;
    }
    (b << 16) | a
}

const fn make_crc_tables() -> [[u32; 256]; 8] {
    let mut t = [[0u32; 256]; 8];
    let mut n = 0;
    while n < 256 {
        #[allow(clippy::cast_possible_truncation)]
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        t[0][n] = c;
        n += 1;
    }
    let mut k = 1;
    while k < 8 {
        let mut n = 0;
        while n < 256 {
            let prev = t[k - 1][n];
            t[k][n] = (prev >> 8) ^ t[0][(prev & 0xff) as usize];
            n += 1;
        }
        k += 1;
    }
    t
}

static CRC_TABLES: [[u32; 256]; 8] = make_crc_tables();

/// `crc32(crc, buf, len)`. `crc32(0, NULL, 0)` is 0.
pub fn crc32(crc: u32, buf: &[u8]) -> u32 {
    let t = &CRC_TABLES;
    let mut c = !crc;
    let (chunks, rest) = buf.as_chunks::<8>();
    for ch in chunks {
        let lo = u32::from_le_bytes([ch[0], ch[1], ch[2], ch[3]]) ^ c;
        let hi = u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]);
        c = t[7][(lo & 0xff) as usize]
            ^ t[6][((lo >> 8) & 0xff) as usize]
            ^ t[5][((lo >> 16) & 0xff) as usize]
            ^ t[4][(lo >> 24) as usize]
            ^ t[3][(hi & 0xff) as usize]
            ^ t[2][((hi >> 8) & 0xff) as usize]
            ^ t[1][((hi >> 16) & 0xff) as usize]
            ^ t[0][(hi >> 24) as usize];
    }
    for &b in rest {
        c = t[0][((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::cast_possible_truncation)]
    fn known_values() {
        assert_eq!(adler32(1, b""), 1);
        assert_eq!(adler32(1, b"Wikipedia"), 0x11e6_0398);
        assert_eq!(crc32(0, b""), 0);
        assert_eq!(crc32(0, b"hello"), 0x3610_a686);
        assert_eq!(crc32(0, b"123456789"), 0xcbf4_3926);
        // Split computation continues where the first part stopped.
        let data: Vec<u8> = (0..10_000u32).map(|i| (i * 7 + 3) as u8).collect();
        assert_eq!(
            crc32(crc32(0, &data[..1234]), &data[1234..]),
            crc32(0, &data)
        );
        assert_eq!(
            adler32(adler32(1, &data[..5555]), &data[5555..]),
            adler32(1, &data)
        );
    }

    fn adler32_naive(adler: u32, buf: &[u8]) -> u32 {
        let mut a = adler & 0xffff;
        let mut b = adler >> 16;
        for &c in buf {
            a = (a + u32::from(c)) % BASE;
            b = (b + a) % BASE;
        }
        (b << 16) | a
    }

    #[test]
    #[allow(clippy::cast_possible_truncation)]
    fn adler32_unrolled_matches_naive() {
        let data: Vec<u8> = (0..12_000u32)
            .map(|i| (i.wrapping_mul(131).wrapping_add(17)) as u8)
            .collect();
        for len in (0..=64)
            .chain(5548..=5568)
            .chain([11_103, 11_104, 11_105, 12_000])
        {
            assert_eq!(
                adler32(1, &data[..len]),
                adler32_naive(1, &data[..len]),
                "len={len}"
            );
        }
    }
}
