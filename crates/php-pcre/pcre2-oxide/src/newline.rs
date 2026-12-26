//! Recognition of newlines. After pcre2_newline.c and the `IS_NEWLINE` macro
//! of pcre2_internal.h.

use crate::code_unit::CodeUnit;
use crate::consts::{
    PCRE2_NEWLINE_ANY, PCRE2_NEWLINE_ANYCRLF, PCRE2_NEWLINE_CR, PCRE2_NEWLINE_CRLF,
    PCRE2_NEWLINE_LF, PCRE2_NEWLINE_NUL,
};

/// A newline is a fixed string of one or two code units.
pub(crate) const NLTYPE_FIXED: u32 = 0;
/// A newline is any Unicode line ending.
pub(crate) const NLTYPE_ANY: u32 = 1;
/// A newline is CR, LF or CRLF.
pub(crate) const NLTYPE_ANYCRLF: u32 = 2;

/// The newline convention in the form that the matching code tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Newline {
    /// One of the `NLTYPE_` values.
    pub nltype: u32,
    /// The length of a fixed newline.
    pub nllen: usize,
    /// The code units of a fixed newline.
    pub nl: [u8; 2],
}

impl Newline {
    /// Whether CRLF is a newline, over which the start of a match steps as
    /// one, `pcre2_match()`.
    #[inline(always)]
    pub(crate) fn may_be_crlf(&self) -> bool {
        self.nltype == NLTYPE_ANY || self.nltype == NLTYPE_ANYCRLF || self.nllen == 2
    }

    /// The form of a newline convention, one of the `PCRE2_NEWLINE_`
    /// values, or `None` for another value. The setup at the start of
    /// `pcre2_compile()`, `pcre2_match()` and `pcre2_dfa_match()`.
    #[inline]
    pub(crate) fn from_convention(convention: u32) -> Option<Newline> {
        const fn fixed(nllen: usize, nl: [u8; 2]) -> Newline {
            Newline {
                nltype: NLTYPE_FIXED,
                nllen,
                nl,
            }
        }
        // A newline of the other kinds has its length found at each one.
        const fn varying(nltype: u32) -> Newline {
            Newline {
                nltype,
                nllen: 0,
                nl: [0, 0],
            }
        }
        // The forms by their convention less one. Every match takes its
        // form at its start, which a table makes a few loads.
        const FORMS: [Newline; 6] = {
            let mut forms = [varying(NLTYPE_ANY); 6];
            forms[PCRE2_NEWLINE_CR as usize - 1] = fixed(1, [b'\r', 0]);
            forms[PCRE2_NEWLINE_LF as usize - 1] = fixed(1, [b'\n', 0]);
            forms[PCRE2_NEWLINE_NUL as usize - 1] = fixed(1, [0, 0]);
            forms[PCRE2_NEWLINE_CRLF as usize - 1] = fixed(2, *b"\r\n");
            forms[PCRE2_NEWLINE_ANY as usize - 1] = varying(NLTYPE_ANY);
            forms[PCRE2_NEWLINE_ANYCRLF as usize - 1] = varying(NLTYPE_ANYCRLF);
            forms
        };
        FORMS.get((convention as usize).wrapping_sub(1)).copied()
    }

    /// Tests for a newline at a position. Returns its length in code
    /// units. `IS_NEWLINE` of the original.
    #[inline]
    pub(crate) fn at<U: CodeUnit>(&self, text: &[U], ptr: usize, utf: bool) -> Option<usize> {
        if self.nltype != NLTYPE_FIXED {
            // Most code units start no newline of either kind, which saves
            // the full test.
            let unit = text.get(ptr)?.to_u32();
            if unit > 0x0d && unit < 0x85 {
                return None;
            }
            return is_newline(text, ptr, self.nltype, utf);
        }
        let is = |at: usize, unit: u8| text[at].to_u32() == u32::from(unit);
        let found = ptr + self.nllen <= text.len()
            && is(ptr, self.nl[0])
            && (self.nllen == 1 || is(ptr + 1, self.nl[1]));
        found.then_some(self.nllen)
    }

    /// Tests for a newline that ends before a position. Returns its length
    /// in code units. `WAS_NEWLINE` of the original, which looks back as far
    /// as the start of the subject, `PSSTART`.
    // php-pcre: not only as far as `check_subject`, the start of the part
    // checked for valid UTF. C reads back to the subject start, so `(?m)^`
    // after a newline of the types ANY and ANYCRLF matched at an offset
    // past it in UTF mode only in C. The reading is safe on any bytes.
    pub(crate) fn before<U: CodeUnit>(&self, text: &[U], ptr: usize, utf: bool) -> Option<usize> {
        if self.nltype != NLTYPE_FIXED {
            return was_newline(text, ptr, self.nltype, 0, utf);
        }
        let is = |at: usize, unit: u8| text[at].to_u32() == u32::from(unit);
        let found = ptr >= self.nllen
            && ptr <= text.len()
            && is(ptr - self.nllen, self.nl[0])
            && (self.nllen == 1 || is(ptr - self.nllen + 1, self.nl[1]));
        found.then_some(self.nllen)
    }
}

/// The lengths of NEL and of LS and PS. In 8 bits they have two and three
/// code units in UTF mode. In 16 and 32 bits every one of them has one.
fn unicode_newline_lengths<U: CodeUnit>(utf: bool) -> (usize, usize) {
    if U::WIDTH == 8 {
        (if utf { 2 } else { 1 }, 3)
    } else {
        (1, 1)
    }
}

/// Tests for a newline of the types `NLTYPE_ANY` and `NLTYPE_ANYCRLF` at a
/// position. Returns its length in code units. `PRIV(is_newline)`.
pub(crate) fn is_newline<U: CodeUnit>(
    text: &[U],
    ptr: usize,
    nltype: u32,
    utf: bool,
) -> Option<usize> {
    if ptr >= text.len() {
        return None;
    }
    let mut after = ptr;
    let c = U::get_char_inc(text, &mut after, utf);
    let crlf = if text.get(ptr + 1).map(|unit| unit.to_u32()) == Some(0x0a) {
        2
    } else {
        1
    };
    let (nel, lsps) = unicode_newline_lengths::<U>(utf);

    if nltype == NLTYPE_ANYCRLF {
        return match c {
            0x0a => Some(1),
            0x0d => Some(crlf),
            _ => None,
        };
    }

    match c {
        0x0a..=0x0c => Some(1),
        0x0d => Some(crlf),
        0x85 => Some(nel),
        0x2028 | 0x2029 => Some(lsps),
        _ => None,
    }
}

/// Tests for a newline of the types `NLTYPE_ANY` and `NLTYPE_ANYCRLF` that
/// ends before a position. Returns its length in code units. Nothing before
/// `start`, the start of the subject, is read. `PRIV(was_newline)`.
pub(crate) fn was_newline<U: CodeUnit>(
    text: &[U],
    ptr: usize,
    nltype: u32,
    start: usize,
    utf: bool,
) -> Option<usize> {
    if ptr <= start {
        return None;
    }
    let mut before = ptr - 1;
    if utf {
        before = U::back_char(text, before);
    }
    let mut after = before;
    let c = U::get_char_inc(text, &mut after, utf);
    let crlf = if before > start && text[before - 1].to_u32() == 0x0d {
        2
    } else {
        1
    };
    let (nel, lsps) = unicode_newline_lengths::<U>(utf);

    if nltype == NLTYPE_ANYCRLF {
        return match c {
            0x0a => Some(crlf),
            0x0d => Some(1),
            _ => None,
        };
    }

    match c {
        0x0a => Some(crlf),
        0x0b..=0x0d => Some(1),
        0x85 => Some(nel),
        0x2028 | 0x2029 => Some(lsps),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newline_before_a_position_has_its_length() {
        assert_eq!(was_newline(b"a\r\nb", 3, NLTYPE_ANYCRLF, 0, false), Some(2));
        assert_eq!(was_newline(b"a\r\nb", 2, NLTYPE_ANYCRLF, 0, false), Some(1));
        assert_eq!(was_newline(b"\nb", 1, NLTYPE_ANY, 0, false), Some(1));
        assert_eq!(was_newline(b"a\x0cb", 2, NLTYPE_ANYCRLF, 0, false), None);
        assert_eq!(was_newline(b"a\x0cb", 2, NLTYPE_ANY, 0, false), Some(1));
        assert_eq!(
            was_newline(b"a\xe2\x80\xa8", 4, NLTYPE_ANY, 0, true),
            Some(3)
        );
        assert_eq!(was_newline(b"a\xc2\x85", 3, NLTYPE_ANY, 0, true), Some(2));
        assert_eq!(was_newline(b"a\x85", 2, NLTYPE_ANY, 0, false), Some(1));
        assert_eq!(was_newline(b"ab", 0, NLTYPE_ANY, 0, false), None);
    }

    #[test]
    fn newline_before_the_start_does_not_count() {
        assert_eq!(was_newline(b"a\r\nb", 3, NLTYPE_ANY, 3, true), None);
        assert_eq!(was_newline(b"a\r\nb", 3, NLTYPE_ANY, 2, true), Some(1));
        assert_eq!(was_newline(b"\x80\nb", 1, NLTYPE_ANY, 1, true), None);
        // Both kinds of newline are looked for back to the subject start.
        let newline = Newline::from_convention(PCRE2_NEWLINE_CRLF).unwrap();
        assert_eq!(newline.before(b"a\r\nb", 3, true), Some(2));
        let newline = Newline::from_convention(PCRE2_NEWLINE_ANYCRLF).unwrap();
        assert_eq!(newline.before(b"a\r\nb", 3, true), Some(2));
        assert_eq!(newline.before("ab\ncé".as_bytes(), 3, true), Some(1));
    }

    #[test]
    fn every_convention_has_its_form() {
        let form = |convention| {
            let newline = Newline::from_convention(convention).unwrap();
            (newline.nltype, newline.nllen, newline.nl)
        };
        assert_eq!(form(PCRE2_NEWLINE_CR), (NLTYPE_FIXED, 1, [b'\r', 0]));
        assert_eq!(form(PCRE2_NEWLINE_LF), (NLTYPE_FIXED, 1, [b'\n', 0]));
        assert_eq!(form(PCRE2_NEWLINE_CRLF), (NLTYPE_FIXED, 2, *b"\r\n"));
        assert_eq!(form(PCRE2_NEWLINE_ANY), (NLTYPE_ANY, 0, [0, 0]));
        assert_eq!(form(PCRE2_NEWLINE_ANYCRLF), (NLTYPE_ANYCRLF, 0, [0, 0]));
        assert_eq!(form(PCRE2_NEWLINE_NUL), (NLTYPE_FIXED, 1, [0, 0]));
        for convention in [0, 7, 8, u32::from(u16::MAX), u32::MAX] {
            assert_eq!(Newline::from_convention(convention), None);
        }
    }

    #[test]
    fn fixed_newline_is_one_or_two_code_units() {
        let lf = Newline {
            nltype: NLTYPE_FIXED,
            nllen: 1,
            nl: [b'\n', 0],
        };
        assert_eq!(lf.at(b"a\nb", 1, false), Some(1));
        assert_eq!(lf.at(b"a\nb", 0, false), None);
        assert_eq!(lf.at(b"a\n", 2, false), None);
        assert_eq!(lf.at(b"a\n", 1, false), Some(1));

        let crlf = Newline {
            nltype: NLTYPE_FIXED,
            nllen: 2,
            nl: *b"\r\n",
        };
        assert_eq!(crlf.at(b"a\r\nb", 1, false), Some(2));
        assert_eq!(crlf.at(b"a\rb", 1, false), None);
        assert_eq!(crlf.at(b"a\r\n", 1, false), Some(2));
        assert_eq!(crlf.at(b"a\r", 1, false), None);
        assert_eq!(crlf.at(b"a\n", 1, false), None);
    }

    #[test]
    fn anycrlf_takes_cr_lf_and_the_pair() {
        let newline = |text: &[u8]| is_newline(text, 0, NLTYPE_ANYCRLF, false);
        assert_eq!(newline(b"\n"), Some(1));
        assert_eq!(newline(b"\r"), Some(1));
        assert_eq!(newline(b"\r\n"), Some(2));
        assert_eq!(newline(b"\rx"), Some(1));
        assert_eq!(newline(b"\x0b"), None);
        assert_eq!(newline(b"\x85"), None);
        assert_eq!(newline(b""), None);
    }

    #[test]
    fn any_takes_the_unicode_line_endings() {
        let newline = |text: &[u8], utf| is_newline(text, 0, NLTYPE_ANY, utf);
        for utf in [false, true] {
            assert_eq!(newline(b"\n", utf), Some(1));
            assert_eq!(newline(b"\x0b", utf), Some(1));
            assert_eq!(newline(b"\x0c", utf), Some(1));
            assert_eq!(newline(b"\r\n", utf), Some(2));
            assert_eq!(newline(b"\r", utf), Some(1));
            assert_eq!(newline(b"a", utf), None);
        }
        // NEL is one byte without UTF and two bytes with it.
        assert_eq!(newline(b"\x85", false), Some(1));
        assert_eq!(newline(b"\x85", true), Some(2));
        assert_eq!(newline(b"\xc2\x85", true), Some(2));
        assert_eq!(newline(b"\xc2\x85", false), None);
        // LS and PS exist in UTF mode only.
        assert_eq!(newline(b"\xe2\x80\xa8", true), Some(3));
        assert_eq!(newline(b"\xe2\x80\xa9", true), Some(3));
        assert_eq!(newline(b"\xe2\x80\xaa", true), None);
        assert_eq!(newline(b"\xe2\x80\xa8", false), None);
        assert_eq!(newline(b"\xe2\x80", true), None);
        // In a string that is no valid UTF-8 the character is decoded as
        // it stands, like in the original.
        assert_eq!(newline(b"\xc0\x0a", true), Some(1));
        assert_eq!(newline(b"\xc2\xc5", true), Some(2));

        let any = Newline {
            nltype: NLTYPE_ANY,
            nllen: 0,
            nl: [0, 0],
        };
        assert_eq!(any.at(b"a\r\n", 1, false), Some(2));
        assert_eq!(any.at(b"a", 1, false), None);
    }
}
