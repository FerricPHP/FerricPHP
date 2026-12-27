//! The POSIX interface, `regcomp()`, `regexec()` and `regerror()` over the
//! library. After pcre2posix.c and pcre2posix.h.
//!
//! The original is a C wrapper with a structure that the caller owns. Here
//! `regcomp()` gives a [`RegexT`], or a [`RegcompError`] with the offset that
//! `regerror()` shows. Strings are slices, so the end of a pattern or a
//! subject is the end of its slice, where the original looks for a zero
//! unless `REG_PEND` or `REG_STARTEND` gives the end.

use crate::compile::{compile, Code};
use crate::consts::*;
use crate::internal::COMPILE_ERROR_BASE;
use crate::match_data::MatchData;
use crate::r#match::match_pattern;

// The flags of regcomp() and regexec().
/// Letters match without regard to case, `PCRE2_CASELESS`.
pub const REG_ICASE: i32 = 0x0001;
/// `^` and `$` match at newlines, `PCRE2_MULTILINE`.
pub const REG_NEWLINE: i32 = 0x0002;
/// The start of the subject is not the start of a line, `PCRE2_NOTBOL`.
pub const REG_NOTBOL: i32 = 0x0004;
/// The end of the subject is not the end of a line, `PCRE2_NOTEOL`.
pub const REG_NOTEOL: i32 = 0x0008;
/// `.` matches a newline too, `PCRE2_DOTALL`.
pub const REG_DOTALL: i32 = 0x0010;
/// `regexec()` reports no captured strings.
pub const REG_NOSUB: i32 = 0x0020;
/// The pattern and the subject are UTF-8, `PCRE2_UTF`.
pub const REG_UTF: i32 = 0x0040;
/// `regexec()` takes the start and end of the subject from the first
/// entry of its offsets.
pub const REG_STARTEND: i32 = 0x0080;
/// An empty string is no match, `PCRE2_NOTEMPTY`.
pub const REG_NOTEMPTY: i32 = 0x0100;
/// Quantifiers are lazy unless followed by `?`, `PCRE2_UNGREEDY`.
pub const REG_UNGREEDY: i32 = 0x0200;
/// Classes such as `\w` follow the Unicode properties, `PCRE2_UCP`.
pub const REG_UCP: i32 = 0x0400;
/// The end of the pattern is the end of its slice anyway.
pub const REG_PEND: i32 = 0x0800;
/// The pattern is a literal string, `PCRE2_LITERAL`.
pub const REG_NOSPEC: i32 = 0x1000;
/// Defined for programs written for POSIX. It changes nothing.
pub const REG_EXTENDED: i32 = 0;

/// The flags that `regcomp()` knows. Any other one is refused.
#[doc(hidden)]
pub const REG_CFLAGS: i32 = REG_ICASE
    | REG_NEWLINE
    | REG_DOTALL
    | REG_NOSUB
    | REG_UTF
    | REG_UCP
    | REG_UNGREEDY
    | REG_PEND
    | REG_NOSPEC;

/// The flags that `regexec()` knows. Any other one is refused.
#[doc(hidden)]
pub const REG_EFLAGS: i32 = REG_NOTBOL | REG_NOTEOL | REG_NOTEMPTY | REG_STARTEND;

// The error codes.
/// An internal error.
pub const REG_ASSERT: i32 = 1;
/// Bad contents of `{}`.
pub const REG_BADBR: i32 = 2;
/// A bad pattern.
pub const REG_BADPAT: i32 = 3;
/// A quantifier with nothing to repeat.
pub const REG_BADRPT: i32 = 4;
/// A `{` without its `}`.
pub const REG_EBRACE: i32 = 5;
/// A `[` without its `]`.
pub const REG_EBRACK: i32 = 6;
/// A collating element that is not supported.
pub const REG_ECOLLATE: i32 = 7;
/// An unknown class name.
pub const REG_ECTYPE: i32 = 8;
/// A bad escape.
pub const REG_EESCAPE: i32 = 9;
/// An empty expression.
pub const REG_EMPTY: i32 = 10;
/// A `(` without its `)`.
pub const REG_EPAREN: i32 = 11;
/// A bad range in a class.
pub const REG_ERANGE: i32 = 12;
/// The pattern is too large.
pub const REG_ESIZE: i32 = 13;
/// Out of memory.
pub const REG_ESPACE: i32 = 14;
/// A back reference to a group that does not exist.
pub const REG_ESUBREG: i32 = 15;
/// A bad argument.
pub const REG_INVARG: i32 = 16;
/// No match.
pub const REG_NOMATCH: i32 = 17;

/// The POSIX codes of the compile errors from 100 to 123, `eint1`.
const EINT1: [i32; 24] = [
    0,           // no error
    REG_EESCAPE, // \ at end of pattern
    REG_EESCAPE, // \c at end of pattern
    REG_EESCAPE, // unrecognized character follows \
    REG_BADBR,   // numbers out of order in {} quantifier
    REG_BADBR,   // number too big in {} quantifier
    REG_EBRACK,  // missing terminating ] for character class
    REG_ECTYPE,  // invalid escape sequence in character class
    REG_ERANGE,  // range out of order in character class
    REG_BADRPT,  // nothing to repeat
    REG_ASSERT,  // internal error: unexpected repeat
    REG_BADPAT,  // unrecognized character after (? or (?-
    REG_BADPAT,  // POSIX named classes are supported only within a class
    REG_BADPAT,  // POSIX collating elements are not supported
    REG_EPAREN,  // missing )
    REG_ESUBREG, // reference to non-existent subpattern
    REG_INVARG,  // pattern passed as NULL
    REG_INVARG,  // unknown compile-time option bit(s)
    REG_EPAREN,  // missing ) after (?# comment
    REG_ESIZE,   // parentheses nested too deeply
    REG_ESIZE,   // regular expression too large
    REG_ESPACE,  // failed to get memory
    REG_EPAREN,  // unmatched closing parenthesis
    REG_ASSERT,  // internal error: code overflow
];

/// The compile errors from 124 on that have a code other than
/// `REG_BADPAT`, `eint2`.
const EINT2: [(i32, i32); 8] = [
    (30, REG_ECTYPE),   // unknown POSIX class name
    (32, REG_INVARG),   // this version of PCRE2 does not have Unicode support
    (37, REG_EESCAPE),  // PCRE2 does not support \L, \l, \N{name}, \U, or \u
    (56, REG_INVARG),   // internal error: unknown newline setting
    (92, REG_INVARG),   // invalid option bits with PCRE2_LITERAL
    (98, REG_EESCAPE),  // missing digit after \0 in NO_BS0 mode
    (99, REG_EESCAPE),  // \K in lookaround
    (102, REG_EESCAPE), // \ddd octal > \377 in PYTHON_OCTAL mode
];

/// The texts of the error codes, `pstring`.
const MESSAGES: [&str; 18] = [
    "",
    "internal error",
    "invalid repeat counts in {}",
    "pattern error",
    "? * + invalid",
    "unbalanced {}",
    "unbalanced []",
    "collation error - not relevant",
    "bad class",
    "bad escape sequence",
    "empty expression",
    "unbalanced ()",
    "bad range inside []",
    "expression too big",
    "failed to get memory",
    "bad back reference",
    "bad argument",
    "match failed",
];

/// A compiled pattern, `regex_t` of the original.
#[derive(Debug)]
pub struct RegexT {
    code: Code,
    /// The number of capture groups.
    pub re_nsub: usize,
    /// The flags that the pattern was compiled with.
    pub re_cflags: i32,
}

impl RegexT {
    /// The compiled pattern of the library.
    pub fn code(&self) -> &Code {
        &self.code
    }
}

/// A failed `regcomp()`. The offset in the pattern is the one of the
/// library, which `regerror()` shows. It is `usize::MAX` when the flags are
/// refused before the pattern is looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegcompError {
    /// The POSIX error code, one of the `REG_` errors.
    pub code: i32,
    /// The offset in the pattern where the error was found.
    pub erroffset: usize,
}

/// The offsets of a captured string, `regmatch_t`. An unset group has -1 in
/// both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)]
pub struct RegMatch {
    /// The offset of the start.
    pub rm_so: i32,
    /// The offset of the end.
    pub rm_eo: i32,
}

/// Compiles a pattern with POSIX flags, `pcre2_regcomp()`. An unknown flag
/// gives `REG_INVARG`.
pub fn regcomp(pattern: &[u8], cflags: i32) -> Result<RegexT, RegcompError> {
    if cflags & !REG_CFLAGS != 0 {
        return Err(RegcompError {
            code: REG_INVARG,
            erroffset: usize::MAX,
        });
    }
    let mut options = 0;
    for (flag, option) in [
        (REG_ICASE, PCRE2_CASELESS),
        (REG_NEWLINE, PCRE2_MULTILINE),
        (REG_DOTALL, PCRE2_DOTALL),
        (REG_NOSPEC, PCRE2_LITERAL),
        (REG_UTF, PCRE2_UTF),
        (REG_UCP, PCRE2_UCP),
        (REG_UNGREEDY, PCRE2_UNGREEDY),
    ] {
        if cflags & flag != 0 {
            options |= option;
        }
    }
    match compile(pattern, options, None) {
        Ok(code) => Ok(RegexT {
            re_nsub: usize::from(code.real_code().top_bracket),
            code,
            re_cflags: cflags,
        }),
        Err(error) => Err(RegcompError {
            code: regcomp_error(error.code),
            erroffset: error.offset,
        }),
    }
}

/// The POSIX code of a compile error. A UTF error is a pattern error.
#[doc(hidden)]
pub fn regcomp_error(errorcode: i32) -> i32 {
    if errorcode < COMPILE_ERROR_BASE {
        return REG_BADPAT;
    }
    let number = errorcode - COMPILE_ERROR_BASE;
    if let Some(&code) = EINT1.get(number as usize) {
        return code;
    }
    EINT2
        .iter()
        .find(|&&(error, _)| error == number)
        .map_or(REG_BADPAT, |&(_, code)| code)
}

/// Matches a compiled pattern, `pcre2_regexec()`. The first `nmatch`
/// entries of `pmatch` get the offsets of the groups, unless the pattern
/// was compiled with `REG_NOSUB`. With `REG_STARTEND` the first entry of
/// `pmatch` gives the part of the string to match, and the offsets stay
/// relative to the whole string. An offset past `i32::MAX` cannot be given,
/// and its group gets -1 in both offsets. Returns 0 or a POSIX error code,
/// `REG_INVARG` for an unknown flag.
pub fn regexec(
    preg: &RegexT,
    string: &[u8],
    nmatch: usize,
    pmatch: Option<&mut [RegMatch]>,
    eflags: i32,
) -> i32 {
    if eflags & !REG_EFLAGS != 0 {
        return REG_INVARG;
    }
    let mut options = 0;
    if eflags & REG_NOTBOL != 0 {
        options |= PCRE2_NOTBOL;
    }
    if eflags & REG_NOTEOL != 0 {
        options |= PCRE2_NOTEOL;
    }
    if eflags & REG_NOTEMPTY != 0 {
        options |= PCRE2_NOTEMPTY;
    }

    let nmatch = match &pmatch {
        Some(pmatch) if preg.re_cflags & REG_NOSUB == 0 => nmatch.min(pmatch.len()),
        _ => 0,
    };

    // The start moves the string rather than being a starting offset.
    // Offsets outside the string are refused.
    let (start, end) = if eflags & REG_STARTEND != 0 {
        let Some(first) = pmatch.as_deref().and_then(<[RegMatch]>::first) else {
            return REG_INVARG;
        };
        let (Ok(start), Ok(end)) = (usize::try_from(first.rm_so), usize::try_from(first.rm_eo))
        else {
            return REG_INVARG;
        };
        (start, end)
    } else {
        (0, string.len())
    };
    let Some(part) = string.get(start..end) else {
        return REG_INVARG;
    };

    let mut data = MatchData::from_pattern(&preg.code);
    let rc = match_pattern(&preg.code, part, 0, options, &mut data, None);
    if rc >= 0 {
        let pmatch = pmatch.unwrap_or_default();
        let ovector = data.ovector();
        // A result of 0 says that all the pairs of the block were set.
        let set = if rc == 0 {
            ovector.len() / 2
        } else {
            rc as usize
        };
        for (i, entry) in pmatch[..nmatch].iter_mut().enumerate() {
            *entry = if i < set {
                reg_match(ovector[2 * i], ovector[2 * i + 1], start)
            } else {
                UNSET_MATCH
            };
        }
        return 0;
    }

    regexec_error(rc)
}

/// The offsets of an unset group.
#[doc(hidden)]
pub const UNSET_MATCH: RegMatch = RegMatch {
    rm_so: -1,
    rm_eo: -1,
};

/// The offsets of a group from a pair of the ovector, moved by the start
/// of `REG_STARTEND`. A group that is unset or ends past `i32::MAX` is
/// unset, pcre2posix.c, pcre2_regexec().
#[doc(hidden)]
pub fn reg_match(start: usize, end: usize, moved: usize) -> RegMatch {
    let offset = |value: usize| {
        if value == PCRE2_UNSET {
            None
        } else {
            value
                .checked_add(moved)
                .and_then(|value| i32::try_from(value).ok())
        }
    };
    match (offset(start), offset(end)) {
        (Some(rm_so), Some(rm_eo)) => RegMatch { rm_so, rm_eo },
        _ => UNSET_MATCH,
    }
}

/// The POSIX code of a match that failed. The limits and the memory give
/// `REG_ESPACE`, and the errors of the pattern that only a match finds give
/// `REG_BADPAT`.
#[doc(hidden)]
pub fn regexec_error(rc: i32) -> i32 {
    if (PCRE2_ERROR_UTF8_ERR21..=PCRE2_ERROR_UTF8_ERR1).contains(&rc) {
        return REG_INVARG;
    }
    match rc {
        PCRE2_ERROR_BAD_BACKSLASH_K | PCRE2_ERROR_RECURSELOOP => REG_BADPAT,
        PCRE2_ERROR_DEPTHLIMIT
        | PCRE2_ERROR_HEAPLIMIT
        | PCRE2_ERROR_MATCHLIMIT
        | PCRE2_ERROR_JIT_STACKLIMIT
        | PCRE2_ERROR_NOMEMORY => REG_ESPACE,
        PCRE2_ERROR_NOMATCH => REG_NOMATCH,
        PCRE2_ERROR_BADMODE
        | PCRE2_ERROR_BADMAGIC
        | PCRE2_ERROR_BADOFFSET
        | PCRE2_ERROR_BADOFFSETLIMIT
        | PCRE2_ERROR_BADOPTION
        | PCRE2_ERROR_BADUTFOFFSET
        | PCRE2_ERROR_NULL => REG_INVARG,
        _ => REG_ASSERT,
    }
}

/// Writes the message of a POSIX error code into a buffer, with a zero
/// after it, `pcre2_regerror()`. A longer message is cut, and the zero
/// still ends it in a buffer with any room. The offset of a failed
/// compilation follows the message, unless it is `usize::MAX`. Returns the
/// size that the whole message needs, with its zero.
pub fn regerror(errcode: i32, erroffset: Option<usize>, errbuf: &mut [u8]) -> usize {
    let message = usize::try_from(errcode)
        .ok()
        .filter(|&code| code > 0)
        .and_then(|code| MESSAGES.get(code))
        .copied()
        .unwrap_or("unknown error code");
    let mut text = message.as_bytes().to_vec();
    if let Some(offset) = erroffset.filter(|&offset| offset != usize::MAX) {
        text.extend_from_slice(format!(" at offset {offset}").as_bytes());
    }
    if let Some(room) = errbuf.len().checked_sub(1) {
        let length = text.len().min(room);
        errbuf[..length].copy_from_slice(&text[..length]);
        errbuf[length] = 0;
    }
    text.len() + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_matches_with_the_offsets_of_its_groups() {
        let regex = regcomp(b"(a)(x)?(b)", 0).unwrap();
        assert_eq!(regex.re_nsub, 3);
        let mut pmatch = [RegMatch::default(); 5];
        assert_eq!(regexec(&regex, b"zab", 5, Some(&mut pmatch), 0), 0);
        let pairs: Vec<_> = pmatch.iter().map(|m| (m.rm_so, m.rm_eo)).collect();
        assert_eq!(pairs, [(1, 3), (1, 2), (-1, -1), (2, 3), (-1, -1)]);
        assert_eq!(regexec(&regex, b"zzz", 0, None, 0), REG_NOMATCH);
    }

    #[test]
    fn startend_moves_the_string_and_keeps_its_offsets() {
        let regex = regcomp(b"^b", 0).unwrap();
        let mut pmatch = [RegMatch { rm_so: 1, rm_eo: 2 }];
        assert_eq!(
            regexec(&regex, b"abc", 1, Some(&mut pmatch), REG_STARTEND),
            0
        );
        assert_eq!(pmatch[0], RegMatch { rm_so: 1, rm_eo: 2 });
        assert_eq!(regexec(&regex, b"abc", 0, None, REG_STARTEND), REG_INVARG);
        for (rm_so, rm_eo) in [(2, 9), (-1, 2), (0, -1), (2, 1)] {
            let mut outside = [RegMatch { rm_so, rm_eo }];
            assert_eq!(
                regexec(&regex, b"abc", 1, Some(&mut outside), REG_STARTEND),
                REG_INVARG
            );
        }
    }

    #[test]
    fn compile_errors_have_posix_codes_and_offsets() {
        let error = |pattern: &[u8], cflags| regcomp(pattern, cflags).unwrap_err();
        assert_eq!(
            error(b"a[b", 0),
            RegcompError {
                code: REG_EBRACK,
                erroffset: 3
            }
        );
        assert_eq!(error(b"[[:bad:]]", 0).code, REG_ECTYPE);
        assert_eq!(error(b"(?<", 0).code, REG_BADPAT);
        assert_eq!(error(b"\xff", REG_UTF).code, REG_BADPAT);
        assert_eq!(
            error(b"a", REG_NOTBOL),
            RegcompError {
                code: REG_INVARG,
                erroffset: usize::MAX
            }
        );
    }

    #[test]
    fn unknown_flags_of_a_match_are_refused() {
        let regex = regcomp(b"a", 0).unwrap();
        assert_eq!(regexec(&regex, b"a", 0, None, REG_ICASE), REG_INVARG);
        assert_eq!(regexec(&regex, b"a", 0, None, 1 << 20), REG_INVARG);
    }

    #[test]
    fn the_errors_of_a_match_have_posix_codes() {
        let code = |pattern: &[u8], subject: &[u8]| {
            regexec(&regcomp(pattern, 0).unwrap(), subject, 0, None, 0)
        };
        assert_eq!(code(b"(*LIMIT_DEPTH=1)(a)", b"a"), REG_ESPACE);
        assert_eq!(code(b"(*LIMIT_MATCH=1)(a)", b"a"), REG_ESPACE);
        assert_eq!(code(b"(?R)", b"a"), REG_BADPAT);
        assert_eq!(code(b"(?(DEFINE)(?<k>b\\K))a(?=(?&k))", b"ab"), REG_BADPAT);
        assert_eq!(regexec_error(PCRE2_ERROR_BADOFFSET), REG_INVARG);
        assert_eq!(regexec_error(PCRE2_ERROR_JIT_STACKLIMIT), REG_ESPACE);
    }

    #[test]
    fn offsets_past_the_range_of_an_int_are_unset() {
        let big = i32::MAX as usize;
        assert_eq!(
            reg_match(1, big, 0),
            RegMatch {
                rm_so: 1,
                rm_eo: i32::MAX
            }
        );
        assert_eq!(reg_match(1, big, 1), UNSET_MATCH);
        assert_eq!(reg_match(PCRE2_UNSET, 2, 0), UNSET_MATCH);
        assert_eq!(reg_match(usize::MAX - 1, usize::MAX - 1, 5), UNSET_MATCH);
    }

    #[test]
    fn messages_are_cut_to_the_buffer() {
        let mut buffer = [0xffu8; 40];
        let size = regerror(REG_EBRACK, Some(3), &mut buffer);
        assert_eq!(size, 26);
        assert_eq!(&buffer[..26], b"unbalanced [] at offset 3\0");
        let mut small = [0xffu8; 5];
        assert_eq!(regerror(REG_NOMATCH, None, &mut small), 13);
        assert_eq!(&small, b"matc\0");
        assert_eq!(regerror(99, None, &mut []), 19);
        assert_eq!(regerror(0, None, &mut buffer), 19);
        // The offset is not cut to an int, and the greatest one means none.
        assert_eq!(
            regerror(REG_EBRACK, Some(i32::MAX as usize + 1), &mut buffer),
            "unbalanced [] at offset 2147483648\0".len()
        );
        assert_eq!(regerror(REG_EBRACK, Some(usize::MAX), &mut buffer), 14);
    }
}
