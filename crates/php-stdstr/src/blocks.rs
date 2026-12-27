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

#[cfg(test)]
mod tests {
    #[test]
    fn bits_are_the_matching_bytes() {
        let a: [u8; 16] = *b"a'b\"c\\d\0e'fghij'";
        let expect = (0..16).fold(0, |m, i| {
            m | u32::from(matches!(a[i], 0 | b'\'' | b'"' | b'\\')) << i
        });
        assert_eq!(super::any_of4(&a, [0, b'\'', b'"', b'\\']), expect);
        assert_eq!(super::any_of4(&[0xff; 16], [0xff, 1, 2, 3]), 0xffff);
        let b: [u8; 16] = *b"xxxyxxxxxyxxxxxy";
        assert_eq!(super::both(&a, b'\'', &b, b'y'), 1 << 9 | 1 << 15);
    }
}
