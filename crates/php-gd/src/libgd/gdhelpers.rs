// Derived from php-src ext/gd/libgd/gdhelpers.c and gdhelpers.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! gd's helpers: `gd_strtok_r`, fallible allocation, resolution units.
//!
//! gdMalloc/gdCalloc/gdRealloc/gdFree become `Vec`; [`gd_calloc`] is the
//! fallible zero-filled allocation the C code checks for NULL. The mutex
//! macros are no-ops in a non-ZTS build and have no counterpart here.

// Items are used by the other libgd files and the PHP binding; the casts
// are C's conversions.
#![allow(
    dead_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

// gdhelpers.h declares them; the port's callers import gd_security directly.
#[allow(unused_imports)]
pub(crate) use super::gd_security::{overflow2, overflow_mul3};

/// `gd_strtok_r`: splits `s` at any byte of `sep`, keeping its position in
/// `state` between calls. Pass `Some(string)` on the first call and `None`
/// to continue. A NUL byte ends the string, as in C. Returns the next token,
/// or None at the end; C writes a NUL after the token, here the token is a
/// subslice.
pub(crate) fn gd_strtok_r<'a>(
    s: Option<&'a [u8]>,
    sep: &[u8],
    state: &mut &'a [u8],
) -> Option<&'a [u8]> {
    let mut separators = [false; 256];
    for &c in sep {
        if c == 0 {
            break;
        }
        separators[usize::from(c)] = true;
    }
    // Pick up where we left off.
    let mut s: &'a [u8] = s.unwrap_or(state);
    if let Some(nul) = s.iter().position(|&c| c == 0) {
        s = &s[..nul];
    }
    let sep_test = |c: u8| separators[usize::from(c)];
    // 1. EOS
    let Some(&first) = s.first() else {
        *state = s;
        return None;
    };
    // 2. Leading separators, if any
    let mut i = 0;
    if sep_test(first) {
        while i < s.len() && sep_test(s[i]) {
            i += 1;
        }
        // 2a. EOS after separators only
        if i == s.len() {
            *state = &s[i..];
            return None;
        }
    }
    // 3. A token
    let start = i;
    while i < s.len() && !sep_test(s[i]) {
        i += 1;
    }
    // 3a. Token at end of string
    if i == s.len() {
        *state = &s[i..];
        return Some(&s[start..]);
    }
    let token = &s[start..i];
    // 4. Skip the terminator and trailing separators
    i += 1;
    while i < s.len() && sep_test(s[i]) {
        i += 1;
    }
    // 5. Return token
    *state = &s[i..];
    Some(token)
}

/// `gdMalloc`, `gdCalloc` and `gdRealloc` are `emalloc`, `ecalloc` and
/// `erealloc` in PHP's bundled build (gdhelpers.h): an allocation that would
/// take the request past `memory_limit` raises PHP's fatal error and never
/// returns. The port asks first: `false` means the violation is recorded
/// (php-memlimit) and the caller gives up as on a failed allocation; ext/gd
/// raises the fatal error as soon as libgd returns, and nothing libgd
/// reports after this point is shown ([`super::gd::gd_error_ex`]).
pub(crate) fn gd_alloc_fits(bytes: usize) -> bool {
    php_memlimit::try_reserve(bytes).is_ok()
}

/// `gdCalloc(nmemb, size)` as a zero-filled `Vec` of `nmemb` elements, or
/// None where C's fallible allocation returns NULL (or `ecalloc` would end
/// the request, [`gd_alloc_fits`]).
pub(crate) fn gd_calloc<T: Clone + Default>(nmemb: usize) -> Option<Vec<T>> {
    if !gd_alloc_fits(nmemb.saturating_mul(std::mem::size_of::<T>())) {
        return None;
    }
    let mut v = Vec::new();
    v.try_reserve_exact(nmemb).ok()?;
    v.resize(nmemb, T::default());
    Some(v)
}

/// `gdMalloc` of `nmemb` elements, filled with `value` (C leaves the memory
/// uninitialized; every user overwrites it before reading).
pub(crate) fn gd_malloc_filled<T: Clone>(nmemb: usize, value: T) -> Option<Vec<T>> {
    if !gd_alloc_fits(nmemb.saturating_mul(std::mem::size_of::<T>())) {
        return None;
    }
    let mut v = Vec::new();
    v.try_reserve_exact(nmemb).ok()?;
    v.resize(nmemb, value);
    Some(v)
}

/// `DPCM2DPI(dpcm)`: `(unsigned int)((dpcm) * 2.54 + 0.5)`.
#[inline]
#[must_use]
pub(crate) fn dpcm2dpi(dpcm: f64) -> u32 {
    (dpcm * 2.54 + 0.5) as u32
}

/// `DPM2DPI(dpm)`: `(unsigned int)((dpm) * 0.0254 + 0.5)`.
#[inline]
#[must_use]
pub(crate) fn dpm2dpi(dpm: f64) -> u32 {
    (dpm * 0.0254 + 0.5) as u32
}

/// `DPI2DPCM(dpi)`: `(unsigned int)((dpi) / 2.54 + 0.5)`.
#[inline]
#[must_use]
pub(crate) fn dpi2dpcm(dpi: f64) -> u32 {
    (dpi / 2.54 + 0.5) as u32
}

/// `DPI2DPM(dpi)`: `(unsigned int)((dpi) / 0.0254 + 0.5)`.
#[inline]
#[must_use]
pub(crate) fn dpi2dpm(dpi: f64) -> u32 {
    (dpi / 0.0254 + 0.5) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(s: &[u8], sep: &[u8]) -> Vec<Vec<u8>> {
        let mut state: &[u8] = &[];
        let mut out = Vec::new();
        let mut first = Some(s);
        while let Some(t) = gd_strtok_r(first.take(), sep, &mut state) {
            out.push(t.to_vec());
        }
        out
    }

    #[test]
    fn strtok_splits_and_skips_runs() {
        assert_eq!(
            tokens(b"::a:bc::d:", b":"),
            vec![b"a".to_vec(), b"bc".to_vec(), b"d".to_vec()]
        );
        assert_eq!(tokens(b"one", b":;"), vec![b"one".to_vec()]);
        assert_eq!(
            tokens(b"a;b:c", b":;"),
            vec![b"a".to_vec(), b"b".to_vec(), b"c".to_vec()]
        );
        assert_eq!(tokens(b"", b":"), Vec::<Vec<u8>>::new());
        assert_eq!(tokens(b":::", b":"), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn strtok_stops_at_nul() {
        assert_eq!(tokens(b"a:b\0:c", b":"), vec![b"a".to_vec(), b"b".to_vec()]);
    }

    #[test]
    fn resolution_units() {
        assert_eq!(dpcm2dpi(37.795_275_590_551_18), 96);
        assert_eq!(dpm2dpi(3780.0), 96);
        assert_eq!(dpi2dpcm(96.0), 38);
        assert_eq!(dpi2dpm(96.0), 3780);
    }

    #[test]
    fn calloc_is_zeroed() {
        let v: Vec<i32> = gd_calloc(5).unwrap_or_default();
        assert_eq!(v, vec![0; 5]);
    }
}
