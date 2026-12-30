// Derived from php-src ext/mbstring/mbstring.c. Similarity metric to original: 16%
//   Copyright © The PHP Group and Contributors.
//   Author: Tsukada Takuya <tsukada@fminn.nagano.nagano.jp>
//           Rui Hirokawa <hirokawa@php.net>
//           Hironori Sato <satoh@jpnnet.com>
//           Shigeru Kanemoto <sgk@happysize.co.jp>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The `mb_*` string functions operating in code-point space.
//!
//! Ref: `ext/mbstring/mbstring.c`.

use std::borrow::Cow;

use crate::convert::{fast_convert, ConvertBuf, ErrorMode, BAD_INPUT};
use crate::encoding::{self, Encoding, EncodingNo};
use crate::error::{MbError, MbResult};
use crate::state::MbState;
use crate::unicode::{self, CaseMode};

/// `MBFL_SUBSTR_UNTIL_END`.
pub const SUBSTR_UNTIL_END: usize = usize::MAX;

/// `STR_PAD_LEFT`.
pub const STR_PAD_LEFT: i64 = 0;
/// `STR_PAD_RIGHT`.
pub const STR_PAD_RIGHT: i64 = 1;
/// `STR_PAD_BOTH`.
pub const STR_PAD_BOTH: i64 = 2;

/// Whether `enc` is UTF-8 or one of its mobile variants
/// (`php_mb_is_no_encoding_utf8`).
pub fn is_utf8_family(enc: &Encoding) -> bool {
    (EncodingNo::Utf8..=EncodingNo::Utf8Sb).contains(&enc.no)
}

/// `php_mb_is_unsupported_no_encoding` (for `mb_ord`/`mb_chr`).
pub fn is_unsupported_for_ord(enc: &Encoding) -> bool {
    use EncodingNo as N;
    let n = enc.no;
    n <= N::Qprint
        || (N::Utf7..=N::Utf7imap).contains(&n)
        || (N::Jis..=N::Iso2022JpMs).contains(&n)
        || (N::Cp50220..=N::Cp50222).contains(&n)
}

/// Portable 8-byte SWAR + scalar continuation-byte counter for UTF-8.
#[inline]
fn count_utf8_cont_swar(mut rest: &[u8]) -> usize {
    const HI: u64 = 0x8080_8080_8080_8080;
    const ONES: u64 = 0x0101_0101_0101_0101;
    let mut cont = 0usize;
    if rest.len() >= 8 {
        let (chunks, tail) = rest.as_chunks::<8>();
        // Sum at most 31 chunks per batch so the sum across all 8 lanes is
        // <= 31 * 8 = 248 <= 255 and `wrapping_mul(ONES) >> 56` never overflows.
        for batch in chunks.chunks(31) {
            let mut acc = 0u64;
            for chunk in batch {
                let w = u64::from_ne_bytes(*chunk);
                // Bit 7 of each byte is 1 iff its top two bits are `10` (`0x80..0xC0`).
                acc += ((w & !(w << 1)) & HI) >> 7;
            }
            let sum = acc.wrapping_mul(ONES) >> 56;
            cont += usize::try_from(sum).unwrap_or(0);
        }
        rest = tail;
    }
    for &b in rest {
        cont += usize::from(b.cast_signed() < -64);
    }
    cont
}

/// `mb_fast_strlen_utf8`: number of non-continuation bytes (`(b & 0xC0) != 0x80`).
///
/// Counts UTF-8 continuation bytes (`0x80..0xC0`, i.e. `(b as i8) < -64`) in
/// 16-byte SSE2 chunks on `x86_64` (and 8-byte SWAR chunks for the remainder
/// and non-`x86_64` targets), then subtracts from `s.len()`.
pub fn fast_strlen_utf8(s: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    let (cont, rest) = {
        use core::arch::x86_64::{
            _mm_add_epi64, _mm_cmpgt_epi8, _mm_cvtsi128_si32, _mm_loadu_si128, _mm_sad_epu8,
            _mm_set1_epi8, _mm_setzero_si128, _mm_srli_si128, _mm_sub_epi8,
        };
        if s.len() >= 16 {
            let (chunks, tail) = s.as_chunks::<16>();
            let mut c = 0usize;
            // Each lane of `acc` holds up to 255 without overflowing `u8`, so
            // flush via `_mm_sad_epu8` every 255 chunks (4,080 bytes).
            // SAFETY: SSE2 is guaranteed on `x86_64`; every `chunk` in `chunks`
            // is a 16-byte `[u8; 16]`.
            unsafe {
                let v_neg64 = _mm_set1_epi8(-64);
                let zero = _mm_setzero_si128();
                for batch in chunks.chunks(255) {
                    let mut acc = zero;
                    for chunk in batch {
                        let v = _mm_loadu_si128(chunk.as_ptr().cast());
                        // `0xFF` (-1) for continuation bytes (`-128..=-65`), `0x00` otherwise.
                        let is_cont = _mm_cmpgt_epi8(v_neg64, v);
                        acc = _mm_sub_epi8(acc, is_cont);
                    }
                    let sad = _mm_sad_epu8(acc, zero);
                    let sum = _mm_add_epi64(sad, _mm_srli_si128::<8>(sad));
                    // `sum <= 255 * 16 = 4080`, always fits in `u32` and `usize`.
                    c += usize::try_from(_mm_cvtsi128_si32(sum).cast_unsigned()).unwrap_or(0);
                }
            }
            (c, tail)
        } else {
            (0, s)
        }
    };
    #[cfg(not(target_arch = "x86_64"))]
    let (cont, rest) = (0usize, s);

    s.len() - (cont + count_utf8_cont_swar(rest))
}

/// `mb_get_strlen`.
pub fn get_strlen(s: &[u8], enc: &'static Encoding) -> usize {
    if let Some(w) = enc.fixed_width() {
        return s.len() / w;
    }
    if is_utf8_family(enc) {
        if s.is_ascii() {
            return s.len();
        }
        if std::str::from_utf8(s).is_ok() {
            return fast_strlen_utf8(s);
        }
    }
    let mut buf = [0u32; 128];
    let mut state = 0;
    let mut rest = s;
    let mut len = 0;
    while !rest.is_empty() {
        len += (enc.to_wchar)(&mut rest, &mut buf, &mut state);
    }
    len
}

/// `mb_get_strwidth`.
pub fn get_strwidth(s: &[u8], enc: &'static Encoding) -> usize {
    if enc.is_utf8() && s.is_ascii() {
        return s.len();
    }
    let mut buf = [0u32; 128];
    let mut state = 0;
    let mut rest = s;
    let mut width = 0;
    while !rest.is_empty() {
        let n = (enc.to_wchar)(&mut rest, &mut buf, &mut state);
        width += buf[..n]
            .iter()
            .map(|&w| unicode::character_width(w))
            .sum::<usize>();
    }
    width
}

/// `mb_get_substr_slow`.
pub fn get_substr_slow(
    input: &[u8],
    mut from: usize,
    mut len: usize,
    enc: &'static Encoding,
    substchar: u32,
    mode: ErrorMode,
) -> Vec<u8> {
    let mut wchar_buf = [0u32; 128];
    let mut state = 0;
    let cap = if from > input.len() {
        0
    } else {
        len.min(input.len() - from)
    };
    let mut buf = ConvertBuf::new(cap, substchar, mode);
    let mut rest = input;
    while !rest.is_empty() && len > 0 {
        let out_len = (enc.to_wchar)(&mut rest, &mut wchar_buf, &mut state);
        if from >= out_len {
            from -= out_len;
        } else {
            let needed = (out_len - from).min(len);
            (enc.from_wchar)(
                &wchar_buf[from..from + needed],
                &mut buf,
                rest.is_empty() || out_len >= len,
            );
            from = 0;
            len -= needed;
        }
    }
    buf.into_bytes()
}

/// `mb_get_substr`.
pub fn get_substr(
    input: &[u8],
    from: usize,
    len: usize,
    enc: &'static Encoding,
    substchar: u32,
    mode: ErrorMode,
) -> Vec<u8> {
    if len == 0 || (from >= input.len() && enc.no != EncodingNo::SjisMac) {
        return Vec::new();
    }
    if let Some(w) = enc.fixed_width() {
        let from = from.saturating_mul(w);
        let len = len.saturating_mul(w);
        if from >= input.len() {
            return Vec::new();
        }
        let rest = &input[from..];
        return rest[..len.min(rest.len())].to_vec();
    }
    // Valid UTF-8 is sliced on codepoint boundaries without being decoded
    // (`mb_get_substr`'s `ZSTR_IS_VALID_UTF8` case): decoding and encoding
    // it again gives the same bytes. Anything else is decoded, its errors
    // substituted.
    if enc.is_utf8() && std::str::from_utf8(input).is_ok() {
        return utf8_slice(input, from, len).to_vec();
    }
    get_substr_slow(input, from, len, enc, substchar, mode)
}

/// The `len` codepoints of valid UTF-8 `s` from codepoint `from` on (as
/// many as there are).
fn utf8_slice(s: &[u8], from: usize, len: usize) -> &[u8] {
    let (start, stop) = utf8_slice_range(s, from, len);
    &s[start..stop]
}

/// The byte range [`utf8_slice`] covers.
fn utf8_slice_range(s: &[u8], from: usize, len: usize) -> (usize, usize) {
    // The byte offset of each codepoint: the bytes that are no
    // continuation byte (`10xxxxxx`).
    let mut starts = s
        .iter()
        .enumerate()
        .filter(|(_, &b)| b & 0xC0 != 0x80)
        .map(|(i, _)| i);
    let Some(start) = starts.nth(from) else {
        return (0, 0);
    };
    let stop = match len.checked_sub(1) {
        Some(more) => starts.nth(more).unwrap_or(s.len()),
        None => start,
    };
    (start, stop)
}

/// The byte range `mb_substr($s, $from, $len)` selects of valid UTF-8 `s`
/// (`ascii`: whether `s` is all ASCII), after the argument range checks.
pub fn substr_range_valid_utf8(
    s: &[u8],
    ascii: bool,
    from: i64,
    len: Option<i64>,
) -> (usize, usize) {
    let mblen = if from < 0 || len.is_some_and(|l| l < 0) {
        if ascii {
            s.len()
        } else {
            fast_strlen_utf8(s)
        }
    } else {
        0
    };
    let real_from = if from >= 0 {
        usize_from_i64(from)
    } else if from.unsigned_abs() < mblen as u64 {
        mblen - usize::try_from(from.unsigned_abs()).unwrap_or(0)
    } else {
        0
    };
    let real_len = match len {
        None => SUBSTR_UNTIL_END,
        Some(l) if l >= 0 => usize_from_i64(l),
        Some(l) => {
            if real_from < mblen && u128::from(l.unsigned_abs()) < (mblen - real_from) as u128 {
                (mblen - real_from) - usize::try_from(l.unsigned_abs()).unwrap_or(0)
            } else {
                0
            }
        }
    };
    if real_len == 0 || real_from >= s.len() {
        return (0, 0);
    }
    if ascii {
        return (real_from, real_from + real_len.min(s.len() - real_from));
    }
    utf8_slice_range(s, real_from, real_len)
}

/// The byte offset of the first (or, with `reverse`, last) match of `n` in
/// `h`, both valid UTF-8 (a match then starts on a character boundary).
pub fn find_byte_offset_valid_utf8(h: &[u8], n: &[u8], reverse: bool) -> Option<usize> {
    if h.len() < n.len() {
        None
    } else if reverse {
        memnrstr(h, n)
    } else {
        memnstr(h, n)
    }
}

/// `mb_substr_count` of a non-empty `n` in `h`, both valid UTF-8.
pub fn count_matches_valid_utf8(h: &[u8], n: &[u8]) -> usize {
    let mut count = 0;
    let mut p = 0;
    while let Some(i) = memnstr(&h[p..], n) {
        p += i + n.len();
        count += 1;
    }
    count
}

/// What `mb_strimwidth` returns for ASCII input and marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimWidth {
    /// `s[from..to]`.
    Slice(usize, usize),
    /// The marker alone.
    Marker,
    /// `s[from..to]` followed by the marker.
    SliceMarker(usize, usize),
}

/// `mb_strimwidth` for an ASCII string of `len` bytes and an ASCII marker of
/// `marker_len` (each byte one column wide); `None` when the arguments call
/// for the general path (a negative width, an out-of-range start).
pub fn strimwidth_ascii(len: usize, marker_len: usize, from: i64, width: i64) -> Option<TrimWidth> {
    let width = usize::try_from(width).ok()?;
    let mut from = from;
    if from != 0 {
        if from < 0 {
            from += to_i64(len);
        }
        if from < 0 || from > to_i64(len) {
            return None;
        }
    }
    let from = usize::try_from(from).ok()?;
    if len - from <= width {
        Some(TrimWidth::Slice(from, len))
    } else if width <= marker_len {
        Some(TrimWidth::Marker)
    } else {
        Some(TrimWidth::SliceMarker(from, from + (width - marker_len)))
    }
}

/// The code point `mb_ord` gives for a string starting with a valid UTF-8
/// character (`None`: use the general path).
pub fn first_codepoint_utf8(s: &[u8]) -> Option<u32> {
    let &lead = s.first()?;
    if lead < 0x80 {
        return Some(u32::from(lead));
    }
    let n = usize::from(crate::codecs::utf8::MBLEN_TABLE_UTF8[usize::from(lead)]);
    let head = std::str::from_utf8(s.get(..n)?).ok()?;
    head.chars().next().map(u32::from)
}

/// Word-at-a-time `memchr` (8 bytes per step).
#[inline]
fn find_byte(hay: &[u8], b: u8) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let pat = LO * u64::from(b);
    let (chunks, rest) = hay.as_chunks::<8>();
    let mut off = 0;
    for c in chunks {
        let w = u64::from_le_bytes(*c) ^ pat;
        let z = w.wrapping_sub(LO) & !w & HI;
        if z != 0 {
            return Some(off + (z.trailing_zeros() / 8) as usize);
        }
        off += 8;
    }
    rest.iter().position(|&c| c == b).map(|i| off + i)
}

/// `memnstr`: first occurrence of `needle` in `hay`.
fn memnstr(hay: &[u8], needle: &[u8]) -> Option<usize> {
    match needle.len() {
        0 => Some(0),
        1 => find_byte(hay, needle[0]),
        n if n > hay.len() => None,
        n => {
            let (first, last) = (needle[0], needle[n - 1]);
            let end = hay.len() - n;
            let mut i = 0;
            while i <= end {
                i += find_byte(&hay[i..=end], first)?;
                if hay[i + n - 1] == last && &hay[i..i + n] == needle {
                    return Some(i);
                }
                i += 1;
            }
            None
        }
    }
}

/// `zend_memnrstr`: last occurrence of `needle` in `hay`.
fn memnrstr(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(hay.len());
    }
    if needle.len() > hay.len() {
        return None;
    }
    if let [b] = *needle {
        return hay.iter().rposition(|&c| c == b);
    }
    hay.windows(needle.len()).rposition(|w| w == needle)
}

/// `offset_to_pointer_utf8`.
fn offset_to_pointer_utf8(s: &[u8], start: usize, offset: i64) -> Option<usize> {
    if offset < 0 {
        let mut pos = s.len();
        let mut offset = offset;
        while offset < 0 {
            if pos <= start {
                return None;
            }
            pos -= 1;
            let c = s[pos];
            if c < 0x80 || (c & 0xC0) != 0x80 {
                offset += 1;
            }
        }
        Some(pos)
    } else {
        let mut pos = start;
        let mut offset = offset;
        while offset > 0 {
            offset -= 1;
            if pos >= s.len() {
                return None;
            }
            pos += usize::from(crate::codecs::utf8::MBLEN_TABLE_UTF8[usize::from(s[pos])]);
        }
        Some(pos.min(s.len()))
    }
}

/// Error from [`find_strpos`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrposError {
    /// `MBFL_ERROR_NOT_FOUND`.
    NotFound,
    /// `MBFL_ERROR_OFFSET`.
    Offset,
}

/// `mb_find_strpos`.
pub fn find_strpos(
    haystack: &[u8],
    needle: &[u8],
    enc: &'static Encoding,
    offset: i64,
    reverse: bool,
) -> Result<usize, StrposError> {
    let (h, n);
    let (h, n): (&[u8], &[u8]) = if is_utf8_family(enc) {
        (haystack, needle)
    } else {
        h = fast_convert(haystack, enc, encoding::utf8(), 0, ErrorMode::BadUtf8).0;
        n = fast_convert(needle, enc, encoding::utf8(), 0, ErrorMode::BadUtf8).0;
        (&h, &n)
    };
    find_strpos_utf8(h, n, offset, reverse)
}

/// UTF-8 `mb_strpos` / `mb_strrpos` core.
pub fn find_strpos_utf8(
    h: &[u8],
    n: &[u8],
    offset: i64,
    reverse: bool,
) -> Result<usize, StrposError> {
    if h.is_ascii() {
        let len = h.len();
        let op = if offset >= 0 {
            let Ok(o) = usize::try_from(offset) else {
                return Err(StrposError::Offset);
            };
            if o > len {
                return Err(StrposError::Offset);
            }
            o
        } else {
            let neg = offset.unsigned_abs();
            if neg > len as u64 {
                return Err(StrposError::Offset);
            }
            len - usize::try_from(neg).unwrap_or(len)
        };
        if len < n.len() {
            return Err(StrposError::NotFound);
        }
        let found = if !reverse {
            memnstr(&h[op..], n).map(|p| p + op)
        } else if offset >= 0 {
            memnrstr(&h[op..], n).map(|p| p + op)
        } else {
            let needle_len = fast_strlen_utf8(n);
            let end = op.saturating_add(needle_len).min(len);
            memnrstr(&h[..end], n)
        };
        return found.ok_or(StrposError::NotFound);
    }
    let Some(mut op) = offset_to_pointer_utf8(h, 0, offset) else {
        return Err(StrposError::Offset);
    };
    if h.len() < n.len() {
        return Err(StrposError::NotFound);
    }
    let found = if !reverse {
        memnstr(&h[op..], n).map(|p| p + op)
    } else if offset >= 0 {
        memnrstr(&h[op..], n).map(|p| p + op)
    } else {
        let needle_len = fast_strlen_utf8(n);
        op = offset_to_pointer_utf8(h, op, i64::try_from(needle_len).unwrap_or(i64::MAX))
            .unwrap_or(h.len());
        memnrstr(&h[..op], n)
    };
    found
        .map(|p| fast_strlen_utf8(&h[..p]))
        .ok_or(StrposError::NotFound)
}

/// Word-at-a-time `memchr` for either `b1` or `b2` (8 bytes per step).
#[inline]
fn find_byte2(hay: &[u8], b1: u8, b2: u8) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    if b1 == b2 {
        return find_byte(hay, b1);
    }
    let pat1 = LO * u64::from(b1);
    let pat2 = LO * u64::from(b2);
    let (chunks, rest) = hay.as_chunks::<8>();
    let mut off = 0;
    for c in chunks {
        let v = u64::from_le_bytes(*c);
        let w1 = v ^ pat1;
        let w2 = v ^ pat2;
        let z = ((w1.wrapping_sub(LO) & !w1) | (w2.wrapping_sub(LO) & !w2)) & HI;
        if z != 0 {
            return Some(off + (z.trailing_zeros() / 8) as usize);
        }
        off += 8;
    }
    rest.iter()
        .position(|&c| c == b1 || c == b2)
        .map(|i| off + i)
}

/// First ASCII case-insensitive occurrence of `needle` in `hay` (zero alloc).
fn memnistr_ascii(hay: &[u8], needle: &[u8]) -> Option<usize> {
    match needle.len() {
        0 => Some(0),
        1 => {
            let lo = needle[0].to_ascii_lowercase();
            let hi = needle[0].to_ascii_uppercase();
            find_byte2(hay, lo, hi)
        }
        n if n > hay.len() => None,
        n => {
            let lo = needle[0].to_ascii_lowercase();
            let hi = needle[0].to_ascii_uppercase();
            let last_lo = needle[n - 1].to_ascii_lowercase();
            let end = hay.len() - n;
            let mut i = 0;
            while i <= end {
                i += find_byte2(&hay[i..=end], lo, hi)?;
                if hay[i + n - 1].to_ascii_lowercase() == last_lo
                    && hay[i..i + n].eq_ignore_ascii_case(needle)
                {
                    return Some(i);
                }
                i += 1;
            }
            None
        }
    }
}

/// Last ASCII case-insensitive occurrence of `needle` in `hay` (zero alloc).
fn memnristr_ascii(hay: &[u8], needle: &[u8]) -> Option<usize> {
    match needle.len() {
        0 => Some(hay.len()),
        1 => {
            let lo = needle[0].to_ascii_lowercase();
            let hi = needle[0].to_ascii_uppercase();
            if lo == hi {
                hay.iter().rposition(|&c| c == lo)
            } else {
                hay.iter().rposition(|&c| c == lo || c == hi)
            }
        }
        n if n > hay.len() => None,
        n => {
            let lo = needle[0].to_ascii_lowercase();
            let hi = needle[0].to_ascii_uppercase();
            let last_lo = needle[n - 1].to_ascii_lowercase();
            let mut i = hay.len() - n;
            loop {
                let c = hay[i];
                if (c == lo || c == hi)
                    && hay[i + n - 1].to_ascii_lowercase() == last_lo
                    && hay[i..i + n].eq_ignore_ascii_case(needle)
                {
                    return Some(i);
                }
                if i == 0 {
                    return None;
                }
                i -= 1;
            }
        }
    }
}

/// Zero-allocation case-insensitive ASCII search for `mb_stripos` / `mb_strripos`.
///
/// Precondition: both `h` and `n` are pure ASCII (`is_ascii()`). Under UTF-8,
/// `CaseMode::FoldSimple` maps every ASCII byte 1:1 via `to_ascii_lowercase()`,
/// so character offsets equal byte offsets and no case-fold buffer is needed.
pub fn find_stripos_ascii(
    h: &[u8],
    n: &[u8],
    offset: i64,
    reverse: bool,
) -> Result<usize, StrposError> {
    let len = h.len();
    let op = if offset >= 0 {
        let Ok(o) = usize::try_from(offset) else {
            return Err(StrposError::Offset);
        };
        if o > len {
            return Err(StrposError::Offset);
        }
        o
    } else {
        let neg = offset.unsigned_abs();
        if neg > len as u64 {
            return Err(StrposError::Offset);
        }
        len - usize::try_from(neg).unwrap_or(len)
    };
    if len < n.len() {
        return Err(StrposError::NotFound);
    }
    let found = if !reverse {
        memnistr_ascii(&h[op..], n).map(|p| p + op)
    } else if offset >= 0 {
        memnristr_ascii(&h[op..], n).map(|p| p + op)
    } else {
        let end = op.saturating_add(n.len()).min(len);
        memnristr_ascii(&h[..end], n)
    };
    found.ok_or(StrposError::NotFound)
}

/// `php_mb_stripos`.
pub fn stripos(
    reverse: bool,
    haystack: &[u8],
    needle: &[u8],
    offset: i64,
    enc: &'static Encoding,
) -> Result<usize, StrposError> {
    if is_utf8_family(enc) && haystack.is_ascii() && needle.is_ascii() {
        return find_stripos_ascii(haystack, needle, offset, reverse);
    }
    let u8 = encoding::utf8();
    let h = unicode::convert_case(
        CaseMode::FoldSimple,
        haystack,
        enc,
        u8,
        ErrorMode::BadUtf8,
        0,
    );
    let n = unicode::convert_case(CaseMode::FoldSimple, needle, enc, u8, ErrorMode::BadUtf8, 0);
    find_strpos_utf8(&h, &n, offset, reverse)
}

/// Which `mb_strstr` variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrstrVariant {
    /// `mb_strstr`.
    Strstr,
    /// `mb_strrchr`.
    Strrchr,
    /// `mb_stristr`.
    Stristr,
    /// `mb_strrichr`.
    Strrichr,
}

fn to_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn offset_error() -> MbError {
    MbError::arg_value(3, "offset", "must be contained in argument #1 ($haystack)")
}

fn usize_from_i64(v: i64) -> usize {
    usize::try_from(v).unwrap_or(0)
}

/// Fast byte-range trim for valid UTF-8 `s` under UTF-8 encoding when
/// `characters` is `None` (PHP 8.4+ default Unicode whitespace) or pure ASCII.
///
/// Returns `Some((start, end))` when the exact trimmed slice is `&s[start..end]`,
/// or `None` when a boundary byte is `>= 0x80` under default whitespace (could
/// be Unicode whitespace such as U+00A0, U+2000..=U+200A, or U+3000) or when
/// `characters` contains non-ASCII bytes and the caller must fall back to
/// [`MbState::mb_trim_sides`].
///
/// Precondition: the caller has verified `s` is valid UTF-8 (or pure ASCII).
#[inline]
pub fn trim_range_valid_utf8_ascii(
    s: &[u8],
    characters: Option<&[u8]>,
    left: bool,
    right: bool,
) -> Option<(usize, usize)> {
    #[inline]
    fn is_default_ascii_ws(b: u8) -> bool {
        matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x00 | 0x0B | 0x0C)
    }
    let mut start = 0usize;
    let mut end = s.len();
    match characters {
        None => {
            if left {
                while start < end && is_default_ascii_ws(s[start]) {
                    start += 1;
                }
                if start < end && s[start] >= 0x80 {
                    return None;
                }
            }
            if right {
                while end > start && is_default_ascii_ws(s[end - 1]) {
                    end -= 1;
                }
                if end > start && s[end - 1] >= 0x80 {
                    return None;
                }
            }
            Some((start, end))
        }
        Some(what) => {
            if !what.is_ascii() {
                return None;
            }
            if what.is_empty() {
                return Some((0, end));
            }
            let mut mask = 0u128;
            for &b in what {
                mask |= 1u128 << b;
            }
            if left {
                while start < end && s[start] < 0x80 && (mask & (1u128 << s[start])) != 0 {
                    start += 1;
                }
            }
            if right {
                while end > start && s[end - 1] < 0x80 && (mask & (1u128 << s[end - 1])) != 0 {
                    end -= 1;
                }
            }
            Some((start, end))
        }
    }
}

impl MbState {
    fn substr(&self, s: &[u8], from: usize, len: usize, enc: &'static Encoding) -> Vec<u8> {
        get_substr(
            s,
            from,
            len,
            enc,
            self.illegal_substchar(),
            self.illegal_mode(),
        )
    }

    /// `mb_strlen($string, $encoding)`.
    pub fn mb_strlen(&mut self, s: &[u8], encoding: Option<&[u8]>) -> MbResult<i64> {
        let enc = self.get_encoding(encoding, 2, "encoding")?;
        Ok(to_i64(get_strlen(s, enc)))
    }

    fn strpos_common(
        &mut self,
        haystack: &[u8],
        needle: &[u8],
        offset: i64,
        encoding: Option<&[u8]>,
        f: impl FnOnce(&'static Encoding) -> Result<usize, StrposError>,
    ) -> MbResult<Option<i64>> {
        let _ = (haystack, needle, offset);
        let enc = self.get_encoding(encoding, 4, "encoding")?;
        match f(enc) {
            Ok(n) => Ok(Some(to_i64(n))),
            Err(StrposError::NotFound) => Ok(None),
            Err(StrposError::Offset) => Err(offset_error()),
        }
    }

    /// `mb_strpos`; `Ok(None)` is `false`.
    pub fn mb_strpos(
        &mut self,
        haystack: &[u8],
        needle: &[u8],
        offset: i64,
        encoding: Option<&[u8]>,
    ) -> MbResult<Option<i64>> {
        self.strpos_common(haystack, needle, offset, encoding, |e| {
            find_strpos(haystack, needle, e, offset, false)
        })
    }

    /// `mb_strrpos`.
    pub fn mb_strrpos(
        &mut self,
        haystack: &[u8],
        needle: &[u8],
        offset: i64,
        encoding: Option<&[u8]>,
    ) -> MbResult<Option<i64>> {
        self.strpos_common(haystack, needle, offset, encoding, |e| {
            find_strpos(haystack, needle, e, offset, true)
        })
    }

    /// `mb_stripos`.
    pub fn mb_stripos(
        &mut self,
        haystack: &[u8],
        needle: &[u8],
        offset: i64,
        encoding: Option<&[u8]>,
    ) -> MbResult<Option<i64>> {
        self.strpos_common(haystack, needle, offset, encoding, |e| {
            stripos(false, haystack, needle, offset, e)
        })
    }

    /// `mb_strripos`.
    pub fn mb_strripos(
        &mut self,
        haystack: &[u8],
        needle: &[u8],
        offset: i64,
        encoding: Option<&[u8]>,
    ) -> MbResult<Option<i64>> {
        self.strpos_common(haystack, needle, offset, encoding, |e| {
            stripos(true, haystack, needle, offset, e)
        })
    }

    /// `mb_strstr` / `mb_strrchr` / `mb_stristr` / `mb_strrichr`;
    /// `Ok(None)` is `false`.
    pub fn mb_strstr_variant(
        &mut self,
        variant: StrstrVariant,
        haystack: &[u8],
        needle: &[u8],
        before_needle: bool,
        encoding: Option<&[u8]>,
    ) -> MbResult<Option<Vec<u8>>> {
        let enc = self.get_encoding(encoding, 4, "encoding")?;
        let reverse = matches!(variant, StrstrVariant::Strrchr | StrstrVariant::Strrichr);
        let n = if matches!(variant, StrstrVariant::Stristr | StrstrVariant::Strrichr) {
            stripos(reverse, haystack, needle, 0, enc)
        } else {
            find_strpos(haystack, needle, enc, 0, reverse)
        };
        Ok(n.ok().map(|n| {
            if before_needle {
                self.substr(haystack, 0, n, enc)
            } else {
                self.substr(haystack, n, SUBSTR_UNTIL_END, enc)
            }
        }))
    }

    /// `mb_substr_count`.
    pub fn mb_substr_count(
        &mut self,
        haystack: &[u8],
        needle: &[u8],
        encoding: Option<&[u8]>,
    ) -> MbResult<i64> {
        if needle.is_empty() {
            return Err(MbError::must_not_be_empty(2, "needle"));
        }
        let enc = self.get_encoding(encoding, 3, "encoding")?;
        if enc.is_utf8()
            && (haystack.is_ascii() || std::str::from_utf8(haystack).is_ok())
            && (needle.is_ascii() || std::str::from_utf8(needle).is_ok())
        {
            let count = if haystack.len() < needle.len() {
                0
            } else {
                count_matches_valid_utf8(haystack, needle)
            };
            return Ok(to_i64(count));
        }
        let u8 = encoding::utf8();
        let h = fast_convert(haystack, enc, u8, 0, ErrorMode::BadUtf8).0;
        let n = fast_convert(needle, enc, u8, 0, ErrorMode::BadUtf8).0;
        if !is_utf8_family(enc) && n.is_empty() {
            return Err(MbError::must_not_be_empty(2, "needle"));
        }
        if h.len() < n.len() {
            return Ok(0);
        }
        let mut count = 0;
        let mut p = 0;
        while let Some(i) = memnstr(&h[p..], &n) {
            p += i + n.len();
            count += 1;
            if n.is_empty() {
                // zend_memnstr with an empty needle never advances; PHP
                // cannot reach this (needle is non-empty), guard anyway.
                break;
            }
        }
        Ok(count)
    }

    /// `mb_substr($string, $start, $length, $encoding)`.
    pub fn mb_substr(
        &mut self,
        s: &[u8],
        from: i64,
        len: Option<i64>,
        encoding: Option<&[u8]>,
    ) -> MbResult<Vec<u8>> {
        // (The message only on the error: formatted for every call, it was
        // a fifth of a short `mb_substr()`.)
        let range = || format!("must be between {} and {}", i64::MIN + 1, i64::MAX);
        if from == i64::MIN {
            return Err(MbError::arg_value(2, "start", range()));
        }
        if len == Some(i64::MIN) {
            return Err(MbError::arg_value(3, "length", range()));
        }
        let enc = self.get_encoding(encoding, 4, "encoding")?;
        let mblen = if from < 0 || len.is_some_and(|l| l < 0) {
            get_strlen(s, enc)
        } else {
            0
        };
        let real_from = if from >= 0 {
            usize_from_i64(from)
        } else if from.unsigned_abs() < mblen as u64 {
            mblen - usize::try_from(from.unsigned_abs()).unwrap_or(0)
        } else {
            0
        };
        let real_len = match len {
            None => SUBSTR_UNTIL_END,
            Some(l) if l >= 0 => usize_from_i64(l),
            Some(l) => {
                if real_from < mblen && u128::from(l.unsigned_abs()) < (mblen - real_from) as u128 {
                    (mblen - real_from) - usize::try_from(l.unsigned_abs()).unwrap_or(0)
                } else {
                    0
                }
            }
        };
        Ok(self.substr(s, real_from, real_len, enc))
    }

    /// `mb_str_split`.
    pub fn mb_str_split(
        &mut self,
        s: &[u8],
        split_len: i64,
        encoding: Option<&[u8]>,
    ) -> MbResult<Vec<Vec<u8>>> {
        if split_len <= 0 {
            return Err(MbError::arg_value(2, "length", "must be greater than 0"));
        } else if split_len > i64::from(u32::MAX / 4) {
            return Err(MbError::arg_value(2, "length", "is too large"));
        }
        let mut split_len = usize_from_i64(split_len);
        if split_len > s.len() {
            split_len = s.len();
        }
        let enc = self.get_encoding(encoding, 3, "encoding")?;
        let mut out = Vec::new();
        if s.is_empty() {
            return Ok(out);
        }
        if let Some(w) = enc.fixed_width() {
            let chunk = w * split_len;
            out.extend(s.chunks(chunk).map(<[u8]>::to_vec));
        } else if let Some(tab) = enc.mblen_table {
            let mut p = 0;
            while p < s.len() {
                let start = p;
                let mut count = 0;
                while count < split_len && p < s.len() {
                    p += usize::from(tab[usize::from(s[p])]);
                    count += 1;
                }
                p = p.min(s.len());
                out.push(s[start..p].to_vec());
            }
        } else {
            let sub = self.illegal_substchar();
            let mode = self.illegal_mode();
            let mut wchar_buf = [0u32; 128];
            let mut state = 0;
            let mut rest = s;
            let mut char_count = 0usize;
            let mut buf = ConvertBuf::new(0, sub, mode);
            while !rest.is_empty() {
                let out_len = (enc.to_wchar)(&mut rest, &mut wchar_buf, &mut state);
                let mut i = 0;
                if char_count > 0 {
                    if out_len >= split_len - char_count {
                        (enc.from_wchar)(&wchar_buf[..split_len - char_count], &mut buf, true);
                        i += split_len - char_count;
                        char_count = 0;
                        out.push(std::mem::take(&mut buf.out));
                    } else {
                        (enc.from_wchar)(&wchar_buf[..out_len], &mut buf, rest.is_empty());
                        char_count += out_len;
                        continue;
                    }
                }
                while i < out_len {
                    buf = ConvertBuf::new(split_len, sub, mode);
                    if out_len - i >= split_len {
                        (enc.from_wchar)(&wchar_buf[i..i + split_len], &mut buf, true);
                        i += split_len;
                        out.push(std::mem::take(&mut buf.out));
                    } else {
                        (enc.from_wchar)(&wchar_buf[i..out_len], &mut buf, rest.is_empty());
                        char_count = out_len - i;
                        break;
                    }
                }
            }
            if char_count > 0 {
                out.push(buf.out);
            }
        }
        Ok(out)
    }

    /// `mb_strwidth`.
    pub fn mb_strwidth(&mut self, s: &[u8], encoding: Option<&[u8]>) -> MbResult<i64> {
        let enc = self.get_encoding(encoding, 2, "encoding")?;
        Ok(to_i64(get_strwidth(s, enc)))
    }

    /// `mb_strimwidth`. The result borrows `s` or `trim_marker` where C
    /// returns that argument itself (`zend_string_copy`): `s` when it fits
    /// the width from its start, the marker when it alone is too wide.
    pub fn mb_strimwidth<'a>(
        &mut self,
        s: &'a [u8],
        from: i64,
        width: i64,
        trim_marker: &'a [u8],
        encoding: Option<&[u8]>,
    ) -> MbResult<Cow<'a, [u8]>> {
        let enc = self.get_encoding(encoding, 5, "encoding")?;
        let mut from = from;
        if from != 0 {
            let str_len = to_i64(get_strlen(s, enc));
            if from < 0 {
                from += str_len;
            }
            if from < 0 || from > str_len {
                return Err(MbError::arg_value(2, "start", "is out of range"));
            }
        }
        let mut width = width;
        if width < 0 {
            self.deprecated("passing a negative integer to argument #3 ($width) is deprecated");
            width += to_i64(get_strwidth(s, enc));
            if from > 0 {
                let trimmed = self.substr(s, 0, usize_from_i64(from), enc);
                width -= to_i64(get_strwidth(&trimmed, enc));
            }
            if width < 0 {
                return Err(MbError::arg_value(3, "width", "is out of range"));
            }
        }
        Ok(self.trim_string(
            s,
            trim_marker,
            enc,
            usize_from_i64(from),
            usize_from_i64(width),
        ))
    }

    /// `mb_trim_string`.
    fn trim_string<'a>(
        &self,
        input: &'a [u8],
        marker: &'a [u8],
        enc: &'static Encoding,
        from: usize,
        width: usize,
    ) -> Cow<'a, [u8]> {
        let mut wchar_buf = [0u32; 128];
        let mut rest = input;
        let mut state = 0;
        let mut remaining_width = width;
        let mut to_skip = from;
        let mut first_call = true;
        let mut input_err = false;
        let mut width = width;

        // Phase 1: does the string fit?
        let mut overflow: Option<(bool, usize)> = None;
        'outer: while !rest.is_empty() {
            let out_len = (enc.to_wchar)(&mut rest, &mut wchar_buf, &mut state);
            if out_len <= to_skip {
                to_skip -= out_len;
            } else {
                for &w in &wchar_buf[to_skip..out_len] {
                    let cw = unicode::character_width(w);
                    input_err |= w == BAD_INPUT;
                    if remaining_width < cw {
                        overflow = Some((first_call, out_len));
                        break 'outer;
                    }
                    remaining_width -= cw;
                }
                to_skip = 0;
            }
            first_call = false;
        }

        let Some((reuse, first_out_len)) = overflow else {
            if !input_err {
                if from == 0 {
                    return Cow::Borrowed(input);
                }
                return Cow::Owned(self.substr(input, from, SUBSTR_UNTIL_END, enc));
            }
            return Cow::Owned(get_substr_slow(
                input,
                from,
                SUBSTR_UNTIL_END,
                enc,
                self.illegal_substchar(),
                self.illegal_mode(),
            ));
        };

        let marker_width = get_strwidth(marker, enc);
        if width <= marker_width {
            return Cow::Borrowed(marker);
        }
        width -= marker_width;
        let mut buf = ConvertBuf::new(width, self.illegal_substchar(), self.illegal_mode());
        let mut from = from;
        let mut out_len;
        if reuse {
            out_len = first_out_len;
        } else {
            rest = input;
            state = 0;
            out_len = (enc.to_wchar)(&mut rest, &mut wchar_buf, &mut state);
        }
        loop {
            if out_len <= from {
                from -= out_len;
            } else {
                let mut done = false;
                for i in from..out_len {
                    let cw = unicode::character_width(wchar_buf[i]);
                    if width < cw {
                        (enc.from_wchar)(&wchar_buf[from..i], &mut buf, true);
                        done = true;
                        break;
                    }
                    width -= cw;
                }
                if done {
                    break;
                }
                (enc.from_wchar)(&wchar_buf[from..out_len], &mut buf, false);
                from = 0;
            }
            if rest.is_empty() {
                // Unreachable in PHP (asserted); finish defensively.
                (enc.from_wchar)(&[], &mut buf, true);
                break;
            }
            out_len = (enc.to_wchar)(&mut rest, &mut wchar_buf, &mut state);
        }
        buf.out.extend_from_slice(marker);
        Cow::Owned(buf.out)
    }

    /// `mb_convert_case($string, $mode, $encoding)`.
    pub fn mb_convert_case(
        &mut self,
        s: &[u8],
        mode: i64,
        encoding: Option<&[u8]>,
    ) -> MbResult<Vec<u8>> {
        let enc = self.get_encoding(encoding, 3, "encoding")?;
        let Some(mode) = CaseMode::from_i64(mode) else {
            return Err(MbError::arg_value(
                2,
                "mode",
                "must be one of the MB_CASE_* constants",
            ));
        };
        Ok(self.convert_case(mode, s, enc))
    }

    fn convert_case(&self, mode: CaseMode, s: &[u8], enc: &'static Encoding) -> Vec<u8> {
        unicode::convert_case(
            mode,
            s,
            enc,
            enc,
            self.illegal_mode(),
            self.illegal_substchar(),
        )
    }

    /// `mb_strtoupper`.
    pub fn mb_strtoupper(&mut self, s: &[u8], encoding: Option<&[u8]>) -> MbResult<Vec<u8>> {
        let enc = self.get_encoding(encoding, 2, "encoding")?;
        Ok(self.convert_case(CaseMode::Upper, s, enc))
    }

    /// `mb_strtolower`.
    pub fn mb_strtolower(&mut self, s: &[u8], encoding: Option<&[u8]>) -> MbResult<Vec<u8>> {
        let enc = self.get_encoding(encoding, 2, "encoding")?;
        Ok(self.convert_case(CaseMode::Lower, s, enc))
    }

    /// `php_mb_ulcfirst`: `s` itself (`zend_string_copy`) when its first
    /// character is unchanged.
    fn ulcfirst<'a>(
        &mut self,
        s: &'a [u8],
        encoding: Option<&[u8]>,
        mode: CaseMode,
    ) -> MbResult<Cow<'a, [u8]>> {
        let enc = self.get_encoding(encoding, 2, "encoding")?;
        let first = self.substr(s, 0, 1, enc);
        let head = self.convert_case(mode, &first, enc);
        if first == head {
            return Ok(Cow::Borrowed(s));
        }
        let mut out = head;
        out.extend(self.substr(s, 1, SUBSTR_UNTIL_END, enc));
        Ok(Cow::Owned(out))
    }

    /// `mb_ucfirst` (PHP 8.4).
    pub fn mb_ucfirst<'a>(
        &mut self,
        s: &'a [u8],
        encoding: Option<&[u8]>,
    ) -> MbResult<Cow<'a, [u8]>> {
        self.ulcfirst(s, encoding, CaseMode::Title)
    }

    /// `mb_lcfirst` (PHP 8.4).
    pub fn mb_lcfirst<'a>(
        &mut self,
        s: &'a [u8],
        encoding: Option<&[u8]>,
    ) -> MbResult<Cow<'a, [u8]>> {
        self.ulcfirst(s, encoding, CaseMode::Lower)
    }

    /// `mb_trim` / `mb_ltrim` / `mb_rtrim` (PHP 8.4): `left`/`right` select
    /// the sides; `characters` is `None` for the default whitespace set.
    /// Nothing trimmed gives `s` itself (`zend_string_copy`).
    pub fn mb_trim_sides<'a>(
        &mut self,
        s: &'a [u8],
        characters: Option<&[u8]>,
        encoding: Option<&[u8]>,
        left: bool,
        right: bool,
    ) -> MbResult<Cow<'a, [u8]>> {
        const DEFAULT: [u32; 27] = [
            0x20, 0x0C, 0x0A, 0x0D, 0x09, 0x0B, 0x00, 0xA0, 0x1680, 0x2000, 0x2001, 0x2002, 0x2003,
            0x2004, 0x2005, 0x2006, 0x2007, 0x2008, 0x2009, 0x200A, 0x2028, 0x2029, 0x202F, 0x205F,
            0x3000, 0x85, 0x180E,
        ];
        let enc = self.get_encoding(encoding, 3, "encoding")?;
        if enc.is_utf8() && (s.is_ascii() || std::str::from_utf8(s).is_ok()) {
            if let Some((start, end)) = trim_range_valid_utf8_ascii(s, characters, left, right) {
                if end - start == s.len() {
                    return Ok(Cow::Borrowed(s));
                }
                return Ok(Cow::Owned(s[start..end].to_vec()));
            }
        }
        let set: Vec<u32> = match characters {
            None => DEFAULT.to_vec(),
            Some(what) => {
                let mut wchar_buf = [0u32; 128];
                let mut state = 0;
                let mut rest = what;
                let mut set = Vec::new();
                let mut first = true;
                while !rest.is_empty() {
                    let n = (enc.to_wchar)(&mut rest, &mut wchar_buf, &mut state);
                    if n <= 4 && first {
                        set = wchar_buf[..n].to_vec();
                        break;
                    }
                    first = false;
                    set.extend_from_slice(&wchar_buf[..n]);
                }
                if first && set.is_empty() && what.is_empty() {
                    return Ok(Cow::Borrowed(s));
                }
                set
            }
        };
        Ok(self.trim_each_wchar(s, &set, left, right, enc))
    }

    fn trim_each_wchar<'a>(
        &self,
        s: &'a [u8],
        set: &[u32],
        left: bool,
        right: bool,
        enc: &'static Encoding,
    ) -> Cow<'a, [u8]> {
        let mut wchar_buf = [0u32; 128];
        let mut state = 0;
        let mut rest = s;
        let (mut l, mut r, mut total) = (0usize, 0usize, 0usize);
        let mut ltrim = left;
        while !rest.is_empty() {
            let n = (enc.to_wchar)(&mut rest, &mut wchar_buf, &mut state);
            total += n;
            for &w in &wchar_buf[..n] {
                if set.contains(&w) {
                    if ltrim {
                        l += 1;
                    }
                    if right {
                        r += 1;
                    }
                } else {
                    ltrim = false;
                    if right {
                        r = 0;
                    }
                }
            }
        }
        if l == 0 && r == 0 {
            return Cow::Borrowed(s);
        }
        Cow::Owned(self.substr(s, l, total.saturating_sub(r + l), enc))
    }

    /// `mb_trim`.
    pub fn mb_trim<'a>(
        &mut self,
        s: &'a [u8],
        chars: Option<&[u8]>,
        encoding: Option<&[u8]>,
    ) -> MbResult<Cow<'a, [u8]>> {
        self.mb_trim_sides(s, chars, encoding, true, true)
    }

    /// `mb_ltrim`.
    pub fn mb_ltrim<'a>(
        &mut self,
        s: &'a [u8],
        chars: Option<&[u8]>,
        encoding: Option<&[u8]>,
    ) -> MbResult<Cow<'a, [u8]>> {
        self.mb_trim_sides(s, chars, encoding, true, false)
    }

    /// `mb_rtrim`.
    pub fn mb_rtrim<'a>(
        &mut self,
        s: &'a [u8],
        chars: Option<&[u8]>,
        encoding: Option<&[u8]>,
    ) -> MbResult<Cow<'a, [u8]>> {
        self.mb_trim_sides(s, chars, encoding, false, true)
    }

    /// `mb_str_pad` (PHP 8.3).
    pub fn mb_str_pad(
        &mut self,
        input: &[u8],
        length: i64,
        pad: &[u8],
        pad_type: i64,
        encoding: Option<&[u8]>,
    ) -> MbResult<Vec<u8>> {
        let enc = self.get_encoding(encoding, 5, "encoding")?;
        let input_length = get_strlen(input, enc);
        if length < 0 || usize_from_i64(length) <= input_length {
            return Ok(input.to_vec());
        }
        if pad.is_empty() {
            return Err(MbError::must_not_be_empty(3, "pad_string"));
        }
        if !(STR_PAD_LEFT..=STR_PAD_BOTH).contains(&pad_type) {
            return Err(MbError::arg_value(
                4,
                "pad_type",
                "must be STR_PAD_LEFT, STR_PAD_RIGHT, or STR_PAD_BOTH",
            ));
        }
        let pad_length = get_strlen(pad, enc);
        if pad_length == 0 {
            return Err(MbError::must_not_be_empty(3, "pad_string"));
        }
        let num = usize_from_i64(length) - input_length;
        let (left, right) = match pad_type {
            STR_PAD_RIGHT => (0, num),
            STR_PAD_LEFT => (num, 0),
            _ => (num / 2, num - num / 2),
        };
        let fill = |out: &mut Vec<u8>, copies: usize| {
            if pad.len() == 1 {
                out.resize(out.len() + copies, pad[0]);
            } else {
                for _ in 0..copies {
                    out.extend_from_slice(pad);
                }
            }
        };
        let left_rem_len = left % pad_length;
        let right_rem_len = right % pad_length;
        let left_rem = if left_rem_len > 0 {
            self.substr(pad, 0, left_rem_len, enc)
        } else {
            Vec::new()
        };
        let right_rem = if right_rem_len > 0 {
            self.substr(pad, 0, right_rem_len, enc)
        } else {
            Vec::new()
        };
        let total = (left / pad_length)
            .checked_mul(pad.len())
            .and_then(|a| (right / pad_length).checked_mul(pad.len()).map(|b| (a, b)))
            .and_then(|(a, b)| a.checked_add(b))
            .and_then(|t| t.checked_add(left_rem.len() + right_rem.len() + input.len()));
        let Some(total) = total.filter(|&t| t < isize::MAX as usize / 2) else {
            return Err(MbError::Error("String size overflow".into()));
        };
        let mut out = Vec::with_capacity(total);
        fill(&mut out, left / pad_length);
        out.extend_from_slice(&left_rem);
        out.extend_from_slice(input);
        fill(&mut out, right / pad_length);
        out.extend_from_slice(&right_rem);
        Ok(out)
    }

    /// `mb_ord`; `Ok(None)` is `false`.
    pub fn mb_ord(&mut self, s: &[u8], encoding: Option<&[u8]>) -> MbResult<Option<i64>> {
        if s.is_empty() {
            return Err(MbError::must_not_be_empty(1, "string"));
        }
        let enc = self.get_encoding(encoding, 2, "encoding")?;
        if is_unsupported_for_ord(enc) {
            return Err(MbError::Value(format!(
                "mb_ord() does not support the \"{}\" encoding",
                enc.name
            )));
        }
        let mut buf = [0u32; crate::convert::MIN_WCHAR_BUFSIZE];
        let mut state = 0;
        let mut rest = s;
        let n = (enc.to_wchar)(&mut rest, &mut buf, &mut state);
        if n == 0 || buf[0] == BAD_INPUT {
            return Ok(None);
        }
        Ok(Some(i64::from(buf[0])))
    }

    /// `mb_chr`; `Ok(None)` is `false`.
    pub fn mb_chr(&mut self, cp: i64, encoding: Option<&[u8]>) -> MbResult<Option<Vec<u8>>> {
        let enc = self.get_encoding(encoding, 2, "encoding")?;
        if is_unsupported_for_ord(enc) {
            return Err(MbError::Value(format!(
                "mb_chr() does not support the \"{}\" encoding",
                enc.name
            )));
        }
        if !(0..=0x10_FFFF).contains(&cp) {
            return Ok(None);
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let cp = cp as u32;
        if is_utf8_family(enc) {
            if (0xD800..0xE000).contains(&cp) {
                return Ok(None);
            }
            let mut out = Vec::new();
            crate::codecs::utf8::push_utf8(&mut out, cp);
            return Ok(Some(out));
        }
        let ucs4 = encoding::get(EncodingNo::Ucs4be);
        let (out, errors) = fast_convert(
            &cp.to_be_bytes(),
            ucs4,
            enc,
            self.illegal_substchar(),
            self.illegal_mode(),
        );
        if errors != 0 {
            return Ok(None);
        }
        Ok(Some(out))
    }

    /// `mb_scrub`.
    pub fn mb_scrub(&mut self, s: &[u8], encoding: Option<&[u8]>) -> MbResult<Vec<u8>> {
        let enc = self.get_encoding(encoding, 2, "encoding")?;
        Ok(self.convert_ex(s, enc, enc))
    }

    /// `php_mb_convert_encoding_ex`: convert with the current substitution
    /// settings, counting errors into `illegalchars`.
    pub fn convert_ex(
        &mut self,
        s: &[u8],
        to: &'static Encoding,
        from: &'static Encoding,
    ) -> Vec<u8> {
        let (out, errors) =
            fast_convert(s, from, to, self.illegal_substchar(), self.illegal_mode());
        self.illegalchars += u64::from(errors);
        out
    }

    /// `mb_strcut`.
    pub fn mb_strcut(
        &mut self,
        s: &[u8],
        from: i64,
        len: Option<i64>,
        encoding: Option<&[u8]>,
    ) -> MbResult<Vec<u8>> {
        let enc = self.get_encoding(encoding, 4, "encoding")?;
        let slen = to_i64(s.len());
        let mut len = len.unwrap_or(slen);
        let mut from = from;
        if from < 0 {
            from = (slen + from).max(0);
        }
        if len < 0 {
            len = ((slen - from) + len).max(0);
        }
        if from > slen || len == 0 {
            return Ok(Vec::new());
        }
        let from = usize_from_i64(from);
        let len = usize_from_i64(len);
        Ok(crate::strcut::strcut(s, from, len, enc))
    }

    /// `mb_check_encoding($value)` for a string value (arrays are walked by
    /// the VM, calling this for each key and string value).
    pub fn mb_check_encoding(&mut self, s: &[u8], encoding: Option<&[u8]>) -> MbResult<bool> {
        let enc = self.get_encoding(encoding, 2, "encoding")?;
        Ok(check_str_encoding(s, enc))
    }

    /// `mb_check_encoding()` with no value: deprecated, reports whether any
    /// conversion errors happened so far.
    pub fn mb_check_encoding_noarg(&mut self, encoding: Option<&[u8]>) -> MbResult<bool> {
        self.get_encoding(encoding, 2, "encoding")?;
        self.deprecated("Calling mb_check_encoding() without argument is deprecated");
        Ok(self.illegalchars == 0)
    }

    /// `mb_convert_kana`.
    pub fn mb_convert_kana(
        &mut self,
        s: &[u8],
        mode: Option<&[u8]>,
        encoding: Option<&[u8]>,
    ) -> MbResult<Vec<u8>> {
        let opt = crate::codecs::cjk::kana::kana_mode_from_option(mode)?;
        let enc = self.get_encoding(encoding, 3, "encoding")?;
        Ok(crate::codecs::cjk::kana::jp_kana_convert(
            s,
            enc,
            opt,
            self.illegal_substchar(),
            self.illegal_mode(),
        ))
    }
}

/// `php_mb_check_encoding` / `mb_check_str_encoding`.
pub fn check_str_encoding(s: &[u8], enc: &'static Encoding) -> bool {
    if enc.is_utf8() {
        return std::str::from_utf8(s).is_ok();
    }
    if let Some(check) = enc.check {
        return check(s);
    }
    let mut buf = [0u32; 128];
    let mut state = 0;
    let mut rest = s;
    let n = (enc.to_wchar)(&mut rest, &mut buf[..8], &mut state);
    if buf[..n].contains(&BAD_INPUT) {
        return false;
    }
    while !rest.is_empty() {
        let n = (enc.to_wchar)(&mut rest, &mut buf, &mut state);
        if buf[..n].contains(&BAD_INPUT) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod substr_tests {
    use super::{get_substr, get_substr_slow};
    use crate::encoding::utf8;

    /// Valid UTF-8 sliced on codepoint boundaries is what decoding it gives
    /// (`mb_get_substr`'s valid-UTF-8 case), for every start and length
    /// over strings of one- to four-byte codepoints.
    #[test]
    fn valid_utf8_slices_match_the_decoding_path() {
        let mode = crate::state::MbState::default().illegal_mode();
        for s in [
            "",
            "a",
            "hello",
            "héllo wörld",
            "日本語テキスト",
            "a\u{1F600}b\u{1F601}c",
        ] {
            let b = s.as_bytes();
            for from in 0..=b.len() + 1 {
                for len in [0, 1, 2, 3, 7, usize::MAX] {
                    assert_eq!(
                        get_substr(b, from, len, utf8(), 0x3F, mode),
                        get_substr_slow(b, from, len, utf8(), 0x3F, mode),
                        "{s:?} {from} {len}"
                    );
                }
            }
        }
    }

    /// The range fast path selects what `mb_substr` returns.
    #[test]
    fn substr_range_matches_mb_substr() {
        use super::substr_range_valid_utf8;
        let mut st = crate::state::MbState::default();
        for s in ["", "hello", "aé€\u{1D11E}z", "日本語"] {
            let b = s.as_bytes();
            for from in [-9, -3, -2, -1, 0, 1, 2, 3, 4, 10] {
                for len in [
                    None,
                    Some(-10),
                    Some(-1),
                    Some(0),
                    Some(1),
                    Some(2),
                    Some(99),
                ] {
                    let (lo, hi) = substr_range_valid_utf8(b, b.is_ascii(), from, len);
                    assert_eq!(
                        &b[lo..hi],
                        st.mb_substr(b, from, len, None).unwrap().as_slice(),
                        "{s:?} {from} {len:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn strimwidth_ascii_and_search_helpers() {
        use super::{
            count_matches_valid_utf8, find_byte_offset_valid_utf8, first_codepoint_utf8,
            strimwidth_ascii, TrimWidth,
        };
        assert_eq!(
            strimwidth_ascii(11, 3, 0, 8),
            Some(TrimWidth::SliceMarker(0, 5))
        );
        assert_eq!(
            strimwidth_ascii(11, 3, 3, 5),
            Some(TrimWidth::SliceMarker(3, 5))
        );
        assert_eq!(strimwidth_ascii(5, 3, 1, 2), Some(TrimWidth::Marker));
        assert_eq!(strimwidth_ascii(5, 0, -2, 2), Some(TrimWidth::Slice(3, 5)));
        assert_eq!(strimwidth_ascii(5, 0, 6, 2), None);
        assert_eq!(strimwidth_ascii(5, 0, 0, -1), None);
        assert_eq!(find_byte_offset_valid_utf8(b"a/b/c", b"/", true), Some(3));
        assert_eq!(find_byte_offset_valid_utf8(b"a/b/c", b"/", false), Some(1));
        assert_eq!(find_byte_offset_valid_utf8(b"a", b"ab", false), None);
        assert_eq!(count_matches_valid_utf8(b"aaaa", b"aa"), 2);
        assert_eq!(
            count_matches_valid_utf8("héhé".as_bytes(), "é".as_bytes()),
            2
        );
        assert_eq!(first_codepoint_utf8("€x".as_bytes()), Some(8364));
        assert_eq!(first_codepoint_utf8("\u{1D11E}".as_bytes()), Some(119_070));
        assert_eq!(first_codepoint_utf8(b"\xE2\x82"), None);
        assert_eq!(first_codepoint_utf8(b""), None);
    }

    #[test]
    fn fast_strlen_utf8_matches_scalar_across_lengths_and_utf8() {
        use super::{count_utf8_cont_swar, fast_strlen_utf8};

        let scalar = |b: &[u8]| b.iter().filter(|&&c| !(0x80..0xC0).contains(&c)).count();
        let swar = |b: &[u8]| b.len() - count_utf8_cont_swar(b);

        // Exhaustive lengths 0..=256 plus SSE2 255-chunk (4,080 B) and SWAR 31-chunk (248 B) boundaries.
        let lengths: Vec<usize> = (0..=256)
            .chain([300, 511, 512, 513, 4079, 4080, 4081, 4096, 5000])
            .collect();

        let unit = "aé€\u{1F600}".as_bytes(); // 1 + 2 + 3 + 4 = 10 bytes, 4 chars
        for &len in &lengths {
            // Pure ASCII
            let ascii = vec![b'x'; len];
            assert_eq!(fast_strlen_utf8(&ascii), len, "ascii len={len}");
            assert_eq!(swar(&ascii), len, "ascii swar len={len}");

            // All continuation bytes (worst case for accumulator saturation)
            let cont = vec![0x80u8; len];
            assert_eq!(fast_strlen_utf8(&cont), 0, "cont len={len}");
            assert_eq!(swar(&cont), 0, "cont swar len={len}");

            // All 256 byte values cycling
            let all: Vec<u8> = (0..len)
                .map(|i| u8::try_from(i & 0xFF).unwrap_or(0))
                .collect();
            let want = scalar(&all);
            assert_eq!(fast_strlen_utf8(&all), want, "cycling len={len}");
            assert_eq!(swar(&all), want, "cycling swar len={len}");

            // Mixed valid 1/2/3/4-byte UTF-8
            let mut mixed = Vec::with_capacity(len);
            while mixed.len() < len {
                mixed.extend_from_slice(unit);
            }
            mixed.truncate(len);
            let want_mixed = scalar(&mixed);
            assert_eq!(fast_strlen_utf8(&mixed), want_mixed, "mixed len={len}");
            assert_eq!(swar(&mixed), want_mixed, "mixed swar len={len}");
        }
    }

    #[test]
    fn ascii_stripos_and_strripos_match_php_oracle() {
        use super::{find_stripos_ascii, find_strpos_utf8, stripos, StrposError};
        use crate::convert::ErrorMode;
        use crate::unicode::{convert_case, CaseMode};

        // Expected values verified against `/usr/bin/php8.5 -d memory_limit=1G`.
        let cases: &[(&[u8], &[u8], i64, Option<usize>, Option<usize>)] = &[
            (b"Hello World HELLO", b"hello", 0, Some(0), Some(12)),
            (b"Hello World HELLO", b"hello", 1, Some(12), Some(12)),
            (b"Hello World HELLO", b"hello", 12, Some(12), Some(12)),
            (b"Hello World HELLO", b"hello", 13, None, None),
            (b"Hello World HELLO", b"hello", 17, None, None),
            (b"Hello World HELLO", b"hello", -5, Some(12), Some(12)),
            (b"Hello World HELLO", b"hello", -6, Some(12), Some(0)),
            (b"Hello World HELLO", b"hello", -17, Some(0), Some(0)),
            (b"Hello World HELLO", b"", 0, Some(0), Some(17)),
            (b"Hello World HELLO", b"", 5, Some(5), Some(17)),
            (b"Hello World HELLO", b"", 17, Some(17), Some(17)),
            (b"Hello World HELLO", b"", -1, Some(16), Some(16)),
            (b"Hello World HELLO", b"", -17, Some(0), Some(0)),
            (b"abcABCabc", b"a", -1, None, Some(6)),
            (b"abcABCabc", b"a", -3, Some(6), Some(6)),
            (b"abcABCabc", b"a", -4, Some(6), Some(3)),
            (b"abcABCabc", b"BC", -2, Some(7), Some(7)),
            (b"abcABCabc", b"BC", -3, Some(7), Some(4)),
            (b"abcABCabc", b"BC", -4, Some(7), Some(4)),
            (b"abcABCabc", b"BC", -7, Some(4), Some(1)),
            (b"abcABCabc", b"BC", -8, Some(1), Some(1)),
            (b"abcABCabc", b"BC", -9, Some(1), None),
            (b"", b"", 0, Some(0), Some(0)),
            (b"", b"a", 0, None, None),
            (b"ab", b"abc", 0, None, None),
            (b"ab", b"abc", -2, None, None),
            // Non-letter single-byte & multi-byte (case-equal bytes) across 8B chunk boundary
            (b"0123456789-AbCdEf", b"-aBc", 0, Some(10), Some(10)),
            (b"0123456789-AbCdEf", b"9", 0, Some(9), Some(9)),
        ];

        for &(h, n, off, want_fwd, want_rev) in cases {
            let expected_fwd = want_fwd.ok_or(StrposError::NotFound);
            let expected_rev = want_rev.ok_or(StrposError::NotFound);
            assert_eq!(
                find_stripos_ascii(h, n, off, false),
                expected_fwd,
                "fwd {h:?} {n:?} {off}"
            );
            assert_eq!(
                find_stripos_ascii(h, n, off, true),
                expected_rev,
                "rev {h:?} {n:?} {off}"
            );
            assert_eq!(stripos(false, h, n, off, utf8()), expected_fwd);
            assert_eq!(stripos(true, h, n, off, utf8()), expected_rev);

            // Cross-check against the folded UTF-8 path.
            let hf = convert_case(
                CaseMode::FoldSimple,
                h,
                utf8(),
                utf8(),
                ErrorMode::BadUtf8,
                0,
            );
            let nf = convert_case(
                CaseMode::FoldSimple,
                n,
                utf8(),
                utf8(),
                ErrorMode::BadUtf8,
                0,
            );
            assert_eq!(find_strpos_utf8(&hf, &nf, off, false), expected_fwd);
            assert_eq!(find_strpos_utf8(&hf, &nf, off, true), expected_rev);
        }

        // Out-of-range offsets (including i64::MIN / i64::MAX).
        for off in [18, -18, i64::MIN, i64::MAX] {
            assert_eq!(
                find_stripos_ascii(b"Hello World HELLO", b"hello", off, false),
                Err(StrposError::Offset),
                "fwd oob {off}"
            );
            assert_eq!(
                find_stripos_ascii(b"Hello World HELLO", b"hello", off, true),
                Err(StrposError::Offset),
                "rev oob {off}"
            );
        }
    }

    #[test]
    fn mb_trim_ascii_fast_path_and_non_ascii_bailout() {
        use super::trim_range_valid_utf8_ascii;
        use std::borrow::Cow;

        // Verify all 128 ASCII bytes against php8.5's exact 7-byte default set:
        // 0x00 (NUL), 0x09 (\t), 0x0A (\n), 0x0B (\v), 0x0C (\f), 0x0D (\r), 0x20 (' ').
        let mut trimmed_bytes = Vec::new();
        for b in 0u8..128 {
            let input = [b, b'x', b];
            let (s, e) = trim_range_valid_utf8_ascii(&input, None, true, true).unwrap();
            if &input[s..e] == b"x" {
                trimmed_bytes.push(b);
            } else {
                assert_eq!((s, e), (0, 3), "unexpected partial trim for byte 0x{b:02X}");
            }
        }
        assert_eq!(
            trimmed_bytes,
            vec![0x00, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x20]
        );

        // NUL and form-feed trimming, all-whitespace, and unchanged strings.
        assert_eq!(
            trim_range_valid_utf8_ascii(b"\0\x0C\t hello \r\n\x0B\0", None, true, true),
            Some((4, 9))
        );
        assert_eq!(
            trim_range_valid_utf8_ascii(b"\0\t\n\x0B\x0C\r ", None, true, true),
            Some((7, 7))
        );
        assert_eq!(
            trim_range_valid_utf8_ascii(b"", None, true, true),
            Some((0, 0))
        );
        assert_eq!(
            trim_range_valid_utf8_ascii(b"hello", None, true, true),
            Some((0, 5))
        );

        // Valid UTF-8 with non-ASCII in middle and ASCII boundaries succeeds without bailout.
        let mid = "  café!  ".as_bytes();
        let (s, e) = trim_range_valid_utf8_ascii(mid, None, true, true).unwrap();
        assert_eq!(&mid[s..e], "café!".as_bytes());

        // Custom ASCII characters treat `.` literally (no `a..z` range) and stop safely at UTF-8.
        let custom = "a.b.café.b.a".as_bytes();
        let (s, e) = trim_range_valid_utf8_ascii(custom, Some(b"a..z"), true, true).unwrap();
        assert_eq!(&custom[s..e], "b.café.b".as_bytes());
        assert_eq!(
            trim_range_valid_utf8_ascii(b"  hello  ", Some(b""), true, true),
            Some((0, 9))
        );

        // Non-ASCII boundary under default whitespace MUST bail out (`None`) so Unicode
        // whitespace (U+00A0, U+2000..=U+200A, U+3000, U+180E) is handled by `mb_trim_sides`.
        assert_eq!(
            trim_range_valid_utf8_ascii(" \u{00A0}hello ".as_bytes(), None, true, true),
            None
        );
        assert_eq!(
            trim_range_valid_utf8_ascii("hello\u{3000} ".as_bytes(), None, false, true),
            None
        );
        assert_eq!(
            trim_range_valid_utf8_ascii("  café".as_bytes(), None, true, false),
            Some((2, 7))
        );
        assert_eq!(
            trim_range_valid_utf8_ascii("  café".as_bytes(), None, false, true),
            None
        );
        assert_eq!(
            trim_range_valid_utf8_ascii(b"hello", Some("\u{00A0}".as_bytes()), true, true),
            None
        );

        // End-to-end `MbState::mb_trim` / `mb_ltrim` / `mb_rtrim` with Unicode whitespace.
        let mut st = crate::state::MbState::default();
        assert_eq!(
            st.mb_trim(" \u{00A0}\u{2003}hello\u{3000}\0".as_bytes(), None, None)
                .unwrap()
                .as_ref(),
            b"hello"
        );
        assert!(matches!(
            st.mb_trim(b"unchanged", None, None).unwrap(),
            Cow::Borrowed(s) if s == b"unchanged"
        ));
    }
}
