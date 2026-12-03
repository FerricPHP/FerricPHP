// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct leaf builtins: math, random and number-conversion functions.
//!
//! Not here (their libraries are not dependencies of this crate, or they
//! use state or notices): `ip2long`, `inet_pton`, `bc*`, `gmp_*`, `mt_rand`,
//! `rand`. `getrandmax` and `mt_getrandmax` are in the strings group.

use super::{str_value, Entry};
use crate::vm::Vm;
use php_runtime::numeric::str_to_f64;
use php_runtime::{Value, ZArray, ZStr};
use php_stdstr::error::Notices;
use php_stdstr::math;
use php_support::fmt::{number_format as number_format_bytes, Number as PfmtNumber};

/// `pi()` (ref: `ext/standard/math.c` PHP_FUNCTION(pi)).
fn pi(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    args.is_empty()
        .then_some(Value::Float(std::f64::consts::PI))
}

/// `pow()` of ints and floats (ref: `Zend/zend_operators.c` `pow_function`);
/// a base of 0 with a negative exponent is deprecated, so the framed call
/// answers it.
#[allow(clippy::cast_precision_loss)]
fn pow(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [a, b] = args else {
        return None;
    };
    match (*a, *b) {
        (Value::Int(base), Value::Int(exp)) => {
            if *exp < 0 {
                if *base == 0 {
                    return None;
                }
                return Some(Value::Float((*base as f64).powf(*exp as f64)));
            }
            let (mut l1, mut l2, mut i) = (1i64, *base, *exp);
            if i == 0 {
                return Some(Value::Int(1));
            } else if l2 == 0 {
                return Some(Value::Int(0));
            }
            while i >= 1 {
                if i % 2 != 0 {
                    i -= 1;
                    match l1.checked_mul(l2) {
                        Some(r) => l1 = r,
                        None => {
                            let d = l1 as f64 * l2 as f64;
                            return Some(Value::Float(d * (l2 as f64).powf(i as f64)));
                        }
                    }
                } else {
                    i /= 2;
                    match l2.checked_mul(l2) {
                        Some(r) => l2 = r,
                        None => {
                            let d = l2 as f64 * l2 as f64;
                            return Some(Value::Float(l1 as f64 * d.powf(i as f64)));
                        }
                    }
                }
            }
            Some(Value::Int(l1))
        }
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
            let x = match a {
                Value::Int(i) => *i as f64,
                Value::Float(f) => *f,
                _ => return None,
            };
            let y = match b {
                Value::Int(i) => *i as f64,
                Value::Float(f) => *f,
                _ => return None,
            };
            if x == 0.0 && y < 0.0 {
                return None;
            }
            Some(Value::Float(x.powf(y)))
        }
        _ => None,
    }
}

/// `floatval()` of a scalar (ref: `ext/standard/type.c` PHP_FUNCTION(floatval)).
#[allow(clippy::cast_precision_loss)]
fn floatval(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [v] = args else {
        return None;
    };
    Some(Value::Float(match v {
        Value::Float(f) => *f,
        Value::Int(i) => *i as f64,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Null => 0.0,
        Value::Str(s) => short_decimal(s.as_bytes()).unwrap_or_else(|| str_to_f64(s.as_bytes())),
        _ => return None,
    }))
}

/// A string of at most 15 digits, one of them optionally after a point,
/// then anything that is not a digit or an exponent: its value, exact
/// because the mantissa and the power of ten both fit a double. `None`
/// for any other shape.
#[allow(clippy::cast_precision_loss)]
fn short_decimal(s: &[u8]) -> Option<f64> {
    const POW10: [f64; 16] = [
        1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
    ];
    if !s.first()?.is_ascii_digit() {
        return None;
    }
    let (mut mant, mut digits, mut frac) = (0u64, 0usize, None::<usize>);
    for &c in s {
        if c.is_ascii_digit() {
            digits += 1;
            if digits > 15 {
                return None;
            }
            mant = mant * 10 + u64::from(c - b'0');
            if let Some(f) = frac.as_mut() {
                *f += 1;
            }
        } else if c == b'.' && frac.is_none() {
            frac = Some(0);
        } else if matches!(c, b'e' | b'E') {
            return None;
        } else {
            break;
        }
    }
    Some(mant as f64 / POW10[frac.unwrap_or(0)])
}

/// `hrtime()` (ref: `ext/standard/hrtime.c` PHP_FUNCTION(hrtime)).
#[allow(clippy::cast_possible_wrap)]
fn hrtime(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let as_number = match args {
        [] => false,
        [Value::Bool(b)] => *b,
        _ => return None,
    };
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes only into the timespec we own.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut ts) };
    let (sec, nsec) = (
        u64::try_from(ts.tv_sec).unwrap_or(0),
        u64::try_from(ts.tv_nsec).unwrap_or(0),
    );
    Some(if as_number {
        Value::Int((sec * 1_000_000_000 + nsec) as i64)
    } else {
        Value::Array(ZArray::from_values([
            Value::Int(sec as i64),
            Value::Int(nsec as i64),
        ]))
    })
}

/// `hebrev()` (ref: `ext/standard/string.c` PHP_FUNCTION(hebrev)).
fn hebrev(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (s, max) = match args {
        [Value::Str(s)] => (s, 0),
        [Value::Str(s), Value::Int(n)] => (s, *n),
        _ => return None,
    };
    Some(str_value(php_stdstr::transform::hebrev(s.as_bytes(), max)))
}

/// `_php_math_longtobase_pwr2`: the digits of `n` (as unsigned, so a
/// negative number gives its two's complement) in base `1 << shift`,
/// written from the end of a stack buffer by shifts and masks, then made
/// one string (in the handle itself for up to seven digits).
fn pow2_digits(n: i64, shift: u32) -> Value {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut buf = [0u8; 64];
    let mut i = buf.len();
    let mut v = u64::from_ne_bytes(n.to_ne_bytes());
    let mask = (1u64 << shift) - 1;
    loop {
        i -= 1;
        // `v & mask` is below 16 for every shift used (1, 3, 4).
        buf[i] = DIGITS[usize::try_from(v & mask).unwrap_or(0)];
        v >>= shift;
        if v == 0 {
            break;
        }
    }
    Value::Str(ZStr::from(&buf[i..]))
}

/// A function of one int that gives a string (ref: `ext/standard/math.c`
/// PHP_FUNCTION(decbin), `decoct`, `dechex`: `_php_math_longtobase_pwr2`
/// with a shift of 1, 3 and 4).
macro_rules! of_int {
    ($name:ident, $shift:expr) => {
        fn $name(_vm: &Vm, args: &[&Value]) -> Option<Value> {
            let [Value::Int(n)] = args else {
                return None;
            };
            Some(pow2_digits(*n, $shift))
        }
    };
}

of_int!(decbin, 1);
of_int!(decoct, 3);
of_int!(dechex, 4);

/// A function of one string that gives an int or float, when it gives no
/// notice and throws nothing (ref: `ext/standard/math.c`
/// PHP_FUNCTION(bindec), `hexdec`, `octdec`).
macro_rules! to_number {
    ($name:ident, $f:path) => {
        fn $name(_vm: &Vm, args: &[&Value]) -> Option<Value> {
            let [Value::Str(s)] = args else {
                return None;
            };
            let mut notices = Notices::new();
            let n = $f(s.as_bytes(), &mut notices).ok()?;
            if !notices.is_empty() {
                return None;
            }
            Some(match n {
                math::Number::Int(i) => Value::Int(i),
                math::Number::Float(f) => Value::Float(f),
            })
        }
    };
}

to_number!(bindec, math::bindec);
to_number!(hexdec, math::hexdec);
to_number!(octdec, math::octdec);

/// `base_convert()` (ref: `ext/standard/math.c` PHP_FUNCTION(base_convert)):
/// the bases in range and the digits valid, so it gives no notice and
/// throws nothing.
fn base_convert(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [Value::Str(s), Value::Int(from), Value::Int(to)] = args else {
        return None;
    };
    let mut notices = Notices::new();
    let r = math::base_convert(s.as_bytes(), *from, *to, &mut notices).ok()?;
    if !notices.is_empty() {
        return None;
    }
    Some(str_value(r))
}

/// The `$binary` argument of the digest functions: `true` for the raw
/// bytes, `false` (or absent) for the hex form.
fn digest(raw: &[u8], binary: Option<&&Value>) -> Option<Value> {
    match binary {
        None | Some(Value::Bool(false)) => {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            Some(Value::Str(ZStr::build(raw.len() * 2, |out| {
                for (pair, &b) in out.chunks_exact_mut(2).zip(raw) {
                    pair[0] = HEX[usize::from(b >> 4)];
                    pair[1] = HEX[usize::from(b & 15)];
                }
            })))
        }
        Some(Value::Bool(true)) => Some(Value::Str(ZStr::new(raw))),
        Some(_) => None,
    }
}

/// `md5()` of a string (ref: `ext/standard/md5.c` PHP_FUNCTION(md5)).
fn md5(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (Value::Str(s), rest @ ([] | [_])) = (*args.first()?, args.get(1..)?) else {
        return None;
    };
    digest(&php_hash::md5(s.as_bytes()), rest.first())
}

/// `sha1()` of a string (ref: `ext/standard/sha1.c` PHP_FUNCTION(sha1)).
fn sha1(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (Value::Str(s), rest @ ([] | [_])) = (*args.first()?, args.get(1..)?) else {
        return None;
    };
    digest(&php_hash::sha1(s.as_bytes()), rest.first())
}

/// `crc32()` of a string (ref: `ext/standard/crc32.c` PHP_FUNCTION(crc32)).
fn crc32(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [Value::Str(s)] = args else {
        return None;
    };
    Some(Value::Int(i64::from(php_hash::crc32(s.as_bytes()))))
}

/// `hash()` of two strings, with no options (ref: `ext/hash/hash.c`
/// PHP_FUNCTION(hash)): an unknown algorithm throws and an algorithm
/// that reports a diagnostic is left to the framed call.
fn hash(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (Value::Str(algo), Value::Str(data), rest @ ([] | [_])) =
        (*args.first()?, *args.get(1)?, args.get(2..)?)
    else {
        return None;
    };
    let mut out = [0u8; php_hash::MAX_DIGEST_SIZE];
    let len = php_hash::hash_plain(algo.as_bytes(), data.as_bytes(), &mut out)?;
    digest(&out[..len], rest.first())
}

/// `hash_hmac()` of three strings (ref: `ext/hash/hash.c`
/// PHP_FUNCTION(hash_hmac)): an algorithm that is not a cryptographic
/// hash throws, which the framed call reports.
fn hash_hmac(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (Value::Str(algo), Value::Str(data), Value::Str(key), rest @ ([] | [_])) =
        (*args.first()?, *args.get(1)?, *args.get(2)?, args.get(3..)?)
    else {
        return None;
    };
    let mac = php_hash::hash_hmac(algo.as_bytes(), data.as_bytes(), key.as_bytes()).ok()?;
    digest(&mac, rest.first())
}

/// The most decimals, and the longest separator, `number_format()` is
/// answered for here (the rest allocates unboundedly: the handler path
/// checks the memory limit).
const NUMBER_FORMAT_DECIMALS: i64 = 100;
const NUMBER_FORMAT_SEP: usize = 16;

/// A separator argument: absent or `null` is the default.
fn separator<'a>(arg: Option<&&'a Value>, default: &'a [u8]) -> Option<&'a [u8]> {
    match arg {
        None | Some(Value::Null) => Some(default),
        Some(Value::Str(s)) if s.len() <= NUMBER_FORMAT_SEP => Some(s.as_bytes()),
        Some(_) => None,
    }
}

/// `number_format()` of an int or float (ref: `ext/standard/math.c`
/// PHP_FUNCTION(number_format)); a `null` separator is the default.
fn number_format(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !(1..=4).contains(&args.len()) {
        return None;
    }
    let num = match args[0] {
        Value::Int(i) => PfmtNumber::Int(*i),
        Value::Float(f) => PfmtNumber::Float(*f),
        _ => return None,
    };
    let dec = match args.get(1) {
        None => 0,
        Some(Value::Int(d)) if (-NUMBER_FORMAT_DECIMALS..=NUMBER_FORMAT_DECIMALS).contains(d) => {
            i32::try_from(*d).ok()?
        }
        Some(_) => return None,
    };
    let dec_point = separator(args.get(2), b".")?;
    let thousands = separator(args.get(3), b",")?;
    Some(str_value(number_format_bytes(
        num, dec, dec_point, thousands,
    )))
}

/// The float of an int or float argument (`Z_PARAM_DOUBLE` of a value that
/// needs no coercion notice).
#[allow(clippy::cast_precision_loss)]
fn num_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Float(f) => Some(*f),
        Value::Int(i) => Some(*i as f64),
        _ => None,
    }
}

/// `intdiv()` of two ints; the division by zero and `PHP_INT_MIN / -1`
/// throw, so the framed call answers them (ref: `ext/standard/math.c`
/// PHP_FUNCTION(intdiv)).
fn intdiv(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [Value::Int(a), Value::Int(b)] = args else {
        return None;
    };
    a.checked_div(*b).map(Value::Int)
}

/// `fdiv()`, `fmod()`, `fpow()` and `hypot()` of ints and floats (ref:
/// `ext/standard/math.c`).
macro_rules! of_two_floats {
    ($name:ident, $f:expr) => {
        fn $name(_vm: &Vm, args: &[&Value]) -> Option<Value> {
            let [a, b] = args else {
                return None;
            };
            let f: fn(f64, f64) -> f64 = $f;
            Some(Value::Float(f(num_f64(a)?, num_f64(b)?)))
        }
    };
}

of_two_floats!(fdiv, |a, b| a / b);
of_two_floats!(fmod, math::fmod);
of_two_floats!(fpow, math::fpow);
of_two_floats!(hypot, math::hypot);

/// `is_numeric()` (ref: `ext/standard/type.c` PHP_FUNCTION(is_numeric)).
fn is_numeric(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [v] = args else {
        return None;
    };
    Some(Value::Bool(match v {
        Value::Int(_) | Value::Float(_) => true,
        Value::Str(s) => php_runtime::numeric::is_numeric(s.as_bytes()),
        Value::Null | Value::Bool(_) | Value::Array(_) => false,
        _ => return None,
    }))
}

pub(super) const ENTRIES: &[Entry] = &[
    (b"pi", pi),
    (b"pow", pow),
    (b"floatval", floatval),
    (b"decbin", decbin),
    (b"decoct", decoct),
    (b"dechex", dechex),
    (b"bindec", bindec),
    (b"hexdec", hexdec),
    (b"octdec", octdec),
    (b"base_convert", base_convert),
    (b"md5", md5),
    (b"sha1", sha1),
    (b"crc32", crc32),
    (b"hash", hash),
    (b"hash_hmac", hash_hmac),
    (b"number_format", number_format),
    (b"intdiv", intdiv),
    (b"fdiv", fdiv),
    (b"fmod", fmod),
    (b"fpow", fpow),
    (b"hypot", hypot),
    (b"is_numeric", is_numeric),
    (b"date_format", super::date::date_format),
    (b"date_timestamp_get", super::date::date_timestamp_get),
    (b"date_offset_get", super::date::date_offset_get),
    (b"date_modify", super::date::date_modify),
    (b"date_add", super::date::date_add),
    (b"date_sub", super::date::date_sub),
    (b"hrtime", hrtime),
    (b"hebrev", hebrev),
];

#[cfg(test)]
mod tests {
    use super::pow2_digits;
    use php_runtime::Value;

    /// `decbin()`, `decoct()`, `dechex()` as `/usr/bin/php8.5` gives them
    /// for 0, 5, -1, 255, `PHP_INT_MAX` and `PHP_INT_MIN`.
    #[test]
    fn power_of_two_bases_match_php() {
        let cases: [(i64, &str, &str, &str); 6] = [
            (0, "0", "0", "0"),
            (5, "101", "5", "5"),
            (
                -1,
                "1111111111111111111111111111111111111111111111111111111111111111",
                "1777777777777777777777",
                "ffffffffffffffff",
            ),
            (255, "11111111", "377", "ff"),
            (
                i64::MAX,
                "111111111111111111111111111111111111111111111111111111111111111",
                "777777777777777777777",
                "7fffffffffffffff",
            ),
            (
                i64::MIN,
                "1000000000000000000000000000000000000000000000000000000000000000",
                "1000000000000000000000",
                "8000000000000000",
            ),
        ];
        let s = |v: Value| match v {
            Value::Str(z) => String::from_utf8(z.as_bytes().to_vec()).unwrap(),
            _ => panic!("not a string"),
        };
        for (n, bin, oct, hex) in cases {
            assert_eq!(s(pow2_digits(n, 1)), bin);
            assert_eq!(s(pow2_digits(n, 3)), oct);
            assert_eq!(s(pow2_digits(n, 4)), hex);
        }
    }
}
