// buzzs-rust-php-project - Copyright (c) 2026 Aleks <al-git001@none.at>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Transparent huge pages, as php-src decides them: only with
//! `USE_ZEND_ALLOC_HUGE_PAGES` set to a non-zero number
//! (`alloc_globals_ctor`, `zend_mm_use_huge_pages`). mimalloc marks its
//! arenas `MADV_HUGEPAGE` by default; a process that forks workers then
//! copies a whole 2 MiB page into a worker that writes 8 bytes of it
//! (measured with 10 php-fpm workers: 4.8 MB private per worker after a
//! request with huge pages, 2.9 MB without).

#[cfg(target_os = "linux")]
use std::ffi::c_void;
#[cfg(not(target_arch = "wasm32"))]
use std::ffi::{c_int, c_long};

#[cfg(not(target_arch = "wasm32"))]
extern "C" {
    fn mi_option_set(option: c_int, value: c_long);
}

/// `mi_option_allow_thp` in mimalloc's `mi_option_e`, which the Rust
/// binding does not name; read from `mimalloc.h` of version 3.3.2 (a test
/// fails when the linked mimalloc is another).
#[cfg(not(target_arch = "wasm32"))]
const MI_OPTION_ALLOW_THP: c_int = 43;

/// `USE_ZEND_ALLOC_HUGE_PAGES` as php-src reads it: huge pages when the
/// value parses (like `ZEND_ATOL`) to non-zero.
#[must_use]
pub fn huge_pages_from_env(value: Option<&[u8]>) -> bool {
    value.is_some_and(|v| php_support::atol(v) != 0)
}

/// Lets the allocator use transparent huge pages (`on`), or not, as
/// php-src without `USE_ZEND_ALLOC_HUGE_PAGES`. Call it first in `main`:
/// it turns mimalloc's option off for the arenas still to come and takes
/// `MADV_HUGEPAGE` back from the arena reserved before `main` (the mapping
/// that holds the heap). Unlike `prctl(PR_SET_THP_DISABLE)` this does not
/// reach the programs PHP starts with `exec`.
pub fn set_huge_pages(on: bool) {
    if on {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // SAFETY: mimalloc's option setter takes any option and value.
        unsafe { mi_option_set(MI_OPTION_ALLOW_THP, 0) };
        unmark_heap_mapping();
    }
}

/// `MADV_COLLAPSE` of `asm-generic/mman-common.h`.
#[cfg(target_os = "linux")]
const MADV_COLLAPSE: c_int = 25;

/// Gives the memory of `len` bytes from `start` back to the system
/// (`zend_mm_chunk_truncate`'s and `zend_mm_munmap`'s effect, but the place
/// stays): they read as zeros afterwards. Not with huge pages, which this
/// would take apart.
///
/// # Safety
///
/// Whole pages of a private anonymous mapping, which nothing has data on.
pub(crate) unsafe fn give_back(start: *mut u8, len: usize) {
    #[cfg(target_os = "linux")]
    if !HUGE_CHUNKS.load(std::sync::atomic::Ordering::Relaxed) {
        // SAFETY: the caller's contract; a refusal leaves everything as it is.
        unsafe { libc::madvise(start.cast(), len, libc::MADV_DONTNEED) };
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (start, len);
}

/// Whether the heap's chunks are to lie on huge pages ([`set_huge_chunks`]).
static HUGE_CHUNKS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Lets every heap put the chunks it takes from now on on transparent huge
/// pages, one 2 MiB page each (`zend_mm_chunk_alloc_int` with
/// `zend_mm_use_huge_pages`).
///
/// For a server whose one process answers every request (`php -S`,
/// php-server): what it keeps between requests (compiled code, classes) is
/// read all over the heap, and with 4 KiB pages the address translation of
/// each read misses too (warm Laravel pages, 26 Dec 2026: -5.7% CPU time).
/// Not for one that forks after its heap has filled: a child that writes 8
/// bytes then copies 2 MiB (see the module docs). Call it before the heap
/// grows.
pub fn set_huge_chunks(on: bool) {
    HUGE_CHUNKS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Puts the fresh chunk of `size` bytes at `chunk` on a huge page, when
/// [`set_huge_chunks`] asked for them. The kernel may decline.
///
/// The advice alone does nothing here: mimalloc has written into the block,
/// so its first 4 KiB page is there, and the kernel brings a huge page in
/// only where there is none yet. `MADV_COLLAPSE` (Linux 6.1; an error
/// before) makes one of what is there, in about half a millisecond.
#[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
pub(crate) fn advise_chunk(chunk: *mut u8, size: usize) {
    #[cfg(target_os = "linux")]
    if HUGE_CHUNKS.load(std::sync::atomic::Ordering::Relaxed) {
        // SAFETY: madvise on this process's own mapping; neither advice
        // changes its data.
        unsafe {
            libc::madvise(chunk.cast::<c_void>(), size, libc::MADV_HUGEPAGE);
            libc::madvise(chunk.cast::<c_void>(), size, MADV_COLLAPSE);
        }
    }
}

/// Takes `MADV_HUGEPAGE` back from the mapping that holds the heap (Linux:
/// `/proc/self/maps`, `MADV_NOHUGEPAGE`).
#[cfg(target_os = "linux")]
fn unmark_heap_mapping() {
    let probe = Box::new(0u64);
    let addr = std::ptr::from_ref::<u64>(&probe) as usize;
    let Some((start, end)) = std::fs::read("/proc/self/maps")
        .ok()
        .and_then(|maps| mapping_of(&maps, addr))
    else {
        return;
    };
    // SAFETY: madvise only changes the advice of this process's own
    // mapping that holds `probe`; MADV_NOHUGEPAGE does not touch its data.
    unsafe {
        libc::madvise(start as *mut c_void, end - start, libc::MADV_NOHUGEPAGE);
    }
}

/// Elsewhere mimalloc's option is all there is.
#[cfg(not(any(target_os = "linux", target_arch = "wasm32")))]
fn unmark_heap_mapping() {}

/// The start and end of the mapping in the `/proc/self/maps` listing
/// `maps` that contains `addr`.
#[cfg(any(target_os = "linux", test))]
fn mapping_of(maps: &[u8], addr: usize) -> Option<(usize, usize)> {
    maps.split(|&c| c == b'\n').find_map(|line| {
        let range = line.split(|&c| c == b' ').next()?;
        let dash = range.iter().position(|&c| c == b'-')?;
        let hex = |s: &[u8]| usize::from_str_radix(std::str::from_utf8(s).ok()?, 16).ok();
        let (start, end) = (hex(&range[..dash])?, hex(&range[dash + 1..])?);
        (start <= addr && addr < end).then_some((start, end))
    })
}

#[cfg(test)]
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

    #[test]
    fn env_parses_like_zend_atol() {
        assert!(!huge_pages_from_env(None));
        assert!(!huge_pages_from_env(Some(b"")));
        assert!(!huge_pages_from_env(Some(b"0")));
        assert!(!huge_pages_from_env(Some(b"no")));
        assert!(huge_pages_from_env(Some(b"1")));
        assert!(huge_pages_from_env(Some(b" 2x")));
        assert!(huge_pages_from_env(Some(b"-1")));
    }

    #[test]
    fn the_mapping_holding_an_address_is_found() {
        let maps = b"5a0000000000-5a0000001000 r--p 00000000 08:01 1234 /usr/bin/php\n\
7f0000000000-7f0000400000 rw-p 00000000 00:00 0\n";
        assert_eq!(
            mapping_of(maps, 0x7f00_0000_1000),
            Some((0x7f00_0000_0000, 0x7f00_0040_0000))
        );
        assert_eq!(mapping_of(maps, 0x7f00_0040_0000), None);
        assert_eq!(mapping_of(b"", 1), None);
    }
}
