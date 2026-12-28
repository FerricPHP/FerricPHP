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

/// `grapheme_ascii_check()`: the length when the string is ASCII without
/// `\r\n` sequences, else `None`.
fn ascii_check(s: &[u8]) -> Option<usize> {
    let has_crlf = || s.contains(&b'\r') && s.windows(2).any(|w| w == b"\r\n");
    (s.is_ascii() && !has_crlf()).then_some(s.len())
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

fn memmem(h: &[u8], n: &[u8], from: usize) -> Option<usize> {
    if from > h.len() {
        return None;
    }
    if n.is_empty() {
        return Some(from);
    }
    h[from..]
        .windows(n.len())
        .position(|w| w == n)
        .map(|p| p + from)
}

/// `grapheme_strlen($string)` (`Ok(None)` never; conversion failures are
/// intl errors returning `null`).
pub fn strlen(s: &[u8]) -> Result<i64> {
    if ascii_check(s).is_some() {
        return Ok(i64::try_from(s.len()).unwrap_or(i64::MAX));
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
        let hl = h.to_ascii_lowercase();
        let nl = n.to_ascii_lowercase();
        if let Some(f) = memmem(&hl, &nl, usize::try_from(noff).unwrap_or(0)) {
            return Ok(Some(i64::try_from(f).unwrap_or(0)));
        }
        if ascii_check(n).is_some() {
            return Ok(None);
        }
    }
    Ok(strpos_utf16(h, n, off, true, false, locale)?.map(|(p, _)| i64::from(p)))
}

/// `grapheme_strrpos_ascii()`.
fn strrpos_ascii(h: &[u8], n: &[u8], offset: i32) -> Option<i64> {
    let hl = i64::try_from(h.len()).unwrap_or(i64::MAX);
    let nl = i64::try_from(n.len()).unwrap_or(i64::MAX);
    let (p, e) = if offset >= 0 {
        (i64::from(offset), hl - nl)
    } else if nl > -i64::from(offset) {
        (0, hl - nl)
    } else {
        (0, hl + i64::from(offset))
    };
    let mut e = e;
    while e >= p {
        let eu = usize::try_from(e).ok()?;
        if h.get(eu..eu + n.len()) == Some(n) {
            return Some(e - p + if offset > 0 { i64::from(offset) } else { 0 });
        }
        e -= 1;
    }
    None
}

/// `grapheme_strrpos()`.
pub fn strrpos(h: &[u8], n: &[u8], offset: i64, locale: &str) -> Result<Option<i64>> {
    let off = check_offset(offset, h.len())?;
    if locale.is_empty() && ascii_check(h).is_some() {
        if let Some(p) = strrpos_ascii(h, n, off) {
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
        if let Some(p) = strrpos_ascii(&h.to_ascii_lowercase(), &n.to_ascii_lowercase(), off) {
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
}
