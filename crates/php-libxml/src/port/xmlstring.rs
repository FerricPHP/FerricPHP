// Derived from libxml2 2.9.14 xmlstring.c. Similarity metric to original: 0%
//   Copyright (C) 1998-2012 Daniel Veillard. All Rights Reserved. Author: Daniel Veillard <daniel@veillard.com>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! libxml2's UTF-8 string helpers: `xmlGetUTF8Char`, `xmlUTF8Strlen`,
//! `xmlUTF8Strsize`, `xmlUTF8Strndup`, `xmlUTF8Strpos` and
//! `xmlUTF8Strsub`.
//!
//! The strings are C strings: each function reads its input up to the
//! first NUL byte. Like the C code, the helpers trust a lead byte's count
//! of continuation bytes rather than checking for shortest forms or
//! surrogates; the results are the C ones, invalid input included.

/// The C string `s` points at: its bytes up to the first NUL.
fn cstr(s: &[u8]) -> &[u8] {
    match s.iter().position(|&b| b == 0) {
        Some(n) => &s[..n],
        None => s,
    }
}

/// `s[i]`, with the C string's terminating NUL at and past its end.
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// `xmlGetUTF8Char(utf, &len)` with `len` the length of `utf`: the code
/// point and its length in bytes, or `None` where C returns -1.
#[must_use]
pub fn get_utf8_char(utf: &[u8]) -> Option<(u32, usize)> {
    let avail = utf.len();
    let c = u32::from(*utf.first()?);
    if c & 0x80 == 0 {
        return Some((c, 1));
    }
    if avail < 2 || utf[1] & 0xc0 != 0x80 {
        return None;
    }
    if c & 0xe0 != 0xe0 {
        return Some(((c & 0x1f) << 6 | u32::from(utf[1] & 0x3f), 2));
    }
    if avail < 3 || utf[2] & 0xc0 != 0x80 {
        return None;
    }
    if c & 0xf0 != 0xf0 {
        return Some((
            (c & 0xf) << 12 | u32::from(utf[1] & 0x3f) << 6 | u32::from(utf[2] & 0x3f),
            3,
        ));
    }
    if avail < 4 || c & 0xf8 != 0xf0 || utf[3] & 0xc0 != 0x80 {
        return None;
    }
    let v = (c & 0x7) << 18
        | u32::from(utf[1] & 0x3f) << 12
        | u32::from(utf[2] & 0x3f) << 6
        | u32::from(utf[3] & 0x3f);
    Some((v, 4))
}

/// `xmlUTF8Strlen`: the number of characters, or -1 for malformed UTF-8.
#[must_use]
pub fn utf8_strlen(utf: &[u8]) -> i32 {
    let s = cstr(utf);
    let mut i = 0;
    let mut count: usize = 0;
    while at(s, i) != 0 {
        let c = at(s, i);
        if c & 0x80 == 0 {
            i += 1;
        } else {
            if at(s, i + 1) & 0xc0 != 0x80 {
                return -1;
            }
            if c & 0xe0 == 0xe0 {
                if at(s, i + 2) & 0xc0 != 0x80 {
                    return -1;
                }
                if c & 0xf0 == 0xf0 {
                    if c & 0xf8 != 0xf0 || at(s, i + 3) & 0xc0 != 0x80 {
                        return -1;
                    }
                    i += 4;
                } else {
                    i += 3;
                }
            } else {
                i += 2;
            }
        }
        count += 1;
    }
    i32::try_from(count).unwrap_or(0)
}

/// Steps over the continuation bytes a lead byte announces, as the
/// `while ((ch <<= 1) & 0x80)` loops of the C code count them.
fn continuation_count(lead: u8) -> usize {
    let mut ch = u32::from(lead);
    let mut n = 0;
    loop {
        ch <<= 1;
        if ch & 0x80 == 0 {
            return n;
        }
        n += 1;
    }
}

/// `xmlUTF8Strsize`: the bytes taken by the first `len` characters.
#[must_use]
pub fn utf8_strsize(utf: &[u8], len: i32) -> i32 {
    let s = cstr(utf);
    let mut left = len;
    let mut p = 0;
    while left > 0 {
        left -= 1;
        let ch = at(s, p);
        if ch == 0 {
            break;
        }
        p += 1;
        if ch & 0x80 != 0 {
            for _ in 0..continuation_count(ch) {
                if at(s, p) == 0 {
                    break;
                }
                p += 1;
            }
        }
    }
    i32::try_from(p).unwrap_or(0)
}

/// `xmlUTF8Strndup`: the first `len` characters; `None` for a negative
/// `len`.
#[must_use]
pub fn utf8_strndup(utf: &[u8], len: i32) -> Option<Vec<u8>> {
    if len < 0 {
        return None;
    }
    let s = cstr(utf);
    let size = usize::try_from(utf8_strsize(s, len)).unwrap_or(0);
    Some(s[..size].to_vec())
}

/// `xmlUTF8Strpos`: the byte offset of character `pos`, or `None` past the
/// end or at malformed UTF-8.
#[must_use]
pub fn utf8_strpos(utf: &[u8], pos: i32) -> Option<usize> {
    let s = cstr(utf);
    let mut left = pos;
    if left < 0 {
        return None;
    }
    let mut p = 0;
    while left != 0 {
        left -= 1;
        let ch = at(s, p);
        p += 1;
        if ch == 0 {
            return None;
        }
        if ch & 0x80 != 0 {
            if ch & 0xc0 != 0xc0 {
                return None;
            }
            for _ in 0..continuation_count(ch) {
                let b = at(s, p);
                p += 1;
                if b & 0xc0 != 0x80 {
                    return None;
                }
            }
        }
    }
    Some(p)
}

/// `xmlUTF8Strsub`: `len` characters from character `start`; `None` for a
/// negative argument, a start past the end or malformed UTF-8 before it.
#[must_use]
pub fn utf8_strsub(utf: &[u8], start: i32, len: i32) -> Option<Vec<u8>> {
    if start < 0 || len < 0 {
        return None;
    }
    let s = cstr(utf);
    let p = utf8_strpos(s, start)?;
    utf8_strndup(&s[p..], len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::xmlstring_oracle as c;

    /// Short byte strings over lead, continuation and ASCII bytes.
    fn corpus() -> Vec<Vec<u8>> {
        const BYTES: &[u8] = &[
            b'a', b'Z', 0x7f, 0x80, 0xbf, 0xc0, 0xc3, 0xa9, 0xdf, 0xe0, 0xe2, 0x82, 0xac, 0xef,
            0xf0, 0xf4, 0x8f, 0xf8, 0xfe, 0xff,
        ];
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut rnd = move |n: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 33).unwrap_or(0) % n
        };
        let mut all: Vec<Vec<u8>> = [
            "",
            "abc",
            "h\u{e9}llo",
            "\u{20ac}uro",
            "\u{1f600}x",
            "a\u{10ffff}b",
        ]
        .iter()
        .map(|s| s.as_bytes().to_vec())
        .collect();
        for _ in 0..30_000 {
            let len = rnd(9);
            all.push((0..len).map(|_| BYTES[rnd(BYTES.len())]).collect());
        }
        all
    }

    #[test]
    fn utf8_helpers_match_libxml2() {
        if crate::raw::oracle_lib::absent() {
            return;
        }
        for s in corpus() {
            assert_eq!(utf8_strlen(&s), c::strlen(&s), "xmlUTF8Strlen({s:?})");
            for n in [-1, 0, 1, 2, 3, 5, 9] {
                assert_eq!(
                    utf8_strsize(&s, n),
                    c::strsize(&s, n),
                    "xmlUTF8Strsize({s:?}, {n})"
                );
                assert_eq!(
                    utf8_strndup(&s, n),
                    c::strndup(&s, n),
                    "xmlUTF8Strndup({s:?}, {n})"
                );
                assert_eq!(
                    utf8_strpos(&s, n),
                    c::strpos(&s, n),
                    "xmlUTF8Strpos({s:?}, {n})"
                );
                for len in [-1, 0, 1, 4] {
                    assert_eq!(
                        utf8_strsub(&s, n, len),
                        c::strsub(&s, n, len),
                        "xmlUTF8Strsub({s:?}, {n}, {len})"
                    );
                }
            }
            for avail in 0..=s.len().min(5) {
                assert_eq!(
                    get_utf8_char(&s[..avail]),
                    c::get_utf8_char(&s[..avail]),
                    "xmlGetUTF8Char({s:?}, {avail})"
                );
            }
        }
    }
}
