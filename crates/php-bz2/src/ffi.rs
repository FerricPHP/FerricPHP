// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The crate's only `unsafe` outside the oracle tests: `dup()` for
//! `bzopen()` on a file descriptor. bzip2 itself is safe Rust
//! (`crate::bzip2`).

/// `dup(fd)` wrapped in a [`std::fs::File`] owning the duplicate (PHP's
/// `php_bz2_bzdopen()`). `None` when `dup()` fails.
pub fn dup_fd(fd: i32) -> Option<std::fs::File> {
    use std::os::fd::FromRawFd;
    // SAFETY: dup() has no memory-safety preconditions; an invalid fd
    // yields -1.
    let d = unsafe { libc::dup(fd) };
    if d < 0 {
        return None;
    }
    // SAFETY: `d` is a fresh descriptor owned by nobody else; the File
    // takes ownership and closes it on drop.
    Some(unsafe { std::fs::File::from_raw_fd(d) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dup_of_bad_fd_is_none() {
        assert!(dup_fd(-1).is_none());
        assert!(dup_fd(2).is_some());
    }
}
