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
    /// `data` and only the padded tail is copied.
    pub(crate) fn digest(data: &[u8]) -> [u8; 20] {
        let mut state = [
            0x6745_2301,
            0xefcd_ab89,
            0x98ba_dcfe,
            0x1032_5476,
            0xc3d2_e1f0,
        ];
        let whole = data.len() & !63;
        for block in data[..whole].chunks_exact(64) {
            Self::transform(&mut state, block);
        }
        let rest = &data[whole..];
        let mut tail = [0u8; 128];
        tail[..rest.len()].copy_from_slice(rest);
        tail[rest.len()] = 0x80;
        let n = if rest.len() < 56 { 64 } else { 128 };
        tail[n - 8..n].copy_from_slice(&(data.len() as u64).wrapping_mul(8).to_be_bytes());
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
