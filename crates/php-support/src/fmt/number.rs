// Derived from php-src ext/standard/math.c. Similarity metric to original: 27%
//   Copyright © The PHP Group and Contributors.
//   Authors: Jim Winstead <jimw@php.net>
//            Stig Sæther Bakken <ssb@php.net>
//            Zeev Suraski <zeev@php.net>
//            PHP 4.0 patches by Thies C. Arntzen <thies@thieso.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `round()` (`_php_math_round()`) and `number_format()`
//! (`_php_math_number_format_ex()` / `_php_math_number_format_long()`) from
//! `ext/standard/math.c`.

// Exact float comparisons are intentional: they mirror the C code.
#![allow(clippy::float_cmp)]

use php_runtime::string::{ZStr, ZStrBuilder};

use super::double::{conv_fp_fixed_stack, php_conv_fp, FIXED_BUF};
use super::printf::FormatSink;

/// PHP rounding modes (`PHP_ROUND_*` and the `RoundingMode` enum).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundingMode {
    /// `PHP_ROUND_HALF_UP` (away from zero on ties).
    HalfUp,
    /// `PHP_ROUND_HALF_DOWN` (toward zero on ties).
    HalfDown,
    /// `PHP_ROUND_HALF_EVEN`.
    HalfEven,
    /// `PHP_ROUND_HALF_ODD`.
    HalfOdd,
    /// `RoundingMode::AwayFromZero`.
    AwayFromZero,
    /// `RoundingMode::TowardsZero`.
    TowardsZero,
    /// `RoundingMode::PositiveInfinity` (ceiling).
    PositiveInfinity,
    /// `RoundingMode::NegativeInfinity` (floor).
    NegativeInfinity,
}

/// `php_intpow10()`.
fn intpow10(power: i32) -> f64 {
    const POWERS: [f64; 23] = [
        1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
        1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
    ];
    usize::try_from(power)
        .ok()
        .and_then(|p| POWERS.get(p).copied())
        .unwrap_or_else(|| 10f64.powi(power))
}

fn basic_edge(integral: f64, exponent: f64, places: i32) -> f64 {
    let v = integral + 0.5f64.copysign(integral);
    if places > 0 {
        (v / exponent).abs()
    } else {
        (v * exponent).abs()
    }
}

fn zero_edge(integral: f64, exponent: f64, places: i32) -> f64 {
    if places > 0 {
        (integral / exponent).abs()
    } else {
        (integral * exponent).abs()
    }
}

/// `php_round_helper()`.
fn round_helper(integral: f64, value: f64, exponent: f64, places: i32, mode: RoundingMode) -> f64 {
    let value_abs = value.abs();
    let away = integral + 1.0f64.copysign(integral);
    match mode {
        RoundingMode::HalfUp => {
            if value_abs >= basic_edge(integral, exponent, places) {
                away
            } else {
                integral
            }
        }
        RoundingMode::HalfDown => {
            if value_abs > basic_edge(integral, exponent, places) {
                away
            } else {
                integral
            }
        }
        RoundingMode::PositiveInfinity => {
            if value > 0.0 && value_abs > zero_edge(integral, exponent, places) {
                integral + 1.0
            } else {
                integral
            }
        }
        RoundingMode::NegativeInfinity => {
            if value < 0.0 && value_abs > zero_edge(integral, exponent, places) {
                integral - 1.0
            } else {
                integral
            }
        }
        RoundingMode::TowardsZero => integral,
        RoundingMode::AwayFromZero => {
            if value_abs > zero_edge(integral, exponent, places) {
                away
            } else {
                integral
            }
        }
        RoundingMode::HalfEven | RoundingMode::HalfOdd => {
            let edge = basic_edge(integral, exponent, places);
            if value_abs > edge {
                away
            } else if value_abs == edge {
                let even = integral % 2.0 == 0.0;
                if even == (mode == RoundingMode::HalfOdd) {
                    away
                } else {
                    integral
                }
            } else {
                integral
            }
        }
    }
}

/// `_php_math_round(value, places, mode)` — PHP's `round()` for floats.
///
/// For `|places| >= 23` PHP round-trips through its own `snprintf("%15fe%d")`,
/// which writes the current locale's decimal point (see
/// [`super::locale::decimal_point`]), and `zend_strtod()`.
pub fn php_round(value: f64, places: i32, mode: RoundingMode) -> f64 {
    php_round_dp(value, places, mode, super::locale::decimal_point())
}

/// [`php_round`] with an explicit `LCONV_DECIMAL_POINT`.
fn php_round_dp(value: f64, places: i32, mode: RoundingMode, dec_point: u8) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    if places == 0 && value == value.trunc() {
        return value;
    }
    let places = places.max(i32::MIN + 1);
    let exponent = intpow10(places.abs());

    let (mut tmp, tmp2) = if value >= 0.0 {
        let t = if places > 0 {
            value * exponent
        } else {
            value / exponent
        }
        .floor();
        (t, t + 1.0)
    } else {
        let t = if places > 0 {
            value * exponent
        } else {
            value / exponent
        }
        .ceil();
        (t, t - 1.0)
    };
    if (if places > 0 {
        tmp2 / exponent
    } else {
        tmp2 * exponent
    }) == value
    {
        tmp = tmp2;
    }
    if tmp.abs() >= 1e16 {
        return value;
    }
    tmp = round_helper(tmp, value, exponent, places, mode);
    if places.abs() < 23 {
        if places > 0 {
            tmp / exponent
        } else {
            tmp * exponent
        }
    } else {
        // snprintf("%15fe%d") + zend_strtod() round trip. PHP's snprintf
        // writes `%f` with the locale's decimal point, where zend_strtod()
        // stops: with a decimal comma only the integral digits survive
        // (round(1.5e-20, 25) is 150000.0 under de_DE, as in php-src).
        // php_conv_fp() only writes a sign for `num < 0`, so -0.0 prints unsigned.
        let tmp = if tmp == 0.0 { 0.0 } else { tmp };
        let s = format!("{tmp:.6}e{}", -i64::from(places));
        let s = if dec_point == b'.' {
            s.as_str()
        } else {
            s.split('.').next().unwrap_or_default()
        };
        match s.parse::<f64>() {
            Ok(v) if v.is_finite() => v,
            _ => value,
        }
    }
}

/// Inserts `thousand_sep` every three digits of `int_digits` into `out`.
fn group_into<S: FormatSink + ?Sized>(int_digits: &[u8], thousand_sep: &[u8], out: &mut S) {
    let first = match int_digits.len() % 3 {
        0 => 3.min(int_digits.len()),
        r => r,
    };
    out.push_bytes(&int_digits[..first]);
    for chunk in int_digits[first..].chunks(3) {
        out.push_bytes(thousand_sep);
        out.push_bytes(chunk);
    }
}

/// `_php_math_number_format_ex()` writing directly into any [`FormatSink`].
pub fn number_format_double_into<S: FormatSink + ?Sized>(
    out: &mut S,
    d: f64,
    dec: i32,
    dec_point: &[u8],
    thousand_sep: &[u8],
) {
    let mut is_negative = d < 0.0;
    let d = php_round(d.abs(), dec, RoundingMode::HalfUp);
    let dec = dec.max(0);
    // strpprintf("%.*F"): NaN/Inf print in lower case without sign.
    let mut stack = [0u8; FIXED_BUF];
    let heap: Vec<u8>;
    let tmp: &[u8] = if d.is_nan() {
        b"nan"
    } else if d.is_infinite() {
        b"inf"
    } else if let Some((len, _)) = conv_fp_fixed_stack(d, dec, b'.', false, &mut stack) {
        &stack[..len]
    } else {
        heap = php_conv_fp(b'F', d, false, dec, b'.').0.into_bytes();
        &heap
    };
    if !tmp.first().is_some_and(u8::is_ascii_digit) {
        out.push_bytes(tmp);
        return;
    }
    if is_negative && d == 0.0 {
        is_negative = false;
    }
    let (int_part, frac_part) = match tmp.iter().position(|&c| c == b'.') {
        Some(p) if dec > 0 => (&tmp[..p], &tmp[p + 1..]),
        _ => (tmp, &[][..]),
    };
    let want = usize::try_from(dec).unwrap_or(0);
    let extra_zeros = want.saturating_sub(frac_part.len());
    let reserve = tmp
        .len()
        .saturating_add((int_part.len() / 3 + 1).saturating_mul(thousand_sep.len()))
        .saturating_add(dec_point.len())
        .saturating_add(extra_zeros)
        .saturating_add(1);
    out.reserve(reserve);
    if is_negative {
        out.push_byte(b'-');
    }
    group_into(int_part, thousand_sep, out);
    if dec > 0 {
        out.push_bytes(dec_point);
        out.push_bytes(frac_part);
        if extra_zeros > 0 {
            out.push_repeated(b'0', extra_zeros);
        }
    }
}

/// `_php_math_number_format_ex()` — `number_format()` for a float.
///
/// Note that `number_format()` itself dispatches large integral floats
/// (|d| ≥ 2^52 that fit in an int) to [`number_format_long`];
/// [`number_format`] handles that dispatch.
pub fn number_format_double(d: f64, dec: i32, dec_point: &[u8], thousand_sep: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    number_format_double_into(&mut out, d, dec, dec_point, thousand_sep);
    out
}

/// `_php_math_number_format_long()` writing directly into any [`FormatSink`].
pub fn number_format_long_into<S: FormatSink + ?Sized>(
    out: &mut S,
    num: i64,
    dec: i64,
    dec_point: &[u8],
    thousand_sep: &[u8],
) {
    let mut is_negative = num < 0;
    let mut tmpnum = num.unsigned_abs();
    if dec < 0 {
        if dec < -19 {
            tmpnum = 0;
        } else {
            let power = 10u64.pow(u32::try_from(-dec).unwrap_or(0));
            let rest = tmpnum % power;
            tmpnum /= power;
            tmpnum = if rest >= power / 2 {
                tmpnum.wrapping_mul(power).wrapping_add(power)
            } else {
                tmpnum.wrapping_mul(power)
            };
        }
        if tmpnum == 0 {
            is_negative = false;
        }
    }
    let mut digits = [0u8; 20];
    let mut start = digits.len();
    loop {
        start -= 1;
        #[allow(clippy::cast_possible_truncation)]
        let digit = (tmpnum % 10) as u8;
        digits[start] = b'0' + digit;
        tmpnum /= 10;
        if tmpnum == 0 {
            break;
        }
    }
    let digits = &digits[start..];
    let places = usize::try_from(dec).unwrap_or(0);
    let reserve = digits
        .len()
        .saturating_add((digits.len() / 3 + 1).saturating_mul(thousand_sep.len()))
        .saturating_add(dec_point.len())
        .saturating_add(places)
        .saturating_add(1);
    out.reserve(reserve);
    if is_negative {
        out.push_byte(b'-');
    }
    group_into(digits, thousand_sep, out);
    if dec > 0 {
        out.push_bytes(dec_point);
        out.push_repeated(b'0', places);
    }
}

/// `_php_math_number_format_long()` — `number_format()` for an integer.
pub fn number_format_long(num: i64, dec: i64, dec_point: &[u8], thousand_sep: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    number_format_long_into(&mut out, num, dec, dec_point, thousand_sep);
    out
}

/// A `number_format()` argument (`int|float`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Number {
    /// An integer.
    Int(i64),
    /// A float.
    Float(f64),
}

/// `number_format(num, decimals, decimal_separator, thousands_separator)`
/// writing directly into any [`FormatSink`] (`Vec<u8>`, [`ZStrBuilder`], or
/// [`super::StackSink`]).
#[allow(clippy::cast_possible_truncation)]
pub fn number_format_into<S: FormatSink + ?Sized>(
    out: &mut S,
    num: Number,
    dec: i32,
    dec_point: &[u8],
    thousand_sep: &[u8],
) {
    match num {
        Number::Int(n) => number_format_long_into(out, n, i64::from(dec), dec_point, thousand_sep),
        Number::Float(d) => {
            let fits_long =
                (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&d);
            if (d >= 4_503_599_627_370_496.0 || d <= -4_503_599_627_370_496.0) && fits_long {
                number_format_long_into(out, d as i64, i64::from(dec), dec_point, thousand_sep);
            } else {
                number_format_double_into(out, d, dec, dec_point, thousand_sep);
            }
        }
    }
}

/// Writes a formatted number into a 64-byte stack buffer; caller must ensure
/// the computed output length is `<= 64`.
fn write_grouped_stack(
    buf: &mut [u8; 64],
    is_negative: bool,
    int_digits: &[u8],
    frac_digits: &[u8],
    places: usize,
    dec_point: &[u8],
    thousand_sep: &[u8],
) -> usize {
    let mut pos = 0usize;
    if is_negative {
        buf[pos] = b'-';
        pos += 1;
    }
    let first = match int_digits.len() % 3 {
        0 => 3.min(int_digits.len()),
        r => r,
    };
    buf[pos..pos + first].copy_from_slice(&int_digits[..first]);
    pos += first;
    for chunk in int_digits[first..].chunks(3) {
        if !thousand_sep.is_empty() {
            buf[pos..pos + thousand_sep.len()].copy_from_slice(thousand_sep);
            pos += thousand_sep.len();
        }
        buf[pos..pos + chunk.len()].copy_from_slice(chunk);
        pos += chunk.len();
    }
    if places > 0 {
        if !dec_point.is_empty() {
            buf[pos..pos + dec_point.len()].copy_from_slice(dec_point);
            pos += dec_point.len();
        }
        let copy = frac_digits.len().min(places);
        if copy > 0 {
            buf[pos..pos + copy].copy_from_slice(&frac_digits[..copy]);
            pos += copy;
        }
        if copy < places {
            let pad = places - copy;
            buf[pos..pos + pad].fill(b'0');
            pos += pad;
        }
    }
    pos
}

/// Stack `[u8; 64]` fast path of [`number_format_into_zstr`] for an integer.
fn number_format_int_stack(
    n: i64,
    places: usize,
    dec_point: &[u8],
    thousand_sep: &[u8],
) -> Option<ZStr> {
    let is_negative = n < 0;
    let mut tmpnum = n.unsigned_abs();
    let mut digits = [0u8; 20];
    let mut start = digits.len();
    loop {
        start -= 1;
        #[allow(clippy::cast_possible_truncation)]
        let digit = (tmpnum % 10) as u8;
        digits[start] = b'0' + digit;
        tmpnum /= 10;
        if tmpnum == 0 {
            break;
        }
    }
    let int_digits = &digits[start..];
    let n_seps = int_digits.len().saturating_sub(1) / 3;
    let total = usize::from(is_negative)
        + int_digits.len()
        + n_seps * thousand_sep.len()
        + if places > 0 {
            dec_point.len() + places
        } else {
            0
        };
    if total > 64 {
        return None;
    }
    let mut buf = [0u8; 64];
    let written = write_grouped_stack(
        &mut buf,
        is_negative,
        int_digits,
        &[],
        places,
        dec_point,
        thousand_sep,
    );
    debug_assert_eq!(written, total);
    Some(ZStr::new(&buf[..written]))
}

/// Stack `[u8; 64]` fast path of [`number_format_into_zstr`] for a common
/// finite float (`|d| < 2^52`, non-`-0.0`, `0 <= dec <= 20`).
fn number_format_float_stack(
    d: f64,
    dec: i32,
    places: usize,
    dec_point: &[u8],
    thousand_sep: &[u8],
) -> Option<ZStr> {
    if !d.is_finite() || (d.is_sign_negative() && d == 0.0) || d.abs() >= 4_503_599_627_370_496.0 {
        return None;
    }
    let mut is_negative = d < 0.0;
    let rounded = php_round(d.abs(), dec, RoundingMode::HalfUp);
    if is_negative && rounded == 0.0 {
        is_negative = false;
    }
    let mut fp = [0u8; FIXED_BUF];
    let (len, _) = conv_fp_fixed_stack(rounded, dec, b'.', false, &mut fp)?;
    let tmp = &fp[..len];
    let (int_part, frac_part) = if places > 0 {
        if let Some(p) = len.checked_sub(1 + places) {
            debug_assert_eq!(tmp[p], b'.');
            (&tmp[..p], &tmp[p + 1..])
        } else {
            (tmp, &[][..])
        }
    } else {
        (tmp, &[][..])
    };
    let n_seps = int_part.len().saturating_sub(1) / 3;
    let total = usize::from(is_negative)
        + int_part.len()
        + n_seps * thousand_sep.len()
        + if places > 0 {
            dec_point.len() + places
        } else {
            0
        };
    if total > 64 {
        return None;
    }
    let mut buf = [0u8; 64];
    let written = write_grouped_stack(
        &mut buf,
        is_negative,
        int_part,
        frac_part,
        places,
        dec_point,
        thousand_sep,
    );
    debug_assert_eq!(written, total);
    Some(ZStr::new(&buf[..written]))
}

/// `number_format()` directly into a [`ZStr`], avoiding intermediate `Vec<u8>`
/// allocation and copy.
///
/// # Observability invariant
/// - **Return refcount (`debug_zval_dump()`):** Always produces a fresh
///   `ZStr::new` (inline when `<= 7` bytes, counted `rc == 1` otherwise) or
///   `ZStrBuilder::finish` (`rc == 1`), matching C's `zend_string_alloc`.
/// - **Fast-path guard (`[u8; 64]` stack buffer):** Taken only when
///   `0 <= dec <= 20`, `dec_point.len() <= 4`, `thousand_sep.len() <= 4`, the
///   exact total byte length fits in `64` bytes, and for floats `d` is finite,
///   not `-0.0`, `|d| < 2^52`, and `conv_fp_fixed_stack` succeeds. All other
///   inputs (`NaN`, `Inf`, `-0.0`, `|d| >= 2^52`, negative decimals, long
///   separators, >64B output) fall back to [`number_format_into`] over
///   [`ZStrBuilder`], producing byte-for-byte identical output.
#[must_use]
pub fn number_format_into_zstr(
    num: Number,
    dec: i32,
    dec_point: &[u8],
    thousand_sep: &[u8],
) -> ZStr {
    if (0..=20).contains(&dec) && dec_point.len() <= 4 && thousand_sep.len() <= 4 {
        let places = usize::try_from(dec).unwrap_or(0);
        let fast = match num {
            Number::Int(n) => number_format_int_stack(n, places, dec_point, thousand_sep),
            Number::Float(d) => number_format_float_stack(d, dec, places, dec_point, thousand_sep),
        };
        if let Some(z) = fast {
            return z;
        }
    }
    let mut out = ZStrBuilder::new();
    number_format_into(&mut out, num, dec, dec_point, thousand_sep);
    out.finish()
}

/// `number_format(num, decimals, decimal_separator, thousands_separator)`
/// after argument parsing (`decimals` must already be checked to fit in an
/// `int`; PHP throws "must be between" otherwise).
pub fn number_format(num: Number, dec: i32, dec_point: &[u8], thousand_sep: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    number_format_into(&mut out, num, dec, dec_point, thousand_sep);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nf(d: f64, dec: i32) -> String {
        String::from_utf8(number_format(Number::Float(d), dec, b".", b",")).unwrap()
    }

    #[test]
    fn round_basic() {
        let r = |v, p| php_round(v, p, RoundingMode::HalfUp);
        assert_eq!(r(1.005, 2), 1.01);
        assert_eq!(r(0.285, 2), 0.29);
        assert_eq!(r(2.5, 0), 3.0);
        assert_eq!(r(-2.5, 0), -3.0);
        assert_eq!(r(1.955, 2), 1.96);
        assert_eq!(r(5.045, 2), 5.05);
        assert_eq!(r(5.055, 2), 5.06);
        assert_eq!(r(1234.5678, -2), 1200.0);
        assert_eq!(r(1250.0, -2), 1300.0);
        assert_eq!(r(3.0, 0), 3.0);
        assert!(r(f64::NAN, 2).is_nan());
        assert_eq!(r(1e20, 2), 1e20);
        assert_eq!(php_round(2.5, 0, RoundingMode::HalfEven), 2.0);
        assert_eq!(php_round(3.5, 0, RoundingMode::HalfEven), 4.0);
        assert_eq!(php_round(2.5, 0, RoundingMode::HalfOdd), 3.0);
        assert_eq!(php_round(-2.5, 0, RoundingMode::HalfDown), -2.0);
        assert_eq!(php_round(1.21, 1, RoundingMode::PositiveInfinity), 1.3);
        assert_eq!(php_round(-1.21, 1, RoundingMode::NegativeInfinity), -1.3);
        assert_eq!(php_round(1.29, 1, RoundingMode::TowardsZero), 1.2);
        assert_eq!(php_round(1.21, 1, RoundingMode::AwayFromZero), 1.3);
        assert_eq!(php_round(1.0, 30, RoundingMode::HalfUp), 1.0);
        assert_eq!(php_round(0.123_456, 25, RoundingMode::HalfUp), 0.123_456);
    }

    #[test]
    fn round_large_places_locale_decimal_point() {
        // /usr/bin/php8.5 under setlocale(LC_ALL, "en_DK.utf8") (decimal
        // comma) vs "C".
        let m = RoundingMode::HalfUp;
        assert_eq!(php_round_dp(1.5e-20, 25, m, b'.'), 1.5e-20);
        assert_eq!(php_round_dp(1.5e-20, 25, m, b','), 150_000.0);
        assert_eq!(php_round_dp(-1.5e-20, 25, m, b','), -150_000.0);
        assert_eq!(php_round_dp(1.234_567_89, 23, m, b','), 1.234_567_89);
        assert_eq!(php_round_dp(0.1, 30, m, b','), 0.1);
        // |places| < 23 never formats.
        assert_eq!(php_round_dp(1.005, 2, m, b','), 1.01);
    }

    #[test]
    fn round_negative_zero_through_string_path() {
        // /usr/bin/php8.5: round(-0.5, -400) is 0.0 (unsigned): snprintf("%f") drops the sign of -0.0.
        let m = RoundingMode::HalfUp;
        assert!(php_round(-0.5, -400, m).is_sign_positive());
        assert!(php_round(-1.5e100, -400, RoundingMode::TowardsZero).is_sign_positive());
    }

    #[test]
    fn number_format_floats() {
        // Expectations from /usr/bin/php8.5.
        assert_eq!(nf(f64::INFINITY, 2), "inf");
        assert_eq!(nf(f64::NEG_INFINITY, 0), "inf");
        assert_eq!(nf(f64::NAN, 3), "nan");
        assert_eq!(nf(-0.4, 0), "0");
        assert_eq!(nf(-0.5, 0), "-1");
        assert_eq!(nf(1234.5, 0), "1,235");
        assert_eq!(nf(1.005, 2), "1.01");
        assert_eq!(nf(0.5, 0), "1");
        assert_eq!(nf(1234.567, 2), "1,234.57");
        assert_eq!(nf(123.0, 0), "123");
        assert_eq!(nf(123_456.0, 0), "123,456");
        assert_eq!(nf(1_234_567.891, 2), "1,234,567.89");
        assert_eq!(nf(0.0, 2), "0.00");
        assert_eq!(nf(-0.0, 2), "0.00");
        assert_eq!(nf(1234.5678, -2), "1,200");
        assert_eq!(
            nf(1e80, 2),
            "100,000,000,000,000,000,026,609,864,708,367,276,537,402,401,181,200,809,098,131,977,453,489,758,916,313,088.00"
        );
        assert_eq!(nf(1e15, 2), "1,000,000,000,000,000.00");
        assert_eq!(nf(-1e16, 1), "-10,000,000,000,000,000.0");
        assert_eq!(
            String::from_utf8(number_format(Number::Float(-1234.567), 2, b",", b".")).unwrap(),
            "-1.234,57"
        );
        assert_eq!(
            String::from_utf8(number_format(Number::Float(1234.567), 2, b"", b"")).unwrap(),
            "123457"
        );
        assert_eq!(
            String::from_utf8(number_format(Number::Float(1234.5), 1, b" dec ", b" sep ")).unwrap(),
            "1 sep 234 dec 5"
        );
    }

    #[test]
    fn number_format_ints() {
        let nl = |n: i64, d: i64| String::from_utf8(number_format_long(n, d, b".", b",")).unwrap();
        assert_eq!(nl(1_234_567, 0), "1,234,567");
        assert_eq!(nl(-1_234_567, 2), "-1,234,567.00");
        assert_eq!(nl(1_234_567, -3), "1,235,000");
        assert_eq!(nl(1_234_499, -3), "1,234,000");
        assert_eq!(nl(-499, -3), "0");
        assert_eq!(nl(-500, -3), "-1,000");
        assert_eq!(nl(i64::MIN, 0), "-9,223,372,036,854,775,808");
        assert_eq!(nl(i64::MAX, -19), "10,000,000,000,000,000,000");
        assert_eq!(nl(5, -20), "0");
        assert_eq!(nl(0, 0), "0");
        assert_eq!(nl(999, 0), "999");
        assert_eq!(nl(1000, 0), "1,000");
    }

    #[test]
    fn number_format_into_zstr_and_sinks_match_vec() {
        let nums = [
            Number::Int(0),
            Number::Int(1),
            Number::Int(-1),
            Number::Int(999),
            Number::Int(1_000),
            Number::Int(1_234_567),
            Number::Int(-1_234_567),
            Number::Int(i64::MAX),
            Number::Int(i64::MIN),
            Number::Float(0.0),
            Number::Float(-0.0),
            Number::Float(-0.4),
            Number::Float(-0.5),
            Number::Float(-1.15e-15),
            Number::Float(-0.01),
            Number::Float(1.005),
            Number::Float(1234.567),
            Number::Float(-1234.567),
            Number::Float(4_503_599_627_370_495.5),
            Number::Float(4_503_599_627_370_496.0),
            Number::Float(-4_503_599_627_370_496.0),
            Number::Float(1e15),
            Number::Float(-1e16),
            Number::Float(1e80),
            Number::Float(f64::NAN),
            Number::Float(f64::INFINITY),
            Number::Float(f64::NEG_INFINITY),
        ];
        let decs = [-20, -3, -1, 0, 1, 2, 6, 19, 20, 25];
        let seps: &[(&[u8], &[u8])] = &[
            (b".", b","),
            (b",", b"."),
            (b"", b""),
            (b".", "\u{00a0}".as_bytes()),
            (b"....", b",,,,"),
            (b" dec ", b" sep "),
        ];
        for &num in &nums {
            for &dec in &decs {
                for &(dp, ts) in seps {
                    let expected = number_format(num, dec, dp, ts);
                    let zstr = number_format_into_zstr(num, dec, dp, ts);
                    assert_eq!(
                        zstr.as_bytes(),
                        expected.as_slice(),
                        "number_format_into_zstr mismatch for {num:?} dec={dec}"
                    );
                    let mut zb = ZStrBuilder::new();
                    number_format_into(&mut zb, num, dec, dp, ts);
                    assert_eq!(zb.finish().as_bytes(), expected.as_slice());
                }
            }
        }
    }
}
