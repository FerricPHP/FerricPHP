//! Callouts and the conditions of conditional groups. After the parts of
//! `parse_regex()` in pcre2_compile.c that deal with them.

use super::errors::*;
use super::escape::{read_number, Number, MAX_GROUP_NUMBER};
use super::meta::*;
use super::parse::Parser;
use crate::code_unit::CodeUnit;
use crate::consts::PCRE2_EXTRA_NEVER_CALLOUT;
use crate::internal::CTYPE_LCLETTER;
use crate::memory::Memory;

/// The delimiter that ends a callout string that starts with the given
/// one. `callout_start_delims` and `callout_end_delims` of pcre2_tables.c.
fn callout_end_delimiter(start: u8) -> Option<u8> {
    match start {
        b'`' | b'\'' | b'"' | b'^' | b'%' | b'#' | b'$' => Some(start),
        b'{' => Some(b'}'),
        _ => None,
    }
}

impl<U: CodeUnit, M: Memory> Parser<'_, '_, '_, U, M> {
    /// Checks the item after `(?(` when that starts a condition that is an
    /// assertion, pcre2_compile.c, `expect_cond_assert`. The item must be
    /// an atomic lookaround assertion, or one callout with that assertion
    /// after it. `c` is the character that was just read.
    ///
    /// The count is 2 after `(?(` and 1 after the callout. The alphabetic
    /// form is checked for its start only, its name is checked when it is
    /// read.
    pub(super) fn check_cond_assert(&mut self, c: u32) -> Result<(), i32> {
        if self.expect_cond_assert <= 0 {
            return Ok(());
        }
        let pattern = self.pattern;
        let ptr = self.ptr;
        let ok = c == u32::from(b'(')
            && pattern.len().saturating_sub(ptr) >= 3
            && match (pattern[ptr], pattern[ptr + 1]) {
                (b'*', _) => self.ctype_at(ptr + 1) & CTYPE_LCLETTER != 0,
                (b'?', b'C') => self.expect_cond_assert == 2,
                (b'?', b'=' | b'!') => true,
                (b'?', b'<') => matches!(pattern[ptr + 2], b'=' | b'!'),
                _ => false,
            };
        if !ok {
            // php-pcre: 10.44 always steps back one code unit.
            self.ptr -= 1;
            return Err(ERR28);
        }
        Ok(())
    }

    /// Handles a callout, `(?C` with a number up to 255 or with a string in
    /// delimiters. The position is at the C.
    ///
    /// The item has the code, the offset of the next item in the pattern
    /// and the length of that item, which is filled in when the item is
    /// read. A number follows, or the length of the string with its
    /// delimiters and the offset of the string.
    pub(super) fn callout(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        let end = pattern.len();
        self.ptr += 1;
        if self.xoptions & PCRE2_EXTRA_NEVER_CALLOUT != 0 {
            return Err(ERR103);
        }
        if self.ptr >= end {
            return Err(ERR14);
        }

        // After (?( a callout may stand before the assertion. Any callout
        // lowers the count, so that a second one is refused.
        self.expect_cond_assert = self.prev_expect_cond_assert.saturating_sub(1);

        // An automatic callout right before this one is dropped. After
        // another callout of the pattern nothing is done, and its length of
        // the next item stays zero.
        if self.auto_callout {
            if let Some(callout) = self.previous_callout {
                if callout + 4 == self.parsed.len() && self.parsed[callout + 3] == 255 {
                    self.parsed.truncate(callout);
                }
            }
        }

        // The next item gets no callout management, its length is put into
        // this callout.
        let callout = self.parsed.len();
        self.previous_callout = Some(callout);
        self.after_manual_callout = 1;

        let first = pattern[self.ptr];
        if first != b')' && !first.is_ascii_digit() {
            // A string. A delimiter that is doubled stands for itself
            // inside the string.
            let startptr = self.ptr;
            let Some(delimiter) = callout_end_delimiter(first) else {
                // php-pcre: 10.44 points at the character that is no
                // delimiter.
                return Err(ERR82);
            };
            loop {
                self.ptr += 1;
                if self.ptr >= end {
                    // The start of the string is more useful in the message.
                    self.ptr = startptr;
                    return Err(ERR81);
                }
                if pattern[self.ptr] == delimiter {
                    self.ptr += 1;
                    if self.ptr >= end || pattern[self.ptr] != delimiter {
                        break;
                    }
                }
            }
            let length = u32::try_from(self.ptr - startptr).map_err(|_| ERR72)?;
            self.parsed.extend([META_CALLOUT_STRING, 0, 0, length]);
            self.put_offset(startptr);
        } else {
            // A number. A missing number is zero.
            let mut number = 0;
            while self.ptr < end && pattern[self.ptr].is_ascii_digit() {
                number = number * 10 + u32::from(pattern[self.ptr] - b'0');
                self.ptr += 1;
                if number > 255 {
                    return Err(ERR38);
                }
            }
            self.parsed.extend([META_CALLOUT_NUMBER, 0, 0, number]);
        }

        if self.ptr >= end || pattern[self.ptr] != b')' {
            return Err(ERR39);
        }
        self.ptr += 1;
        self.parsed[callout + 1] = self.ptr as u32;
        Ok(())
    }

    /// Handles the start of a conditional group, `(?(`, up to the end of
    /// its condition. The position is at the second parenthesis.
    ///
    /// The condition is an assertion, the number of a group, which may be
    /// relative, the name of a group, a test of the version, a test for a
    /// recursion or the word DEFINE. The names R and DEFINE are ambiguous.
    /// A name that could be a recursion test gets a code of its own,
    /// because the groups with names are not all known yet.
    pub(super) fn condition(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        let end = pattern.len();
        self.ptr += 1;
        if self.ptr >= end {
            return Err(ERR14);
        }
        self.enter_group();

        // After ? or * an assertion must follow, which a callout may
        // precede. The main loop checks that. The assertion is then marked
        // as a condition, which takes no quantifier.
        if matches!(pattern[self.ptr], b'?' | b'*') {
            self.parsed.push(META_COND_ASSERT);
            self.ptr -= 1;
            self.expect_cond_assert = 2;
            return Ok(());
        }

        let bracount = self.cb.bracount as i32;
        match read_number(pattern, &mut self.ptr, bracount, MAX_GROUP_NUMBER, ERR61) {
            Number::Found(number) => {
                if number <= 0 {
                    return Err(ERR15);
                }
                self.parsed.push(META_COND_NUMBER);
                self.put_offset(self.ptr - 2);
                self.parsed.push(number as u32);
            }
            Number::Error(code) => return Err(code),
            Number::NotFound => {
                let version = end.saturating_sub(self.ptr) >= 10
                    && pattern.has_at(self.ptr, b"VERSION")
                    && pattern[self.ptr + 7] != b')';
                if version {
                    self.version_condition()?;
                } else {
                    self.name_condition()?;
                }
            }
        }

        if self.ptr >= end || pattern[self.ptr] != b')' {
            return Err(ERR24);
        }
        self.ptr += 1;
        Ok(())
    }

    /// Handles the test of the version, `VERSION=n.m` or `VERSION>=n.m`,
    /// in which the minor number is optional. The position is at the V and
    /// at least ten characters are left.
    ///
    /// php-pcre: as 10.44 reads it. The minor number is one or two digits,
    /// and one digit is tens (`10.9` is 10.90). Every error is ERR79 where
    /// the reading stopped, and a major number without a minor one leaves
    /// the closing parenthesis to the caller (ERR24).
    fn version_condition(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        let end = pattern.len();
        self.ptr += 7;
        let ge = pattern[self.ptr] == b'>';
        if ge {
            self.ptr += 1;
        }

        if pattern[self.ptr] != b'=' {
            return Err(ERR79);
        }
        self.ptr += 1;
        if !pattern[self.ptr].is_ascii_digit() {
            return Err(ERR79);
        }
        let major = match read_number(pattern, &mut self.ptr, -1, 1000, ERR79) {
            Number::Found(number) => number as u32,
            Number::Error(code) => return Err(code),
            Number::NotFound => return Err(ERR79),
        };

        if self.ptr >= end {
            return Err(ERR79);
        }
        let mut minor = 0;
        if pattern[self.ptr] == b'.' {
            self.ptr += 1;
            if self.ptr >= end || !pattern[self.ptr].is_ascii_digit() {
                return Err(ERR79);
            }
            minor = u32::from(pattern[self.ptr] - b'0') * 10;
            self.ptr += 1;
            if self.ptr >= end {
                return Err(ERR79);
            }
            if pattern[self.ptr].is_ascii_digit() {
                minor += u32::from(pattern[self.ptr] - b'0');
                self.ptr += 1;
            }
            if self.ptr >= end || pattern[self.ptr] != b')' {
                return Err(ERR79);
            }
        }

        self.parsed
            .extend([META_COND_VERSION, u32::from(ge), major, minor]);
        Ok(())
    }

    /// Handles a condition with a name, which is `<name>`, `'name'`, a
    /// bare name or `R&name`. The item has the code, the length of the
    /// name and its offset. DEFINE has the offset only, for the message
    /// about too many branches.
    fn name_condition(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        let mut recursion = false;
        let terminator = match pattern[self.ptr] {
            b'R' if pattern.get(self.ptr + 1) == Some(&b'&') => {
                recursion = true;
                self.ptr += 1;
                b')'
            }
            b'<' => b'>',
            b'\'' => b'\'',
            // The name starts here. The position goes to the character
            // before it.
            _ => {
                self.ptr -= 1;
                b')'
            }
        };
        let (name, length) = self.read_name(terminator)?;

        let meta = if recursion {
            META_COND_RNAME
        } else if terminator == b')' {
            let digit = |at: usize| pattern[at].is_ascii_digit();
            if pattern.is(name, length, b"DEFINE") {
                META_COND_DEFINE
            } else if pattern[name] == b'R' && (name + 1..name + length).all(digit) {
                META_COND_RNUMBER
            } else {
                META_COND_NAME
            }
        } else {
            META_COND_NAME
        };

        // Back to the closing parenthesis of the condition.
        if terminator == b')' {
            self.ptr -= 1;
        }
        self.parsed.push(meta);
        if meta != META_COND_DEFINE {
            self.parsed.push(length as u32);
        }
        self.put_offset(name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::escape::ESC_d;
    use super::super::test_support::*;
    use super::*;
    use crate::consts::*;

    const KET: u32 = META_KET;
    const X: u32 = b'x' as u32;

    /// A callout with a number, the offset of the next item and its length.
    fn callout(number: u32, next: u32, length: u32) -> [u32; 4] {
        [META_CALLOUT_NUMBER, next, length, number]
    }

    fn auto(pattern: &[u8]) -> Result<Vec<u32>, (i32, usize)> {
        parse_with(pattern, PCRE2_AUTO_CALLOUT, 0)
    }

    fn items(parts: &[&[u32]]) -> Result<Vec<u32>, (i32, usize)> {
        Ok(parts.concat())
    }

    #[test]
    fn callout_with_a_number_knows_the_next_item() {
        assert_eq!(
            parse(b"abc(?C)def"),
            items(&[&[A, B, C], &callout(0, 7, 1), &chars(b"def")])
        );
        assert_eq!(
            parse(b"(?C1)\\dabc(?C2)def"),
            items(&[
                &callout(1, 5, 2),
                &[esc(ESC_d), A, B, C],
                &callout(2, 15, 1),
                &chars(b"def")
            ])
        );
        assert_eq!(parse(b"(?C255)a"), items(&[&callout(255, 7, 1), &[A]]));
        // A group as the next item counts up to its opening only.
        assert_eq!(
            parse(b"(?C7)(?:ab)"),
            items(&[&callout(7, 5, 3), &[META_NOCAPTURE, A, B, KET]])
        );
    }

    #[test]
    fn callout_at_the_end_has_an_empty_next_item() {
        assert_eq!(parse(b"a(?C1)"), items(&[&[A], &callout(1, 6, 0)]));
        assert_eq!(
            parse(b"(a(?C3))"),
            items(&[&[META_CAPTURE | 1, A], &callout(3, 7, 1), &[KET]])
        );
    }

    #[test]
    fn second_callout_in_a_row_leaves_the_length_of_the_first_at_zero() {
        assert_eq!(
            parse(b"(?C1)(?C2)a"),
            items(&[&callout(1, 5, 0), &callout(2, 10, 1), &[A]])
        );
    }

    #[test]
    fn callout_with_a_string_keeps_its_length_and_offset() {
        for (pattern, length) in [
            (&b"a(?C\"bc\")x"[..], 4),
            (b"a(?C'bc')x", 4),
            (b"a(?C`bc`)x", 4),
            (b"a(?C^bc^)x", 4),
            (b"a(?C%bc%)x", 4),
            (b"a(?C#bc#)x", 4),
            (b"a(?C$bc$)x", 4),
            (b"a(?C{bc})x", 4),
            (b"a(?C'')x", 2),
        ] {
            let next = 5 + length;
            assert_eq!(
                parse(pattern),
                Ok(vec![A, META_CALLOUT_STRING, next, 1, length, 0, 4, X]),
                "{pattern:?}"
            );
        }
    }

    #[test]
    fn doubled_delimiter_stays_inside_the_string() {
        assert_eq!(
            parse(b"(?C'a''b')x"),
            Ok(vec![META_CALLOUT_STRING, 10, 1, 6, 0, 3, X])
        );
        // Only the closing brace is doubled in a string in braces.
        assert_eq!(
            parse(b"(?C{a{}}b})x"),
            Ok(vec![META_CALLOUT_STRING, 11, 1, 7, 0, 3, X])
        );
        // A doubled delimiter at the end leaves the string open.
        assert_eq!(parse(b"(?C'a'')x"), Err((ERR81, 3)));
    }

    #[test]
    fn callout_errors_have_the_offsets_of_the_original() {
        // Cases of testinput2.
        assert_eq!(parse(b"(?C256)ab"), Err((ERR38, 6)));
        assert_eq!(parse(b"(?Cab)xx"), Err((ERR82, 3)));
        assert_eq!(parse(b"(?C12vr)x"), Err((ERR39, 5)));
        assert_eq!(parse(b"a(?C\""), Err((ERR81, 4)));
        assert_eq!(parse(b"a(?C\"a"), Err((ERR81, 4)));
        assert_eq!(parse(b"a(?C\"a\""), Err((ERR39, 7)));
        assert_eq!(parse(b"a(?C\"a\"bcde(?C\"b\")xyz"), Err((ERR39, 7)));
        assert_eq!(
            parse_with(b"a(?C)b", 0, PCRE2_EXTRA_NEVER_CALLOUT),
            Err((ERR103, 4))
        );
        // The pattern ends inside the callout.
        assert_eq!(parse(b"a(?C"), Err((ERR14, 4)));
        assert_eq!(parse(b"a(?C1"), Err((ERR39, 5)));
        assert_eq!(parse(b"(?C1000)"), Err((ERR38, 7)));
        // The closing delimiter of braces is the closing brace.
        assert_eq!(parse(b"(?C{a{)x"), Err((ERR81, 3)));
        assert_eq!(parse(b"(?C}a})x"), Err((ERR82, 3)));
    }

    #[test]
    fn unknown_delimiter_is_passed_as_a_whole_character() {
        let pattern = b"(?C\xc3\xa9)";
        assert_eq!(parse(pattern), Err((ERR82, 3)));
        assert_eq!(
            parse_with(pattern, PCRE2_UTF | PCRE2_NO_UTF_CHECK, 0),
            Err((ERR82, 3))
        );
    }

    #[test]
    fn callout_cannot_be_quantified() {
        assert_eq!(parse(b"a(?C1)*"), Err((ERR9, 6)));
    }

    #[test]
    fn callout_of_the_pattern_replaces_the_automatic_one() {
        // The automatic callout before (?C is dropped, and the item after
        // (?C gets none.
        assert_eq!(
            auto(b"a(?C1)b"),
            items(&[
                &callout(255, 0, 1),
                &[A],
                &callout(1, 6, 1),
                &[B],
                &callout(255, 7, 0)
            ])
        );
        // The original drops a callout of the pattern with the number 255
        // as well, because it looks like an automatic one.
        assert_eq!(
            auto(b"(?C255)(?C1)b"),
            items(&[&callout(1, 12, 1), &[B], &callout(255, 13, 0)])
        );
        assert_eq!(
            auto(b"(?C254)(?C1)b"),
            items(&[
                &callout(254, 7, 0),
                &callout(1, 12, 1),
                &[B],
                &callout(255, 13, 0)
            ])
        );
        // Without automatic callouts both stay.
        assert_eq!(
            parse(b"(?C255)(?C1)b"),
            items(&[&callout(255, 7, 0), &callout(1, 12, 1), &[B]])
        );
    }

    #[test]
    fn condition_by_number_keeps_an_offset_before_the_end_of_the_number() {
        assert_eq!(
            parse(b"(a)(?(1)a|b)"),
            Ok(vec![
                META_CAPTURE | 1,
                A,
                KET,
                META_COND_NUMBER,
                0,
                5,
                1,
                A,
                META_ALT,
                B,
                KET
            ])
        );
        assert_eq!(
            parse(b"(?(12)a)"),
            Ok(vec![META_COND_NUMBER, 0, 3, 12, A, KET])
        );
        // A group that does not exist yet is checked later.
        assert_eq!(parse(b"(?(2))"), Ok(vec![META_COND_NUMBER, 0, 2, 2, KET]));
    }

    #[test]
    fn condition_by_relative_number_counts_from_the_groups_so_far() {
        assert_eq!(
            parse(b"(a)(b)(?(-1)x)"),
            Ok(vec![
                META_CAPTURE | 1,
                A,
                KET,
                META_CAPTURE | 2,
                B,
                KET,
                META_COND_NUMBER,
                0,
                9,
                2,
                X,
                KET
            ])
        );
        assert_eq!(
            parse(b"(a)(?(+2)x)"),
            Ok(vec![
                META_CAPTURE | 1,
                A,
                KET,
                META_COND_NUMBER,
                0,
                6,
                3,
                X,
                KET
            ])
        );
    }

    #[test]
    fn condition_by_number_errors_follow_the_original() {
        // Cases of testinput2.
        assert_eq!(parse(b"(?(1a)"), Err((ERR24, 4)));
        assert_eq!(parse(b"(?(1a))"), Err((ERR24, 4)));
        assert_eq!(parse(b"(?(1?)a|b)"), Err((ERR24, 4)));
        assert_eq!(parse(b"(?(-1))"), Err((ERR15, 5)));
        assert_eq!(parse(b"^(?(0)f|b)oo"), Err((ERR15, 5)));
        // A relative zero and a number that is too big.
        assert_eq!(parse(b"(?(+0)a)"), Err((ERR26, 5)));
        assert_eq!(parse(b"(?(-0)a)"), Err((ERR26, 5)));
        assert_eq!(parse(b"(?(65536)a)"), Err((ERR61, 8)));
        // The pattern ends inside the condition.
        assert_eq!(parse(b"(?("), Err((ERR14, 3)));
        assert_eq!(parse(b"(?(1"), Err((ERR24, 4)));
    }

    #[test]
    fn condition_by_name_has_three_forms() {
        assert_eq!(
            parse(b"(?(<ab>)x)"),
            Ok(vec![META_COND_NAME, 2, 0, 4, X, KET])
        );
        assert_eq!(
            parse(b"(?('ab')x)"),
            Ok(vec![META_COND_NAME, 2, 0, 4, X, KET])
        );
        assert_eq!(
            parse(b"(?(abc)x)"),
            Ok(vec![META_COND_NAME, 3, 0, 3, X, KET])
        );
    }

    #[test]
    fn recursion_tests_and_define_get_their_own_codes() {
        assert_eq!(
            parse(b"(?(R)x)"),
            Ok(vec![META_COND_RNUMBER, 1, 0, 3, X, KET])
        );
        assert_eq!(
            parse(b"(?(R12)x)"),
            Ok(vec![META_COND_RNUMBER, 3, 0, 3, X, KET])
        );
        assert_eq!(
            parse(b"(?(R&ab)x)"),
            Ok(vec![META_COND_RNAME, 2, 0, 5, X, KET])
        );
        assert_eq!(
            parse(b"(?(DEFINE)x)"),
            Ok(vec![META_COND_DEFINE, 0, 3, X, KET])
        );
        // These are names of groups.
        assert_eq!(
            parse(b"(?(R1a)x)"),
            Ok(vec![META_COND_NAME, 3, 0, 3, X, KET])
        );
        assert_eq!(
            parse(b"(?(Ra)x)"),
            Ok(vec![META_COND_NAME, 2, 0, 3, X, KET])
        );
        assert_eq!(
            parse(b"(?(DEFINED)x)"),
            Ok(vec![META_COND_NAME, 7, 0, 3, X, KET])
        );
        assert_eq!(
            parse(b"(?('R')x)"),
            Ok(vec![META_COND_NAME, 1, 0, 4, X, KET])
        );
        assert_eq!(
            parse(b"(?(<DEFINE>)x)"),
            Ok(vec![META_COND_NAME, 6, 0, 4, X, KET])
        );
    }

    #[test]
    fn condition_by_name_errors_follow_the_original() {
        // Cases of testinput2.
        assert_eq!(parse(b"(?(<bc))"), Err((ERR42, 6)));
        assert_eq!(parse(b"(?(''))"), Err((ERR62, 4)));
        // A name must end at the closing parenthesis.
        assert_eq!(parse(b"(?(ab-c)x)"), Err((ERR42, 5)));
        assert_eq!(parse(b"(?(R&)x)"), Err((ERR62, 5)));
        assert_eq!(parse(b"(?(R&a-)x)"), Err((ERR42, 6)));
        assert_eq!(parse(b"(?()x)"), Err((ERR62, 3)));
        assert_eq!(parse(b"(?(+a)x)"), Err((ERR62, 3)));
        assert_eq!(parse(b"(?(<a>b)x)"), Err((ERR24, 6)));
        assert_eq!(parse(b"(?(ab"), Err((ERR42, 5)));
        let long = [&b"(?("[..], &[b'a'; 129], b")x)"].concat();
        assert_eq!(parse(&long), Err((ERR48, 132)));
    }

    #[test]
    fn version_test_has_a_comparison_and_two_numbers() {
        // php-pcre: in 10.44 one digit of the minor number is tens.
        assert_eq!(
            parse(b"(?(VERSION>=10.4)x)"),
            Ok(vec![META_COND_VERSION, 1, 10, 40, X, KET])
        );
        assert_eq!(
            parse(b"(?(VERSION=8)x)"),
            Ok(vec![META_COND_VERSION, 0, 8, 0, X, KET])
        );
        assert_eq!(
            parse(b"(?(VERSION>=10.04)x)"),
            Ok(vec![META_COND_VERSION, 1, 10, 4, X, KET])
        );
        // php-pcre: 10.44 reads two digits of the minor number at most.
        assert_eq!(parse(b"(?(VERSION=1000.1000)x)"), Err((ERR79, 18)));
    }

    #[test]
    fn version_is_a_name_when_no_test_follows() {
        assert_eq!(
            parse(b"(?(VERSION)yes|no)"),
            Ok([
                &[META_COND_NAME, 7, 0, 3][..],
                &chars(b"yes"),
                &[META_ALT],
                &chars(b"no"),
                &[KET]
            ]
            .concat())
        );
        // Fewer than ten characters are left, so this is a name as well.
        assert_eq!(parse(b"(?(VERSION=)"), Err((ERR42, 10)));
        assert_eq!(parse(b"(?(VERSION=1"), Err((ERR42, 10)));
    }

    #[test]
    fn version_test_errors_follow_the_original() {
        // Cases of testinput2.
        assert_eq!(parse(b"(?(VERSION<10)yes|no)"), Err((ERR79, 10)));
        assert_eq!(parse(b"(?(VERSION>10)yes|no)"), Err((ERR79, 11)));
        // php-pcre: the offsets are 10.44's, at the character where the
        // reading stopped. A major number alone leaves the parenthesis to
        // the condition (ERR24).
        assert_eq!(parse(b"(?(VERSION>=10.0.0)yes|no)"), Err((ERR79, 16)));
        assert_eq!(parse(b"(?(VERSION=10z)yes|no)"), Err((ERR24, 13)));
        assert_eq!(parse(b"(?(VERSION=0.0"), Err((ERR79, 14)));
        assert_eq!(parse(b"(?(VERSION=x)yes)"), Err((ERR79, 11)));
        assert_eq!(parse(b"(?(VERSION>=x)yes)"), Err((ERR79, 12)));
        assert_eq!(parse(b"(?(VERSION=1.x)yes)"), Err((ERR79, 13)));
        assert_eq!(parse(b"(?(VERSION=10."), Err((ERR79, 14)));
        // A number above 1000 is too big. The error is after its digits.
        assert_eq!(parse(b"(?(VERSION=1001)yes)"), Err((ERR79, 15)));
        assert_eq!(parse(b"(?(VERSION=1.10019)yes)"), Err((ERR79, 15)));
    }

    #[test]
    fn version_test_error_points_at_the_first_code_unit() {
        // php-pcre: 10.44 points at the first code unit in UTF mode too.
        let pattern = b"(?(VERSION\xc3\xa9=1)x)";
        assert_eq!(parse(pattern), Err((ERR79, 10)));
        assert_eq!(
            parse_with(pattern, PCRE2_UTF | PCRE2_NO_UTF_CHECK, 0),
            Err((ERR79, 10))
        );
    }

    #[test]
    fn condition_that_is_an_assertion_is_marked() {
        assert_eq!(
            parse(b"(?(?=a)b|c)"),
            Ok(vec![
                META_COND_ASSERT,
                META_LOOKAHEAD,
                A,
                KET,
                B,
                META_ALT,
                C,
                KET
            ])
        );
        assert_eq!(
            parse(b"(?(?!a)b)"),
            Ok(vec![META_COND_ASSERT, META_LOOKAHEADNOT, A, KET, B, KET])
        );
        assert_eq!(
            parse(b"(?(?<=a)b)"),
            Ok(vec![
                META_COND_ASSERT,
                META_LOOKBEHIND,
                0,
                2,
                A,
                KET,
                B,
                KET
            ])
        );
        assert_eq!(
            parse(b"(?(?<!a)b)"),
            Ok(vec![
                META_COND_ASSERT,
                META_LOOKBEHINDNOT,
                0,
                2,
                A,
                KET,
                B,
                KET
            ])
        );
        assert_eq!(
            parse(b"(?(*pla:a)b)"),
            Ok(vec![META_COND_ASSERT, META_LOOKAHEAD, A, KET, B, KET])
        );
        assert_eq!(
            parse(b"(?(*nlb:a)b)"),
            Ok(vec![
                META_COND_ASSERT,
                META_LOOKBEHINDNOT,
                0,
                4,
                A,
                KET,
                B,
                KET
            ])
        );
    }

    #[test]
    fn assertion_of_a_condition_takes_no_quantifier() {
        assert_eq!(parse(b"(?(?=a)*b)"), Err((ERR9, 7)));
        assert_eq!(parse(b"(?(?C1)(?=a)+b)"), Err((ERR9, 12)));
        assert_eq!(parse(b"(?(*pla:a){2}b)"), Err((ERR9, 12)));
        // An assertion elsewhere in the group does, and so does the group.
        assert_eq!(
            parse(b"(?(?=a)(?=b)*)+"),
            Ok(vec![
                META_COND_ASSERT,
                META_LOOKAHEAD,
                A,
                KET,
                META_LOOKAHEAD,
                B,
                KET,
                META_ASTERISK,
                KET,
                META_PLUS
            ])
        );
    }

    #[test]
    fn assertion_of_a_condition_keeps_the_options_of_its_group() {
        // The block for the condition restores the options at its end.
        assert_eq!(
            parse(b"(?(?=(?i)a)b)"),
            Ok(vec![
                META_COND_ASSERT,
                META_LOOKAHEAD,
                META_OPTIONS,
                PCRE2_CASELESS,
                0,
                A,
                KET,
                B,
                KET
            ])
        );
    }

    #[test]
    fn one_callout_may_stand_before_the_assertion() {
        assert_eq!(
            parse(b"(?(?C9)(?=a)b)"),
            items(&[
                &[META_COND_ASSERT],
                &callout(9, 7, 3),
                &[META_LOOKAHEAD, A, KET, B, KET]
            ])
        );
        assert_eq!(
            parse(b"(?(?C'x')(?!a)b)"),
            Ok(vec![
                META_COND_ASSERT,
                META_CALLOUT_STRING,
                9,
                3,
                3,
                0,
                5,
                META_LOOKAHEADNOT,
                A,
                KET,
                B,
                KET
            ])
        );
        assert_eq!(parse(b"(?(?C1)(?C2)(?=a)b)"), Err((ERR28, 7)));
    }

    #[test]
    fn automatic_callouts_fit_around_a_condition() {
        assert_eq!(
            auto(b"(?(?=a)b)"),
            items(&[
                &callout(255, 0, 2),
                &[META_COND_ASSERT],
                &callout(255, 2, 3),
                &[META_LOOKAHEAD],
                &callout(255, 5, 1),
                &[A],
                &callout(255, 6, 1),
                &[KET],
                &callout(255, 7, 1),
                &[B],
                &callout(255, 8, 1),
                &[KET],
                &callout(255, 9, 0)
            ])
        );
    }

    #[test]
    fn other_items_after_the_start_of_a_condition_are_refused() {
        // Cases of testinput2.
        assert_eq!(parse(b"(?(?i))"), Err((ERR28, 2)));
        assert_eq!(parse(b"(?(?<ab))"), Err((ERR28, 2)));
        assert_eq!(parse(b"(?(?<E>.*!.*)?)"), Err((ERR28, 2)));
        assert_eq!(parse(b"(?(?C))"), Err((ERR28, 6)));
        assert_eq!(parse(b"(?(?(?(?(?(?))))))"), Err((ERR28, 2)));
        assert_eq!(parse(b"(?(*ACCEPT)xxx)"), Err((ERR28, 2)));
        assert_eq!(parse(b"(?(*atomic:xx)xxx)"), Err((ERR28, 10)));
        assert_eq!(parse(b"(?(*script_run:xxx)zzz)"), Err((ERR28, 14)));
        assert_eq!(parse(b"(?(*napla:xx)bc)"), Err((ERR98, 9)));
        assert_eq!(
            parse(b"(\\w++)=(?(*scs:(1)(abc))pqr|xyz)(\\w++)"),
            Err((ERR95, 14))
        );
        assert_eq!(
            parse(b"((?(?C'')\\QX\\E(?!((?(?C'')(?!X=X));=)r*X=X));=)"),
            Err((ERR28, 11))
        );
        let long = [&b".+(?(?C'"[..], &[b'X'; 53], b"'))?!XXXX.=X"].concat();
        assert_eq!(parse(&long), Err((ERR28, 63)));
        // Forms that are no atomic lookaround.
        assert_eq!(parse(b"(?(?>a)b)"), Err((ERR28, 2)));
        assert_eq!(parse(b"(?(?*a)b)"), Err((ERR28, 2)));
        assert_eq!(parse(b"(?(?<*a)b)"), Err((ERR28, 2)));
        assert_eq!(parse(b"(?(*naplb:a)b)"), Err((ERR98, 9)));
        assert_eq!(parse(b"(?(*a"), Err((ERR28, 2)));
        assert_eq!(parse(b"(?(*a)"), Err((ERR95, 5)));
        // At least three characters must follow the parenthesis.
        assert_eq!(parse(b"(?(?="), Err((ERR28, 2)));
        assert_eq!(parse(b"(?(?=)"), Err((ERR14, 6)));
    }

    #[test]
    fn error_after_the_callout_is_at_the_item_that_follows() {
        assert_eq!(parse(b"(?(?C1)x)"), Err((ERR28, 7)));
        assert_eq!(parse(b"(?(?C1)(?>a)b)"), Err((ERR28, 7)));
        assert_eq!(parse(b"(?(?C1)(*atomic:a)b)"), Err((ERR28, 15)));
        // Cases of testinput5. In UTF mode the position goes back over a
        // whole character.
        let options = PCRE2_UTF | PCRE2_NO_UTF_CHECK;
        assert_eq!(
            parse_with(b"(?(?C'')\xc3\xa9)", options, 0),
            Err((ERR28, 9))
        );
        assert_eq!(parse(b"(?(?C'')\xc3\xa9)"), Err((ERR28, 8)));
        assert_eq!(
            parse_with(b"(?(?C'')\\Q\xc3\xa9)", options, 0),
            Err((ERR28, 11))
        );
    }

    #[test]
    fn quoted_text_is_refused_where_the_assertion_must_stand() {
        assert_eq!(parse(b"(?(?C1)\\Qa\\E(?=a)b)"), Err((ERR28, 9)));
        // php-pcre: 10.44 refuses the first quoted literal, not \Q.
        assert_eq!(parse(b"(?(?C1)\\Q"), Err((ERR14, 9)));
        // An empty quotation is passed over, and so is a lone \E.
        assert_eq!(
            parse(b"(?(?C1)\\Q\\E\\E(?=a)b)"),
            items(&[
                &[META_COND_ASSERT],
                &callout(1, 7, 9),
                &[META_LOOKAHEAD, A, KET, B, KET]
            ])
        );
    }

    #[test]
    fn white_space_and_comments_may_stand_before_the_assertion() {
        assert_eq!(
            parse_with(b"(?(?C1) #c\n (?#d)(?=a)b)", PCRE2_EXTENDED, 0),
            items(&[
                &[META_COND_ASSERT],
                &callout(1, 7, 13),
                &[META_LOOKAHEAD, A, KET, B, KET]
            ])
        );
    }

    #[test]
    fn comment_may_stand_between_the_start_of_a_condition_and_its_assertion() {
        assert_eq!(
            parse(b"(?(?#c)(?=a)b)"),
            Ok(vec![META_COND_ASSERT, META_LOOKAHEAD, A, KET, B, KET])
        );
        // The count is still 2, so the error is after the item.
        assert_eq!(parse(b"(?(?#c)a)"), Err((ERR28, 7)));
    }

    /// Parses a pattern with a limit on the nesting of parentheses.
    fn nested(pattern: &[u8], limit: u32) -> Result<(), (i32, usize)> {
        let mut cb = block(pattern, LF);
        cb.parens_nest_limit = limit;
        parse_regex(0, 0, 0, &mut cb).map_err(|code| (code, cb.erroroffset))
    }

    #[test]
    fn assertion_of_a_condition_takes_a_block_of_the_nest_stack() {
        // Each condition by an assertion opens two groups and takes one
        // block. The stack has room for 375 blocks.
        let conditions = |count: usize| [b"(?(?=".repeat(count), b"a".to_vec()].concat();
        assert_eq!(nested(&conditions(375), 10000), Err((ERR14, 1876)));
        assert_eq!(nested(&conditions(376), 10000), Err((ERR84, 1880)));
    }

    #[test]
    fn nesting_limit_counts_a_condition_and_its_assertion() {
        assert_eq!(nested(b"(?(?=a)b)", 2), Ok(()));
        assert_eq!(nested(b"(?(?=a)b)", 1), Err((ERR19, 5)));
        assert_eq!(nested(b"(?(?=a)b)", 0), Err((ERR19, 2)));
        assert_eq!(nested(b"(?(1)a)", 1), Ok(()));
        assert_eq!(nested(b"(?(1)a)", 0), Err((ERR19, 5)));
    }

    #[test]
    fn condition_counts_as_an_open_group() {
        assert_eq!(parse(b"(?(1)a"), Err((ERR14, 6)));
        assert_eq!(parse(b"(?(?=a)b"), Err((ERR14, 8)));
        assert_eq!(parse(b"(?(1)a))"), Err((ERR22, 7)));
    }
}
