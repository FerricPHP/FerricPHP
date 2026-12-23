// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The current `LC_NUMERIC` decimal point, as PHP's formatters read it
//! through `LCONV_DECIMAL_POINT` (`main/snprintf.c`, `main/spprintf.c`,
//! `ext/standard/formatted_print.c`; `localeconv_decimal_point()` in
//! `ext/standard/string.c`).
//!
//! The locale only changes through `setlocale()`, so instead of calling
//! `localeconv()` on every `%f` this crate keeps a copy of
//! `*localeconv()->decimal_point` that the `setlocale()` binding refreshes
//! after each call (and at request shutdown, when PHP restores the "C"
//! locale). The copy is the thread's, as the locale is on the PHP threads
//! of a server; in the C locale it is `b'.'`.

use std::cell::{Cell, RefCell};

thread_local! {
    static DECIMAL_POINT: Cell<u8> = const { Cell::new(b'.') };
    static CTYPE_IS_C: Cell<bool> = const { Cell::new(true) };
    static CTYPE_NAME: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

/// `LCONV_DECIMAL_POINT`: the first byte of the current locale's
/// `localeconv()->decimal_point` (`b'.'` until [`set_decimal_point`] is
/// called with something else).
#[inline]
#[must_use]
pub fn decimal_point() -> u8 {
    DECIMAL_POINT.get()
}

/// Records the C library's current `*localeconv()->decimal_point`. Called
/// by the `setlocale()` binding after the locale changed.
#[inline]
pub fn set_decimal_point(dp: u8) {
    DECIMAL_POINT.set(dp);
}

/// Whether `LC_CTYPE` is currently a C/POSIX locale (cached by `setlocale()`
/// and request shutdown so `ext/pcre` avoids asking the C library on every
/// `preg_*` call).
#[inline]
#[must_use]
pub fn ctype_is_c() -> bool {
    CTYPE_IS_C.get()
}

/// The `LC_CTYPE` locale's name when it is not a C locale.
#[must_use]
pub fn ctype_name() -> Option<Vec<u8>> {
    CTYPE_NAME.with_borrow(Clone::clone)
}

/// Records the `LC_CTYPE` locale after `setlocale()` or a request reset:
/// its name, or `None` for a C locale.
pub fn set_ctype_name(name: Option<Vec<u8>>) {
    CTYPE_IS_C.set(name.is_none());
    CTYPE_NAME.set(name);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_and_restore() {
        let before = decimal_point();
        assert_eq!(before, b'.');
        set_decimal_point(b',');
        assert_eq!(decimal_point(), b',');
        set_decimal_point(before);
        assert_eq!(decimal_point(), b'.');
    }
}
