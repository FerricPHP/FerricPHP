// Derived from libsodium 1.0.18 src/libsodium/sodium/utils.c, src/libsodium/sodium/codecs.c
//   and src/libsodium/crypto_verify/sodium/verify.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! The helpers of `utils.c` and `codecs.c` (constant-time comparison,
//! big-endian-free little-endian arithmetic, hex and base64 codecs,
//! ISO/IEC 7816-4 padding) and `crypto_verify_{16,32,64}`.
//!
//! The constant-time shapes of the C code are kept: their results, not
//! their timing, are what PHP observes, but nothing here should become
//! data-dependent where libsodium is not.

/// `sodium_memcmp()`: 0 when the two buffers are equal, -1 otherwise.
/// Uses `black_box` barriers so LLVM cannot short-circuit or branch on secret bytes.
pub fn memcmp(b1: &[u8], b2: &[u8]) -> i32 {
    let mut d: u32 = 0;
    for (x, y) in b1.iter().zip(b2) {
        d |= core::hint::black_box(u32::from(x ^ y));
    }
    let d = core::hint::black_box(d);
    (1 & (d.wrapping_sub(1) >> 8)) as i32 - 1
}

/// `sodium_compare()`: -1, 0 or 1 comparing two little-endian numbers.
/// Uses `black_box` barriers so LLVM cannot turn mask arithmetic into branches.
pub fn compare(b1: &[u8], b2: &[u8]) -> i32 {
    let mut gt: u32 = 0;
    let mut eq: u32 = 1;
    let mut i = b1.len().min(b2.len());
    while i != 0 {
        i -= 1;
        let x1 = core::hint::black_box(u32::from(b1[i]));
        let x2 = core::hint::black_box(u32::from(b2[i]));
        gt |= ((x2.wrapping_sub(x1) & 0xffff) >> 8) & eq;
        eq &= (((x2 ^ x1).wrapping_sub(1)) & 0xffff) >> 8;
    }
    let gt = core::hint::black_box(gt);
    let eq = core::hint::black_box(eq);
    (gt + gt + eq) as i32 - 1
}

/// `sodium_is_zero()`: 1 when every byte is zero.
pub fn is_zero(n: &[u8]) -> i32 {
    let mut d: u32 = 0;
    for &b in n {
        d |= core::hint::black_box(u32::from(b));
    }
    let d = core::hint::black_box(d);
    (1 & (d.wrapping_sub(1) >> 8)) as i32
}

/// `sodium_increment()`: adds 1 to a little-endian number, wrapping.
pub fn increment(n: &mut [u8]) {
    let mut c: u16 = 1;
    for b in n {
        c += u16::from(*b);
        *b = c as u8;
        c >>= 8;
    }
}

/// `sodium_add()`: `a += b` over `a.len()` little-endian bytes, wrapping.
pub fn add(a: &mut [u8], b: &[u8]) {
    let mut c: u16 = 0;
    for (x, &y) in a.iter_mut().zip(b) {
        c += u16::from(*x) + u16::from(y);
        *x = c as u8;
        c >>= 8;
    }
}

/// `sodium_sub()`: `a -= b` over `a.len()` little-endian bytes, wrapping.
pub fn sub(a: &mut [u8], b: &[u8]) {
    let mut c: u16 = 0;
    for (x, &y) in a.iter_mut().zip(b) {
        c = u16::from(*x).wrapping_sub(u16::from(y)).wrapping_sub(c);
        *x = c as u8;
        c = (c >> 8) & 1;
    }
}

/// `crypto_verify_n()`: 0 when the buffers are equal, -1 otherwise.
pub fn verify(x: &[u8], y: &[u8]) -> i32 {
    let mut d: u16 = 0;
    for (a, b) in x.iter().zip(y) {
        d |= core::hint::black_box(u16::from(a ^ b));
    }
    let d = core::hint::black_box(d);
    i32::from(1 & (d.wrapping_sub(1) >> 8)) - 1
}

/// `sodium_bin2hex()`, without the terminating NUL.
pub fn bin2hex(bin: &[u8]) -> Vec<u8> {
    let mut hex = Vec::with_capacity(bin.len() * 2);
    for &byte in bin {
        let c = u32::from(byte & 0xf);
        let b = u32::from(byte >> 4);
        let x = u32::from((87u32 + c + ((c.wrapping_sub(10) >> 8) & !0x26u32)) as u8) << 8
            | u32::from((87u32 + b + ((b.wrapping_sub(10) >> 8) & !0x26u32)) as u8);
        hex.push(x as u8);
        hex.push((x >> 8) as u8);
    }
    hex
}

/// `strchr(ignore, c) != NULL`: the terminating NUL always matches.
fn ignored(ignore: Option<&[u8]>, c: u8) -> bool {
    ignore.is_some_and(|ig| c == 0 || ig.contains(&c))
}

/// The result of [`hex2bin`] and [`base642bin`]: the C function's return
/// code, the decoded bytes (empty on failure), and where parsing stopped.
#[derive(Debug)]
pub struct Decoded {
    /// 0 or -1.
    pub ret: i32,
    /// The decoded bytes (`bin_len` of them).
    pub bin: Vec<u8>,
    /// The offset of `*hex_end` / `*b64_end`.
    pub end: usize,
}

/// `sodium_hex2bin()` with `hex_end` requested.  `ignore` is the C string
/// (without its NUL) or `None` for NULL.
pub fn hex2bin(bin_maxlen: usize, hex: &[u8], ignore: Option<&[u8]>) -> Decoded {
    let mut bin = Vec::new();
    let mut hex_pos = 0usize;
    let mut ret = 0;
    let mut c_acc: u8 = 0;
    let mut state: u8 = 0;
    while hex_pos < hex.len() {
        let c = hex[hex_pos];
        let c_num = c ^ 0x30;
        let c_num0 = (u32::from(c_num).wrapping_sub(10) >> 8) as u8;
        let c_alpha = (c & !32u8).wrapping_sub(55);
        let c_alpha0 = ((u32::from(c_alpha).wrapping_sub(10) ^ u32::from(c_alpha).wrapping_sub(16))
            >> 8) as u8;
        if (c_num0 | c_alpha0) == 0 {
            if state == 0 && ignored(ignore, c) {
                hex_pos += 1;
                continue;
            }
            break;
        }
        let c_val = (c_num0 & c_num) | (c_alpha0 & c_alpha);
        if bin.len() >= bin_maxlen {
            ret = -1;
            break;
        }
        if state == 0 {
            c_acc = c_val.wrapping_mul(16);
        } else {
            bin.push(c_acc | c_val);
        }
        state = !state;
        hex_pos += 1;
    }
    if state != 0 {
        hex_pos -= 1;
        ret = -1;
    }
    if ret != 0 {
        bin.clear();
    }
    Decoded {
        ret,
        bin,
        end: hex_pos,
    }
}

const VARIANT_NO_PADDING_MASK: u32 = 0x2;
const VARIANT_URLSAFE_MASK: u32 = 0x4;

/// `sodium_base64_check_variant()`: whether `variant` is one of the four.
pub fn base64_variant_ok(variant: i32) -> bool {
    (variant as u32 & !0x6) == 0x1
}

/// `sodium_base64_ENCODED_LEN()`, including the terminating NUL.
pub fn base64_encoded_len(bin_len: usize, variant: i32) -> usize {
    let v = variant as u32;
    let full = (bin_len / 3) * 4;
    let rem = bin_len - (bin_len / 3) * 3;
    let tail = (rem | (rem >> 1)) & 1;
    // `~(((VARIANT & 2U) >> 1) - 1U)`: all ones without padding, else 0.
    let mask = !(((v & 2) >> 1).wrapping_sub(1)) as usize;
    full + tail * (4 - (mask & (3 - rem))) + 1
}

/// `b64_byte_to_char()` / `b64_byte_to_urlsafe_char()`.
fn b64_byte_to_char(x: u32, urlsafe: bool) -> u8 {
    let (c62, c63) = if urlsafe { (b'-', b'_') } else { (b'+', b'/') };
    if x < 26 {
        x as u8 + b'A'
    } else if x < 52 {
        (x - 26) as u8 + b'a'
    } else if x < 62 {
        (x - 52) as u8 + b'0'
    } else if x == 62 {
        c62
    } else {
        c63
    }
}

/// `b64_char_to_byte()` / `b64_urlsafe_char_to_byte()`: 0..63, or 0xFF.
fn b64_char_to_byte(c: u8, urlsafe: bool) -> u32 {
    let (c62, c63) = if urlsafe { (b'-', b'_') } else { (b'+', b'/') };
    match c {
        b'A'..=b'Z' => u32::from(c - b'A'),
        b'a'..=b'z' => u32::from(c - b'a') + 26,
        b'0'..=b'9' => u32::from(c - b'0') + 52,
        _ if c == c62 => 62,
        _ if c == c63 => 63,
        _ => 0xFF,
    }
}

/// `sodium_bin2base64()`, without the terminating NUL.  The variant must
/// have been checked with [`base64_variant_ok`].
pub fn bin2base64(bin: &[u8], variant: i32) -> Vec<u8> {
    let v = variant as u32;
    let urlsafe = v & VARIANT_URLSAFE_MASK != 0;
    let nibbles = bin.len() / 3;
    let remainder = bin.len() - 3 * nibbles;
    let mut b64_len = nibbles * 4;
    if remainder != 0 {
        if v & VARIANT_NO_PADDING_MASK == 0 {
            b64_len += 4;
        } else {
            b64_len += 2 + (remainder >> 1);
        }
    }
    let mut out = Vec::with_capacity(b64_len);
    let mut acc: u32 = 0;
    let mut acc_len = 0u32;
    for &b in bin {
        acc = (acc << 8) + u32::from(b);
        acc_len += 8;
        while acc_len >= 6 {
            acc_len -= 6;
            out.push(b64_byte_to_char((acc >> acc_len) & 0x3F, urlsafe));
        }
    }
    if acc_len > 0 {
        out.push(b64_byte_to_char((acc << (6 - acc_len)) & 0x3F, urlsafe));
    }
    while out.len() < b64_len {
        out.push(b'=');
    }
    out
}

/// `_sodium_base642bin_skip_padding()`.
fn skip_padding(b64: &[u8], pos: &mut usize, ignore: Option<&[u8]>, mut padding_len: u32) -> i32 {
    while padding_len > 0 {
        if *pos >= b64.len() {
            return -1;
        }
        let c = b64[*pos];
        if c == b'=' {
            padding_len -= 1;
        } else if !ignored(ignore, c) {
            return -1;
        }
        *pos += 1;
    }
    0
}

/// `sodium_base642bin()` with `b64_end` requested.  The variant must have
/// been checked with [`base64_variant_ok`].
pub fn base642bin(bin_maxlen: usize, b64: &[u8], ignore: Option<&[u8]>, variant: i32) -> Decoded {
    let v = variant as u32;
    let urlsafe = v & VARIANT_URLSAFE_MASK != 0;
    let mut bin = Vec::new();
    let mut acc: u32 = 0;
    let mut acc_len = 0u32;
    let mut pos = 0usize;
    let mut ret = 0;
    while pos < b64.len() {
        let c = b64[pos];
        let d = b64_char_to_byte(c, urlsafe);
        if d == 0xFF {
            if ignored(ignore, c) {
                pos += 1;
                continue;
            }
            break;
        }
        acc = (acc << 6).wrapping_add(d);
        acc_len += 6;
        if acc_len >= 8 {
            acc_len -= 8;
            if bin.len() >= bin_maxlen {
                ret = -1;
                break;
            }
            bin.push(((acc >> acc_len) & 0xFF) as u8);
        }
        pos += 1;
    }
    if acc_len > 4 || (acc & ((1u32 << acc_len) - 1)) != 0 {
        ret = -1;
    } else if ret == 0 && v & VARIANT_NO_PADDING_MASK == 0 {
        ret = skip_padding(b64, &mut pos, ignore, acc_len / 2);
    }
    if ret != 0 {
        bin.clear();
    } else if ignore.is_some() {
        while pos < b64.len() && ignored(ignore, b64[pos]) {
            pos += 1;
        }
    }
    Decoded { ret, bin, end: pos }
}

/// `sodium_pad()` over `buf`, whose first `unpadded_buflen` bytes are the
/// data and whose length is `max_buflen`.  Returns the padded length, or
/// `None` where C returns -1 (`sodium_misuse()` cannot be reached from
/// PHP, which bounds the sizes first).
pub fn pad(buf: &mut [u8], unpadded_buflen: usize, blocksize: usize) -> Option<usize> {
    let max_buflen = buf.len();
    if blocksize == 0 {
        return None;
    }
    let mut xpadlen = blocksize - 1;
    if blocksize.is_power_of_two() {
        xpadlen -= unpadded_buflen & (blocksize - 1);
    } else {
        xpadlen -= unpadded_buflen % blocksize;
    }
    if usize::MAX - unpadded_buflen <= xpadlen {
        return None;
    }
    let xpadded_len = unpadded_buflen + xpadlen;
    if xpadded_len >= max_buflen {
        return None;
    }
    let mut mask: u8 = 0;
    for i in 0..blocksize {
        let barrier_mask = ((i ^ xpadlen).wrapping_sub(1) >> ((usize::BITS) - 8)) as u8;
        let t = &mut buf[xpadded_len - i];
        *t = (*t & mask) | (0x80 & barrier_mask);
        mask |= barrier_mask;
    }
    Some(xpadded_len + 1)
}

/// `sodium_unpad()`: the unpadded length, or `None` where C returns -1.
pub fn unpad(buf: &[u8], blocksize: usize) -> Option<usize> {
    let padded_buflen = buf.len();
    if padded_buflen < blocksize || blocksize == 0 {
        return None;
    }
    let tail = padded_buflen - 1;
    let mut acc: u8 = 0;
    let mut valid: u8 = 0;
    let mut pad_len: usize = 0;
    for i in 0..blocksize {
        let c = buf[tail - i];
        let is_barrier = ((usize::from(acc).wrapping_sub(1)
            & pad_len.wrapping_sub(1)
            & usize::from(c ^ 0x80).wrapping_sub(1))
            >> 8)
            & 1;
        acc |= c;
        pad_len |= i & 1usize.wrapping_add(!is_barrier);
        valid |= is_barrier as u8;
    }
    if valid == 0 {
        return None;
    }
    Some(padded_buflen - 1 - pad_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic() {
        let mut n = [0xff, 0xff, 0x01];
        increment(&mut n);
        assert_eq!(n, [0, 0, 2]);
        let mut a = [0xff, 0x01];
        add(&mut a, &[0x02, 0xff]);
        assert_eq!(a, [0x01, 0x01]);
        let mut s = [0x00, 0x01];
        sub(&mut s, &[0x01, 0x00]);
        assert_eq!(s, [0xff, 0x00]);
        assert_eq!(compare(&[1, 2], &[1, 2]), 0);
        assert_eq!(compare(&[2, 1], &[1, 2]), -1);
        assert_eq!(compare(&[1, 3], &[1, 2]), 1);
        assert_eq!(memcmp(b"ab", b"ab"), 0);
        assert_eq!(memcmp(b"ab", b"ac"), -1);
        assert_eq!(is_zero(&[0, 0]), 1);
        assert_eq!(is_zero(&[0, 1]), 0);
    }

    #[test]
    fn codecs() {
        assert_eq!(bin2hex(b"\x00\xab\xff"), b"00abff");
        let d = hex2bin(10, b"00:AB ff", Some(b": "));
        assert_eq!(
            (d.ret, d.bin.as_slice(), d.end),
            (0, &[0, 0xab, 0xff][..], 8)
        );
        let d = hex2bin(10, b"0g", None);
        assert_eq!((d.ret, d.end), (-1, 0));
        for v in [1, 3, 5, 7] {
            let e = bin2base64(b"hello", v);
            assert_eq!(e.len() + 1, base64_encoded_len(5, v));
            let d = base642bin(5, &e, None, v);
            assert_eq!((d.ret, d.bin.as_slice()), (0, &b"hello"[..]));
        }
        assert_eq!(bin2base64(b"hello", 1), b"aGVsbG8=");
        assert_eq!(bin2base64(b"\xfb\xff", 5), b"-_8=");
    }

    #[test]
    fn padding() {
        let mut buf = vec![0u8; 16];
        buf[..3].copy_from_slice(b"abc");
        let n = pad(&mut buf, 3, 4).unwrap();
        assert_eq!(&buf[..n], b"abc\x80");
        assert_eq!(unpad(&buf[..n], 4), Some(3));
        assert_eq!(unpad(b"abcd", 4), None);
    }
}
