//! Matching of an extended grapheme sequence, after pcre2_extuni.c. Both
//! matchers use it for `\X`.

use crate::code_unit::{back_char, get_char_len, CodeUnit};
use crate::ucd::{
    ucd_graphbreak, UCP_GBTABLE, UCP_GB_EXTEND, UCP_GB_EXTENDED_PICTOGRAPHIC,
    UCP_GB_REGIONAL_INDICATOR, UCP_GB_ZWJ,
};

/// An extended grapheme sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cluster {
    /// The position after the sequence.
    pub end: usize,
    /// The characters that follow the first one.
    pub count: usize,
    /// The code units before the sequence that were read to count regional
    /// indicators.
    pub looked_back: usize,
}

/// Finds the end of the extended grapheme sequence that starts with the
/// character `c`. The position `eptr` is the one after `c`, the subject
/// ends where its slice ends, and `start_subject` is as far back as
/// Regional Indicators are counted: the start of the subject, as in the
/// original.
// php-pcre: the matchers passed the start of the part checked for valid
// UTF, so `\X` at an offset paired an indicator with the next one where
// C, which counts the indicators before it from the subject start, did not.
pub fn extuni<U: CodeUnit>(
    c: u32,
    subject: &[U],
    mut eptr: usize,
    start_subject: usize,
    utf: bool,
) -> Cluster {
    let mut was_ep_zwj = false;
    let mut lgb = ucd_graphbreak(c);
    let mut xcount = 0;
    let mut looked_back = 0;

    while eptr < subject.len() {
        let (c, len) = get_char_len(subject, eptr, utf);
        let rgb = ucd_graphbreak(c);
        if UCP_GBTABLE[usize::from(lgb)] & (1 << rgb) == 0 {
            break;
        }

        // ZWJ followed by Extended Pictographic is allowed only if the ZWJ
        // was preceded by Extended Pictographic.
        if lgb == UCP_GB_ZWJ && rgb == UCP_GB_EXTENDED_PICTOGRAPHIC && !was_ep_zwj {
            break;
        }

        // Not breaking between Regional Indicators is allowed only if there
        // are an even number of preceding RIs.
        if lgb == UCP_GB_REGIONAL_INDICATOR && rgb == UCP_GB_REGIONAL_INDICATOR {
            let mut ricount = 0;
            let mut bptr = eptr.saturating_sub(1);
            if utf {
                bptr = back_char(subject, bptr);
            }
            // bptr is at the left-hand character.
            while bptr > start_subject {
                bptr -= 1;
                if utf {
                    bptr = back_char(subject, bptr);
                }
                let (previous, _) = get_char_len(subject, bptr, utf);
                if ucd_graphbreak(previous) != UCP_GB_REGIONAL_INDICATOR {
                    break;
                }
                ricount += 1;
            }
            looked_back += eptr - bptr;
            if ricount & 1 != 0 {
                break; // Grapheme break required
            }
        }

        // Set a flag when ZWJ follows Extended Pictographic, with optional
        // Extend in between, see the next statement.
        was_ep_zwj = lgb == UCP_GB_EXTENDED_PICTOGRAPHIC && rgb == UCP_GB_ZWJ;

        // If Extend follows Extended_Pictographic, do not update lgb. This
        // allows any number of them before a following ZWJ.
        if rgb != UCP_GB_EXTEND || lgb != UCP_GB_EXTENDED_PICTOGRAPHIC {
            lgb = rgb;
        }

        eptr += len;
        xcount += 1;
    }

    Cluster {
        end: eptr,
        count: xcount,
        looked_back,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utf::get_char_inc;

    /// The byte length of the first grapheme sequence of a text in UTF
    /// mode and the number of characters in it.
    fn first(text: &str) -> (usize, usize) {
        first_from(text, 0)
    }

    /// The same for the sequence that starts at an offset. The text before
    /// the offset is valid and can be looked at.
    fn first_from(text: &str, start: usize) -> (usize, usize) {
        let subject = text.as_bytes();
        let mut eptr = start;
        let c = get_char_inc(subject, &mut eptr, true);
        let cluster = extuni(c, subject, eptr, 0, true);
        (cluster.end - start, cluster.count + 1)
    }

    #[test]
    fn plain_characters_are_sequences_of_their_own() {
        assert_eq!(first("ab"), (1, 1));
        assert_eq!(first("a"), (1, 1));
        assert_eq!(first("éa"), (2, 1));
        assert_eq!(first("😀a"), (4, 1));
        assert_eq!(first(" a"), (1, 1));
    }

    #[test]
    fn line_ends_and_controls() {
        assert_eq!(first("\r\na"), (2, 2));
        assert_eq!(first("\n\r"), (1, 1));
        assert_eq!(first("\r\r\n"), (1, 1));
        // A control takes no mark, and nothing joins a control.
        assert_eq!(first("\r\u{301}"), (1, 1));
        assert_eq!(first("\u{1}\u{301}"), (1, 1));
        assert_eq!(first("a\u{1}"), (1, 1));
        assert_eq!(first("\u{600}\n"), (2, 1));
    }

    #[test]
    fn marks_and_joiners_extend_a_sequence() {
        assert_eq!(first("e\u{301}x"), (3, 2));
        assert_eq!(first("e\u{301}\u{302}\u{303}x"), (7, 4));
        // A spacing mark and a zero width joiner.
        assert_eq!(first("\u{915}\u{93e}x"), (6, 2));
        assert_eq!(first("a\u{200d}b"), (4, 2));
        // A prepended character joins what follows it.
        assert_eq!(first("\u{600}a\u{301}b"), (5, 3));
        assert_eq!(first("\u{600}\u{600}ab"), (5, 3));
    }

    #[test]
    fn hangul_syllables() {
        // L V T
        assert_eq!(first("\u{1100}\u{1161}\u{11a8}a"), (9, 3));
        // L L V
        assert_eq!(first("\u{1100}\u{1100}\u{1161}"), (9, 3));
        // LV T and LVT T
        assert_eq!(first("\u{ac00}\u{11a8}\u{11a8}"), (9, 3));
        assert_eq!(first("\u{ac01}\u{11a8}"), (6, 2));
        // LVT V, T L and V L break.
        assert_eq!(first("\u{ac01}\u{1161}"), (3, 1));
        assert_eq!(first("\u{11a8}\u{1100}"), (3, 1));
        assert_eq!(first("\u{1161}\u{1100}"), (3, 1));
        // LV V
        assert_eq!(first("\u{ac00}\u{1161}"), (6, 2));
    }

    #[test]
    fn emoji_join_through_a_joiner_after_a_pictograph() {
        // Woman, joiner, laptop.
        assert_eq!(first("\u{1f469}\u{200d}\u{1f4bb}a"), (11, 3));
        // A modifier is an Extend character and may stand before the
        // joiner.
        assert_eq!(first("\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}a"), (15, 4));
        assert_eq!(
            first("\u{1f469}\u{1f3fd}\u{fe0f}\u{200d}\u{1f4bb}\u{200d}\u{1f469}a"),
            (25, 7)
        );
        // Without a pictograph before the joiner the next one starts a new
        // sequence.
        assert_eq!(first("a\u{200d}\u{1f4bb}"), (4, 2));
        assert_eq!(first("\u{200d}\u{1f4bb}"), (3, 1));
        // A mark that is no Extend between the pictograph and the joiner
        // ends the special rule.
        assert_eq!(first("\u{1f469}\u{93e}\u{200d}\u{1f4bb}"), (10, 3));
        // Two pictographs without a joiner.
        assert_eq!(first("\u{1f469}\u{1f4bb}"), (4, 1));
    }

    #[test]
    fn regional_indicators_join_in_pairs() {
        let flags = "\u{1f1e6}\u{1f1e7}\u{1f1e8}\u{1f1e9}\u{1f1ea}";
        assert_eq!(first(flags), (8, 2));
        assert_eq!(first_from(flags, 8), (8, 2));
        assert_eq!(first_from(flags, 16), (4, 1));
        // A sequence that starts at the second indicator of a pair has an
        // odd number of them before it, and does not join the third.
        assert_eq!(first_from(flags, 4), (4, 1));
        assert_eq!(first_from(flags, 12), (4, 1));
        // The table of the original joins an indicator to nothing but an
        // indicator, so a mark after it starts a new sequence.
        assert_eq!(first("\u{1f1e6}\u{301}\u{1f1e7}"), (4, 1));
        assert_eq!(first("a\u{1f1e6}\u{1f1e7}"), (1, 1));
        assert_eq!(first_from("a\u{1f1e6}\u{1f1e7}\u{1f1e8}", 1), (8, 2));
    }

    #[test]
    fn indicators_before_the_start_are_not_counted() {
        let flags = "\u{1f1e6}\u{1f1e7}\u{1f1e8}".as_bytes();
        let sequence = |start: usize, start_subject: usize| {
            let mut eptr = start;
            let c = get_char_inc(flags, &mut eptr, true);
            extuni(c, flags, eptr, start_subject, true).end - start
        };
        assert_eq!(sequence(4, 0), 4);
        // The first indicator is before the start, so the second one
        // starts a pair.
        assert_eq!(sequence(4, 4), 8);
        assert_eq!(sequence(4, 5), 8);
    }

    #[test]
    fn bytes_are_characters_without_utf_mode() {
        let sequence = |subject: &[u8]| {
            let cluster = extuni(u32::from(subject[0]), subject, 1, 0, false);
            (cluster.end, cluster.count)
        };
        assert_eq!(sequence(b"\r\na"), (2, 1));
        assert_eq!(sequence(b"ab"), (1, 0));
        // The bytes of a mark in UTF-8 are no mark here.
        assert_eq!(sequence(b"e\xcc\x81"), (1, 0));
        // U+00AD is a format character with the property Control.
        assert_eq!(sequence(b"a\xad"), (1, 0));
        assert_eq!(sequence(b"a"), (1, 0));
    }

    #[test]
    fn broken_strings_stay_inside_the_subject() {
        // The string was not checked. A character that is cut off, a lone
        // additional byte and a value above the last code point.
        for subject in [
            &b"a\xcc"[..],
            b"a\xf0\x9f",
            b"\xf0\x9f\x87\xa6\xf0\x9f\x87",
            b"a\x80\x80",
            b"a\xfd\xbf\xbf\xbf\xbf\xbf",
            b"\x80\xf0\x9f\x87\xa6\xf0\x9f\x87\xa7",
        ] {
            for start in 0..subject.len() {
                let mut eptr = start;
                let c = get_char_inc(subject, &mut eptr, true);
                for start_subject in 0..=start {
                    let end = extuni(c, subject, eptr, start_subject, true).end;
                    assert!(end >= eptr && end <= subject.len());
                }
            }
        }
        let cluster = |c, subject| {
            let cluster = extuni::<u8>(c, subject, 0, 0, true);
            (cluster.end, cluster.count)
        };
        assert_eq!(cluster(0x61, b""), (0, 0));
        assert_eq!(cluster(u32::MAX, b"\xcc\x81"), (2, 1));
    }

    #[test]
    fn clusters_that_the_review_found_untested() {
        // The values come from the library of the original, as the length
        // in bytes and in characters.
        assert_eq!(first_from("\u{1f1e6}\u{600}\u{1f1e7}", 4), (6, 2));
        assert_eq!(first("\u{1f469}\u{200d}\u{200d}\u{1f469}"), (10, 3));
        assert_eq!(first("\u{600}\u{301}\u{600}"), (4, 2));
        // A cluster that ends with a character of one byte at the end.
        assert_eq!(first("\r\n"), (2, 2));
    }
}
