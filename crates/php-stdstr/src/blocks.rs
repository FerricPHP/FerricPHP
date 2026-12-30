// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Tests on sixteen bytes at once, their answers as a bit for each byte:
//! with SSE2 where there is x86-64 (every one has it), else a byte at a time.

/// Bit `i` is set where `block[i]` is one of the four bytes of `set`.
#[inline]
pub(crate) fn any_of4(block: &[u8; 16], set: [u8; 4]) -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{
            _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8,
        };
        // SAFETY: SSE2 is part of x86-64, and `block` has the 16 bytes the
        // unaligned load reads.
        unsafe {
            let b = _mm_loadu_si128(block.as_ptr().cast());
            let is = |c: u8| _mm_cmpeq_epi8(b, _mm_set1_epi8(c.cast_signed()));
            let m = _mm_or_si128(
                _mm_or_si128(is(set[0]), is(set[1])),
                _mm_or_si128(is(set[2]), is(set[3])),
            );
            _mm_movemask_epi8(m).cast_unsigned()
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        bits(|i| set.contains(&block[i]))
    }
}

/// Bit `i` is set where `a[i]` is `x` and `b[i]` is `y`.
#[inline]
pub(crate) fn both(a: &[u8; 16], x: u8, b: &[u8; 16], y: u8) -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{
            _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_set1_epi8,
        };
        // SAFETY: as in `any_of4`, for each of the two blocks.
        unsafe {
            let a = _mm_loadu_si128(a.as_ptr().cast());
            let b = _mm_loadu_si128(b.as_ptr().cast());
            let m = _mm_and_si128(
                _mm_cmpeq_epi8(a, _mm_set1_epi8(x.cast_signed())),
                _mm_cmpeq_epi8(b, _mm_set1_epi8(y.cast_signed())),
            );
            _mm_movemask_epi8(m).cast_unsigned()
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        bits(|i| a[i] == x && b[i] == y)
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn bits(f: impl Fn(usize) -> bool) -> u32 {
    (0..16).fold(0, |m, i| m | u32::from(f(i)) << i)
}

/// Stop on `'` (`ENT_HTML_QUOTE_SINGLE`).
pub(crate) const HTML_STOP_SQUOTE: u8 = 1;
/// Stop on `"` (`ENT_HTML_QUOTE_DOUBLE`).
pub(crate) const HTML_STOP_DQUOTE: u8 = 2;
/// Always stop on `&`, `<`, `>`.
const HTML_STOP_BASIC: u8 = 4;
/// Stop on any non-ASCII byte (`>= 0x80`).
pub(crate) const HTML_STOP_HIGH: u8 = 8;

/// Character class table for scalar HTML scanning (ref: `ext/standard/html.c`
/// `html_char_class`).
const HTML_CHAR_CLASS: [u8; 256] = {
    let mut t = [0u8; 256];
    t[0x27] = HTML_STOP_SQUOTE; // '\''
    t[0x22] = HTML_STOP_DQUOTE; // '"'
    t[0x26] = HTML_STOP_BASIC; // '&'
    t[0x3C] = HTML_STOP_BASIC; // '<'
    t[0x3E] = HTML_STOP_BASIC; // '>'
    let mut i = 0x80;
    while i < 256 {
        t[i] = HTML_STOP_HIGH;
        i += 1;
    }
    t
};

/// Offset of the first byte in `s` matching an active HTML special character
/// (`&`, `<`, `>`, `'` when `HTML_STOP_SQUOTE` is set, `"` when
/// `HTML_STOP_DQUOTE` is set) or any byte `>= 0x80` when `HTML_STOP_HIGH` is
/// set.
///
/// Scans 16 bytes per iteration with SSE2 on x86-64 (`len >= 16`), 8 bytes per
/// iteration with SWAR (`len >= 8`), and a 256-byte class table below 8 bytes.
#[inline]
pub(crate) fn find_html_special(s: &[u8], stop_flags: u8) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    {
        if s.len() >= 16 {
            return find_html_special_sse2(s, stop_flags);
        }
    }
    find_html_special_swar(s, stop_flags)
}

/// SSE2 16-byte scanner for [`find_html_special`] (`s.len() >= 16`).
///
/// Uses the bit-mask identities from `ext/standard/html.c` (`html_stop_mask`):
/// - `'<'` (`0x3C`) and `'>'` (`0x3E`) differ only in bit 1 (`b & !2 == '<'`);
/// - `'&'` (`0x26`) and `'\''` (`0x27`) differ only in bit 0 (`b & !1 == '&'`);
/// - `'"'` (`0x22`) is compared directly when `HTML_STOP_DQUOTE` is set;
/// - ORing `v` before `_mm_movemask_epi8` catches every byte `>= 0x80` when
///   `HTML_STOP_HIGH` is set, because `_mm_movemask_epi8` reads only bit 7.
#[cfg(target_arch = "x86_64")]
#[inline]
fn find_html_special_sse2(s: &[u8], stop_flags: u8) -> Option<usize> {
    use std::arch::x86_64::{
        __m128i, _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128,
        _mm_set1_epi8,
    };
    let len = s.len();
    debug_assert!(len >= 16);
    let ptr = s.as_ptr();
    let last = len - 16;
    let quote_single = stop_flags & HTML_STOP_SQUOTE != 0;
    let quote_double = stop_flags & HTML_STOP_DQUOTE != 0;
    let high_stops = stop_flags & HTML_STOP_HIGH != 0;

    let lt_mask = _mm_set1_epi8((!2u8).cast_signed());
    let lt = _mm_set1_epi8(b'<'.cast_signed());
    let apos_mask = _mm_set1_epi8((if quote_single { !1u8 } else { !0u8 }).cast_signed());
    let amp = _mm_set1_epi8(b'&'.cast_signed());
    let quot = _mm_set1_epi8((if quote_double { b'"' } else { b'&' }).cast_signed());

    let stop_mask = |v: __m128i| -> u32 {
        let m_lt = _mm_cmpeq_epi8(_mm_and_si128(v, lt_mask), lt);
        let m_amp = _mm_cmpeq_epi8(_mm_and_si128(v, apos_mask), amp);
        let m_quot = _mm_cmpeq_epi8(v, quot);
        let mut m = _mm_or_si128(_mm_or_si128(m_lt, m_amp), m_quot);
        if high_stops {
            m = _mm_or_si128(m, v);
        }
        _mm_movemask_epi8(m).cast_unsigned()
    };

    let mut pos = 0usize;
    while pos < last {
        // SAFETY: SSE2 is part of the baseline x86-64 ABI, and `pos < len - 16`
        // guarantees 16 readable bytes at `ptr.add(pos)`.
        #[allow(clippy::cast_ptr_alignment)]
        let v = unsafe { _mm_loadu_si128(ptr.add(pos).cast()) };
        let mask = stop_mask(v);
        if mask != 0 {
            return Some(pos + mask.trailing_zeros() as usize);
        }
        pos += 16;
    }
    // Overlapping final 16-byte block ending at `len`; bytes before `pos`
    // were already scanned cleanly.
    // SAFETY: SSE2 is part of the baseline x86-64 ABI, and `len >= 16`
    // guarantees 16 readable bytes at `ptr.add(last)`.
    #[allow(clippy::cast_ptr_alignment)]
    let v = unsafe { _mm_loadu_si128(ptr.add(last).cast()) };
    let mask = stop_mask(v) >> (pos - last);
    if mask != 0 {
        return Some(pos + mask.trailing_zeros() as usize);
    }
    None
}

/// Portable 8-byte SWAR scanner for [`find_html_special`], falling back to
/// [`find_html_special_scalar`] below 8 bytes.
#[inline]
pub(crate) fn find_html_special_swar(s: &[u8], stop_flags: u8) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    const LOW7: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    const LT_MASK: u64 = 0xfdfd_fdfd_fdfd_fdfd;
    const LT_PAT: u64 = LO * 0x3C; // '<'
    const AMP_PAT: u64 = LO * 0x26; // '&'

    let len = s.len();
    if len < 8 {
        return find_html_special_scalar(s, stop_flags);
    }
    let apos_mask: u64 = if stop_flags & HTML_STOP_SQUOTE != 0 {
        0xfefe_fefe_fefe_fefe
    } else {
        u64::MAX
    };
    let quot_pat: u64 = LO
        * u64::from(if stop_flags & HTML_STOP_DQUOTE != 0 {
            b'"'
        } else {
            b'&'
        });
    let high_stops = stop_flags & HTML_STOP_HIGH != 0;

    let word_mask = |w: u64| -> u64 {
        // Exact per-lane zero test with no cross-lane carry: bit 7 is 1 iff
        // the byte is 0x00.
        let is_zero = |x: u64| !(((x & LOW7) + LOW7) | x) & HI;
        let m_lt = is_zero((w & LT_MASK) ^ LT_PAT);
        let m_amp = is_zero((w & apos_mask) ^ AMP_PAT);
        let m_quot = is_zero(w ^ quot_pat);
        let mut m = m_lt | m_amp | m_quot;
        if high_stops {
            m |= w & HI;
        }
        m
    };

    let last = len - 8;
    let mut pos = 0usize;
    while pos < last {
        let Some(chunk) = s[pos..].first_chunk::<8>() else {
            break;
        };
        let m = word_mask(u64::from_le_bytes(*chunk));
        if m != 0 {
            return Some(pos + (m.trailing_zeros() / 8) as usize);
        }
        pos += 8;
    }
    if let Some(chunk) = s[last..].first_chunk::<8>() {
        let m = word_mask(u64::from_le_bytes(*chunk)) >> ((pos - last) * 8);
        if m != 0 {
            return Some(pos + (m.trailing_zeros() / 8) as usize);
        }
    }
    None
}

/// Scalar byte-by-byte scanner for [`find_html_special`].
#[inline]
pub(crate) fn find_html_special_scalar(s: &[u8], stop_flags: u8) -> Option<usize> {
    let stop = HTML_STOP_BASIC | stop_flags;
    for (i, &b) in s.iter().enumerate() {
        if HTML_CHAR_CLASS[usize::from(b)] & stop != 0 {
            return Some(i);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_are_the_matching_bytes() {
        let a: [u8; 16] = *b"a'b\"c\\d\0e'fghij'";
        let expect = (0..16).fold(0, |m, i| {
            m | u32::from(matches!(a[i], 0 | b'\'' | b'"' | b'\\')) << i
        });
        assert_eq!(any_of4(&a, [0, b'\'', b'"', b'\\']), expect);
        assert_eq!(any_of4(&[0xff; 16], [0xff, 1, 2, 3]), 0xffff);
        let b: [u8; 16] = *b"xxxyxxxxxyxxxxxy";
        assert_eq!(both(&a, b'\'', &b, b'y'), 1 << 9 | 1 << 15);
    }

    #[test]
    fn find_html_special_matches_scalar_all_lengths_and_bytes() {
        let flag_sets = [
            0,
            HTML_STOP_SQUOTE,
            HTML_STOP_DQUOTE,
            HTML_STOP_SQUOTE | HTML_STOP_DQUOTE,
            HTML_STOP_HIGH,
            HTML_STOP_SQUOTE | HTML_STOP_HIGH,
            HTML_STOP_DQUOTE | HTML_STOP_HIGH,
            HTML_STOP_SQUOTE | HTML_STOP_DQUOTE | HTML_STOP_HIGH,
        ];

        // Every byte value 0x00..=0xFF at multiple offsets inside a 40-byte
        // buffer proves zero false positives and zero false negatives.
        for &flags in &flag_sets {
            for b in 0u8..=255 {
                for pos in [0usize, 7, 8, 15, 16, 17, 31, 32, 39] {
                    let mut buf = [b'a'; 40];
                    buf[pos] = b;
                    let expect = find_html_special_scalar(&buf, flags);
                    assert_eq!(
                        find_html_special(&buf, flags),
                        expect,
                        "sse2 mismatch flags={flags} byte={b:#x} pos={pos}"
                    );
                    assert_eq!(
                        find_html_special_swar(&buf, flags),
                        expect,
                        "swar mismatch flags={flags} byte={b:#x} pos={pos}"
                    );
                }
            }
        }

        // Every length 0..=128 with hits at key positions and with no hits.
        let candidates = [b'&', b'<', b'>', b'\'', b'"', 0x80, 0xC3, 0xFF];
        for len in 0..=128 {
            let plain = vec![b'x'; len];
            for &flags in &flag_sets {
                assert_eq!(find_html_special(&plain, flags), None);
                assert_eq!(find_html_special_swar(&plain, flags), None);
                for &c in &candidates {
                    for at in [0, 1, 7, 8, 15, 16, len / 2, len.saturating_sub(1)] {
                        if at >= len {
                            continue;
                        }
                        let mut buf = vec![b'x'; len];
                        buf[at] = c;
                        let expect = find_html_special_scalar(&buf, flags);
                        assert_eq!(
                            find_html_special(&buf, flags),
                            expect,
                            "len={len} at={at} c={c:#x} flags={flags}"
                        );
                        assert_eq!(
                            find_html_special_swar(&buf, flags),
                            expect,
                            "swar len={len} at={at} c={c:#x} flags={flags}"
                        );
                    }
                }
            }
        }
    }
}
