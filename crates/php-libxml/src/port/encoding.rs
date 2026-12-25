// Derived from libxml2 2.9.14 encoding.c. Similarity metric to original: 0%
//   Copyright (C) 1998-2012 Daniel Veillard. All Rights Reserved. Author: Daniel Veillard <daniel@veillard.com>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! `xmlParseCharEncoding`: an encoding name to libxml2's
//! `xmlCharEncoding` number.
//!
//! The name is upper-cased byte by byte with the C library's `toupper`
//! (locale-dependent, as in C), which the caller passes in. libxml2's
//! alias table only holds what `xmlAddEncodingAlias` puts there, and
//! nothing here calls it, so no alias applies.

/// `XML_CHAR_ENCODING_*` for each name `xmlParseCharEncoding` knows, as
/// it spells them after upper-casing.
const NAMES: &[(&[u8], i32)] = &[
    (b"", 0),
    (b"UTF-8", 1),
    (b"UTF8", 1),
    (b"UTF-16", 2),
    (b"UTF16", 2),
    (b"ISO-10646-UCS-2", 9),
    (b"UCS-2", 9),
    (b"UCS2", 9),
    (b"ISO-10646-UCS-4", 4),
    (b"UCS-4", 4),
    (b"UCS4", 4),
    (b"ISO-8859-1", 10),
    (b"ISO-LATIN-1", 10),
    (b"ISO LATIN 1", 10),
    (b"ISO-8859-2", 11),
    (b"ISO-LATIN-2", 11),
    (b"ISO LATIN 2", 11),
    (b"ISO-8859-3", 12),
    (b"ISO-8859-4", 13),
    (b"ISO-8859-5", 14),
    (b"ISO-8859-6", 15),
    (b"ISO-8859-7", 16),
    (b"ISO-8859-8", 17),
    (b"ISO-8859-9", 18),
    (b"ISO-2022-JP", 19),
    (b"SHIFT_JIS", 20),
    (b"EUC-JP", 21),
];

/// `XML_CHAR_ENCODING_ERROR`.
const ERROR: i32 = -1;

/// `xmlParseCharEncoding(name)`, with `toupper` the C library's; `name`
/// ends at its first NUL.
#[must_use]
pub fn parse_char_encoding(name: &[u8], toupper: impl Fn(u8) -> u8) -> i32 {
    let mut upper = Vec::with_capacity(name.len());
    for &b in name {
        let u = toupper(b);
        if u == 0 {
            break;
        }
        upper.push(u);
    }
    NAMES
        .iter()
        .find(|(n, _)| *n == upper.as_slice())
        .map_or(ERROR, |&(_, e)| e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::{c_toupper, encoding_oracle as c};

    #[test]
    fn names_match_libxml2() {
        if crate::raw::oracle_lib::absent() {
            return;
        }
        let mut names: Vec<Vec<u8>> = NAMES.iter().map(|(n, _)| n.to_vec()).collect();
        for (n, _) in NAMES {
            names.push(n.to_ascii_lowercase());
            names.push([*n, b"x"].concat());
            names.push(n.get(1..).unwrap_or_default().to_vec());
            names.push([*n, b"\0tail"].concat());
        }
        names.extend(
            [
                &b"utf-8\xff"[..],
                b"\xffutf-8",
                b"Utf-8",
                b"latin1",
                b"ascii",
                b"US-ASCII",
            ]
            .map(<[u8]>::to_vec),
        );
        for name in names {
            assert_eq!(
                parse_char_encoding(&name, c_toupper),
                c::parse_char_encoding(&name),
                "{name:?}"
            );
        }
    }
}
