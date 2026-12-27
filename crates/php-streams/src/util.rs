// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Small byte-string helpers.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Views a byte path as a `Path` (resolved against the thread's virtual
/// working directory under `zts`).
#[cfg(not(feature = "zts"))]
pub fn os_path(p: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(p))
}

/// Views a byte path as a `Path`, resolved against the thread's virtual
/// working directory (`TSRM/tsrm_virtual_cwd.c`) when relative under `zts`.
#[cfg(feature = "zts")]
pub fn os_path(p: &[u8]) -> std::borrow::Cow<'_, Path> {
    let raw = Path::new(OsStr::from_bytes(p));
    if raw.is_absolute() || p.is_empty() {
        std::borrow::Cow::Borrowed(raw)
    } else {
        std::borrow::Cow::Owned(php_support::vcwd::resolve(raw))
    }
}

/// Converts a `Path` to bytes.
pub fn path_bytes(p: &Path) -> Vec<u8> {
    p.as_os_str().as_bytes().to_vec()
}

/// Case-insensitive ASCII prefix test (`strncasecmp(s, prefix, len) == 0`).
pub fn starts_with_ci(s: &[u8], prefix: &[u8]) -> bool {
    s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// `memchr`: the C library's vectorised one, as php-src calls it (a byte
/// loop took ~4 instructions a byte).
#[inline]
pub fn find_byte(s: &[u8], b: u8) -> Option<usize> {
    php_stdstr::search::find_byte(s, b)
}

/// Whether `s` holds a NUL byte: the `Z_PARAM_PATH` check, which C makes
/// with `strlen()` (vectorised) against the known length.
#[inline]
pub fn has_nul(s: &[u8]) -> bool {
    find_byte(s, 0).is_some()
}

/// `php_memnstr` / `strstr` for byte strings.
pub fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Lossy display of bytes.
pub fn lossy(s: &[u8]) -> String {
    php_runtime::message::text(s).into_owned()
}

/// Grows `v` to exactly `additional` more bytes than its length, as
/// `perealloc(buf, len + additional)` does (C's stream read buffer grows by
/// a chunk, or by a filtered bucket, and no more), under `memory_limit` as
/// [`reserve_more`]: `false`, nothing allocated, when the block does not fit.
pub fn reserve_more_exact(v: &mut Vec<u8>, additional: usize) -> bool {
    let Some(needed) = v.len().checked_add(additional) else {
        return false;
    };
    if needed <= v.capacity() {
        return true;
    }
    if php_memlimit::try_reserve(needed).is_err() {
        return false;
    }
    v.reserve_exact(additional);
    true
}

/// Grows `v` for `additional` more bytes like PHP's `erealloc()` under
/// `memory_limit`: the new block is reserved first and, when it does not
/// fit, nothing is allocated and `false` is returned (the violation stays
/// recorded, so the VM raises "Allowed memory size of N bytes exhausted").
pub fn reserve_more(v: &mut Vec<u8>, additional: usize) -> bool {
    let Some(needed) = v.len().checked_add(additional) else {
        return false;
    };
    if needed <= v.capacity() {
        return true;
    }
    let new_cap = needed.max(v.capacity().saturating_mul(2));
    if php_memlimit::try_reserve(new_cap).is_err() {
        return false;
    }
    v.reserve_exact(new_cap - v.len());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finders() {
        assert_eq!(find_bytes(b"abcabc", b"ca"), Some(2));
        assert_eq!(find_bytes(b"ab", b"abc"), None);
        assert!(starts_with_ci(b"FILE://x", b"file://"));
    }

    /// The `memchr()` search and the `Z_PARAM_PATH` NUL check, at the
    /// short, word-sized and long lengths its vector code splits on.
    #[test]
    fn byte_search() {
        assert_eq!(find_byte(b"", b'\n'), None);
        assert_eq!(find_byte(b"hello\n", b'\n'), Some(5));
        let mut long = vec![b'a'; 137];
        assert_eq!(find_byte(&long, b'\n'), None);
        assert!(!has_nul(&long));
        long[136] = 0;
        assert!(has_nul(&long));
        assert_eq!(find_byte(&long, 0), Some(136));
        long[40] = 0;
        assert_eq!(find_byte(&long, 0), Some(40));
        assert!(has_nul(b"\0"));
        assert!(!has_nul(b"/tmp/x"));
    }
}
