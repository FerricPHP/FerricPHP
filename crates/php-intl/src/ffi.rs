// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The C-shaped types the crate kept from its former ICU binding.
//!
//! ICU is no longer linked: nothing here calls C. `UParseError` keeps
//! ICU's layout and field names because the pattern parsers fill it and
//! php-src's `intl_parse_error_to_string()` port reads it.
#![allow(non_snake_case)]

/// `UChar` — one UTF-16 code unit.
pub type UChar = u16;

/// `UParseError`.
#[derive(Debug, Clone, Copy, Default)]
pub struct UParseError {
    /// The line of the error, or 0.
    pub line: i32,
    /// The offset of the error within the line (or the text), or -1.
    pub offset: i32,
    /// Up to 15 units before the error, NUL-terminated.
    pub preContext: [UChar; 16],
    /// Up to 15 units from the error on, NUL-terminated.
    pub postContext: [UChar; 16],
}
