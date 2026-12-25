// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2 2.9.14's UTF-8 string helpers, for checking
//! [`crate::port::xmlstring`] against them.

use std::ffi::c_int;

use super::c_string;
use super::oracle_lib::{c, c_call};

pub(crate) fn strlen(s: &[u8]) -> i32 {
    let cs = c_string(s);
    // SAFETY: valid C string.
    unsafe { c_call!(c(), xmlUTF8Strlen(cs.as_ptr().cast() => *const u8) -> c_int) }
}

pub(crate) fn strsize(s: &[u8], len: i32) -> i32 {
    let cs = c_string(s);
    // SAFETY: valid C string; the C code stops at its NUL.
    unsafe { c_call!(c(), xmlUTF8Strsize(cs.as_ptr().cast() => *const u8, len => c_int) -> c_int) }
}

pub(crate) fn strndup(s: &[u8], len: i32) -> Option<Vec<u8>> {
    let cs = c_string(s);
    // SAFETY: valid C string; the result is the library's to free.
    unsafe {
        c().take(
            c_call!(c(), xmlUTF8Strndup(cs.as_ptr().cast() => *const u8, len => c_int) -> *mut u8),
        )
    }
}

pub(crate) fn strpos(s: &[u8], pos: i32) -> Option<usize> {
    let cs = c_string(s);
    // SAFETY: valid C string; the result points into it or is NULL.
    unsafe {
        let p =
            c_call!(c(), xmlUTF8Strpos(cs.as_ptr().cast() => *const u8, pos => c_int) -> *const u8);
        (!p.is_null())
            .then(|| usize::try_from(p.offset_from(cs.as_ptr().cast::<u8>())).unwrap_or(0))
    }
}

pub(crate) fn strsub(s: &[u8], start: i32, len: i32) -> Option<Vec<u8>> {
    let cs = c_string(s);
    // SAFETY: valid C string; the result is the library's to free.
    unsafe {
        c().take(c_call!(c(), xmlUTF8Strsub(cs.as_ptr().cast() => *const u8, start => c_int, len => c_int) -> *mut u8))
    }
}

/// `xmlGetUTF8Char` over all of `s` (which may hold no NUL).
pub(crate) fn get_utf8_char(s: &[u8]) -> Option<(u32, usize)> {
    let mut buf = s.to_vec();
    buf.push(0);
    let mut len = i32::try_from(s.len()).unwrap_or(0);
    // SAFETY: `buf` holds `len` readable bytes and a NUL.
    let ch = unsafe {
        c_call!(c(), xmlGetUTF8Char(buf.as_ptr() => *const u8, &raw mut len => *mut c_int) -> c_int)
    };
    (ch >= 0).then(|| {
        (
            u32::try_from(ch).unwrap_or(0),
            usize::try_from(len).unwrap_or(0),
        )
    })
}
