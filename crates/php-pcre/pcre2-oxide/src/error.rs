//! The texts of the error messages. After pcre2_error.c.
//!
//! Error numbers are positive for compile-time errors and negative for
//! match-time and UTF errors. All of them are distinct.

use crate::code_unit::CodeUnit;
use crate::consts::{
    PCRE2_ERROR_BADDATA, PCRE2_ERROR_CANCELLED, PCRE2_ERROR_NOMEMORY, PCRE2_ERROR_TIMEOUT,
    PCRE2_ERROR_WORKLIMIT,
};
use crate::internal::COMPILE_ERROR_BASE;

/// The number of the error for `\C` in a lookbehind, whose message names
/// the UTF form of the library.
const BACKSLASH_C_IN_LOOKBEHIND: i32 = COMPILE_ERROR_BASE + 36;

/// Returns the text of an error message, or `None` for a number that is no
/// error number. Zero is "no error", as in pcre2_error.c.
pub fn error_message(enumber: i32) -> Option<&'static str> {
    match enumber {
        PCRE2_ERROR_WORKLIMIT => return Some("work limit exceeded"),
        PCRE2_ERROR_TIMEOUT => return Some("match timed out"),
        PCRE2_ERROR_CANCELLED => return Some("match cancelled"),
        _ => {}
    }
    let (texts, index) = if enumber >= COMPILE_ERROR_BASE {
        (COMPILE_ERROR_TEXTS, (enumber - COMPILE_ERROR_BASE) as usize)
    } else if enumber <= 0 {
        (MATCH_ERROR_TEXTS, enumber.unsigned_abs() as usize)
    } else {
        return None;
    };
    texts.get(index).copied()
}

/// The text of an error message in the library of a width. One message
/// names the UTF form, and the text of `error_message` is the one of the
/// 8-bit library. Only `error_message` has the texts of the port's own
/// errors.
fn error_message_of<U: CodeUnit>(enumber: i32) -> Option<&'static str> {
    match (enumber, U::WIDTH) {
        // The original does not know the numbers of the port.
        (PCRE2_ERROR_WORKLIMIT | PCRE2_ERROR_TIMEOUT | PCRE2_ERROR_CANCELLED, _) => None,
        (BACKSLASH_C_IN_LOOKBEHIND, 16) => {
            Some("\\C is not allowed in a lookbehind assertion in UTF-16 mode")
        }
        (BACKSLASH_C_IN_LOOKBEHIND, 32) => {
            Some("\\C is not allowed in a lookbehind assertion in UTF-32 mode")
        }
        _ => error_message(enumber),
    }
}

/// `pcre2_get_error_message()`. Copies the message into the buffer with a
/// zero after it, in code units of the buffer. Returns the length of the
/// message, `PCRE2_ERROR_BADDATA` for an unknown error number, or
/// `PCRE2_ERROR_NOMEMORY` when the buffer is too small. A message that
/// does not fit is cut, and the zero is still written. The number is
/// checked before the size of the buffer.
pub fn get_error_message<U: CodeUnit>(enumber: i32, buffer: &mut [U]) -> i32 {
    let Some(message) = error_message_of::<U>(enumber) else {
        return PCRE2_ERROR_BADDATA;
    };
    if buffer.is_empty() {
        return PCRE2_ERROR_NOMEMORY;
    }
    let length = message.len().min(buffer.len() - 1);
    for (unit, &byte) in buffer.iter_mut().zip(&message.as_bytes()[..length]) {
        *unit = U::from_u32(u32::from(byte));
    }
    buffer[length] = U::default();
    if length < message.len() {
        PCRE2_ERROR_NOMEMORY
    } else {
        length as i32
    }
}

/// The texts of the compile-time errors. The first one belongs to
/// `COMPILE_ERROR_BASE`.
const COMPILE_ERROR_TEXTS: &[&str] = &[
    "no error",
    "\\ at end of pattern",
    "\\c at end of pattern",
    "unrecognized character follows \\",
    "numbers out of order in {} quantifier",
    "number too big in {} quantifier",
    "missing terminating ] for character class",
    "escape sequence is invalid in character class",
    "range out of order in character class",
    "quantifier does not follow a repeatable item",
    "internal error: unexpected repeat",
    "unrecognized character after (? or (?-",
    "POSIX named classes are supported only within a class",
    "POSIX collating elements are not supported",
    "missing closing parenthesis",
    "reference to non-existent subpattern",
    "pattern passed as NULL with non-zero length",
    "unrecognised compile-time option bit(s)",
    "missing ) after (?# comment",
    "parentheses are too deeply nested",
    "regular expression is too large",
    "failed to allocate heap memory",
    "unmatched closing parenthesis",
    "internal error: code overflow",
    "missing closing parenthesis for condition",
    "length of lookbehind assertion is not limited",
    "a relative value of zero is not allowed",
    "conditional subpattern contains more than two branches",
    "atomic assertion expected after (?( or (?(?C)",
    "digit expected after (?+",
    "unknown POSIX class name",
    "internal error in pcre2_study(): should not occur",
    "this version of PCRE2 does not have Unicode support",
    "parentheses are too deeply nested (stack check)",
    "character code point value in \\x{} or \\o{} is too large",
    "lookbehind is too complicated",
    "\\C is not allowed in a lookbehind assertion in UTF-8 mode",
    "PCRE2 does not support \\F, \\L, \\l, \\N{name}, \\U, or \\u",
    "number after (?C is greater than 255",
    "closing parenthesis for (?C expected",
    "invalid escape sequence in (*VERB) name",
    "unrecognized character after (?P",
    "syntax error in subpattern name (missing terminator?)",
    "two named subpatterns have the same name (PCRE2_DUPNAMES not set)",
    "subpattern name must start with a non-digit",
    "this version of PCRE2 does not have support for \\P, \\p, or \\X",
    "malformed \\P or \\p sequence",
    "unknown property after \\P or \\p",
    "subpattern name is too long (maximum 128 code units)",
    "too many named subpatterns (maximum 10000)",
    "invalid range in character class",
    "octal value is greater than \\377 in 8-bit non-UTF-8 mode",
    "internal error: overran compiling workspace",
    "internal error: previously-checked referenced subpattern not found",
    "DEFINE subpattern contains more than one branch",
    "missing opening brace after \\o",
    "internal error: unknown newline setting",
    "\\g is not followed by a braced, angle-bracketed, or quoted name/number or by a plain number",
    "(?R (recursive pattern call) must be followed by a closing parenthesis",
    "obsolete error (should not occur)",
    "(*VERB) not recognized or malformed",
    "subpattern number is too big",
    "subpattern name expected",
    "internal error: parsed pattern overflow",
    "non-octal character in \\o{} (closing brace missing?)",
    "different names for subpatterns of the same number are not allowed",
    "(*MARK) must have an argument",
    "non-hex character in \\x{} (closing brace missing?)",
    "\\c must be followed by a printable ASCII character",
    "\\k is not followed by a braced, angle-bracketed, or quoted name",
    "internal error: unknown meta code in check_lookbehinds()",
    "\\N is not supported in a class",
    "callout string is too long",
    "disallowed Unicode code point (>= 0xd800 && <= 0xdfff)",
    "using UTF is disabled by the application",
    "using UCP is disabled by the application",
    "name is too long in (*MARK), (*PRUNE), (*SKIP), or (*THEN)",
    "character code point value in \\u.... sequence is too large",
    "digits missing after \\x or in \\x{} or \\o{} or \\N{U+}",
    "syntax error or number too big in (?(VERSION condition",
    "internal error: unknown opcode in auto_possessify()",
    "missing terminating delimiter for callout with string argument",
    "unrecognized string delimiter follows (?C",
    "using \\C is disabled by the application",
    "(?| and/or (?J: or (?x: parentheses are too deeply nested",
    "using \\C is disabled in this PCRE2 library",
    "regular expression is too complicated",
    "lookbehind assertion is too long",
    "pattern string is longer than the limit set by the application",
    "internal error: unknown code in parsed pattern",
    "internal error: bad code value in parsed_skip()",
    "PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES is not allowed in UTF-16 mode",
    "invalid option bits with PCRE2_LITERAL",
    "\\N{U+dddd} is supported only in Unicode (UTF) mode",
    "invalid hyphen in option setting",
    "(*alpha_assertion) not recognized",
    "script runs require Unicode support, which this version of PCRE2 does not have",
    "too many capturing groups (maximum 65535)",
    "octal digit missing after \\0 (PCRE2_EXTRA_NO_BS0 is set)",
    "\\K is not allowed in lookarounds (but see PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK)",
    "branch too long in variable-length lookbehind assertion",
    "compiled pattern would be longer than the limit set by the application",
    "octal value given by \\ddd is greater than \\377 (forbidden by PCRE2_EXTRA_PYTHON_OCTAL)",
    "using callouts is disabled by the application",
    "PCRE2_EXTRA_TURKISH_CASING requires Unicode (UTF or UCP) mode",
    "PCRE2_EXTRA_TURKISH_CASING requires UTF in 8-bit mode",
    "PCRE2_EXTRA_TURKISH_CASING and PCRE2_EXTRA_CASELESS_RESTRICT are not compatible",
    "extended character class nesting is too deep",
    "invalid operator in extended character class",
    "unexpected operator in extended character class (no preceding operand)",
    "expected operand after operator in extended character class",
    "square brackets needed to clarify operator precedence in extended character class",
    "missing terminating ] for extended character class (note '[' must be escaped under PCRE2_ALT_EXTENDED_CLASS)",
    "unexpected expression in extended character class (no preceding operator)",
    "empty expression in extended character class",
    "terminating ] with no following closing parenthesis in (?[...]",
    "unexpected character in (?[...]) extended character class",
    "expected capture group number or name",
    "missing opening parenthesis",
    "syntax error in subpattern number (missing terminator?)",
    "erroroffset passed as NULL",
];

/// The texts of the match-time and UTF errors. The index is the negated
/// error number.
const MATCH_ERROR_TEXTS: &[&str] = &[
    "no error",
    "no match",
    "partial match",
    "UTF-8 error: 1 byte missing at end",
    "UTF-8 error: 2 bytes missing at end",
    "UTF-8 error: 3 bytes missing at end",
    "UTF-8 error: 4 bytes missing at end",
    "UTF-8 error: 5 bytes missing at end",
    "UTF-8 error: byte 2 top bits not 0x80",
    "UTF-8 error: byte 3 top bits not 0x80",
    "UTF-8 error: byte 4 top bits not 0x80",
    "UTF-8 error: byte 5 top bits not 0x80",
    "UTF-8 error: byte 6 top bits not 0x80",
    "UTF-8 error: 5-byte character is not allowed (RFC 3629)",
    "UTF-8 error: 6-byte character is not allowed (RFC 3629)",
    "UTF-8 error: code points greater than 0x10ffff are not defined",
    "UTF-8 error: code points 0xd800-0xdfff are not defined",
    "UTF-8 error: overlong 2-byte sequence",
    "UTF-8 error: overlong 3-byte sequence",
    "UTF-8 error: overlong 4-byte sequence",
    "UTF-8 error: overlong 5-byte sequence",
    "UTF-8 error: overlong 6-byte sequence",
    "UTF-8 error: isolated byte with 0x80 bit set",
    "UTF-8 error: illegal byte (0xfe or 0xff)",
    "UTF-16 error: missing low surrogate at end",
    "UTF-16 error: invalid low surrogate",
    "UTF-16 error: isolated low surrogate",
    "UTF-32 error: code points 0xd800-0xdfff are not defined",
    "UTF-32 error: code points greater than 0x10ffff are not defined",
    "bad data value",
    "patterns do not all use the same character tables",
    "magic number missing",
    "pattern compiled in wrong mode: 8/16/32-bit error",
    "bad offset value",
    "bad option value",
    "invalid replacement string",
    "bad offset into UTF string",
    "callout error code",
    "invalid data in workspace for DFA restart",
    "too much recursion for DFA matching",
    "backreference condition or recursion test is not supported for DFA matching",
    "function is not supported for DFA matching",
    "pattern contains an item that is not supported for DFA matching",
    "workspace size exceeded in DFA matching",
    "internal error - pattern overwritten?",
    "bad JIT option",
    "JIT stack limit reached",
    "match limit exceeded",
    "no more memory",
    "unknown substring",
    "non-unique substring name",
    "NULL argument passed",
    "nested recursion at the same subject position",
    "matching depth limit exceeded",
    "requested value is not available",
    "requested value is not set",
    "offset limit set without PCRE2_USE_OFFSET_LIMIT",
    "bad escape sequence in replacement string",
    "expected closing curly bracket in replacement string",
    "bad substitution in replacement string",
    "match with end before start or start moved backwards is not supported",
    "too many replacements (more than INT_MAX)",
    "bad serialized data",
    "heap limit exceeded",
    "invalid syntax",
    "internal error: duplicate substitution match",
    "PCRE2_MATCH_INVALID_UTF is not supported for DFA matching",
    "internal error: invalid substring offset",
    "feature is not supported by the JIT compiler",
    "error performing replacement case transformation",
    "replacement too large (string would be longer than SIZE_MAX)",
    "substitute pattern differs from prior match call",
    "substitute subject differs from prior match call",
    "substitute start offset differs from prior match call",
    "substitute options differ from prior match call",
    "disallowed use of \\K in lookaround",
    "replacement $' or $_ not supported with partial match",
    "bad offset limit value",
    "match data object has not been used by any match function",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::*;

    #[test]
    fn messages_are_found_by_number() {
        assert_eq!(error_message(100), Some("no error"));
        assert_eq!(error_message(0), Some("no error"));
        assert_eq!(
            error_message(PCRE2_ERROR_FRESHMATCHDATA),
            Some("match data object has not been used by any match function")
        );
        assert_eq!(
            error_message(PCRE2_ERROR_END_BACKSLASH),
            Some("\\ at end of pattern")
        );
        assert_eq!(
            error_message(PCRE2_ERROR_NULL_ERROROFFSET),
            Some("erroroffset passed as NULL")
        );
        assert_eq!(error_message(PCRE2_ERROR_NOMATCH), Some("no match"));
        assert_eq!(
            error_message(PCRE2_ERROR_PARTIALSUBS),
            Some("replacement $' or $_ not supported with partial match")
        );
        assert_eq!(
            error_message(PCRE2_ERROR_SUBPATTERN_NAME_TOO_LONG),
            Some("subpattern name is too long (maximum 128 code units)")
        );
    }

    #[test]
    fn numbers_outside_the_lists_have_no_message() {
        for enumber in [1, 99, 221, 300, -79, -80, i32::MAX, i32::MIN] {
            assert_eq!(error_message(enumber), None, "{enumber}");
            assert_eq!(
                get_error_message(enumber, &mut [0u8; 8]),
                PCRE2_ERROR_BADDATA
            );
            // An unknown number counts before an empty buffer.
            assert_eq!(
                get_error_message::<u8>(enumber, &mut []),
                PCRE2_ERROR_BADDATA
            );
        }
    }

    #[test]
    fn errors_of_the_port_have_texts_only_in_rust() {
        for (enumber, text) in [
            (PCRE2_ERROR_WORKLIMIT, "work limit exceeded"),
            (PCRE2_ERROR_TIMEOUT, "match timed out"),
            (PCRE2_ERROR_CANCELLED, "match cancelled"),
        ] {
            assert_eq!(error_message(enumber), Some(text));
            let rc = get_error_message(enumber, &mut [0u8; 40]);
            assert_eq!(rc, PCRE2_ERROR_BADDATA);
        }
    }

    #[test]
    fn message_is_copied_with_a_zero_after_it() {
        let mut buffer = [b'x'; 16];
        assert_eq!(get_error_message(PCRE2_ERROR_NOMATCH, &mut buffer), 8);
        assert_eq!(&buffer[..10], b"no match\0x");

        // The message and its zero fill the buffer exactly.
        let mut buffer = [b'x'; 9];
        assert_eq!(get_error_message(PCRE2_ERROR_NOMATCH, &mut buffer), 8);
        assert_eq!(&buffer, b"no match\0");
    }

    #[test]
    fn short_buffer_gets_the_start_of_the_message() {
        let mut buffer = [b'x'; 8];
        assert_eq!(
            get_error_message(PCRE2_ERROR_NOMATCH, &mut buffer),
            PCRE2_ERROR_NOMEMORY
        );
        assert_eq!(&buffer, b"no matc\0");

        let mut buffer = [b'x'; 1];
        assert_eq!(
            get_error_message(PCRE2_ERROR_NOMATCH, &mut buffer),
            PCRE2_ERROR_NOMEMORY
        );
        assert_eq!(&buffer, b"\0");
        assert_eq!(
            get_error_message::<u8>(PCRE2_ERROR_NOMATCH, &mut []),
            PCRE2_ERROR_NOMEMORY
        );
    }

    #[test]
    fn every_error_constant_of_the_lists_has_a_message() {
        assert_eq!(COMPILE_ERROR_TEXTS.len(), 121);
        assert_eq!(MATCH_ERROR_TEXTS.len(), 79);
        assert!(COMPILE_ERROR_TEXTS
            .iter()
            .chain(MATCH_ERROR_TEXTS)
            .all(|text| !text.is_empty() && text.is_ascii()));
    }
}
