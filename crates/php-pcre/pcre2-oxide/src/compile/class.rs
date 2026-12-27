//! Character classes in the code generator. After pcre2_compile_class.c.
//!
//! A class becomes a map of the characters below 256, or an extended class
//! with a map and a list of items for properties and for characters from
//! 256 on. Those characters need UTF mode in the 8-bit library. A class with
//! many of them has lists of characters, which stand before the code. The
//! classes with set operators are in `eclass.rs`.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::class_ranges::{compile_optimize_class, Class, ClassRanges};
use super::errors::*;
use super::escape::{
    ESC_d, ESC_h, ESC_p, ESC_s, ESC_v, ESC_w, ESC_D, ESC_H, ESC_P, ESC_S, ESC_V, ESC_W,
};
use super::generate::{max_pattern_size, Generator};
use super::meta::*;
use crate::code_unit::ord2utf;
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::internal::*;
use crate::memory::{Chain, Memory};

/// An extended class is needed.
const XCLASS_REQUIRED: u32 = 0x1;
/// The class has characters below 256.
const XCLASS_HAS_8BIT_CHARS: u32 = 0x2;
/// The class has properties.
const XCLASS_HAS_PROPS: u32 = 0x4;
/// The class has lists of characters.
const XCLASS_HAS_CHAR_LISTS: u32 = 0x8;
/// The class matches every character from 256 on.
const XCLASS_HIGH_ANY: u32 = 0x10;

/// The numbers of the POSIX classes whose properties have no `\p` form.
const PC_GRAPH: usize = 8;
const PC_PRINT: usize = 9;
const PC_PUNCT: usize = 10;

/// The horizontal white space characters, in order, `hspace_list`.
pub(super) const HSPACE_LIST: [u32; 20] = [
    0x09, 0x20, 0xa0, 0x1680, 0x180e, 0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006,
    0x2007, 0x2008, 0x2009, 0x200a, 0x202f, 0x205f, 0x3000, NOTACHAR,
];

/// The vertical white space characters, in order, `vspace_list`.
pub(super) const VSPACE_LIST: [u32; 8] = [0x0a, 0x0b, 0x0c, 0x0d, 0x85, 0x2028, 0x2029, NOTACHAR];

/// How the map of a POSIX class is made of the maps of the character
/// tables, in the order of the names of the classes. An entry has the
/// first map, a second map or nothing, and an option. The second map is
/// added when the option is not negative and taken away otherwise. An
/// option of 1 or -1 takes vertical space away and one of 2 or -2 the
/// underscore. `posix_class_maps` of the original.
const POSIX_CLASS_MAPS: [(usize, Option<usize>, i32); 14] = [
    (CBIT_WORD, Some(CBIT_DIGIT), -2), // alpha
    (CBIT_LOWER, None, 0),             // lower
    (CBIT_UPPER, None, 0),             // upper
    (CBIT_WORD, None, 2),              // alnum - word without underscore
    (CBIT_PRINT, Some(CBIT_CNTRL), 0), // ascii
    (CBIT_SPACE, None, 1),             // blank - a GNU extension
    (CBIT_CNTRL, None, 0),             // cntrl
    (CBIT_DIGIT, None, 0),             // digit
    (CBIT_GRAPH, None, 0),             // graph
    (CBIT_PRINT, None, 0),             // print
    (CBIT_PUNCT, None, 0),             // punct
    (CBIT_SPACE, None, 0),             // space
    (CBIT_WORD, None, 0),              // word - a Perl extension
    (CBIT_XDIGIT, None, 0),            // xdigit
];

/// Sets the bit of a character in a map.
fn setbit(classbits: &mut [u8; 32], c: u32) {
    classbits[(c as usize / 8) & 31] |= 1 << (c & 7);
}

/// Sets the bits of a range of characters in a map. `end` is below 256.
///
/// The end of `add_to_class_internal()` in pcre2_compile_class.c sets the
/// bytes that the range covers whole at once and the characters before and
/// after them one by one. Here the map is four words of 64 bits. A mask
/// sets the part of the range in its first and in its last word in one
/// step, and the words between them are set whole. Those are tested one
/// by one, because the compiler turns a loop over them into a call that
/// fills memory, which costs more than the few words do.
fn set_range(classbits: &mut [u8; 32], start: u32, end: u32) {
    if start > end {
        return;
    }
    let words = classbits.as_chunks_mut::<8>().0;
    let mut add = |at: usize, mask: u64| {
        if let Some(word) = words.get_mut(at) {
            *word = (u64::from_le_bytes(*word) | mask).to_le_bytes();
        }
    };
    let first = (start >> 6) as usize;
    let last = (end >> 6) as usize;
    let head = u64::MAX << (start & 63);
    let tail = u64::MAX >> (63 - (end & 63));
    if first == last {
        add(first, head & tail);
        return;
    }
    add(first, head);
    for between in 1..3 {
        if first < between && between < last {
            add(between, u64::MAX);
        }
    }
    add(last, tail);
}

/// Sets the bits of the characters below 256 that have a property, or
/// that lack it when `negated` is set. `_pcre2_update_classbits()` of the
/// original. The function that matches an extended class tests the
/// properties the same way.
pub(super) fn update_classbits(ptype: u32, pdata: u32, negated: bool, classbits: &mut [u8; 32]) {
    if ptype == u32::from(PT_ANY) {
        if !negated {
            classbits.fill(0xff);
        }
        return;
    }

    for c in 0..256u32 {
        let prop = get_ucd(c);
        let chartype = prop.chartype;
        let gentype = UCP_GENTYPE[usize::from(chartype)];
        let mut set_bit = match ptype as u8 {
            PT_LAMP => chartype == UCP_LU || chartype == UCP_LL || chartype == UCP_LT,
            PT_GC => u32::from(gentype) == pdata,
            PT_PC => u32::from(chartype) == pdata,
            PT_SC => u32::from(prop.script) == pdata,
            PT_SCX => {
                u32::from(prop.script) == pdata
                    || UCD_SCRIPT_SETS
                        .get(prop.scriptx()..)
                        .is_some_and(|map| mapbit(map, pdata))
            }
            PT_ALNUM => gentype == UCP_L || gentype == UCP_N,
            // The spaces of Perl and of POSIX are the same.
            PT_SPACE | PT_PXSPACE => {
                matches!(c, 0x09 | 0x20 | 0xa0 | 0x0a..=0x0d | 0x85) || gentype == UCP_Z
            }
            PT_WORD => {
                gentype == UCP_L || gentype == UCP_N || chartype == UCP_MN || chartype == UCP_PC
            }
            PT_UCNC => {
                c == u32::from(b'$') || c == u32::from(b'@') || c == u32::from(b'`') || c >= 0xa0
            }
            PT_BIDICL => u32::from(prop.bidiclass()) == pdata,
            PT_BOOL => UCD_BOOLPROP_SETS
                .get(prop.bprops()..)
                .is_some_and(|map| mapbit(map, pdata)),
            PT_PXGRAPH => gentype != UCP_Z && (gentype != UCP_C || chartype == UCP_CF),
            PT_PXPRINT => {
                chartype != UCP_ZL && chartype != UCP_ZP && (gentype != UCP_C || chartype == UCP_CF)
            }
            PT_PXPUNCT => gentype == UCP_P || (c < 128 && gentype == UCP_S),
            // PT_PXXDIGIT
            _ => u8::try_from(c).is_ok_and(|c| c.is_ascii_hexdigit()),
        };
        if negated {
            set_bit = !set_bit;
        }
        if set_bit {
            setbit(classbits, c);
        }
    }
}

/// The highest character, `GET_MAX_CHAR_VALUE`.
fn max_char<U: CodeUnit>(utf: bool) -> u32 {
    if utf {
        MAX_UTF_CODE_POINT
    } else {
        U::MAX_CHAR
    }
}

impl<U: CodeUnit, M: Memory> Generator<'_, '_, U, M> {
    /// Adds a range of characters to the map of the class that is being
    /// built. `add_to_class()` of the original. In caseless matching the
    /// other cases below 256 are added as well.
    fn add_to_class(&mut self, options: u32, xoptions: u32, start: u32, end: u32) {
        let classbits_end = end.min(0xff);

        if options & PCRE2_CASELESS != 0 {
            if options & (PCRE2_UTF | PCRE2_UCP) != 0 {
                // With Unicode some characters below 256 have another case
                // from 256 on and the other way round. Here the cases
                // below 256 are added. The Turkish rules keep the letter i
                // apart.
                let turkish_i = xoptions
                    & (PCRE2_EXTRA_TURKISH_CASING | PCRE2_EXTRA_CASELESS_RESTRICT)
                    == PCRE2_EXTRA_TURKISH_CASING;
                if start < 128 {
                    for c in start..=classbits_end.min(127) {
                        if turkish_i && ucd_any_i(c) {
                            continue;
                        }
                        let other = u32::from(self.cb.fcc[c as usize]);
                        setbit(&mut self.classbits, other);
                    }
                }
                if classbits_end >= 128 {
                    for c in start.max(128)..=classbits_end {
                        let other = ucd_othercase(c);
                        if other <= 0xff {
                            setbit(&mut self.classbits, other);
                        }
                    }
                }
            } else {
                for c in start..=classbits_end {
                    let other = u32::from(self.cb.fcc[c as usize]);
                    setbit(&mut self.classbits, other);
                }
            }
        }

        set_range(&mut self.classbits, start, classbits_end);
    }

    /// Adds the characters below 256 of a list in order to the map, range
    /// by range. `add_list_to_class()` of the original.
    fn add_list_to_class(&mut self, options: u32, xoptions: u32, list: &[u32]) {
        let mut p = 0;
        while list[p] < 256 {
            let mut n = 0;
            while list[p + n + 1] == list[p] + n as u32 + 1 {
                n += 1;
            }
            self.add_to_class(options, xoptions, list[p], list[p + n]);
            p += n + 1;
        }
    }

    /// Adds the characters below 256 that a list in order lacks to the
    /// map. `add_not_list_to_class()` of the original.
    fn add_not_list_to_class(&mut self, options: u32, xoptions: u32, list: &[u32]) {
        let mut p = 0;
        if list[0] > 0 {
            self.add_to_class(options, xoptions, 0, list[0] - 1);
        }
        while list[p] < 256 {
            while list[p + 1] == list[p] + 1 {
                p += 1;
            }
            let end = if list[p + 1] > 255 {
                255
            } else {
                list[p + 1] - 1
            };
            self.add_to_class(options, xoptions, list[p] + 1, end);
            p += 1;
        }
    }

    /// Compiles a class without set operators into one item, which is a
    /// class, a negated class, an extended class or the opcode for any
    /// character. `_pcre2_compile_class_not_nested()` of the original.
    ///
    /// `start_ptr` is the index of the first item of the class in the
    /// parsed pattern. Returns the index of the item that ends the class.
    /// `pcode` is the index in the code, which is moved after the item.
    /// `has_bitmap` is given for an operand of a class with set operators.
    /// An extended class then leaves its map out, and the flag is set when
    /// the map has characters.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn compile_class_not_nested(
        &mut self,
        options: u32,
        xoptions: u32,
        start_ptr: usize,
        pcode: &mut usize,
        negate_class: bool,
        has_bitmap: Option<&mut bool>,
        lengthptr: &mut usize,
    ) -> Result<usize, i32> {
        // In 8 bits only UTF mode has characters from 256 on.
        let utf = options & PCRE2_UTF != 0;
        if U::WIDTH == 8 && !utf {
            return self.class_item(
                options,
                xoptions,
                start_ptr,
                pcode,
                negate_class,
                has_bitmap,
                lengthptr,
                None,
            );
        }

        // The characters of the class are put into ranges in order. The
        // first run makes the ranges in a block of the caller and keeps
        // them for the second run, which meets the classes in the same
        // order and gives each block back. The blocks are apart from the
        // generator while the class is compiled from one of them.
        let data = self.data.take().ok_or(ERR89)?;
        let values = if self.lengthrun {
            let class = Class {
                parsed: self.cb.parsed_pattern,
                start_ptr,
                options,
                xoptions,
                max_char: max_char::<U>(utf),
                width: U::WIDTH,
            };
            match compile_optimize_class(&class, data) {
                Ok(()) => data.last(),
                Err(code) => {
                    self.data = Some(data);
                    self.cb.erroroffset = 0;
                    return Err(code);
                }
            }
        } else if data.is_empty() {
            self.data = Some(data);
            return Err(ERR89);
        } else {
            data.get(0)
        };
        let result = self.class_item(
            options,
            xoptions,
            start_ptr,
            pcode,
            negate_class,
            has_bitmap,
            lengthptr,
            Some(ClassRanges::new(values)),
        );
        // pcre2_compile_class.c, the two calls of the free function at the
        // end of a class.
        if !self.lengthrun {
            data.pop_first();
        }
        self.data = Some(data);
        result
    }

    /// Adds the lists of characters of a class to the ones before the
    /// code and writes the item that refers to them at `code`. Returns the
    /// index after the item. The first run only counts.
    ///
    /// The lists go down from the start of the code, the ones of the first
    /// class last. The lists of a class start at a multiple of four bytes
    /// before the code or two bytes after one. The item has the count of
    /// units of two bytes from the start of the lists to the code.
    fn add_char_lists(
        &mut self,
        cranges: ClassRanges,
        mut code: usize,
        lengthptr: &mut usize,
    ) -> Result<usize, i32> {
        let size = cranges.char_lists_size();
        if self.lengthrun {
            let size = size.next_multiple_of(4);
            *lengthptr += if U::WIDTH == 8 { 2 } else { 1 } + U::LINK_SIZE;
            // The limit counts in code units, the lists in bytes.
            let most = max_pattern_size::<U>();
            let unit = U::WIDTH as usize / 8;
            self.cb.char_lists_size = self
                .cb
                .char_lists_size
                .checked_add(size)
                .filter(|total| total / unit <= most)
                .ok_or(ERR20)?;
            return Ok(code);
        }

        let types = cranges.char_lists_types();
        if U::WIDTH == 8 {
            self.put(code, U::XCL_LIST | (types >> 8));
            self.put(code + 1, types & 0xff);
            code += 2;
        } else {
            self.put(code, U::XCL_LIST | types);
            code += 1;
        }

        // The first run found the room for all lists. More than that is
        // an internal error.
        let total = self.cb.char_lists_size + size;
        let aligned = total.next_multiple_of(4);
        let unit = U::WIDTH as usize / 8;
        let Some(start) = (self.char_lists.len() * unit).checked_sub(aligned) else {
            return Err(ERR23);
        };
        // The two bytes of padding get a value, like in the original. The
        // lists are little-endian bytes, and their place has the
        // code units of the block.
        let padding = 0xdead_u16.to_le_bytes();
        let padding = padding[..aligned - total].iter().copied();
        let mut word = [0; 4];
        for (at, byte) in padding.chain(cranges.char_lists()).enumerate() {
            word[at % unit] = byte;
            if at % unit == unit - 1 {
                if let Some(place) = self.char_lists.get_mut((start + at) / unit) {
                    *place = U::unit_of(&word, 0);
                }
            }
        }
        self.cb.char_lists_size = aligned;

        self.put_link(code, (total >> 1) as u32);
        Ok(code + U::LINK_SIZE)
    }

    /// The work of `compile_class_not_nested()`. `cranges` has the ranges
    /// of the characters of the class in UTF mode. They take the place of
    /// the literals, the ranges and the lists of white space in the class.
    #[allow(clippy::too_many_arguments)]
    fn class_item(
        &mut self,
        options: u32,
        xoptions: u32,
        start_ptr: usize,
        pcode: &mut usize,
        negate_class: bool,
        has_bitmap: Option<&mut bool>,
        lengthptr: &mut usize,
        cranges: Option<ClassRanges>,
    ) -> Result<usize, i32> {
        let utf = options & PCRE2_UTF != 0;
        let mut pptr = start_ptr;
        let mut code = *pcode;
        let cbits = self.cb.cbits;

        // A negated item such as \S in an extended class turns the class
        // around at the end, so that the characters from 256 on come out
        // right.
        let mut should_flip_negation = false;
        let mut xclass_props = 0;
        if let Some(cranges) = cranges {
            let ranges = cranges.ranges();
            if let (Some(first), Some(last)) = (ranges.first(), ranges.last()) {
                if first[0] <= 255 {
                    xclass_props |= XCLASS_HAS_8BIT_CHARS;
                }
                if last[1] == max_char::<U>(utf) && last[0] <= 256 {
                    xclass_props |= XCLASS_HIGH_ANY;
                }
            }
        }
        // Where the items of an extended class go.
        let mut class_uchardata = code + U::LINK_SIZE + 2;

        // The map is built apart, because a class with one character does
        // not use it.
        self.classbits = [0; 32];

        loop {
            let mut meta = self.at(pptr);
            pptr += 1;

            match meta_code(meta) {
                // A POSIX class such as [:alpha:].
                META_POSIX | META_POSIX_NEG => {
                    let local_negate = meta == META_POSIX_NEG;
                    let mut posix_class = self.at(pptr) as usize;
                    pptr += 1;
                    if local_negate {
                        should_flip_negation = true;
                    }

                    // In caseless matching upper and lower are alpha, which
                    // is the first of the three.
                    if options & PCRE2_CASELESS != 0 && posix_class <= 2 {
                        posix_class = 0;
                    }

                    // With PCRE2_UCP three classes stand for properties
                    // that \p cannot name. The parser turns them into
                    // properties itself, so this may never be reached.
                    if options & PCRE2_UCP != 0
                        && xoptions & PCRE2_EXTRA_ASCII_POSIX == 0
                        && matches!(posix_class, PC_GRAPH | PC_PRINT | PC_PUNCT)
                    {
                        let ptype = match posix_class {
                            PC_GRAPH => PT_PXGRAPH,
                            PC_PRINT => PT_PXPRINT,
                            _ => PT_PXPUNCT,
                        };
                        update_classbits(u32::from(ptype), 0, local_negate, &mut self.classbits);
                        if xclass_props & XCLASS_HIGH_ANY == 0 {
                            if self.lengthrun {
                                *lengthptr += 3;
                            } else {
                                let item = if local_negate { XCL_NOTPROP } else { XCL_PROP };
                                self.put(class_uchardata, item);
                                self.put(class_uchardata + 1, ptype);
                                self.put(class_uchardata + 2, 0u8);
                                class_uchardata += 3;
                            }
                            xclass_props |= XCLASS_REQUIRED | XCLASS_HAS_PROPS;
                        }
                        continue;
                    }

                    // The map of the class is made apart, because maps are
                    // added to it and taken away from it, which must not
                    // touch the bits of the class so far.
                    let Some(&(first, second, tabopt)) = POSIX_CLASS_MAPS.get(posix_class) else {
                        return Err(ERR89);
                    };
                    let mut pbits = [0u8; 32];
                    pbits.copy_from_slice(&cbits[first..first + 32]);
                    if let Some(second) = second {
                        for (bits, &other) in pbits.iter_mut().zip(&cbits[second..second + 32]) {
                            if tabopt >= 0 {
                                *bits |= other;
                            } else {
                                *bits &= !other;
                            }
                        }
                    }

                    // The characters that the option takes away, which are
                    // vertical space or the underscore.
                    match tabopt.abs() {
                        1 => pbits[1] &= !0x3c,
                        2 => pbits[11] &= 0x7f,
                        _ => {}
                    }

                    for (bits, &posix) in self.classbits.iter_mut().zip(&pbits) {
                        *bits |= if local_negate { !posix } else { posix };
                    }
                    xclass_props |= XCLASS_HAS_8BIT_CHARS;
                    continue;
                }

                // A literal that is as big as the codes of a parsed
                // pattern.
                META_BIGVALUE => {
                    meta = self.at(pptr);
                    pptr += 1;
                }

                META_ESCAPE => {
                    let escape = meta_data(meta) as i32;
                    match escape {
                        ESC_d | ESC_D | ESC_w | ESC_W | ESC_s | ESC_S => {
                            let (table, negated) = match escape {
                                ESC_d => (CBIT_DIGIT, false),
                                ESC_D => (CBIT_DIGIT, true),
                                ESC_w => (CBIT_WORD, false),
                                ESC_W => (CBIT_WORD, true),
                                ESC_s => (CBIT_SPACE, false),
                                _ => (CBIT_SPACE, true),
                            };
                            if negated {
                                should_flip_negation = true;
                            }
                            for (bits, &other) in
                                self.classbits.iter_mut().zip(&cbits[table..table + 32])
                            {
                                *bits |= if negated { !other } else { other };
                            }
                        }

                        // The lists of white space are added without
                        // caseless matching, which would only waste time.
                        // In UTF mode they are among the ranges.
                        ESC_h | ESC_H | ESC_v | ESC_V if cranges.is_some() => {}
                        ESC_h => self.add_list_to_class(
                            options & !PCRE2_CASELESS,
                            xoptions,
                            &HSPACE_LIST,
                        ),
                        ESC_H => self.add_not_list_to_class(
                            options & !PCRE2_CASELESS,
                            xoptions,
                            &HSPACE_LIST,
                        ),
                        ESC_v => self.add_list_to_class(
                            options & !PCRE2_CASELESS,
                            xoptions,
                            &VSPACE_LIST,
                        ),
                        ESC_V => self.add_not_list_to_class(
                            options & !PCRE2_CASELESS,
                            xoptions,
                            &VSPACE_LIST,
                        ),

                        // A property. Its characters below 256 go into the
                        // map, and the property goes into the list of an
                        // extended class.
                        ESC_p | ESC_P => {
                            let data = self.at(pptr);
                            pptr += 1;
                            let ptype = data >> 16;
                            let pdata = data & 0xffff;

                            // In UTF mode the property for any
                            // character is among the ranges.
                            if ptype == u32::from(PT_ANY) {
                                if !utf && escape == ESC_p {
                                    self.classbits = [0xff; 32];
                                }
                                continue;
                            }
                            update_classbits(ptype, pdata, escape == ESC_P, &mut self.classbits);
                            if xclass_props & XCLASS_HIGH_ANY == 0 {
                                if self.lengthrun {
                                    *lengthptr += 3;
                                } else {
                                    let item = if escape == ESC_p {
                                        XCL_PROP
                                    } else {
                                        XCL_NOTPROP
                                    };
                                    self.put(class_uchardata, item);
                                    self.put(class_uchardata + 1, ptype as u8);
                                    self.put(class_uchardata + 2, pdata as u8);
                                    class_uchardata += 3;
                                }
                                xclass_props |= XCLASS_REQUIRED | XCLASS_HAS_PROPS;
                            }
                            continue;
                        }
                        _ => {}
                    }

                    // Every class escape but a property has a character
                    // below 256.
                    xclass_props |= XCLASS_HAS_8BIT_CHARS;
                    continue;
                }

                // Anything else that is no literal ends the class.
                _ => {
                    if meta >= META_END {
                        break;
                    }
                }
            }

            // A literal character, which may start a range. The parser
            // checked the order of a range and the place of its hyphen.
            let c = meta;
            if c == u32::from(b'\r') || c == u32::from(b'\n') {
                self.cb.external_flags |= PCRE2_HASCRORLF;
            }

            let next = self.at(pptr);
            let mut d = c;
            if next == META_RANGE_LITERAL || next == META_RANGE_ESCAPED {
                d = self.at(pptr + 1);
                pptr += 2;
                if d == META_BIGVALUE {
                    d = self.at(pptr);
                    pptr += 1;
                }
                if d == u32::from(b'\r') || d == u32::from(b'\n') {
                    self.cb.external_flags |= PCRE2_HASCRORLF;
                }
            }
            // In UTF mode the characters are among the ranges.
            if cranges.is_some() {
                continue;
            }
            xclass_props |= XCLASS_HAS_8BIT_CHARS;
            self.add_to_class(options, xoptions, c, d);
        }

        if let Some(cranges) = cranges {
            // The ranges that start below 256 go into the map. In UTF and
            // UCP modes they have the other cases already, so the map adds
            // none. Otherwise the map adds them from the tables.
            let map_options = if options & (PCRE2_UTF | PCRE2_UCP) != 0 {
                options & !PCRE2_CASELESS
            } else {
                options
            };
            let ranges = cranges.ranges();
            let mut range = 0;
            while let Some(&[start, end]) = ranges.get(range).filter(|pair| pair[0] < 256) {
                self.add_to_class(map_options, xoptions, start, end);
                if end > 255 {
                    break;
                }
                range += 1;
            }

            if cranges.char_lists_size() > 0 {
                xclass_props |= XCLASS_REQUIRED | XCLASS_HAS_CHAR_LISTS;
            } else {
                // A class with every character from 256 on is a class of
                // the kind that matches them without a list.
                if xclass_props & XCLASS_HIGH_ANY != 0 {
                    should_flip_negation = true;
                    range = ranges.len();
                }

                // The other ranges from 256 on are items of an extended
                // class.
                for &[start, end] in ranges.get(range..).unwrap_or(&[]) {
                    xclass_props |= XCLASS_REQUIRED;
                    let start = start.max(256);
                    // The characters are in UTF-8 in every mode of the 8-bit
                    // library, and in one code unit outside UTF mode in the
                    // others.
                    let mut first = [U::default(); 6];
                    let mut last = [U::default(); 6];
                    let write = |c: u32, buffer: &mut [U; 6]| {
                        if U::WIDTH == 8 || utf {
                            ord2utf(c, buffer)
                        } else {
                            buffer[0] = U::from_u32(c);
                            1
                        }
                    };
                    let first_length = if start < end {
                        write(start, &mut first)
                    } else {
                        0
                    };
                    let last_length = write(end, &mut last);

                    if self.lengthrun {
                        *lengthptr += 1 + first_length + last_length;
                        continue;
                    }
                    let item = if start < end { XCL_RANGE } else { XCL_SINGLE };
                    self.put(class_uchardata, item);
                    class_uchardata += 1;
                    for &unit in first[..first_length].iter().chain(&last[..last_length]) {
                        self.put(class_uchardata, unit.to_u32());
                        class_uchardata += 1;
                    }
                }
            }
        }

        // With properties or characters from 256 on the class is an
        // extended one. It has its length, its flags, the map when the
        // class has characters below 256, and the list of its items or the
        // place of its lists of characters.
        if xclass_props & XCLASS_REQUIRED != 0 {
            let previous = code;
            if xclass_props & XCLASS_HAS_CHAR_LISTS == 0 {
                self.put(class_uchardata, XCL_END);
                class_uchardata += 1;
            }
            self.put(code, OP_XCLASS);
            code += 1 + U::LINK_SIZE;
            let mut flags = if negate_class { XCL_NOT } else { 0 };
            if xclass_props & XCLASS_HAS_PROPS != 0 {
                flags |= XCL_HASPROP;
            }

            // In a class with set operators the map stays in
            // `self.classbits` for the whole class, and `has_bitmap` tells
            // whether it has characters.
            if xclass_props & XCLASS_HAS_8BIT_CHARS != 0 || has_bitmap.is_some() {
                if negate_class {
                    for bits in &mut self.classbits {
                        *bits = !*bits;
                    }
                }
                if let Some(has_bitmap) = has_bitmap {
                    self.put(code, flags);
                    code = class_uchardata;
                    if xclass_props & XCLASS_HAS_8BIT_CHARS != 0 {
                        *has_bitmap = true;
                    }
                } else {
                    // The list moves up to make room for the map.
                    self.put(code, flags | XCL_MAP);
                    code += 1;
                    self.copy_code(code, code + U::CLASS_MAP_SIZE, class_uchardata - code);
                    let bits = self.classbits;
                    self.put_map(code, &bits);
                    code = class_uchardata + U::CLASS_MAP_SIZE;
                }
            } else {
                self.put(code, flags);
                code = class_uchardata;
            }

            if let Some(cranges) = cranges.filter(|cranges| cranges.char_lists_size() > 0) {
                code = self.add_char_lists(cranges, code, lengthptr)?;
            }

            self.put_link(previous + 1, (code - previous) as u32);
            *pcode = code;
            return Ok(pptr - 1);
        }

        // A class of characters below 256. A negated item such as \S makes
        // it the kind of class that matches the characters from 256 on.
        if negate_class {
            for bits in &mut self.classbits {
                *bits = !*bits;
            }
        }

        // A class with every character is the opcode for any character.
        // Outside the 8-bit library without UTF that needs the characters
        // from 256 on as well.
        if ((U::WIDTH == 8 && !utf) || negate_class != should_flip_negation)
            && self.classbits.iter().all(|&bits| bits == 0xff)
        {
            self.put(code, OP_ALLANY);
            *pcode = code + 1;
            return Ok(pptr - 1);
        }

        let op = if negate_class == should_flip_negation {
            OP_CLASS
        } else {
            OP_NCLASS
        };
        self.put(code, op);
        let bits = self.classbits;
        self.put_map(code + 1, &bits);
        *pcode = code + 1 + U::CLASS_MAP_SIZE;
        Ok(pptr - 1)
    }
}

#[cfg(test)]
mod tests {
    use crate::config::LINK_SIZE;
    use crate::consts::{PCRE2_CASELESS, PCRE2_UTF};
    use crate::internal::*;

    /// A map with the bits of the characters of a range set one by one.
    fn bit_by_bit(mut map: [u8; 32], start: u32, end: u32) -> [u8; 32] {
        for c in start..=end {
            super::setbit(&mut map, c);
        }
        map
    }

    #[test]
    fn range_sets_the_bits_of_its_characters() {
        // An empty map, and a map with bits that a range keeps.
        let mixed: [u8; 32] = std::array::from_fn(|i| 0x35_u8.rotate_left(i as u32));
        for before in [[0; 32], mixed] {
            for end in 0..256 {
                for start in 0..=end {
                    let mut map = before;
                    super::set_range(&mut map, start, end);
                    assert_eq!(map, bit_by_bit(before, start, end), "{start} {end}");
                }
            }
        }
        // A range with its start after its end has no characters.
        let mut map = mixed;
        for (start, end) in [(9, 8), (200, 0), (256, 255), (u32::MAX, 255)] {
            super::set_range(&mut map, start, end);
        }
        assert_eq!(map, mixed);
    }

    #[test]
    fn class_of_a_range_has_the_map_of_its_characters() {
        let mut classes = 0;
        for options in [0, PCRE2_CASELESS] {
            for end in 0..256 {
                for start in 0..=end {
                    let pattern = format!("[\\x{start:02x}-\\x{end:02x}]");
                    let code = crate::compile(pattern.as_bytes(), options, None).expect("a class");
                    let code = code.real_code().code;
                    // A class of one character or of every character is
                    // another opcode.
                    if code[1 + LINK_SIZE] != OP_CLASS {
                        continue;
                    }
                    classes += 1;
                    let mut expected = bit_by_bit([0; 32], start, end);
                    if options != 0 {
                        // The tables that are built in have the two cases
                        // of the ASCII letters.
                        for c in (start..=end).filter(|c| (*c as u8).is_ascii_alphabetic()) {
                            super::setbit(&mut expected, c ^ 0x20);
                        }
                    }
                    let map = &code[2 + LINK_SIZE..2 + LINK_SIZE + 32];
                    assert_eq!(map, expected, "{pattern} {options}");
                }
            }
        }
        // All 32896 pairs but the 256 of one character and the one of
        // every character, with and without caseless matching.
        assert_eq!(classes, 2 * (32896 - 256 - 1));
    }

    #[test]
    fn lists_of_characters_stand_between_the_names_and_the_code() {
        let pattern = "(?<ab>[\\x{100}\\x{102}\\x{104}\\x{106}\\x{108}\\x{10a}])\
                       [\\x{200}\\x{202}\\x{204}\\x{206}\\x{208}\\x{20a}\\x{20c}]";
        let code = crate::compile(pattern.as_bytes(), PCRE2_UTF, None).expect("a valid pattern");
        let re = code.real_code();
        let u16s = |values: &[u16]| -> Vec<u8> {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect()
        };

        // The entry of the name, with padding of 0xcd up to a multiple of
        // four.
        // Then the lists of the second class, which start with the count
        // of their items. The lists of the first class come last, after
        // two bytes of padding.
        let mut expected = vec![0, 1, b'a', b'b', 0, 0xcd, 0xcd, 0xcd];
        expected.extend(u16s(&[7, 0x401, 0x405, 0x409, 0x40d, 0x411, 0x415, 0x419]));
        expected.extend(u16s(&[0xdead, 6, 0x201, 0x205, 0x209, 0x20d, 0x211, 0x215]));
        assert_eq!([re.name_table, re.char_lists].concat(), expected);

        // A class has the distance from its lists to the code in units of
        // two bytes.
        let count = XCL_ITEM_COUNT_MASK as u8;
        let first = 1 + LINK_SIZE + 1 + LINK_SIZE + IMM2_SIZE;
        assert_eq!(
            re.code[first..first + 8],
            [OP_XCLASS, 0, 8, 0, XCL_LIST, count, 0, 7]
        );
        let second = first + 8 + 1 + LINK_SIZE;
        assert_eq!(
            re.code[second..second + 8],
            [OP_XCLASS, 0, 8, 0, XCL_LIST, count, 0, 16]
        );

        // The function that matches a class finds the lists there.
        let data = |class: usize| &re.code[class + 1 + LINK_SIZE..];
        assert!(xclass(0x104, data(first), re.char_lists, true));
        assert!(!xclass(0x103, data(first), re.char_lists, true));
        assert!(!xclass(0x20c, data(first), re.char_lists, true));
        assert!(xclass(0x20c, data(second), re.char_lists, true));
        assert!(!xclass(0x10a, data(second), re.char_lists, true));
    }

    #[test]
    fn lists_of_characters_count_for_the_limit_on_the_compiled_length() {
        // The least limits are the ones of the original. The lists take
        // 16 bytes, and with a name they start at a multiple of four.
        let class = "[\\x{100}\\x{102}\\x{104}\\x{106}\\x{108}\\x{10a}]";
        for (pattern, least) in [(class.to_string(), 31), (format!("(?<ab>{class})"), 47)] {
            let mut context = crate::context::CompileContext::new();
            context.set_max_pattern_compiled_length(least - 1);
            let Err(error) = crate::compile(pattern.as_bytes(), PCRE2_UTF, Some(&context)) else {
                panic!("a pattern over the limit");
            };
            assert_eq!((error.code, error.offset), (super::ERR101, 0));
            context.set_max_pattern_compiled_length(least);
            assert!(crate::compile(pattern.as_bytes(), PCRE2_UTF, Some(&context)).is_ok());
        }
    }

    #[test]
    fn class_in_utf_mode_is_a_map_an_extended_class_or_any_character() {
        let code_of = |pattern: &str| {
            let code = crate::compile(pattern.as_bytes(), PCRE2_UTF, None).expect("a pattern");
            let code = code.real_code().code;
            code[1 + LINK_SIZE..code.len() - 2 - LINK_SIZE].to_vec()
        };

        // Characters from 256 on are items after the map.
        let mut expected = vec![OP_XCLASS, 0, 45, XCL_MAP];
        let mut map = [0; 32];
        map[usize::from(b'a') / 8] |= 1 << (b'a' & 7);
        expected.extend(map);
        expected.extend([XCL_RANGE, 0xc4, 0x80, 0xc4, 0x82, XCL_SINGLE, 0xc8, 0x80]);
        expected.push(XCL_END);
        assert_eq!(code_of("[a\\x{100}-\\x{102}\\x{200}]"), expected);

        // Without characters below 256 there is no map.
        assert_eq!(
            code_of("[^\\x{100}\\x{102}]"),
            [OP_XCLASS, 0, 11, XCL_NOT, XCL_SINGLE, 0xc4, 0x80, XCL_SINGLE, 0xc4, 0x82, XCL_END]
        );

        // Every character from 256 on makes the kind of class that
        // matches them, or the opcode for any character.
        let mut expected = vec![OP_NCLASS];
        expected.extend([0xff; 12]);
        expected.extend([0xfd, 0xff, 0xff, 0xff]);
        expected.extend([0xff; 16]);
        assert_eq!(code_of("[\\x{0}-\\x{60}b-\\x{10ffff}]"), expected);
        assert_eq!(code_of("[\\x{0}-\\x{10ffff}]"), [OP_ALLANY]);
        assert_eq!(code_of("[\\D\\d]"), [OP_ALLANY]);
        // Every character below 256 alone is a map, because the opcode for
        // any character would match the ones from 256 on as well.
        let mut expected = vec![OP_CLASS];
        expected.extend([0xff; 32]);
        assert_eq!(code_of("[\\x{0}-\\x{ff}]"), expected);
    }
}
