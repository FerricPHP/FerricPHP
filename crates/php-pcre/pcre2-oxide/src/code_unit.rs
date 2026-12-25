//! The code units of patterns, subjects and compiled code. The original is
//! built three times, with `PCRE2_CODE_UNIT_WIDTH` 8, 16 and 32, and
//! `PCRE2_UCHAR` is the code unit of each build. The port has one generic
//! library over the types that implement `CodeUnit`, and the places where
//! the builds of the original differ ask for `U::WIDTH`.
//!
//! The 16-bit code units are UTF-16 in UTF mode, the 32-bit ones UTF-32,
//! after the macros of pcre2_intmodedep.h and pcre2_valid_utf.c.

use std::fmt::Debug;
use std::hash::Hash;

use crate::consts::{
    PCRE2_ERROR_UTF16_ERR1, PCRE2_ERROR_UTF16_ERR2, PCRE2_ERROR_UTF16_ERR3, PCRE2_ERROR_UTF32_ERR1,
    PCRE2_ERROR_UTF32_ERR2,
};
use crate::opcodes::{op_lengths, OP_TABLE_LENGTH};
use crate::utf::{self, UtfError};

mod sealed {
    pub trait Sealed {}
    impl Sealed for u8 {}
    impl Sealed for u16 {}
    impl Sealed for u32 {}
}

/// A code unit of one of the widths of the original. The trait is sealed.
pub trait CodeUnit:
    sealed::Sealed + Copy + Eq + Ord + Hash + Default + Debug + Send + Sync + 'static
{
    /// The width in bits, `PCRE2_CODE_UNIT_WIDTH`.
    const WIDTH: u32;
    /// The code units of a link in compiled code, `LINK_SIZE`.
    const LINK_SIZE: usize;
    /// The code units of a 16-bit value in compiled code, `IMM2_SIZE`.
    const IMM2_SIZE: usize;
    /// The highest value of a code unit, the highest character outside UTF
    /// mode, `MAX_UCHAR_VALUE`.
    const MAX_CHAR: u32;
    /// Whether a code unit above 127 has its other case from Unicode
    /// instead of the tables. That is so in UCP mode, and in 16 and 32 bits
    /// also in UTF mode, where such a unit is a character.
    fn unicode_case(utf: bool, ucp: bool) -> bool {
        if Self::WIDTH == 8 {
            ucp && !utf
        } else {
            utf || ucp
        }
    }
    /// The code units of the bitmap of a class, 32 bytes.
    const CLASS_MAP_SIZE: usize = 32 / (Self::WIDTH as usize / 8);
    /// The first value of the item of a class that refers to its lists of
    /// characters, `XCL_LIST`. In 8 bits the item has two code units.
    const XCL_LIST: u32 = if Self::WIDTH == 8 { 0x10 } else { 0x1000 };
    /// The lengths of the opcodes, `OP_lengths` of this width.
    const OP_LENGTHS: [usize; OP_TABLE_LENGTH] =
        op_lengths(Self::LINK_SIZE, Self::IMM2_SIZE, Self::CLASS_MAP_SIZE);

    /// The value of the code unit.
    fn to_u32(self) -> u32;
    /// A code unit with the low bits of a value.
    fn from_u32(value: u32) -> Self;

    /// Checks a string for valid UTF of this width.
    fn valid_utf(text: &[Self]) -> Result<(), UtfError>;
    /// Reads the character at a position and moves the position after it,
    /// `GETCHARINC`. Without UTF a character is one code unit.
    fn get_char_inc(text: &[Self], ptr: &mut usize, utf: bool) -> u32;
    /// Reads the character at a position of text that may be invalid UTF
    /// and moves the position after it, `GETCHARINC_INVALID`. Gives nothing
    /// for an invalid sequence and moves after that. In UTF-8 it is the
    /// longest start of a valid character, or one byte without one. In the
    /// other widths it is one code unit.
    fn get_char_inc_invalid(text: &[Self], ptr: &mut usize) -> Option<u32>;
    /// The number of code units after the first one of a character,
    /// `GET_EXTRALEN`, zero for a character of one code unit.
    fn extra_units(first: Self) -> usize;
    /// Whether a code unit continues a character in UTF mode,
    /// `NOT_FIRSTCU`.
    fn not_first_cu(unit: Self) -> bool;
    /// Moves a position in UTF mode back to the first code unit of its
    /// character, `BACKCHAR`. The start of the text stops the move.
    fn back_char(text: &[Self], ptr: usize) -> usize;
    /// Writes a character in UTF form, `PRIV(ord2utf)`, and returns the
    /// number of code units. The buffer has room for six code units, the
    /// most that a character takes in any width.
    fn ord2utf(c: u32, buffer: &mut [Self]) -> usize;
    /// A byte of code units in little-endian order, as the original reads
    /// the bitmap of a class through a pointer to bytes.
    fn byte_of(units: &[Self], index: usize) -> Option<u8>;
    /// The units as bytes, for 8-bit units alone.
    fn as_bytes(units: &[Self]) -> Option<&[u8]>;
    /// The code unit with an index in bytes in little-endian order, as
    /// the original writes the bitmap of a class.
    fn unit_of(bytes: &[u8], index: usize) -> Self;
    /// Writes the bitmap of a class at an index of the code, its bytes in
    /// little-endian order, as the original copies the map with
    /// `memcpy()`. Tells whether the map had room there. A map without
    /// room is left out whole.
    fn put_class_map(code: &mut [Self], index: usize, bits: &[u8; 32]) -> bool;
    /// A value of two or of four bytes in little-endian order at an offset
    /// in bytes, as the original reads an item of a list of characters
    /// through a pointer to values of 16 or of 32 bits. Nothing for a
    /// value that is not whole inside the units.
    fn list_item(units: &[Self], pos: usize, width: usize) -> Option<u32>;
}

/// `CodeUnit::list_item` for a value that lies across the code units,
/// which only damaged lists have.
fn list_item_by_bytes<U: CodeUnit>(units: &[U], pos: usize, width: usize) -> Option<u32> {
    let mut bytes = [0; 4];
    for (k, byte) in bytes.get_mut(..width)?.iter_mut().enumerate() {
        *byte = U::byte_of(units, pos.checked_add(k)?)?;
    }
    match width {
        2 => Some(u32::from(u16::from_le_bytes([bytes[0], bytes[1]]))),
        4 => Some(u32::from_le_bytes(bytes)),
        _ => None,
    }
}

/// Reads the character at a position, `GETCHARINC`.
#[inline]
pub(crate) fn get_char_inc<U: CodeUnit>(text: &[U], ptr: &mut usize, utf: bool) -> u32 {
    U::get_char_inc(text, ptr, utf)
}

/// Reads the character at a position without a move and tells its length
/// in code units, `GETCHARLEN`.
#[inline]
pub(crate) fn get_char_len<U: CodeUnit>(text: &[U], ptr: usize, utf: bool) -> (u32, usize) {
    let mut end = ptr;
    let c = U::get_char_inc(text, &mut end, utf);
    (c, end - ptr)
}

/// Moves a position in UTF mode back to the start of its character,
/// `BACKCHAR`.
pub(crate) fn back_char<U: CodeUnit>(text: &[U], ptr: usize) -> usize {
    U::back_char(text, ptr)
}

/// Moves a position in UTF mode back to the start of its character, but
/// not past `start`, which may be inside the character after `\C`.
/// `BACKCHAR_TO`.
pub(crate) fn back_char_to<U: CodeUnit>(text: &[U], ptr: usize, start: usize) -> usize {
    back_char(text, ptr).max(start)
}

/// Moves a position in UTF mode to the start of the next character,
/// `FORWARDCHARTEST` up to the end of the text.
pub(crate) fn forward_char<U: CodeUnit>(text: &[U], mut ptr: usize, utf: bool) -> usize {
    if utf {
        while ptr < text.len() && U::not_first_cu(text[ptr]) {
            ptr += 1;
        }
    }
    ptr
}

/// Moves a position over the code units that continue a character, but not
/// to `end` or beyond.
pub(crate) fn skip_continuation<U: CodeUnit>(text: &[U], mut ptr: usize, end: usize) -> usize {
    while ptr < end && U::not_first_cu(text[ptr]) {
        ptr += 1;
    }
    ptr
}

/// Writes a character in UTF form, `PRIV(ord2utf)`.
pub(crate) fn ord2utf<U: CodeUnit>(c: u32, buffer: &mut [U]) -> usize {
    U::ord2utf(c, buffer)
}

impl CodeUnit for u8 {
    const WIDTH: u32 = 8;
    const LINK_SIZE: usize = 2;
    const IMM2_SIZE: usize = 2;
    const MAX_CHAR: u32 = 0xff;

    fn to_u32(self) -> u32 {
        u32::from(self)
    }

    fn from_u32(value: u32) -> Self {
        value as u8
    }

    fn valid_utf(text: &[Self]) -> Result<(), UtfError> {
        utf::valid_utf(text)
    }

    #[inline]
    fn get_char_inc(text: &[Self], ptr: &mut usize, utf: bool) -> u32 {
        utf::get_char_inc(text, ptr, utf)
    }

    fn get_char_inc_invalid(text: &[Self], ptr: &mut usize) -> Option<u32> {
        let first = text[*ptr];
        *ptr += 1;
        if first < 0x80 {
            return Some(u32::from(first));
        }
        // The second byte has a smaller range after some of the first ones,
        // which leaves out overlong forms, surrogates and values above
        // U+10FFFF.
        let mut range = match first {
            0xe0 => 0xa0..=0xbf,
            0xed => 0x80..=0x9f,
            0xf0 => 0x90..=0xbf,
            0xf4 => 0x80..=0x8f,
            0xc2..=0xf3 => 0x80..=0xbf,
            _ => return None,
        };
        let extra = utf::extra_units(first);
        let mut c = u32::from(first & (0x3f >> extra));
        for _ in 0..extra {
            let next = *text.get(*ptr).filter(|&next| range.contains(next))?;
            *ptr += 1;
            c = (c << 6) | u32::from(next & 0x3f);
            range = 0x80..=0xbf;
        }
        Some(c)
    }

    fn extra_units(first: Self) -> usize {
        utf::extra_units(first)
    }

    fn not_first_cu(unit: Self) -> bool {
        utf::not_first_cu(unit)
    }

    fn back_char(text: &[Self], ptr: usize) -> usize {
        utf::back_char(text, ptr)
    }

    fn as_bytes(units: &[Self]) -> Option<&[u8]> {
        Some(units)
    }

    fn byte_of(units: &[Self], index: usize) -> Option<u8> {
        units.get(index).copied()
    }

    fn unit_of(bytes: &[u8], index: usize) -> Self {
        bytes[index]
    }

    fn put_class_map(code: &mut [Self], index: usize, bits: &[u8; 32]) -> bool {
        match code.get_mut(index..).and_then(<[u8]>::first_chunk_mut) {
            Some(map) => {
                *map = *bits;
                true
            }
            None => false,
        }
    }

    fn list_item(units: &[Self], pos: usize, width: usize) -> Option<u32> {
        let bytes = units.get(pos..pos.checked_add(width)?)?;
        Some(match *bytes {
            [a, b] => u32::from(u16::from_le_bytes([a, b])),
            [a, b, c, d] => u32::from_le_bytes([a, b, c, d]),
            _ => return None,
        })
    }

    fn ord2utf(c: u32, buffer: &mut [Self]) -> usize {
        let mut units = [0; 4];
        let length = utf::ord2utf(c, &mut units);
        buffer[..length].copy_from_slice(&units[..length]);
        length
    }
}

/// A high surrogate, the first half of a character from 0x10000 on.
fn is_high_surrogate(c: u32) -> bool {
    c & 0xfc00 == 0xd800
}

/// A low surrogate, the second half.
fn is_low_surrogate(c: u32) -> bool {
    c & 0xfc00 == 0xdc00
}

impl CodeUnit for u16 {
    const WIDTH: u32 = 16;
    const LINK_SIZE: usize = 1;
    const IMM2_SIZE: usize = 1;
    const MAX_CHAR: u32 = 0xffff;

    fn to_u32(self) -> u32 {
        u32::from(self)
    }

    fn from_u32(value: u32) -> Self {
        value as u16
    }

    fn valid_utf(text: &[Self]) -> Result<(), UtfError> {
        let mut p = 0;
        while p < text.len() {
            let c = u32::from(text[p]);
            if c & 0xf800 == 0xd800 {
                if !is_high_surrogate(c) {
                    return Err(UtfError {
                        code: PCRE2_ERROR_UTF16_ERR3,
                        offset: p,
                    });
                }
                // A high surrogate needs a low one after it.
                let Some(&next) = text.get(p + 1) else {
                    return Err(UtfError {
                        code: PCRE2_ERROR_UTF16_ERR1,
                        offset: p,
                    });
                };
                if !is_low_surrogate(u32::from(next)) {
                    return Err(UtfError {
                        code: PCRE2_ERROR_UTF16_ERR2,
                        offset: p,
                    });
                }
                p += 1;
            }
            p += 1;
        }
        Ok(())
    }

    #[inline]
    fn get_char_inc(text: &[Self], ptr: &mut usize, utf: bool) -> u32 {
        let c = u32::from(text[*ptr]);
        *ptr += 1;
        if !utf || !is_high_surrogate(c) {
            return c;
        }
        // A pair cut off by the end of the text is completed with zero bits.
        let low = text.get(*ptr).map_or(0, |&low| u32::from(low));
        if *ptr < text.len() {
            *ptr += 1;
        }
        (((c & 0x3ff) << 10) | (low & 0x3ff)) + 0x10000
    }

    fn get_char_inc_invalid(text: &[Self], ptr: &mut usize) -> Option<u32> {
        let c = u32::from(text[*ptr]);
        *ptr += 1;
        if is_low_surrogate(c) {
            return None;
        }
        if !is_high_surrogate(c) {
            return Some(c);
        }
        let low = *text.get(*ptr).filter(|&&low| Self::not_first_cu(low))?;
        *ptr += 1;
        Some((((c & 0x3ff) << 10) | (u32::from(low) & 0x3ff)) + 0x10000)
    }

    fn extra_units(first: Self) -> usize {
        usize::from(is_high_surrogate(u32::from(first)))
    }

    fn not_first_cu(unit: Self) -> bool {
        is_low_surrogate(u32::from(unit))
    }

    fn back_char(text: &[Self], ptr: usize) -> usize {
        if ptr > 0 && text.get(ptr).is_some_and(|&unit| Self::not_first_cu(unit)) {
            ptr - 1
        } else {
            ptr
        }
    }

    fn ord2utf(c: u32, buffer: &mut [Self]) -> usize {
        if c <= 0xffff {
            buffer[0] = c as u16;
            return 1;
        }
        let c = c - 0x10000;
        buffer[0] = (0xd800 | (c >> 10)) as u16;
        buffer[1] = (0xdc00 | (c & 0x3ff)) as u16;
        2
    }

    fn as_bytes(_units: &[Self]) -> Option<&[u8]> {
        None
    }

    fn byte_of(units: &[Self], index: usize) -> Option<u8> {
        units
            .get(index / 2)
            .map(|unit| unit.to_le_bytes()[index % 2])
    }

    fn unit_of(bytes: &[u8], index: usize) -> Self {
        u16::from_le_bytes([bytes[2 * index], bytes[2 * index + 1]])
    }

    fn put_class_map(code: &mut [Self], index: usize, bits: &[u8; 32]) -> bool {
        let Some(map) = code
            .get_mut(index..)
            .and_then(<[u16]>::first_chunk_mut::<16>)
        else {
            return false;
        };
        for (unit, pair) in map.iter_mut().zip(bits.as_chunks().0) {
            *unit = u16::from_le_bytes(*pair);
        }
        true
    }

    fn list_item(units: &[Self], pos: usize, width: usize) -> Option<u32> {
        match (width, pos % 2) {
            (2, 0) => units.get(pos / 2).map(|&unit| u32::from(unit)),
            (4, 0) => {
                let [a, b] = units.get(pos / 2)?.to_le_bytes();
                let [c, d] = units.get(pos / 2 + 1)?.to_le_bytes();
                Some(u32::from_le_bytes([a, b, c, d]))
            }
            _ => list_item_by_bytes(units, pos, width),
        }
    }
}

impl CodeUnit for u32 {
    const WIDTH: u32 = 32;
    const LINK_SIZE: usize = 1;
    const IMM2_SIZE: usize = 1;
    const MAX_CHAR: u32 = u32::MAX;

    fn to_u32(self) -> u32 {
        self
    }

    fn from_u32(value: u32) -> Self {
        value
    }

    fn valid_utf(text: &[Self]) -> Result<(), UtfError> {
        for (offset, &c) in text.iter().enumerate() {
            let code = if c & 0xffff_f800 == 0xd800 {
                PCRE2_ERROR_UTF32_ERR1
            } else if c > 0x10_ffff {
                PCRE2_ERROR_UTF32_ERR2
            } else {
                continue;
            };
            return Err(UtfError { code, offset });
        }
        Ok(())
    }

    #[inline]
    fn get_char_inc(text: &[Self], ptr: &mut usize, _utf: bool) -> u32 {
        let c = text[*ptr];
        *ptr += 1;
        c
    }

    fn get_char_inc_invalid(text: &[Self], ptr: &mut usize) -> Option<u32> {
        let c = text[*ptr];
        *ptr += 1;
        char::from_u32(c).map(u32::from)
    }

    fn extra_units(_first: Self) -> usize {
        0
    }

    fn not_first_cu(_unit: Self) -> bool {
        false
    }

    fn back_char(_text: &[Self], ptr: usize) -> usize {
        ptr
    }

    fn ord2utf(c: u32, buffer: &mut [Self]) -> usize {
        buffer[0] = c;
        1
    }

    fn as_bytes(_units: &[Self]) -> Option<&[u8]> {
        None
    }

    fn byte_of(units: &[Self], index: usize) -> Option<u8> {
        units
            .get(index / 4)
            .map(|unit| unit.to_le_bytes()[index % 4])
    }

    fn unit_of(bytes: &[u8], index: usize) -> Self {
        let at = 4 * index;
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    fn put_class_map(code: &mut [Self], index: usize, bits: &[u8; 32]) -> bool {
        let Some(map) = code
            .get_mut(index..)
            .and_then(<[u32]>::first_chunk_mut::<8>)
        else {
            return false;
        };
        for (unit, four) in map.iter_mut().zip(bits.as_chunks().0) {
            *unit = u32::from_le_bytes(*four);
        }
        true
    }

    fn list_item(units: &[Self], pos: usize, width: usize) -> Option<u32> {
        match (width, pos % 4) {
            (4, 0) => units.get(pos / 4).copied(),
            (2, half @ (0 | 2)) => {
                let bytes = units.get(pos / 4)?.to_le_bytes();
                Some(u32::from(u16::from_le_bytes([
                    bytes[half],
                    bytes[half + 1],
                ])))
            }
            _ => list_item_by_bytes(units, pos, width),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LINK_SIZE;
    use crate::internal::IMM2_SIZE;

    #[test]
    fn the_8_bit_unit_has_the_sizes_of_the_original() {
        assert_eq!(<u8 as CodeUnit>::LINK_SIZE, LINK_SIZE);
        assert_eq!(<u8 as CodeUnit>::IMM2_SIZE, IMM2_SIZE);
        assert_eq!(u8::from_u32(0x1234), 0x34);
        assert_eq!(0xe9u8.to_u32(), 0xe9);
        let mut ptr = 0;
        assert_eq!(u8::get_char_inc("é".as_bytes(), &mut ptr, true), 0xe9);
        assert_eq!(ptr, 2);
        assert_eq!(u8::extra_units(0xe2), 2);
        assert!(u8::not_first_cu(0x80));
    }

    /// The items of a list of characters are the same values in the code
    /// units of every width, at every place in bytes.
    #[test]
    fn list_items_are_read_alike_in_every_width() {
        let bytes: Vec<u8> = (1..=24).collect();
        let wide: Vec<u16> = (0..12).map(|i| u16::unit_of(&bytes, i)).collect();
        let wider: Vec<u32> = (0..6).map(|i| u32::unit_of(&bytes, i)).collect();
        for width in [2, 4] {
            for pos in 0..=24 {
                let expected = u8::list_item(&bytes, pos, width);
                assert_eq!(expected.is_some(), pos + width <= 24, "{pos} {width}");
                assert_eq!(u16::list_item(&wide, pos, width), expected, "{pos} {width}");
                assert_eq!(
                    u32::list_item(&wider, pos, width),
                    expected,
                    "{pos} {width}"
                );
            }
        }
        assert_eq!(
            u8::list_item(&bytes, 0, 2),
            Some(u16::from_le_bytes([1, 2]).into())
        );
        assert_eq!(u8::list_item(&bytes, 0, 3), None);
        assert_eq!(u16::list_item(&wide, 0, 3), None);
        assert_eq!(u32::list_item(&wider, usize::MAX, 4), None);
    }

    /// The bitmap of a class goes into the code whole, with the units
    /// that `unit_of` gives, or not at all when it has no room.
    #[test]
    fn class_map_is_written_whole_or_not_at_all() {
        fn check<U: CodeUnit>() {
            let bits: [u8; 32] = std::array::from_fn(|i| 7 * i as u8 + 1);
            let size = U::CLASS_MAP_SIZE;
            let expected: Vec<U> = (0..size).map(|i| U::unit_of(&bits, i)).collect();
            let filler = U::from_u32(0xa5);
            for room in 0..size + 3 {
                for index in 0..room + 2 {
                    let mut code = vec![filler; room];
                    let fits = index + size <= room;
                    assert_eq!(U::put_class_map(&mut code, index, &bits), fits);
                    let mut after = vec![filler; room];
                    if fits {
                        after[index..index + size].copy_from_slice(&expected);
                    }
                    assert_eq!(code, after, "{} {room} {index}", U::WIDTH);
                }
            }
            let mut code = vec![filler; 2 * size];
            assert!(!U::put_class_map(&mut code, usize::MAX, &bits));
            assert_eq!(code, vec![filler; 2 * size]);
        }
        check::<u8>();
        check::<u16>();
        check::<u32>();
    }

    #[test]
    fn invalid_sequences_are_read_as_their_longest_valid_start() {
        /// The length of each item that is read, negative for an invalid one.
        fn lengths<U: CodeUnit>(text: &[U]) -> Vec<isize> {
            let (mut ptr, mut found) = (0, Vec::new());
            while ptr < text.len() {
                let start = ptr;
                let sign = U::get_char_inc_invalid(text, &mut ptr).map_or(-1, |_| 1);
                found.push(sign * (ptr - start) as isize);
            }
            found
        }
        // Every start of one to four bytes against the decoder of std, which
        // splits invalid text in the same way.
        let some = [
            0x00, 0x41, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0, 0xc1, 0xc2, 0xdf, 0xe0,
            0xe1, 0xec, 0xed, 0xee, 0xef, 0xf0, 0xf1, 0xf3, 0xf4, 0xf5, 0xf8, 0xfc, 0xff,
        ];
        for number in 0..some.len().pow(4) {
            let text: [u8; 4] =
                std::array::from_fn(|i| some[number / some.len().pow(i as u32) % some.len()]);
            for length in 1..=4 {
                let text = &text[..length];
                let mut expected = Vec::new();
                for chunk in text.utf8_chunks() {
                    expected.extend(chunk.valid().chars().map(|c| c.len_utf8() as isize));
                    if !chunk.invalid().is_empty() {
                        expected.push(-(chunk.invalid().len() as isize));
                    }
                }
                assert_eq!(lengths(text), expected, "{text:x?}");
            }
        }
        for c in [
            '\u{7ff}',
            '\u{800}',
            '\u{d7ff}',
            '\u{ffff}',
            '\u{10000}',
            '\u{10ffff}',
        ] {
            let text = c.to_string();
            assert_eq!(
                u8::get_char_inc_invalid(text.as_bytes(), &mut 0),
                Some(c.into())
            );
            let text: Vec<u16> = text.encode_utf16().collect();
            assert_eq!(u16::get_char_inc_invalid(&text, &mut 0), Some(c.into()));
        }
        assert_eq!(
            lengths(&[0xd800u16, 0xd800, 0xdc00, 0xdc00, 0x41, 0xdbff]),
            [-1, 2, -1, 1, -1]
        );
        assert_eq!(
            lengths(&[0xd7ffu32, 0xd800, 0xdfff, 0xe000, 0x10ffff, 0x110000]),
            [1, -1, -1, 1, 1, -1]
        );
    }

    #[test]
    fn utf_16_has_surrogate_pairs() {
        let text: Vec<u16> = "a\u{1f600}b".encode_utf16().collect();
        assert_eq!(text.len(), 4);
        let mut ptr = 1;
        assert_eq!(u16::get_char_inc(&text, &mut ptr, true), 0x1f600);
        assert_eq!(ptr, 3);
        assert_eq!(u16::back_char(&text, 2), 1);
        let mut buffer = [0u16; 2];
        assert_eq!(u16::ord2utf(0x1f600, &mut buffer), 2);
        assert_eq!(buffer, [text[1], text[2]]);
        assert_eq!(u16::valid_utf(&text), Ok(()));
        let error = |code, offset| Err(UtfError { code, offset });
        assert_eq!(
            u16::valid_utf(&[0x61, 0xd800]),
            error(PCRE2_ERROR_UTF16_ERR1, 1)
        );
        assert_eq!(
            u16::valid_utf(&[0xd800, 0x61]),
            error(PCRE2_ERROR_UTF16_ERR2, 0)
        );
        assert_eq!(u16::valid_utf(&[0xdc00]), error(PCRE2_ERROR_UTF16_ERR3, 0));
        assert_eq!(<u16 as CodeUnit>::CLASS_MAP_SIZE, 16);
    }

    /// Compiles and matches a pattern in a width, for a first look at the
    /// libraries of 16 and 32 bits.
    fn wide_match<U: CodeUnit>(pattern: &str, subject: &str, options: u32) -> (i32, Vec<usize>) {
        let units = |text: &str| -> Vec<U> {
            if U::WIDTH == 16 {
                text.encode_utf16()
                    .map(u32::from)
                    .map(U::from_u32)
                    .collect()
            } else {
                text.chars().map(u32::from).map(U::from_u32).collect()
            }
        };
        let code = crate::compile(&units(pattern), options, None).expect("a valid pattern");
        let mut data = crate::MatchData::from_pattern(&code);
        let rc = crate::match_pattern(&code, &units(subject), 0, 0, &mut data, None);
        (rc, data.ovector().to_vec())
    }

    #[test]
    fn wide_libraries_compile_and_match() {
        use crate::consts::PCRE2_UTF;
        for options in [0, PCRE2_UTF] {
            assert_eq!(
                wide_match::<u16>("a(b+)c", "xabbc", options),
                (2, vec![1, 5, 2, 4])
            );
            assert_eq!(
                wide_match::<u32>("a(b+)c", "xabbc", options),
                (2, vec![1, 5, 2, 4])
            );
        }
        // A character outside the plane of 16 bits is two units in UTF-16.
        assert_eq!(
            wide_match::<u16>("\u{1f600}.", "a\u{1f600}\u{1f601}", PCRE2_UTF),
            (1, vec![1, 5])
        );
        assert_eq!(
            wide_match::<u32>("\u{1f600}.", "a\u{1f600}\u{1f601}", PCRE2_UTF),
            (1, vec![1, 3])
        );
        assert_eq!(
            wide_match::<u16>("[\u{100}-\u{200}]+", "a\u{150}\u{151}", 0),
            (1, vec![1, 3])
        );
        // The first code unit that a lookahead asserts is the whole unit.
        assert_eq!(
            wide_match::<u16>("(?=\u{1234})", "a\u{1234}", 0),
            (1, vec![1, 1])
        );
        assert_eq!(
            wide_match::<u32>("(?=\u{10fffe})", "a\u{10fffe}", 0),
            (1, vec![1, 1])
        );
    }

    /// The code units of a text, one for each character.
    fn units<U: CodeUnit>(text: &str) -> Vec<U> {
        text.chars().map(u32::from).map(U::from_u32).collect()
    }

    /// Compiles a pattern of ASCII characters, with a context that has
    /// extra options, and gives the error code of a failure.
    fn wide_compile<U: CodeUnit>(pattern: &str, options: u32, extra: u32) -> Result<(), i32> {
        let mut context = crate::CompileContext::new();
        context.set_compile_extra_options(extra);
        crate::compile(&units::<U>(pattern), options, Some(&context))
            .map(|_| ())
            .map_err(|error| error.code)
    }

    // The expected values of the tests below come from the 16-bit and the
    // 32-bit library of the original.

    #[test]
    fn wide_code_units_above_127_have_the_cases_of_unicode_in_utf_mode() {
        use crate::consts::{PCRE2_CASELESS, PCRE2_UTF};
        let caseless = PCRE2_UTF | PCRE2_CASELESS;
        // The first code unit of the pattern has two cases.
        assert_eq!(
            wide_match::<u16>("\u{391}", "\u{3b1}", caseless),
            (1, vec![0, 1])
        );
        assert_eq!(
            wide_match::<u32>("\u{391}", "\u{3b1}", caseless),
            (1, vec![0, 1])
        );
        assert_eq!(
            wide_match::<u16>("\u{391}+", "\u{391}\u{3b1}\u{3b1}", caseless),
            (1, vec![0, 3])
        );
        // A character with three cases starts with any of them.
        assert_eq!(
            wide_match::<u16>("\u{3a3}\u{3a3}", "x\u{3c3}\u{3c2}", caseless),
            (1, vec![1, 3])
        );
        // Without a case the names of two groups differ.
        assert_eq!(
            wide_match::<u16>("(?<\u{5d0}>a)(?<\u{5d1}>b)(?&\u{5d0})", "aba", PCRE2_UTF),
            (3, vec![0, 3, 0, 1, 1, 2])
        );
    }

    #[test]
    fn wide_classes_have_the_characters_from_256_on() {
        use crate::consts::{PCRE2_CASELESS, PCRE2_ERROR_NOMATCH, PCRE2_UCP, PCRE2_UTF};
        // A class with many ranges keeps them in lists.
        let spaces = "[\u{1680}\u{180e}\u{2000}-\u{200a}\u{202f}\u{205f}\u{3000}]+";
        for options in [0, PCRE2_UTF] {
            assert_eq!(
                wide_match::<u16>(spaces, "a\u{1680}\u{2005}\u{3000}", options),
                (1, vec![1, 4])
            );
            assert_eq!(
                wide_match::<u32>(spaces, "a\u{1680}\u{2005}\u{3000}", options),
                (1, vec![1, 4])
            );
        }
        // The 32-bit library has a list for the characters from 0x80000000
        // on, which no text of Rust has.
        let high = "[\\x{3000}-\\x{3001}\\x{3003}-\\x{3004}\\x{3006}-\\x{3007}\\x{8000}-\\x{ffff}\\x{100001}-\\x{100002}\\x{100004}-\\x{100005}\\x{90000000}-\\x{ffffffff}]";
        let code = crate::compile(&units::<u32>(high), 0, None).expect("a valid pattern");
        let mut data = crate::MatchData::from_pattern(&code);
        let subject = [0x8fff_ffff, 0x9000_0000, 0xffff_ffff, 0x3002];
        let rc = crate::match_pattern(&code, &subject, 0, 0, &mut data, None);
        assert_eq!((rc, data.ovector()), (1, &[1, 2][..]));

        // The map of a class is not the whole class, so a class of all
        // characters below 256 is no class of all characters, and two
        // negated classes with maps apart have characters in common.
        assert_eq!(
            wide_match::<u16>("[\\x00-\\xff]", "\u{100}", 0).0,
            PCRE2_ERROR_NOMATCH
        );
        assert_eq!(
            wide_match::<u16>("[^\\x00-\\x7f]+[^\\x80-\\xff]", "\u{100}\u{100}", 0),
            (1, vec![0, 2])
        );

        // The value that ends a list of cases is a code unit of 32 bits,
        // which is in no list.
        let code = crate::compile(&units::<u32>("k"), PCRE2_CASELESS | PCRE2_UCP, None)
            .expect("a valid pattern");
        let rc = crate::match_pattern(&code, &[u32::MAX], 0, 0, &mut data, None);
        assert_eq!(rc, PCRE2_ERROR_NOMATCH);
    }

    #[test]
    fn wide_libraries_have_their_own_limits_and_items() {
        use crate::consts::{PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES, PCRE2_UCP, PCRE2_UTF};
        // The item for UTF mode names the width.
        assert_eq!(wide_compile::<u16>("(*UTF16)a", 0, 0), Ok(()));
        assert_eq!(wide_compile::<u32>("(*UTF32)a", 0, 0), Ok(()));
        assert_eq!(wide_compile::<u8>("(*UTF8)a", 0, 0), Ok(()));
        assert_eq!(wide_compile::<u16>("(*UTF8)a", 0, 0), Err(160));
        assert_eq!(wide_compile::<u8>("(*UTF16)a", 0, 0), Err(160));

        // The name of a verb has its length in a code unit.
        let mark = format!("(*MARK:{})a", "n".repeat(300));
        assert_eq!(wide_compile::<u8>(&mark, 0, 0), Err(176));
        assert_eq!(wide_compile::<u16>(&mark, 0, 0), Ok(()));
        let code = crate::compile(&units::<u16>(&mark), 0, None).expect("a valid pattern");
        let mut data = crate::MatchData::from_pattern(&code);
        assert_eq!(
            crate::match_pattern(&code, &units::<u16>("a"), 0, 0, &mut data, None),
            1
        );
        assert_eq!(data.mark(&code).map(<[u16]>::len), Some(300));

        // UTF-16 has no surrogates of their own.
        let surrogates = PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES;
        assert_eq!(wide_compile::<u16>("a", PCRE2_UTF, surrogates), Err(191));
        assert_eq!(wide_compile::<u32>("a", PCRE2_UTF, surrogates), Ok(()));
        assert_eq!(wide_compile::<u8>("a", PCRE2_UTF, surrogates), Ok(()));

        // The Turkish letters are code units of the wide libraries.
        let turkish = crate::consts::PCRE2_EXTRA_TURKISH_CASING;
        assert_eq!(wide_compile::<u8>("a", PCRE2_UCP, turkish), Err(205));
        assert_eq!(wide_compile::<u16>("a", PCRE2_UCP, turkish), Ok(()));

        // The 32-bit library nests twice as many groups with options.
        let nested = format!("{}a{}", "(?|".repeat(700), ")".repeat(700));
        let mut context = crate::CompileContext::new();
        context.set_parens_nest_limit(1000);
        let compiles = |width: u32| match width {
            16 => crate::compile(&units::<u16>(&nested), 0, Some(&context)).map(|_| ()),
            _ => crate::compile(&units::<u32>(&nested), 0, Some(&context)).map(|_| ()),
        };
        assert_eq!(compiles(16).map_err(|error| error.code), Err(184));
        assert_eq!(compiles(32).map_err(|error| error.code), Ok(()));

        // One message names the UTF form of the library.
        let message = |buffer: &[u16]| {
            let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
            String::from_utf16_lossy(&buffer[..end])
        };
        let mut buffer = [0u16; 80];
        assert_eq!(crate::get_error_message(136, &mut buffer), 58);
        assert_eq!(
            message(&buffer),
            "\\C is not allowed in a lookbehind assertion in UTF-16 mode"
        );
        assert_eq!(crate::get_error_message(-1, &mut buffer), 8);
        assert_eq!(message(&buffer), "no match");
    }

    #[test]
    fn utf_32_has_one_unit_per_character() {
        assert_eq!(u32::valid_utf(&[0x10_ffff]), Ok(()));
        let error = |code, offset| Err(UtfError { code, offset });
        assert_eq!(
            u32::valid_utf(&[0x61, 0xdfff]),
            error(PCRE2_ERROR_UTF32_ERR1, 1)
        );
        assert_eq!(
            u32::valid_utf(&[0x11_0000]),
            error(PCRE2_ERROR_UTF32_ERR2, 0)
        );
        assert_eq!(<u32 as CodeUnit>::CLASS_MAP_SIZE, 8);
        assert_eq!(u32::byte_of(&[0x0403_0201], 2), Some(3));
    }
}
