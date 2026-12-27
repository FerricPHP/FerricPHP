//! Verbs such as `(*PRUNE)` and the names of verbs and groups. After the
//! parts of `parse_regex()` in pcre2_compile.c that deal with them, and after
//! `read_name()`.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::errors::*;
use super::escape::{check_escape, ESC_ub, ESC_E, ESC_Q};
use super::meta::*;
use super::parse::{Parser, CHAR_NEL};
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::internal::CTYPE_SPACE;
use crate::memory::Memory;

/// The longest name of a verb in code units, `MAX_MARK` of the original.
/// The length stands in a code unit of the code, of which the wide modes
/// use 16 bits.
const fn max_mark<U: CodeUnit>() -> usize {
    if U::WIDTH == 8 {
        0xff
    } else {
        0xffff
    }
}

/// A verb, `verbitem` of the original.
struct Verb {
    name: &'static [u8],
    /// The code without an argument.
    meta: u32,
    /// Above zero the verb must have an argument. Below zero the argument is
    /// optional and becomes a mark before the verb. At zero the argument is
    /// optional and changes the code.
    has_arg: i32,
}

/// The verbs, `verbs` of the original. The empty name is a short form of
/// MARK.
const VERBS: [Verb; 9] = [
    verb(b"", META_MARK, 1),
    verb(b"MARK", META_MARK, 1),
    verb(b"ACCEPT", META_ACCEPT, -1),
    verb(b"F", META_FAIL, -1),
    verb(b"FAIL", META_FAIL, -1),
    verb(b"COMMIT", META_COMMIT, 0),
    verb(b"PRUNE", META_PRUNE, 0),
    verb(b"SKIP", META_SKIP, 0),
    verb(b"THEN", META_THEN, 0),
];

const fn verb(name: &'static [u8], meta: u32, has_arg: i32) -> Verb {
    Verb {
        name,
        meta,
        has_arg,
    }
}

impl<U: CodeUnit, M: Memory> Parser<'_, '_, '_, U, M> {
    /// Handles `(*VERB)` and the start of `(*VERB:NAME)`. The position is at
    /// the asterisk. The name is read by the main loop, so that escapes and
    /// quoting in it are handled there.
    pub(super) fn verb(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        let (name, length) = self.read_name(0)?;
        if !matches!(pattern.get(self.ptr), Some(b':' | b')')) {
            return Err(ERR60);
        }
        let verb = VERBS
            .iter()
            .find(|verb| pattern.is(name, length, verb.name))
            .ok_or(ERR60)?;

        // An empty argument is no argument.
        if pattern[self.ptr] == b':' && pattern.get(self.ptr + 1) == Some(&b')') {
            self.ptr += 1;
        }
        let has_name = pattern[self.ptr] == b':';

        // (*MARK) must have an argument.
        if verb.has_arg > 0 && !has_name {
            return Err(ERR66);
        }

        // The start of the verb, with the mark before it when there is one,
        // is kept for (*ACCEPT) with a quantifier.
        self.verbstartptr = self.parsed.len();
        self.okquantifier = verb.meta == META_ACCEPT;

        // Skip the colon or the parenthesis.
        self.ptr += 1;
        if !has_name {
            self.parsed.push(verb.meta);
            return Ok(());
        }

        if verb.has_arg < 0 {
            // The argument becomes a mark, and the verb follows its name.
            self.add_after_mark = verb.meta;
            self.parsed.push(META_MARK);
        } else if verb.meta == META_MARK {
            self.parsed.push(META_MARK);
        } else {
            // The code of the verb with an argument is the next one.
            self.parsed.push(verb.meta + 0x0001_0000);
        }

        // Set up for reading the name in the main loop.
        self.verblengthptr = self.parsed.len();
        self.parsed.push(0);
        self.verbnamestart = self.ptr;
        self.inverbname = true;
        Ok(())
    }

    /// Whether a character inside the name of a verb belongs to the name.
    /// White space and comments in extended mode are left to the main loop
    /// when escapes are interpreted in names.
    pub(super) fn is_verb_name_char(&self, c: u32) -> bool {
        const SKIPPING: u32 = PCRE2_EXTENDED | PCRE2_ALT_VERBNAMES;
        if self.options & SKIPPING != SKIPPING {
            return true;
        }
        if c > 255 {
            return (c | 1) != 0x200f && (c | 1) != 0x2029;
        }
        c != u32::from(b'#') && c != CHAR_NEL && self.cb.ctypes[c as usize] & CTYPE_SPACE == 0
    }

    /// Handles a character of the name of a verb. The position is after the
    /// character. All characters up to the closing parenthesis are literals.
    /// With PCRE2_ALT_VERBNAMES a backslash is interpreted, and only \Q, \E
    /// and escaped characters are allowed. The name does not change whether
    /// a quantifier may follow.
    pub(super) fn verb_name_char(&mut self, c: u32) -> Result<(), i32> {
        match u8::try_from(c) {
            Ok(b')') => {
                self.inverbname = false;
                // The length in characters is stored, and the limit is on
                // the length in code units.
                let length = self.parsed.len() - self.verblengthptr - 1;
                if self.ptr - self.verbnamestart - 1 > max_mark::<U>() {
                    self.ptr -= 1;
                    return Err(ERR76);
                }
                self.parsed[self.verblengthptr] = length as u32;

                // A verb whose name became a mark follows the mark.
                if self.add_after_mark != 0 {
                    self.parsed.push(self.add_after_mark);
                    self.add_after_mark = 0;
                }
            }

            Ok(b'\\') => {
                let (escape, c) = if self.options & PCRE2_ALT_VERBNAMES != 0 {
                    check_escape(
                        self.upattern,
                        &mut self.ptr,
                        self.options,
                        self.xoptions,
                        self.cb.bracount,
                        false,
                        Some(&mut self.cb.external_flags),
                    )?
                } else {
                    (0, c)
                };
                match escape {
                    0 => self.push_char(c),
                    // \u{ that is no escape. The original marks the brace
                    // as an item that can be quantified.
                    ESC_ub => {
                        self.parsed.push(u32::from(b'u'));
                        self.literal(u32::from(b'{'));
                    }
                    ESC_Q => self.inescq = true,
                    ESC_E => {}
                    _ => return Err(ERR40),
                }
            }

            _ => self.push_char(c),
        }
        Ok(())
    }

    /// Wraps a quantified (*ACCEPT) in a group without capture. A lazy
    /// quantifier makes it succeed on backtracking. The mark before the
    /// verb, which is there when the verb has an argument, goes inside.
    pub(super) fn wrap_accept(&mut self) {
        let start = self.verbstartptr.min(self.parsed.len());
        self.parsed.insert(start, META_NOCAPTURE);
        self.parsed.push(META_KET);
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::*;

    const MARK: u32 = META_MARK;
    const KET: u32 = META_KET;

    fn alt(pattern: &[u8]) -> Result<Vec<u32>, (i32, usize)> {
        parse_with(pattern, PCRE2_ALT_VERBNAMES, 0)
    }

    /// Reads a name at the start of a text. Returns the result and the
    /// position after it.
    fn name_with(
        text: &[u8],
        terminator: u8,
        options: u32,
    ) -> (Result<(usize, usize), i32>, usize) {
        let mut cb = block(text, LF);
        with_parser(options, 0, &mut cb, |parser| {
            let result = parser.read_name(terminator);
            (result, parser.ptr)
        })
    }

    fn name(text: &[u8], terminator: u8) -> (Result<(usize, usize), i32>, usize) {
        name_with(text, terminator, 0)
    }

    #[test]
    fn verbs_without_arguments_are_single_items() {
        assert_eq!(parse(b"(*ACCEPT)"), Ok(vec![META_ACCEPT]));
        assert_eq!(parse(b"(*F)"), Ok(vec![META_FAIL]));
        assert_eq!(parse(b"(*FAIL)"), Ok(vec![META_FAIL]));
        assert_eq!(parse(b"(*COMMIT)"), Ok(vec![META_COMMIT]));
        assert_eq!(parse(b"(*PRUNE)"), Ok(vec![META_PRUNE]));
        assert_eq!(parse(b"(*SKIP)"), Ok(vec![META_SKIP]));
        assert_eq!(parse(b"(*THEN)"), Ok(vec![META_THEN]));
        assert_eq!(parse(b"a(*COMMIT)b"), Ok(vec![A, META_COMMIT, B]));
    }

    #[test]
    fn verb_with_a_name_is_followed_by_its_length_and_characters() {
        assert_eq!(parse(b"(*MARK:ab)"), Ok(vec![MARK, 2, A, B]));
        assert_eq!(parse(b"(*:ab)c"), Ok(vec![MARK, 2, A, B, C]));
        assert_eq!(parse(b"(*COMMIT:a)"), Ok(vec![META_COMMIT_ARG, 1, A]));
        assert_eq!(parse(b"(*PRUNE:ab)"), Ok(vec![META_PRUNE_ARG, 2, A, B]));
        assert_eq!(parse(b"(*SKIP:a)"), Ok(vec![META_SKIP_ARG, 1, A]));
        assert_eq!(parse(b"(*THEN:a)"), Ok(vec![META_THEN_ARG, 1, A]));
    }

    #[test]
    fn name_of_a_verb_that_ends_the_match_becomes_a_mark() {
        assert_eq!(parse(b"(*ACCEPT:ab)"), Ok(vec![MARK, 2, A, B, META_ACCEPT]));
        assert_eq!(parse(b"(*FAIL:a)"), Ok(vec![MARK, 1, A, META_FAIL]));
        assert_eq!(parse(b"(*F:a)b"), Ok(vec![MARK, 1, A, META_FAIL, B]));
    }

    #[test]
    fn empty_name_is_no_name() {
        assert_eq!(parse(b"(*PRUNE:)"), Ok(vec![META_PRUNE]));
        assert_eq!(parse(b"(*ACCEPT:)"), Ok(vec![META_ACCEPT]));
        // A mark needs a name. These are cases of testinput2.
        assert_eq!(parse(b"a(*MARK)b"), Err((ERR66, 7)));
        assert_eq!(parse(b"abc(*MARK:)pqr"), Err((ERR66, 10)));
        assert_eq!(parse(b"abc(*:)pqr"), Err((ERR66, 6)));
    }

    #[test]
    fn unknown_and_malformed_verbs_are_errors() {
        // Cases of testinput2.
        assert_eq!(parse(b"a(*CR)b"), Err((ERR60, 5)));
        assert_eq!(parse(b"(*THEN=a)"), Err((ERR60, 6)));
        assert_eq!(parse(b"(*U"), Err((ERR60, 3)));
        // The name of a verb has upper case letters.
        assert_eq!(parse(b"(*Accept)"), Err((ERR60, 8)));
        assert_eq!(parse(b"(*1)"), Err((ERR60, 3)));
        assert_eq!(parse(b"(*MARK"), Err((ERR60, 6)));
        // The name of a mark that is not closed.
        assert_eq!(parse(b"(*MARK:abc"), Err((ERR60, 10)));
        assert_eq!(parse(b"(*PRUNE:"), Err((ERR60, 8)));
        // The name of the verb itself has a limit.
        let mut pattern = b"(*".to_vec();
        pattern.extend([b'A'; 129]);
        pattern.push(b')');
        assert_eq!(parse(&pattern), Err((ERR48, 131)));
    }

    #[test]
    fn characters_of_a_name_are_literals() {
        let backslash = u32::from(b'\\');
        assert_eq!(
            parse(b"(*MARK:a\\zb)"),
            Ok(vec![MARK, 4, A, backslash, u32::from(b'z'), B])
        );
        assert_eq!(
            parse(b"(*:a\\Qb)"),
            Ok(vec![MARK, 4, A, backslash, u32::from(b'Q'), B])
        );
        assert_eq!(
            parse(b"(*:[a(*+ #)"),
            Ok([&[MARK, 7][..], &chars(b"[a(*+ #")].concat())
        );
        // Extended mode alone leaves white space in a name.
        assert_eq!(
            parse_with(b"(*:a b)", PCRE2_EXTENDED, 0),
            Ok(vec![MARK, 3, A, u32::from(b' '), B])
        );
    }

    #[test]
    fn escapes_in_a_name_are_an_option() {
        let close = u32::from(b')');
        assert_eq!(alt(b"(*:a\\)b)"), Ok(vec![MARK, 3, A, close, B]));
        assert_eq!(alt(b"(*:a\\Q)\\Eb)"), Ok(vec![MARK, 3, A, close, B]));
        assert_eq!(alt(b"(*:a\\x41)"), Ok(vec![MARK, 2, A, 0x41]));
        assert_eq!(alt(b"(*:a\\Eb)"), Ok(vec![MARK, 2, A, B]));
        // Cases of testinput2.
        assert_eq!(alt(b"(*MARK:a\\zb)z"), Err((ERR40, 10)));
        assert_eq!(alt(b"(*:abc\\Qpqr)"), Err((ERR60, 12)));
        // A character type is no character.
        assert_eq!(alt(b"(*:a\\d)"), Err((ERR40, 6)));
        assert_eq!(alt(b"(*:a\\1)"), Err((ERR40, 6)));
        // The error of the escape itself comes first.
        assert_eq!(alt(b"(*:a\\"), Err((ERR1, 5)));
    }

    #[test]
    fn extended_mode_with_escapes_skips_white_space_in_a_name() {
        let options = PCRE2_EXTENDED | PCRE2_ALT_VERBNAMES;
        assert_eq!(
            parse_with(b"(*:a b#c\nd)e", options, 0),
            Ok(vec![MARK, 3, A, B, u32::from(b'd'), u32::from(b'e')])
        );
        // Quoted white space stays.
        assert_eq!(
            parse_with(b"(*:a\\Q \\Eb)", options, 0),
            Ok(vec![MARK, 3, A, u32::from(b' '), B])
        );
    }

    #[test]
    fn name_of_a_verb_has_a_maximum_length() {
        let mut pattern = b"(*:".to_vec();
        pattern.extend([b'a'; 255]);
        pattern.push(b')');
        let parsed = parse(&pattern).unwrap();
        assert_eq!(parsed[..2], [MARK, 255]);
        assert_eq!(parsed.len(), 257);

        let mut pattern = b"(*:".to_vec();
        pattern.extend([b'a'; 256]);
        pattern.push(b')');
        assert_eq!(parse(&pattern), Err((ERR76, 259)));

        // The limit is on the code units of the pattern.
        let mut pattern = b"(*:".to_vec();
        pattern.extend(b"\\x41".repeat(64));
        pattern.push(b')');
        assert_eq!(alt(&pattern), Err((ERR76, 259)));
    }

    #[test]
    fn quantified_accept_is_wrapped_in_a_group() {
        assert_eq!(
            parse(b"(*ACCEPT)??"),
            Ok(vec![META_NOCAPTURE, META_ACCEPT, KET, META_QUERY_QUERY])
        );
        assert_eq!(
            parse(b"a(*ACCEPT:b)?c"),
            Ok(vec![
                A,
                META_NOCAPTURE,
                MARK,
                1,
                B,
                META_ACCEPT,
                KET,
                META_QUERY,
                C
            ])
        );
        assert_eq!(
            parse(b"(*ACCEPT){2}"),
            Ok(vec![META_NOCAPTURE, META_ACCEPT, KET, META_MINMAX, 2, 2])
        );
        // A comment may stand in between.
        assert_eq!(
            parse(b"(*ACCEPT)(?#x)+"),
            Ok(vec![META_NOCAPTURE, META_ACCEPT, KET, META_PLUS])
        );
        // The second quantifier has no item.
        assert_eq!(parse(b"(*ACCEPT)?*"), Err((ERR9, 10)));
        // After the wrapped verb the next item is quantified alone.
        assert_eq!(
            parse(b"(*ACCEPT)?a?"),
            Ok(vec![
                META_NOCAPTURE,
                META_ACCEPT,
                KET,
                META_QUERY,
                A,
                META_QUERY
            ])
        );
    }

    #[test]
    fn other_verbs_take_no_quantifier() {
        assert_eq!(parse(b"(*FAIL)?"), Err((ERR9, 7)));
        assert_eq!(parse(b"(*F:a)?"), Err((ERR9, 6)));
        assert_eq!(parse(b"(*PRUNE:a)+"), Err((ERR9, 10)));
        assert_eq!(parse(b"(*MARK:a)*"), Err((ERR9, 9)));
        assert_eq!(parse(b"(*COMMIT){2}"), Err((ERR9, 11)));
    }

    #[test]
    fn name_of_a_verb_gets_no_automatic_callouts() {
        let callout = |offset: u32, length: u32| [META_CALLOUT_NUMBER, offset, length, 255];
        assert_eq!(
            parse_with(b"(*MARK:ab)c", PCRE2_AUTO_CALLOUT, 0),
            Ok([
                &callout(0, 10)[..],
                &[MARK, 2, A, B],
                &callout(10, 1),
                &[C],
                &callout(11, 0)
            ]
            .concat())
        );
        assert_eq!(
            parse_with(b"(*:\\Qa\\E)", PCRE2_AUTO_CALLOUT | PCRE2_ALT_VERBNAMES, 0),
            Ok([&callout(0, 9)[..], &[MARK, 1, A], &callout(9, 0)].concat())
        );
    }

    #[test]
    fn names_of_groups_end_with_their_terminator() {
        assert_eq!(name(b"<name>a", b'>'), (Ok((1, 4)), 6));
        assert_eq!(name(b"'a_1'", b'\''), (Ok((1, 3)), 5));
        assert_eq!(name(b"{ ab\t}x", b'}'), (Ok((2, 2)), 6));
        // Without a terminator the position stays after the name.
        assert_eq!(name(b"&ab)", 0), (Ok((1, 2)), 3));
        assert_eq!(name(b"<ab", b'>'), (Err(ERR42), 3));
        assert_eq!(name(b"<ab)", b'>'), (Err(ERR42), 3));
        assert_eq!(name(b"{ab >", b'}'), (Err(ERR42), 4));
    }

    #[test]
    fn name_of_a_group_starts_with_no_digit_and_is_not_empty() {
        assert_eq!(name(b"<1a>", b'>'), (Err(ERR44), 1));
        assert_eq!(name(b"<>", b'>'), (Err(ERR62), 1));
        assert_eq!(name(b"<-a>", b'>'), (Err(ERR62), 1));
        assert_eq!(name(b"<", b'>'), (Err(ERR62), 1));
        assert_eq!(name(b"{  ", b'}'), (Err(ERR62), 3));
        assert_eq!(name(b"", b'>'), (Err(ERR62), 0));
    }

    #[test]
    fn names_have_a_maximum_length() {
        let mut text = b"<".to_vec();
        text.extend([b'a'; 128]);
        text.push(b'>');
        assert_eq!(name(&text, b'>'), (Ok((1, 128)), 130));
        text.insert(1, b'a');
        assert_eq!(name(&text, b'>'), (Err(ERR48), 130));
    }

    #[test]
    fn names_of_verbs_are_read_without_checks() {
        assert_eq!(name(b"*MARK:a", 0), (Ok((1, 4)), 5));
        assert_eq!(name(b"*:a", 0), (Ok((1, 0)), 1));
        assert_eq!(name(b"*1a)", 0), (Ok((1, 2)), 3));
        assert_eq!(name(b"*", 0), (Err(ERR60), 1));
    }

    #[test]
    fn name_in_utf_mode_is_read_by_its_kind() {
        assert_eq!(name_with(b"<a>", b'>', PCRE2_UTF), (Ok((1, 1)), 3));
        assert_eq!(
            name_with("<\u{e9}t\u{e9}_1>".as_bytes(), b'>', PCRE2_UTF),
            (Ok((1, 7)), 9)
        );
        assert_eq!(name_with(b"*MARK)", 0, PCRE2_UTF), (Ok((1, 4)), 5));
    }

    #[test]
    fn quoted_text_in_a_name_allows_no_quantifier() {
        assert_eq!(alt(b"(*:\\Q \\E){5}"), Err((ERR9, 11)));
    }

    #[test]
    fn escaped_character_in_a_name_allows_no_quantifier() {
        assert_eq!(parse(b"(*:\\)?"), Err((ERR9, 5)));
        assert_eq!(alt(b"(*:\\x41)?"), Err((ERR9, 8)));
    }

    #[test]
    fn braced_javascript_escape_that_is_none_in_a_name() {
        let u = u32::from(b'u');
        let brace = u32::from(b'{');
        let z = u32::from(b'z');
        assert_eq!(
            parse_with(b"(*:a\\u{zz)", PCRE2_ALT_VERBNAMES, PCRE2_EXTRA_ALT_BSUX),
            Ok(vec![MARK, 5, A, u, brace, z, z])
        );
        assert_eq!(
            parse_with(b"(*:\\u{)+", PCRE2_ALT_VERBNAMES, PCRE2_EXTRA_ALT_BSUX),
            Ok(vec![MARK, 2, u, brace, META_PLUS])
        );
    }

    #[test]
    fn all_pattern_white_space_is_skipped_in_a_name() {
        let options = PCRE2_EXTENDED | PCRE2_ALT_VERBNAMES;
        assert_eq!(
            parse_with(b"(*:a\x85b)", options, 0),
            Ok(vec![MARK, 2, A, B])
        );
        assert_eq!(
            parse_with(
                "(*:a\u{200e}b\u{2029}c\u{100}d)".as_bytes(),
                options | PCRE2_UTF,
                0
            ),
            Ok(vec![MARK, 5, A, B, C, 0x100, u32::from(b'd')])
        );
    }

    #[test]
    fn quantified_accept_after_an_automatic_callout() {
        assert_eq!(
            parse_with(b"(*ACCEPT)?", PCRE2_AUTO_CALLOUT, 0),
            Ok(vec![
                META_CALLOUT_NUMBER,
                0,
                10,
                255,
                META_NOCAPTURE,
                META_ACCEPT,
                KET,
                META_QUERY,
                META_CALLOUT_NUMBER,
                10,
                0,
                255
            ])
        );
    }

    #[test]
    fn verb_after_a_mark_is_added_once() {
        assert_eq!(
            parse(b"(*F:a)(*:b)"),
            Ok(vec![MARK, 1, A, META_FAIL, MARK, 1, B])
        );
    }

    #[test]
    fn white_space_stays_a_name_character_without_extended_mode() {
        assert_eq!(alt(b"(*:a )*"), Err((ERR9, 6)));
    }

    #[test]
    fn bad_escape_in_a_name_is_never_a_literal() {
        assert_eq!(
            parse_with(
                b"(*:a\\j)",
                PCRE2_ALT_VERBNAMES,
                PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL
            ),
            Err((ERR3, 5))
        );
    }

    #[test]
    fn name_in_utf_mode_is_counted_in_characters_and_limited_in_code_units() {
        assert_eq!(
            parse_with("(*:\u{e9})".as_bytes(), PCRE2_UTF, 0),
            Ok(vec![MARK, 1, 0xe9])
        );
        let pattern = format!("(*:{})", "\u{e9}".repeat(128));
        assert_eq!(
            parse_with(pattern.as_bytes(), PCRE2_UTF, 0),
            Err((ERR76, 259))
        );
    }
}
