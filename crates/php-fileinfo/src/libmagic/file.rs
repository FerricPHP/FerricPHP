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
// Derived from php-src ext/fileinfo/libmagic/file.h (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `file.h`: the magic entry (`struct magic`), kept as its exact 432-byte C
//! layout so a compiled database (PHP's built-in one included) is used in
//! place, with typed accessors over the bytes; the type, flag and modifier
//! constants; and `struct magic_set`.

use std::sync::Arc;

use crate::Warning;

/// `FILE_MAGICSIZE`: `sizeof(struct magic)`.
pub(crate) const MAGICSIZE: usize = 432;
/// One `struct magic`, in the C layout (native byte order).
pub(crate) type Magic = [u8; MAGICSIZE];

/// `MAGICNO`.
pub(crate) const MAGICNO: u32 = 0xF11E_041C;
/// `VERSIONNO`.
pub(crate) const VERSIONNO: u32 = 21;
/// `MAGIC_VERSION` (`magic.h`).
pub(crate) const MAGIC_VERSION: i32 = 548;
/// `MAXDESC`.
pub(crate) const MAXDESC: usize = 64;
/// `MAXMIME`.
pub(crate) const MAXMIME: usize = 80;
/// `MAXEXT`.
pub(crate) const MAXEXT: usize = 120;
/// `MAXstring`.
pub(crate) const MAXSTRING: usize = 128;
/// `MAGIC_SETS`.
pub(crate) const MAGIC_SETS: usize = 2;
/// `FILE_BADSIZE`.
pub(crate) const FILE_BADSIZE: usize = usize::MAX;
/// `FILE_GUID_SIZE`: `sizeof("XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX")`.
pub(crate) const FILE_GUID_SIZE: usize = 37;

// `struct magic` flag bits.
pub(crate) const INDIR: u16 = 0x01;
pub(crate) const OFFADD: u16 = 0x02;
pub(crate) const INDIROFFADD: u16 = 0x04;
pub(crate) const UNSIGNED: u16 = 0x08;
pub(crate) const NOSPACE: u16 = 0x10;
pub(crate) const BINTEST: u16 = 0x20;
pub(crate) const TEXTTEST: u16 = 0x40;
pub(crate) const OFFNEGATIVE: u16 = 0x80;
pub(crate) const OFFPOSITIVE: u16 = 0x100;

// Comparison types.
pub(crate) const FILE_INVALID: u8 = 0;
pub(crate) const FILE_BYTE: u8 = 1;
pub(crate) const FILE_SHORT: u8 = 2;
pub(crate) const FILE_DEFAULT: u8 = 3;
pub(crate) const FILE_LONG: u8 = 4;
pub(crate) const FILE_STRING: u8 = 5;
pub(crate) const FILE_DATE: u8 = 6;
pub(crate) const FILE_BESHORT: u8 = 7;
pub(crate) const FILE_BELONG: u8 = 8;
pub(crate) const FILE_BEDATE: u8 = 9;
pub(crate) const FILE_LESHORT: u8 = 10;
pub(crate) const FILE_LELONG: u8 = 11;
pub(crate) const FILE_LEDATE: u8 = 12;
pub(crate) const FILE_PSTRING: u8 = 13;
pub(crate) const FILE_LDATE: u8 = 14;
pub(crate) const FILE_BELDATE: u8 = 15;
pub(crate) const FILE_LELDATE: u8 = 16;
pub(crate) const FILE_REGEX: u8 = 17;
pub(crate) const FILE_BESTRING16: u8 = 18;
pub(crate) const FILE_LESTRING16: u8 = 19;
pub(crate) const FILE_SEARCH: u8 = 20;
pub(crate) const FILE_MEDATE: u8 = 21;
pub(crate) const FILE_MELDATE: u8 = 22;
pub(crate) const FILE_MELONG: u8 = 23;
pub(crate) const FILE_QUAD: u8 = 24;
pub(crate) const FILE_LEQUAD: u8 = 25;
pub(crate) const FILE_BEQUAD: u8 = 26;
pub(crate) const FILE_QDATE: u8 = 27;
pub(crate) const FILE_LEQDATE: u8 = 28;
pub(crate) const FILE_BEQDATE: u8 = 29;
pub(crate) const FILE_QLDATE: u8 = 30;
pub(crate) const FILE_LEQLDATE: u8 = 31;
pub(crate) const FILE_BEQLDATE: u8 = 32;
pub(crate) const FILE_FLOAT: u8 = 33;
pub(crate) const FILE_BEFLOAT: u8 = 34;
pub(crate) const FILE_LEFLOAT: u8 = 35;
pub(crate) const FILE_DOUBLE: u8 = 36;
pub(crate) const FILE_BEDOUBLE: u8 = 37;
pub(crate) const FILE_LEDOUBLE: u8 = 38;
pub(crate) const FILE_BEID3: u8 = 39;
pub(crate) const FILE_LEID3: u8 = 40;
pub(crate) const FILE_INDIRECT: u8 = 41;
pub(crate) const FILE_QWDATE: u8 = 42;
pub(crate) const FILE_LEQWDATE: u8 = 43;
pub(crate) const FILE_BEQWDATE: u8 = 44;
pub(crate) const FILE_NAME: u8 = 45;
pub(crate) const FILE_USE: u8 = 46;
pub(crate) const FILE_CLEAR: u8 = 47;
pub(crate) const FILE_DER: u8 = 48;
pub(crate) const FILE_GUID: u8 = 49;
pub(crate) const FILE_LEGUID: u8 = 50;
pub(crate) const FILE_BEGUID: u8 = 51;
pub(crate) const FILE_OFFSET: u8 = 52;
pub(crate) const FILE_BEVARINT: u8 = 53;
pub(crate) const FILE_LEVARINT: u8 = 54;
pub(crate) const FILE_MSDOSDATE: u8 = 55;
pub(crate) const FILE_LEMSDOSDATE: u8 = 56;
pub(crate) const FILE_BEMSDOSDATE: u8 = 57;
pub(crate) const FILE_MSDOSTIME: u8 = 58;
pub(crate) const FILE_LEMSDOSTIME: u8 = 59;
pub(crate) const FILE_BEMSDOSTIME: u8 = 60;
pub(crate) const FILE_OCTAL: u8 = 61;
pub(crate) const FILE_NAMES_SIZE: usize = 62;

/// `IS_LIBMAGIC_STRING()`.
pub(crate) fn is_libmagic_string(t: u8) -> bool {
    matches!(
        t,
        FILE_STRING
            | FILE_PSTRING
            | FILE_BESTRING16
            | FILE_LESTRING16
            | FILE_REGEX
            | FILE_SEARCH
            | FILE_INDIRECT
            | FILE_NAME
            | FILE_USE
            | FILE_OCTAL
    )
}

// Description format classes.
pub(crate) const FILE_FMT_NONE: u8 = 0;
pub(crate) const FILE_FMT_NUM: u8 = 1;
pub(crate) const FILE_FMT_STR: u8 = 2;
pub(crate) const FILE_FMT_QUAD: u8 = 3;
pub(crate) const FILE_FMT_FLOAT: u8 = 4;
pub(crate) const FILE_FMT_DOUBLE: u8 = 5;

// Strength factor operators.
pub(crate) const FILE_FACTOR_OP_PLUS: u8 = b'+';
pub(crate) const FILE_FACTOR_OP_MINUS: u8 = b'-';
pub(crate) const FILE_FACTOR_OP_TIMES: u8 = b'*';
pub(crate) const FILE_FACTOR_OP_DIV: u8 = b'/';
pub(crate) const FILE_FACTOR_OP_NONE: u8 = 0;

// Mask / indirection operators.
pub(crate) const FILE_OPAND: u8 = 0;
pub(crate) const FILE_OPOR: u8 = 1;
pub(crate) const FILE_OPXOR: u8 = 2;
pub(crate) const FILE_OPADD: u8 = 3;
pub(crate) const FILE_OPMINUS: u8 = 4;
pub(crate) const FILE_OPMULTIPLY: u8 = 5;
pub(crate) const FILE_OPDIVIDE: u8 = 6;
pub(crate) const FILE_OPMODULO: u8 = 7;
pub(crate) const FILE_OPS_MASK: u8 = 0x07;
pub(crate) const FILE_OPSIGNED: u8 = 0x20;
pub(crate) const FILE_OPINVERSE: u8 = 0x40;
pub(crate) const FILE_OPINDIRECT: u8 = 0x80;

// String modifier flags (`str_flags`).
pub(crate) const STRING_COMPACT_WHITESPACE: u32 = 1 << 0;
pub(crate) const STRING_COMPACT_OPTIONAL_WHITESPACE: u32 = 1 << 1;
pub(crate) const STRING_IGNORE_LOWERCASE: u32 = 1 << 2;
pub(crate) const STRING_IGNORE_UPPERCASE: u32 = 1 << 3;
pub(crate) const REGEX_OFFSET_START: u32 = 1 << 4;
pub(crate) const STRING_TEXTTEST: u32 = 1 << 5;
pub(crate) const STRING_BINTEST: u32 = 1 << 6;
pub(crate) const PSTRING_1_LE: u32 = 1 << 7;
pub(crate) const PSTRING_2_BE: u32 = 1 << 8;
pub(crate) const PSTRING_2_LE: u32 = 1 << 9;
pub(crate) const PSTRING_4_BE: u32 = 1 << 10;
pub(crate) const PSTRING_4_LE: u32 = 1 << 11;
pub(crate) const REGEX_LINE_COUNT: u32 = 1 << 11;
pub(crate) const PSTRING_LEN: u32 =
    PSTRING_1_LE | PSTRING_2_LE | PSTRING_2_BE | PSTRING_4_LE | PSTRING_4_BE;
pub(crate) const PSTRING_LENGTH_INCLUDES_ITSELF: u32 = 1 << 12;
pub(crate) const STRING_TRIM: u32 = 1 << 13;
pub(crate) const STRING_FULL_WORD: u32 = 1 << 14;
pub(crate) const STRING_IGNORE_CASE: u32 = STRING_IGNORE_LOWERCASE | STRING_IGNORE_UPPERCASE;
pub(crate) const STRING_DEFAULT_RANGE: u32 = 100;
pub(crate) const INDIRECT_RELATIVE: u32 = 1 << 0;

// Byte offsets of the `struct magic` fields.
const O_FLAG: usize = 0;
const O_CONT_LEVEL: usize = 2;
const O_FACTOR: usize = 3;
const O_RELN: usize = 4;
const O_VALLEN: usize = 5;
const O_TYPE: usize = 6;
const O_IN_TYPE: usize = 7;
const O_IN_OP: usize = 8;
const O_MASK_OP: usize = 9;
const O_FACTOR_OP: usize = 11;
const O_OFFSET: usize = 12;
const O_IN_OFFSET: usize = 16;
const O_LINENO: usize = 20;
const O_U: usize = 24;
pub(crate) const O_VALUE: usize = 32;
pub(crate) const O_DESC: usize = 160;
pub(crate) const O_MIMETYPE: usize = 224;
pub(crate) const O_APPLE: usize = 304;
pub(crate) const O_EXT: usize = 312;

/// The bytes of a NUL-terminated C string held in `b`.
pub(crate) fn cstr(b: &[u8]) -> &[u8] {
    b.iter().position(|&c| c == 0).map_or(b, |n| &b[..n])
}

macro_rules! field_u8 {
    ($get:ident, $set:ident, $off:expr) => {
        fn $get(&self) -> u8 {
            self.bytes()[$off]
        }
        fn $set(&mut self, v: u8) {
            self.bytes_mut()[$off] = v;
        }
    };
}

macro_rules! field_n {
    ($get:ident, $set:ident, $off:expr, $ty:ty, $n:expr) => {
        fn $get(&self) -> $ty {
            let mut w = [0u8; $n];
            w.copy_from_slice(&self.bytes()[$off..$off + $n]);
            <$ty>::from_ne_bytes(w)
        }
        fn $set(&mut self, v: $ty) {
            self.bytes_mut()[$off..$off + $n].copy_from_slice(&v.to_ne_bytes());
        }
    };
}

/// Typed access to the fields of a [`Magic`].
pub(crate) trait MagicExt {
    fn bytes(&self) -> &Magic;
    fn bytes_mut(&mut self) -> &mut Magic;

    field_n!(flag, set_flag, O_FLAG, u16, 2);
    field_u8!(cont_level, set_cont_level, O_CONT_LEVEL);
    field_u8!(factor, set_factor, O_FACTOR);
    field_u8!(reln, set_reln, O_RELN);
    field_u8!(vallen, set_vallen, O_VALLEN);
    field_u8!(mtype, set_mtype, O_TYPE);
    field_u8!(in_type, set_in_type, O_IN_TYPE);
    field_u8!(in_op, set_in_op, O_IN_OP);
    field_u8!(mask_op, set_mask_op, O_MASK_OP);
    field_u8!(factor_op, set_factor_op, O_FACTOR_OP);
    field_n!(offset, set_offset, O_OFFSET, i32, 4);
    field_n!(in_offset, set_in_offset, O_IN_OFFSET, i32, 4);
    field_n!(lineno, set_lineno, O_LINENO, u32, 4);
    field_n!(num_mask, set_num_mask, O_U, u64, 8);
    field_n!(str_range, set_str_range, O_U, u32, 4);
    field_n!(str_flags, set_str_flags, O_U + 4, u32, 4);
    field_n!(value_q, set_value_q, O_VALUE, u64, 8);
    field_n!(value_f, set_value_f, O_VALUE, f32, 4);
    field_n!(value_d, set_value_d, O_VALUE, f64, 8);

    /// `value` (`union VALUETYPE`) as bytes.
    fn value(&self) -> &[u8] {
        &self.bytes()[O_VALUE..O_VALUE + MAXSTRING]
    }
    fn value_mut(&mut self) -> &mut [u8] {
        &mut self.bytes_mut()[O_VALUE..O_VALUE + MAXSTRING]
    }
    /// `value.s` as a C string.
    fn value_s(&self) -> &[u8] {
        cstr(self.value())
    }
    /// `desc` as a C string.
    fn desc(&self) -> &[u8] {
        cstr(&self.bytes()[O_DESC..O_DESC + MAXDESC])
    }
    fn desc_mut(&mut self) -> &mut [u8] {
        &mut self.bytes_mut()[O_DESC..O_DESC + MAXDESC]
    }
    /// `mimetype` as a C string.
    fn mimetype(&self) -> &[u8] {
        cstr(&self.bytes()[O_MIMETYPE..O_MIMETYPE + MAXMIME])
    }
    /// `apple` (8 bytes, not necessarily NUL-terminated).
    fn apple(&self) -> &[u8] {
        &self.bytes()[O_APPLE..O_APPLE + 8]
    }
    /// `ext` as a C string.
    fn ext(&self) -> &[u8] {
        cstr(&self.bytes()[O_EXT..O_EXT + MAXEXT])
    }
}

impl MagicExt for Magic {
    fn bytes(&self) -> &Magic {
        self
    }
    fn bytes_mut(&mut self) -> &mut Magic {
        self
    }
}

/// Where a list of entries lives: PHP's built-in database (used in place)
/// or entries loaded at run time.
#[derive(Debug)]
pub(crate) enum Store {
    Static(&'static [Magic]),
    Owned(Vec<Magic>),
}

impl Store {
    pub(crate) fn all(&self) -> &[Magic] {
        match self {
            Store::Static(s) => s,
            Store::Owned(v) => v,
        }
    }
}

/// One element of `struct mlist`: a run of entries from one database.
#[derive(Debug, Clone)]
pub(crate) struct Mlist {
    pub(crate) store: Arc<Store>,
    pub(crate) start: usize,
    pub(crate) nmagic: usize,
}

impl Mlist {
    /// `ml->magic[0 .. ml->nmagic]`.
    pub(crate) fn magic(&self) -> &[Magic] {
        &self.store.all()[self.start..self.start + self.nmagic]
    }
}

/// `struct level_info` (built without `ENABLE_CONDITIONALS`).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct LevelInfo {
    pub(crate) off: i32,
    pub(crate) got_match: i32,
}

/// `EVENT_HAD_ERR`.
pub(crate) const EVENT_HAD_ERR: i32 = 0x01;

// Limits (`file.h`).
pub(crate) const FILE_BYTES_MAX: usize = 7 * 1024 * 1024;
pub(crate) const FILE_INDIR_MAX: u16 = 50;
pub(crate) const FILE_NAME_MAX: u16 = 150;
pub(crate) const FILE_REGEX_MAX: u16 = 8192;
pub(crate) const FILE_ENCODING_MAX: usize = 64 * 1024;
pub(crate) const FILE_MAGWARN_MAX: u16 = 64;

/// `struct magic_set`.
#[derive(Debug)]
pub struct MagicSet {
    /// `mlist[]`; `None` is C's `NULL` (nothing loaded).
    pub(crate) mlist: [Option<Vec<Mlist>>; MAGIC_SETS],
    /// `c.li` (its length is `c.len`).
    pub(crate) c: Vec<LevelInfo>,
    /// `o.buf` (`None` is `NULL`).
    pub(crate) obuf: Option<Vec<u8>>,
    /// `o.pbuf`.
    pub(crate) pbuf: Option<Vec<u8>>,
    pub(crate) offset: u32,
    pub(crate) eoffset: u32,
    pub(crate) error: i32,
    pub(crate) flags: i32,
    pub(crate) event_flags: i32,
    pub(crate) file: Vec<u8>,
    pub(crate) line: usize,
    pub(crate) mode: u32,
    pub(crate) magwarn: u16,
    /// `search.s` as an offset into the buffer being examined (`None` is
    /// `NULL`).
    pub(crate) search_s: Option<usize>,
    pub(crate) search_s_len: usize,
    pub(crate) search_offset: usize,
    pub(crate) search_rm_len: usize,
    /// `ms_value` (`union VALUETYPE`).
    pub(crate) ms_value: [u8; MAXSTRING],
    pub(crate) indir_max: u16,
    pub(crate) name_max: u16,
    pub(crate) regex_max: u16,
    pub(crate) magwarn_max: u16,
    pub(crate) bytes_max: usize,
    pub(crate) encoding_max: usize,
    /// `E_WARNING`s raised (`php_error_docref()`), in order, for the caller
    /// to emit.
    pub(crate) warnings: Vec<Warning>,
}

impl MagicSet {
    /// `ms_value.q`.
    pub(crate) fn ms_q(&self) -> u64 {
        let mut w = [0u8; 8];
        w.copy_from_slice(&self.ms_value[..8]);
        u64::from_ne_bytes(w)
    }
    pub(crate) fn set_ms_q(&mut self, v: u64) {
        self.ms_value[..8].copy_from_slice(&v.to_ne_bytes());
    }
    /// The warnings raised so far, taken.
    pub(crate) fn take_warnings(&mut self) -> Vec<Warning> {
        std::mem::take(&mut self.warnings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_offsets() {
        let mut m: Magic = [0; MAGICSIZE];
        m.set_flag(0x1234);
        m.set_offset(-2);
        m.set_str_range(7);
        m.set_str_flags(9);
        assert_eq!(m.flag(), 0x1234);
        assert_eq!(m.offset(), -2);
        assert_eq!(m.num_mask(), 7 | (9 << 32));
        m.desc_mut()[..3].copy_from_slice(b"abc");
        assert_eq!(m.desc(), b"abc");
        assert_eq!(O_EXT + MAXEXT, MAGICSIZE);
    }
}
