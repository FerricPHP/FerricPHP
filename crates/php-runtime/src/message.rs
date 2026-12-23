// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Strings of any bytes in the text of a diagnostic. PHP's messages are
//! byte strings: a name, a path or an argument in one is printed as it is,
//! whatever its encoding. Ours are built as Rust strings, so a byte that is
//! not part of valid UTF-8 is written as one escape character
//! ([`text`]), and where a message leaves the engine (a reported error,
//! an exception's message) the bytes come back ([`bytes`]).

use std::borrow::Cow;

/// The first of the characters [`text`] stands a raw byte with: byte `b`
/// is `BASE + b` (`b` from 0x80, so U+10FF80 to U+10FFFF, private use).
const BASE: u32 = 0x0010_FF00;

/// `b` to format into a message, lossless where
/// [`String::from_utf8_lossy`] is not: a byte that is not part of valid
/// UTF-8, and each byte of a character in the escape range itself, becomes
/// one escape character.
#[must_use]
pub fn text(b: &[u8]) -> Cow<'_, str> {
    // (A character of the escape range starts with 0xF4.)
    if let Ok(s) = std::str::from_utf8(b) {
        if !b.contains(&0xF4) {
            return Cow::Borrowed(s);
        }
    }
    let escape = |out: &mut String, bytes: &[u8]| {
        for &x in bytes {
            out.push(char::from_u32(BASE + u32::from(x)).unwrap_or('\u{FFFD}'));
        }
    };
    let mut out = String::with_capacity(b.len());
    for chunk in b.utf8_chunks() {
        for c in chunk.valid().chars() {
            if u32::from(c) >= BASE + 0x80 {
                let mut buf = [0u8; 4];
                escape(&mut out, c.encode_utf8(&mut buf).as_bytes());
            } else {
                out.push(c);
            }
        }
        escape(&mut out, chunk.invalid());
    }
    Cow::Owned(out)
}

/// The bytes of a message [`text`] went into.
#[must_use]
pub fn bytes(message: &str) -> Cow<'_, [u8]> {
    if !message.as_bytes().contains(&0xF4) {
        return Cow::Borrowed(message.as_bytes());
    }
    let mut out = Vec::with_capacity(message.len());
    for c in message.chars() {
        let u = u32::from(c);
        if u >= BASE + 0x80 {
            #[allow(clippy::cast_possible_truncation)] // below 0x100
            out.push((u - BASE) as u8);
        } else {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::{bytes, text};

    #[test]
    fn bytes_round_trip() {
        for b in [
            &b"plain"[..],
            b"a\xff",
            b"\xe9t\xe9",
            "\u{e9}t\u{e9}".as_bytes(),
            "\u{10FF80}x\u{10FFFF}\u{100000}".as_bytes(),
            b"\xf4\x8f\xbe",
            b"",
        ] {
            assert_eq!(&*bytes(&text(b)), b);
            assert_eq!(
                &*bytes(&format!("a {} b", text(b))),
                [b"a ", b, b" b"].concat()
            );
        }
        assert!(matches!(text(b"ok"), std::borrow::Cow::Borrowed(_)));
        assert!(matches!(bytes("ok"), std::borrow::Cow::Borrowed(_)));
    }
}
