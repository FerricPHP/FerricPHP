// Copyright (c) Ian F. Darwin 1986-1995.
// Software written by Ian F. Darwin and others;
// maintained 1995-present by Christos Zoulas and others.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice immediately at the beginning of the file, without modification,
//    this list of conditions, and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND
// ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE FOR
// ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
// OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
// HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
// LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
// OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
// SUCH DAMAGE.
//
// Derived from php-src ext/fileinfo/libmagic/apprentice.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `apprentice.c`: loading magic databases, compiled (PHP's built-in one,
//! or a `.mgc` file) or text, and the text parser.

use std::sync::Arc;

use super::cstd::{
    isalnum, isalpha, isascii, isdigit, isspace, strtod, strtof, strtol, strtoul, strtoull,
};
#[allow(clippy::wildcard_imports)] // file.h, as the C includes it
use super::file::*;
use super::funcs;

/// `struct magic_entry`: one top-level entry and its continuations.
#[derive(Debug, Default)]
struct MagicEntry {
    mp: Vec<Magic>,
}

/// `struct magic_map`: the entries of one database, per set.
#[derive(Debug)]
pub(crate) struct MagicMap {
    store: Arc<Store>,
    start: [usize; MAGIC_SETS],
    nmagic: [usize; MAGIC_SETS],
}

/// PHP's built-in database (`data_file.c`, here as the bytes it holds).
static PHP_MAGIC_DATABASE: &[u8] = include_bytes!("../../data/magic.mgc");

/// `type_tbl[]`: name, type, format.
static TYPE_TBL: &[(&[u8], u8, u8)] = &[
    (b"invalid", FILE_INVALID, FILE_FMT_NONE),
    (b"byte", FILE_BYTE, FILE_FMT_NUM),
    (b"short", FILE_SHORT, FILE_FMT_NUM),
    (b"default", FILE_DEFAULT, FILE_FMT_NONE),
    (b"long", FILE_LONG, FILE_FMT_NUM),
    (b"string", FILE_STRING, FILE_FMT_STR),
    (b"date", FILE_DATE, FILE_FMT_STR),
    (b"beshort", FILE_BESHORT, FILE_FMT_NUM),
    (b"belong", FILE_BELONG, FILE_FMT_NUM),
    (b"bedate", FILE_BEDATE, FILE_FMT_STR),
    (b"leshort", FILE_LESHORT, FILE_FMT_NUM),
    (b"lelong", FILE_LELONG, FILE_FMT_NUM),
    (b"ledate", FILE_LEDATE, FILE_FMT_STR),
    (b"pstring", FILE_PSTRING, FILE_FMT_STR),
    (b"ldate", FILE_LDATE, FILE_FMT_STR),
    (b"beldate", FILE_BELDATE, FILE_FMT_STR),
    (b"leldate", FILE_LELDATE, FILE_FMT_STR),
    (b"regex", FILE_REGEX, FILE_FMT_STR),
    (b"bestring16", FILE_BESTRING16, FILE_FMT_STR),
    (b"lestring16", FILE_LESTRING16, FILE_FMT_STR),
    (b"search", FILE_SEARCH, FILE_FMT_STR),
    (b"medate", FILE_MEDATE, FILE_FMT_STR),
    (b"meldate", FILE_MELDATE, FILE_FMT_STR),
    (b"melong", FILE_MELONG, FILE_FMT_NUM),
    (b"quad", FILE_QUAD, FILE_FMT_QUAD),
    (b"lequad", FILE_LEQUAD, FILE_FMT_QUAD),
    (b"bequad", FILE_BEQUAD, FILE_FMT_QUAD),
    (b"qdate", FILE_QDATE, FILE_FMT_STR),
    (b"leqdate", FILE_LEQDATE, FILE_FMT_STR),
    (b"beqdate", FILE_BEQDATE, FILE_FMT_STR),
    (b"qldate", FILE_QLDATE, FILE_FMT_STR),
    (b"leqldate", FILE_LEQLDATE, FILE_FMT_STR),
    (b"beqldate", FILE_BEQLDATE, FILE_FMT_STR),
    (b"float", FILE_FLOAT, FILE_FMT_FLOAT),
    (b"befloat", FILE_BEFLOAT, FILE_FMT_FLOAT),
    (b"lefloat", FILE_LEFLOAT, FILE_FMT_FLOAT),
    (b"double", FILE_DOUBLE, FILE_FMT_DOUBLE),
    (b"bedouble", FILE_BEDOUBLE, FILE_FMT_DOUBLE),
    (b"ledouble", FILE_LEDOUBLE, FILE_FMT_DOUBLE),
    (b"leid3", FILE_LEID3, FILE_FMT_NUM),
    (b"beid3", FILE_BEID3, FILE_FMT_NUM),
    (b"indirect", FILE_INDIRECT, FILE_FMT_NUM),
    (b"qwdate", FILE_QWDATE, FILE_FMT_STR),
    (b"leqwdate", FILE_LEQWDATE, FILE_FMT_STR),
    (b"beqwdate", FILE_BEQWDATE, FILE_FMT_STR),
    (b"name", FILE_NAME, FILE_FMT_NONE),
    (b"use", FILE_USE, FILE_FMT_NONE),
    (b"clear", FILE_CLEAR, FILE_FMT_NONE),
    (b"der", FILE_DER, FILE_FMT_STR),
    (b"guid", FILE_GUID, FILE_FMT_STR),
    (b"leguid", FILE_LEGUID, FILE_FMT_STR),
    (b"beguid", FILE_BEGUID, FILE_FMT_STR),
    (b"offset", FILE_OFFSET, FILE_FMT_QUAD),
    (b"bevarint", FILE_BEVARINT, FILE_FMT_STR),
    (b"levarint", FILE_LEVARINT, FILE_FMT_STR),
    (b"msdosdate", FILE_MSDOSDATE, FILE_FMT_STR),
    (b"lemsdosdate", FILE_LEMSDOSDATE, FILE_FMT_STR),
    (b"bemsdosdate", FILE_BEMSDOSDATE, FILE_FMT_STR),
    (b"msdostime", FILE_MSDOSTIME, FILE_FMT_STR),
    (b"lemsdostime", FILE_LEMSDOSTIME, FILE_FMT_STR),
    (b"bemsdostime", FILE_BEMSDOSTIME, FILE_FMT_STR),
    (b"octal", FILE_OCTAL, FILE_FMT_STR),
];

/// `special_tbl[]`: not types, cannot take a `u` prefix.
static SPECIAL_TBL: &[(&[u8], u8, u8)] = &[
    (b"der", FILE_DER, FILE_FMT_STR),
    (b"name", FILE_NAME, FILE_FMT_STR),
    (b"use", FILE_USE, FILE_FMT_STR),
    (b"octal", FILE_OCTAL, FILE_FMT_STR),
];

/// `file_names[type]`.
pub(crate) fn file_name(t: u8) -> &'static [u8] {
    TYPE_TBL.get(usize::from(t)).map_or(b"", |e| e.0)
}

/// `file_formats[type]`.
fn file_format(t: u8) -> u8 {
    TYPE_TBL.get(usize::from(t)).map_or(FILE_FMT_NONE, |e| e.2)
}

/// The byte at `i` of a NUL-terminated line (`0` past the end).
fn at(l: &[u8], i: usize) -> u8 {
    l.get(i).copied().unwrap_or(0)
}

/// `get_type()`: the type named at `l[*i..]`, advancing `*i` past it.
fn get_type(tbl: &[(&[u8], u8, u8)], l: &[u8], i: &mut usize) -> u8 {
    for &(name, t, _) in tbl {
        if l[*i..].starts_with(name) {
            *i += name.len();
            return t;
        }
    }
    FILE_INVALID
}

/// `get_standard_integer_type()` (`d`/`u` with `C`/`S`/`I`/`L`/`Q` or a
/// byte count).
fn get_standard_integer_type(l: &[u8], i: &mut usize) -> u8 {
    let c1 = at(l, *i + 1);
    if at(l, *i) == 0 || c1 == 0 {
        return FILE_INVALID;
    }
    let t;
    if isalpha(c1) {
        t = match c1 {
            b'C' => FILE_BYTE,
            b'S' => FILE_SHORT,
            b'I' | b'L' => FILE_LONG,
            b'Q' => FILE_QUAD,
            _ => return FILE_INVALID,
        };
        *i += 2;
    } else if isdigit(c1) {
        if isdigit(at(l, *i + 2)) {
            return FILE_INVALID;
        }
        t = match c1 {
            b'1' => FILE_BYTE,
            b'2' => FILE_SHORT,
            b'4' => FILE_LONG,
            b'8' => FILE_QUAD,
            _ => return FILE_INVALID,
        };
        *i += 2;
    } else {
        t = FILE_LONG;
        *i += 1;
    }
    t
}

/// `nonmagic()`: the length of a regex counting only its literal parts.
fn nonmagic(s: &[u8]) -> usize {
    let mut rv = 0usize;
    let mut p = 0usize;
    while p < s.len() {
        match s[p] {
            b'\\' => {
                p += 1;
                if p >= s.len() {
                    p -= 1;
                }
                rv += 1;
            }
            b'?' | b'*' | b'.' | b'+' | b'^' | b'$' => {}
            b'[' => {
                while p < s.len() && s[p] != b']' {
                    p += 1;
                }
                p -= 1;
            }
            b'{' => {
                while p < s.len() && s[p] != b'}' {
                    p += 1;
                }
                if p >= s.len() {
                    p -= 1;
                }
            }
            _ => rv += 1,
        }
        p += 1;
    }
    if rv == 0 {
        1
    } else {
        rv
    }
}

/// `typesize()`.
pub(crate) fn typesize(t: u8) -> usize {
    match t {
        FILE_BYTE => 1,
        FILE_SHORT | FILE_LESHORT | FILE_BESHORT | FILE_MSDOSDATE | FILE_BEMSDOSDATE
        | FILE_LEMSDOSDATE | FILE_MSDOSTIME | FILE_BEMSDOSTIME | FILE_LEMSDOSTIME => 2,
        FILE_LONG | FILE_LELONG | FILE_BELONG | FILE_MELONG | FILE_DATE | FILE_LEDATE
        | FILE_BEDATE | FILE_MEDATE | FILE_LDATE | FILE_LELDATE | FILE_BELDATE | FILE_MELDATE
        | FILE_FLOAT | FILE_BEFLOAT | FILE_LEFLOAT | FILE_BEID3 | FILE_LEID3 => 4,
        FILE_QUAD | FILE_BEQUAD | FILE_LEQUAD | FILE_QDATE | FILE_LEQDATE | FILE_BEQDATE
        | FILE_QLDATE | FILE_LEQLDATE | FILE_BEQLDATE | FILE_QWDATE | FILE_LEQWDATE
        | FILE_BEQWDATE | FILE_DOUBLE | FILE_BEDOUBLE | FILE_LEDOUBLE | FILE_OFFSET
        | FILE_BEVARINT | FILE_LEVARINT => 8,
        FILE_LEGUID | FILE_BEGUID | FILE_GUID => 16,
        _ => FILE_BADSIZE,
    }
}

const MULT: isize = 10;

/// `apprentice_magic_strength_1()`.
fn apprentice_magic_strength_1(ms: &mut MagicSet, m: &Magic) -> isize {
    let mut val: isize = 2 * MULT;
    let vallen = isize::from(m.vallen());
    match m.mtype() {
        FILE_DEFAULT => {
            if m.factor_op() != FILE_FACTOR_OP_NONE {
                funcs::magwarn(
                    ms,
                    format!("Unsupported factor_op in default {}", m.factor_op()),
                );
            }
            return 0;
        }
        FILE_PSTRING | FILE_STRING | FILE_OCTAL => val += vallen * MULT,
        FILE_BESTRING16 | FILE_LESTRING16 => val += vallen * MULT / 2,
        FILE_SEARCH => {
            if vallen != 0 {
                val += vallen * (MULT / vallen).max(1);
            }
        }
        FILE_REGEX => {
            let v = isize::try_from(nonmagic(m.value_s())).unwrap_or(isize::MAX / 16);
            val += v * (MULT / v).max(1);
        }
        FILE_INDIRECT | FILE_NAME | FILE_USE | FILE_CLEAR => {}
        FILE_DER => val += MULT,
        t => {
            let ts = typesize(t);
            if ts != FILE_BADSIZE {
                val += isize::try_from(ts).unwrap_or(0) * MULT;
            }
        }
    }
    match m.reln() {
        b'x' | b'!' => val = 0,
        b'=' => val += MULT,
        b'>' | b'<' => val -= 2 * MULT,
        b'^' | b'&' => val -= MULT,
        _ => {}
    }
    val
}

/// `file_magic_strength()`.
pub(crate) fn file_magic_strength(ms: &mut MagicSet, m: &Magic) -> usize {
    let mut val = apprentice_magic_strength_1(ms, m);
    let factor = isize::from(m.factor());
    match m.factor_op() {
        FILE_FACTOR_OP_PLUS => val += factor,
        FILE_FACTOR_OP_MINUS => val -= factor,
        FILE_FACTOR_OP_TIMES => val *= factor,
        FILE_FACTOR_OP_DIV if factor != 0 => {
            val /= factor;
        }
        _ => {}
    }
    if val <= 0 {
        val = 1;
    }
    if m.desc().is_empty() {
        val += 1;
    }
    usize::try_from(val).unwrap_or(1)
}

/// `apprentice_sort()`: by strength, strongest first; equal strengths by
/// the entries' bytes (line numbers aside), largest first.
fn apprentice_sort(sa: usize, sb: usize, a: &Magic, b: &Magic) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if sa == sb {
        let mut ma = *a;
        let mut mb = *b;
        ma.set_lineno(0);
        mb.set_lineno(0);
        return match ma.cmp(&mb) {
            Ordering::Equal => Ordering::Equal,
            Ordering::Greater => Ordering::Less,
            Ordering::Less => Ordering::Greater,
        };
    }
    if sa > sb {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

/// `set_test_type()`: marks the top-level entry `mstart` as a binary or text
/// test from the type of `m`.
fn set_test_type(mstart: &mut Magic, m: &Magic) {
    match m.mtype() {
        FILE_STRING | FILE_PSTRING | FILE_BESTRING16 | FILE_LESTRING16 | FILE_REGEX
        | FILE_SEARCH => {
            if mstart.str_flags() & STRING_BINTEST != 0 {
                mstart.set_flag(mstart.flag() | BINTEST);
            }
            if mstart.str_flags() & STRING_TEXTTEST != 0 {
                mstart.set_flag(mstart.flag() | TEXTTEST);
            }
            if mstart.flag() & (TEXTTEST | BINTEST) != 0 {
                return;
            }
            if m.mtype() != FILE_REGEX && m.mtype() != FILE_SEARCH {
                mstart.set_flag(mstart.flag() | BINTEST);
                return;
            }
            let v = &m.value()[..usize::from(m.vallen()).min(MAXSTRING)];
            if super::encoding::file_looks_utf8(v, None) <= 0 {
                mstart.set_flag(mstart.flag() | BINTEST);
            } else {
                mstart.set_flag(mstart.flag() | TEXTTEST);
            }
        }
        FILE_DEFAULT | FILE_INVALID | FILE_INDIRECT | FILE_NAME | FILE_USE | FILE_CLEAR => {}
        t if usize::from(t) >= FILE_NAMES_SIZE => {}
        _ => mstart.set_flag(mstart.flag() | BINTEST),
    }
}

/// `file_signextend()`: sign-extends `v` to 64 bits for signed comparisons.
pub(crate) fn file_signextend(ms: &mut MagicSet, m: &Magic, v: u64) -> u64 {
    if m.flag() & UNSIGNED != 0 {
        return v;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap
    )]
    match m.mtype() {
        FILE_BYTE => i64::from(v as i8) as u64,
        FILE_SHORT | FILE_BESHORT | FILE_LESHORT => i64::from(v as i16) as u64,
        FILE_DATE | FILE_BEDATE | FILE_LEDATE | FILE_MEDATE | FILE_LDATE | FILE_BELDATE
        | FILE_LELDATE | FILE_MELDATE | FILE_LONG | FILE_BELONG | FILE_LELONG | FILE_MELONG
        | FILE_FLOAT | FILE_BEFLOAT | FILE_LEFLOAT | FILE_MSDOSDATE | FILE_BEMSDOSDATE
        | FILE_LEMSDOSDATE | FILE_MSDOSTIME | FILE_BEMSDOSTIME | FILE_LEMSDOSTIME => {
            i64::from(v as i32) as u64
        }
        FILE_QUAD | FILE_BEQUAD | FILE_LEQUAD | FILE_QDATE | FILE_QLDATE | FILE_QWDATE
        | FILE_BEQDATE | FILE_BEQLDATE | FILE_BEQWDATE | FILE_LEQDATE | FILE_LEQLDATE
        | FILE_LEQWDATE | FILE_DOUBLE | FILE_BEDOUBLE | FILE_LEDOUBLE | FILE_OFFSET
        | FILE_BEVARINT | FILE_LEVARINT | FILE_STRING | FILE_PSTRING | FILE_BESTRING16
        | FILE_LESTRING16 | FILE_REGEX | FILE_SEARCH | FILE_DEFAULT | FILE_INDIRECT | FILE_NAME
        | FILE_USE | FILE_CLEAR | FILE_DER | FILE_GUID | FILE_LEGUID | FILE_BEGUID | FILE_OCTAL => {
            v
        }
        t => {
            if ms.flags & super::MAGIC_CHECK != 0 {
                funcs::magwarn(ms, format!("cannot happen: m->type={t}\n"));
            }
            FILE_BADSIZE as u64
        }
    }
}

/// `string_modifier_check()`.
fn string_modifier_check(ms: &mut MagicSet, m: &mut Magic) -> i32 {
    if ms.flags & super::MAGIC_CHECK == 0 {
        return 0;
    }
    if (m.mtype() != FILE_REGEX || m.str_flags() & REGEX_LINE_COUNT == 0)
        && (m.mtype() != FILE_PSTRING && m.str_flags() & PSTRING_LEN != 0)
    {
        funcs::magwarn(
            ms,
            "'/BHhLl' modifiers are only allowed for pascal strings\n",
        );
        return -1;
    }
    match m.mtype() {
        FILE_BESTRING16 | FILE_LESTRING16 => {
            if m.str_flags() != 0 {
                funcs::magwarn(ms, "no modifiers allowed for 16-bit strings\n");
                return -1;
            }
        }
        FILE_STRING | FILE_PSTRING => {
            if m.str_flags() & REGEX_OFFSET_START != 0 {
                funcs::magwarn(ms, "'/s' only allowed on regex and search\n");
                return -1;
            }
        }
        FILE_SEARCH => {
            if m.str_range() == 0 {
                funcs::magwarn(
                    ms,
                    format!("missing range; defaulting to {STRING_DEFAULT_RANGE}\n"),
                );
                m.set_str_range(STRING_DEFAULT_RANGE);
                return -1;
            }
        }
        FILE_REGEX => {
            if m.str_flags() & STRING_COMPACT_WHITESPACE != 0 {
                funcs::magwarn(ms, "'/W' not allowed on regex\n");
                return -1;
            }
            if m.str_flags() & STRING_COMPACT_OPTIONAL_WHITESPACE != 0 {
                funcs::magwarn(ms, "'/w' not allowed on regex\n");
                return -1;
            }
        }
        t => {
            funcs::magwarn(ms, format!("coding error: m->type={t}\n"));
            return -1;
        }
    }
    0
}

/// `get_op()`.
fn get_op(c: u8) -> Option<u8> {
    match c {
        b'&' => Some(FILE_OPAND),
        b'|' => Some(FILE_OPOR),
        b'^' => Some(FILE_OPXOR),
        b'+' => Some(FILE_OPADD),
        b'-' => Some(FILE_OPMINUS),
        b'*' => Some(FILE_OPMULTIPLY),
        b'/' => Some(FILE_OPDIVIDE),
        b'%' => Some(FILE_OPMODULO),
        _ => None,
    }
}

/// `parse_indirect_modifier()`.
fn parse_indirect_modifier(ms: &mut MagicSet, m: &mut Magic, l: &[u8], i: &mut usize) -> i32 {
    loop {
        *i += 1;
        let c = at(l, *i);
        if isspace(c) {
            return 0;
        }
        if c == b'r' {
            m.set_str_flags(m.str_flags() | INDIRECT_RELATIVE);
        } else {
            if ms.flags & super::MAGIC_CHECK != 0 {
                funcs::magwarn(ms, format!("indirect modifier `{}' invalid", char_of(c)));
            }
            return -1;
        }
    }
}

/// The text of one C `char` as `%c` prints it.
pub(crate) fn char_of(c: u8) -> String {
    php_runtime::message::text(&[c]).into_owned()
}

/// `parse_op_modifier()`.
fn parse_op_modifier(ms: &mut MagicSet, m: &mut Magic, l: &[u8], i: &mut usize, op: u8) {
    *i += 1;
    m.set_mask_op(m.mask_op() | op);
    let (val, end, _) = strtoull(l, *i);
    *i = end;
    let v = file_signextend(ms, m, val);
    m.set_num_mask(v);
    eatsize(l, i);
}

/// `parse_string_modifier()`.
fn parse_string_modifier(ms: &mut MagicSet, m: &mut Magic, l: &[u8], i: &mut usize) -> i32 {
    let mut have_range = false;
    loop {
        *i += 1;
        let c = at(l, *i);
        if isspace(c) {
            break;
        }
        let set = |m: &mut Magic, f: u32| m.set_str_flags(m.str_flags() | f);
        let set_length =
            |m: &mut Magic, a: u32| m.set_str_flags((m.str_flags() & !PSTRING_LEN) | a);
        let mut bad = false;
        match c {
            b'0'..=b'9' => {
                if have_range && ms.flags & super::MAGIC_CHECK != 0 {
                    funcs::magwarn(ms, "multiple ranges");
                }
                have_range = true;
                let (v, end) = strtoul(l, *i);
                #[allow(clippy::cast_possible_truncation)]
                m.set_str_range(v as u32);
                if m.str_range() == 0 {
                    funcs::magwarn(ms, "zero range");
                }
                *i = end - 1;
            }
            b'W' => set(m, STRING_COMPACT_WHITESPACE),
            b'w' => set(m, STRING_COMPACT_OPTIONAL_WHITESPACE),
            b'c' => set(m, STRING_IGNORE_LOWERCASE),
            b'C' => set(m, STRING_IGNORE_UPPERCASE),
            b's' => set(m, REGEX_OFFSET_START),
            b'b' => set(m, STRING_BINTEST),
            b't' => set(m, STRING_TEXTTEST),
            b'T' => set(m, STRING_TRIM),
            b'f' => set(m, STRING_FULL_WORD),
            b'B' if m.mtype() == FILE_PSTRING => set_length(m, PSTRING_1_LE),
            b'H' if m.mtype() == FILE_PSTRING => set_length(m, PSTRING_2_BE),
            b'h' if m.mtype() == FILE_PSTRING => set_length(m, PSTRING_2_LE),
            b'L' if m.mtype() == FILE_PSTRING => set_length(m, PSTRING_4_BE),
            b'l' if matches!(m.mtype(), FILE_PSTRING | FILE_REGEX) => {
                set_length(m, PSTRING_4_LE);
            }
            b'J' if m.mtype() == FILE_PSTRING => set(m, PSTRING_LENGTH_INCLUDES_ITSELF),
            _ => bad = true,
        }
        if bad {
            if ms.flags & super::MAGIC_CHECK != 0 {
                funcs::magwarn(ms, format!("string modifier `{}' invalid", char_of(c)));
            }
            return -1;
        }
        // Several '/' are allowed, for readability.
        if at(l, *i + 1) == b'/' && !isspace(at(l, *i + 2)) {
            *i += 1;
        }
    }
    if string_modifier_check(ms, m) == -1 {
        return -1;
    }
    0
}

/// `EATAB`.
fn eatab(l: &[u8], i: &mut usize) {
    while isascii(at(l, *i)) && isspace(at(l, *i)) {
        *i += 1;
    }
}

/// `parse()`: one line of a magic file into `me`. 0: parsed; 1: a new
/// top-level entry starts while `me` holds one (add it, then parse the line
/// again); -1: error.
fn parse(
    ms: &mut MagicSet,
    me: &mut MagicEntry,
    file: &[u8],
    line: &[u8],
    lineno: usize,
    action: i32,
) -> i32 {
    let l = cstr(line);
    let mut i = 0usize;
    let mut cont_level: u32 = 0;
    while at(l, i) == b'>' {
        i += 1;
        cont_level += 1;
    }
    let mut m: Magic = [0; MAGICSIZE];
    if cont_level != 0 {
        let Some(last) = me.mp.last() else {
            funcs::magerror(ms, "No current entry for continuation");
            return -1;
        };
        let diff = i64::from(cont_level) - i64::from(last.cont_level());
        if diff > 1 {
            funcs::magwarn(
                ms,
                format!(
                    "New continuation level {cont_level} is more than one larger than current level {}",
                    last.cont_level()
                ),
            );
        }
        #[allow(clippy::cast_possible_truncation)]
        m.set_cont_level(cont_level as u8);
    } else {
        if !me.mp.is_empty() {
            return 1;
        }
        m.set_factor_op(FILE_FACTOR_OP_NONE);
    }
    #[allow(clippy::cast_possible_truncation)]
    m.set_lineno(lineno as u32);

    if at(l, i) == b'&' {
        i += 1;
        m.set_flag(m.flag() | OFFADD);
    }
    if at(l, i) == b'(' {
        i += 1;
        m.set_flag(m.flag() | INDIR);
        if m.flag() & OFFADD != 0 {
            m.set_flag((m.flag() & !OFFADD) | INDIROFFADD);
        }
        if at(l, i) == b'&' {
            i += 1;
            m.set_flag(m.flag() | OFFADD);
        }
    }
    if m.cont_level() == 0 && m.flag() & (OFFADD | INDIROFFADD) != 0 {
        if ms.flags & super::MAGIC_CHECK != 0 {
            funcs::magwarn(ms, "relative offset at level 0");
        }
        return parse_fail(me, cont_level, &m);
    }
    if matches!(at(l, i), b'-' | b'+') {
        m.set_flag(
            m.flag()
                | if at(l, i) == b'-' {
                    OFFNEGATIVE
                } else {
                    OFFPOSITIVE
                },
        );
        i += 1;
    }
    let (off, t) = strtol(l, i);
    #[allow(clippy::cast_possible_truncation)]
    m.set_offset(off as i32);
    if t == i {
        if ms.flags & super::MAGIC_CHECK != 0 {
            funcs::magwarn(ms, format!("offset `{}' invalid", text(&l[i..])));
        }
        return parse_fail(me, cont_level, &m);
    }
    i = t;

    if m.flag() & INDIR != 0 {
        m.set_in_type(FILE_LONG);
        m.set_in_offset(0);
        m.set_in_op(0);
        if matches!(at(l, i), b'.' | b',') {
            if at(l, i) == b',' {
                m.set_in_op(m.in_op() | FILE_OPSIGNED);
            }
            i += 1;
            let it = match at(l, i) {
                b'l' => FILE_LELONG,
                b'L' => FILE_BELONG,
                b'm' => FILE_MELONG,
                b'h' | b's' => FILE_LESHORT,
                b'H' | b'S' => FILE_BESHORT,
                b'c' | b'b' | b'C' | b'B' => FILE_BYTE,
                b'e'..=b'g' => FILE_LEDOUBLE,
                b'E'..=b'G' => FILE_BEDOUBLE,
                b'i' => FILE_LEID3,
                b'I' => FILE_BEID3,
                b'o' => FILE_OCTAL,
                b'q' => FILE_LEQUAD,
                b'Q' => FILE_BEQUAD,
                c => {
                    if ms.flags & super::MAGIC_CHECK != 0 {
                        funcs::magwarn(
                            ms,
                            format!("indirect offset type `{}' invalid", char_of(c)),
                        );
                    }
                    return parse_fail(me, cont_level, &m);
                }
            };
            m.set_in_type(it);
            i += 1;
        }
        if at(l, i) == b'~' {
            m.set_in_op(m.in_op() | FILE_OPINVERSE);
            i += 1;
        }
        if let Some(op) = get_op(at(l, i)) {
            m.set_in_op(m.in_op() | op);
            i += 1;
        }
        if at(l, i) == b'(' {
            m.set_in_op(m.in_op() | FILE_OPINDIRECT);
            i += 1;
        }
        if isdigit(at(l, i)) || at(l, i) == b'-' {
            let (v, t) = strtol(l, i);
            #[allow(clippy::cast_possible_truncation)]
            m.set_in_offset(v as i32);
            if t == i {
                if ms.flags & super::MAGIC_CHECK != 0 {
                    funcs::magwarn(ms, format!("in_offset `{}' invalid", text(&l[i..])));
                }
                return parse_fail(me, cont_level, &m);
            }
            i = t;
        }
        let close1 = at(l, i) == b')';
        i += 1;
        let mut ok = close1;
        if ok && m.in_op() & FILE_OPINDIRECT != 0 {
            ok = at(l, i) == b')';
            i += 1;
        }
        if !ok {
            if ms.flags & super::MAGIC_CHECK != 0 {
                funcs::magwarn(ms, "missing ')' in indirect offset");
            }
            return parse_fail(me, cont_level, &m);
        }
    }
    eatab(l, &mut i);

    // The type.
    if at(l, i) == b'u' {
        let mut j = i + 1;
        let mut t = get_type(TYPE_TBL, l, &mut j);
        if t == FILE_INVALID {
            j = i;
            t = get_standard_integer_type(l, &mut j);
        }
        i = j;
        m.set_mtype(t);
        if t != FILE_INVALID {
            m.set_flag(m.flag() | UNSIGNED);
        }
    } else {
        let mut t = get_type(TYPE_TBL, l, &mut i);
        if t == FILE_INVALID {
            if at(l, i) == b'd' {
                t = get_standard_integer_type(l, &mut i);
            } else if at(l, i) == b's' && !isalpha(at(l, i + 1)) {
                t = FILE_STRING;
                i += 1;
            }
        }
        m.set_mtype(t);
    }
    if m.mtype() == FILE_INVALID {
        let t = get_type(SPECIAL_TBL, l, &mut i);
        m.set_mtype(t);
    }
    if m.mtype() == FILE_INVALID {
        if ms.flags & super::MAGIC_CHECK != 0 {
            funcs::magwarn(ms, format!("type `{}' invalid", text(&l[i..])));
        }
        return parse_fail(me, cont_level, &m);
    }
    if m.mtype() == FILE_NAME && cont_level != 0 {
        if ms.flags & super::MAGIC_CHECK != 0 {
            funcs::magwarn(
                ms,
                format!(
                    "`name{}' entries can only be declared at top level",
                    text(&l[i..])
                ),
            );
        }
        return parse_fail(me, cont_level, &m);
    }

    m.set_mask_op(0);
    if at(l, i) == b'~' {
        if !is_libmagic_string(m.mtype()) {
            m.set_mask_op(m.mask_op() | FILE_OPINVERSE);
        } else if ms.flags & super::MAGIC_CHECK != 0 {
            funcs::magwarn(ms, "'~' invalid for string types");
        }
        i += 1;
    }
    m.set_str_range(0);
    m.set_str_flags(if m.mtype() == FILE_PSTRING {
        PSTRING_1_LE
    } else {
        0
    });
    if let Some(op) = get_op(at(l, i)) {
        if is_libmagic_string(m.mtype()) {
            if op != FILE_OPDIVIDE {
                if ms.flags & super::MAGIC_CHECK != 0 {
                    // C prints `*t`, the character after the offset.
                    funcs::magwarn(
                        ms,
                        format!("invalid string/indirect op: `{}'", char_of(at(l, t))),
                    );
                }
                return parse_fail(me, cont_level, &m);
            }
            let r = if m.mtype() == FILE_INDIRECT {
                parse_indirect_modifier(ms, &mut m, l, &mut i)
            } else {
                parse_string_modifier(ms, &mut m, l, &mut i)
            };
            if r == -1 {
                return parse_fail(me, cont_level, &m);
            }
        } else {
            parse_op_modifier(ms, &mut m, l, &mut i, op);
        }
    }
    eatab(l, &mut i);

    match at(l, i) {
        c @ (b'>' | b'<') => {
            m.set_reln(c);
            i += 1;
            if at(l, i) == b'=' {
                if ms.flags & super::MAGIC_CHECK != 0 {
                    funcs::magwarn(ms, format!("{}= not supported", char_of(c)));
                    return parse_fail(me, cont_level, &m);
                }
                i += 1;
            }
        }
        c @ (b'&' | b'^' | b'=') => {
            m.set_reln(c);
            i += 1;
            if at(l, i) == b'=' {
                i += 1;
            }
        }
        b'!' => {
            m.set_reln(b'!');
            i += 1;
        }
        _ => {
            m.set_reln(b'=');
            if at(l, i) == b'x'
                && ((isascii(at(l, i + 1)) && isspace(at(l, i + 1))) || at(l, i + 1) == 0)
            {
                m.set_reln(b'x');
                i += 1;
            }
        }
    }
    if m.reln() != b'x' {
        if at(l, i) == 0 {
            funcs::magwarn(ms, format!("incomplete magic `{}'", text(l)));
            return parse_fail(me, cont_level, &m);
        }
        if getvalue(ms, &mut m, l, &mut i, action) != 0 {
            return parse_fail(me, cont_level, &m);
        }
    }

    // The description.
    eatab(l, &mut i);
    if at(l, i) == 0x08 {
        i += 1;
        m.set_flag(m.flag() | NOSPACE);
    } else if at(l, i) == b'\\' && at(l, i + 1) == b'b' {
        i += 2;
        m.set_flag(m.flag() | NOSPACE);
    }
    let rest = &l[i.min(l.len())..];
    let n = rest.len().min(MAXDESC);
    m.desc_mut()[..n].copy_from_slice(&rest[..n]);
    let copied = if rest.len() < MAXDESC {
        rest.len() + 1
    } else {
        MAXDESC
    };
    if m.desc().is_empty() {
        // The file name, after the NUL, for debugging.
        let f = cstr(file);
        let k = f.len().min(MAXDESC - 2);
        m.desc_mut()[1..=k].copy_from_slice(&f[..k]);
    }
    if copied == MAXDESC {
        m.desc_mut()[MAXDESC - 1] = 0;
        if ms.flags & super::MAGIC_CHECK != 0 {
            let d = text(m.desc()).into_owned();
            funcs::magwarn(ms, format!("description `{d}' truncated"));
        }
    }
    if ms.flags & super::MAGIC_CHECK != 0 && check_format(ms, &m) == -1 {
        return parse_fail(me, cont_level, &m);
    }
    m.bytes_mut()[O_MIMETYPE] = 0;
    me.mp.push(m);
    0
}

/// The entry being parsed is kept even when the line fails, as C keeps the
/// slot it allocated: a failed top-level line still starts an entry, a
/// failed continuation still counts.
fn parse_fail(me: &mut MagicEntry, _cont_level: u32, m: &Magic) -> i32 {
    me.mp.push(*m);
    -1
}

/// Bytes as message text.
pub(crate) fn text(b: &[u8]) -> std::borrow::Cow<'_, str> {
    php_runtime::message::text(cstr(b))
}

/// `parse_strength()`: a `!:strength` line.
fn parse_strength(ms: &mut MagicSet, me: &mut MagicEntry, line: &[u8]) -> i32 {
    let Some(m) = me.mp.first_mut() else {
        return -1;
    };
    if m.factor_op() != FILE_FACTOR_OP_NONE {
        let msg = format!(
            "Current entry already has a strength type: {} {}",
            char_of(m.factor_op()),
            m.factor()
        );
        funcs::magwarn(ms, msg);
        return -1;
    }
    if m.mtype() == FILE_NAME {
        let p = funcs::file_printable(ms, m.value(), 512);
        funcs::magwarn(
            ms,
            format!(
                "{}: Strength setting is not supported in \"name\" magic entries",
                text(&p)
            ),
        );
        return -1;
    }
    let l = cstr(line);
    let mut i = 0;
    eatab(l, &mut i);
    match at(l, i) {
        FILE_FACTOR_OP_NONE => {}
        c @ (FILE_FACTOR_OP_PLUS | FILE_FACTOR_OP_MINUS | FILE_FACTOR_OP_TIMES
        | FILE_FACTOR_OP_DIV) => {
            m.set_factor_op(c);
            i += 1;
        }
        c => {
            funcs::magwarn(ms, format!("Unknown factor op `{}'", char_of(c)));
            return -1;
        }
    }
    eatab(l, &mut i);
    let (factor, el) = strtoul(l, i);
    let fail = |ms: &mut MagicSet, m: &mut Magic, msg: String| {
        funcs::magwarn(ms, msg);
        m.set_factor_op(FILE_FACTOR_OP_NONE);
        m.set_factor(0);
        -1
    };
    if factor > 255 {
        return fail(ms, m, format!("Too large factor `{factor}'"));
    }
    if at(l, el) != 0 && !isspace(at(l, el)) {
        return fail(ms, m, format!("Bad factor `{}'", text(&l[i..])));
    }
    #[allow(clippy::cast_possible_truncation)]
    m.set_factor(factor as u8);
    if m.factor() == 0 && m.factor_op() == FILE_FACTOR_OP_DIV {
        let msg = format!(
            "Cannot have factor op `{}' and factor {}",
            char_of(m.factor_op()),
            m.factor()
        );
        return fail(ms, m, msg);
    }
    0
}

/// `goodchar()`.
fn goodchar(x: u8, extra: &[u8]) -> bool {
    (isascii(x) && isalnum(x)) || (x == 0 || extra.contains(&x))
}

/// `parse_extra()`: `!:mime`, `!:apple`, `!:ext` lines, stored at byte
/// `off` of the last entry (`len` bytes; `nt`: NUL-terminated field).
#[allow(clippy::too_many_arguments)]
fn parse_extra(
    ms: &mut MagicSet,
    me: &mut MagicEntry,
    line: &[u8],
    llen: usize,
    off: usize,
    len: usize,
    name: &str,
    extra: &[u8],
    nt: bool,
) -> i32 {
    let Some(m) = me.mp.last_mut() else {
        return -1;
    };
    let l = cstr(line);
    if m.bytes()[off] != 0 {
        let cur = &m.bytes()[off..off + len];
        let shown = if nt { cstr(cur) } else { cur };
        let msg = format!(
            "Current entry already has a {name} type `{}', new type `{}'",
            php_runtime::message::text(shown),
            text(l)
        );
        funcs::magwarn(ms, msg);
        return -1;
    }
    if m.desc().is_empty() {
        funcs::magwarn(
            ms,
            format!("Current entry does not yet have a description for adding a {name} type"),
        );
        return -1;
    }
    let mut i = 0;
    eatab(l, &mut i);
    let start = i;
    let mut n = 0;
    while at(l, i) != 0 && n < llen && n < len && goodchar(at(l, i), extra) {
        m.bytes_mut()[off + n] = l[i];
        n += 1;
        i += 1;
    }
    if n == len && at(l, i) != 0 {
        if nt {
            m.bytes_mut()[off + len - 1] = 0;
        }
        if ms.flags & super::MAGIC_CHECK != 0 {
            funcs::magwarn(ms, format!("{name} type `{}' truncated {n}", text(line)));
        }
    } else {
        let c = at(l, i);
        if !isspace(c) && !goodchar(c, extra) {
            funcs::magwarn(
                ms,
                format!("{name} type `{}' has bad char '{}'", text(line), char_of(c)),
            );
        }
        if nt {
            m.bytes_mut()[off + n] = 0;
        }
    }
    let _ = start;
    if n > 0 {
        return 0;
    }
    funcs::magerror(ms, &format!("Bad magic entry '{}'", text(line)));
    -1
}

/// `check_format_type()`: whether the `%` format at `p` suits `type`.
fn check_format_type(p: &[u8], t: u8) -> Result<(), &'static str> {
    let mut i = 0;
    if at(p, 0) == 0 {
        return Err("missing format spec");
    }
    let checklen = |i: &mut usize| -> Result<(), &'static str> {
        let mut len = 0usize;
        let mut cnt = 0usize;
        while isdigit(at(p, *i)) {
            len = len
                .saturating_mul(10)
                .saturating_add(usize::from(at(p, *i) - b'0'));
            *i += 1;
            cnt += 1;
        }
        if cnt > 5 || len > 1024 {
            return Err("too long");
        }
        Ok(())
    };
    match file_format(t) {
        f @ (FILE_FMT_QUAD | FILE_FMT_NUM) => {
            let quad = f == FILE_FMT_QUAD;
            let h = if quad {
                0
            } else {
                match t {
                    FILE_BYTE => 2,
                    FILE_SHORT | FILE_BESHORT | FILE_LESHORT => 1,
                    _ => 0,
                }
            };
            while at(p, i) != 0 && b"+-.#".contains(&at(p, i)) {
                i += 1;
            }
            checklen(&mut i)?;
            if at(p, i) == b'.' {
                i += 1;
            }
            checklen(&mut i)?;
            if quad {
                if at(p, i) != b'l' {
                    return Err("not valid");
                }
                i += 1;
                if at(p, i) != b'l' {
                    return Err("not valid");
                }
                i += 1;
            }
            match at(p, i) {
                b'c' if h == 2 => Ok(()),
                b'i' | b'd' | b'u' | b'o' | b'x' | b'X' => Ok(()),
                _ => Err("not valid"),
            }
        }
        FILE_FMT_FLOAT | FILE_FMT_DOUBLE => {
            if at(p, i) == b'-' {
                i += 1;
            }
            if at(p, i) == b'.' {
                i += 1;
            }
            checklen(&mut i)?;
            if at(p, i) == b'.' {
                i += 1;
            }
            checklen(&mut i)?;
            match at(p, i) {
                b'e' | b'E' | b'f' | b'F' | b'g' | b'G' => Ok(()),
                _ => Err("not valid"),
            }
        }
        FILE_FMT_STR => {
            if at(p, i) == b'-' {
                i += 1;
            }
            while isdigit(at(p, i)) {
                i += 1;
            }
            if at(p, i) == b'.' {
                i += 1;
                while isdigit(at(p, i)) {
                    i += 1;
                }
            }
            if at(p, i) == b's' {
                Ok(())
            } else {
                Err("not valid")
            }
        }
        _ => Err("not valid"),
    }
}

/// `check_format()`: the description's printf format against the type.
fn check_format(ms: &mut MagicSet, m: &Magic) -> i32 {
    let d = m.desc();
    let Some(pos) = d.iter().position(|&c| c == b'%') else {
        return 1;
    };
    if usize::from(m.mtype()) >= FILE_NAMES_SIZE {
        funcs::magwarn(
            ms,
            "Internal error inconsistency between m->type and format strings",
        );
        return -1;
    }
    let name = text(file_name(m.mtype())).into_owned();
    if file_format(m.mtype()) == FILE_FMT_NONE {
        funcs::magwarn(
            ms,
            format!(
                "No format string for `{}' with description `{name}'",
                text(d)
            ),
        );
        return -1;
    }
    let rest = &d[pos + 1..];
    if let Err(estr) = check_format_type(rest, m.mtype()) {
        funcs::magwarn(
            ms,
            format!(
                "Printf format is {estr} for type `{name}' in description `{}'",
                text(d)
            ),
        );
        return -1;
    }
    // C keeps scanning from where check_format_type stopped; any later `%`
    // in the description is one too many.
    if rest.contains(&b'%') {
        funcs::magwarn(
            ms,
            format!(
                "Too many format strings (should have at most one) for `{name}' with description `{}'",
                text(d)
            ),
        );
        return -1;
    }
    0
}

/// `getvalue()`: the value field of a line into `m`.
fn getvalue(ms: &mut MagicSet, m: &mut Magic, l: &[u8], i: &mut usize, action: i32) -> i32 {
    match m.mtype() {
        FILE_BESTRING16 | FILE_LESTRING16 | FILE_STRING | FILE_PSTRING | FILE_REGEX
        | FILE_SEARCH | FILE_NAME | FILE_USE | FILE_DER | FILE_OCTAL => {
            let Some(end) = getstr(ms, m, l, *i, action == FILE_COMPILE) else {
                if ms.flags & super::MAGIC_CHECK != 0 {
                    let v = text(m.value_s()).into_owned();
                    funcs::magwarn(ms, format!("cannot get string from `{v}'"));
                }
                return -1;
            };
            *i = end;
            if m.mtype() == FILE_REGEX {
                let caseless = m.str_flags() & STRING_IGNORE_CASE != 0;
                let pattern = m.value_s().to_vec();
                if super::regex::compile(ms, &pattern, caseless, false).is_none() {
                    return -1;
                }
            }
            return 0;
        }
        _ => {
            if m.reln() == b'x' {
                return 0;
            }
        }
    }
    match m.mtype() {
        FILE_FLOAT | FILE_BEFLOAT | FILE_LEFLOAT => {
            let (v, end, erange) = strtof(l, *i);
            m.set_value_f(v);
            if !erange {
                *i = end;
            }
            0
        }
        FILE_DOUBLE | FILE_BEDOUBLE | FILE_LEDOUBLE => {
            let (v, end, erange) = strtod(l, *i);
            m.set_value_d(v);
            if !erange {
                *i = end;
            }
            0
        }
        FILE_BEGUID | FILE_LEGUID | FILE_GUID => {
            if let Some(g) = funcs::file_parse_guid(&l[(*i).min(l.len())..]) {
                m.value_mut()[..16].copy_from_slice(&g);
            } else {
                funcs::magwarn(ms, format!("Error parsing guid `{}'", text(&l[*i..])));
                return -1;
            }
            *i += FILE_GUID_SIZE - 1;
            0
        }
        _ => {
            let (ull0, ep, erange) = strtoull(l, *i);
            let v = file_signextend(ms, m, ull0);
            m.set_value_q(v);
            if *i == ep {
                funcs::magwarn(ms, format!("Unparsable number `{}'", text(&l[*i..])));
                return -1;
            }
            let ts = typesize(m.mtype());
            if ts == FILE_BADSIZE {
                funcs::magwarn(
                    ms,
                    format!("Expected numeric type got `{}'", text(file_name(m.mtype()))),
                );
                return -1;
            }
            let mut q = *i;
            while isspace(at(l, q)) {
                q += 1;
            }
            let mut ull = ull0;
            if at(l, q) == b'-' && ull != u64::MAX {
                ull = ull.wrapping_neg();
            }
            let (x, y) = match ts {
                1 => (ull & !0xff, (ull & !0xff) != !0xff),
                2 => (ull & !0xffff, (ull & !0xffff) != !0xffff),
                4 => (ull & !0xffff_ffff, (ull & !0xffff_ffff) != !0xffff_ffff),
                _ => (0, false),
            };
            if x != 0 && y {
                funcs::magwarn(
                    ms,
                    format!(
                        "Overflow for numeric type `{}' value {ull:#x}",
                        text(file_name(m.mtype()))
                    ),
                );
                return -1;
            }
            if !erange {
                *i = ep;
                eatsize(l, i);
            }
            0
        }
    }
}

/// `getstr()`: a string value with C escapes into `m->value.s`, stopping at
/// unescaped white space; the index after it, `None` on error.
fn getstr(
    ms: &mut MagicSet,
    m: &mut Magic,
    l: &[u8],
    start: usize,
    mut warn: bool,
) -> Option<usize> {
    let mut s = start;
    let mut out: Vec<u8> = Vec::with_capacity(MAXSTRING);
    let pmax = MAXSTRING - 1;
    let mut bracket_nesting = 0usize;
    let mut ended_by_nul_escape = false;
    loop {
        let c = at(l, s);
        s += 1;
        if c == 0 {
            break;
        }
        if isspace(c) {
            break;
        }
        if out.len() >= pmax {
            funcs::file_error(ms, 0, &format!("string too long: `{}'", text(&l[start..])));
            let v = m.value_mut();
            v.fill(0);
            v[..out.len()].copy_from_slice(&out);
            return None;
        }
        if c != b'\\' {
            if c == b'[' {
                bracket_nesting += 1;
            }
            if c == b']' && bracket_nesting > 0 {
                bracket_nesting -= 1;
            }
            out.push(c);
            continue;
        }
        let c = at(l, s);
        s += 1;
        match c {
            0 => {
                if warn {
                    funcs::magwarn(ms, "incomplete escape");
                }
                s -= 1;
                ended_by_nul_escape = true;
                break;
            }
            b'a' => out.push(0x07),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'v' => out.push(0x0b),
            b'0'..=b'7' => {
                let mut val = u32::from(c - b'0');
                let c2 = at(l, s);
                s += 1;
                if (b'0'..=b'7').contains(&c2) {
                    val = (val << 3) | u32::from(c2 - b'0');
                    let c3 = at(l, s);
                    s += 1;
                    if (b'0'..=b'7').contains(&c3) {
                        val = (val << 3) | u32::from(c3 - b'0');
                    } else {
                        s -= 1;
                    }
                } else {
                    s -= 1;
                }
                #[allow(clippy::cast_possible_truncation)]
                out.push(val as u8);
            }
            b'x' => {
                let mut val = u32::from(b'x');
                if let Some(h1) = hextoint(at(l, s)) {
                    s += 1;
                    val = h1;
                    if let Some(h2) = hextoint(at(l, s)) {
                        s += 1;
                        val = (val << 4) + h2;
                    }
                } else {
                    // C reads the character, then steps back.
                }
                #[allow(clippy::cast_possible_truncation)]
                out.push(val as u8);
            }
            b' ' | b'>' | b'<' | b'&' | b'^' | b'=' | b'!' | b'\\' => out.push(c),
            _ => {
                if c == b'.' {
                    if m.mtype() == FILE_REGEX && bracket_nesting == 0 && warn {
                        funcs::magwarn(ms, "escaped dot ('.') found, use \\\\. instead");
                    }
                    warn = false;
                }
                if c == b'\t' && warn {
                    funcs::magwarn(ms, "escaped tab found, use \\\\t instead");
                    warn = false;
                }
                if warn {
                    if (0x20..0x7f).contains(&c) {
                        if !b"<>&^=!".contains(&c)
                            && (m.mtype() != FILE_REGEX || !b"[]().*?^$|{}".contains(&c))
                        {
                            funcs::magwarn(ms, format!("no need to escape `{}'", char_of(c)));
                        }
                    } else {
                        funcs::magwarn(ms, format!("unknown escape sequence: \\{c:03o}"));
                    }
                }
                out.push(c);
            }
        }
    }
    if !ended_by_nul_escape {
        s -= 1;
    }
    let v = m.value_mut();
    v.fill(0);
    v[..out.len()].copy_from_slice(&out);
    if out.len() > MAXSTRING {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    m.set_vallen(out.len() as u8);
    if m.mtype() == FILE_PSTRING {
        let len = file_pstring_length_size(ms, m);
        if len == FILE_BADSIZE {
            return None;
        }
        if usize::from(m.vallen()) + len > MAXSTRING {
            return None;
        }
        #[allow(clippy::cast_possible_truncation)]
        m.set_vallen(m.vallen() + len as u8);
    }
    Some(s)
}

/// `hextoint()`.
fn hextoint(c: u8) -> Option<u32> {
    match c {
        b'0'..=b'9' => Some(u32::from(c - b'0')),
        b'a'..=b'f' => Some(u32::from(c - b'a') + 10),
        b'A'..=b'F' => Some(u32::from(c - b'A') + 10),
        _ => None,
    }
}

/// `eatsize()`: skips a C integer suffix (`10UL`).
fn eatsize(l: &[u8], i: &mut usize) {
    if at(l, *i).eq_ignore_ascii_case(&b'u') {
        *i += 1;
    }
    if matches!(
        at(l, *i).to_ascii_lowercase(),
        b'l' | b's' | b'h' | b'b' | b'c'
    ) {
        *i += 1;
    }
}

/// `addentry()`: files the parsed entry under set 1 for `name` entries,
/// set 0 otherwise.
fn addentry(me: &mut MagicEntry, mset: &mut [Vec<MagicEntry>; MAGIC_SETS]) {
    let i = usize::from(me.mp.first().is_some_and(|m| m.mtype() == FILE_NAME));
    mset[i].push(std::mem::take(me));
}

/// `BUFSIZ`: `php_stream_get_line()` returns at most `BUFSIZ - 1` bytes.
const BUFSIZ: usize = 8192;

/// The `!:` annotations: name and handler.
type BangFn = fn(&mut MagicSet, &mut MagicEntry, &[u8], usize) -> i32;
static BANG: &[(&[u8], BangFn)] = &[
    (b"mime", |ms, me, l, n| {
        parse_extra(
            ms,
            me,
            l,
            n,
            O_MIMETYPE,
            MAXMIME,
            "MIME",
            b"+-/.$?:{};=",
            true,
        )
    }),
    (b"apple", |ms, me, l, n| {
        parse_extra(ms, me, l, n, O_APPLE, 8, "APPLE", b"!+-./?", false)
    }),
    (b"ext", |ms, me, l, n| {
        parse_extra(
            ms,
            me,
            l,
            n,
            O_EXT,
            MAXEXT,
            "EXTENSION",
            b",!+-/@?_$&~.",
            false,
        )
    }),
    (b"strength", |ms, me, l, _| parse_strength(ms, me, l)),
];

/// `load_1()`: parses one magic file into `mset`.
fn load_1(
    ms: &mut MagicSet,
    action: i32,
    fname: &[u8],
    errs: &mut i32,
    mset: &mut [Vec<MagicEntry>; MAGIC_SETS],
) {
    ms.file = fname.to_vec();
    let data = match std::fs::read(funcs::as_path(fname)) {
        Ok(d) => d,
        Err(e) => {
            ms.warnings.push(crate::Warning::open_failed(fname, &e));
            if e.kind() != std::io::ErrorKind::NotFound {
                let errno = e.raw_os_error().unwrap_or(0);
                funcs::file_error(
                    ms,
                    errno,
                    &format!("cannot read magic file `{}'", text(fname)),
                );
            }
            *errs += 1;
            return;
        }
    };
    let mut me = MagicEntry::default();
    let mut lineno = 0usize;
    let mut pos = 0usize;
    ms.line = 1;
    while pos < data.len() {
        // php_stream_get_line(): up to and including '\n', at most BUFSIZ - 1.
        let limit = (pos + BUFSIZ - 1).min(data.len());
        let end = data[pos..limit]
            .iter()
            .position(|&c| c == b'\n')
            .map_or(limit, |n| pos + n + 1);
        let mut line = data[pos..end].to_vec();
        pos = end;
        let len = line.len();
        if line.last() == Some(&b'\n') {
            lineno += 1;
            line.pop();
        }
        if ms.magwarn >= ms.magwarn_max {
            break;
        }
        match at(&line, 0) {
            0 | b'#' => {}
            b'!' if at(&line, 1) == b':' => {
                let rest = &line[2..];
                let found = BANG
                    .iter()
                    .find(|(name, _)| len - 2 > name.len() && rest.starts_with(name));
                let Some(&(name, fun)) = found else {
                    funcs::file_error(ms, 0, &format!("Unknown !: entry `{}'", text(&line)));
                    *errs += 1;
                    ms.line += 1;
                    continue;
                };
                if me.mp.is_empty() {
                    funcs::file_error(
                        ms,
                        0,
                        &format!("No current entry for :!{} type", text(name)),
                    );
                    *errs += 1;
                    ms.line += 1;
                    continue;
                }
                if fun(ms, &mut me, &line[2 + name.len()..], len - name.len() - 2) != 0 {
                    *errs += 1;
                }
            }
            _ => loop {
                match parse(ms, &mut me, fname, &line, lineno, action) {
                    0 => break,
                    1 => addentry(&mut me, mset),
                    _ => {
                        *errs += 1;
                        break;
                    }
                }
            },
        }
        ms.line += 1;
    }
    if !me.mp.is_empty() {
        addentry(&mut me, mset);
    }
}

/// `set_text_binary()`: marks an entry as a binary or text test.  C's loop
/// moves on to the next *entry*, whose first line is at level 0, so only the
/// top-level line decides.
fn set_text_binary(me: &mut MagicEntry) {
    if let Some(first) = me.mp.first_mut() {
        let copy = *first;
        set_test_type(first, &copy);
    }
}

/// `set_last_default()`.
fn set_last_default(ms: &mut MagicSet, flat: &[Magic]) {
    let mut i = 0;
    while i < flat.len() {
        if flat[i].cont_level() == 0 && flat[i].mtype() == FILE_DEFAULT {
            i += 1;
            while i < flat.len() && flat[i].cont_level() != 0 {
                i += 1;
            }
            if i != flat.len() {
                ms.line = flat[i].lineno() as usize;
                funcs::magwarn(ms, "level 0 \"default\" did not sort last");
            }
            return;
        }
        i += 1;
    }
}

/// `apprentice_load()`: parses a text magic file, or every regular file
/// in a directory (in name order), into a map.
fn apprentice_load(ms: &mut MagicSet, fname: &[u8], action: i32) -> Option<MagicMap> {
    let mut errs = 0;
    let mut mset: [Vec<MagicEntry>; MAGIC_SETS] = [Vec::new(), Vec::new()];
    ms.flags |= super::MAGIC_CHECK;
    let path = funcs::as_path(fname);
    if std::fs::metadata(path).is_ok_and(|m| m.is_dir()) {
        match std::fs::read_dir(path) {
            Ok(dir) => {
                let mut files: Vec<Vec<u8>> = Vec::new();
                for d in dir.flatten() {
                    use std::os::unix::ffi::OsStrExt;
                    let mut mfn = fname.to_vec();
                    mfn.push(b'/');
                    mfn.extend_from_slice(d.file_name().as_bytes());
                    if std::fs::metadata(funcs::as_path(&mfn)).is_ok_and(|m| m.is_file()) {
                        files.push(mfn);
                    }
                }
                files.sort();
                for f in &files {
                    load_1(ms, action, f, &mut errs, &mut mset);
                }
            }
            Err(e) => {
                ms.warnings.push(crate::Warning::open_failed(fname, &e));
                errs += 1;
            }
        }
    } else {
        load_1(ms, action, fname, &mut errs, &mut mset);
    }
    if errs != 0 {
        return None;
    }
    let mut flat_sets: [Vec<Magic>; MAGIC_SETS] = [Vec::new(), Vec::new()];
    for j in 0..MAGIC_SETS {
        let mut entries = std::mem::take(&mut mset[j]);
        for me in &mut entries {
            if me.mp.first().is_some_and(|m| m.cont_level() == 0) {
                set_text_binary(me);
            }
        }
        let mut keyed: Vec<(usize, MagicEntry)> = entries
            .into_iter()
            .map(|me| (me.mp.first().map_or(0, |m| file_magic_strength(ms, m)), me))
            .collect();
        keyed.sort_by(|(sa, a), (sb, b)| apprentice_sort(*sa, *sb, &a.mp[0], &b.mp[0]));
        let flat: Vec<Magic> = keyed.into_iter().flat_map(|(_, me)| me.mp).collect();
        set_last_default(ms, &flat);
        flat_sets[j] = flat;
    }
    let n0 = flat_sets[0].len();
    let n1 = flat_sets[1].len();
    let [mut all, set1] = flat_sets;
    all.extend(set1);
    Some(MagicMap {
        store: Arc::new(Store::Owned(all)),
        start: [0, n0],
        nmagic: [n0, n1],
    })
}

/// `mkdbname()`: `<fn>.mgc` (or `<fn>.mime.mgc`), for messages; may clear
/// flags, as C does, when the name involves `.mime`.
fn mkdbname(ms: &mut MagicSet, fname: &[u8]) -> Vec<u8> {
    let base = fname.strip_suffix(b".mgc").unwrap_or(fname);
    if ms.flags & super::MAGIC_MIME != 0 {
        let mut buf = base.to_vec();
        buf.extend_from_slice(b".mime.mgc");
        if std::fs::File::open(funcs::as_path(&buf)).is_ok() {
            ms.flags &= super::MAGIC_MIME_TYPE;
            return buf;
        }
    }
    let mut buf = base.to_vec();
    buf.extend_from_slice(b".mgc");
    if fname.windows(5).any(|w| w == b".mime") {
        ms.flags &= super::MAGIC_MIME_TYPE;
    }
    buf
}

/// `bs1()`: byte-swaps one entry of a foreign-endian database.
fn bs1(m: &mut Magic) {
    m.set_flag(m.flag().swap_bytes());
    m.set_offset(m.offset().swap_bytes());
    m.set_in_offset(m.in_offset().swap_bytes());
    m.set_lineno(m.lineno().swap_bytes());
    if is_libmagic_string(m.mtype()) {
        m.set_str_range(m.str_range().swap_bytes());
        m.set_str_flags(m.str_flags().swap_bytes());
    } else {
        m.set_value_q(m.value_q().swap_bytes());
        m.set_num_mask(m.num_mask().swap_bytes());
    }
}

fn word(b: &[u8], i: usize) -> u32 {
    let mut w = [0u8; 4];
    w.copy_from_slice(&b[i * 4..i * 4 + 4]);
    u32::from_ne_bytes(w)
}

/// `apprentice_map()`: a compiled database: PHP's built-in one for `None`,
/// else the file `fname`.
fn apprentice_map(ms: &mut MagicSet, fname: Option<&[u8]>) -> Option<MagicMap> {
    let (bytes, dbname): (std::borrow::Cow<'static, [u8]>, Vec<u8>) = match fname {
        None => (std::borrow::Cow::Borrowed(PHP_MAGIC_DATABASE), Vec::new()),
        Some(f) => {
            let dbname = mkdbname(ms, f);
            let mut file = match std::fs::File::open(funcs::as_path(f)) {
                Ok(file) => file,
                Err(e) => {
                    ms.warnings.push(crate::Warning::open_failed(f, &e));
                    return None;
                }
            };
            let size = match file.metadata() {
                Ok(md) => md.len(),
                Err(e) => {
                    let errno = e.raw_os_error().unwrap_or(0);
                    funcs::file_error(ms, errno, &format!("cannot stat `{}'", text(&dbname)));
                    return None;
                }
            };
            if size < 8 || size > i64::MAX as u64 {
                let which = if size < 8 { "small" } else { "large" };
                funcs::file_error(ms, 0, &format!("file `{}' is too {which}", text(&dbname)));
                return None;
            }
            let Ok(len) = usize::try_from(size) else {
                return None;
            };
            let mut buf = vec![0u8; len];
            if let Err(e) = std::io::Read::read_exact(&mut file, &mut buf) {
                let errno = e.raw_os_error().unwrap_or(0);
                if errno == 21 {
                    // PHP's plain-files wrapper reports the failed read.
                    ms.warnings.push(crate::Warning::notice(format!(
                        "Read of 8192 bytes failed with errno=21 {}",
                        crate::strerror(&e)
                    )));
                }
                funcs::file_error(ms, errno, "error reading");
                return None;
            }
            let entries = len / MAGICSIZE;
            if entries < MAGIC_SETS {
                funcs::file_error(
                    ms,
                    0,
                    &format!("Too few magic entries {entries} in `{}'", text(&dbname)),
                );
                return None;
            }
            if entries * MAGICSIZE != len {
                funcs::file_error(
                    ms,
                    0,
                    &format!(
                        "Size of `{}' {len} is not a multiple of {MAGICSIZE}",
                        text(&dbname)
                    ),
                );
                return None;
            }
            (std::borrow::Cow::Owned(buf), dbname)
        }
    };
    let entries = bytes.len() / MAGICSIZE;
    let w0 = word(&bytes, 0);
    let needsbyteswap = if w0 == MAGICNO {
        false
    } else if w0.swap_bytes() == MAGICNO {
        true
    } else {
        funcs::file_error(ms, 0, &format!("bad magic in `{}'", text(&dbname)));
        return None;
    };
    let fix = |v: u32| if needsbyteswap { v.swap_bytes() } else { v };
    let version = fix(word(&bytes, 1));
    if version != VERSIONNO {
        funcs::file_error(
            ms,
            0,
            &format!(
                "File {MAGIC_VERSION} supports only version {VERSIONNO} magic files. `{}' is version {version}",
                text(&dbname)
            ),
        );
        return None;
    }
    let mut start = [0usize; MAGIC_SETS];
    let mut nmagic = [0usize; MAGIC_SETS];
    let mut nentries = 0usize;
    start[0] = 1;
    for i in 0..MAGIC_SETS {
        nmagic[i] = fix(word(&bytes, i + 2)) as usize;
        if nmagic[i] > entries {
            funcs::file_error(
                ms,
                0,
                &format!("nmagic[{i}] too large in `{}'", text(&dbname)),
            );
            return None;
        }
        if i != MAGIC_SETS - 1 {
            start[i + 1] = start[i] + nmagic[i];
        }
        nentries += nmagic[i];
    }
    if fname.is_some() && entries != nentries + 1 {
        funcs::file_error(
            ms,
            0,
            &format!(
                "Inconsistent entries in `{}' {entries} != {}",
                text(&dbname),
                nentries + 1
            ),
        );
        return None;
    }
    if start[MAGIC_SETS - 1] + nmagic[MAGIC_SETS - 1] > entries {
        funcs::file_error(ms, 0, &format!("nmagic too large in `{}'", text(&dbname)));
        return None;
    }
    let store = match bytes {
        std::borrow::Cow::Borrowed(b) if !needsbyteswap => {
            Store::Static(b.as_chunks::<MAGICSIZE>().0)
        }
        b => {
            let mut v: Vec<Magic> = b.as_chunks::<MAGICSIZE>().0.to_vec();
            if needsbyteswap {
                for m in &mut v[1..] {
                    bs1(m);
                }
            }
            Store::Owned(v)
        }
    };
    Some(MagicMap {
        store: Arc::new(store),
        start,
        nmagic,
    })
}

/// `add_mlist()`.
fn add_mlist(ms: &mut MagicSet, map: &MagicMap) {
    for i in 0..MAGIC_SETS {
        if let Some(list) = ms.mlist[i].as_mut() {
            list.push(Mlist {
                store: Arc::clone(&map.store),
                start: map.start[i],
                nmagic: map.nmagic[i],
            });
        }
    }
}

/// `apprentice_1()`: one file or directory of the path list.
fn apprentice_1(ms: &mut MagicSet, fname: Option<&[u8]>, action: i32) -> i32 {
    let map = if let Some(map) = apprentice_map(ms, fname) {
        map
    } else {
        let f = fname.unwrap_or_default();
        if ms.flags & super::MAGIC_CHECK != 0 {
            funcs::magwarn(ms, format!("using regular magic file `{}'", text(f)));
        }
        match apprentice_load(ms, f, action) {
            Some(map) => map,
            None => return -1,
        }
    };
    add_mlist(ms, &map);
    0
}

/// `FILE_LOAD`.
pub(crate) const FILE_LOAD: i32 = 0;
/// `FILE_COMPILE`.
pub(crate) const FILE_COMPILE: i32 = 2;

/// `file_apprentice()`: loads the `:`-separated list `fname` (PHP's
/// built-in database for `None`; `$MAGIC` is consulted first).
pub(crate) fn file_apprentice(ms: &mut MagicSet, fname: Option<&[u8]>, action: i32) -> i32 {
    funcs::file_reset(ms, false);
    for l in &mut ms.mlist {
        *l = Some(Vec::new());
    }
    let env;
    let fname = if let Some(f) = fname {
        Some(f)
    } else {
        env = std::env::var_os("MAGIC");
        env.as_ref().map(|e| {
            use std::os::unix::ffi::OsStrExt;
            e.as_bytes()
        })
    };
    let Some(list) = fname else {
        return apprentice_1(ms, None, action);
    };
    let list = cstr(list).to_vec();
    let mut errs = -1;
    for f in list.split(|&c| c == b':') {
        if f.is_empty() {
            break;
        }
        let fileerr = apprentice_1(ms, Some(f), action);
        errs = errs.max(fileerr);
    }
    if errs == -1 {
        ms.mlist = [None, None];
        funcs::file_error(ms, 0, "could not find any valid magic files!");
        return -1;
    }
    0
}

/// `file_pstring_length_size()`.
pub(crate) fn file_pstring_length_size(ms: &mut MagicSet, m: &Magic) -> usize {
    match m.str_flags() & PSTRING_LEN {
        PSTRING_1_LE => 1,
        PSTRING_2_LE | PSTRING_2_BE => 2,
        PSTRING_4_LE | PSTRING_4_BE => 4,
        v => {
            funcs::file_error(
                ms,
                0,
                &format!("corrupt magic file (bad pascal string length {v})"),
            );
            FILE_BADSIZE
        }
    }
}

/// `file_pstring_get_length()`.
pub(crate) fn file_pstring_get_length(ms: &mut MagicSet, m: &Magic, s: &[u8]) -> usize {
    let b = |i: usize| usize::from(s.get(i).copied().unwrap_or(0));
    let mut len = match m.str_flags() & PSTRING_LEN {
        PSTRING_1_LE => b(0),
        PSTRING_2_LE => (b(1) << 8) | b(0),
        PSTRING_2_BE => (b(0) << 8) | b(1),
        PSTRING_4_LE => (b(3) << 24) | (b(2) << 16) | (b(1) << 8) | b(0),
        PSTRING_4_BE => (b(0) << 24) | (b(1) << 16) | (b(2) << 8) | b(3),
        v => {
            funcs::file_error(
                ms,
                0,
                &format!("corrupt magic file (bad pascal string length {v})"),
            );
            return FILE_BADSIZE;
        }
    };
    if m.str_flags() & PSTRING_LENGTH_INCLUDES_ITSELF != 0 {
        let l = file_pstring_length_size(ms, m);
        if l == FILE_BADSIZE {
            return l;
        }
        len = len.wrapping_sub(l);
    }
    len
}

/// `file_magicfind()`: the `name` entry called `name` and its
/// continuations, from set 1.
pub(crate) fn file_magicfind(ms: &MagicSet, name: &[u8]) -> Option<Mlist> {
    for ml in ms.mlist[1].as_ref()? {
        let ma = ml.magic();
        for (i, m) in ma.iter().enumerate() {
            if m.mtype() != FILE_NAME || m.value_s() != name {
                continue;
            }
            let mut j = i + 1;
            while j < ma.len() && ma[j].cont_level() != 0 {
                j += 1;
            }
            return Some(Mlist {
                store: Arc::clone(&ml.store),
                start: ml.start + i,
                nmagic: j - i,
            });
        }
    }
    None
}

/// `file_ms_alloc()`.
pub(crate) fn file_ms_alloc(flags: i32) -> Option<MagicSet> {
    let mut ms = MagicSet {
        mlist: [None, None],
        c: vec![LevelInfo::default(); 10],
        obuf: None,
        pbuf: None,
        offset: 0,
        eoffset: 0,
        error: -1,
        flags: 0,
        event_flags: 0,
        file: b"unknown".to_vec(),
        line: 0,
        mode: 0,
        magwarn: 0,
        search_s: None,
        search_s_len: 0,
        search_offset: 0,
        search_rm_len: 0,
        ms_value: [0; MAXSTRING],
        indir_max: FILE_INDIR_MAX,
        name_max: FILE_NAME_MAX,
        regex_max: FILE_REGEX_MAX,
        magwarn_max: FILE_MAGWARN_MAX,
        bytes_max: FILE_BYTES_MAX,
        encoding_max: FILE_ENCODING_MAX,
        warnings: Vec::new(),
    };
    if super::magic_setflags(&mut ms, flags) == -1 {
        return None;
    }
    Some(ms)
}
