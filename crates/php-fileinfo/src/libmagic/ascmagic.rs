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
// Derived from php-src ext/fileinfo/libmagic/ascmagic.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `ascmagic.c`: describes text: the text magic entries over its UTF-8
//! form, then the character code and line terminators.

use super::buffer::Buffer;
use super::file::{cstr, MagicSet, TEXTTEST};
use super::funcs::{file_printf, file_puts, file_replace, file_separator, Arg};
use super::{
    MAGIC_APPLE, MAGIC_CONTINUE, MAGIC_EXTENSION, MAGIC_MIME, MAGIC_MIME_TYPE, MAGIC_NO_CHECK_SOFT,
};

/// `MAXLINELEN`: the longest sane line length.
const MAXLINELEN: usize = 300;

/// `trim_nuls()`: drops trailing NULs, leaving at least one byte.
fn trim_nuls(buf: &[u8]) -> usize {
    let mut n = buf.len();
    while n > 1 && buf[n - 1] == 0 {
        n -= 1;
    }
    n
}

/// `file_printedlen()`.
fn file_printedlen(ms: &MagicSet) -> usize {
    ms.obuf.as_deref().map_or(0, |b| cstr(b).len())
}

/// `file_ascmagic()`.
pub(crate) fn file_ascmagic(ms: &mut MagicSet, b: &Buffer<'_>, text: i32) -> i32 {
    let mut flen = trim_nuls(b.fbuf);
    // Avoid trimming at an odd byte if the original buffer was evenly
    // sized; this avoids losing the last character on UTF-16 LE text.
    if flen & 1 != 0 && b.flen() & 1 == 0 {
        flen += 1;
    }
    let bb = b.sub(&b.fbuf[..flen]);
    // If file doesn't look like any sort of text, give up.
    let e = super::encoding::file_encoding(ms, &bb);
    if e.rv == 0 {
        return 0;
    }
    file_ascmagic_with_encoding(
        ms,
        &bb,
        &e.ubuf,
        e.code.unwrap_or_default(),
        e.ftype.unwrap_or_default(),
        text,
    )
}

/// `file_ascmagic_with_encoding()`.
#[allow(clippy::too_many_lines)]
pub(crate) fn file_ascmagic_with_encoding(
    ms: &mut MagicSet,
    b: &Buffer<'_>,
    ubuf: &[u32],
    code: &[u8],
    ftype: &[u8],
    text: i32,
) -> i32 {
    let mime = ms.flags & MAGIC_MIME;
    let mut need_separator = false;
    let mut executable = false;
    let ulen = ubuf.len();

    // If we have fewer than 2 bytes, give up.
    if trim_nuls(b.fbuf) <= 1 {
        return 0;
    }

    if ulen > 0 && ms.flags & MAGIC_NO_CHECK_SOFT == 0 {
        // Convert ubuf to UTF-8 and try text soft magic.
        let Some(utf8) = encode_utf8(ubuf) else {
            return 0;
        };
        let bb = b.sub(&utf8);
        let mut rv = super::softmagic::file_softmagic(ms, &bb, i32::from(TEXTTEST), text);
        if rv == 0 {
            rv = -1;
        } else {
            need_separator = true;
        }
        if ms.flags & (MAGIC_APPLE | MAGIC_EXTENSION) != 0 {
            return i32::from(rv != -1);
        }
    }
    if ms.flags & (MAGIC_APPLE | MAGIC_EXTENSION) != 0 {
        return 0;
    }

    // Now try to discover other details about the file.
    let (mut n_crlf, mut n_lf, mut n_cr, mut n_nel) = (0usize, 0usize, 0usize, 0usize);
    let mut seen_cr = false;
    let mut last_line_end = usize::MAX;
    let mut has_long_lines = 0usize;
    let mut has_escapes = false;
    let mut has_backspace = false;
    for (i, &c) in ubuf.iter().enumerate() {
        if c == u32::from(b'\n') {
            if seen_cr {
                n_crlf += 1;
            } else {
                n_lf += 1;
            }
            last_line_end = i;
        } else if seen_cr {
            n_cr += 1;
        }
        seen_cr = c == u32::from(b'\r');
        if seen_cr {
            last_line_end = i;
        }
        if c == 0x85 {
            // X3.64/ECMA-43 "next line" character.
            n_nel += 1;
            last_line_end = i;
        }
        // If this line is _longer_ than MAXLINELEN, remember it.
        if i > last_line_end.wrapping_add(MAXLINELEN) {
            let ll = i.wrapping_sub(last_line_end);
            if ll > has_long_lines {
                has_long_lines = ll;
            }
        }
        if c == 0x1b {
            has_escapes = true;
        }
        if c == 0x08 {
            has_backspace = true;
        }
    }
    if seen_cr && n_cr == 0 && n_crlf == 0 {
        n_cr += 1;
    }

    if ftype == b"binary" {
        return 0;
    }
    let len = file_printedlen(ms);
    if mime != 0 {
        if mime & MAGIC_MIME_TYPE != 0 {
            if len != 0 {
                // Softmagic printed something: we are either done, or we
                // need a separator.
                if ms.flags & MAGIC_CONTINUE == 0 {
                    return 1;
                }
                if need_separator && file_separator(ms) == -1 {
                    return -1;
                }
            }
            if file_puts(ms, b"text/plain") == -1 {
                return -1;
            }
        }
        return 1;
    }

    if len != 0 {
        match file_replace(ms, b" text$", b", ") {
            0 => match file_replace(ms, b" text executable$", b", ") {
                0 => {
                    if file_puts(ms, b", ") == -1 {
                        return -1;
                    }
                }
                -1 => return -1,
                _ => executable = true,
            },
            -1 => return -1,
            _ => {}
        }
    }
    let mut out: Vec<&[u8]> = vec![code, b" ", ftype];
    if executable {
        out.push(b" executable");
    }
    for p in out {
        if file_puts(ms, p) == -1 {
            return -1;
        }
    }
    if has_long_lines != 0
        && file_printf(
            ms,
            b", with very long lines (%zu)",
            &[Arg::Int(i64::try_from(has_long_lines).unwrap_or(i64::MAX))],
        ) == -1
    {
        return -1;
    }
    // Only report line terminators if we find one other than LF, or if we
    // find none at all.
    let none = n_crlf == 0 && n_cr == 0 && n_nel == 0 && n_lf == 0;
    if none || n_crlf != 0 || n_cr != 0 || n_nel != 0 {
        let mut s: Vec<u8> = b", with".to_vec();
        if none {
            s.extend_from_slice(b" no");
        } else {
            if n_crlf != 0 {
                s.extend_from_slice(b" CRLF");
                if n_cr != 0 || n_lf != 0 || n_nel != 0 {
                    s.push(b',');
                }
            }
            if n_cr != 0 {
                s.extend_from_slice(b" CR");
                if n_lf != 0 || n_nel != 0 {
                    s.push(b',');
                }
            }
            if n_lf != 0 {
                s.extend_from_slice(b" LF");
                if n_nel != 0 {
                    s.push(b',');
                }
            }
            if n_nel != 0 {
                s.extend_from_slice(b" NEL");
            }
        }
        s.extend_from_slice(b" line terminators");
        if file_puts(ms, &s) == -1 {
            return -1;
        }
    }
    if has_escapes && file_puts(ms, b", with escape sequences") == -1 {
        return -1;
    }
    if has_backspace && file_puts(ms, b", with overstriking") == -1 {
        return -1;
    }
    1
}

/// `encode_utf8()`: `None` for a value no UTF-8 form holds.
#[allow(clippy::cast_possible_truncation)]
fn encode_utf8(ubuf: &[u32]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(ubuf.len() * 2);
    for &u in ubuf {
        let n = match u {
            0..=0x7f => {
                out.push(u as u8);
                continue;
            }
            0x80..=0x7ff => {
                out.push(((u >> 6) + 0xc0) as u8);
                1
            }
            0x800..=0xffff => {
                out.push(((u >> 12) + 0xe0) as u8);
                2
            }
            0x1_0000..=0x1f_ffff => {
                out.push(((u >> 18) + 0xf0) as u8);
                3
            }
            0x20_0000..=0x3ff_ffff => {
                out.push(((u >> 24) + 0xf8) as u8);
                4
            }
            0x400_0000..=0x7fff_ffff => {
                out.push(((u >> 30) + 0xfc) as u8);
                5
            }
            // Invalid character.
            _ => return None,
        };
        for k in (0..n).rev() {
            out.push((((u >> (6 * k)) & 0x3f) + 0x80) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_encoding() {
        assert_eq!(
            encode_utf8(&[0x41, 0xe9, 0x20ac, 0x1f600]).unwrap(),
            "A\u{e9}\u{20ac}\u{1f600}".as_bytes()
        );
        assert!(encode_utf8(&[0x8000_0000]).is_none());
        assert_eq!(trim_nuls(b"ab\0\0"), 2);
        assert_eq!(trim_nuls(b"\0\0"), 1);
    }
}
