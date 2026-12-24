// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2's own character-class functions, for checking
//! [`crate::port::chvalid`] against them.

use crate::ffi;

macro_rules! class {
    ($name:ident, $c:ident) => {
        pub(crate) fn $name(v: u32) -> bool {
            // SAFETY: a pure function of its argument.
            unsafe { ffi::$c(v) != 0 }
        }
    };
}

class!(is_char, xmlIsChar);
class!(is_blank, xmlIsBlank);
class!(is_base_char, xmlIsBaseChar);
class!(is_ideographic, xmlIsIdeographic);
class!(is_digit, xmlIsDigit);
class!(is_combining, xmlIsCombining);
class!(is_extender, xmlIsExtender);
