// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `uscript_getCode()`: the scripts of a locale (through its likely
//! subtags), which the spoof checker's allowed locales read.

use crate::error::UErrorCode;
use crate::ffi;

/// `uscript_getCode(name_or_locale, fillIn[30], 30, st)` → the codes.
pub fn code(name_or_locale: &[u8], st: &mut UErrorCode) -> Vec<i32> {
    let c = std::ffi::CString::new(name_or_locale).unwrap_or_default();
    let mut codes = [0i32; 30];
    // SAFETY: c is NUL-terminated; codes has room for 30 entries.
    let n = unsafe { ffi::uscript_getCode(c.as_ptr(), codes.as_mut_ptr(), 30, st) };
    if st.is_failure() {
        return Vec::new();
    }
    codes[..usize::try_from(n).unwrap_or(0).min(30)].to_vec()
}
