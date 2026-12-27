// Copyright (c) 2019 Christos Zoulas
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE NETBSD FOUNDATION, INC. AND CONTRIBUTORS
// ``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
// TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
// PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE FOUNDATION OR CONTRIBUTORS
// BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Derived from php-src ext/fileinfo/libmagic/is_csv.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `is_csv.c`: comma-separated values.

use super::buffer::Buffer;
use super::file::MagicSet;
use super::funcs::{file_printf, file_puts, Arg};
use super::{MAGIC_APPLE, MAGIC_EXTENSION, MAGIC_MIME, MAGIC_MIME_ENCODING};

/// `CSV_LINES`: only this many lines are checked.
const CSV_LINES: usize = 10;

/// `eatquote()`: the position after the closing quote.
fn eatquote(s: &[u8], mut uc: usize) -> usize {
    let mut quote = false;
    while uc < s.len() {
        let c = s[uc];
        uc += 1;
        if c != b'"' {
            // We already got one, done.
            if quote {
                return uc - 1;
            }
            continue;
        }
        // quote-quote escapes; else the first quote.
        quote = !quote;
    }
    s.len()
}

/// `csv_parse()`.
fn csv_parse(s: &[u8]) -> bool {
    let (mut nf, mut tf, mut nl) = (0usize, 0usize, 0usize);
    let mut uc = 0;
    while uc < s.len() {
        let c = s[uc];
        uc += 1;
        match c {
            // Eat until the matching quote.
            b'"' => uc = eatquote(s, uc),
            b',' => nf += 1,
            b'\n' => {
                nl += 1;
                if nl == CSV_LINES {
                    return tf > 1 && tf == nf;
                }
                if tf == 0 {
                    // First time and no fields, give up.
                    if nf == 0 {
                        return false;
                    }
                    // First time, set the number of fields.
                    tf = nf;
                } else if tf != nf {
                    // Field number mismatch, we are done.
                    return false;
                }
                nf = 0;
            }
            _ => {}
        }
    }
    tf >= 1 && nl >= 2
}

/// `file_is_csv()`.
pub(crate) fn file_is_csv(
    ms: &mut MagicSet,
    b: &Buffer<'_>,
    looks_text: i32,
    code: Option<&[u8]>,
) -> i32 {
    let mime = ms.flags & MAGIC_MIME;
    if looks_text == 0 {
        return 0;
    }
    if ms.flags & (MAGIC_APPLE | MAGIC_EXTENSION) != 0 {
        return 0;
    }
    if !csv_parse(b.fbuf) {
        return 0;
    }
    if mime == MAGIC_MIME_ENCODING {
        return 1;
    }
    if mime != 0 {
        if file_puts(ms, b"text/csv") == -1 {
            return -1;
        }
        return 1;
    }
    let (c, sp): (&[u8], &[u8]) = match code {
        Some(c) => (c, b" "),
        None => (b"", b""),
    };
    if file_printf(ms, b"CSV %s%stext", &[Arg::Str(c), Arg::Str(sp)]) == -1 {
        return -1;
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        assert!(csv_parse(b"a,b\nc,d\n"));
        assert!(!csv_parse(b"a,b\nc\n"));
        assert!(csv_parse(b"\"a,\"\"x\",b\nc,d\n"));
        assert!(!csv_parse(b"ab\ncd\n"));
    }
}
