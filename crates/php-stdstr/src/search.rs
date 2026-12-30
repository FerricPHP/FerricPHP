// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Searching and slicing from `ext/standard/string.c`: `substr()`,
//! `substr_replace()`, `substr_count()`, the `strpos()` family,
//! `strstr()`/`stristr()`/`strrchr()`, `str_contains()` & co.,
//! `strpbrk()`, `strspn()`/`strcspn()`, `explode()` and `strtok()`.
//!
//! String arguments are obtained by the VM with `Z_PARAM_STR` semantics and
//! integer arguments with `Z_PARAM_LONG` semantics; nullable integer
//! arguments (`?int $length = null`) are passed as `Option<i64>`.

use crate::error::{Notice, Notices, StdError, StdResult};
use crate::transform::{len_i64, to_usize};

mod libc_memchr {
    // The C library every std binary on this target already links.
    extern "C" {
        pub fn memchr(s: *const u8, c: i32, n: usize) -> *const u8;
        #[cfg(target_os = "linux")]
        pub fn memrchr(s: *const u8, c: i32, n: usize) -> *const u8;
    }
}

/// `memchr()`: offset of the first `b` in `hay`. The C library's
/// vectorised one, as the C engine calls it: a word-at-a-time scan took
/// ~35 instructions for a short subject, and the bulk of `str_replace()`,
/// `explode()` and `strpos()` on longer ones.
#[must_use]
#[inline]
pub fn find_byte(hay: &[u8], b: u8) -> Option<usize> {
    // SAFETY: `hay` is a valid slice of `hay.len()` readable bytes, which
    // is all `memchr` reads; it returns null or a pointer into it.
    let p = unsafe { libc_memchr::memchr(hay.as_ptr(), i32::from(b), hay.len()) };
    if p.is_null() {
        None
    } else {
        Some(p as usize - hay.as_ptr() as usize)
    }
}

/// `memrchr()`: offset of the last `b` in `hay`, as the C engine's
/// `zend_memrchr()` finds it (a byte loop took ~7 instructions a byte).
#[must_use]
#[inline]
pub fn rfind_byte(hay: &[u8], b: u8) -> Option<usize> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: as in `find_byte`: `memrchr` reads only the `hay.len()`
        // bytes of the slice and returns null or a pointer into it.
        let p = unsafe { libc_memchr::memrchr(hay.as_ptr(), i32::from(b), hay.len()) };
        if p.is_null() {
            None
        } else {
            Some(p as usize - hay.as_ptr() as usize)
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        hay.iter().rposition(|&c| c == b)
    }
}

/// Offset of the first `b1` or `b2` in `hay`, eight bytes a step (SWAR).
#[must_use]
pub fn find_any_byte2(hay: &[u8], b1: u8, b2: u8) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let p1 = LO * u64::from(b1);
    let p2 = LO * u64::from(b2);
    let mut chunks = hay.chunks_exact(8);
    let mut off = 0;
    for c in &mut chunks {
        let w = u64::from_le_bytes(<[u8; 8]>::try_from(c).unwrap_or_default());
        let w1 = w ^ p1;
        let w2 = w ^ p2;
        let z = ((w1.wrapping_sub(LO) & !w1) | (w2.wrapping_sub(LO) & !w2)) & HI;
        if z != 0 {
            return Some(off + (z.trailing_zeros() / 8) as usize);
        }
        off += 8;
    }
    chunks
        .remainder()
        .iter()
        .position(|&c| c == b1 || c == b2)
        .map(|i| off + i)
}

/// Offset of the first byte in `hay` matching any of `b1..=b4`, eight bytes a step (SWAR).
#[must_use]
pub fn find_any_byte4(hay: &[u8], b1: u8, b2: u8, b3: u8, b4: u8) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let p1 = LO * u64::from(b1);
    let p2 = LO * u64::from(b2);
    let p3 = LO * u64::from(b3);
    let p4 = LO * u64::from(b4);
    let mut chunks = hay.chunks_exact(8);
    let mut off = 0;
    for c in &mut chunks {
        let w = u64::from_le_bytes(<[u8; 8]>::try_from(c).unwrap_or_default());
        let w1 = w ^ p1;
        let w2 = w ^ p2;
        let w3 = w ^ p3;
        let w4 = w ^ p4;
        let z = ((w1.wrapping_sub(LO) & !w1)
            | (w2.wrapping_sub(LO) & !w2)
            | (w3.wrapping_sub(LO) & !w3)
            | (w4.wrapping_sub(LO) & !w4))
            & HI;
        if z != 0 {
            return Some(off + (z.trailing_zeros() / 8) as usize);
        }
        off += 8;
    }
    chunks
        .remainder()
        .iter()
        .position(|&c| c == b1 || c == b2 || c == b3 || c == b4)
        .map(|i| off + i)
}

/// The number of bytes `b` in `hay`, eight bytes a step: in each word,
/// after an exclusive or with `b` repeated, a byte is zero exactly when
/// bit 7 of `(x & 0x7f) + 0x7f | x` is clear (no carry leaves a byte).
#[must_use]
pub fn count_byte(hay: &[u8], b: u8) -> usize {
    const LO: u64 = 0x0101_0101_0101_0101;
    const LOW7: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let pat = LO * u64::from(b);
    let (words, rest) = hay.as_chunks::<8>();
    let mut n = 0usize;
    for w in words {
        let x = u64::from_le_bytes(*w) ^ pat;
        let t = ((x & LOW7) + LOW7) | x;
        n += (!t & !LOW7).count_ones() as usize;
    }
    #[allow(clippy::naive_bytecount)]
    let tail = rest.iter().filter(|&&c| c == b).count();
    n + tail
}

/// Calls `f` with the offset of each byte `b` in `hay`, in order, eight
/// bytes a step: in each word, after an exclusive or with `b` repeated,
/// bit 7 of `!((x & 0x7f) + 0x7f | x)` is set exactly in the zero bytes.
/// One pass however dense the hits are (memchr pays a call a hit).
pub fn for_each_byte(hay: &[u8], b: u8, mut f: impl FnMut(usize)) {
    const LO: u64 = 0x0101_0101_0101_0101;
    const LOW7: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let pat = LO * u64::from(b);
    let (words, rest) = hay.as_chunks::<8>();
    for (k, w) in words.iter().enumerate() {
        let x = u64::from_le_bytes(*w) ^ pat;
        let mut z = !(((x & LOW7) + LOW7) | x | LOW7);
        while z != 0 {
            f(k * 8 + (z.trailing_zeros() / 8) as usize);
            z &= z - 1;
        }
    }
    let base = words.len() * 8;
    for (i, &c) in rest.iter().enumerate() {
        if c == b {
            f(base + i);
        }
    }
}

/// `zend_memnstr()`: offset of the first occurrence of `needle` in
/// `haystack` (an empty needle matches at 0).
pub fn memnstr(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    match needle.len() {
        0 => Some(0),
        1 => find_byte(haystack, needle[0]),
        n if n > haystack.len() => None,
        n => {
            // `zend_memnstr()`: scan for the first byte, then check the
            // last byte before comparing the whole needle.
            let (first, last) = (needle[0], needle[n - 1]);
            let end = haystack.len() - n;
            let (mut i, mut misses) = (0, 0);
            while i <= end {
                i += find_byte(&haystack[i..=end], first)?;
                // (The first and last bytes matched: only the bytes between
                // are left to compare, none for a two-byte needle.)
                if haystack[i + n - 1] == last
                    && (n == 2 || haystack[i + 1..i + n - 1] == needle[1..n - 1])
                {
                    return Some(i);
                }
                i += 1;
                misses += 1;
                // A first byte that is everywhere: a call for each costs
                // more than looking at every sixteen bytes.
                if misses == 4 && i < 256 {
                    let mut found = None;
                    let rest = match_blocks(haystack, needle, i, |at| {
                        found = Some(at);
                        false
                    });
                    if found.is_some() {
                        return found;
                    }
                    i = rest;
                }
            }
            None
        }
    }
}

/// Looks at sixteen positions of `hay` at a time from `at` on for `needle`
/// (two bytes or more), by its first and last byte. `f` gets each match that
/// starts after the one before ended and says whether to go on. Returns where
/// the rest, too short for a step, starts.
#[inline]
fn match_blocks(
    hay: &[u8],
    needle: &[u8],
    mut at: usize,
    mut f: impl FnMut(usize) -> bool,
) -> usize {
    let n = needle.len();
    let (first, last) = (needle[0], needle[n - 1]);
    let mut free = at;
    while let (Some(a), Some(b)) = (
        hay.get(at..).and_then(<[u8]>::first_chunk::<16>),
        hay.get(at + n - 1..).and_then(<[u8]>::first_chunk::<16>),
    ) {
        let mut hits = crate::blocks::both(a, first, b, last);
        while hits != 0 {
            let i = at + hits.trailing_zeros() as usize;
            hits &= hits - 1;
            if i >= free && (n == 2 || hay[i + 1..i + n - 1] == needle[1..n - 1]) {
                if !f(i) {
                    return i;
                }
                free = i + n;
            }
        }
        at += 16;
    }
    at.max(free)
}

/// Calls `f` with the offset of each occurrence of `needle` (not empty) in
/// `hay`, from left to right, none overlapping the one before.
pub fn for_each_match(hay: &[u8], needle: &[u8], mut f: impl FnMut(usize)) {
    let mut at = 0;
    while let Some(r) = memnstr(&hay[at..], needle) {
        f(at + r);
        at += r + needle.len();
        // Matches close together: see `memnstr`.
        if r < 64 && needle.len() > 1 {
            at = match_blocks(hay, needle, at, |i| {
                f(i);
                true
            });
        }
    }
}

/// `php_memnistr()`: offset of the first occurrence of `needle` in
/// `haystack` under ASCII case folding, compared in place (what
/// [`memnstr`] over both strings lowercased finds, without the copies).
pub fn memnistr(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    match needle.len() {
        0 => Some(0),
        n if n > haystack.len() => None,
        n => {
            // Candidates are the positions of either case of the first byte,
            // found eight bytes a step.
            let lower = needle[0].to_ascii_lowercase();
            let upper = needle[0].to_ascii_uppercase();
            let end = haystack.len() - n;
            if end >= 32 {
                return memnistr_long(haystack, needle, lower, upper);
            }
            let mut i = 0;
            while i <= end {
                i += find_any_byte2(&haystack[i..=end], lower, upper)?;
                if haystack[i..i + n].eq_ignore_ascii_case(needle) {
                    return Some(i);
                }
                i += 1;
            }
            None
        }
    }
}

/// [`memnistr`] over a long window: the next position of each case of
/// the needle's first byte found with `memchr` (vectorised in the C
/// library, where the 8-byte steps cost ~1.75 instructions a byte), each
/// searched again only once it is passed.
fn memnistr_long(haystack: &[u8], needle: &[u8], lower: u8, upper: u8) -> Option<usize> {
    let n = needle.len();
    let window = &haystack[..=haystack.len() - n];
    let from = |start: usize, b: u8| {
        window
            .get(start..)
            .and_then(|w| find_byte(w, b))
            .map(|p| p + start)
    };
    let mut next_lower = from(0, lower);
    let mut next_upper = if upper == lower { None } else { from(0, upper) };
    loop {
        let i = match (next_lower, next_upper) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => return None,
        };
        if haystack[i..i + n].eq_ignore_ascii_case(needle) {
            return Some(i);
        }
        if next_lower == Some(i) {
            next_lower = from(i + 1, lower);
        } else {
            next_upper = from(i + 1, upper);
        }
    }
}

/// `zend_memnrstr()`: offset of the last occurrence of `needle` in
/// `haystack` (an empty needle matches at the end).
pub fn memnrstr(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    match needle.len() {
        0 => Some(haystack.len()),
        1 => rfind_byte(haystack, needle[0]),
        n if n > haystack.len() => None,
        n => {
            // Scan back for the needle's last byte (memrchr), then compare
            // the first byte and the whole needle only at those hits.
            let (first, last) = (needle[0], needle[n - 1]);
            let mut end = haystack.len();
            while end >= n {
                let at = rfind_byte(&haystack[n - 1..end], last)?;
                let start = at;
                if haystack[start] == first && &haystack[start..start + n] == needle {
                    return Some(start);
                }
                end = start + n - 1;
            }
            None
        }
    }
}

/// `php_memnristr()`: offset of the last occurrence of `needle` in
/// `haystack` under ASCII case folding, compared in place (what
/// [`memnrstr`] over both strings lowercased finds, without the copies).
pub fn memnristr(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    match needle.len() {
        0 => Some(haystack.len()),
        1 => {
            let c = needle[0].to_ascii_lowercase();
            haystack.iter().rposition(|&b| b.to_ascii_lowercase() == c)
        }
        n if n > haystack.len() => None,
        n => {
            let first = needle[0].to_ascii_lowercase();
            let last = needle[n - 1].to_ascii_lowercase();
            let end = haystack.len() - n;
            (0..=end).rev().find(|&i| {
                haystack[i].to_ascii_lowercase() == first
                    && haystack[i + n - 1].to_ascii_lowercase() == last
                    && haystack[i..i + n].eq_ignore_ascii_case(needle)
            })
        }
    }
}

fn not_contained(func: &'static str, arg: u32, name: &str) -> StdError {
    StdError::arg_value(
        func,
        arg,
        name,
        "must be contained in argument #1 ($haystack)",
    )
}

/// Backs `substr(string $string, int $offset, ?int $length = null)`.
pub fn substr(s: &[u8], offset: i64, length: Option<i64>) -> &[u8] {
    let len = s.len();
    let f = if offset < 0 {
        // -(size_t)f > len  ⇔  |f| > len
        if offset.unsigned_abs() > len as u64 {
            0
        } else {
            len - to_usize(-offset)
        }
    } else if to_usize(offset) > len {
        return &[];
    } else {
        to_usize(offset)
    };
    let rest = len - f;
    let l = match length {
        None => rest,
        Some(l) if l < 0 => {
            if l.unsigned_abs() > rest as u64 {
                0
            } else {
                rest - to_usize(-l)
            }
        }
        Some(l) => to_usize(l).min(rest),
    };
    &s[f..f + l]
}

/// Backs `substr_replace()` for one string: replaces `length` bytes at
/// `offset` (both PHP-normalised; `None` length means "to the end") with
/// `replacement`.
///
/// For array arguments the VM calls this per element.  When `$offset` /
/// `$length` are arrays, a missing entry means offset `0` / length `None`;
/// when `$replace` is an array a missing entry means `""` (and in
/// single-string mode only its first element is used).  Array offsets or
/// lengths with a string subject are the `TypeError`s
/// [`substr_replace_array_error`] builds.
pub fn substr_replace(s: &[u8], replacement: &[u8], offset: i64, length: Option<i64>) -> Vec<u8> {
    let (f, l) = substr_replace_range(s.len(), offset, length);
    let mut out = Vec::with_capacity(s.len() - l + replacement.len());
    out.extend_from_slice(&s[..f]);
    out.extend_from_slice(replacement);
    out.extend_from_slice(&s[f + l..]);
    out
}

/// The clamped `(start, length)` of the bytes of a subject of `len` bytes
/// that `substr_replace()` replaces (`f` and `l` of `php_substr_replace`):
/// the result is `s[..start] + replacement + s[start + length..]`.
#[must_use]
pub fn substr_replace_range(len: usize, offset: i64, length: Option<i64>) -> (usize, usize) {
    let len = len_i64(len);
    let mut f = offset;
    if f < 0 {
        f = (len + f).max(0);
    } else if f > len {
        f = len;
    }
    let mut l = length.unwrap_or(len);
    if l < 0 {
        l = ((len - f) + l).max(0);
    }
    if l > len {
        l = len;
    }
    if f + l > len {
        l = len - f;
    }
    (to_usize(f), to_usize(l))
}

/// The `TypeError` for `substr_replace()` with a string subject and an
/// array `$offset` (`arg_num` 3) or `$length` (`arg_num` 4).
pub fn substr_replace_array_error(arg_num: u32) -> StdError {
    let name = if arg_num == 3 { "offset" } else { "length" };
    StdError::arg_type(
        "substr_replace",
        arg_num,
        name,
        "cannot be an array when working on a single string",
    )
}

/// Backs `substr_count(string $haystack, string $needle, int $offset = 0,
/// ?int $length = null)`.
pub fn substr_count(
    haystack: &[u8],
    needle: &[u8],
    offset: i64,
    length: Option<i64>,
) -> StdResult<i64> {
    if needle.is_empty() {
        return Err(StdError::arg_value(
            "substr_count",
            2,
            "needle",
            "must not be empty",
        ));
    }
    let mut h = haystack;
    if offset != 0 {
        let mut o = offset;
        if o < 0 {
            o += len_i64(h.len());
        }
        if o < 0 || to_usize(o) > h.len() {
            return Err(not_contained("substr_count", 3, "offset"));
        }
        h = &h[to_usize(o)..];
    }
    if let Some(mut l) = length {
        if l < 0 {
            l += len_i64(h.len());
        }
        if l < 0 || to_usize(l) > h.len() {
            return Err(not_contained("substr_count", 4, "length"));
        }
        h = &h[..to_usize(l)];
    }
    if needle.len() > h.len() {
        return Ok(0);
    }
    let mut count = 0i64;
    let mut p = 0;
    if needle.len() == 1 {
        let b = needle[0];
        // A short subject: memchr to the first hit (a subject without
        // one is skipped at its speed), the rest counted eight bytes a
        // step. A long one is skipped through with memchr between the hits.
        if h.len() <= 512 {
            let Some(first) = find_byte(h, b) else {
                return Ok(0);
            };
            #[allow(clippy::cast_possible_wrap)]
            return Ok(1 + count_byte(&h[first + 1..], b) as i64);
        }
        while let Some(r) = find_byte(&h[p..], b) {
            p += r + 1;
            count += 1;
        }
    } else if h.len() <= 64 {
        // A short subject is scanned in place: each hit through `memnstr`
        // cost a `memchr` and a `memcmp` call.
        let (first, rest) = (needle[0], &needle[1..]);
        let end = h.len() - needle.len();
        while p <= end {
            if h[p] == first
                && h[p + 1..p + needle.len()]
                    .iter()
                    .zip(rest)
                    .all(|(a, b)| a == b)
            {
                count += 1;
                p += needle.len();
            } else {
                p += 1;
            }
        }
    } else {
        while let Some(r) = memnstr(&h[p..], needle) {
            p += r + needle.len();
            count += 1;
        }
    }
    Ok(count)
}

fn forward_offset(func: &'static str, len: usize, offset: i64) -> StdResult<usize> {
    let o = if offset < 0 {
        offset + len_i64(len)
    } else {
        offset
    };
    if o < 0 || to_usize(o) > len {
        return Err(not_contained(func, 3, "offset"));
    }
    Ok(to_usize(o))
}

/// Backs `strpos(string $haystack, string $needle, int $offset = 0):
/// int|false` (`None` = `false`).
pub fn strpos(haystack: &[u8], needle: &[u8], offset: i64) -> StdResult<Option<i64>> {
    let o = forward_offset("strpos", haystack.len(), offset)?;
    Ok(memnstr(&haystack[o..], needle).map(|p| len_i64(o + p)))
}

/// [`strpos`] from offset 0, which cannot fail.
#[inline]
#[must_use]
pub fn strpos_from_start(haystack: &[u8], needle: &[u8]) -> Option<i64> {
    memnstr(haystack, needle).map(len_i64)
}

/// Backs `stripos()`: like [`strpos`] with ASCII case folding.
pub fn stripos(haystack: &[u8], needle: &[u8], offset: i64) -> StdResult<Option<i64>> {
    let o = forward_offset("stripos", haystack.len(), offset)?;
    Ok(memnistr(&haystack[o..], needle).map(|p| len_i64(o + p)))
}

/// Computes the `[p, e)` window `strrpos()`/`strripos()` search in.
fn reverse_window(
    func: &'static str,
    len: usize,
    needle_len: usize,
    offset: i64,
) -> StdResult<(usize, usize)> {
    if offset >= 0 {
        if to_usize(offset) > len {
            return Err(not_contained(func, 3, "offset"));
        }
        Ok((to_usize(offset), len))
    } else {
        let neg = offset.unsigned_abs();
        if offset < -i64::MAX || neg > len as u64 {
            return Err(not_contained(func, 3, "offset"));
        }
        let neg = usize::try_from(neg).unwrap_or(usize::MAX);
        let e = if neg < needle_len {
            len
        } else {
            len - neg + needle_len
        };
        Ok((0, e))
    }
}

/// Backs `strrpos(string $haystack, string $needle, int $offset = 0)`.
pub fn strrpos(haystack: &[u8], needle: &[u8], offset: i64) -> StdResult<Option<i64>> {
    let (p, e) = reverse_window("strrpos", haystack.len(), needle.len(), offset)?;
    Ok(memnrstr(&haystack[p..e], needle).map(|r| len_i64(p + r)))
}

/// Backs `strripos()`: like [`strrpos`] with ASCII case folding.
pub fn strripos(haystack: &[u8], needle: &[u8], offset: i64) -> StdResult<Option<i64>> {
    let len = haystack.len();
    if needle.len() == 1 {
        // Single-byte fast path: the window ends at the last byte (or at
        // len + offset for negative offsets) inclusively.
        let (p, e_incl) = if offset >= 0 {
            if to_usize(offset) > len {
                return Err(not_contained("strripos", 3, "offset"));
            }
            (to_usize(offset), len.checked_sub(1))
        } else {
            let neg = offset.unsigned_abs();
            if offset < -i64::MAX || neg > len as u64 {
                return Err(not_contained("strripos", 3, "offset"));
            }
            (0, Some(len - usize::try_from(neg).unwrap_or(len)))
        };
        let lowered = needle[0].to_ascii_lowercase();
        let Some(mut e) = e_incl else { return Ok(None) };
        loop {
            if e < p {
                return Ok(None);
            }
            if haystack.get(e).copied().unwrap_or(0).to_ascii_lowercase() == lowered {
                return Ok(Some(len_i64(e)));
            }
            if e == 0 {
                return Ok(None);
            }
            e -= 1;
        }
    }
    let (p, e) = reverse_window("strripos", len, needle.len(), offset)?;
    Ok(memnristr(&haystack[p..e], needle).map(|r| len_i64(p + r)))
}

fn split_at_found(haystack: &[u8], found: Option<usize>, before: bool) -> Option<&[u8]> {
    found.map(|f| {
        if before {
            &haystack[..f]
        } else {
            &haystack[f..]
        }
    })
}

/// Backs `strstr(string $haystack, string $needle, bool $before_needle =
/// false): string|false`, as a slice of `haystack`.
pub fn strstr_slice<'a>(
    haystack: &'a [u8],
    needle: &[u8],
    before_needle: bool,
) -> Option<&'a [u8]> {
    split_at_found(haystack, memnstr(haystack, needle), before_needle)
}

/// Backs `stristr()` ([`strstr_slice`] with ASCII case folding).
pub fn stristr_slice<'a>(
    haystack: &'a [u8],
    needle: &[u8],
    before_needle: bool,
) -> Option<&'a [u8]> {
    let found = memnistr(haystack, needle);
    split_at_found(haystack, found, before_needle)
}

/// Backs `strrchr()` as a slice of `haystack`: searches for the last
/// occurrence of the *first byte* of `needle` (a NUL byte when `needle` is
/// empty).
pub fn strrchr_slice<'a>(
    haystack: &'a [u8],
    needle: &[u8],
    before_needle: bool,
) -> Option<&'a [u8]> {
    let c = needle.first().copied().unwrap_or(0);
    split_at_found(
        haystack,
        haystack.iter().rposition(|&x| x == c),
        before_needle,
    )
}

/// Backs `strstr(string $haystack, string $needle, bool $before_needle =
/// false): string|false`.
pub fn strstr(haystack: &[u8], needle: &[u8], before_needle: bool) -> Option<Vec<u8>> {
    strstr_slice(haystack, needle, before_needle).map(<[u8]>::to_vec)
}

/// Backs `stristr()`: like [`strstr`] with ASCII case folding.
pub fn stristr(haystack: &[u8], needle: &[u8], before_needle: bool) -> Option<Vec<u8>> {
    stristr_slice(haystack, needle, before_needle).map(<[u8]>::to_vec)
}

/// Backs `strrchr(string $haystack, string $needle, bool $before_needle =
/// false)`: searches for the last occurrence of the *first byte* of
/// `needle` (a NUL byte when `needle` is empty).
pub fn strrchr(haystack: &[u8], needle: &[u8], before_needle: bool) -> Option<Vec<u8>> {
    strrchr_slice(haystack, needle, before_needle).map(<[u8]>::to_vec)
}

/// Backs `str_contains()`.
pub fn str_contains(haystack: &[u8], needle: &[u8]) -> bool {
    memnstr(haystack, needle).is_some()
}

/// Backs `str_starts_with()`.
pub fn str_starts_with(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.starts_with(needle)
}

/// Backs `str_ends_with()`.
pub fn str_ends_with(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.ends_with(needle)
}

/// `php_strcspn()`: length of the prefix of `s` made of bytes *not* in
/// `chars`.
#[inline]
pub(crate) fn strcspn_raw(s: &[u8], chars: &[u8]) -> usize {
    span(s, chars, false)
}

/// Evaluates an SSE2 1..=4-byte set comparison on 16 bytes `v`, returning the
/// 16-bit stop mask (`MUST_MATCH = true` for `strspn`, `false` for `strcspn`).
#[cfg(target_arch = "x86_64")]
#[allow(clippy::inline_always)]
#[inline(always)]
fn sse2_small_mask<const N: usize, const MUST_MATCH: bool>(
    v: core::arch::x86_64::__m128i,
    v0: core::arch::x86_64::__m128i,
    v1: core::arch::x86_64::__m128i,
    v2: core::arch::x86_64::__m128i,
    v3: core::arch::x86_64::__m128i,
) -> u32 {
    use core::arch::x86_64::{_mm_cmpeq_epi8, _mm_movemask_epi8, _mm_or_si128};
    // SAFETY: SSE2 is guaranteed on baseline x86-64; these intrinsics operate
    // purely on XMM registers.
    unsafe {
        let mut m = _mm_cmpeq_epi8(v, v0);
        if N >= 2 {
            m = _mm_or_si128(m, _mm_cmpeq_epi8(v, v1));
        }
        if N >= 3 {
            m = _mm_or_si128(m, _mm_cmpeq_epi8(v, v2));
        }
        if N >= 4 {
            m = _mm_or_si128(m, _mm_cmpeq_epi8(v, v3));
        }
        let bits = _mm_movemask_epi8(m).cast_unsigned();
        if MUST_MATCH {
            bits ^ 0xffff
        } else {
            bits
        }
    }
}

/// SSE2 16-byte/iter `strspn`/`strcspn` scanner for 1..=4 character masks on
/// `s.len() >= 16` without zeroing a 256-byte table.
#[cfg(target_arch = "x86_64")]
#[inline]
fn span_sse2_small<const N: usize, const MUST_MATCH: bool>(s: &[u8], set: [u8; 4]) -> usize {
    use core::arch::x86_64::{_mm_loadu_si128, _mm_set1_epi8};
    let len = s.len();
    debug_assert!(len >= 16);
    let ptr = s.as_ptr();
    let last = len - 16;

    // SAFETY: SSE2 is guaranteed on baseline x86-64; `len >= 16` ensures every
    // unaligned 16-byte load (`pos < last` and `last = len - 16`) lies within `s`.
    #[allow(clippy::cast_ptr_alignment)]
    unsafe {
        let v0 = _mm_set1_epi8(set[0].cast_signed());
        let v1 = _mm_set1_epi8(set[1].cast_signed());
        let v2 = _mm_set1_epi8(set[2].cast_signed());
        let v3 = _mm_set1_epi8(set[3].cast_signed());

        let mut pos = 0usize;
        while pos < last {
            let v = _mm_loadu_si128(ptr.add(pos).cast());
            let mask = sse2_small_mask::<N, MUST_MATCH>(v, v0, v1, v2, v3);
            if mask != 0 {
                return pos + mask.trailing_zeros() as usize;
            }
            pos += 16;
        }
        let v = _mm_loadu_si128(ptr.add(last).cast());
        let mask = sse2_small_mask::<N, MUST_MATCH>(v, v0, v1, v2, v3) >> (pos - last);
        if mask != 0 {
            return pos + mask.trailing_zeros() as usize;
        }
        len
    }
}

/// Builds exact 16-byte `(lo_lut, hi_lut)` nibble tables for SSSE3 `pshufb`
/// membership testing whenever `chars` spans at most 8 distinct high nibbles
/// (which covers 100% of all ASCII character sets of any size).
#[cfg(target_arch = "x86_64")]
#[inline]
fn build_nibble_luts(chars: &[u8]) -> Option<([u8; 16], [u8; 16])> {
    let mut lo_lut = [0u8; 16];
    let mut hi_lut = [0u8; 16];
    let mut shift = 0u32;
    for &c in chars {
        let hi = usize::from(c >> 4);
        let mut bit = hi_lut[hi];
        if bit == 0 {
            if shift >= 8 {
                return None;
            }
            bit = 1u8 << shift;
            hi_lut[hi] = bit;
            shift += 1;
        }
        lo_lut[usize::from(c & 0x0f)] |= bit;
    }
    Some((lo_lut, hi_lut))
}

/// SSSE3 `pshufb` 16-byte/iter `strspn`/`strcspn` scanner using exact nibble
/// lookup tables (`lo_lut[b & 0x0f] & hi_lut[b >> 4] != 0` iff `b` is in set).
///
/// # Safety
/// Caller must have verified SSSE3 support via `is_x86_feature_detected!("ssse3")`
/// and `s.len() >= 16`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn span_ssse3<const MUST_MATCH: bool>(
    s: &[u8],
    lo_lut: &[u8; 16],
    hi_lut: &[u8; 16],
) -> usize {
    use core::arch::x86_64::{
        _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_set1_epi8,
        _mm_setzero_si128, _mm_shuffle_epi8, _mm_srli_epi16,
    };
    let len = s.len();
    debug_assert!(len >= 16);
    let ptr = s.as_ptr();
    let last = len - 16;

    // SAFETY: caller verified SSSE3 support; `lo_lut` and `hi_lut` are 16 bytes
    // each; `len >= 16` ensures every unaligned 16-byte load (`pos < last` and
    // `last = len - 16`) lies strictly within `s`.
    #[allow(clippy::cast_ptr_alignment)]
    unsafe {
        let lo_tbl = _mm_loadu_si128(lo_lut.as_ptr().cast());
        let hi_tbl = _mm_loadu_si128(hi_lut.as_ptr().cast());
        let nib_mask = _mm_set1_epi8(0x0f);
        let zero = _mm_setzero_si128();

        let mut pos = 0usize;
        while pos < last {
            let v = _mm_loadu_si128(ptr.add(pos).cast());
            let lo = _mm_and_si128(v, nib_mask);
            let hi = _mm_and_si128(_mm_srli_epi16(v, 4), nib_mask);
            let hit = _mm_and_si128(_mm_shuffle_epi8(lo_tbl, lo), _mm_shuffle_epi8(hi_tbl, hi));
            let not_in = _mm_movemask_epi8(_mm_cmpeq_epi8(hit, zero)).cast_unsigned();
            let mask = if MUST_MATCH { not_in } else { not_in ^ 0xffff };
            if mask != 0 {
                return pos + mask.trailing_zeros() as usize;
            }
            pos += 16;
        }
        let v = _mm_loadu_si128(ptr.add(last).cast());
        let lo = _mm_and_si128(v, nib_mask);
        let hi = _mm_and_si128(_mm_srli_epi16(v, 4), nib_mask);
        let hit = _mm_and_si128(_mm_shuffle_epi8(lo_tbl, lo), _mm_shuffle_epi8(hi_tbl, hi));
        let not_in = _mm_movemask_epi8(_mm_cmpeq_epi8(hit, zero)).cast_unsigned();
        let mask = (if MUST_MATCH { not_in } else { not_in ^ 0xffff }) >> (pos - last);
        if mask != 0 {
            return pos + mask.trailing_zeros() as usize;
        }
        len
    }
}

/// 4x-unrolled 256-byte lookup table scanner for `strspn`/`strcspn` fallback.
#[inline]
fn span_table_unrolled(s: &[u8], chars: &[u8], must_match: bool) -> usize {
    let mut table = [false; 256];
    for &c in chars {
        table[usize::from(c)] = true;
    }
    let len = s.len();
    let mut i = 0;
    while i + 4 <= len {
        if table[usize::from(s[i])] != must_match {
            return i;
        }
        if table[usize::from(s[i + 1])] != must_match {
            return i + 1;
        }
        if table[usize::from(s[i + 2])] != must_match {
            return i + 2;
        }
        if table[usize::from(s[i + 3])] != must_match {
            return i + 3;
        }
        i += 4;
    }
    while i < len {
        if table[usize::from(s[i])] != must_match {
            return i;
        }
        i += 1;
    }
    len
}

/// `php_strspn_strcspn_common()`: the length of the prefix of `s` whose
/// bytes are all in `chars` (`must_match`, `strspn`) or all not in it
/// (`strcspn`).
///
/// - 1..=4 mask bytes skip zeroing a 256-byte table and scan 16 bytes/iter via
///   SSE2 on x86-64 (`strcspn` on 1 byte uses glibc `memchr`).
/// - 5+ mask bytes on `s.len() >= 16` use runtime-detected SSSE3 `pshufb`
///   nibble-bitsets (exact for all ASCII sets and any set with `<= 8` distinct
///   high nibbles), falling back to a 32-byte bitset on short inputs (`< 16`)
///   or a 4x-unrolled 256-byte lookup table otherwise.
#[inline]
fn span(s: &[u8], chars: &[u8], must_match: bool) -> usize {
    if s.is_empty() {
        return 0;
    }
    match *chars {
        [] => {
            if must_match {
                0
            } else {
                s.len()
            }
        }
        [c] => {
            if !must_match {
                if s[0] == c {
                    return 0;
                }
                if s.len() >= 16 {
                    return find_byte(s, c).unwrap_or(s.len());
                }
                return s.iter().position(|&b| b == c).unwrap_or(s.len());
            }
            if s[0] != c {
                return 0;
            }
            #[cfg(target_arch = "x86_64")]
            if s.len() >= 16 {
                return span_sse2_small::<1, true>(s, [c, c, c, c]);
            }
            s.iter().position(|&b| b != c).unwrap_or(s.len())
        }
        [c0, c1] => {
            #[cfg(target_arch = "x86_64")]
            if s.len() >= 16 {
                return if must_match {
                    span_sse2_small::<2, true>(s, [c0, c1, c0, c0])
                } else {
                    span_sse2_small::<2, false>(s, [c0, c1, c0, c0])
                };
            }
            s.iter()
                .position(|&byte| (byte == c0 || byte == c1) != must_match)
                .unwrap_or(s.len())
        }
        [c0, c1, c2] => {
            #[cfg(target_arch = "x86_64")]
            if s.len() >= 16 {
                return if must_match {
                    span_sse2_small::<3, true>(s, [c0, c1, c2, c0])
                } else {
                    span_sse2_small::<3, false>(s, [c0, c1, c2, c0])
                };
            }
            s.iter()
                .position(|&byte| (byte == c0 || byte == c1 || byte == c2) != must_match)
                .unwrap_or(s.len())
        }
        [c0, c1, c2, c3] => {
            #[cfg(target_arch = "x86_64")]
            if s.len() >= 16 {
                return if must_match {
                    span_sse2_small::<4, true>(s, [c0, c1, c2, c3])
                } else {
                    span_sse2_small::<4, false>(s, [c0, c1, c2, c3])
                };
            }
            s.iter()
                .position(|&byte| {
                    (byte == c0 || byte == c1 || byte == c2 || byte == c3) != must_match
                })
                .unwrap_or(s.len())
        }
        _ => {
            if s.len() < 16 {
                let mut bits = [0u64; 4];
                for &c in chars {
                    bits[usize::from(c >> 6)] |= 1u64 << (c & 63);
                }
                return s
                    .iter()
                    .position(|&b| ((bits[usize::from(b >> 6)] >> (b & 63)) & 1 != 0) != must_match)
                    .unwrap_or(s.len());
            }
            #[cfg(target_arch = "x86_64")]
            if std::arch::is_x86_feature_detected!("ssse3") {
                if let Some((lo_lut, hi_lut)) = build_nibble_luts(chars) {
                    // SAFETY: `is_x86_feature_detected!("ssse3")` confirmed SSSE3
                    // support and `s.len() >= 16` was checked right above.
                    return unsafe {
                        if must_match {
                            span_ssse3::<true>(s, &lo_lut, &hi_lut)
                        } else {
                            span_ssse3::<false>(s, &lo_lut, &hi_lut)
                        }
                    };
                }
            }
            span_table_unrolled(s, chars, must_match)
        }
    }
}

/// Backs `strpbrk(string $string, string $characters): string|false`.
pub fn strpbrk(s: &[u8], chars: &[u8]) -> StdResult<Option<Vec<u8>>> {
    if chars.is_empty() {
        return Err(StdError::arg_value(
            "strpbrk",
            2,
            "characters",
            "must be a non-empty string",
        ));
    }
    let shift = strcspn_raw(s, chars);
    Ok((shift < s.len()).then(|| s[shift..].to_vec()))
}

fn spn_window(s: &[u8], offset: i64, length: Option<i64>) -> &[u8] {
    let len = len_i64(s.len());
    let start = if offset < 0 {
        (offset + len).max(0)
    } else {
        offset.min(len)
    };
    let remain = len - start;
    let l = match length {
        None => remain,
        Some(l) if l < 0 => (l + remain).max(0),
        Some(l) => l.min(remain),
    };
    &s[to_usize(start)..to_usize(start + l)]
}

/// Backs `strspn(string $string, string $characters, int $offset = 0,
/// ?int $length = null): int`.
pub fn strspn(s: &[u8], chars: &[u8], offset: i64, length: Option<i64>) -> i64 {
    len_i64(span(spn_window(s, offset, length), chars, true))
}

/// Backs `strcspn(string $string, string $characters, int $offset = 0,
/// ?int $length = null): int`.
pub fn strcspn(s: &[u8], chars: &[u8], offset: i64, length: Option<i64>) -> i64 {
    len_i64(strcspn_raw(spn_window(s, offset, length), chars))
}

/// Backs `explode(string $separator, string $string, int $limit =
/// PHP_INT_MAX): array`.
pub fn explode(delim: &[u8], s: &[u8], limit: i64) -> StdResult<Vec<Vec<u8>>> {
    Ok(explode_slices(delim, s, limit)?
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect())
}

/// [`explode`] as borrowed pieces of `s` (`php_explode()` /
/// `php_explode_negative_limit()`), so the caller can build each element
/// without an intermediate copy: a piece that is all of `s` is `s` itself.
pub fn explode_slices<'a>(delim: &[u8], s: &'a [u8], limit: i64) -> StdResult<Vec<&'a [u8]>> {
    if delim.is_empty() {
        return Err(StdError::arg_value(
            "explode",
            1,
            "separator",
            "must not be empty, use str_split() to split a string into characters",
        ));
    }
    if s.is_empty() {
        return Ok(if limit >= 0 { vec![s] } else { Vec::new() });
    }
    if limit == 0 || limit == 1 {
        return Ok(vec![s]);
    }
    let mut pieces: Vec<&[u8]> = Vec::new();
    let mut p = 0;
    if let [d] = delim {
        // One byte: one walk over the string (a search per piece costs
        // more than it saves for the short pieces this mostly splits).
        for (i, &c) in s.iter().enumerate() {
            if c == *d {
                if limit > 1 && len_i64(pieces.len()) == limit - 1 {
                    break;
                }
                pieces.push(&s[p..i]);
                p = i + 1;
            }
        }
    } else {
        while let Some(r) = memnstr(&s[p..], delim) {
            // With a positive limit the last element holds the unsplit
            // remainder.
            if limit > 1 && len_i64(pieces.len()) == limit - 1 {
                break;
            }
            pieces.push(&s[p..p + r]);
            p += r + delim.len();
        }
    }
    pieces.push(&s[p..]);
    if limit < 0 {
        let n = pieces.len();
        if n == 1 {
            return Ok(Vec::new());
        }
        let keep = len_i64(n) + limit;
        pieces.truncate(if keep > 0 { to_usize(keep) } else { 0 });
    }
    Ok(pieces)
}

/// Every piece of `s` between the occurrences of `delim`, front to back
/// (`php_explode()` with a limit above their number: the pieces
/// [`explode_slices`] gives then), found as they are taken, without a
/// vector of them. An empty `delim` gives `s` alone.
pub fn split_all<'a>(delim: &'a [u8], s: &'a [u8]) -> SplitAll<'a> {
    SplitAll {
        delim,
        rest: Some(s),
    }
}

/// The iterator of [`split_all`].
#[derive(Debug, Clone)]
pub struct SplitAll<'a> {
    delim: &'a [u8],
    /// What is left to split; `None` once the last piece was given.
    rest: Option<&'a [u8]>,
}

impl<'a> Iterator for SplitAll<'a> {
    type Item = &'a [u8];

    #[inline]
    fn next(&mut self) -> Option<&'a [u8]> {
        let rest = self.rest?;
        // A one-byte separator (the usual `explode(',', ...)`) is looked
        // for here, without a `memnstr` call per piece.
        let found = match *self.delim {
            [] => None,
            [c] => rest.iter().position(|&b| b == c),
            _ => memnstr(rest, self.delim),
        };
        match found {
            Some(r) => {
                self.rest = rest.get(r + self.delim.len()..);
                rest.get(..r)
            }
            None => {
                self.rest = None;
                Some(rest)
            }
        }
    }
}

/// The per-request state behind `strtok()` (`BG(strtok_string)` /
/// `BG(strtok_last)`).
#[derive(Debug, Clone, Default)]
pub struct Strtok {
    state: Option<(Vec<u8>, usize)>,
}

impl Strtok {
    /// A tokenizer with no string set.
    pub fn new() -> Self {
        Self::default()
    }

    /// `strtok(string $string, string $token)`: starts tokenizing `s` and
    /// returns the first token (`None` = `false`).
    pub fn start(&mut self, s: &[u8], token: &[u8], notices: &mut Notices) -> Option<Vec<u8>> {
        self.state = Some((s.to_vec(), 0));
        self.next(token, notices)
    }

    /// `strtok(string $token)` (the one-argument form, and also the
    /// two-argument form with `$token === null`): returns the next token
    /// (`None` = `false`).  Warns when no string has been set.
    pub fn next(&mut self, token: &[u8], notices: &mut Notices) -> Option<Vec<u8>> {
        let Some((s, last)) = self.state.as_mut() else {
            notices.push(Notice::warning(
                "strtok",
                "Both arguments must be provided when starting tokenization",
            ));
            return None;
        };
        let pe = s.len();
        let mut p = *last;
        if p >= pe {
            return None;
        }
        let mut table = [false; 256];
        for &c in token {
            table[usize::from(c)] = true;
        }
        let mut skipped = 0;
        while table[usize::from(s[p])] {
            p += 1;
            if p >= pe {
                self.state = None;
                return None;
            }
            skipped += 1;
        }
        p += 1;
        while p < pe && !table[usize::from(s[p])] {
            p += 1;
        }
        let tok = s[*last + skipped..p].to_vec();
        *last = p + 1;
        Some(tok)
    }
}

#[cfg(test)]
mod tests {
    /// `count_byte` counts as a naive filter does, for every byte value
    /// in and around each eight-byte step (bit 7 set or not).
    #[test]
    fn count_byte_matches_a_naive_count() {
        let bytes: [u8; 8] = [0, 1, b'j', 0x7f, 0x80, 0xfe, 0xff, b'a'];
        for len in [0usize, 1, 7, 8, 9, 16, 33, 100] {
            for (k, &fill) in bytes.iter().enumerate() {
                let h: Vec<u8> = (0..len)
                    .map(|i| {
                        if (i + k) % 3 == 0 {
                            fill
                        } else {
                            bytes[(i * 5 + k) % 8]
                        }
                    })
                    .collect();
                for &b in &bytes {
                    #[allow(clippy::naive_bytecount)]
                    let naive = h.iter().filter(|&&c| c == b).count();
                    assert_eq!(count_byte(&h, b), naive, "{len} {fill} {b}");
                }
            }
        }
    }

    /// `memnstr` finds the first occurrence, as a naive scan does, for
    /// needles of every length from none to past the haystack's (two-byte
    /// ones compare only their first and last bytes).
    #[test]
    fn memnstr_matches_a_naive_scan() {
        fn naive(h: &[u8], n: &[u8]) -> Option<usize> {
            if n.is_empty() {
                return Some(0);
            }
            h.windows(n.len()).position(|w| w == n)
        }
        let needles: [&[u8]; 10] = [
            b"",
            b"a",
            b"ab",
            b"ba",
            b"ca",
            b"aab",
            b"abca",
            b"cab",
            b"abcabcab",
            b"zz",
        ];
        for len in [0usize, 1, 2, 3, 7, 8, 31, 32, 33, 40] {
            let h: Vec<u8> = b"aabcabcaba".iter().copied().cycle().take(len).collect();
            for n in needles {
                assert_eq!(memnstr(&h, n), naive(&h, n), "{len} {n:?}");
            }
            if len > 0 {
                assert_eq!(memnstr(&h, &h[len - 1..]), naive(&h, &h[len - 1..]));
                assert_eq!(memnstr(&h, &h), Some(0));
            }
        }
    }

    #[test]
    fn for_each_byte_finds_every_byte() {
        let h: Vec<u8> = (0u8..=255)
            .chain([0, 0x80, 0x7f, 0xff, 1, 0x81])
            .cycle()
            .take(1037)
            .collect();
        for b in [0u8, 1, 0x7f, 0x80, 0x81, 0xfe, 0xff, b'e'] {
            for len in [0usize, 1, 7, 8, 9, 63, 64, 65, 1037] {
                let mut got = Vec::new();
                for_each_byte(&h[..len], b, |i| got.push(i));
                let want: Vec<usize> = (0..len).filter(|&i| h[i] == b).collect();
                assert_eq!(got, want, "{b} {len}");
            }
        }
        let mut got = Vec::new();
        for_each_byte(b"eeeeeeeeeee", b'e', |i| got.push(i));
        assert_eq!(got, (0..11).collect::<Vec<_>>());
    }

    #[test]
    fn memnrstr_matches_a_naive_scan() {
        fn naive(h: &[u8], n: &[u8]) -> Option<usize> {
            if n.is_empty() {
                return Some(h.len());
            }
            h.windows(n.len()).rposition(|w| w == n)
        }
        let needles: [&[u8]; 8] = [b"", b"a", b"b", b"ab", b"ba", b"aab", b"abcab", b"zz"];
        for len in [0usize, 1, 2, 3, 7, 8, 31, 32, 33, 40, 100] {
            let h: Vec<u8> = b"aabcabcaba".iter().copied().cycle().take(len).collect();
            for n in needles {
                assert_eq!(memnrstr(&h, n), naive(&h, n), "{len} {n:?}");
            }
            for b in [b'a', b'c', b'z', 0] {
                assert_eq!(rfind_byte(&h, b), h.iter().rposition(|&c| c == b));
            }
        }
    }

    /// The in-place scan of a short subject counts as `memnstr` does
    /// (non-overlapping, left to right) at every length around the limit.
    #[test]
    fn short_substr_count_matches_memnstr_scan() {
        fn by_memnstr(h: &[u8], n: &[u8]) -> i64 {
            let (mut p, mut c) = (0, 0);
            while let Some(r) = memnstr(&h[p..], n) {
                p += r + n.len();
                c += 1;
            }
            c
        }
        let needles: [&[u8]; 5] = [b"ab", b"aa", b"aba", b"abcabc", b"zz"];
        for len in [0usize, 1, 2, 5, 63, 64, 65, 70] {
            let h: Vec<u8> = b"abaabcabcaaab".iter().copied().cycle().take(len).collect();
            for n in needles {
                assert_eq!(
                    substr_count(&h, n, 0, None).ok(),
                    Some(by_memnstr(&h, n)),
                    "{len} {n:?}"
                );
            }
        }
    }

    /// `substr_count` of one byte counts the same through the one-pass path
    /// (up to 256 bytes) and the memchr loop above it.
    #[test]
    fn substr_count_single_byte() {
        for reps in [1, 40, 64, 65, 100] {
            let hay = b"abca".repeat(reps);
            assert_eq!(
                super::substr_count(&hay, b"a", 0, None).ok(),
                Some(2 * reps as i64)
            );
            assert_eq!(super::substr_count(&hay, b"z", 0, None).ok(), Some(0));
        }
    }

    /// `strpos_from_start` is `strpos` at offset 0 (oracle: `strpos("hello
    /// world", "o")` is 4, `"xyz"` is false, `""` as needle is 0).
    #[test]
    fn strpos_from_start_matches_strpos() {
        for (h, n) in [
            (&b"hello world"[..], &b"o"[..]),
            (b"hello world", b"xyz"),
            (b"hello world", b""),
            (b"", b""),
            (b"", b"a"),
            (b"hello world", b"world"),
            (b"hello world", b"worlds"),
        ] {
            assert_eq!(
                super::strpos_from_start(h, n),
                super::strpos(h, n, 0).unwrap()
            );
        }
        assert_eq!(super::strpos_from_start(b"hello world", b"o"), Some(4));
        assert_eq!(super::strpos_from_start(b"hello world", b"xyz"), None);
    }

    /// `find_byte` finds what `position` finds at every offset and length
    /// around the eight-byte steps, for bytes whose words carry and
    /// borrow (0x00, 0x01, 0x7f, 0x80, 0xff) and repeated matches.
    #[test]
    fn find_byte_matches_position() {
        let base: Vec<u8> = (0u8..=255)
            .cycle()
            .take(300)
            .map(|b| b.wrapping_mul(37))
            .collect();
        for b in [0x00u8, 0x01, 0x7f, 0x80, 0xff, b'a'] {
            for len in 0..40 {
                for at in 0..len {
                    let mut hay: Vec<u8> = base[..len]
                        .iter()
                        .map(|&c| if c == b { c ^ 1 } else { c })
                        .collect();
                    hay[at] = b;
                    if at + 3 < len {
                        hay[at + 3] = b;
                    }
                    assert_eq!(
                        super::find_byte(&hay, b),
                        Some(at),
                        "b={b} len={len} at={at}"
                    );
                }
                let hay: Vec<u8> = base[..len]
                    .iter()
                    .map(|&c| if c == b { c ^ 1 } else { c })
                    .collect();
                assert_eq!(super::find_byte(&hay, b), None);
            }
        }
        assert_eq!(
            super::find_byte(&base, base[299]),
            base.iter().position(|&c| c == base[299])
        );
    }
    use super::*;

    #[test]
    fn memnistr_on_long_haystacks_matches_a_naive_search() {
        // A small alphabet with both cases makes many candidate positions.
        let alphabet = b"aAbB-xX9";
        let mut seed: u32 = 12345;
        let mut next = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) as usize
        };
        for _ in 0..400 {
            let hlen = next() % 300;
            let hay: Vec<u8> = (0..hlen)
                .map(|_| alphabet[next() % alphabet.len()])
                .collect();
            let nlen = 1 + next() % 4;
            let needle: Vec<u8> = (0..nlen)
                .map(|_| alphabet[next() % alphabet.len()])
                .collect();
            let (lh, ln) = (hay.to_ascii_lowercase(), needle.to_ascii_lowercase());
            let naive = lh.windows(ln.len()).position(|w| w == &ln[..]);
            assert_eq!(memnistr(&hay, &needle), naive, "{hay:?} {needle:?}");
        }
    }

    #[test]
    fn memnistr_matches_lowercased_memnstr() {
        let hays: [&[u8]; 6] = [
            b"",
            b"A",
            b"Hello, World",
            b"aAaAb",
            b"x\xC4\xE4Ab",
            b"0123456789abcdefghijklmnopqrstu vwxyz, WoRlD, wOrLd, aab",
        ];
        let needles: [&[u8]; 7] = [b"", b"a", b"WORLD", b"o, w", b"AAB", b"\xe4", b"zz"];
        for h in hays {
            for n in needles {
                assert_eq!(
                    memnistr(h, n),
                    memnstr(&h.to_ascii_lowercase(), &n.to_ascii_lowercase()),
                    "{h:?} {n:?}"
                );
            }
        }
        // Oracle: stripos("Hello, World", "WORLD") is 7, stristr("aAaAb",
        // "AAB") is "aAb", stripos("x\xC4", "\xE4") is false (ASCII only).
        assert_eq!(stripos(b"Hello, World", b"WORLD", 0).ok(), Some(Some(7)));
        assert_eq!(stristr(b"aAaAb", b"AAB", false), Some(b"aAb".to_vec()));
        assert_eq!(stripos(b"x\xC4", b"\xE4", 0).ok(), Some(None));
    }

    #[test]
    fn memnstr_matches_naive_search() {
        let hays: [&[u8]; 6] = [
            b"",
            b"a",
            b"abcabcab",
            b"aaaaab",
            b"xyzxyzaxyzb",
            b"ab,cd,,ef,",
        ];
        let needles: [&[u8]; 8] = [
            b"a",
            b"ab",
            b"abc",
            b"cab",
            b"aab",
            b",,",
            b"zb",
            b"abcabcabc",
        ];
        for h in hays {
            for n in needles {
                let naive = if n.len() > h.len() {
                    None
                } else {
                    h.windows(n.len()).position(|w| w == n)
                };
                assert_eq!(memnstr(h, n), naive, "{h:?} {n:?}");
            }
        }
        assert_eq!(memnstr(b"abc", b""), Some(0));
    }

    #[test]
    fn substr_rules() {
        assert_eq!(substr(b"abcdef", -1, None), b"f");
        assert_eq!(substr(b"abcdef", -10, Some(2)), b"ab");
        assert_eq!(substr(b"abcdef", 10, None), b"");
        assert_eq!(substr(b"abcdef", 1, Some(-10)), b"");
        assert_eq!(substr(b"abc", i64::MIN, Some(i64::MIN)), b"");
        assert_eq!(substr_replace(b"Hello", b"J", 0, Some(1)), b"Jello");
        assert_eq!(substr_replace(b"Hello", b"!!", -1, Some(0)), b"Hell!!o");
    }

    #[test]
    fn explode_limits() {
        let e = |l| explode(b",", b"a,b,c", l).unwrap_or_default();
        assert_eq!(e(2), vec![b"a".to_vec(), b"b,c".to_vec()]);
        assert_eq!(e(-1), vec![b"a".to_vec(), b"b".to_vec()]);
        assert_eq!(e(0), vec![b"a,b,c".to_vec()]);
        assert_eq!(e(-5), Vec::<Vec<u8>>::new());
    }

    /// `split_all` gives the pieces `explode_slices` gives without a limit.
    #[test]
    fn split_all_matches_unlimited_explode() {
        let inputs: [&[u8]; 8] = [
            b"", b",", b"a", b"a,b,c", b",a,", b"a,,,b,,", b",,,,", b"abc",
        ];
        for d in [&b","[..], b",,", b"ab", b"abcd", b"a", b"\0"] {
            for s in inputs {
                let want = explode_slices(d, s, i64::MAX).unwrap_or_default();
                let got: Vec<&[u8]> = split_all(d, s).collect();
                assert_eq!(got, want, "{d:?} {s:?}");
            }
        }
        let alone: Vec<&[u8]> = split_all(b"", b"abc").collect();
        assert_eq!(alone, vec![&b"abc"[..]]);
    }

    #[test]
    fn explode_slices_match_php() {
        // Oracle: PHP 8.3 json_encode(explode(...)).
        let e = |d: &[u8], s: &'static [u8], l| explode_slices(d, s, l).unwrap_or_default();
        let none: Vec<&[u8]> = Vec::new();
        assert_eq!(e(b",", b"a,b,c", 3), vec![&b"a"[..], b"b", b"c"]);
        assert_eq!(e(b",", b"a,b,c", 4), vec![&b"a"[..], b"b", b"c"]);
        assert_eq!(e(b",", b",a,", -1), vec![&b""[..], b"a"]);
        assert_eq!(e(b",", b"", -1), none);
        assert_eq!(e(b",", b"", 0), vec![&b""[..]]);
        assert_eq!(e(b",", b"abc", -1), none);
        assert_eq!(e(b",,", b"a,,,b,,", 2), vec![&b"a"[..], b",b,,"]);
        assert_eq!(e(b",", b"a,b,c", -2), vec![&b"a"[..]]);
        assert!(explode_slices(b"", b"a", 1).is_err());
        // A piece that is the whole input is the input itself.
        let s: &[u8] = b"abc";
        assert!(std::ptr::eq(e(b",", s, i64::MAX)[0], s));
    }

    /// `strspn()`/`strcspn()` over one character, several, none, NUL and
    /// high bytes, and the offset/length window (`/usr/bin/php8.5 -n`).
    #[test]
    fn spans_by_table_and_single_byte() {
        let cases: [(&[u8], &[u8], i64, i64); 12] = [
            (b"  Hello World  ", b"W", 0, 8),
            (b"  Hello World  ", b" ", 2, 0),
            (b"abc", b"", 0, 3),
            (b"a\0b", b"\0", 0, 1),
            (b"a\0b", b"", 0, 3),
            (b"\xff\xfeab", b"\xfe\xff", 2, 0),
            (b"aaaaaaaaaaaaaaaaaaaab", b"a", 20, 0),
            (b"xyz", b"zyx", 3, 0),
            (b"hello", b"lo?", 0, 2),
            (b"", b"a", 0, 0),
            (b"abc", b"abc", 3, 0),
            (b"?#/", b"/?#", 3, 0),
        ];
        for (s, c, spn, cspn) in cases {
            assert_eq!(strspn(s, c, 0, None), spn, "strspn {s:?} {c:?}");
            assert_eq!(strcspn(s, c, 0, None), cspn, "strcspn {s:?} {c:?}");
        }
        assert_eq!(strcspn(b"abcd", b"cd", -3, Some(-1)), 1);
        assert_eq!(strspn(b"42 is", b"1234567890", 1, None), 1);
        assert_eq!(strcspn(b"abcd", b"x", 10, None), 0);
        assert_eq!(strspn(b"aaa", b"a", -10, Some(2)), 2);
        assert_eq!(strcspn(b"aaaa", b"b", 1, Some(-10)), 0);
        assert_eq!(strpbrk(b"This is", b"st").unwrap(), Some(b"s is".to_vec()));
    }

    #[test]
    fn strtok_state() {
        let mut n = Notices::new();
        let mut t = Strtok::new();
        assert_eq!(t.start(b"  a b  ", b" ", &mut n), Some(b"a".to_vec()));
        assert_eq!(t.next(b" ", &mut n), Some(b"b".to_vec()));
        assert_eq!(t.next(b" ", &mut n), None);
        assert!(n.is_empty());
        assert_eq!(t.next(b" ", &mut n), None);
        assert_eq!(n.len(), 1);
    }

    #[test]
    fn positions() {
        assert_eq!(
            strrpos(b"0123456789a123456789b", b"7", -5).ok(),
            Some(Some(7))
        );
        assert_eq!(strripos(b"aXa", b"x", -2).ok(), Some(Some(1)));
        assert!(strpos(b"abc", b"a", 4).is_err());
        assert_eq!(strspn(b"42 is the answer", b"1234567890", 0, None), 2);
        assert_eq!(strcspn(b"abcd", b"cd", -3, Some(-1)), 1);
    }

    /// SSE2/SSSE3/bitset/unrolled `strspn` and `strcspn` must match a naive
    /// reference across all lengths `0..=128` and mask sizes `0..=32` (including
    /// ASCII, NUL, high bytes with `<= 8` and `> 8` distinct high nibbles, and
    /// duplicates).
    #[test]
    fn sse2_ssse3_strspn_strcspn_match_naive_across_lengths_and_masks() {
        fn naive_span(s: &[u8], chars: &[u8], must_match: bool) -> usize {
            s.iter()
                .position(|b| chars.contains(b) != must_match)
                .unwrap_or(s.len())
        }

        let masks: &[&[u8]] = &[
            b"",
            b"/",
            b"\0",
            b"\xff",
            b"\r\n",
            b"/?#",
            b" \t\r\n",
            b"aeiou",
            b"0123456789",
            b"0123456789abcdefABCDEF",
            b"abcdefghijklmnopqrstuvwxyz012345",
            // Duplicates & NUL
            b"aa\0bb\0",
            // High bytes spanning <= 8 distinct high nibbles (SSSE3 path)
            b"\x00\x01\x7f\x80\x81\xc2\xc3\xfe\xff",
            // High bytes spanning > 8 distinct high nibbles (unrolled table fallback)
            b"\x00\x11\x22\x33\x44\x55\x66\x77\x88\x99\xaa\xbb\xcc\xdd\xee\xff",
        ];

        for &mask in masks {
            // Find one byte definitely not in `mask`.
            let out_byte = (0u8..=255).find(|b| !mask.contains(b)).unwrap_or(b'Z');

            for len in 0..=128 {
                // All non-matching bytes (exercises full-length strcspn / 0-length strspn).
                let all_out = vec![out_byte; len];
                assert_eq!(
                    span(&all_out, mask, false),
                    naive_span(&all_out, mask, false),
                    "all_out strcspn len={len} mask={mask:?}"
                );
                assert_eq!(
                    span(&all_out, mask, true),
                    naive_span(&all_out, mask, true),
                    "all_out strspn len={len} mask={mask:?}"
                );
                assert_eq!(
                    span_table_unrolled(&all_out, mask, false),
                    naive_span(&all_out, mask, false),
                    "unrolled all_out strcspn len={len}"
                );

                if !mask.is_empty() {
                    // All matching bytes (exercises full-length strspn / 0-length strcspn).
                    let all_in: Vec<u8> = (0..len).map(|i| mask[i % mask.len()]).collect();
                    assert_eq!(
                        span(&all_in, mask, true),
                        naive_span(&all_in, mask, true),
                        "all_in strspn len={len} mask={mask:?}"
                    );
                    assert_eq!(
                        span(&all_in, mask, false),
                        naive_span(&all_in, mask, false),
                        "all_in strcspn len={len} mask={mask:?}"
                    );

                    // Single stop byte at every key boundary around 16-byte SIMD lanes.
                    for at in [
                        0usize,
                        1,
                        7,
                        8,
                        15,
                        16,
                        17,
                        31,
                        32,
                        len / 2,
                        len.saturating_sub(1),
                    ] {
                        if at >= len {
                            continue;
                        }
                        let mut buf_c = vec![out_byte; len];
                        buf_c[at] = mask[at % mask.len()];
                        assert_eq!(
                            span(&buf_c, mask, false),
                            naive_span(&buf_c, mask, false),
                            "strcspn len={len} at={at} mask={mask:?}"
                        );

                        let mut buf_s: Vec<u8> = (0..len).map(|i| mask[i % mask.len()]).collect();
                        buf_s[at] = out_byte;
                        assert_eq!(
                            span(&buf_s, mask, true),
                            naive_span(&buf_s, mask, true),
                            "strspn len={len} at={at} mask={mask:?}"
                        );
                    }
                }
            }
        }
    }
}
