// gd_security.c
//
// Implements buffer overflow check routines.
//
// Written 2004, Phil Knirsch.
// Based on netpbm fixes by Alan Cox.
//
// Derived from php-src ext/gd/libgd/gd_security.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! Multiplication overflow checks guarding gd's allocations.

// Items are used by the other libgd files and the PHP binding; the casts
// are C's conversions.
#![allow(
    dead_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use super::gd::gd_error_ex;
use super::gd_h::GD_WARNING;

/// `overflow2`: true if `a * b` would overflow an `int`, or if either
/// quantity is negative or zero; warns through `gd_error_ex` as C does.
pub(crate) fn overflow2(a: i32, b: i32) -> bool {
    if a <= 0 || b <= 0 {
        gd_error_ex(
            GD_WARNING,
            "one parameter to a memory allocation multiplication is negative or zero, failing operation gracefully\n",
        );
        return true;
    }
    if a > i32::MAX / b {
        gd_error_ex(
            GD_WARNING,
            "Product of memory allocation multiplication would exceed INT_MAX, failing operation gracefully\n",
        );
        return true;
    }
    false
}

/// `overflowMul3`: true if `a * b * c` would overflow, or if any quantity
/// is negative. PHP's build does not define `HAVE_INT64_T`, so the product
/// is checked against `INT_MAX` (C's `#else` branch). Silent, as in C.
pub(crate) fn overflow_mul3(a: i32, b: i32, c: i32) -> bool {
    if a < 0 || b < 0 || c < 0 {
        return true;
    }
    if a == 0 || b == 0 || c == 0 {
        return false;
    }
    // check a*b fits in int first
    if a > i32::MAX / b {
        return true;
    }
    // no 64-bit type configured: check against INT_MAX
    if a > i32::MAX / b / c {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow2_limits() {
        assert!(!overflow2(1, 1));
        assert!(!overflow2(46340, 46340));
        assert!(overflow2(46341, 46341));
        assert!(!overflow2(i32::MAX, 1));
        assert!(overflow2(i32::MAX, 2));
        assert!(overflow2(0, 5));
        assert!(overflow2(5, -1));
    }

    #[test]
    fn overflow_mul3_limits() {
        assert!(!overflow_mul3(0, 7, 9));
        assert!(overflow_mul3(-1, 7, 9));
        assert!(!overflow_mul3(1290, 1290, 1290));
        assert!(overflow_mul3(1291, 1291, 1291));
        // 1000 * 1000 * 3000 > INT_MAX even though a*b fits.
        assert!(overflow_mul3(1000, 1000, 3000));
        assert!(!overflow_mul3(1000, 1000, 2000));
    }
}
