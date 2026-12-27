// Derived from ICU 74.2 icu4c/source/common/uchar.cpp
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1996-2016, International Business Machines Corporation and others.
//   All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! `u_digit` and `u_forDigit`: digit values in a radix, over
//! [`super::char_digit_value`].

/// `u_digit(c, radix)`: the value of `c` as a digit in `radix` (2–36),
/// decimal digits by their Unicode value and the ASCII and fullwidth Latin
/// letters from 10, or -1 when it is none or not below `radix`.
#[must_use]
pub fn digit(c: u32, radix: i8) -> i32 {
    let value = if radix.wrapping_sub(2).cast_unsigned() <= 36 - 2 {
        match super::char_digit_value(c) {
            v if v >= 0 => v,
            _ => match c {
                0x61..=0x7A => c.cast_signed() - 0x57,
                0x41..=0x5A => c.cast_signed() - 0x37,
                0xFF41..=0xFF5A => c.cast_signed() - 0xFF37,
                0xFF21..=0xFF3A => c.cast_signed() - 0xFF17,
                _ => -1,
            },
        }
    } else {
        -1
    };
    if value < i32::from(radix) {
        value
    } else {
        -1
    }
}

/// `u_forDigit(digit, radix)`: the character for `digit` in `radix`
/// (`0`–`9`, then `a`–`z`), or 0 when the radix is not 2–36 or the digit
/// not below it.
#[must_use]
pub fn for_digit(digit: i32, radix: i8) -> i32 {
    if radix.wrapping_sub(2).cast_unsigned() > 36 - 2
        || digit.cast_unsigned() >= u32::from(radix.cast_unsigned())
    {
        0
    } else if digit < 10 {
        0x30 + digit
    } else {
        0x61 - 10 + digit
    }
}
