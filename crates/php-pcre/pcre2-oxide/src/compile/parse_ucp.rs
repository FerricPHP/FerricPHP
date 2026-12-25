//! Unicode properties in a pattern. After `get_ucp()`, `handle_escdsw()`
//! and the table `posix_substitutes` of pcre2_compile.c.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::errors::*;
use super::escape::{ESC_d, ESC_p, ESC_s, ESC_D, ESC_P, ESC_S};
use super::meta::META_ESCAPE;
use super::parse::Parser;
use crate::code_unit::CodeUnit;
use crate::internal::{
    utt_search, CTYPE_LETTER, PT_ALNUM, PT_GC, PT_NOTSCRIPT, PT_PC, PT_PXGRAPH, PT_PXPRINT,
    PT_PXPUNCT, PT_PXSPACE, PT_PXXDIGIT, PT_SC, PT_SCX, PT_SPACE, PT_WORD, UCP_CC, UCP_L, UCP_LL,
    UCP_LU, UCP_ND,
};
use crate::memory::Memory;

/// The longest name of a property with its value, in characters that
/// count. The original reads the name into a buffer of 50 code units.
const MAX_PROPERTY_NAME: usize = 49;

/// php-pcre: the property names of the Unicode 17.0.0 tables that 10.44's
/// tables of Unicode 15.0.0 do not have.
const NOT_IN_10_44: [&[u8]; 29] = [
    b"berf",
    b"beriaerfe",
    b"gara",
    b"garay",
    b"gukh",
    b"gurungkhema",
    b"idcompatmathcontinue",
    b"idcompatmathstart",
    b"idsu",
    b"idsunaryoperator",
    b"incb",
    b"kiratrai",
    b"krai",
    b"mcm",
    b"modifiercombiningmark",
    b"olonal",
    b"onao",
    b"sidetic",
    b"sidt",
    b"sunu",
    b"sunuwar",
    b"taiyo",
    b"tayo",
    b"todhri",
    b"todr",
    b"tolongsiki",
    b"tols",
    b"tulutigalari",
    b"tutg",
];

/// What a POSIX class stands for with PCRE2_UCP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PosixSubstitute {
    /// A property, by its type and its value.
    Property(u8, u8),
    /// The class stays as it is.
    Posix,
    /// Horizontal white space, like `\h`.
    HorizontalSpace,
}

/// The properties that stand for the POSIX classes with PCRE2_UCP, in the
/// order of the names of the classes. `posix_substitutes` of the original.
pub(super) const POSIX_SUBSTITUTES: [PosixSubstitute; 14] = [
    PosixSubstitute::Property(PT_GC, UCP_L),   // alpha
    PosixSubstitute::Property(PT_PC, UCP_LL),  // lower
    PosixSubstitute::Property(PT_PC, UCP_LU),  // upper
    PosixSubstitute::Property(PT_ALNUM, 0),    // alnum
    PosixSubstitute::Posix,                    // ascii
    PosixSubstitute::HorizontalSpace,          // blank
    PosixSubstitute::Property(PT_PC, UCP_CC),  // cntrl
    PosixSubstitute::Property(PT_PC, UCP_ND),  // digit
    PosixSubstitute::Property(PT_PXGRAPH, 0),  // graph
    PosixSubstitute::Property(PT_PXPRINT, 0),  // print
    PosixSubstitute::Property(PT_PXPUNCT, 0),  // punct
    PosixSubstitute::Property(PT_PXSPACE, 0),  // space
    PosixSubstitute::Property(PT_WORD, 0),     // word
    PosixSubstitute::Property(PT_PXXDIGIT, 0), // xdigit
];

/// The property of a `\p` or `\P` item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Property {
    /// A circumflex at the start of the name turns the item around.
    pub negated: bool,
    /// The type, one of the `PT_` values.
    pub ptype: u16,
    /// The value, whose meaning depends on the type.
    pub pdata: u16,
}

impl<U: CodeUnit, M: Memory> Parser<'_, '_, '_, U, M> {
    /// Adds a `\p` or `\P` item with the type and the value of a property.
    pub(super) fn push_property(&mut self, escape: i32, ptype: u16, pdata: u16) {
        self.parsed.push(META_ESCAPE + escape as u32);
        self.parsed
            .push((u32::from(ptype) << 16) | u32::from(pdata));
    }

    /// Adds the property that `\d`, `\s` or `\w` stands for with
    /// PCRE2_UCP. The upper case forms become `\P`.
    pub(super) fn push_ucp_escdsw(&mut self, escape: i32) {
        let upper = [ESC_D, ESC_S, super::escape::ESC_W].contains(&escape);
        let (ptype, pdata) = match escape {
            ESC_d | ESC_D => (PT_PC, UCP_ND),
            ESC_s | ESC_S => (PT_SPACE, 0),
            _ => (PT_WORD, 0),
        };
        self.push_property(
            if upper { ESC_P } else { ESC_p },
            u16::from(ptype),
            u16::from(pdata),
        );
    }

    /// Adds the property of a `\p` or `\P` item in a class.
    ///
    /// php-pcre: 10.44 keeps `\p{Lu}`, `\p{Ll}` and `\p{Lt}` as they are in
    /// caseless matching; 10.45 made each of them any cased letter there.
    pub(super) fn class_property(&mut self, escape: i32) -> Result<(), i32> {
        let property = self.get_ucp()?;
        self.push_found_property(escape, property);
        Ok(())
    }

    /// Adds a `\p` or `\P` item for a property that was read. A negated
    /// property turns the escape into the other one.
    pub(super) fn push_found_property(&mut self, escape: i32, property: Property) {
        let escape = match (property.negated, escape) {
            (false, escape) => escape,
            (true, ESC_P) => ESC_p,
            (true, _) => ESC_P,
        };
        self.push_property(escape, property.ptype, property.pdata);
    }

    /// Reads the property after `\p` or `\P`, `get_ucp()` of the original.
    /// The position is after the letter and is left after the item. On an
    /// error it is the place of the error.
    ///
    /// The property is one letter, or a name in braces, which a circumflex
    /// may precede. Upper case, white space, hyphens and underscores do not
    /// count in a name. A name may have the form `name:value` or
    /// `name=value` for a script, the script extensions or a bidi class.
    pub(super) fn get_ucp(&mut self) -> Result<Property, i32> {
        let pattern = self.pattern;
        let end = pattern.len();
        let mut ptr = self.ptr;
        let mut negated = false;
        // The name without what loose matching ignores, in an array on
        // the stack as in the original.
        let mut name = [0u8; MAX_PROPERTY_NAME + 1];
        let mut length = 0;
        // The index in the name of the separator of a name and a value.
        let mut separator = None;

        // A malformed item. The position is where the reading stopped.
        macro_rules! malformed {
            () => {{
                self.ptr = ptr;
                return Err(ERR46);
            }};
        }

        // php-pcre: the reading of 10.44's get_ucp(), by code units. The
        // circumflex must follow the brace, any code unit but NUL counts in
        // a name (an odd one makes an unknown property), and one letter is
        // a letter of the character tables.
        if ptr >= end {
            malformed!();
        }
        let mut c = self.upattern[ptr].to_u32();
        ptr += 1;

        if c == u32::from(b'{') {
            if ptr >= end {
                malformed!();
            }
            if self.upattern[ptr].to_u32() == u32::from(b'^') {
                negated = true;
                ptr += 1;
            }
            while length < MAX_PROPERTY_NAME {
                if ptr >= end {
                    malformed!();
                }
                c = self.upattern[ptr].to_u32();
                ptr += 1;
                // What loose matching ignores.
                while c == u32::from(b'_')
                    || c == u32::from(b'-')
                    || c == u32::from(b' ')
                    || (0x09..=0x0d).contains(&c)
                {
                    if ptr >= end {
                        malformed!();
                    }
                    c = self.upattern[ptr].to_u32();
                    ptr += 1;
                }
                if c == 0 {
                    malformed!();
                }
                if c == u32::from(b'}') {
                    break;
                }
                // A unit above 255 cannot be in a name: it is the 0xff
                // that the 8-bit name buffer of the original would hold.
                #[allow(clippy::cast_possible_truncation)]
                let unit = u8::try_from(c).unwrap_or(0xff).to_ascii_lowercase();
                if (unit == b':' || unit == b'=') && separator.is_none() {
                    separator = Some(length);
                }
                name[length] = unit;
                length += 1;
            }
            // The name is longer than any property name.
            if c != u32::from(b'}') {
                malformed!();
            }
        } else if c < 256 && self.cb.ctypes[c as usize] & CTYPE_LETTER != 0 {
            #[allow(clippy::cast_possible_truncation)]
            {
                name[0] = (c as u8).to_ascii_lowercase();
            }
            length = 1;
        } else {
            malformed!();
        }
        self.ptr = ptr;

        // The names with a value. For a bidi class the property is found
        // as `bidi` with the value. A script is found by its own name, and
        // the name before it tells which of the two script properties is
        // meant.
        let mut ptscript = PT_NOTSCRIPT;
        if let Some(separator) = separator {
            let prefix: &[u8] = match &name[..separator] {
                b"bidiclass" | b"bc" => b"bidi",
                b"script" | b"sc" => {
                    ptscript = PT_SC;
                    b""
                }
                b"scriptextensions" | b"scx" => {
                    ptscript = PT_SCX;
                    b""
                }
                _ => return Err(ERR47),
            };
            // The value moves to the start of the name, after the prefix.
            // The array has room for that, as the prefix is at most one
            // longer than what stood before the value.
            let value = length - (separator + 1);
            name.copy_within(separator + 1..length, prefix.len());
            name[..prefix.len()].copy_from_slice(prefix);
            length = prefix.len() + value;
        }

        // php-pcre: the names that 10.44's Unicode 15.0.0 tables do not have
        // are unknown there.
        if NOT_IN_10_44.contains(&&name[..length]) {
            return Err(ERR47);
        }
        let entry = utt_search(&name[..length]).ok_or(ERR47)?;
        let ptype = if ptscript == PT_NOTSCRIPT {
            entry.ptype
        } else if entry.ptype == u16::from(PT_SC) {
            // A script without extensions.
            u16::from(PT_SC)
        } else if entry.ptype == u16::from(PT_SCX) {
            u16::from(ptscript)
        } else {
            // The name of another property where a script must stand.
            return Err(ERR47);
        };
        Ok(Property {
            negated,
            ptype,
            pdata: entry.value,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::escape::{ESC_h, ESC_w, ESC_H, ESC_W};
    use super::super::test_support::*;
    use super::*;
    use crate::consts::*;
    use crate::internal::*;

    const KET: u32 = super::super::meta::META_KET;

    /// The data of a property item.
    fn data(ptype: u8, pdata: u8) -> u32 {
        (u32::from(ptype) << 16) | u32::from(pdata)
    }

    fn property(escape: i32, ptype: u8, pdata: u8) -> Vec<u32> {
        vec![esc(escape), data(ptype, pdata)]
    }

    #[test]
    fn property_by_one_letter_or_by_a_name_in_braces() {
        assert_eq!(parse(b"\\pL"), Ok(property(ESC_p, PT_GC, UCP_L)));
        assert_eq!(parse(b"\\PL"), Ok(property(ESC_P, PT_GC, UCP_L)));
        assert_eq!(parse(b"\\pl"), Ok(property(ESC_p, PT_GC, UCP_L)));
        assert_eq!(parse(b"\\p{Lu}"), Ok(property(ESC_p, PT_PC, UCP_LU)));
        assert_eq!(parse(b"\\P{Nd}"), Ok(property(ESC_P, PT_PC, UCP_ND)));
        assert_eq!(parse(b"\\p{L&}"), Ok(property(ESC_p, PT_LAMP, 0)));
        assert_eq!(parse(b"\\p{Any}"), Ok(property(ESC_p, PT_ANY, 0)));
        assert_eq!(
            parse(b"a\\p{Lu}+b"),
            Ok(vec![
                A,
                esc(ESC_p),
                data(PT_PC, UCP_LU),
                super::super::meta::META_PLUS,
                B
            ])
        );
    }

    #[test]
    fn name_is_matched_loosely() {
        let expected = Ok(property(ESC_p, PT_PC, UCP_LU));
        assert_eq!(parse(b"\\p{LU}"), expected);
        assert_eq!(parse(b"\\p{ l_u }"), expected);
        assert_eq!(parse(b"\\p{-L-\tu\n\x0b\x0c\r}"), expected);
    }

    #[test]
    fn circumflex_turns_the_item_around() {
        assert_eq!(parse(b"\\p{^Lu}"), Ok(property(ESC_P, PT_PC, UCP_LU)));
        assert_eq!(parse(b"\\P{^Lu}"), Ok(property(ESC_p, PT_PC, UCP_LU)));
        // php-pcre: in 10.44 the circumflex must follow the brace.
        assert_eq!(parse(b"\\p{ ^ Lu}"), Err((ERR47, 9)));
        // Only the first one counts. Another one is a part of the name.
        assert_eq!(parse(b"\\p{^^Lu}"), Err((ERR47, 8)));
        assert_eq!(parse(b"\\p{L^u}"), Err((ERR47, 7)));
    }

    #[test]
    fn script_can_be_asked_for_alone_or_with_its_extensions() {
        let latin = u8::try_from(utt_search(b"latin").unwrap().value).unwrap();
        assert_eq!(parse(b"\\p{Latin}"), Ok(property(ESC_p, PT_SCX, latin)));
        assert_eq!(parse(b"\\p{sc:Latin}"), Ok(property(ESC_p, PT_SC, latin)));
        assert_eq!(
            parse(b"\\p{Script=Latin}"),
            Ok(property(ESC_p, PT_SC, latin))
        );
        assert_eq!(parse(b"\\p{scx:Latin}"), Ok(property(ESC_p, PT_SCX, latin)));
        assert_eq!(
            parse(b"\\P{Script_Extensions=Latn}"),
            Ok(property(ESC_P, PT_SCX, latin))
        );
        // The name of another property is no script.
        assert_eq!(parse(b"\\p{sc:Lu}"), Err((ERR47, 9)));
        assert_eq!(parse(b"\\p{scx:Any}"), Err((ERR47, 11)));
        assert_eq!(parse(b"\\p{sc:}"), Err((ERR47, 7)));
    }

    #[test]
    fn bidi_class_has_a_name_and_a_value() {
        let al = u8::try_from(utt_search(b"bidial").unwrap().value).unwrap();
        assert_eq!(parse(b"\\p{bc:AL}"), Ok(property(ESC_p, PT_BIDICL, al)));
        assert_eq!(
            parse(b"\\p{Bidi_Class=AL}"),
            Ok(property(ESC_p, PT_BIDICL, al))
        );
        assert_eq!(parse(b"\\p{bidial}"), Ok(property(ESC_p, PT_BIDICL, al)));
        assert_eq!(parse(b"\\p{bc:xx}"), Err((ERR47, 9)));
        assert_eq!(parse(b"\\p{xx:AL}"), Err((ERR47, 9)));
        assert_eq!(parse(b"\\p{bc:AL:}"), Err((ERR47, 10)));
        // The longest name, whose value gets a prefix that is longer than
        // what stood before it, and a name that is one longer.
        let long = |value: usize| [&b"\\p{bc:"[..], &b"a".repeat(value), b"}"].concat();
        assert_eq!(parse(&long(45)), Err((ERR47, 52)));
        assert_eq!(parse(&long(46)), Err((ERR46, 52)));
        let script = |value: usize| [&b"\\p{script="[..], &b"a".repeat(value), b"}"].concat();
        assert_eq!(parse(&script(41)), Err((ERR47, 52)));
    }

    #[test]
    fn malformed_and_unknown_properties_are_errors() {
        // Cases of testinput2.
        assert_eq!(parse(b"\\p{Zz}"), Err((ERR47, 6)));
        assert_eq!(parse(b"\\pX"), Err((ERR47, 3)));
        assert_eq!(parse(b"\\p"), Err((ERR46, 2)));
        assert_eq!(parse(b"\\P{"), Err((ERR46, 3)));
        assert_eq!(parse(b"\\p{Lu"), Err((ERR46, 5)));
        assert_eq!(parse(b"\\p1"), Err((ERR46, 3)));
        // php-pcre: in 10.44 any code unit but NUL is a part of a name.
        assert_eq!(parse(b"\\p{L!}"), Err((ERR47, 6)));
        assert_eq!(parse(b"\\p{L{}"), Err((ERR47, 6)));
        assert_eq!(parse(b"\\p{}"), Err((ERR47, 4)));
        assert_eq!(parse(b"\\p{^}"), Err((ERR47, 5)));
    }

    #[test]
    fn name_of_a_property_has_a_greatest_length() {
        // 48 characters that count are looked up, 49 are too many.
        let name = |length: usize| [&b"\\p{"[..], &vec![b'a'; length], b"}"].concat();
        assert_eq!(parse(&name(48)), Err((ERR47, 52)));
        assert_eq!(parse(&name(49)), Err((ERR46, 52)));
        // Characters that do not count are free.
        let spaced = [&b"\\p{"[..], &[b' '; 100], b"Lu}"].concat();
        assert_eq!(parse(&spaced), Ok(property(ESC_p, PT_PC, UCP_LU)));
    }

    #[test]
    fn other_characters_make_an_unknown_property() {
        // php-pcre: 10.44 reads the name by code units, in UTF mode too.
        let pattern = b"\\p{L\xc3\xa9}";
        assert_eq!(parse(pattern), Err((ERR47, 7)));
        assert_eq!(parse_with(pattern, PCRE2_UTF, 0), Err((ERR47, 7)));
    }

    #[test]
    fn bad_property_can_be_taken_as_a_literal() {
        let literal = PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL;
        assert_eq!(parse_with(b"\\p{Zz}", 0, literal), Ok(chars(b"p{Zz}")));
        assert_eq!(parse_with(b"\\P", 0, literal), Ok(chars(b"P")));
    }

    #[test]
    fn property_in_a_class() {
        use super::super::meta::{META_CLASS, META_CLASS_END, META_CLASS_NOT};
        assert_eq!(
            parse(b"[\\p{Lu}a]"),
            Ok(vec![
                META_CLASS,
                esc(ESC_p),
                data(PT_PC, UCP_LU),
                A,
                META_CLASS_END
            ])
        );
        assert_eq!(
            parse(b"[^\\P{^Nd}]"),
            Ok(vec![
                META_CLASS_NOT,
                esc(ESC_p),
                data(PT_PC, UCP_ND),
                META_CLASS_END
            ])
        );
        assert_eq!(parse(b"[\\p{Zz}]"), Err((ERR47, 7)));
        assert_eq!(parse(b"[\\p]"), Err((ERR46, 4)));
        // In a class a bad property is an error with any option.
        assert_eq!(
            parse_with(b"[\\p{Zz}]", 0, PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL),
            Err((ERR47, 7))
        );
    }

    #[test]
    fn case_of_a_letter_counts_in_a_caseless_class() {
        // php-pcre: 10.44 keeps the property; 10.45 made it \p{L&}.
        use super::super::meta::{META_CLASS, META_CLASS_END};
        for (name, value) in [(&b"Lu"[..], UCP_LU), (b"Ll", UCP_LL), (b"Lt", UCP_LT)] {
            let pattern = [b"[\\p{", name, b"}]"].concat();
            assert_eq!(
                parse_with(&pattern, PCRE2_CASELESS, 0),
                Ok(vec![
                    META_CLASS,
                    esc(ESC_p),
                    data(PT_PC, value),
                    META_CLASS_END
                ]),
                "{name:?}"
            );
        }
        assert_eq!(
            parse(b"(?i)[\\P{Lu}]").map(|parsed| parsed[4..6].to_vec()),
            Ok(property(ESC_P, PT_PC, UCP_LU))
        );
        // Outside a class the property stays, and so do other properties.
        assert_eq!(
            parse_with(b"\\p{Lu}", PCRE2_CASELESS, 0),
            Ok(property(ESC_p, PT_PC, UCP_LU))
        );
        assert_eq!(
            parse_with(b"[\\p{Lm}]", PCRE2_CASELESS, 0).map(|parsed| parsed[2]),
            Ok(data(PT_PC, UCP_LM))
        );
    }

    #[test]
    fn class_escapes_stand_for_properties_with_ucp() {
        for (pattern, expected) in [
            (&b"\\d"[..], property(ESC_p, PT_PC, UCP_ND)),
            (b"\\D", property(ESC_P, PT_PC, UCP_ND)),
            (b"\\s", property(ESC_p, PT_SPACE, 0)),
            (b"\\S", property(ESC_P, PT_SPACE, 0)),
            (b"\\w", property(ESC_p, PT_WORD, 0)),
            (b"\\W", property(ESC_P, PT_WORD, 0)),
        ] {
            assert_eq!(
                parse_with(pattern, PCRE2_UCP, 0),
                Ok(expected),
                "{pattern:?}"
            );
        }
        // An option keeps an escape to ASCII.
        assert_eq!(
            parse_with(b"\\w\\d", PCRE2_UCP, PCRE2_EXTRA_ASCII_BSW),
            Ok(vec![esc(ESC_w), esc(ESC_p), data(PT_PC, UCP_ND)])
        );
        assert_eq!(
            parse_with(b"\\W", PCRE2_UCP, PCRE2_EXTRA_ASCII_BSW),
            Ok(vec![esc(ESC_W)])
        );
        // The same in a class, and with a quantifier.
        use super::super::meta::{META_CLASS, META_CLASS_END, META_QUERY};
        assert_eq!(
            parse_with(b"[\\d\\W]", PCRE2_UCP, 0),
            Ok(vec![
                META_CLASS,
                esc(ESC_p),
                data(PT_PC, UCP_ND),
                esc(ESC_P),
                data(PT_WORD, 0),
                META_CLASS_END
            ])
        );
        assert_eq!(
            parse_with(b"\\s?", PCRE2_UCP, 0),
            Ok(vec![esc(ESC_p), data(PT_SPACE, 0), META_QUERY])
        );
    }

    #[test]
    fn posix_classes_stand_for_properties_with_ucp() {
        use super::super::meta::{META_CLASS, META_CLASS_END, META_POSIX, META_POSIX_NEG};
        let class = |name: &[u8], xoptions: u32| {
            let pattern = [b"[[:", name, b":]]"].concat();
            parse_with(&pattern, PCRE2_UCP, xoptions).map(|parsed| {
                assert_eq!(parsed[0], META_CLASS);
                assert_eq!(parsed.last(), Some(&META_CLASS_END));
                parsed[1..parsed.len() - 1].to_vec()
            })
        };
        for (name, expected) in [
            (&b"alpha"[..], property(ESC_p, PT_GC, UCP_L)),
            (b"lower", property(ESC_p, PT_PC, UCP_LL)),
            (b"upper", property(ESC_p, PT_PC, UCP_LU)),
            (b"alnum", property(ESC_p, PT_ALNUM, 0)),
            (b"ascii", vec![META_POSIX, 4]),
            (b"blank", vec![esc(ESC_h)]),
            (b"cntrl", property(ESC_p, PT_PC, UCP_CC)),
            (b"digit", property(ESC_p, PT_PC, UCP_ND)),
            (b"graph", property(ESC_p, PT_PXGRAPH, 0)),
            (b"print", property(ESC_p, PT_PXPRINT, 0)),
            (b"punct", property(ESC_p, PT_PXPUNCT, 0)),
            (b"space", property(ESC_p, PT_PXSPACE, 0)),
            (b"word", property(ESC_p, PT_WORD, 0)),
            (b"xdigit", property(ESC_p, PT_PXXDIGIT, 0)),
            (b"^alpha", property(ESC_P, PT_GC, UCP_L)),
            (b"^ascii", vec![META_POSIX_NEG, 4]),
            (b"^blank", vec![esc(ESC_H)]),
        ] {
            assert_eq!(class(name, 0), Ok(expected), "{name:?}");
        }
        // Options keep the classes, or the two classes of digits, to ASCII.
        assert_eq!(
            class(b"alpha", PCRE2_EXTRA_ASCII_POSIX),
            Ok(vec![META_POSIX, 0])
        );
        assert_eq!(
            class(b"digit", PCRE2_EXTRA_ASCII_DIGIT),
            Ok(vec![META_POSIX, 7])
        );
        assert_eq!(
            class(b"xdigit", PCRE2_EXTRA_ASCII_DIGIT),
            Ok(vec![META_POSIX, 13])
        );
        assert_eq!(
            class(b"alpha", PCRE2_EXTRA_ASCII_DIGIT),
            Ok(property(ESC_p, PT_GC, UCP_L))
        );
    }

    #[test]
    fn word_boundaries_of_another_library_use_the_word_property_with_ucp() {
        use super::super::escape::ESC_b;
        use super::super::meta::{META_LOOKAHEAD, META_LOOKBEHIND};
        assert_eq!(
            parse_with(b"[[:<:]]", PCRE2_UCP, 0),
            Ok(vec![
                esc(ESC_b),
                META_LOOKAHEAD,
                esc(ESC_p),
                data(PT_WORD, 0),
                KET
            ])
        );
        assert_eq!(
            parse_with(b"[[:>:]]", PCRE2_UCP, 0),
            Ok(vec![
                esc(ESC_b),
                META_LOOKBEHIND,
                0,
                0,
                esc(ESC_p),
                data(PT_WORD, 0),
                KET
            ])
        );
    }

    #[test]
    fn name_of_a_group_in_utf_mode_has_letters_and_digits_of_unicode() {
        use super::super::meta::META_CAPTURE;
        let utf = |pattern: &[u8]| parse_with(pattern, PCRE2_UTF, 0);
        // A Cyrillic name with a digit of another script and an underscore.
        let pattern = "(?<\u{438}\u{43c}\u{44f}_\u{663}>a)".as_bytes();
        assert_eq!(utf(pattern), Ok(vec![META_CAPTURE | 1, A, KET]));
        // A name ends at the first character that is no letter or digit.
        assert_eq!(utf("(?<a\u{2014}b>c)".as_bytes()), Err((ERR42, 4)));
        // A digit of any script cannot start a name.
        assert_eq!(utf("(?<\u{663}a>b)".as_bytes()), Err((ERR44, 3)));
        assert_eq!(utf(b"(?<1a>b)"), Err((ERR44, 3)));
        assert_eq!(utf(b"(?<>b)"), Err((ERR62, 3)));
        assert_eq!(utf(b"(?<"), Err((ERR62, 3)));
        // Without UTF the bytes of such a name are no word characters.
        assert_eq!(parse("(?<\u{438}>a)".as_bytes()), Err((ERR62, 3)));
        // The names of verbs and assertions stay in ASCII.
        assert_eq!(utf(b"(*pla:a)").map(|parsed| parsed.len()), Ok(3));
    }

    #[test]
    fn length_of_a_name_in_utf_mode_counts_code_units() {
        // 64 letters of two bytes are 128 code units, which is the limit.
        let name = |letters: usize| {
            ["(?<", &"\u{438}".repeat(letters), ">a)"]
                .concat()
                .into_bytes()
        };
        assert!(parse_with(&name(64), PCRE2_UTF, 0).is_ok());
        assert_eq!(parse_with(&name(65), PCRE2_UTF, 0), Err((ERR48, 133)));
    }
}
