// Derived from Oniguruma 6.9.9 src/koi8_r.c, src/iso8859_1.c ... iso8859_16.c
// (all but iso8859_12.c, which does not exist), src/ascii.c and the
// single-byte helpers of src/regenc.c.
//   Copyright (c) 2002-2020  K.Kosako (iso8859_6.c, iso8859_8.c, iso8859_11.c
//   and ascii.c: 2002-2019)
//   All rights reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause
//! Oniguruma's single-byte encodings, KOI8-R, ISO-8859-1 to 16 and
//! US-ASCII, as Rust `OnigEncodingType` statics that `onig_new` is given in
//! place of the library's own (`mbctype` 11 to 27 of
//! [`crate::mbregex::ENC_NAME_MAP`]); the multibyte encodings that carry no
//! Unicode data are in [`mb`], the Unicode ones in [`uni`].
//!
//! Each of the seventeen is a ctype table, a lower-case table and a list of
//! case-fold pairs (`onig_enc_tables.rs`, dumped from the linked library by
//! `gen/gen_onig_enc.c`), behind the callbacks every one of them shares in
//! C: `regenc.c`'s `onigenc_single_byte_*`, `onigenc_apply_all_case_fold_with_map`
//! and `onigenc_get_case_fold_codes_by_str_with_map`, and the
//! `mbc_case_fold`/`is_code_ctype` each file repeats.  The encodings whose C
//! case folding is ASCII-only (ISO-8859-6, 8 and 11 and US-ASCII use
//! `onigenc_ascii_mbc_case_fold` and friends) have an ASCII lower-case table
//! and no pairs, which those helpers turn into the same results; ISO-8859-1's
//! hand-written `get_case_fold_codes_by_str` is the map helper written out.
//! US-ASCII's `init`, which registers the built-in callouts (`(*FAIL)`,
//! `(*MAX{n})`, ...), is left out: PHP never runs it (`onig_init()` is
//! `onig_initialize(0, 0)`, which initialises no encoding, and `onig_new`
//! initialises none), so those names are unknown with either.
//! The tests compare every callback with the C encoding's.
//!
//! `unsafe`: Oniguruma calls these through C function pointers with raw
//! pointers into the pattern or subject; each function states what the
//! engine guarantees about them.  The engine never writes an encoding, so
//! the statics are immutable.

use std::ffi::{c_char, c_int, c_uint, c_void, CStr};

#[rustfmt::skip]
#[path = "onig_enc_tables.rs"]
mod tables;

#[path = "onig_enc_mb.rs"]
pub(super) mod mb;

#[path = "onig_enc_uni.rs"]
pub(super) mod uni;

/// `ONIGENC_CASE_FOLD_ASCII_ONLY`.
const ASCII_ONLY: c_uint = 1;
/// `INTERNAL_ONIGENC_CASE_FOLD_MULTI_CHAR`.
const MULTI_CHAR: c_uint = 1 << 30;
/// `ONIGERR_INVALID_CODE_POINT_VALUE`.
const INVALID_CODE_POINT_VALUE: c_int = -400;
/// `ONIGERR_INVALID_CHAR_PROPERTY_NAME`.
const INVALID_CHAR_PROPERTY_NAME: c_int = -223;
/// `ONIG_NO_SUPPORT_CONFIG`.
const NO_SUPPORT_CONFIG: c_int = -2;
/// The `mbctype` of the first encoding here (KOI8-R).
pub(super) const FIRST: usize = 11;

/// One encoding's data (`<enc>_CtypeTable`, `<enc>_ToLowerCaseTable`,
/// `CaseFoldMap` and the `ess_tsett_flag` its helpers are given).
pub(super) struct Table {
    name: &'static CStr,
    flag: c_uint,
    /// Bit `t` is `is_code_ctype(c, t)`.
    ctype: [u16; 256],
    lower: [u8; 256],
    /// `(from, to)`, upper case first.
    map: &'static [(u8, u8)],
    /// Whether U+00DF folds to "ss" (`ess_tsett_flag`).
    ess: bool,
}

/// `OnigCaseFoldCodeItem`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct CaseFoldCodeItem {
    byte_len: c_int,
    code_len: c_int,
    code: [u32; 3],
}

/// `OnigApplyAllCaseFoldFunc`.
type ApplyAllCaseFoldFunc =
    unsafe extern "C" fn(from: u32, to: *mut u32, to_len: c_int, arg: *mut c_void) -> c_int;

/// `OnigEncodingType`, field for field.
#[repr(C)]
pub(super) struct EncodingType {
    mbc_enc_len: unsafe extern "C" fn(*const u8) -> c_int,
    name: *const c_char,
    max_enc_len: c_int,
    min_enc_len: c_int,
    is_mbc_newline: unsafe extern "C" fn(*const u8, *const u8) -> c_int,
    mbc_to_code: unsafe extern "C" fn(*const u8, *const u8) -> u32,
    code_to_mbclen: unsafe extern "C" fn(u32) -> c_int,
    code_to_mbc: unsafe extern "C" fn(u32, *mut u8) -> c_int,
    mbc_case_fold: unsafe extern "C" fn(c_uint, *mut *const u8, *const u8, *mut u8) -> c_int,
    apply_all_case_fold: unsafe extern "C" fn(c_uint, ApplyAllCaseFoldFunc, *mut c_void) -> c_int,
    get_case_fold_codes_by_str:
        unsafe extern "C" fn(c_uint, *const u8, *const u8, *mut CaseFoldCodeItem) -> c_int,
    property_name_to_ctype: unsafe extern "C" fn(*mut EncodingType, *mut u8, *mut u8) -> c_int,
    is_code_ctype: unsafe extern "C" fn(u32, c_uint) -> c_int,
    get_ctype_code_range: unsafe extern "C" fn(c_uint, *mut u32, *mut *const u32) -> c_int,
    left_adjust_char_head: unsafe extern "C" fn(*const u8, *const u8) -> *mut u8,
    is_allowed_reverse_match: unsafe extern "C" fn(*const u8, *const u8) -> c_int,
    init: Option<unsafe extern "C" fn() -> c_int>,
    is_initialized: Option<unsafe extern "C" fn() -> c_int>,
    is_valid_mbc_string: unsafe extern "C" fn(*const u8, *const u8) -> c_int,
    flag: c_uint,
    sb_range: u32,
    index: c_int,
    /// Rust-only: the table `mbc_enc_len` reads, where it is one (see
    /// `Encoding::mbc_enc_len_table`).
    mbc_enc_len_table: Option<&'static [u8; 256]>,
}

// SAFETY: every field is immutable after initialisation (the engine only
// reads encodings) and `name` points at a static C string.
unsafe impl Sync for EncodingType {}

/// The encodings, in `ENC_NAME_MAP` order from [`FIRST`] (KOI8-R) to
/// US-ASCII.
pub(super) static ENCODINGS: [EncodingType; 17] = [
    single_byte::<0>(),
    single_byte::<1>(),
    single_byte::<2>(),
    single_byte::<3>(),
    single_byte::<4>(),
    single_byte::<5>(),
    single_byte::<6>(),
    single_byte::<7>(),
    single_byte::<8>(),
    single_byte::<9>(),
    single_byte::<10>(),
    single_byte::<11>(),
    single_byte::<12>(),
    single_byte::<13>(),
    single_byte::<14>(),
    single_byte::<15>(),
    single_byte::<16>(),
];

/// The `OnigEncodingType` initialiser every single-byte file has.
const fn single_byte<const E: usize>() -> EncodingType {
    EncodingType {
        mbc_enc_len,
        name: tables::TABLES[E].name.as_ptr(),
        max_enc_len: 1,
        min_enc_len: 1,
        is_mbc_newline,
        mbc_to_code,
        code_to_mbclen,
        code_to_mbc,
        mbc_case_fold: mbc_case_fold::<E>,
        apply_all_case_fold: apply_all_case_fold::<E>,
        get_case_fold_codes_by_str: get_case_fold_codes_by_str::<E>,
        property_name_to_ctype,
        is_code_ctype: is_code_ctype::<E>,
        get_ctype_code_range,
        left_adjust_char_head,
        is_allowed_reverse_match,
        init: None,
        is_initialized: None,
        is_valid_mbc_string,
        flag: tables::TABLES[E].flag,
        sb_range: 0,
        index: 0,
        mbc_enc_len_table: None,
    }
}

/// `onigenc_single_byte_mbc_enc_len`.
unsafe extern "C" fn mbc_enc_len(_p: *const u8) -> c_int {
    1
}

/// `onigenc_is_mbc_newline_0x0a`.
unsafe extern "C" fn is_mbc_newline(p: *const u8, end: *const u8) -> c_int {
    // SAFETY: the engine passes a range of the subject; `p` is read only
    // when it is before `end`.
    c_int::from(p < end && unsafe { *p } == b'\n')
}

/// `onigenc_single_byte_mbc_to_code`.
unsafe extern "C" fn mbc_to_code(p: *const u8, _end: *const u8) -> u32 {
    // SAFETY: the engine passes `p < end` of the subject or pattern.
    u32::from(unsafe { *p })
}

/// `onigenc_single_byte_code_to_mbclen`.
unsafe extern "C" fn code_to_mbclen(code: u32) -> c_int {
    if code < 0x100 {
        1
    } else {
        INVALID_CODE_POINT_VALUE
    }
}

/// `onigenc_single_byte_code_to_mbc`.
unsafe extern "C" fn code_to_mbc(code: u32, buf: *mut u8) -> c_int {
    // SAFETY: the engine passes a buffer of `ONIGENC_CODE_TO_MBC_MAXLEN`
    // bytes.
    unsafe { buf.write(code.to_le_bytes()[0]) };
    1
}

/// Each file's `mbc_case_fold` (`onigenc_ascii_mbc_case_fold` for the
/// ASCII-only ones, whose table changes no byte at or above 0x80).
unsafe extern "C" fn mbc_case_fold<const E: usize>(
    flag: c_uint,
    pp: *mut *const u8,
    _end: *const u8,
    lower: *mut u8,
) -> c_int {
    let t = &tables::TABLES[E];
    // SAFETY: the engine passes `*pp < end` and a buffer of
    // `ONIGENC_MBC_CASE_FOLD_MAXLEN` (18) bytes.
    unsafe {
        let p = *pp;
        let c = *p;
        *pp = p.add(1);
        if t.ess && c == 0xdf && flag & MULTI_CHAR != 0 {
            lower.write(b's');
            lower.add(1).write(b's');
            return 2;
        }
        lower.write(if flag & ASCII_ONLY == 0 || c < 0x80 {
            t.lower[usize::from(c)]
        } else {
            c
        });
    }
    1
}

/// `onigenc_apply_all_case_fold_with_map` over the encoding's pairs: the
/// ASCII letters both ways (`onigenc_ascii_apply_all_case_fold`), then,
/// unless the fold is ASCII-only, each pair both ways and U+00DF to "ss".
unsafe extern "C" fn apply_all_case_fold<const E: usize>(
    flag: c_uint,
    f: ApplyAllCaseFoldFunc,
    arg: *mut c_void,
) -> c_int {
    let t = &tables::TABLES[E];
    let both_ways = |from: u32, to: u32| {
        let mut code = to;
        // SAFETY: `f` and `arg` are the engine's callback and its
        // argument; `code` outlives the call.
        let r = unsafe { f(from, &raw mut code, 1, arg) };
        if r != 0 {
            return r;
        }
        code = from;
        // SAFETY: as above.
        unsafe { f(to, &raw mut code, 1, arg) }
    };
    for up in u32::from(b'A')..=u32::from(b'Z') {
        let r = both_ways(up, up + 0x20);
        if r != 0 {
            return r;
        }
    }
    if flag & ASCII_ONLY != 0 {
        return 0;
    }
    for &(from, to) in t.map {
        let r = both_ways(u32::from(from), u32::from(to));
        if r != 0 {
            return r;
        }
    }
    if t.ess {
        // `ss_apply_all_case_fold`.
        let mut ss = [u32::from(b's'); 2];
        // SAFETY: as above; `ss` holds the two codes.
        return unsafe { f(0xdf, ss.as_mut_ptr(), 2, arg) };
    }
    0
}

/// Writes `items[n]`: the fields C sets, and no others.
///
/// # Safety
/// `items` must have room for `n + 1` items.
unsafe fn put(items: *mut CaseFoldCodeItem, n: usize, byte_len: c_int, codes: &[u32]) {
    // SAFETY: the caller's guarantee.
    unsafe {
        let it = items.add(n);
        (*it).byte_len = byte_len;
        (*it).code_len = c_int::try_from(codes.len()).unwrap_or(1);
        for (i, &c) in codes.iter().enumerate() {
            (*it).code[i] = c;
        }
    }
}

/// `onigenc_get_case_fold_codes_by_str_with_map`.
unsafe extern "C" fn get_case_fold_codes_by_str<const E: usize>(
    flag: c_uint,
    p: *const u8,
    end: *const u8,
    items: *mut CaseFoldCodeItem,
) -> c_int {
    const SA: [u8; 2] = *b"Ss";
    let t = &tables::TABLES[E];
    let not_ascii_only = flag & ASCII_ONLY == 0;
    // SAFETY: the engine passes `p < end` and room for
    // `ONIGENC_GET_CASE_FOLD_CODES_MAX_NUM` (13) items; the second byte is
    // read only when it is before `end`.
    unsafe {
        let c = *p;
        let next = if end.addr() > p.addr() + 1 {
            Some(*p.add(1))
        } else {
            None
        };
        if c.is_ascii_alphabetic() {
            if t.ess
                && not_ascii_only
                && (c == b'S' || c == b's')
                && matches!(next, Some(b'S' | b's'))
            {
                let second = next.unwrap_or_default();
                put(items, 0, 2, &[0xdf]);
                let mut n = 1;
                for i in SA {
                    for j in SA {
                        if i == c && j == second {
                            continue;
                        }
                        put(items, n, 2, &[u32::from(i), u32::from(j)]);
                        n += 1;
                    }
                }
                return 4;
            }
            put(items, 0, 1, &[u32::from(c ^ 0x20)]);
            return 1;
        }
        if c == 0xdf && t.ess && not_ascii_only {
            for (n, (a, b)) in [(b's', b's'), (b'S', b'S'), (b's', b'S'), (b'S', b's')]
                .into_iter()
                .enumerate()
            {
                put(items, n, 1, &[u32::from(a), u32::from(b)]);
            }
            return 4;
        }
        if !not_ascii_only {
            return 0;
        }
        for &(from, to) in t.map {
            if c == from {
                put(items, 0, 1, &[u32::from(to)]);
                return 1;
            }
            if c == to {
                put(items, 0, 1, &[u32::from(from)]);
                return 1;
            }
        }
    }
    0
}

/// `onigenc_minimum_property_name_to_ctype`: the POSIX bracket names, case
/// sensitive.
unsafe extern "C" fn property_name_to_ctype(
    _enc: *mut EncodingType,
    p: *mut u8,
    end: *mut u8,
) -> c_int {
    const PBS: [(&[u8], c_int); 14] = [
        (b"Alnum", 13),
        (b"Alpha", 1),
        (b"Blank", 2),
        (b"Cntrl", 3),
        (b"Digit", 4),
        (b"Graph", 5),
        (b"Lower", 6),
        (b"Print", 7),
        (b"Punct", 8),
        (b"Space", 9),
        (b"Upper", 10),
        (b"XDigit", 11),
        (b"ASCII", 14),
        (b"Word", 12),
    ];
    let len = end.addr().saturating_sub(p.addr());
    if len == 0 {
        return INVALID_CHAR_PROPERTY_NAME;
    }
    // SAFETY: the engine passes the name `p..end` inside the pattern.
    let name = unsafe { std::slice::from_raw_parts(p.cast_const(), len) };
    PBS.iter()
        .find(|(n, _)| *n == name)
        .map_or(INVALID_CHAR_PROPERTY_NAME, |&(_, t)| t)
}

/// Each file's `is_code_ctype`.
unsafe extern "C" fn is_code_ctype<const E: usize>(code: u32, ctype: c_uint) -> c_int {
    let t = &tables::TABLES[E];
    match usize::try_from(code) {
        Ok(c) if c < 256 && ctype < 16 => c_int::from(t.ctype[c] & (1 << ctype) != 0),
        _ => 0,
    }
}

/// `onigenc_not_support_get_ctype_code_range`.
unsafe extern "C" fn get_ctype_code_range(
    _ctype: c_uint,
    _sb_out: *mut u32,
    _ranges: *mut *const u32,
) -> c_int {
    NO_SUPPORT_CONFIG
}

/// `onigenc_single_byte_left_adjust_char_head`.
unsafe extern "C" fn left_adjust_char_head(_start: *const u8, s: *const u8) -> *mut u8 {
    s.cast_mut()
}

/// `onigenc_always_true_is_allowed_reverse_match`.
unsafe extern "C" fn is_allowed_reverse_match(_p: *const u8, _end: *const u8) -> c_int {
    1
}

/// `onigenc_always_true_is_valid_mbc_string`.
unsafe extern "C" fn is_valid_mbc_string(_p: *const u8, _end: *const u8) -> c_int {
    1
}

// SAFETY: as for `Sync`: the tables are never written, and `name` points at
// a static C string.
unsafe impl Send for EncodingType {}

/// Bytes the callbacks may read from a character's first byte: a whole
/// character (4 bytes at most), the unit after a UTF-16LE position, and
/// for `get_case_fold_codes_by_str` up to three characters.
const READ_AHEAD: usize = 16;

/// Calls `f(p, end)` on the first `n` bytes of `p` (`n <= p.len()`), the
/// end clipped to `limit` (enough for what the callback examines), where
/// the callback may read up to [`READ_AHEAD`] bytes past that end, as C's
/// callbacks read whole characters of the subject past the end they are
/// given (then its NUL terminator).  When `p` is too short for that, the
/// bytes are copied into a zero-padded buffer first.
fn with_slice<R>(
    bytes: &[u8],
    len: usize,
    limit: usize,
    call: impl FnOnce(*const u8, *const u8) -> R,
) -> R {
    let len = len.min(bytes.len()).min(limit);
    if bytes.len() >= len + READ_AHEAD {
        let start = bytes.as_ptr();
        return call(start, start.wrapping_add(len));
    }
    let mut buf = [0u8; 2 * READ_AHEAD + 8];
    let copied = bytes.len().min(len + READ_AHEAD);
    if len + READ_AHEAD <= buf.len() {
        buf[..copied].copy_from_slice(&bytes[..copied]);
        let start = buf.as_ptr();
        return call(start, start.wrapping_add(len));
    }
    let mut owned = bytes[..copied].to_vec();
    owned.resize(len + READ_AHEAD, 0);
    let start = owned.as_ptr();
    call(start, start.wrapping_add(len))
}

/// What a single-character callback examines past its first byte.
const ONE_CHAR: usize = 8;

/// Ferroni's [`ferroni::regenc::Encoding`] over a C-layout encoding table:
/// each method calls the function the table holds, on pointers made from
/// the slices ferroni passes (see [`with_slice`]).
///
/// `unsafe`: every call states the contract the callback's own comment
/// asks of the engine (a live range of the pattern or subject, room for
/// the outputs), which the slices and local buffers here meet.
impl ferroni::regenc::Encoding for EncodingType {
    fn mbc_enc_len(&self, p: &[u8]) -> usize {
        // SAFETY: `with_slice` gives a live range with read-ahead room.
        let n = with_slice(p, p.len(), ONE_CHAR, |a, _| unsafe {
            (self.mbc_enc_len)(a)
        });
        usize::try_from(n).unwrap_or(1).max(1)
    }

    fn mbc_enc_len_table(&self) -> Option<&'static [u8; 256]> {
        self.mbc_enc_len_table
    }

    fn name(&self) -> &str {
        // SAFETY: `name` points at a static NUL-terminated string.
        unsafe { CStr::from_ptr(self.name) }.to_str().unwrap_or("")
    }

    fn max_enc_len(&self) -> usize {
        usize::try_from(self.max_enc_len).unwrap_or(1)
    }

    fn min_enc_len(&self) -> usize {
        usize::try_from(self.min_enc_len).unwrap_or(1)
    }

    fn is_mbc_newline(&self, p: &[u8], end: usize) -> bool {
        // SAFETY: as in `mbc_enc_len`.
        with_slice(p, end, ONE_CHAR, |a, b| unsafe {
            (self.is_mbc_newline)(a, b)
        }) != 0
    }

    fn mbc_to_code(&self, p: &[u8], end: usize) -> u32 {
        if p.is_empty() {
            return 0;
        }
        // SAFETY: as in `mbc_enc_len`.
        with_slice(p, end, ONE_CHAR, |a, b| unsafe { (self.mbc_to_code)(a, b) })
    }

    fn code_to_mbclen(&self, code: u32) -> i32 {
        // SAFETY: a plain value.
        unsafe { (self.code_to_mbclen)(code) }
    }

    fn code_to_mbc(&self, code: u32, buf: &mut [u8]) -> i32 {
        let mut out = [0u8; 8];
        // SAFETY: `out` holds `ONIGENC_CODE_TO_MBC_MAXLEN` (7) bytes.
        let n = unsafe { (self.code_to_mbc)(code, out.as_mut_ptr()) };
        if let Ok(len) = usize::try_from(n) {
            let len = len.min(buf.len()).min(out.len());
            buf[..len].copy_from_slice(&out[..len]);
        }
        n
    }

    fn mbc_case_fold(
        &self,
        flag: u32,
        pp: &mut usize,
        end: usize,
        source: &[u8],
        fold_buf: &mut [u8],
    ) -> i32 {
        let at = *pp;
        let Some(p) = source.get(at..).filter(|p| !p.is_empty()) else {
            return 0;
        };
        let mut out = [0u8; 18];
        let (n, used) = with_slice(p, end.saturating_sub(at), ONE_CHAR, |a, b| {
            let mut q = a;
            // SAFETY: `a < b` is a live range with read-ahead room, `out`
            // holds `ONIGENC_MBC_CASE_FOLD_MAXLEN` (18) bytes.
            let n = unsafe { (self.mbc_case_fold)(flag, &raw mut q, b, out.as_mut_ptr()) };
            (n, q.addr().saturating_sub(a.addr()))
        });
        *pp = at + used.min(p.len());
        if let Ok(len) = usize::try_from(n) {
            let len = len.min(fold_buf.len()).min(out.len());
            fold_buf[..len].copy_from_slice(&out[..len]);
        }
        n
    }

    fn apply_all_case_fold(&self, flag: u32, f: &mut dyn FnMut(u32, &[u32]) -> i32) -> i32 {
        /// The C callback: forwards to the closure behind `arg`.
        unsafe extern "C" fn forward(
            from: u32,
            to: *mut u32,
            to_len: c_int,
            arg: *mut c_void,
        ) -> c_int {
            // SAFETY: `arg` is the `&mut &mut dyn FnMut` below, live for
            // the enumeration; the encodings pass `to_len` codes at `to`.
            unsafe {
                let f = &mut *arg.cast::<&mut dyn FnMut(u32, &[u32]) -> i32>();
                let to = std::slice::from_raw_parts(to, usize::try_from(to_len).unwrap_or(0));
                f(from, to)
            }
        }
        let mut f = f;
        // SAFETY: `forward` reads `arg` as `f`, which outlives the call.
        unsafe { (self.apply_all_case_fold)(flag, forward, (&raw mut f).cast()) }
    }

    fn get_case_fold_codes_by_str(
        &self,
        flag: u32,
        p: &[u8],
        end: usize,
        items: &mut [ferroni::oniguruma::OnigCaseFoldCodeItem],
    ) -> i32 {
        if p.is_empty() {
            return 0;
        }
        let mut out = [CaseFoldCodeItem::default(); 13];
        // SAFETY: a live range with read-ahead room; `out` holds
        // `ONIGENC_GET_CASE_FOLD_CODES_MAX_NUM` (13) items.
        let n = with_slice(p, end, READ_AHEAD, |a, b| unsafe {
            (self.get_case_fold_codes_by_str)(flag, a, b, out.as_mut_ptr())
        });
        let count = usize::try_from(n).unwrap_or(0).min(out.len());
        for (dst, src) in items.iter_mut().zip(&out[..count]) {
            dst.byte_len = src.byte_len;
            dst.code_len = src.code_len;
            dst.code = src.code;
        }
        n
    }

    fn property_name_to_ctype(&self, p: &[u8]) -> i32 {
        let mut name = p.to_vec();
        name.extend([0; READ_AHEAD]);
        let start = name.as_mut_ptr();
        let table = std::ptr::from_ref(self).cast_mut();
        // SAFETY: `start..start + p.len()` is the name, padded; the callback
        // only reads the table it is given.
        unsafe { (self.property_name_to_ctype)(table, start, start.add(p.len())) }
    }

    fn is_code_ctype(&self, code: u32, ctype: u32) -> bool {
        // SAFETY: plain values.
        unsafe { (self.is_code_ctype)(code, ctype) != 0 }
    }

    fn get_ctype_code_range(&self, ctype: u32, sb_out: &mut u32) -> Option<&'static [u32]> {
        let mut ranges: *const u32 = std::ptr::null();
        // SAFETY: both outputs are live places.
        let r = unsafe { (self.get_ctype_code_range)(ctype, sb_out, &raw mut ranges) };
        if r != 0 || ranges.is_null() {
            return None;
        }
        // SAFETY: every list the encodings hand out is a static `[u32]` that
        // starts with its number of ranges, followed by that many
        // (from, to) pairs.
        let list = unsafe {
            let n = usize::try_from(*ranges).unwrap_or(0);
            std::slice::from_raw_parts(ranges, 1 + 2 * n)
        };
        // Ferroni takes the pairs alone.
        Some(&list[1..])
    }

    fn left_adjust_char_head(&self, start: usize, s: usize, data: &[u8]) -> usize {
        if s <= start || start >= data.len() {
            return s;
        }
        let call = |d: &[u8]| {
            let base = d.as_ptr();
            // SAFETY: `start < s` lie in `d`, which holds a byte at `s` (or
            // is padded there); the callbacks read between them and a
            // character's bytes from there on.
            let head = unsafe { (self.left_adjust_char_head)(base.add(start), base.add(s)) };
            head.addr().saturating_sub(base.addr())
        };
        if s + READ_AHEAD <= data.len() {
            return call(data);
        }
        let mut padded = data[..s.min(data.len())].to_vec();
        padded.resize(s + READ_AHEAD, 0);
        if s < data.len() {
            let k = data.len().min(s + READ_AHEAD);
            padded[s..k].copy_from_slice(&data[s..k]);
        }
        call(&padded).min(s)
    }

    fn is_allowed_reverse_match(&self, p: &[u8]) -> bool {
        // SAFETY: as in `mbc_enc_len`.
        with_slice(p, p.len(), ONE_CHAR, |a, b| unsafe {
            (self.is_allowed_reverse_match)(a, b)
        }) != 0
    }

    fn is_valid_mbc_string(&self, s: &[u8]) -> bool {
        let mut v = s.to_vec();
        v.extend([0; READ_AHEAD]);
        let start = v.as_ptr();
        // SAFETY: `start..start + s.len()` is `s`, padded for read-ahead.
        unsafe { (self.is_valid_mbc_string)(start, start.add(s.len())) != 0 }
    }

    fn flag(&self) -> u32 {
        self.flag
    }

    fn sb_range(&self) -> u32 {
        self.sb_range
    }

    fn index(&self) -> i32 {
        self.index
    }
}

#[cfg(all(test, feature = "onig-oracle"))]
mod tests {
    use super::*;

    /// The C encoding of `mbctype`, read through the same layout.
    fn c_enc(mbctype: usize) -> &'static EncodingType {
        // SAFETY: `c_encoding` gives the address of one of the library's
        // `OnigEncodingType` statics, which `EncodingType` mirrors field for
        // field; the library never writes them.
        unsafe { &*super::super::c_encoding(mbctype).cast::<EncodingType>() }
    }

    pub(super) const FLAGS: [c_uint; 4] = [0, ASCII_ONLY, MULTI_CHAR, ASCII_ONLY | MULTI_CHAR];

    fn fold(e: &EncodingType, flag: c_uint, c: u8) -> (c_int, Vec<u8>) {
        let input = [c];
        let mut p = input.as_ptr();
        let mut out = [0u8; 18];
        // SAFETY: one byte of input and an 18-byte buffer, as the engine
        // gives.
        let n =
            unsafe { (e.mbc_case_fold)(flag, &raw mut p, input.as_ptr().add(1), out.as_mut_ptr()) };
        assert_eq!(p.addr(), input.as_ptr().addr() + 1);
        (n, out[..usize::try_from(n).unwrap()].to_vec())
    }

    unsafe extern "C" fn record(from: u32, to: *mut u32, to_len: c_int, arg: *mut c_void) -> c_int {
        // SAFETY: `arg` is the `Vec` `apply_all` passes; `to` holds
        // `to_len` codes.
        unsafe {
            let calls = &mut *arg.cast::<Vec<(u32, Vec<u32>)>>();
            let to = std::slice::from_raw_parts(to, usize::try_from(to_len).unwrap());
            calls.push((from, to.to_vec()));
        }
        0
    }

    pub(super) fn apply_all(e: &EncodingType, flag: c_uint) -> (c_int, Vec<(u32, Vec<u32>)>) {
        let mut calls: Vec<(u32, Vec<u32>)> = Vec::new();
        // SAFETY: `record` reads `arg` as this `Vec`.
        let r = unsafe { (e.apply_all_case_fold)(flag, record, (&raw mut calls).cast()) };
        (r, calls)
    }

    pub(super) fn codes_by_str(e: &EncodingType, flag: c_uint, s: &[u8]) -> Vec<(c_int, Vec<u32>)> {
        let mut items = [CaseFoldCodeItem::default(); 13];
        // SAFETY: `s` is not empty; 13 items as the engine gives.
        let n = unsafe {
            (e.get_case_fold_codes_by_str)(
                flag,
                s.as_ptr(),
                s.as_ptr().add(s.len()),
                items.as_mut_ptr(),
            )
        };
        items[..usize::try_from(n).unwrap()]
            .iter()
            .map(|it| {
                (
                    it.byte_len,
                    it.code[..usize::try_from(it.code_len).unwrap()].to_vec(),
                )
            })
            .collect()
    }

    pub(super) fn property(e: &EncodingType, name: &[u8]) -> c_int {
        let mut buf = name.to_vec();
        let p = buf.as_mut_ptr();
        let ptr = std::ptr::from_ref(e).cast_mut();
        // SAFETY: `p..p + len` is the name.
        unsafe { (e.property_name_to_ctype)(ptr, p, p.add(name.len())) }
    }

    /// `mbc_case_fold` and `get_case_fold_codes_by_str` for every byte, alone
    /// and before the bytes the sharp-s rules look at, under each flag.
    #[test]
    fn case_folds_are_oniguruma_s() {
        for (i, r) in ENCODINGS.iter().enumerate() {
            let c = c_enc(FIRST + i);
            for b in 0..=255u8 {
                for flag in FLAGS {
                    assert_eq!(fold(r, flag, b), fold(c, flag, b), "{i} {flag:x} {b:02x}");
                    assert_eq!(
                        codes_by_str(r, flag, &[b]),
                        codes_by_str(c, flag, &[b]),
                        "{i} {flag:x} {b:02x}"
                    );
                    for b2 in [b'S', b's', b'a', b'Z', 0xdf, 0xff] {
                        assert_eq!(
                            codes_by_str(r, flag, &[b, b2]),
                            codes_by_str(c, flag, &[b, b2]),
                            "{i} {flag:x} {b:02x} {b2:02x}"
                        );
                    }
                }
            }
        }
    }

    /// `onigenc_minimum_property_name_to_ctype`'s names, and near misses.
    #[test]
    fn property_names_are_oniguruma_s() {
        const NAMES: [&[u8]; 21] = [
            b"Alnum",
            b"Alpha",
            b"Blank",
            b"Cntrl",
            b"Digit",
            b"Graph",
            b"Lower",
            b"Print",
            b"Punct",
            b"Space",
            b"Upper",
            b"XDigit",
            b"ASCII",
            b"Word",
            b"alnum",
            b"Alnu",
            b"Alnumx",
            b"W",
            b"",
            b"Hiragana",
            b"XDIGIT",
        ];
        for (i, r) in ENCODINGS.iter().enumerate() {
            let c = c_enc(FIRST + i);
            for prop in NAMES {
                assert_eq!(property(r, prop), property(c, prop), "{i} {prop:?}");
            }
        }
    }

    #[test]
    fn encodings_are_oniguruma_s() {
        for (i, r) in ENCODINGS.iter().enumerate() {
            let mbctype = FIRST + i;
            let c = c_enc(mbctype);
            // SAFETY: both names are static C strings.
            let (rn, cn) = unsafe { (CStr::from_ptr(r.name), CStr::from_ptr(c.name)) };
            assert_eq!(rn, cn);
            let name = rn.to_string_lossy();
            assert_eq!(
                (r.max_enc_len, r.min_enc_len, r.flag, r.sb_range, r.index),
                (c.max_enc_len, c.min_enc_len, c.flag, c.sb_range, c.index),
                "{name}"
            );
            // ASCII's `init` registers the built-in callouts; PHP never runs
            // it (`onig_init()` initialises no encoding, and `onig_new` none).
            assert_eq!(c.init.is_none(), mbctype != 27, "{name}");
            assert!(c.is_initialized.is_none(), "{name}");
            let nl = *b"\n";
            for b in 0..=255u8 {
                let s = [b];
                let (p, end) = (s.as_ptr(), s.as_ptr().wrapping_add(1));
                // SAFETY: `p..end` is one byte; `p..p` is empty and not read.
                unsafe {
                    assert_eq!((r.mbc_enc_len)(p), (c.mbc_enc_len)(p));
                    assert_eq!((r.is_mbc_newline)(p, end), (c.is_mbc_newline)(p, end));
                    assert_eq!((r.is_mbc_newline)(p, p), (c.is_mbc_newline)(p, p));
                    assert_eq!((r.mbc_to_code)(p, end), (c.mbc_to_code)(p, end));
                    assert_eq!(
                        (r.left_adjust_char_head)(nl.as_ptr(), p),
                        (c.left_adjust_char_head)(nl.as_ptr(), p)
                    );
                    assert_eq!(
                        (r.is_allowed_reverse_match)(p, end),
                        (c.is_allowed_reverse_match)(p, end)
                    );
                    assert_eq!(
                        (r.is_valid_mbc_string)(p, end),
                        (c.is_valid_mbc_string)(p, end)
                    );
                }
            }
            for code in [0, 0x41, 0xff, 0x100, 0x1ff, 0xffff, u32::MAX] {
                let (mut rb, mut cb) = ([0u8; 7], [0u8; 7]);
                // SAFETY: buffers of `ONIGENC_CODE_TO_MBC_MAXLEN` bytes.
                unsafe {
                    assert_eq!((r.code_to_mbclen)(code), (c.code_to_mbclen)(code));
                    assert_eq!(
                        (r.code_to_mbc)(code, rb.as_mut_ptr()),
                        (c.code_to_mbc)(code, cb.as_mut_ptr())
                    );
                }
                assert_eq!(rb, cb);
                for ctype in 0..20 {
                    // SAFETY: plain values.
                    unsafe {
                        assert_eq!(
                            (r.is_code_ctype)(code, ctype),
                            (c.is_code_ctype)(code, ctype),
                            "{name} {code:x} {ctype}"
                        );
                    }
                }
            }
            for code in 0..300 {
                for ctype in 0..16 {
                    // SAFETY: plain values.
                    unsafe {
                        assert_eq!(
                            (r.is_code_ctype)(code, ctype),
                            (c.is_code_ctype)(code, ctype),
                            "{name} {code:x} {ctype}"
                        );
                    }
                }
            }
            for flag in FLAGS {
                assert_eq!(apply_all(r, flag), apply_all(c, flag), "{name} {flag:x}");
            }
            let mut sb = 0u32;
            let mut ranges: *const u32 = std::ptr::null();
            // SAFETY: the outputs are not written by either.
            unsafe {
                assert_eq!(
                    (r.get_ctype_code_range)(1, &raw mut sb, &raw mut ranges),
                    (c.get_ctype_code_range)(1, &raw mut sb, &raw mut ranges)
                );
            }
        }
    }

    /// The callback's non-zero result stops the enumeration and is
    /// returned, at the same call as in C.
    #[test]
    fn apply_all_case_fold_stops_where_c_does() {
        unsafe extern "C" fn stop_at(_: u32, _: *mut u32, _: c_int, arg: *mut c_void) -> c_int {
            // SAFETY: `arg` is the counter below.
            let left = unsafe { &mut *arg.cast::<i32>() };
            *left -= 1;
            if *left == 0 {
                7
            } else {
                0
            }
        }
        for (i, r) in ENCODINGS.iter().enumerate() {
            let c = c_enc(FIRST + i);
            for n in [1, 2, 52, 53, 60, 200] {
                let (mut rl, mut cl) = (n, n);
                // SAFETY: `stop_at` reads `arg` as the counter.
                let (rr, cr) = unsafe {
                    (
                        (r.apply_all_case_fold)(0, stop_at, (&raw mut rl).cast()),
                        (c.apply_all_case_fold)(0, stop_at, (&raw mut cl).cast()),
                    )
                };
                assert_eq!((rr, rl), (cr, cl), "{i} {n}");
            }
        }
    }
}
