// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The C library pieces libmagic leans on, with their C-locale semantics:
//! `<ctype.h>` classes, and `strtol`/`strtoul`/`strtoull` (base 0) and
//! `strtod`/`strtof` returning the end index (and `ERANGE`) as C's `endptr`
//! and `errno` would.

/// `isspace()`.
pub(crate) fn isspace(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}
/// `isdigit()`.
pub(crate) fn isdigit(c: u8) -> bool {
    c.is_ascii_digit()
}
/// `isalpha()`.
pub(crate) fn isalpha(c: u8) -> bool {
    c.is_ascii_alphabetic()
}
/// `isalnum()`.
pub(crate) fn isalnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}
/// `isascii()`.
pub(crate) fn isascii(c: u8) -> bool {
    c < 0x80
}
/// `isprint()`.
pub(crate) fn isprint(c: u8) -> bool {
    (0x20..0x7f).contains(&c)
}

fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// The digits of a base-0 integer at `s[i..]`: (negative, magnitude,
/// overflowed, end).  `end == i` when there is no number.
fn scan_int(s: &[u8], i: usize) -> (bool, u64, bool, usize) {
    scan_int_base(s, i, 0)
}

/// [`scan_int`] in `base` (0: by prefix, as `strtoull()`).
fn scan_int_base(s: &[u8], i: usize, radix: u32) -> (bool, u64, bool, usize) {
    let mut p = i;
    while isspace(at(s, p)) {
        p += 1;
    }
    let mut neg = false;
    if matches!(at(s, p), b'+' | b'-') {
        neg = at(s, p) == b'-';
        p += 1;
    }
    let mut base = u64::from(radix);
    if radix == 0 {
        base = 10;
        if at(s, p) == b'0' {
            if matches!(at(s, p + 1), b'x' | b'X') && at(s, p + 2).is_ascii_hexdigit() {
                base = 16;
                p += 2;
            } else {
                base = 8;
            }
        }
    } else if radix == 16
        && at(s, p) == b'0'
        && matches!(at(s, p + 1), b'x' | b'X')
        && at(s, p + 2).is_ascii_hexdigit()
    {
        p += 2;
    }
    let start = p;
    let mut v: u64 = 0;
    let mut over = false;
    loop {
        let c = at(s, p);
        let d = match c {
            b'0'..=b'9' => u64::from(c - b'0'),
            b'a'..=b'z' => u64::from(c - b'a') + 10,
            b'A'..=b'Z' => u64::from(c - b'A') + 10,
            _ => break,
        };
        if d >= base {
            break;
        }
        match v.checked_mul(base).and_then(|x| x.checked_add(d)) {
            Some(x) => v = x,
            None => over = true,
        }
        p += 1;
    }
    if p == start {
        return (false, 0, false, i);
    }
    (neg, v, over, p)
}

/// `strtoull(s + i, &end, 0)`: (value, end, `ERANGE`).
pub(crate) fn strtoull(s: &[u8], i: usize) -> (u64, usize, bool) {
    let (neg, v, over, end) = scan_int(s, i);
    if over {
        return (u64::MAX, end, true);
    }
    (if neg { v.wrapping_neg() } else { v }, end, false)
}

/// `strtoull(s + i, &end, base)`: (value, end, `ERANGE`).
pub(crate) fn strtoull_radix(s: &[u8], i: usize, base: u32) -> (u64, usize, bool) {
    let (neg, v, over, end) = scan_int_base(s, i, base);
    if over {
        return (u64::MAX, end, true);
    }
    (if neg { v.wrapping_neg() } else { v }, end, false)
}

/// `strtoul(s + i, &end, 0)` (64-bit `unsigned long`).
pub(crate) fn strtoul(s: &[u8], i: usize) -> (u64, usize) {
    let (v, end, _) = strtoull(s, i);
    (v, end)
}

/// `strtol(s + i, &end, 0)` (64-bit `long`, clamped as C clamps).
pub(crate) fn strtol(s: &[u8], i: usize) -> (i64, usize) {
    let (neg, v, over, end) = scan_int(s, i);
    let limit = if neg { 1u64 << 63 } else { (1u64 << 63) - 1 };
    if over || v > limit {
        return (if neg { i64::MIN } else { i64::MAX }, end);
    }
    #[allow(clippy::cast_possible_wrap)]
    let r = if neg {
        (v as i64).wrapping_neg()
    } else {
        v as i64
    };
    (r, end)
}

/// The extent of a C floating-point literal at `s[i..]` (after white
/// space): (start, end) of the text `strtod` would consume.
fn scan_float(s: &[u8], i: usize) -> Option<(usize, usize)> {
    let mut p = i;
    while isspace(at(s, p)) {
        p += 1;
    }
    let start = p;
    if matches!(at(s, p), b'+' | b'-') {
        p += 1;
    }
    let lower =
        |k: usize, w: &[u8]| s.len() >= k + w.len() && s[k..k + w.len()].eq_ignore_ascii_case(w);
    if lower(p, b"infinity") {
        return Some((start, p + 8));
    }
    if lower(p, b"inf") {
        return Some((start, p + 3));
    }
    if lower(p, b"nan") {
        return Some((start, p + 3));
    }
    if at(s, p) == b'0' && matches!(at(s, p + 1), b'x' | b'X') {
        let mut q = p + 2;
        let mut digits = 0;
        while at(s, q).is_ascii_hexdigit() {
            q += 1;
            digits += 1;
        }
        if at(s, q) == b'.' {
            q += 1;
            while at(s, q).is_ascii_hexdigit() {
                q += 1;
                digits += 1;
            }
        }
        if digits == 0 {
            return Some((start, p + 1));
        }
        if matches!(at(s, q), b'p' | b'P') {
            let mut r = q + 1;
            if matches!(at(s, r), b'+' | b'-') {
                r += 1;
            }
            if isdigit(at(s, r)) {
                while isdigit(at(s, r)) {
                    r += 1;
                }
                q = r;
            }
        }
        return Some((start, q));
    }
    let mut q = p;
    let mut digits = 0;
    while isdigit(at(s, q)) {
        q += 1;
        digits += 1;
    }
    if at(s, q) == b'.' {
        q += 1;
        while isdigit(at(s, q)) {
            q += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    if matches!(at(s, q), b'e' | b'E') {
        let mut r = q + 1;
        if matches!(at(s, r), b'+' | b'-') {
            r += 1;
        }
        if isdigit(at(s, r)) {
            while isdigit(at(s, r)) {
                r += 1;
            }
            q = r;
        }
    }
    Some((start, q))
}

/// The value of a hexadecimal float literal (`0x1.8p3`).
fn hex_float(t: &[u8]) -> f64 {
    let (neg, t) = match t.first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let t = &t[2..];
    let mut mant = 0f64;
    let mut exp: i32 = 0;
    let mut k = 0;
    let mut frac = false;
    while k < t.len() {
        let c = t[k];
        if c == b'.' {
            frac = true;
        } else if let Some(d) = (c as char).to_digit(16) {
            mant = mant * 16.0 + f64::from(d);
            if frac {
                exp -= 4;
            }
        } else {
            break;
        }
        k += 1;
    }
    if k < t.len() && matches!(t[k], b'p' | b'P') {
        if let Ok(e) = std::str::from_utf8(&t[k + 1..])
            .unwrap_or("0")
            .parse::<i32>()
        {
            exp = exp.saturating_add(e);
        }
    }
    let v = mant * 2f64.powi(exp);
    if neg {
        -v
    } else {
        v
    }
}

/// `strtod(s + i, &end)`: (value, end, `ERANGE`).
pub(crate) fn strtod(s: &[u8], i: usize) -> (f64, usize, bool) {
    let Some((start, end)) = scan_float(s, i) else {
        return (0.0, i, false);
    };
    let t = &s[start..end];
    let body = t.strip_prefix(b"+").unwrap_or(t);
    let v = if body.len() > 2
        && (body[1] == b'x' || body[1] == b'X' || body.get(2) == Some(&b'x'))
        && body.iter().any(|c| *c == b'x' || *c == b'X')
    {
        hex_float(t)
    } else if end == start + 1 && t == b"0" {
        0.0
    } else {
        std::str::from_utf8(body)
            .ok()
            .and_then(|x| x.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    let erange = v.is_infinite() && !body.iter().any(|c| c.eq_ignore_ascii_case(&b'i'));
    (v, end, erange)
}

/// `strtof(s + i, &end)`.
pub(crate) fn strtof(s: &[u8], i: usize) -> (f32, usize, bool) {
    let (d, end, mut erange) = strtod(s, i);
    #[allow(clippy::cast_possible_truncation)]
    let f = d as f32;
    if f.is_infinite() && !d.is_infinite() {
        erange = true;
    }
    (f, end, erange)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_like_c() {
        assert_eq!(strtol(b"0x10", 0), (16, 4));
        assert_eq!(strtol(b"010", 0), (8, 3));
        assert_eq!(strtol(b"-5)", 0), (-5, 2));
        assert_eq!(strtol(b"abc", 0), (0, 0));
        assert_eq!(strtol(b"0xg", 0), (0, 1));
        assert_eq!(strtoull(b"-1", 0), (u64::MAX, 2, false));
        assert!(strtoull(b"99999999999999999999", 0).2);
    }

    #[test]
    fn floats_like_c() {
        assert_eq!(strtod(b"1.5e3x", 0), (1500.0, 5, false));
        assert_eq!(strtod(b"x", 0), (0.0, 0, false));
        assert_eq!(strtod(b"0x1p4", 0).0, 16.0);
    }
}
