// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ubidi_*`: the reordering `uspoof_getBidiSkeleton()` applies before
//! its skeleton.

use crate::error::UErrorCode;
use crate::ffi;

/// `UBIDI_KEEP_BASE_COMBINING`
const KEEP_BASE_COMBINING: u16 = 1;
/// `UBIDI_DO_MIRRORING`
const DO_MIRRORING: u16 = 2;

/// `ubidi_setPara(text, level)`, then `ubidi_writeReordered()` with
/// `UBIDI_KEEP_BASE_COMBINING | UBIDI_DO_MIRRORING`, as
/// `uspoof_getBidiSkeletonUnicodeString()` does.
///
/// # Errors
/// ICU's failure code.
pub fn reorder(text: &[u16], level: u8) -> Result<Vec<u16>, UErrorCode> {
    let mut st = UErrorCode::ZERO;
    // SAFETY: no arguments; the handle is closed below on every path.
    let bidi = unsafe { ffi::ubidi_open() };
    if bidi.is_null() {
        return Err(UErrorCode::MEMORY_ALLOCATION_ERROR);
    }
    // SAFETY: bidi is live; text outlives the paragraph, which is only
    // read before ubidi_close.
    unsafe {
        ffi::ubidi_setPara(
            bidi,
            text.as_ptr(),
            ffi::len32(text),
            level,
            std::ptr::null_mut(),
            &mut st,
        );
    }
    let mut out = Vec::new();
    if st.is_success() {
        // SAFETY: bidi holds a paragraph.
        let size = unsafe { ffi::ubidi_getProcessedLength(bidi) };
        out = vec![0u16; usize::try_from(size).unwrap_or(0)];
        // SAFETY: out has `size` units.
        unsafe {
            ffi::ubidi_writeReordered(
                bidi,
                out.as_mut_ptr(),
                size,
                KEEP_BASE_COMBINING | DO_MIRRORING,
                &mut st,
            );
        }
    }
    // SAFETY: bidi is live and closed once.
    unsafe { ffi::ubidi_close(bidi) };
    if st.is_failure() {
        return Err(st);
    }
    Ok(out)
}
