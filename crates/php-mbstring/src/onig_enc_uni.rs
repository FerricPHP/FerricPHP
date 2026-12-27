// Derived from Oniguruma 6.9.9 src/utf8.c, src/utf16_be.c, src/utf16_le.c,
// src/utf32_be.c and src/utf32_le.c, with onigenc_length_check_is_valid_mbc_string
// of src/regenc.c, and the ctype functions of src/unicode.c
// (onigenc_unicode_is_code_ctype, onigenc_unicode_ctype_code_range,
// onigenc_utf16_32_get_ctype_code_range, onigenc_unicode_property_name_to_ctype)
// over the data of src/unicode_property_data.c; unicode.c's case folding is
// in onig_unicode_fold.rs.
//   Copyright (c) 2002-2020  K.Kosako (utf16_le.c: 2002-2023)
//   Copyright (c) 2016-2023  K.Kosako (unicode_property_data.c)
//   All rights reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause
//! Oniguruma's Unicode encodings, UTF-8, UTF-16BE/LE and UTF-32BE/LE, as
//! Rust `OnigEncodingType` statics (`mbctype` 1 to 5 of
//! [`crate::mbregex::ENC_NAME_MAP`]).
//!
//! The byte-level code each file has (lengths, conversion to and from code
//! points, validity, newlines, a character's first byte, the ASCII case
//! folds) is here, and so are `unicode.c`'s ctypes, ctype ranges and
//! property names, over its data (`onig_unicode_data.rs`, dumped by
//! `gen/gen_onig_unicode.c`, and `onig_unicode_names.rs`, extracted from the
//! source by `gen/gen_onig_unicode_names.py`), and its case folding beyond
//! ASCII and case-fold enumerations, in [`fold`].  User-defined properties
//! (`onig_unicode_define_user_property`) are left out: PHP defines none, so
//! the C table they would be looked up in is always empty.  UTF-16's
//! `init`, which registers the built-in callouts under UTF-16 names, is
//! left out for the reason US-ASCII's is (see [`super`]).
//!
//! `unsafe`: as in [`super`].

use std::ffi::{c_int, c_uint};

use super::mb::tables::{ENC_LEN_UTF16, ENC_LEN_UTF8};
use super::{
    is_allowed_reverse_match, tables::TABLES, CaseFoldCodeItem, EncodingType,
    INVALID_CHAR_PROPERTY_NAME, INVALID_CODE_POINT_VALUE,
};

use std::sync::OnceLock;

/// Reuses ferroni's Oniguruma 6.9.9 Unicode property tables rather than
/// embedding a second ~430 KB copy in `php-mbstring`.
mod data {
    pub(super) use ferroni::unicode::property_data::CODE_RANGES;
    pub(super) use ferroni::unicode::ENC_UNICODE_ISO_8859_1_CTYPE_TABLE as LATIN1_CTYPE;
}

/// Binary search over a ferroni `(start, end)` pair slice (without the C
/// leading pair-count element).
fn is_in_pair_range(pairs: &[u32], code: u32) -> bool {
    let n = pairs.len() / 2;
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if code > pairs[mid * 2 + 1] {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo < n && code >= pairs[lo * 2]
}

/// Lazily materializes C-format `[pair_count, start0, end0, ...]` slices from
/// ferroni's `CODE_RANGES` only if a UTF-16/UTF-32 encoding asks for a ctype
/// code range pointer (UTF-8 uses ferroni's built-in encoding directly).
fn c_format_code_ranges() -> &'static [Vec<u32>] {
    static RANGES: OnceLock<Vec<Vec<u32>>> = OnceLock::new();
    RANGES.get_or_init(|| {
        data::CODE_RANGES
            .iter()
            .map(|pairs| {
                let mut v = Vec::with_capacity(pairs.len() + 1);
                #[allow(clippy::cast_possible_truncation)]
                v.push((pairs.len() / 2) as u32);
                v.extend_from_slice(pairs);
                v
            })
            .collect()
    })
}

#[rustfmt::skip]
#[path = "onig_unicode_names.rs"]
mod names;

#[path = "onig_unicode_fold.rs"]
mod fold;

// The C ctype functions, the tests' oracle.
// SAFETY: the declarations match `regenc.h` of Oniguruma 6.9.x
// (`OnigEncoding` is `OnigEncodingType*`, mirrored by `EncodingType`), and
// `libonig.so.5` exports these symbols; `build.rs` links it.
#[cfg(all(test, feature = "onig-oracle"))]
unsafe extern "C" {
    fn onigenc_unicode_property_name_to_ctype(
        enc: *mut EncodingType,
        p: *mut u8,
        end: *mut u8,
    ) -> c_int;
    fn onigenc_unicode_is_code_ctype(code: u32, ctype: c_uint) -> c_int;
    fn onigenc_unicode_ctype_code_range(ctype: c_uint, ranges: *mut *const u32) -> c_int;
}

/// `ONIGERR_TYPE_BUG`.
const TYPE_BUG: c_int = -6;
/// `ONIGENC_MAX_STD_CTYPE`.
const MAX_STD_CTYPE: c_uint = 14;
/// `PROPERTY_NAME_MAX_SIZE`.
const PROPERTY_NAME_MAX_SIZE: usize = 61;

/// `onigenc_unicode_is_code_ctype`: U+0000 to U+00FF by table for the
/// standard ctypes, the rest by the ctype's ranges.
unsafe extern "C" fn unicode_is_code_ctype(code: u32, ctype: c_uint) -> c_int {
    if ctype <= MAX_STD_CTYPE && code < 256 {
        let c = usize::try_from(code).unwrap_or_default();
        return c_int::from(data::LATIN1_CTYPE[c] & (1 << ctype) != 0);
    }
    match data::CODE_RANGES.get(ctype as usize) {
        Some(ranges) => c_int::from(is_in_pair_range(ranges, code)),
        None => TYPE_BUG,
    }
}

/// `onigenc_unicode_ctype_code_range`.
///
/// # Safety
/// `ranges` must be writable.
unsafe fn unicode_ctype_code_range(ctype: c_uint, ranges: *mut *const u32) -> c_int {
    match c_format_code_ranges().get(ctype as usize) {
        Some(list) => {
            // SAFETY: the caller's guarantee; the OnceLock backing lives for `'static`.
            unsafe { ranges.write(list.as_ptr()) };
            0
        }
        None => TYPE_BUG,
    }
}

/// `onigenc_unicode_property_name_to_ctype`: the name's characters, which
/// must be ASCII, without spaces, `-` and `_`, looked up case-insensitively.
unsafe extern "C" fn unicode_property_name_to_ctype(
    enc: *mut EncodingType,
    name: *mut u8,
    end: *mut u8,
) -> c_int {
    let mut buf = [0u8; PROPERTY_NAME_MAX_SIZE];
    let mut len = 0;
    let mut p = name.cast_const();
    // SAFETY: the engine passes its encoding and the name `name..end` in
    // the pattern; the encoding reads whole characters of it.
    unsafe {
        let enc = &*enc;
        while p.addr() < end.addr() {
            let code = (enc.mbc_to_code)(p, end);
            if code >= 0x80 {
                return INVALID_CHAR_PROPERTY_NAME;
            }
            if code != u32::from(b' ') && code != u32::from(b'-') && code != u32::from(b'_') {
                buf[len] = lo(code).to_ascii_lowercase();
                len += 1;
                if len >= PROPERTY_NAME_MAX_SIZE {
                    return INVALID_CHAR_PROPERTY_NAME;
                }
            }
            p = p.wrapping_add(usize::try_from((enc.mbc_enc_len)(p)).unwrap_or(1));
        }
    }
    let key = &buf[..len];
    names::PROPERTY_NAMES
        .binary_search_by(|(n, _)| (*n).cmp(key))
        .map_or(INVALID_CHAR_PROPERTY_NAME, |i| {
            c_int::from(names::PROPERTY_NAMES[i].1)
        })
}

/// `ONIGERR_TOO_BIG_WIDE_CHAR_VALUE`.
const TOO_BIG_WIDE_CHAR_VALUE: c_int = -401;
/// `TABLES` index of US-ASCII.
const ASCII: usize = 16;
/// `ENC_FLAG_UNICODE`.
const UNICODE: c_uint = 1 << 1;

/// The encodings, as const parameters of the shared callbacks.
const UTF16BE: usize = 0;
const UTF16LE: usize = 1;
const UTF32BE: usize = 2;
const UTF32LE: usize = 3;

/// `ONIGENC_ASCII_CODE_TO_LOWER_CASE`.
fn ascii_lower(c: u8) -> u8 {
    TABLES[ASCII].lower[usize::from(c)]
}

/// The low byte of `x` (C's `(UChar)` cast).
fn lo(x: u32) -> u8 {
    x.to_le_bytes()[0]
}

/// The encoding `E` of the UTF-16/32 statics.
fn utf16_32<const E: usize>() -> &'static EncodingType {
    match E {
        UTF16BE => &UTF16_BE,
        UTF16LE => &UTF16_LE,
        UTF32BE => &UTF32_BE,
        _ => &UTF32_LE,
    }
}

/// `OnigEncodingUTF8` (`utf8.c`, `USE_RFC3629_RANGE`).
pub(in crate::onig) static UTF8: EncodingType = EncodingType {
    mbc_enc_len: utf8_mbc_enc_len,
    name: c"UTF-8".as_ptr(),
    max_enc_len: 4,
    min_enc_len: 1,
    is_mbc_newline: super::is_mbc_newline,
    mbc_to_code: utf8_mbc_to_code,
    code_to_mbclen: utf8_code_to_mbclen,
    code_to_mbc: utf8_code_to_mbc,
    mbc_case_fold: utf8_mbc_case_fold,
    apply_all_case_fold: fold::apply_all_case_fold,
    get_case_fold_codes_by_str: get_case_fold_codes_by_str::<{ usize::MAX }>,
    property_name_to_ctype: unicode_property_name_to_ctype,
    is_code_ctype: unicode_is_code_ctype,
    get_ctype_code_range: utf8_get_ctype_code_range,
    left_adjust_char_head: utf8_left_adjust_char_head,
    is_allowed_reverse_match,
    init: None,
    is_initialized: None,
    is_valid_mbc_string: utf8_is_valid_mbc_string,
    flag: 1 | UNICODE | (7 << 2),
    sb_range: 0,
    index: 0,
    mbc_enc_len_table: None,
};

/// The common part of the four UTF-16/32 `OnigEncodingType`s.
const fn utf16_32_common<const E: usize>() -> EncodingType {
    EncodingType {
        mbc_enc_len: utf16_mbc_enc_len::<E>,
        name: c"".as_ptr(),
        max_enc_len: 4,
        min_enc_len: 2,
        is_mbc_newline: utf16_is_mbc_newline::<E>,
        mbc_to_code: utf16_mbc_to_code::<E>,
        code_to_mbclen: utf16_code_to_mbclen,
        code_to_mbc: utf16_code_to_mbc::<E>,
        mbc_case_fold: utf16_32_mbc_case_fold::<E>,
        apply_all_case_fold: fold::apply_all_case_fold,
        get_case_fold_codes_by_str: get_case_fold_codes_by_str::<E>,
        property_name_to_ctype: unicode_property_name_to_ctype,
        is_code_ctype: unicode_is_code_ctype,
        get_ctype_code_range: utf16_32_get_ctype_code_range,
        left_adjust_char_head: utf16_left_adjust_char_head::<E>,
        is_allowed_reverse_match: always_false_is_allowed_reverse_match,
        init: None,
        is_initialized: None,
        is_valid_mbc_string: utf16_is_valid_mbc_string::<E>,
        flag: UNICODE,
        sb_range: 0,
        index: 0,
        mbc_enc_len_table: None,
    }
}

/// `OnigEncodingUTF16_BE` (`utf16_be.c`).
pub(in crate::onig) static UTF16_BE: EncodingType = EncodingType {
    name: c"UTF-16BE".as_ptr(),
    flag: UNICODE | (2 << 2),
    ..utf16_32_common::<UTF16BE>()
};

/// `OnigEncodingUTF16_LE` (`utf16_le.c`).
pub(in crate::onig) static UTF16_LE: EncodingType = EncodingType {
    name: c"UTF-16LE".as_ptr(),
    flag: UNICODE | (1 << 2),
    ..utf16_32_common::<UTF16LE>()
};

/// `OnigEncodingUTF32_BE` (`utf32_be.c`).
pub(in crate::onig) static UTF32_BE: EncodingType = EncodingType {
    name: c"UTF-32BE".as_ptr(),
    min_enc_len: 4,
    mbc_enc_len: utf32_mbc_enc_len,
    is_mbc_newline: utf32_is_mbc_newline::<UTF32BE>,
    mbc_to_code: utf32_mbc_to_code::<UTF32BE>,
    code_to_mbclen: utf32_code_to_mbclen,
    code_to_mbc: utf32_code_to_mbc::<UTF32BE>,
    left_adjust_char_head: utf32_left_adjust_char_head,
    is_valid_mbc_string: utf32_is_valid_mbc_string,
    flag: UNICODE | (4 << 2),
    ..utf16_32_common::<UTF32BE>()
};

/// `OnigEncodingUTF32_LE` (`utf32_le.c`).
pub(in crate::onig) static UTF32_LE: EncodingType = EncodingType {
    name: c"UTF-32LE".as_ptr(),
    min_enc_len: 4,
    mbc_enc_len: utf32_mbc_enc_len,
    is_mbc_newline: utf32_is_mbc_newline::<UTF32LE>,
    mbc_to_code: utf32_mbc_to_code::<UTF32LE>,
    code_to_mbclen: utf32_code_to_mbclen,
    code_to_mbc: utf32_code_to_mbc::<UTF32LE>,
    left_adjust_char_head: utf32_left_adjust_char_head,
    is_valid_mbc_string: utf32_is_valid_mbc_string,
    flag: UNICODE | (1 << 2),
    ..utf16_32_common::<UTF32LE>()
};

/// `utf8.c`'s `mbc_enc_len`.
unsafe extern "C" fn utf8_mbc_enc_len(p: *const u8) -> c_int {
    // SAFETY: the engine passes a byte of the subject or pattern.
    c_int::from(ENC_LEN_UTF8[usize::from(unsafe { *p })])
}

/// `utf8_islead`.
fn utf8_is_lead(c: u8) -> bool {
    c & 0xc0 != 0x80
}

/// `utf8.c`'s `is_valid_mbc_string`: lead bytes followed by as many
/// continuation bytes as the table says.
unsafe extern "C" fn utf8_is_valid_mbc_string(p: *const u8, end: *const u8) -> c_int {
    // SAFETY: the engine passes a range of the pattern or subject.
    let s = unsafe { super::mb::bytes(p, end) };
    let mut i = 0;
    while i < s.len() {
        if !utf8_is_lead(s[i]) {
            return 0;
        }
        let len = usize::from(ENC_LEN_UTF8[usize::from(s[i])]);
        i += 1;
        for _ in 1..len {
            match s.get(i) {
                Some(&c) if !utf8_is_lead(c) => i += 1,
                _ => return 0,
            }
        }
    }
    1
}

/// `utf8.c`'s `mbc_to_code`: as many bytes as the lead byte says, at most
/// to `end`, without checking the continuation bytes.
unsafe extern "C" fn utf8_mbc_to_code(p: *const u8, end: *const u8) -> u32 {
    // SAFETY: the engine passes `p < end`; bytes are read only before
    // `end`.
    unsafe {
        let c = *p;
        let len = usize::from(ENC_LEN_UTF8[usize::from(c)]).min(end.addr() - p.addr());
        if len <= 1 {
            return u32::from(c);
        }
        let mut n = u32::from(c) & ((1 << (7 - len)) - 1);
        for i in 1..len {
            n = (n << 6) | (u32::from(*p.add(i)) & 0x3f);
        }
        n
    }
}

/// `utf8.c`'s `code_to_mbclen`.
unsafe extern "C" fn utf8_code_to_mbclen(code: u32) -> c_int {
    if code & 0xffff_ff80 == 0 {
        1
    } else if code & 0xffff_f800 == 0 {
        2
    } else if code & 0xffff_0000 == 0 {
        3
    } else if code & 0xffe0_0000 == 0 {
        4
    } else {
        INVALID_CODE_POINT_VALUE
    }
}

/// `utf8.c`'s `code_to_mbc`.
unsafe extern "C" fn utf8_code_to_mbc(code: u32, buf: *mut u8) -> c_int {
    let trail = |shift: u32| lo(((code >> shift) & 0x3f) | 0x80);
    let bytes: &[u8] = if code & 0xffff_ff80 == 0 {
        &[lo(code)]
    } else if code & 0xffff_f800 == 0 {
        &[lo(((code >> 6) & 0x1f) | 0xc0), trail(0)]
    } else if code & 0xffff_0000 == 0 {
        &[lo(((code >> 12) & 0x0f) | 0xe0), trail(6), trail(0)]
    } else if code & 0xffe0_0000 == 0 {
        &[
            lo(((code >> 18) & 0x07) | 0xf0),
            trail(12),
            trail(6),
            trail(0),
        ]
    } else {
        return TOO_BIG_WIDE_CHAR_VALUE;
    };
    // SAFETY: the engine passes `ONIGENC_CODE_TO_MBC_MAXLEN` bytes.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len()) };
    c_int::try_from(bytes.len()).unwrap_or(TOO_BIG_WIDE_CHAR_VALUE)
}

/// `utf8.c`'s `mbc_case_fold`: ASCII here, the rest by `unicode.c`'s
/// (`USE_UNICODE_CASE_FOLD_TURKISH_AZERI` is not defined).
unsafe extern "C" fn utf8_mbc_case_fold(
    flag: c_uint,
    pp: *mut *const u8,
    end: *const u8,
    fold: *mut u8,
) -> c_int {
    // SAFETY: the engine passes `*pp < end` and a buffer of
    // `ONIGENC_MBC_CASE_FOLD_MAXLEN` bytes.
    unsafe {
        let p = *pp;
        if *p < 0x80 {
            fold.write(ascii_lower(*p));
            *pp = p.add(1);
            return 1;
        }
        fold::mbc_case_fold(&UTF8, flag, pp, end, fold)
    }
}

/// Each file's `get_case_fold_codes_by_str`: `unicode.c`'s, given the
/// encoding (`E` = `usize::MAX` for UTF-8).
unsafe extern "C" fn get_case_fold_codes_by_str<const E: usize>(
    flag: c_uint,
    p: *const u8,
    end: *const u8,
    items: *mut CaseFoldCodeItem,
) -> c_int {
    let enc = if E == usize::MAX {
        &UTF8
    } else {
        utf16_32::<E>()
    };
    // SAFETY: the engine's arguments, passed on.
    unsafe { fold::get_case_fold_codes_by_str(enc, flag, p, end, items) }
}

/// `utf8.c`'s `get_ctype_code_range`.
unsafe extern "C" fn utf8_get_ctype_code_range(
    ctype: c_uint,
    sb_out: *mut u32,
    ranges: *mut *const u32,
) -> c_int {
    // SAFETY: the engine passes places for both outputs.
    unsafe {
        sb_out.write(0x80);
        unicode_ctype_code_range(ctype, ranges)
    }
}

/// `onigenc_utf16_32_get_ctype_code_range`.
unsafe extern "C" fn utf16_32_get_ctype_code_range(
    ctype: c_uint,
    sb_out: *mut u32,
    ranges: *mut *const u32,
) -> c_int {
    // SAFETY: as above.
    unsafe {
        sb_out.write(0);
        unicode_ctype_code_range(ctype, ranges)
    }
}

/// `utf8.c`'s `left_adjust_char_head`: back over continuation bytes.
unsafe extern "C" fn utf8_left_adjust_char_head(start: *const u8, s: *const u8) -> *mut u8 {
    if s.addr() <= start.addr() {
        return s.cast_mut();
    }
    let mut i = s.addr() - start.addr();
    // SAFETY: the engine passes `start <= s` inside the subject.
    unsafe {
        while !utf8_is_lead(*start.add(i)) && i > 0 {
            i -= 1;
        }
        start.add(i).cast_mut()
    }
}

/// `onigenc_always_false_is_allowed_reverse_match`.
unsafe extern "C" fn always_false_is_allowed_reverse_match(
    _s: *const u8,
    _end: *const u8,
) -> c_int {
    0
}

/// `UTF16_IS_SURROGATE_FIRST` / `UTF16_IS_SURROGATE_SECOND`.
fn is_surrogate_first(c: u8) -> bool {
    c & 0xfc == 0xd8
}
fn is_surrogate_second(c: u8) -> bool {
    c & 0xfc == 0xdc
}

/// The index of the high byte of a UTF-16 unit.
const fn hi<const E: usize>() -> usize {
    if E == UTF16BE {
        0
    } else {
        1
    }
}

/// `utf16be_mbc_enc_len` / `utf16le_mbc_enc_len`: by the high byte.
unsafe extern "C" fn utf16_mbc_enc_len<const E: usize>(p: *const u8) -> c_int {
    // SAFETY: the engine passes a whole unit (two bytes) of the subject.
    c_int::from(ENC_LEN_UTF16[usize::from(unsafe { *p.add(hi::<E>()) })])
}

/// `utf16be.c` / `utf16le.c`'s `is_valid_mbc_string`.
unsafe extern "C" fn utf16_is_valid_mbc_string<const E: usize>(
    p: *const u8,
    end: *const u8,
) -> c_int {
    // SAFETY: the engine passes a range of the pattern or subject.
    let s = unsafe { super::mb::bytes(p, end) };
    let mut i = 0;
    if E == UTF16BE {
        while i < s.len() {
            let len = usize::from(ENC_LEN_UTF16[usize::from(s[i])]);
            if len == 4 {
                match s.get(i + 2) {
                    Some(&c) if is_surrogate_second(c) => {}
                    _ => return 0,
                }
            } else if is_surrogate_second(s[i]) {
                return 0;
            }
            i += len;
        }
    } else {
        while i + 1 < s.len() {
            let len = usize::from(ENC_LEN_UTF16[usize::from(s[i + 1])]);
            if len == 4 {
                if matches!(s.get(i + 3), Some(&c) if !is_surrogate_second(c)) {
                    return 0;
                }
            } else if is_surrogate_second(s[i + 1]) {
                return 0;
            }
            i += len;
        }
    }
    c_int::from(i == s.len())
}

/// `utf16be_is_mbc_newline` / `utf16le_…` (without
/// `USE_UNICODE_ALL_LINE_TERMINATORS`).
unsafe extern "C" fn utf16_is_mbc_newline<const E: usize>(p: *const u8, end: *const u8) -> c_int {
    if p.addr() + 1 >= end.addr() {
        return 0;
    }
    // SAFETY: two bytes before `end`.
    let (c0, c1) = unsafe { (*p, *p.add(1)) };
    let (high, low) = if E == UTF16BE { (c0, c1) } else { (c1, c0) };
    c_int::from(low == b'\n' && high == 0)
}

/// `utf16be_mbc_to_code` / `utf16le_…`: a unit, or a surrogate pair
/// (four bytes read, as C does, whatever `end`).
unsafe extern "C" fn utf16_mbc_to_code<const E: usize>(p: *const u8, _end: *const u8) -> u32 {
    // SAFETY: the engine passes a whole character of the subject.
    unsafe {
        let unit = |k: usize| {
            let (a, b) = (*p.add(k), *p.add(k + 1));
            if E == UTF16BE {
                (u32::from(a), u32::from(b))
            } else {
                (u32::from(b), u32::from(a))
            }
        };
        let (h0, l0) = unit(0);
        if !is_surrogate_first(lo(h0)) {
            return h0 * 256 + l0;
        }
        let (h1, l1) = unit(2);
        ((((h0 - 0xd8) << 2) + ((l0 & 0xc0) >> 6) + 1) << 16)
            .wrapping_add((((l0 & 0x3f) << 2).wrapping_add(h1).wrapping_sub(0xdc)) << 8)
            .wrapping_add(l1)
    }
}

/// `utf16be_code_to_mbclen` (and LE's, the same).
unsafe extern "C" fn utf16_code_to_mbclen(code: u32) -> c_int {
    if code > 0x10_ffff {
        INVALID_CODE_POINT_VALUE
    } else if code > 0xffff {
        4
    } else {
        2
    }
}

/// `utf16be_code_to_mbc` / `utf16le_…`.
unsafe extern "C" fn utf16_code_to_mbc<const E: usize>(code: u32, buf: *mut u8) -> c_int {
    let mut units = [0u8; 4];
    let n = if code > 0xffff {
        let plane = (code >> 16) - 1;
        let high = (code & 0xff00) >> 8;
        units = [
            lo((plane >> 2) + 0xd8),
            lo(((plane & 0x03) << 6) + (high >> 2)),
            lo((high & 0x03) + 0xdc),
            lo(code),
        ];
        4
    } else {
        units[0] = lo(code >> 8);
        units[1] = lo(code);
        2
    };
    if E == UTF16LE {
        units.swap(0, 1);
        units.swap(2, 3);
    }
    // SAFETY: the engine passes `ONIGENC_CODE_TO_MBC_MAXLEN` bytes.
    unsafe { std::ptr::copy_nonoverlapping(units.as_ptr(), buf, n) };
    c_int::try_from(n).unwrap_or(INVALID_CODE_POINT_VALUE)
}

/// `utf16be_mbc_case_fold` / `utf16le_…` / `utf32be_…` / `utf32le_…`:
/// a code unit holding an ASCII character folds here, the rest by
/// `unicode.c`'s.
unsafe extern "C" fn utf16_32_mbc_case_fold<const E: usize>(
    flag: c_uint,
    pp: *mut *const u8,
    end: *const u8,
    fold: *mut u8,
) -> c_int {
    let width = if E == UTF32BE || E == UTF32LE { 4 } else { 2 };
    let ascii_at = if E == UTF16BE || E == UTF32BE {
        width - 1
    } else {
        0
    };
    // SAFETY: the engine passes `*pp` at a whole character and a buffer of
    // `ONIGENC_MBC_CASE_FOLD_MAXLEN` bytes.
    unsafe {
        let p = *pp;
        let unit = std::slice::from_raw_parts(p, width);
        if unit[ascii_at] < 0x80 && (0..width).all(|k| k == ascii_at || unit[k] == 0) {
            for (k, &b) in unit.iter().enumerate() {
                fold.add(k)
                    .write(if k == ascii_at { ascii_lower(b) } else { 0 });
            }
            *pp = p.add(width);
            return c_int::try_from(width).unwrap_or(2);
        }
        fold::mbc_case_fold(utf16_32::<E>(), flag, pp, end, fold)
    }
}

/// `utf16be_left_adjust_char_head` / `utf16le_…`: to a unit boundary, then
/// off the second half of a surrogate pair.
unsafe extern "C" fn utf16_left_adjust_char_head<const E: usize>(
    start: *const u8,
    s: *const u8,
) -> *mut u8 {
    if s.addr() <= start.addr() {
        return s.cast_mut();
    }
    let mut i = s.addr() - start.addr();
    if i % 2 == 1 {
        i -= 1;
    }
    let h = hi::<E>();
    // SAFETY: the engine passes `start <= s` inside the subject; C reads
    // the unit at `s` and the one before it.
    unsafe {
        if is_surrogate_second(*start.add(i + h))
            && i > 1
            && is_surrogate_first(*start.add(i - 2 + h))
        {
            i -= 2;
        }
        start.add(i).cast_mut()
    }
}

/// `utf32be_mbc_enc_len` / `utf32le_…`.
unsafe extern "C" fn utf32_mbc_enc_len(_p: *const u8) -> c_int {
    4
}

/// `onigenc_length_check_is_valid_mbc_string` for four-byte units.
unsafe extern "C" fn utf32_is_valid_mbc_string(p: *const u8, end: *const u8) -> c_int {
    let len = end.addr().saturating_sub(p.addr());
    c_int::from(len % 4 == 0)
}

/// The bytes of a UTF-32 unit, most significant first.
///
/// # Safety
/// `p` must point at four readable bytes.
unsafe fn utf32_unit<const E: usize>(p: *const u8) -> [u8; 4] {
    // SAFETY: the caller's guarantee.
    let mut b = unsafe { p.cast::<[u8; 4]>().read_unaligned() };
    if E == UTF32LE {
        b.reverse();
    }
    b
}

/// `utf32be_is_mbc_newline` / `utf32le_…`.
unsafe extern "C" fn utf32_is_mbc_newline<const E: usize>(p: *const u8, end: *const u8) -> c_int {
    if p.addr() + 3 >= end.addr() {
        return 0;
    }
    // SAFETY: four bytes before `end`.
    c_int::from(unsafe { utf32_unit::<E>(p) } == [0, 0, 0, b'\n'])
}

/// `utf32be_mbc_to_code` / `utf32le_…` (the top bit dropped).
unsafe extern "C" fn utf32_mbc_to_code<const E: usize>(p: *const u8, _end: *const u8) -> u32 {
    // SAFETY: the engine passes a whole character of the subject.
    let [top, b2, b1, b0] = unsafe { utf32_unit::<E>(p) };
    u32::from_be_bytes([top & 0x7f, b2, b1, b0])
}

/// `utf32be_code_to_mbclen` / `utf32le_…`.
unsafe extern "C" fn utf32_code_to_mbclen(_code: u32) -> c_int {
    4
}

/// `utf32be_code_to_mbc` / `utf32le_…`.
unsafe extern "C" fn utf32_code_to_mbc<const E: usize>(code: u32, buf: *mut u8) -> c_int {
    let bytes = if E == UTF32BE {
        code.to_be_bytes()
    } else {
        code.to_le_bytes()
    };
    // SAFETY: the engine passes `ONIGENC_CODE_TO_MBC_MAXLEN` bytes.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, 4) };
    4
}

/// `utf32be_left_adjust_char_head` / `utf32le_…`: to a unit boundary.
unsafe extern "C" fn utf32_left_adjust_char_head(start: *const u8, s: *const u8) -> *mut u8 {
    if s.addr() <= start.addr() {
        return s.cast_mut();
    }
    let rem = (s.addr() - start.addr()) % 4;
    // SAFETY: `s - rem` is at or after `start`.
    unsafe { s.sub(rem).cast_mut() }
}

#[cfg(all(test, feature = "onig-oracle"))]
mod tests {
    use super::super::tests::{apply_all, codes_by_str, property, FLAGS};
    use super::*;
    use std::ffi::CStr;

    fn pairs() -> [(usize, &'static EncodingType, &'static EncodingType); 5] {
        let c = |mbctype: usize| {
            // SAFETY: as in `super::super::tests::c_enc`.
            unsafe { &*super::super::super::c_encoding(mbctype).cast::<EncodingType>() }
        };
        [
            (1, &UTF8, c(1)),
            (2, &UTF16_BE, c(2)),
            (3, &UTF16_LE, c(3)),
            (4, &UTF32_BE, c(4)),
            (5, &UTF32_LE, c(5)),
        ]
    }

    /// Every code with a fold or folded to, alone and before "s"; and every
    /// multi-code fold in each spelling, the codes that fold to it, and
    /// each before "x", through the case-fold callbacks.
    #[test]
    fn unicode_case_folds_are_oniguruma_s() {
        let mut strings: Vec<Vec<u32>> = Vec::new();
        for code in fold::test_codes() {
            strings.push(vec![code]);
            strings.push(vec![code, u32::from(b's')]);
        }
        for (folded, unfolds) in fold::multi_code_folds() {
            for u in unfolds {
                strings.push(vec![u]);
                strings.push(vec![u, u32::from(b'x')]);
            }
            let spelled: Vec<Vec<u32>> = folded.iter().map(|&c| fold::spell(c)).collect();
            let mut combos: Vec<Vec<u32>> = vec![Vec::new()];
            for options in &spelled {
                combos = combos
                    .iter()
                    .flat_map(|s| {
                        options.iter().map(move |&c| {
                            let mut t = s.clone();
                            t.push(c);
                            t
                        })
                    })
                    .collect();
            }
            for combo in combos {
                let mut longer = combo.clone();
                longer.push(u32::from(b'x'));
                strings.push(combo);
                strings.push(longer);
            }
        }
        for (m, r, c) in pairs() {
            for s in &strings {
                let bytes: Vec<u8> = s.iter().flat_map(|&code| encode(r, code)).collect();
                let first = encode(r, s[0]);
                for flag in FLAGS {
                    assert_eq!(
                        codes_by_str(r, flag, &bytes),
                        codes_by_str(c, flag, &bytes),
                        "{m} {flag:x} {s:x?}"
                    );
                    assert_eq!(
                        fold(r, flag, &first),
                        fold(c, flag, &first),
                        "{m} {flag:x} {s:x?}"
                    );
                }
            }
        }
    }

    /// A count-then-pairs range list.
    ///
    /// # Safety
    /// `p` must point at one.
    unsafe fn range_list<'a>(p: *const u32) -> &'a [u32] {
        // SAFETY: the caller's guarantee.
        unsafe { std::slice::from_raw_parts(p, 1 + 2 * (*p as usize)) }
    }

    /// Every ctype's ranges, and every ctype of codes around each range's
    /// ends (and a sample of the rest), against `unicode.c`.
    #[test]
    fn unicode_ctypes_are_oniguruma_s() {
        for ctype in 0..700 {
            let (mut r, mut c): (*const u32, *const u32) = (std::ptr::null(), std::ptr::null());
            // SAFETY: places for the outputs.
            let (a, b) = unsafe {
                (
                    unicode_ctype_code_range(ctype, &raw mut r),
                    onigenc_unicode_ctype_code_range(ctype, &raw mut c),
                )
            };
            assert_eq!((a, r.is_null()), (b, c.is_null()), "{ctype}");
            let mut codes: Vec<u32> = (0..0x300).chain((0..0x11_0000).step_by(997)).collect();
            if !r.is_null() {
                // SAFETY: count-then-pairs lists.
                let (rl, cl) = unsafe { (range_list(r), range_list(c)) };
                assert_eq!(rl, cl, "{ctype}");
                for &end in &rl[1..] {
                    codes.extend([end.wrapping_sub(1), end, end + 1]);
                }
            }
            for code in codes {
                // SAFETY: plain values.
                unsafe {
                    assert_eq!(
                        unicode_is_code_ctype(code, ctype),
                        onigenc_unicode_is_code_ctype(code, ctype),
                        "{ctype} {code:x}"
                    );
                }
            }
        }
    }

    /// Every property name, in upper case, with separators, cut short and
    /// extended, in each encoding, against `unicode.c`.
    #[test]
    fn unicode_property_names_are_oniguruma_s() {
        let mut variants: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"x".to_vec(),
            b"\xc3\xa9".to_vec(),
            vec![b'a'; 60],
            vec![b'a'; 61],
            b"In Basic Latin".to_vec(),
            b"Script_Extensions=Latin".to_vec(),
        ];
        for (name, _) in &names::PROPERTY_NAMES {
            variants.push(name.to_vec());
            variants.push(name.to_ascii_uppercase());
            let mut spaced = Vec::new();
            for (i, &b) in name.iter().enumerate() {
                spaced.push(b);
                spaced.push(b" -_"[i % 3]);
            }
            variants.push(spaced);
            variants.push(name[..name.len() - 1].to_vec());
            let mut longer = name.to_vec();
            longer.push(b'x');
            variants.push(longer);
        }
        for (m, r, _) in pairs() {
            let enc = std::ptr::from_ref(r).cast_mut();
            for v in &variants {
                let mut s = Vec::new();
                for &b in v {
                    s.extend(encode(r, u32::from(b)));
                }
                let range = s.as_mut_ptr_range();
                // SAFETY: the name in the encoding, and the encoding.
                let (a, b) = unsafe {
                    (
                        unicode_property_name_to_ctype(enc, range.start, range.end),
                        onigenc_unicode_property_name_to_ctype(enc, range.start, range.end),
                    )
                };
                assert_eq!(a, b, "{m} {v:?}");
            }
        }
    }

    /// Each encoding's form of `code` (UTF-8 for UTF-8, ...).
    fn encode(e: &EncodingType, code: u32) -> Vec<u8> {
        let mut b = [0u8; 8];
        // SAFETY: an 8-byte buffer.
        let n = unsafe { (e.code_to_mbc)(code, b.as_mut_ptr()) };
        b[..usize::try_from(n.max(0)).unwrap()].to_vec()
    }

    fn fold(e: &EncodingType, flag: c_uint, s: &[u8]) -> (c_int, Vec<u8>, usize) {
        let mut p = s.as_ptr();
        let mut out = [0u8; 18];
        // SAFETY: `s` holds a whole character.
        let n = unsafe {
            (e.mbc_case_fold)(flag, &raw mut p, s.as_ptr().add(s.len()), out.as_mut_ptr())
        };
        let len = usize::try_from(n.max(0)).unwrap();
        (n, out[..len].to_vec(), p.addr() - s.as_ptr().addr())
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
            // UTF-16's `init` registers the callouts PHP never initialises.
            assert_eq!(c.init.is_some(), m == 2 || m == 3, "{m}");
            assert!(r.init.is_none() && c.is_initialized.is_none(), "{m}");
            for flag in FLAGS {
                assert_eq!(apply_all(r, flag), apply_all(c, flag), "{m}");
            }
            for name in [
                &b"Alpha"[..],
                b"Hiragana",
                b"Greek",
                b"L",
                b"Lu",
                b"In_Basic_Latin",
                b"Script_Extensions=Latin",
                b"alpha",
                b"Foo",
                b"",
            ] {
                // The name in the encoding's own form.
                let mut s = Vec::new();
                for &b in name {
                    s.extend(encode(r, u32::from(b)));
                }
                assert_eq!(property(r, &s), property(c, &s), "{m} {name:?}");
            }
            for ctype in [0, 1, 12, 14, 15, 16, 100, 500, 1000, 100_000] {
                let (mut rs, mut cs) = (7u32, 7u32);
                let (mut rr, mut cr): (*const u32, *const u32) =
                    (std::ptr::null(), std::ptr::null());
                // SAFETY: places for both outputs.
                let (a, b) = unsafe {
                    (
                        (r.get_ctype_code_range)(ctype, &raw mut rs, &raw mut rr),
                        (c.get_ctype_code_range)(ctype, &raw mut cs, &raw mut cr),
                    )
                };
                assert_eq!((a, rs, rr.is_null()), (b, cs, cr.is_null()), "{m} {ctype}");
                if !rr.is_null() {
                    // SAFETY: count-then-pairs lists.
                    let (rl, cl) = unsafe { (range_list(rr), range_list(cr)) };
                    assert_eq!(rl, cl, "{m} {ctype}");
                }
            }
        }
    }

    /// Every code point (and some past U+10FFFF): length, conversion both
    /// ways, case folding and the case-fold items of the character alone
    /// and before "s"/"S"/U+0130.
    #[test]
    fn code_callbacks_are_oniguruma_s() {
        let codes = (0..0x11_0000).filter(|&c| c < 0x3400 || c % 61 == 0 || c >= 0x10_fff0);
        let high = [
            0x11_0000,
            0x1f_ffff,
            0x20_0000,
            0x7fff_ffff,
            0x8000_0000,
            u32::MAX,
        ];
        for code in codes.chain(high) {
            for (m, r, c) in pairs() {
                // SAFETY: plain values.
                unsafe {
                    assert_eq!(
                        (r.code_to_mbclen)(code),
                        (c.code_to_mbclen)(code),
                        "{m} {code:x}"
                    );
                }
                let (re, ce) = (encode(r, code), encode(c, code));
                assert_eq!(re, ce, "{m} {code:x}");
                // A lone UTF-16 surrogate unit announces four bytes; the
                // byte test covers those.
                let lone_surrogate = (m == 2 || m == 3) && (0xd800..=0xdfff).contains(&code);
                if re.is_empty() || code > 0x10_ffff || lone_surrogate {
                    continue;
                }
                // SAFETY: `re` holds the whole character.
                unsafe {
                    let (p, end) = (re.as_ptr(), re.as_ptr().add(re.len()));
                    assert_eq!((r.mbc_enc_len)(p), (c.mbc_enc_len)(p), "{m} {code:x}");
                    assert_eq!(
                        (r.mbc_to_code)(p, end),
                        (c.mbc_to_code)(p, end),
                        "{m} {code:x}"
                    );
                    assert_eq!(
                        (r.is_valid_mbc_string)(p, end),
                        (c.is_valid_mbc_string)(p, end),
                        "{m} {code:x}"
                    );
                    assert_eq!((r.is_mbc_newline)(p, end), (c.is_mbc_newline)(p, end));
                }
                for flag in FLAGS {
                    assert_eq!(
                        fold(r, flag, &re),
                        fold(c, flag, &re),
                        "{m} {flag:x} {code:x}"
                    );
                    let mut s = re.clone();
                    for next in [u32::from(b's'), u32::from(b'S'), 0x130] {
                        s.truncate(re.len());
                        s.extend(encode(r, next));
                        assert_eq!(
                            codes_by_str(r, flag, &s),
                            codes_by_str(c, flag, &s),
                            "{m} {flag:x} {code:x} {next:x}"
                        );
                    }
                }
            }
        }
    }

    /// Every byte and byte pair, then strings of up to five bytes from a
    /// small alphabet at every position, through the byte-level callbacks.
    #[test]
    fn byte_callbacks_are_oniguruma_s() {
        const ALPHABET: [u8; 10] = [0x00, 0x0a, 0x41, 0x7f, 0x80, 0xbf, 0xc3, 0xd8, 0xdc, 0xf0];
        let mut strings: Vec<Vec<u8>> = Vec::new();
        let mut level: Vec<Vec<u8>> = vec![Vec::new()];
        for _ in 0..5 {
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
        for b in 0..=255u8 {
            for b2 in 0..=255u8 {
                strings.push(vec![b, b2]);
            }
        }
        for (m, r, c) in pairs() {
            for s in &strings {
                // Padding so the C code may read a whole character at the
                // end, as the engine allows it to.
                let mut padded = s.clone();
                padded.extend([0; 4]);
                let pp = padded.as_ptr();
                // SAFETY: `pp..end` is `s`; the reads C makes past `end`
                // (whole characters, the unit after a UTF-16LE position)
                // land in the padding.
                unsafe {
                    let end = pp.add(s.len());
                    assert_eq!(
                        (r.is_valid_mbc_string)(pp, end),
                        (c.is_valid_mbc_string)(pp, end),
                        "{m} {s:x?}"
                    );
                    assert_eq!((r.is_mbc_newline)(pp, end), (c.is_mbc_newline)(pp, end));
                    assert_eq!((r.mbc_enc_len)(pp), (c.mbc_enc_len)(pp), "{m} {s:x?}");
                    assert_eq!(
                        (r.mbc_to_code)(pp, end),
                        (c.mbc_to_code)(pp, end),
                        "{m} {s:x?}"
                    );
                    for i in 0..s.len() {
                        let at = pp.add(i);
                        assert_eq!(
                            (r.left_adjust_char_head)(pp, at),
                            (c.left_adjust_char_head)(pp, at),
                            "{m} {s:x?} {i}"
                        );
                    }
                    assert_eq!(
                        (r.is_allowed_reverse_match)(pp, end),
                        (c.is_allowed_reverse_match)(pp, end)
                    );
                }
            }
        }
    }
}
