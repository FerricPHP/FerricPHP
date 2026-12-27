//! The characters of a class in UTF mode, as ranges in order and as the
//! lists of characters of an extended class. After `parse_class()` and
//! `compile_optimize_class()` in pcre2_compile_class.c.
//!
//! The 8-bit library has characters from 256 on in UTF mode only, so its
//! highest character is always the last code point. The wide libraries
//! have them in every mode, and the 32-bit one has a list more for the
//! characters from 0x80000000 on.
//!
//! The first run of the code generator asks the caller for a block for
//! each class, as the original does, and the ranges are collected, put in
//! order and merged in that block. The lists of characters are made in the
//! same block, after the ranges. The second run reads the block and gives
//! it back.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::class::{HSPACE_LIST, VSPACE_LIST};
use super::errors::{ERR20, ERR21};
use super::escape::{ESC_h, ESC_p, ESC_v, ESC_D, ESC_H, ESC_P, ESC_S, ESC_V, ESC_W};
use super::generate::caseset_of;
use super::meta::*;
use crate::consts::*;
use crate::internal::*;
use crate::memory::{Chain, LINK_BYTES};

/// The ranges of a class with fewer of them from 256 on become items of
/// the class, and lists are made from this count on.
const LEAST_RANGES_OF_LISTS: usize = 6;

/// The first character of each list, from the last list to the first.
/// `char_list_starts` of the original. The first entry is for the 32-bit
/// library alone.
const CHAR_LIST_STARTS: [u32; 4] = [
    XCL_CHAR_LIST_HIGH_32_START,
    XCL_CHAR_LIST_LOW_32_START,
    XCL_CHAR_LIST_HIGH_16_START,
    XCL_CHAR_LIST_LOW_16_START,
];

/// The count of values at the start of a block that stand for the fields
/// of `class_ranges` of the original after its link. The ranges follow
/// them.
const HEADER: usize = 4;
/// The size of the lists of characters in bytes.
const CHAR_LISTS_SIZE: usize = 0;
/// The offset in bytes of the lists of characters from the first range.
const CHAR_LISTS_START: usize = 1;
/// The count of the values of the ranges, two for each range.
const RANGE_LIST_SIZE: usize = 2;
/// What each list starts with and how many items it has, the bits after
/// `XCL_LIST` in the code.
const CHAR_LISTS_TYPES: usize = 3;

/// The values after the ones of the ranges that the lists of characters
/// can need, `CHAR_LIST_EXTRA_SIZE`. They are two counts of items and the
/// end of a range that starts below 256.
const CHAR_LIST_EXTRA_SIZE: usize = 3;

/// The count of values that the run of `parse_class()` for the count keeps
/// on the stack. A class with no more of them needs no second run.
const NEAR_RANGES: usize = 128;

/// The characters of a class in the block that the first run of the code
/// generator asks the caller for, `class_ranges` of the original.
#[derive(Clone, Copy)]
pub(super) struct ClassRanges<'a> {
    values: &'a [u32],
}

impl<'a> ClassRanges<'a> {
    /// The characters in the values of a block that
    /// `compile_optimize_class()` has filled.
    pub(super) fn new(values: &'a [u32]) -> Self {
        ClassRanges { values }
    }

    fn field(&self, index: usize) -> usize {
        self.values.get(index).copied().unwrap_or(0) as usize
    }

    /// The ranges in order, each with its first and its last character. No
    /// two of them overlap or touch. With lists these are only the ranges
    /// that start below 256, which the map of the class takes.
    pub(super) fn ranges(&self) -> &'a [[u32; 2]] {
        let end = HEADER.saturating_add(self.field(RANGE_LIST_SIZE));
        let values = self.values.get(HEADER..end).unwrap_or(&[]);
        values.as_chunks().0
    }

    /// What each list starts with and how many items it has.
    pub(super) fn char_lists_types(&self) -> u32 {
        self.field(CHAR_LISTS_TYPES) as u32
    }

    /// The size in bytes of the lists of the characters from 256 on. It is
    /// zero for a class with few ranges.
    pub(super) fn char_lists_size(&self) -> usize {
        self.field(CHAR_LISTS_SIZE)
    }

    /// The bytes of the lists, as they stand before the code.
    pub(super) fn char_lists(&self) -> impl Iterator<Item = u8> + 'a {
        let start = self.field(CHAR_LISTS_START);
        let words = self.values.get(HEADER + start / 4..).unwrap_or(&[]);
        let bytes = words.iter().flat_map(|word| word.to_le_bytes());
        bytes.skip(start % 4).take(self.char_lists_size())
    }
}

/// Where `parse_class()` puts the ranges. Its run for the count has no
/// room, and a range without room is counted only.
struct Ranges<'a> {
    buffer: &'a mut [u32],
    /// The count of values so far, two for each range.
    size: usize,
}

impl Ranges<'_> {
    fn push(&mut self, start: u32, end: u32) {
        if let Some(range) = self.buffer.get_mut(self.size..self.size + 2) {
            range[0] = start;
            range[1] = end;
        }
        self.size += 2;
    }
}

/// The index in the table of ranges without case of the range that has a
/// character or that follows it. `get_nocase_range()` of the original.
fn get_nocase_range(c: u32) -> usize {
    let mut left = 0;
    let mut right = UCD_NOCASE_RANGES_SIZE as usize;
    if c > MAX_UTF_CODE_POINT {
        return right;
    }

    let table = |index: usize| UCD_NOCASE_RANGES.get(index).copied().unwrap_or(NOTACHAR);
    loop {
        // The end of the range in the middle.
        let middle = ((left + right) >> 1) | 0x1;
        if table(middle) <= c {
            left = middle + 1;
        } else if middle > 1 && table(middle - 2) > c {
            right = middle - 1;
        } else {
            return middle - 1;
        }
    }
}

/// Adds a range and the other cases of its characters to the ranges.
/// `utf_caseless_extend()` of the original. Another case next to the range
/// widens it, and any other one becomes a range of its own.
///
/// `limit` is the highest other case that the class can have. It is below
/// the last code point in the 16-bit library without UTF mode alone.
fn utf_caseless_extend(start: u32, end: u32, xoptions: u32, limit: u32, buffer: &mut Ranges) {
    let table = |index: usize| UCD_NOCASE_RANGES.get(index).copied().unwrap_or(NOTACHAR);
    let mut new_start = start;
    let mut new_end = end;
    let mut c = start;
    let mut skip_range = get_nocase_range(c);
    let mut skip_start = table(skip_range);

    // The parser lets no character above the last code point into a class
    // in UTF mode.
    while c <= end.min(MAX_UTF_CODE_POINT) {
        // The long ranges of characters without case are stepped over.
        if c > skip_start {
            c = table(skip_range + 1);
            skip_range += 2;
            skip_start = table(skip_range);
            continue;
        }

        let caseset = caseset_of(xoptions, c);
        let mut pair = [c, NOTACHAR, NOTACHAR];
        let list = if caseset != 0 {
            UCD_CASELESS_SETS.get(caseset as usize..).unwrap_or(&[])
        } else {
            let other = ucd_othercase(c);
            if other != c {
                pair[1] = other;
            }
            &pair[..]
        };
        c += 1;

        for &other in list.iter().take_while(|&&other| other != NOTACHAR) {
            if other > limit {
                continue;
            }
            if other < new_start {
                if other + 1 == new_start {
                    new_start -= 1;
                    continue;
                }
            } else if other > new_end {
                if other - 1 == new_end {
                    new_end += 1;
                    continue;
                }
            } else {
                continue;
            }
            buffer.push(other, other);
        }
    }

    buffer.push(new_start, new_end);
}

/// Gives the runs of consecutive characters of a list in order that ends
/// with `NOTACHAR`, each with its first and its last character.
fn runs_of(list: &[u32], mut run: impl FnMut(u32, u32)) {
    let mut characters = list.iter().take_while(|&&c| c != NOTACHAR).peekable();
    while let Some(&first) = characters.next() {
        let mut last = first;
        while characters
            .next_if(|&&c| c == last.wrapping_add(1))
            .is_some()
        {
            last = last.wrapping_add(1);
        }
        run(first, last);
    }
}

/// Adds the characters of a list. `append_char_list()` of the original.
fn append_char_list(list: &[u32], buffer: &mut Ranges) {
    runs_of(list, |first, last| buffer.push(first, last));
}

/// Adds the characters that a list lacks. `append_negated_char_list()` of
/// the original. No list starts with the character zero.
fn append_negated_char_list(list: &[u32], buffer: &mut Ranges, max_char: u32) {
    let mut start = 0;
    runs_of(list, |first, last| {
        buffer.push(start, first.wrapping_sub(1));
        start = last.wrapping_add(1);
    });
    buffer.push(start, max_char);
}

/// A class in the parsed pattern and the mode of the pattern, as
/// `compile_optimize_class()` is given them.
#[derive(Clone, Copy)]
pub(super) struct Class<'a> {
    pub parsed: &'a [u32],
    /// The index of the first item of the class in the parsed pattern.
    pub start_ptr: usize,
    pub options: u32,
    pub xoptions: u32,
    /// The highest character, `get_highest_char()`.
    pub max_char: u32,
    /// The width of the code units in bits.
    pub width: u32,
}

impl Class<'_> {
    /// The other cases of the characters are among the ranges.
    fn caseless(&self) -> bool {
        self.options & PCRE2_CASELESS != 0 && self.options & (PCRE2_UTF | PCRE2_UCP) != 0
    }

    /// The highest other case that the class can have. Without UTF mode a
    /// code unit of 16 bits has no room for another case above 0xffff.
    fn case_limit(&self) -> u32 {
        if self.width == 16 && self.options & PCRE2_UTF == 0 {
            0xffff
        } else {
            MAX_UTF_CODE_POINT
        }
    }
}

/// Collects the characters of a class as ranges, in the order of the
/// class, and gives the count of their values, two for each range.
/// `parse_class()` of the original, which runs once for the count and once
/// more for the ranges.
fn parse_class(class: &Class, buffer: &mut [u32]) -> usize {
    let at = |index: usize| parsed_at(class.parsed, index);
    let max_char = class.max_char;
    let caseless = class.caseless();
    let case_limit = class.case_limit();
    let mut ptr = class.start_ptr;
    let mut buffer = Ranges { buffer, size: 0 };

    loop {
        // A count that no block has room for ends here, before it can
        // overflow. One item adds less than ten million to it.
        if buffer.size > usize::MAX / size_of::<u32>() {
            return buffer.size;
        }
        let item = at(ptr);
        match meta_code(item) {
            META_ESCAPE => {
                let escape = meta_data(item) as i32;
                match escape {
                    // A negated type has every character from 256 on.
                    ESC_D | ESC_W | ESC_S => buffer.push(0x100, max_char),
                    ESC_h => append_char_list(&HSPACE_LIST, &mut buffer),
                    ESC_H => append_negated_char_list(&HSPACE_LIST, &mut buffer, max_char),
                    ESC_v => append_char_list(&VSPACE_LIST, &mut buffer),
                    ESC_V => append_negated_char_list(&VSPACE_LIST, &mut buffer, max_char),
                    // A property stays an item of the class, but the one
                    // for any character is a range.
                    ESC_p | ESC_P => {
                        ptr += 1;
                        if escape == ESC_p && at(ptr) >> 16 == u32::from(PT_ANY) {
                            buffer.push(0, max_char);
                        }
                    }
                    _ => {}
                }
                ptr += 1;
                continue;
            }
            META_POSIX_NEG => {
                buffer.push(0x100, max_char);
                ptr += 2;
                continue;
            }
            META_POSIX => {
                ptr += 2;
                continue;
            }
            // A literal that is as big as the codes of a parsed pattern.
            META_BIGVALUE => ptr += 1,
            // Anything else that is no literal ends the class.
            _ => {
                if item >= META_END {
                    return buffer.size;
                }
            }
        }

        let start_char = at(ptr);
        let next = at(ptr + 1);
        if next == META_RANGE_LITERAL || next == META_RANGE_ESCAPED {
            ptr += 2;
            if at(ptr) == META_BIGVALUE {
                ptr += 1;
            }
        }
        let end_char = at(ptr);
        ptr += 1;

        if caseless {
            utf_caseless_extend(
                start_char,
                end_char,
                class.xoptions,
                case_limit,
                &mut buffer,
            );
        } else {
            buffer.push(start_char, end_char);
        }
    }
}

/// Writes bytes into values at an offset in bytes, in little-endian order.
fn put_bytes(values: &mut [u32], offset: usize, bytes: &[u8]) {
    for (at, &byte) in (offset..).zip(bytes) {
        if let Some(value) = values.get_mut(at / 4) {
            let mut word = value.to_le_bytes();
            word[at % 4] = byte;
            *value = u32::from_le_bytes(word);
        }
    }
}

/// Makes the lists of characters from the ranges, which are in order, and
/// gives the fields of the block for them. The second half of
/// `compile_optimize_class()` of the original.
///
/// `buffer` has the ranges at its start, the last one at the index `dst`,
/// and room after them up to `total_size` values. The lists are written
/// from that end down, the last range first, so they end where the room
/// ends. The values more than the ones of the ranges keep the lists from
/// reaching a range that is not yet read.
///
/// There is a list for the characters up to 0x7fff, one for the rest of
/// those of 16 bits and one for the higher ones, which the 32-bit library
/// divides at 0x80000000 into two lists. A list has the ends of
/// its ranges, each marked with `XCL_CHAR_END`, and before an end the
/// start of a range of more than one character. A list of three or more
/// items starts with their count. The items of the lists of 16 bits have
/// two bytes and the other ones four, in the byte order of the machine.
fn char_lists_of(buffer: &mut [u32], mut dst: usize, total_size: usize, width: u32) -> [u32; 4] {
    let range = |buffer: &[u32], dst: usize| -> (u32, u32) {
        match buffer.get(dst..dst + 2) {
            Some(range) => (range[0], range[1]),
            None => (0, 0),
        }
    };
    // The offset in bytes of the lists so far, which grow down.
    let mut next_char = 4 * total_size;
    let mut write = |buffer: &mut [u32], wide: bool, value: u32| {
        if wide {
            next_char = next_char.saturating_sub(4);
            put_bytes(buffer, next_char, &value.to_le_bytes());
        } else {
            next_char = next_char.saturating_sub(2);
            put_bytes(buffer, next_char, &(value as u16).to_le_bytes());
        }
    };

    let (lists, mut char_list_end) = if width == 32 {
        (&CHAR_LIST_STARTS[..], XCL_CHAR_LIST_HIGH_32_END)
    } else {
        (&CHAR_LIST_STARTS[1..], XCL_CHAR_LIST_LOW_32_END)
    };
    let mut starts = lists.iter().copied();
    let mut char_list_start = starts.next().unwrap_or(XCL_CHAR_LIST_LOW_16_START);
    let mut types = 0;
    let mut count = 0;
    let mut shift = (lists.len() as u32 - 1) * XCL_TYPE_BIT_LEN;
    let (mut range_start, mut range_end) = range(buffer, dst);

    loop {
        let wide = char_list_start >= XCL_CHAR_LIST_LOW_32_START;

        if range_start >= char_list_start {
            // A range up to the end of the list needs no end.
            if range_start == range_end || range_end < char_list_end {
                count += 1;
                write(buffer, wide, (range_end << XCL_CHAR_SHIFT) | XCL_CHAR_END);
            }

            if range_start < range_end {
                if range_start > char_list_start {
                    count += 1;
                    write(buffer, wide, range_start << XCL_CHAR_SHIFT);
                } else {
                    types |= XCL_BEGIN_WITH_RANGE << shift;
                }
            }

            if dst > 0 {
                dst -= 2;
                (range_start, range_end) = range(buffer, dst);
                continue;
            }
            range_start = 0;
            range_end = 0;
        }

        // A range that starts in a list below ends in this one.
        if range_end >= char_list_start {
            if range_end < char_list_end {
                count += 1;
                write(buffer, wide, (range_end << XCL_CHAR_SHIFT) | XCL_CHAR_END);
            }
            types |= XCL_BEGIN_WITH_RANGE << shift;
        }

        if count >= XCL_ITEM_COUNT_MASK {
            types |= XCL_ITEM_COUNT_MASK << shift;
            write(buffer, wide, count);
        } else {
            types |= count << shift;
        }

        if range_end < XCL_CHAR_LIST_LOW_16_START || shift == 0 {
            break;
        }

        char_list_end = char_list_start - 1;
        char_list_start = starts.next().unwrap_or(XCL_CHAR_LIST_LOW_16_START);
        count = 0;
        shift -= XCL_TYPE_BIT_LEN;
    }

    // The range at which the lists stopped starts below 256 or is the
    // first one of the lists.
    if range(buffer, dst).0 < XCL_CHAR_LIST_LOW_16_START {
        dst += 2;
    }
    let mut header = [0; HEADER];
    header[CHAR_LISTS_SIZE] = (4 * total_size - next_char) as u32;
    header[CHAR_LISTS_START] = next_char as u32;
    header[RANGE_LIST_SIZE] = dst as u32;
    header[CHAR_LISTS_TYPES] = types;
    header
}

/// Asks the caller for the block of a class at the end of `data` and puts
/// the characters of the class into it. They are ranges in order and, when
/// the class has many ranges from 256 on, lists of characters.
/// `compile_optimize_class()` of the original.
///
/// The block has the size of the one of the original, which is
/// `class_ranges` and four bytes for each value that `parse_class()`
/// counts, and for three values more when there is a range. Without memory
/// for it the error is the one of the original, at the offset zero.
pub(super) fn compile_optimize_class(class: &Class, data: &mut impl Chain<u32>) -> Result<(), i32> {
    // The original runs `parse_class()` for the count without room for the
    // ranges. Here the first ranges are kept, as most classes have few.
    let mut near = [0; NEAR_RANGES];
    let range_list_size = parse_class(class, &mut near);
    let extra = if range_list_size >= 2 {
        CHAR_LIST_EXTRA_SIZE
    } else {
        0
    };
    let total_size = range_list_size.checked_add(extra).ok_or(ERR20)?;
    let bytes = total_size
        .checked_add(HEADER)
        .and_then(|values| values.checked_mul(size_of::<u32>()))
        .and_then(|bytes| bytes.checked_add(LINK_BYTES))
        .ok_or(ERR20)?;
    if !data.push(bytes) {
        return Err(ERR21);
    }
    let Some((header, buffer)) = data.last().split_at_mut_checked(HEADER) else {
        return Err(ERR21);
    };
    let Some(buffer) = buffer.get_mut(..total_size) else {
        return Err(ERR21);
    };
    header[RANGE_LIST_SIZE] = range_list_size as u32;
    if range_list_size == 0 {
        return Ok(());
    }
    match near.get(..range_list_size) {
        Some(ranges) => buffer[..range_list_size].copy_from_slice(ranges),
        None => _ = parse_class(class, buffer),
    }
    if range_list_size <= 2 {
        return Ok(());
    }

    // The original sorts the ranges by their starts in place with a heap
    // sort. The order of ranges with one start makes no difference to the
    // merged ranges.
    let ranges = buffer[..range_list_size].as_chunks_mut::<2>().0;
    ranges.sort_unstable_by_key(|range| range[0]);

    // Ranges that overlap or touch become one. A range that ends with the
    // highest value of all has every range after it inside.
    let mut dst = 0;
    for ptr in 1..ranges.len() {
        let [start, end] = ranges[ptr];
        let last = &mut ranges[dst];
        if last[1] == u32::MAX {
            break;
        }
        if last[1] + 1 < start {
            dst += 1;
            ranges[dst] = [start, end];
        } else if last[1] < end {
            last[1] = end;
        }
    }

    // The ranges that end below 256 are in the map only. The last range is
    // not looked at, like in the original.
    let low = ranges[..dst]
        .iter()
        .take_while(|range| range[1] < 0x100)
        .count();
    if dst - low < LEAST_RANGES_OF_LISTS - 1 {
        header[RANGE_LIST_SIZE] = 2 * (dst as u32 + 1);
        return Ok(());
    }
    header.copy_from_slice(&char_lists_of(buffer, 2 * dst, total_size, class.width));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::test_support::parse_with;
    use super::*;
    use crate::memory::tests::Recorder;
    use crate::memory::Memory;

    /// What a block has for a class, and the requests for it.
    #[derive(Debug, Default, PartialEq, Eq)]
    struct Found {
        ranges: Vec<[u32; 2]>,
        char_lists_types: u16,
        char_lists: Vec<u8>,
        events: String,
    }

    fn ranges_of(pattern: &[u8], options: u32, xoptions: u32) -> Found {
        let options = options | PCRE2_UTF;
        let parsed = parse_with(pattern, options, xoptions).expect("a valid pattern");
        assert!(matches!(parsed[0], META_CLASS | META_CLASS_NOT));
        let class = Class {
            parsed: &parsed,
            start_ptr: 1,
            options,
            xoptions,
            max_char: MAX_UTF_CODE_POINT,
            width: 8,
        };
        let memory = Recorder::default();
        let mut data = memory.chain::<u32>();
        compile_optimize_class(&class, &mut data).expect("memory");
        let cranges = ClassRanges::new(data.last());
        let mut found = Found {
            ranges: cranges.ranges().to_vec(),
            char_lists_types: cranges.char_lists_types() as u16,
            char_lists: cranges.char_lists().collect(),
            events: String::new(),
        };
        assert_eq!(found.char_lists.len(), cranges.char_lists_size());
        found.events = memory.take();
        found
    }

    #[test]
    fn range_without_case_is_found_for_every_character() {
        let size = UCD_NOCASE_RANGES_SIZE as usize;
        for c in 0..=MAX_UTF_CODE_POINT + 1 {
            let index = get_nocase_range(c);
            assert!(index.is_multiple_of(2) && index <= size);
            // The range has the character or is the first one after it.
            assert!(UCD_NOCASE_RANGES[index + 1] > c);
            assert!(index == 0 || UCD_NOCASE_RANGES[index - 1] <= c);
        }
        assert_eq!(get_nocase_range(u32::MAX), size);
    }

    #[test]
    fn ranges_are_sorted_and_merged() {
        let cranges = ranges_of("[x-zb\\x{100}-\\x{200}a\\x{201}c\\x{300}]".as_bytes(), 0, 0);
        assert_eq!(
            cranges.ranges,
            [[0x61, 0x63], [0x78, 0x7a], [0x100, 0x201], [0x300, 0x300]]
        );
        assert!(cranges.char_lists.is_empty());

        // One range inside another, and the highest character.
        let cranges = ranges_of(b"[a-zc-f\\x{10ffff}\\x{10fffe}]", 0, 0);
        assert_eq!(cranges.ranges, [[0x61, 0x7a], [0x10fffe, 0x10ffff]]);
    }

    #[test]
    fn escapes_and_posix_classes_give_their_ranges() {
        let none: [[u32; 2]; 0] = [];
        assert_eq!(ranges_of(b"[\\d]", 0, 0).ranges, none);
        assert_eq!(ranges_of(b"[\\D]", 0, 0).ranges, [[0x100, 0x10ffff]]);
        assert_eq!(ranges_of(b"[[:^alpha:]]", 0, 0).ranges, [[0x100, 0x10ffff]]);
        assert_eq!(ranges_of(b"[[:alpha:]\\P{Any}]", 0, 0).ranges, none);
        assert_eq!(ranges_of(b"[\\p{Any}]", 0, 0).ranges, [[0, 0x10ffff]]);
        assert_eq!(
            ranges_of(b"[\\v]", 0, 0).ranges,
            [[0x0a, 0x0d], [0x85, 0x85], [0x2028, 0x2029]]
        );
        assert_eq!(
            ranges_of(b"[\\V]", 0, 0).ranges,
            [[0, 0x09], [0x0e, 0x84], [0x86, 0x2027], [0x202a, 0x10ffff]]
        );
        // \h has more than five ranges from 256 on, so they are in lists
        // and the ranges below 256 stay.
        let cranges = ranges_of(b"[\\h]", 0, 0);
        assert_eq!(cranges.ranges, [[0x09, 0x09], [0x20, 0x20], [0xa0, 0xa0]]);
        assert!(!cranges.char_lists.is_empty());
    }

    #[test]
    fn other_cases_widen_a_range_or_stand_alone() {
        // The other cases of a range of letters are a range again, and the
        // Kelvin sign and the long s come from the sets of k and s.
        assert_eq!(
            ranges_of(b"[a-z]", PCRE2_CASELESS, 0).ranges,
            [[0x41, 0x5a], [0x61, 0x7a], [0x17f, 0x17f], [0x212a, 0x212a]]
        );
        assert_eq!(
            ranges_of(b"[a-z]", PCRE2_CASELESS, PCRE2_EXTRA_CASELESS_RESTRICT).ranges,
            [[0x41, 0x5a], [0x61, 0x7a]]
        );
        // The Turkish rules pair i with the dotted capital and I with the
        // dotless small letter.
        assert_eq!(
            ranges_of(b"[i]", PCRE2_CASELESS, PCRE2_EXTRA_TURKISH_CASING).ranges,
            [[0x69, 0x69], [0x130, 0x130]]
        );
        // A long range of characters without case is stepped over.
        assert_eq!(
            ranges_of("[\\x{3400}-\\x{9fff}]".as_bytes(), PCRE2_CASELESS, 0).ranges,
            [[0x3400, 0x9fff]]
        );
    }

    // pcre2_compile_class.c, compile_optimize_class(). The sizes are the
    // ones of the original, read from its library.
    #[test]
    fn block_of_a_class_has_room_for_the_ranges_before_they_are_merged() {
        let events = |pattern: &str, options: u32| ranges_of(pattern.as_bytes(), options, 0).events;
        // `class_ranges` of the original alone for a class without ranges.
        assert_eq!(events("[\\d]", 0), "+32");
        // Two values for a range and three more for the lists.
        assert_eq!(events("[a-z]", 0), "+52");
        assert_eq!(events("[a-zc-f\\x{10ffff}\\x{10fffe}]", 0), "+76");
        // Each other case that is not next to its range counts as a range.
        assert_eq!(events("[a-z]", PCRE2_CASELESS), "+276");
        assert_eq!(events("[\\h\\V]", 0), "+148");
        // The lists are made in the room of the ranges.
        let wide = "[\\x{100}\\x{102}\\x{104}\\x{106}\\x{108}\\x{10a}]";
        assert_eq!(events(wide, 0), "+92");
    }

    #[test]
    fn lists_have_ends_starts_and_counts() {
        let u16s = |values: &[u16]| -> Vec<u8> {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect()
        };
        let none: [[u32; 2]; 0] = [];

        // Six single characters. The count of the list comes first.
        let cranges = ranges_of(
            "[\\x{100}\\x{102}\\x{104}\\x{106}\\x{108}\\x{10a}]".as_bytes(),
            0,
            0,
        );
        assert_eq!(cranges.ranges, none);
        assert_eq!(cranges.char_lists_types, XCL_ITEM_COUNT_MASK as u16);
        assert_eq!(
            cranges.char_lists,
            u16s(&[6, 0x201, 0x205, 0x209, 0x20d, 0x211, 0x215])
        );

        // A range from below 256 starts the first list and stays for the
        // map. A range over the border of two lists has its start in the
        // first and its end in the second, which starts with a range.
        let cranges = ranges_of(
            "[a-\\x{101}\\x{200}\\x{300}\\x{400}\\x{500}\\x{7000}-\\x{8001}\\x{10000}]".as_bytes(),
            0,
            0,
        );
        assert_eq!(cranges.ranges, [[0x61, 0x101]]);
        let low = XCL_BEGIN_WITH_RANGE | XCL_ITEM_COUNT_MASK;
        let high = XCL_BEGIN_WITH_RANGE | 1;
        let wide = 1;
        assert_eq!(
            u32::from(cranges.char_lists_types),
            low | (high << XCL_TYPE_BIT_LEN) | (wide << (2 * XCL_TYPE_BIT_LEN))
        );
        let mut lists = u16s(&[6, 0x203, 0x401, 0x601, 0x801, 0xa01, 0xe000, 0x0003]);
        lists.extend(0x20001u32.to_le_bytes());
        assert_eq!(cranges.char_lists, lists);
    }

    #[test]
    fn class_without_memory_is_an_error_and_leaves_no_block() {
        let parsed = parse_with(b"[a-z]", PCRE2_UTF, 0).expect("a valid pattern");
        let class = Class {
            parsed: &parsed,
            start_ptr: 1,
            options: PCRE2_UTF,
            xoptions: 0,
            max_char: MAX_UTF_CODE_POINT,
            width: 8,
        };
        let memory = Recorder {
            budget: Some(0),
            ..Recorder::default()
        };
        let mut data = memory.chain::<u32>();
        assert_eq!(compile_optimize_class(&class, &mut data), Err(ERR21));
        assert!(data.is_empty());
        assert_eq!(memory.take(), "+52!");
    }
}
