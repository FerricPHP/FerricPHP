//! The start of the next match of a global search. After
//! pcre2_match_next.c.
//!
//! The match data of the original points to its pattern and subject. Here
//! the caller passes both, and they must be the ones of the last match.

use crate::code_unit::skip_continuation;
use crate::code_unit::CodeUnit;
use crate::compile::{Compiled, RealCode};
use crate::consts::*;
use crate::match_data::Results;

/// Moves an offset on by one character, and past a CRLF when CRLF can be a
/// newline. The offset is before the end of the subject.
pub(crate) fn bumpalong<U: CodeUnit>(re: RealCode<'_, U>, subject: &[U], offset: usize) -> usize {
    let unit = |at: usize| subject.get(at).map(|unit| unit.to_u32());
    if unit(offset) == Some(0x0d) && unit(offset + 1) == Some(0x0a) {
        let newline = u32::from(re.newline_convention);
        if matches!(
            newline,
            PCRE2_NEWLINE_CRLF | PCRE2_NEWLINE_ANY | PCRE2_NEWLINE_ANYCRLF
        ) {
            return offset + 2;
        }
    }
    let next = offset + 1;
    if re.overall_options & PCRE2_UTF != 0 {
        skip_continuation(subject, next, subject.len())
    } else {
        next
    }
}

/// The start offset and the options for the next match after a successful
/// one, `pcre2_next_match()`. Gives nothing after a failed match or at the
/// end of the subject. After an empty match the next one starts at the
/// same place and must not be empty there.
pub fn next_match<U: CodeUnit, P: Compiled<U> + ?Sized, D: Results<U> + ?Sized>(
    match_data: &D,
    code: &P,
    subject: &[U],
) -> Option<(usize, u32)> {
    if match_data.rc() < 0 {
        return None;
    }
    let start_offset = match_data.start_offset();
    let (start, end) = (match_data.ovector()[0], match_data.ovector()[1]);
    let length = match_data.subject_length().min(subject.len());

    // The original asserts that a match never ends before its start offset.
    // `\C` in UTF can start a search inside a character, and a step back
    // then ends the match before it. The next search would go back, so the
    // global search ends.
    if end < start_offset {
        return None;
    }

    // `\K` in a lookaround can give a match that ends at the start offset
    // and is not empty. It makes no progress, so the search moves on.
    if start != start_offset && end == start_offset {
        if start_offset >= length {
            return None;
        }
        return Some((bumpalong(code.real_code(), &subject[..length], end), 0));
    }

    if start == end {
        if start >= length {
            return None;
        }
        return Some((end, PCRE2_NOTEMPTY_ATSTART));
    }
    Some((end, 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;
    use crate::match_data::MatchData;
    use crate::r#match::match_pattern;

    /// The matches of a global search, as their offsets.
    fn all_matches(pattern: &[u8], options: u32, subject: &[u8]) -> Vec<(usize, usize)> {
        let code = compile(pattern, options, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let mut found = Vec::new();
        let (mut offset, mut flags) = (0, 0);
        loop {
            if match_pattern(&code, subject, offset, flags, &mut data, None) < 0 {
                break;
            }
            found.push((data.ovector()[0], data.ovector()[1]));
            match next_match(&data, &code, subject) {
                Some((next, next_flags)) => (offset, flags) = (next, next_flags),
                None => break,
            }
        }
        found
    }

    #[test]
    fn global_search_finds_every_match_once() {
        // The values come from the library of the original.
        assert_eq!(all_matches(b"a", 0, b"aba"), [(0, 1), (2, 3)]);
        assert_eq!(all_matches(b"", 0, b"ab"), [(0, 0), (1, 1), (2, 2)]);
        assert_eq!(
            all_matches(b"|b", 0, b"ab"),
            [(0, 0), (1, 1), (1, 2), (2, 2)]
        );
        assert_eq!(
            all_matches(b"(*CRLF)", 0, b"a\r\nb"),
            [(0, 0), (1, 1), (3, 3), (4, 4)]
        );
        assert_eq!(
            all_matches(b"", PCRE2_UTF, "é".as_bytes()),
            [(0, 0), (2, 2)]
        );
    }

    #[test]
    fn failed_match_has_no_next_one() {
        let code = compile(b"x", 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        assert_eq!(
            match_pattern(&code, b"ab", 0, 0, &mut data, None),
            PCRE2_ERROR_NOMATCH
        );
        assert_eq!(next_match(&data, &code, b"ab"), None);
    }

    #[test]
    fn a_match_that_ends_before_its_start_has_no_next_one() {
        // The search starts inside "é", and the repeat of a cluster backs
        // off to the start of the character.
        let code = compile(
            br"\X?(?!x)",
            PCRE2_UTF,
            Some(&{
                let mut context = crate::context::CompileContext::new();
                context.set_compile_extra_options(PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK);
                context
            }),
        )
        .unwrap();
        let subject = "éx".as_bytes();
        let mut data = MatchData::from_pattern(&code);
        assert!(match_pattern(&code, subject, 1, PCRE2_NO_UTF_CHECK, &mut data, None) > 0);
        assert!(data.ovector()[1] < 1);
        assert_eq!(next_match(&data, &code, subject), None);
    }
}
