// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! String comparison functions: `strcmp()` and friends
//! (`Zend/zend_operators.c` `zend_binary_str*cmp`), `strnatcmp()` /
//! `strnatcasecmp()` (`ext/standard/strnatcmp.c`) and `substr_compare()`.
//!
//! The return values follow the C implementation exactly: when two strings
//! differ at some byte, the result is the difference of those (possibly
//! ASCII-lowercased) bytes, as glibc's `memcmp` mostly returns it; when one is a
//! prefix of the other the result is `-1`/`1` (PHP ≥ 8.2).
//!
//! The magnitude of a `memcmp`-based result (`strcmp`, `strncmp`,
//! case-sensitive `substr_compare`) is implementation-defined in C; glibc's
//! vectorised `memcmp` returns other non-zero values for some short
//! inputs.  The sign always agrees, and PHP's tests only rely on the sign.

use std::cmp::Ordering;

use crate::error::{StdError, StdResult};

#[inline]
fn three_way(a: usize, b: usize) -> i64 {
    match a.cmp(&b) {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

#[inline]
fn cmp_bytes(a: &[u8], b: &[u8]) -> i64 {
    // The size of the result shows (`echo strcmp($a, $b)`), so the byte that
    // differs has to be found: in the piece `memcmp` calls different, then in
    // eight bytes at once.
    const PIECE: usize = 256;
    let n = a.len().min(b.len());
    let (x, y) = (&a[..n], &b[..n]);
    let mut at = 0;
    while n - at > PIECE && x[at..at + PIECE] == y[at..at + PIECE] {
        at += PIECE;
    }
    let (words_x, _) = x[at..].as_chunks::<8>();
    let (words_y, _) = y[at..].as_chunks::<8>();
    for (p, q) in words_x.iter().zip(words_y) {
        if p != q {
            break;
        }
        at += 8;
    }
    for (&p, &q) in x[at..].iter().zip(&y[at..]) {
        if p != q {
            return i64::from(p) - i64::from(q);
        }
    }
    three_way(a.len(), b.len())
}

/// Eight bytes with their ASCII capitals in lower case.
#[inline]
const fn lower8(x: u64) -> u64 {
    const ONES: u64 = u64::from_le_bytes([1; 8]);
    let low = x & (0x7f * ONES);
    // The high bit of each byte that is an ASCII `A` to `Z`.
    let from_a = low + (0x80 - b'A' as u64) * ONES;
    let past_z = low + (0x80 - b'Z' as u64 - 1) * ONES;
    let capital = from_a & !past_z & !x & (0x80 * ONES);
    x | capital >> 2
}

#[inline]
fn cmp_bytes_ci(a: &[u8], b: &[u8]) -> i64 {
    // (The same bytes: a literal beside itself, or two copies of a string.)
    if std::ptr::eq(a.as_ptr(), b.as_ptr()) {
        return three_way(a.len(), b.len());
    }
    // Sixteen bytes a step while they are the same but for their case.
    let n = a.len().min(b.len());
    let mut at = 0;
    for (x, y) in a[..n]
        .as_chunks::<16>()
        .0
        .iter()
        .zip(b[..n].as_chunks::<16>().0)
    {
        if x != y && !x.eq_ignore_ascii_case(y) {
            break;
        }
        at += 16;
    }
    // Then eight, the last of them the last eight there are.
    if let (Some(x), Some(y)) = (a[..n].last_chunk::<8>(), b[..n].last_chunk::<8>()) {
        let same = |x: &[u8; 8], y: &[u8; 8]| {
            lower8(u64::from_le_bytes(*x)) == lower8(u64::from_le_bytes(*y))
        };
        while let (Some(x), Some(y)) = (a[at..n].first_chunk(), b[at..n].first_chunk()) {
            if !same(x, y) {
                break;
            }
            at += 8;
        }
        if n - at < 8 && same(x, y) {
            at = n;
        }
    }
    for (&x, &y) in a[at..].iter().zip(&b[at..]) {
        let (x, y) = (x.to_ascii_lowercase(), y.to_ascii_lowercase());
        if x != y {
            return i64::from(x) - i64::from(y);
        }
    }
    three_way(a.len(), b.len())
}

/// `zend_binary_strcmp()`; backs `strcmp(string $string1, string $string2): int`.
#[inline]
pub fn strcmp(s1: &[u8], s2: &[u8]) -> i64 {
    cmp_bytes(s1, s2)
}

/// `zend_binary_strcasecmp()` (ASCII case folding); backs
/// `strcasecmp(string $string1, string $string2): int`.
#[inline]
pub fn strcasecmp(s1: &[u8], s2: &[u8]) -> i64 {
    cmp_bytes_ci(s1, s2)
}

/// `zend_binary_strncmp()` for a non-negative length.
#[inline]
pub fn binary_strncmp(s1: &[u8], s2: &[u8], length: usize) -> i64 {
    let a = &s1[..length.min(s1.len())];
    let b = &s2[..length.min(s2.len())];
    cmp_bytes(a, b)
}

/// `zend_binary_strncasecmp()` for a non-negative length.
#[inline]
pub fn binary_strncasecmp(s1: &[u8], s2: &[u8], length: usize) -> i64 {
    let a = &s1[..length.min(s1.len())];
    let b = &s2[..length.min(s2.len())];
    cmp_bytes_ci(a, b)
}

fn check_length(func: &'static str, length: i64) -> StdResult<usize> {
    usize::try_from(length)
        .map_err(|_| StdError::arg_value(func, 3, "length", "must be greater than or equal to 0"))
}

/// Backs `strncmp(string $string1, string $string2, int $length): int`.
/// Throws `ValueError` for a negative length.
pub fn strncmp(s1: &[u8], s2: &[u8], length: i64) -> StdResult<i64> {
    Ok(binary_strncmp(s1, s2, check_length("strncmp", length)?))
}

/// Backs `strncasecmp(string $string1, string $string2, int $length): int`.
/// Throws `ValueError` for a negative length.
pub fn strncasecmp(s1: &[u8], s2: &[u8], length: i64) -> StdResult<i64> {
    Ok(binary_strncasecmp(
        s1,
        s2,
        check_length("strncasecmp", length)?,
    ))
}

/// Port of `strnatcmp_ex()`; backs `strnatcmp()` (`case_insensitive =
/// false`) and `strnatcasecmp()` (`true`).  Returns -1, 0 or 1.
///
/// Leading zeros are skipped, runs of whitespace are ignored, digit runs
/// are compared numerically (right-aligned) unless one starts with `0`, in
/// which case they are compared as fractions (left-aligned).
pub fn strnatcmp(a: &[u8], b: &[u8], case_insensitive: bool) -> i64 {
    if a.is_empty() || b.is_empty() {
        return three_way(a.len(), b.len());
    }
    // The C code walks NUL-terminated buffers and may peek at the terminator.
    let at_a = |i: usize| a.get(i).copied().unwrap_or(0);
    let at_b = |i: usize| b.get(i).copied().unwrap_or(0);
    let (aend, bend) = (a.len(), b.len());
    let mut ap = 0;
    let mut bp = 0;
    let mut ca = a[0];
    let mut cb = b[0];

    while ca == b'0' && ap + 1 < aend && a[ap + 1].is_ascii_digit() {
        ap += 1;
        ca = a[ap];
    }
    while cb == b'0' && bp + 1 < bend && b[bp + 1].is_ascii_digit() {
        bp += 1;
        cb = b[bp];
    }

    loop {
        while is_c_space(ca) {
            ap += 1;
            ca = at_a(ap);
        }
        while is_c_space(cb) {
            bp += 1;
            cb = at_b(bp);
        }

        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let fractional = ca == b'0' || cb == b'0';
            let result = if fractional {
                compare_left(a, &mut ap, b, &mut bp)
            } else {
                compare_right(a, &mut ap, b, &mut bp)
            };
            if result != 0 {
                return result;
            } else if ap == aend && bp == bend {
                return 0;
            } else if ap == aend {
                return -1;
            } else if bp == bend {
                return 1;
            }
            ca = at_a(ap);
            cb = at_b(bp);
        }

        if case_insensitive {
            ca = ca.to_ascii_uppercase();
            cb = cb.to_ascii_uppercase();
        }
        match ca.cmp(&cb) {
            Ordering::Less => return -1,
            Ordering::Greater => return 1,
            Ordering::Equal => {}
        }
        ap += 1;
        bp += 1;
        if ap >= aend && bp >= bend {
            return 0;
        } else if ap >= aend {
            return -1;
        } else if bp >= bend {
            return 1;
        }
        ca = a[ap];
        cb = b[bp];
    }
}

/// C-locale `isspace()`.
fn is_c_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn digit_at(s: &[u8], i: usize) -> Option<u8> {
    s.get(i).copied().filter(u8::is_ascii_digit)
}

/// `compare_right()`: right-aligned numeric comparison of digit runs.
fn compare_right(a: &[u8], ap: &mut usize, b: &[u8], bp: &mut usize) -> i64 {
    let mut bias = 0;
    loop {
        match (digit_at(a, *ap), digit_at(b, *bp)) {
            (None, None) => return bias,
            (None, Some(_)) => return -1,
            (Some(_), None) => return 1,
            (Some(x), Some(y)) => {
                if bias == 0 {
                    bias = match x.cmp(&y) {
                        Ordering::Less => -1,
                        Ordering::Greater => 1,
                        Ordering::Equal => 0,
                    };
                }
            }
        }
        *ap += 1;
        *bp += 1;
    }
}

/// `compare_left()`: left-aligned (fractional) comparison of digit runs.
fn compare_left(a: &[u8], ap: &mut usize, b: &[u8], bp: &mut usize) -> i64 {
    loop {
        match (digit_at(a, *ap), digit_at(b, *bp)) {
            (None, None) => return 0,
            (None, Some(_)) => return -1,
            (Some(_), None) => return 1,
            (Some(x), Some(y)) => match x.cmp(&y) {
                Ordering::Less => return -1,
                Ordering::Greater => return 1,
                Ordering::Equal => {}
            },
        }
        *ap += 1;
        *bp += 1;
    }
}

/// Backs `substr_compare(string $haystack, string $needle, int $offset,
/// ?int $length = null, bool $case_insensitive = false): int`.
///
/// A negative offset counts from the end (clamped to 0); an offset past the
/// end throws `ValueError`; an explicit length of 0 returns 0 and a
/// negative one throws.  `length: None` (or `Some(0)` is handled first)
/// compares `max(strlen($needle), strlen($haystack) - $offset)` bytes.
pub fn substr_compare(
    haystack: &[u8],
    needle: &[u8],
    offset: i64,
    length: Option<i64>,
    case_insensitive: bool,
) -> StdResult<i64> {
    if let Some(len) = length {
        if len == 0 {
            return Ok(0);
        }
        if len < 0 {
            return Err(StdError::arg_value(
                "substr_compare",
                4,
                "length",
                "must be greater than or equal to 0",
            ));
        }
    }
    let hlen = i64::try_from(haystack.len()).unwrap_or(i64::MAX);
    let mut offset = offset;
    if offset < 0 {
        offset = hlen.saturating_add(offset).max(0);
    }
    if offset > hlen {
        return Err(StdError::arg_value(
            "substr_compare",
            3,
            "offset",
            "must be contained in argument #1 ($haystack)",
        ));
    }
    let offset = usize::try_from(offset).unwrap_or(0);
    let rest = &haystack[offset..];
    let cmp_len = match length {
        Some(l) => usize::try_from(l).unwrap_or(usize::MAX),
        None => needle.len().max(rest.len()),
    };
    Ok(if case_insensitive {
        binary_strncasecmp(rest, needle, cmp_len)
    } else {
        binary_strncmp(rest, needle, cmp_len)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every length and place of a difference, against a byte at a time.
    #[test]
    fn strcasecmp_is_that_of_the_bytes() {
        let by_bytes = |a: &[u8], b: &[u8]| {
            let lower = |s: &[u8]| s.to_ascii_lowercase();
            (lower(a).iter().zip(lower(b)))
                .find(|(x, y)| **x != *y)
                .map_or(three_way(a.len(), b.len()), |(x, y)| {
                    i64::from(*x) - i64::from(y)
                })
        };
        let mut n = 7u32;
        let mut next = || {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (n >> 16) as usize
        };
        let bytes = b"aAzZ@[`{mM09\xc1\xe1\xff\0";
        for len in 0..40 {
            for _ in 0..60 {
                let a: Vec<u8> = (0..len).map(|_| bytes[next() % bytes.len()]).collect();
                let mut b: Vec<u8> = (a.iter())
                    .map(|c| {
                        if next() % 2 == 0 {
                            c.to_ascii_uppercase()
                        } else {
                            c.to_ascii_lowercase()
                        }
                    })
                    .collect();
                assert_eq!(strcasecmp(&a, &b), 0);
                if len > 0 {
                    b[next() % len] = bytes[next() % bytes.len()];
                }
                b.truncate(len - next() % (len + 1).min(3));
                assert_eq!(strcasecmp(&a, &b), by_bytes(&a, &b), "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn basic_cmp() {
        assert_eq!(strcmp(b"a", b"c"), -2);
        assert_eq!(strcmp(b"ab", b"abcd"), -1);
        assert_eq!(strcmp(b"abcd", b"ab"), 1);
        assert_eq!(strcmp(b"", b""), 0);
        assert_eq!(strcasecmp(b"HELLO", b"hello"), 0);
        assert_eq!(strcasecmp(b"A", b"c"), -2);
        assert_eq!(strncmp(b"abc", b"abd", 2), Ok(0));
        assert_eq!(strncasecmp(b"abc", b"ABD", 3), Ok(-1));
        assert_eq!(
            strncmp(b"a", b"b", -1).map_err(|e| e.to_string()),
            Err("strncmp(): Argument #3 ($length) must be greater than or equal to 0".into())
        );
    }

    #[test]
    fn natural() {
        assert_eq!(strnatcmp(b"img12.png", b"img10.png", false), 1);
        assert_eq!(strnatcmp(b"img2", b"img10", false), -1);
        assert_eq!(strnatcmp(b"0.1", b"0.01", false), 1);
        assert_eq!(strnatcmp(b"A", b"a", true), 0);
        assert_eq!(strnatcmp(b"", b"a", false), -1);
        assert_eq!(strnatcmp(b"  a", b"a", false), 0);
    }

    #[test]
    fn substr_cmp() {
        assert_eq!(substr_compare(b"abcde", b"bc", 1, Some(2), false), Ok(0));
        assert_eq!(substr_compare(b"abcde", b"de", -2, Some(2), false), Ok(0));
        assert_eq!(substr_compare(b"abcde", b"BC", 1, Some(2), true), Ok(0));
        assert_eq!(substr_compare(b"abcde", b"x", 1, Some(0), false), Ok(0));
        assert!(substr_compare(b"abcde", b"x", 6, None, false).is_err());
        assert!(substr_compare(b"abcde", b"x", 1, Some(-1), false).is_err());
    }
}
