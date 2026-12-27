//! Character tables. After pcre2_maketables.c and pcre2_chartables.c.dist.
//!
//! A set of tables consists of four parts. The first two map a character to
//! its lower case and to its other case. The third contains one bitmap of
//! 256 bits per character class. The fourth contains a set of type bits for
//! every character. The parts follow each other in one array, like in the
//! original, and are found by the offsets in the `internal` module.

use std::ops::Deref;
use std::sync::Arc;

use crate::internal::{
    CBITS_OFFSET, CBIT_CNTRL, CBIT_DIGIT, CBIT_GRAPH, CBIT_LOWER, CBIT_PRINT, CBIT_PUNCT,
    CBIT_SPACE, CBIT_UPPER, CBIT_WORD, CBIT_XDIGIT, CTYPES_OFFSET, CTYPE_DIGIT, CTYPE_LCLETTER,
    CTYPE_LETTER, CTYPE_SPACE, CTYPE_WORD, FCC_OFFSET, LCC_OFFSET, TABLES_LENGTH,
};

/// A set of character tables. The tables that are built in are static.
/// Tables that are made at run time, such as the ones that the test driver
/// loads from a file or the ones of deserialized patterns, are shared by the
/// patterns that use them.
#[derive(Debug, Clone)]
pub enum Tables {
    /// The default tables built into the library.
    Static(&'static [u8; TABLES_LENGTH]),
    /// Tables made at run time and shared by the patterns that use them.
    Shared(Arc<[u8; TABLES_LENGTH]>),
}

impl Deref for Tables {
    type Target = [u8; TABLES_LENGTH];

    fn deref(&self) -> &Self::Target {
        match self {
            Tables::Static(tables) => tables,
            Tables::Shared(tables) => tables,
        }
    }
}

impl From<&'static [u8; TABLES_LENGTH]> for Tables {
    fn from(tables: &'static [u8; TABLES_LENGTH]) -> Self {
        Tables::Static(tables)
    }
}

impl From<Arc<[u8; TABLES_LENGTH]>> for Tables {
    fn from(tables: Arc<[u8; TABLES_LENGTH]>) -> Self {
        Tables::Shared(tables)
    }
}

/// The tables that are used when a compile context has none of its own.
/// They are the tables of the C locale, which the original distributes as
/// pcre2_chartables.c.dist.
pub static DEFAULT_TABLES: [u8; TABLES_LENGTH] = maketables();

/// `isspace()` in the C locale. The vertical tab counts, as in Perl.
const fn is_space(c: u8) -> bool {
    matches!(c, b'\t' | b'\n' | 0x0b | 0x0c | b'\r' | b' ')
}

/// `pcre2_maketables()`. Builds a set of character tables. The original
/// builds them for the current locale of the C library. The port has the C
/// locale only.
pub const fn maketables() -> [u8; TABLES_LENGTH] {
    let mut tables = [0; TABLES_LENGTH];
    let mut i = 0;
    while i < 256 {
        let c = i as u8;

        // The lower casing table and the case flipping table.
        tables[LCC_OFFSET + i] = c.to_ascii_lowercase();
        tables[FCC_OFFSET + i] = if c.is_ascii_lowercase() {
            c.to_ascii_uppercase()
        } else {
            c.to_ascii_lowercase()
        };

        // The character class bitmaps.
        let byte = CBITS_OFFSET + i / 8;
        let bit = 1 << (i & 7);
        if c.is_ascii_digit() {
            tables[byte + CBIT_DIGIT] |= bit;
        }
        if c.is_ascii_uppercase() {
            tables[byte + CBIT_UPPER] |= bit;
        }
        if c.is_ascii_lowercase() {
            tables[byte + CBIT_LOWER] |= bit;
        }
        if c.is_ascii_alphanumeric() || c == b'_' {
            tables[byte + CBIT_WORD] |= bit;
        }
        if is_space(c) {
            tables[byte + CBIT_SPACE] |= bit;
        }
        if c.is_ascii_hexdigit() {
            tables[byte + CBIT_XDIGIT] |= bit;
        }
        if c.is_ascii_graphic() {
            tables[byte + CBIT_GRAPH] |= bit;
        }
        if c.is_ascii_graphic() || c == b' ' {
            tables[byte + CBIT_PRINT] |= bit;
        }
        if c.is_ascii_punctuation() {
            tables[byte + CBIT_PUNCT] |= bit;
        }
        if c.is_ascii_control() {
            tables[byte + CBIT_CNTRL] |= bit;
        }

        // The character types.
        let mut types = 0;
        if is_space(c) {
            types |= CTYPE_SPACE;
        }
        if c.is_ascii_alphabetic() {
            types |= CTYPE_LETTER;
        }
        if c.is_ascii_lowercase() {
            types |= CTYPE_LCLETTER;
        }
        if c.is_ascii_digit() {
            types |= CTYPE_DIGIT;
        }
        if c.is_ascii_alphanumeric() || c == b'_' {
            types |= CTYPE_WORD;
        }
        tables[CTYPES_OFFSET + i] = types;

        i += 1;
    }
    tables
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_class(tables: &[u8], class: usize, c: u8) -> bool {
        tables[CBITS_OFFSET + class + usize::from(c) / 8] & (1 << (c & 7)) != 0
    }

    #[test]
    fn case_tables_map_ascii_letters_only() {
        let tables = &DEFAULT_TABLES;
        assert_eq!(tables[LCC_OFFSET + usize::from(b'A')], b'a');
        assert_eq!(tables[LCC_OFFSET + usize::from(b'a')], b'a');
        assert_eq!(tables[FCC_OFFSET + usize::from(b'A')], b'a');
        assert_eq!(tables[FCC_OFFSET + usize::from(b'z')], b'Z');
        for c in [b'0', b'_', b'@', b'[', 0x80, 0xc0, 0xe9, 0xff] {
            assert_eq!(tables[LCC_OFFSET + usize::from(c)], c);
            assert_eq!(tables[FCC_OFFSET + usize::from(c)], c);
        }
    }

    #[test]
    fn class_bitmaps_follow_the_c_locale() {
        let tables = &DEFAULT_TABLES;
        assert!(in_class(tables, CBIT_SPACE, 0x0b));
        assert!(!in_class(tables, CBIT_SPACE, 0x1c));
        assert!(in_class(tables, CBIT_WORD, b'_'));
        assert!(!in_class(tables, CBIT_WORD, b'-'));
        assert!(in_class(tables, CBIT_XDIGIT, b'f') && !in_class(tables, CBIT_XDIGIT, b'g'));
        assert!(in_class(tables, CBIT_PRINT, b' ') && !in_class(tables, CBIT_GRAPH, b' '));
        assert!(in_class(tables, CBIT_PUNCT, b'~') && !in_class(tables, CBIT_PUNCT, b'a'));
        assert!(in_class(tables, CBIT_CNTRL, 0x7f) && !in_class(tables, CBIT_CNTRL, b' '));
        assert!(in_class(tables, CBIT_UPPER, b'Q') && in_class(tables, CBIT_LOWER, b'q'));
        assert!(in_class(tables, CBIT_DIGIT, b'7') && !in_class(tables, CBIT_DIGIT, b'a'));
        // Nothing above ASCII is in any class.
        let top = &tables[CBITS_OFFSET..CTYPES_OFFSET];
        assert!(top.chunks(32).all(|map| map[16..].iter().all(|&b| b == 0)));
    }

    #[test]
    fn character_types_combine_the_type_bits() {
        let types = &DEFAULT_TABLES[CTYPES_OFFSET..];
        assert_eq!(types.len(), 256);
        assert_eq!(types[usize::from(b' ')], CTYPE_SPACE);
        assert_eq!(types[usize::from(b'A')], CTYPE_LETTER | CTYPE_WORD);
        assert_eq!(
            types[usize::from(b'a')],
            CTYPE_LETTER | CTYPE_LCLETTER | CTYPE_WORD
        );
        assert_eq!(types[usize::from(b'5')], CTYPE_DIGIT | CTYPE_WORD);
        assert_eq!(types[usize::from(b'_')], CTYPE_WORD);
        assert_eq!(types[usize::from(b'-')], 0);
        assert_eq!(types[0xe9], 0);
    }
}
