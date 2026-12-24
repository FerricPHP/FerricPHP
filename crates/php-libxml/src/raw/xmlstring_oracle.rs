// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2's own UTF-8 string helpers, for checking
//! [`crate::port::xmlstring`] against them.

use super::{c_string, ensure_init, take_xml_string};
use crate::ffi;

pub(crate) fn strlen(s: &[u8]) -> i32 {
    ensure_init();
    let c = c_string(s);
    // SAFETY: valid C string.
    unsafe { ffi::xmlUTF8Strlen(c.as_ptr().cast()) }
}

pub(crate) fn strsize(s: &[u8], len: i32) -> i32 {
    ensure_init();
    let c = c_string(s);
    // SAFETY: valid C string; the C code stops at its NUL.
    unsafe { ffi::xmlUTF8Strsize(c.as_ptr().cast(), len) }
}

pub(crate) fn strndup(s: &[u8], len: i32) -> Option<Vec<u8>> {
    ensure_init();
    let c = c_string(s);
    // SAFETY: valid C string; the result is ours to free.
    unsafe { take_xml_string(ffi::xmlUTF8Strndup(c.as_ptr().cast(), len)) }
}

pub(crate) fn strpos(s: &[u8], pos: i32) -> Option<usize> {
    ensure_init();
    let c = c_string(s);
    // SAFETY: valid C string; the result points into it or is NULL.
    unsafe {
        let p = ffi::xmlUTF8Strpos(c.as_ptr().cast(), pos);
        (!p.is_null()).then(|| usize::try_from(p.offset_from(c.as_ptr().cast::<u8>())).unwrap_or(0))
    }
}

pub(crate) fn strsub(s: &[u8], start: i32, len: i32) -> Option<Vec<u8>> {
    ensure_init();
    let c = c_string(s);
    // SAFETY: valid C string; the result is ours to free.
    unsafe { take_xml_string(ffi::xmlUTF8Strsub(c.as_ptr().cast(), start, len)) }
}

/// `xmlGetUTF8Char` over all of `s` (which may hold no NUL).
pub(crate) fn get_utf8_char(s: &[u8]) -> Option<(u32, usize)> {
    ensure_init();
    let mut buf = s.to_vec();
    buf.push(0);
    let mut len = i32::try_from(s.len()).unwrap_or(0);
    // SAFETY: `buf` holds `len` readable bytes and a NUL.
    let c = unsafe { ffi::xmlGetUTF8Char(buf.as_ptr(), &raw mut len) };
    (c >= 0).then(|| {
        (
            u32::try_from(c).unwrap_or(0),
            usize::try_from(len).unwrap_or(0),
        )
    })
}
