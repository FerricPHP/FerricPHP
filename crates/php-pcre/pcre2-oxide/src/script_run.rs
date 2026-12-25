//! The check of a script run, after pcre2_script_run.c.

use crate::code_unit::{get_char_inc, CodeUnit};
use crate::ucd::{
    get_ucd, mapbit, UCD_DIGIT_SETS, UCD_SCRIPT_SETS, UCP_BOPOMOFO, UCP_COMMON, UCP_HAN,
    UCP_HANGUL, UCP_HIRAGANA, UCP_INHERITED, UCP_KATAKANA, UCP_ND, UCP_SCRIPT_COUNT, UCP_UNKNOWN,
};

/// The states of the check.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Required {
    /// The requirement is unknown so far.
    Unset,
    /// The bitmap has the acceptable scripts.
    Map,
    /// There were Han characters alone.
    HanPending,
    /// Han, Hiragana or Katakana is expected.
    HanHiraKata,
    /// Han or Bopomofo is expected.
    HanBopomofo,
    /// Han or Hangul is expected.
    HanHangul,
}

/// The number of words in a bitmap of `UCD_SCRIPT_SETS`, which has a bit
/// for every script that is in a script extension list.
const UCD_MAPSIZE: usize = UCP_UNKNOWN as usize / 32 + 1;

/// The number of words in a bitmap with a bit for every script.
const FULL_MAPSIZE: usize = UCP_SCRIPT_COUNT / 32 + 1;

/// The state that one of the scripts that go together with Han asks for.
fn state_with_han(script: u8) -> Option<Required> {
    match script {
        UCP_HAN => Some(Required::HanPending),
        UCP_HIRAGANA | UCP_KATAKANA => Some(Required::HanHiraKata),
        UCP_BOPOMOFO => Some(Required::HanBopomofo),
        UCP_HANGUL => Some(Required::HanHangul),
        _ => None,
    }
}

/// The number of the set of decimal digits that a digit belongs to. It is
/// the index in `UCD_DIGIT_SETS` of the '9' of the set. The first value of
/// that table is the number of sets, and the '9' characters follow it in
/// ascending order.
fn digit_set(c: u32) -> usize {
    // The first check picks up the ASCII digits quickly.
    if c <= UCD_DIGIT_SETS[1] {
        return 1;
    }
    let mut bot = 1;
    let mut top = UCD_DIGIT_SETS[0] as usize;
    loop {
        if top <= bot + 1 {
            return top;
        }
        let mid = (top + bot) / 2;
        if c <= UCD_DIGIT_SETS[mid] {
            top = mid;
        } else {
            bot = mid;
        }
    }
}

/// Tells whether a string is a script run. That is a sequence of characters
/// of one script, with special rules for the scripts that are used
/// together and for the decimal digits.
///
/// Han goes together with Hiragana and Katakana for Japanese, with Bopomofo
/// for Taiwanese Mandarin and with Hangul for Korean. When the first
/// significant character is one of those four scripts, the requirement is
/// known at once. After Han the check waits for a character of another
/// script.
///
/// The part of `subject` from `start` to `end` is checked. Like in the
/// original, a character that starts before `end` is read whole, also when
/// it goes on after `end`. That happens after `\C` in UTF mode.
///
/// The check is long and rare, so the loop of the matching engine calls it
/// and stays free of its code.
#[inline(never)]
pub fn script_run<U: CodeUnit>(subject: &[U], start: usize, end: usize, utf: bool) -> bool {
    let mut require_state = Required::Unset;
    let mut require_map = [0u32; FULL_MAPSIZE];
    let mut require_digitset = 0;
    let mut ptr = start;

    // A string of fewer than two characters is a script run.
    if ptr >= end || ptr >= subject.len() {
        return true;
    }
    let mut c = get_char_inc(subject, &mut ptr, utf);
    if ptr >= end {
        return true;
    }

    loop {
        let ucd = get_ucd(c);
        let script = ucd.script;

        // A character of an unknown script is a script run by itself alone.
        if script == UCP_UNKNOWN {
            return false;
        }

        // A character without script extensions whose script is Inherited
        // or Common goes with any script. All the other characters are
        // checked.
        let shared = script == UCP_INHERITED || script == UCP_COMMON;
        if ucd.scriptx() != 0 || !shared {
            // A bitmap with a bit for every script. It has the script
            // extensions of the character and, except for Common and
            // Inherited, the script of the character.
            let mut map = [0u32; FULL_MAPSIZE];
            let extensions = UCD_SCRIPT_SETS.get(ucd.scriptx()..).unwrap_or(&[]);
            for (word, &extension) in map.iter_mut().zip(extensions).take(UCD_MAPSIZE) {
                *word = extension;
            }
            if !shared {
                map[usize::from(script) / 32] |= 1 << (script % 32);
            }
            let has = |script: u8| mapbit(&map, u32::from(script));

            match require_state {
                // The first significant character. It can follow Common or
                // Inherited characters without script extensions.
                Required::Unset => {
                    require_state = state_with_han(script).unwrap_or(Required::Map);
                    if require_state == Required::Map {
                        require_map = map;
                    }
                }

                // The first significant character was Han. The script
                // extension lists with Han, Bopomofo, Hiragana, Katakana
                // and Hangul are of these kinds.
                //
                //   Bopomofo + Han
                //   Han + Hiragana + Katakana
                //   Hiragana + Katakana
                //   Bopomofo + Hangul + Han + Hiragana + Katakana
                //
                // Another Han does nothing.
                Required::HanPending => {
                    if script != UCP_HAN {
                        let found = (
                            has(UCP_BOPOMOFO),
                            has(UCP_HIRAGANA),
                            has(UCP_KATAKANA),
                            has(UCP_HANGUL),
                        );
                        match found {
                            // Not allowed with Han.
                            (false, false, false, false) => return false,
                            (true, false, false, false) => {
                                require_state = Required::HanBopomofo;
                            }
                            (false, true, true, false) => {
                                require_state = Required::HanHiraKata;
                            }
                            // The state stays pending for a character that
                            // goes with all of them. Like in the original,
                            // it stays pending as well for a character of
                            // Hiragana, Katakana or Hangul alone.
                            _ => {}
                        }
                    }
                }

                // One of the scripts that go with Han was seen before.
                Required::HanHiraKata => {
                    if !(has(UCP_HAN) || has(UCP_HIRAGANA) || has(UCP_KATAKANA)) {
                        return false;
                    }
                }
                Required::HanBopomofo => {
                    if !(has(UCP_HAN) || has(UCP_BOPOMOFO)) {
                        return false;
                    }
                }
                Required::HanHangul => {
                    if !(has(UCP_HAN) || has(UCP_HANGUL)) {
                        return false;
                    }
                }

                // The characters before go with a list of scripts.
                Required::Map => {
                    let common = require_map.iter().zip(&map);
                    if !common.clone().any(|(required, word)| required & word != 0) {
                        return false;
                    }
                    // The rest of the string must be in this script, with
                    // the allowance for Han. Otherwise the required scripts
                    // are narrowed to the ones of this character.
                    match state_with_han(script) {
                        Some(state) => require_state = state,
                        None => {
                            for (required, word) in require_map.iter_mut().zip(&map) {
                                *required &= word;
                            }
                        }
                    }
                }
            }
        }

        // The script is acceptable. All the decimal digits of the string
        // must come from one set. Some scripts have more than one set, and
        // sets are not mixed even inside a script. Zero means that no set
        // is required so far.
        if ucd.chartype == UCP_ND {
            let digitset = digit_set(c);
            if require_digitset == 0 {
                require_digitset = digitset;
            } else if digitset != require_digitset {
                return false;
            }
        }

        if ptr >= end || ptr >= subject.len() {
            return true;
        }
        c = get_char_inc(subject, &mut ptr, utf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether a whole string is a script run.
    fn whole(subject: &[u8], utf: bool) -> bool {
        script_run(subject, 0, subject.len(), utf)
    }

    fn run(text: &str) -> bool {
        whole(text.as_bytes(), true)
    }

    #[test]
    fn short_strings_are_script_runs() {
        assert!(run(""));
        assert!(run("a"));
        assert!(run("\u{4e00}"));
        // A character of an unknown script, alone and with another one.
        assert!(run("\u{378}"));
        assert!(!run("\u{378}\u{378}"));
        assert!(!run("a\u{378}"));
        assert!(!run("\u{378}a"));
    }

    #[test]
    fn one_script_with_common_characters() {
        assert!(run("abc"));
        assert!(run("a b-c!"));
        assert!(run(" a"));
        assert!(run("..."));
        assert!(run("αβγ"));
        assert!(run("привет, мир"));
        assert!(!run("aα"));
        assert!(!run("αa"));
        assert!(!run("aа"));
        assert!(!run("a b а"));
        assert!(!run("... a α"));
    }

    #[test]
    fn han_goes_with_its_companions() {
        let han = "\u{4e00}";
        let hiragana = "\u{3042}";
        let katakana = "\u{30a2}";
        let bopomofo = "\u{3105}";
        let hangul = "\u{ac00}";
        let join = |parts: &[&str]| run(&parts.concat());

        assert!(join(&[han, han]));
        assert!(join(&[han, hiragana, katakana, han]));
        assert!(join(&[hiragana, han, katakana]));
        assert!(join(&[katakana, hiragana]));
        assert!(join(&[han, bopomofo, han]));
        assert!(join(&[bopomofo, han]));
        assert!(join(&[han, hangul, han]));
        assert!(join(&[hangul, han]));

        // After Han at the start, a character of Hiragana, Katakana or
        // Hangul alone does not settle the requirement in the original,
        // so another companion of Han can follow it.
        assert!(join(&[han, hiragana, hangul]));
        assert!(join(&[han, hiragana, hiragana, hangul]));
        assert!(join(&[han, katakana, hangul]));
        assert!(join(&[han, hiragana, bopomofo]));
        assert!(join(&[han, hangul, hiragana]));
        assert!(join(&[han, hangul, bopomofo]));
        assert!(!join(&[han, hangul, "a"]));
        assert!(!join(&[han, hiragana, "a"]));
        // Bopomofo after Han settles it.
        assert!(!join(&[han, bopomofo, katakana]));
        assert!(!join(&[hiragana, hangul]));
        assert!(!join(&[bopomofo, hangul]));
        assert!(!join(&[han, "a"]));
        assert!(!join(&["a", han]));
        assert!(!join(&[hiragana, "a"]));
        assert!(!join(&[hangul, "a"]));

        // After a script that is not one of the five, Han starts its own
        // rule only when the scripts so far allow Han.
        assert!(!join(&["α", han, hiragana]));
    }

    #[test]
    fn script_extensions_decide_for_shared_characters() {
        // The prolonged sound mark is Common and is used with Hiragana and
        // Katakana.
        let mark = "\u{30fc}";
        assert!(run(&format!("\u{4e00}{mark}\u{3042}")));
        assert!(!run(&format!("\u{4e00}{mark}\u{ac00}")));
        assert!(!run(&format!("\u{4e00}{mark}{mark}\u{ac00}")));
        assert!(!run(&format!("\u{4e00}{mark}\u{3105}")));
        assert!(run(&format!("{mark}\u{30a2}")));
        assert!(!run(&format!("{mark}a")));
        assert!(!run(&format!("a{mark}")));

        // Vedic tone karshana is Inherited and is used with Bengali,
        // Devanagari, Grantha and Kannada.
        let tone = "\u{1cd0}";
        assert!(run(&format!("\u{915}{tone}")));
        assert!(run(&format!("{tone}\u{915}")));
        assert!(run(&format!("\u{995}{tone}\u{995}")));
        assert!(!run(&format!("a{tone}")));
        assert!(!run(&format!("{tone}a")));
        // The tone narrows nothing that Devanagari did not narrow before.
        assert!(!run(&format!("\u{915}{tone}\u{995}")));
        assert!(!run(&format!("{tone}\u{915}\u{995}")));
    }

    #[test]
    fn digits_come_from_one_set() {
        assert!(run("a1b2"));
        assert!(run("12"));
        assert!(run("09"));
        // Arabic-Indic digits and extended Arabic-Indic digits.
        assert!(run("\u{661}\u{662}"));
        assert!(run("\u{660}\u{669}"));
        assert!(!run("1\u{662}"));
        assert!(!run("\u{662}1"));
        assert!(!run("\u{661}\u{6f1}"));
        assert!(!run("\u{627}\u{661}\u{6f1}"));
        assert!(run("\u{627}\u{661}\u{662}"));
        // Devanagari digits with Devanagari letters and with ASCII digits.
        assert!(run("\u{915}\u{966}\u{96f}"));
        assert!(!run("\u{915}\u{967}1"));
        // Fullwidth digits are a set of their own.
        assert!(!run("1\u{ff11}"));
        // Mathematical bold and double-struck digits.
        assert!(run("\u{1d7ce}\u{1d7d7}"));
        assert!(!run("\u{1d7ce}\u{1d7d8}"));
        // A number that is no decimal digit belongs to no set.
        assert!(run("1\u{b2}\u{bd}"));
    }

    #[test]
    fn digit_sets_are_found_by_their_nine() {
        assert_eq!(digit_set(0x30), 1);
        assert_eq!(digit_set(0x39), 1);
        for (set, &nine) in UCD_DIGIT_SETS.iter().enumerate().skip(1) {
            assert_eq!(digit_set(nine), set);
            assert_eq!(digit_set(nine - 9), set);
        }
        assert_eq!(digit_set(u32::MAX), UCD_DIGIT_SETS[0] as usize);
    }

    #[test]
    fn bytes_are_characters_without_utf_mode() {
        assert!(whole(b"ab", false));
        assert!(whole(b"a\xe9", false));
        assert!(whole(b"\xe9 1", false));
        // The two bytes of a Greek letter in UTF-8 are two Latin letters.
        assert!(whole("aα".as_bytes(), false));
        assert!(!whole("aα".as_bytes(), true));
        assert!(whole(b"", false));
        assert!(whole(b"\xff", false));
    }

    #[test]
    fn a_character_cut_by_the_end_is_read_whole() {
        // The end falls inside the second Greek letter, as after \C. Cut
        // off, the letter would be an unassigned character.
        let subject = "βα".as_bytes();
        assert!(script_run(subject, 0, 3, true));
        assert!(script_run(subject, 0, 1, true));
        assert!(script_run(subject, 2, 0, true));
    }

    #[test]
    fn broken_strings_do_not_panic() {
        for subject in [
            &b"a\xcc"[..],
            b"\xf0\x9f",
            b"a\x80\x80b",
            b"\xfd\xbf\xbf\xbf\xbf\xbf\xfd\xbf\xbf\xbf\xbf\xbf",
            b"a\xff\xfe",
        ] {
            whole(subject, true);
            whole(subject, false);
        }
        // A value above the last code point has an unknown script.
        assert!(!whole(b"a\xf4\x90\x80\x80", true));
    }

    #[test]
    fn runs_that_the_review_found_untested() {
        // The values come from the library of the original.
        assert!(run("a\u{30f}"));
        // php-pcre: the next three are as the C library of 10.44 gives them
        // with its tables of Unicode 15.0.0.
        assert!(run("\u{b7}\u{60c}"));
        assert!(!run("\u{375}\u{3e2}"));
        // Scripts with a number from 96 on.
        assert!(!run("\u{a8f1}\u{ce6}"));
        assert!(run("\u{2ea}\u{2ea}"));
        assert!(run("\u{1100}\u{1100}"));
        assert!(run("\u{b7}\u{2e80}\u{1100}"));
    }
}
