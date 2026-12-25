// Derived from Oniguruma 6.9.9 src/euc_jp.c, src/sjis.c, src/big5.c,
// src/euc_kr.c and src/euc_tw.c, the property-name lookups euc_jp_prop.c and
// sjis_prop.c (gperf output), the multibyte helpers of src/regenc.c and
// onig_is_in_code_range of src/regcomp.c.
//   Copyright (c) 2002-2020  K.Kosako (regcomp.c: 2002-2023)
//   All rights reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause
//! Oniguruma's multibyte encodings that carry no Unicode data, EUC-JP,
//! `Shift_JIS`, Big5, EUC-KR, EUC-CN and EUC-TW, as Rust `OnigEncodingType`
//! statics (`mbctype` 0 and 6 to 10 of [`crate::mbregex::ENC_NAME_MAP`]).
//!
//! Each is a byte-length table (`onig_enc_mb_tables.rs`, dumped by
//! `gen/gen_onig_enc_mb.c`; EUC-CN uses EUC-KR's, as in C), the trail-byte
//! table of `Shift_JIS` and Big5, and the code each C file has for code
//! lengths, validity and finding a character's first byte.  Case folding is
//! ASCII-only in all of them, so they take US-ASCII's callbacks from
//! [`super`].  EUC-JP and `Shift_JIS` also know the property names
//! `Hiragana` and `Katakana` (ctypes 15 and 16), as code ranges.
//!
//! `unsafe`: as in [`super`], every function is called by the engine through
//! a C function pointer, with raw pointers into the pattern or subject.

use std::ffi::{c_int, c_uint};

use super::{
    apply_all_case_fold, get_case_fold_codes_by_str, get_ctype_code_range, is_mbc_newline,
    tables::TABLES, EncodingType, INVALID_CODE_POINT_VALUE, NO_SUPPORT_CONFIG,
};

#[rustfmt::skip]
#[path = "onig_enc_mb_tables.rs"]
pub(super) mod tables;

/// `TABLES` index of US-ASCII.
const ASCII: usize = 16;
/// `ONIGERR_TYPE_BUG`.
const TYPE_BUG: c_int = -6;
/// `ONIGENC_MAX_STD_CTYPE`.
const MAX_STD_CTYPE: c_uint = 14;
/// `ENC_FLAG_ASCII_COMPATIBLE | ENC_FLAG_SKIP_OFFSET_1`.
const FLAG_SKIP_1: c_uint = 1 | (1 << 2);
/// `ENC_FLAG_ASCII_COMPATIBLE | ENC_FLAG_SKIP_OFFSET_1_OR_0`.
const FLAG_SKIP_1_OR_0: c_uint = 1 | (7 << 2);

/// The encodings, as const parameters of the shared callbacks.
const EUCJP: usize = 0;
const SJIS: usize = 1;
const BIG5: usize = 2;
const EUCKR: usize = 3;
const EUCCN: usize = 4;
const EUCTW: usize = 5;

/// `EncLen_*` of encoding `E`.
const fn len_table<const E: usize>() -> &'static [u8; 256] {
    match E {
        EUCJP => &tables::ENC_LEN_EUCJP,
        SJIS => &tables::ENC_LEN_SJIS,
        BIG5 => &tables::ENC_LEN_BIG5,
        EUCKR | EUCCN => &tables::ENC_LEN_EUCKR,
        _ => &tables::ENC_LEN_EUCTW,
    }
}

/// `enclen(enc, p)` for the byte at `p`.
fn enclen<const E: usize>(b: u8) -> usize {
    usize::from(len_table::<E>()[usize::from(b)])
}

/// The common part of the six `OnigEncodingType` initialisers.
const fn common<const E: usize>() -> EncodingType {
    EncodingType {
        mbc_enc_len: mbc_enc_len::<E>,
        name: c"".as_ptr(),
        max_enc_len: 2,
        min_enc_len: 1,
        is_mbc_newline,
        mbc_to_code: mbc_to_code::<E>,
        code_to_mbclen: mb2_code_to_mbclen::<E>,
        code_to_mbc: mb2_code_to_mbc::<E>,
        mbc_case_fold: mbc_case_fold::<E>,
        apply_all_case_fold: apply_all_case_fold::<ASCII>,
        get_case_fold_codes_by_str: get_case_fold_codes_by_str::<ASCII>,
        property_name_to_ctype: super::property_name_to_ctype,
        is_code_ctype: mb_is_code_ctype::<E>,
        get_ctype_code_range,
        left_adjust_char_head: lead_left_adjust_char_head::<E>,
        is_allowed_reverse_match: ascii_is_allowed_reverse_match,
        init: None,
        is_initialized: None,
        is_valid_mbc_string: euckr_is_valid_mbc_string,
        flag: FLAG_SKIP_1_OR_0,
        sb_range: 0,
        index: 0,
        mbc_enc_len_table: Some(len_table::<E>()),
    }
}

/// `OnigEncodingEUC_JP` (`euc_jp.c`).
pub(in crate::onig) static EUC_JP: EncodingType = EncodingType {
    name: c"EUC-JP".as_ptr(),
    max_enc_len: 3,
    code_to_mbclen: eucjp_code_to_mbclen,
    code_to_mbc: eucjp_code_to_mbc,
    property_name_to_ctype: jp_property_name_to_ctype,
    is_code_ctype: jp_is_code_ctype::<EUCJP>,
    get_ctype_code_range: jp_get_ctype_code_range::<EUCJP>,
    is_allowed_reverse_match: eucjp_is_allowed_reverse_match,
    is_valid_mbc_string: eucjp_is_valid_mbc_string,
    ..common::<EUCJP>()
};

/// `OnigEncodingSJIS` (`sjis.c`).
pub(in crate::onig) static SHIFT_JIS: EncodingType = EncodingType {
    name: c"Shift_JIS".as_ptr(),
    code_to_mbclen: sjis_code_to_mbclen,
    code_to_mbc: sjis_code_to_mbc,
    property_name_to_ctype: jp_property_name_to_ctype,
    is_code_ctype: jp_is_code_ctype::<SJIS>,
    get_ctype_code_range: jp_get_ctype_code_range::<SJIS>,
    left_adjust_char_head: trail_left_adjust_char_head::<SJIS>,
    is_allowed_reverse_match: trail_is_allowed_reverse_match::<SJIS>,
    is_valid_mbc_string: sjis_is_valid_mbc_string,
    ..common::<SJIS>()
};

/// `OnigEncodingBIG5` (`big5.c`).
pub(in crate::onig) static BIG5_ENC: EncodingType = EncodingType {
    name: c"Big5".as_ptr(),
    left_adjust_char_head: trail_left_adjust_char_head::<BIG5>,
    is_allowed_reverse_match: trail_is_allowed_reverse_match::<BIG5>,
    is_valid_mbc_string: big5_is_valid_mbc_string,
    flag: FLAG_SKIP_1,
    ..common::<BIG5>()
};

/// `OnigEncodingEUC_KR` (`euc_kr.c`).
pub(in crate::onig) static EUC_KR: EncodingType = EncodingType {
    name: c"EUC-KR".as_ptr(),
    ..common::<EUCKR>()
};

/// `OnigEncodingEUC_CN` (`euc_kr.c`: EUC-KR under another name).
pub(in crate::onig) static EUC_CN: EncodingType = EncodingType {
    name: c"EUC-CN".as_ptr(),
    ..common::<EUCCN>()
};

/// `OnigEncodingEUC_TW` (`euc_tw.c`).
pub(in crate::onig) static EUC_TW: EncodingType = EncodingType {
    name: c"EUC-TW".as_ptr(),
    max_enc_len: 4,
    code_to_mbclen: euctw_code_to_mbclen,
    code_to_mbc: euctw_code_to_mbc,
    is_valid_mbc_string: euctw_is_valid_mbc_string,
    flag: FLAG_SKIP_1,
    ..common::<EUCTW>()
};

/// Each file's `mbc_enc_len`.
unsafe extern "C" fn mbc_enc_len<const E: usize>(p: *const u8) -> c_int {
    // SAFETY: the engine passes a pointer to a byte of the subject or
    // pattern.
    c_int::from(len_table::<E>()[usize::from(unsafe { *p })])
}

/// `onigenc_mbn_mbc_to_code` (`euc_jp.c` and `sjis.c` repeat it): the
/// character's bytes, big-endian, as far as `end`.
unsafe extern "C" fn mbc_to_code<const E: usize>(p: *const u8, end: *const u8) -> u32 {
    // SAFETY: the engine passes `p < end`; later bytes are read only before
    // `end`.
    unsafe {
        let len = enclen::<E>(*p);
        let mut n = u32::from(*p);
        for i in 1..len {
            if p.addr() + i >= end.addr() {
                break;
            }
            n = (n << 8) + u32::from(*p.add(i));
        }
        n
    }
}

/// `onigenc_mbn_mbc_case_fold`: ASCII letters fold, every other character
/// is copied whole (`len` bytes from `p`, as C reads them, whatever `end`).
unsafe extern "C" fn mbc_case_fold<const E: usize>(
    _flag: c_uint,
    pp: *mut *const u8,
    _end: *const u8,
    lower: *mut u8,
) -> c_int {
    // SAFETY: the engine passes `*pp` at a character of the subject or
    // pattern, and a buffer of `ONIGENC_MBC_CASE_FOLD_MAXLEN` (18) bytes.
    unsafe {
        let p = *pp;
        let c = *p;
        if c < 0x80 {
            lower.write(TABLES[ASCII].lower[usize::from(c)]);
            *pp = p.add(1);
            return 1;
        }
        let len = enclen::<E>(c);
        std::ptr::copy_nonoverlapping(p, lower, len);
        *pp = p.add(len);
        c_int::try_from(len).unwrap_or(1)
    }
}

/// `euckr_code_to_mbclen` / `big5_code_to_mbclen`.
unsafe extern "C" fn mb2_code_to_mbclen<const E: usize>(code: u32) -> c_int {
    let t = len_table::<E>();
    let [_, _, b1, b0] = code.to_be_bytes().map(usize::from);
    if code & !0xffff != 0 {
        return INVALID_CODE_POINT_VALUE;
    }
    if code & 0xff00 != 0 {
        if t[b1] == 2 {
            return 2;
        }
    } else if t[b0] == 1 {
        return 1;
    }
    INVALID_CODE_POINT_VALUE
}

/// `euctw_code_to_mbclen`.
unsafe extern "C" fn euctw_code_to_mbclen(code: u32) -> c_int {
    let t = &tables::ENC_LEN_EUCTW;
    let [b3, _, b1, b0] = code.to_be_bytes().map(usize::from);
    if code & 0xff00_0000 != 0 {
        if t[b3] == 4 {
            return 4;
        }
    } else if code & 0xff_0000 != 0 {
        return INVALID_CODE_POINT_VALUE;
    } else if code & 0xff00 != 0 {
        if t[b1] == 2 {
            return 2;
        }
    } else if t[b0] == 1 {
        return 1;
    }
    INVALID_CODE_POINT_VALUE
}

/// `euc_jp.c`'s `code_to_mbclen`.
unsafe extern "C" fn eucjp_code_to_mbclen(code: u32) -> c_int {
    let t = &tables::ENC_LEN_EUCJP;
    let [_, b2, b1, b0] = code.to_be_bytes().map(usize::from);
    if code < 0x80 {
        return 1;
    } else if code & 0xff_0000 != 0 {
        if t[b2] == 3 {
            return 3;
        }
    } else if code & 0xff00 != 0 {
        if t[b1] == 2 {
            return 2;
        }
    } else if code < 256 && t[b0] == 1 {
        return 1;
    }
    INVALID_CODE_POINT_VALUE
}

/// `sjis.c`'s `code_to_mbclen`.
unsafe extern "C" fn sjis_code_to_mbclen(code: u32) -> c_int {
    let t = &tables::ENC_LEN_SJIS;
    let [_, _, b1, b0] = code.to_be_bytes().map(usize::from);
    if code < 256 {
        if t[b0] == 1 {
            return 1;
        }
    } else if code < 0x1_0000 && t[b1] == 2 {
        return 2;
    }
    INVALID_CODE_POINT_VALUE
}

/// Writes `bytes` to `buf`; the length, or `INVALID_CODE_POINT_VALUE` when
/// `check` and the first byte does not start a character of that length
/// (the `enclen(enc, buf) != (p - buf)` check of the C functions).
///
/// # Safety
/// `buf` must have room for `bytes.len()` bytes.
unsafe fn put_code<const E: usize>(bytes: &[u8], buf: *mut u8, check: bool) -> c_int {
    // SAFETY: the caller's guarantee.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len()) };
    if check && enclen::<E>(bytes[0]) != bytes.len() {
        return INVALID_CODE_POINT_VALUE;
    }
    c_int::try_from(bytes.len()).unwrap_or(INVALID_CODE_POINT_VALUE)
}

/// `onigenc_mb2_code_to_mbc`.
unsafe extern "C" fn mb2_code_to_mbc<const E: usize>(code: u32, buf: *mut u8) -> c_int {
    let [_, _, b1, b0] = code.to_be_bytes();
    let bytes: &[u8] = if code & 0xff00 != 0 { &[b1, b0] } else { &[b0] };
    // SAFETY: the engine passes `ONIGENC_CODE_TO_MBC_MAXLEN` bytes.
    unsafe { put_code::<E>(bytes, buf, true) }
}

/// `onigenc_mb4_code_to_mbc` (EUC-TW).
unsafe extern "C" fn euctw_code_to_mbc(code: u32, buf: *mut u8) -> c_int {
    let b = code.to_be_bytes();
    let skip = if code & 0xff00_0000 != 0 {
        0
    } else if code & 0xff_0000 != 0 {
        1
    } else if code & 0xff00 != 0 {
        2
    } else {
        3
    };
    // SAFETY: as above.
    unsafe { put_code::<EUCTW>(&b[skip..], buf, true) }
}

/// `euc_jp.c`'s `code_to_mbc`.
unsafe extern "C" fn eucjp_code_to_mbc(code: u32, buf: *mut u8) -> c_int {
    let [_, b2, b1, b0] = code.to_be_bytes();
    let bytes: &[u8] = if code & 0xff_0000 != 0 {
        &[b2, b1, b0]
    } else if code & 0xff00 != 0 {
        &[b1, b0]
    } else {
        &[b0]
    };
    // SAFETY: as above.
    unsafe { put_code::<EUCJP>(bytes, buf, true) }
}

/// `sjis.c`'s `code_to_mbc`, which does not check the length.
unsafe extern "C" fn sjis_code_to_mbc(code: u32, buf: *mut u8) -> c_int {
    let [_, _, b1, b0] = code.to_be_bytes();
    let bytes: &[u8] = if code & 0xff00 != 0 { &[b1, b0] } else { &[b0] };
    // SAFETY: as above.
    unsafe { put_code::<SJIS>(bytes, buf, false) }
}

/// `ONIGENC_IS_ASCII_CODE_CTYPE` for `code < 128`.
fn ascii_ctype(code: u32, ctype: c_uint) -> c_int {
    let c = usize::try_from(code).unwrap_or(usize::MAX);
    c_int::from(ctype < 16 && c < 128 && TABLES[ASCII].ctype[c] & (1 << ctype) != 0)
}

/// `CTYPE_IS_WORD_GRAPH_PRINT`.
fn is_word_graph_print(ctype: c_uint) -> bool {
    matches!(ctype, 12 | 5 | 7)
}

/// `onigenc_mb2_is_code_ctype` / `onigenc_mb4_is_code_ctype`: ASCII by
/// table, and above it only word, graph and print, for every code that is
/// a multibyte character.
unsafe extern "C" fn mb_is_code_ctype<const E: usize>(code: u32, ctype: c_uint) -> c_int {
    if code < 128 {
        return ascii_ctype(code, ctype);
    }
    let mbclen: unsafe extern "C" fn(u32) -> c_int = if E == EUCTW {
        euctw_code_to_mbclen
    } else {
        mb2_code_to_mbclen::<E>
    };
    // SAFETY: plain value.
    c_int::from(is_word_graph_print(ctype) && unsafe { mbclen(code) } > 1)
}

/// `CR_Hiragana` / `CR_Katakana` of `euc_jp.c`: a count, then pairs.
static EUCJP_PROPERTIES: [&[u32]; 2] = [
    &[1, 0xa4a1, 0xa4f3],
    &[3, 0xa5a1, 0xa5f6, 0xaaa6, 0xaaaf, 0xaab1, 0xaadd],
];

/// `CR_Hiragana` / `CR_Katakana` of `sjis.c`.
static SJIS_PROPERTIES: [&[u32]; 2] = [
    &[1, 0x829f, 0x82f1],
    &[
        4, 0x00a6, 0x00af, 0x00b1, 0x00dd, 0x8340, 0x837e, 0x8380, 0x8396,
    ],
];

fn properties<const E: usize>() -> &'static [&'static [u32]; 2] {
    if E == EUCJP {
        &EUCJP_PROPERTIES
    } else {
        &SJIS_PROPERTIES
    }
}

/// `onig_is_in_code_range` over a count-then-pairs list.
pub(super) fn is_in_code_range(ranges: &[u32], code: u32) -> bool {
    let n = ranges[0] as usize;
    let data = &ranges[1..];
    let (mut low, mut high) = (0, n);
    while low < high {
        let x = usize::midpoint(low, high);
        if code > data[x * 2 + 1] {
            low = x + 1;
        } else {
            high = x;
        }
    }
    low < n && code >= data[low * 2]
}

/// `euc_jp.c` / `sjis.c`'s `is_code_ctype`: the standard ctypes as for the
/// other multibyte encodings, then `Hiragana` (15) and `Katakana` (16).
unsafe extern "C" fn jp_is_code_ctype<const E: usize>(code: u32, ctype: c_uint) -> c_int {
    if ctype <= MAX_STD_CTYPE {
        if code < 128 {
            return ascii_ctype(code, ctype);
        }
        let mbclen: unsafe extern "C" fn(u32) -> c_int = if E == EUCJP {
            eucjp_code_to_mbclen
        } else {
            sjis_code_to_mbclen
        };
        // SAFETY: plain value.
        return c_int::from(is_word_graph_print(ctype) && unsafe { mbclen(code) } > 1);
    }
    match properties::<E>().get((ctype - (MAX_STD_CTYPE + 1)) as usize) {
        Some(ranges) => c_int::from(is_in_code_range(ranges, code)),
        None => TYPE_BUG,
    }
}

/// `euc_jp.c` / `sjis.c`'s `get_ctype_code_range`.
unsafe extern "C" fn jp_get_ctype_code_range<const E: usize>(
    ctype: c_uint,
    sb_out: *mut u32,
    ranges: *mut *const u32,
) -> c_int {
    if ctype <= MAX_STD_CTYPE {
        return NO_SUPPORT_CONFIG;
    }
    // SAFETY: the engine passes places for both outputs.
    unsafe { sb_out.write(0x80) };
    match properties::<E>().get((ctype - (MAX_STD_CTYPE + 1)) as usize) {
        Some(list) => {
            // SAFETY: as above; the lists are static.
            unsafe { ranges.write(list.as_ptr()) };
            0
        }
        None => TYPE_BUG,
    }
}

/// `euc_jp_prop.gperf` / `sjis_prop.gperf`: the POSIX bracket names and
/// `Hiragana`, `Katakana`, case sensitive.  (The C lookup copies the name
/// into a 32-byte buffer and compares with `strcmp`; no name it can hold
/// other than these 16 matches, a NUL included, so this is plain equality.)
unsafe extern "C" fn jp_property_name_to_ctype(
    enc: *mut EncodingType,
    p: *mut u8,
    end: *mut u8,
) -> c_int {
    // SAFETY: the engine passes the name `p..end` inside the pattern.
    let name = unsafe { bytes(p, end) };
    match name {
        b"Hiragana" => 15,
        b"Katakana" => 16,
        // SAFETY: same arguments.
        _ => unsafe { super::property_name_to_ctype(enc, p, end) },
    }
}

/// `euckr_islead` (`c < 0xa1 || c == 0xff`) and `euctw_islead` /
/// `eucjp_islead` (`(UChar)(c - 0xa1) > 0xfe - 0xa1`).
fn is_lead<const E: usize>(c: u8) -> bool {
    if E == EUCKR || E == EUCCN {
        c < 0xa1 || c == 0xff
    } else {
        c.wrapping_sub(0xa1) > 0xfe - 0xa1
    }
}

/// The end of `left_adjust_char_head` every file shares: from the first
/// byte at or before `s` that starts a character, step over whole
/// characters (two bytes each past the first) to the one `s` is in.
///
/// # Safety
/// `start + i` and `start + s` must be inside one buffer, `i <= s`.
unsafe fn adjust_tail<const E: usize>(start: *const u8, mut i: usize, s: usize) -> *mut u8 {
    // SAFETY: the caller's guarantee.
    unsafe {
        let len = enclen::<E>(*start.add(i));
        if i + len > s {
            return start.add(i).cast_mut();
        }
        i += len;
        start.add(i + ((s - i) & !1)).cast_mut()
    }
}

/// `euckr_left_adjust_char_head` / `euctw_…` / `euc_jp.c`'s: back to a
/// lead byte.
unsafe extern "C" fn lead_left_adjust_char_head<const E: usize>(
    start: *const u8,
    s: *const u8,
) -> *mut u8 {
    if s.addr() <= start.addr() {
        return s.cast_mut();
    }
    let s_off = s.addr() - start.addr();
    let mut i = s_off;
    // SAFETY: the engine passes `start <= s` inside the subject; only bytes
    // from `start` to `s` are read.
    unsafe {
        while !is_lead::<E>(*start.add(i)) && i > 0 {
            i -= 1;
        }
        adjust_tail::<E>(start, i, s_off)
    }
}

/// `big5_left_adjust_char_head` / `sjis.c`'s: from a possible trail byte,
/// back over bytes that can start a multibyte character.
unsafe extern "C" fn trail_left_adjust_char_head<const E: usize>(
    start: *const u8,
    s: *const u8,
) -> *mut u8 {
    if s.addr() <= start.addr() {
        return s.cast_mut();
    }
    let trail = trail_table::<E>();
    let s_off = s.addr() - start.addr();
    let mut i = s_off;
    // SAFETY: as above.
    unsafe {
        if trail[usize::from(*start.add(i))] {
            while i > 0 {
                i -= 1;
                if enclen::<E>(*start.add(i)) <= 1 {
                    i += 1;
                    break;
                }
            }
        }
        adjust_tail::<E>(start, i, s_off)
    }
}

fn trail_table<const E: usize>() -> &'static [bool; 256] {
    if E == SJIS {
        &tables::SJIS_TRAIL
    } else {
        &tables::BIG5_TRAIL
    }
}

/// `euckr_is_allowed_reverse_match` / `euctw_…`: ASCII bytes only.
unsafe extern "C" fn ascii_is_allowed_reverse_match(s: *const u8, _end: *const u8) -> c_int {
    // SAFETY: the engine passes a byte of the subject.
    c_int::from(unsafe { *s } <= 0x7e)
}

/// `euc_jp.c`'s `is_allowed_reverse_match`: ASCII and the SS2/SS3 bytes.
unsafe extern "C" fn eucjp_is_allowed_reverse_match(s: *const u8, _end: *const u8) -> c_int {
    // SAFETY: as above.
    let c = unsafe { *s };
    c_int::from(c <= 0x7e || c == 0x8e || c == 0x8f)
}

/// `big5_is_allowed_reverse_match` / `sjis.c`'s: not a possible trail byte.
unsafe extern "C" fn trail_is_allowed_reverse_match<const E: usize>(
    s: *const u8,
    _end: *const u8,
) -> c_int {
    // SAFETY: as above.
    c_int::from(!trail_table::<E>()[usize::from(unsafe { *s })])
}

/// The bytes `p..end`.
///
/// # Safety
/// `p..end` must be a range of one buffer (or `end <= p`, which is empty).
pub(super) unsafe fn bytes<'a>(p: *const u8, end: *const u8) -> &'a [u8] {
    let len = end.addr().saturating_sub(p.addr());
    if len == 0 {
        return &[];
    }
    // SAFETY: the caller's guarantee.
    unsafe { std::slice::from_raw_parts(p, len) }
}

/// `euc_kr.c`'s `is_valid_mbc_string` (EUC-KR and EUC-CN).
unsafe extern "C" fn euckr_is_valid_mbc_string(p: *const u8, end: *const u8) -> c_int {
    // SAFETY: the engine passes a range of the pattern or subject.
    let s = unsafe { bytes(p, end) };
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            ..=0x7f => i += 1,
            0xa1..=0xfe => match s.get(i + 1) {
                Some(&t) if t >= 0xa1 && t != 0xff => i += 2,
                _ => return 0,
            },
            _ => return 0,
        }
    }
    1
}

/// `big5.c`'s `is_valid_mbc_string`.
unsafe extern "C" fn big5_is_valid_mbc_string(p: *const u8, end: *const u8) -> c_int {
    // SAFETY: as above.
    let s = unsafe { bytes(p, end) };
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            ..=0x7f => i += 1,
            0xa1..=0xfe => match s.get(i + 1) {
                Some(&t) if t >= 0x40 && !(t > 0x7e && t < 0xa1) && t != 0xff => i += 2,
                _ => return 0,
            },
            _ => return 0,
        }
    }
    1
}

/// `euc_tw.c`'s `is_valid_mbc_string`.
unsafe extern "C" fn euctw_is_valid_mbc_string(p: *const u8, end: *const u8) -> c_int {
    // SAFETY: as above.
    let s = unsafe { bytes(p, end) };
    let euc = |b: Option<&u8>| matches!(b, Some(&t) if t >= 0xa1 && t != 0xff);
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            ..=0x7f => i += 1,
            0x8e => {
                if !matches!(s.get(i + 1), Some(0xa1..=0xb0))
                    || !euc(s.get(i + 2))
                    || !euc(s.get(i + 3))
                {
                    return 0;
                }
                i += 4;
            }
            0xa1..=0xfe if euc(s.get(i + 1)) => i += 2,
            _ => return 0,
        }
    }
    1
}

/// `euc_jp.c`'s `is_valid_mbc_string`.
unsafe extern "C" fn eucjp_is_valid_mbc_string(p: *const u8, end: *const u8) -> c_int {
    // SAFETY: as above.
    let s = unsafe { bytes(p, end) };
    let euc = |b: Option<&u8>| matches!(b, Some(&t) if t >= 0xa1 && t != 0xff);
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            ..=0x7f => i += 1,
            0xa1..=0xfe if euc(s.get(i + 1)) => i += 2,
            0x8e if matches!(s.get(i + 1), Some(0xa1..=0xdf)) => i += 2,
            0x8f if euc(s.get(i + 1)) && euc(s.get(i + 2)) => i += 3,
            _ => return 0,
        }
    }
    1
}

/// `sjis.c`'s `is_valid_mbc_string`.
unsafe extern "C" fn sjis_is_valid_mbc_string(p: *const u8, end: *const u8) -> c_int {
    // SAFETY: as above.
    let s = unsafe { bytes(p, end) };
    let trail = |b: Option<&u8>| matches!(b, Some(&t) if (0x40..=0xfc).contains(&t) && t != 0x7f);
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            ..=0x7f | 0xa1..=0xdf => i += 1,
            0x81..=0x9f | 0xe0..=0xfc if trail(s.get(i + 1)) => i += 2,
            _ => return 0,
        }
    }
    1
}

#[cfg(all(test, feature = "onig-oracle"))]
mod tests {
    use super::super::tests::{apply_all, codes_by_str, property, FLAGS};
    use super::*;
    use std::ffi::CStr;

    /// The Rust and C encodings of each `mbctype`.
    fn pairs() -> [(usize, &'static EncodingType, &'static EncodingType); 6] {
        let c = |mbctype: usize| {
            // SAFETY: as in `super::super::tests::c_enc`.
            unsafe { &*super::super::super::c_encoding(mbctype).cast::<EncodingType>() }
        };
        [
            (0, &EUC_JP, c(0)),
            (6, &SHIFT_JIS, c(6)),
            (7, &BIG5_ENC, c(7)),
            (8, &EUC_CN, c(8)),
            (9, &EUC_TW, c(9)),
            (10, &EUC_KR, c(10)),
        ]
    }

    /// Bytes the encodings treat differently.
    const ALPHABET: [u8; 14] = [
        0x41, 0x0a, 0x40, 0x7e, 0x7f, 0x80, 0x8e, 0x8f, 0xa0, 0xa1, 0xb0, 0xdf, 0xe0, 0xfe,
    ];

    fn fold(e: &EncodingType, s: &[u8]) -> (c_int, Vec<u8>, usize) {
        let mut p = s.as_ptr();
        let mut out = [0u8; 18];
        // SAFETY: `s` holds the longest character (4 bytes) the fold copies.
        let n =
            unsafe { (e.mbc_case_fold)(0, &raw mut p, s.as_ptr().add(s.len()), out.as_mut_ptr()) };
        (
            n,
            out[..usize::try_from(n).unwrap()].to_vec(),
            p.addr() - s.as_ptr().addr(),
        )
    }

    #[test]
    fn fields_are_oniguruma_s() {
        for (m, r, c) in pairs() {
            // SAFETY: static C strings.
            let (rn, cn) = unsafe { (CStr::from_ptr(r.name), CStr::from_ptr(c.name)) };
            assert_eq!(rn, cn, "{m}");
            assert_eq!(
                (r.max_enc_len, r.min_enc_len, r.flag, r.sb_range, r.index),
                (c.max_enc_len, c.min_enc_len, c.flag, c.sb_range, c.index),
                "{m}"
            );
            assert!(c.init.is_none() && c.is_initialized.is_none(), "{m}");
            for flag in FLAGS {
                assert_eq!(apply_all(r, flag), apply_all(c, flag), "{m}");
                for b in 0..=255u8 {
                    assert_eq!(
                        codes_by_str(r, flag, &[b]),
                        codes_by_str(c, flag, &[b]),
                        "{m}"
                    );
                }
            }
            for name in [
                &b"Hiragana"[..],
                b"Katakana",
                b"hiragana",
                b"Hiragan",
                b"Hiraganas",
                b"Alnum",
                b"Word",
                b"XDigit",
                b"ASCII",
                b"",
                b"Han",
                b"Hiragana\0",
                b"0123456789012345678901234567890123",
            ] {
                assert_eq!(property(r, name), property(c, name), "{m} {name:?}");
            }
            for ctype in 0..20 {
                let (mut rs, mut cs) = (0u32, 0u32);
                let (mut rr, mut cr): (*const u32, *const u32) =
                    (std::ptr::null(), std::ptr::null());
                // SAFETY: places for both outputs.
                let (a, b) = unsafe {
                    (
                        (r.get_ctype_code_range)(ctype, &raw mut rs, &raw mut rr),
                        (c.get_ctype_code_range)(ctype, &raw mut cs, &raw mut cr),
                    )
                };
                assert_eq!((a, rs), (b, cs), "{m} {ctype}");
                assert_eq!(rr.is_null(), cr.is_null(), "{m} {ctype}");
                if !rr.is_null() {
                    // SAFETY: count-then-pairs lists.
                    let (rl, cl) = unsafe {
                        let n = |p: *const u32| 1 + 2 * (*p as usize);
                        (
                            std::slice::from_raw_parts(rr, n(rr)),
                            std::slice::from_raw_parts(cr, n(cr)),
                        )
                    };
                    assert_eq!(rl, cl, "{m} {ctype}");
                }
            }
        }
    }

    #[test]
    fn byte_callbacks_are_oniguruma_s() {
        for (m, r, c) in pairs() {
            for b in 0..=255u8 {
                for b2 in 0..=255u8 {
                    let s = [b, b2, 0xa1, 0xa1];
                    let p = s.as_ptr();
                    for len in [1, 2, 4] {
                        let end = p.wrapping_add(len);
                        // SAFETY: `p..end` is inside `s`.
                        unsafe {
                            assert_eq!(
                                (r.mbc_to_code)(p, end),
                                (c.mbc_to_code)(p, end),
                                "{m} {s:x?}"
                            );
                            assert_eq!(
                                (r.is_valid_mbc_string)(p, end),
                                (c.is_valid_mbc_string)(p, end),
                                "{m} {s:x?} {len}"
                            );
                        }
                    }
                    assert_eq!(fold(r, &s), fold(c, &s), "{m} {s:x?}");
                    for lead in [0x8e, 0x8f] {
                        let t = [lead, b, b2, 0xa1];
                        let (p, end) = (t.as_ptr(), t.as_ptr().wrapping_add(3));
                        // SAFETY: as above.
                        unsafe {
                            assert_eq!(
                                (r.is_valid_mbc_string)(p, end),
                                (c.is_valid_mbc_string)(p, end),
                                "{m} {t:x?}"
                            );
                        }
                    }
                }
                let s = [b];
                let (p, end) = (s.as_ptr(), s.as_ptr().wrapping_add(1));
                // SAFETY: one byte.
                unsafe {
                    assert_eq!((r.mbc_enc_len)(p), (c.mbc_enc_len)(p), "{m} {b:x}");
                    assert_eq!((r.is_mbc_newline)(p, end), (c.is_mbc_newline)(p, end));
                    assert_eq!(
                        (r.is_allowed_reverse_match)(p, end),
                        (c.is_allowed_reverse_match)(p, end),
                        "{m} {b:x}"
                    );
                }
            }
        }
    }

    #[test]
    fn code_callbacks_are_oniguruma_s() {
        let high = [
            0x1_0000,
            0x8e_a1a1,
            0x8f_a1a1,
            0xa1_a1a1,
            0xff_0000,
            0x100_0000,
            0x8ea1_a1a1,
            0x8eb0_feff,
            0xa1a1_a1a1,
            0xff00_00ff,
            u32::MAX,
        ];
        for (m, r, c) in pairs() {
            for code in (0..0x1_0000).chain(high) {
                let (mut rb, mut cb) = ([0u8; 7], [0u8; 7]);
                // SAFETY: buffers of `ONIGENC_CODE_TO_MBC_MAXLEN` bytes.
                unsafe {
                    assert_eq!(
                        (r.code_to_mbclen)(code),
                        (c.code_to_mbclen)(code),
                        "{m} {code:x}"
                    );
                    assert_eq!(
                        (r.code_to_mbc)(code, rb.as_mut_ptr()),
                        (c.code_to_mbc)(code, cb.as_mut_ptr()),
                        "{m} {code:x}"
                    );
                }
                assert_eq!(rb, cb, "{m} {code:x}");
                for ctype in 0..20 {
                    // SAFETY: plain values.
                    unsafe {
                        assert_eq!(
                            (r.is_code_ctype)(code, ctype),
                            (c.is_code_ctype)(code, ctype),
                            "{m} {code:x} {ctype}"
                        );
                    }
                }
            }
        }
    }

    /// Every string of up to four bytes from [`ALPHABET`], at every
    /// position.
    #[test]
    fn left_adjust_char_head_is_oniguruma_s() {
        let mut strings: Vec<Vec<u8>> = Vec::new();
        let mut level: Vec<Vec<u8>> = vec![Vec::new()];
        for _ in 0..4 {
            level = level
                .iter()
                .flat_map(|s| {
                    ALPHABET.iter().map(move |&b| {
                        let mut t = s.clone();
                        t.push(b);
                        t
                    })
                })
                .collect();
            strings.extend(level.iter().cloned());
        }
        for (m, r, c) in pairs() {
            for s in &strings {
                let start = s.as_ptr();
                for i in 0..s.len() {
                    let at = start.wrapping_add(i);
                    // SAFETY: `start <= at` inside `s`.
                    let (a, b) = unsafe {
                        (
                            (r.left_adjust_char_head)(start, at),
                            (c.left_adjust_char_head)(start, at),
                        )
                    };
                    assert_eq!(a, b, "{m} {s:x?} {i}");
                }
            }
        }
    }
}
