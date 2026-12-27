//! Names in a pattern and the definitions of groups with names. After
//! `read_name()` and `DEFINE_NAME` in `parse_regex()` of pcre2_compile.c.

use super::cgroup::{
    get_hash_from_name, NamedGroup, NAMED_GROUP_HASH_MASK, NAMED_GROUP_IS_DUPNAME,
};
use super::errors::*;
use super::escape::{skip_blanks, MAX_GROUP_NUMBER};
use super::meta::*;
use super::parse::Parser;
use crate::code_unit::{get_char_inc, CodeUnit};
use crate::config::{MAX_NAME_COUNT, MAX_NAME_SIZE};
use crate::consts::*;
use crate::internal::{ucd_chartype, CTYPE_WORD, UCP_GENTYPE, UCP_L, UCP_ND};
use crate::memory::Memory;

impl<U: CodeUnit, M: Memory> Parser<'_, '_, '_, U, M> {
    /// Reads the name of a group, a verb or an assertion. `read_name()` of
    /// the original.
    ///
    /// The position is at the character before the name. An asterisk there
    /// means the name of a verb or an assertion, and the position is left
    /// after the name. For a group the terminator is checked, unless it is
    /// zero, and the position is left after it. A name in braces may have
    /// spaces and tabs at both ends.
    ///
    /// Returns the offset and the length of the name. On an error the
    /// position is the place of the error.
    pub(super) fn read_name(&mut self, terminator: u8) -> Result<(usize, usize), i32> {
        let pattern = self.pattern;
        let end = pattern.len();
        let is_group = pattern.get(self.ptr) != Some(&b'*');
        let is_braced = terminator == b'}';

        let mut ptr = (self.ptr + 1).min(end);
        if is_braced {
            ptr = skip_blanks(pattern, ptr);
        }
        if ptr >= end {
            self.ptr = ptr;
            return Err(if is_group { ERR62 } else { ERR60 });
        }
        let name = ptr;

        if self.utf && is_group {
            // In UTF mode the name of a group is made of the letters and
            // the decimal digits of Unicode and of underscores. It must not
            // start with a digit.
            let mut next = ptr;
            let mut c = get_char_inc(self.upattern, &mut next, true);
            let mut chartype = ucd_chartype(c);
            if chartype == UCP_ND {
                // php-pcre: 10.44 points at the digit.
                self.ptr = ptr;
                return Err(ERR44);
            }
            while chartype == UCP_ND
                || UCP_GENTYPE[usize::from(chartype)] == UCP_L
                || c == u32::from(b'_')
            {
                ptr = next;
                if next >= end {
                    break;
                }
                c = get_char_inc(self.upattern, &mut next, true);
                chartype = ucd_chartype(c);
            }
        } else {
            // The name of a group must not start with a digit. Another name
            // that starts with a digit is not recognized later.
            if is_group && pattern[ptr].is_ascii_digit() {
                // php-pcre: 10.44 points at the digit.
                self.ptr = ptr;
                return Err(ERR44);
            }
            while ptr < end && self.ctype_at(ptr) & CTYPE_WORD != 0 {
                ptr += 1;
            }
        }

        let length = ptr - name;
        if length > MAX_NAME_SIZE {
            self.ptr = ptr;
            return Err(ERR48);
        }

        // The name of a group must not be empty. What follows the name of a
        // verb or an assertion is checked by the caller.
        if is_group {
            if length == 0 {
                self.ptr = ptr;
                return Err(ERR62);
            }
            if is_braced {
                ptr = skip_blanks(pattern, ptr);
            }
            if terminator != 0 {
                if pattern.get(ptr) != Some(&terminator) {
                    self.ptr = ptr;
                    return Err(ERR42);
                }
                ptr += 1;
            }
        }

        self.ptr = ptr;
        Ok((name, length))
    }

    /// Starts a group with a name, `(?<name>`, `(?'name'` or `(?P<name>`.
    /// The position is at the character before the name.
    ///
    /// The group gets a number like every capture group, and the name goes
    /// into the list of names. A name that is there already with the same
    /// number is ignored. That happens in the branches of a group that
    /// resets the numbers. With another number it needs PCRE2_DUPNAMES. Two
    /// names for one number are an error, as far as the scan of the list
    /// goes. It ends at the first entry of a name that is there already, so
    /// with PCRE2_DUPNAMES the entries after that one are not checked.
    pub(super) fn define_name(&mut self, terminator: u8) -> Result<(), i32> {
        let pattern = self.upattern;
        let (mut name, length) = self.read_name(terminator)?;

        if self.cb.bracount >= MAX_GROUP_NUMBER {
            return Err(ERR97);
        }
        self.cb.bracount += 1;
        let number = self.cb.bracount;
        self.parsed.push(META_CAPTURE | number);
        self.enter_group();

        let count = self.names.len();
        if count >= MAX_NAME_COUNT {
            return Err(ERR49);
        }

        // An entry of the name table has room for the longest name, the
        // number of the group and a zero at the end.
        let entry_size = (length + U::IMM2_SIZE + 1) as u16;
        if entry_size > self.cb.name_entry_size {
            self.cb.name_entry_size = entry_size;
        }

        let text = &pattern[name..name + length];
        let mut hash = get_hash_from_name(text);
        let mut stored_length = length as u16;
        let mut is_dupname = false;
        let groups = self.names.groups_mut();
        let mut i = 0;
        while i < count {
            let group = &mut groups[i];
            if usize::from(group.length) == length
                && hash == group.hash_dup & NAMED_GROUP_HASH_MASK
                && pattern[group.name..group.name + length] == *text
            {
                // The same name for the same group is no duplicate.
                if group.number == number {
                    break;
                }
                if self.options & PCRE2_DUPNAMES == 0 {
                    return Err(ERR43);
                }
                group.hash_dup |= NAMED_GROUP_IS_DUPNAME;
                is_dupname = true;
                self.cb.dupnames = true;

                // The new entry stands for a duplicate. It refers to the
                // name of the first entry and has no length.
                name = group.name;
                stored_length = 0;

                // A duplicate may be there already for the same number.
                while i < count {
                    let group = &groups[i];
                    if group.name == name && group.number == number {
                        break;
                    }
                    i += 1;
                }
                break;
            } else if group.number == number {
                return Err(ERR65);
            }
            i += 1;
        }

        // The name is there already with the same number.
        if i < count {
            return Ok(());
        }

        if is_dupname {
            hash |= NAMED_GROUP_IS_DUPNAME;
        }
        // A list that has outgrown its room moves to a larger block of the
        // caller, and the original gives this error without memory for it.
        let group = NamedGroup {
            name,
            number,
            length: stored_length,
            hash_dup: hash,
        };
        self.names.push(group).map_err(|_| ERR21)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::*;

    const KET: u32 = META_KET;
    const DUP: u16 = NAMED_GROUP_IS_DUPNAME;

    fn capture(number: u32) -> u32 {
        META_CAPTURE | number
    }

    /// What the pass keeps about names.
    #[derive(Debug, PartialEq, Eq)]
    struct Names {
        /// The offset, the number and the length of each entry, and whether
        /// it is marked as a name with duplicates.
        groups: Vec<(usize, u32, u16, bool)>,
        entry_size: u16,
        dupnames: bool,
    }

    fn names_with(pattern: &[u8], options: u32) -> Result<Names, (i32, usize)> {
        let mut cb = block(pattern, LF);
        cb.external_options = options;
        parse_regex(0, options, 0, &mut cb).map_err(|code| (code, cb.erroroffset))?;
        Ok(Names {
            groups: cb
                .named_groups
                .iter()
                .map(|group| {
                    (
                        group.name,
                        group.number,
                        group.length,
                        group.hash_dup & DUP != 0,
                    )
                })
                .collect(),
            entry_size: cb.name_entry_size,
            dupnames: cb.dupnames,
        })
    }

    fn names(pattern: &[u8]) -> Result<Names, (i32, usize)> {
        names_with(pattern, 0)
    }

    #[test]
    fn group_with_a_name_is_a_capture_group() {
        for pattern in [&b"(?<n>a)"[..], b"(?'n'a)"] {
            assert_eq!(parse(pattern), Ok(vec![capture(1), A, KET]));
            assert_eq!(
                names(pattern),
                Ok(Names {
                    groups: vec![(3, 1, 1, false)],
                    entry_size: 4,
                    dupnames: false
                })
            );
        }
        assert_eq!(parse(b"(?P<n>a)"), Ok(vec![capture(1), A, KET]));
        assert_eq!(names(b"(?P<n>a)").unwrap().groups, [(4, 1, 1, false)]);
    }

    #[test]
    fn groups_with_names_are_numbered_with_the_others() {
        assert_eq!(
            parse(b"(a)(?<n>b)(c)"),
            Ok(vec![
                capture(1),
                A,
                KET,
                capture(2),
                B,
                KET,
                capture(3),
                C,
                KET
            ])
        );
        assert_eq!(names(b"(a)(?<n>b)(c)").unwrap().groups, [(6, 2, 1, false)]);
        // A group with a name captures without automatic captures as well.
        assert_eq!(
            parse_with(b"(a)(?<n>b)", PCRE2_NO_AUTO_CAPTURE, 0),
            Ok(vec![META_NOCAPTURE, A, KET, capture(1), B, KET])
        );
    }

    #[test]
    fn entry_of_the_name_table_has_room_for_the_longest_name() {
        let found = names(b"(?<ab>)(?<abcd>)(?<a>)").unwrap();
        assert_eq!(found.entry_size, 7);
        assert_eq!(
            found.groups,
            [(3, 1, 2, false), (10, 2, 4, false), (19, 3, 1, false)]
        );
        assert_eq!(names(b"a").unwrap().entry_size, 0);
    }

    #[test]
    fn hash_stands_before_the_comparison_of_names() {
        let mut cb = block(b"(?<abc>)(?<a_c>)(?<ab>)", LF);
        parse_regex(0, 0, 0, &mut cb).unwrap();
        let hashes: Vec<u16> = cb.named_groups.iter().map(|group| group.hash_dup).collect();
        assert_eq!(hashes, [0x31e1, 0x31e1, 0x3161]);
    }

    #[test]
    fn same_name_twice_needs_the_option_for_duplicates() {
        // Cases of testinput2.
        assert_eq!(names(b"(?P<x>eks)(?P<x>eccs)"), Err((ERR43, 16)));
        assert_eq!(
            names(b"(?P<abc>abc(?P<def>def)(?P<abc>xyz))"),
            Err((ERR43, 31))
        );
        assert_eq!(names(b"^((?P<A>a1)|(?P<A>a2)b)"), Err((ERR43, 18)));
        // The option can be set inside the pattern, for a group.
        assert_eq!(
            names(b"^(?P<A>a) (?J:(?P<B>b)(?P<B>c)) (?P<A>d)"),
            Err((ERR43, 38))
        );

        // With the option every entry of the name is marked, and a later
        // one refers to the name of the first.
        let expected = Names {
            groups: vec![(3, 1, 1, true), (3, 2, 0, true)],
            entry_size: 4,
            dupnames: true,
        };
        assert_eq!(names_with(b"(?<a>x)(?<a>y)", PCRE2_DUPNAMES), Ok(expected));
        assert_eq!(
            names(b"(?J)(?<ab>x)(?<c>)(?<ab>y)(?<ab>z)").unwrap().groups,
            [
                (7, 1, 2, true),
                (15, 2, 1, false),
                (7, 3, 0, true),
                (7, 4, 0, true)
            ]
        );
    }

    #[test]
    fn same_name_for_the_same_number_is_kept_once() {
        let found = names(b"(?|(?<a>x)|(?<a>y))").unwrap();
        assert_eq!(found.groups, [(6, 1, 1, false)]);
        assert!(!found.dupnames);
        assert_eq!(
            parse(b"(?|(?<a>x)|(?<a>y))").map(|parsed| parsed.len()),
            Ok(9)
        );

        // A duplicate with the same number is kept once as well.
        assert_eq!(
            names_with(b"(?<a>x)(?|(?<a>y)|(?<a>z))", PCRE2_DUPNAMES)
                .unwrap()
                .groups,
            [(3, 1, 1, true), (3, 2, 0, true)]
        );
        assert_eq!(
            names_with(b"(?|(?<a>x)|(?<a>y))(?<a>z)", PCRE2_DUPNAMES)
                .unwrap()
                .groups,
            [(6, 1, 1, true), (6, 2, 0, true)]
        );
    }

    #[test]
    fn one_number_has_one_name() {
        // A case of testinput2.
        assert_eq!(names(b"(?|(?<a>A)|(?<b>B))"), Err((ERR65, 16)));
        assert_eq!(
            names_with(b"(?|(?<a>A)|(?<b>B))", PCRE2_DUPNAMES),
            Err((ERR65, 16))
        );
        // The entry of a duplicate counts for its number.
        assert_eq!(
            names_with(b"(?<a>x)(?|(?<a>y)|(?<b>z))", PCRE2_DUPNAMES),
            Err((ERR65, 23))
        );
        // The check goes in the order of the list.
        assert_eq!(names(b"(?<b>)(?|(?<a>)|(?<b>))"), Err((ERR43, 21)));
        assert_eq!(names(b"(?<b>)(?|(?<a>)|(?<c>))"), Err((ERR65, 21)));
    }

    #[test]
    fn malformed_names_of_groups_are_errors() {
        // Cases of testinput2.
        assert_eq!(parse(b"(?<%)b"), Err((ERR62, 3)));
        assert_eq!(parse(b"(?P<ABC"), Err((ERR42, 7)));
        assert_eq!(parse(b"(?<abc'x)(?'xyz'y)"), Err((ERR42, 6)));
        assert_eq!(parse(b"(?<abc>x)(?'xyz>y)"), Err((ERR42, 15)));
        assert_eq!(parse(b"(?<ab-cd>xx)"), Err((ERR42, 5)));
        assert_eq!(parse(b"A(?'')Z"), Err((ERR62, 4)));
        assert_eq!(parse(b"[[:>:]](?<)"), Err((ERR62, 10)));
        assert_eq!(parse(b"((?x)(*:0))#(?'"), Err((ERR62, 15)));
        // Other cases.
        assert_eq!(parse(b"(?<"), Err((ERR62, 3)));
        assert_eq!(parse(b"(?<1a>)"), Err((ERR44, 3)));
        assert_eq!(parse(b"(?P<"), Err((ERR62, 4)));
        assert_eq!(parse(b"(?<n>a"), Err((ERR14, 6)));
        // A name is not found in white space.
        assert_eq!(parse_with(b"(?< n>a)", PCRE2_EXTENDED, 0), Err((ERR62, 3)));
    }

    #[test]
    fn groups_with_names_have_the_limit_of_all_groups() {
        let mut pattern = b"()".repeat(65535);
        pattern.extend(b"(?<a>)");
        assert_eq!(parse(&pattern), Err((ERR97, 65535 * 2 + 5)));
    }

    #[test]
    fn count_of_names_is_limited() {
        let mut pattern = Vec::new();
        for number in 0..10_000 {
            pattern.extend(format!("(?<n{number}>)").bytes());
        }
        assert_eq!(names(&pattern).unwrap().groups.len(), 10_000);
        let end = pattern.len();
        pattern.extend(b"(?<last>)");
        assert_eq!(names(&pattern), Err((ERR49, end + 8)));
        // A name that is there already comes to the limit as well.
        pattern.truncate(end);
        pattern.extend(b"(?<n0>)");
        assert_eq!(names(&pattern), Err((ERR49, end + 6)));
    }

    #[test]
    fn group_in_utf_mode_takes_its_name_in_every_form() {
        for pattern in [&b"(?<a>)"[..], b"(?'a')", b"(?P<a>)"] {
            assert_eq!(
                parse_with(pattern, PCRE2_UTF, 0),
                Ok(vec![capture(1), KET]),
                "{pattern:?}"
            );
        }
    }

    #[test]
    fn duplicate_name_ends_the_check_for_two_names_of_one_number() {
        // With the option the scan stops at the first entry of the name, so
        // the entries after it are not looked at and group 2 gets two names.
        assert_eq!(
            names_with(b"(?<b>)(?|(?<a>)|(?<b>))", PCRE2_DUPNAMES),
            Ok(Names {
                groups: vec![(3, 1, 1, true), (12, 2, 1, false), (3, 2, 0, true)],
                entry_size: 4,
                dupnames: true
            })
        );
        // An entry with the number before the entry with the name.
        for options in [0, PCRE2_DUPNAMES] {
            assert_eq!(
                names_with(b"(?|(?<x>)(?<a>)|(?<a>))", options),
                Err((ERR65, 21))
            );
        }
    }

    #[test]
    fn search_for_a_kept_duplicate_passes_other_names() {
        // Cases of testinput2.
        assert_eq!(
            names_with(b"(?|(?<a>)(?<b>)(?<a>)|(?<a>)(?<b>)(?<a>))", PCRE2_DUPNAMES)
                .unwrap()
                .groups,
            [(6, 1, 1, true), (12, 2, 1, false), (6, 3, 0, true)]
        );
        assert_eq!(
            names_with(b"(?|(?'a')(2)(?'b')|(?'a')(?'a')(3))", PCRE2_DUPNAMES)
                .unwrap()
                .groups,
            [(6, 1, 1, true), (15, 3, 1, false), (6, 2, 0, true)]
        );
    }

    #[test]
    fn longest_name_gives_the_largest_entry() {
        let mut pattern = b"(?<".to_vec();
        pattern.extend([b'a'; 128]);
        pattern.extend(b">)");
        let found = names(&pattern).unwrap();
        assert_eq!(found.entry_size, 131);
        assert_eq!(found.groups, [(3, 1, 128, false)]);
        pattern.insert(3, b'a');
        assert_eq!(names(&pattern), Err((ERR48, 132)));
    }

    #[test]
    fn limit_of_groups_comes_before_the_limit_of_names() {
        let mut pattern = b"()".repeat(55535);
        for number in 0..10_000 {
            pattern.extend(format!("(?<n{number}>)").bytes());
        }
        pattern.extend(b"(?<a>)");
        assert_eq!(names(&pattern), Err((ERR97, 209_965)));
    }

    #[test]
    fn every_entry_of_a_duplicate_name_has_the_hash_and_the_mark() {
        let mut cb = block(b"(?<a>x)(?<a>y)", LF);
        parse_regex(0, PCRE2_DUPNAMES, 0, &mut cb).unwrap();
        let hashes: Vec<u16> = cb.named_groups.iter().map(|group| group.hash_dup).collect();
        assert_eq!(hashes, [0xb0e1, 0xb0e1]);
    }

    #[test]
    fn start_of_a_group_with_a_name_takes_no_quantifier() {
        assert_eq!(parse(b"(?<n>*a)"), Err((ERR9, 5)));
        assert_eq!(parse(b"(?<n>a)+"), Ok(vec![capture(1), A, KET, META_PLUS]));
    }
}
