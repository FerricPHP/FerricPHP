// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Allocation-free fast paths for the procedural `bc*()` functions on small
//! operands (ref: ext/bcmath/libbcmath/src/{str2num,add,sub,multiply,div,
//! raise,raisemod,compare}.c).
//!
//! Operands whose significant digits fit a `u64` are computed with native
//! `u64` arithmetic (a product in the exact `u128`); up to [`MAX_DIGITS`]
//! digits take the `u128` path. The result is a [`SmallOut`], which the
//! caller writes straight into its own exactly sized buffer. Every
//! function returns `None` for anything unusual (malformed operand, a
//! division by zero, too many digits, an overflow, a negative exponent, a
//! large scale), and the caller then takes the general `BcNum` path, which
//! produces the errors. Results are the exact value libbcmath computes: the
//! exact result truncated to `scale` digits, printed like `bc_num2str_ex`.

// The fast paths are inlined into the direct `bc*()` leaves, which their
// instruction counts were measured with; the short names follow the C
// operands (`n1`, `n2`, scale, exponent, modulus).
#![allow(clippy::inline_always, clippy::many_single_char_names)]
// Every narrowing cast below is bounded by the digit limits.
#![allow(clippy::cast_possible_truncation)]

/// Most significant digits (integer digits without leading zeros plus
/// fractional digits without trailing zeros) a fast-path operand may have.
const MAX_DIGITS: usize = 30;
/// Largest `$scale` the fast path prints.
const MAX_SCALE: usize = 48;

const POW10: [u128; 39] = {
    let mut t = [1u128; 39];
    let mut i = 1;
    while i < 39 {
        t[i] = t[i - 1] * 10;
        i += 1;
    }
    t
};

/// Powers of ten that fit a `u64` (`10^0` ..= `10^19`).
const POW10_64: [u64; 20] = {
    let mut t = [1u64; 20];
    let mut i = 1;
    while i < 20 {
        t[i] = t[i - 1] * 10;
        i += 1;
    }
    t
};

/// A formatted result that is not yet written out: the digits of an
/// integer plus where the decimal point goes. The caller sizes its own
/// buffer from [`SmallOut::len`] and has [`SmallOut::write_to`] fill it, so
/// the text is produced exactly once, in place.
#[derive(Clone, Copy, Debug)]
pub struct SmallOut {
    mag: u128,
    neg: bool,
    /// Fractional digits `mag` carries (at most `scale`).
    mag_scale: u8,
    /// Fractional digits printed.
    scale: u8,
    /// Digits written from `mag`: at least `mag_scale + 1`, zero-padded.
    total: u8,
    /// Bytes of the formatted number.
    len: u8,
}

impl SmallOut {
    /// `±mag / 10^mag_scale` printed at `scale` fractional digits
    /// (truncating), dropping the sign of a value that prints as zero
    /// (`bc_num2str_ex`).
    #[inline(always)]
    fn new(neg: bool, mag: u128, mag_scale: usize, scale: usize) -> Option<SmallOut> {
        if scale > MAX_SCALE {
            return None;
        }
        let (mag, mag_scale) = if mag_scale > scale {
            (scale_down(mag, mag_scale - scale), scale)
        } else {
            (mag, mag_scale)
        };
        let nd = match u64::try_from(mag) {
            Ok(m) => (m | 1).ilog10() as usize + 1,
            Err(_) => mag.ilog10() as usize + 1,
        };
        let neg = neg && mag != 0;
        let total = nd.max(mag_scale + 1);
        let len = usize::from(neg) + total + if scale > 0 { 1 + scale - mag_scale } else { 0 };
        Some(SmallOut {
            mag,
            neg,
            mag_scale: mag_scale as u8,
            scale: scale as u8,
            total: u8::try_from(total).ok()?,
            len: u8::try_from(len).ok()?,
        })
    }

    /// Bytes of the formatted number.
    #[inline(always)]
    pub fn len(&self) -> usize {
        usize::from(self.len)
    }

    /// Never true: a number prints at least one digit.
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Writes the formatted number into `buf`, which must be exactly
    /// [`len`](Self::len) bytes.
    #[inline]
    pub fn write_to(&self, buf: &mut [u8]) {
        let len = self.len();
        let buf = &mut buf[..len];
        let ms = usize::from(self.mag_scale);
        let scale = usize::from(self.scale);
        let total = usize::from(self.total);
        let mut pos = len;
        if scale > ms {
            pos -= scale - ms;
            buf[pos..].fill(b'0');
        }
        if self.neg {
            buf[0] = b'-';
        }
        if let Ok(mut x) = u64::try_from(self.mag) {
            place(buf, &mut pos, ms, total, scale, || {
                let d = (x % 10) as u8;
                x /= 10;
                b'0' + d
            });
        } else {
            let mut tmp = [0u8; 40];
            let start = write_digits(self.mag, &mut tmp);
            let mut i = tmp.len();
            place(buf, &mut pos, ms, total, scale, || {
                if i > start {
                    i -= 1;
                    tmp[i]
                } else {
                    b'0'
                }
            });
        }
    }
}

/// Writes `total` digits from `next` (least significant first) right to
/// left from `pos`, the decimal point after the `ms` fractional ones.
#[inline(always)]
fn place(
    buf: &mut [u8],
    pos: &mut usize,
    ms: usize,
    total: usize,
    scale: usize,
    mut next: impl FnMut() -> u8,
) {
    for _ in 0..ms {
        *pos -= 1;
        buf[*pos] = next();
    }
    if scale > 0 {
        *pos -= 1;
        buf[*pos] = b'.';
    }
    for _ in ms..total {
        *pos -= 1;
        buf[*pos] = next();
    }
}

/// The binary operations with a fast path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FastOp {
    /// `bcadd`.
    Add,
    /// `bcsub`.
    Sub,
    /// `bcmul`.
    Mul,
    /// `bcdiv`.
    Div,
    /// `bcmod`.
    Mod,
    /// `bcpow`.
    Pow,
}

/// A parsed operand: sign, all digits as one integer, fractional digit count.
#[derive(Clone, Copy)]
struct Num {
    neg: bool,
    mag: u128,
    scale: usize,
}

/// [`Num`] for a value that fits a `u64`.
#[derive(Clone, Copy)]
struct Num64 {
    neg: bool,
    mag: u64,
    scale: usize,
}

/// [`parse`] in a single pass with `u64` arithmetic: `None` when the string
/// is malformed or does not fit (the caller then tries [`parse`], which
/// also rejects the malformed ones).
#[inline(always)]
fn parse64(s: &[u8]) -> Option<Num64> {
    let (neg, rest) = match s.first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut mag: u64 = 0;
    let mut i = 0;
    while let Some(&b) = rest.get(i) {
        let d = b.wrapping_sub(b'0');
        if d > 9 {
            break;
        }
        mag = mag.checked_mul(10)?.checked_add(u64::from(d))?;
        i += 1;
    }
    let mut scale = 0;
    if i < rest.len() {
        if rest[i] != b'.' {
            return None;
        }
        // Zeros wait until a nonzero digit follows, so trailing ones drop.
        let mut zeros = 0;
        for &b in &rest[i + 1..] {
            let d = b.wrapping_sub(b'0');
            if d > 9 {
                return None;
            }
            if d == 0 {
                zeros += 1;
            } else {
                let shift = zeros + 1;
                mag = mag
                    .checked_mul(*POW10_64.get(shift)?)?
                    .checked_add(u64::from(d))?;
                scale += shift;
                zeros = 0;
            }
        }
    }
    Some(Num64 {
        neg: neg && mag != 0,
        mag,
        scale,
    })
}

/// `mag * 10^e`, or `None` on overflow.
#[inline(always)]
fn scale_up64(mag: u64, e: usize) -> Option<u64> {
    match POW10_64.get(e) {
        Some(&p) => mag.checked_mul(p),
        None if mag == 0 => Some(0),
        None => None,
    }
}

/// `mag / 10^e` (digits truncated).
#[inline(always)]
fn scale_down64(mag: u64, e: usize) -> u64 {
    match POW10_64.get(e) {
        Some(&p) => mag / p,
        None => 0,
    }
}

/// Parses like `bc_str2num` with automatic scale, or `None` when the string
/// is malformed or has too many digits for the fast path.
#[inline]
fn parse(s: &[u8]) -> Option<Num> {
    let (neg, rest) = match s.first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let dot = rest.iter().position(|&b| !b.is_ascii_digit());
    let (int, frac) = match dot {
        None => (rest, &rest[rest.len()..]),
        Some(p) if rest[p] == b'.' => (&rest[..p], &rest[p + 1..]),
        Some(_) => return None,
    };
    if !frac.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut end = frac.len();
    while end > 0 && frac[end - 1] == b'0' {
        end -= 1;
    }
    let frac = &frac[..end];
    let mut skip = 0;
    while skip < int.len() && int[skip] == b'0' {
        skip += 1;
    }
    let int = &int[skip..];
    let mut mag: u128 = 0;
    let mut sig = 0usize;
    for &b in int.iter().chain(frac) {
        let d = b - b'0';
        if sig > 0 || d != 0 {
            sig += 1;
        }
        mag = mag * 10 + u128::from(d);
        if sig > MAX_DIGITS {
            return None;
        }
    }
    Some(Num {
        neg: neg && mag != 0,
        mag,
        scale: frac.len(),
    })
}

/// `mag * 10^e`, or `None` on overflow.
#[inline]
fn scale_up(mag: u128, e: usize) -> Option<u128> {
    if e == 0 {
        Some(mag)
    } else if e < POW10.len() {
        mag.checked_mul(POW10[e])
    } else if mag == 0 {
        Some(0)
    } else {
        None
    }
}

/// `mag / 10^e` (digits truncated).
#[inline(always)]
fn scale_down(mag: u128, e: usize) -> u128 {
    if e == 0 {
        mag
    } else if e >= POW10.len() {
        0
    } else if let Ok(m) = u64::try_from(mag) {
        if e <= 19 {
            u128::from(m / (POW10[e] as u64))
        } else {
            0
        }
    } else {
        mag / POW10[e]
    }
}

/// Writes the decimal digits of `n` right-aligned in `tmp`; returns the
/// index of the first digit.
#[inline]
fn write_digits(mut n: u128, tmp: &mut [u8; 40]) -> usize {
    const E19: u128 = 10_000_000_000_000_000_000;
    let mut i = 40;
    while n > u128::from(u64::MAX) {
        let r = (n % E19) as u64;
        n /= E19;
        let mut x = r;
        for _ in 0..19 {
            i -= 1;
            tmp[i] = b'0' + (x % 10) as u8;
            x /= 10;
        }
    }
    let mut x = n as u64;
    loop {
        i -= 1;
        tmp[i] = b'0' + (x % 10) as u8;
        x /= 10;
        if x == 0 {
            break;
        }
    }
    i
}

/// `bcadd`, `bcsub`, `bcmul`, `bcdiv`, `bcmod` and `bcpow` on small
/// operands.
#[inline]
pub fn binary(op: FastOp, a: &[u8], b: &[u8], scale: usize) -> Option<SmallOut> {
    if scale > MAX_SCALE {
        return None;
    }
    if let (Some(x), Some(y)) = (parse64(a), parse64(b)) {
        if let Some(r) = binary64(op, x, y, scale) {
            return Some(r);
        }
    }
    binary_wide(op, a, b, scale)
}

/// [`binary`] on operands of at most 19 digits, in `u64` arithmetic (a
/// product is the exact `u128`); `None` when a step overflows.
#[inline(always)]
fn binary64(op: FastOp, x: Num64, y: Num64, scale: usize) -> Option<SmallOut> {
    match op {
        FastOp::Add | FastOp::Sub => {
            let ynf = if op == FastOp::Sub { !y.neg } else { y.neg };
            let ynf = ynf && y.mag != 0;
            let s = x.scale.max(y.scale);
            let m1 = scale_up64(x.mag, s - x.scale)?;
            let m2 = scale_up64(y.mag, s - y.scale)?;
            let (neg, mag) = if x.neg == ynf {
                (x.neg, m1.checked_add(m2)?)
            } else if m1 >= m2 {
                (x.neg, m1 - m2)
            } else {
                (ynf, m2 - m1)
            };
            SmallOut::new(neg, u128::from(mag), s, scale)
        }
        FastOp::Mul => {
            let mag = u128::from(x.mag) * u128::from(y.mag);
            SmallOut::new(x.neg != y.neg, mag, x.scale + y.scale, scale)
        }
        FastOp::Div => {
            let num = scale_up64(x.mag, scale + y.scale)?;
            let den = scale_up64(y.mag, x.scale)?;
            if den == 0 {
                return None;
            }
            SmallOut::new(x.neg != y.neg, u128::from(num / den), scale, scale)
        }
        FastOp::Mod => {
            let s = x.scale.max(y.scale);
            let m1 = scale_up64(x.mag, s - x.scale)?;
            let m2 = scale_up64(y.mag, s - y.scale)?;
            if m2 == 0 {
                return None;
            }
            SmallOut::new(x.neg, u128::from(m1 % m2), s, scale)
        }
        FastOp::Pow => {
            if y.scale != 0 || y.neg || y.mag > 128 {
                return None;
            }
            let e = y.mag as u32;
            let p = x.mag.checked_pow(e)?;
            SmallOut::new(
                x.neg && e & 1 == 1,
                u128::from(p),
                x.scale * e as usize,
                scale,
            )
        }
    }
}

/// [`binary`] on operands of up to [`MAX_DIGITS`] significant digits, in
/// `u128` arithmetic.
fn binary_wide(op: FastOp, a: &[u8], b: &[u8], scale: usize) -> Option<SmallOut> {
    let x = parse(a)?;
    let y = parse(b)?;
    match op {
        FastOp::Add | FastOp::Sub => {
            let ynf = if op == FastOp::Sub { !y.neg } else { y.neg };
            let ynf = ynf && y.mag != 0;
            let s = x.scale.max(y.scale);
            let m1 = scale_up(x.mag, s - x.scale)?;
            let m2 = scale_up(y.mag, s - y.scale)?;
            let (neg, mag) = if x.neg == ynf {
                (x.neg, m1.checked_add(m2)?)
            } else if m1 >= m2 {
                (x.neg, m1 - m2)
            } else {
                (ynf, m2 - m1)
            };
            SmallOut::new(neg, mag, s, scale)
        }
        FastOp::Mul => {
            let mag = x.mag.checked_mul(y.mag)?;
            SmallOut::new(x.neg != y.neg, mag, x.scale + y.scale, scale)
        }
        FastOp::Div => {
            if y.mag == 0 {
                return None;
            }
            let num = scale_up(x.mag, scale + y.scale)?;
            let den = scale_up(y.mag, x.scale)?;
            SmallOut::new(x.neg != y.neg, num / den, scale, scale)
        }
        FastOp::Mod => {
            if y.mag == 0 {
                return None;
            }
            let s = x.scale.max(y.scale);
            let m1 = scale_up(x.mag, s - x.scale)?;
            let m2 = scale_up(y.mag, s - y.scale)?;
            SmallOut::new(x.neg, m1 % m2, s, scale)
        }
        FastOp::Pow => {
            if y.scale != 0 || y.neg || y.mag > 128 {
                return None;
            }
            let e = y.mag as u32;
            let p = x.mag.checked_pow(e)?;
            SmallOut::new(x.neg && e & 1 == 1, p, x.scale * e as usize, scale)
        }
    }
}

/// `bcpowmod` on small integer operands.
pub fn powmod(base: &[u8], expo: &[u8], modulus: &[u8], scale: usize) -> Option<SmallOut> {
    const LIMIT: u128 = 1 << 62;
    if scale > MAX_SCALE {
        return None;
    }
    let b = parse(base)?;
    let e = parse(expo)?;
    let m = parse(modulus)?;
    if b.scale != 0 || e.scale != 0 || e.neg || m.scale != 0 || m.mag == 0 {
        return None;
    }
    if b.mag >= LIMIT || m.mag >= LIMIT || e.mag > u128::from(u64::MAX) {
        return None;
    }
    if m.mag == 1 {
        return SmallOut::new(false, 0, 0, scale);
    }
    // (Both are below `LIMIT`.)
    let md = i128::try_from(m.mag).ok()?;
    let mut power = i128::try_from(b.mag).ok()?;
    if b.neg {
        power = -power;
    }
    let mut temp: i128 = 1;
    let mut ex = e.mag as u64;
    while ex != 0 {
        if ex & 1 == 1 {
            temp = (temp * power) % md;
        }
        power = (power * power) % md;
        ex >>= 1;
    }
    SmallOut::new(temp < 0, temp.unsigned_abs(), 0, scale)
}

/// `bcsqrt` on a small non-negative operand: libbcmath's Newton iteration
/// (`bc_sqrt`) in `u128` integer arithmetic, with the same truncations and
/// the same scale bookkeeping (those decide when `bc_is_near_zero` stops
/// the loop). Every step is checked, so an overflow, a zero quotient, a
/// negative or malformed operand all give `None` and the general path.
pub fn sqrt(num: &[u8], scale: usize) -> Option<SmallOut> {
    if scale > MAX_SCALE || num.first() == Some(&b'-') {
        return None;
    }
    let x = parse64(num)?;
    if x.mag == 0 {
        return SmallOut::new(false, 0, 0, scale);
    }
    let a = u128::from(x.mag);
    let sa = x.scale;
    let unit = *POW10.get(sa)?;
    let rscale = scale.max(sa);
    // The guess `gm / 10^gs` and the working scale `cs`.
    let (mut gm, mut gs, mut cs) = match a.cmp(&unit) {
        std::cmp::Ordering::Equal => return SmallOut::new(false, 1, 0, scale),
        std::cmp::Ordering::Less => (1u128, 0usize, sa),
        std::cmp::Ordering::Greater => {
            let len = (a / unit).ilog10() as usize + 1;
            (POW10[len / 2], 0, 3)
        }
    };
    for _ in 0..64 {
        // num / guess, truncated to `cs` digits.
        let (qm, qs) = if gm == *POW10.get(gs)? {
            // A divisor of 1 copies the numerator, keeping its own scale.
            let qs = sa.min(cs);
            (a / *POW10.get(sa - qs)?, qs)
        } else if cs + gs >= sa {
            (a.checked_mul(*POW10.get(cs + gs - sa)?)? / gm, cs)
        } else {
            (a / gm.checked_mul(*POW10.get(sa - cs - gs)?)?, cs)
        };
        if qm == 0 {
            return None;
        }
        // (quotient + guess) * 0.5, truncated to `cs` digits.
        let ss = qs.max(gs);
        let sum = qm
            .checked_mul(*POW10.get(ss - qs)?)?
            .checked_add(gm.checked_mul(*POW10.get(ss - gs)?)?)?;
        let full = ss + 1;
        let ps = full.min(cs.max(ss).max(1));
        let half = sum.checked_mul(5)? / *POW10.get(full - ps)?;
        if half == 0 || ps > cs + 1 || gs > cs + 1 {
            return None;
        }
        // `bc_is_near_zero(new - old, cs)`: the difference, cut to `cs`
        // digits, is at most one unit in the last place.
        let ds = ps.max(gs);
        let diff = half
            .checked_mul(*POW10.get(ds - ps)?)?
            .abs_diff(gm.checked_mul(*POW10.get(ds - gs)?)?);
        let near = diff / *POW10.get(ds - ds.min(cs))? <= 1;
        gm = half;
        gs = ps;
        if near {
            if cs < rscale + 1 {
                cs = (cs * 3).min(rscale + 1);
            } else {
                return SmallOut::new(false, gm, gs, scale);
            }
        }
    }
    None
}

/// `bccomp` on small operands: both truncated to `scale` digits, then
/// compared.
#[inline]
pub fn comp(a: &[u8], b: &[u8], scale: usize) -> Option<i64> {
    if let (Some(x), Some(y)) = (parse64(a), parse64(b)) {
        if let Some(r) = comp64(x, y, scale) {
            return Some(r);
        }
    }
    comp_wide(a, b, scale)
}

#[inline(always)]
fn sign_of(ord: std::cmp::Ordering) -> i64 {
    i64::from(ord as i8)
}

/// [`comp`] on operands of at most 19 digits.
#[inline(always)]
fn comp64(x: Num64, y: Num64, scale: usize) -> Option<i64> {
    let trunc = |n: Num64| -> Num64 {
        if n.scale > scale {
            let mag = scale_down64(n.mag, n.scale - scale);
            Num64 {
                neg: n.neg && mag != 0,
                mag,
                scale,
            }
        } else {
            n
        }
    };
    let (x, y) = (trunc(x), trunc(y));
    let s = x.scale.max(y.scale);
    let m1 = scale_up64(x.mag, s - x.scale)?;
    let m2 = scale_up64(y.mag, s - y.scale)?;
    Some(sign_of(match (x.neg, y.neg) {
        (false, true) => std::cmp::Ordering::Greater,
        (true, false) => std::cmp::Ordering::Less,
        (false, false) => m1.cmp(&m2),
        (true, true) => m2.cmp(&m1),
    }))
}

/// [`comp`] on operands of up to [`MAX_DIGITS`] significant digits.
fn comp_wide(a: &[u8], b: &[u8], scale: usize) -> Option<i64> {
    let trunc = |n: Num| -> Num {
        if n.scale > scale {
            let mag = scale_down(n.mag, n.scale - scale);
            Num {
                neg: n.neg && mag != 0,
                mag,
                scale,
            }
        } else {
            n
        }
    };
    let x = trunc(parse(a)?);
    let y = trunc(parse(b)?);
    let s = x.scale.max(y.scale);
    let m1 = scale_up(x.mag, s - x.scale)?;
    let m2 = scale_up(y.mag, s - y.scale)?;
    Some(sign_of(match (x.neg, y.neg) {
        (false, true) => std::cmp::Ordering::Greater,
        (true, false) => std::cmp::Ordering::Less,
        (false, false) => m1.cmp(&m2),
        (true, true) => m2.cmp(&m1),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BcMath;

    fn text(o: SmallOut) -> String {
        let mut v = vec![0u8; o.len()];
        o.write_to(&mut v);
        String::from_utf8(v).expect("ASCII")
    }

    fn fast(op: FastOp, a: &str, b: &str, scale: usize) -> Option<String> {
        binary(op, a.as_bytes(), b.as_bytes(), scale).map(text)
    }

    #[test]
    fn narrow_results() {
        assert_eq!(
            fast(FastOp::Add, "12345.67", "89.12", 2).unwrap(),
            "12434.79"
        );
        assert_eq!(fast(FastOp::Mul, "123.45", "67.89", 2).unwrap(), "8381.02");
        assert_eq!(
            fast(FastOp::Div, "12345.67", "89.12", 4).unwrap(),
            "138.5286"
        );
        assert_eq!(fast(FastOp::Pow, "12", "5", 0).unwrap(), "248832");
        assert_eq!(fast(FastOp::Sub, "1", "1.5", 3).unwrap(), "-0.500");
        assert_eq!(fast(FastOp::Sub, "0.001", "0.001", 3).unwrap(), "0.000");
        assert_eq!(fast(FastOp::Mul, "-0.001", "0.001", 3).unwrap(), "0.000");
        assert_eq!(fast(FastOp::Add, "0.05", "0", 5).unwrap(), "0.05000");
        assert_eq!(fast(FastOp::Mod, "-7", "3", 0).unwrap(), "-1");
    }

    #[test]
    fn wide_results_and_fallbacks() {
        // 20 and 25 digits leave the `u64` path; the 31-digit operand and a
        // division by zero leave the fast path altogether.
        assert_eq!(
            fast(FastOp::Add, "99999999999999999999", "1", 0).unwrap(),
            "100000000000000000000"
        );
        assert_eq!(
            fast(FastOp::Mul, "12345678901234567890", "10", 1).unwrap(),
            "123456789012345678900.0"
        );
        assert_eq!(
            fast(FastOp::Pow, "10", "25", 0).unwrap(),
            "10000000000000000000000000"
        );
        assert!(fast(FastOp::Add, "1234567890123456789012345678901", "1", 0).is_none());
        assert!(fast(FastOp::Div, "1", "0", 0).is_none());
        assert!(fast(FastOp::Mod, "1", "0.0", 0).is_none());
        assert!(fast(FastOp::Add, "1e5", "1", 0).is_none());
        assert!(fast(FastOp::Add, "1.2.3", "1", 0).is_none());
        assert!(fast(FastOp::Pow, "2", "-1", 0).is_none());
    }

    #[test]
    fn agrees_with_general_path() {
        let nums = [
            "0",
            "-0",
            "0.0",
            "1",
            "-1",
            "+7",
            "9",
            "10",
            "100.500",
            "0.05",
            "-0.001",
            "123.456",
            "-98765.4321",
            "007.10",
            ".5",
            "5.",
            "18446744073709551615",
            "18446744073709551616",
            "-9999999999999999999",
            "99999999999999999999",
            "1234567890.123456789012",
            "123456789012345678901234567890",
            "0.000000000000000000000001",
            "-0.00000000000000000001234",
        ];
        let exps = ["0", "1", "2", "3", "7", "20", "64"];
        let bc = BcMath::new();
        for scale in [0usize, 1, 2, 4, 10, 19, 20, 30, 48] {
            let sc = Some(i64::try_from(scale).expect("small"));
            for a in nums {
                for b in nums {
                    let (ab, bb) = (a.as_bytes(), b.as_bytes());
                    let cases = [
                        (FastOp::Add, bc.bcadd(ab, bb, sc)),
                        (FastOp::Sub, bc.bcsub(ab, bb, sc)),
                        (FastOp::Mul, bc.bcmul(ab, bb, sc)),
                        (FastOp::Div, bc.bcdiv(ab, bb, sc)),
                        (FastOp::Mod, bc.bcmod(ab, bb, sc)),
                    ];
                    for (op, want) in cases {
                        if let Some(got) = fast(op, a, b, scale) {
                            assert_eq!(Some(got), want.ok(), "{op:?} {a} {b} scale {scale}");
                        }
                    }
                    let want = bc.bccomp(ab, bb, sc);
                    if let Some(got) = comp(ab, bb, scale) {
                        assert_eq!(Some(got), want.ok(), "comp {a} {b} scale {scale}");
                    }
                }
                for e in exps {
                    if let Some(got) = fast(FastOp::Pow, a, e, scale) {
                        let want = bc.bcpow(a.as_bytes(), e.as_bytes(), sc);
                        assert_eq!(Some(got), want.ok(), "pow {a} {e} scale {scale}");
                    }
                }
            }
        }
    }

    #[test]
    fn sqrt_agrees_with_general_path() {
        let nums = [
            "0",
            "1",
            "1.0",
            "2",
            "3",
            "4",
            "9",
            "10",
            "16",
            "99",
            "100",
            "144",
            "1000000",
            "12345.6789",
            "0.5",
            "0.0001",
            "0.25",
            "0.000000123",
            "2.000001",
            "1.5",
            "123456789012345678",
            "18446744073709551615",
            "0.00000000000000000012",
            "-1",
            "-0",
        ];
        let bc = BcMath::new();
        for scale in [0usize, 1, 2, 3, 4, 5, 8, 10, 15, 19, 20, 30, 48] {
            let sc = Some(i64::try_from(scale).expect("small"));
            for n in nums {
                if let Some(got) = sqrt(n.as_bytes(), scale) {
                    let want = bc.bcsqrt(n.as_bytes(), sc);
                    assert_eq!(Some(text(got)), want.ok(), "sqrt {n} scale {scale}");
                }
            }
        }
        assert_eq!(text(sqrt(b"16", 0).unwrap()), "4");
        assert_eq!(text(sqrt(b"2", 5).unwrap()), "1.41421");
        assert!(sqrt(b"-1", 0).is_none());
    }

    #[test]
    fn fast_path_is_taken_for_small_operands() {
        assert!(parse64(b"12345.67").is_some());
        assert!(parse64(b"18446744073709551615").is_some());
        assert!(parse64(b"18446744073709551616").is_none());
        assert_eq!(parse64(b"1.2300").map(|n| (n.mag, n.scale)), Some((123, 2)));
        assert_eq!(
            parse64(b"-0.0").map(|n| (n.neg, n.mag, n.scale)),
            Some((false, 0, 0))
        );
        assert_eq!(comp(b"1.239", b"1.231", 2), Some(0));
        assert_eq!(comp(b"-1.5", b"1.5", 5), Some(-1));
        assert_eq!(comp(b"100", b"99.999", 3), Some(1));
    }
}
