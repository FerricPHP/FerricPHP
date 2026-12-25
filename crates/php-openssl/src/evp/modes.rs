// Derived from OpenSSL 3.0.13 crypto/modes/cbc128.c, cfb128.c, ofb128.c,
// ctr128.c and gcm128.c, and crypto/des/cfb_enc.c.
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
        Mode::Ecb | Mode::Cbc | Mode::Gcm => {}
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
