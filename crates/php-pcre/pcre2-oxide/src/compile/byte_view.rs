//! The view of a pattern as bytes, for the comparisons with ASCII
//! characters.

use crate::code_unit::CodeUnit;
use std::ops::Index;

/// Every value of a byte, for the reference to the byte that a wider code
/// unit stands as.
static BYTES: [u8; 256] = {
    let mut bytes = [0; 256];
    let mut value = 0;
    while value < 256 {
        bytes[value] = value as u8;
        value += 1;
    }
    bytes
};

/// The byte that a code unit stands as. A unit above 255 is 0x80, which is
/// no ASCII character.
#[inline]
fn byte_of<U: CodeUnit>(unit: U) -> &'static u8 {
    let value = unit.to_u32() as usize;
    &BYTES[if value < 256 { value } else { 0x80 }]
}

/// A pattern as code units below 256, for the parts of the compiler that
/// compare them with ASCII characters. A code unit above 255 stands as
/// 0x80, which is no ASCII character and has no character type, as
/// `MAX_255` keeps such units out of the tables in the original.
/// Characters are read from the pattern itself. The view reads the code
/// units in their place, and an 8-bit pattern is its own view.
#[derive(Debug)]
pub(crate) struct ByteView<'a, U: CodeUnit>(&'a [U]);

impl<U: CodeUnit> Clone for ByteView<'_, U> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<U: CodeUnit> Copy for ByteView<'_, U> {}

impl<'a, U: CodeUnit> ByteView<'a, U> {
    pub(crate) fn new(units: &'a [U]) -> Self {
        ByteView(units)
    }

    #[inline]
    pub(crate) fn len(self) -> usize {
        self.0.len()
    }

    /// The byte at an index, when the pattern goes that far.
    #[inline]
    pub(crate) fn get(self, index: usize) -> Option<&'a u8> {
        match U::as_bytes(self.0) {
            Some(bytes) => bytes.get(index),
            None => self.0.get(index).map(|&unit| byte_of(unit)),
        }
    }

    /// Whether a text stands at a position.
    #[inline]
    pub(crate) fn has_at(self, at: usize, text: &[u8]) -> bool {
        let Some(units) = self.0.get(at..).and_then(|rest| rest.get(..text.len())) else {
            return false;
        };
        match U::as_bytes(units) {
            Some(bytes) => bytes == text,
            None => units
                .iter()
                .zip(text)
                .all(|(&unit, byte)| byte_of(unit) == byte),
        }
    }

    /// Whether a part of the pattern is a text.
    #[inline]
    pub(crate) fn is(self, start: usize, length: usize, text: &[u8]) -> bool {
        length == text.len() && self.has_at(start, text)
    }
}

impl<U: CodeUnit> Index<usize> for ByteView<'_, U> {
    type Output = u8;

    #[inline]
    fn index(&self, index: usize) -> &u8 {
        match U::as_bytes(self.0) {
            Some(bytes) => &bytes[index],
            None => byte_of(self.0[index]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_of_bytes_is_its_own_view() {
        let view = ByteView::new(b"a(?#\xff");
        assert_eq!(view.len(), 5);
        assert_eq!((view[0], view[4]), (b'a', 0xff));
        assert_eq!(view.get(4), Some(&0xff));
        assert_eq!(view.get(5), None);
        assert!(view.has_at(1, b"(?#") && view.has_at(5, b""));
        assert!(!view.has_at(3, b"#\xffa") && !view.has_at(6, b""));
        assert!(view.is(1, 2, b"(?") && !view.is(1, 2, b"(?#"));
    }

    #[test]
    fn a_wide_code_unit_stands_as_no_ascii_character() {
        let units: [u16; 4] = [0x61, 0xff, 0x100, 0x2028];
        let view = ByteView::new(&units);
        assert_eq!(
            [view[0], view[1], view[2], view[3]],
            [0x61, 0xff, 0x80, 0x80]
        );
        assert_eq!(view.get(3), Some(&0x80));
        assert!(view.has_at(0, b"a\xff"));
        // The text is compared with what the unit stands as.
        assert!(view.has_at(2, b"\x80"));
        let units: [u32; 2] = [0x8000_0061, 0x28];
        let view = ByteView::new(&units);
        assert_eq!((view[0], view[1]), (0x80, b'('));
        assert!(!view.has_at(0, b"a("));
    }
}
