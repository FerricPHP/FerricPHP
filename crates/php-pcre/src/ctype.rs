// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The C library's `<ctype.h>` answers under the calling thread's
//! `LC_CTYPE` locale: what `pcre2_maketables()` (`tables.rs`) builds a
//! locale's character tables from. The only `unsafe` code of the crate.

/// What `<ctype.h>` says about one byte under the calling thread's
/// `LC_CTYPE` locale: the input of `pcre2_maketables()` (`tables.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CType {
    /// `tolower()`.
    pub(crate) lower: i32,
    /// `toupper()`.
    pub(crate) upper: i32,
    /// The classes the byte is in, as the bits below.
    classes: u16,
}

impl CType {
    pub(crate) const DIGIT: u16 = 1;
    pub(crate) const UPPER: u16 = 1 << 1;
    pub(crate) const LOWER: u16 = 1 << 2;
    pub(crate) const ALNUM: u16 = 1 << 3;
    pub(crate) const ALPHA: u16 = 1 << 4;
    pub(crate) const SPACE: u16 = 1 << 5;
    pub(crate) const XDIGIT: u16 = 1 << 6;
    pub(crate) const GRAPH: u16 = 1 << 7;
    pub(crate) const PRINT: u16 = 1 << 8;
    pub(crate) const PUNCT: u16 = 1 << 9;
    pub(crate) const CNTRL: u16 = 1 << 10;

    /// Whether the byte is in `class` (one of the bits above).
    pub(crate) fn has(self, class: u16) -> bool {
        self.classes & class != 0
    }
}

/// Asks the C library about byte `c`, as `pcre2_maketables()` does.
pub(crate) fn ctype(c: u8) -> CType {
    type Class = unsafe extern "C" fn(libc::c_int) -> libc::c_int;
    let i = libc::c_int::from(c);
    let probes: [(Class, u16); 11] = [
        (libc::isdigit, CType::DIGIT),
        (libc::isupper, CType::UPPER),
        (libc::islower, CType::LOWER),
        (libc::isalnum, CType::ALNUM),
        (libc::isalpha, CType::ALPHA),
        (libc::isspace, CType::SPACE),
        (libc::isxdigit, CType::XDIGIT),
        (libc::isgraph, CType::GRAPH),
        (libc::isprint, CType::PRINT),
        (libc::ispunct, CType::PUNCT),
        (libc::iscntrl, CType::CNTRL),
    ];
    let mut classes = 0;
    for (probe, bit) in probes {
        // SAFETY: the <ctype.h> functions take any value an unsigned char
        // can hold; they only read the calling thread's locale tables.
        if unsafe { probe(i) } != 0 {
            classes |= bit;
        }
    }
    // SAFETY: as above.
    let (lower, upper) = unsafe { (libc::tolower(i), libc::toupper(i)) };
    CType {
        lower,
        upper,
        classes,
    }
}

/// Runs `f` with the calling thread's `LC_CTYPE` set to `name`
/// (`uselocale()`, so other threads are not affected); false when the
/// locale is not installed.
#[cfg(test)]
pub(crate) fn with_ctype_locale(name: &core::ffi::CStr, f: impl FnOnce()) -> bool {
    // SAFETY: `name` is NUL-terminated; a zero base asks for a new object.
    let loc = unsafe { libc::newlocale(libc::LC_CTYPE_MASK, name.as_ptr(), std::ptr::null_mut()) };
    if loc.is_null() {
        return false;
    }
    // SAFETY: `loc` is a valid locale object; the previous one is restored
    // before `loc` is freed.
    let old = unsafe { libc::uselocale(loc) };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    // SAFETY: as above.
    unsafe {
        libc::uselocale(old);
        libc::freelocale(loc);
    }
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
    true
}
