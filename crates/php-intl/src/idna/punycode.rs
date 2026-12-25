// Derived from ICU 74.2 icu4c/source/common/punycode.cpp
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 2002-2011, International Business Machines Corporation and others.
//   All Rights Reserved. Created by Markus W. Scherer.
// which ICU derived from punycode.c 0.4.0 (2001-Nov-17-Sat) by Adam M. Costello
// (http://www.nicemice.net/amc/), with this disclaimer and license:
//   Regarding this entire document or any portion of it (including the
//   pseudocode and C code), the author makes no guarantees and is not
//   responsible for any damage resulting from its use. The author grants
//   irrevocable permission to anyone to use, modify, and distribute it in
//   any way that does not diminish the rights of anyone else to use,
//   modify, and distribute it, provided that redistributed derivative
//   works do not contain misleading author or version information.
//   Derivative works need not be licensed under similar terms.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! Punycode (RFC 3492) on UTF-16, as ICU's `u_strToPunycode` and
//! `u_strFromPunycode` compute it, without case flags, including their
//! input limits and error codes.

use crate::error::UErrorCode;

const BASE: i64 = 36;
const TMIN: i64 = 1;
const TMAX: i64 = 26;
const SKEW: i64 = 38;
const DAMP: i64 = 700;
const INITIAL_BIAS: i64 = 72;
const INITIAL_N: i64 = 0x80;
const DELIMITER: u16 = 0x2D;
const I32_MAX: i64 = 0x7fff_ffff;

/// ICU-13727: the n² algorithms take at most this many code units to
/// encode, or characters to decode.
const ENCODE_MAX_CODE_UNITS: usize = 1000;
const DECODE_MAX_CHARS: usize = 2000;

/// A digit (0..=35) as its lowercase basic code point.
fn digit_to_basic(digit: i64) -> u16 {
    let d = u16::try_from(digit).unwrap_or(0);
    if d < 26 {
        u16::from(b'a') + d
    } else {
        u16::from(b'0') + d - 26
    }
}

/// The digit value of a basic code point, or a negative number.
fn decode_digit(cp: u16) -> i64 {
    let cp = i64::from(cp);
    if cp <= i64::from(b'Z') {
        if cp <= i64::from(b'9') {
            if cp < i64::from(b'0') {
                -1
            } else {
                cp - i64::from(b'0') + 26
            }
        } else {
            cp - i64::from(b'A')
        }
    } else if cp <= i64::from(b'z') {
        cp - i64::from(b'a')
    } else {
        -1
    }
}

fn adapt_bias(mut delta: i64, length: i64, first_time: bool) -> i64 {
    delta /= if first_time { DAMP } else { 2 };
    delta += delta / length;
    let mut count = 0;
    while delta > ((BASE - TMIN) * TMAX) / 2 {
        delta /= BASE - TMIN;
        count += BASE;
    }
    count + ((BASE - TMIN + 1) * delta) / (delta + SKEW)
}

/// The threshold for digit position `k`.
fn threshold(k: i64, bias: i64) -> i64 {
    let t = k - bias;
    if t < TMIN {
        TMIN
    } else if k >= bias + TMAX {
        TMAX
    } else {
        t
    }
}

/// `u_strToPunycode(src, …, caseFlags=NULL)`.
#[allow(clippy::many_single_char_names)] // RFC 3492's names
pub fn encode(src: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    if src.len() > ENCODE_MAX_CODE_UNITS {
        return Err(UErrorCode::INPUT_TOO_LONG_ERROR);
    }
    // The basic code points go out as they are; every code point goes
    // into `cps`, a basic one as 0.
    let mut cps: Vec<i64> = Vec::with_capacity(src.len());
    let mut dest: Vec<u16> = Vec::with_capacity(src.len() + 8);
    let mut j = 0;
    while j < src.len() {
        let c = src[j];
        if c < 0x80 {
            cps.push(0);
            dest.push(c);
        } else if !(0xD800..=0xDFFF).contains(&c) {
            cps.push(i64::from(c));
        } else if c <= 0xDBFF
            && src
                .get(j + 1)
                .is_some_and(|t| (0xDC00..=0xDFFF).contains(t))
        {
            let t = src[j + 1];
            j += 1;
            cps.push(0x10000 + ((i64::from(c) - 0xD800) << 10) + (i64::from(t) - 0xDC00));
        } else {
            // An unmatched surrogate.
            return Err(UErrorCode::INVALID_CHAR_FOUND);
        }
        j += 1;
    }
    let basic_length = i64::try_from(dest.len()).unwrap_or(0);
    if basic_length > 0 {
        dest.push(DELIMITER);
    }
    let src_cp_count = i64::try_from(cps.len()).unwrap_or(0);
    let mut n = INITIAL_N;
    let mut delta: i64 = 0;
    let mut bias = INITIAL_BIAS;
    let mut handled = basic_length;
    while handled < src_cp_count {
        // The smallest code point not yet handled.
        let m = cps
            .iter()
            .copied()
            .filter(|&q| n <= q)
            .fold(I32_MAX, i64::min);
        if m - n > (I32_MAX - handled - delta) / (handled + 1) {
            return Err(UErrorCode::INTERNAL_PROGRAM_ERROR);
        }
        delta += (m - n) * (handled + 1);
        n = m;
        for &q in &cps {
            if q < n {
                delta += 1;
            } else if q == n {
                // delta as a generalized variable-length integer.
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = threshold(k, bias);
                    if q < t {
                        break;
                    }
                    dest.push(digit_to_basic(t + (q - t) % (BASE - t)));
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                dest.push(digit_to_basic(q));
                bias = adapt_bias(delta, handled + 1, handled == basic_length);
                delta = 0;
                handled += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    Ok(dest)
}

/// `u_strFromPunycode(src, …, caseFlags=NULL)`.
#[allow(clippy::many_single_char_names)] // RFC 3492's names
pub fn decode(src: &[u16]) -> Result<Vec<u16>, UErrorCode> {
    if src.len() > DECODE_MAX_CHARS {
        return Err(UErrorCode::INPUT_TOO_LONG_ERROR);
    }
    // The basic code points are those before the last delimiter.
    let basic_length = src.iter().rposition(|&c| c == DELIMITER).unwrap_or(0);
    let mut out: Vec<u32> = Vec::with_capacity(src.len());
    for &b in &src[..basic_length] {
        if b >= 0x80 {
            return Err(UErrorCode::INVALID_CHAR_FOUND);
        }
        out.push(u32::from(b));
    }
    let mut n = INITIAL_N;
    let mut i: i64 = 0;
    let mut bias = INITIAL_BIAS;
    let mut input = if basic_length > 0 {
        basic_length + 1
    } else {
        0
    };
    while input < src.len() {
        let old_i = i;
        let mut w: i64 = 1;
        let mut k = BASE;
        loop {
            let Some(&b) = src.get(input) else {
                return Err(UErrorCode::ILLEGAL_CHAR_FOUND);
            };
            input += 1;
            let digit = decode_digit(b);
            if digit < 0 {
                return Err(UErrorCode::INVALID_CHAR_FOUND);
            }
            if digit > (I32_MAX - i) / w {
                return Err(UErrorCode::ILLEGAL_CHAR_FOUND);
            }
            i += digit * w;
            let t = threshold(k, bias);
            if digit < t {
                break;
            }
            if w > I32_MAX / (BASE - t) {
                return Err(UErrorCode::ILLEGAL_CHAR_FOUND);
            }
            w *= BASE - t;
            k += BASE;
        }
        let count = i64::try_from(out.len()).unwrap_or(0) + 1;
        bias = adapt_bias(i - old_i, count, old_i == 0);
        if i / count > I32_MAX - n {
            return Err(UErrorCode::ILLEGAL_CHAR_FOUND);
        }
        n += i / count;
        i %= count;
        if n > 0x10_FFFF || (0xD800..=0xDFFF).contains(&n) {
            return Err(UErrorCode::ILLEGAL_CHAR_FOUND);
        }
        let at = usize::try_from(i).unwrap_or(0);
        out.insert(at, u32::try_from(n).unwrap_or(0));
        i += 1;
    }
    Ok(out
        .iter()
        .filter_map(|&c| char::from_u32(c))
        .flat_map(|c| {
            let mut b = [0u16; 2];
            c.encode_utf16(&mut b).to_vec()
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn rfc3492_samples() {
        // RFC 3492 7.1 (A) Arabic (Egyptian), (L) 3<nen>B<gumi><kinpachi><sensei>.
        let arabic = "\u{644}\u{64A}\u{647}\u{645}\u{627}\u{628}\u{62A}\u{643}\u{644}\u{645}\u{648}\u{634}\u{639}\u{631}\u{628}\u{64A}\u{61F}";
        assert_eq!(encode(&u(arabic)).unwrap(), u("egbpdaj6bu4bxfgehfvwxn"));
        assert_eq!(decode(&u("egbpdaj6bu4bxfgehfvwxn")).unwrap(), u(arabic));
        let l = "3\u{5E74}B\u{7D44}\u{91D1}\u{516B}\u{5148}\u{751F}";
        assert_eq!(encode(&u(l)).unwrap(), u("3B-ww4c5e180e575a65lsy2b"));
        assert_eq!(decode(&u("3B-ww4c5e180e575a65lsy2b")).unwrap(), u(l));
        assert_eq!(encode(&u("bücher")).unwrap(), u("bcher-kva"));
        assert_eq!(encode(&u("\u{1F600}")).unwrap(), u("e28h"));
        assert_eq!(decode(&u("e28h")).unwrap(), u("\u{1F600}"));
    }

    use crate::sys::unorm::{from_punycode as icu_decode, to_punycode as icu_encode};

    /// Generated strings, valid and not, both ways (and each encoding
    /// decoded back): the results and the error codes are ICU's.
    #[test]
    fn generated_strings_match_icu() {
        const ENC: &[u16] = &[
            0x61, 0x2D, 0x30, 0x7A, 0x41, 0xE9, 0xFC, 0x3B1, 0x5D0, 0x627, 0x4E2D, 0x30AB, 0xFFFD,
            0xD83D, 0xDE00, 0xDBFF, 0xDFFF, 0xD800, 0x80, 0x7F, 0x10FF, 0xFFFF,
        ];
        const DEC: &[u8] = b"abcxyz0189-AZ_.:@[`{zzzz9999999-";
        let mut seed: u64 = 5;
        let mut next = |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from((seed >> 33) % n as u64).unwrap_or(0)
        };
        let (mut ok, mut failed) = (0, 0);
        for round in 0..30_000 {
            let len = next(if round % 100 == 0 { 1100 } else { 20 });
            let s: Vec<u16> = (0..len).map(|_| ENC[next(ENC.len())]).collect();
            let got = encode(&s);
            assert_eq!(got, icu_encode(&s), "encode {s:X?}");
            if let Ok(p) = got {
                assert_eq!(decode(&p), icu_decode(&p), "decode {p:X?}");
            }
            let len = next(if round % 100 == 0 { 2100 } else { 16 });
            let d: Vec<u16> = (0..len).map(|_| u16::from(DEC[next(DEC.len())])).collect();
            let got = decode(&d);
            assert_eq!(
                got,
                icu_decode(&d),
                "decode {:?}",
                String::from_utf16_lossy(&d)
            );
            if got.is_ok() {
                ok += 1;
            } else {
                failed += 1;
            }
        }
        assert!(ok > 1000 && failed > 1000, "{ok} decoded, {failed} failed");
    }

    #[test]
    fn errors_are_icus() {
        assert_eq!(decode(&u("-abc")), Err(UErrorCode::INVALID_CHAR_FOUND));
        assert_eq!(decode(&u("a")).unwrap(), [0x80]);
        assert_eq!(decode(&u("b")), Err(UErrorCode::ILLEGAL_CHAR_FOUND));
        assert_eq!(decode(&u("ü-a")), Err(UErrorCode::INVALID_CHAR_FOUND));
        assert_eq!(
            decode(&vec![0x61; 2001]),
            Err(UErrorCode::INPUT_TOO_LONG_ERROR)
        );
        assert_eq!(
            encode(&vec![0xE9; 1001]),
            Err(UErrorCode::INPUT_TOO_LONG_ERROR)
        );
        assert_eq!(encode(&[0xD800]), Err(UErrorCode::INVALID_CHAR_FOUND));
    }
}
