// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Backslash escaping from `ext/standard/string.c`: `addslashes()`,
//! `stripslashes()`, `addcslashes()`, `stripcslashes()` and `quotemeta()`.

use crate::analysis::charmask;
use crate::blocks::any_of4;
use crate::error::Notices;

/// Returns whether `s` contains any byte that [`addslashes`] escapes
/// (`\0`, `'`, `"`, `\`).
#[inline]
#[must_use]
pub fn needs_addslashes(s: &[u8]) -> bool {
    crate::search::find_any_byte4(s, 0, b'\'', b'"', b'\\').is_some()
}

/// `php_addslashes()`; backs `addslashes(string $string): string`.
///
/// Prefixes `'`, `"` and `\` with a backslash and turns NUL into `\0`.
pub fn addslashes(s: &[u8]) -> Vec<u8> {
    let Some(n) = addslashes_len(s) else {
        return s.to_vec();
    };
    let mut out = vec![0; n];
    addslashes_to_slice(s, &mut out);
    out
}

/// The bytes `addslashes()` puts a backslash before.
const SLASHED: [u8; 4] = [0, b'\'', b'"', b'\\'];

/// The length of `addslashes(s)`, or `None` when it is `s` itself.
#[must_use]
pub fn addslashes_len(s: &[u8]) -> Option<usize> {
    let (blocks, rest) = s.as_chunks::<16>();
    let extra = blocks
        .iter()
        .map(|b| any_of4(b, SLASHED).count_ones() as usize)
        .sum::<usize>()
        + rest.iter().filter(|c| SLASHED.contains(c)).count();
    (extra > 0).then_some(s.len() + extra)
}

/// Writes `addslashes(s)` into `dst`, which is exactly [`addslashes_len`]
/// bytes long.
pub fn addslashes_to_slice(s: &[u8], dst: &mut [u8]) {
    let (mut p, mut at) = (0, 0);
    // Sixteen bytes a step. What lies between two hits is copied as sixteen
    // bytes too, whatever its length: with 48 bytes of `s` left, neither
    // that nor the reading ends past either string (`dst` has at least as
    // many bytes left as `s`).
    while s.len() - p >= 48 {
        let Some(block) = s[p..].first_chunk::<16>() else {
            break;
        };
        let mut hits = any_of4(block, SLASHED);
        let mut from = p;
        while hits != 0 {
            let i = p + hits.trailing_zeros() as usize;
            dst[at..at + 16].copy_from_slice(&s[from..from + 16]);
            at += i - from;
            dst[at] = b'\\';
            dst[at + 1] = if s[i] == 0 { b'0' } else { s[i] };
            at += 2;
            from = i + 1;
            hits &= hits - 1;
        }
        dst[at..at + 16].copy_from_slice(&s[from..from + 16]);
        p += 16;
        at += p - from;
    }
    for &c in &s[p..] {
        if SLASHED.contains(&c) {
            dst[at] = b'\\';
            at += 1;
        }
        dst[at] = if c == 0 { b'0' } else { c };
        at += 1;
    }
}

/// The length of `stripslashes(s)`, or `None` when it is `s` itself.
#[must_use]
pub fn stripslashes_len(s: &[u8]) -> Option<usize> {
    let mut removed = 0;
    let mut pos = 0;
    while let Some(rel) = crate::search::find_byte(&s[pos..], b'\\') {
        removed += 1;
        pos += rel + 2;
        if pos >= s.len() {
            break;
        }
    }
    (removed > 0).then_some(s.len() - removed)
}

/// Writes `stripslashes(s)` into `dst`, which is exactly
/// [`stripslashes_len`] bytes long.
pub fn stripslashes_to_slice(s: &[u8], dst: &mut [u8]) {
    let mut at = 0;
    let mut pos = 0;
    while let Some(rel) = crate::search::find_byte(&s[pos..], b'\\') {
        let i = pos + rel;
        let n = i - pos;
        dst[at..at + n].copy_from_slice(&s[pos..i]);
        at += n;
        pos = i + 1;
        if let Some(&c) = s.get(pos) {
            dst[at] = if c == b'0' { 0 } else { c };
            at += 1;
            pos += 1;
        }
    }
    dst[at..].copy_from_slice(&s[pos..]);
}

/// The bytes `addcslashes()` writes for the listed byte `c`.
fn addcslashes_width(c: u8) -> usize {
    match c {
        32..=126 | b'\n' | b'\t' | b'\r' | 0x07 | 0x0b | 0x08 | 0x0c => 2,
        _ => 4,
    }
}

/// The length of `addcslashes(s, ...)` for the byte set `mask` (a
/// [`charmask`]), or `None` when it is `s` itself.
#[must_use]
pub fn addcslashes_len(s: &[u8], mask: &[bool; 256]) -> Option<usize> {
    let mut len = s.len();
    let mut changed = false;
    for &c in s {
        if mask[usize::from(c)] {
            changed = true;
            len += addcslashes_width(c) - 1;
        }
    }
    changed.then_some(len)
}

/// Writes `addcslashes(s, ...)` into `dst`, which is exactly
/// [`addcslashes_len`] bytes long.
pub fn addcslashes_to_slice(s: &[u8], mask: &[bool; 256], dst: &mut [u8]) {
    let mut at = 0;
    for &c in s {
        if !mask[usize::from(c)] {
            dst[at] = c;
            at += 1;
            continue;
        }
        dst[at] = b'\\';
        match c {
            32..=126 => dst[at + 1] = c,
            b'\n' => dst[at + 1] = b'n',
            b'\t' => dst[at + 1] = b't',
            b'\r' => dst[at + 1] = b'r',
            0x07 => dst[at + 1] = b'a',
            0x0b => dst[at + 1] = b'v',
            0x08 => dst[at + 1] = b'b',
            0x0c => dst[at + 1] = b'f',
            _ => {
                dst[at + 1] = (c >> 6) + b'0';
                dst[at + 2] = ((c >> 3) & 7) + b'0';
                dst[at + 3] = (c & 7) + b'0';
            }
        }
        at += addcslashes_width(c);
    }
}

/// In-place `php_stripslashes()` on `buf`, returning the new length (`<= buf.len()`).
/// In-place `php_stripslashes()` starting at byte offset `start` (where
/// `buf[..start]` has no backslashes), returning the new byte length.
pub fn stripslashes_in_place_from(buf: &mut [u8], start: usize) -> usize {
    let len = buf.len();
    let mut r = start;
    let mut w = start;
    while r < len {
        let c = buf[r];
        r += 1;
        if c == b'\\' {
            if r < len {
                let n = buf[r];
                r += 1;
                buf[w] = if n == b'0' { 0 } else { n };
                w += 1;
            }
        } else {
            buf[w] = c;
            w += 1;
        }
    }
    w
}

/// In-place `php_stripslashes()`, returning the new byte length (`<= buf.len()`).
pub fn stripslashes_in_place(buf: &mut [u8]) -> usize {
    stripslashes_in_place_from(buf, 0)
}

/// Writes `php_stripslashes(s)` directly into `out` without an intermediate `Vec`.
pub fn stripslashes_into<S: crate::sink::ByteSink>(s: &[u8], out: &mut S) {
    out.init(s.len());
    let mut pos = 0usize;
    while let Some(rel) = crate::search::find_byte(&s[pos..], b'\\') {
        if rel > 0 {
            out.push_slice(&s[pos..pos + rel]);
        }
        let next = pos + rel + 1;
        if next < s.len() {
            let n = s[next];
            out.push_byte(if n == b'0' { 0 } else { n });
            pos = next + 1;
        } else {
            return;
        }
    }
    if pos < s.len() {
        out.push_slice(&s[pos..]);
    }
}

/// `php_stripslashes()`; backs `stripslashes(string $string): string`.
///
/// Removes one level of backslashes; `\0` becomes a NUL byte and a trailing
/// lone backslash is dropped.
pub fn stripslashes(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    stripslashes_into(s, &mut out);
    out
}

/// `php_addcslashes_str()`; backs `addcslashes(string $string, string
/// $characters): string`.
///
/// Every byte listed in `characters` (a [`charmask`] list, so `a..z` ranges
/// work and malformed ranges warn as `addcslashes()`) is escaped: printable
/// bytes get a leading backslash, `\n \t \r \a \v \b \f` use their C
/// escapes and other control / high bytes become three-digit octal.
pub fn addcslashes(s: &[u8], characters: &[u8], notices: &mut Notices) -> Vec<u8> {
    if s.is_empty() {
        return Vec::new();
    }
    if characters.is_empty() {
        return s.to_vec();
    }
    let mask = charmask(characters, "addcslashes", notices);
    let mut out = Vec::with_capacity(s.len() * 2);
    for &c in s {
        if !mask[usize::from(c)] {
            out.push(c);
            continue;
        }
        out.push(b'\\');
        if (32..=126).contains(&c) {
            out.push(c);
            continue;
        }
        match c {
            b'\n' => out.push(b'n'),
            b'\t' => out.push(b't'),
            b'\r' => out.push(b'r'),
            0x07 => out.push(b'a'),
            0x0b => out.push(b'v'),
            0x08 => out.push(b'b'),
            0x0c => out.push(b'f'),
            _ => {
                // Three octal digits, including leading zeros.
                out.push((c >> 6) + b'0');
                out.push(((c >> 3) & 7) + b'0');
                out.push((c & 7) + b'0');
            }
        }
    }
    out
}

/// In-place `php_stripcslashes()` on `buf`, returning the new length (`<= buf.len()`).
/// In-place `php_stripcslashes()` starting at byte offset `start` (where
/// `buf[..start]` has no backslashes), returning the new byte length.
pub fn stripcslashes_in_place_from(buf: &mut [u8], start: usize) -> usize {
    let end = buf.len();
    let mut i = start;
    let mut w = start;
    while i < end {
        if buf[i] != b'\\' || i + 1 >= end {
            buf[w] = buf[i];
            w += 1;
            i += 1;
            continue;
        }
        i += 1;
        let c = buf[i];
        let simple = match c {
            b'n' => Some(b'\n'),
            b'r' => Some(b'\r'),
            b'a' => Some(0x07),
            b't' => Some(b'\t'),
            b'v' => Some(0x0b),
            b'b' => Some(0x08),
            b'f' => Some(0x0c),
            b'\\' => Some(b'\\'),
            _ => None,
        };
        if let Some(byte) = simple {
            buf[w] = byte;
            w += 1;
            i += 1;
            continue;
        }
        if c == b'x' && i + 1 < end && buf[i + 1].is_ascii_hexdigit() {
            let mut hex = hex_val(buf[i + 1]);
            i += 1;
            if i + 1 < end && buf[i + 1].is_ascii_hexdigit() {
                hex = hex * 16 + hex_val(buf[i + 1]);
                i += 1;
            }
            buf[w] = hex;
            w += 1;
            i += 1;
            continue;
        }
        let mut digits = 0;
        let mut octal: u32 = 0;
        while i < end && (b'0'..=b'7').contains(&buf[i]) && digits < 3 {
            octal = octal * 8 + u32::from(buf[i] - b'0');
            i += 1;
            digits += 1;
        }
        if digits > 0 {
            buf[w] = octal.to_le_bytes()[0];
            w += 1;
        } else {
            buf[w] = c;
            w += 1;
            i += 1;
        }
    }
    w
}

/// In-place `php_stripcslashes()`, returning the new byte length (`<= buf.len()`).
pub fn stripcslashes_in_place(buf: &mut [u8]) -> usize {
    stripcslashes_in_place_from(buf, 0)
}

/// Writes `php_stripcslashes(s)` directly into `out` without an intermediate `Vec`.
pub fn stripcslashes_into<S: crate::sink::ByteSink>(s: &[u8], out: &mut S) {
    out.init(s.len());
    let end = s.len();
    let mut i = 0;
    while i < end {
        if s[i] != b'\\' || i + 1 >= end {
            out.push_byte(s[i]);
            i += 1;
            continue;
        }
        i += 1;
        let c = s[i];
        let simple = match c {
            b'n' => Some(b'\n'),
            b'r' => Some(b'\r'),
            b'a' => Some(0x07),
            b't' => Some(b'\t'),
            b'v' => Some(0x0b),
            b'b' => Some(0x08),
            b'f' => Some(0x0c),
            b'\\' => Some(b'\\'),
            _ => None,
        };
        if let Some(byte) = simple {
            out.push_byte(byte);
            i += 1;
            continue;
        }
        if c == b'x' && i + 1 < end && s[i + 1].is_ascii_hexdigit() {
            let mut hex = hex_val(s[i + 1]);
            i += 1;
            if i + 1 < end && s[i + 1].is_ascii_hexdigit() {
                hex = hex * 16 + hex_val(s[i + 1]);
                i += 1;
            }
            out.push_byte(hex);
            i += 1;
            continue;
        }
        let mut digits = 0;
        let mut octal: u32 = 0;
        while i < end && (b'0'..=b'7').contains(&s[i]) && digits < 3 {
            octal = octal * 8 + u32::from(s[i] - b'0');
            i += 1;
            digits += 1;
        }
        if digits > 0 {
            // `(char)strtol(...)`: keep the low byte.
            out.push_byte(octal.to_le_bytes()[0]);
        } else {
            out.push_byte(c);
            i += 1;
        }
    }
}

/// `php_stripcslashes()`; backs `stripcslashes(string $string): string`.
///
/// Understands `\n \r \a \t \v \b \f \\`, `\xH`/`\xHH` hex escapes and
/// one-to-three digit octal escapes (truncated to a byte); any other escaped
/// byte is kept without its backslash.
pub fn stripcslashes(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    stripcslashes_into(s, &mut out);
    out
}

fn hex_val(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => c - b'A' + 10,
    }
}

/// Backs `quotemeta(string $string): string`: backslash-escapes
/// `. \ + * ? [ ^ ] $ ( )`.
pub fn quotemeta(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 2);
    for &c in s {
        if matches!(
            c,
            b'.' | b'\\' | b'+' | b'*' | b'?' | b'[' | b'^' | b']' | b'$' | b'(' | b')'
        ) {
            out.push(b'\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    /// `addslashes_len` counts every escaped byte wherever it falls in the
    /// eight-byte steps (and the tail), and the slice writer fills exactly
    /// that length, as `addslashes` does.
    #[test]
    fn addslashes_of_every_length_and_place() {
        // Against a byte at a time, for each length around the steps of 16
        // and each distance between the escaped bytes.
        for n in 0..=100 {
            for step in 1..=20 {
                let s: Vec<u8> = (0..n)
                    .map(|i| {
                        if i % step == 0 {
                            b"\0'\"\\"[i / step % 4]
                        } else {
                            b'a'
                        }
                    })
                    .collect();
                let mut expect = Vec::new();
                for &c in &s {
                    match c {
                        0 => expect.extend_from_slice(b"\\0"),
                        b'\'' | b'"' | b'\\' => expect.extend_from_slice(&[b'\\', c]),
                        _ => expect.push(c),
                    }
                }
                assert_eq!(super::addslashes(&s), expect, "{n} {step}");
            }
        }
    }

    #[test]
    fn addslashes_len_counts_every_escaped_byte() {
        for len in [0usize, 1, 7, 8, 9, 15, 16, 17, 64, 300] {
            for at in [0usize, 3, 7, 8, 15, 16, 299] {
                for c in [0u8, b'\'', b'"', b'\\'] {
                    let mut v = vec![b'a'; len];
                    if at < len {
                        v[at] = c;
                        if at + 1 < len {
                            v[at + 1] = c;
                        }
                    }
                    let naive = v
                        .iter()
                        .filter(|&&b| b == 0 || b == b'\'' || b == b'"' || b == b'\\')
                        .count();
                    let want = (naive > 0).then_some(len + naive);
                    assert_eq!(addslashes_len(&v), want, "{len} {at} {c}");
                    if let Some(n) = want {
                        let mut out = vec![0u8; n];
                        addslashes_to_slice(&v, &mut out);
                        assert_eq!(out, addslashes(&v));
                    }
                }
            }
        }
    }

    #[test]
    fn exact_size_variants_match_the_vec_ones() {
        use super::*;
        let all: Vec<u8> = (0..=255).collect();
        let samples: [&[u8]; 8] = [
            b"",
            b"plain",
            b"it's \"q\" \\ \0 end",
            b"trailing\\",
            b"a\\0b\\\\c\\",
            b"\\",
            b"tab\there\n\x07\x0b\x08\x0c\xff",
            &all,
        ];
        let mut n = Notices::new();
        let mask = charmask(b"a..e\x00..\x1f\x7f..\xff'", "addcslashes", &mut n);
        for s in samples {
            let check = |len: Option<usize>, want: Vec<u8>, fill: &dyn Fn(&mut [u8])| match len {
                None => assert_eq!(want, s),
                Some(n) => {
                    assert_eq!(n, want.len());
                    let mut dst = vec![0; n];
                    fill(&mut dst);
                    assert_eq!(dst, want);
                }
            };
            check(addslashes_len(s), addslashes(s), &|d| {
                addslashes_to_slice(s, d)
            });
            check(stripslashes_len(s), stripslashes(s), &|d| {
                stripslashes_to_slice(s, d)
            });
            let want = addcslashes(s, b"a..e\x00..\x1f\x7f..\xff'", &mut Notices::new());
            check(addcslashes_len(s, &mask), want, &|d| {
                addcslashes_to_slice(s, &mask, d)
            });
        }
    }

    use super::*;

    #[test]
    fn slashes() {
        assert_eq!(addslashes(b"O'Re\"il\\ly\0"), b"O\\'Re\\\"il\\\\ly\\0");
        assert_eq!(stripslashes(b"O\\'Re\\\\x\\0y\\"), b"O'Re\\x\0y");
        let mut n = Vec::new();
        assert_eq!(
            addcslashes(b"foo[bar]\n\x01\xff", b"A..Z\0..\x1f\x7f..\xff[]", &mut n),
            b"foo\\[bar\\]\\n\\001\\377"
        );
        assert!(n.is_empty());
        assert_eq!(
            stripcslashes(b"\\x41\\101\\n\\q\\x\\777\\"),
            b"AA\nqx\xff\\"
        );
        assert_eq!(quotemeta(b"1+1=2?"), b"1\\+1=2\\?");
    }

    #[test]
    fn slashes_in_place_and_into_match_allocating() {
        let cases: &[&[u8]] = &[
            b"",
            b"plain text no slashes",
            b"\\",
            b"\\\\",
            b"O\\'Re\\\\x\\0y\\",
            b"prefix\\x41\\101\\n\\r\\t\\v\\b\\f\\a\\q\\x\\777\\",
            b"\\0\\00\\000\\377\\x0\\x00\\xff",
        ];
        for &src in cases {
            let first = src.iter().position(|&b| b == b'\\').unwrap_or(src.len());
            let mut b1 = src.to_vec();
            let n1 = stripslashes_in_place_from(&mut b1, first);
            b1.truncate(n1);
            assert_eq!(b1, stripslashes(src), "stripslashes_in_place({src:?})");
            let mut o1 = Vec::new();
            stripslashes_into(src, &mut o1);
            assert_eq!(o1, stripslashes(src), "stripslashes_into({src:?})");

            let mut b2 = src.to_vec();
            let n2 = stripcslashes_in_place_from(&mut b2, first);
            b2.truncate(n2);
            assert_eq!(b2, stripcslashes(src), "stripcslashes_in_place({src:?})");
            let mut o2 = Vec::new();
            stripcslashes_into(src, &mut o2);
            assert_eq!(o2, stripcslashes(src), "stripcslashes_into({src:?})");
        }
    }
}
