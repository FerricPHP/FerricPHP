//! Reading of characters from a string that may be in UTF-8, after the
//! `GETCHAR` macros of pcre2_intmodedep.h. The check of a UTF-8 string,
//! after pcre2_valid_utf.c. The writing of a character in UTF-8, after
//! pcre2_ord2utf.c. The UTF-8 tables of pcre2_tables.c.

use crate::consts::{
    PCRE2_ERROR_UTF8_ERR1, PCRE2_ERROR_UTF8_ERR11, PCRE2_ERROR_UTF8_ERR12, PCRE2_ERROR_UTF8_ERR13,
    PCRE2_ERROR_UTF8_ERR14, PCRE2_ERROR_UTF8_ERR15, PCRE2_ERROR_UTF8_ERR16, PCRE2_ERROR_UTF8_ERR17,
    PCRE2_ERROR_UTF8_ERR2, PCRE2_ERROR_UTF8_ERR20, PCRE2_ERROR_UTF8_ERR21, PCRE2_ERROR_UTF8_ERR3,
    PCRE2_ERROR_UTF8_ERR6, PCRE2_ERROR_UTF8_ERR7, PCRE2_ERROR_UTF8_ERR8,
};

/// The largest values that fit a UTF-8 character of one to four bytes.
pub static UTF8_TABLE1: [i32; 4] = [0x7f, 0x7ff, 0xffff, 0x10_ffff];

/// The marker bits of the first byte of a character, by the number of
/// additional bytes.
pub static UTF8_TABLE2: [u8; 4] = [0, 0xc0, 0xe0, 0xf0];

/// The mask of the data bits of the first byte of a character, by the
/// number of additional bytes.
pub static UTF8_TABLE3: [u8; 4] = [0xff, 0x1f, 0x0f, 0x07];

/// The number of additional bytes of a character, by the low six bits of
/// its first byte, for the first bytes 0xc0 to 0xf7. The check refuses the
/// first bytes above them.
#[rustfmt::skip]
pub static UTF8_TABLE4: [u8; 56] = [
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,
    3,3,3,3,3,3,3,3,
];

/// The reason why a string is no valid UTF-8 and the place of the bad
/// character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtfError {
    /// One of the `PCRE2_ERROR_UTF8_` values.
    pub code: i32,
    /// The offset of the first byte of the bad character.
    pub offset: usize,
}

/// The errors for an additional byte without the top bits 10, from the
/// second byte of a character to the fourth.
const BAD_BYTE: [i32; 3] = [
    PCRE2_ERROR_UTF8_ERR6,
    PCRE2_ERROR_UTF8_ERR7,
    PCRE2_ERROR_UTF8_ERR8,
];

/// The length below which a string of ASCII skips the check of the
/// standard library (php-pcre).
const SHORT_ASCII: usize = 64;

/// Checks that a string is valid UTF-8. The check runs at the start of a
/// compile or a match, and the code after it relies on a valid string.
///
/// A character has at most four bytes and a value up to 0x10ffff outside
/// the surrogates, as RFC 3629 asks. A first byte of the older characters
/// of five and six bytes is refused by itself.
pub fn valid_utf(string: &[u8]) -> Result<(), UtfError> {
    // php-pcre: a short subject of ASCII alone, the most common one of
    // PHP's preg_* calls, is valid without the setup of the check below,
    // which is most of its cost for such a string.
    if string.len() < SHORT_ASCII && string.is_ascii() {
        return Ok(());
    }
    // The check of the standard library takes the same strings and runs
    // faster, over whole words of ASCII. The bytes before the first bad
    // character end at a character, and the error comes from there.
    match std::str::from_utf8(string) {
        Ok(_) => Ok(()),
        Err(bad) => first_error(string, bad.valid_up_to()),
    }
}

/// The error of the first bad character at or after a position that starts
/// a character, after `PRIV(valid_utf)`.
fn first_error(string: &[u8], from: usize) -> Result<(), UtfError> {
    let mut p = from;
    while p < string.len() {
        let offset = p;
        let error = |code| Err(UtfError { code, offset });
        let c = string[p];
        p += 1;
        if c < 0x80 {
            continue;
        }
        if c < 0xc0 {
            return error(PCRE2_ERROR_UTF8_ERR20); // Isolated 10xx xxxx byte
        }
        if c >= 0xfe {
            return error(PCRE2_ERROR_UTF8_ERR21); // Invalid 0xfe or 0xff byte
        }

        if c >= 0xf8 {
            // An obsolete first byte of five or six bytes.
            return error(if c < 0xfc {
                PCRE2_ERROR_UTF8_ERR11
            } else {
                PCRE2_ERROR_UTF8_ERR12
            });
        }

        // The number of additional bytes, 1 to 3.
        let ab = usize::from(UTF8_TABLE4[usize::from(c & 0x3f)]);
        let length = string.len() - p;
        if length < ab {
            return error(match ab - length {
                1 => PCRE2_ERROR_UTF8_ERR1,
                2 => PCRE2_ERROR_UTF8_ERR2,
                _ => PCRE2_ERROR_UTF8_ERR3,
            });
        }

        // The top bits of the additional bytes, the second one first.
        let bytes = &string[p..p + ab];
        p += ab;
        if let Some(bad) = bytes.iter().position(|byte| byte & 0xc0 != 0x80) {
            return error(BAD_BYTE[bad]);
        }

        // An overlong sequence has no data bits above the ones that a
        // shorter character can have. The first two bytes show it.
        let d = bytes[0];
        match ab {
            1 if c & 0x3e == 0 => return error(PCRE2_ERROR_UTF8_ERR15),
            2 if c == 0xe0 && d & 0x20 == 0 => return error(PCRE2_ERROR_UTF8_ERR16),
            // 0xd800 to 0xdfff
            2 if c == 0xed && d >= 0xa0 => return error(PCRE2_ERROR_UTF8_ERR14),
            3 if c == 0xf0 && d & 0x30 == 0 => return error(PCRE2_ERROR_UTF8_ERR17),
            // Above 0x10ffff
            3 if c > 0xf4 || (c == 0xf4 && d > 0x8f) => return error(PCRE2_ERROR_UTF8_ERR13),
            _ => {}
        }
    }
    Ok(())
}

/// Writes a character in UTF-8 at the start of a buffer and returns the
/// number of bytes. The value is a code point up to 0x10ffff, which the
/// original asserts. A larger value takes four bytes, with its high bits
/// in the first byte cut off like in the original.
pub fn ord2utf(cvalue: u32, buffer: &mut [u8; 4]) -> usize {
    let additional = UTF8_TABLE1[..3]
        .iter()
        .take_while(|&&limit| cvalue > limit as u32)
        .count();
    let mut value = cvalue;
    for byte in buffer[1..=additional].iter_mut().rev() {
        *byte = 0x80 | (value & 0x3f) as u8;
        value >>= 6;
    }
    buffer[0] = UTF8_TABLE2[additional] | value as u8;
    additional + 1
}

/// Reads the character at a position and moves the position after it. In
/// UTF mode the character may have several bytes. The string was checked
/// before, unless the caller asked for no check. A character that is cut
/// off by the end of the string is then completed with zero bits, and the
/// position stays inside the string.
#[inline]
pub(crate) fn get_char_inc(text: &[u8], ptr: &mut usize, utf: bool) -> u32 {
    // Only damaged code leads to a position at the end of the text.
    let first = text.get(*ptr).copied().unwrap_or(0);
    *ptr += 1;
    if !utf || first < 0xc0 {
        return u32::from(first);
    }
    // A character of two bytes, such as a Cyrillic or a Greek letter.
    if first < 0xe0 {
        if let Some(&next) = text.get(*ptr) {
            *ptr += 1;
            return u32::from(first & 0x1f) << 6 | u32::from(next & 0x3f);
        }
    }
    get_char_rest(text, ptr, first)
}

/// The rest of a character of several bytes after its first byte. Out of
/// line, so that the reading of one byte stays small where it is inlined.
/// A first byte above 0xf7 is read like one of four bytes, as the macros of
/// the original do, which expect valid UTF-8.
#[inline(never)]
fn get_char_rest(text: &[u8], ptr: &mut usize, first: u8) -> u32 {
    let (additional, mut c) = match first {
        0xc0..=0xdf => (1, u32::from(first & 0x1f)),
        0xe0..=0xef => (2, u32::from(first & 0x0f)),
        _ => (3, u32::from(first & 0x07)),
    };
    for _ in 0..additional {
        let next = text.get(*ptr).copied().unwrap_or(0);
        if *ptr < text.len() {
            *ptr += 1;
        }
        c = (c << 6) | u32::from(next & 0x3f);
    }
    c
}

/// The number of code units after the first code unit of a character,
/// `GET_EXTRALEN` where `HAS_EXTRALEN` holds, and zero for a character of
/// one code unit. A first byte above 0xf7 is read like one of four bytes,
/// where the original reads the padding of its table.
pub(crate) fn extra_units(first: u8) -> usize {
    if first >= 0xc0 {
        UTF8_TABLE4
            .get(usize::from(first & 0x3f))
            .map_or(3, |&n| usize::from(n))
    } else {
        0
    }
}

/// Whether a code unit continues a character in UTF-8, `NOT_FIRSTCU`.
pub(crate) fn not_first_cu(unit: u8) -> bool {
    unit & 0xc0 == 0x80
}

/// Moves a position back to the first byte of its character, `BACKCHAR`.
/// It is for UTF mode alone. The start of the string stops the move.
pub(crate) fn back_char(text: &[u8], mut ptr: usize) -> usize {
    while ptr > 0 && text.get(ptr).is_some_and(|byte| byte & 0xc0 == 0x80) {
        ptr -= 1;
    }
    ptr
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code_unit::{forward_char, get_char_len};

    #[test]
    fn characters_are_read_by_the_mode() {
        let read = |text: &[u8], utf| {
            let mut ptr = 0;
            (get_char_inc(text, &mut ptr, utf), ptr)
        };
        assert_eq!(read(b"a", true), (0x61, 1));
        assert_eq!(read("é".as_bytes(), true), (0xe9, 2));
        assert_eq!(read("é".as_bytes(), false), (0xc3, 1));
        assert_eq!(read("€".as_bytes(), true), (0x20ac, 3));
        assert_eq!(read("😀".as_bytes(), true), (0x1f600, 4));
        // A continuation byte at the position is a character of its own.
        assert_eq!(read(b"\x85", true), (0x85, 1));
        // A character that is cut off does not move the position past the
        // end.
        assert_eq!(read(b"\xe2\x82", true).1, 2);
        assert_eq!(read(b"\xf0", true).1, 1);
        assert_eq!(read(b"\xfd", true).1, 1);
        // An obsolete first byte of five or six bytes takes three more, as
        // in the original.
        assert_eq!(read(b"\xf8\x88\x80\x80\x80", true), (0x8000, 4));
        assert_eq!(read(b"\xfd\xbf\xbf\xbf\xbf\xbf", true), (0x17_ffff, 4));
        assert_eq!(extra_units(0xf8), 3);
        assert_eq!(extra_units(0xff), 3);
    }

    #[test]
    fn forward_skips_continuation_bytes_in_utf_mode() {
        let text = "aé€".as_bytes();
        assert_eq!(forward_char(text, 2, true), 3);
        assert_eq!(forward_char(text, 4, true), 6);
        assert_eq!(forward_char(text, 1, true), 1);
        assert_eq!(forward_char(text, 2, false), 2);
        assert_eq!(forward_char(text, 6, true), 6);
    }

    #[test]
    fn character_is_read_with_its_length() {
        let text = "aé€😀".as_bytes();
        assert_eq!(get_char_len(text, 0, true), (0x61, 1));
        assert_eq!(get_char_len(text, 1, true), (0xe9, 2));
        assert_eq!(get_char_len(text, 3, true), (0x20ac, 3));
        assert_eq!(get_char_len(text, 6, true), (0x1f600, 4));
        assert_eq!(get_char_len(text, 1, false), (0xc3, 1));
        // A character that is cut off ends with the string.
        assert_eq!(get_char_len(&text[..8], 6, true).1, 2);
    }

    #[test]
    fn back_finds_the_first_byte_of_a_character() {
        let text = "aé€😀".as_bytes();
        assert_eq!(back_char(text, 0), 0);
        assert_eq!(back_char(text, 1), 1);
        assert_eq!(back_char(text, 2), 1);
        assert_eq!(back_char(text, 5), 3);
        assert_eq!(back_char(text, 9), 6);
        // Bytes that start no character at the start of a string.
        assert_eq!(back_char(b"\x80\x80", 1), 0);
        assert_eq!(back_char(text, text.len()), text.len());
    }

    fn error(code: i32, offset: usize) -> Result<(), UtfError> {
        Err(UtfError { code, offset })
    }

    #[test]
    fn the_fast_check_gives_the_errors_of_the_full_one() {
        // Every string of up to three bytes from a set that has each kind
        // of byte, alone and after a valid start, and the same with
        // pseudo-random bytes up to six.
        let kinds = [
            0x00, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0, 0xc1, 0xc2, 0xdf, 0xe0, 0xe1,
            0xed, 0xee, 0xef, 0xf0, 0xf1, 0xf4, 0xf5, 0xf7, 0xf8, 0xfb, 0xfc, 0xfe, 0xff,
        ];
        let mut strings = Vec::new();
        for &a in &kinds {
            strings.push(vec![a]);
            for &b in &kinds {
                strings.push(vec![a, b]);
                for &c in &kinds {
                    strings.push(vec![a, b, c]);
                }
            }
        }
        let mut seed = 0x2545_f491_u32;
        for _ in 0..50_000 {
            let len = (seed >> 29) as usize % 6 + 1;
            strings.push(
                (0..len)
                    .map(|_| {
                        seed ^= seed << 13;
                        seed ^= seed >> 17;
                        seed ^= seed << 5;
                        kinds[(seed >> 8) as usize % kinds.len()] | (seed as u8 & 0x0f)
                    })
                    .collect(),
            );
        }
        for tail in strings {
            for head in [&b""[..], "aé€😀".as_bytes()] {
                let string = [head, &tail].concat();
                assert_eq!(valid_utf(&string), first_error(&string, 0), "{string:x?}");
            }
        }
    }

    #[test]
    fn valid_strings_pass_the_check() {
        assert_eq!(valid_utf(b""), Ok(()));
        assert_eq!(valid_utf(b"plain"), Ok(()));
        assert_eq!(valid_utf("aé€😀\0\u{7f}".as_bytes()), Ok(()));
        // The first and the last character of every length.
        assert_eq!(valid_utf(b"\xc2\x80\xdf\xbf"), Ok(()));
        assert_eq!(valid_utf(b"\xe0\xa0\x80\xef\xbf\xbf"), Ok(()));
        assert_eq!(valid_utf(b"\xf0\x90\x80\x80\xf4\x8f\xbf\xbf"), Ok(()));
        // The characters around the surrogates.
        assert_eq!(valid_utf(b"\xed\x9f\xbf\xee\x80\x80"), Ok(()));
    }

    #[test]
    fn every_error_has_its_code_and_the_offset_of_the_character() {
        let cases: [(&[u8], i32); 36] = [
            // Bytes are missing at the end. This is found before the bytes
            // that are present are looked at.
            (b"\xc3", PCRE2_ERROR_UTF8_ERR1),
            (b"\xe2\x82", PCRE2_ERROR_UTF8_ERR1),
            (b"\xe2A", PCRE2_ERROR_UTF8_ERR1),
            (b"\xf0\x9f\x98", PCRE2_ERROR_UTF8_ERR1),
            (b"\xe2", PCRE2_ERROR_UTF8_ERR2),
            (b"\xf0\x9f", PCRE2_ERROR_UTF8_ERR2),
            (b"\xf0", PCRE2_ERROR_UTF8_ERR3),
            // An additional byte lacks the top bits 10.
            (b"\xc3A", PCRE2_ERROR_UTF8_ERR6),
            (b"\xe2A\x82", PCRE2_ERROR_UTF8_ERR6),
            (b"\xf0\xc0\x80\x80", PCRE2_ERROR_UTF8_ERR6),
            (b"\xe2\x82A", PCRE2_ERROR_UTF8_ERR7),
            (b"\xe0\x80\xff", PCRE2_ERROR_UTF8_ERR7),
            (b"\xf0\x9fA\x80", PCRE2_ERROR_UTF8_ERR7),
            (b"\xf0\x9f\x98A", PCRE2_ERROR_UTF8_ERR8),
            // A first byte of five and six bytes, whatever follows it.
            (b"\xf8", PCRE2_ERROR_UTF8_ERR11),
            (b"\xf8\x88\x80\x80\x80", PCRE2_ERROR_UTF8_ERR11),
            (b"\xfa\x7f", PCRE2_ERROR_UTF8_ERR11),
            (b"\xfb\xbf\xbf\xbf\xbf", PCRE2_ERROR_UTF8_ERR11),
            (b"\xfc", PCRE2_ERROR_UTF8_ERR12),
            (b"\xfc\x84\x80\x80\x80\x80", PCRE2_ERROR_UTF8_ERR12),
            (b"\xfd\x7f", PCRE2_ERROR_UTF8_ERR12),
            (b"\xfd\xbf\xbf\xbf\xbf\xbf", PCRE2_ERROR_UTF8_ERR12),
            // Above the last code point.
            (b"\xf4\x90\x80\x80", PCRE2_ERROR_UTF8_ERR13),
            (b"\xf5\x80\x80\x80", PCRE2_ERROR_UTF8_ERR13),
            (b"\xf7\xbf\xbf\xbf", PCRE2_ERROR_UTF8_ERR13),
            // Surrogates.
            (b"\xed\xa0\x80", PCRE2_ERROR_UTF8_ERR14),
            (b"\xed\xbf\xbf", PCRE2_ERROR_UTF8_ERR14),
            // Overlong sequences.
            (b"\xc0\x80", PCRE2_ERROR_UTF8_ERR15),
            (b"\xc1\xbf", PCRE2_ERROR_UTF8_ERR15),
            (b"\xe0\x80\x80", PCRE2_ERROR_UTF8_ERR16),
            (b"\xe0\x9f\xbf", PCRE2_ERROR_UTF8_ERR16),
            (b"\xf0\x80\x80\x80", PCRE2_ERROR_UTF8_ERR17),
            (b"\xf0\x8f\xbf\xbf", PCRE2_ERROR_UTF8_ERR17),
            (b"\xf8\x80\x80\x80\x80", PCRE2_ERROR_UTF8_ERR11),
            (b"\xfc\x80\x80\x80\x80\x80", PCRE2_ERROR_UTF8_ERR12),
            // A byte that starts no character.
            (b"\x80", PCRE2_ERROR_UTF8_ERR20),
        ];
        for (bytes, code) in cases {
            assert_eq!(valid_utf(bytes), error(code, 0), "{bytes:x?}");
            // The offset is the start of the bad character.
            let mut text = "aé€".as_bytes().to_vec();
            text.extend_from_slice(bytes);
            assert_eq!(valid_utf(&text), error(code, 6), "{bytes:x?} after text");
            // What follows a character that is complete does not matter.
            let missing = PCRE2_ERROR_UTF8_ERR3..=PCRE2_ERROR_UTF8_ERR1;
            if !missing.contains(&code) {
                text.extend_from_slice(b"z\xff");
                assert_eq!(valid_utf(&text), error(code, 6), "{bytes:x?} in text");
            }
        }
        assert_eq!(valid_utf(b"a\xbf"), error(PCRE2_ERROR_UTF8_ERR20, 1));
        assert_eq!(valid_utf(b"\xfe"), error(PCRE2_ERROR_UTF8_ERR21, 0));
        assert_eq!(valid_utf(b"ab\xff\x80"), error(PCRE2_ERROR_UTF8_ERR21, 2));
        // The first error of a string is the one that is reported.
        assert_eq!(
            valid_utf(b"\xc3\xa9\xc0\x80\xff"),
            error(PCRE2_ERROR_UTF8_ERR15, 2)
        );
    }

    /// The check and the standard library accept the same strings and find
    /// the first bad character at the same place.
    fn assert_like_the_standard_library(bytes: &[u8]) {
        let expected = std::str::from_utf8(bytes)
            .map(|_| ())
            .map_err(|error| error.valid_up_to());
        let found = valid_utf(bytes).map_err(|error| error.offset);
        assert_eq!(found, expected, "{bytes:x?}");
    }

    #[test]
    fn check_agrees_with_the_standard_library() {
        for first in 0..=255 {
            assert_like_the_standard_library(&[first]);
            for second in 0..=255 {
                assert_like_the_standard_library(&[first, second]);
            }
        }
        // All strings of three and four bytes from the bytes at the edges
        // of the ranges.
        let edges = [
            0x41, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0, 0xc2, 0xdf, 0xe0, 0xe1, 0xec,
            0xed, 0xee, 0xef, 0xf0, 0xf1, 0xf3, 0xf4, 0xf5, 0xf7, 0xf8, 0xfb, 0xfc, 0xfd, 0xfe,
            0xff,
        ];
        for a in edges {
            for b in edges {
                for c in edges {
                    assert_like_the_standard_library(&[a, b, c]);
                    for d in edges {
                        assert_like_the_standard_library(&[a, b, c, d]);
                    }
                }
            }
        }
    }

    #[test]
    fn order_of_the_checks_is_the_one_of_the_original() {
        let cases: [(&[u8], i32); 15] = [
            // Of two bad additional bytes the first one is reported.
            (b"\xe2AA", PCRE2_ERROR_UTF8_ERR6),
            (b"\xf0\x9fAA", PCRE2_ERROR_UTF8_ERR7),
            // A bad additional byte is reported before the value of the
            // character is looked at.
            (b"\xc0A", PCRE2_ERROR_UTF8_ERR6),
            (b"\xed\xa0A", PCRE2_ERROR_UTF8_ERR7),
            (b"\xf0\x80A\x80", PCRE2_ERROR_UTF8_ERR7),
            (b"\xf0\x80\x80A", PCRE2_ERROR_UTF8_ERR8),
            (b"\xf4\x90A\x80", PCRE2_ERROR_UTF8_ERR7),
            (b"\xf5\x80\x80A", PCRE2_ERROR_UTF8_ERR8),
            // A first byte of five or six bytes is refused before the bytes
            // after it are looked at.
            (b"\xf8\x80\x80\x80A", PCRE2_ERROR_UTF8_ERR11),
            (b"\xfc\x80\x80\x80\x80A", PCRE2_ERROR_UTF8_ERR12),
            (b"\xf9\x80\x80\x80\x80", PCRE2_ERROR_UTF8_ERR11),
            (b"\xfb\x87\xbf\xbf\xbf", PCRE2_ERROR_UTF8_ERR11),
            (b"\xfd\x80\x80\x80\x80\x80", PCRE2_ERROR_UTF8_ERR12),
            (b"\xfd\x83\xbf\xbf\xbf\xbf", PCRE2_ERROR_UTF8_ERR12),
            // Every first byte above 0xf4.
            (b"\xf6\x80\x80\x80", PCRE2_ERROR_UTF8_ERR13),
        ];
        for (bytes, code) in cases {
            assert_eq!(valid_utf(bytes), error(code, 0), "{bytes:x?}");
        }
    }

    #[test]
    fn check_agrees_with_the_standard_library_on_every_first_two_bytes() {
        // Every first byte outside ASCII, every second byte, and up to four
        // more bytes that continue a character or do not.
        for first in 0x80..=0xffu8 {
            for second in 0..=0xffu8 {
                for length in 0..=4 {
                    for bits in 0..1u32 << length {
                        let mut bytes = vec![first, second];
                        bytes.extend((0..length).map(|i| {
                            if (bits >> i) & 1 == 0 {
                                0x80
                            } else {
                                0x41
                            }
                        }));
                        assert_like_the_standard_library(&bytes);
                    }
                }
            }
        }
    }

    fn written(cvalue: u32) -> Vec<u8> {
        let mut buffer = [0xaa; 4];
        let length = ord2utf(cvalue, &mut buffer);
        assert!(buffer[length..].iter().all(|&byte| byte == 0xaa));
        buffer[..length].to_vec()
    }

    #[test]
    fn characters_are_written_like_the_standard_library_writes_them() {
        for cvalue in 0..=0x10_ffff {
            let bytes = written(cvalue);
            match char::from_u32(cvalue) {
                Some(character) => {
                    assert_eq!(bytes, character.to_string().as_bytes(), "{cvalue:x}");
                    assert_eq!(valid_utf(&bytes), Ok(()));
                }
                // A surrogate is written, and the check refuses it.
                None => assert_eq!(valid_utf(&bytes), error(PCRE2_ERROR_UTF8_ERR14, 0)),
            }
            let mut ptr = 0;
            assert_eq!(get_char_inc(&bytes, &mut ptr, true), cvalue);
            assert_eq!(ptr, bytes.len());
        }
    }

    #[test]
    fn large_values_take_four_bytes() {
        assert_eq!(written(0x11_0000), b"\xf4\x90\x80\x80");
        assert_eq!(written(0x1f_ffff), b"\xf7\xbf\xbf\xbf");
        // The high bits of a larger value spill into the marker bits.
        assert_eq!(written(0x20_0000), b"\xf8\x80\x80\x80");
        assert_eq!(written(0xffff_ffff), b"\xff\xbf\xbf\xbf");
    }

    #[test]
    fn tables_agree_with_each_other() {
        for (additional, &limit) in UTF8_TABLE1.iter().enumerate() {
            // The data bits of the first byte and of the additional bytes
            // make the largest value, which for four bytes stops at the
            // largest code point.
            let first = if additional == 0 {
                0x7f
            } else {
                i32::from(UTF8_TABLE3[additional])
            };
            let rest = 6 * additional;
            assert_eq!(((first << rest) | ((1 << rest) - 1)).min(0x10_ffff), limit);
            if additional > 0 {
                // The marker bits are the ones above the data bits and
                // the zero bit that ends them.
                let data = UTF8_TABLE3[additional];
                assert_eq!(UTF8_TABLE2[additional], !((data << 1) | 1));
                let low = usize::from(UTF8_TABLE2[additional] & 0x3f);
                assert_eq!(usize::from(UTF8_TABLE4[low]), additional);
            }
        }
        assert_eq!(UTF8_TABLE3[0], 0xff);
        assert_eq!(UTF8_TABLE2[0], 0);
    }
}
