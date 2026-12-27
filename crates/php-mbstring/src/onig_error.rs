// Derived from Oniguruma 6.9.9 src/regerror.c, with the UTF-16 and UTF-32 decoders of
// src/utf16_be.c, utf16_le.c, utf32_be.c and utf32_le.c
//   Copyright (c) 2002-2022  K.Kosako (regerror.c), 2002-2020 (utf16_be.c, utf32_be.c,
//   utf32_le.c), 2002-2023 (utf16_le.c)
//   All rights reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause
//! `onig_error_code_to_str()`: the text of an Oniguruma error code, which
//! PHP prints after `"mbregex compile err: "`.  The codes that name a group
//! or property quote the offending part of the pattern, at most 27 bytes of
//! it, in ASCII (`to_ascii`).

/// `MAX_ERROR_PAR_LEN - 3`: room for the quoted name.
const PAR_LEN: usize = 27;

/// How the pattern's characters are read when a name is quoted: UTF-16 and
/// UTF-32 (`ONIGENC_MBC_MINLEN > 1`) are decoded, the rest copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Units {
    Bytes,
    Utf16Be,
    Utf16Le,
    Utf32Be,
    Utf32Le,
}

impl Units {
    /// The units of a [`crate::mbregex::ENC_NAME_MAP`] encoding.
    pub(crate) fn of(mbctype: usize) -> Self {
        match mbctype {
            2 => Self::Utf16Be,
            3 => Self::Utf16Le,
            4 => Self::Utf32Be,
            5 => Self::Utf32Le,
            _ => Self::Bytes,
        }
    }
}

/// The part of the pattern an error names: `pattern[range]`.  The decoders
/// may read past the range, as Oniguruma's do (`ARG_UNUSED end`); bytes
/// past the pattern read as 0.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Par<'a> {
    pub(crate) pattern: &'a [u8],
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) units: Units,
}

/// `onig_error_code_to_format()`.
pub(crate) fn error_code_to_format(code: i32) -> &'static str {
    match code {
        -1 => "mismatch",
        -2 => "no support in this configuration",
        -3 => "abort",
        -5 => "fail to memory allocation",
        -15 => "match-stack limit over",
        -16 => "parse depth limit over",
        -17 => "retry-limit-in-match over",
        -18 => "retry-limit-in-search over",
        -19 => "subexp-call-limit-in-search over",
        -6 => "undefined type (bug)",
        -11 => "internal parser error (bug)",
        -12 => "stack error (bug)",
        -13 => "undefined bytecode (bug)",
        -14 => "unexpected bytecode (bug)",
        -21 => "default multibyte-encoding is not set",
        -22 => "can't convert to wide-char on specified multibyte-encoding",
        -23 => "fail to initialize",
        -30 => "invalid argument",
        -100 => "end pattern at left brace",
        -101 => "end pattern at left bracket",
        -102 => "empty char-class",
        -103 => "premature end of char-class",
        -104 => "end pattern at escape",
        -105 => "end pattern at meta",
        -106 => "end pattern at control",
        -108 => "invalid meta-code syntax",
        -109 => "invalid control-code syntax",
        -110 => "char-class value at end of range",
        -111 => "char-class value at start of range",
        -112 => "unmatched range specifier in char-class",
        -113 => "target of repeat operator is not specified",
        -114 => "target of repeat operator is invalid",
        -115 => "nested repeat operator",
        -116 => "unmatched close parenthesis",
        -117 => "end pattern with unmatched parenthesis",
        -118 => "end pattern in group",
        -119 => "undefined group option",
        -120 => "invalid group option",
        -121 => "invalid POSIX bracket type",
        -122 => "invalid pattern in look-behind",
        -123 => "invalid repeat range {lower,upper}",
        -200 => "too big number",
        -201 => "too big number for repeat range",
        -202 => "upper is smaller than lower in repeat range",
        -203 => "empty range in char class",
        -204 => "mismatch multibyte code length in char-class range",
        -205 => "too many multibyte code ranges are specified",
        -206 => "too short multibyte code string",
        -207 => "too big backref number",
        -208 => "invalid backref number/name",
        -209 => "numbered backref/call is not allowed. (use name)",
        -210 => "too many captures",
        -401 => "too big wide-char value",
        -212 => "too long wide-char value",
        -213 => "undefined operator",
        -400 => "invalid code point value",
        -214 => "group name is empty",
        -215 => "invalid group name <%n>",
        -216 => "invalid char in group name <%n>",
        -217 => "undefined name <%n> reference",
        -218 => "undefined group <%n> reference",
        -219 => "multiplex defined name <%n>",
        -220 => "multiplex definition name <%n> call",
        -221 => "never ending recursion",
        -222 => "group number is too big for capture history",
        -223 => "invalid character property name {%n}",
        -224 => "invalid if-else syntax",
        -225 => "invalid absent group pattern",
        -226 => "invalid absent group generator pattern",
        -227 => "invalid callout pattern",
        -228 => "invalid callout name",
        -229 => "undefined callout name",
        -230 => "invalid callout body",
        -231 => "invalid callout tag name",
        -232 => "invalid callout arg",
        -402 => "not supported encoding combination",
        -403 => "invalid combination of options",
        -406 => "very inefficient pattern",
        -500 => "library is not initialized",
        _ => "undefined error code",
    }
}

/// `onig_is_error_code_needs_param()`: the codes whose text quotes a name.
pub(crate) fn error_code_needs_param(code: i32) -> bool {
    matches!(code, -223..=-215) && code != -221 && code != -222
}

/// Byte `i` of the pattern, 0 past its end.
fn at(pattern: &[u8], i: usize) -> u32 {
    pattern.get(i).copied().map_or(0, u32::from)
}

/// `enclen()` and `ONIGENC_MBC_TO_CODE()` of the multi-unit encodings.
fn decode(units: Units, pattern: &[u8], p: usize) -> (usize, u32) {
    let b = |k| at(pattern, p + k);
    match units {
        Units::Utf16Be | Units::Utf16Le => {
            let (hi, lo, hi2, lo2) = if units == Units::Utf16Be {
                (b(0), b(1), b(2), b(3))
            } else {
                (b(1), b(0), b(3), b(2))
            };
            if hi & 0xfc == 0xd8 {
                // C's int arithmetic, wrapped into the unsigned code point
                // when the second unit is no low surrogate.
                let high = ((hi - 0xd8) << 2) + ((lo & 0xc0) >> 6) + 1;
                let low = ((lo & 0x3f) << 2).wrapping_add(hi2.wrapping_sub(0xdc));
                (4, (high << 16).wrapping_add(low << 8).wrapping_add(lo2))
            } else {
                (2, hi * 256 + lo)
            }
        }
        Units::Utf32Be => (4, (((b(0) & 0x7f) * 256 + b(1)) * 256 + b(2)) * 256 + b(3)),
        Units::Utf32Le => (4, (((b(3) & 0x7f) * 256 + b(2)) * 256 + b(1)) * 256 + b(0)),
        Units::Bytes => (1, b(0)),
    }
}

/// `to_ascii()`: the quoted name and whether it was cut short.
fn to_ascii(par: Option<Par<'_>>) -> (Vec<u8>, bool) {
    let Some(par) = par else {
        return (Vec::new(), false);
    };
    let name = par.pattern.get(par.start..par.end).unwrap_or_default();
    if par.units == Units::Bytes {
        let len = name.len().min(PAR_LEN);
        return (name[..len].to_vec(), PAR_LEN < name.len());
    }
    let mut buf = Vec::with_capacity(PAR_LEN);
    let mut p = par.start;
    while p < par.end {
        let (len, code) = decode(par.units, par.pattern, p);
        if code >= 0x80 {
            if code > 0xffff && buf.len() + 10 <= PAR_LEN {
                let [b3, b2, b1, b0] = code.to_be_bytes();
                buf.extend_from_slice(format!("\\x{b3:02x}{b2:02x}{b1:02x}{b0:02x}").as_bytes());
            } else if buf.len() + 6 <= PAR_LEN {
                let [_, _, b1, b0] = code.to_be_bytes();
                buf.extend_from_slice(format!("\\x{b1:02x}{b0:02x}").as_bytes());
            } else {
                break;
            }
        } else {
            buf.push(code.to_be_bytes()[3]);
        }
        p += len;
        if buf.len() >= PAR_LEN {
            break;
        }
    }
    (buf, p < par.end)
}

/// `onig_error_code_to_str()`; `par` is the `OnigErrorInfo` of a failed
/// compilation (`None` when there is none, or it names nothing).
pub(crate) fn error_code_to_str(code: i32, par: Option<Par<'_>>) -> Vec<u8> {
    let format = error_code_to_format(code).as_bytes();
    if !error_code_needs_param(code) {
        return format.to_vec();
    }
    let (name, is_over) = to_ascii(par);
    let mut out = Vec::with_capacity(format.len() + name.len() + 3);
    let mut q = 0;
    while q < format.len() {
        if format[q] == b'%' {
            q += 1;
            if format.get(q) == Some(&b'n') {
                out.extend_from_slice(&name);
                if is_over {
                    out.extend_from_slice(b"...");
                }
                q += 1;
                continue;
            }
        }
        if let Some(&c) = format.get(q) {
            out.push(c);
        }
        q += 1;
    }
    out
}
