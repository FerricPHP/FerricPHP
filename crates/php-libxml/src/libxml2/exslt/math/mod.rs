// Derived from libexslt (libxslt 1.1.45) math.c, through libxml-rs 0.1.0-alpha.60 src/exslt/math/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved.
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! The `math:` functions of libexslt.
//!
//! A node counts with its string value as a number, and one that is none
//! makes the result NaN (`min`, `max`) or empty (`highest`, `lowest`).
//! `math:random` is C's `rand()`, which nothing seeds: the numbers of a
//! process are always the same, as with libexslt.

use super::stack::{arity, generic_error, node_set, silent};
use super::{register, ExsltFunction};
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::{node_string_value, string_to_number, NodeSet, XPathValue};

/// `xmlXPathCastNodeToNumber` of each node.
fn numbers(set: &NodeSet) -> impl Iterator<Item = f64> + '_ {
    set.iter().map(|n| string_to_number(&node_string_value(n)))
}

/// `exsltMathMin` and `exsltMathMax`: `better` says whether the first
/// number replaces the second.
fn extreme(set: &NodeSet, better: fn(f64, f64) -> bool) -> f64 {
    let mut best = f64::NAN;
    for (i, cur) in numbers(set).enumerate() {
        if cur.is_nan() {
            return f64::NAN;
        }
        if i == 0 || better(cur, best) {
            best = cur;
        }
    }
    best
}

fn min_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    if args.len() != 1 {
        generic_error("math:min: invalid number of arguments\n");
        return Err(silent());
    }
    Ok(XPathValue::Number(extreme(node_set(&args[0])?, |a, b| {
        a < b
    })))
}

fn max_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 1)?;
    Ok(XPathValue::Number(extreme(node_set(&args[0])?, |a, b| {
        a > b
    })))
}

/// `exsltMathHighest` and `exsltMathLowest`: the nodes whose number is the
/// extreme one.
fn extreme_nodes(set: &NodeSet, better: fn(f64, f64) -> bool) -> NodeSet {
    let mut out = NodeSet::new();
    let mut best = f64::NAN;
    for (i, (node, cur)) in set.iter().zip(numbers(set)).enumerate() {
        if cur.is_nan() {
            return NodeSet::new();
        }
        if i == 0 || better(cur, best) {
            best = cur;
            out = NodeSet::singleton(node);
        } else if !better(best, cur) {
            out.push(node);
        }
    }
    out
}

fn highest_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 1)?;
    let set = node_set(&args[0])?;
    Ok(XPathValue::NodeSet(extreme_nodes(set, |a, b| a > b)))
}

fn lowest_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 1)?;
    let set = node_set(&args[0])?;
    Ok(XPathValue::NodeSet(extreme_nodes(set, |a, b| a < b)))
}

/// The constants as libexslt writes them out (`SQRRT2` is its name).
fn constant_digits(name: &str) -> Option<&'static str> {
    Some(match name {
        "PI" => "3.1415926535897932384626433832795028841971693993751",
        "E" => "2.71828182845904523536028747135266249775724709369996",
        "SQRRT2" => "1.41421356237309504880168872420969807856967187537694",
        "LN2" => "0.69314718055994530941723212145817656807550013436025",
        "LN10" => "2.30258509299404568402",
        "LOG2E" => "1.4426950408889634074",
        "SQRT1_2" => "0.70710678118654752440",
        _ => return None,
    })
}

/// `math:constant(name, precision)`: the first `precision` characters of
/// the constant, the point included.
fn constant_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 2, 2)?;
    let precision = args[1].as_number();
    let name = args[0].as_string();
    if precision.is_nan() || precision < 1.0 {
        return Ok(XPathValue::Number(f64::NAN));
    }
    Ok(XPathValue::Number(constant_digits(&name).map_or(
        f64::NAN,
        |digits| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let len = (precision as usize).min(digits.len());
            string_to_number(&digits[..len])
        },
    )))
}

fn random_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 0, 0)?;
    // SAFETY: rand() has no preconditions.
    let num = unsafe { libc::rand() };
    Ok(XPathValue::Number(
        f64::from(num) / f64::from(libc::RAND_MAX),
    ))
}

/// A function of one number.
macro_rules! unary {
    ($($name:ident => $f:expr;)*) => {$(
        fn $name(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
            arity(args, 1, 1)?;
            let f: fn(f64) -> f64 = $f;
            Ok(XPathValue::Number(f(args[0].as_number())))
        }
    )*};
}

unary! {
    abs_fn => f64::abs;
    sqrt_fn => f64::sqrt;
    log_fn => f64::ln;
    sin_fn => f64::sin;
    cos_fn => f64::cos;
    tan_fn => f64::tan;
    asin_fn => f64::asin;
    acos_fn => f64::acos;
    atan_fn => f64::atan;
    exp_fn => f64::exp;
}

/// `math:power(base, power)`: NaN for one that is none, where `pow` has
/// `pow(1, NaN)` and `pow(NaN, 0)` 1.
fn power_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 2, 2)?;
    let (base, power) = (args[0].as_number(), args[1].as_number());
    Ok(XPathValue::Number(if base.is_nan() || power.is_nan() {
        f64::NAN
    } else {
        base.powf(power)
    }))
}

fn atan2_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 2, 2)?;
    Ok(XPathValue::Number(
        args[0].as_number().atan2(args[1].as_number()),
    ))
}

/// `exsltMathRegister`.
pub fn register_all() {
    for (name, f) in [
        ("min", min_fn as ExsltFunction),
        ("max", max_fn),
        ("highest", highest_fn),
        ("lowest", lowest_fn),
        ("constant", constant_fn),
        ("random", random_fn),
        ("abs", abs_fn),
        ("sqrt", sqrt_fn),
        ("power", power_fn),
        ("log", log_fn),
        ("sin", sin_fn),
        ("cos", cos_fn),
        ("tan", tan_fn),
        ("asin", asin_fn),
        ("acos", acos_fn),
        ("atan", atan_fn),
        ("atan2", atan2_fn),
        ("exp", exp_fn),
    ] {
        register(&format!("math:{name}"), f);
    }
}
