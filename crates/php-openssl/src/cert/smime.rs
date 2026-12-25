// Derived from OpenSSL 3.0.13 crypto/asn1/asn_mime.c, crypto/bio/bss_file.c
// (file_gets), crypto/bio/bss_mem.c (mem_gets), crypto/bio/bio_lib.c
// (BIO_get_line) and crypto/evp/bio_b64.c (b64_read).
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! The S/MIME side of `PKCS7_sign`, `SMIME_write_PKCS7` and
//! `SMIME_read_PKCS7`: the content as `SMIME_crlf_copy` canonicalises it,
//! read line by line as `BIO_gets` reads a file, the MIME message
//! `SMIME_write_ASN1_ex` writes, and the one `SMIME_read_ASN1_ex` reads:
//! its headers, the parts of `multipart/signed` and the base64 body.

use crate::pk::asn1::Reader;
use crate::pk::{err, pem};

/// The `PKCS7_*`/`SMIME_*` flags these functions look at.
pub mod flags {
    pub const TEXT: u32 = 0x1;
    pub const NOCERTS: u32 = 0x2;
    pub const NOSIGS: u32 = 0x4;
    pub const NOCHAIN: u32 = 0x8;
    pub const NOINTERN: u32 = 0x10;
    pub const NOVERIFY: u32 = 0x20;
    pub const DETACHED: u32 = 0x40;
    pub const BINARY: u32 = 0x80;
    pub const NOATTR: u32 = 0x100;
    pub const NOSMIMECAP: u32 = 0x200;
    pub const OLDMIME: u32 = 0x400;
    pub const CRLFEOL: u32 = 0x800;
    pub const STREAM: u32 = 0x1000;
    pub const PARTIAL: u32 = 0x4000;
    pub const REUSE_DIGEST: u32 = 0x8000;
    pub const NO_DUAL_CONTENT: u32 = 0x10000;
    /// `CMS_USE_KEYID`, the same bit in the CMS flags.
    pub const USE_KEYID: u32 = 0x10000;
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

/// `SMIME_write_ASN1_ex` for an opaque `pkcs7-mime` part, up to the
/// base64: `smime_type` from the content type (none for one it does not
/// know) and `cname` the file name.
pub fn opaque_head(flags: u32, smime_type: Option<&str>, cname: &str) -> Vec<u8> {
    let (prefix, eol, cname) = (prefix(flags), eol(flags), cname.as_bytes());
    let mut out = Vec::with_capacity(256);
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
    ] {
        out.extend_from_slice(p);
    }
    out
}

/// What follows [`opaque_head`]: the structure encoded as `der` (BER
/// when streamed) in base64, then the closing end of line.
pub fn opaque_body(flags: u32, der: &[u8]) -> Vec<u8> {
    let mut out = pem::encode_base64_lines(der);
    out.extend_from_slice(eol(flags));
    out
}

/// The whole opaque part: [`opaque_head`] then [`opaque_body`].
pub fn opaque(flags: u32, smime_type: Option<&str>, cname: &str, der: &[u8]) -> Vec<u8> {
    let mut out = opaque_head(flags, smime_type, cname);
    out.extend(opaque_body(flags, der));
    out
}

/// 32 bytes from the system's random source, for a boundary
/// (`RAND_bytes_ex`).
pub fn boundary_random() -> Option<[u8; 32]> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).ok()?;
    Some(b)
}

/// `ERR_LIB_ASN1`'s reasons `SMIME_read_ASN1_ex` and `SMIME_text` raise.
mod asn1_reason {
    pub const INVALID_MIME_TYPE: u32 = 205;
    pub const MIME_NO_CONTENT_TYPE: u32 = 206;
    pub const NO_CONTENT_TYPE: u32 = 209;
    pub const NO_MULTIPART_BODY_FAILURE: u32 = 210;
    pub const NO_MULTIPART_BOUNDARY: u32 = 211;
    pub const NO_SIG_CONTENT_TYPE: u32 = 212;
    pub const SIG_INVALID_MIME_TYPE: u32 = 213;
}

/// `B64_BLOCK_SIZE`: what the base64 BIO reads from the next one at once.
const B64_BLOCK_SIZE: usize = 1024;

/// A header as `mime_parse_hdr` keeps it: name and value lowercased, and
/// its parameters, their names lowercased.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct MimeHeader {
    name: Option<Vec<u8>>,
    value: Option<Vec<u8>>,
    params: Vec<MimeParam>,
}

/// A `MIME_PARAM`: its name, lowercased, and value.
type MimeParam = (Option<Vec<u8>>, Option<Vec<u8>>);

/// `ossl_isspace`.
fn isspace(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// The C string at `i` of `buf`.
fn cstr(buf: &[u8], i: usize) -> &[u8] {
    let s = &buf[i.min(buf.len())..];
    &s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())]
}

/// `strip_start`: where the string at `i` starts once leading spaces (or
/// one quote) are skipped, `None` for an empty one.
fn strip_start(buf: &[u8], i: usize) -> Option<usize> {
    let mut p = i;
    while let Some(&c) = buf.get(p).filter(|&&c| c != 0) {
        if c == b'"' {
            return buf.get(p + 1).is_some_and(|&n| n != 0).then_some(p + 1);
        }
        if !isspace(c) {
            return Some(p);
        }
        p += 1;
    }
    None
}

/// `strip_end`: trailing spaces (or one quote) cut off the string at
/// `name` by writing NULs, `None` for one that ends up empty.
fn strip_end(buf: &mut [u8], name: Option<usize>) -> Option<usize> {
    let name = name?;
    let mut p = name + cstr(buf, name).len();
    while p > name {
        p -= 1;
        let c = buf[p];
        if c == b'"' {
            if p == name + 1 {
                return None;
            }
            buf[p] = 0;
            return Some(name);
        }
        if !isspace(c) {
            return Some(name);
        }
        buf[p] = 0;
    }
    None
}

fn strip_ends(buf: &mut [u8], i: usize) -> Option<usize> {
    let s = strip_start(buf, i);
    strip_end(buf, s)
}

/// The string at `i`, if any, ASCII-lowercased or not.
fn owned(buf: &[u8], i: Option<usize>, lower: bool) -> Option<Vec<u8>> {
    let s = cstr(buf, i?);
    Some(if lower {
        s.to_ascii_lowercase()
    } else {
        s.to_vec()
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Start,
    Type,
    Name,
    Value,
    Quote,
    Comment,
}

/// `mime_parse_hdr(bio)` over `data` from `*pos`, read with `BIO_gets`:
/// the headers up to the first blank line (or the end).
fn parse_headers(src: Source, data: &[u8], pos: &mut usize) -> Vec<MimeHeader> {
    let mut headers: Vec<MimeHeader> = Vec::new();
    let mut save_state = State::Start;
    loop {
        let (len, used) = gets(src, data, *pos, MAX_SMLEN);
        if len == 0 {
            break;
        }
        let mut buf = data[*pos..*pos + used].to_vec();
        buf.push(0);
        *pos += used;
        // Whitespace at the start of a line continues the last header.
        let mut state = if !headers.is_empty() && isspace(buf[0]) {
            State::Name
        } else {
            State::Start
        };
        let mut ntmp: Option<usize> = None;
        let (mut p, mut q) = (0, 0);
        while !matches!(buf[p], 0 | b'\r' | b'\n') {
            let c = buf[p];
            match state {
                State::Start if c == b':' => {
                    state = State::Type;
                    buf[p] = 0;
                    ntmp = strip_ends(&mut buf, q);
                    q = p + 1;
                }
                State::Type if c == b';' => {
                    buf[p] = 0;
                    let value = strip_ends(&mut buf, q);
                    headers.push(MimeHeader {
                        name: owned(&buf, ntmp, true),
                        value: owned(&buf, value, true),
                        params: Vec::new(),
                    });
                    ntmp = None;
                    q = p + 1;
                    state = State::Name;
                }
                State::Type | State::Value if c == b'(' => {
                    save_state = state;
                    state = State::Comment;
                }
                State::Comment if c == b')' => state = save_state,
                State::Name if c == b'=' => {
                    state = State::Value;
                    buf[p] = 0;
                    ntmp = strip_ends(&mut buf, q);
                    q = p + 1;
                }
                State::Value if c == b';' => {
                    state = State::Name;
                    buf[p] = 0;
                    let value = strip_ends(&mut buf, q);
                    add_param(&mut headers, &buf, ntmp, value);
                    ntmp = None;
                    q = p + 1;
                }
                State::Value if c == b'"' => state = State::Quote,
                State::Quote if c == b'"' => state = State::Value,
                _ => {}
            }
            p += 1;
        }
        match state {
            State::Type => {
                let value = strip_ends(&mut buf, q);
                headers.push(MimeHeader {
                    name: owned(&buf, ntmp, true),
                    value: owned(&buf, value, true),
                    params: Vec::new(),
                });
            }
            State::Value => {
                let value = strip_ends(&mut buf, q);
                add_param(&mut headers, &buf, ntmp, value);
            }
            _ => {}
        }
        // A blank line ends the headers.
        if p == 0 {
            break;
        }
    }
    headers
}

/// `mime_hdr_addparam` to the last header: the name lowercased, the
/// value as it is.
fn add_param(headers: &mut [MimeHeader], buf: &[u8], name: Option<usize>, value: Option<usize>) {
    if let Some(h) = headers.last_mut() {
        h.params
            .push((owned(buf, name, true), owned(buf, value, false)));
    }
}

/// `mime_hdr_find`: the stack sorted by name (a stable sort, names
/// missing first), then the first match, which is the first header of
/// the name in the order read.
fn find_header<'a>(headers: &'a [MimeHeader], name: &[u8]) -> Option<&'a MimeHeader> {
    headers.iter().find(|h| h.name.as_deref() == Some(name))
}

/// `mime_param_find`, as [`find_header`].
fn find_param<'a>(h: &'a MimeHeader, name: &[u8]) -> Option<&'a MimeParam> {
    h.params.iter().find(|p| p.0.as_deref() == Some(name))
}

/// `mime_bound_check`: 0 for no boundary, 1 for a part boundary, 2 for
/// the final one.
fn bound_check(line: &[u8], bound: &[u8]) -> u8 {
    let blen = bound.len();
    if blen + 2 > line.len() || !line.starts_with(b"--") || &line[2..2 + blen] != bound {
        return 0;
    }
    if line.get(blen + 2..blen + 4) == Some(b"--") {
        2
    } else {
        1
    }
}

/// `multi_split(bio, 0, bound, &parts)` over `data` from `pos`, read with
/// `BIO_get_line`: the parts, or `None` where it fails (the input ends
/// before the final boundary, or no part has a line).
fn multi_split(data: &[u8], mut pos: usize, bound: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut parts = Vec::new();
    let mut bpart: Option<Vec<u8>> = None;
    let (mut part, mut first, mut eol) = (0u32, true, false);
    loop {
        let rest = &data[pos.min(data.len())..];
        let max = rest.len().min(MAX_SMLEN - 1);
        let len = rest[..max]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(max, |i| i + 1);
        if len == 0 {
            return None;
        }
        let line = &rest[..len];
        pos += len;
        match bound_check(line, bound) {
            1 => {
                first = true;
                part += 1;
            }
            2 => {
                parts.push(bpart?);
                return Some(parts);
            }
            _ if part != 0 => {
                let (len, next_eol) = strip_eol(line, 0);
                if first {
                    first = false;
                    if let Some(b) = bpart.take() {
                        parts.push(b);
                    }
                    bpart = Some(Vec::new());
                } else if eol {
                    bpart.as_mut()?.extend_from_slice(b"\r\n");
                }
                eol = next_eol;
                bpart.as_mut()?.extend_from_slice(&line[..len]);
            }
            _ => {}
        }
    }
}

/// `b64_read_asn1`'s base64 BIO, then `ASN1_item_d2i_bio`'s read of the
/// first object, for a body of base64 lines alone, which the BIO decodes
/// as one block: the object's encoding. `None` for anything else (a
/// first line the BIO's start scan would skip, other characters, padding
/// before the end, an incomplete group, no whole object of definite
/// length), whose reading is left to libcrypto.
fn b64_object(body: &[u8]) -> Option<Vec<u8>> {
    // The start scan takes the first line when it ends within the first
    // block read.
    body.iter().take(B64_BLOCK_SIZE).position(|&b| b == b'\n')?;
    let (mut n, mut pad) = (0usize, 0usize);
    for &c in body {
        match c {
            b'\r' | b'\n' => {}
            b'=' => pad += 1,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' if pad == 0 => n += 1,
            _ => return None,
        }
    }
    if pad > 2 || (n + pad) % 4 != 0 {
        return None;
    }
    let der = pem::decode_base64(body)?;
    let t = Reader::new(&der).any().ok()?;
    Some(t.raw.to_vec())
}

/// What `SMIME_read_PKCS7` reads: the structure's encoding and, for
/// `multipart/signed`, the content part (`*bcont`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    pub der: Vec<u8>,
    pub content: Option<Vec<u8>>,
}

/// A message whose reading is left to libcrypto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsupported;

/// `SMIME_read_PKCS7(in, &bcont)` of what a file BIO reads: the
/// structure, or `Ok(None)` once the error is raised; [`Unsupported`]
/// when the base64 is not plain lines or the object not whole (the
/// errors of `ASN1_item_d2i_bio` are libcrypto's).
///
/// # Errors
///
/// [`Unsupported`], raising nothing.
pub fn read_pkcs7(data: &[u8]) -> Result<Option<Read>, Unsupported> {
    use asn1_reason as r;
    let fail = |reason| {
        err::raise(err::lib::ASN1, reason);
        Ok(None)
    };
    let mut pos = 0;
    let headers = parse_headers(Source::File, data, &mut pos);
    let Some(hdr) = find_header(&headers, b"content-type") else {
        return fail(r::NO_CONTENT_TYPE);
    };
    let Some(value) = hdr.value.as_deref() else {
        return fail(r::NO_CONTENT_TYPE);
    };
    if value == b"multipart/signed" {
        let Some(bound) = find_param(hdr, b"boundary").and_then(|p| p.1.as_deref()) else {
            return fail(r::NO_MULTIPART_BOUNDARY);
        };
        let Some(mut parts) = multi_split(data, pos, bound).filter(|p| p.len() == 2) else {
            return fail(r::NO_MULTIPART_BODY_FAILURE);
        };
        let sig = parts.pop().unwrap_or_default();
        let content = parts.pop();
        let mut spos = 0;
        let sheaders = parse_headers(Source::Mem, &sig, &mut spos);
        let Some(svalue) = find_header(&sheaders, b"content-type").and_then(|h| h.value.as_deref())
        else {
            return fail(r::NO_SIG_CONTENT_TYPE);
        };
        if svalue != b"application/x-pkcs7-signature" && svalue != b"application/pkcs7-signature" {
            return fail(r::SIG_INVALID_MIME_TYPE);
        }
        let der = b64_object(&sig[spos..]).ok_or(Unsupported)?;
        return Ok(Some(Read { der, content }));
    }
    if value != b"application/x-pkcs7-mime" && value != b"application/pkcs7-mime" {
        return fail(r::INVALID_MIME_TYPE);
    }
    let der = b64_object(&data[pos..]).ok_or(Unsupported)?;
    Ok(Some(Read { der, content: None }))
}

/// `SMIME_text(in, out)` of `content`: what follows its headers when they
/// say `text/plain`, else `None` with the error raised.
pub fn text(content: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 0;
    let headers = parse_headers(Source::Mem, content, &mut pos);
    let Some(value) = find_header(&headers, b"content-type").and_then(|h| h.value.as_deref())
    else {
        err::raise(err::lib::ASN1, asn1_reason::MIME_NO_CONTENT_TYPE);
        return None;
    };
    if value != b"text/plain" {
        err::raise(err::lib::ASN1, asn1_reason::INVALID_MIME_TYPE);
        return None;
    }
    Some(content[pos..].to_vec())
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

    fn header(name: &str, value: Option<&str>, params: &[(&str, Option<&str>)]) -> MimeHeader {
        MimeHeader {
            name: Some(name.as_bytes().to_vec()),
            value: value.map(|v| v.as_bytes().to_vec()),
            params: params
                .iter()
                .map(|(n, v)| {
                    (
                        Some(n.as_bytes().to_vec()),
                        v.map(|v| v.as_bytes().to_vec()),
                    )
                })
                .collect(),
        }
    }

    fn headers_of(data: &[u8]) -> (Vec<MimeHeader>, usize) {
        let mut pos = 0;
        let h = parse_headers(Source::File, data, &mut pos);
        (h, pos)
    }

    // mime_parse_hdr's state machine: parameters, quotes, continuation
    // lines, comments, case, and where the headers end.
    #[test]
    fn headers_as_mime_parse_hdr() {
        let (h, pos) = headers_of(
            b"Content-Type: multipart/signed; protocol=\"application/x-pkcs7-signature\"; \
              micalg=\"sha-256\"; boundary=\"----ABC\"\n\nbody",
        );
        assert_eq!(
            h,
            vec![header(
                "content-type",
                Some("multipart/signed"),
                &[
                    ("protocol", Some("application/x-pkcs7-signature")),
                    ("micalg", Some("sha-256")),
                    ("boundary", Some("----ABC")),
                ],
            )]
        );
        assert_eq!(pos, 112);
        // A quoted single character is no value.
        let (h, _) = headers_of(b"Content-Type: multipart/signed;\n boundary=\"b\"\n\n");
        assert_eq!(
            h,
            vec![header(
                "content-type",
                Some("multipart/signed"),
                &[("boundary", None)]
            )]
        );
        let (h, _) = headers_of(b"A: \"x\"\nB: \"xy\"\n\n");
        assert_eq!(
            h,
            vec![header("a", None, &[]), header("b", Some("xy"), &[])]
        );
        // A comment that closes stays in the value; one left open drops
        // the header.
        let (h, _) = headers_of(b"Content-Type: text/plain (c)\nX: y (open\n\n");
        assert_eq!(h, vec![header("content-type", Some("text/plain (c)"), &[])]);
        let (h, _) = headers_of(b"no colon\nX-A: 1\r\n\r\nmore: 2\n");
        assert_eq!(h, vec![header("x-a", Some("1"), &[])]);
        let (h, pos) = headers_of(b"\r\nContent-Type: a\n");
        assert_eq!(h, Vec::new());
        assert_eq!(pos, 2);
        let (h, _) = headers_of(b"CONTENT-TYPE: TEXT/PLAIN; Charset=UTF-8\n\n");
        assert_eq!(
            h,
            vec![header(
                "content-type",
                Some("text/plain"),
                &[("charset", Some("UTF-8"))]
            )]
        );
        // The first header of a name is the one found.
        let (h, _) = headers_of(b"Content-Type: a\nContent-Type: b\n\n");
        assert_eq!(
            find_header(&h, b"content-type").and_then(|h| h.value.clone()),
            Some(b"a".to_vec())
        );
    }

    #[test]
    fn boundaries_and_parts() {
        assert_eq!(bound_check(b"--b--\n", b"b"), 2);
        assert_eq!(bound_check(b"--b\n", b"b"), 1);
        assert_eq!(bound_check(b"--bc\n", b"b"), 1);
        assert_eq!(bound_check(b"--b-", b"b"), 1);
        assert_eq!(bound_check(b"--", b"b"), 0);
        assert_eq!(bound_check(b"-b\n", b"b"), 0);
        assert_eq!(
            multi_split(b"preamble\n--b\nl1\r\nl2\n--b\nsig\n--b--\n", 0, b"b"),
            Some(vec![b"l1\r\nl2".to_vec(), b"sig".to_vec()])
        );
        assert_eq!(multi_split(b"--b\nl1\n--b\nsig\n", 0, b"b"), None);
        assert_eq!(multi_split(b"--b\n--b--\n", 0, b"b"), None);
        assert_eq!(
            multi_split(b"--b\n\nx\n\n--b--\n", 0, b"b"),
            Some(vec![b"\r\nx\r\n".to_vec()])
        );
    }

    #[test]
    fn base64_bodies() {
        assert_eq!(b64_object(b"MAA=\n"), Some(vec![0x30, 0x00]));
        assert_eq!(b64_object(b"\r\nMA\r\nA=\r\n\r\n"), Some(vec![0x30, 0x00]));
        // No line end in the first block, other characters, a group cut
        // short, padding before the end, no whole object.
        assert_eq!(b64_object(b"MAA="), None);
        assert_eq!(b64_object(b"!!\nMAA=\n"), None);
        assert_eq!(b64_object(b"MAA\n"), None);
        assert_eq!(b64_object(b"MA==\nMAA=\n"), None);
        assert_eq!(b64_object(b"MAE=\n"), None);
        let mut long = vec![b'A'; 1024];
        long.push(b'\n');
        assert_eq!(b64_object(&long), None);
    }

    #[test]
    fn text_parts() {
        assert_eq!(
            text(b"Content-Type: text/plain\r\n\r\nbody\r\n"),
            Some(b"body\r\n".to_vec())
        );
        let mark = err::set_mark();
        assert_eq!(text(b"Content-Type: text/html\r\n\r\nx"), None);
        assert_eq!(
            err::reason_of(err::peek_last()),
            asn1_reason::INVALID_MIME_TYPE
        );
        assert_eq!(text(b"x"), None);
        assert_eq!(
            err::reason_of(err::peek_last()),
            asn1_reason::MIME_NO_CONTENT_TYPE
        );
        err::pop_to_mark(mark);
    }

    #[test]
    fn micalg_names() {
        let mut v = Vec::new();
        micalg(&[672, 1, 2, 64], &mut v);
        assert_eq!(v, b"sha-256,unknown,sha1".to_vec());
    }
}
