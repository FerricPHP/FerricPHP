// Copyright (c) Ian F. Darwin 1986-1995.
// Software written by Ian F. Darwin and others;
// maintained 1995-present by Christos Zoulas and others.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice immediately at the beginning of the file, without modification,
//    this list of conditions, and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND
// ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE FOR
// ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
// OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
// HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
// LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
// OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
// SUCH DAMAGE.
//
// Derived from php-src ext/fileinfo/libmagic/encoding.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `encoding.c`: which character code a buffer's text is in.

use super::buffer::Buffer;
use super::file::MagicSet;

/// What [`file_encoding`] found.
#[derive(Debug, Clone)]
pub(crate) struct Encoding {
    /// 1 when the data looks like text.
    pub(crate) rv: i32,
    /// `code` (`None` only when the buffer is `NULL`).
    pub(crate) code: Option<&'static [u8]>,
    /// `code_mime`.
    pub(crate) code_mime: &'static [u8],
    /// `type`.
    pub(crate) ftype: Option<&'static [u8]>,
    /// `ubuf`/`ulen`: the text as one code point per character.
    pub(crate) ubuf: Vec<u32>,
}

/// `F`: character never appears in text.
const F: u8 = 0;
/// `T`: character appears in plain ASCII text.
const T: u8 = 1;
/// `I`: character appears in ISO-8859 text.
const I: u8 = 2;
/// `X`: character appears in non-ISO extended ASCII (Mac, IBM PC).
const X: u8 = 3;

/// `text_chars[]`.  SUB (^Z) was EOF in DOS; NEL (0x85) is white space in
/// ECMAScript.
#[rustfmt::skip]
pub(crate) const TEXT_CHARS: [u8; 256] = [
    // BEL BS HT LF VT FF CR
    F, F, F, F, F, F, F, T, T, T, T, T, T, T, F, F, // 0x0X
    // SUB ESC
    F, F, F, F, F, F, F, F, F, F, T, T, F, F, F, F, // 0x1X
    T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, // 0x2X
    T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, // 0x3X
    T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, // 0x4X
    T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, // 0x5X
    T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, // 0x6X
    T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, F, // 0x7X
    // NEL
    X, X, X, X, X, T, X, X, X, X, X, X, X, X, X, X, // 0x8X
    X, X, X, X, X, X, X, X, X, X, X, X, X, X, X, X, // 0x9X
    I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, // 0xaX
    I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, // 0xbX
    I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, // 0xcX
    I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, // 0xdX
    I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, // 0xeX
    I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, I, // 0xfX
];

/// `file_encoding()`: classifies the first `encoding_max` bytes of `b`.
pub(crate) fn file_encoding(ms: &MagicSet, b: &Buffer<'_>) -> Encoding {
    let mut buf = b.fbuf;
    if buf.len() > ms.encoding_max {
        buf = &buf[..ms.encoding_max];
    }
    let mut e = Encoding {
        rv: 1,
        code: Some(b"unknown"),
        code_mime: b"binary",
        ftype: Some(b"text"),
        ubuf: Vec::with_capacity(buf.len() + 1),
    };
    let ub = &mut e.ubuf;
    if looks(buf, ub, |t| t != T) {
        if looks_utf7(buf, ub) > 0 {
            e.code = Some(b"Unicode text, UTF-7");
            e.code_mime = b"utf-7";
        } else {
            e.code = Some(b"ASCII");
            e.code_mime = b"us-ascii";
        }
    } else if looks_utf8_with_bom(buf, ub) > 0 {
        e.code = Some(b"Unicode text, UTF-8 (with BOM)");
        e.code_mime = b"utf-8";
    } else if file_looks_utf8(buf, Some(ub)) > 1 {
        e.code = Some(b"Unicode text, UTF-8");
        e.code_mime = b"utf-8";
    } else if let t @ 1..=2 = looks_ucs32(buf, ub) {
        if t == 1 {
            e.code = Some(b"Unicode text, UTF-32, little-endian");
            e.code_mime = b"utf-32le";
        } else {
            e.code = Some(b"Unicode text, UTF-32, big-endian");
            e.code_mime = b"utf-32be";
        }
    } else if let t @ 1..=2 = looks_ucs16(buf, ub) {
        if t == 1 {
            e.code = Some(b"Unicode text, UTF-16, little-endian");
            e.code_mime = b"utf-16le";
        } else {
            e.code = Some(b"Unicode text, UTF-16, big-endian");
            e.code_mime = b"utf-16be";
        }
    } else if looks(buf, ub, |t| t != T && t != I) {
        e.code = Some(b"ISO-8859");
        e.code_mime = b"iso-8859-1";
    } else if looks(buf, ub, |t| t != T && t != I && t != X) {
        e.code = Some(b"Non-ISO extended-ASCII");
        e.code_mime = b"unknown-8bit";
    } else {
        let nbuf: Vec<u8> = buf
            .iter()
            .map(|&c| EBCDIC_TO_ASCII[usize::from(c)])
            .collect();
        if looks(&nbuf, ub, |t| t != T) {
            e.code = Some(b"EBCDIC");
            e.code_mime = b"ebcdic";
        } else if looks(&nbuf, ub, |t| t != T && t != I) {
            e.code = Some(b"International EBCDIC");
            e.code_mime = b"ebcdic";
        } else {
            // Doesn't look like text at all.
            e.rv = 0;
            e.ftype = Some(b"binary");
        }
    }
    e
}

/// `LOOKS()`: `looks_ascii`, `looks_latin1`, `looks_extended`.
fn looks(buf: &[u8], ubuf: &mut Vec<u32>, bad: impl Fn(u8) -> bool) -> bool {
    ubuf.clear();
    for &c in buf {
        if bad(TEXT_CHARS[usize::from(c)]) {
            return false;
        }
        ubuf.push(u32::from(c));
    }
    true
}

// From https://golang.org/src/unicode/utf8/utf8.go.
const XX: u8 = 0xF1; // invalid: size 1
const AS: u8 = 0xF0; // ASCII: size 1
const S1: u8 = 0x02; // accept 0, size 2
const S2: u8 = 0x13; // accept 1, size 3
const S3: u8 = 0x03; // accept 0, size 3
const S4: u8 = 0x23; // accept 2, size 3
const S5: u8 = 0x34; // accept 3, size 4
const S6: u8 = 0x04; // accept 0, size 4
const S7: u8 = 0x44; // accept 4, size 4

/// `first[]`: information about the first byte of a UTF-8 sequence.
#[rustfmt::skip]
const FIRST: [u8; 256] = [
    AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS,
    AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS,
    AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS,
    AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS,
    AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS,
    AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS,
    AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS,
    AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS, AS,
    XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX,
    XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX,
    XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX,
    XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX,
    XX, XX, S1, S1, S1, S1, S1, S1, S1, S1, S1, S1, S1, S1, S1, S1,
    S1, S1, S1, S1, S1, S1, S1, S1, S1, S1, S1, S1, S1, S1, S1, S1,
    S2, S3, S3, S3, S3, S3, S3, S3, S3, S3, S3, S3, S3, S4, S3, S3,
    S5, S6, S6, S6, S7, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX, XX,
];

/// `accept_ranges[]`: the valid second bytes, (lo, hi).
const ACCEPT_RANGES: [(u8, u8); 16] = [
    (0x80, 0xBF),
    (0xA0, 0xBF),
    (0x80, 0x9F),
    (0x90, 0xBF),
    (0x80, 0x8F),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
];

/// `file_looks_utf8()`: -1 invalid UTF-8, 0 odd control characters, 1
/// 7-bit text, 2 UTF-8 text.  Decodes into `ubuf` when given.
pub(crate) fn file_looks_utf8(buf: &[u8], mut ubuf: Option<&mut Vec<u32>>) -> i32 {
    let mut gotone = false;
    let mut ctrl = false;
    if let Some(u) = ubuf.as_deref_mut() {
        u.clear();
    }
    let n = buf.len();
    let mut i = 0;
    'done: while i < n {
        let b = buf[i];
        if b & 0x80 == 0 {
            // Plain ASCII; still reject weird control characters.
            if TEXT_CHARS[usize::from(b)] != T {
                ctrl = true;
            }
            if let Some(u) = ubuf.as_deref_mut() {
                u.push(u32::from(b));
            }
        } else if b & 0x40 == 0 {
            // 10xxxxxx never 1st byte.
            return -1;
        } else {
            // 11xxxxxx begins UTF-8.
            let x = FIRST[usize::from(b)];
            let ar = ACCEPT_RANGES[usize::from(x >> 4)];
            if x == XX {
                return -1;
            }
            let (mut c, following) = if b & 0x20 == 0 {
                (u32::from(b & 0x1f), 1)
            } else if b & 0x10 == 0 {
                (u32::from(b & 0x0f), 2)
            } else if b & 0x08 == 0 {
                (u32::from(b & 0x07), 3)
            } else if b & 0x04 == 0 {
                (u32::from(b & 0x03), 4)
            } else if b & 0x02 == 0 {
                (u32::from(b & 0x01), 5)
            } else {
                return -1;
            };
            for k in 0..following {
                i += 1;
                if i >= n {
                    break 'done;
                }
                let d = buf[i];
                if k == 0 && (d < ar.0 || d > ar.1) {
                    return -1;
                }
                if d & 0x80 == 0 || d & 0x40 != 0 {
                    return -1;
                }
                c = (c << 6) + u32::from(d & 0x3f);
            }
            if let Some(u) = ubuf.as_deref_mut() {
                u.push(c);
            }
            gotone = true;
        }
        i += 1;
    }
    if ctrl {
        0
    } else if gotone {
        2
    } else {
        1
    }
}

/// `looks_utf8_with_BOM()`.
fn looks_utf8_with_bom(buf: &[u8], ubuf: &mut Vec<u32>) -> i32 {
    if buf.len() > 3 && buf[..3] == [0xef, 0xbb, 0xbf] {
        file_looks_utf8(&buf[3..], Some(ubuf))
    } else {
        -1
    }
}

/// `looks_utf7()`.
fn looks_utf7(buf: &[u8], ubuf: &mut Vec<u32>) -> i32 {
    if buf.len() > 4 && buf[0] == b'+' && buf[1] == b'/' && buf[2] == b'v' {
        if matches!(buf[3], b'8' | b'9' | b'+' | b'/') {
            ubuf.clear();
            1
        } else {
            -1
        }
    } else {
        -1
    }
}

/// `looks_ucs16()`: 1 little-endian, 2 big-endian, 0 not UTF-16.
fn looks_ucs16(bf: &[u8], ubf: &mut Vec<u32>) -> i32 {
    if bf.len() < 2 {
        return 0;
    }
    let bigend = if bf[0] == 0xff && bf[1] == 0xfe {
        false
    } else if bf[0] == 0xfe && bf[1] == 0xff {
        true
    } else {
        return 0;
    };
    ubf.clear();
    let mut hi: u32 = 0;
    let mut i = 2;
    while i + 1 < bf.len() {
        let mut uc = if bigend {
            u32::from(bf[i + 1]) | (u32::from(bf[i]) << 8)
        } else {
            u32::from(bf[i]) | (u32::from(bf[i + 1]) << 8)
        };
        uc &= 0xffff;
        if uc == 0xfffe || uc == 0xffff || (0xfdd0..=0xfdef).contains(&uc) {
            return 0;
        }
        if hi != 0 {
            if !(0xdc00..=0xdfff).contains(&uc) {
                return 0;
            }
            uc = 0x10000 + 0x400 * (hi - 1) + (uc - 0xdc00);
            hi = 0;
        }
        if uc < 128 && TEXT_CHARS[uc as usize] != T {
            return 0;
        }
        ubf.push(uc);
        if (0xd800..=0xdbff).contains(&uc) {
            hi = uc - 0xd800 + 1;
        }
        if (0xdc00..=0xdfff).contains(&uc) {
            return 0;
        }
        i += 2;
    }
    1 + i32::from(bigend)
}

/// `looks_ucs32()`: 1 little-endian, 2 big-endian, 0 not UTF-32.
fn looks_ucs32(bf: &[u8], ubf: &mut Vec<u32>) -> i32 {
    if bf.len() < 4 {
        return 0;
    }
    let bigend = if bf[..4] == [0xff, 0xfe, 0, 0] {
        false
    } else if bf[..4] == [0, 0, 0xfe, 0xff] {
        true
    } else {
        return 0;
    };
    ubf.clear();
    let mut i = 4;
    while i + 3 < bf.len() {
        let w = [bf[i], bf[i + 1], bf[i + 2], bf[i + 3]];
        let u = if bigend {
            u32::from_be_bytes(w)
        } else {
            u32::from_le_bytes(w)
        };
        ubf.push(u);
        if u == 0xfffe {
            return 0;
        }
        if u < 128 && TEXT_CHARS[u as usize] != T {
            return 0;
        }
        i += 4;
    }
    1 + i32::from(bigend)
}

/// `ebcdic_to_ascii[]`: EBCDIC to (8-bit extended) ASCII as in the
/// rationale for dd(1) in draft 11.2 of POSIX P1003.2.
#[rustfmt::skip]
const EBCDIC_TO_ASCII: [u8; 256] = [
      0,   1,   2,   3, 156,   9, 134, 127, 151, 141, 142,  11,  12,  13,  14,  15,
     16,  17,  18,  19, 157, 133,   8, 135,  24,  25, 146, 143,  28,  29,  30,  31,
    128, 129, 130, 131, 132,  10,  23,  27, 136, 137, 138, 139, 140,   5,   6,   7,
    144, 145,  22, 147, 148, 149, 150,   4, 152, 153, 154, 155,  20,  21, 158,  26,
    b' ', 160, 161, 162, 163, 164, 165, 166, 167, 168, 213, b'.', b'<', b'(', b'+', b'|',
    b'&', 169, 170, 171, 172, 173, 174, 175, 176, 177, b'!', b'$', b'*', b')', b';', b'~',
    b'-', b'/', 178, 179, 180, 181, 182, 183, 184, 185, 203, b',', b'%', b'_', b'>', b'?',
    186, 187, 188, 189, 190, 191, 192, 193, 194, b'`', b':', b'#', b'@', b'\'', b'=', b'"',
    195, b'a', b'b', b'c', b'd', b'e', b'f', b'g', b'h', b'i', 196, 197, 198, 199, 200, 201,
    202, b'j', b'k', b'l', b'm', b'n', b'o', b'p', b'q', b'r', b'^', 204, 205, 206, 207, 208,
    209, 229, b's', b't', b'u', b'v', b'w', b'x', b'y', b'z', 210, 211, 212, b'[', 214, 215,
    216, 217, 218, 219, 220, 221, 222, 223, 224, 225, 226, 227, 228, b']', 230, 231,
    b'{', b'A', b'B', b'C', b'D', b'E', b'F', b'G', b'H', b'I', 232, 233, 234, 235, 236, 237,
    b'}', b'J', b'K', b'L', b'M', b'N', b'O', b'P', b'Q', b'R', 238, 239, 240, 241, 242, 243,
    b'\\', 159, b'S', b'T', b'U', b'V', b'W', b'X', b'Y', b'Z', 244, 245, 246, 247, 248, 249,
    b'0', b'1', b'2', b'3', b'4', b'5', b'6', b'7', b'8', b'9', 250, 251, 252, 253, 254, 255,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8() {
        assert_eq!(file_looks_utf8(b"abc", None), 1);
        assert_eq!(file_looks_utf8("h\u{e9}".as_bytes(), None), 2);
        assert_eq!(file_looks_utf8(b"\x80", None), -1);
        assert_eq!(file_looks_utf8(b"a\x01", None), 0);
        let mut u = Vec::new();
        assert_eq!(file_looks_utf8("\u{20ac}".as_bytes(), Some(&mut u)), 2);
        assert_eq!(u, [0x20ac]);
    }

    #[test]
    fn ucs() {
        let mut u = Vec::new();
        assert_eq!(looks_ucs16(b"\xff\xfeh\0i\0", &mut u), 1);
        assert_eq!(u, [u32::from(b'h'), u32::from(b'i')]);
        assert_eq!(looks_ucs16(b"\xfe\xff\0h", &mut u), 2);
        assert_eq!(looks_ucs32(b"\xff\xfe\0\0h\0\0\0", &mut u), 1);
    }
}
