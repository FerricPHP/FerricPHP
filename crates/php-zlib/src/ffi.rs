// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The only module with `unsafe` code: the two libc calls gzFile streams
//! need. Compression itself is the safe Rust port in [`crate::zlib`].

use std::ffi::CStr;

/// `dup(fd)` wrapped in a [`std::fs::File`] that owns the duplicate (zlib's
/// `gzdopen(dup(fd), mode)`). Returns `None` when `dup()` fails.
pub fn dup_fd(fd: i32) -> Option<std::fs::File> {
    use std::os::fd::FromRawFd;
    // SAFETY: dup() has no memory-safety preconditions; an invalid fd
    // yields -1.
    let d = unsafe { libc::dup(fd) };
    if d < 0 {
        return None;
    }
    // SAFETY: `d` is a freshly duplicated descriptor owned by nobody else;
    // the File takes ownership and closes it on drop.
    Some(unsafe { std::fs::File::from_raw_fd(d) })
}

/// `strerror(errno)`.
pub fn strerror(errno: i32) -> String {
    // SAFETY: strerror returns a pointer to a NUL-terminated string that
    // stays valid until the next strerror call on this thread; it is copied
    // immediately.
    let p = unsafe { libc::strerror(errno) };
    if p.is_null() {
        return format!("Unknown error {errno}");
    }
    // SAFETY: non-null pointer to a NUL-terminated string (see above).
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strerror_text() {
        assert_eq!(strerror(13), "Permission denied");
    }
}
