// Derived from php-src ext/standard/base64.c. Similarity metric to original: 24%
//   Copyright © The PHP Group and Contributors. Author: Jim Winstead <jimw@php.net>, Xinchen Hui <laruence@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! MIME base64 — a port of `ext/standard/base64.c`.
//!
//! The AVX2 way follows the one php-src uses, published by W. Muła and
//! D. Lemire, "Faster Base64 Encoding and Decoding Using AVX2 Instructions"
//! (<https://arxiv.org/abs/1704.00605>): written from php-src's functions
//! (BSD-3-Clause, above) and the paper; no code of the authors' library.

use crate::sink::ByteSink;

const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const PAD: u8 = b'=';

/// The characters of every 12-bit value, the first in the low byte (two
/// output characters per lookup).
#[allow(clippy::cast_lossless)] // `u16::from` is not const
static PAIRS: [u16; 4096] = {
    let mut t = [0u16; 4096];
    let mut i = 0;
    while i < 4096 {
        t[i] = TABLE[i >> 6] as u16 | (TABLE[i & 63] as u16) << 8;
        i += 1;
    }
    t
};

/// `base64_reverse_table`: `-1` for skippable whitespace (`\t`, `\n`,
/// `\r`, space), `-2` for any other non-alphabet byte.
#[allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
const REVERSE: [i8; 256] = {
    let mut t = [-2i8; 256];
    let mut i = 0;
    while i < 64 {
        t[TABLE[i] as usize] = i as i8;
        i += 1;
    }
    t[b'\t' as usize] = -1;
    t[b'\n' as usize] = -1;
    t[b'\r' as usize] = -1;
    t[b' ' as usize] = -1;
    t
};

/// The length of the base64 text of `n` bytes.
pub const fn encoded_len(n: usize, padding: bool) -> usize {
    if padding {
        n.div_ceil(3) * 4
    } else {
        n / 3 * 4
            + match n % 3 {
                0 => 0,
                1 => 2,
                _ => 3,
            }
    }
}

/// [`base64_encode_ex`] into `dst`, which is [`encoded_len`] bytes long.
#[allow(clippy::cast_possible_truncation)] // 12-bit indexes
pub fn base64_encode_to_slice(input: &[u8], padding: bool, dst: &mut [u8]) {
    let full = input.len() / 3 * 4;
    let (body, rest) = dst.split_at_mut(full);
    // Six bytes at a time while eight can be read: one big-endian load,
    // four lookups of two characters each, one store.
    let mut i = 0;
    let mut o = 0;
    #[cfg(target_arch = "x86_64")]
    if input.len() >= 64 && std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor has AVX2.
        (i, o) = unsafe { avx2::encode(input, body) };
    }
    while let (Some(src), Some(out)) = (input.get(i..i + 8), body.get_mut(o..o + 8)) {
        let mut w = [0u8; 8];
        w.copy_from_slice(src);
        let w = u64::from_be_bytes(w);
        let pair = |shift: u32| u64::from(PAIRS[((w >> shift) & 0xfff) as usize]);
        let v = pair(52) | pair(40) << 16 | pair(28) << 32 | pair(16) << 48;
        out.copy_from_slice(&v.to_le_bytes());
        i += 6;
        o += 8;
    }
    let (groups, remainder) = input[i..].as_chunks::<3>();
    for (c, o) in groups.iter().zip(body[o..].as_chunks_mut::<4>().0) {
        o[0] = TABLE[usize::from(c[0] >> 2)];
        o[1] = TABLE[usize::from(((c[0] & 0x03) << 4) | (c[1] >> 4))];
        o[2] = TABLE[usize::from(((c[1] & 0x0f) << 2) | (c[2] >> 6))];
        o[3] = TABLE[usize::from(c[2] & 0x3f)];
    }
    match *remainder {
        [a] => {
            rest[0] = TABLE[usize::from(a >> 2)];
            rest[1] = TABLE[usize::from((a & 0x03) << 4)];
            if padding {
                rest[2] = PAD;
                rest[3] = PAD;
            }
        }
        [a, b] => {
            rest[0] = TABLE[usize::from(a >> 2)];
            rest[1] = TABLE[usize::from(((a & 0x03) << 4) | (b >> 4))];
            rest[2] = TABLE[usize::from((b & 0x0f) << 2)];
            if padding {
                rest[3] = PAD;
            }
        }
        _ => {}
    }
}

/// `php_base64_encode_ex(str, len, flags)`; `padding = false` is
/// `PHP_BASE64_NO_PADDING`.
pub fn base64_encode_ex(input: &[u8], padding: bool) -> Vec<u8> {
    let mut out = vec![0; encoded_len(input.len(), padding)];
    base64_encode_to_slice(input, padding, &mut out);
    out
}

/// `base64_encode(string $string): string`.  The VM coerces the argument to
/// string.
pub fn base64_encode(input: &[u8]) -> Vec<u8> {
    base64_encode_ex(input, true)
}

/// `base64_decode(string $string, bool $strict = false): string|false`
/// (`php_base64_decode_ex`).
///
/// Non-strict mode skips every byte outside the alphabet and ignores `=`
/// wherever it appears.  Strict mode only skips `\t`, `\n`, `\r` and space,
/// and fails (`None` → PHP `false`) on any other foreign byte, on data
/// after padding, on a truncated final group (a single character), or on
/// wrong padding length.  The VM coerces `$string` to string and `$strict`
/// to bool.
pub fn base64_decode(input: &[u8], strict: bool) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    base64_decode_into(input, strict, &mut out).then_some(out)
}

/// Decodes base64 `input` directly into `dst` (which must have room for at
/// least `input.len() / 4 * 3 + 3` bytes) without heap allocation or per-chunk
/// `ByteSink` capacity checks. Returns `Some(written)` on success or `None` on
/// strict-mode failure.
pub fn base64_decode_to_slice(input: &[u8], strict: bool, dst: &mut [u8]) -> Option<usize> {
    let mut pos: usize = 0;
    let mut i: usize = 0;
    let mut j: usize = 0;
    let mut padding: usize = 0;
    let mut cur: u8 = 0;
    let len = input.len();
    while pos < len {
        if (i & 3) == 0 && padding == 0 && pos + 4 <= len {
            let a = REVERSE[usize::from(input[pos])];
            let b = REVERSE[usize::from(input[pos + 1])];
            let c = REVERSE[usize::from(input[pos + 2])];
            let d = REVERSE[usize::from(input[pos + 3])];
            if (a | b | c | d) >= 0 {
                let (a, b, c, d) = (a as u8, b as u8, c as u8, d as u8);
                dst[j] = (a << 2) | (b >> 4);
                dst[j + 1] = (b << 4) | (c >> 2);
                dst[j + 2] = (c << 6) | d;
                j += 3;
                pos += 4;
                i += 4;
                continue;
            }
        }
        let byte = input[pos];
        pos += 1;
        if byte == PAD {
            padding += 1;
            continue;
        }
        let ch = REVERSE[usize::from(byte)];
        if strict {
            if ch == -1 {
                continue;
            }
            if ch == -2 || padding > 0 {
                return None;
            }
        } else if ch < 0 {
            continue;
        }
        let ch = ch as u8;
        match i & 3 {
            0 => cur = ch << 2,
            1 => {
                dst[j] = cur | (ch >> 4);
                j += 1;
                cur = (ch & 0x0f) << 4;
            }
            2 => {
                dst[j] = cur | (ch >> 2);
                j += 1;
                cur = (ch & 0x03) << 6;
            }
            _ => {
                dst[j] = cur | ch;
                j += 1;
            }
        }
        i += 1;
    }
    if strict && (i & 3) == 1 {
        return None;
    }
    if strict && padding > 0 && (padding > 2 || (i + padding) % 4 != 0) {
        return None;
    }
    Some(j)
}

/// [`base64_decode`] writing to `out`; `false` is the `false` result (what
/// was written is to be dropped).
pub fn base64_decode_into<S: ByteSink>(input: &[u8], strict: bool, out: &mut S) -> bool {
    out.init(input.len() / 4 * 3 + 3);
    let mut pos: usize = 0;
    let mut i: usize = 0;
    let mut padding: usize = 0;
    // The partially assembled byte (`out[j]` in C).
    let mut cur: u8 = 0;
    #[cfg(target_arch = "x86_64")]
    let wide = input.len() >= 64 && std::arch::is_x86_feature_detected!("avx2");
    // Where the next wide step may be tried: not again beside a byte that
    // ended one.
    #[cfg(target_arch = "x86_64")]
    let (mut wide_from, mut piece) = (0, [0; if cfg!(test) { 104 } else { 3080 }]);
    while pos < input.len() {
        // Groups of alphabet characters only, eight at a time.
        #[cfg(target_arch = "x86_64")]
        if wide && pos >= wide_from && i % 4 == 0 && padding == 0 && input.len() - pos >= 32 {
            // SAFETY: the processor has AVX2.
            let (read, written) = unsafe { avx2::decode(&input[pos..], &mut piece) };
            if read > 0 {
                out.push_slice(&piece[..written]);
                pos += read;
                i += read;
                continue;
            }
            wide_from = pos + 32;
        }
        // A whole group of four alphabet characters at a group boundary.
        if i % 4 == 0 && padding == 0 {
            if let Some(&[c0, c1, c2, c3]) = input[pos..].first_chunk::<4>() {
                let (a, b, c, d) = (
                    REVERSE[usize::from(c0)],
                    REVERSE[usize::from(c1)],
                    REVERSE[usize::from(c2)],
                    REVERSE[usize::from(c3)],
                );
                if (a | b | c | d) >= 0 {
                    let (a, b, c, d) = (
                        a.unsigned_abs(),
                        b.unsigned_abs(),
                        c.unsigned_abs(),
                        d.unsigned_abs(),
                    );
                    out.push_slice(&[(a << 2) | (b >> 4), (b << 4) | (c >> 2), (c << 6) | d]);
                    pos += 4;
                    i += 4;
                    continue;
                }
            }
        }
        let byte = input[pos];
        pos += 1;
        if byte == PAD {
            padding += 1;
            continue;
        }
        let ch = REVERSE[usize::from(byte)];
        if strict {
            if ch == -1 {
                continue;
            }
            if ch == -2 || padding > 0 {
                return false;
            }
        } else if ch < 0 {
            continue;
        }
        let ch = ch.unsigned_abs();
        match i % 4 {
            0 => cur = ch << 2,
            1 => {
                out.push_byte(cur | (ch >> 4));
                cur = (ch & 0x0f) << 4;
            }
            2 => {
                out.push_byte(cur | (ch >> 2));
                cur = (ch & 0x03) << 6;
            }
            _ => out.push_byte(cur | ch),
        }
        i += 1;
    }
    if strict && i % 4 == 1 {
        return false;
    }
    if strict && padding > 0 && (padding > 2 || (i + padding) % 4 != 0) {
        return false;
    }
    true
}

/// `php_base64_encode_avx2` and `php_base64_decode_ex_avx2`.
#[cfg(target_arch = "x86_64")]
mod avx2 {
    use std::arch::x86_64::{
        __m256i, _mm256_add_epi8, _mm256_and_si256, _mm256_broadcastsi128_si256, _mm256_cmpeq_epi8,
        _mm256_cmpgt_epi8, _mm256_loadu2_m128i, _mm256_loadu_si256, _mm256_madd_epi16,
        _mm256_maddubs_epi16, _mm256_mulhi_epu16, _mm256_mullo_epi16, _mm256_or_si256,
        _mm256_permutevar8x32_epi32, _mm256_set1_epi32, _mm256_set1_epi8, _mm256_setr_epi32,
        _mm256_shuffle_epi8, _mm256_srli_epi32, _mm256_storeu_si256, _mm256_sub_epi8,
        _mm256_subs_epu8, _mm256_testz_si256, _mm_setr_epi8,
    };

    /// The same sixteen bytes in both halves.
    #[target_feature(enable = "avx2")]
    #[allow(clippy::many_single_char_names, clippy::too_many_arguments)]
    fn twice(b: [i8; 16]) -> __m256i {
        _mm256_broadcastsi128_si256(_mm_setr_epi8(
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13],
            b[14], b[15],
        ))
    }

    /// Encodes 24 bytes a step while 28 can be read; how many were read and
    /// written.
    #[target_feature(enable = "avx2")]
    pub(super) fn encode(src: &[u8], dst: &mut [u8]) -> (usize, usize) {
        let spread = twice([1, 0, 2, 1, 4, 3, 5, 4, 7, 6, 8, 7, 10, 9, 11, 10]);
        // What to add to a 6-bit value: letters, digits, `+`, `/`.
        let shift = twice([
            65, 71, -4, -4, -4, -4, -4, -4, -4, -4, -4, -4, -19, -16, 0, 0,
        ]);
        let (mut i, mut o) = (0, 0);
        while let (Some(s), Some(d)) = (
            src.get(i..).and_then(<[u8]>::first_chunk::<28>),
            dst.get_mut(o..).and_then(<[u8]>::first_chunk_mut::<32>),
        ) {
            // SAFETY: bytes 0..16 and 12..28 of `s`.
            let v = unsafe { _mm256_loadu2_m128i(s.as_ptr().add(12).cast(), s.as_ptr().cast()) };
            // Six bits in each byte.
            let v = _mm256_shuffle_epi8(v, spread);
            let hi = _mm256_mulhi_epu16(
                _mm256_and_si256(v, _mm256_set1_epi32(0x0fc0_fc00)),
                _mm256_set1_epi32(0x0400_0040),
            );
            let lo = _mm256_mullo_epi16(
                _mm256_and_si256(v, _mm256_set1_epi32(0x003f_03f0)),
                _mm256_set1_epi32(0x0100_0010),
            );
            let v = _mm256_or_si256(hi, lo);
            let kind = _mm256_sub_epi8(
                _mm256_subs_epu8(v, _mm256_set1_epi8(51)),
                _mm256_cmpgt_epi8(v, _mm256_set1_epi8(25)),
            );
            let v = _mm256_add_epi8(v, _mm256_shuffle_epi8(shift, kind));
            // SAFETY: `d` has 32 bytes.
            unsafe { _mm256_storeu_si256(d.as_mut_ptr().cast(), v) };
            i += 24;
            o += 32;
        }
        (i, o)
    }

    /// Decodes 32 characters a step up to the first step with another byte
    /// than the alphabet's in it, or the end of either slice; how many were
    /// read and written.
    #[target_feature(enable = "avx2")]
    pub(super) fn decode(src: &[u8], dst: &mut [u8]) -> (usize, usize) {
        let lut_lo = twice([
            0x15, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x13, 0x1a, 0x1b, 0x1b,
            0x1b, 0x1a,
        ]);
        let lut_hi = twice([
            0x10, 0x10, 0x01, 0x02, 0x04, 0x08, 0x04, 0x08, 0x10, 0x10, 0x10, 0x10, 0x10, 0x10,
            0x10, 0x10,
        ]);
        let roll = twice([0, 16, 19, 4, -65, -65, -71, -71, 0, 0, 0, 0, 0, 0, 0, 0]);
        let pack = twice([2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, -1, -1, -1, -1]);
        let slash = _mm256_set1_epi8(0x2f);
        let (mut i, mut o) = (0, 0);
        while let (Some(s), Some(d)) = (
            src.get(i..).and_then(<[u8]>::first_chunk::<32>),
            dst.get_mut(o..).and_then(<[u8]>::first_chunk_mut::<32>),
        ) {
            // SAFETY: `s` has 32 bytes.
            let v = unsafe { _mm256_loadu_si256(s.as_ptr().cast()) };
            let hi = _mm256_and_si256(_mm256_srli_epi32::<4>(v), slash);
            let lo = _mm256_and_si256(v, slash);
            let foreign = _mm256_testz_si256(
                _mm256_shuffle_epi8(lut_lo, lo),
                _mm256_shuffle_epi8(lut_hi, hi),
            ) == 0;
            if foreign {
                break;
            }
            let shift = _mm256_shuffle_epi8(roll, _mm256_add_epi8(_mm256_cmpeq_epi8(v, slash), hi));
            let v = _mm256_add_epi8(v, shift);
            // Four times six bits into three bytes.
            let v = _mm256_maddubs_epi16(v, _mm256_set1_epi32(0x0140_0140));
            let v = _mm256_madd_epi16(v, _mm256_set1_epi32(0x0001_1000));
            let v = _mm256_shuffle_epi8(v, pack);
            let v = _mm256_permutevar8x32_epi32(v, _mm256_setr_epi32(0, 1, 2, 4, 5, 6, 7, 7));
            // SAFETY: `d` has 32 bytes.
            unsafe { _mm256_storeu_si256(d.as_mut_ptr().cast(), v) };
            i += 32;
            o += 24;
        }
        (i, o)
    }
}

#[cfg(test)]
mod tests {
    /// Long texts, whole and with a foreign byte in every place, against a
    /// decoding of one group at a time.
    #[test]
    fn wide_decoding_matches_groupwise() {
        let bytes: Vec<u8> = (0..300u32).map(|i| (i * 167 >> 3 & 0xff) as u8).collect();
        for n in (0..=300).step_by(7) {
            let text = super::base64_encode(&bytes[..n]);
            assert_eq!(
                super::base64_decode(&text, true).as_deref(),
                Some(&bytes[..n])
            );
        }
        let text = super::base64_encode(&bytes[..150]);
        for foreign in [b' ', b'!', 0x80, 0xff, b'-', b'_'] {
            for at in 0..=text.len() {
                let mut t = text.clone();
                t.insert(at, foreign);
                assert_eq!(
                    super::base64_decode(&t, false).as_deref(),
                    Some(&bytes[..150])
                );
                assert_eq!(super::base64_decode(&t, true).is_some(), foreign == b' ');
            }
        }
    }

    /// Every length at every alignment, and a foreign byte in every place:
    /// the way chosen for this processor against the portable one.
    #[test]
    fn every_length_alignment_and_foreign_byte() {
        let bytes: Vec<u8> = (0..400u32).map(|i| (i * 211 >> 2 & 0xff) as u8).collect();
        for n in 0..=100 {
            for from in 0..32 {
                let plain = &bytes[from..from + n];
                let text = portable_encode(plain);
                assert_eq!(super::base64_encode(plain), text, "{n} at {from}");
                let mut moved = vec![b'!'; from];
                moved.extend_from_slice(&text);
                for strict in [false, true] {
                    let whole = super::base64_decode(&moved[from..], strict);
                    assert_eq!(whole.as_deref(), Some(plain), "{n} at {from}");
                }
            }
            let text = portable_encode(&bytes[..n]);
            for at in 0..text.len() {
                for foreign in [
                    b'!', b'=', b' ', b'-', b'_', b'.', b':', b'@', b'[', b'`', b'{', 0, 0x7f,
                    0x80, 0xc1, 0xff,
                ] {
                    let mut t = text.clone();
                    t[at] = foreign;
                    for strict in [false, true] {
                        assert_eq!(
                            super::base64_decode(&t, strict),
                            portable_decode(&t, strict),
                            "{n}: {foreign:#x} at {at}, strict {strict}"
                        );
                    }
                }
            }
        }
    }

    /// `php_base64_encode_impl()`.
    fn portable_encode(input: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for c in input.chunks(3) {
            let (b, d) = (*c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0));
            out.push(TABLE[usize::from(c[0] >> 2)]);
            out.push(TABLE[usize::from((c[0] & 3) << 4 | b >> 4)]);
            out.push(if c.len() > 1 {
                TABLE[usize::from((b & 15) << 2 | d >> 6)]
            } else {
                PAD
            });
            out.push(if c.len() > 2 {
                TABLE[usize::from(d & 63)]
            } else {
                PAD
            });
        }
        out
    }

    /// `php_base64_decode_impl()`.
    fn portable_decode(input: &[u8], strict: bool) -> Option<Vec<u8>> {
        let (mut out, mut bits, mut i, mut padding) = (Vec::new(), 0u32, 0, 0);
        for &c in input {
            if c == PAD {
                padding += 1;
                continue;
            }
            let v = REVERSE[usize::from(c)];
            if v < 0 {
                if strict && v != -1 {
                    return None;
                }
                continue;
            }
            if strict && padding > 0 {
                return None;
            }
            bits = bits << 6 | u32::from(v.cast_unsigned());
            if i % 4 > 0 {
                out.push((bits >> (6 - 2 * (i % 4)) & 0xff) as u8);
            }
            i += 1;
        }
        let wrong = i % 4 == 1 || (padding > 0 && (padding > 2 || (i + padding) % 4 != 0));
        (!(strict && wrong)).then_some(out)
    }

    /// The six-bytes-at-a-time loop against a byte-at-a-time encoding,
    /// for every length around the loop's edges and every byte value.
    #[test]
    fn wide_encoding_matches_bytewise() {
        fn reference(input: &[u8], padding: bool) -> Vec<u8> {
            let mut out = Vec::new();
            for c in input.chunks(3) {
                let n = c.len();
                let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
                let v = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
                for k in 0..=n {
                    out.push(TABLE[((v >> (18 - 6 * k)) & 63) as usize]);
                }
                if padding {
                    out.extend(std::iter::repeat_n(PAD, 3 - n));
                }
            }
            out
        }
        let bytes: Vec<u8> = (0..=255u8).chain((0..=255u8).rev()).collect();
        for len in 0..=100 {
            for start in [0, 7, 250] {
                let input = &bytes[start..start + len];
                for padding in [true, false] {
                    assert_eq!(
                        base64_encode_ex(input, padding),
                        reference(input, padding),
                        "{len} {start}"
                    );
                }
            }
        }
    }

    use super::*;

    #[test]
    fn roundtrip() {
        for s in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            let e = base64_encode(s);
            assert_eq!(base64_decode(&e, true).as_deref(), Some(s));
        }
        assert_eq!(base64_encode(b"foob"), b"Zm9vYg==");
        assert_eq!(base64_encode_ex(b"foob", false), b"Zm9vYg");
    }

    #[test]
    fn strict_rules() {
        assert_eq!(
            base64_decode(b"Zm9vYg", true).as_deref(),
            Some(&b"foob"[..])
        );
        assert_eq!(base64_decode(b"Zm9vY", true), None);
        assert_eq!(base64_decode(b"Zm9vYg=", true), None);
        assert_eq!(
            base64_decode(b"Zm9v\nYg==", true).as_deref(),
            Some(&b"foob"[..])
        );
        assert_eq!(base64_decode(b"Zm9vYg==a", true), None);
        assert_eq!(base64_decode(b"Zm9v!Yg==", true), None);
        assert_eq!(
            base64_decode(b"Zm9v!Yg==a", false).as_deref(),
            Some(&b"foob\x06"[..])
        );
        assert_eq!(base64_decode(b"Zm9vYg===", true), None);
    }

    #[test]
    fn group_fast_path_matches_state_machine() {
        assert_eq!(
            base64_decode(b"Zm9vYmFy Zm9v\nYmFyYg==", false).as_deref(),
            Some(&b"foobarfoobarb"[..])
        );
        assert_eq!(
            base64_decode(b"Zm9vYmFyZm9vYmFy", true).as_deref(),
            Some(&b"foobarfoobar"[..])
        );
        assert_eq!(base64_decode(b"Zm9v=Zm9v", true), None);
        assert_eq!(
            base64_decode(b"Zm9v=Zm9v", false).as_deref(),
            Some(&b"foofoo"[..])
        );
        for k in 0..9u8 {
            let n = usize::from(k);
            let data: Vec<u8> = (0..k).map(|b| b.wrapping_mul(97)).collect();
            for padding in [true, false] {
                let e = base64_encode_ex(&data, padding);
                assert_eq!(e.len(), encoded_len(n, padding));
            }
        }
    }
}
