// Derived from OpenSSL 3.0.13 crypto/asn1/asn_mime.c, crypto/bio/bss_file.c
// (file_gets) and crypto/bio/bss_mem.c (mem_gets).
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! The S/MIME side of `PKCS7_sign` and `SMIME_write_PKCS7`: the content
//! as `SMIME_crlf_copy` canonicalises it, read line by line as `BIO_gets`
//! reads a file, and the MIME message `SMIME_write_ASN1_ex` writes.

use crate::pk::pem;

/// The `PKCS7_*`/`SMIME_*` flags these functions look at.
pub mod flags {
    pub const TEXT: u32 = 0x1;
    pub const NOCERTS: u32 = 0x2;
    pub const DETACHED: u32 = 0x40;
    pub const BINARY: u32 = 0x80;
    pub const NOATTR: u32 = 0x100;
    pub const NOSMIMECAP: u32 = 0x200;
    pub const OLDMIME: u32 = 0x400;
    pub const CRLFEOL: u32 = 0x800;
    pub const STREAM: u32 = 0x1000;
    pub const PARTIAL: u32 = 0x4000;
    pub const REUSE_DIGEST: u32 = 0x8000;
    pub const ASCIICRLF: u32 = 0x80000;
}

/// `MAX_SMLEN`: the line buffer of `SMIME_crlf_copy`.
const MAX_SMLEN: usize = 1024;

/// How the input of [`crlf_copy`] answers `BIO_gets`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A file BIO: `fgets`, then `strlen` of what it read (so a line
    /// stops at a NUL, and one that starts with a NUL reads as the end).
    File,
    /// A memory BIO: the bytes up to and including a newline.
    Mem,
}

/// `BIO_gets(in, buf, size)` on `data` from `pos`: the length it returns
/// and the bytes it consumed.
fn gets(src: Source, data: &[u8], pos: usize, size: usize) -> (usize, usize) {
    let rest = &data[pos.min(data.len())..];
    let max = rest.len().min(size - 1);
    let used = rest[..max]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(max, |i| i + 1);
    match src {
        Source::Mem => (used, used),
        Source::File => {
            let line = &rest[..used];
            (line.iter().position(|&b| b == 0).unwrap_or(used), used)
        }
    }
}

/// `strip_eol` without `CMS_BINARY`: the length with the trailing CRs and
/// LFs (and, with `SMIME_ASCIICRLF`, the spaces before them) removed, and
/// whether a LF was among them.
fn strip_eol(line: &[u8], flags: u32) -> (usize, bool) {
    let mut len = line.len();
    let mut is_eol = false;
    while len > 0 {
        let c = line[len - 1];
        if c == b'\n' {
            is_eol = true;
        } else if is_eol && flags & flags::ASCIICRLF != 0 && c == b' ' {
            // Trailing spaces on a line.
        } else if c != b'\r' {
            break;
        }
        len -= 1;
    }
    (len, is_eol)
}

/// `SMIME_crlf_copy(in, out, flags)` of the bytes `in` reads: as they are
/// with `SMIME_BINARY`, else line by line with CRLF line ends, behind a
/// `text/plain` header with `SMIME_TEXT`.
pub fn crlf_copy(src: Source, data: &[u8], flags: u32) -> Vec<u8> {
    if flags & flags::BINARY != 0 {
        return data.to_vec();
    }
    let mut out = Vec::with_capacity(data.len() + data.len() / 16 + 32);
    if flags & flags::TEXT != 0 {
        out.extend_from_slice(b"Content-Type: text/plain\r\n\r\n");
    }
    let mut eolcnt = 0usize;
    let mut pos = 0;
    loop {
        let (len, used) = gets(src, data, pos, MAX_SMLEN);
        if len == 0 {
            break;
        }
        let line = &data[pos..pos + len];
        pos += used;
        let (len, eol) = strip_eol(line, flags);
        if len > 0 {
            if flags & flags::ASCIICRLF != 0 {
                for _ in 0..eolcnt {
                    out.extend_from_slice(b"\r\n");
                }
                eolcnt = 0;
            }
            out.extend_from_slice(&line[..len]);
            if eol {
                out.extend_from_slice(b"\r\n");
            }
        } else if flags & flags::ASCIICRLF != 0 {
            eolcnt += 1;
        } else if eol {
            out.extend_from_slice(b"\r\n");
        }
    }
    out
}

/// `NID_sha1`, `NID_md5`, `NID_sha256`, `NID_sha384`, `NID_sha512`.
const MICALG: [(i32, &str); 5] = [
    (64, "sha1"),
    (4, "md5"),
    (672, "sha-256"),
    (673, "sha-384"),
    (674, "sha-512"),
];

/// `asn1_write_micalg` for digests without an `EVP_MD_CTRL_MICALG`
/// control (every digest but the GOST ones of an engine): the names of
/// RFC 3851 and RFC 4490, and one "unknown" for the rest.
fn micalg(md_nids: &[i32], out: &mut Vec<u8>) {
    let mut have_unknown = false;
    let mut write_comma = false;
    for &nid in md_nids {
        if write_comma {
            out.push(b',');
        }
        write_comma = true;
        if let Some((_, name)) = MICALG.iter().find(|(n, _)| *n == nid) {
            out.extend_from_slice(name.as_bytes());
        } else if have_unknown {
            write_comma = false;
        } else {
            out.extend_from_slice(b"unknown");
            have_unknown = true;
        }
    }
}

fn prefix(flags: u32) -> &'static [u8] {
    if flags & flags::OLDMIME != 0 {
        b"application/x-pkcs7-"
    } else {
        b"application/pkcs7-"
    }
}

fn eol(flags: u32) -> &'static [u8] {
    if flags & flags::CRLFEOL != 0 {
        b"\r\n"
    } else {
        b"\n"
    }
}

/// The boundary `SMIME_write_ASN1_ex` makes of 32 random bytes.
fn boundary(random: &[u8; 32]) -> Vec<u8> {
    random
        .iter()
        .map(|&b| {
            let c = b & 0xf;
            if c < 10 {
                b'0' + c
            } else {
                b'A' + c - 10
            }
        })
        .collect()
}

/// `SMIME_write_ASN1_ex` for `multipart/signed` (`SMIME_DETACHED` with
/// data), up to the content part: the headers, with the `micalg` of the
/// digests `md_nids`, and the first boundary.
pub fn multipart_head(flags: u32, md_nids: &[i32], random: &[u8; 32]) -> Vec<u8> {
    let (prefix, eol, bound) = (prefix(flags), eol(flags), boundary(random));
    let mut out = Vec::with_capacity(256);
    for p in [
        &b"MIME-Version: 1.0"[..],
        eol,
        b"Content-Type: multipart/signed;",
        b" protocol=\"",
        prefix,
        b"signature\";",
        b" micalg=\"",
    ] {
        out.extend_from_slice(p);
    }
    micalg(md_nids, &mut out);
    for p in [
        &b"\"; boundary=\"----"[..],
        &bound[..],
        b"\"",
        eol,
        eol,
        b"This is an S/MIME signed message",
        eol,
        eol,
        b"------",
        &bound,
        eol,
    ] {
        out.extend_from_slice(p);
    }
    out
}

/// What follows the content part of [`multipart_head`]: the signature
/// part, the structure encoded as `der`.
pub fn multipart_tail(flags: u32, der: &[u8], random: &[u8; 32]) -> Vec<u8> {
    let (prefix, eol, bound) = (prefix(flags), eol(flags), boundary(random));
    let b64 = pem::encode_base64_lines(der);
    let mut out = Vec::with_capacity(b64.len() + 256);
    for p in [
        eol,
        b"------",
        &bound,
        eol,
        b"Content-Type: ",
        prefix,
        b"signature;",
        b" name=\"smime.p7s\"",
        eol,
        b"Content-Transfer-Encoding: base64",
        eol,
        b"Content-Disposition: attachment;",
        b" filename=\"smime.p7s\"",
        eol,
        eol,
        &b64,
        eol,
        b"------",
        &bound,
        b"--",
        eol,
        eol,
    ] {
        out.extend_from_slice(p);
    }
    out
}

/// `SMIME_write_ASN1_ex` for an opaque `pkcs7-mime` part: `smime_type`
/// from the content type (none for one it does not know), `cname` the
/// file name, and the structure encoded as `der`.
pub fn opaque(flags: u32, smime_type: Option<&str>, cname: &str, der: &[u8]) -> Vec<u8> {
    let (prefix, eol, cname) = (prefix(flags), eol(flags), cname.as_bytes());
    let b64 = pem::encode_base64_lines(der);
    let mut out = Vec::with_capacity(b64.len() + 256);
    for p in [
        &b"MIME-Version: 1.0"[..],
        eol,
        b"Content-Disposition: attachment;",
        b" filename=\"",
        cname,
        b"\"",
        eol,
        b"Content-Type: ",
        prefix,
        b"mime;",
    ] {
        out.extend_from_slice(p);
    }
    if let Some(t) = smime_type {
        for p in [&b" smime-type="[..], t.as_bytes(), b";"] {
            out.extend_from_slice(p);
        }
    }
    for p in [
        &b" name=\""[..],
        cname,
        b"\"",
        eol,
        b"Content-Transfer-Encoding: base64",
        eol,
        eol,
        &b64,
        eol,
    ] {
        out.extend_from_slice(p);
    }
    out
}

/// 32 bytes from the system's random source, for a boundary
/// (`RAND_bytes_ex`).
pub fn boundary_random() -> Option<[u8; 32]> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).ok()?;
    Some(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gets_as_bios() {
        assert_eq!(gets(Source::File, b"ab\ncd", 0, 1024), (3, 3));
        assert_eq!(gets(Source::File, b"ab\ncd", 3, 1024), (2, 2));
        assert_eq!(gets(Source::File, b"ab\ncd", 5, 1024), (0, 0));
        assert_eq!(gets(Source::File, b"a\0b\ncd", 0, 1024), (1, 4));
        assert_eq!(gets(Source::File, b"\0b\ncd", 0, 1024), (0, 3));
        assert_eq!(gets(Source::Mem, b"a\0b\ncd", 0, 1024), (4, 4));
        assert_eq!(gets(Source::File, &[b'x'; 2000], 0, 1024), (1023, 1023));
    }

    #[test]
    fn strip_eol_as_libcrypto() {
        assert_eq!(strip_eol(b"ab\r\r\n", 0), (2, true));
        assert_eq!(strip_eol(b"ab\r", 0), (2, false));
        assert_eq!(strip_eol(b"ab  \n", 0), (4, true));
        assert_eq!(strip_eol(b"ab  \n", flags::ASCIICRLF), (2, true));
        assert_eq!(strip_eol(b"ab  ", flags::ASCIICRLF), (4, false));
        assert_eq!(strip_eol(b"\r\n", 0), (0, true));
    }

    // SMIME_crlf_copy as libcrypto copies a file (from openssl_pkcs7_sign
    // under /usr/bin/php8.5, the content of the signed data).
    #[test]
    fn crlf_copy_as_libcrypto() {
        let data = b"hello\nworld\r\n\nlast";
        assert_eq!(
            crlf_copy(Source::File, data, 0),
            b"hello\r\nworld\r\n\r\nlast".to_vec()
        );
        assert_eq!(
            crlf_copy(Source::File, data, flags::TEXT),
            b"Content-Type: text/plain\r\n\r\nhello\r\nworld\r\n\r\nlast".to_vec()
        );
        assert_eq!(crlf_copy(Source::File, data, flags::BINARY), data.to_vec());
        assert_eq!(
            crlf_copy(Source::File, b"a \n\n\nb\n\n", flags::ASCIICRLF),
            b"a\r\n\r\n\r\nb\r\n".to_vec()
        );
        assert_eq!(
            crlf_copy(Source::File, b"a\n\0b\nc\n", 0),
            b"a\r\n".to_vec()
        );
    }

    #[test]
    fn micalg_names() {
        let mut v = Vec::new();
        micalg(&[672, 1, 2, 64], &mut v);
        assert_eq!(v, b"sha-256,unknown,sha1".to_vec());
    }
}
