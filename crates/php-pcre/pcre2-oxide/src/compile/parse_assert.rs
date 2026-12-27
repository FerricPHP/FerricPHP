//! Assertions, atomic groups and script runs, in the symbolic form such as
//! `(?=` and in the alphabetic form such as `(*pla:`. After the parts of
//! `parse_regex()` in pcre2_compile.c that deal with them.

use super::errors::*;
use super::escape::{read_number, Number, MAX_GROUP_NUMBER};
use super::meta::*;
use super::parse::{Parser, NSF_ATOMICSR, NSF_CONDASSERT};
use crate::code_unit::CodeUnit;
use crate::memory::Memory;

/// The alphabetic assertions, `alasnames` and `alasmeta` of the original.
const ALPHA_ASSERTIONS: [(&[u8], u32); 19] = [
    (b"pla", META_LOOKAHEAD),
    (b"plb", META_LOOKBEHIND),
    (b"napla", META_LOOKAHEAD_NA),
    (b"naplb", META_LOOKBEHIND_NA),
    (b"nla", META_LOOKAHEADNOT),
    (b"nlb", META_LOOKBEHINDNOT),
    (b"positive_lookahead", META_LOOKAHEAD),
    (b"positive_lookbehind", META_LOOKBEHIND),
    (b"non_atomic_positive_lookahead", META_LOOKAHEAD_NA),
    (b"non_atomic_positive_lookbehind", META_LOOKBEHIND_NA),
    (b"negative_lookahead", META_LOOKAHEADNOT),
    (b"negative_lookbehind", META_LOOKBEHINDNOT),
    (b"scs", META_SCS),
    (b"scan_substring", META_SCS),
    (b"atomic", META_ATOMIC),
    (b"sr", META_SCRIPT_RUN),
    (b"asr", META_ATOMIC_SCRIPT_RUN),
    (b"script_run", META_SCRIPT_RUN),
    (b"atomic_script_run", META_ATOMIC_SCRIPT_RUN),
];

impl<U: CodeUnit, M: Memory> Parser<'_, '_, '_, U, M> {
    /// Starts an atomic group. The position is at the last character of
    /// what introduces it.
    pub(super) fn atomic_group(&mut self) -> Result<(), i32> {
        self.parsed.push(META_ATOMIC);
        self.ptr += 1;
        self.enter_group();
        Ok(())
    }

    /// Opens the group of an assertion, `POST_ASSERTION` of the original.
    /// An assertion that is the condition of a group gets a block on the
    /// nest stack, by which its closing parenthesis knows that it takes no
    /// quantifier.
    fn post_assertion(&mut self) -> Result<(), i32> {
        self.enter_group();
        if self.prev_expect_cond_assert > 0 {
            self.save_nest(NSF_CONDASSERT, 0)?;
        }
        Ok(())
    }

    /// Starts a lookahead. The position is at the last character of what
    /// introduces it.
    pub(super) fn lookahead(&mut self, meta: u32) -> Result<(), i32> {
        self.parsed.push(meta);
        self.ptr += 1;
        self.post_assertion()
    }

    /// Starts a lookbehind. The position is two characters before the end
    /// of what introduces it. The offset that is kept with the item is for
    /// the messages of the later check of lookbehinds.
    pub(super) fn lookbehind(&mut self, meta: u32) -> Result<(), i32> {
        self.parsed.push(meta);
        self.cb.has_lookbehind = true;
        self.put_offset(self.ptr.saturating_sub(2));
        self.ptr += 2;
        self.post_assertion()
    }

    /// Handles an assertion in the alphabetic form, such as `(*pla:`. Most
    /// of them are other names for the symbolic forms. The position is at
    /// the asterisk.
    pub(super) fn alpha_assertion(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        let (name, length) = self.read_name(0)?;
        // php-pcre: 10.44 gives ERR95 at the end of the pattern too, and
        // points at the character that should be a colon.
        if self.ptr >= pattern.len() || pattern[self.ptr] != b':' {
            return Err(ERR95);
        }
        // php-pcre: 10.44 has no (*scs: or (*scan_substring:.
        let &(_, meta) = ALPHA_ASSERTIONS
            .iter()
            .filter(|&&(_, meta)| meta != META_SCS)
            .find(|(known, _)| pattern.is(name, length, known))
            .ok_or(ERR95)?;

        // The condition of a group can only be an atomic lookaround.
        // php-pcre: 10.44 names the non-atomic ones apart (ERR98).
        if self.prev_expect_cond_assert > 0
            && !(META_LOOKAHEAD..=META_LOOKBEHINDNOT).contains(&meta)
        {
            return Err(if meta == META_LOOKAHEAD_NA || meta == META_LOOKBEHIND_NA {
                ERR98
            } else {
                ERR28
            });
        }

        match meta {
            META_ATOMIC => self.atomic_group(),

            META_LOOKAHEAD | META_LOOKAHEAD_NA | META_LOOKAHEADNOT => self.lookahead(meta),

            META_LOOKBEHIND | META_LOOKBEHINDNOT | META_LOOKBEHIND_NA => {
                self.ptr -= 1;
                self.lookbehind(meta)
            }

            // A scan of a substring starts with the list of its groups.
            META_SCS => {
                self.ptr += 1;
                self.parsed.push(META_SCS);
                self.parse_capture_list(0)?;
                self.post_assertion()
            }

            // A script run. The atomic form is a script run with an atomic
            // group inside, and its closing parenthesis ends both.
            META_SCRIPT_RUN | META_ATOMIC_SCRIPT_RUN => {
                self.parsed.push(META_SCRIPT_RUN);
                self.ptr += 1;
                self.enter_group();
                if meta == META_ATOMIC_SCRIPT_RUN {
                    self.parsed.push(META_ATOMIC);
                    self.save_nest(NSF_ATOMICSR, 0)?;
                }
                Ok(())
            }

            // The table has no other codes.
            _ => Err(ERR89),
        }
    }

    /// Reads a list of references to capture groups in parentheses, such as
    /// `(1,<name>,+2)`. `parse_capture_list()` of the original. The position
    /// is at the opening parenthesis and is left after the closing one.
    ///
    /// Each reference keeps its offset in the pattern, relative to the one
    /// before, for the messages about groups that do not exist. `offset` is
    /// the last known offset. At zero, and when the distance is too big for
    /// the item, an item with the whole offset is added first.
    pub(super) fn parse_capture_list(&mut self, mut offset: usize) -> Result<(), i32> {
        let pattern = self.pattern;
        let end = pattern.len();
        if pattern.get(self.ptr) != Some(&b'(') {
            return Err(ERR118);
        }

        loop {
            self.ptr += 1;
            let mut next_offset = self.ptr;
            if self.ptr >= end {
                return Err(ERR117);
            }

            // A number, which may be relative, or a name in angle brackets
            // or in apostrophes.
            let bracount = self.cb.bracount as i32;
            let (meta, value) =
                match read_number(pattern, &mut self.ptr, bracount, MAX_GROUP_NUMBER, ERR61) {
                    Number::Found(number) if number <= 0 => return Err(ERR15),
                    Number::Found(number) => (META_CAPTURE_NUMBER, number as u32),
                    Number::Error(code) => return Err(code),
                    Number::NotFound => {
                        let terminator = match pattern[self.ptr] {
                            b'<' => b'>',
                            b'\'' => b'\'',
                            _ => return Err(ERR117),
                        };
                        let (name, length) = self.read_name(terminator)?;
                        next_offset = name;
                        (META_CAPTURE_NAME, length as u32)
                    }
                };

            if offset == 0 || next_offset.wrapping_sub(offset) >= 0x10000 {
                self.parsed.push(META_OFFSET);
                self.put_offset(next_offset);
                offset = next_offset;
            }
            self.parsed
                .push(meta | next_offset.wrapping_sub(offset) as u32);
            self.parsed.push(value);
            offset = next_offset;

            match pattern.get(self.ptr) {
                None => return Err(ERR14),
                Some(b')') => break,
                Some(b',') => {}
                Some(_) => return Err(ERR24),
            }
        }

        self.ptr += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::*;
    use crate::consts::*;

    const KET: u32 = META_KET;

    #[test]
    fn symbolic_groups_get_their_codes() {
        assert_eq!(parse(b"(?>a)"), Ok(vec![META_ATOMIC, A, KET]));
        assert_eq!(parse(b"(?=a)b"), Ok(vec![META_LOOKAHEAD, A, KET, B]));
        assert_eq!(parse(b"(?!a)"), Ok(vec![META_LOOKAHEADNOT, A, KET]));
        assert_eq!(parse(b"(?*a)"), Ok(vec![META_LOOKAHEAD_NA, A, KET]));
    }

    #[test]
    fn lookbehind_keeps_the_offset_of_its_start() {
        assert_eq!(parse(b"(?<=a)"), Ok(vec![META_LOOKBEHIND, 0, 0, A, KET]));
        assert_eq!(
            parse(b"b(?<!a)"),
            Ok(vec![B, META_LOOKBEHINDNOT, 0, 1, A, KET])
        );
        assert_eq!(
            parse(b"bc(?<*a)"),
            Ok(vec![B, C, META_LOOKBEHIND_NA, 0, 2, A, KET])
        );
    }

    #[test]
    fn lookbehind_is_noted_for_the_later_check() {
        let noted = |pattern: &[u8]| {
            let mut cb = block(pattern, LF);
            parse_regex(0, 0, 0, &mut cb).unwrap();
            cb.has_lookbehind
        };
        assert!(noted(b"(?<=a)"));
        assert!(noted(b"a(?:(*nlb:b))"));
        assert!(!noted(b"(?=a)(?>b)(*pla:c)"));
    }

    #[test]
    fn alphabetic_forms_are_other_names_for_the_symbolic_ones() {
        for (pattern, meta) in [
            (&b"(*pla:a)"[..], META_LOOKAHEAD),
            (b"(*positive_lookahead:a)", META_LOOKAHEAD),
            (b"(*nla:a)", META_LOOKAHEADNOT),
            (b"(*negative_lookahead:a)", META_LOOKAHEADNOT),
            (b"(*napla:a)", META_LOOKAHEAD_NA),
            (b"(*non_atomic_positive_lookahead:a)", META_LOOKAHEAD_NA),
            (b"(*atomic:a)", META_ATOMIC),
            (b"(*sr:a)", META_SCRIPT_RUN),
            (b"(*script_run:a)", META_SCRIPT_RUN),
        ] {
            assert_eq!(parse(pattern), Ok(vec![meta, A, KET]), "{pattern:?}");
        }
    }

    #[test]
    fn alphabetic_lookbehind_keeps_the_offset_before_its_last_letters() {
        // The offset is three before the colon.
        for (pattern, meta, offset) in [
            (&b"(*plb:a)"[..], META_LOOKBEHIND, 2),
            (b"(*positive_lookbehind:a)", META_LOOKBEHIND, 18),
            (b"(*nlb:a)", META_LOOKBEHINDNOT, 2),
            (b"(*negative_lookbehind:a)", META_LOOKBEHINDNOT, 18),
            (b"(*naplb:a)", META_LOOKBEHIND_NA, 4),
            (
                b"(*non_atomic_positive_lookbehind:a)",
                META_LOOKBEHIND_NA,
                29,
            ),
        ] {
            assert_eq!(
                parse(pattern),
                Ok(vec![meta, 0, offset, A, KET]),
                "{pattern:?}"
            );
        }
    }

    #[test]
    fn atomic_script_run_is_two_groups_with_one_closing_parenthesis() {
        let expected = vec![META_SCRIPT_RUN, META_ATOMIC, A, KET, KET, B];
        assert_eq!(parse(b"(*asr:a)b"), Ok(expected.clone()));
        assert_eq!(parse(b"(*atomic_script_run:a)b"), Ok(expected));
        // A group inside closes alone.
        assert_eq!(
            parse(b"(*asr:(?:a)|b)"),
            Ok(vec![
                META_SCRIPT_RUN,
                META_ATOMIC,
                META_NOCAPTURE,
                A,
                KET,
                META_ALT,
                B,
                KET,
                KET
            ])
        );
        // Options that are set inside end with the group.
        assert_eq!(
            parse(b"(*asr:(?i)a)(?i)"),
            Ok(vec![
                META_SCRIPT_RUN,
                META_ATOMIC,
                META_OPTIONS,
                PCRE2_CASELESS,
                0,
                A,
                KET,
                KET,
                META_OPTIONS,
                PCRE2_CASELESS,
                0
            ])
        );
    }

    #[test]
    fn groups_of_these_kinds_can_be_quantified() {
        assert_eq!(
            parse(b"(?=a)+"),
            Ok(vec![META_LOOKAHEAD, A, KET, META_PLUS])
        );
        assert_eq!(
            parse(b"(*asr:a)?"),
            Ok(vec![META_SCRIPT_RUN, META_ATOMIC, A, KET, KET, META_QUERY])
        );
        assert_eq!(parse(b"(?>*a)"), Err((ERR9, 3)));
    }

    #[test]
    fn unknown_and_malformed_alphabetic_forms_are_errors() {
        // Cases of testinput2.
        assert_eq!(parse(b"(*ploo:abc)"), Err((ERR95, 6)));
        assert_eq!(parse(b"(*pla}abc)"), Err((ERR95, 5)));
        // The name must be whole and in lower case.
        assert_eq!(parse(b"(*pl:a)"), Err((ERR95, 4)));
        assert_eq!(parse(b"(*plA:a)"), Err((ERR95, 5)));
        assert_eq!(parse(b"(*pla)"), Err((ERR95, 5)));
        // php-pcre: 10.44 gives ERR95 at the end too, and points at the
        // character itself, in UTF mode as well.
        assert_eq!(parse(b"(*a"), Err((ERR95, 3)));
        assert_eq!(parse(b"(*pla"), Err((ERR95, 5)));
        assert_eq!(parse(b"(*pla\xc3\xa9)"), Err((ERR95, 5)));
        assert_eq!(parse_with(b"(*pla\xc3\xa9)", PCRE2_UTF, 0), Err((ERR95, 5)));
        // The name has the limit of all names.
        let mut pattern = b"(*".to_vec();
        pattern.extend([b'a'; 129]);
        pattern.push(b':');
        assert_eq!(parse(&pattern), Err((ERR48, 131)));
    }

    #[test]
    fn unclosed_groups_of_these_kinds_are_errors() {
        assert_eq!(parse(b"(?=a"), Err((ERR14, 4)));
        assert_eq!(parse(b"(?>"), Err((ERR14, 3)));
        assert_eq!(parse(b"(?<=a"), Err((ERR14, 5)));
        assert_eq!(parse(b"(*asr:a"), Err((ERR14, 7)));
        assert_eq!(parse(b"(*plb:"), Err((ERR14, 6)));
    }

    #[test]
    fn groups_of_these_kinds_count_for_the_nesting_limit() {
        let limited = |pattern: &[u8]| {
            let mut cb = block(pattern, LF);
            cb.parens_nest_limit = 1;
            parse_regex(0, 0, 0, &mut cb).map_err(|code| (code, cb.erroroffset))
        };
        assert_eq!(limited(b"(?=a)(?>b)(*sr:c)(?<=d)"), Ok(()));
        assert_eq!(limited(b"(?=(?>a))"), Err((ERR19, 6)));
        assert_eq!(limited(b"(?>(?<=a))"), Err((ERR19, 7)));
        assert_eq!(limited(b"(?:(*pla:a))"), Err((ERR19, 9)));
        // An atomic script run is one level.
        assert_eq!(limited(b"(*asr:a)"), Ok(()));
        assert_eq!(limited(b"(*asr:(a))"), Err((ERR19, 7)));
    }

    const NUMBER: u32 = META_CAPTURE_NUMBER;
    const NAME: u32 = META_CAPTURE_NAME;

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (*scs:) (newer than 10.44)"]
    fn scan_of_a_substring_starts_with_a_list_of_groups() {
        assert_eq!(
            parse(b"(*scs:(1)a)"),
            Ok(vec![META_SCS, META_OFFSET, 0, 7, NUMBER, 1, A, KET])
        );
        assert_eq!(
            parse(b"(*scan_substring:(2)a)b"),
            Ok(vec![META_SCS, META_OFFSET, 0, 18, NUMBER, 2, A, KET, B])
        );
        // Each later reference has the distance from the one before. For a
        // name it is the place and the length of the name.
        assert_eq!(
            parse(b"(*scs:(1,<ab>,'c',12)a)"),
            Ok(vec![
                META_SCS,
                META_OFFSET,
                0,
                7,
                NUMBER,
                1,
                NAME | 3,
                2,
                NAME | 5,
                1,
                NUMBER | 3,
                12,
                A,
                KET
            ])
        );
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (*scs:) (newer than 10.44)"]
    fn references_in_a_list_can_be_relative() {
        assert_eq!(
            parse(b"()()(*scs:(-1,+1,-2))"),
            Ok(vec![
                META_CAPTURE | 1,
                KET,
                META_CAPTURE | 2,
                KET,
                META_SCS,
                META_OFFSET,
                0,
                11,
                NUMBER,
                2,
                NUMBER | 3,
                3,
                NUMBER | 3,
                1,
                KET
            ])
        );
        // A reference before the first group, and group zero.
        assert_eq!(parse(b"()(*scs:(-2)a)"), Err((ERR15, 11)));
        assert_eq!(parse(b"(*scs:(0)a)"), Err((ERR15, 8)));
        assert_eq!(parse(b"(*scs:(1,0)a)"), Err((ERR15, 10)));
        assert_eq!(parse(b"(*scs:(+0)a)"), Err((ERR26, 9)));
        assert_eq!(parse(b"(*scs:(65536)a)"), Err((ERR61, 12)));
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (*scs:) (newer than 10.44)"]
    fn first_reference_in_a_list_has_a_whole_offset_of_any_size() {
        // The distance in the later items is small. The offset of the first
        // one is whole, so it has room for a long pattern.
        let mut pattern = vec![b'a'; 0x10000];
        pattern.extend(b"(*scs:(1,2)a)");
        let parsed = parse(&pattern).unwrap();
        assert_eq!(
            parsed[0x10000..],
            [
                META_SCS,
                META_OFFSET,
                0,
                0x10007,
                NUMBER,
                1,
                NUMBER | 2,
                2,
                A,
                KET
            ]
        );
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (*scs:) (newer than 10.44)"]
    fn malformed_lists_of_groups_are_errors() {
        // Cases of testinput2.
        assert_eq!(parse(b"(*scs:"), Err((ERR118, 6)));
        assert_eq!(parse(b"(*scan_substring:("), Err((ERR117, 18)));
        assert_eq!(parse(b"(*scs:('name'"), Err((ERR14, 13)));
        assert_eq!(parse(b"()(*scs:(1)+a)"), Err((ERR9, 12)));
        // More lists that are no lists.
        assert_eq!(parse(b"(*scs:a)"), Err((ERR118, 6)));
        assert_eq!(parse(b"(*scs:()a)"), Err((ERR117, 7)));
        assert_eq!(parse(b"(*scs:(1,)a)"), Err((ERR117, 9)));
        assert_eq!(parse(b"(*scs:(1,"), Err((ERR117, 9)));
        assert_eq!(parse(b"(*scs:(x)a)"), Err((ERR117, 7)));
        assert_eq!(parse(b"(*scs:(1;2)a)"), Err((ERR24, 8)));
        assert_eq!(parse(b"(*scs:(1"), Err((ERR14, 8)));
        assert_eq!(parse(b"(*scs:(<a>"), Err((ERR14, 10)));
        // The errors of a name.
        assert_eq!(parse(b"(*scs:(<a)b)"), Err((ERR42, 9)));
        assert_eq!(parse(b"(*scs:(<1>)b)"), Err((ERR44, 9)));
        assert_eq!(parse(b"(*scs:('')b)"), Err((ERR62, 8)));
        assert_eq!(parse(b"(*scs:(<"), Err((ERR62, 8)));
        // The group that the list starts is still open.
        assert_eq!(parse(b"(*scs:(1)a"), Err((ERR14, 10)));
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (*scs:) (newer than 10.44)"]
    fn distance_between_references_has_sixteen_bits() {
        // Leading zeros make a reference as long as wanted. A distance of
        // 0x10000 or more gets a whole offset again.
        let list = |zeros: usize| {
            let mut pattern = b"(*scs:(".to_vec();
            pattern.extend(vec![b'0'; zeros]);
            pattern.extend(b"1,2)a)");
            parse(&pattern)
        };
        assert_eq!(
            list(0xfffd),
            Ok(vec![
                META_SCS,
                META_OFFSET,
                0,
                7,
                NUMBER,
                1,
                NUMBER | 0xffff,
                2,
                A,
                KET
            ])
        );
        assert_eq!(
            list(0xfffe),
            Ok(vec![
                META_SCS,
                META_OFFSET,
                0,
                7,
                NUMBER,
                1,
                META_OFFSET,
                0,
                0x10007,
                NUMBER,
                2,
                A,
                KET
            ])
        );
    }

    #[test]
    fn only_the_atomic_script_run_takes_a_block_of_the_nest_stack() {
        let nested = |inner: &[u8]| {
            let mut pattern = b"(?:".repeat(375);
            pattern.extend(inner);
            pattern.extend(b")".repeat(375));
            let mut cb = block(&pattern, LF);
            cb.parens_nest_limit = 1000;
            parse_regex(0, 0, 0, &mut cb).map_err(|code| (code, cb.erroroffset))
        };
        assert_eq!(nested(b"(*sr:a)"), Ok(()));
        assert_eq!(nested(b"(?=a)"), Ok(()));
        assert_eq!(nested(b"(?>a)"), Ok(()));
        assert_eq!(nested(b"(*asr:a)"), Err((ERR84, 375 * 3 + 6)));
    }

    #[test]
    fn block_of_an_atomic_script_run_ends_with_it() {
        assert_eq!(
            parse(b"(*asr:a)(b)"),
            Ok(vec![
                META_SCRIPT_RUN,
                META_ATOMIC,
                A,
                KET,
                KET,
                META_CAPTURE | 1,
                B,
                KET
            ])
        );
        assert_eq!(parse(b"(*asr:a))"), Err((ERR22, 8)));
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (*scs:) (newer than 10.44)"]
    fn extended_mode_does_not_reach_names_and_lists() {
        assert_eq!(
            parse_with(b"(*scs:(1, 2)a)", PCRE2_EXTENDED, 0),
            Err((ERR117, 9))
        );
        assert_eq!(
            parse_with(b"(*scs: (1)a)", PCRE2_EXTENDED, 0),
            Err((ERR118, 6))
        );
        assert_eq!(parse_with(b"(*pla :a)", PCRE2_EXTENDED, 0), Err((ERR95, 6)));
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (*scs:) (newer than 10.44)"]
    fn greatest_group_number_in_a_list() {
        assert_eq!(
            parse(b"(*scs:(65535)a)"),
            Ok(vec![META_SCS, META_OFFSET, 0, 7, NUMBER, 65535, A, KET])
        );
        assert_eq!(parse(b"()(*scs:(+65535)a)"), Err((ERR61, 15)));
    }

    #[test]
    fn name_in_a_list_is_read_in_utf_mode() {
        assert_eq!(
            parse_with(b"(*scs:(<a>)b)", PCRE2_UTF, 0),
            parse(b"(*scs:(<a>)b)")
        );
    }
}
