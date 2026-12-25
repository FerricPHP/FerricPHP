//! Information about a compiled pattern and its callouts. After
//! pcre2_pattern_info.c.

use crate::code_unit::CodeUnit;
use crate::compile::Compiled;

use crate::consts::*;
use crate::internal::*;

use crate::match_data::WORD_BYTES;
use crate::r#match::engine::HEADER_WORDS;
use crate::reader::{link, next_item, op};

/// A piece of information about a pattern, from `pattern_info`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternInfo<'a, U: CodeUnit = u8> {
    /// A number, a `uint32_t` in the original.
    Number(u32),
    /// A size in bytes, a `size_t` in the original.
    Size(usize),
    /// The map of the code units below 256 that can start a match, if the
    /// pattern has one.
    Bitmap(Option<&'a [u8; 32]>),
    /// The table of names.
    NameTable(&'a [U]),
    /// A limit that the pattern does not set. The original stores
    /// `UINT32_MAX` and returns `PCRE2_ERROR_UNSET`.
    Unset,
}

/// One piece of information about a compiled pattern, selected by one of
/// the `PCRE2_INFO_` values, `pcre2_pattern_info()`. An unknown value gives
/// `PCRE2_ERROR_BADOPTION`.
pub fn pattern_info<U: CodeUnit, P: Compiled<U> + ?Sized>(
    code: &P,
    what: u32,
) -> Result<PatternInfo<'_, U>, i32> {
    use PatternInfo::{Number, Size};
    let re = code.real_code();
    let flag = |bit: u32| u32::from(re.flags & bit != 0);
    let limit = |value: u32| {
        if value == u32::MAX {
            PatternInfo::Unset
        } else {
            Number(value)
        }
    };
    Ok(match what {
        PCRE2_INFO_ALLOPTIONS => Number(re.overall_options),
        PCRE2_INFO_ARGOPTIONS => Number(re.compile_options),
        PCRE2_INFO_BACKREFMAX => Number(re.top_backref.into()),
        PCRE2_INFO_BSR => Number(re.bsr_convention.into()),
        PCRE2_INFO_CAPTURECOUNT => Number(re.top_bracket.into()),
        PCRE2_INFO_DEPTHLIMIT => limit(re.limit_depth),
        PCRE2_INFO_EXTRAOPTIONS => Number(re.extra_options),
        PCRE2_INFO_FIRSTCODETYPE => Number(if re.flags & PCRE2_FIRSTSET != 0 {
            1
        } else if re.flags & PCRE2_STARTLINE != 0 {
            2
        } else {
            0
        }),
        PCRE2_INFO_FIRSTCODEUNIT => Number(re.first_codeunit * flag(PCRE2_FIRSTSET)),
        PCRE2_INFO_FIRSTBITMAP => PatternInfo::Bitmap(
            (re.flags & PCRE2_FIRSTMAPSET != 0).then_some(&re.header.start_bitmap),
        ),
        PCRE2_INFO_FRAMESIZE => Size((HEADER_WORDS + 2 * usize::from(re.top_bracket)) * WORD_BYTES),
        PCRE2_INFO_HASBACKSLASHC => Number(flag(PCRE2_HASBKC)),
        PCRE2_INFO_HASCRORLF => Number(flag(PCRE2_HASCRORLF)),
        PCRE2_INFO_HEAPLIMIT => limit(re.limit_heap),
        PCRE2_INFO_JCHANGED => Number(flag(PCRE2_JCHANGED)),
        // There is no JIT compiler, as in a build of the original without it.
        PCRE2_INFO_JITSIZE => Size(0),
        PCRE2_INFO_LASTCODETYPE => Number(flag(PCRE2_LASTSET)),
        PCRE2_INFO_LASTCODEUNIT => Number(re.last_codeunit * flag(PCRE2_LASTSET)),
        PCRE2_INFO_MATCHEMPTY => Number(flag(PCRE2_MATCH_EMPTY)),
        PCRE2_INFO_MATCHLIMIT => limit(re.limit_match),
        PCRE2_INFO_MAXLOOKBEHIND => Number(re.max_lookbehind.into()),
        PCRE2_INFO_MINLENGTH => Number(re.minlength.into()),
        PCRE2_INFO_NAMEENTRYSIZE => Number(re.name_entry_size.into()),
        PCRE2_INFO_NAMECOUNT => Number(re.name_count.into()),
        PCRE2_INFO_NAMETABLE => PatternInfo::NameTable(re.name_table),
        PCRE2_INFO_NEWLINE => Number(re.newline_convention.into()),
        PCRE2_INFO_SIZE => Size(re.blocksize as usize),
        _ => return Err(PCRE2_ERROR_BADOPTION),
    })
}

/// A callout of a compiled pattern. `pcre2_callout_enumerate_block` of the
/// original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CalloutEnumerateBlock<'a, U: CodeUnit = u8> {
    /// The version of the block, zero.
    pub version: u32,
    /// The offset in the pattern of the item after the callout.
    pub pattern_position: usize,
    /// The length of the item after the callout in the pattern.
    pub next_item_length: usize,
    /// The number of a callout with a number, otherwise zero.
    pub callout_number: u32,
    /// The offset in the pattern of the string of a callout with a string.
    pub callout_string_offset: usize,
    /// The string of a callout with a string.
    pub callout_string: Option<&'a [U]>,
    /// The delimiter that the string starts with in the pattern. The
    /// original leaves it in the byte before the string.
    pub callout_string_delimiter: u8,
}

/// Calls `callback` for each callout of a pattern, in the order of the
/// pattern. A callback that returns a value other than zero ends the
/// enumeration with that value. Returns zero after the last callout.
pub fn callout_enumerate<U: CodeUnit, P: Compiled<U> + ?Sized, F>(code: &P, mut callback: F) -> i32
where
    F: FnMut(&CalloutEnumerateBlock<U>) -> i32,
{
    let re = code.real_code();
    let utf = re.overall_options & PCRE2_UTF != 0;
    let code = &re.code;
    let at = |index: usize| op(code, index);
    let link = |index: usize| link(code, index);
    let mut cc = 0;

    loop {
        let op = at(cc);
        let Some(&length) = U::OP_LENGTHS.get(usize::from(op)) else {
            return PCRE2_ERROR_INTERNAL;
        };
        match op {
            OP_END => return 0,
            OP_CALLOUT => {
                let block = CalloutEnumerateBlock {
                    version: 0,
                    pattern_position: link(cc + 1),
                    next_item_length: link(cc + 1 + U::LINK_SIZE),
                    callout_number: u32::from(at(cc + 1 + 2 * U::LINK_SIZE)),
                    callout_string_offset: 0,
                    callout_string: None,
                    callout_string_delimiter: 0,
                };
                let rc = callback(&block);
                if rc != 0 {
                    return rc;
                }
                cc += length;
            }
            OP_CALLOUT_STR => {
                // The string ends with a zero, and its delimiter is the
                // code unit before it.
                let total = link(cc + 1 + 2 * U::LINK_SIZE);
                let start = cc + 1 + 4 * U::LINK_SIZE + 1;
                let string_length = total.saturating_sub(1 + 4 * U::LINK_SIZE + 2);
                let block = CalloutEnumerateBlock {
                    version: 0,
                    pattern_position: link(cc + 1),
                    next_item_length: link(cc + 1 + U::LINK_SIZE),
                    callout_number: 0,
                    callout_string_offset: link(cc + 1 + 3 * U::LINK_SIZE),
                    callout_string: code.get(start..start + string_length),
                    callout_string_delimiter: at(start - 1),
                };
                let rc = callback(&block);
                if rc != 0 {
                    return rc;
                }
                // A broken length must not stop the walk.
                cc += total.max(1);
            }
            // A broken length must not stop the walk.
            _ => cc = next_item(code, cc, utf).max(cc + 1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The callouts of a pattern, each as its number or its string with
    /// the delimiter, and its place in the pattern.
    fn callouts(pattern: &[u8], options: u32) -> Vec<(String, usize, usize)> {
        let code = crate::compile(pattern, options, None).expect("a valid pattern");
        let mut found = Vec::new();
        let rc = callout_enumerate(&code, |cb| {
            let name = match cb.callout_string {
                Some(string) => format!(
                    "{}{}",
                    char::from(cb.callout_string_delimiter),
                    String::from_utf8_lossy(string)
                ),
                None => cb.callout_number.to_string(),
            };
            found.push((name, cb.pattern_position, cb.next_item_length));
            0
        });
        assert_eq!(rc, 0);
        found
    }

    #[test]
    fn callouts_come_in_the_order_of_the_pattern() {
        assert_eq!(
            callouts(b"a(?C1)b(?C'x')c(?C)", 0),
            [
                ("1".to_string(), 6, 1),
                ("'x".to_string(), 14, 1),
                ("0".to_string(), 19, 0)
            ]
        );
    }

    #[test]
    fn walk_passes_items_of_varying_length() {
        // A UTF character after a repeat, a repeated property, an extended
        // class and a mark lie before the callout.
        let pattern = "é+\\p{L}*[\\x{100}z](*MARK:ab)(?C2)x".as_bytes();
        assert_eq!(callouts(pattern, PCRE2_UTF), [("2".to_string(), 34, 1)]);
    }

    #[test]
    fn callback_ends_the_walk() {
        let code = crate::compile(b"(?C1)(?C2)", 0, None).expect("a valid pattern");
        let mut count = 0;
        let rc = callout_enumerate(&code, |_| {
            count += 1;
            7
        });
        assert_eq!((rc, count), (7, 1));
    }
}
