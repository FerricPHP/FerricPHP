// Derived from libsodium 1.0.18 src/libsodium/crypto_generichash/blake2b/ref/blake2b-ref.c,
//   blake2b-compress-ref.c, blake2.h and generichash_blake2b.c, and
//   src/libsodium/crypto_kdf/blake2b/kdf_blake2b.c
//   BLAKE2 reference source code package - C implementations
//   Written in 2012 by Samuel Neves <sneves@dei.uc.pt> (CC0-1.0)
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC AND CC0-1.0
//! `BLAKE2b` (`crypto_generichash`, `crypto_kdf`, and the hash argon2 and
//! the sealed box use).
//!
//! The streaming state is kept in the byte layout of libsodium's
//! `blake2b_state` on x86-64, because PHP hands it to scripts as a string
//! (`sodium_crypto_generichash_init()`): `h[8]` at 0, `t[2]` at 64,
//! `f[2]` at 80, `buf[256]` at 96, `buflen` at 352 and `last_node` at
//! 360, all little-endian, in a 384-byte `crypto_generichash_state`.
//! Bytes outside those fields are left as they are.
//!
//! The compression function is chosen at run time, as libsodium's
//! `blake2b_pick_best_implementation()` chooses it: the AVX2 kernel, else
//! the SSSE3 one (libsodium's SSE4.1 kernel, between the two, is left
//! out), else the portable `blake2b_compress_ref()`.  All give the same
//! bytes.

#[cfg(target_arch = "x86_64")]
mod avx2;
#[cfg(target_arch = "x86_64")]
mod ssse3;

pub const BLOCKBYTES: usize = 128;
pub const OUTBYTES: usize = 64;
pub const KEYBYTES: usize = 64;
pub const SALTBYTES: usize = 16;
pub const PERSONALBYTES: usize = 16;
/// `sizeof(crypto_generichash_state)`.
pub const STATEBYTES: usize = 384;

const IV: [u64; 8] = [
    0x6a09_e667_f3bc_c908,
    0xbb67_ae85_84ca_a73b,
    0x3c6e_f372_fe94_f82b,
    0xa54f_f53a_5f1d_36f1,
    0x510e_527f_ade6_82d1,
    0x9b05_688c_2b3e_6c1f,
    0x1f83_d9ab_fb41_bd6b,
    0x5be0_cd19_137e_2179,
];

const SIGMA: [[usize; 16]; 12] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
];

/// `blake2b_state`.
#[derive(Debug, Clone)]
pub struct State {
    h: [u64; 8],
    t: [u64; 2],
    f: [u64; 2],
    buf: [u8; 2 * BLOCKBYTES],
    buflen: usize,
    last_node: u8,
}

fn load64(b: &[u8]) -> u64 {
    let mut w = [0u8; 8];
    w.copy_from_slice(&b[..8]);
    u64::from_le_bytes(w)
}

/// `blake2b_compress()`: the fastest kernel this CPU runs.
#[inline]
fn compress(h: &mut [u64; 8], t: &[u64; 2], f: &[u64; 2], block: &[u8; BLOCKBYTES]) {
    #[cfg(target_arch = "x86_64")]
    if avx2::compress(h, t, f, block) || ssse3::compress(h, t, f, block) {
        return;
    }
    compress_ref(h, t, f, block);
}

/// The first of the two blocks of the state's buffer.
fn first_block(buf: &[u8; 2 * BLOCKBYTES]) -> &[u8; BLOCKBYTES] {
    let (blocks, _) = buf.as_chunks::<BLOCKBYTES>();
    &blocks[0]
}

/// `blake2b_compress_ref()`.
fn compress_ref(h: &mut [u64; 8], t: &[u64; 2], f: &[u64; 2], block: &[u8; BLOCKBYTES]) {
    let mut m = [0u64; 16];
    for (i, w) in m.iter_mut().enumerate() {
        *w = load64(&block[i * 8..]);
    }
    let mut v = [0u64; 16];
    v[..8].copy_from_slice(h);
    v[8..12].copy_from_slice(&IV[..4]);
    v[12] = t[0] ^ IV[4];
    v[13] = t[1] ^ IV[5];
    v[14] = f[0] ^ IV[6];
    v[15] = f[1] ^ IV[7];
    for sigma in &SIGMA {
        let mut g = |i: usize, a: usize, b: usize, c: usize, d: usize| {
            v[a] = v[a].wrapping_add(v[b]).wrapping_add(m[sigma[2 * i]]);
            v[d] = (v[d] ^ v[a]).rotate_right(32);
            v[c] = v[c].wrapping_add(v[d]);
            v[b] = (v[b] ^ v[c]).rotate_right(24);
            v[a] = v[a].wrapping_add(v[b]).wrapping_add(m[sigma[2 * i + 1]]);
            v[d] = (v[d] ^ v[a]).rotate_right(16);
            v[c] = v[c].wrapping_add(v[d]);
            v[b] = (v[b] ^ v[c]).rotate_right(63);
        };
        g(0, 0, 4, 8, 12);
        g(1, 1, 5, 9, 13);
        g(2, 2, 6, 10, 14);
        g(3, 3, 7, 11, 15);
        g(4, 0, 5, 10, 15);
        g(5, 1, 6, 11, 12);
        g(6, 2, 7, 8, 13);
        g(7, 3, 4, 9, 14);
    }
    for i in 0..8 {
        h[i] ^= v[i] ^ v[i + 8];
    }
}

impl State {
    /// `blake2b_init_param()` over the parameter block of `blake2b_init*()`.
    fn with_params(
        outlen: u8,
        keylen: u8,
        salt: Option<&[u8; SALTBYTES]>,
        personal: Option<&[u8; PERSONALBYTES]>,
    ) -> Self {
        let mut p = [0u8; 64];
        p[0] = outlen;
        p[1] = keylen;
        p[2] = 1; // fanout
        p[3] = 1; // depth
        if let Some(salt) = salt {
            p[32..48].copy_from_slice(salt);
        }
        if let Some(personal) = personal {
            p[48..64].copy_from_slice(personal);
        }
        let mut h = IV;
        for (i, w) in h.iter_mut().enumerate() {
            *w ^= load64(&p[i * 8..]);
        }
        State {
            h,
            t: [0; 2],
            f: [0; 2],
            buf: [0; 2 * BLOCKBYTES],
            buflen: 0,
            last_node: 0,
        }
    }

    /// `blake2b_init_key_salt_personal()` (and the key-less and
    /// salt-less forms).  `outlen` must be 1..=64 and `key` at most 64
    /// bytes, as the callers check.
    pub fn new(
        outlen: usize,
        key: &[u8],
        salt: Option<&[u8; SALTBYTES]>,
        personal: Option<&[u8; PERSONALBYTES]>,
    ) -> Self {
        debug_assert!((1..=OUTBYTES).contains(&outlen) && key.len() <= KEYBYTES);
        let mut s = Self::with_params(outlen as u8, key.len() as u8, salt, personal);
        if !key.is_empty() {
            let mut block = [0u8; BLOCKBYTES];
            block[..key.len()].copy_from_slice(key);
            s.update(&block);
        }
        s
    }

    fn increment_counter(&mut self, inc: u64) {
        let t = (u128::from(self.t[1]) << 64 | u128::from(self.t[0])).wrapping_add(u128::from(inc));
        self.t[0] = t as u64;
        self.t[1] = (t >> 64) as u64;
    }

    /// `blake2b_update()`.
    pub fn update(&mut self, mut input: &[u8]) {
        while !input.is_empty() {
            if self.buflen == BLOCKBYTES && input.len() > BLOCKBYTES {
                input = self.update_blocks(input);
                continue;
            }
            let left = self.buflen;
            let fill = 2 * BLOCKBYTES - left;
            if input.len() > fill {
                self.buf[left..].copy_from_slice(&input[..fill]);
                self.buflen += fill;
                self.increment_counter(BLOCKBYTES as u64);
                compress(&mut self.h, &self.t, &self.f, first_block(&self.buf));
                self.buf.copy_within(BLOCKBYTES.., 0);
                self.buflen -= BLOCKBYTES;
                input = &input[fill..];
            } else {
                self.buf[left..left + input.len()].copy_from_slice(input);
                self.buflen += input.len();
                input = &[];
            }
        }
    }

    /// The steady state of `blake2b_update()`'s loop, with one block
    /// waiting in the buffer and more than a block of input.  The loop
    /// copies each input block into the second half of the buffer,
    /// compresses the first half and moves the second half down; this
    /// compresses the same blocks, the waiting one and then all but the
    /// last that the loop takes from `input`, straight from `input`, and
    /// then leaves the buffer as the loop's copies would: the last block
    /// it took in both halves.  Returns the rest of `input`, 1 to 128
    /// bytes, which the loop then appends to the buffer.
    fn update_blocks<'a>(&mut self, input: &'a [u8]) -> &'a [u8] {
        let taken = (input.len() - 1) / BLOCKBYTES * BLOCKBYTES;
        let (blocks, _) = input[..taken].as_chunks::<BLOCKBYTES>();
        let Some((last, rest)) = blocks.split_last() else {
            return input;
        };
        self.increment_counter(BLOCKBYTES as u64);
        compress(&mut self.h, &self.t, &self.f, first_block(&self.buf));
        for block in rest {
            self.increment_counter(BLOCKBYTES as u64);
            compress(&mut self.h, &self.t, &self.f, block);
        }
        self.buf[..BLOCKBYTES].copy_from_slice(last);
        self.buf[BLOCKBYTES..].copy_from_slice(last);
        &input[taken..]
    }

    /// `blake2b_final()`: -1 when the state was already finalised.
    pub fn finalize(&mut self, out: &mut [u8]) -> i32 {
        if self.f[0] != 0 {
            return -1;
        }
        if self.buflen > BLOCKBYTES {
            self.increment_counter(BLOCKBYTES as u64);
            compress(&mut self.h, &self.t, &self.f, first_block(&self.buf));
            self.buflen -= BLOCKBYTES;
            self.buf
                .copy_within(BLOCKBYTES..BLOCKBYTES + self.buflen, 0);
        }
        self.increment_counter(self.buflen as u64);
        if self.last_node != 0 {
            self.f[1] = u64::MAX;
        }
        self.f[0] = u64::MAX;
        self.buf[self.buflen..].fill(0);
        compress(&mut self.h, &self.t, &self.f, first_block(&self.buf));
        let mut buffer = [0u8; OUTBYTES];
        for (i, w) in self.h.iter().enumerate() {
            buffer[i * 8..i * 8 + 8].copy_from_slice(&w.to_le_bytes());
        }
        out.copy_from_slice(&buffer[..out.len()]);
        self.h = [0; 8];
        self.buf = [0; 2 * BLOCKBYTES];
        0
    }

    /// Reads the fields of a `crypto_generichash_state` string.  `None`
    /// when `buflen` is past the buffer, a state libsodium would overrun
    /// memory with.
    pub fn from_bytes(b: &[u8; STATEBYTES]) -> Option<Self> {
        let mut h = [0u64; 8];
        for (i, w) in h.iter_mut().enumerate() {
            *w = load64(&b[i * 8..]);
        }
        let buflen = usize::try_from(load64(&b[352..])).ok()?;
        if buflen > 2 * BLOCKBYTES {
            return None;
        }
        let mut buf = [0u8; 2 * BLOCKBYTES];
        buf.copy_from_slice(&b[96..352]);
        Some(State {
            h,
            t: [load64(&b[64..]), load64(&b[72..])],
            f: [load64(&b[80..]), load64(&b[88..])],
            buf,
            buflen,
            last_node: b[360],
        })
    }

    /// Writes the fields back into a `crypto_generichash_state` string.
    pub fn store(&self, b: &mut [u8; STATEBYTES]) {
        for (i, w) in self.h.iter().enumerate() {
            b[i * 8..i * 8 + 8].copy_from_slice(&w.to_le_bytes());
        }
        b[64..72].copy_from_slice(&self.t[0].to_le_bytes());
        b[72..80].copy_from_slice(&self.t[1].to_le_bytes());
        b[80..88].copy_from_slice(&self.f[0].to_le_bytes());
        b[88..96].copy_from_slice(&self.f[1].to_le_bytes());
        b[96..352].copy_from_slice(&self.buf);
        b[352..360].copy_from_slice(&(self.buflen as u64).to_le_bytes());
        b[360] = self.last_node;
    }
}

/// `blake2b_salt_personal()` (`crypto_generichash_blake2b_salt_personal`):
/// `out.len()` must be 1..=64 and `key` at most 64 bytes.
pub fn hash(
    out: &mut [u8],
    input: &[u8],
    key: &[u8],
    salt: Option<&[u8; SALTBYTES]>,
    personal: Option<&[u8; PERSONALBYTES]>,
) {
    let mut s = State::new(out.len(), key, salt, personal);
    s.update(input);
    s.finalize(out);
}

/// `crypto_generichash()`: -1 for an unsupported output or key length.
pub fn generichash(out: &mut [u8], input: &[u8], key: &[u8]) -> i32 {
    if out.is_empty() || out.len() > OUTBYTES || key.len() > KEYBYTES {
        return -1;
    }
    hash(out, input, key, None, None);
    0
}

/// `crypto_generichash_init()` into a zeroed state string.
pub fn generichash_init(state: &mut [u8; STATEBYTES], key: &[u8], outlen: usize) -> i32 {
    if outlen == 0 || outlen > OUTBYTES || key.len() > KEYBYTES {
        return -1;
    }
    State::new(outlen, key, None, None).store(state);
    0
}

/// `crypto_generichash_update()` on a state string.
pub fn generichash_update(state: &mut [u8; STATEBYTES], input: &[u8]) -> i32 {
    let Some(mut s) = State::from_bytes(state) else {
        return -1;
    };
    s.update(input);
    s.store(state);
    0
}

/// `crypto_generichash_final()` on a state string.
pub fn generichash_final(state: &mut [u8; STATEBYTES], out: &mut [u8]) -> i32 {
    let Some(mut s) = State::from_bytes(state) else {
        return -1;
    };
    let rc = s.finalize(out);
    s.store(state);
    rc
}

/// `crypto_kdf_blake2b_derive_from_key()`: the caller checks the
/// subkey length (16..=64).
pub fn kdf_derive_from_key(subkey: &mut [u8], subkey_id: u64, ctx: &[u8; 8], key: &[u8; 32]) {
    let mut ctx_padded = [0u8; PERSONALBYTES];
    ctx_padded[..8].copy_from_slice(ctx);
    let mut salt = [0u8; SALTBYTES];
    salt[..8].copy_from_slice(&subkey_id.to_le_bytes());
    hash(subkey, &[], key, Some(&salt), Some(&ctx_padded));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sodium::utils::bin2hex;

    /// `h`, `t`, `f` and the block.
    pub(super) type CompressInput = ([u64; 8], [u64; 2], [u64; 2], [u8; BLOCKBYTES]);

    /// `n` pseudo-random inputs of the compression function, from
    /// `SplitMix64` seeded with `seed`: the counter and flag words take
    /// the values `blake2b_update()`/`_final()` give them as often as
    /// random ones.
    pub(super) fn random_compress_inputs(seed: u64, n: usize) -> Vec<CompressInput> {
        let mut x = seed;
        let mut next = move || {
            x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = x;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };
        (0..n)
            .map(|i| {
                let h = core::array::from_fn(|_| next());
                let t = if i % 2 == 0 {
                    [next(), next()]
                } else {
                    [next() % 4096, 0]
                };
                let f = match i % 4 {
                    0 => [0, 0],
                    1 => [u64::MAX, 0],
                    2 => [u64::MAX, u64::MAX],
                    _ => [next(), next()],
                };
                let mut block = [0u8; BLOCKBYTES];
                for w in block.chunks_mut(8) {
                    w.copy_from_slice(&next().to_le_bytes());
                }
                (h, t, f, block)
            })
            .collect()
    }

    /// The keyed `BLAKE2b` answers of libsodium's
    /// `test/default/generichash.c` (the BLAKE2 package's `blake2b-kat.txt`):
    /// input 0..i, key 0..63, 64-byte output.  A few of them, run through
    /// the dispatched kernel.
    #[test]
    fn blake2b_keyed_kat() {
        let key: Vec<u8> = (0..64u8).collect();
        for (i, want) in [
            (0usize, &b"10ebb67700b1868efb4417987acf4690ae9d972fb7a590c2f02871799aaa4786b5e996e8f0f4eb981fc214b005f42d2ff4233499391653df7aefcbc13fc51568"[..]),
            (1, b"961f6dd1e4dd30f63901690c512e78e4b45e4742ed197c3c5e45c549fd25f2e4187b0bc9fe30492b16b0d0bc4ef9b0f34c7003fac09a5ef1532e69430234cebd"),
            (8, b"380beaf6ea7cc9365e270ef0e6f3a64fb902acae51dd5512f84259ad2c91f4bc4108db73192a5bbfb0cbcf71e46c3e21aee1c5e860dc96e8eb0b7b8426e6abe9"),
            (9, b"60fe3c4535e1b59d9a61ea8500bfac41a69dffb1ceadd9aca323e9a625b64da5763bad7226da02b9c8c4f1a5de140ac5a6c1124e4f718ce0b28ea47393aa6637"),
            (63, b"bd965bf31e87d70327536f2a341cebc4768eca275fa05ef98f7f1b71a0351298de006fba73fe6733ed01d75801b4a928e54231b38e38c562b2e33ea1284992fa"),
        ] {
            let input: Vec<u8> = (0..i as u8).collect();
            let mut out = [0u8; 64];
            assert_eq!(generichash(&mut out, &input, &key), 0);
            assert_eq!(bin2hex(&out), want, "input length {i}");
        }
    }

    #[test]
    fn rfc7693_abc() {
        let mut out = [0u8; 64];
        assert_eq!(generichash(&mut out, b"abc", &[]), 0);
        assert_eq!(
            crate::sodium::utils::bin2hex(&out),
            b"ba80a53f981c4d0d6a2797b69f12f6e94c212f14685ac4b74b12bb6fdbffa2d1\
              7d87c5392aab792dc252d5de4533cc9518d38aa8dbf1925ab92386edd4009923"
        );
    }

    /// Multi-block inputs around the block and buffer boundaries, keyed
    /// with 16 bytes; expected values from PHP 8.5's
    /// `sodium_crypto_generichash($m, "0123456789abcdef", 64)`.
    #[test]
    fn multi_block_matches_c() {
        for (n, want) in [
            (127usize, &b"820de02858aff9c450927bf4dee0d02cabdcd4ebe7de20de521cc524154e33d33aa02a15e3fd151f240f66da3cb21b4d76e7187d9f9a66e25d111a2a0a4e1c0a"[..]),
            (128, b"f9ed818650db96180cb0c13c717efb3ac2a7ba18a14b2f867731060af160e2e5edb47080fc7990063a9a2d48f5368d302ec8e3ba271d5c671c7a8ab6e348720e"),
            (129, b"a78a0caeb346da88687e11d80837da6f04dcd0d91e44cca7ae9965114117d147e9a1e9572481eb085a44b5cec64459ebc4a38d6de9bb8b115ed551d85c612ab2"),
            (256, b"0e32046cbf5641d3da5eaf391b8d472fcae932b3f9f209f4ce987b224815df3edbe7d2d38d4b0b7c33365d434606621b0b14729ee77232ea1d7be5c07bbc2edf"),
            (257, b"3369fa46cedb339e84932675af6916f38a148b730bd9421a421cb5b5010e9dc2b06fc826b17e4b74f2c4a56b28dbe6cc2fc1e6de9c4cf65bc46f41893007ca72"),
            (1000, b"3f51f88282cdbb9e0b2491935e6906b7fc7cd4d366e785acc1bbc8d3b337323f02b9aa72f33ac8454cc4396b9d18779c4d331fc72ab54284125cfcb7e05aab7c"),
            (4096, b"8c655283ec6c349e37bc637debbc10787f598bbf81ea60eee37828024ec459728b586ea379e5ec67732139ace48238994a40ba469686c0a78b63c31b852276b1"),
        ] {
            let msg: Vec<u8> = (0..n).map(|i| (i * 7 + 3) as u8).collect();
            let mut out = [0u8; 64];
            assert_eq!(generichash(&mut out, &msg, b"0123456789abcdef"), 0);
            assert_eq!(bin2hex(&out), want, "length {n}");
        }
    }

    /// `blake2b_update()` as libsodium writes it, a block at a time
    /// through the buffer.
    fn update_ref(s: &mut State, mut input: &[u8]) {
        while !input.is_empty() {
            let left = s.buflen;
            let fill = 2 * BLOCKBYTES - left;
            if input.len() > fill {
                s.buf[left..].copy_from_slice(&input[..fill]);
                s.buflen += fill;
                s.increment_counter(BLOCKBYTES as u64);
                compress_ref(&mut s.h, &s.t, &s.f, first_block(&s.buf));
                s.buf.copy_within(BLOCKBYTES.., 0);
                s.buflen -= BLOCKBYTES;
                input = &input[fill..];
            } else {
                s.buf[left..left + input.len()].copy_from_slice(input);
                s.buflen += input.len();
                input = &[];
            }
        }
    }

    /// The whole state, buffer bytes included (PHP hands it to scripts),
    /// after updates of every length up to five blocks, from every buffer
    /// fill, matches libsodium's loop.
    #[test]
    fn update_state_matches_libsodium_loop() {
        let msg: Vec<u8> = (0..2000u32).map(|i| (i * 13 + 5) as u8).collect();
        for first in [0usize, 1, 127, 128, 129, 200, 255, 256] {
            for n in 0..=5 * BLOCKBYTES + 1 {
                let mut want = State::new(64, b"k", None, None);
                update_ref(&mut want, &msg[..first]);
                let mut got = want.clone();
                update_ref(&mut want, &msg[first..first + n]);
                got.update(&msg[first..first + n]);
                let (mut w, mut g) = ([0u8; STATEBYTES], [0u8; STATEBYTES]);
                want.store(&mut w);
                got.store(&mut g);
                assert_eq!(w, g, "after {first} bytes, {n} more");
            }
        }
    }

    #[test]
    fn streaming_matches_one_shot() {
        let msg: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
        let mut one = [0u8; 32];
        hash(&mut one, &msg, b"key", None, None);
        let mut st = [0u8; STATEBYTES];
        assert_eq!(generichash_init(&mut st, b"key", 32), 0);
        for chunk in msg.chunks(77) {
            assert_eq!(generichash_update(&mut st, chunk), 0);
        }
        let mut two = [0u8; 32];
        assert_eq!(generichash_final(&mut st, &mut two), 0);
        assert_eq!(one, two);
        assert_eq!(generichash_final(&mut st, &mut two), -1);
    }

    /// The fixed workload for instruction counts (`perf stat -e
    /// instructions:u` on the release test binary, run with `--ignored
    /// --exact sodium::blake2b::tests::workload_generichash_16mib`): one
    /// 64-byte generichash of 16 MiB.  Expected value from PHP 8.5's
    /// `sodium_crypto_generichash()`.
    #[test]
    #[ignore = "performance workload"]
    fn workload_generichash_16mib() {
        // Built from 256-byte copies, as C's str_repeat() builds it: a
        // `[T]::repeat()` copies with `rep movsb`, which `instructions:u`
        // counts byte by byte.
        let chunk: Vec<u8> = (0..256u32).map(|i| (i * 31 + 7) as u8).collect();
        let mut msg = vec![0u8; 16 << 20];
        for c in msg.chunks_mut(256) {
            c.copy_from_slice(&chunk);
        }
        let mut out = [0u8; 64];
        assert_eq!(generichash(&mut out, &msg, &[]), 0);
        assert_eq!(
            crate::sodium::utils::bin2hex(&out),
            b"fdaec4fdde599df22ffbe15c878fc7f7ec8ebbb395aebf468eab083fe416cf9e\
              2449e77cd3b3636c32847d11f830b177c862e49e28ec48f118ebc83ced61ca34"
        );
    }
}
