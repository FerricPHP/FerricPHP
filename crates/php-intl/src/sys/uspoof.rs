// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The `uset_*` calls `Spoofchecker::setAllowedChars()` parses its
//! pattern with; the checker itself is [`crate::spoof`].

use crate::error::UErrorCode;
use crate::ffi::{self, USet};

/// An owned `USet*`.
#[derive(Debug)]
pub struct UnicodeSet(*mut USet);

impl Drop for UnicodeSet {
    fn drop(&mut self) {
        // SAFETY: owned pointer.
        unsafe { ffi::uset_close(self.0) }
    }
}

impl UnicodeSet {
    /// `uset_openEmpty()`.
    pub fn empty() -> Result<Self, UErrorCode> {
        // SAFETY: no arguments.
        let p = unsafe { ffi::uset_openEmpty() };
        if p.is_null() {
            Err(UErrorCode::MEMORY_ALLOCATION_ERROR)
        } else {
            Ok(Self(p))
        }
    }

    /// `uset_applyPattern()`.
    pub fn apply_pattern(&mut self, pattern: &[u16], options: u32, st: &mut UErrorCode) {
        // SAFETY: pattern is a live slice.
        unsafe {
            ffi::uset_applyPattern(self.0, pattern.as_ptr(), ffi::len32(pattern), options, st);
        }
    }

    /// `uset_compact()`.
    pub fn compact(&mut self) {
        // SAFETY: owned live set.
        unsafe { ffi::uset_compact(self.0) }
    }

    /// The set's ranges and strings (`uset_getItem`), as the Rust spoof
    /// checker holds them.
    pub fn items(&self) -> crate::spoof::CharSet {
        let mut ranges = Vec::new();
        let mut strings = Vec::new();
        // SAFETY: owned live set.
        let n = unsafe { ffi::uset_getItemCount(self.0) };
        for i in 0..n {
            // A range sets start and end; a string (the empty one too)
            // returns its length and leaves them.
            let (mut start, mut end) = (-1, -1);
            let mut st = UErrorCode::ZERO;
            // SAFETY: a null string buffer with capacity 0 preflights.
            let len = unsafe {
                ffi::uset_getItem(
                    self.0,
                    i,
                    &mut start,
                    &mut end,
                    std::ptr::null_mut(),
                    0,
                    &mut st,
                )
            };
            if start >= 0 {
                if let (Ok(s), Ok(e)) = (u32::try_from(start), u32::try_from(end)) {
                    ranges.push((s, e));
                }
                continue;
            }
            let mut buf = vec![0u16; usize::try_from(len).unwrap_or(0)];
            let mut st = UErrorCode::ZERO;
            // SAFETY: buf has `len` units.
            unsafe {
                ffi::uset_getItem(
                    self.0,
                    i,
                    &mut start,
                    &mut end,
                    buf.as_mut_ptr(),
                    len,
                    &mut st,
                );
            }
            strings.push(buf);
        }
        crate::spoof::CharSet::from_items(ranges, strings)
    }
}
