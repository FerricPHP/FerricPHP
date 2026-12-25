// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2 2.9.14's `xmlParseCharEncoding`, for checking
//! [`crate::port::encoding`] against it.

use std::ffi::{c_char, c_int};

use super::c_string;
use super::oracle_lib::{c, c_call};

pub(crate) fn parse_char_encoding(name: &[u8]) -> i32 {
    let s = c_string(name);
    // SAFETY: valid C string.
    unsafe { c_call!(c(), xmlParseCharEncoding(s.as_ptr() => *const c_char) -> c_int) }
}
