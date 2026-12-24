// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2's own `xmlParseCharEncoding`, for checking
//! [`crate::port::encoding`] against it.

use super::c_string;
use crate::ffi;

pub(crate) fn parse_char_encoding(name: &[u8]) -> i32 {
    let c = c_string(name);
    // SAFETY: valid C string.
    unsafe { ffi::xmlParseCharEncoding(c.as_ptr()) }
}
