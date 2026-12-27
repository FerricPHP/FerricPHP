// Derived from Oniguruma 6.9.9 src/unicode.c (onigenc_unicode_mbc_case_fold,
// apply_case_fold1/2/3, onigenc_unicode_apply_all_case_fold,
// onigenc_unicode_get_case_fold_codes_by_str) over the data of
// src/unicode_fold_data.c and the lookups of src/unicode_unfold_key.c,
// src/unicode_fold1_key.c, src/unicode_fold2_key.c and src/unicode_fold3_key.c.
//   Copyright (c) 2002-2020  K.Kosako (unicode.c)
//   Copyright (c) 2017-2023  K.Kosako (the fold data and lookups)
//   All rights reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause
//! `unicode.c`'s case folding, for the Unicode encodings of [`super`].
//!
//! The data is `onig_unicode_fold_data.rs`, dumped through the library by
//! `gen/gen_onig_unicode_fold.c`: the fold arrays as they are, and each
//! gperf lookup as the table of every key it finds, searched here.
//! `USE_UNICODE_CASE_FOLD_TURKISH_AZERI` is not defined, so the locale
//! entries at the end of each array always apply.
//!
//! `unsafe`: the engine passes raw character buffers, as in [`super`].

use std::ffi::{c_int, c_uint, c_void};

use super::super::{
    put, ApplyAllCaseFoldFunc, CaseFoldCodeItem, EncodingType, ASCII_ONLY, MULTI_CHAR,
};

/// Reuses ferroni's identical Oniguruma 6.9.9 Unicode case-fold tables rather
/// than embedding a second copy in `php-mbstring`.
mod data {
    pub(super) use ferroni::unicode::fold_data::{
        FOLD1_KEY as FOLD1, FOLD2_KEY as FOLD2, FOLD3_KEY as FOLD3,
        FOLDS1_END_INDEX as FOLDS1_END, FOLDS1_NORMAL_END_INDEX as FOLDS1_NORMAL_END,
        FOLDS2_END_INDEX as FOLDS2_END, FOLDS2_NORMAL_END_INDEX as FOLDS2_NORMAL_END,
        FOLDS3_NORMAL_END_INDEX as FOLDS3_NORMAL_END, UNFOLD_KEY as UNFOLD,
        UNICODE_FOLDS1 as FOLDS1, UNICODE_FOLDS2 as FOLDS2, UNICODE_FOLDS3 as FOLDS3,
    };
}

use data::{FOLDS1, FOLDS2, FOLDS3};

/// `onigenc_unicode_unfold_key`: the index and fold length of the fold
/// `code` has.
fn unfold_key(code: u32) -> Option<(usize, usize)> {
    data::UNFOLD
        .binary_search_by_key(&code, |&(c, _, _)| c)
        .ok()
        .map(|i| {
            (
                usize::try_from(data::UNFOLD[i].1).unwrap_or(0),
                usize::from(data::UNFOLD[i].2),
            )
        })
}

/// `onigenc_unicode_fold1_key`: the index of the one-code fold `code` is.
fn fold1_key(code: u32) -> Option<usize> {
    data::FOLD1
        .binary_search_by_key(&code, |&(c, _)| c)
        .ok()
        .map(|i| usize::from(data::FOLD1[i].1))
}

/// `onigenc_unicode_fold2_key`.
fn fold2_key(codes: [u32; 2]) -> Option<usize> {
    data::FOLD2
        .iter()
        .find(|(k, _)| *k == codes)
        .map(|&(_, i)| usize::from(i))
}

/// `onigenc_unicode_fold3_key`.
fn fold3_key(codes: [u32; 3]) -> Option<usize> {
    data::FOLD3
        .iter()
        .find(|(k, _)| *k == codes)
        .map(|&(_, i)| usize::from(i))
}

/// The count at `a[i]` as an index.
fn count(a: &[u32], i: usize) -> usize {
    usize::try_from(a[i]).unwrap_or_default()
}

/// A byte length from the encoding as an offset.
fn offset(len: c_int) -> usize {
    usize::try_from(len).unwrap_or_default()
}

/// `onigenc_unicode_mbc_case_fold`.
///
/// # Safety
/// As the encoding's `mbc_case_fold`: `*pp` before `end` at a whole
/// character, `fold` with room for `ONIGENC_MBC_CASE_FOLD_MAXLEN` bytes.
pub(super) unsafe fn mbc_case_fold(
    enc: &EncodingType,
    flag: c_uint,
    pp: *mut *const u8,
    end: *const u8,
    fold: *mut u8,
) -> c_int {
    let not_ascii_only = flag & ASCII_ONLY == 0;
    // SAFETY: the caller's guarantee; the encoding reads one character.
    unsafe {
        let p = *pp;
        let code = (enc.mbc_to_code)(p, end);
        let len = (enc.mbc_enc_len)(p);
        *pp = p.add(offset(len));
        if not_ascii_only || code < 0x80 {
            if let Some((index, fold_len)) = unfold_key(code) {
                if fold_len == 1 {
                    if not_ascii_only || FOLDS1[index] < 0x80 {
                        return (enc.code_to_mbc)(FOLDS1[index], fold);
                    }
                } else {
                    let codes = if fold_len == 2 {
                        &FOLDS2[index..index + 2]
                    } else {
                        &FOLDS3[index..index + 3]
                    };
                    let mut out = fold;
                    let mut rlen = 0;
                    for &c in codes {
                        let n = (enc.code_to_mbc)(c, out);
                        out = out.add(offset(n));
                        rlen += n;
                    }
                    return rlen;
                }
            }
        }
        std::ptr::copy_nonoverlapping(p, fold, offset(len));
        len
    }
}

/// `apply_case_fold1`.
fn apply_case_fold1(
    flag: c_uint,
    from: usize,
    to: usize,
    f: ApplyAllCaseFoldFunc,
    arg: *mut c_void,
) -> c_int {
    let ascii_only = flag & ASCII_ONLY != 0;
    let mut i = from;
    while i < to {
        let mut fold = FOLDS1[i];
        if ascii_only && fold >= 0x80 {
            break;
        }
        let n = count(&FOLDS1, i + 1);
        let unfolds = &FOLDS1[i + 2..i + 2 + n];
        for (j, &u) in unfolds.iter().enumerate() {
            if ascii_only && u >= 0x80 {
                continue;
            }
            let mut unfold = u;
            // SAFETY: the engine's callback and argument; each `to` points
            // at a local code.
            unsafe {
                let r = f(fold, &raw mut unfold, 1, arg);
                if r != 0 {
                    return r;
                }
                let r = f(unfold, &raw mut fold, 1, arg);
                if r != 0 {
                    return r;
                }
                for &u2 in &unfolds[..j] {
                    if ascii_only && u2 >= 0x80 {
                        continue;
                    }
                    let mut other = u2;
                    let r = f(unfold, &raw mut other, 1, arg);
                    if r != 0 {
                        return r;
                    }
                    let r = f(other, &raw mut unfold, 1, arg);
                    if r != 0 {
                        return r;
                    }
                }
            }
        }
        i += 2 + n;
    }
    0
}

/// `apply_case_fold2` and `apply_case_fold3`: the entries of `folds`, each
/// `W` fold codes, a count and the unfolds.
fn apply_case_fold_n<const W: usize>(
    folds: &[u32],
    from: usize,
    to: usize,
    f: ApplyAllCaseFoldFunc,
    arg: *mut c_void,
) -> c_int {
    let width = c_int::try_from(W).unwrap_or_default();
    let mut i = from;
    while i < to {
        let mut fold = [0u32; W];
        fold.copy_from_slice(&folds[i..i + W]);
        let n = count(folds, i + W);
        let unfolds = &folds[i + W + 1..i + W + 1 + n];
        for (j, &u) in unfolds.iter().enumerate() {
            let mut unfold = u;
            // SAFETY: the engine's callback and argument; each `to` points
            // at local codes.
            unsafe {
                let r = f(unfold, fold.as_mut_ptr(), width, arg);
                if r != 0 {
                    return r;
                }
                for &u2 in &unfolds[..j] {
                    let mut other = u2;
                    let r = f(unfold, &raw mut other, 1, arg);
                    if r != 0 {
                        return r;
                    }
                    let r = f(other, &raw mut unfold, 1, arg);
                    if r != 0 {
                        return r;
                    }
                }
            }
        }
        i += W + 1 + n;
    }
    0
}

/// `onigenc_unicode_apply_all_case_fold`.
pub(super) unsafe extern "C" fn apply_all_case_fold(
    flag: c_uint,
    f: ApplyAllCaseFoldFunc,
    arg: *mut c_void,
) -> c_int {
    let r = apply_case_fold1(flag, 0, data::FOLDS1_NORMAL_END, f, arg);
    if r != 0 {
        return r;
    }
    let r = apply_case_fold1(flag, data::FOLDS1_NORMAL_END, data::FOLDS1_END, f, arg);
    if r != 0 {
        return r;
    }
    if flag & MULTI_CHAR == 0 {
        return 0;
    }
    let r = apply_case_fold_n::<2>(&FOLDS2, 0, data::FOLDS2_NORMAL_END, f, arg);
    if r != 0 {
        return r;
    }
    let r = apply_case_fold_n::<2>(&FOLDS2, data::FOLDS2_NORMAL_END, data::FOLDS2_END, f, arg);
    if r != 0 {
        return r;
    }
    apply_case_fold_n::<3>(&FOLDS3, 0, data::FOLDS3_NORMAL_END, f, arg)
}

/// The fold of `code` if it has a one-code one, else `code`.
fn simple_fold(code: u32) -> u32 {
    match unfold_key(code) {
        Some((index, 1)) => FOLDS1[index],
        _ => code,
    }
}

/// Each code of a multi-code fold with the codes that fold to it:
/// `cs[k][..ncs[k]]` (`cs[fn]` and `ncs[fn]` in C).
fn spellings<const W: usize>(fold: &[u32]) -> ([[u32; 4]; W], [usize; W]) {
    let mut cs = [[0u32; 4]; W];
    let mut ncs = [1usize; W];
    for k in 0..W {
        cs[k][0] = fold[k];
        if let Some(s) = fold1_key(fold[k]) {
            let m = count(&FOLDS1, s + 1);
            cs[k][1..=m].copy_from_slice(&FOLDS1[s + 2..s + 2 + m]);
            ncs[k] += m;
        }
    }
    (cs, ncs)
}

/// `onigenc_unicode_get_case_fold_codes_by_str`.
///
/// # Safety
/// As the encoding's `get_case_fold_codes_by_str`: `p` before `end` at a
/// whole character, `items` with room for
/// `ONIGENC_GET_CASE_FOLD_CODES_MAX_NUM` items.
#[allow(clippy::too_many_lines)]
pub(super) unsafe fn get_case_fold_codes_by_str(
    enc: &EncodingType,
    flag: c_uint,
    p: *const u8,
    end: *const u8,
    items: *mut CaseFoldCodeItem,
) -> c_int {
    let not_ascii_only = flag & ASCII_ONLY == 0;
    let mut n = 0;
    // SAFETY: the caller's guarantee; the encoding reads whole characters,
    // each only when it starts before `end`, and the items written stay
    // within the 13 the engine provides, as in C.
    unsafe {
        let mut emit = |byte_len: c_int, codes: &[u32]| {
            put(items, n, byte_len, codes);
            n += 1;
        };
        let code = (enc.mbc_to_code)(p, end);
        if !not_ascii_only && code >= 0x80 {
            return 0;
        }
        let len = (enc.mbc_enc_len)(p);
        let mut orig = [code, 0, 0];
        let mut lens = [len, 0, 0];
        let mut p = p.add(offset(len));
        let buk1 = unfold_key(orig[0]);
        let mut codes = [simple_fold(orig[0]), 0, 0];

        if flag & MULTI_CHAR != 0 && p.addr() < end.addr() {
            orig[1] = (enc.mbc_to_code)(p, end);
            let len = (enc.mbc_enc_len)(p);
            lens[1] = lens[0] + len;
            codes[1] = simple_fold(orig[1]);
            p = p.add(offset(len));
            if p.addr() < end.addr() {
                orig[2] = (enc.mbc_to_code)(p, end);
                let len = (enc.mbc_enc_len)(p);
                lens[2] = lens[1] + len;
                codes[2] = simple_fold(orig[2]);
                if let Some(index) = fold3_key(codes) {
                    let m = count(&FOLDS3, index + 3);
                    for &u in &FOLDS3[index + 4..index + 4 + m] {
                        emit(lens[2], &[u]);
                    }
                    let (cs, ncs) = spellings::<3>(&FOLDS3[index..index + 3]);
                    for &a in &cs[0][..ncs[0]] {
                        for &b in &cs[1][..ncs[1]] {
                            for &c in &cs[2][..ncs[2]] {
                                if [a, b, c] == orig {
                                    continue;
                                }
                                emit(lens[2], &[a, b, c]);
                            }
                        }
                    }
                    return c_int::try_from(n).unwrap_or_default();
                }
            }
            if let Some(index) = fold2_key([codes[0], codes[1]]) {
                let m = count(&FOLDS2, index + 2);
                for &u in &FOLDS2[index + 3..index + 3 + m] {
                    emit(lens[1], &[u]);
                }
                let (cs, ncs) = spellings::<2>(&FOLDS2[index..index + 2]);
                for &a in &cs[0][..ncs[0]] {
                    for &b in &cs[1][..ncs[1]] {
                        if a == orig[0] && b == orig[1] {
                            continue;
                        }
                        emit(lens[1], &[a, b]);
                    }
                }
                return c_int::try_from(n).unwrap_or_default();
            }
        }

        // fold1:
        match buk1 {
            Some((index, 1)) => {
                let fold = FOLDS1[index];
                if not_ascii_only || fold < 0x80 {
                    emit(lens[0], &[fold]);
                }
                let m = count(&FOLDS1, index + 1);
                for &u in &FOLDS1[index + 2..index + 2 + m] {
                    if u != orig[0] && (not_ascii_only || u < 0x80) {
                        emit(lens[0], &[u]);
                    }
                }
            }
            Some((index, 2)) if flag & MULTI_CHAR != 0 => {
                let m = count(&FOLDS2, index + 2);
                for &u in &FOLDS2[index + 3..index + 3 + m] {
                    if u != orig[0] {
                        emit(lens[0], &[u]);
                    }
                }
                let (cs, ncs) = spellings::<2>(&FOLDS2[index..index + 2]);
                for &a in &cs[0][..ncs[0]] {
                    for &b in &cs[1][..ncs[1]] {
                        emit(lens[0], &[a, b]);
                    }
                }
            }
            Some((index, _)) if flag & MULTI_CHAR != 0 => {
                let m = count(&FOLDS3, index + 3);
                for &u in &FOLDS3[index + 4..index + 4 + m] {
                    if u != orig[0] {
                        emit(lens[0], &[u]);
                    }
                }
                let (cs, ncs) = spellings::<3>(&FOLDS3[index..index + 3]);
                for &a in &cs[0][..ncs[0]] {
                    for &b in &cs[1][..ncs[1]] {
                        for &c in &cs[2][..ncs[2]] {
                            emit(lens[0], &[a, b, c]);
                        }
                    }
                }
            }
            Some(_) => {}
            None => {
                if let Some(index) = fold1_key(orig[0]) {
                    let m = count(&FOLDS1, index + 1);
                    for &u in &FOLDS1[index + 2..index + 2 + m] {
                        if not_ascii_only || u < 0x80 {
                            emit(lens[0], &[u]);
                        }
                    }
                }
            }
        }
    }
    c_int::try_from(n).unwrap_or_default()
}

/// Every code `unfold_key` or `fold1_key` knows, for the tests.
#[cfg(all(test, feature = "onig-oracle"))]
pub(super) fn test_codes() -> impl Iterator<Item = u32> {
    data::UNFOLD
        .iter()
        .map(|&(c, _, _)| c)
        .chain(data::FOLD1.iter().map(|&(c, _)| c))
}

/// Every multi-code fold with the codes that fold to it, for the tests.
#[cfg(all(test, feature = "onig-oracle"))]
pub(super) fn multi_code_folds() -> Vec<(Vec<u32>, Vec<u32>)> {
    let mut out = Vec::new();
    for (folds, width, end) in [
        (&FOLDS2[..], 2, data::FOLDS2_END),
        (&FOLDS3[..], 3, FOLDS3.len()),
    ] {
        let mut i = 0;
        while i < end {
            let n = count(folds, i + width);
            out.push((
                folds[i..i + width].to_vec(),
                folds[i + width + 1..i + width + 1 + n].to_vec(),
            ));
            i += width + 1 + n;
        }
    }
    out
}

/// `code` and the codes that fold to it, for the tests.
#[cfg(all(test, feature = "onig-oracle"))]
pub(super) fn spell(code: u32) -> Vec<u32> {
    let (cs, ncs) = spellings::<1>(&[code]);
    cs[0][..ncs[0]].to_vec()
}

#[cfg(all(test, feature = "onig-oracle"))]
mod tests {
    use super::*;

    #[repr(C)]
    struct ByUnfoldKey {
        code: u32,
        index: i16,
        fold_len: i16,
    }

    // SAFETY: `regenc.h`'s declarations; `libonig.so.5` exports them, the
    // arrays with the sizes `nm -S` shows.
    unsafe extern "C" {
        static OnigUnicodeFolds1: [u32; 4218];
        static OnigUnicodeFolds2: [u32; 265];
        static OnigUnicodeFolds3: [u32; 72];
        fn onigenc_unicode_unfold_key(code: u32) -> *const ByUnfoldKey;
        fn onigenc_unicode_fold1_key(codes: *const u32) -> c_int;
        fn onigenc_unicode_fold2_key(codes: *const u32) -> c_int;
        fn onigenc_unicode_fold3_key(codes: *const u32) -> c_int;
    }

    fn c_index(i: c_int) -> Option<usize> {
        usize::try_from(i).ok()
    }

    /// The arrays and every lookup, against the library's.
    #[test]
    fn fold_data_is_oniguruma_s() {
        // SAFETY: the library's static arrays.
        unsafe {
            assert_eq!(FOLDS1, OnigUnicodeFolds1);
            assert_eq!(FOLDS2, OnigUnicodeFolds2);
            assert_eq!(FOLDS3, OnigUnicodeFolds3);
        }
        for code in (0..0x11_0000).chain([0x11_0000, u32::MAX]) {
            // SAFETY: plain values; the result is a static entry or null.
            let (unfold, fold1) = unsafe {
                let buk = onigenc_unicode_unfold_key(code);
                let unfold = buk.as_ref().map(|b| {
                    (
                        usize::try_from(b.index).unwrap(),
                        usize::try_from(b.fold_len).unwrap(),
                    )
                });
                (unfold, c_index(onigenc_unicode_fold1_key(&raw const code)))
            };
            assert_eq!(unfold_key(code), unfold, "{code:x}");
            assert_eq!(fold1_key(code), fold1, "{code:x}");
        }
        let mut pairs: Vec<[u32; 2]> = FOLDS2.windows(2).map(|w| [w[0], w[1]]).collect();
        pairs.extend([[0x66, 0x66], [0x66, 0x67], [0, 0], [0x73, 0x73]]);
        for codes in pairs {
            // SAFETY: two codes.
            let c = unsafe { c_index(onigenc_unicode_fold2_key(codes.as_ptr())) };
            assert_eq!(fold2_key(codes), c, "{codes:x?}");
        }
        let triples = FOLDS3.windows(3).map(|w| [w[0], w[1], w[2]]);
        for codes in triples.chain([[0x66, 0x66, 0x66], [0, 0, 0]]) {
            // SAFETY: three codes.
            let c = unsafe { c_index(onigenc_unicode_fold3_key(codes.as_ptr())) };
            assert_eq!(fold3_key(codes), c, "{codes:x?}");
        }
    }
}
