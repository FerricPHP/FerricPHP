// Derived from php-src ext/pcre/pcre2lib/pcre2_valid_utf.c, pcre2_tables.c and pcre2_match.c (PCRE2). Similarity metric to original: 22%
//   Written by Philip Hazel. Original API code Copyright (c) 1997-2012 University of Cambridge;
//   New API code Copyright (c) 2016-2020 University of Cambridge (pcre2_valid_utf.c),
//   2016-2024 (pcre2_tables.c), 2015-2024 (pcre2_match.c).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `PRIV(valid_utf)()` for 8-bit code units: the UTF-8 check
//! `pcre2_compile()` makes of a `/u` pattern, and the one `pcre2_match()`
//! makes of the subject before it runs JIT code.  The linked PCRE2 10.42
//! gives the same verdicts, which the tests check.
//!
//! Lead bytes are judged by RFC 2279's format, so 5- and 6-byte sequences
//! get their own errors, then RFC 3629 limits the values to 0..=0x10ffff
//! without the surrogates.

use crate::ffi;

/// How many bytes follow a lead byte, by its low six bits (`utf8_table4`).
const UTF8_TABLE4: [u8; 64] = [
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, //
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, //
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, //
    3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5,
];

/// An invalid UTF-8 string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UtfError {
    /// `PCRE2_ERROR_UTF8_ERR1` (-3) to `PCRE2_ERROR_UTF8_ERR21` (-23).
    pub(crate) code: i32,
    /// Where the bad character starts.
    pub(crate) offset: usize,
}

/// `PCRE2_ERROR_UTF8_ERR<n>` for the character starting at `offset`.
fn fail(n: usize, offset: usize) -> Result<(), UtfError> {
    // n is 1..=21.
    let n = i32::try_from(n).unwrap_or(i32::MAX);
    Err(UtfError {
        code: -2 - n,
        offset,
    })
}

/// Checks that `s` is UTF-8, as PCRE2 does.
pub(crate) fn valid_utf8(s: &[u8]) -> Result<(), UtfError> {
    let mut p = 0;
    while p < s.len() {
        let c = s[p];
        if c < 0x80 {
            p += 1;
            continue;
        }
        if c < 0xc0 {
            return fail(20, p); // isolated 10xx xxxx byte
        }
        if c >= 0xfe {
            return fail(21, p); // 0xfe or 0xff
        }
        let ab = usize::from(UTF8_TABLE4[usize::from(c & 0x3f)]);
        let length = s.len() - p - 1;
        if length < ab {
            return fail(ab - length, p); // 1 to 5 bytes missing at the end
        }

        // The second byte, then the third to the sixth: each must be
        // 10xx xxxx (ERR6, then ERR7 to ERR10).
        let d = s[p + 1];
        for k in 1..=ab {
            if s[p + k] & 0xc0 != 0x80 {
                return fail(5 + k, p);
            }
        }

        // Overlong sequences, the excluded ranges, and the 5- and 6-byte
        // characters RFC 3629 does not permit.
        let bad = match ab {
            1 => (c & 0x3e == 0).then_some(15),
            2 if c == 0xe0 && d & 0x20 == 0 => Some(16),
            2 if c == 0xed && d >= 0xa0 => Some(14),
            3 if c == 0xf0 && d & 0x30 == 0 => Some(17),
            3 if c > 0xf4 || (c == 0xf4 && d > 0x8f) => Some(13),
            2 | 3 => None,
            4 if c == 0xf8 && d & 0x38 == 0 => Some(18),
            4 => Some(11),
            _ if c == 0xfc && d & 0x3c == 0 => Some(19),
            _ => Some(12),
        };
        if let Some(n) = bad {
            return fail(n, p);
        }
        p += ab + 1;
    }
    Ok(())
}

/// `pcre2_match()`'s check of a UTF subject before it runs a pattern's JIT
/// code: the start must not be inside a character, and the subject must be
/// UTF-8 from `max_lookbehind` characters before the start to its end.
/// The error is PCRE2's result code.  `start` is at most `s.len()`.
pub(crate) fn check_subject(s: &[u8], start: usize, max_lookbehind: u32) -> Result<(), i32> {
    if s.get(start).is_some_and(|&b| b & 0xc0 == 0x80) {
        return Err(if start > 0 {
            ffi::PCRE2_ERROR_BADUTFOFFSET
        } else {
            ffi::PCRE2_ERROR_UTF8_ERR20
        });
    }
    let mut from = start.min(s.len());
    for _ in 0..max_lookbehind {
        if from == 0 {
            break;
        }
        from -= 1;
        while from > 0 && s[from] & 0xc0 == 0x80 {
            from -= 1;
        }
    }
    let tail = &s[from..];
    // The standard library accepts exactly the strings PCRE2 does (RFC 3629
    // UTF-8) and checks them faster; the port then names the error.
    if std::str::from_utf8(tail).is_ok() {
        return Ok(());
    }
    valid_utf8(tail).map_err(|e| e.code)
}

#[cfg(test)]
mod tests {
    use super::{valid_utf8, UtfError};
    use crate::ffi;
    use crate::ffi::Code;

    /// PCRE2's own verdict: compile `s` in UTF mode and keep a UTF error.
    fn pcre2s(s: &[u8]) -> Result<(), UtfError> {
        match Code::compile(s, ffi::PCRE2_UTF, 0, None) {
            Err(e)
                if (ffi::PCRE2_ERROR_UTF8_ERR21..=ffi::PCRE2_ERROR_UTF8_ERR1).contains(&e.code) =>
            {
                Err(UtfError {
                    code: e.code,
                    offset: e.offset,
                })
            }
            _ => Ok(()),
        }
    }

    fn check(s: &[u8]) {
        assert_eq!(valid_utf8(s), pcre2s(s), "{s:02x?}");
        assert_eq!(
            valid_utf8(s).is_ok(),
            std::str::from_utf8(s).is_ok(),
            "{s:02x?}"
        );
    }

    #[test]
    fn short_strings_are_judged_as_pcre2_judges_them() {
        // Every lead byte with every second byte, then the sequences that
        // reach the longer forms' later checks.
        for a in 0..=u8::MAX {
            check(&[a]);
            for b in 0..=u8::MAX {
                check(&[a, b]);
                check(&[b'x', a, b, 0x80]);
                check(&[a, b, 0x80, 0x80]);
                check(&[a, b, 0x80, 0x80, 0x80, 0x80]);
                check(&[a, b, 0x80, 0x41, 0x80, 0x80]);
                check(&[a, b, 0x80, 0x80, 0x41, 0x80]);
                check(&[a, b, 0x80, 0x80, 0x80, 0x41]);
            }
        }
    }

    #[test]
    fn longer_strings_are_judged_as_pcre2_judges_them() {
        // A fixed pseudo-random walk over bytes biased to UTF-8's shapes.
        let mut x: u32 = 0x9e37_79b9;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        let pieces: [&[u8]; 9] = [
            b"a",
            "é".as_bytes(),
            "€".as_bytes(),
            "😀".as_bytes(),
            b"\x80",
            b"\xed\xa0\x80",
            b"\xf4\x90\x80\x80",
            b"\xe2\x82",
            b"\xc0\xaf",
        ];
        for _ in 0..20_000 {
            let mut s = Vec::new();
            for _ in 0..next() % 12 {
                let r = next();
                if r % 4 == 0 {
                    s.push(r.to_le_bytes()[1]);
                } else {
                    s.extend_from_slice(
                        pieces[usize::try_from(r / 4).expect("u32 fits") % pieces.len()],
                    );
                }
            }
            check(&s);
        }
    }
}
