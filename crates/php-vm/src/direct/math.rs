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
use php_runtime::Kind;
use php_runtime::{Value, ZArray, ZStr};
use php_stdstr::error::Notices;
use php_stdstr::math;
use php_support::fmt::{number_format_into_zstr, Number as PfmtNumber};

/// `pi()` (ref: `ext/standard/math.c` `PHP_FUNCTION(pi)`).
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
    match (a.kind(), b.kind()) {
        (Kind::Int(base), Kind::Int(exp)) => {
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
                    if let Some(r) = l1.checked_mul(l2) {
                        l1 = r
                    } else {
                        let d = l1 as f64 * l2 as f64;
                        return Some(Value::Float(d * (l2 as f64).powf(i as f64)));
                    }
                } else {
                    i /= 2;
                    if let Some(r) = l2.checked_mul(l2) {
                        l2 = r
                    } else {
                        let d = l2 as f64 * l2 as f64;
                        return Some(Value::Float(l1 as f64 * d.powf(i as f64)));
                    }
                }
            }
            Some(Value::Int(l1))
        }
        (Kind::Int(_) | Kind::Float(_), Kind::Int(_) | Kind::Float(_)) => {
            let x = match a.kind() {
                Kind::Int(i) => *i as f64,
                Kind::Float(f) => *f,
                _ => return None,
            };
            let y = match b.kind() {
                Kind::Int(i) => *i as f64,
                Kind::Float(f) => *f,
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

/// `floatval()` of a scalar (ref: `ext/standard/type.c` `PHP_FUNCTION(floatval)`).
#[allow(clippy::cast_precision_loss)]
fn floatval(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [v] = args else {
        return None;
    };
    Some(Value::Float(match v.kind() {
        Kind::Float(f) => *f,
        Kind::Int(i) => *i as f64,
        Kind::Bool(b) => f64::from(u8::from(*b)),
        Kind::Undef | Kind::Null => 0.0,
        Kind::Str(s) => short_decimal(s.as_bytes()).unwrap_or_else(|| str_to_f64(s.as_bytes())),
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

/// `microtime(true)` (ref: `ext/standard/microtime.c`): the seconds since
/// the epoch to the microsecond, as `gettimeofday()` gives them; the
/// string form is the handler's.
#[allow(clippy::cast_precision_loss)]
fn microtime(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [Kind::Bool(true)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes only into the timespec we own.
    if unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &raw mut ts) } != 0 {
        return None;
    }
    let usec = ts.tv_nsec / 1000;
    Some(Value::Float(ts.tv_sec as f64 + usec as f64 / 1_000_000.0))
}

/// `hrtime()` (ref: `ext/standard/hrtime.c` `PHP_FUNCTION(hrtime)`).
#[allow(clippy::cast_possible_wrap)]
fn hrtime(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let as_number = match *php_runtime::Kinds::of(args).as_slice() {
        [] => false,
        [Kind::Bool(b)] => *b,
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

/// `hebrev()` (ref: `ext/standard/string.c` `PHP_FUNCTION(hebrev)`).
fn hebrev(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (s, max) = match *php_runtime::Kinds::of(args).as_slice() {
        [Kind::Str(s)] => (s, 0),
        [Kind::Str(s), Kind::Int(n)] => (s, *n),
        _ => return None,
    };
    let b = s.as_bytes();
    if b.is_empty() {
        return Some(Value::Str(ZStr::empty()));
    }
    if max == 0 {
        let first = b[0];
        let last = b[b.len() - 1];
        if first != b' '
            && first != b'\t'
            && last != b' '
            && last != b'\t'
            && !last.is_ascii_punctuation()
            && !b
                .iter()
                .any(|&c| (224..=250).contains(&c) || c == b'\n' || c == b'\r')
        {
            return Some(Value::Str(ZStr::new(b)));
        }
    }
    Some(str_value(php_stdstr::transform::hebrev(b, max)))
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
/// `PHP_FUNCTION(decbin)`, `decoct`, `dechex`: `_php_math_longtobase_pwr2`
/// with a shift of 1, 3 and 4).
macro_rules! of_int {
    ($name:ident, $shift:expr) => {
        fn $name(_vm: &Vm, args: &[&Value]) -> Option<Value> {
            let &[Kind::Int(n)] = php_runtime::Kinds::of(args).as_slice() else {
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
/// `PHP_FUNCTION(bindec)`, `hexdec`, `octdec`).
macro_rules! to_number {
    ($name:ident, $f:path) => {
        fn $name(_vm: &Vm, args: &[&Value]) -> Option<Value> {
            let &[Kind::Str(s)] = php_runtime::Kinds::of(args).as_slice() else {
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

/// `base_convert()` (ref: `ext/standard/math.c` `PHP_FUNCTION(base_convert))`:
/// the bases in range and the digits valid, so it gives no notice and
/// throws nothing.
fn base_convert(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let &[Kind::Str(s), Kind::Int(from), Kind::Int(to)] = php_runtime::Kinds::of(args).as_slice()
    else {
        return None;
    };
    let mut buf = [0u8; 64];
    if let Some(start) = math::base_convert_fast(s.as_bytes(), *from, *to, &mut buf) {
        return Some(Value::Str(ZStr::new(&buf[start..])));
    }
    let mut notices = Notices::new();
    let r = math::base_convert(s.as_bytes(), *from, *to, &mut notices).ok()?;
    if !notices.is_empty() {
        return None;
    }
    Some(str_value(r))
}

/// The `$binary` argument of the digest functions: `true` for the raw
/// bytes, `false` (or absent) for the hex form.
///
/// Observability invariant: `ZStr::build` allocates a fresh `rc == 1` string
/// (matching C's `zend_string_alloc` / `RETURN_NEW_STR`), and lowercase hex
/// output (`0-9a-f`) is guaranteed valid ASCII/UTF-8 so `mark_valid_utf8()` is
/// always sound (`F_LOWER` is internal to `php-runtime` and not publicly
/// exposed on `ZStr`).
fn digest(raw: &[u8], binary: Option<&&Value>) -> Option<Value> {
    match binary.map(|v| v.kind()) {
        None | Some(Kind::Bool(false)) => {
            let s = ZStr::build(raw.len() * 2, |out| php_hash::bin2hex_into(raw, out));
            s.mark_valid_utf8();
            Some(Value::Str(s))
        }
        Some(Kind::Bool(true)) => Some(Value::Str(ZStr::new(raw))),
        Some(_) => None,
    }
}

/// `md5()` of a string (ref: `ext/standard/md5.c` `PHP_FUNCTION(md5)`).
fn md5(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (Kind::Str(s), rest @ ([] | [_])) = ((*args.first()?).kind(), args.get(1..)?) else {
        return None;
    };
    digest(&php_hash::md5(s.as_bytes()), rest.first())
}

/// `sha1()` of a string (ref: `ext/standard/sha1.c` `PHP_FUNCTION(sha1)`).
fn sha1(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (Kind::Str(s), rest @ ([] | [_])) = ((*args.first()?).kind(), args.get(1..)?) else {
        return None;
    };
    digest(&php_hash::sha1(s.as_bytes()), rest.first())
}

/// `crc32()` of a string (ref: `ext/standard/crc32.c` `PHP_FUNCTION(crc32)`).
fn crc32(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let &[Kind::Str(s)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    Some(Value::Int(i64::from(php_hash::crc32(s.as_bytes()))))
}

/// `hash()` of two strings, with no options (ref: `ext/hash/hash.c`
/// `PHP_FUNCTION(hash)`): an unknown algorithm throws and a 4th `$options`
/// argument (which may emit diagnostics or errors) is left to the framed call.
///
/// Observability invariant: `args` has 2 or 3 elements with string `$algo` and
/// `$data` and optional bool `$binary` (so ZPP needs no coercion or notices);
/// `php_hash::hash_plain` returns `None` for any unknown algorithm, falling
/// back to the framed call to throw `ValueError`.
fn hash(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (Kind::Str(algo), Kind::Str(data), rest @ ([] | [_])) = (
        (*args.first()?).kind(),
        (*args.get(1)?).kind(),
        args.get(2..)?,
    ) else {
        return None;
    };
    let mut out = [0u8; php_hash::MAX_DIGEST_SIZE];
    let len = php_hash::hash_plain(algo.as_bytes(), data.as_bytes(), &mut out)?;
    digest(&out[..len], rest.first())
}

/// `hash_hmac()` of three strings (ref: `ext/hash/hash.c`
/// `PHP_FUNCTION(hash_hmac)`): an unknown or non-cryptographic algorithm
/// throws `ValueError`, which the framed call reports.
///
/// Observability invariant: `args` has 3 or 4 elements with string `$algo`,
/// `$data`, `$key` and optional bool `$binary` (so ZPP needs no coercions);
/// `php_hash::hmac_plain` returns `None` for unknown or non-cryptographic
/// algorithms (such as `crc32*`, `xxh*`, `fnv*`, `adler32`, `joaat`,
/// `murmur3*`), falling back to the framed call to throw the exact
/// `ValueError`.
fn hash_hmac(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (Kind::Str(algo), Kind::Str(data), Kind::Str(key), rest @ ([] | [_])) = (
        (*args.first()?).kind(),
        (*args.get(1)?).kind(),
        (*args.get(2)?).kind(),
        args.get(3..)?,
    ) else {
        return None;
    };
    let mut out = [0u8; php_hash::MAX_DIGEST_SIZE];
    let len = php_hash::hmac_plain(algo.as_bytes(), data.as_bytes(), key.as_bytes(), &mut out)?;
    digest(&out[..len], rest.first())
}

/// The most decimals, and the longest separator, `number_format()` is
/// answered for here (the rest allocates unboundedly: the handler path
/// checks the memory limit).
const NUMBER_FORMAT_DECIMALS: i64 = 100;
const NUMBER_FORMAT_SEP: usize = 16;

/// A separator argument: absent or `null` is the default.
fn separator<'a>(arg: Option<&&'a Value>, default: &'a [u8]) -> Option<&'a [u8]> {
    match arg.map(|v| v.kind()) {
        None | Some(Kind::Null) => Some(default),
        Some(Kind::Str(s)) if s.len() <= NUMBER_FORMAT_SEP => Some(s.as_bytes()),
        Some(_) => None,
    }
}

/// `number_format()` of an int or float (ref: `ext/standard/math.c`
/// `PHP_FUNCTION(number_format)`); a `null` separator is the default.
fn number_format(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !(1..=4).contains(&args.len()) {
        return None;
    }
    let num = match args[0].kind() {
        Kind::Int(i) => PfmtNumber::Int(*i),
        Kind::Float(f) => PfmtNumber::Float(*f),
        _ => return None,
    };
    let dec = match args.get(1).map(|v| v.kind()) {
        None => 0,
        Some(Kind::Int(d)) if (-NUMBER_FORMAT_DECIMALS..=NUMBER_FORMAT_DECIMALS).contains(d) => {
            i32::try_from(*d).ok()?
        }
        Some(_) => return None,
    };
    let dec_point = separator(args.get(2), b".")?;
    let thousands = separator(args.get(3), b",")?;
    Some(Value::Str(number_format_into_zstr(
        num, dec, dec_point, thousands,
    )))
}

/// The float of an int or float argument (`Z_PARAM_DOUBLE` of a value that
/// needs no coercion notice).
#[allow(clippy::cast_precision_loss)]
fn num_f64(v: &Value) -> Option<f64> {
    match v.kind() {
        Kind::Float(f) => Some(*f),
        Kind::Int(i) => Some(*i as f64),
        _ => None,
    }
}

/// `intdiv()` of two ints; the division by zero and `PHP_INT_MIN / -1`
/// throw, so the framed call answers them (ref: `ext/standard/math.c`
/// `PHP_FUNCTION(intdiv)`).
fn intdiv(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let &[Kind::Int(a), Kind::Int(b)] = php_runtime::Kinds::of(args).as_slice() else {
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

/// `is_numeric()` (ref: `ext/standard/type.c` `PHP_FUNCTION(is_numeric)`).
pub(crate) fn is_numeric(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [v] = args else {
        return None;
    };
    Some(Value::Bool(match v.kind() {
        Kind::Int(_) | Kind::Float(_) => true,
        Kind::Str(s) => php_runtime::numeric::is_numeric(s.as_bytes()),
        Kind::Undef | Kind::Null | Kind::Bool(_) | Kind::Array(_) => false,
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
    (b"microtime", microtime),
    (b"hebrev", hebrev),
];

#[cfg(test)]
mod tests {
    use super::pow2_digits;
    use php_runtime::Value;
    #[allow(unused_imports)]
    use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};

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
        let s = |v: Value| match v.into_owned() {
            Owned::Str(z) => String::from_utf8(z.as_bytes().to_vec()).unwrap(),
            _ => panic!("not a string"),
        };
        for (n, bin, oct, hex) in cases {
            assert_eq!(s(pow2_digits(n, 1)), bin);
            assert_eq!(s(pow2_digits(n, 3)), oct);
            assert_eq!(s(pow2_digits(n, 4)), hex);
        }
    }
}
