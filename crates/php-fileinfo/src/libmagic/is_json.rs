// Copyright (c) 2018 Christos Zoulas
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
// Derived from php-src ext/fileinfo/libmagic/is_json.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `is_json.c`: JSON and newline-delimited JSON.

use super::buffer::Buffer;
use super::file::MagicSet;
use super::funcs::file_puts;
use super::{MAGIC_APPLE, MAGIC_EXTENSION, MAGIC_MIME, MAGIC_MIME_ENCODING};

const JSON_ARRAY: usize = 0;
const JSON_CONSTANT: usize = 1;
const JSON_NUMBER: usize = 2;
const JSON_OBJECT: usize = 3;
const JSON_STRING: usize = 4;
const JSON_ARRAYN: usize = 5;
const JSON_MAX: usize = 6;

fn json_isspace(c: u8) -> bool {
    matches!(c, b' ' | b'\n' | b'\r' | b'\t')
}

fn json_skip_space(s: &[u8], mut uc: usize) -> usize {
    while uc < s.len() && json_isspace(s[uc]) {
        uc += 1;
    }
    uc
}

/// `json_parse_string()`: after the opening quote.
fn json_parse_string(s: &[u8], ucp: &mut usize) -> bool {
    let ue = s.len();
    let mut uc = *ucp;
    'out: {
        while uc < ue {
            let c = s[uc];
            uc += 1;
            match c {
                0 => break 'out,
                b'\\' => {
                    if uc == ue {
                        break 'out;
                    }
                    let e = s[uc];
                    uc += 1;
                    match e {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                        b'u' => {
                            if ue - uc < 4 {
                                uc = ue;
                                break 'out;
                            }
                            for _ in 0..4 {
                                let x = s[uc];
                                uc += 1;
                                if !x.is_ascii_hexdigit() {
                                    break 'out;
                                }
                            }
                        }
                        _ => break 'out,
                    }
                }
                b'"' => {
                    *ucp = uc;
                    return true;
                }
                _ => {}
            }
        }
    }
    *ucp = uc;
    false
}

fn json_parse_array(s: &[u8], ucp: &mut usize, st: &mut [usize; JSON_MAX], lvl: usize) -> bool {
    let ue = s.len();
    let mut uc = *ucp;
    while uc < ue {
        uc = json_skip_space(s, uc);
        if uc == ue {
            break;
        }
        if s[uc] != b']' {
            if !json_parse(s, &mut uc, st, lvl + 1) {
                break;
            }
            if uc == ue {
                break;
            }
            if s[uc] == b',' {
                uc += 1;
                continue;
            }
            if s[uc] != b']' {
                break;
            }
        }
        st[JSON_ARRAYN] += 1;
        *ucp = uc + 1;
        return true;
    }
    *ucp = uc;
    false
}

fn json_parse_object(s: &[u8], ucp: &mut usize, st: &mut [usize; JSON_MAX], lvl: usize) -> bool {
    let ue = s.len();
    let mut uc = *ucp;
    while uc < ue {
        uc = json_skip_space(s, uc);
        if uc == ue {
            break;
        }
        if s[uc] == b'}' {
            *ucp = uc + 1;
            return true;
        }
        let c = s[uc];
        uc += 1;
        if c != b'"' {
            break;
        }
        if !json_parse_string(s, &mut uc) {
            break;
        }
        uc = json_skip_space(s, uc);
        if uc == ue {
            break;
        }
        let c = s[uc];
        uc += 1;
        if c != b':' {
            break;
        }
        if !json_parse(s, &mut uc, st, lvl + 1) {
            break;
        }
        if uc == ue {
            break;
        }
        let c = s[uc];
        uc += 1;
        match c {
            b',' => {}
            b'}' => {
                *ucp = uc;
                return true;
            }
            _ => {
                *ucp = uc - 1;
                return false;
            }
        }
    }
    *ucp = uc;
    false
}

fn json_parse_number(s: &[u8], ucp: &mut usize) -> bool {
    let ue = s.len();
    let mut uc = *ucp;
    let mut got = false;
    if uc == ue {
        return false;
    }
    'out: {
        if s[uc] == b'-' {
            uc += 1;
        }
        while uc < ue && s[uc].is_ascii_digit() {
            got = true;
            uc += 1;
        }
        if uc == ue {
            break 'out;
        }
        if s[uc] == b'.' {
            uc += 1;
        }
        while uc < ue && s[uc].is_ascii_digit() {
            got = true;
            uc += 1;
        }
        if uc == ue {
            break 'out;
        }
        if got && (s[uc] == b'e' || s[uc] == b'E') {
            uc += 1;
            got = false;
            if uc == ue {
                break 'out;
            }
            if s[uc] == b'+' || s[uc] == b'-' {
                uc += 1;
            }
            while uc < ue && s[uc].is_ascii_digit() {
                got = true;
                uc += 1;
            }
        }
    }
    *ucp = uc;
    got
}

/// `json_parse_const()`: after the first letter of `word`; a constant cut
/// short by the end of the data still counts.
fn json_parse_const(s: &[u8], ucp: &mut usize, word: &[u8]) -> bool {
    let ue = s.len();
    let start = *ucp;
    *ucp = (*ucp + word.len() - 1).min(ue);
    for (uc, &w) in (start..).zip(&word[1..]) {
        if uc >= ue {
            break;
        }
        if s[uc] != w {
            return false;
        }
    }
    true
}

/// `json_parse()`: at level 0, 1 for JSON, 2 for newline-delimited JSON.
fn json_parse(s: &[u8], ucp: &mut usize, st: &mut [usize; JSON_MAX], lvl: usize) -> bool {
    json_parse_level(s, ucp, st, lvl) != 0
}

fn json_parse_level(s: &[u8], ucp: &mut usize, st: &mut [usize; JSON_MAX], lvl: usize) -> i32 {
    let ue = s.len();
    let mut uc = json_skip_space(s, *ucp);
    let ouc = uc;
    let mut rv = false;
    if uc != ue {
        // Avoid recursion.
        if lvl > 500 {
            return 0;
        }
        let c = s[uc];
        uc += 1;
        let t = match c {
            b'"' => {
                rv = json_parse_string(s, &mut uc);
                JSON_STRING
            }
            b'[' => {
                rv = json_parse_array(s, &mut uc, st, lvl + 1);
                JSON_ARRAY
            }
            b'{' => {
                rv = json_parse_object(s, &mut uc, st, lvl + 1);
                JSON_OBJECT
            }
            b't' => {
                rv = json_parse_const(s, &mut uc, b"true");
                JSON_CONSTANT
            }
            b'f' => {
                rv = json_parse_const(s, &mut uc, b"false");
                JSON_CONSTANT
            }
            b'n' => {
                rv = json_parse_const(s, &mut uc, b"null");
                JSON_CONSTANT
            }
            _ => {
                uc -= 1;
                rv = json_parse_number(s, &mut uc);
                JSON_NUMBER
            }
        };
        if rv {
            st[t] += 1;
        }
        uc = json_skip_space(s, uc);
    }
    *ucp = uc;
    if lvl == 0 {
        if !rv {
            return 0;
        }
        let has = st[JSON_ARRAYN] != 0 || st[JSON_OBJECT] != 0;
        if uc == ue {
            return i32::from(has);
        }
        if s[ouc] == s[uc] && json_parse(s, &mut uc, st, 1) {
            let has = st[JSON_ARRAYN] != 0 || st[JSON_OBJECT] != 0;
            return if has { 2 } else { 0 };
        }
        return 0;
    }
    i32::from(rv)
}

/// `file_is_json()`.
pub(crate) fn file_is_json(ms: &mut MagicSet, b: &Buffer<'_>) -> i32 {
    let mime = ms.flags & MAGIC_MIME;
    if ms.flags & (MAGIC_APPLE | MAGIC_EXTENSION) != 0 {
        return 0;
    }
    let mut st = [0usize; JSON_MAX];
    let mut uc = 0;
    let jt = json_parse_level(b.fbuf, &mut uc, &mut st, 0);
    if jt == 0 {
        return 0;
    }
    if mime == MAGIC_MIME_ENCODING {
        return 1;
    }
    let out: &[u8] = match (mime != 0, jt == 1) {
        (true, true) => b"application/json",
        (true, false) => b"application/x-ndjson",
        (false, true) => b"JSON text data",
        (false, false) => b"New Line Delimited JSON text data",
    };
    if file_puts(ms, out) == -1 {
        return -1;
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jt(s: &[u8]) -> i32 {
        let mut st = [0; JSON_MAX];
        let mut uc = 0;
        json_parse_level(s, &mut uc, &mut st, 0)
    }

    #[test]
    fn detects() {
        assert_eq!(jt(b"{\"a\": [1, 2.5e3, true, null]}"), 1);
        assert_eq!(jt(b"{}\n{}\n"), 2);
        assert_eq!(jt(b"[1, 2"), 0);
        assert_eq!(jt(b"42"), 0);
        assert_eq!(jt(b"{\"a\": tr"), 0);
        assert_eq!(jt(b"[tr"), 0);
    }
}
