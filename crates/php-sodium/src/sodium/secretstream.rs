// Derived from libsodium 1.0.18
//   src/libsodium/crypto_secretstream/xchacha20poly1305/secretstream_xchacha20poly1305.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! `crypto_secretstream_xchacha20poly1305` over its 52-byte state, the
//! layout PHP exposes as a string: `k[32]`, `nonce[12]` (a 4-byte counter
//! then the 8-byte inner nonce), `_pad[8]`.

use super::{chacha20, poly1305, utils};

pub const STATEBYTES: usize = 52;
pub const ABYTES: usize = 17;
pub const HEADERBYTES: usize = 24;
pub const TAG_REKEY: u8 = 0x02;

type State = [u8; STATEBYTES];

fn key(st: &State) -> [u8; 32] {
    let mut k = [0u8; 32];
    k.copy_from_slice(&st[..32]);
    k
}

fn nonce(st: &State) -> [u8; 12] {
    let mut n = [0u8; 12];
    n.copy_from_slice(&st[32..44]);
    n
}

/// `_crypto_secretstream_xchacha20poly1305_counter_reset()`.
fn counter_reset(st: &mut State) {
    st[32..36].copy_from_slice(&[1, 0, 0, 0]);
}

/// `crypto_secretstream_xchacha20poly1305_init_pull()` (and, with a
/// random `header`, `_init_push()`).
pub fn init(st: &mut State, header: &[u8; HEADERBYTES], k: &[u8; 32]) {
    let mut n16 = [0u8; 16];
    n16.copy_from_slice(&header[..16]);
    st[..32].copy_from_slice(&chacha20::hchacha20(&n16, k));
    counter_reset(st);
    st[36..44].copy_from_slice(&header[16..]);
    st[44..].fill(0);
}

/// `crypto_secretstream_xchacha20poly1305_rekey()`.
pub fn rekey(st: &mut State) {
    let mut buf = [0u8; 40];
    buf[..32].copy_from_slice(&st[..32]);
    buf[32..].copy_from_slice(&st[36..44]);
    chacha20::ietf_xor_ic(&mut buf, &nonce(st), 0, &key(st));
    st[..32].copy_from_slice(&buf[..32]);
    st[36..44].copy_from_slice(&buf[32..]);
    counter_reset(st);
}

/// The Poly1305 tag over ad, the 64-byte tag block and the ciphertext,
/// with libsodium's padding after the ciphertext (`(0x10 - 64 + mlen) &
/// 0xf` bytes).
fn mac(st: &State, ad: &[u8], block: &[u8; 64], c: &[u8]) -> [u8; 16] {
    const PAD0: [u8; 16] = [0; 16];
    let mut polykey = [0u8; 32];
    chacha20::ietf_stream(&mut polykey, &nonce(st), &key(st));
    let mut p = poly1305::State::new(&polykey);
    p.update(ad);
    p.update(&PAD0[..(0x10 - (ad.len() & 0xf)) & 0xf]);
    p.update(block);
    p.update(c);
    p.update(&PAD0[..(0x10usize.wrapping_sub(64).wrapping_add(c.len())) & 0xf]);
    p.update(&(ad.len() as u64).to_le_bytes());
    p.update(&(64 + c.len() as u64).to_le_bytes());
    p.finish()
}

/// The state update after a message: the inner nonce absorbs the tag,
/// the counter steps, and a rekey follows a `REKEY` tag or a wrapped
/// counter.
fn advance(st: &mut State, mac: &[u8; 16], tag: u8) {
    for i in 0..8 {
        st[36 + i] ^= mac[i];
    }
    utils::increment(&mut st[32..36]);
    if tag & TAG_REKEY != 0 || utils::is_zero(&st[32..36]) != 0 {
        rekey(st);
    }
}

/// `crypto_secretstream_xchacha20poly1305_push()`: tag byte ‖ ciphertext ‖ MAC.
pub fn push(st: &mut State, m: &[u8], ad: &[u8], tag: u8) -> Vec<u8> {
    let n = nonce(st);
    let k = key(st);
    let mut block = [0u8; 64];
    block[0] = tag;
    chacha20::ietf_xor_ic(&mut block, &n, 1, &k);
    let mut out = vec![0u8; ABYTES + m.len()];
    out[0] = block[0];
    let (c, tail) = out[1..].split_at_mut(m.len());
    chacha20::ietf_xor_ic_into(m, c, &n, 2, &k);
    let tagmac = mac(st, ad, &block, c);
    tail.copy_from_slice(&tagmac);
    advance(st, &tagmac, tag);
    out
}

/// `crypto_secretstream_xchacha20poly1305_pull()`: (message, tag), or
/// `None` when the input is short or does not verify.
pub fn pull(st: &mut State, input: &[u8], ad: &[u8]) -> Option<(Vec<u8>, u8)> {
    let mlen = input.len().checked_sub(ABYTES)?;
    let n = nonce(st);
    let k = key(st);
    let mut block = [0u8; 64];
    block[0] = input[0];
    chacha20::ietf_xor_ic(&mut block, &n, 1, &k);
    let tag = block[0];
    block[0] = input[0];
    let c = &input[1..=mlen];
    let computed = mac(st, ad, &block, c);
    if utils::memcmp(&computed, &input[1 + mlen..]) != 0 {
        return None;
    }
    let mut m = vec![0u8; mlen];
    chacha20::ietf_xor_ic_into(c, &mut m, &n, 2, &k);
    advance(st, &computed, tag);
    Some((m, tag))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_pull() {
        let k = [4u8; 32];
        let header = [5u8; 24];
        let mut a = [0u8; STATEBYTES];
        let mut b = [0u8; STATEBYTES];
        init(&mut a, &header, &k);
        init(&mut b, &header, &k);
        for (i, msg) in [&b"one"[..], b"", &[7u8; 100]].iter().enumerate() {
            let tag = if i == 1 { TAG_REKEY } else { 0 };
            let c = push(&mut a, msg, b"ad", tag);
            assert_eq!(c.len(), msg.len() + ABYTES);
            let (m, t) = pull(&mut b, &c, b"ad").unwrap();
            assert_eq!((m.as_slice(), t), (*msg, tag));
        }
        assert_eq!(a, b);
        let c = push(&mut a, b"x", b"", 0);
        assert!(pull(&mut b, &c, b"other").is_none());
    }
}
