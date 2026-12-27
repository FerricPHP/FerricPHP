//! Internals that the test driver reads, like pcre2test of the original
//! reads pcre2_internal.h. They are no part of the public interface.

pub use crate::compile::{Header, RealCode};
pub use crate::match_data::{Word, WORD_BYTES};
pub use crate::name_table::NameTable;
pub use crate::opcodes::*;
pub use crate::r#match::native::{
    Attempt, Call, FrameStack, Native, NativeCode, PlainCode, StackNeeds, CALL_FIELDS, CALL_TEXT,
    HOT_TEXT, NATIVE_BAIL, NATIVE_MATCH, NATIVE_NOMATCH, NATIVE_ROOM,
};
pub use crate::r#match::program::{
    FirstUnits, Inst, Item, Program, RepMode, Wide, WideTest, MAX_INSTS, NONE, UNLIMITED,
};
pub use crate::serialize::{decoded_header_fits, serialized_data_count, serialized_data_header};
pub use crate::tables::DEFAULT_TABLES;

/// The number of code units in a 16-bit number inside a compiled pattern.
pub const IMM2_SIZE: usize = 2;

/// The group number of a recursion condition that tests for any recursion,
/// `(?(R)`.
pub const RREF_ANY: u32 = 0xffff;

/// The first number of the compile errors. The ones below are the errors of
/// matching and of UTF checks.
pub const COMPILE_ERROR_BASE: i32 = 100;

/// Marks a block of memory as a compiled pattern, the characters `PCRE`.
pub const MAGIC_NUMBER: u32 = 0x5043_5245;

// The optimization flags of a compile context.

/// Repeats that cannot backtrack into what follows become possessive.
pub const PCRE2_OPTIM_AUTO_POSSESS: u32 = 0x0000_0001;
/// A pattern that starts with `.*` is anchored.
pub const PCRE2_OPTIM_DOTSTAR_ANCHOR: u32 = 0x0000_0002;
/// A match looks ahead for the first characters of the pattern.
pub const PCRE2_OPTIM_START_OPTIMIZE: u32 = 0x0000_0004;

/// All the optimizations, which are on by default.
pub const PCRE2_OPTIMIZATION_ALL: u32 =
    PCRE2_OPTIM_AUTO_POSSESS | PCRE2_OPTIM_DOTSTAR_ANCHOR | PCRE2_OPTIM_START_OPTIMIZE;

// The private flags of a compiled pattern. The first three must not be
// changed, because the one that is set is the number of bytes in a code unit
// in that mode.

/// Compiled in 8-bit mode.
pub const PCRE2_MODE8: u32 = 0x0000_0001;
/// Compiled in 16-bit mode.
pub const PCRE2_MODE16: u32 = 0x0000_0002;
/// Compiled in 32-bit mode.
pub const PCRE2_MODE32: u32 = 0x0000_0004;
/// The first code unit is set.
pub const PCRE2_FIRSTSET: u32 = 0x0000_0010;
/// The first code unit is caseless.
pub const PCRE2_FIRSTCASELESS: u32 = 0x0000_0020;
/// The bitmap of first code units is set.
pub const PCRE2_FIRSTMAPSET: u32 = 0x0000_0040;
/// The last code unit is set.
pub const PCRE2_LASTSET: u32 = 0x0000_0080;
/// The last code unit is caseless.
pub const PCRE2_LASTCASELESS: u32 = 0x0000_0100;
/// A match starts after a newline, for multiline patterns.
pub const PCRE2_STARTLINE: u32 = 0x0000_0200;
/// The J option is used in the pattern.
pub const PCRE2_JCHANGED: u32 = 0x0000_0400;
/// The pattern has an explicit CR or LF.
pub const PCRE2_HASCRORLF: u32 = 0x0000_0800;
/// The pattern contains (*THEN).
pub const PCRE2_HASTHEN: u32 = 0x0000_1000;
/// The pattern can match an empty string.
pub const PCRE2_MATCH_EMPTY: u32 = 0x0000_2000;
/// The \R convention was set in the pattern.
pub const PCRE2_BSR_SET: u32 = 0x0000_4000;
/// The newline convention was set in the pattern.
pub const PCRE2_NL_SET: u32 = 0x0000_8000;
/// (*NOTEMPTY) is used. This flag and the next one must stay together.
pub const PCRE2_NOTEMPTY_SET: u32 = 0x0001_0000;
/// (*NOTEMPTY_ATSTART) is used.
pub const PCRE2_NE_ATST_SET: u32 = 0x0002_0000;
/// The character tables are released with the pattern.
pub const PCRE2_DEREF_TABLES: u32 = 0x0004_0000;
/// (*NOJIT) is used.
pub const PCRE2_NOJIT: u32 = 0x0008_0000;
/// The pattern contains \P, \p or \X.
pub const PCRE2_HASBKPORX: u32 = 0x0010_0000;
/// The pattern contains (?|.
pub const PCRE2_DUPCAPUSED: u32 = 0x0020_0000;
/// The pattern contains \C.
pub const PCRE2_HASBKC: u32 = 0x0040_0000;
/// The pattern contains (*ACCEPT).
/// The pattern contains `(*ACCEPT)`.
pub const PCRE2_HASACCEPT: u32 = 0x0080_0000;
/// The pattern contains \K.
pub const PCRE2_HASBSK: u32 = 0x0100_0000;

/// The bits of the code unit width of a pattern.
pub const PCRE2_MODE_MASK: u32 = PCRE2_MODE8 | PCRE2_MODE16 | PCRE2_MODE32;

// The offsets of the bitmaps for the character classes in the class part of
// a set of character tables. Each bitmap has 32 bytes.

/// `[:space:]` or `\s`.
pub const CBIT_SPACE: usize = 0;
/// `[:xdigit:]`.
pub const CBIT_XDIGIT: usize = 32;
/// `[:digit:]` or `\d`.
pub const CBIT_DIGIT: usize = 64;
/// `[:upper:]`.
pub const CBIT_UPPER: usize = 96;
/// `[:lower:]`.
pub const CBIT_LOWER: usize = 128;
/// `[:word:]` or `\w`.
pub const CBIT_WORD: usize = 160;
/// `[:graph:]`.
pub const CBIT_GRAPH: usize = 192;
/// `[:print:]`.
pub const CBIT_PRINT: usize = 224;
/// `[:punct:]`.
pub const CBIT_PUNCT: usize = 256;
/// `[:cntrl:]`.
pub const CBIT_CNTRL: usize = 288;
/// The length of the class part.
pub const CBIT_LENGTH: usize = 320;

// The bits of the character types.

/// White space.
pub const CTYPE_SPACE: u8 = 0x01;
/// A letter.
pub const CTYPE_LETTER: u8 = 0x02;
/// A lowercase letter.
pub const CTYPE_LCLETTER: u8 = 0x04;
/// A decimal digit.
pub const CTYPE_DIGIT: u8 = 0x08;
/// Alphanumeric or `_`.
pub const CTYPE_WORD: u8 = 0x10;

// The offsets of the parts of a set of character tables.

/// The lower casing table.
pub const LCC_OFFSET: usize = 0;
/// The case flipping table.
pub const FCC_OFFSET: usize = 256;
/// The character class bitmaps.
pub const CBITS_OFFSET: usize = 512;
/// The character types.
pub const CTYPES_OFFSET: usize = CBITS_OFFSET + CBIT_LENGTH;
/// The length of a set of character tables.
pub const TABLES_LENGTH: usize = CTYPES_OFFSET + 256;

// Unicode.

pub use crate::extuni::extuni;
pub use crate::script_run::script_run;
pub use crate::ucd::*;
pub use crate::utf::{
    ord2utf, valid_utf, UtfError, UTF8_TABLE1, UTF8_TABLE2, UTF8_TABLE3, UTF8_TABLE4,
};
pub use crate::xclass::{eclass, item as list_item, lists_size, xclass};

/// A value that is no character. It ends the lists of characters.
pub const NOTACHAR: u32 = 0xffff_ffff;
/// The last code point of Unicode.
pub const MAX_UTF_CODE_POINT: u32 = 0x10_ffff;

// The types of Unicode properties. The table of auto-possessification
// depends on these values.

/// `L&`, the union of Lu, Ll and Lt.
pub const PT_LAMP: u8 = 0;
/// A general category such as L.
pub const PT_GC: u8 = 1;
/// A particular category such as Lu.
pub const PT_PC: u8 = 2;
/// A script alone, such as Han.
pub const PT_SC: u8 = 3;
/// A script with the script extensions.
pub const PT_SCX: u8 = 4;
/// Alphanumeric, the union of L and N.
pub const PT_ALNUM: u8 = 5;
/// The space of Perl, the general category Z and the characters 9, 10, 12, 13.
pub const PT_SPACE: u8 = 6;
/// The space of POSIX, Z and the characters 9 to 13.
pub const PT_PXSPACE: u8 = 7;
/// A word character, one of L, N, Mn and Pc.
pub const PT_WORD: u8 = 8;
/// A pseudo-property that matches a list of characters.
pub const PT_CLIST: u8 = 9;
/// A character that a universal character name can give.
pub const PT_UCNC: u8 = 10;
/// A bidi class.
pub const PT_BIDICL: u8 = 11;
/// A Boolean property.
pub const PT_BOOL: u8 = 12;
/// Any character. This must be the last type of this group.
pub const PT_ANY: u8 = 13;

// The types that only an extended class has, for the POSIX classes of a
// pattern with PCRE2_UCP.

/// `[:graph:]`, the characters that mark the paper.
pub const PT_PXGRAPH: u8 = 14;
/// `[:print:]`, `[:graph:]` and the spaces that are no controls.
pub const PT_PXPRINT: u8 = 15;
/// `[:punct:]`.
pub const PT_PXPUNCT: u8 = 16;
/// `[:xdigit:]`.
pub const PT_PXXDIGIT: u8 = 17;

/// Tells the parser of `\p` that neither a script nor a script extension
/// was named.
pub const PT_NOTSCRIPT: u8 = 255;

// The flags and the items of the data of an extended class, `OP_XCLASS`,
// which has characters above 255 or properties.

/// The class is negative.
pub const XCL_NOT: u8 = 0x01;
/// A bitmap of 32 bytes is present.
pub const XCL_MAP: u8 = 0x02;
/// Property checks are present.
pub const XCL_HASPROP: u8 = 0x04;

/// The end of the single items.
pub const XCL_END: u8 = 0;
/// One character follows.
pub const XCL_SINGLE: u8 = 1;
/// The two characters of a range follow.
pub const XCL_RANGE: u8 = 2;
/// The type and the value of a Unicode property follow.
pub const XCL_PROP: u8 = 3;
/// The type and the value of a negated Unicode property follow.
pub const XCL_NOTPROP: u8 = 4;
/// The start of the lists of characters. It is the high byte of a value of
/// 16 bits, whose low 12 bits describe the lists.
pub const XCL_LIST: u8 = 0x10;

// A class with many characters or ranges has them in four lists by the
// value of the characters. The lists of the two lower ranges have items of
// 16 bits and the other two have items of 32 bits.

/// The first character of the list of 16-bit items for low values.
pub const XCL_CHAR_LIST_LOW_16_START: u32 = 0x100;
/// The last character of the list of 16-bit items for low values.
pub const XCL_CHAR_LIST_LOW_16_END: u32 = 0x7fff;
/// Added to an item of the list of 16-bit items for low values.
pub const XCL_CHAR_LIST_LOW_16_ADD: u32 = 0x0;
/// The first character of the list of 16-bit items for high values.
pub const XCL_CHAR_LIST_HIGH_16_START: u32 = 0x8000;
/// The last character of the list of 16-bit items for high values.
pub const XCL_CHAR_LIST_HIGH_16_END: u32 = 0xffff;
/// Added to an item of the list of 16-bit items for high values.
pub const XCL_CHAR_LIST_HIGH_16_ADD: u32 = 0x8000;
/// The first character of the list of 32-bit items for low values.
pub const XCL_CHAR_LIST_LOW_32_START: u32 = 0x10000;
/// The last character of the list of 32-bit items for low values.
pub const XCL_CHAR_LIST_LOW_32_END: u32 = 0x7fff_ffff;
/// Added to an item of the list of 32-bit items for low values.
pub const XCL_CHAR_LIST_LOW_32_ADD: u32 = 0x0;
/// The first character of the list of 32-bit items for high values.
pub const XCL_CHAR_LIST_HIGH_32_START: u32 = 0x8000_0000;
/// The last character of the list of 32-bit items for high values.
pub const XCL_CHAR_LIST_HIGH_32_END: u32 = 0xffff_ffff;
/// Added to an item of the list of 32-bit items for high values.
pub const XCL_CHAR_LIST_HIGH_32_ADD: u32 = 0x8000_0000;

/// The bits of the descriptors of the four lists.
pub const XCL_TYPE_MASK: u32 = 0xfff;
/// The number of bits of the descriptor of one list.
pub const XCL_TYPE_BIT_LEN: u32 = 3;
/// The first item of the list ends a range that started below the list.
/// With no items the whole range of the list is inside the class.
pub const XCL_BEGIN_WITH_RANGE: u32 = 0x4;
/// The number of items of a list, up to two. The value three tells that
/// the number is the first item of the list.
pub const XCL_ITEM_COUNT_MASK: u32 = 0x3;
/// The bit of an item that starts no range.
pub const XCL_CHAR_END: u32 = 0x1;
/// The shift of the character in an item.
pub const XCL_CHAR_SHIFT: u32 = 1;

// The flag and the items of the data of `OP_ECLASS`, a class with Boolean
// operations on sets. The items are a list in reverse Polish notation that
// works on a stack of bits.

/// A bitmap of 32 bytes is present.
pub const ECL_MAP: u8 = 0x01;
/// Pops two bits and pushes their conjunction.
pub const ECL_AND: u8 = 1;
/// Pops two bits and pushes their disjunction.
pub const ECL_OR: u8 = 2;
/// Pops two bits and pushes their exclusive disjunction.
pub const ECL_XOR: u8 = 3;
/// Negates the top bit.
pub const ECL_NOT: u8 = 4;
/// A nested extended class follows. Its match is pushed.
pub const ECL_XCLASS: u8 = 5;
/// Used during compilation alone.
pub const ECL_ANY: u8 = 6;
/// Used during compilation alone.
pub const ECL_NONE: u8 = 7;

// The layout of the records of the Unicode character database.

/// The number of characters in a block of the second stage of the index.
pub const UCD_BLOCK_SIZE: usize = 128;
/// The bits of the script extension offset in a record.
pub const UCD_SCRIPTX_MASK: u16 = 0x3ff;
/// The position of the bidi class in a record.
pub const UCD_BIDICLASS_SHIFT: u32 = 11;
/// The bits of the offset of the Boolean properties in a record.
pub const UCD_BPROPS_MASK: u16 = 0xfff;

/// The result of a match callout as the matchers act on it,
/// `CALLOUT_RESULT()` in pcre2_internal.h. A callout may return a value that
/// is not negative, `PCRE2_ERROR_NOMATCH` or a value up to
/// `PCRE2_ERROR_CALLOUT_MAX`. The other negative values belong to the
/// library and give `PCRE2_ERROR_CALLOUT`, so that no matcher takes them
/// for its own internal codes.
pub(crate) fn callout_result(rc: i32) -> i32 {
    use crate::consts::{PCRE2_ERROR_CALLOUT, PCRE2_ERROR_CALLOUT_MAX, PCRE2_ERROR_NOMATCH};
    if rc >= PCRE2_ERROR_NOMATCH || rc <= PCRE2_ERROR_CALLOUT_MAX {
        rc
    } else {
        PCRE2_ERROR_CALLOUT
    }
}

/// The options that `pcre2_match()` accepts, `PUBLIC_MATCH_OPTIONS`.
pub use crate::r#match::PUBLIC_MATCH_OPTIONS;

/// The options that `pcre2_dfa_match()` accepts, `PUBLIC_DFA_MATCH_OPTIONS`.
pub use crate::dfa_match::PUBLIC_DFA_MATCH_OPTIONS;
