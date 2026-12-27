//! Numbers, repeat counts and escape sequences in a pattern. After
//! `read_number()`, `read_repeat_counts()` and `check_escape()` in
//! pcre2_compile.c.

// The names of the escapes are the ones of the original, in which the case
// of the last letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::byte_view::ByteView;
use super::errors::*;
use crate::code_unit::get_char_inc;
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::internal::PCRE2_HASBKPORX;

// The values that `check_escape` returns for the escapes that are no data
// characters. Starting from 1, they correspond in order to the opcodes up to
// `OP_EOD`. The escapes from `ESC_b` up to `ESC_Z` consume characters and
// can be repeated.

pub(crate) const ESC_A: i32 = 1;
pub(crate) const ESC_G: i32 = 2;
pub(crate) const ESC_K: i32 = 3;
pub(crate) const ESC_B: i32 = 4;
pub(crate) const ESC_b: i32 = 5;
pub(crate) const ESC_D: i32 = 6;
pub(crate) const ESC_d: i32 = 7;
pub(crate) const ESC_S: i32 = 8;
pub(crate) const ESC_s: i32 = 9;
pub(crate) const ESC_W: i32 = 10;
pub(crate) const ESC_w: i32 = 11;
pub(crate) const ESC_N: i32 = 12;
/// A place holder for the opcode `OP_ALLANY`, which no escape gives.
#[allow(dead_code)]
pub(crate) const ESC_dum: i32 = 13;
pub(crate) const ESC_C: i32 = 14;
pub(crate) const ESC_P: i32 = 15;
pub(crate) const ESC_p: i32 = 16;
pub(crate) const ESC_R: i32 = 17;
pub(crate) const ESC_H: i32 = 18;
pub(crate) const ESC_h: i32 = 19;
pub(crate) const ESC_V: i32 = 20;
pub(crate) const ESC_v: i32 = 21;
pub(crate) const ESC_X: i32 = 22;
pub(crate) const ESC_Z: i32 = 23;
pub(crate) const ESC_z: i32 = 24;
pub(crate) const ESC_E: i32 = 25;
pub(crate) const ESC_Q: i32 = 26;
pub(crate) const ESC_g: i32 = 27;
pub(crate) const ESC_k: i32 = 28;
/// `\u{` that is followed by no hex digits and `}`, in the mode of
/// `PCRE2_EXTRA_ALT_BSUX`. It stands for the two literal characters.
pub(crate) const ESC_ub: i32 = 29;

/// The greatest number of a capture group.
pub(crate) const MAX_GROUP_NUMBER: u32 = 65535;
/// The greatest count of a repeat.
pub(crate) const MAX_REPEAT_COUNT: u32 = 65535;
/// The value that stands for an unlimited repeat.
pub(crate) const REPEAT_UNLIMITED: u32 = MAX_REPEAT_COUNT + 1;

/// The value of a hex digit, or 0xff for any other byte.
fn xdigit(c: u8) -> u32 {
    match c {
        b'0'..=b'9' => u32::from(c - b'0'),
        b'a'..=b'f' => u32::from(c - b'a') + 10,
        b'A'..=b'F' => u32::from(c - b'A') + 10,
        _ => 0xff,
    }
}

fn is_blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

/// Moves a position over spaces and tabs.
pub(crate) fn skip_blanks<U: CodeUnit>(pattern: ByteView<U>, mut ptr: usize) -> usize {
    while ptr < pattern.len() && is_blank(pattern[ptr]) {
        ptr += 1;
    }
    ptr
}

/// What `read_number` finds.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Number {
    /// A number, with the position moved after it.
    Found(i32),
    /// No number. The position is unchanged.
    NotFound,
    /// A number that is too big or an invalid relative number, with the
    /// error given for it and the position moved after the digits. The error
    /// is zero when the caller asks for no error for a number that is too
    /// big.
    Error(i32),
}

/// Reads a number in a pattern. The position must be at the sign or at the
/// first digit. With `allow_sign` of zero or more, a sign is allowed and
/// makes the number relative to that value, which is the count of capture
/// groups so far. `max_value` must be no more than `i32::MAX / 10 - 1`.
pub(crate) fn read_number<U: CodeUnit>(
    pattern: ByteView<U>,
    ptrptr: &mut usize,
    allow_sign: i32,
    mut max_value: u32,
    max_error: i32,
) -> Number {
    let end = pattern.len();
    let mut ptr = *ptrptr;
    let mut sign = 0;
    let relative_to = allow_sign.max(0) as u32;

    if allow_sign >= 0 && ptr < end {
        if pattern[ptr] == b'+' {
            sign = 1;
            max_value = max_value.saturating_sub(relative_to);
            ptr += 1;
        } else if pattern[ptr] == b'-' {
            sign = -1;
            ptr += 1;
        }
    }

    if ptr >= end || !pattern[ptr].is_ascii_digit() {
        return Number::NotFound;
    }
    let mut n: u32 = 0;
    while ptr < end && pattern[ptr].is_ascii_digit() {
        n = n * 10 + u32::from(pattern[ptr] - b'0');
        ptr += 1;
        if n > max_value {
            // php-pcre: 10.44 stops after the digit that overflows.
            *ptrptr = ptr;
            return Number::Error(max_error);
        }
    }
    *ptrptr = ptr;

    if allow_sign >= 0 && sign != 0 {
        // +0 and -0 are not allowed.
        if n == 0 {
            return Number::Error(ERR26);
        }
        if sign > 0 {
            n += relative_to;
        } else if n > relative_to {
            // A group that does not exist.
            return Number::Error(ERR15);
        } else {
            n = relative_to + 1 - n;
        }
    }
    Number::Found(n as i32)
}

/// What `read_repeat_counts` finds.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Repeat {
    /// A quantifier, with the position moved after the closing brace. The
    /// maximum is `REPEAT_UNLIMITED` when it is absent.
    Counts { min: u32, max: u32 },
    /// The text is no quantifier. The position is unchanged.
    NotQuantifier,
    /// A count that is too big, or counts out of order, with the position
    /// moved to where the error was found.
    Error(i32),
}

/// Reads an item of the form `{n,m}`. The position must be after the
/// opening brace. Either number may be absent, but not both, and spaces and
/// tabs are allowed around the numbers, as in Perl.
pub(crate) fn read_repeat_counts<U: CodeUnit>(pattern: ByteView<U>, ptrptr: &mut usize) -> Repeat {
    let end = pattern.len();
    let mut p = skip_blanks(pattern, *ptrptr);

    // Check the syntax before interpreting. Otherwise something that is no
    // quantifier, such as "X{123456ABC", would give an error for a number
    // that is too big.
    let mut pp = p;
    let had_minimum = pp < end && pattern[pp].is_ascii_digit();
    while pp < end && pattern[pp].is_ascii_digit() {
        pp += 1;
    }
    pp = skip_blanks(pattern, pp);
    if pp >= end {
        return Repeat::NotQuantifier;
    }
    if pattern[pp] == b'}' {
        if !had_minimum {
            return Repeat::NotQuantifier;
        }
    } else {
        if pattern[pp] != b',' {
            return Repeat::NotQuantifier;
        }
        pp = skip_blanks(pattern, pp + 1);
        if pp >= end {
            return Repeat::NotQuantifier;
        }
        if pattern[pp].is_ascii_digit() {
            while pp < end && pattern[pp].is_ascii_digit() {
                pp += 1;
            }
        } else if !had_minimum {
            return Repeat::NotQuantifier;
        }
        pp = skip_blanks(pattern, pp);
        if pp >= end || pattern[pp] != b'}' {
            return Repeat::NotQuantifier;
        }
    }

    // Now it is known to be {n} or {n,} or {,m} or {n,m}. The only error
    // that reading a number can give is for a number that is too big.
    let mut min = 0;
    let mut max = REPEAT_UNLIMITED as i32;
    let fail = |p: usize, ptrptr: &mut usize, code: i32| {
        *ptrptr = p;
        Repeat::Error(code)
    };

    match read_number(pattern, &mut p, -1, MAX_REPEAT_COUNT, ERR5) {
        Number::Error(code) => return fail(p, ptrptr, code),
        // {,m}. There is no need to check m against n, which is zero.
        Number::NotFound => {
            p = skip_blanks(pattern, p + 1);
            match read_number(pattern, &mut p, -1, MAX_REPEAT_COUNT, ERR5) {
                Number::Error(code) => return fail(p, ptrptr, code),
                Number::Found(m) => max = m,
                Number::NotFound => {}
            }
        }
        // {n} or {n,} or {n,m}.
        Number::Found(n) => {
            min = n;
            p = skip_blanks(pattern, p);
            if pattern.get(p) == Some(&b'}') {
                max = min;
            } else {
                p = skip_blanks(pattern, p + 1);
                match read_number(pattern, &mut p, -1, MAX_REPEAT_COUNT, ERR5) {
                    Number::Error(code) => return fail(p, ptrptr, code),
                    Number::Found(m) => max = m,
                    Number::NotFound => {}
                }
                if max < min {
                    return fail(p, ptrptr, ERR4);
                }
            }
        }
    }

    *ptrptr = skip_blanks(pattern, p) + 1;
    Repeat::Counts {
        min: min as u32,
        max: max as u32,
    }
}

/// The entry of the escape table for a character from `0` to `z`. A
/// positive value is a data character, a negative one is the negated value
/// of an escape, and zero asks for further processing.
fn escape_entry(c: u8) -> i32 {
    match c {
        b':'..=b'@' | b'['..=b'`' => i32::from(c),
        b'A' => -ESC_A,
        b'B' => -ESC_B,
        b'C' => -ESC_C,
        b'D' => -ESC_D,
        b'E' => -ESC_E,
        b'G' => -ESC_G,
        b'H' => -ESC_H,
        b'K' => -ESC_K,
        b'N' => -ESC_N,
        b'P' => -ESC_P,
        b'Q' => -ESC_Q,
        b'R' => -ESC_R,
        b'S' => -ESC_S,
        b'V' => -ESC_V,
        b'W' => -ESC_W,
        b'X' => -ESC_X,
        b'Z' => -ESC_Z,
        b'a' => 0x07,
        b'b' => -ESC_b,
        b'd' => -ESC_d,
        b'e' => 0x1b,
        b'f' => 0x0c,
        b'h' => -ESC_h,
        b'k' => -ESC_k,
        b'n' => 0x0a,
        b'p' => -ESC_p,
        b'r' => 0x0d,
        b's' => -ESC_s,
        b't' => 0x09,
        b'v' => -ESC_v,
        b'w' => -ESC_w,
        b'z' => -ESC_z,
        _ => 0,
    }
}

/// The checks of a code point given by `\x{}`, `\o{}` or `\N{U+}` that
/// follow its digits, and the closing brace.
struct Braced {
    c: u32,
    ptr: usize,
    error: i32,
}

/// Reads the hex digits of `\x{...}` or `\N{U+...}` up to the closing
/// brace. The position is after the opening brace or after `U+`.
/// `max_non_utf` is the highest character outside UTF mode, which depends on
/// the width of the code units.
fn braced_hex<U: CodeUnit>(
    pattern: ByteView<U>,
    mut ptr: usize,
    utf: bool,
    max_non_utf: u32,
    xoptions: u32,
) -> Braced {
    let end = pattern.len();
    let mut braced = Braced {
        c: 0,
        ptr,
        error: 0,
    };
    if ptr >= end || pattern[ptr] == b'}' {
        braced.error = ERR78;
        return braced;
    }

    let mut c: u32 = 0;
    let mut overflow = false;
    while ptr < end && xdigit(pattern[ptr]) != 0xff {
        let cc = xdigit(pattern[ptr]);
        ptr += 1;
        // Leading zeroes.
        if c == 0 && cc == 0 {
            continue;
        }
        // Only 32 bits come so far.
        if c >= 0x1000_0000 {
            overflow = true;
            break;
        }
        c = (c << 4) | cc;
        if (utf && c > 0x10_ffff) || (!utf && c > max_non_utf) {
            overflow = true;
            break;
        }
    }

    // Perl ignores spaces and tabs before the closing brace.
    ptr = skip_blanks(pattern, ptr);

    if overflow {
        while ptr < end && xdigit(pattern[ptr]) != 0xff {
            ptr += 1;
        }
        braced.error = ERR34;
    } else if ptr < end && pattern[ptr] == b'}' {
        // php-pcre: 10.44 checks for a surrogate after the brace, and
        // points at the brace.
        if utf
            && (0xd800..=0xdfff).contains(&c)
            && xoptions & PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES == 0
        {
            braced.error = ERR73;
        } else {
            ptr += 1;
        }
    } else {
        // The digits do not end with a closing brace. php-pcre: 10.44
        // points at the character, or at the last one at the end.
        braced.error = ERR67;
        if ptr >= end {
            ptr -= 1;
        }
    }
    braced.c = c;
    braced.ptr = ptr;
    braced
}

/// Handles an escape sequence. The position is after the backslash and is
/// moved after the sequence, also when an error is returned.
///
/// Returns the kind of the escape and a character. The kind is zero for a
/// data character, which is the returned character. It is one of the `ESC_`
/// values for a special escape, and `-(n + 1)` for a back reference to group
/// `n`. `Err` is the number of a compile error.
///
/// `external_flags` are the flags of the pattern that is compiled. Without
/// them the call is for a replacement string, in which only the escapes
/// that give a data character and `\g<...>` are recognized. `bracount` is
/// the count of capture groups so far.
pub(crate) fn check_escape<U: CodeUnit>(
    upattern: &[U],
    ptrptr: &mut usize,
    options: u32,
    xoptions: u32,
    bracount: u32,
    isclass: bool,
    external_flags: Option<&mut u32>,
) -> Result<(i32, u32), i32> {
    let pattern = ByteView::new(upattern);
    let end = pattern.len();
    let utf = options & PCRE2_UTF != 0;
    let in_pattern = external_flags.is_some();
    let mut alt_bsux = options & PCRE2_ALT_BSUX != 0 || xoptions & PCRE2_EXTRA_ALT_BSUX != 0;
    let mut ptr = *ptrptr;

    // A backslash at the end of the string is an error.
    if ptr >= end {
        return Err(ERR1);
    }

    let mut c = get_char_inc(upattern, &mut ptr, utf);
    let mut escape = 0;
    let mut error = 0;

    // What is no letter or digit is a literal. The table gives the rest.
    let entry = match u8::try_from(c) {
        Ok(byte @ b'0'..=b'z') => Some(escape_entry(byte)),
        _ => None,
    };

    match entry {
        None => {}

        // A data character, such as \n.
        Some(entry) if entry > 0 => {
            c = entry as u32;
            if c == 0x0d && xoptions & PCRE2_EXTRA_ESCAPED_CR_IS_LF != 0 {
                c = 0x0a;
            }
        }

        // A special escape.
        Some(entry) if entry < 0 => {
            escape = -entry;
            if let Some(flags) = external_flags {
                if escape == ESC_P || escape == ESC_p || escape == ESC_X {
                    *flags |= PCRE2_HASBKPORX;
                }
            }

            // Perl has \N{name} for character names and \N{U+dddd} for code
            // points, as well as plain \N for "not newline". \N{name} is not
            // supported here, but a quantifier such as \N{2,3} is, so \N{
            // that is not followed by U+dddd is checked for a quantifier.
            if escape == ESC_N && ptr < end && pattern[ptr] == b'{' {
                let mut p = skip_blanks(pattern, ptr + 1);

                if end - p > 1 && pattern[p] == b'U' && pattern[p + 1] == b'+' {
                    // \N{U+ forces Unicode semantics in Perl, so it is
                    // allowed in UTF mode only. There it is like \x{.
                    if utf {
                        let braced = braced_hex(pattern, p + 2, utf, U::MAX_CHAR, xoptions);
                        escape = 0;
                        c = braced.c;
                        ptr = braced.ptr;
                        error = braced.error;
                    } else {
                        // php-pcre: 10.44 points after the N.
                        error = ERR93;
                    }
                } else {
                    // What follows must be a quantifier, in a class too
                    // (php-pcre: as in 10.44, which faults \N there later).
                    // An error of the quantifier reader stays. php-pcre:
                    // 10.44 points after the N.
                    match read_repeat_counts(pattern, &mut p) {
                        Repeat::Counts { .. } => {}
                        Repeat::Error(code) => error = code,
                        Repeat::NotQuantifier => error = ERR37,
                    }
                }
            }
        }

        // Escapes that need further processing, the unknown ones included.
        Some(_) => 'further: {
            // In a replacement string only \c, \o, \x, \g and the digits
            // are recognized.
            let letter = c as u8;
            if !in_pattern {
                if !matches!(letter, b'0'..=b'9' | b'c' | b'o' | b'x' | b'g') {
                    error = ERR3;
                    break 'further;
                }
                alt_bsux = false;
            }

            match letter {
                // Perl escapes that are not handled get an explicit error.
                b'F' | b'l' | b'L' => error = ERR37,

                // \u is unrecognized unless one of the ALT_BSUX options is
                // set. Then it must be followed by four hex digits or, with
                // PCRE2_EXTRA_ALT_BSUX, by hex digits in braces, without
                // white space. Otherwise it is the letter u.
                b'u' => {
                    if !alt_bsux {
                        error = ERR37;
                        break 'further;
                    }
                    if ptr >= end {
                        break 'further;
                    }
                    if pattern[ptr] == b'{' && xoptions & PCRE2_EXTRA_ALT_BSUX != 0 {
                        let mut hptr = ptr + 1;
                        let mut cc: u32 = 0;
                        while hptr < end && xdigit(pattern[hptr]) != 0xff {
                            // The value must fit into 32 bits.
                            if cc & 0xf000_0000 != 0 {
                                error = ERR77;
                                ptr = hptr;
                                break;
                            }
                            cc = (cc << 4) | xdigit(pattern[hptr]);
                            hptr += 1;
                        }
                        if hptr == ptr + 1 || hptr >= end || pattern[hptr] != b'}' {
                            // No hex escape. In a class it is the letter u.
                            if !isclass {
                                escape = ESC_ub;
                                ptr += 1;
                            }
                            break 'further;
                        }
                        c = cc;
                        ptr = hptr + 1;
                    } else {
                        if end - ptr < 4 {
                            break 'further;
                        }
                        let mut cc: u32 = 0;
                        for index in ptr..ptr + 4 {
                            let digit = pattern[index];
                            if xdigit(digit) == 0xff {
                                break 'further;
                            }
                            cc = (cc << 4) | xdigit(digit);
                        }
                        c = cc;
                        ptr += 4;
                    }

                    if utf {
                        if c > 0x10_ffff {
                            error = ERR77;
                        } else if (0xd800..=0xdfff).contains(&c)
                            && xoptions & PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES == 0
                        {
                            error = ERR73;
                        }
                    } else if c > U::MAX_CHAR {
                        error = ERR77;
                    }
                }

                // \U is the letter U with one of the ALT_BSUX options.
                b'U' => {
                    if !alt_bsux {
                        error = ERR37;
                    }
                }

                // In a class \g is the letter g. Outside a class it is a
                // back reference when a plain or braced number follows, the
                // negative ones being relative. \g{name} is taken as
                // \k{name}. With angle brackets or single quotes it is a
                // subroutine call, for which ESC_g is returned. In a
                // replacement string only \g<name or number> is supported.
                b'g' => {
                    if isclass {
                        break 'further;
                    }
                    if ptr >= end {
                        error = ERR57;
                        break 'further;
                    }

                    if !in_pattern {
                        if pattern[ptr] != b'<' {
                            error = ERR57;
                            break 'further;
                        }
                        let mut p = ptr + 1;
                        let s = match read_number(pattern, &mut p, -1, MAX_GROUP_NUMBER, ERR61) {
                            Number::Found(s) => s,
                            Number::NotFound => {
                                escape = ESC_g;
                                break 'further;
                            }
                            Number::Error(code) => {
                                error = code;
                                break 'further;
                            }
                        };
                        if p >= end || pattern[p] != b'>' {
                            ptr = p;
                            error = ERR119;
                            break 'further;
                        }
                        // \g<0> is valid here, which is why a reference to
                        // group s is returned as -(s + 1).
                        ptr = p + 1;
                        escape = -(s + 1);
                        break 'further;
                    }

                    if pattern[ptr] == b'<' || pattern[ptr] == b'\'' {
                        escape = ESC_g;
                        break 'further;
                    }

                    let relative_to = bracount as i32;
                    let s = if pattern[ptr] == b'{' {
                        // With a brace, a number is a reference and anything
                        // else is taken as a name.
                        let mut p = skip_blanks(pattern, ptr + 1);
                        let s = match read_number(
                            pattern,
                            &mut p,
                            relative_to,
                            MAX_GROUP_NUMBER,
                            ERR61,
                        ) {
                            Number::Found(s) => s,
                            Number::NotFound => {
                                escape = ESC_k;
                                break 'further;
                            }
                            Number::Error(code) => {
                                error = code;
                                break 'further;
                            }
                        };
                        p = skip_blanks(pattern, p);
                        if p >= end || pattern[p] != b'}' {
                            // php-pcre: 10.44 has no ERR119 and points
                            // after the g.
                            error = ERR57;
                            break 'further;
                        }
                        ptr = p + 1;
                        s
                    } else {
                        match read_number(pattern, &mut ptr, relative_to, MAX_GROUP_NUMBER, ERR61) {
                            Number::Found(s) => s,
                            Number::NotFound => {
                                error = ERR57;
                                break 'further;
                            }
                            Number::Error(code) => {
                                error = code;
                                break 'further;
                            }
                        }
                    };

                    if s <= 0 {
                        error = ERR15;
                        break 'further;
                    }
                    escape = -(s + 1);
                }

                // A digit. Outside a class the digits are read as a decimal
                // number. When it is less than 10, or there are that many
                // capture groups so far, it is a back reference. Otherwise
                // up to three octal digits give a character. With
                // PCRE2_EXTRA_PYTHON_OCTAL an octal number has a leading
                // zero or exactly three octal digits, and anything else is a
                // back reference. In a class a digit starts an octal number
                // or is a literal 8 or 9.
                b'0'..=b'9' => {
                    if c != u32::from(b'0') && !isclass {
                        if xoptions & PCRE2_EXTRA_PYTHON_OCTAL != 0 {
                            let is_octal = |index: usize| {
                                pattern
                                    .get(index)
                                    .is_some_and(|d| (b'0'..=b'7').contains(d))
                            };
                            if !(c <= u32::from(b'7') && is_octal(ptr) && is_octal(ptr + 1)) {
                                ptr -= 1;
                                match read_number(pattern, &mut ptr, -1, MAX_GROUP_NUMBER, 0) {
                                    Number::Found(s) => escape = -(s + 1),
                                    _ => error = ERR61,
                                }
                                break 'further;
                            }
                        } else {
                            let oldptr = ptr;
                            ptr -= 1;
                            // \1 to \9 are always back references, and so
                            // are \8x and \9x. \1x to \7x are octal escapes
                            // when there are not that many groups so far.
                            // php-pcre: 10.44 reads up to INT_MAX/10 - 1, and
                            // a longer number is no reference at all.
                            #[allow(clippy::cast_sign_loss)]
                            if let Number::Found(s) =
                                read_number(pattern, &mut ptr, -1, (i32::MAX / 10 - 1) as u32, 0)
                            {
                                if s < 10 || c >= u32::from(b'8') || s as u32 <= bracount {
                                    if s as u32 > MAX_GROUP_NUMBER {
                                        error = ERR61;
                                    } else {
                                        escape = -(s + 1);
                                    }
                                    break 'further;
                                }
                            }
                            ptr = oldptr;
                        }
                    }

                    // The number is no back reference. Perl takes \8 and \9
                    // as the literal digits.
                    if c >= u32::from(b'8') {
                        break 'further;
                    }

                    // Up to three octal digits in all.
                    c -= u32::from(b'0');
                    let mut more_digits = 0;
                    while more_digits < 2 && ptr < end && (b'0'..=b'7').contains(&pattern[ptr]) {
                        c = c * 8 + u32::from(pattern[ptr] - b'0');
                        ptr += 1;
                        more_digits += 1;
                    }
                    if c > 0xff {
                        if xoptions & PCRE2_EXTRA_PYTHON_OCTAL != 0 {
                            error = ERR102;
                        } else if !utf && U::WIDTH == 8 {
                            error = ERR51;
                        }
                    }
                    // PCRE2_EXTRA_NO_BS0 disables \0 alone. It leaves the
                    // octal escapes \00 and \000 and \x00.
                    if xoptions & PCRE2_EXTRA_NO_BS0 != 0 && c == 0 && more_digits == 0 {
                        error = ERR98;
                    }
                }

                // \o{ddd}, with optional spaces or tabs inside the braces.
                b'o' => {
                    if ptr >= end || pattern[ptr] != b'{' {
                        // php-pcre: 10.44 points at the o at the end.
                        if ptr >= end {
                            ptr -= 1;
                        }
                        error = ERR55;
                        break 'further;
                    }
                    ptr = skip_blanks(pattern, ptr + 1);
                    if ptr >= end || pattern[ptr] == b'}' {
                        error = ERR78;
                        break 'further;
                    }

                    c = 0;
                    let mut overflow = false;
                    while ptr < end && (b'0'..=b'7').contains(&pattern[ptr]) {
                        let cc = u32::from(pattern[ptr] - b'0');
                        ptr += 1;
                        // Leading zeroes.
                        if c == 0 && cc == 0 {
                            continue;
                        }
                        // Only 32 bits come so far.
                        if c >= 0x2000_0000 {
                            overflow = true;
                            break;
                        }
                        c = (c << 3) + cc;
                        if c > if utf { 0x10_ffff } else { U::MAX_CHAR } {
                            overflow = true;
                            break;
                        }
                    }
                    ptr = skip_blanks(pattern, ptr);

                    if overflow {
                        while ptr < end && (b'0'..=b'7').contains(&pattern[ptr]) {
                            ptr += 1;
                        }
                        error = ERR34;
                    } else if ptr < end && pattern[ptr] == b'}' {
                        // php-pcre: 10.44 checks for a surrogate after the
                        // brace, and points at the brace.
                        if utf
                            && (0xd800..=0xdfff).contains(&c)
                            && xoptions & PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES == 0
                        {
                            error = ERR73;
                        } else {
                            ptr += 1;
                        }
                    } else {
                        // php-pcre: 10.44 points at the character, or at
                        // the last one at the end.
                        error = ERR64;
                        if ptr >= end {
                            ptr -= 1;
                        }
                    }
                }

                b'x' => {
                    if alt_bsux {
                        // \x must be followed by two hex digits. Otherwise
                        // it is the letter x.
                        if end - ptr >= 2
                            && xdigit(pattern[ptr]) != 0xff
                            && xdigit(pattern[ptr + 1]) != 0xff
                        {
                            c = (xdigit(pattern[ptr]) << 4) | xdigit(pattern[ptr + 1]);
                            ptr += 2;
                        }
                    } else if ptr < end && pattern[ptr] == b'{' {
                        // \x{ddd}, a code point in hex digits.
                        let start = skip_blanks(pattern, ptr + 1);
                        let braced = braced_hex(pattern, start, utf, U::MAX_CHAR, xoptions);
                        c = braced.c;
                        ptr = braced.ptr;
                        error = braced.error;
                    } else {
                        // One or two hex digits. Perl takes \x without a
                        // digit as an escape for NUL. php-pcre: so does 10.44.
                        c = 0;
                        if ptr >= end || xdigit(pattern[ptr]) == 0xff {
                            break 'further;
                        }
                        c = xdigit(pattern[ptr]);
                        ptr += 1;
                        if ptr < end && xdigit(pattern[ptr]) != 0xff {
                            c = (c << 4) | xdigit(pattern[ptr]);
                            ptr += 1;
                        }
                    }
                }

                // \c must be followed by a printable ASCII character. A
                // letter is taken in upper case, and then the 0x40 bit of
                // the character is flipped.
                b'c' => {
                    if ptr >= end {
                        error = ERR2;
                        break 'further;
                    }
                    c = u32::from(pattern[ptr].to_ascii_uppercase());
                    if !(32..=126).contains(&c) {
                        // php-pcre: 10.44 points at the character.
                        error = ERR68;
                        break 'further;
                    }
                    c ^= 0x40;
                    ptr += 1;
                }

                // Any other letter after a backslash is an error.
                // php-pcre: 10.44 points at the letter.
                _ => {
                    error = ERR3;
                    ptr -= 1;
                }
            }
        }
    }

    *ptrptr = ptr;
    if error != 0 {
        Err(error)
    } else {
        Ok((escape, c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks the escape whose text after the backslash is given. Returns
    /// the result and the position after it.
    fn escape_with(
        text: &[u8],
        options: u32,
        xoptions: u32,
        bracount: u32,
        isclass: bool,
    ) -> (Result<(i32, u32), i32>, usize) {
        let mut ptr = 0;
        let mut flags = 0;
        let result = check_escape(
            text,
            &mut ptr,
            options,
            xoptions,
            bracount,
            isclass,
            Some(&mut flags),
        );
        (result, ptr)
    }

    fn escape(text: &[u8]) -> (Result<(i32, u32), i32>, usize) {
        escape_with(text, 0, 0, 0, false)
    }

    fn data(c: u32, ptr: usize) -> (Result<(i32, u32), i32>, usize) {
        (Ok((0, c)), ptr)
    }

    fn fails(code: i32, ptr: usize) -> (Result<(i32, u32), i32>, usize) {
        (Err(code), ptr)
    }

    #[test]
    fn numbers_are_read_up_to_a_maximum() {
        let read = |text: &[u8], allow_sign, max| {
            let mut ptr = 0;
            let number = read_number(ByteView::new(text), &mut ptr, allow_sign, max, ERR61);
            (number, ptr)
        };
        assert_eq!(read(b"123x", -1, 65535), (Number::Found(123), 3));
        assert_eq!(read(b"65535", -1, 65535), (Number::Found(65535), 5));
        // php-pcre: 10.44 stops after the digit that overflows.
        assert_eq!(read(b"65536789x", -1, 65535), (Number::Error(ERR61), 5));
        assert_eq!(read(b"x", -1, 65535), (Number::NotFound, 0));
        assert_eq!(read(b"", -1, 65535), (Number::NotFound, 0));
        // A sign is no part of a number unless relative numbers are allowed.
        assert_eq!(read(b"+1", -1, 65535), (Number::NotFound, 0));
        assert_eq!(read(b"-", 3, 65535), (Number::NotFound, 0));
    }

    #[test]
    fn signed_numbers_are_relative_to_the_group_count() {
        let read = |text: &[u8], groups| {
            let mut ptr = 0;
            let number = read_number(ByteView::new(text), &mut ptr, groups, 65535, ERR61);
            (number, ptr)
        };
        assert_eq!(read(b"+2", 3), (Number::Found(5), 2));
        assert_eq!(read(b"-1", 3), (Number::Found(3), 2));
        assert_eq!(read(b"-3", 3), (Number::Found(1), 2));
        assert_eq!(read(b"-4", 3), (Number::Error(ERR15), 2));
        assert_eq!(read(b"+0", 3), (Number::Error(ERR26), 2));
        assert_eq!(read(b"-0", 3), (Number::Error(ERR26), 2));
        assert_eq!(read(b"7", 3), (Number::Found(7), 1));
        // The maximum of a relative number allows for the groups before it.
        assert_eq!(read(b"+65533", 3), (Number::Error(ERR61), 6));
        assert_eq!(read(b"+65532", 3), (Number::Found(65535), 6));
    }

    #[test]
    fn repeat_counts_are_read_in_all_forms() {
        let read = |text: &[u8]| {
            let mut ptr = 0;
            let repeat = read_repeat_counts(ByteView::new(text), &mut ptr);
            (repeat, ptr)
        };
        let counts = |min, max, ptr| (Repeat::Counts { min, max }, ptr);
        assert_eq!(read(b"3}x"), counts(3, 3, 2));
        assert_eq!(read(b"3,}"), counts(3, REPEAT_UNLIMITED, 3));
        assert_eq!(read(b",5}"), counts(0, 5, 3));
        assert_eq!(read(b"3,5}"), counts(3, 5, 4));
        assert_eq!(read(b" 3\t, 5 }"), counts(3, 5, 8));
        assert_eq!(read(b"0,0}"), counts(0, 0, 4));
        assert_eq!(read(b"65535}"), counts(65535, 65535, 6));
    }

    #[test]
    fn what_is_no_quantifier_leaves_the_position() {
        for text in [
            &b""[..],
            b"}",
            b",}",
            b"3",
            b"3,5",
            b"3,5x}",
            b"x}",
            b"3 4}",
            b"3,,5}",
            b"65536x",
            b" , }",
        ] {
            let mut ptr = 0;
            assert_eq!(
                read_repeat_counts(ByteView::new(text), &mut ptr),
                Repeat::NotQuantifier
            );
            assert_eq!(ptr, 0);
        }
    }

    #[test]
    fn bad_repeat_counts_are_errors_at_their_place() {
        let read = |text: &[u8]| {
            let mut ptr = 0;
            let repeat = read_repeat_counts(ByteView::new(text), &mut ptr);
            (repeat, ptr)
        };
        assert_eq!(read(b"65536}"), (Repeat::Error(ERR5), 5));
        assert_eq!(read(b"1,65536}"), (Repeat::Error(ERR5), 7));
        assert_eq!(read(b",99999}"), (Repeat::Error(ERR5), 6));
        assert_eq!(read(b"5,3}"), (Repeat::Error(ERR4), 3));
        assert_eq!(read(b"5 , 3 }"), (Repeat::Error(ERR4), 5));
    }

    #[test]
    fn table_escapes_give_characters_and_kinds() {
        assert_eq!(escape(b"n"), data(0x0a, 1));
        assert_eq!(escape(b"t"), data(0x09, 1));
        assert_eq!(escape(b"a"), data(0x07, 1));
        assert_eq!(escape(b"e"), data(0x1b, 1));
        assert_eq!(escape(b"f"), data(0x0c, 1));
        assert_eq!(escape(b"r"), data(0x0d, 1));
        assert_eq!(
            escape_with(b"r", 0, PCRE2_EXTRA_ESCAPED_CR_IS_LF, 0, false),
            data(0x0a, 1)
        );
        // What is no letter or digit stands for itself.
        for c in *b".*\\[]^@`:/ ~\x80\xff" {
            assert_eq!(escape(&[c]), data(u32::from(c), 1));
        }
        assert_eq!(escape(b"d"), (Ok((ESC_d, u32::from(b'd'))), 1));
        assert_eq!(escape(b"D").0.unwrap().0, ESC_D);
        assert_eq!(escape(b"b").0.unwrap().0, ESC_b);
        assert_eq!(escape(b"B").0.unwrap().0, ESC_B);
        assert_eq!(escape(b"A").0.unwrap().0, ESC_A);
        assert_eq!(escape(b"z").0.unwrap().0, ESC_z);
        assert_eq!(escape(b"Z").0.unwrap().0, ESC_Z);
        assert_eq!(escape(b"K").0.unwrap().0, ESC_K);
        assert_eq!(escape(b"R").0.unwrap().0, ESC_R);
        assert_eq!(escape(b"Q").0.unwrap().0, ESC_Q);
        assert_eq!(escape(b"E").0.unwrap().0, ESC_E);
        assert_eq!(escape(b"k").0.unwrap().0, ESC_k);
        assert_eq!(escape(b""), fails(ERR1, 0));
    }

    #[test]
    fn letters_without_a_meaning_are_errors() {
        for c in *b"ijmqyIJMOTY" {
            assert_eq!(escape(&[c]), fails(ERR3, 0));
        }
        for c in *b"FlL" {
            assert_eq!(escape(&[c]), fails(ERR37, 1));
        }
    }

    #[test]
    fn property_escapes_are_noted_in_the_flags() {
        for (text, noted) in [(&b"p"[..], true), (b"P", true), (b"X", true), (b"d", false)] {
            let mut ptr = 0;
            let mut flags = 0;
            check_escape(text, &mut ptr, 0, 0, 0, false, Some(&mut flags)).unwrap();
            assert_eq!(flags == PCRE2_HASBKPORX, noted);
        }
    }

    #[test]
    fn not_newline_escape_may_be_followed_by_a_quantifier() {
        let n = u32::from(b'N');
        assert_eq!(escape(b"N"), (Ok((ESC_N, n)), 1));
        assert_eq!(escape(b"Nx"), (Ok((ESC_N, n)), 1));
        assert_eq!(escape(b"N{3}"), (Ok((ESC_N, n)), 1));
        assert_eq!(escape(b"N{ 2,3 }"), (Ok((ESC_N, n)), 1));
        // A name is not supported.
        assert_eq!(escape(b"N{name}"), fails(ERR37, 1));
        assert_eq!(escape(b"N{"), fails(ERR37, 1));
        // An error of the quantifier stays.
        assert_eq!(escape(b"N{65536}"), fails(ERR5, 1));
        // php-pcre: 10.44 reads the quantifier in a class too, and the
        // class refuses \N afterwards.
        assert_eq!(escape_with(b"N{3}", 0, 0, 0, true), (Ok((ESC_N, n)), 1));
    }

    #[test]
    fn code_point_by_name_escape_needs_utf() {
        assert_eq!(escape(b"N{U+41}x"), fails(ERR93, 1));
        assert_eq!(escape(b"N{ U+41 }x"), fails(ERR93, 1));
        assert_eq!(escape(b"N{U+41"), fails(ERR93, 1));
        assert_eq!(
            escape_with(b"N{U+41}x", PCRE2_UTF, 0, 0, false),
            data(0x41, 7)
        );
        assert_eq!(
            escape_with(b"N{U+1F600 }", PCRE2_UTF, 0, 0, false),
            data(0x1f600, 11)
        );
        assert_eq!(
            escape_with(b"N{U+}", PCRE2_UTF, 0, 0, false),
            fails(ERR78, 4)
        );
        assert_eq!(
            escape_with(b"N{U+110000}", PCRE2_UTF, 0, 0, false),
            fails(ERR34, 10)
        );
    }

    #[test]
    fn javascript_escapes_need_their_options() {
        let alt = PCRE2_ALT_BSUX;
        let extra = PCRE2_EXTRA_ALT_BSUX;
        assert_eq!(escape(b"u0041"), fails(ERR37, 1));
        assert_eq!(escape(b"U"), fails(ERR37, 1));
        assert_eq!(
            escape_with(b"U", alt, 0, 0, false),
            data(u32::from(b'U'), 1)
        );
        assert_eq!(escape_with(b"u0041x", alt, 0, 0, false), data(0x41, 5));
        assert_eq!(escape_with(b"u00e9", 0, extra, 0, false), data(0xe9, 5));
        // Without four hex digits it is the letter u.
        for text in [&b"u"[..], b"u004", b"u00g1", b"u{41}"] {
            assert_eq!(
                escape_with(text, alt, 0, 0, false),
                data(u32::from(b'u'), 1)
            );
        }
        // A code point above the range of the mode.
        assert_eq!(escape_with(b"u0100", alt, 0, 0, false), fails(ERR77, 5));
        assert_eq!(
            escape_with(b"u0100", alt | PCRE2_UTF, 0, 0, false),
            data(0x100, 5)
        );
        assert_eq!(
            escape_with(b"ud800", alt | PCRE2_UTF, 0, 0, false),
            fails(ERR73, 5)
        );
        assert_eq!(
            escape_with(
                b"ud800",
                alt | PCRE2_UTF,
                PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES,
                0,
                false
            ),
            data(0xd800, 5)
        );
    }

    #[test]
    fn braced_javascript_escape_needs_the_extra_option() {
        let extra = PCRE2_EXTRA_ALT_BSUX;
        let u = u32::from(b'u');
        assert_eq!(escape_with(b"u{41}", 0, extra, 0, false), data(0x41, 5));
        assert_eq!(
            escape_with(b"u{1F600}", PCRE2_UTF, extra, 0, false),
            data(0x1f600, 8)
        );
        // What is no hex escape gives the letter and the brace apart.
        for text in [&b"u{}"[..], b"u{zz}", b"u{41", b"u{ 41}"] {
            assert_eq!(escape_with(text, 0, extra, 0, false), (Ok((ESC_ub, u)), 2));
            // In a class it is the letter alone.
            assert_eq!(escape_with(text, 0, extra, 0, true), data(u, 1));
        }
        assert_eq!(
            escape_with(b"u{110000}", PCRE2_UTF, extra, 0, false),
            fails(ERR77, 9)
        );
        assert_eq!(
            escape_with(b"u{123456789}", PCRE2_UTF, extra, 0, false),
            fails(ERR77, 11)
        );
    }

    #[test]
    fn g_escape_is_a_reference_or_a_call() {
        let g = u32::from(b'g');
        assert_eq!(escape(b"g1"), (Ok((-2, g)), 2));
        assert_eq!(escape(b"g12x"), (Ok((-13, g)), 3));
        assert_eq!(escape(b"g{12}"), (Ok((-13, g)), 5));
        assert_eq!(escape(b"g{ 7 }"), (Ok((-8, g)), 6));
        assert_eq!(escape_with(b"g{-1}", 0, 0, 2, false), (Ok((-3, g)), 5));
        assert_eq!(escape_with(b"g-2", 0, 0, 2, false), (Ok((-2, g)), 3));
        assert_eq!(escape_with(b"g{+1}", 0, 0, 2, false), (Ok((-4, g)), 5));
        // A name in braces is a reference by name, like \k.
        assert_eq!(escape(b"g{name}"), (Ok((ESC_k, g)), 1));
        // Angle brackets and quotes make a subroutine call.
        assert_eq!(escape(b"g<name>"), (Ok((ESC_g, g)), 1));
        assert_eq!(escape(b"g'1'"), (Ok((ESC_g, g)), 1));
        // In a class it is the letter.
        assert_eq!(escape_with(b"g1", 0, 0, 0, true), data(g, 1));
    }

    #[test]
    fn bad_g_escapes_are_errors() {
        assert_eq!(escape(b"g"), fails(ERR57, 1));
        assert_eq!(escape(b"gx"), fails(ERR57, 1));
        assert_eq!(escape(b"g0"), fails(ERR15, 2));
        assert_eq!(escape(b"g{0}"), fails(ERR15, 4));
        // php-pcre: 10.44 gives ERR57 after the letter.
        assert_eq!(escape(b"g{1"), fails(ERR57, 1));
        assert_eq!(escape(b"g{1x}"), fails(ERR57, 1));
        assert_eq!(escape(b"g65536"), fails(ERR61, 6));
        // An error inside the braces leaves the position after the letter.
        assert_eq!(escape_with(b"g{-3}", 0, 0, 2, false), fails(ERR15, 1));
        assert_eq!(escape_with(b"g{+0}", 0, 0, 2, false), fails(ERR26, 1));
    }

    #[test]
    fn digits_are_references_or_octal_numbers() {
        // \1 to \9 are always references.
        assert_eq!(escape(b"1"), (Ok((-2, u32::from(b'1'))), 1));
        assert_eq!(escape(b"9x"), (Ok((-10, u32::from(b'9'))), 1));
        // More digits are a reference when there are that many groups.
        assert_eq!(
            escape_with(b"12", 0, 0, 12, false).0,
            Ok((-13, u32::from(b'1')))
        );
        assert_eq!(escape_with(b"12", 0, 0, 11, false), data(0x0a, 2));
        assert_eq!(escape(b"123"), data(0x53, 3));
        assert_eq!(escape(b"1234"), data(0x53, 3));
        assert_eq!(escape(b"18"), data(1, 1));
        // \8x and \9x are references whatever the count.
        assert_eq!(escape(b"81").0, Ok((-82, u32::from(b'8'))));
        assert_eq!(escape(b"99999"), fails(ERR61, 5));
        // \0 starts an octal number of up to three digits.
        assert_eq!(escape(b"0"), data(0, 1));
        assert_eq!(escape(b"012"), data(0x0a, 3));
        assert_eq!(escape(b"0123"), data(0x0a, 3));
        assert_eq!(escape(b"08"), data(0, 1));
        assert_eq!(escape(b"377"), data(0xff, 3));
    }

    #[test]
    fn octal_numbers_are_limited_by_the_mode() {
        assert_eq!(escape(b"400"), fails(ERR51, 3));
        assert_eq!(escape_with(b"400", PCRE2_UTF, 0, 0, false), data(0x100, 3));
        // In a class a digit never starts a reference.
        assert_eq!(escape_with(b"12", 0, 0, 20, true), data(0x0a, 2));
        assert_eq!(escape_with(b"8", 0, 0, 20, true), data(u32::from(b'8'), 1));
        assert_eq!(escape_with(b"1", 0, 0, 20, true), data(1, 1));
    }

    #[test]
    fn python_octal_needs_a_zero_or_three_digits() {
        let python = PCRE2_EXTRA_PYTHON_OCTAL;
        assert_eq!(
            escape_with(b"12", 0, python, 0, false).0,
            Ok((-13, u32::from(b'1')))
        );
        assert_eq!(escape_with(b"123", 0, python, 0, false), data(0x53, 3));
        assert_eq!(escape_with(b"1234", 0, python, 0, false), data(0x53, 3));
        assert_eq!(
            escape_with(b"128", 0, python, 0, false).0,
            Ok((-129, u32::from(b'1')))
        );
        assert_eq!(escape_with(b"012", 0, python, 0, false), data(0x0a, 3));
        assert_eq!(escape_with(b"400", 0, python, 0, false), fails(ERR102, 3));
        assert_eq!(
            escape_with(b"400", PCRE2_UTF, python, 0, false),
            fails(ERR102, 3)
        );
        assert_eq!(escape_with(b"99999", 0, python, 0, false), fails(ERR61, 5));
    }

    #[test]
    fn lone_zero_escape_can_be_disabled() {
        let no_bs0 = PCRE2_EXTRA_NO_BS0;
        assert_eq!(escape_with(b"0", 0, no_bs0, 0, false), fails(ERR98, 1));
        assert_eq!(escape_with(b"0x", 0, no_bs0, 0, false), fails(ERR98, 1));
        assert_eq!(escape_with(b"00", 0, no_bs0, 0, false), data(0, 2));
        assert_eq!(escape_with(b"000", 0, no_bs0, 0, false), data(0, 3));
        assert_eq!(escape_with(b"01", 0, no_bs0, 0, false), data(1, 2));
    }

    #[test]
    fn braced_octal_escape() {
        assert_eq!(escape(b"o{101}x"), data(0x41, 6));
        assert_eq!(escape(b"o{ 0101 }"), data(0x41, 9));
        assert_eq!(escape(b"o{377}"), data(0xff, 6));
        assert_eq!(
            escape_with(b"o{400}", PCRE2_UTF, 0, 0, false),
            data(0x100, 6)
        );
        assert_eq!(escape(b"o"), fails(ERR55, 0));
        assert_eq!(escape(b"ox"), fails(ERR55, 1));
        assert_eq!(escape(b"o{}"), fails(ERR78, 2));
        assert_eq!(escape(b"o{"), fails(ERR78, 2));
        assert_eq!(escape(b"o{400}"), fails(ERR34, 5));
        assert_eq!(escape(b"o{4777}"), fails(ERR34, 6));
        assert_eq!(escape(b"o{12"), fails(ERR64, 3));
        // The error refers to the character that is no octal digit.
        assert_eq!(escape(b"o{128}"), fails(ERR64, 4));
        assert_eq!(
            escape_with(b"o{154000}", PCRE2_UTF, 0, 0, false),
            fails(ERR73, 8)
        );
    }

    /// The result of compiling an escape in a library of other code units,
    /// `None` for a valid pattern.
    fn wide_error<U: CodeUnit>(text: &str) -> Option<(i32, usize)> {
        let units: Vec<U> = text.chars().map(|c| U::from_u32(c as u32)).collect();
        crate::compile(&units, 0, None)
            .err()
            .map(|e| (e.code, e.offset))
    }

    #[test]
    fn wider_code_units_take_greater_characters() {
        // Outside UTF mode a character is limited by the code unit, as in
        // the 16-bit and 32-bit libraries of the original.
        let w16 = wide_error::<u16>;
        assert_eq!(w16("\\x{ffff}"), None);
        assert_eq!(w16("\\x{10000}"), Some((ERR34, 8)));
        assert_eq!(w16("\\x{ffffffff}"), Some((ERR34, 11)));
        assert_eq!(w16("\\o{177777}"), None);
        assert_eq!(w16("\\o{200000}"), Some((ERR34, 9)));
        assert_eq!(w16("\\400"), None);
        let w32 = wide_error::<u32>;
        assert_eq!(w32("\\x{ffffffff}"), None);
        assert_eq!(w32("\\x{100000000}"), Some((ERR34, 12)));
        assert_eq!(w32("\\o{37777777777}"), None);
        assert_eq!(w32("\\o{40000000000}"), Some((ERR34, 14)));
        assert_eq!(w32("\\400"), None);
    }

    #[test]
    fn hex_escapes() {
        assert_eq!(escape(b"x41x"), data(0x41, 3));
        assert_eq!(escape(b"x4g"), data(4, 2));
        assert_eq!(escape(b"xfF"), data(0xff, 3));
        // php-pcre: in 10.44 \x without a hex digit is \x00.
        assert_eq!(escape(b"x"), data(0, 1));
        assert_eq!(escape(b"xg"), data(0, 1));
        assert_eq!(escape(b"x{41}x"), data(0x41, 5));
        assert_eq!(escape(b"x{ 0041 }"), data(0x41, 9));
        assert_eq!(escape(b"x{}"), fails(ERR78, 2));
        assert_eq!(escape(b"x{ }"), fails(ERR78, 3));
        assert_eq!(escape(b"x{"), fails(ERR78, 2));
        assert_eq!(escape(b"x{100}"), fails(ERR34, 5));
        assert_eq!(escape(b"x{12345}"), fails(ERR34, 7));
        assert_eq!(
            escape_with(b"x{100}", PCRE2_UTF, 0, 0, false),
            data(0x100, 6)
        );
        assert_eq!(
            escape_with(b"x{110000}", PCRE2_UTF, 0, 0, false),
            fails(ERR34, 8)
        );
        assert_eq!(
            escape_with(b"x{d800}", PCRE2_UTF, 0, 0, false),
            fails(ERR73, 6)
        );
        assert_eq!(
            escape_with(
                b"x{d800}",
                PCRE2_UTF,
                PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES,
                0,
                false
            ),
            data(0xd800, 7)
        );
        assert_eq!(escape(b"x{41"), fails(ERR67, 3));
        // The error refers to the character that is no hex digit.
        assert_eq!(escape(b"x{4z}"), fails(ERR67, 3));
        assert_eq!(
            escape_with("x{4é}".as_bytes(), PCRE2_UTF, 0, 0, false),
            fails(ERR67, 3)
        );
    }

    #[test]
    fn javascript_hex_escape_takes_two_digits() {
        let alt = PCRE2_ALT_BSUX;
        let x = u32::from(b'x');
        assert_eq!(escape_with(b"x41", alt, 0, 0, false), data(0x41, 3));
        assert_eq!(escape_with(b"x4", alt, 0, 0, false), data(x, 1));
        assert_eq!(escape_with(b"x4g", alt, 0, 0, false), data(x, 1));
        assert_eq!(escape_with(b"x{41}", alt, 0, 0, false), data(x, 1));
        assert_eq!(
            escape_with(b"x", 0, PCRE2_EXTRA_ALT_BSUX, 0, false),
            data(x, 1)
        );
    }

    #[test]
    fn control_escape_flips_a_bit_of_a_printable_character() {
        assert_eq!(escape(b"cA"), data(1, 2));
        assert_eq!(escape(b"ca"), data(1, 2));
        assert_eq!(escape(b"c["), data(0x1b, 2));
        assert_eq!(escape(b"c?"), data(0x7f, 2));
        assert_eq!(escape(b"c@"), data(0, 2));
        assert_eq!(escape(b"c "), data(0x60, 2));
        assert_eq!(escape(b"c"), fails(ERR2, 1));
        // The error refers to the character that is not printable.
        assert_eq!(escape(b"c\x7f"), fails(ERR68, 1));
        assert_eq!(escape(b"c\x1f"), fails(ERR68, 1));
        assert_eq!(
            escape_with("cé".as_bytes(), PCRE2_UTF, 0, 0, false),
            fails(ERR68, 1)
        );
    }

    #[test]
    fn utf_characters_after_a_backslash_are_literals() {
        assert_eq!(
            escape_with("é".as_bytes(), PCRE2_UTF, 0, 0, false),
            data(0xe9, 2)
        );
        assert_eq!(
            escape_with("€x".as_bytes(), PCRE2_UTF, 0, 0, false),
            data(0x20ac, 3)
        );
        assert_eq!(escape("é".as_bytes()), data(0xc3, 1));
    }

    #[test]
    fn replacement_strings_take_few_escapes() {
        let in_replacement = |text: &[u8]| {
            let mut ptr = 0;
            let result = check_escape(text, &mut ptr, 0, 0, 0, false, None);
            (result, ptr)
        };
        let g = u32::from(b'g');
        assert_eq!(in_replacement(b"n"), data(0x0a, 1));
        assert_eq!(in_replacement(b"x41"), data(0x41, 3));
        assert_eq!(in_replacement(b"o{101}"), data(0x41, 6));
        assert_eq!(in_replacement(b"cA"), data(1, 2));
        assert_eq!(in_replacement(b"012"), data(0x0a, 3));
        assert_eq!(in_replacement(b"g<12>x"), (Ok((-13, g)), 5));
        assert_eq!(in_replacement(b"g<0>"), (Ok((-1, g)), 4));
        assert_eq!(in_replacement(b"g<name>"), (Ok((ESC_g, g)), 1));
        assert_eq!(in_replacement(b"g<1"), fails(ERR119, 3));
        assert_eq!(in_replacement(b"g<99999>"), fails(ERR61, 1));
        assert_eq!(in_replacement(b"g1"), fails(ERR57, 1));
        assert_eq!(in_replacement(b"g"), fails(ERR57, 1));
        for text in [&b"u"[..], b"U", b"j", b"F"] {
            assert_eq!(in_replacement(text), fails(ERR3, 1));
        }
        // php-pcre: 10.44 reads the quantifier of \N in a replacement too,
        // and leaves \N to the caller.
        assert_eq!(in_replacement(b"N{3}"), (Ok((ESC_N, u32::from(b'N'))), 1));
    }

    #[test]
    fn conditions_at_the_edges_of_the_forms() {
        // With the Python rule a number that starts with 8 is a reference.
        assert_eq!(
            escape_with(b"812", 0, PCRE2_EXTRA_PYTHON_OCTAL, 0, false),
            (Ok((-813, u32::from(b'8'))), 3)
        );
        // No blanks are skipped after U+.
        assert_eq!(
            escape_with(b"N{U+ 41}", PCRE2_UTF, 0, 0, false),
            fails(ERR67, 5)
        );
    }

    #[test]
    fn replacement_strings_ignore_the_javascript_option_and_signs() {
        let in_replacement = |text: &[u8], options, bracount| {
            let mut ptr = 0;
            let result = check_escape(text, &mut ptr, options, 0, bracount, false, None);
            (result, ptr)
        };
        assert_eq!(in_replacement(b"x4", PCRE2_ALT_BSUX, 0), data(4, 2));
        assert_eq!(
            in_replacement(b"g<+1>", 0, 3),
            (Ok((ESC_g, u32::from(b'g'))), 1)
        );
    }

    /// The text without `//` comments, which the original has since its
    /// sources were formatted with clang-format.
    fn without_line_comments(text: &str) -> String {
        text.lines()
            .map(|line| line.split("//").next().unwrap())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Reads a source file of the original.
    fn original(root: &std::path::Path, path: &str) -> String {
        let bytes = std::fs::read(root.join(path))
            .unwrap_or_else(|_| panic!("{path} is missing, clone the original"));
        String::from_utf8_lossy(&bytes).into_owned()
    }

    #[test]
    fn escape_values_and_table_match_the_original() {
        let Some(workspace) = crate::tests_workspace::root() else {
            return;
        };
        // The values of the port by name, from its own source.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = std::fs::read_to_string(root.join("src/compile/escape.rs")).unwrap();
        let ours: std::collections::BTreeMap<&str, i32> = source
            .lines()
            .filter_map(|line| {
                let (name, value) = line
                    .strip_prefix("pub(crate) const ")?
                    .split_once(": i32 = ")?;
                Some((name, value.trim_end_matches(';').parse().ok()?))
            })
            .filter(|(name, _)| name.starts_with("ESC_"))
            .collect();

        // The enumeration of the original numbers the escapes from 1.
        let header = original(&workspace, "upstream/src/pcre2_internal.h");
        let first = header.find("ESC_A = 1,").expect("the escapes");
        let start = header[..first].rfind("enum {").unwrap() + "enum {".len();
        let end = first + header[first..].find("};").unwrap();
        let enumeration = without_line_comments(&header[start..end]);
        let names: Vec<&str> = enumeration
            .split(',')
            .map(|name| name.split('=').next().unwrap().trim())
            .filter(|name| !name.is_empty())
            .collect();
        assert_eq!(names.len(), ours.len());
        for (name, value) in names.iter().zip(1..) {
            assert_eq!(ours.get(name), Some(&value), "{name}");
        }

        // The table of the original for the characters from 0 to z.
        let compile = original(&workspace, "upstream/src/pcre2_compile.c");
        let start = compile
            .find("static const short int escapes[] = {")
            .expect("the escape table");
        let body = &compile[start..];
        let table =
            without_line_comments(&body[body.find('{').unwrap() + 1..body.find("};").unwrap()]);
        let mut rest = table.as_str();
        let mut text = String::new();
        while let Some(comment) = rest.find("/*") {
            text.push_str(&rest[..comment]);
            rest = &rest[comment + rest[comment..].find("*/").unwrap() + 2..];
        }
        text.push_str(rest);
        let entries: Vec<i32> = text
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                if let Some(name) = entry.strip_prefix('-') {
                    -ours[name]
                } else if let Some(offset) = entry.strip_prefix("ESCAPES_FIRST+0x") {
                    i32::from(b'0') + i32::from_str_radix(offset, 16).unwrap()
                } else {
                    match entry {
                        "0" => 0,
                        "CHAR_BEL" => 0x07,
                        "CHAR_HT" => 0x09,
                        "CHAR_LF" => 0x0a,
                        "CHAR_FF" => 0x0c,
                        "CHAR_CR" => 0x0d,
                        "CHAR_ESC" => 0x1b,
                        other => panic!("an unknown table entry {other}"),
                    }
                }
            })
            .collect();
        assert_eq!(entries.len(), usize::from(b'z' - b'0') + 1);
        for (c, entry) in (b'0'..=b'z').zip(entries) {
            assert_eq!(escape_entry(c), entry, "the entry of {}", c as char);
        }
    }
}
