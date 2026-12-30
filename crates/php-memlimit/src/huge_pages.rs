// buzzs-rust-php-project - Copyright (c) 2026 Aleks <al-git001@none.at>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! No transparent huge pages for mimalloc's arenas, which it marks
//! `MADV_HUGEPAGE` by default:
//!
//! - with the kernel's usual `defrag=madvise`, the first touch of such an
//!   arena makes a process compact memory before it goes on. With fragmented
//!   memory that found no huge page and took 55-160 ms of one start in 15;
//! - a process that forks workers copies a whole 2 MiB page into a worker
//!   that writes 8 bytes of it (measured with 10 php-fpm workers: 4.8 MB
//!   private per worker after a request with huge pages, 2.9 MB without).

#[cfg(target_os = "linux")]
use std::ffi::c_int;
#[cfg(target_os = "linux")]
use std::ffi::c_long;

#[cfg(target_os = "linux")]
extern "C" {
    fn mi_process_init();
    fn mi_option_set(option: c_int, value: c_long);
}

/// `mi_option_allow_thp` in mimalloc's `mi_option_e`, which the Rust
/// binding does not name; read from `mimalloc.h` of version 3.3.2 (a test
/// fails when the linked mimalloc is another).
#[cfg(target_os = "linux")]
const MI_OPTION_ALLOW_THP: c_int = 43;

/// Turns the option off; run by the C runtime before `main`, where the
/// first arena would already be mapped and touched.
///
/// mimalloc starts first (which maps no arena): it calls
/// `prctl(PR_SET_THP_DISABLE)` when it finds the option off at its start,
/// and the programs PHP starts with `exec` would inherit that.
#[cfg(target_os = "linux")]
extern "C" fn disallow_huge_pages() {
    // SAFETY: mimalloc starts once, whoever calls it first; its option
    // setter takes any option and value.
    unsafe {
        mi_process_init();
        mi_option_set(MI_OPTION_ALLOW_THP, 0);
    }
}

#[cfg(target_os = "linux")]
#[used]
#[link_section = ".init_array.00102"]
static DISALLOW_HUGE_PAGES: extern "C" fn() = disallow_huge_pages;

/// Gives the memory of `len` bytes from `start` back to the system
/// (`zend_mm_chunk_truncate`'s and `zend_mm_munmap`'s effect, but the place
/// stays): they read as zeros afterwards.
///
/// # Safety
///
/// Whole pages of a private anonymous mapping, which nothing has data on.
pub(crate) unsafe fn give_back(start: *mut u8, len: usize) {
    #[cfg(target_os = "linux")]
    // SAFETY: the caller's contract; a refusal leaves everything as it is.
    unsafe {
        libc::madvise(start.cast(), len, libc::MADV_DONTNEED);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (start, len);
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    extern "C" {
        fn mi_version() -> c_int;
    }

    #[test]
    fn the_option_number_matches_the_linked_mimalloc() {
        // SAFETY: mi_version has no preconditions.
        let v = unsafe { mi_version() };
        // `MI_MALLOC_VERSION` of the mimalloc.h `MI_OPTION_ALLOW_THP` was read from.
        assert_eq!(
            v, 30302,
            "re-read mi_option_allow_thp from this mimalloc's mimalloc.h"
        );
    }
}
