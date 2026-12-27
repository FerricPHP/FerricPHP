//! Matching of a character against the data of `OP_XCLASS` and of
//! `OP_ECLASS`, after pcre2_xclass.c. Both matchers and the
//! auto-possessification use it.
//!
//! The data comes from a compiled pattern. A pattern that was damaged, for
//! example on its way through serialization, must not make the library
//! panic or loop, so every read is checked and data that makes no sense
//! matches nothing.

use crate::code_unit::{get_char_inc, CodeUnit};
use crate::internal::{
    ECL_AND, ECL_MAP, ECL_NOT, ECL_OR, ECL_XCLASS, ECL_XOR, PT_ALNUM, PT_BIDICL, PT_BOOL, PT_GC,
    PT_LAMP, PT_PC, PT_PXGRAPH, PT_PXPRINT, PT_PXPUNCT, PT_PXSPACE, PT_PXXDIGIT, PT_SC, PT_SCX,
    PT_SPACE, PT_UCNC, PT_WORD, XCL_BEGIN_WITH_RANGE, XCL_CHAR_END, XCL_CHAR_LIST_HIGH_16_START,
    XCL_CHAR_LIST_HIGH_32_START, XCL_CHAR_LIST_LOW_32_START, XCL_CHAR_SHIFT, XCL_END,
    XCL_ITEM_COUNT_MASK, XCL_MAP, XCL_NOT, XCL_NOTPROP, XCL_PROP, XCL_SINGLE, XCL_TYPE_BIT_LEN,
    XCL_TYPE_MASK,
};
use crate::opcodes::{OP_ECLASS, OP_NCLASS, OP_XCLASS};
use crate::reader;
use crate::ucd::{
    get_ucd, mapbit, UcdRecord, UCD_BOOLPROP_SETS, UCD_SCRIPT_SETS, UCP_C, UCP_CF, UCP_GENTYPE,
    UCP_L, UCP_LL, UCP_LT, UCP_LU, UCP_MN, UCP_N, UCP_P, UCP_PC, UCP_S, UCP_Z, UCP_ZL, UCP_ZP,
};

/// Tells whether a character is a horizontal space, `HSPACE_CASES`.
pub(crate) fn is_hspace(c: u32) -> bool {
    matches!(
        c,
        0x09 | 0x20 | 0xa0 | 0x1680 | 0x180e | 0x2000..=0x200a | 0x202f | 0x205f | 0x3000
    )
}

/// Tells whether a character is a vertical space, `VSPACE_CASES`.
pub(crate) fn is_vspace(c: u32) -> bool {
    matches!(c, 0x0a..=0x0d | 0x85 | 0x2028 | 0x2029)
}

/// Reads a link of the data of a class, `GET`.
fn get<U: CodeUnit>(data: &[U], pos: usize) -> Option<usize> {
    data.get(pos.checked_add(U::LINK_SIZE - 1)?)?;
    Some(reader::link(data, pos))
}

/// A code unit of the data of a class, which is one of the small values of
/// its items there. A wide code unit above them, such as the descriptor of
/// the lists of characters, reads as 255, which is none of the items.
fn small<U: CodeUnit>(data: &[U], pos: usize) -> Option<u8> {
    data.get(pos)
        .map(|unit| u8::try_from(unit.to_u32()).unwrap_or(u8::MAX))
}

/// Tests the bit of a character below 256 in a bitmap of 32 bytes that
/// starts at a position of the data.
fn in_map<U: CodeUnit>(data: &[U], pos: usize, c: u32) -> Option<bool> {
    let byte = U::byte_of(data.get(pos..)?, (c / 8) as usize)?;
    Some(byte & (1 << (c & 7)) != 0)
}

/// Tells whether a character has a property. The type is one of the `PT_`
/// values and the value belongs to it. A type that an extended class
/// cannot have gives nothing.
pub(crate) fn has_property(c: u32, prop: &UcdRecord, ptype: u8, value: u8) -> Option<bool> {
    let chartype = prop.chartype;
    let general = UCP_GENTYPE[usize::from(chartype)];
    Some(match ptype {
        PT_LAMP => chartype == UCP_LU || chartype == UCP_LL || chartype == UCP_LT,
        PT_GC => value == general,
        PT_PC => value == chartype,
        PT_SC => value == prop.script,
        PT_SCX => {
            let scripts = UCD_SCRIPT_SETS.get(prop.scriptx()..).unwrap_or(&[]);
            value == prop.script || mapbit(scripts, u32::from(value))
        }
        PT_ALNUM => general == UCP_L || general == UCP_N,

        // The space of Perl used to leave out VT. Since Perl 5.18 it has
        // VT, so it is the same as the space of POSIX.
        PT_SPACE | PT_PXSPACE => is_hspace(c) || is_vspace(c) || general == UCP_Z,

        PT_WORD => general == UCP_L || general == UCP_N || chartype == UCP_MN || chartype == UCP_PC,
        PT_UCNC => {
            if c < 0xa0 {
                c == u32::from(b'$') || c == u32::from(b'@') || c == u32::from(b'`')
            } else {
                !(0xd800..=0xdfff).contains(&c)
            }
        }
        PT_BIDICL => prop.bidiclass() == value,
        PT_BOOL => {
            let properties = UCD_BOOLPROP_SETS.get(prop.bprops()..).unwrap_or(&[]);
            mapbit(properties, u32::from(value))
        }

        // The next types occur in an extended class alone. No `\p` gives
        // them.

        // A graphic character is one that is neither a separator nor of
        // the category Other. The format characters are graphic too,
        // except for the Arabic letter mark, the Mongolian vowel separator
        // and the isolates U+2066 to U+2069. Perl seems to do the same.
        PT_PXGRAPH => {
            general != UCP_Z
                && (general != UCP_C
                    || (chartype == UCP_CF
                        && c != 0x061c
                        && c != 0x180e
                        && !(0x2066..=0x2069).contains(&c)))
        }

        // A printable character is a graphic one or a space separator or
        // U+180E.
        PT_PXPRINT => {
            chartype != UCP_ZL
                && chartype != UCP_ZP
                && (general != UCP_C
                    || (chartype == UCP_CF && c != 0x061c && !(0x2066..=0x2069).contains(&c)))
        }

        // Punctuation, and the ASCII characters that Unicode has as
        // symbols, for compatibility with Perl. These are $+<=>^`|~.
        PT_PXPUNCT => general == UCP_P || (c < 128 && general == UCP_S),

        // Perl has two sets of hexadecimal digits, the second one in the
        // fullwidth forms.
        PT_PXXDIGIT => matches!(
            c,
            0x30..=0x39 | 0x41..=0x46 | 0x61..=0x66 | 0xff10..=0xff19 | 0xff21..=0xff26
                | 0xff41..=0xff46
        ),

        _ => return None,
    })
}

/// The size in bytes of the lists of characters of a pattern, which are
/// code units of its block. The places in the lists count in bytes.
pub fn lists_size<U: CodeUnit>(lists: &[U]) -> usize {
    lists.len() * (U::WIDTH as usize / 8)
}

/// An item of a list of characters. A list has items of 16 or of 32 bits
/// in the byte order of the machine, like the original writes them.
/// `start` is the place of the list in bytes.
pub fn item<U: CodeUnit>(lists: &[U], start: usize, index: u32, width: usize) -> Option<u32> {
    let pos = start.checked_add((index as usize).checked_mul(width)?)?;
    U::list_item(lists, pos, width)
}

/// The number of items of a list and the position of its first item. The
/// descriptor of the list has a count of up to two. Its largest value
/// tells that the count is the first item of the list.
fn item_count<U: CodeUnit>(
    lists: &[U],
    start: usize,
    kind: u32,
    width: usize,
) -> Option<(u32, usize)> {
    let count = kind & XCL_ITEM_COUNT_MASK;
    if count == XCL_ITEM_COUNT_MASK {
        Some((item(lists, start, 0, width)?, start.checked_add(width)?))
    } else {
        Some((count, start))
    }
}

/// The position after a list.
fn skip_list<U: CodeUnit>(lists: &[U], start: usize, kind: u32, width: usize) -> Option<usize> {
    let (count, first) = item_count(lists, start, kind, width)?;
    first.checked_add((count as usize).checked_mul(width)?)
}

/// Looks a character up in a list of characters. The items are in
/// ascending order. An item is a character shifted left by one bit. Its low
/// bit is clear when the item starts a range and set otherwise, so the
/// character is in the list when the highest item that is not above it is
/// the character itself or starts a range. The character comes here in the
/// form of an item that starts no range.
fn in_list<U: CodeUnit>(
    lists: &[U],
    start: usize,
    kind: u32,
    width: usize,
    c: u32,
) -> Option<bool> {
    let (mut max_index, first) = item_count(lists, start, kind, width)?;
    let at = |index: u32| item(lists, first, index, width);
    let inside = |value: u32| value == c || value & XCL_CHAR_END == 0;

    // Before the first item the character is inside when a range that
    // started below the list goes on. Like in the original, a character
    // below 256 gets this answer too in a class without a bitmap, so a
    // class whose first range starts at 0x100 takes all of them.
    if max_index == 0 || c < at(0)? {
        return Some(kind & XCL_BEGIN_WITH_RANGE != 0);
    }

    let mut min_index = 0;
    max_index -= 1;
    let value = at(max_index)?;
    if c >= value {
        return Some(inside(value));
    }
    max_index = max_index.checked_sub(1)?;

    // Binary search of a range. The bounds cross in a damaged list alone.
    while min_index <= max_index {
        let mid_index = (min_index + max_index) >> 1;
        let value = at(mid_index)?;
        if c < value {
            max_index = mid_index.checked_sub(1)?;
        } else if at(mid_index + 1)? <= c {
            min_index = mid_index + 1;
        } else {
            return Some(inside(value));
        }
    }
    None
}

/// The match of a character against the data of an extended class, before
/// the negation of the class is applied. `None` stands for damaged data.
fn xclass_positive<U: CodeUnit>(c: u32, data: &[U], char_lists: &[U], utf: bool) -> Option<bool> {
    let mut pos = 1;

    // Match against the list of Unicode properties.
    if matches!(small(data, pos)?, XCL_PROP | XCL_NOTPROP) {
        // The record is the same for all properties.
        let prop = get_ucd(c);
        while let XCL_PROP | XCL_NOTPROP = small(data, pos)? {
            let isprop = small(data, pos)? == XCL_PROP;
            if has_property(c, prop, small(data, pos + 1)?, small(data, pos + 2)?)? == isprop {
                return Some(true);
            }
            pos += 3;
        }
    }

    // Match against large characters or ranges that end with a large
    // character. They follow the properties in ascending order, so the
    // first one that is not below the character decides. In UTF mode the
    // characters are in UTF form, and in 8 bits they are in UTF-8 in every
    // mode.
    if data.get(pos)?.to_u32() < U::XCL_LIST {
        loop {
            let t = small(data, pos)?;
            pos += 1;
            if t == XCL_END {
                return Some(false);
            }
            data.get(pos)?;
            let x = get_char_inc(data, &mut pos, U::WIDTH == 8 || utf);
            if t == XCL_SINGLE {
                if c <= x {
                    return Some(c == x);
                }
                continue;
            }
            data.get(pos)?;
            let y = get_char_inc(data, &mut pos, U::WIDTH == 8 || utf);
            if c <= y {
                return Some(c >= x);
            }
        }
    }

    // The lists of characters. A value of 16 bits has a descriptor of three
    // bits for each of the four lists, the one of the lowest characters in
    // its low bits, in two code units in 8 bits and in one otherwise. An
    // offset follows it. It counts from the end of the lists back to the
    // first list of this class, in units of two bytes.
    let (descriptor, after) = if U::WIDTH == 8 {
        let high = u32::from(small(data, pos)?);
        (high << 8 | u32::from(small(data, pos + 1)?), pos + 2)
    } else {
        (data.get(pos)?.to_u32(), pos + 1)
    };
    let mut kind = descriptor & XCL_TYPE_MASK;
    let offset = get(data, after)?;
    let mut next_char = lists_size(char_lists).checked_sub(offset.checked_mul(2)?)?;

    if c >= XCL_CHAR_LIST_HIGH_16_START {
        next_char = skip_list(char_lists, next_char, kind, 2)?;
        kind >>= XCL_TYPE_BIT_LEN;
    }

    if c < XCL_CHAR_LIST_LOW_32_START {
        // The top bit of the character is known from the list, and the
        // item has no room for it.
        let c = ((c << XCL_CHAR_SHIFT) | XCL_CHAR_END) & 0xffff;
        return in_list(char_lists, next_char, kind, 2, c);
    }

    // Skip the list of the high characters of 16 bits.
    next_char = skip_list(char_lists, next_char, kind, 2)?;
    kind >>= XCL_TYPE_BIT_LEN;

    // The 32-bit library has a list more for the characters from
    // 0x80000000 on, after the one of the lower characters.
    if U::WIDTH == 32 && c >= XCL_CHAR_LIST_HIGH_32_START {
        next_char = skip_list(char_lists, next_char, kind, 4)?;
        kind >>= XCL_TYPE_BIT_LEN;
    }

    let c = (c << XCL_CHAR_SHIFT) | XCL_CHAR_END;
    in_list(char_lists, next_char, kind, 4, c)
}

/// Tells whether a character is in a class of any kind. `data` is the
/// bitmap of `OP_CLASS` and `OP_NCLASS`, or the data of an extended class
/// from its flags on. A character from 256 on is in an `OP_NCLASS` and in
/// no `OP_CLASS`.
pub(crate) fn class_matches<U: CodeUnit>(
    op: u8,
    c: u32,
    data: &[U],
    char_lists: &[U],
    utf: bool,
) -> bool {
    match op {
        OP_XCLASS => xclass(c, data, char_lists, utf),
        OP_ECLASS => eclass(c, data, char_lists, utf),
        _ if c > 255 => op == OP_NCLASS,
        _ => in_map(data, 0, c).unwrap_or(false),
    }
}

/// Matches a character against an extended class, which can have code
/// points above 255 and Unicode properties.
///
/// `data` starts at the flags of the `OP_XCLASS` data. `char_lists` is the
/// part of the block of the compiled pattern with the lists of characters.
/// It ends where the lists end, which is the place that the offsets of the
/// classes count from.
pub fn xclass<U: CodeUnit>(c: u32, data: &[U], char_lists: &[U], utf: bool) -> bool {
    let Some(flags) = small(data, 0) else {
        return false;
    };

    // Code points below 256 are matched against a bitmap, if one is
    // present. The bitmap has the negation of the class in it.
    let mut data = data;
    if flags & XCL_MAP != 0 {
        if c < 256 {
            return in_map(data, 1, c).unwrap_or(false);
        }
        // Drop the bitmap and keep a code unit in the place of the flags.
        let Some(rest) = data.get(U::CLASS_MAP_SIZE..) else {
            return false;
        };
        data = rest;
    }

    let not_negated = flags & XCL_NOT == 0;
    match xclass_positive(c, data, char_lists, utf) {
        Some(matched) => matched == not_negated,
        None => false,
    }
}

/// Matches a character against a class that describes its characters by
/// Boolean operations on sets.
///
/// `data` is the whole `OP_ECLASS` data from its flags to its end. After
/// the flags and an optional bitmap it is a list of operands and operators
/// in reverse Polish notation that work on a stack of bits.
pub fn eclass<U: CodeUnit>(c: u32, data: &[U], char_lists: &[U], utf: bool) -> bool {
    let Some(flags) = small(data, 0) else {
        return false;
    };
    let mut ptr = 1;

    // Code points below 256 are matched against a bitmap, if one is
    // present. Otherwise all code points are checked below.
    if flags & ECL_MAP != 0 {
        if c < 256 {
            return in_map(data, ptr, c).unwrap_or(false);
        }
        ptr += U::CLASS_MAP_SIZE;
    }

    let mut stack: u32 = 0;
    while let Some(operation) = small(data, ptr) {
        match operation {
            ECL_AND => {
                ptr += 1;
                stack = (stack >> 1) & (stack | !1);
            }
            ECL_OR => {
                ptr += 1;
                stack = (stack >> 1) | (stack & 1);
            }
            ECL_XOR => {
                ptr += 1;
                stack = (stack >> 1) ^ (stack & 1);
            }
            ECL_NOT => {
                ptr += 1;
                stack ^= 1;
            }
            ECL_XCLASS => {
                // The length of the nested class counts from its type tag.
                let (Some(length), Some(nested)) =
                    (get(data, ptr + 1), data.get(ptr + 1 + U::LINK_SIZE..))
                else {
                    return false;
                };
                if length == 0 {
                    return false;
                }
                stack = (stack << 1) | u32::from(xclass(c, nested, char_lists, utf));
                ptr += length;
            }
            _ => return false,
        }
    }

    // The last bit that is left on the stack is the result.
    stack & 1 != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::internal::XCL_RANGE;

    fn bytes(hex: &str) -> Vec<u8> {
        if hex == "-" {
            return Vec::new();
        }
        (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("a byte"))
            .collect()
    }

    /// A vector of maint/xclass_vectors.py. The original compiled the
    /// class and gave the answers.
    #[derive(Clone)]
    struct Vector {
        extended: bool,
        pattern: &'static str,
        data: Vec<u8>,
        lists: Vec<u8>,
        answers: Vec<(u32, bool)>,
    }

    impl Vector {
        fn matches(&self, c: u32) -> bool {
            if self.extended {
                eclass(c, &self.data, &self.lists, true)
            } else {
                xclass(c, &self.data, &self.lists, true)
            }
        }
    }

    fn vectors() -> Vec<Vector> {
        include_str!("xclass/vectors.txt")
            .lines()
            .map(|line| {
                let fields: Vec<&'static str> = line.split('\t').collect();
                let [kind, pattern, data, lists, answers] = fields[..] else {
                    panic!("{line} is no vector");
                };
                let answers = answers
                    .split(',')
                    .map(|answer| {
                        let (c, matched) = answer.split_once('=').expect("an answer");
                        let c = u32::from_str_radix(c, 16).expect("a character");
                        (c, matched == "1")
                    })
                    .collect();
                Vector {
                    extended: kind == "E",
                    pattern,
                    data: bytes(data),
                    lists: bytes(lists),
                    answers,
                }
            })
            .collect()
    }

    // The lists of the vectors have the byte order of the machine that
    // wrote them.
    #[cfg(target_endian = "little")]
    #[test]
    #[ignore = "php-pcre: the vectors are classes that 10.50 compiled with the script and property numbers of its Unicode 17.0.0 tables, not 10.44's"]
    fn classes_of_the_original_match_like_the_original() {
        let vectors = vectors();
        assert_eq!(vectors.len(), 78);
        assert_eq!(vectors.iter().filter(|vector| vector.extended).count(), 11);
        let with_lists = vectors.iter().filter(|vector| !vector.lists.is_empty());
        assert!(with_lists.count() > 15);
        let mut checked = 0;
        for vector in &vectors {
            for &(c, expected) in &vector.answers {
                assert_eq!(vector.matches(c), expected, "{c:x} in {}", vector.pattern);
                checked += 1;
            }
        }
        assert!(checked > 7000, "{checked} answers");
    }

    #[test]
    fn damaged_classes_match_nothing_and_do_not_panic() {
        let probes = [
            0x41,
            0xff,
            0x100,
            0x7fff,
            0x8000,
            0xffff,
            0x10000,
            0x10ffff,
            u32::MAX,
        ];
        let try_all = |vector: &Vector| {
            for c in probes {
                vector.matches(c);
            }
        };
        for vector in vectors() {
            // The data cut off at every length, and the lists cut off at
            // their start.
            for length in 0..vector.data.len() {
                let mut cut = vector.clone();
                cut.data.truncate(length);
                try_all(&cut);
            }
            for length in (0..vector.lists.len()).step_by(7) {
                let mut cut = vector.clone();
                cut.lists.drain(..vector.lists.len() - length);
                try_all(&cut);
            }
            // Bytes of the data changed in turn. A step of three keeps the
            // test short for the long vectors.
            for at in (0..vector.data.len()).step_by(3) {
                for change in [0x01, 0x10, 0x80, 0xff] {
                    let mut changed = vector.clone();
                    changed.data[at] ^= change;
                    try_all(&changed);
                }
            }
            // The items of the lists out of order.
            let mut changed = vector.clone();
            changed.lists.reverse();
            try_all(&changed);
            changed.lists.fill(0xff);
            try_all(&changed);
        }
        assert!(!xclass::<u8>(0x100, &[], &[], true));
        assert!(!eclass::<u8>(0x100, &[], &[], true));
        assert!(!xclass(0x100, &[XCL_MAP], &[], true));
        assert!(!xclass(0x41, &[XCL_MAP], &[], true));
        assert!(!eclass(0x41, &[ECL_MAP], &[], true));
        // A nested class of no length would never end.
        assert!(!eclass(0x100, &[0, ECL_XCLASS, 0, 0, 0], &[], true));
        // An unknown type of property and an unknown operation.
        assert!(!xclass(0x100, &[0, XCL_PROP, 200, 0, XCL_END], &[], true));
        assert!(!xclass(
            0x100,
            &[XCL_NOT, XCL_PROP, 200, 0, XCL_END],
            &[],
            true
        ));
        assert!(!eclass(0x100, &[0u8, 9], &[], true));
    }

    #[test]
    fn single_characters_and_ranges_by_hand() {
        // [\x{100}-\x{200}] and its negation.
        let data = [0, XCL_RANGE, 0xc4, 0x80, 0xc8, 0x80, XCL_END];
        for (c, expected) in [(0xff, false), (0x100, true), (0x200, true), (0x201, false)] {
            assert_eq!(xclass(c, &data, &[], true), expected);
            let mut negated = data;
            negated[0] = XCL_NOT;
            assert_eq!(xclass(c, &negated, &[], true), !expected);
        }
        // Without a bitmap a character below 256 goes through the items.
        let data = [0, XCL_SINGLE, 0x41, XCL_SINGLE, 0xc4, 0x80, XCL_END];
        assert!(xclass(0x41, &data, &[], true));
        assert!(!xclass(0x42, &data, &[], true));
        assert!(xclass(0x100, &data, &[], true));
        assert!(!xclass(0x101, &data, &[], true));
        // With a bitmap the bitmap alone decides below 256.
        let mut data = vec![XCL_MAP];
        data.extend_from_slice(&[0; 32]);
        data.extend_from_slice(&[XCL_SINGLE, 0x41, XCL_END]);
        assert!(!xclass(0x41, &data, &[], true));
        data[1 + 0x41 / 8] = 1 << (0x41 % 8);
        assert!(xclass(0x41, &data, &[], true));
        assert!(!xclass(0x42, &data, &[], true));
        assert!(!xclass(0x100, &data, &[], true));
    }

    #[test]
    fn operations_on_a_stack_of_bits() {
        // Two nested classes, [\x{100}-\x{200}] and [\x{180}-\x{300}].
        let class = |low: [u8; 2], high: [u8; 2]| {
            let (low, high) = ((low[0], low[1]), (high[0], high[1]));
            [
                ECL_XCLASS, 0, 10, 0, XCL_RANGE, low.0, low.1, high.0, high.1, XCL_END,
            ]
        };
        let first = class([0xc4, 0x80], [0xc8, 0x80]);
        let second = class([0xc6, 0x80], [0xcc, 0x80]);
        // The characters are in the first class alone, in both, in the
        // second alone and in neither.
        let probes = [0x100, 0x190, 0x250, 0x400];
        let answers = |operations: &[u8]| {
            let mut data = vec![0];
            data.extend_from_slice(&first);
            data.extend_from_slice(&second);
            data.extend_from_slice(operations);
            probes.map(|c| eclass(c, &data, &[], true))
        };
        assert_eq!(answers(&[ECL_AND]), [false, true, false, false]);
        assert_eq!(answers(&[ECL_OR]), [true, true, true, false]);
        assert_eq!(answers(&[ECL_XOR]), [true, false, true, false]);
        // The negation works on the class that was pushed last.
        assert_eq!(answers(&[ECL_NOT, ECL_AND]), [true, false, false, false]);
        assert_eq!(answers(&[ECL_OR, ECL_NOT]), [false, false, false, true]);
        // Without an operation the last class is the result.
        assert_eq!(answers(&[]), [false, true, true, false]);
    }
}
