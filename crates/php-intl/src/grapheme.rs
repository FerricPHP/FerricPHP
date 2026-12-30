// Derived from php-src ext/intl/grapheme/grapheme_string.cpp, ext/intl/grapheme/grapheme_util.cpp. Similarity metric to original: 46%
//   Copyright © The PHP Group and Contributors. Authors: Ed Batutis <ed@batutis.com>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `grapheme_*` (php-src `ext/intl/grapheme`).  Offsets and lengths are
//! counted in grapheme clusters except where php-src's ASCII fast paths
//! return byte offsets (identical for ASCII text).

use crate::brk::{self, Graphemes};
use crate::error::{Error, Result, UErrorCode};
use crate::icu4x::collator::{Beginnings, Collator};
use crate::ustr;

/// `GRAPHEME_EXTR_*`.
pub mod extract_type {
    /// `GRAPHEME_EXTR_COUNT`
    pub const COUNT: i64 = 0;
    /// `GRAPHEME_EXTR_MAXBYTES`
    pub const MAXBYTES: i64 = 1;
    /// `GRAPHEME_EXTR_MAXCHARS`
    pub const MAXCHARS: i64 = 2;
}

fn global(c: UErrorCode, m: &'static str) -> Error {
    Error::global(c, m)
}

/// Returns the byte offset of the first byte in `s` that is non-ASCII
/// (`>= 0x80`) or `\r` (`0x0D`), or `s.len()` if none is found.
#[inline]
fn find_non_ascii_or_cr(s: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        if s.len() >= 16 {
            return find_non_ascii_or_cr_sse2(s);
        }
    }
    find_non_ascii_or_cr_swar(s)
}

/// SSE2 16-byte scanner for [`find_non_ascii_or_cr`] (`s.len() >= 16`).
#[cfg(target_arch = "x86_64")]
#[inline]
#[allow(unsafe_code)]
fn find_non_ascii_or_cr_sse2(s: &[u8]) -> usize {
    use std::arch::x86_64::{
        _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8,
    };
    let len = s.len();
    debug_assert!(len >= 16);
    let ptr = s.as_ptr();
    let last = len - 16;
    let mut pos = 0usize;
    // SAFETY: SSE2 is guaranteed by the baseline x86_64 ABI, and every
    // `_mm_loadu_si128` reads 16 in-bounds bytes (`pos < len - 16`, and
    // `last = len - 16` with `len >= 16`).
    #[allow(clippy::cast_ptr_alignment)]
    unsafe {
        let v_cr = _mm_set1_epi8(b'\r'.cast_signed());
        while pos < last {
            let v = _mm_loadu_si128(ptr.add(pos).cast());
            let m = _mm_or_si128(v, _mm_cmpeq_epi8(v, v_cr));
            let mask = _mm_movemask_epi8(m).cast_unsigned();
            if mask != 0 {
                return pos + mask.trailing_zeros() as usize;
            }
            pos += 16;
        }
        let v = _mm_loadu_si128(ptr.add(last).cast());
        let m = _mm_or_si128(v, _mm_cmpeq_epi8(v, v_cr));
        let mask = _mm_movemask_epi8(m).cast_unsigned() >> (pos - last);
        if mask != 0 {
            return pos + mask.trailing_zeros() as usize;
        }
    }
    len
}

/// Portable 8-byte SWAR scanner for [`find_non_ascii_or_cr`].
#[inline]
fn find_non_ascii_or_cr_swar(s: &[u8]) -> usize {
    const HI: u64 = 0x8080_8080_8080_8080;
    const LOW7: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    const CR_PAT: u64 = 0x0d0d_0d0d_0d0d_0d0d;
    let mut pos = 0usize;
    while let Some(chunk) = s.get(pos..).and_then(<[u8]>::first_chunk::<8>) {
        let w = u64::from_le_bytes(*chunk);
        let x = w ^ CR_PAT;
        let m = (w | !(((x & LOW7) + LOW7) | x)) & HI;
        if m != 0 {
            return pos + (m.trailing_zeros() / 8) as usize;
        }
        pos += 8;
    }
    while pos < s.len() {
        if s[pos] >= 0x80 || s[pos] == b'\r' {
            return pos;
        }
        pos += 1;
    }
    s.len()
}

/// `grapheme_ascii_check()`: the length when the string is ASCII without
/// `\r\n` sequences, else `None`, in a single SSE2/SWAR pass.
#[inline]
fn ascii_check(s: &[u8]) -> Option<usize> {
    let mut pos = 0;
    while pos < s.len() {
        pos += find_non_ascii_or_cr(&s[pos..]);
        if pos == s.len() {
            return Some(s.len());
        }
        if s[pos] >= 0x80 || s.get(pos + 1) == Some(&b'\n') {
            return None;
        }
        pos += 1;
    }
    Some(s.len())
}

/// Exact grapheme cluster length when `s` is pure ASCII (counting each `\r\n`
/// pair as 1 grapheme cluster and every other ASCII byte as 1), or `None` if
/// `s` contains any non-ASCII byte.
///
/// # Observability invariants
/// - Matches UAX #29 across all 16,384 ASCII byte pairs: only `CR LF` (`\r\n`)
///   does not break between two ASCII bytes; lone `\r`, lone `\n`, and `\n\r`
///   each break into separate clusters.
/// - Any byte `>= 0x80` returns `None`, falling back to `ustr::to_u16` so
///   invalid UTF-8 produces the exact `U_INVALID_CHAR_FOUND` intl error.
#[inline]
fn ascii_grapheme_len(s: &[u8]) -> Option<usize> {
    let mut pos = 0;
    let mut crlf = 0usize;
    while pos < s.len() {
        pos += find_non_ascii_or_cr(&s[pos..]);
        if pos == s.len() {
            return Some(s.len() - crlf);
        }
        if s[pos] >= 0x80 {
            return None;
        }
        // `s[pos] == b'\r'`.
        if s.get(pos + 1) == Some(&b'\n') {
            crlf += 1;
            pos += 2;
        } else {
            pos += 1;
        }
    }
    Some(s.len() - crlf)
}

/// `grapheme_count_graphemes()` over a prefix of `u`.
fn count_graphemes(u: &[u16]) -> i32 {
    i32::try_from(Graphemes::new_utf16(u).count()).unwrap_or(i32::MAX)
}

/// `grapheme_get_haystack_offset()`: the code unit offset of grapheme
/// `offset` of `u` (from the end when negative), -1 past either end.
fn haystack_offset(u: &[u16], offset: i32) -> i32 {
    if offset == 0 {
        return 0;
    }
    let mut g = Graphemes::new_utf16(u);
    let mut offset = offset;
    let (incr, back) = if offset < 0 {
        g.last();
        (1, true)
    } else {
        (-1, false)
    };
    let mut pos = 0;
    while pos != brk::DONE && offset != 0 {
        pos = if back {
            g.previous()
        } else {
            g.next_boundary()
        };
        if pos != brk::DONE {
            offset += incr;
        }
    }
    if offset != 0 {
        return -1;
    }
    pos
}

fn outside_string(offset: i64, len: usize) -> bool {
    let len = i64::try_from(len).unwrap_or(i64::MAX);
    offset <= i64::from(i32::MIN)
        || offset > i64::from(i32::MAX)
        || if offset < 0 {
            -offset > len
        } else {
            offset > len
        }
}

fn contained_error() -> Error {
    Error::arg_value(3, "must be contained in argument #1 ($haystack)")
}

/// The grapheme boundaries of `u`, 0 and its length included.
fn boundaries(u: &[u16]) -> Vec<usize> {
    let mut g = Graphemes::new_utf16(u);
    let mut v = vec![0usize];
    loop {
        let p = g.next_boundary();
        if p == brk::DONE {
            break;
        }
        let p = usize::try_from(p).unwrap_or(0);
        if p > *v.last().unwrap_or(&0) {
            v.push(p);
        }
    }
    v
}

/// Whether a match of `needle` under `coll` starts at boundary `bounds[i]`
/// of `u` and ends on a later boundary, as ICU's string search with a
/// character break iterator requires of a match, and both ends fall on
/// collation element boundaries of `u` (no contraction spans them, so
/// Danish `a` is not found in `haaret`).
fn matches_at(coll: &Collator, u: &[u16], bounds: &[usize], i: usize, needle: &[u16]) -> bool {
    let p = bounds[i];
    // A match spans at most a few times the needle's length (ignorable
    // and decomposed text), which bounds the candidates tried.
    let limit = p + needle.len() * 4 + 8;
    let mut start_ok = None;
    bounds[i + 1..]
        .iter()
        .take_while(|&&q| q <= limit)
        .any(|&q| {
            coll.strcoll(&u[p..q], needle) == 0
                && *start_ok.get_or_insert_with(|| ce_boundary(coll, u, p))
                && ce_boundary(coll, u, q)
        })
}

/// Whether no contraction of `coll` spans `u[p]`: U+034F COMBINING
/// GRAPHEME JOINER is completely ignorable below the identical level and
/// blocks a contraction across it, so text that collates the same with
/// one inserted at `p` has a collation element boundary there (at the
/// identical level, where it is not ignorable, no check). Contractions
/// are short, so a window around `p` decides it.
fn ce_boundary(coll: &Collator, u: &[u16], p: usize) -> bool {
    const CGJ: u16 = 0x034F;
    const WINDOW: usize = 32;
    if p == 0 || p >= u.len() || coll.strength() == 15 {
        return true;
    }
    let (a, b) = (p.saturating_sub(WINDOW), (p + WINDOW).min(u.len()));
    let mut split = Vec::with_capacity(b - a + 1);
    split.extend_from_slice(&u[a..p]);
    split.push(CGJ);
    split.extend_from_slice(&u[p..b]);
    coll.strcoll(&u[a..b], &split) == 0
}

/// `grapheme_strpos_utf16()` → `(grapheme position, code point position)`,
/// `None` when not found: the first (or last) grapheme boundary where text
/// that collates equal to the needle (secondary strength when ignoring
/// case, numeric collation off) starts and ends on boundaries.
fn strpos_utf16(
    haystack: &[u8],
    needle: &[u8],
    offset: i32,
    ignore_case: bool,
    last: bool,
    locale: &str,
) -> Result<Option<(i32, i32)>> {
    if haystack.is_empty() && !needle.is_empty() {
        return Ok(None);
    }
    let uh =
        ustr::to_u16(haystack).map_err(|c| global(c, "Error converting input string to UTF-16"))?;
    let un =
        ustr::to_u16(needle).map_err(|c| global(c, "Error converting needle string to UTF-16"))?;
    if un.is_empty() {
        let offset_pos = haystack_offset(&uh, offset);
        if offset_pos == -1 {
            return Err(contained_error());
        }
        let n = if last && offset >= 0 {
            count_graphemes(&uh)
        } else {
            count_graphemes(&uh[..usize::try_from(offset_pos).unwrap_or(0)])
        };
        return Ok(Some((n, -1)));
    }
    let (mut coll, _) =
        Collator::open(locale).map_err(|c| global(c, "Error creating search object"))?;
    // ICU string search does not support numeric collation (e.g. "en-u-kn-true").
    coll.set_attribute(7, 16) // UCOL_NUMERIC_COLLATION = UCOL_OFF
        .map_err(|c| global(c, "Error creating search object"))?;
    if ignore_case {
        coll.set_attribute(5, 1) // UCOL_STRENGTH = UCOL_SECONDARY
            .map_err(|c| global(c, "Error setting collation strength"))?;
    }
    let mut offset_pos = 0usize;
    if offset != 0 {
        let o = haystack_offset(&uh, offset);
        if o == -1 {
            return Err(contained_error());
        }
        offset_pos = usize::try_from(o).unwrap_or(0);
    }
    let bounds = boundaries(&uh);
    let starts = 0..bounds.len().saturating_sub(1);
    let mut beginnings = Beginnings::new(&coll, &un);
    let hit =
        |&i: &usize| beginnings.may_be(&uh[bounds[i]..]) && matches_at(&coll, &uh, &bounds, i, &un);
    let found = if last {
        if offset >= 0 {
            starts.rev().find(hit).filter(|&i| bounds[i] >= offset_pos)
        } else {
            starts.rev().filter(|&i| bounds[i] <= offset_pos).find(hit)
        }
    } else {
        starts.filter(|&i| bounds[i] >= offset_pos).find(hit)
    };
    let Some(i) = found else {
        return Ok(None);
    };
    let cp = bounds[i];
    let ret = count_graphemes(&uh[..cp]);
    let uchar_pos = i32::try_from(String::from_utf16_lossy(&uh[..cp]).chars().count()).unwrap_or(0);
    Ok(Some((ret, uchar_pos)))
}

/// `(mask_bit, pat)` so `(byte | mask_bit) == pat` matches `byte == b` when
/// `!ci`, or `byte.eq_ignore_ascii_case(&b)` when `ci`.
#[inline]
const fn byte_match_params(b: u8, ci: bool) -> (u8, u8) {
    if ci && b.is_ascii_alphabetic() {
        (0x20, b | 0x20)
    } else {
        (0, b)
    }
}

/// First offset in `hay` where `(byte | mask_bit) == pat` (SSE2 / SWAR).
#[inline]
fn find_byte_masked(hay: &[u8], mask_bit: u8, pat: u8) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    {
        if hay.len() >= 16 {
            return find_byte_masked_sse2(hay, mask_bit, pat);
        }
    }
    find_byte_masked_swar(hay, mask_bit, pat)
}

/// SSE2 16-byte scanner for [`find_byte_masked`] (`hay.len() >= 16`).
#[cfg(target_arch = "x86_64")]
#[inline]
#[allow(unsafe_code)]
fn find_byte_masked_sse2(hay: &[u8], mask_bit: u8, pat: u8) -> Option<usize> {
    use std::arch::x86_64::{
        _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8,
    };
    let len = hay.len();
    debug_assert!(len >= 16);
    let ptr = hay.as_ptr();
    let last = len - 16;
    let mut pos = 0usize;
    // SAFETY: SSE2 is guaranteed by the baseline x86_64 ABI, and every
    // `_mm_loadu_si128` reads 16 in-bounds bytes (`pos < len - 16`, and
    // `last = len - 16` with `len >= 16`).
    #[allow(clippy::cast_ptr_alignment)]
    unsafe {
        let v_mask = _mm_set1_epi8(mask_bit.cast_signed());
        let v_pat = _mm_set1_epi8(pat.cast_signed());
        while pos < last {
            let v = _mm_loadu_si128(ptr.add(pos).cast());
            let v = if mask_bit != 0 {
                _mm_or_si128(v, v_mask)
            } else {
                v
            };
            let m = _mm_movemask_epi8(_mm_cmpeq_epi8(v, v_pat)).cast_unsigned();
            if m != 0 {
                return Some(pos + m.trailing_zeros() as usize);
            }
            pos += 16;
        }
        let v = _mm_loadu_si128(ptr.add(last).cast());
        let v = if mask_bit != 0 {
            _mm_or_si128(v, v_mask)
        } else {
            v
        };
        let m = _mm_movemask_epi8(_mm_cmpeq_epi8(v, v_pat)).cast_unsigned() >> (pos - last);
        if m != 0 {
            return Some(pos + m.trailing_zeros() as usize);
        }
    }
    None
}

/// Portable 8-byte SWAR scanner for [`find_byte_masked`].
#[inline]
fn find_byte_masked_swar(hay: &[u8], mask_bit: u8, pat: u8) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    const LOW7: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let mask_w = LO * u64::from(mask_bit);
    let pat_w = LO * u64::from(pat);
    let mut pos = 0usize;
    while let Some(chunk) = hay.get(pos..).and_then(<[u8]>::first_chunk::<8>) {
        let x = (u64::from_le_bytes(*chunk) | mask_w) ^ pat_w;
        let m = !(((x & LOW7) + LOW7) | x) & HI;
        if m != 0 {
            return Some(pos + (m.trailing_zeros() / 8) as usize);
        }
        pos += 8;
    }
    while pos < hay.len() {
        if (hay[pos] | mask_bit) == pat {
            return Some(pos);
        }
        pos += 1;
    }
    None
}

/// Last offset in `hay` where `(byte | mask_bit) == pat` (SSE2 / SWAR).
#[inline]
fn rfind_byte_masked(hay: &[u8], mask_bit: u8, pat: u8) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    {
        if hay.len() >= 16 {
            return rfind_byte_masked_sse2(hay, mask_bit, pat);
        }
    }
    rfind_byte_masked_swar(hay, mask_bit, pat)
}

/// SSE2 16-byte reverse scanner for [`rfind_byte_masked`] (`hay.len() >= 16`).
#[cfg(target_arch = "x86_64")]
#[inline]
#[allow(unsafe_code)]
fn rfind_byte_masked_sse2(hay: &[u8], mask_bit: u8, pat: u8) -> Option<usize> {
    use std::arch::x86_64::{
        _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8,
    };
    let ptr = hay.as_ptr();
    let mut end = hay.len();
    // SAFETY: SSE2 is guaranteed by the baseline x86_64 ABI, and `start = end - 16`
    // guarantees `start + 16 == end <= hay.len()`.
    #[allow(clippy::cast_ptr_alignment)]
    unsafe {
        let v_mask = _mm_set1_epi8(mask_bit.cast_signed());
        let v_pat = _mm_set1_epi8(pat.cast_signed());
        while end >= 16 {
            let start = end - 16;
            let v = _mm_loadu_si128(ptr.add(start).cast());
            let v = if mask_bit != 0 {
                _mm_or_si128(v, v_mask)
            } else {
                v
            };
            let m = _mm_movemask_epi8(_mm_cmpeq_epi8(v, v_pat)).cast_unsigned();
            if m != 0 {
                return Some(start + (31 - m.leading_zeros() as usize));
            }
            end = start;
        }
    }
    rfind_byte_masked_swar(&hay[..end], mask_bit, pat)
}

/// Portable 8-byte SWAR reverse scanner for [`rfind_byte_masked`].
#[inline]
fn rfind_byte_masked_swar(hay: &[u8], mask_bit: u8, pat: u8) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    const LOW7: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let mask_w = LO * u64::from(mask_bit);
    let pat_w = LO * u64::from(pat);
    let mut end = hay.len();
    while end >= 8 {
        let start = end - 8;
        if let Some(chunk) = hay[start..end].first_chunk::<8>() {
            let x = (u64::from_le_bytes(*chunk) | mask_w) ^ pat_w;
            let m = !(((x & LOW7) + LOW7) | x) & HI;
            if m != 0 {
                return Some(start + 7 - (m.leading_zeros() / 8) as usize);
            }
        }
        end = start;
    }
    while end > 0 {
        end -= 1;
        if (hay[end] | mask_bit) == pat {
            return Some(end);
        }
    }
    None
}

/// SSE2 two-byte forward search (`hay.len() >= n.len() + 15`, `n.len() >= 2`).
/// Returns `Ok(pos)` on match, or `Err(next_pos)` where the scalar/SWAR tail begins.
#[cfg(target_arch = "x86_64")]
#[inline]
#[allow(unsafe_code)]
fn memmem_sse2(
    hay: &[u8],
    n: &[u8],
    fm: u8,
    fp: u8,
    lm: u8,
    lp: u8,
    ci: bool,
) -> std::result::Result<usize, usize> {
    use std::arch::x86_64::{
        _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128,
        _mm_set1_epi8,
    };
    let nlen = n.len();
    let last_off = nlen - 1;
    let end = hay.len() - nlen;
    let ptr = hay.as_ptr();
    let mut pos = 0usize;
    // SAFETY: SSE2 is guaranteed by the baseline x86_64 ABI. Inside the
    // loop `pos + 16 <= end + 1 == hay.len() - (nlen - 1)`, so both
    // `ptr.add(pos)..+16` and `ptr.add(pos + last_off)..+16` are within `hay`.
    #[allow(clippy::cast_ptr_alignment)]
    unsafe {
        let v_fm = _mm_set1_epi8(fm.cast_signed());
        let v_fp = _mm_set1_epi8(fp.cast_signed());
        let v_lm = _mm_set1_epi8(lm.cast_signed());
        let v_lp = _mm_set1_epi8(lp.cast_signed());
        while pos + 16 <= end + 1 {
            let mut a = _mm_loadu_si128(ptr.add(pos).cast());
            let mut b = _mm_loadu_si128(ptr.add(pos + last_off).cast());
            if fm != 0 {
                a = _mm_or_si128(a, v_fm);
            }
            if lm != 0 {
                b = _mm_or_si128(b, v_lm);
            }
            let eq = _mm_and_si128(_mm_cmpeq_epi8(a, v_fp), _mm_cmpeq_epi8(b, v_lp));
            let mut hits = _mm_movemask_epi8(eq).cast_unsigned();
            while hits != 0 {
                let i = pos + hits.trailing_zeros() as usize;
                hits &= hits - 1;
                let mid_ok = nlen == 2
                    || if ci {
                        hay[i + 1..i + last_off].eq_ignore_ascii_case(&n[1..last_off])
                    } else {
                        hay[i + 1..i + last_off] == n[1..last_off]
                    };
                if mid_ok {
                    return Ok(i);
                }
            }
            pos += 16;
        }
    }
    Err(pos)
}

/// Zero-allocation forward substring search (`ci == false` exact, `ci == true`
/// ASCII case-insensitive) using two-byte SSE2 filtering + SWAR `memchr`.
fn memmem_impl(h: &[u8], n: &[u8], from: usize, ci: bool) -> Option<usize> {
    if from > h.len() {
        return None;
    }
    let nlen = n.len();
    if nlen == 0 {
        return Some(from);
    }
    let hay = &h[from..];
    if nlen > hay.len() {
        return None;
    }
    let (fm, fp) = byte_match_params(n[0], ci);
    if nlen == 1 {
        return find_byte_masked(hay, fm, fp).map(|p| from + p);
    }
    let (lm, lp) = byte_match_params(n[nlen - 1], ci);
    let end = hay.len() - nlen;
    let mut pos = 0usize;
    #[cfg(target_arch = "x86_64")]
    if end >= 15 {
        match memmem_sse2(hay, n, fm, fp, lm, lp, ci) {
            Ok(i) => return Some(from + i),
            Err(next_pos) => pos = next_pos,
        }
    }
    let last_off = nlen - 1;
    while pos <= end {
        let off = find_byte_masked(&hay[pos..=end], fm, fp)?;
        pos += off;
        if (hay[pos + last_off] | lm) == lp
            && (nlen == 2
                || if ci {
                    hay[pos + 1..pos + last_off].eq_ignore_ascii_case(&n[1..last_off])
                } else {
                    hay[pos + 1..pos + last_off] == n[1..last_off]
                })
        {
            return Some(from + pos);
        }
        pos += 1;
    }
    None
}

fn memmem(h: &[u8], n: &[u8], from: usize) -> Option<usize> {
    memmem_impl(h, n, from, false)
}

fn memmem_ci(h: &[u8], n: &[u8], from: usize) -> Option<usize> {
    memmem_impl(h, n, from, true)
}

/// `grapheme_strlen($string)` (`Ok(None)` never; conversion failures are
/// intl errors returning `null`).
pub fn strlen(s: &[u8]) -> Result<i64> {
    if let Some(n) = ascii_grapheme_len(s) {
        return Ok(i64::try_from(n).unwrap_or(i64::MAX));
    }
    let u = ustr::to_u16(s).map_err(|c| global(c, "Error converting input string to UTF-16"))?;
    Ok(i64::try_from(Graphemes::new_utf16(&u).count()).unwrap_or(i64::MAX))
}

fn check_offset(offset: i64, len: usize) -> Result<i32> {
    if outside_string(offset, len) {
        return Err(contained_error());
    }
    Ok(i32::try_from(offset).unwrap_or(0))
}

/// `grapheme_strpos()` (`Ok(None)` → `false`).
pub fn strpos(h: &[u8], n: &[u8], offset: i64, locale: &str) -> Result<Option<i64>> {
    let off = check_offset(offset, h.len())?;
    if off >= 0 && locale.is_empty() && ascii_check(h).is_some() {
        let noff = usize::try_from(off).unwrap_or(0);
        if let Some(f) = memmem(h, n, noff) {
            return Ok(Some(i64::try_from(f).unwrap_or(0)));
        }
        if ascii_check(n).is_some() {
            return Ok(None);
        }
    }
    Ok(strpos_utf16(h, n, off, false, false, locale)?.map(|(p, _)| i64::from(p)))
}

/// `grapheme_stripos()`.
pub fn stripos(h: &[u8], n: &[u8], offset: i64, locale: &str) -> Result<Option<i64>> {
    let off = check_offset(offset, h.len())?;
    if locale.is_empty() && ascii_check(h).is_some() {
        let noff = if off >= 0 {
            off
        } else {
            i32::try_from(h.len()).unwrap_or(0) + off
        };
        if let Some(f) = memmem_ci(h, n, usize::try_from(noff).unwrap_or(0)) {
            return Ok(Some(i64::try_from(f).unwrap_or(0)));
        }
        if ascii_check(n).is_some() {
            return Ok(None);
        }
    }
    Ok(strpos_utf16(h, n, off, true, false, locale)?.map(|(p, _)| i64::from(p)))
}

/// SSE2 two-byte reverse search over start offsets `p_u..=e_u` (`n.len() >= 2`).
/// Returns `Ok(Some(i))` on match, `Ok(None)` when exhausted cleanly, or
/// `Err(next_cur)` when a tail `p_u..=next_cur` remains.
#[cfg(target_arch = "x86_64")]
#[inline]
#[allow(unsafe_code, clippy::too_many_arguments)]
fn rmemmem_sse2(
    h: &[u8],
    n: &[u8],
    p_u: usize,
    e_u: usize,
    fm: u8,
    fp: u8,
    lm: u8,
    lp: u8,
    ci: bool,
) -> std::result::Result<Option<usize>, usize> {
    use std::arch::x86_64::{
        _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128,
        _mm_set1_epi8,
    };
    let nlen = n.len();
    let last_off = nlen - 1;
    let ptr = h.as_ptr();
    let mut cur = e_u;
    // SAFETY: SSE2 is guaranteed by the baseline x86_64 ABI. Inside the
    // loop `start = cur - 15 >= p_u` and `cur <= e_u <= h.len() - nlen`,
    // so both `ptr.add(start)..+16` and `ptr.add(start + last_off)..+16`
    // stay within `h`.
    #[allow(clippy::cast_ptr_alignment)]
    unsafe {
        let v_fm = _mm_set1_epi8(fm.cast_signed());
        let v_fp = _mm_set1_epi8(fp.cast_signed());
        let v_lm = _mm_set1_epi8(lm.cast_signed());
        let v_lp = _mm_set1_epi8(lp.cast_signed());
        while cur >= p_u + 15 {
            let start = cur - 15;
            let mut a = _mm_loadu_si128(ptr.add(start).cast());
            let mut b = _mm_loadu_si128(ptr.add(start + last_off).cast());
            if fm != 0 {
                a = _mm_or_si128(a, v_fm);
            }
            if lm != 0 {
                b = _mm_or_si128(b, v_lm);
            }
            let eq = _mm_and_si128(_mm_cmpeq_epi8(a, v_fp), _mm_cmpeq_epi8(b, v_lp));
            let mut hits = _mm_movemask_epi8(eq).cast_unsigned();
            while hits != 0 {
                let bit = 31 - hits.leading_zeros() as usize;
                hits ^= 1u32 << bit;
                let i = start + bit;
                let mid_ok = nlen == 2
                    || if ci {
                        h[i + 1..i + last_off].eq_ignore_ascii_case(&n[1..last_off])
                    } else {
                        h[i + 1..i + last_off] == n[1..last_off]
                    };
                if mid_ok {
                    return Ok(Some(i));
                }
            }
            if start == p_u {
                return Ok(None);
            }
            cur = start - 1;
        }
    }
    Err(cur)
}

/// `grapheme_strrpos_ascii()` (exact when `!ci`, zero-alloc ASCII
/// case-insensitive when `ci`).
fn strrpos_ascii_impl(h: &[u8], n: &[u8], offset: i32, ci: bool) -> Option<i64> {
    let hl = i64::try_from(h.len()).unwrap_or(i64::MAX);
    let nl = i64::try_from(n.len()).unwrap_or(i64::MAX);
    let (p, e) = if offset >= 0 {
        (i64::from(offset), hl - nl)
    } else if nl > -i64::from(offset) {
        (0, hl - nl)
    } else {
        (0, hl + i64::from(offset))
    };
    if e < p {
        return None;
    }
    let nlen = n.len();
    if nlen == 0 {
        return Some(e);
    }
    let p_u = usize::try_from(p).ok()?;
    let e_u = usize::try_from(e).ok()?;
    let (fm, fp) = byte_match_params(n[0], ci);
    if nlen == 1 {
        return rfind_byte_masked(&h[p_u..=e_u], fm, fp)
            .map(|rel| i64::try_from(p_u + rel).unwrap_or(0));
    }
    let (lm, lp) = byte_match_params(n[nlen - 1], ci);
    let last_off = nlen - 1;
    let mut cur = e_u;
    #[cfg(target_arch = "x86_64")]
    if cur >= p_u + 15 {
        match rmemmem_sse2(h, n, p_u, e_u, fm, fp, lm, lp, ci) {
            Ok(found) => return found.map(|i| i64::try_from(i).unwrap_or(0)),
            Err(next_cur) => cur = next_cur,
        }
    }
    loop {
        let rel = rfind_byte_masked(&h[p_u..=cur], fm, fp)?;
        let i = p_u + rel;
        if (h[i + last_off] | lm) == lp
            && (nlen == 2
                || if ci {
                    h[i + 1..i + last_off].eq_ignore_ascii_case(&n[1..last_off])
                } else {
                    h[i + 1..i + last_off] == n[1..last_off]
                })
        {
            return Some(i64::try_from(i).unwrap_or(0));
        }
        if i == p_u {
            return None;
        }
        cur = i - 1;
    }
}

/// `grapheme_strrpos()`.
pub fn strrpos(h: &[u8], n: &[u8], offset: i64, locale: &str) -> Result<Option<i64>> {
    let off = check_offset(offset, h.len())?;
    if locale.is_empty() && ascii_check(h).is_some() {
        if let Some(p) = strrpos_ascii_impl(h, n, off, false) {
            return Ok(Some(p));
        }
        if ascii_check(n).is_some() {
            return Ok(None);
        }
    }
    Ok(strpos_utf16(h, n, off, false, true, locale)?.map(|(p, _)| i64::from(p)))
}

/// `grapheme_strripos()`.
pub fn strripos(h: &[u8], n: &[u8], offset: i64, locale: &str) -> Result<Option<i64>> {
    let off = check_offset(offset, h.len())?;
    if locale.is_empty() && ascii_check(h).is_some() {
        if let Some(p) = strrpos_ascii_impl(h, n, off, true) {
            return Ok(Some(p));
        }
        if ascii_check(n).is_some() {
            return Ok(None);
        }
    }
    Ok(strpos_utf16(h, n, off, true, true, locale)?.map(|(p, _)| i64::from(p)))
}

/// `grapheme_substr($string, $offset, $length)`.
pub fn substr(s: &[u8], start: i64, length: Option<i64>) -> Result<Vec<u8>> {
    let mut start = i32::try_from(start).map_err(|_| Error::arg_value(2, "is too large"))?;
    let length = length.unwrap_or(i64::try_from(s.len()).unwrap_or(i64::MAX));
    let mut length = i32::try_from(length).map_err(|_| Error::arg_value(3, "is too large"))?;
    if ascii_check(s).is_some() {
        let len = i32::try_from(s.len())
            .map_err(|_| global(UErrorCode::ILLEGAL_ARGUMENT_ERROR, "invalid parameters"))?;
        let mut f = start;
        if f < 0 {
            f = (len + f).max(0);
        } else if f > len {
            f = len;
        }
        let mut l = length;
        if l < 0 {
            l = ((len - f) + l).max(0);
        } else if l > len - f {
            l = len - f;
        }
        let (f, l) = (
            usize::try_from(f).unwrap_or(0),
            usize::try_from(l).unwrap_or(0),
        );
        return Ok(s[f..f + l].to_vec());
    }
    let u = ustr::to_u16(s).map_err(|c| global(c, "Error converting input string to UTF-16"))?;
    let mut bi = Graphemes::new_utf16(&u);
    let mut start_pos = 0;
    let back = start < 0;
    if back {
        bi.last();
    }
    while start != 0 {
        start_pos = if back {
            bi.previous()
        } else {
            bi.next_boundary()
        };
        if start_pos == brk::DONE {
            break;
        }
        start += if back { 1 } else { -1 };
    }
    if start != 0 {
        if start > 0 {
            return Ok(Vec::new());
        }
        start_pos = 0;
        bi.first();
    }
    let sp = usize::try_from(start_pos).unwrap_or(0);
    let conv = |x: &[u16]| -> Result<Vec<u8>> {
        ustr::from_u16(x)
            .map(String::into_bytes)
            .map_err(|c| global(c, "Error converting output string to UTF-8"))
    };
    if i64::from(length) >= i64::try_from(s.len()).unwrap_or(i64::MAX) {
        return conv(&u[sp..]);
    }
    if length == 0 {
        return Ok(Vec::new());
    }
    let back = length < 0;
    if back {
        bi.last();
    }
    let mut end_pos = 0;
    while length != 0 {
        end_pos = if back {
            bi.previous()
        } else {
            bi.next_boundary()
        };
        if end_pos == brk::DONE {
            break;
        }
        length += if back { 1 } else { -1 };
    }
    if end_pos == brk::DONE {
        if length < 0 {
            return Ok(Vec::new());
        }
        end_pos = i32::try_from(u.len()).unwrap_or(0);
    }
    let ep = usize::try_from(end_pos).unwrap_or(0);
    if sp > ep {
        return Ok(Vec::new());
    }
    conv(&u[sp..ep])
}

/// `U8_FWD_N` over valid UTF-8.
fn u8_fwd_n(s: &[u8], n: i32) -> usize {
    let mut i = 0;
    let mut k = 0;
    while k < n && i < s.len() {
        i += match s[i] {
            0x00..=0x7f => 1,
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            _ => 4,
        };
        k += 1;
    }
    i.min(s.len())
}

/// `grapheme_strstr()` / `grapheme_stristr()` (`Ok(None)` → `false`).
pub fn strstr(
    h: &[u8],
    n: &[u8],
    before: bool,
    ignore_case: bool,
    locale: &str,
) -> Result<Option<Vec<u8>>> {
    if !ignore_case && locale.is_empty() && ascii_check(h).is_some() && ascii_check(n).is_some() {
        let Some(f) = memmem(h, n, 0) else {
            return Ok(None);
        };
        return Ok(Some(if before {
            h[..f].to_vec()
        } else {
            h[f..].to_vec()
        }));
    }
    let Some((_, uchar_pos)) = strpos_utf16(h, n, 0, ignore_case, false, locale)? else {
        return Ok(None);
    };
    let p = u8_fwd_n(h, uchar_pos);
    Ok(Some(if before {
        h[..p].to_vec()
    } else {
        h[p..].to_vec()
    }))
}

/// `U8_FWD_1` with ICU's well-formedness checks.
fn u8_fwd_1(text: &[u8], at: usize) -> usize {
    let lead = text[at];
    let mut j = at + 1;
    let need = match lead {
        0xc2..=0xdf => 1,
        0xe0..=0xef => 2,
        0xf0..=0xf4 => 3,
        _ => 0,
    };
    for k in 0..need {
        let Some(&t) = text.get(j) else { break };
        let ok = if k == 0 {
            match lead {
                0xe0 => (0xa0..=0xbf).contains(&t),
                0xed => (0x80..=0x9f).contains(&t),
                0xf0 => (0x90..=0xbf).contains(&t),
                0xf4 => (0x80..=0x8f).contains(&t),
                _ => (0x80..=0xbf).contains(&t),
            }
        } else {
            (0x80..=0xbf).contains(&t)
        };
        if !ok {
            break;
        }
        j += 1;
    }
    j
}

/// The outcome of `grapheme_extract()`: the result and the value to
/// assign to `$next` (when passed), which php sets even on failure.
pub type ExtractOutcome = (Result<Vec<u8>>, Option<i64>);

/// `grapheme_extract($haystack, $size, $type, $offset, &$next)`.
#[allow(clippy::too_many_lines)]
pub fn extract(s: &[u8], size: i64, ty: i64, start: i64) -> ExtractOutcome {
    let len = i64::try_from(s.len()).unwrap_or(i64::MAX);
    let lstart = if start < 0 { start + len } else { start };
    let next0 = Some(lstart);
    if !(extract_type::COUNT..=extract_type::MAXCHARS).contains(&ty) {
        return (
            Err(Error::arg_value(3, "must be one of GRAPHEME_EXTR_COUNT, GRAPHEME_EXTR_MAXBYTES, or GRAPHEME_EXTR_MAXCHARS")),
            next0,
        );
    }
    if lstart > i64::from(i32::MAX) || lstart < 0 || lstart >= len {
        return (
            Err(global(
                UErrorCode::ILLEGAL_ARGUMENT_ERROR,
                "start not contained in string",
            )),
            next0,
        );
    }
    if size < 0 {
        return (
            Err(Error::arg_value(2, "must be greater than or equal to 0")),
            next0,
        );
    }
    if size > i64::from(i32::MAX) {
        return (Err(Error::arg_value(2, "is too large")), next0);
    }
    if size == 0 {
        return (Ok(Vec::new()), next0);
    }
    let mut start = usize::try_from(lstart).unwrap_or(0);
    let is_single_or_lead = |b: u8| b < 0x80 || (0xc2..=0xf4).contains(&b);
    while !is_single_or_lead(s[start]) {
        start += 1;
        if start >= s.len() {
            return (
                Err(global(
                    UErrorCode::ILLEGAL_ARGUMENT_ERROR,
                    "grapheme_extract: invalid input string",
                )),
                next0,
            );
        }
    }
    let pstr = &s[start..];
    let size_u = usize::try_from(size).unwrap_or(usize::MAX);
    let check_len = (size_u.saturating_add(1)).min(pstr.len());
    if ascii_check(&pstr[..check_len]).is_some() {
        let nsize = size_u.min(pstr.len());
        return (
            Ok(pstr[..nsize].to_vec()),
            Some(i64::try_from(start + nsize).unwrap_or(0)),
        );
    }
    let mut bi = Graphemes::new_utf8(pstr);
    let size32 = i32::try_from(size).unwrap_or(i32::MAX);
    let ret_pos: i32 = match ty {
        extract_type::COUNT => {
            let (mut n, mut ret) = (size32, 0);
            while n > 0 {
                let p = bi.next_boundary();
                if p == brk::DONE {
                    break;
                }
                ret = p;
                n -= 1;
            }
            ret
        }
        extract_type::MAXBYTES => {
            let mut ret = 0;
            loop {
                let p = bi.next_boundary();
                if p == brk::DONE || p > size32 {
                    break;
                }
                ret = p;
            }
            ret
        }
        _ => {
            let (mut ret, mut count) = (0usize, 0i32);
            loop {
                let p = bi.next_boundary();
                if p == brk::DONE {
                    break;
                }
                let pu = usize::try_from(p).unwrap_or(0);
                let mut bp = ret;
                while bp < pu {
                    count += 1;
                    bp = u8_fwd_1(pstr, bp);
                }
                if count > size32 {
                    break;
                }
                ret = bp;
            }
            i32::try_from(ret).unwrap_or(0)
        }
    };
    let rp = usize::try_from(ret_pos).unwrap_or(0);
    (
        Ok(pstr[..rp].to_vec()),
        Some(i64::try_from(start + rp).unwrap_or(0)),
    )
}

/// `grapheme_str_split($string, $length)`: the end offset of each part
/// (the parts are `$length` clusters each, the last one possibly fewer), so
/// the caller can check `memory_limit` before building any of them.
pub fn str_split_ends(s: &[u8], split_len: i64) -> Result<Vec<usize>> {
    let max = i64::from(u32::MAX / 4);
    if split_len <= 0 || split_len > max {
        return Err(Error::arg_value(
            2,
            format!("must be greater than 0 and less than or equal to {max}"),
        ));
    }
    if s.is_empty() {
        return Ok(Vec::new());
    }
    let per = usize::try_from(split_len).unwrap_or(usize::MAX);
    let mut bi = Graphemes::new_utf8(s);
    let mut ends = Vec::with_capacity(bi.count().div_ceil(per));
    let mut n = 0;
    loop {
        let pos = bi.next_boundary();
        if pos == brk::DONE {
            break;
        }
        n += 1;
        let p = usize::try_from(pos).unwrap_or(0);
        if n % per == 0 || p == s.len() {
            ends.push(p);
        }
    }
    Ok(ends)
}

/// `grapheme_str_split($string, $length)`.
pub fn str_split(s: &[u8], split_len: i64) -> Result<Vec<Vec<u8>>> {
    let ends = str_split_ends(s, split_len)?;
    let mut start = 0;
    Ok(ends
        .into_iter()
        .map(|e| {
            let part = s[start..e].to_vec();
            start = e;
            part
        })
        .collect())
}

/// `STR_PAD_*` constants for [`str_pad`].
pub mod pad_type {
    /// `STR_PAD_LEFT`
    pub const LEFT: i64 = 0;
    /// `STR_PAD_RIGHT`
    pub const RIGHT: i64 = 1;
    /// `STR_PAD_BOTH`
    pub const BOTH: i64 = 2;
}

/// Planned byte layout for `grapheme_str_pad()`, returned before allocating
/// the output buffer so callers can enforce `memory_limit` first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrPadPlan {
    /// Input does not need padding; return it unchanged.
    Unchanged,
    /// Allocate `total_bytes` and fill via [`str_pad_execute`].
    Pad {
        /// Total output length in bytes.
        total_bytes: usize,
        /// Full copies of the padding string on the left.
        full_left_copies: usize,
        /// Remaining prefix bytes of the padding string on the left.
        left_remaining_bytes: usize,
        /// Full copies of the padding string on the right.
        full_right_copies: usize,
        /// Remaining prefix bytes of the padding string on the right.
        right_remaining_bytes: usize,
    },
}

/// Returns the byte length in UTF-8 `s` of the first `upos` UTF-16 code units of `ustr`.
fn str_pad_utf8_offset(s: &[u8], ustr: &[u16], upos: i32) -> usize {
    let up = usize::try_from(upos).unwrap_or(0).min(ustr.len());
    let code_points = ustr[..up]
        .iter()
        .filter(|&&c| !(0xDC00..=0xDFFF).contains(&c))
        .count();
    u8_fwd_n(s, i32::try_from(code_points).unwrap_or(i32::MAX))
}

/// Counts grapheme clusters of `s` up to `limit`, also returning the UTF-8 byte
/// lengths of its first `prefix1` and `prefix2` clusters (0 if fewer).
fn str_pad_measure(
    s: &[u8],
    limit: usize,
    prefix1: usize,
    prefix2: usize,
) -> Result<(usize, usize, usize)> {
    if ascii_check(s).is_some() {
        let b1 = if prefix1 <= s.len() { prefix1 } else { 0 };
        let b2 = if prefix2 <= s.len() { prefix2 } else { 0 };
        return Ok((s.len(), b1, b2));
    }
    if s.len() > i32::MAX as usize {
        return Err(global(
            UErrorCode::INDEX_OUTOFBOUNDS_ERROR,
            "String is too long",
        ));
    }
    let u = ustr::to_u16(s).map_err(|c| global(c, "Invalid UTF-8 string"))?;
    let mut bi = Graphemes::new_utf16(&u);
    let mut graphemes = 0usize;
    let mut upos1 = 0i32;
    let mut upos2 = 0i32;
    while graphemes < limit {
        let pos = bi.next_boundary();
        if pos == brk::DONE {
            break;
        }
        graphemes += 1;
        if graphemes == prefix1 {
            upos1 = pos;
        }
        if graphemes == prefix2 {
            upos2 = pos;
        }
    }
    let bytes1 = if upos1 != 0 {
        str_pad_utf8_offset(s, &u, upos1)
    } else {
        0
    };
    let bytes2 = if upos2 != 0 {
        str_pad_utf8_offset(s, &u, upos2)
    } else {
        0
    };
    Ok((graphemes, bytes1, bytes2))
}

/// Validates and computes the byte layout for `grapheme_str_pad()`.
pub fn str_pad_plan(
    input: &[u8],
    pad_to_length: i64,
    pad: &[u8],
    pad_type: i64,
) -> Result<StrPadPlan> {
    // Matches `ZSTR_MAX_LEN` in Zend/zend_string.h (SIZE_MAX - ZSTR_MAX_OVERHEAD).
    const ZSTR_MAX_LEN: usize = usize::MAX - 32;

    let input_limit = if pad_to_length < 0 {
        0
    } else {
        usize::try_from(pad_to_length)
            .unwrap_or(usize::MAX)
            .saturating_add(1)
    };
    let (input_length, _, _) = str_pad_measure(input, input_limit, 0, 0)?;

    if pad_to_length < 0 || usize::try_from(pad_to_length).unwrap_or(usize::MAX) <= input_length {
        return Ok(StrPadPlan::Unchanged);
    }

    if pad.is_empty() {
        return Err(Error::arg_value(3, "must not be empty"));
    }

    if !(pad_type::LEFT..=pad_type::BOTH).contains(&pad_type) {
        return Err(Error::arg_value(
            4,
            "must be STR_PAD_LEFT, STR_PAD_RIGHT, or STR_PAD_BOTH",
        ));
    }

    let num_pad_graphemes = usize::try_from(pad_to_length).unwrap_or(usize::MAX) - input_length;
    let (left_pad, right_pad) = match pad_type {
        pad_type::RIGHT => (0, num_pad_graphemes),
        pad_type::LEFT => (num_pad_graphemes, 0),
        _ => {
            let l = num_pad_graphemes / 2;
            (l, num_pad_graphemes - l)
        }
    };

    let max_pad = left_pad.max(right_pad);
    let (pad_length, mut left_remaining_bytes, mut right_remaining_bytes) =
        str_pad_measure(pad, max_pad, left_pad, right_pad)?;

    let mut full_left_copies = 0usize;
    let mut full_right_copies = 0usize;
    if pad_length < max_pad && pad_length > 0 {
        full_left_copies = left_pad / pad_length;
        full_right_copies = right_pad / pad_length;
        let (_, lrem, rrem) = str_pad_measure(
            pad,
            pad_length,
            left_pad % pad_length,
            right_pad % pad_length,
        )?;
        left_remaining_bytes = lrem;
        right_remaining_bytes = rrem;
    }

    let overflow = || Error::Thrown("String size overflow".to_owned());
    if full_left_copies > (ZSTR_MAX_LEN - left_remaining_bytes) / pad.len()
        || full_right_copies > (ZSTR_MAX_LEN - right_remaining_bytes) / pad.len()
    {
        return Err(overflow());
    }

    let left_bytes = full_left_copies * pad.len() + left_remaining_bytes;
    let right_bytes = full_right_copies * pad.len() + right_remaining_bytes;
    if left_bytes > ZSTR_MAX_LEN - right_bytes
        || input.len() > ZSTR_MAX_LEN - left_bytes - right_bytes
    {
        return Err(overflow());
    }

    Ok(StrPadPlan::Pad {
        total_bytes: input.len() + left_bytes + right_bytes,
        full_left_copies,
        left_remaining_bytes,
        full_right_copies,
        right_remaining_bytes,
    })
}

fn fill_pad(out: &mut Vec<u8>, pad: &[u8], full_copies: usize, remaining_bytes: usize) {
    if full_copies > 0 {
        let full_bytes = full_copies * pad.len();
        if pad.len() == 1 {
            out.resize(out.len() + full_bytes, pad[0]);
        } else {
            let start = out.len();
            let target = start + full_bytes;
            out.extend_from_slice(pad);
            while out.len() < target {
                let len = (out.len() - start).min(target - out.len());
                out.extend_from_within(start..start + len);
            }
        }
    }
    if remaining_bytes > 0 {
        out.extend_from_slice(&pad[..remaining_bytes]);
    }
}

/// Executes a [`StrPadPlan`] produced by [`str_pad_plan`].
pub fn str_pad_execute(input: &[u8], pad: &[u8], plan: StrPadPlan) -> Vec<u8> {
    match plan {
        StrPadPlan::Unchanged => input.to_vec(),
        StrPadPlan::Pad {
            total_bytes,
            full_left_copies,
            left_remaining_bytes,
            full_right_copies,
            right_remaining_bytes,
        } => {
            let mut out = Vec::with_capacity(total_bytes);
            fill_pad(&mut out, pad, full_left_copies, left_remaining_bytes);
            out.extend_from_slice(input);
            fill_pad(&mut out, pad, full_right_copies, right_remaining_bytes);
            out
        }
    }
}

/// `grapheme_str_pad($string, $length, $pad_string, $pad_type)`.
pub fn str_pad(input: &[u8], pad_to_length: i64, pad: &[u8], pad_type: i64) -> Result<Vec<u8>> {
    let plan = str_pad_plan(input, pad_to_length, pad, pad_type)?;
    Ok(str_pad_execute(input, pad, plan))
}

/// `grapheme_strrev($string)`.
pub fn strrev(s: &[u8]) -> Result<Vec<u8>> {
    if s.is_empty() {
        return Ok(Vec::new());
    }
    let mut bi = Graphemes::new_utf8(s);
    let mut out = Vec::with_capacity(s.len());
    let mut pos = bi.last();
    if pos == brk::DONE {
        return Ok(out);
    }
    let mut current = s.len();
    while pos != brk::DONE {
        pos = bi.previous();
        if pos == brk::DONE {
            break;
        }
        let p = usize::try_from(pos).unwrap_or(0);
        out.extend_from_slice(&s[p..current]);
        current = p;
    }
    Ok(out)
}

/// `grapheme_levenshtein($s1, $s2, $ins, $rep, $del, $locale)`.
pub fn levenshtein(
    s1: &[u8],
    s2: &[u8],
    ins: i64,
    rep: i64,
    del: i64,
    locale: &str,
) -> Result<i64> {
    let max = i64::from(u32::MAX / 4);
    for (arg, v) in [(3, ins), (4, rep), (5, del)] {
        if v <= 0 || v > max {
            return Err(Error::arg_value(
                arg,
                format!("must be greater than 0 and less than or equal to {max}"),
            ));
        }
    }
    let (mut a, mut b) = (s1, s2);
    if a.len() < b.len() && ins == rep && rep == del {
        std::mem::swap(&mut a, &mut b);
    }
    let conv = |x: &[u8]| {
        ustr::to_u16(x).map_err(|c| global(c, "Error converting input string to UTF-16"))
    };
    let ua = conv(a)?;
    let ub = conv(b)?;
    let bounds = |u: &[u16]| -> Vec<usize> {
        let mut bi = Graphemes::new_utf16(u);
        let mut v = vec![0usize];
        loop {
            let p = bi.next_boundary();
            if p == brk::DONE {
                break;
            }
            v.push(usize::try_from(p).unwrap_or(0));
        }
        v
    };
    let ba = bounds(&ua);
    let bb = bounds(&ub);
    let (n1, n2) = (ba.len() - 1, bb.len() - 1);
    if n1 == 0 {
        return Ok(i64::try_from(n2).unwrap_or(0) * ins);
    }
    if n2 == 0 {
        return Ok(i64::try_from(n1).unwrap_or(0) * del);
    }
    let (coll, _) = Collator::open(locale).map_err(|c| global(c, "Error on ucol_open"))?;
    let mut p1: Vec<i64> = (0..=n2)
        .map(|i| i64::try_from(i).unwrap_or(0) * ins)
        .collect();
    let mut p2 = vec![0i64; n2 + 1];
    for i1 in 0..n1 {
        p2[0] = p1[0] + del;
        let ga = &ua[ba[i1]..ba[i1 + 1]];
        for i2 in 0..n2 {
            let gb = &ub[bb[i2]..bb[i2 + 1]];
            let mut c0 = if coll.strcoll(ga, gb) == 0 {
                p1[i2]
            } else {
                p1[i2] + rep
            };
            let c1 = p1[i2 + 1] + del;
            if c1 < c0 {
                c0 = c1;
            }
            let c2 = p2[i2] + ins;
            if c2 < c0 {
                c0 = c2;
            }
            p2[i2 + 1] = c0;
        }
        std::mem::swap(&mut p1, &mut p2);
    }
    Ok(p1[n2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basics() {
        assert_eq!(strlen("a\u{0301}e".as_bytes()).unwrap(), 2);
        assert_eq!(strlen(b"abc").unwrap(), 3);
        assert_eq!(strpos("añob".as_bytes(), b"b", 0, "").unwrap(), Some(3));
        assert_eq!(
            stripos("AÑOB".as_bytes(), "ñ".as_bytes(), 0, "").unwrap(),
            Some(1)
        );
        assert_eq!(strrpos("aba".as_bytes(), b"a", 0, "").unwrap(), Some(2));
        assert_eq!(
            substr("ñañaña".as_bytes(), 1, Some(2)).unwrap(),
            "aña".as_bytes()[..3].to_vec()
        );
        assert_eq!(
            strstr("añob".as_bytes(), "o".as_bytes(), false, false, "")
                .unwrap()
                .unwrap(),
            b"ob"
        );
        assert_eq!(strrev("añ😀".as_bytes()).unwrap(), "😀ña".as_bytes());
        assert_eq!(
            str_split("añb".as_bytes(), 2).unwrap(),
            vec!["añ".as_bytes().to_vec(), b"b".to_vec()]
        );
        assert_eq!(levenshtein(b"kitten", b"sitting", 1, 1, 1, "").unwrap(), 3);
        let (r, next) = extract("añb".as_bytes(), 2, 0, 0);
        assert_eq!((r.unwrap(), next), ("añ".as_bytes().to_vec(), Some(3)));
    }

    #[test]
    fn ascii_locale_and_contractions() {
        // Turkish: I != i
        assert_eq!(stripos(b"TITLE", b"title", 0, "").unwrap(), Some(0));
        assert_eq!(stripos(b"TITLE", b"title", 0, "tr").unwrap(), None);
        assert_eq!(
            stripos(b"TITLE", "tıtle".as_bytes(), 0, "tr").unwrap(),
            Some(0)
        );
        // Primary strength
        assert_eq!(
            strpos(b"ABC", b"abc", 0, "en-u-ks-level1").unwrap(),
            Some(0)
        );
        // Danish aa
        assert_eq!(strpos(b"haaret", b"a", 0, "da").unwrap(), None);
        assert_eq!(strpos(b"aa aa", b"aa", 1, "da").unwrap(), Some(3));
        assert_eq!(strrpos(b"aaa", b"aa", -1, "da").unwrap(), Some(0));
        // Numeric collation turned off
        assert_eq!(strpos(b"abc", b"b", 0, "en-u-kn-true").unwrap(), Some(1));
        assert_eq!(
            strrpos(b"a10a10", b"10", 0, "en-u-kn-true").unwrap(),
            Some(4)
        );
        // Thai contraction
        assert_eq!(
            strpos("เกเก".as_bytes(), "เก".as_bytes(), 1, "").unwrap(),
            Some(2)
        );
        assert_eq!(
            strrpos("เรา".as_bytes(), "เรา".as_bytes(), -1, "").unwrap(),
            Some(0)
        );
        assert_eq!(
            strpos("เกเกเก".as_bytes(), "เกเก".as_bytes(), 1, "").unwrap(),
            Some(2)
        );
        assert_eq!(
            strrpos("เกเกเก".as_bytes(), "เกเก".as_bytes(), -1, "").unwrap(),
            Some(2)
        );
    }

    #[test]
    fn str_pad_cases() {
        assert_eq!(str_pad(b"abc", 5, b"-", pad_type::RIGHT).unwrap(), b"abc--");
        assert_eq!(str_pad(b"abc", 5, b"-", pad_type::LEFT).unwrap(), b"--abc");
        assert_eq!(str_pad(b"abc", 6, b"-", pad_type::BOTH).unwrap(), b"-abc--");
        assert_eq!(
            str_pad("Müller".as_bytes(), 8, b".", pad_type::RIGHT).unwrap(),
            "Müller..".as_bytes()
        );
        assert_eq!(str_pad(b"abc", 2, b"", pad_type::RIGHT).unwrap(), b"abc");
        assert!(str_pad(b"a\xffb", 1, b".", pad_type::RIGHT).is_err());
        assert!(matches!(
            str_pad_plan(b"a", i64::MAX, "\u{1F600}".as_bytes(), pad_type::RIGHT),
            Err(Error::Thrown(ref m)) if m == "String size overflow"
        ));
        assert!(matches!(
            str_pad_plan(b"a", i64::MAX, "\u{00E9}".as_bytes(), pad_type::BOTH),
            Err(Error::Thrown(ref m)) if m == "String size overflow"
        ));
        assert!(matches!(
            str_pad_plan(b"a", i64::MAX, b"b", pad_type::RIGHT),
            Ok(StrPadPlan::Pad { total_bytes, .. }) if total_bytes == usize::try_from(i64::MAX).unwrap()
        ));
    }

    #[test]
    fn strlen_ascii_crlf_and_boundaries() {
        // Pure ASCII lengths 0..=128 (crossing 8B SWAR and 16B SSE2 boundaries).
        for len in 0..=128 {
            let s = vec![b'x'; len];
            assert_eq!(strlen(&s).unwrap(), i64::try_from(len).unwrap());
            assert_eq!(ascii_check(&s), Some(len));
        }

        // `\r\n` counts as 1 grapheme cluster while lone `\r`, lone `\n`, and `\n\r` break.
        let cases: &[(&[u8], i64, bool)] = &[
            (b"\r\n", 1, false),
            (b"\r", 1, true),
            (b"\n", 1, true),
            (b"\n\r", 2, true),
            (b"\r\r\n", 2, false),
            (b"\r\n\r\n", 2, false),
            (b"a\r\nb", 3, false),
            (b"0123456789abcdef\r\nxyz", 20, false),
            (b"0123456789abcde\r\nxyz", 19, false),
            (b"0123456789abcdef0123456789abcde\r\n", 32, false),
            (b"0123456789abcdef\rxyz\r", 21, true),
        ];
        for &(s, expect, ascii_ok) in cases {
            assert_eq!(strlen(s).unwrap(), expect, "s={s:?}");
            assert_eq!(
                ascii_check(s),
                ascii_ok.then_some(s.len()),
                "ascii_check s={s:?}"
            );
            let u = ustr::to_u16(s).unwrap();
            assert_eq!(
                i64::try_from(Graphemes::new_utf16(&u).count()).unwrap(),
                expect,
                "u16 parity s={s:?}"
            );
        }

        // Invalid UTF-8 following `\r\n` must still report `U_INVALID_CHAR_FOUND`.
        let err = strlen(b"hello\r\nworld\xff").unwrap_err();
        assert_eq!(err.intl_code(), UErrorCode::INVALID_CHAR_FOUND);
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn zero_alloc_search_matches_naive_reference() {
        let naive_fwd = |h: &[u8], n: &[u8], from: usize, ci: bool| -> Option<usize> {
            if from > h.len() {
                return None;
            }
            if n.is_empty() {
                return Some(from);
            }
            let hl = if ci {
                h.to_ascii_lowercase()
            } else {
                h.to_vec()
            };
            let nl = if ci {
                n.to_ascii_lowercase()
            } else {
                n.to_vec()
            };
            hl[from..]
                .windows(nl.len())
                .position(|w| w == nl.as_slice())
                .map(|p| p + from)
        };
        let naive_rev = |h: &[u8], n: &[u8], off: i32, ci: bool| -> Option<i64> {
            let hl = i64::try_from(h.len()).unwrap();
            let nl = i64::try_from(n.len()).unwrap();
            let (p, mut e) = if off >= 0 {
                (i64::from(off), hl - nl)
            } else if nl > -i64::from(off) {
                (0, hl - nl)
            } else {
                (0, hl + i64::from(off))
            };
            let hb = if ci {
                h.to_ascii_lowercase()
            } else {
                h.to_vec()
            };
            let nb = if ci {
                n.to_ascii_lowercase()
            } else {
                n.to_vec()
            };
            while e >= p {
                let eu = usize::try_from(e).ok()?;
                if hb.get(eu..eu + nb.len()) == Some(nb.as_slice()) {
                    return Some(e);
                }
                e -= 1;
            }
            None
        };

        let haystacks: &[&[u8]] = &[
            b"",
            b"a",
            b"AbCdEfGhIjKlMnOpQrStUvWxYz",
            b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab",
            b"The Quick Brown Fox Jumps Over The Lazy Dog 0123456789!@#",
            b"xxAbCxxaBcxxABCxxabcxx",
        ];
        let needles: &[&[u8]] = &[
            b"",
            b"a",
            b"A",
            b"b",
            b"z",
            b"0",
            b"!",
            b"ab",
            b"Ab",
            b"abc",
            b"ABC",
            b"Quick Brown Fox",
            b"quick brown fox",
            b"aaaaaaab",
            b"missing",
            b"missing_longer_than_short_haystack",
        ];
        for &h in haystacks {
            let hlen = i32::try_from(h.len()).unwrap();
            for &n in needles {
                for off in [0, 1, 7, 15, 16, hlen / 2, hlen, -1, -5, -hlen] {
                    if off < -hlen || off > hlen {
                        continue;
                    }
                    let noff = usize::try_from(if off >= 0 { off } else { hlen + off }).unwrap();
                    assert_eq!(
                        memmem(h, n, noff),
                        naive_fwd(h, n, noff, false),
                        "memmem h={h:?} n={n:?} off={off}"
                    );
                    assert_eq!(
                        memmem_ci(h, n, noff),
                        naive_fwd(h, n, noff, true),
                        "memmem_ci h={h:?} n={n:?} off={off}"
                    );
                    assert_eq!(
                        strrpos_ascii_impl(h, n, off, false),
                        naive_rev(h, n, off, false),
                        "strrpos h={h:?} n={n:?} off={off}"
                    );
                    assert_eq!(
                        strrpos_ascii_impl(h, n, off, true),
                        naive_rev(h, n, off, true),
                        "strripos h={h:?} n={n:?} off={off}"
                    );
                    assert_eq!(
                        stripos(h, n, i64::from(off), "").unwrap(),
                        naive_fwd(h, n, noff, true).map(|p| i64::try_from(p).unwrap())
                    );
                    assert_eq!(
                        strripos(h, n, i64::from(off), "").unwrap(),
                        naive_rev(h, n, off, true)
                    );
                }
            }
        }
        // Non-ASCII needle against ASCII haystack still cleanly returns None.
        assert_eq!(
            stripos(b"hello world", "é".as_bytes(), 0, "").unwrap(),
            None
        );
        assert_eq!(
            strripos(b"hello world", "é".as_bytes(), 0, "").unwrap(),
            None
        );
    }
}
