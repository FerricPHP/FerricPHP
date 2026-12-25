// Derived from OpenSSL 3.0.13 crypto/pem/pem_lib.c and crypto/evp/encode.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! PEM framing as libcrypto reads and writes it: `PEM_read_bio_ex`
//! (`get_name`, `get_header_and_data`, `sanitize_line` and the base64
//! decoder of `EVP_DecodeUpdate`/`EVP_DecodeFinal`), `PEM_write_bio` (64
//! base64 characters a line), and the `Proc-Type`/`DEK-Info` header of the
//! traditional encrypted PEM (`PEM_get_EVP_CIPHER_INFO`, `PEM_do_header`).

use super::err::{self, lib};

/// `PEM_R_*`.
pub mod reason {
    pub const BAD_BASE64_DECODE: u32 = 100;
    pub const BAD_DECRYPT: u32 = 101;
    pub const BAD_END_LINE: u32 = 102;
    pub const BAD_IV_CHARS: u32 = 103;
    pub const BAD_PASSWORD_READ: u32 = 104;
    pub const NOT_DEK_INFO: u32 = 105;
    pub const NOT_ENCRYPTED: u32 = 106;
    pub const NOT_PROC_TYPE: u32 = 107;
    pub const NO_START_LINE: u32 = 108;
    pub const SHORT_HEADER: u32 = 112;
    pub const UNSUPPORTED_ENCRYPTION: u32 = 114;
    pub const MISSING_DEK_IV: u32 = 129;
    pub const UNEXPECTED_DEK_IV: u32 = 130;
}

fn pem_err(r: u32) {
    err::raise(lib::PEM, r);
}

/// One PEM block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// The label between `-----BEGIN ` and `-----`.
    pub name: String,
    /// The header lines (each ending in `\n`), empty when there are none.
    pub header: Vec<u8>,
    /// The decoded body.
    pub data: Vec<u8>,
}

/// A line reader with `BIO_gets` semantics on a memory BIO: at most
/// `size - 1` bytes a call, up to and including a newline.
#[derive(Debug, Clone)]
pub struct Lines<'a> {
    data: &'a [u8],
}

const LINESIZE: usize = 255;

impl<'a> Lines<'a> {
    /// Lines of `data`.
    pub fn new(data: &'a [u8]) -> Self {
        Lines { data }
    }

    /// What has not been read yet.
    pub fn rest(&self) -> &'a [u8] {
        self.data
    }

    fn gets(&mut self) -> Option<Vec<u8>> {
        if self.data.is_empty() {
            return None;
        }
        let max = LINESIZE - 1;
        let n = match self.data.iter().take(max).position(|&b| b == b'\n') {
            Some(i) => i + 1,
            None => self.data.len().min(max),
        };
        let line = self.data[..n].to_vec();
        self.data = &self.data[n..];
        Some(line)
    }
}

fn is_cntrl(b: u8) -> bool {
    b < 0x20 || b == 0x7f
}

fn is_base64(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'='
}

/// `sanitize_line` with the default flags (or `only_b64`).
fn sanitize_line(line: &mut Vec<u8>, only_b64: bool, first_call: bool) {
    if first_call && line.len() > 3 && line[..3] == [0xEF, 0xBB, 0xBF] {
        line.drain(..3);
    }
    let mut len = 0;
    if only_b64 {
        while len < line.len() {
            let c = line[len];
            if !is_base64(c) || c == b'\n' || c == b'\r' {
                break;
            }
            len += 1;
        }
    } else {
        while len < line.len() {
            let c = line[len];
            if c == b'\n' || c == b'\r' {
                break;
            }
            if is_cntrl(c) {
                line[len] = b' ';
            }
            len += 1;
        }
    }
    line.truncate(len);
    line.push(b'\n');
}

const BEGIN: &[u8] = b"-----BEGIN ";
const END: &[u8] = b"-----END ";
const TAIL: &[u8] = b"-----\n";

/// `get_name`: skips lines until a `-----BEGIN <name>-----` line.
fn get_name(lines: &mut Lines<'_>) -> Option<String> {
    let mut first = true;
    loop {
        let Some(mut line) = lines.gets() else {
            pem_err(reason::NO_START_LINE);
            return None;
        };
        sanitize_line(&mut line, false, first);
        first = false;
        if line.starts_with(BEGIN) && line.len() >= TAIL.len() && line.ends_with(TAIL) {
            let name = &line[BEGIN.len()..line.len() - TAIL.len()];
            // C copies up to the first NUL.
            let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            return Some(String::from_utf8_lossy(&name[..end]).into_owned());
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum HeaderStatus {
    Maybe,
    In,
    Post,
}

/// `get_header_and_data`: `(header, base64 text)`.
fn get_header_and_data(lines: &mut Lines<'_>, name: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut header = Vec::new();
    let mut data = Vec::new();
    let mut into_data = false;
    let mut got = HeaderStatus::Maybe;
    let mut end = false;
    let mut partial = false;
    loop {
        let Some(mut line) = lines.gets() else {
            pem_err(reason::BAD_END_LINE);
            return None;
        };
        let len = line.len();
        let prev_partial = partial;
        partial = len == LINESIZE - 1 && line[LINESIZE - 2] != b'\n';
        if got == HeaderStatus::Maybe && line.contains(&b':') {
            got = HeaderStatus::In;
        }
        let only_b64 = !(line.starts_with(END) || got == HeaderStatus::In);
        // The default flags never set PEM_FLAG_ONLY_B64.
        let _ = only_b64;
        sanitize_line(&mut line, false, false);
        if line[0] == b'\n' {
            if !prev_partial {
                if got == HeaderStatus::Post {
                    pem_err(reason::BAD_END_LINE);
                    return None;
                }
                got = HeaderStatus::Post;
                into_data = true;
            }
            continue;
        }
        if line.starts_with(END) {
            let p = &line[END.len()..];
            let n = name.as_bytes();
            if !p.starts_with(n) || !p[n.len()..].starts_with(TAIL) {
                pem_err(reason::BAD_END_LINE);
                return None;
            }
            if got == HeaderStatus::Maybe {
                // No header: what was read is the data.
                return Some((Vec::new(), header));
            }
            return Some((header, data));
        } else if end {
            pem_err(reason::BAD_END_LINE);
            return None;
        }
        let len = line.len();
        if into_data {
            data.extend_from_slice(&line);
        } else {
            header.extend_from_slice(&line);
        }
        if got == HeaderStatus::Post {
            if len > 65 {
                return None;
            }
            if len < 65 {
                end = true;
            }
        }
    }
}

/// `PEM_read_bio_ex` over the next block of `lines`.
pub fn read_block(lines: &mut Lines<'_>) -> Option<Block> {
    let name = get_name(lines)?;
    let (header, text) = get_header_and_data(lines, &name)?;
    if text.is_empty() {
        return None;
    }
    let Some(data) = decode_base64(&text) else {
        pem_err(reason::BAD_BASE64_DECODE);
        return None;
    };
    Some(Block { name, header, data })
}

/// `data_ascii2bin`.
fn ascii2bin(c: u8) -> u8 {
    const T: [u8; 128] = [
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xE0, 0xF0, 0xFF, 0xFF, 0xF1, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF, 0xE0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x3E, 0xFF,
        0xF2, 0xFF, 0x3F, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0xFF, 0xFF,
        0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09,
        0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18,
        0x19, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F, 0x20, 0x21,
        0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x2B, 0x2C, 0x2D, 0x2E, 0x2F, 0x30,
        0x31, 0x32, 0x33, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    ];
    if c & 0x80 != 0 {
        0xFF
    } else {
        T[usize::from(c)]
    }
}

const B64_WS: u8 = 0xE0;
const B64_ERROR: u8 = 0xFF;
const B64_EOF: u8 = 0xF2;

fn not_base64(v: u8) -> bool {
    (v | 0x13) == 0xF3
}

/// `evp_decodeblock_int` (`EVP_DecodeBlock`): appends the decoded bytes
/// and returns their count, padding included.
pub(crate) fn decode_block(f: &[u8], out: &mut Vec<u8>) -> Option<usize> {
    let mut f = f;
    while let Some((&c, rest)) = f.split_first() {
        if ascii2bin(c) != B64_WS {
            break;
        }
        f = rest;
    }
    let mut n = f.len();
    while n > 3 && not_base64(ascii2bin(f[n - 1])) {
        n -= 1;
    }
    if n % 4 != 0 {
        return None;
    }
    for q in f[..n].chunks(4) {
        let [a, b, c, d] = [
            ascii2bin(q[0]),
            ascii2bin(q[1]),
            ascii2bin(q[2]),
            ascii2bin(q[3]),
        ];
        if (a | b | c | d) & 0x80 != 0 {
            return None;
        }
        let l = (u32::from(a) << 18) | (u32::from(b) << 12) | (u32::from(c) << 6) | u32::from(d);
        out.extend_from_slice(&l.to_be_bytes()[1..]);
    }
    Some(n / 4 * 3)
}

/// `EVP_DecodeUpdate` over the whole input, then `EVP_DecodeFinal`.
pub fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut d: Vec<u8> = Vec::with_capacity(64);
    let mut eof = 0usize;
    let mut seof = false;
    for &tmp in input {
        let v = ascii2bin(tmp);
        if v == B64_ERROR {
            return None;
        }
        if tmp == b'=' {
            eof += 1;
        } else if eof > 0 && !not_base64(v) {
            return None;
        }
        if eof > 2 {
            return None;
        }
        if v == B64_EOF {
            seof = true;
            break;
        }
        if !not_base64(v) {
            d.push(tmp);
        }
        if d.len() == 64 {
            let start = out.len();
            let n = decode_block(&d, &mut out)?;
            d.clear();
            if eof > n {
                return None;
            }
            out.truncate(start + n - eof);
        }
    }
    if !d.is_empty() {
        if d.len() % 4 == 0 {
            let start = out.len();
            let n = decode_block(&d, &mut out)?;
            if eof > n {
                return None;
            }
            out.truncate(start + n - eof);
            d.clear();
        } else if seof {
            return None;
        }
    }
    // EVP_DecodeFinal: a partial block left over.
    if !d.is_empty() {
        decode_block(&d, &mut out)?;
    }
    Some(out)
}

/// `EVP_EncodeUpdate` + `EVP_EncodeFinal`: base64 in 64-character lines,
/// each ending in a newline.
pub fn encode_base64_lines(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 4 / 3 + data.len() / 48 + 4);
    for chunk in data.chunks(48) {
        out.extend_from_slice(encode_base64(chunk).as_bytes());
        out.push(b'\n');
    }
    out
}

/// `EVP_EncodeBlock`.
pub fn encode_base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let l = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        s.push(char::from(A[(l >> 18) as usize & 63]));
        s.push(char::from(A[(l >> 12) as usize & 63]));
        s.push(if c.len() > 1 {
            char::from(A[(l >> 6) as usize & 63])
        } else {
            '='
        });
        s.push(if c.len() > 2 {
            char::from(A[l as usize & 63])
        } else {
            '='
        });
    }
    s
}

/// `PEM_write_bio(name, header, data)`.
pub fn write_block(name: &str, header: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 4 / 3 + 80);
    out.extend_from_slice(b"-----BEGIN ");
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b"-----\n");
    if !header.is_empty() {
        out.extend_from_slice(header);
        out.push(b'\n');
    }
    out.extend_from_slice(&encode_base64_lines(data));
    out.extend_from_slice(b"-----END ");
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b"-----\n");
    out
}

/// `EVP_CIPHER_INFO`: the cipher name and IV of a `DEK-Info` header.
#[derive(Debug, Clone)]
pub struct CipherInfo {
    /// The `EVP_get_cipherbyname` result.
    pub cipher: crate::evp::Cipher,
    /// The IV (also the `EVP_BytesToKey` salt).
    pub iv: Vec<u8>,
}

fn skip(h: &[u8], set: &[u8]) -> usize {
    h.iter().take_while(|b| set.contains(b)).count()
}

/// `PEM_get_EVP_CIPHER_INFO`: `Ok(None)` when the block is not
/// encrypted, `Err(())` (with the error raised) when the header is bad.
pub(crate) fn cipher_info(header: &[u8]) -> Result<Option<CipherInfo>, ()> {
    if header.is_empty() || header[0] == b'\n' {
        return Ok(None);
    }
    let mut h = header;
    let Some(rest) = h.strip_prefix(b"Proc-Type:".as_slice()) else {
        pem_err(reason::NOT_PROC_TYPE);
        return Err(());
    };
    h = &rest[skip(rest, b" \t")..];
    if !h.starts_with(b"4,") {
        return Err(());
    }
    h = &h[2..];
    h = &h[skip(h, b" \t")..];
    let Some(rest) = h.strip_prefix(b"ENCRYPTED".as_slice()) else {
        pem_err(reason::NOT_ENCRYPTED);
        return Err(());
    };
    if skip(rest, b" \t\r\n") == 0 {
        pem_err(reason::NOT_ENCRYPTED);
        return Err(());
    }
    h = &rest[skip(rest, b" \t\r")..];
    if h.first() != Some(&b'\n') {
        pem_err(reason::SHORT_HEADER);
        return Err(());
    }
    h = &h[1..];
    let Some(rest) = h.strip_prefix(b"DEK-Info:".as_slice()) else {
        pem_err(reason::NOT_DEK_INFO);
        return Err(());
    };
    h = &rest[skip(rest, b" \t")..];
    let n = h
        .iter()
        .position(|b| b" \t,\n\0".contains(b))
        .unwrap_or(h.len());
    let name = &h[..n];
    h = &h[n..];
    h = &h[skip(h, b" \t")..];
    let Some(cipher) = crate::evp::Cipher::by_name_quiet(name) else {
        pem_err(reason::UNSUPPORTED_ENCRYPTION);
        return Err(());
    };
    let ivlen = usize::try_from(cipher.iv_length()).unwrap_or(0);
    if ivlen > 0 {
        if h.first() != Some(&b',') {
            pem_err(reason::MISSING_DEK_IV);
            return Err(());
        }
        h = &h[1..];
    } else if h.first() == Some(&b',') {
        pem_err(reason::UNEXPECTED_DEK_IV);
        return Err(());
    }
    let mut iv = vec![0u8; ivlen];
    for i in 0..ivlen * 2 {
        let Some(v) = h.get(i).and_then(|&c| char::from(c).to_digit(16)) else {
            pem_err(reason::BAD_IV_CHARS);
            return Err(());
        };
        iv[i / 2] |= v.to_le_bytes()[0] << if i & 1 == 0 { 4 } else { 0 };
    }
    Ok(Some(CipherInfo { cipher, iv }))
}

/// `EVP_BytesToKey(cipher, EVP_md5(), salt, pass, 1, key, iv)`: the key.
pub fn bytes_to_key(key_len: usize, salt: &[u8], pass: &[u8]) -> Vec<u8> {
    use md5::{Digest, Md5};
    let mut key = Vec::with_capacity(key_len + 16);
    let mut prev: Vec<u8> = Vec::new();
    while key.len() < key_len {
        let mut h = Md5::new();
        h.update(&prev);
        h.update(pass);
        h.update(salt);
        prev = h.finalize().to_vec();
        key.extend_from_slice(&prev);
    }
    key.truncate(key_len);
    key
}

/// `PEM_do_header`: decrypts a traditional encrypted body in place.
pub fn do_header(info: &CipherInfo, data: &[u8], pass: Option<&[u8]>) -> Option<Vec<u8>> {
    let Some(pass) = pass else {
        pem_err(reason::BAD_PASSWORD_READ);
        return None;
    };
    let key_len = usize::try_from(info.cipher.key_length()).unwrap_or(0);
    let salt = &info.iv[..info.iv.len().min(8)];
    let key = bytes_to_key(key_len, salt, pass);
    let mut ctx = crate::evp::CipherCtx::new();
    let ok = ctx.init(Some(info.cipher), Some(&key), Some(&info.iv), false);
    let out = if ok {
        ctx.update(data)
            .and_then(|mut o| ctx.finalize(false, &mut o).then_some(o))
    } else {
        None
    };
    if out.is_none() {
        pem_err(reason::BAD_DECRYPT);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip() {
        for n in 0..200 {
            let d: Vec<u8> = (0..n).map(|i: u32| (i * 7 + 3).to_le_bytes()[0]).collect();
            let e = encode_base64_lines(&d);
            assert_eq!(decode_base64(&e).unwrap(), d);
        }
        assert!(decode_base64(b"AAA*").is_none());
    }

    #[test]
    fn read_write_block() {
        let pem = write_block("TEST", b"", b"hello world");
        assert_eq!(
            pem,
            b"-----BEGIN TEST-----\naGVsbG8gd29ybGQ=\n-----END TEST-----\n"
        );
        let mut text = b"junk\n".to_vec();
        text.extend_from_slice(&pem);
        let b = read_block(&mut Lines::new(&text)).unwrap();
        assert_eq!(b.name, "TEST");
        assert_eq!(b.data, b"hello world");
        assert!(read_block(&mut Lines::new(b"junk")).is_none());
        assert_eq!(err::get_error(), 0x0480_006C);
    }
}
