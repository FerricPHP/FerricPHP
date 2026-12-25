// Derived from OpenSSL 3.0.13 crypto/modes/cbc128.c, cfb128.c, ofb128.c,
// ctr128.c, gcm128.c, ccm128.c, wrap128.c, xts128.c, siv128.c and ocb128.c,
// crypto/cmac/cmac.c, crypto/des/cfb_enc.c, crypto/chacha/chacha_enc.c and
// providers/implementations/ciphers/cipher_cts.c.
//   Copyright 1995-2021 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Modes of operation over `RustCrypto`'s block ciphers, one call's worth of
//! input at a time (PHP's `openssl_encrypt()` and `openssl_decrypt()`
//! make one update and one final per context).

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use ghash::universal_hash::UniversalHash;
use ghash::GHash;

use super::{BlockAlg, Mode};

/// `GCM_IV_MAX_SIZE`: the longest IV the GCM provider takes.
pub(super) const GCM_IV_MAX_SIZE: usize = 1024 / 8;

/// A keyed block cipher.
#[derive(Clone)]
pub(super) enum BlockCipher {
    Aes128(aes::Aes128),
    Aes192(aes::Aes192),
    Aes256(aes::Aes256),
    Aria128(aria::Aria128),
    Aria192(aria::Aria192),
    Aria256(aria::Aria256),
    Camellia128(camellia::Camellia128),
    Camellia192(camellia::Camellia192),
    Camellia256(camellia::Camellia256),
    Sm4(sm4::Sm4),
    Tdes2(des::TdesEde2),
    Tdes3(des::TdesEde3),
}

impl std::fmt::Debug for BlockCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BlockCipher")
    }
}

macro_rules! each_cipher {
    ($self:expr, $c:ident => $body:expr) => {
        match $self {
            BlockCipher::Aes128($c) => $body,
            BlockCipher::Aes192($c) => $body,
            BlockCipher::Aes256($c) => $body,
            BlockCipher::Aria128($c) => $body,
            BlockCipher::Aria192($c) => $body,
            BlockCipher::Aria256($c) => $body,
            BlockCipher::Camellia128($c) => $body,
            BlockCipher::Camellia192($c) => $body,
            BlockCipher::Camellia256($c) => $body,
            BlockCipher::Sm4($c) => $body,
            BlockCipher::Tdes2($c) => $body,
            BlockCipher::Tdes3($c) => $body,
        }
    };
}

impl BlockCipher {
    /// Keys the cipher; `None` unless `key` has the cipher's key length.
    pub(super) fn new(alg: BlockAlg, key: &[u8]) -> Option<BlockCipher> {
        Some(match alg {
            BlockAlg::Aes128 => BlockCipher::Aes128(aes::Aes128::new_from_slice(key).ok()?),
            BlockAlg::Aes192 => BlockCipher::Aes192(aes::Aes192::new_from_slice(key).ok()?),
            BlockAlg::Aes256 => BlockCipher::Aes256(aes::Aes256::new_from_slice(key).ok()?),
            BlockAlg::Aria128 => BlockCipher::Aria128(aria::Aria128::new_from_slice(key).ok()?),
            BlockAlg::Aria192 => BlockCipher::Aria192(aria::Aria192::new_from_slice(key).ok()?),
            BlockAlg::Aria256 => BlockCipher::Aria256(aria::Aria256::new_from_slice(key).ok()?),
            BlockAlg::Camellia128 => {
                BlockCipher::Camellia128(camellia::Camellia128::new_from_slice(key).ok()?)
            }
            BlockAlg::Camellia192 => {
                BlockCipher::Camellia192(camellia::Camellia192::new_from_slice(key).ok()?)
            }
            BlockAlg::Camellia256 => {
                BlockCipher::Camellia256(camellia::Camellia256::new_from_slice(key).ok()?)
            }
            BlockAlg::Sm4 => BlockCipher::Sm4(sm4::Sm4::new_from_slice(key).ok()?),
            BlockAlg::Tdes2 => BlockCipher::Tdes2(des::TdesEde2::new_from_slice(key).ok()?),
            BlockAlg::Tdes3 => BlockCipher::Tdes3(des::TdesEde3::new_from_slice(key).ok()?),
        })
    }

    /// The block size in bytes.
    pub(super) fn block_size(&self) -> usize {
        match self {
            BlockCipher::Tdes2(_) | BlockCipher::Tdes3(_) => 8,
            _ => 16,
        }
    }

    /// Encrypts one block in place.
    fn encrypt(&self, b: &mut [u8]) {
        each_cipher!(self, c => c.encrypt_block(GenericArray::from_mut_slice(b)));
    }

    /// Decrypts one block in place.
    fn decrypt(&self, b: &mut [u8]) {
        each_cipher!(self, c => c.decrypt_block(GenericArray::from_mut_slice(b)));
    }
}

/// ECB or CBC over whole blocks; `iv` follows the chain.
pub(super) fn block_mode(c: &BlockCipher, mode: Mode, enc: bool, iv: &mut [u8], data: &mut [u8]) {
    let bs = c.block_size();
    for block in data.chunks_exact_mut(bs) {
        match (mode, enc) {
            (Mode::Cbc, true) => {
                // CRYPTO_cbc128_encrypt
                block.iter_mut().zip(iv.iter()).for_each(|(b, v)| *b ^= v);
                c.encrypt(block);
                iv.copy_from_slice(block);
            }
            (Mode::Cbc, false) => {
                // CRYPTO_cbc128_decrypt
                let next: Vec<u8> = block.to_vec();
                c.decrypt(block);
                block.iter_mut().zip(iv.iter()).for_each(|(b, v)| *b ^= v);
                iv.copy_from_slice(&next);
            }
            (_, true) => c.encrypt(block),
            (_, false) => c.decrypt(block),
        }
    }
}

/// CFB, CFB1, CFB8, OFB or CTR over any length.
pub(super) fn stream_mode(c: &BlockCipher, mode: Mode, enc: bool, iv: &mut [u8], data: &mut [u8]) {
    let bs = c.block_size();
    match mode {
        Mode::Cfb => {
            // CRYPTO_cfb128_encrypt (DES_ede3_cfb64_encrypt for 3DES)
            for chunk in data.chunks_mut(bs) {
                let mut ks = iv.to_vec();
                c.encrypt(&mut ks);
                for (i, b) in chunk.iter_mut().enumerate() {
                    let ct = if enc { *b ^ ks[i] } else { *b };
                    *b ^= ks[i];
                    ks[i] = ct;
                }
                // The fed-back ciphertext, then what is left of E(iv).
                iv.copy_from_slice(&ks);
            }
        }
        Mode::Cfb8 => {
            // CRYPTO_cfb128_8_encrypt: one byte of feedback per step.
            for b in data.iter_mut() {
                let mut ks = iv.to_vec();
                c.encrypt(&mut ks);
                let ct = if enc { *b ^ ks[0] } else { *b };
                *b ^= ks[0];
                iv.copy_within(1.., 0);
                iv[bs - 1] = ct;
            }
        }
        Mode::Cfb1 => {
            // CRYPTO_cfb128_1_encrypt: one bit of feedback per step, most
            // significant bit first.
            for b in data.iter_mut() {
                let mut out = 0u8;
                for bit in (0..8).rev() {
                    let mut ks = iv.to_vec();
                    c.encrypt(&mut ks);
                    let inb = (*b >> bit) & 1;
                    let outb = inb ^ (ks[0] >> 7);
                    let ct = if enc { outb } else { inb };
                    out |= outb << bit;
                    shift_in_bit(iv, ct);
                }
                *b = out;
            }
        }
        Mode::Ofb => {
            // CRYPTO_ofb128_encrypt
            for chunk in data.chunks_mut(bs) {
                c.encrypt(iv);
                chunk.iter_mut().zip(iv.iter()).for_each(|(b, k)| *b ^= k);
            }
        }
        Mode::Ctr => {
            // CRYPTO_ctr128_encrypt: the whole IV is a big-endian counter.
            for chunk in data.chunks_mut(bs) {
                let mut ks = iv.to_vec();
                c.encrypt(&mut ks);
                chunk.iter_mut().zip(ks.iter()).for_each(|(b, k)| *b ^= k);
                increment_be(iv);
            }
        }
        Mode::Ecb | Mode::Cbc | Mode::Gcm | Mode::Ccm | Mode::CbcCts => {}
    }
}

/// Shifts `reg` left by one bit, appending `bit`.
fn shift_in_bit(reg: &mut [u8], bit: u8) {
    let n = reg.len();
    for i in 0..n {
        let next = if i + 1 < n { reg[i + 1] >> 7 } else { bit };
        reg[i] = (reg[i] << 1) | next;
    }
}

/// `ctr128_inc`: big-endian increment of the whole buffer.
fn increment_be(ctr: &mut [u8]) {
    for b in ctr.iter_mut().rev() {
        *b = b.wrapping_add(1);
        if *b != 0 {
            break;
        }
    }
}

/// `GCM128_CONTEXT` for one message.
pub(super) struct Gcm {
    /// `E(K, 0)`, GHASH's key.
    ghash: GHash,
    /// Partial GHASH input not yet a whole block.
    pending: Vec<u8>,
    /// `E(K, Y0)`, which masks the tag.
    ek0: [u8; 16],
    /// The counter block.
    ctr: [u8; 16],
    aad_len: u64,
    ct_len: u64,
    /// Whether the AAD has been closed by message data.
    in_message: bool,
    /// GCM keeps its own key schedule, as `GCM128_CONTEXT` does.
    cipher: BlockCipher,
}

impl std::fmt::Debug for Gcm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Gcm")
    }
}

impl Gcm {
    /// `CRYPTO_gcm128_init` + `CRYPTO_gcm128_setiv`.
    pub(super) fn new(c: &BlockCipher, iv: &[u8]) -> Gcm {
        let mut h = [0u8; 16];
        c.encrypt(&mut h);
        let mut ghash = GHash::new(GenericArray::from_slice(&h));
        let mut ctr = [0u8; 16];
        if iv.len() == 12 {
            ctr[..12].copy_from_slice(iv);
            ctr[15] = 1;
        } else {
            ghash.update_padded(iv);
            let mut lens = [0u8; 16];
            lens[8..].copy_from_slice(&((iv.len() as u64) * 8).to_be_bytes());
            ghash.update(&[*GenericArray::from_slice(&lens)]);
            ctr.copy_from_slice(&ghash.clone().finalize());
            ghash = GHash::new(GenericArray::from_slice(&h));
        }
        let mut ek0 = ctr;
        c.encrypt(&mut ek0);
        Gcm {
            ghash,
            pending: Vec::new(),
            ek0,
            ctr,
            aad_len: 0,
            ct_len: 0,
            in_message: false,
            cipher: c.clone(),
        }
    }

    fn absorb(&mut self, data: &[u8]) {
        self.pending.extend_from_slice(data);
        let n = self.pending.len() / 16 * 16;
        let blocks: Vec<u8> = self.pending.drain(..n).collect();
        for b in blocks.as_chunks::<16>().0 {
            self.ghash.update(&[*GenericArray::from_slice(b)]);
        }
    }

    fn close_pending(&mut self) {
        if !self.pending.is_empty() {
            let rest = std::mem::take(&mut self.pending);
            self.ghash.update_padded(&rest);
        }
    }

    /// `CRYPTO_gcm128_aad`.
    pub(super) fn aad(&mut self, aad: &[u8]) {
        self.aad_len += aad.len() as u64;
        self.absorb(aad);
    }

    /// `CRYPTO_gcm128_encrypt` / `_decrypt`.
    pub(super) fn crypt(&mut self, enc: bool, data: &mut [u8]) {
        if !self.in_message {
            self.close_pending();
            self.in_message = true;
        }
        if !enc {
            self.absorb(data);
        }
        for chunk in data.chunks_mut(16) {
            inc32(&mut self.ctr);
            let mut ks = self.ctr;
            self.cipher.encrypt(&mut ks);
            chunk.iter_mut().zip(ks.iter()).for_each(|(b, k)| *b ^= k);
        }
        if enc {
            self.absorb(data);
        }
        self.ct_len += data.len() as u64;
    }

    /// `CRYPTO_gcm128_tag`: the full 16-byte tag.
    pub(super) fn tag(&mut self) -> [u8; 16] {
        self.close_pending();
        let mut lens = [0u8; 16];
        lens[..8].copy_from_slice(&(self.aad_len * 8).to_be_bytes());
        lens[8..].copy_from_slice(&(self.ct_len * 8).to_be_bytes());
        self.ghash.update(&[*GenericArray::from_slice(&lens)]);
        let s = self.ghash.clone().finalize();
        let mut tag = [0u8; 16];
        for i in 0..16 {
            tag[i] = s[i] ^ self.ek0[i];
        }
        tag
    }
}

/// GCM's counter step: the low 32 bits, wrapping.
fn inc32(ctr: &mut [u8; 16]) {
    let n = u32::from_be_bytes([ctr[12], ctr[13], ctr[14], ctr[15]]).wrapping_add(1);
    ctr[12..].copy_from_slice(&n.to_be_bytes());
}

/// `CCM128_CONTEXT`: `nonce` holds the flags, nonce and length (then the
/// counter), `cmac` the running CBC-MAC.
#[derive(Debug)]
pub(super) struct Ccm {
    nonce: [u8; 16],
    cmac: [u8; 16],
    cipher: BlockCipher,
}

impl Ccm {
    /// `CRYPTO_ccm128_init(ctx, M, L, key, block)`.
    pub(super) fn new(m: usize, l: usize, cipher: &BlockCipher) -> Ccm {
        let mut nonce = [0u8; 16];
        // ((L - 1) & 7) | (((M - 2) / 2) & 7) << 3
        nonce[0] = (u8::try_from(l.wrapping_sub(1) & 7).unwrap_or(0))
            | (u8::try_from((m.wrapping_sub(2) / 2) & 7).unwrap_or(0) << 3);
        Ccm {
            nonce,
            cmac: [0; 16],
            cipher: cipher.clone(),
        }
    }

    /// `CRYPTO_ccm128_setiv`: `false` when the nonce is too short.
    pub(super) fn setiv(&mut self, nonce: &[u8], mlen: usize) -> bool {
        let l = usize::from(self.nonce[0] & 7);
        if nonce.len() < 14 - l {
            return false;
        }
        let m = mlen as u64;
        if l >= 3 {
            self.nonce[8..12].copy_from_slice(&m.to_be_bytes()[..4]);
        } else {
            self.nonce[8..12].fill(0);
        }
        self.nonce[12..16].copy_from_slice(&m.to_be_bytes()[4..]);
        self.nonce[0] &= !0x40;
        self.nonce[1..15 - l].copy_from_slice(&nonce[..14 - l]);
        true
    }

    /// `CRYPTO_ccm128_aad`.
    pub(super) fn aad(&mut self, aad: &[u8]) {
        if aad.is_empty() {
            return;
        }
        self.nonce[0] |= 0x40;
        self.cmac = self.nonce;
        self.cipher.encrypt(&mut self.cmac);
        let alen = aad.len() as u64;
        let mut i = if alen < 0x10000 - 0x100 {
            let b = alen.to_be_bytes();
            self.cmac[0] ^= b[6];
            self.cmac[1] ^= b[7];
            2
        } else if alen >= 1 << 32 {
            self.cmac[0] ^= 0xff;
            self.cmac[1] ^= 0xff;
            for (k, b) in alen.to_be_bytes().iter().enumerate() {
                self.cmac[2 + k] ^= b;
            }
            10
        } else {
            self.cmac[0] ^= 0xff;
            self.cmac[1] ^= 0xfe;
            for (k, b) in alen.to_be_bytes()[4..].iter().enumerate() {
                self.cmac[2 + k] ^= b;
            }
            6
        };
        let mut rest = aad;
        loop {
            while i < 16 && !rest.is_empty() {
                self.cmac[i] ^= rest[0];
                rest = &rest[1..];
                i += 1;
            }
            self.cipher.encrypt(&mut self.cmac);
            i = 0;
            if rest.is_empty() {
                break;
            }
        }
    }

    /// The length check and counter setup shared by encrypt and decrypt;
    /// `None` on a length mismatch.
    fn start(&mut self, len: usize) -> Option<(u8, usize)> {
        let flags0 = self.nonce[0];
        if flags0 & 0x40 == 0 {
            self.cmac = self.nonce;
            self.cipher.encrypt(&mut self.cmac);
        }
        let l = usize::from(flags0 & 7);
        self.nonce[0] = flags0 & 7;
        let mut n: u64 = 0;
        for b in &mut self.nonce[15 - l..15] {
            n |= u64::from(*b);
            *b = 0;
            n <<= 8;
        }
        n |= u64::from(self.nonce[15]);
        self.nonce[15] = 1;
        (n == len as u64).then_some((flags0, l))
    }

    fn finish(&mut self, flags0: u8, l: usize) {
        for b in &mut self.nonce[15 - l..] {
            *b = 0;
        }
        let mut s = self.nonce;
        self.cipher.encrypt(&mut s);
        self.cmac
            .iter_mut()
            .zip(s.iter())
            .for_each(|(c, k)| *c ^= k);
        self.nonce[0] = flags0;
    }

    /// `CRYPTO_ccm128_encrypt` / `_decrypt` in place: `false` when `data`
    /// is not the length given to `setiv`.
    pub(super) fn crypt(&mut self, enc: bool, data: &mut [u8]) -> bool {
        let Some((flags0, l)) = self.start(data.len()) else {
            return false;
        };
        for chunk in data.chunks_mut(16) {
            if enc {
                chunk
                    .iter()
                    .enumerate()
                    .for_each(|(i, b)| self.cmac[i] ^= b);
                self.cipher.encrypt(&mut self.cmac);
            }
            let mut s = self.nonce;
            self.cipher.encrypt(&mut s);
            if chunk.len() == 16 {
                ctr64_inc(&mut self.nonce);
            }
            chunk.iter_mut().zip(s.iter()).for_each(|(b, k)| *b ^= k);
            if !enc {
                chunk
                    .iter()
                    .enumerate()
                    .for_each(|(i, b)| self.cmac[i] ^= b);
                self.cipher.encrypt(&mut self.cmac);
            }
        }
        self.finish(flags0, l);
        true
    }

    /// `CRYPTO_ccm128_tag`: the tag when `len` is the tag length M.
    pub(super) fn tag(&self, len: usize) -> Option<Vec<u8>> {
        let m = usize::from((self.nonce[0] >> 3) & 7) * 2 + 2;
        (len == m).then(|| self.cmac[..m].to_vec())
    }
}

/// `ctr64_inc` of `ccm128.c`: the low 8 bytes as a big-endian counter.
fn ctr64_inc(counter: &mut [u8; 16]) {
    for b in counter[8..].iter_mut().rev() {
        *b = b.wrapping_add(1);
        if *b != 0 {
            break;
        }
    }
}

/// The `ChaCha20` block function of `chacha_enc.c` (`chacha20_core`) on
/// `key` and `counter` (block counter, then the three nonce words).
pub(super) fn chacha20_block(key: &[u32; 8], counter: &[u32; 4]) -> [u8; 64] {
    fn qr(x: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
        x[a] = x[a].wrapping_add(x[b]);
        x[d] = (x[d] ^ x[a]).rotate_left(16);
        x[c] = x[c].wrapping_add(x[d]);
        x[b] = (x[b] ^ x[c]).rotate_left(12);
        x[a] = x[a].wrapping_add(x[b]);
        x[d] = (x[d] ^ x[a]).rotate_left(8);
        x[c] = x[c].wrapping_add(x[d]);
        x[b] = (x[b] ^ x[c]).rotate_left(7);
    }
    const SIGMA: [u32; 4] = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574];
    let mut input = [0u32; 16];
    input[..4].copy_from_slice(&SIGMA);
    input[4..12].copy_from_slice(key);
    input[12..].copy_from_slice(counter);
    let mut x = input;
    for _ in 0..10 {
        qr(&mut x, 0, 4, 8, 12);
        qr(&mut x, 1, 5, 9, 13);
        qr(&mut x, 2, 6, 10, 14);
        qr(&mut x, 3, 7, 11, 15);
        qr(&mut x, 0, 5, 10, 15);
        qr(&mut x, 1, 6, 11, 12);
        qr(&mut x, 2, 7, 8, 13);
        qr(&mut x, 3, 4, 9, 14);
    }
    let mut out = [0u8; 64];
    for i in 0..16 {
        out[i * 4..i * 4 + 4].copy_from_slice(&x[i].wrapping_add(input[i]).to_le_bytes());
    }
    out
}

/// `ChaCha20` over `data` from `counter`, which moves on per block; a
/// wrapping block counter carries into the next word, as the provider's
/// overflow handling around `ChaCha20_ctr32` does.
pub(super) fn chacha20_xor(key: &[u32; 8], counter: &mut [u32; 4], data: &mut [u8]) {
    for chunk in data.chunks_mut(64) {
        let ks = chacha20_block(key, counter);
        chunk.iter_mut().zip(ks.iter()).for_each(|(b, k)| *b ^= k);
        counter[0] = counter[0].wrapping_add(1);
        if counter[0] == 0 {
            counter[1] = counter[1].wrapping_add(1);
        }
    }
}

/// Little-endian words (`CHACHA_U8TOU32`).
pub(super) fn le_words<const N: usize>(b: &[u8]) -> [u32; N] {
    let mut w = [0u32; N];
    for (i, c) in b.as_chunks::<4>().0.iter().take(N).enumerate() {
        w[i] = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
    }
    w
}

/// The Poly1305 side of `chacha20_poly1305_aead_cipher`: the one-time key
/// from block 0, the AAD and text each padded to 16 bytes, then their
/// lengths.
pub(super) struct Poly {
    mac: poly1305::Poly1305,
    pending: Vec<u8>,
    aad_len: u64,
    text_len: u64,
    /// AAD came last and is not yet padded (`ctx->aad`).
    in_aad: bool,
    /// The `ChaCha20` counter of the text, from block 1.
    counter: [u32; 4],
}

impl std::fmt::Debug for Poly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Poly")
    }
}

impl Poly {
    /// The MAC set up from the key and nonce words.
    pub(super) fn new(key: &[u32; 8], nonce: &[u32; 3]) -> Poly {
        use poly1305::universal_hash::KeyInit as _;
        let mut counter = [0, nonce[0], nonce[1], nonce[2]];
        let block0 = chacha20_block(key, &counter);
        counter[0] = 1;
        Poly {
            mac: poly1305::Poly1305::new(GenericArray::from_slice(&block0[..32])),
            pending: Vec::new(),
            aad_len: 0,
            text_len: 0,
            in_aad: false,
            counter,
        }
    }

    fn absorb(&mut self, data: &[u8]) {
        self.pending.extend_from_slice(data);
        let n = self.pending.len() / 16 * 16;
        let blocks: Vec<u8> = self.pending.drain(..n).collect();
        for b in blocks.as_chunks::<16>().0 {
            self.mac.update(&[*GenericArray::from_slice(b)]);
        }
    }

    /// Zero bytes up to a whole block, after `len` bytes.
    fn pad(&mut self, len: u64) {
        let rem = usize::try_from(len % 16).unwrap_or(0);
        if rem != 0 {
            self.absorb(&[0u8; 16][..16 - rem]);
        }
    }

    /// AAD.
    pub(super) fn aad(&mut self, aad: &[u8]) {
        self.absorb(aad);
        self.aad_len += aad.len() as u64;
        self.in_aad = true;
    }

    /// Encrypts or decrypts `data` in place, authenticating the ciphertext.
    pub(super) fn text(&mut self, enc: bool, key: &[u32; 8], data: &mut [u8]) {
        if self.in_aad {
            self.pad(self.aad_len);
            self.in_aad = false;
        }
        if !enc {
            self.absorb(data);
        }
        chacha20_xor(key, &mut self.counter, data);
        if enc {
            self.absorb(data);
        }
        self.text_len += data.len() as u64;
    }

    /// The tag.
    pub(super) fn finish(&mut self) -> [u8; 16] {
        if self.in_aad {
            self.pad(self.aad_len);
            self.in_aad = false;
        }
        self.pad(self.text_len);
        let mut lens = [0u8; 16];
        lens[..8].copy_from_slice(&self.aad_len.to_le_bytes());
        lens[8..].copy_from_slice(&self.text_len.to_le_bytes());
        self.absorb(&lens);
        let t = self.mac.clone().finalize();
        let mut tag = [0u8; 16];
        tag.copy_from_slice(&t);
        tag
    }
}

// ---------------------------------------------------------------------------
// Key wrap (RFC 3394) and key wrap with padding (RFC 5649): wrap128.c
// ---------------------------------------------------------------------------

/// Which way a `block128_f` runs the cipher: the wrap providers key it for
/// encryption or decryption depending on the direction and `inverse`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dir {
    Encrypt,
    Decrypt,
}

/// `CRYPTO128_WRAP_MAX`.
const WRAP_MAX: usize = 1 << 31;
const DEFAULT_IV: [u8; 8] = [0xA6; 8];
const DEFAULT_AIV: [u8; 4] = [0xA6, 0x59, 0x59, 0xA6];

impl BlockCipher {
    fn block(&self, dir: Dir, b: &mut [u8]) {
        match dir {
            Dir::Encrypt => self.encrypt(b),
            Dir::Decrypt => self.decrypt(b),
        }
    }
}

/// `A ^= t`, the step counter folded into the integrity register.
fn xor_step(a: &mut [u8], t: usize) {
    let t = t.to_be_bytes();
    a[7] ^= t[7];
    if t[..7].iter().any(|&b| b != 0) {
        a[6] ^= t[6];
        a[5] ^= t[5];
        a[4] ^= t[4];
    }
}

/// `CRYPTO_128_wrap`.
pub(super) fn wrap128(c: &BlockCipher, dir: Dir, iv: Option<&[u8]>, inp: &[u8]) -> Option<Vec<u8>> {
    let inlen = inp.len();
    if inlen & 0x7 != 0 || !(16..=WRAP_MAX).contains(&inlen) {
        return None;
    }
    let mut out = vec![0u8; inlen + 8];
    out[8..].copy_from_slice(inp);
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&iv.unwrap_or(&DEFAULT_IV)[..8]);
    let mut t = 1;
    for _ in 0..6 {
        for r in out[8..].as_chunks_mut::<8>().0 {
            b[8..].copy_from_slice(r);
            c.block(dir, &mut b);
            xor_step(&mut b, t);
            r.copy_from_slice(&b[8..]);
            t += 1;
        }
    }
    out[..8].copy_from_slice(&b[..8]);
    Some(out)
}

/// `crypto_128_unwrap_raw`: the plaintext and the recovered IV.
fn unwrap128_raw(c: &BlockCipher, dir: Dir, inp: &[u8]) -> Option<(Vec<u8>, [u8; 8])> {
    // `inlen -= 8` wraps below 8 in C, and the range check then fails.
    let inlen = inp.len().checked_sub(8)?;
    if inlen & 0x7 != 0 || !(16..=WRAP_MAX).contains(&inlen) {
        return None;
    }
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&inp[..8]);
    let mut out = inp[8..].to_vec();
    let mut t = 6 * (inlen >> 3);
    for _ in 0..6 {
        for r in out.as_chunks_mut::<8>().0.iter_mut().rev() {
            xor_step(&mut b, t);
            b[8..].copy_from_slice(r);
            c.block(dir, &mut b);
            r.copy_from_slice(&b[8..]);
            t -= 1;
        }
    }
    let mut got = [0u8; 8];
    got.copy_from_slice(&b[..8]);
    Some((out, got))
}

/// `CRYPTO_128_unwrap`.
pub(super) fn unwrap128(
    c: &BlockCipher,
    dir: Dir,
    iv: Option<&[u8]>,
    inp: &[u8],
) -> Option<Vec<u8>> {
    let (out, got) = unwrap128_raw(c, dir, inp)?;
    (got[..] == iv.unwrap_or(&DEFAULT_IV)[..8]).then_some(out)
}

/// `CRYPTO_128_wrap_pad`.
pub(super) fn wrap128_pad(
    c: &BlockCipher,
    dir: Dir,
    icv: Option<&[u8]>,
    inp: &[u8],
) -> Option<Vec<u8>> {
    let inlen = inp.len();
    if inlen == 0 || inlen >= WRAP_MAX {
        return None;
    }
    let padded_len = inlen.div_ceil(8) * 8;
    let mut aiv = [0u8; 8];
    aiv[..4].copy_from_slice(&icv.unwrap_or(&DEFAULT_AIV)[..4]);
    aiv[4..].copy_from_slice(&u32::try_from(inlen).ok()?.to_be_bytes());
    if padded_len == 8 {
        let mut out = vec![0u8; 16];
        out[..8].copy_from_slice(&aiv);
        out[8..8 + inlen].copy_from_slice(inp);
        c.block(dir, &mut out);
        return Some(out);
    }
    let mut padded = inp.to_vec();
    padded.resize(padded_len, 0);
    wrap128(c, dir, Some(&aiv), &padded)
}

/// `CRYPTO_128_unwrap_pad`.
pub(super) fn unwrap128_pad(
    c: &BlockCipher,
    dir: Dir,
    icv: Option<&[u8]>,
    inp: &[u8],
) -> Option<Vec<u8>> {
    let inlen = inp.len();
    if inlen & 0x7 != 0 || !(16..WRAP_MAX).contains(&inlen) {
        return None;
    }
    let n = inlen / 8 - 1;
    let (mut out, aiv, padded_len) = if inlen == 16 {
        let mut buff = [0u8; 16];
        buff.copy_from_slice(inp);
        c.block(dir, &mut buff);
        let mut aiv = [0u8; 8];
        aiv.copy_from_slice(&buff[..8]);
        (buff[8..].to_vec(), aiv, 8)
    } else {
        let (out, aiv) = unwrap128_raw(c, dir, inp)?;
        (out, aiv, inlen - 8)
    };
    if aiv[..4] != icv.unwrap_or(&DEFAULT_AIV)[..4] {
        return None;
    }
    let ptext_len = usize::try_from(u32::from_be_bytes([aiv[4], aiv[5], aiv[6], aiv[7]])).ok()?;
    if 8 * (n - 1) >= ptext_len || ptext_len > 8 * n {
        return None;
    }
    if out[ptext_len..padded_len].iter().any(|&b| b != 0) {
        return None;
    }
    out.truncate(ptext_len);
    Some(out)
}

// ---------------------------------------------------------------------------
// XTS: xts128.c
// ---------------------------------------------------------------------------

/// The tweak times x in GF(2^128), little-endian as `CRYPTO_xts128_encrypt`
/// keeps it.
fn xts_double(t: [u8; 16]) -> [u8; 16] {
    let v = u128::from_le_bytes(t);
    let res = if v >> 127 == 1 { 0x87 } else { 0 };
    ((v << 1) ^ res).to_le_bytes()
}

fn xor16(a: &mut [u8; 16], b: &[u8; 16]) {
    for (x, y) in a.iter_mut().zip(b) {
        *x ^= y;
    }
}

/// `CRYPTO_xts128_encrypt`: `c1` runs `dir1` on the data, `c2` encrypts
/// the tweak; a partial last block is handled by ciphertext stealing.
pub(super) fn xts128(
    c1: &BlockCipher,
    dir1: Dir,
    c2: &BlockCipher,
    iv: &[u8; 16],
    inp: &[u8],
    enc: bool,
) -> Option<Vec<u8>> {
    let mut len = inp.len();
    if len < 16 {
        return None;
    }
    let mut tweak = *iv;
    c2.encrypt(&mut tweak);
    if !enc && len % 16 != 0 {
        len -= 16;
    }
    let mut out = vec![0u8; inp.len()];
    let mut pos = 0;
    let mut scratch = [0u8; 16];
    while len >= 16 {
        scratch.copy_from_slice(&inp[pos..pos + 16]);
        xor16(&mut scratch, &tweak);
        c1.block(dir1, &mut scratch);
        xor16(&mut scratch, &tweak);
        out[pos..pos + 16].copy_from_slice(&scratch);
        pos += 16;
        len -= 16;
        if len == 0 {
            return Some(out);
        }
        tweak = xts_double(tweak);
    }
    if enc {
        for i in 0..len {
            let c = inp[pos + i];
            out[pos + i] = scratch[i];
            scratch[i] = c;
        }
        xor16(&mut scratch, &tweak);
        c1.block(dir1, &mut scratch);
        xor16(&mut scratch, &tweak);
        out[pos - 16..pos].copy_from_slice(&scratch);
    } else {
        let tweak1 = xts_double(tweak);
        scratch.copy_from_slice(&inp[pos..pos + 16]);
        xor16(&mut scratch, &tweak1);
        c1.block(dir1, &mut scratch);
        xor16(&mut scratch, &tweak1);
        for i in 0..len {
            let c = inp[pos + 16 + i];
            out[pos + 16 + i] = scratch[i];
            scratch[i] = c;
        }
        xor16(&mut scratch, &tweak);
        c1.block(dir1, &mut scratch);
        xor16(&mut scratch, &tweak);
        out[pos..pos + 16].copy_from_slice(&scratch);
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// CBC ciphertext stealing, CS1: cipher_cts.c
// ---------------------------------------------------------------------------

/// `CTS_BLOCK_SIZE`.
const CTS_BLOCK: usize = 16;

/// `ctx->hw->cipher` for CBC: `data` in place, `iv` following the chain.
fn cbc(c: &BlockCipher, enc: bool, iv: &mut [u8], data: &mut [u8]) {
    block_mode(c, Mode::Cbc, enc, iv, data);
}

/// `cts128_cs1_encrypt` (at least one block of input).
pub(super) fn cts128_cs1_encrypt(c: &BlockCipher, iv: &mut [u8], inp: &[u8]) -> Vec<u8> {
    let residue = inp.len() % CTS_BLOCK;
    let len = inp.len() - residue;
    let mut out = inp[..len].to_vec();
    cbc(c, true, iv, &mut out);
    if residue == 0 {
        return out;
    }
    let mut tmp_in = [0u8; CTS_BLOCK];
    tmp_in[..residue].copy_from_slice(&inp[len..]);
    cbc(c, true, iv, &mut tmp_in);
    // The last full block keeps only its first `residue` bytes, followed
    // by the stolen block.
    out.truncate(len - CTS_BLOCK + residue);
    out.extend_from_slice(&tmp_in);
    out
}

/// `cts128_cs1_decrypt` (at least one block of input).
pub(super) fn cts128_cs1_decrypt(c: &BlockCipher, iv: &mut [u8], inp: &[u8]) -> Vec<u8> {
    let residue = inp.len() % CTS_BLOCK;
    if residue == 0 {
        let mut out = inp.to_vec();
        cbc(c, false, iv, &mut out);
        return out;
    }
    let len = inp.len() - CTS_BLOCK - residue;
    let mut out = vec![0u8; inp.len()];
    if len > 0 {
        out[..len].copy_from_slice(&inp[..len]);
        cbc(c, false, iv, &mut out[..len]);
    }
    let inp = &inp[len..];
    let mid_iv = iv.to_vec();
    let mut cn = [0u8; CTS_BLOCK];
    cn.copy_from_slice(&inp[residue..residue + CTS_BLOCK]);
    iv.fill(0);
    let mut pt_last = cn;
    cbc(c, false, iv, &mut pt_last);
    let mut ct_mid = [0u8; CTS_BLOCK];
    ct_mid[..residue].copy_from_slice(&inp[..residue]);
    ct_mid[residue..].copy_from_slice(&pt_last[residue..]);
    let tail = &mut out[len + CTS_BLOCK..];
    for ((o, m), p) in tail.iter_mut().zip(&ct_mid[..residue]).zip(&pt_last) {
        *o = m ^ p;
    }
    iv.copy_from_slice(&mid_iv);
    cbc(c, false, iv, &mut ct_mid);
    out[len..len + CTS_BLOCK].copy_from_slice(&ct_mid);
    iv.copy_from_slice(&cn);
    out
}

// ---------------------------------------------------------------------------
// AES-SIV (RFC 5297): siv128.c over CMAC (cmac.c)
// ---------------------------------------------------------------------------

/// `siv128_dbl` / `make_kn`: doubling in GF(2^128), big-endian.
fn dbl_be(b: [u8; 16]) -> [u8; 16] {
    let v = u128::from_be_bytes(b);
    let res = if v >> 127 == 1 { 0x87 } else { 0 };
    ((v << 1) ^ res).to_be_bytes()
}

/// `CMAC_Init` + `CMAC_Update`s + `CMAC_Final` over `parts`, as one message.
fn cmac(c: &BlockCipher, parts: &[&[u8]]) -> [u8; 16] {
    let mut l = [0u8; 16];
    c.encrypt(&mut l);
    let k1 = dbl_be(l);
    let k2 = dbl_be(k1);
    let msg: Vec<u8> = parts.concat();
    // Every block but the last goes through CBC; the last, complete or
    // padded with 0x80 0..., takes K1 or K2.
    let full_last = !msg.is_empty() && msg.len() % 16 == 0;
    let head = if msg.is_empty() {
        0
    } else {
        (msg.len() - 1) / 16 * 16
    };
    let mut x = [0u8; 16];
    for blk in msg[..head].as_chunks::<16>().0 {
        for (a, b) in x.iter_mut().zip(blk) {
            *a ^= b;
        }
        c.encrypt(&mut x);
    }
    let mut last = [0u8; 16];
    let tail = &msg[head..];
    last[..tail.len()].copy_from_slice(tail);
    let k = if full_last {
        k1
    } else {
        last[tail.len()] = 0x80;
        k2
    };
    for ((a, b), k) in x.iter_mut().zip(&last).zip(&k) {
        *a ^= b ^ k;
    }
    c.encrypt(&mut x);
    x
}

/// `SIV128_CONTEXT`.
#[derive(Debug, Clone)]
pub(super) struct Siv {
    mac: BlockCipher,
    ctr: BlockCipher,
    d: [u8; 16],
    pub(super) tag: [u8; 16],
    /// `final_ret`: 0 once a message went through, -1 before.
    pub(super) final_ret: i32,
    /// `crypto_ok`: one message per key.
    crypto_ok: bool,
}

impl Siv {
    /// `ossl_siv128_init`: CMAC keyed with `mac`, CTR with `ctr`; `tag`
    /// is the context's, which a new key leaves as it was.
    pub(super) fn new(mac: BlockCipher, ctr: BlockCipher, tag: [u8; 16]) -> Siv {
        let d = cmac(&mac, &[&[0u8; 16]]);
        Siv {
            mac,
            ctr,
            d,
            tag,
            final_ret: -1,
            crypto_ok: true,
        }
    }

    /// `ossl_siv128_aad`: one associated-data component.
    pub(super) fn aad(&mut self, aad: &[u8]) {
        self.d = dbl_be(self.d);
        let m = cmac(&self.mac, &[aad]);
        for (a, b) in self.d.iter_mut().zip(&m) {
            *a ^= b;
        }
    }

    /// `siv128_do_s2v_p`: the last component of S2V, the plaintext.
    fn s2v_p(&mut self, inp: &[u8]) -> [u8; 16] {
        if inp.len() >= 16 {
            let (head, last) = inp.split_at(inp.len() - 16);
            let mut t = [0u8; 16];
            for ((a, b), d) in t.iter_mut().zip(last).zip(&self.d) {
                *a = b ^ d;
            }
            cmac(&self.mac, &[head, &t])
        } else {
            let mut t = [0u8; 16];
            t[..inp.len()].copy_from_slice(inp);
            t[inp.len()] = 0x80;
            self.d = dbl_be(self.d);
            for (a, d) in t.iter_mut().zip(&self.d) {
                *a ^= d;
            }
            cmac(&self.mac, &[&t])
        }
    }

    /// `siv128_do_encrypt`: AES-CTR from the synthetic IV, with bits 31
    /// and 63 cleared.
    fn ctr_xor(&self, q: [u8; 16], data: &mut [u8]) {
        let mut iv = q;
        iv[8] &= 0x7f;
        iv[12] &= 0x7f;
        stream_mode(&self.ctr, Mode::Ctr, true, &mut iv, data);
    }

    /// `ossl_siv128_encrypt`.
    pub(super) fn encrypt(&mut self, inp: &[u8]) -> Option<Vec<u8>> {
        if !self.crypto_ok {
            return None;
        }
        self.crypto_ok = false;
        let q = self.s2v_p(inp);
        self.tag = q;
        let mut out = inp.to_vec();
        self.ctr_xor(q, &mut out);
        self.final_ret = 0;
        Some(out)
    }

    /// `ossl_siv128_decrypt`.
    pub(super) fn decrypt(&mut self, inp: &[u8]) -> Option<Vec<u8>> {
        if !self.crypto_ok {
            return None;
        }
        self.crypto_ok = false;
        let mut out = inp.to_vec();
        self.ctr_xor(self.tag, &mut out);
        let t = self.s2v_p(&out);
        if t != self.tag {
            return None;
        }
        self.final_ret = 0;
        Some(out)
    }
}

// ---------------------------------------------------------------------------
// OCB (RFC 7253): ocb128.c
// ---------------------------------------------------------------------------

/// `ocb_block_lshift` by `shift` bits (0..8) of a 16-byte window.
fn ocb_lshift(inp: &[u8], shift: u32) -> [u8; 16] {
    let mut out = [0u8; 16];
    let mut carry = 0u8;
    for i in (0..16).rev() {
        let carry_next = inp[i].checked_shr(8 - shift).unwrap_or(0);
        out[i] = (inp[i] << shift) | carry;
        carry = carry_next;
    }
    out
}

fn xor_into(a: &mut [u8; 16], b: &[u8; 16]) {
    for (x, y) in a.iter_mut().zip(b) {
        *x ^= y;
    }
}

/// `OCB128_CONTEXT`.
#[derive(Debug, Clone)]
pub(super) struct Ocb {
    c: BlockCipher,
    l_star: [u8; 16],
    l_dollar: [u8; 16],
    l: Vec<[u8; 16]>,
    blocks_hashed: u64,
    blocks_processed: u64,
    offset_aad: [u8; 16],
    sum: [u8; 16],
    offset: [u8; 16],
    checksum: [u8; 16],
}

impl Ocb {
    /// `CRYPTO_ocb128_init`.
    pub(super) fn new(c: BlockCipher) -> Ocb {
        let mut l_star = [0u8; 16];
        c.encrypt(&mut l_star);
        let l_dollar = dbl_be(l_star);
        let mut l = vec![dbl_be(l_dollar)];
        for i in 0..4 {
            l.push(dbl_be(l[i]));
        }
        Ocb {
            c,
            l_star,
            l_dollar,
            l,
            blocks_hashed: 0,
            blocks_processed: 0,
            offset_aad: [0; 16],
            sum: [0; 16],
            offset: [0; 16],
            checksum: [0; 16],
        }
    }

    /// `ocb_lookup_l`: `L_idx`, doubling as far as needed.
    fn lookup_l(&mut self, idx: usize) -> [u8; 16] {
        while self.l.len() <= idx {
            let last = self.l[self.l.len() - 1];
            self.l.push(dbl_be(last));
        }
        self.l[idx]
    }

    /// `L_{ntz(i)}` for block number `i` (from 1).
    fn l_for(&mut self, i: u64) -> [u8; 16] {
        self.lookup_l(i.trailing_zeros() as usize)
    }

    /// `CRYPTO_ocb128_setiv`.
    pub(super) fn setiv(&mut self, iv: &[u8], taglen: usize) -> bool {
        let len = iv.len();
        if !(1..=15).contains(&len) || !(1..=16).contains(&taglen) {
            return false;
        }
        self.blocks_hashed = 0;
        self.blocks_processed = 0;
        self.offset_aad = [0; 16];
        self.sum = [0; 16];
        self.checksum = [0; 16];
        let mut nonce = [0u8; 16];
        // ((taglen * 8) % 128) << 1, at most 254.
        nonce[0] = u8::try_from(((taglen * 8) % 128) << 1).unwrap_or(0);
        nonce[16 - len..].copy_from_slice(iv);
        nonce[15 - len] |= 1;
        let mut ktop = nonce;
        ktop[15] &= 0xc0;
        self.c.encrypt(&mut ktop);
        let mut stretch = [0u8; 24];
        stretch[..16].copy_from_slice(&ktop);
        for i in 0..8 {
            stretch[16 + i] = ktop[i] ^ ktop[i + 1];
        }
        let bottom = usize::from(nonce[15] & 0x3f);
        let shift = u32::from(nonce[15] & 0x07);
        let base = bottom / 8;
        self.offset = ocb_lshift(&stretch[base..base + 16], shift);
        let mask = 0xffu8.checked_shl(8 - shift).unwrap_or(0);
        self.offset[15] |= (stretch[base + 16] & mask)
            .checked_shr(8 - shift)
            .unwrap_or(0);
        true
    }

    /// `CRYPTO_ocb128_aad`.
    pub(super) fn aad(&mut self, aad: &[u8]) {
        let (blocks, rest) = aad.as_chunks::<16>();
        for blk in blocks {
            self.blocks_hashed += 1;
            let l = self.l_for(self.blocks_hashed);
            xor_into(&mut self.offset_aad, &l);
            let mut tmp = *blk;
            xor_into(&mut tmp, &self.offset_aad);
            self.c.encrypt(&mut tmp);
            xor_into(&mut self.sum, &tmp);
        }
        if !rest.is_empty() {
            xor_into(&mut self.offset_aad, &self.l_star);
            let mut tmp = [0u8; 16];
            tmp[..rest.len()].copy_from_slice(rest);
            tmp[rest.len()] = 0x80;
            xor_into(&mut tmp, &self.offset_aad);
            self.c.encrypt(&mut tmp);
            xor_into(&mut self.sum, &tmp);
        }
    }

    /// `CRYPTO_ocb128_encrypt` / `CRYPTO_ocb128_decrypt`.
    pub(super) fn cipher(&mut self, enc: bool, inp: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(inp.len());
        let (blocks, rest) = inp.as_chunks::<16>();
        for blk in blocks {
            self.blocks_processed += 1;
            let l = self.l_for(self.blocks_processed);
            xor_into(&mut self.offset, &l);
            let mut tmp = *blk;
            if enc {
                xor_into(&mut self.checksum, &tmp);
            }
            xor_into(&mut tmp, &self.offset);
            if enc {
                self.c.encrypt(&mut tmp);
            } else {
                self.c.decrypt(&mut tmp);
            }
            xor_into(&mut tmp, &self.offset);
            if !enc {
                xor_into(&mut self.checksum, &tmp);
            }
            out.extend_from_slice(&tmp);
        }
        if !rest.is_empty() {
            xor_into(&mut self.offset, &self.l_star);
            let mut pad = self.offset;
            self.c.encrypt(&mut pad);
            let start = out.len();
            out.extend(rest.iter().zip(&pad).map(|(a, b)| a ^ b));
            let plain = if enc { rest } else { &out[start..] };
            let mut p = [0u8; 16];
            p[..plain.len()].copy_from_slice(plain);
            p[plain.len()] = 0x80;
            xor_into(&mut self.checksum, &p);
        }
        out
    }

    /// `ocb_finish`: the full tag (the caller takes `len` bytes), or
    /// `None` for a length outside 1..=16.
    pub(super) fn tag(&self, len: usize) -> Option<[u8; 16]> {
        if !(1..=16).contains(&len) {
            return None;
        }
        let mut tmp = self.checksum;
        xor_into(&mut tmp, &self.offset);
        xor_into(&mut tmp, &self.l_dollar);
        self.c.encrypt(&mut tmp);
        xor_into(&mut tmp, &self.sum);
        Some(tmp)
    }
}
