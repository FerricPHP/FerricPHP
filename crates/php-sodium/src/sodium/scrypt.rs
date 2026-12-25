// Derived from libsodium 1.0.18 src/libsodium/crypto_pwhash/scryptsalsa208sha256/
//   crypto_scrypt-common.c, pbkdf2-sha256.c, pwhash_scryptsalsa208sha256.c and
//   nosse/pwhash_scryptsalsa208sha256_nosse.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org> (ISC, see LICENSES/libsodium-ISC.txt)
//
//   crypto_scrypt-common.c:
//   Copyright 2013 Alexander Peslyak
//   All rights reserved.
//
//   Redistribution and use in source and binary forms, with or without
//   modification, are permitted.
//
//   pbkdf2-sha256.c:
//   Copyright 2005,2007,2009 Colin Percival
//   nosse/pwhash_scryptsalsa208sha256_nosse.c:
//   Copyright 2009 Colin Percival
//   Copyright 2013 Alexander Peslyak
//   All rights reserved.
//
//   Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions
//   are met:
//   1. Redistributions of source code must retain the above copyright
//      notice, this list of conditions and the following disclaimer.
//   2. Redistributions in binary form must reproduce the above copyright
//      notice, this list of conditions and the following disclaimer in the
//      documentation and/or other materials provided with the distribution.
//
//   THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND
//   ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
//   IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
//   ARE DISCLAIMED.  IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE
//   FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
//   DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
//   OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
//   HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
//   LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
//   OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
//   SUCH DAMAGE.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC AND BSD-2-Clause
//! scrypt (`crypto_pwhash_scryptsalsa208sha256*`): PBKDF2-HMAC-SHA256,
//! the Salsa20/8 `BlockMix`/`SMix`, and the `$7$` string format.
//!
//! On x86-64 `SMix` runs on SSE2, as libsodium's `escrypt_kdf_sse()` runs
//! it there (see `sse2`); the portable code of the non-SSE build, which
//! gives the same bytes, serves other CPUs and is the reference the SSE2
//! kernel is tested against.

#[cfg(target_arch = "x86_64")]
mod sse2;

use super::hmac::HmacSha256;
#[cfg(any(test, not(target_arch = "x86_64")))]
use super::salsa20;
use super::utils;

pub const SALTBYTES: usize = 32;
pub const STRBYTES: usize = 102;
pub const BYTES_MIN: u64 = 16;
pub const BYTES_MAX: u64 = 0x1f_ffff_ffe0;
pub const PASSWD_MAX: u64 = u64::MAX;
const STRSALTBYTES: usize = 32;
const STRSETTINGBYTES: usize = 57;
const STRHASHBYTES: usize = 32;
const STRHASHBYTES_ENCODED: usize = 43;

/// The failure of a scrypt call (C's -1, with `errno` set).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error;

const ITOA64: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// `PBKDF2_SHA256()` with one iteration, the only count scrypt uses.
fn pbkdf2_sha256(passwd: &[u8], salt: &[u8], buf: &mut [u8]) {
    let mut ps = HmacSha256::new(passwd);
    ps.update(salt);
    for (i, chunk) in buf.chunks_mut(32).enumerate() {
        let mut h = ps.clone();
        // dkLen is at most 32 * (2^32 - 1) bytes.
        #[allow(clippy::cast_possible_truncation)]
        h.update(&(i as u32 + 1).to_be_bytes());
        let t = h.finalize();
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
}

#[cfg(any(test, not(target_arch = "x86_64")))]
fn salsa20_8(b: &mut [u32; 16]) {
    let mut x = *b;
    salsa20::rounds(&mut x, 8);
    for (bi, xi) in b.iter_mut().zip(x) {
        *bi = bi.wrapping_add(xi);
    }
}

#[cfg(any(test, not(target_arch = "x86_64")))]
fn block(v: &[u32], i: usize) -> &[u32] {
    &v[i * 16..i * 16 + 16]
}

#[cfg(any(test, not(target_arch = "x86_64")))]
/// `blockmix_salsa8()`: `bout` = `BlockMix`(`bin`) over `2r` 64-byte blocks.
fn blockmix_salsa8(bin: &[u32], bout: &mut [u32], r: usize) {
    let mut x = [0u32; 16];
    x.copy_from_slice(block(bin, 2 * r - 1));
    for i in (0..2 * r).step_by(2) {
        for (xk, bk) in x.iter_mut().zip(block(bin, i)) {
            *xk ^= bk;
        }
        salsa20_8(&mut x);
        bout[i * 8..i * 8 + 16].copy_from_slice(&x);
        for (xk, bk) in x.iter_mut().zip(block(bin, i + 1)) {
            *xk ^= bk;
        }
        salsa20_8(&mut x);
        bout[i * 8 + r * 16..i * 8 + r * 16 + 16].copy_from_slice(&x);
    }
}

#[cfg(any(test, not(target_arch = "x86_64")))]
fn integerify(b: &[u32], r: usize) -> u64 {
    let x = &b[(2 * r - 1) * 16..];
    (u64::from(x[1]) << 32) + u64::from(x[0])
}

#[cfg(any(test, not(target_arch = "x86_64")))]
/// `smix()`: `b` (128·r bytes) = `SMix`(`b`, `n`), `v` of `32·r·n` words.
fn smix(b: &mut [u8], r: usize, n: u64, v: &mut [u32]) {
    let w = 32 * r;
    let mut x: Vec<u32> = b
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    let mut y = vec![0u32; w];
    // N fits in u32 (checked by the caller), so every index fits in usize.
    #[allow(clippy::cast_possible_truncation)]
    let n_us = n as usize;
    for i in (0..n_us).step_by(2) {
        v[i * w..(i + 1) * w].copy_from_slice(&x);
        blockmix_salsa8(&x, &mut y, r);
        v[(i + 1) * w..(i + 2) * w].copy_from_slice(&y);
        blockmix_salsa8(&y, &mut x, r);
    }
    for _ in (0..n_us).step_by(2) {
        #[allow(clippy::cast_possible_truncation)]
        let j = (integerify(&x, r) & (n - 1)) as usize;
        for (xk, vk) in x.iter_mut().zip(&v[j * w..(j + 1) * w]) {
            *xk ^= vk;
        }
        blockmix_salsa8(&x, &mut y, r);
        #[allow(clippy::cast_possible_truncation)]
        let j = (integerify(&y, r) & (n - 1)) as usize;
        for (yk, vk) in y.iter_mut().zip(&v[j * w..(j + 1) * w]) {
            *yk ^= vk;
        }
        blockmix_salsa8(&y, &mut x, r);
    }
    for (c, xk) in b.as_chunks_mut::<4>().0.iter_mut().zip(x) {
        c.copy_from_slice(&xk.to_le_bytes());
    }
}

/// `escrypt_kdf_nosse()`.
fn escrypt_kdf(
    passwd: &[u8],
    salt: &[u8],
    n: u64,
    r: u32,
    p: u32,
    buf: &mut [u8],
) -> Result<(), Error> {
    let (r, p) = (r as usize, p as usize);
    if r == 0 || p == 0 {
        return Err(Error);
    }
    if buf.len() as u64 > ((1u64 << 32) - 1) * 32 {
        return Err(Error);
    }
    if (r as u64) * (p as u64) >= 1u64 << 30 {
        return Err(Error);
    }
    if n > u64::from(u32::MAX) || n & (n.wrapping_sub(1)) != 0 || n < 2 {
        return Err(Error);
    }
    #[allow(clippy::cast_possible_truncation)]
    let n_us = n as usize;
    if r > usize::MAX / 128 / p || n_us > usize::MAX / 128 / r {
        return Err(Error);
    }
    #[cfg(target_arch = "x86_64")]
    return sse2::escrypt_kdf(passwd, salt, n_us, r, p, buf);
    #[cfg(not(target_arch = "x86_64"))]
    escrypt_kdf_nosse(passwd, salt, n_us, r, p, buf)
}

/// `escrypt_kdf_nosse()` after its parameter checks.
#[cfg(any(test, not(target_arch = "x86_64")))]
fn escrypt_kdf_nosse(
    passwd: &[u8],
    salt: &[u8],
    n: usize,
    r: usize,
    p: usize,
    buf: &mut [u8],
) -> Result<(), Error> {
    let b_size = 128 * r * p;
    let v_words = 32usize.checked_mul(r).and_then(|w| w.checked_mul(n));
    let Some(v_words) = v_words else {
        return Err(Error);
    };
    // C takes the region from mmap(), outside the Zend heap; a failed
    // allocation is the ENOMEM failure, not an abort.
    let mut v: Vec<u32> = Vec::new();
    if v.try_reserve_exact(v_words).is_err() {
        return Err(Error);
    }
    v.resize(v_words, 0);
    let mut b = vec![0u8; b_size];
    pbkdf2_sha256(passwd, salt, &mut b);
    for i in 0..p {
        smix(&mut b[128 * i * r..128 * (i + 1) * r], r, n as u64, &mut v);
    }
    pbkdf2_sha256(passwd, &b, buf);
    Ok(())
}

/// `crypto_pwhash_scryptsalsa208sha256_ll()`, outside `memory_limit` like
/// C's `mmap()` region (see `argon2::hash_raw`).
pub fn ll(passwd: &[u8], salt: &[u8], n: u64, r: u32, p: u32, buf: &mut [u8]) -> Result<(), Error> {
    php_memlimit::scratch(|| php_memlimit::uncounted(|| escrypt_kdf(passwd, salt, n, r, p, buf)))
}

/// `pickparams()`: `(N_log2, p, r)`.
fn pickparams(opslimit: u64, memlimit: u64) -> (u32, u32, u32) {
    let opslimit = opslimit.max(32768);
    let r: u32 = 8;
    let n_log2: u32;
    let p: u32;
    let pick = |max_n: u64| {
        let mut n_log2 = 1u32;
        while n_log2 < 63 {
            if 1u64 << n_log2 > max_n / 2 {
                break;
            }
            n_log2 += 1;
        }
        n_log2
    };
    if opslimit < memlimit / 32 {
        p = 1;
        n_log2 = pick(opslimit / (u64::from(r) * 4));
    } else {
        n_log2 = pick(memlimit / (u64::from(r) * 128));
        let maxrp = ((opslimit / 4) / (1u64 << n_log2)).min(0x3fff_ffff);
        // At most 0x3fffffff.
        #[allow(clippy::cast_possible_truncation)]
        {
            p = maxrp as u32 / r;
        }
    }
    (n_log2, p, r)
}

/// `crypto_pwhash_scryptsalsa208sha256()`.
pub fn pwhash(
    out: &mut [u8],
    passwd: &[u8],
    salt: &[u8; SALTBYTES],
    opslimit: u64,
    memlimit: u64,
) -> Result<(), Error> {
    out.fill(0);
    let outlen = out.len() as u64;
    if !(BYTES_MIN..=BYTES_MAX).contains(&outlen) {
        return Err(Error);
    }
    let (n_log2, p, r) = pickparams(opslimit, memlimit);
    ll(passwd, salt, 1u64 << n_log2, r, p, out)
}

fn encode64_uint32(dst: &mut Vec<u8>, mut src: u32, srcbits: u32) {
    let mut bit = 0;
    while bit < srcbits {
        dst.push(ITOA64[(src & 0x3f) as usize]);
        src >>= 6;
        bit += 6;
    }
}

fn encode64(dst: &mut Vec<u8>, src: &[u8]) {
    let mut i = 0;
    while i < src.len() {
        let mut value = 0u32;
        let mut bits = 0u32;
        loop {
            value |= u32::from(src[i]) << bits;
            i += 1;
            bits += 8;
            if bits >= 24 || i >= src.len() {
                break;
            }
        }
        encode64_uint32(dst, value, bits);
    }
}

/// `decode64_one()`: C's `strchr(itoa64, c)` also finds the terminating
/// NUL, so a NUL byte decodes to 64.
fn decode64_one(c: u8) -> Option<u32> {
    if c == 0 {
        return Some(64);
    }
    ITOA64
        .iter()
        .position(|&a| a == c)
        .and_then(|p| u32::try_from(p).ok())
}

fn decode64_uint32(s: &[u8], pos: &mut usize, dstbits: u32) -> Option<u32> {
    let mut value = 0u32;
    let mut bit = 0;
    while bit < dstbits {
        let one = decode64_one(*s.get(*pos)?)?;
        *pos += 1;
        value |= one.checked_shl(bit).unwrap_or(0);
        bit += 6;
    }
    Some(value)
}

/// `escrypt_parse_setting()`: `(N_log2, r, p, end of the setting)`.
fn parse_setting(s: &[u8]) -> Option<(u32, u32, u32, usize)> {
    if !s.starts_with(b"$7$") {
        return None;
    }
    let mut pos = 3;
    let n_log2 = decode64_one(*s.get(pos)?)?;
    pos += 1;
    let r = decode64_uint32(s, &mut pos, 30)?;
    let p = decode64_uint32(s, &mut pos, 30)?;
    Some((n_log2, r, p, pos))
}

/// `escrypt_r()`: the `$7$` string of `passwd` under `setting` (a C
/// string: everything up to its first NUL), or `None`.
fn escrypt_r(passwd: &[u8], setting: &[u8]) -> Option<Vec<u8>> {
    let setting = setting
        .iter()
        .position(|&b| b == 0)
        .map_or(setting, |n| &setting[..n]);
    let (n_log2, r, p, prefixlen) = parse_setting(setting)?;
    let n = 1u64.checked_shl(n_log2).unwrap_or(0);
    let salt_all = &setting[prefixlen..];
    let saltlen = salt_all
        .iter()
        .rposition(|&b| b == b'$')
        .unwrap_or(salt_all.len());
    let need = prefixlen + saltlen + 1 + STRHASHBYTES_ENCODED + 1;
    if need > STRBYTES {
        return None;
    }
    let mut hash = [0u8; STRHASHBYTES];
    ll(passwd, &salt_all[..saltlen], n, r, p, &mut hash).ok()?;
    let mut out = Vec::with_capacity(STRBYTES);
    out.extend_from_slice(&setting[..prefixlen + saltlen]);
    out.push(b'$');
    encode64(&mut out, &hash);
    Some(out)
}

/// `escrypt_gensalt_r()`.
fn gensalt(n_log2: u32, r: u32, p: u32, salt: &[u8]) -> Option<Vec<u8>> {
    if n_log2 > 63 || u64::from(r) * u64::from(p) >= 1 << 30 {
        return None;
    }
    let mut s = Vec::with_capacity(STRSETTINGBYTES);
    s.extend_from_slice(b"$7$");
    s.push(ITOA64[n_log2 as usize]);
    encode64_uint32(&mut s, r, 30);
    encode64_uint32(&mut s, p, 30);
    encode64(&mut s, salt);
    Some(s)
}

/// `crypto_pwhash_scryptsalsa208sha256_str()` with the random salt `salt`:
/// the string without its NUL.
pub fn pwhash_str(
    passwd: &[u8],
    opslimit: u64,
    memlimit: u64,
    salt: &[u8; STRSALTBYTES],
) -> Result<Vec<u8>, Error> {
    let (n_log2, p, r) = pickparams(opslimit, memlimit);
    let setting = gensalt(n_log2, r, p, salt).ok_or(Error)?;
    escrypt_r(passwd, &setting).ok_or(Error)
}

/// `crypto_pwhash_scryptsalsa208sha256_str_verify()` on the C string `s`.
pub fn pwhash_str_verify(s: &[u8], passwd: &[u8]) -> Result<(), Error> {
    let s = s.iter().position(|&b| b == 0).map_or(s, |n| &s[..n]);
    if s.len() != STRBYTES - 1 {
        return Err(Error);
    }
    let wanted = escrypt_r(passwd, s).ok_or(Error)?;
    // sodium_memcmp() over the STRBYTES buffers, both NUL-padded.
    let mut a = [0u8; STRBYTES];
    let mut b = [0u8; STRBYTES];
    a[..wanted.len().min(STRBYTES)].copy_from_slice(&wanted[..wanted.len().min(STRBYTES)]);
    b[..s.len()].copy_from_slice(s);
    if utils::memcmp(&a, &b) == 0 {
        Ok(())
    } else {
        Err(Error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sodium::utils::bin2hex;

    #[test]
    fn rfc7914_vectors() {
        // RFC 7914 section 12, the two smaller vectors.
        let mut out = [0u8; 64];
        ll(b"", b"", 16, 1, 1, &mut out).unwrap();
        assert_eq!(
            bin2hex(&out),
            b"77d6576238657b203b19ca42c18a0497f16b4844e3074ae8dfdffa3fede21442\
fcd0069ded0948f8326a753a0fc81f17e8d3e0fb2e0d3628cf35e20c38d18906"
                .to_vec()
        );
        ll(b"password", b"NaCl", 1024, 8, 16, &mut out).unwrap();
        assert_eq!(
            bin2hex(&out),
            b"fdbabe1c9d3472007856e7190d01e9fe7c6ad7cbc8237830e77376634b373162\
2eaf30d92e22a3886ff109279d9830dac727afb94a83ee6d8360cbdfa2cc0640"
                .to_vec()
        );
    }

    #[test]
    fn pbkdf2_vector() {
        // RFC 7914 section 11, c = 1.
        let mut out = [0u8; 64];
        pbkdf2_sha256(b"passwd", b"salt", &mut out);
        assert_eq!(
            bin2hex(&out),
            b"55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc\
49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783"
                .to_vec()
        );
    }

    #[test]
    fn str_round_trip() {
        let salt = [7u8; STRSALTBYTES];
        let s = pwhash_str(b"pw", 32768, 1 << 20, &salt).unwrap();
        assert_eq!(s.len(), STRBYTES - 1);
        assert!(s.starts_with(b"$7$"));
        assert_eq!(pwhash_str_verify(&s, b"pw"), Ok(()));
        assert_eq!(pwhash_str_verify(&s, b"px"), Err(Error));
        assert_eq!(pwhash_str_verify(&s[..50], b"pw"), Err(Error));
    }

    /// The fixed workload for instruction counts (`perf stat -e
    /// instructions:u` on the release test binary, run with `--ignored
    /// --exact sodium::scrypt::tests::workload_interactive`): one hash at
    /// `OPSLIMIT_INTERACTIVE`/`MEMLIMIT_INTERACTIVE` (N = 2^14, r = 8,
    /// p = 1).  Expected value from PHP 8.5's
    /// `sodium_crypto_pwhash_scryptsalsa208sha256()`.
    #[test]
    #[ignore = "performance workload"]
    fn workload_interactive() {
        let mut out = [0u8; 32];
        pwhash(&mut out, b"pw", &[b's'; SALTBYTES], 524_288, 16_777_216).unwrap();
        assert_eq!(
            bin2hex(&out),
            b"df238f906cc44964ddba44d6a97db36ab56fe5222f70bb1e88e70563f745c4d2"
        );
    }

    #[test]
    fn pickparams_interactive() {
        // OPSLIMIT_INTERACTIVE / MEMLIMIT_INTERACTIVE: N = 2^14, r = 8, p = 1.
        assert_eq!(pickparams(524_288, 16_777_216), (14, 1, 8));
    }
}
