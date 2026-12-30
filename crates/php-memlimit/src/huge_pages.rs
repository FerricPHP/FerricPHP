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
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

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

/// The size of the system's pages.
#[cfg(target_os = "linux")]
fn system_page() -> usize {
    static SIZE: AtomicUsize = AtomicUsize::new(0);
    let known = SIZE.load(Relaxed);
    if known != 0 {
        return known;
    }
    // SAFETY: no preconditions.
    let size = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) });
    let size = size.ok().filter(|n| n.is_power_of_two());
    let size = size.unwrap_or(crate::limit::CHUNK_SIZE);
    SIZE.store(size, Relaxed);
    size
}

/// The pages of `page` bytes that lie in the `len` bytes from `start` as a
/// whole: where they begin, from `start` on, and their length.
#[cfg(target_os = "linux")]
fn whole_pages(start: usize, len: usize, page: usize) -> Option<(usize, usize)> {
    let from = start.next_multiple_of(page);
    let to = (start + len) / page * page;
    (from < to).then(|| (from - start, to - from))
}

/// Gives the memory of `len` bytes from `start` back to the system
/// (`zend_mm_chunk_truncate`'s and `zend_mm_munmap`'s effect, but the place
/// stays). Only whole pages of the system go, which may have 16 or 64 KB:
/// `madvise` rounds the length up, onto what lies behind.
///
/// # Safety
///
/// `len` bytes of a private anonymous mapping, which nothing has data on.
pub(crate) unsafe fn give_back(start: *mut u8, len: usize) {
    #[cfg(target_os = "linux")]
    if let Some((skip, len)) = whole_pages(start.addr(), len, system_page()) {
        // SAFETY: the caller's contract, for a part of the bytes; a refusal
        // leaves everything as it is.
        unsafe {
            libc::madvise(start.add(skip).cast(), len, libc::MADV_DONTNEED);
        }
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
    fn only_whole_pages_of_the_system_go_back() {
        const K: usize = 1024;
        assert_eq!(whole_pages(8 * K, 12 * K, 4 * K), Some((0, 12 * K)));
        assert_eq!(whole_pages(64 * K, 68 * K, 64 * K), Some((0, 64 * K)));
        assert_eq!(whole_pages(60 * K, 196 * K, 64 * K), Some((4 * K, 192 * K)));
        assert_eq!(whole_pages(60 * K, 67 * K, 64 * K), None);
        assert_eq!(whole_pages(68 * K, 60 * K, 64 * K), None);
        assert!(system_page() >= 4 * K);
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
