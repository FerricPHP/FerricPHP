// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! SHA-1 (ref: ext/standard/sha1.c).

use super::{be_words, md_update32, put_be32, HashState, ImageReader, ImageWriter, PADDING};

/// `PHP_SHA1_CTX`.
#[derive(Clone, Debug)]
pub(crate) struct Sha1 {
    state: [u32; 5],
    count: [u32; 2],
    buffer: [u8; 64],
}

impl Sha1 {
    pub(crate) fn new() -> Self {
        Self {
            state: [
                0x6745_2301,
                0xefcd_ab89,
                0x98ba_dcfe,
                0x1032_5476,
                0xc3d2_e1f0,
            ],
            count: [0; 2],
            buffer: [0; 64],
        }
    }

    /// `SHA1Transform`: the 80 rounds written out in groups of five so the
    /// working variables rotate by renaming, with the message schedule kept
    /// in a 16-word ring.
    #[allow(clippy::many_single_char_names, clippy::unreadable_literal)]
    fn transform(state: &mut [u32; 5], block: &[u8]) {
        #[inline]
        fn ch(x: u32, y: u32, z: u32) -> u32 {
            z ^ (x & (y ^ z))
        }
        #[inline]
        fn parity(x: u32, y: u32, z: u32) -> u32 {
            x ^ y ^ z
        }
        #[inline]
        fn maj(x: u32, y: u32, z: u32) -> u32 {
            (x & y) | (z & (x | y))
        }
        let mut w: [u32; 16] = be_words(block);
        let [mut a, mut b, mut c, mut d, mut e] = *state;
        /// The message word of round `$i`.
        macro_rules! word {
            ($i:expr) => {{
                if $i < 16 {
                    w[$i & 15]
                } else {
                    let v = (w[($i + 13) & 15] ^ w[($i + 8) & 15] ^ w[($i + 2) & 15] ^ w[$i & 15])
                        .rotate_left(1);
                    #[allow(unused_assignments)]
                    {
                        w[$i & 15] = v;
                    }
                    v
                }
            }};
        }
        macro_rules! step {
            ($a:ident, $b:ident, $c:ident, $d:ident, $e:ident, $f:ident, $k:expr, $i:expr) => {
                $e = $e
                    .wrapping_add($a.rotate_left(5))
                    .wrapping_add($f($b, $c, $d))
                    .wrapping_add($k)
                    .wrapping_add(word!($i));
                $b = $b.rotate_left(30);
            };
        }
        macro_rules! five {
            ($f:ident, $k:expr, $i:expr) => {
                step!(a, b, c, d, e, $f, $k, $i);
                step!(e, a, b, c, d, $f, $k, $i + 1);
                step!(d, e, a, b, c, $f, $k, $i + 2);
                step!(c, d, e, a, b, $f, $k, $i + 3);
                step!(b, c, d, e, a, $f, $k, $i + 4);
            };
        }
        five!(ch, 0x5A827999_u32, 0);
        five!(ch, 0x5A827999_u32, 5);
        five!(ch, 0x5A827999_u32, 10);
        five!(ch, 0x5A827999_u32, 15);
        five!(parity, 0x6ED9EBA1_u32, 20);
        five!(parity, 0x6ED9EBA1_u32, 25);
        five!(parity, 0x6ED9EBA1_u32, 30);
        five!(parity, 0x6ED9EBA1_u32, 35);
        five!(maj, 0x8F1BBCDC_u32, 40);
        five!(maj, 0x8F1BBCDC_u32, 45);
        five!(maj, 0x8F1BBCDC_u32, 50);
        five!(maj, 0x8F1BBCDC_u32, 55);
        five!(parity, 0xCA62C1D6_u32, 60);
        five!(parity, 0xCA62C1D6_u32, 65);
        five!(parity, 0xCA62C1D6_u32, 70);
        five!(parity, 0xCA62C1D6_u32, 75);
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }

    /// `sha1($data, true)` in one pass: the whole blocks are hashed from
    /// `data` and only the padded tail is copied. Uses runtime-detected x86
    /// SHA-1 NI when available, falling back to [`Self::transform`].
    pub(crate) fn digest(data: &[u8]) -> [u8; 20] {
        let mut state = [
            0x6745_2301,
            0xefcd_ab89,
            0x98ba_dcfe,
            0x1032_5476,
            0xc3d2_e1f0,
        ];
        let whole = data.len() & !63;
        let rest = &data[whole..];
        let mut tail = [0u8; 128];
        tail[..rest.len()].copy_from_slice(rest);
        tail[rest.len()] = 0x80;
        let n = if rest.len() < 56 { 64 } else { 128 };
        tail[n - 8..n].copy_from_slice(&(data.len() as u64).wrapping_mul(8).to_be_bytes());
        #[cfg(target_arch = "x86_64")]
        if super::sha1_ni::available() {
            // SAFETY: `available()` verified SHA-NI, SSSE3, and SSE4.1 support.
            unsafe {
                if whole > 0 {
                    super::sha1_ni::transform_blocks(&mut state, &data[..whole]);
                }
                super::sha1_ni::transform_blocks(&mut state, &tail[..n]);
            }
            let mut out = [0u8; 20];
            put_be32(&mut out, &state);
            return out;
        }
        for block in data[..whole].chunks_exact(64) {
            Self::transform(&mut state, block);
        }
        for block in tail[..n].chunks_exact(64) {
            Self::transform(&mut state, block);
        }
        let mut out = [0u8; 20];
        put_be32(&mut out, &state);
        out
    }
}

impl HashState for Sha1 {
    fn update(&mut self, data: &[u8]) {
        #[cfg(target_arch = "x86_64")]
        if super::sha1_ni::available() {
            let state = &mut self.state;
            md_update32(&mut self.count, &mut self.buffer, data, |b| {
                // SAFETY: `available()` verified SHA-NI, SSSE3, and SSE4.1 support.
                unsafe { super::sha1_ni::transform(state, b) };
            });
            return;
        }
        let state = &mut self.state;
        md_update32(&mut self.count, &mut self.buffer, data, |b| {
            Self::transform(state, b);
        });
    }

    fn finish(&mut self, out: &mut [u8]) {
        let mut bits = [0u8; 8];
        put_be32(&mut bits, &[self.count[1], self.count[0]]);
        let index = ((self.count[0] >> 3) & 0x3f) as usize;
        let pad_len = if index < 56 { 56 - index } else { 120 - index };
        self.update(&PADDING[..pad_len]);
        self.update(&bits);
        put_be32(out, &self.state);
    }

    fn image(&self) -> Vec<u8> {
        ImageWriter::new()
            .u32s(&self.state)
            .u32s(&self.count)
            .bytes(&self.buffer)
            .finish(92)
    }

    fn load_image(&mut self, image: &[u8]) {
        let mut r = ImageReader::new(image);
        r.u32s(&mut self.state);
        r.u32s(&mut self.count);
        r.bytes(&mut self.buffer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_words(words: &[u32; 5]) -> String {
        use std::fmt::Write;
        words.iter().fold(String::new(), |mut s, w| {
            let _ = write!(s, "{w:08x}");
            s
        })
    }

    /// Reference portable-only digest (always calls `Sha1::transform`).
    fn digest_portable(data: &[u8]) -> [u8; 20] {
        let mut state = Sha1::new().state;
        let whole = data.len() & !63;
        for block in data[..whole].chunks_exact(64) {
            Sha1::transform(&mut state, block);
        }
        let rest = &data[whole..];
        let mut tail = [0u8; 128];
        tail[..rest.len()].copy_from_slice(rest);
        tail[rest.len()] = 0x80;
        let n = if rest.len() < 56 { 64 } else { 128 };
        tail[n - 8..n].copy_from_slice(&(data.len() as u64).wrapping_mul(8).to_be_bytes());
        for block in tail[..n].chunks_exact(64) {
            Sha1::transform(&mut state, block);
        }
        let mut out = [0u8; 20];
        put_be32(&mut out, &state);
        out
    }

    /// The single padded block of the message `"abc"` (FIPS 180-4).
    fn abc_block() -> [u8; 64] {
        let mut block = [0u8; 64];
        block[..3].copy_from_slice(b"abc");
        block[3] = 0x80;
        block[63] = 24;
        block
    }

    #[test]
    fn portable_transform() {
        let mut state = Sha1::new().state;
        Sha1::transform(&mut state, &abc_block());
        assert_eq!(
            hex_words(&state),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        // Verify `Sha1::digest` against the portable reference across padding boundaries.
        let mut x = 0x9e37_79b9_7f4a_7c15_u64;
        let mut buf = vec![0u8; 512];
        for byte in &mut buf {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *byte = x.to_le_bytes()[0];
        }
        for len in [0, 1, 55, 56, 63, 64, 65, 119, 120, 127, 128, 129, 512] {
            assert_eq!(Sha1::digest(&buf[..len]), digest_portable(&buf[..len]));
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn sha1_ni_matches_portable_across_blocks_and_sizes() {
        if !super::super::sha1_ni::available() {
            return;
        }
        // Single FIPS 180-4 "abc" block.
        let mut ni_state = Sha1::new().state;
        // SAFETY: `available()` checked directly above.
        unsafe { super::super::sha1_ni::transform(&mut ni_state, &abc_block()) };
        assert_eq!(
            hex_words(&ni_state),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );

        // Empty block slice leaves state unchanged.
        let before_empty = ni_state;
        // SAFETY: `available()` checked above.
        unsafe { super::super::sha1_ni::transform_blocks(&mut ni_state, &[]) };
        assert_eq!(ni_state, before_empty);

        // Chained single-block and multi-block transform parity.
        let mut scalar_state = ni_state;
        let mut x = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..500 {
            let mut block = [0u8; 64];
            for byte in &mut block {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *byte = x.to_le_bytes()[0];
            }
            // SAFETY: `available()` checked above.
            unsafe { super::super::sha1_ni::transform(&mut ni_state, &block) };
            Sha1::transform(&mut scalar_state, &block);
            assert_eq!(ni_state, scalar_state);
        }

        // Full 0B..64KiB parity: `Sha1::digest` (uses `transform_blocks`) and
        // streaming `Sha1::update` (uses `transform`) vs portable scalar.
        let mut buf = vec![0u8; 65_536];
        for byte in &mut buf {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *byte = x.to_le_bytes()[0];
        }
        for len in [
            0, 1, 2, 3, 54, 55, 56, 57, 63, 64, 65, 119, 120, 127, 128, 129, 191, 192, 255, 256,
            1000, 4096, 16_384, 65_536,
        ] {
            let input = &buf[..len];
            let expected = digest_portable(input);
            assert_eq!(Sha1::digest(input), expected, "digest len={len}");

            let mut st = Sha1::new();
            for chunk in input.chunks(137) {
                st.update(chunk);
            }
            let mut streamed = [0u8; 20];
            st.finish(&mut streamed);
            assert_eq!(streamed, expected, "streamed len={len}");
        }
    }
}
