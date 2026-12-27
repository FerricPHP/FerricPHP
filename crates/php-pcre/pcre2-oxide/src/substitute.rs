//! Substitution. A match of a pattern in a subject, or every match, is
//! replaced by a replacement string, which can refer to the captured
//! strings. After pcre2_substitute.c.
//!
//! The match data of the original points to its pattern and subject. Here
//! the match data keeps their addresses, which is enough to tell whether a
//! match that is passed in was made with the same ones.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use crate::code_unit::CodeUnit;
use crate::code_unit::{forward_char, get_char_inc, get_char_len, ord2utf};
use crate::compile::byte_view::ByteView;
use crate::compile::escape::{check_escape, ESC_b, ESC_g, ESC_v, ESC_E, ESC_Q};
use crate::compile::{Compiled, RealCode};
use crate::config::MAX_NAME_SIZE;
use crate::consts::*;
use crate::context::{MatchContext, MatchSettings};
use crate::internal::{
    CBITS_OFFSET, CBIT_LOWER, CBIT_UPPER, CTYPES_OFFSET, CTYPE_WORD, FCC_OFFSET,
};
use crate::match_data::{mark_name, Frames, InternalBlocks, MatchData, Results};
use crate::match_next::next_match;
use crate::memory::Heap;
use crate::name_table::NameTable;
use crate::r#match::native::NativeCode;
use crate::r#match::{match_prepared, GlobalSearch, Prepared};
use crate::substring::{substring_length_bynumber, substring_nametable_scan};
use crate::ucd::{ucd_chartype, ucd_othercase, UCP_GENTYPE, UCP_L, UCP_LL, UCP_LU, UCP_ND};
use std::borrow::BorrowMut;
use std::ops::Range;
use std::sync::Arc;

mod plan;

use plan::{Plan, Planning};

/// The most texts of `${n:+text}` and its like that can be nested, half of
/// `PTR_STACK_SIZE`, which counts two pointers for each.
const MAX_NESTED_TEXTS: usize = 10;

/// The options of a substitution. All other options go to the match.
const SUBSTITUTE_OPTIONS: u32 = PCRE2_SUBSTITUTE_EXTENDED
    | PCRE2_SUBSTITUTE_GLOBAL
    | PCRE2_SUBSTITUTE_LITERAL
    | PCRE2_SUBSTITUTE_MATCHED
    | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH
    | PCRE2_SUBSTITUTE_REPLACEMENT_ONLY
    | PCRE2_SUBSTITUTE_UNKNOWN_UNSET
    | PCRE2_SUBSTITUTE_UNSET_EMPTY;

/// What a substitute callout function gets,
/// `pcre2_substitute_callout_block` of the original.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct SubstituteCalloutBlock<'a, U: CodeUnit = u8> {
    /// The version of the block, which is 0.
    pub version: u32,
    /// The subject.
    pub input: &'a [U],
    /// The buffer of the result.
    pub output: &'a [U],
    /// The start and the end of the new text in the buffer.
    pub output_offsets: [usize; 2],
    /// The offsets of the match and of its groups, two for each.
    pub ovector: &'a [usize],
    /// The number of pairs of offsets that the match has set.
    pub oveccount: u32,
    /// The number of this substitution, from 1.
    pub subscount: u32,
}

/// A function that is called after each substitution. A result that is not
/// zero puts the matched text back in place of the new one, and a negative
/// result also makes this the last substitution.
pub type SubstituteCallout<U = u8> = Arc<SubstituteCalloutFn<U>>;

/// The function behind a `SubstituteCallout`.
pub type SubstituteCalloutFn<U = u8> = dyn Fn(&SubstituteCalloutBlock<U>) -> i32 + Send + Sync;

/// A function that changes the case of a text for `\U`, `\L` and `\u` in a
/// replacement, in place of the simple change that is built in. It gets
/// the text, a buffer for the result and one of the
/// `PCRE2_SUBSTITUTE_CASE_` values. It returns the length of the result,
/// which can be more than the buffer has room for, or `usize::MAX` for an
/// error. The text often lies in the buffer, where the result overwrites
/// it, as the original passes the text and the buffer at one address.
pub type SubstituteCaseCallout<U = u8> = Arc<CaseCalloutFn<U>>;

/// What a case callout is, with the text, the buffer and the wanted case.
pub type CaseCalloutFn<U = u8> = dyn Fn(CaseText<'_, U>, &mut [U], i32) -> usize + Send + Sync;

/// The text that a case callout changes.
#[derive(Clone, Debug)]
pub enum CaseText<'a, U> {
    /// The text is apart from the buffer.
    Apart(&'a [U]),
    /// The text is this range of the buffer.
    InPlace(Range<usize>),
}

/// A case callout as the substitution uses it.
type CaseCallout<'a, U> = &'a CaseCalloutFn<U>;

/// No case is forced, `PCRE2_SUBSTITUTE_CASE_NONE`.
const CASE_NONE: i32 = 0;
/// The first character in lower case and the rest in upper case, for
/// `\l\U`. The values between are the public ones for lower case, upper
/// case and a title.
const CASE_REVERSE_TITLE_FIRST: i32 = 4;

/// The case that is forced on the text that follows, `case_state`.
#[derive(Clone, Copy)]
struct CaseState {
    to_case: i32,
    /// The case is for the next character alone.
    single_char: bool,
}

const NO_CASE: CaseState = CaseState {
    to_case: CASE_NONE,
    single_char: false,
};

/// A character in the wanted case, for the built-in change of case.
fn change_case(tables: &[u8], ch: u32, to_upper: bool, unicode: bool) -> u32 {
    if unicode && ch >= 128 {
        // The other case of a letter that is not in the wanted case. This
        // knows no special casing and no titles of Unicode.
        let chartype = ucd_chartype(ch);
        let wanted = if to_upper { UCP_LU } else { UCP_LL };
        if UCP_GENTYPE[usize::from(chartype)] == UCP_L && chartype != wanted {
            return ucd_othercase(ch);
        }
    } else if ch <= 255 {
        let class = if to_upper { CBIT_UPPER } else { CBIT_LOWER };
        let c = ch as usize;
        if tables[CBITS_OFFSET + class + c / 8] & (1 << (c % 8)) == 0 {
            return u32::from(tables[FCC_OFFSET + c]);
        }
    }
    ch
}

/// The built-in change of case, `default_substitute_case_callout()`. It
/// writes the text into the output as far as there is room and gives the
/// length of the whole result. The state moves on, as a title has its
/// upper case in the first character alone. Text from the subject may be
/// invalid UTF, of which each invalid sequence is copied as it is and
/// counts as one character without case.
fn default_case_copy<U: CodeUnit>(
    input: &[U],
    output: &mut [U],
    state: &mut CaseState,
    code: &RealCode<'_, U>,
) -> usize {
    let re = code.real_code();
    let utf = re.overall_options & PCRE2_UTF != 0;
    let ucp = re.overall_options & PCRE2_UCP != 0;
    if input.is_empty() {
        return 0;
    }
    let (mut next_to_upper, rest_to_upper) = match state.to_case {
        PCRE2_SUBSTITUTE_CASE_LOWER => (false, false),
        PCRE2_SUBSTITUTE_CASE_UPPER => (true, true),
        PCRE2_SUBSTITUTE_CASE_TITLE_FIRST => {
            state.to_case = PCRE2_SUBSTITUTE_CASE_LOWER;
            (true, false)
        }
        CASE_REVERSE_TITLE_FIRST => {
            state.to_case = PCRE2_SUBSTITUTE_CASE_UPPER;
            (false, true)
        }
        _ => return 0,
    };
    let single_char = state.single_char;
    if single_char {
        state.to_case = CASE_NONE;
    }

    let mut written = 0usize;
    let mut filled = 0;
    let mut overflow = false;
    let mut ptr = 0;
    while ptr < input.len() {
        let start = ptr;
        let ch = if utf {
            U::get_char_inc_invalid(input, &mut ptr)
        } else {
            Some(get_char_inc(input, &mut ptr, false))
        };
        // Without UTF the other case of a character can be beyond a code
        // unit, of which the low bits are written, as in the original.
        let mut temp = [U::default(); 6];
        let chlen = match ch.map(|ch| change_case(re.tables, ch, next_to_upper, utf || ucp)) {
            Some(ch) if utf => ord2utf(ch, &mut temp),
            Some(ch) => {
                temp[0] = U::from_u32(ch);
                1
            }
            None => {
                temp[..ptr - start].copy_from_slice(&input[start..ptr]);
                ptr - start
            }
        };
        if !overflow && chlen <= output.len() - filled {
            output[filled..filled + chlen].copy_from_slice(&temp[..chlen]);
            filled += chlen;
        } else {
            overflow = true;
        }
        let Some(sum) = written.checked_add(chlen) else {
            return usize::MAX;
        };
        written = sum;
        next_to_upper = rest_to_upper;

        // The rest is copied when one character alone changes.
        if single_char {
            let rest = &input[ptr..];
            if !overflow && rest.len() <= output.len() - filled {
                output[filled..filled + rest.len()].copy_from_slice(rest);
            }
            return written.saturating_add(rest.len());
        }
    }
    written
}

/// Changes the case of the text at the start of a buffer by a case
/// callout, `do_case_copy()`. The result takes the place of the text, as
/// far as the buffer has room, and its whole length is returned, or
/// `usize::MAX` for an error of the callout.
///
/// The callout knows lower case, upper case and titles. A change of the
/// first character alone, and a lower case first character before upper
/// case, are made of calls for the first character and for the rest.
fn do_case_copy<U: CodeUnit>(
    buffer: &mut [U],
    input_len: usize,
    state: &mut CaseState,
    utf: bool,
    callout: CaseCallout<U>,
) -> usize {
    let input_len = input_len.min(buffer.len());
    if input_len == 0 {
        return 0;
    }
    let (ch1_to_case, rest_to_case) = match state.to_case {
        PCRE2_SUBSTITUTE_CASE_LOWER
        | PCRE2_SUBSTITUTE_CASE_UPPER
        | PCRE2_SUBSTITUTE_CASE_TITLE_FIRST => {
            if !state.single_char {
                let length = callout(CaseText::InPlace(0..input_len), buffer, state.to_case);
                if state.to_case == PCRE2_SUBSTITUTE_CASE_TITLE_FIRST {
                    state.to_case = PCRE2_SUBSTITUTE_CASE_LOWER;
                }
                return length;
            }
            (state.to_case, CASE_NONE)
        }
        CASE_REVERSE_TITLE_FIRST => (PCRE2_SUBSTITUTE_CASE_LOWER, PCRE2_SUBSTITUTE_CASE_UPPER),
        _ => return 0,
    };

    // The first character is a copy, as the callout may overwrite it.
    let mut ch1_len = 0;
    if utf {
        U::get_char_inc_invalid(&buffer[..input_len], &mut ch1_len);
    } else {
        ch1_len = 1;
    }
    let mut ch1 = [U::default(); 6];
    ch1[..ch1_len].copy_from_slice(&buffer[..ch1_len]);
    let mut rest_start = ch1_len;
    let rest_len = input_len - ch1_len;

    // The first try has the room that the character takes now. A callout
    // that needs more gets it, and the rest moves to make the room, as
    // long as it still fits behind. The loop ends, as the room grows each
    // time.
    let max_ch1_cap = buffer.len() - rest_len;
    let mut ch1_cap = ch1_len;
    let mut ch1_overflow = false;
    let length1 = loop {
        let text = CaseText::Apart(&ch1[..ch1_len]);
        let length = callout(text, &mut buffer[..ch1_cap], ch1_to_case);
        if length == usize::MAX {
            return length;
        }
        if length <= ch1_cap {
            break length;
        }
        if length > max_ch1_cap {
            ch1_overflow = true;
            break length;
        }
        buffer.copy_within(rest_start..rest_start + rest_len, length);
        rest_start = length;
        ch1_cap = length;
    };

    let length2 = if rest_to_case == CASE_NONE {
        if !ch1_overflow {
            buffer.copy_within(rest_start..rest_start + rest_len, length1);
        }
        state.to_case = CASE_NONE;
        rest_len
    } else {
        let length = if ch1_overflow {
            let text = CaseText::Apart(&buffer[rest_start..rest_start + rest_len]);
            callout(text, &mut [], rest_to_case)
        } else {
            let start = rest_start - length1;
            let text = CaseText::InPlace(start..start + rest_len);
            callout(text, &mut buffer[length1..], rest_to_case)
        };
        if length == usize::MAX {
            return length;
        }
        state.to_case = PCRE2_SUBSTITUTE_CASE_UPPER;
        // When the first character does not fit, the result must not look
        // as if it fitted, even if the rest gets shorter.
        if ch1_overflow {
            length.max(rest_len)
        } else {
            length
        }
    };
    length1.saturating_add(length2)
}

/// An error of a substitution. An error of the replacement string has the
/// offset in it, and a buffer that is too small can have the length that
/// is needed. Either one is passed back as the length of the result.
struct Failure {
    rc: i32,
    length: Option<usize>,
}

impl From<i32> for Failure {
    fn from(rc: i32) -> Self {
        Failure { rc, length: None }
    }
}

/// An error at an offset of the replacement, the exit by `PTREXIT`.
fn at(rc: i32, ptr: usize) -> Failure {
    Failure {
        rc,
        length: Some(ptr),
    }
}

/// A bad replacement at an offset, the exit by `BAD`.
fn bad(ptr: usize) -> Failure {
    at(PCRE2_ERROR_BADREPLACEMENT, ptr)
}

/// A part of the subject. Offsets that make no part give an empty one, so
/// that offsets of a match data that was changed after its match do no
/// harm.
fn span<U: CodeUnit>(subject: &[U], start: usize, end: usize) -> &[U] {
    subject.get(start..end).unwrap_or_default()
}

/// The group that a part of the replacement refers to.
enum Group<'a, U: CodeUnit> {
    Number(u32),
    Name(&'a [U]),
}

/// A reference to a group in the replacement, with the condition that
/// may come with it, or nothing for an item that is done.
type Reference<'a, U> = Option<(Group<'a, U>, Option<Condition>)>;

/// The texts of `${group:+set:unset}` and `${group:-default}`, as their
/// starts and ends in the replacement.
struct Condition {
    /// The form with a minus sign, which has one text.
    minus: bool,
    text1: (usize, usize),
    text2: Option<(usize, usize)>,
}

/// What follows the substitution of a group.
enum Next {
    /// The scan goes on after the reference.
    Continue,
    /// A text of a condition is processed first, from a start to an end.
    Nested(usize, usize),
}

/// The buffer of the result with its fill. After an overflow with
/// `PCRE2_SUBSTITUTE_OVERFLOW_LENGTH` nothing more is written and the
/// missing length is added up.
struct Output<'a, U: CodeUnit> {
    buffer: &'a mut [U],
    /// The length of the result so far, `buff_offset`.
    offset: usize,
    overflowed: bool,
    extra_needed: usize,
    /// An overflow is no error, the needed length is computed.
    compute_length: bool,
}

impl<U: CodeUnit> Output<'_, U> {
    /// The room that is left, `lengthleft`.
    fn left(&self) -> usize {
        self.buffer.len() - self.offset
    }

    /// Whether a text of a length can be written.
    fn has_room(&self, length: usize) -> bool {
        !self.overflowed && length <= self.left()
    }

    /// Appends a text when there is room for it, `CHECKMEMCPY`.
    fn copy(&mut self, from: &[U]) -> Result<(), i32> {
        let length = from.len();
        if self.overflowed {
            self.extra_needed = self
                .extra_needed
                .checked_add(length)
                .ok_or(PCRE2_ERROR_TOOLARGEREPLACE)?;
        } else if self.left() < length {
            if !self.compute_length {
                return Err(PCRE2_ERROR_NOMEMORY);
            }
            self.overflowed = true;
            self.extra_needed = length - self.left();
        } else {
            self.buffer[self.offset..self.offset + length].copy_from_slice(from);
            self.offset += length;
        }
        Ok(())
    }

    /// Counts a text that a change of case wrote behind the fill, or that
    /// had no room there, the end of `CHECKCASECPY_BASE`.
    fn advance(&mut self, length: usize) -> Result<(), i32> {
        let left = self.left();
        if left < length {
            if !self.compute_length {
                return Err(PCRE2_ERROR_NOMEMORY);
            }
            self.overflowed = true;
            self.extra_needed = length - left;
        } else {
            self.offset += length;
        }
        Ok(())
    }
}

/// Finds the end of a text of `${name:+set text:unset text}`, which is an
/// unescaped `:` or `}` outside of nested `${`, `find_text_end()`. `last`
/// is set for the last text, which only `}` ends. The position moves to
/// the end character, or to where an error was found. `text` is the
/// replacement up to its current end. Returns 0 or an error code.
fn find_text_end<U: CodeUnit>(
    code: &RealCode<'_, U>,
    text: &[U],
    ptrptr: &mut usize,
    last: bool,
) -> i32 {
    let view = ByteView::new(text);
    let end = text.len();
    let mut nestlevel = 0u32;
    let mut literal = false;
    let mut ptr = *ptrptr;
    let rc = loop {
        if ptr >= end {
            break PCRE2_ERROR_REPMISSINGBRACE;
        }
        let c = view[ptr];
        if literal {
            if c == b'\\' && ptr + 1 < end && view[ptr + 1] == b'E' {
                literal = false;
                ptr += 1;
            }
        } else if c == b'}' {
            if nestlevel == 0 {
                break 0;
            }
            nestlevel -= 1;
        } else if c == b':' && !last && nestlevel == 0 {
            break 0;
        } else if c == b'$' {
            if ptr + 1 < end && view[ptr + 1] == b'{' {
                nestlevel = nestlevel.wrapping_add(1);
                ptr += 1;
            }
        } else if c == b'\\' {
            // The escapes that force a case are unknown to the compiler.
            if ptr + 1 < end && matches!(view[ptr + 1], b'L' | b'l' | b'U' | b'u') {
                ptr += 2;
                continue;
            }
            ptr += 1;
            let re = code.real_code();
            let escape = check_escape(
                text,
                &mut ptr,
                re.overall_options,
                re.extra_options,
                u32::from(re.top_bracket),
                false,
                None,
            );
            match escape {
                // A data character, an isolated \E, \g<name> and a
                // reference to a group need no care here. The check of
                // `${}` is lenient, and none of them can have a `}`.
                Ok((0 | ESC_b | ESC_v | ESC_E | ESC_g, _)) => {}
                Ok((ESC_Q, _)) => literal = true,
                Ok((reference, _)) if reference < 0 => {}
                _ => break PCRE2_ERROR_BADREPESCAPE,
            }
            continue;
        }
        ptr += 1;
    };
    *ptrptr = ptr;
    rc
}

/// Reads the name of a group in a replacement, `read_name_subst()`. A name
/// is not empty and has at most `MAX_NAME_SIZE` code units. The position
/// moves after the characters that can be in a name, also for a name that
/// is refused. `text` is the replacement up to its current end.
fn read_name_subst<U: CodeUnit>(text: &[U], ptrptr: &mut usize, utf: bool, ctypes: &[u8]) -> bool {
    let start = *ptrptr;
    let end = text.len();
    let mut ptr = start;
    if utf {
        while ptr < end {
            let (c, _) = get_char_len(text, ptr, true);
            let chartype = ucd_chartype(c);
            if chartype != UCP_ND
                && UCP_GENTYPE[usize::from(chartype)] != UCP_L
                && c != u32::from(b'_')
            {
                break;
            }
            ptr = forward_char(text, ptr + 1, true);
        }
    } else {
        let word = |unit: U| {
            let c = unit.to_u32() as usize;
            c < 256 && ctypes[c] & CTYPE_WORD != 0
        };
        while ptr < end && word(text[ptr]) {
            ptr += 1;
        }
    }
    *ptrptr = ptr;
    ptr != start && ptr - start <= MAX_NAME_SIZE
}

/// The state of one call of `substitute()`.
struct Substitution<'a, U: CodeUnit> {
    code: &'a RealCode<'a, U>,
    native: Option<&'a NativeCode>,
    subject: &'a [U],
    replacement: &'a [U],
    /// The replacement as code units below 256 for the comparisons with
    /// ASCII characters, as the compiler has its pattern.
    rview: ByteView<'a, U>,
    /// The options of the substitution without the ones of the match.
    suboptions: u32,
    partial: bool,
    utf: bool,
    out: Output<'a, U>,
    /// `\Q` was seen and no `\E` after it in the replacement of one match.
    escaped_literal: bool,
    case_callout: Option<CaseCallout<'a, U>>,
    /// The case that `\U`, `\L`, `\u` and `\l` force on what follows in
    /// the replacement of one match.
    forcecase: CaseState,
    /// Where the text in the forced case starts in the result, and the
    /// missing length at that point. A case callout changes the text from
    /// there when the case changes again.
    casestart_offset: usize,
    casestart_extra_needed: usize,
    /// Where the scan goes on after each nested text, and where that text
    /// of the replacement ends, `ptrstack`. It is cleared once for the
    /// call, as the original leaves it without a value,
    /// `pcre2_substitute()`.
    stack: [(usize, usize); MAX_NESTED_TEXTS],
    /// The items of the replacement, once `planning` says that they are
    /// there.
    plan: Plan,
    planning: Planning,
}

impl<'a, U: CodeUnit> Substitution<'a, U> {
    fn option(&self, bit: u32) -> bool {
        self.suboptions & bit != 0
    }

    /// Appends a text of the result. Without a forced case, and for a case
    /// callout, which changes the text later, this is the copy alone, as
    /// `CHECKMEMCPY` stands in the code of the original,
    /// `pcre2_substitute()`.
    #[inline(always)]
    fn put(&mut self, from: &[U]) -> Result<(), Failure> {
        if self.forcecase.to_case == CASE_NONE || self.case_callout.is_some() {
            return Ok(self.out.copy(from)?);
        }
        self.put_in_case(from)
    }

    /// Appends a text in the forced case by the built-in change of case,
    /// `CHECKCASECPY_DEFAULT`. It is apart from `put()`, so that a copy
    /// does not pay for its frame.
    #[inline(never)]
    fn put_in_case(&mut self, from: &[U]) -> Result<(), Failure> {
        let out = &mut self.out;
        let room = if out.overflowed { 0 } else { out.left() };
        let length = default_case_copy(
            from,
            &mut out.buffer[out.offset..out.offset + room],
            &mut self.forcecase,
            self.code,
        );
        if out.overflowed {
            out.extra_needed = out
                .extra_needed
                .checked_add(length)
                .ok_or(PCRE2_ERROR_TOOLARGEREPLACE)?;
        } else {
            out.advance(length)?;
        }
        Ok(())
    }

    /// Lets the case callout change the text that was copied since the
    /// case was set, `DELAYEDFORCECASE`. The test stands at each use, so
    /// that a replacement without a forced case does not pay for a call.
    #[inline(always)]
    fn delayed_force_case(&mut self) -> Result<(), Failure> {
        match self.case_callout {
            Some(callout) if self.forcecase.to_case != CASE_NONE => self.force_case(callout),
            _ => Ok(()),
        }
    }

    /// The work of `delayed_force_case()`. After an overflow the text is
    /// gone, and its length is taken as an eighth more plus ten, as a
    /// change of case seldom makes a text longer.
    #[inline(never)]
    fn force_case(&mut self, callout: CaseCallout<'a, U>) -> Result<(), Failure> {
        let out = &mut self.out;
        let buffered = out.offset.saturating_sub(self.casestart_offset);
        let missing = out.extra_needed.saturating_sub(self.casestart_extra_needed);
        let outstanding = buffered.saturating_add(missing);
        if outstanding == 0 {
            return Ok(());
        }
        if out.overflowed {
            let guess = (outstanding >> 3) + 10;
            out.extra_needed = out
                .extra_needed
                .checked_add(guess)
                .ok_or(PCRE2_ERROR_TOOLARGEREPLACE)?;
        } else {
            out.offset -= buffered;
            let text = &mut out.buffer[out.offset..];
            let length = do_case_copy(text, outstanding, &mut self.forcecase, self.utf, callout);
            if length == usize::MAX {
                return Err(PCRE2_ERROR_REPLACECASE.into());
            }
            out.advance(length)?;
        }
        Ok(())
    }

    /// Sets the case for the text that follows, `SETFORCECASE`. A case
    /// callout first changes the text of the case before.
    fn set_force_case(&mut self, forcecase: CaseState) -> Result<(), Failure> {
        self.delayed_force_case()?;
        self.forcecase = forcecase;
        self.casestart_offset = self.out.offset;
        self.casestart_extra_needed = self.out.extra_needed;
        Ok(())
    }

    /// Appends the character of the replacement at a position as it is,
    /// `LOADLITERAL`. Gives the position after it.
    fn load_literal(&mut self, ptr: usize, repend: usize) -> Result<usize, Failure> {
        let replacement = self.replacement;
        let text = &replacement[..repend];
        let mut end = ptr;
        get_char_inc(text, &mut end, self.utf);
        self.put(&text[ptr..end])?;
        Ok(end)
    }

    /// Appends the string of a group, or selects the text of a condition
    /// on the group, `GROUP_SUBSTITUTE`. `ptr` is the position after the
    /// reference, which an error passes back.
    fn group_substitute<D: Results<U> + ?Sized>(
        &mut self,
        match_data: &D,
        group: &Group<U>,
        condition: Option<&Condition>,
        ptr: usize,
    ) -> Result<Next, Failure> {
        let code = self.code;
        let ovector = match_data.ovector();

        // Of the groups with one name the first one that is set is taken.
        // An unknown name can stand for a group that does not exist.
        let number = match *group {
            Group::Number(number) => number,
            Group::Name(name) => match substring_nametable_scan(code, name) {
                Err(PCRE2_ERROR_NOSUBSTRING) if self.option(PCRE2_SUBSTITUTE_UNKNOWN_UNSET) => {
                    u32::from(code.real_code().top_bracket) + 1
                }
                Err(rc) => return Err(at(rc, ptr)),
                Ok((first, last)) => {
                    let table = NameTable::of(code.real_code());
                    let mut found = None;
                    for number in table.numbers(first, last - first + 1) {
                        if number < pairs_of(match_data) {
                            if found.is_none() {
                                found = Some(number);
                            }
                            if ovector[2 * number as usize] != PCRE2_UNSET {
                                found = Some(number);
                                break;
                            }
                        }
                    }
                    found.unwrap_or_else(|| table.number(first))
                }
            },
        };
        self.number_substitute(match_data, number, condition, ptr)
    }

    /// `group_substitute()` for a group whose number is known, which is
    /// all of it for a reference by number. It stands in the code of each
    /// caller, as `GROUP_SUBSTITUTE` does in the original.
    #[inline(always)]
    fn number_substitute<D: Results<U> + ?Sized>(
        &mut self,
        match_data: &D,
        number: u32,
        condition: Option<&Condition>,
        ptr: usize,
    ) -> Result<Next, Failure> {
        let code = self.code;
        let ovector = match_data.ovector();
        let unknown_unset = self.option(PCRE2_SUBSTITUTE_UNKNOWN_UNSET);

        // A group that is unset is an error, or nothing with
        // PCRE2_SUBSTITUTE_UNSET_EMPTY, unless a condition asks about it.
        let mut rc =
            substring_length_bynumber(match_data, code, number).map_or_else(|rc| rc, |_| 0);
        if rc < 0 {
            if rc == PCRE2_ERROR_NOSUBSTRING && unknown_unset {
                rc = PCRE2_ERROR_UNSET;
            }
            if rc != PCRE2_ERROR_UNSET {
                return Err(at(rc, ptr));
            }
            if condition.is_none() {
                if self.option(PCRE2_SUBSTITUTE_UNSET_EMPTY) {
                    return Ok(Next::Continue);
                }
                return Err(at(rc, ptr));
            }
        }

        // The text of a condition is processed like the replacement. The
        // form with a minus sign takes the group itself when it is set.
        if let Some(condition) = condition {
            if !(condition.minus && rc == 0) {
                let text = if rc == 0 || condition.minus {
                    Some(condition.text1)
                } else {
                    condition.text2
                };
                let (start, end) = text.unwrap_or_default();
                return Ok(Next::Nested(start, end));
            }
        }

        let (start, end) = (
            ovector[2 * number as usize],
            ovector[2 * number as usize + 1],
        );
        self.put(span(self.subject, start, end))?;
        Ok(Next::Continue)
    }

    /// Handles a dollar sign in the replacement. The position is at the
    /// sign and moves after the item. Gives the group that the item refers
    /// to, or nothing when the item is done.
    fn dollar<D: Results<U> + ?Sized>(
        &mut self,
        match_data: &D,
        ptr: &mut usize,
        repend: usize,
    ) -> Result<Reference<'a, U>, Failure> {
        let code = self.code;
        let replacement = self.rview;
        let units = self.replacement;
        let subject = self.subject;
        let top_bracket = u32::from(code.real_code().top_bracket);
        let digit = |at: usize| at < repend && replacement[at].is_ascii_digit();

        *ptr += 1;
        if *ptr >= repend {
            return Err(bad(*ptr));
        }
        let mut next = replacement[*ptr];
        if next == b'$' {
            *ptr = self.load_literal(*ptr, repend)?;
            return Ok(None);
        }

        // The special sequences of Perl, JavaScript, .NET and others.
        if next == b'&' {
            *ptr += 1;
            return Ok(Some((Group::Number(0), None)));
        }
        if next == b'`' || next == b'\'' {
            *ptr += 1;
            substring_length_bynumber(match_data, code, 0).map_err(|rc| at(rc, *ptr))?;
            let text = if next == b'`' {
                span(subject, 0, match_data.ovector()[0])
            } else {
                if self.partial {
                    return Err(at(PCRE2_ERROR_PARTIALSUBS, *ptr));
                }
                span(subject, match_data.ovector()[1], subject.len())
            };
            self.put(text)?;
            return Ok(None);
        }
        if next == b'_' {
            // The whole subject, as in Java and .NET.
            *ptr += 1;
            if self.partial {
                return Err(at(PCRE2_ERROR_PARTIALSUBS, *ptr));
            }
            self.put(subject)?;
            return Ok(None);
        }
        if next == b'+' && !(*ptr + 1 < repend && replacement[*ptr + 1] == b'{') {
            // The highest group that is set, as in Perl. `$+{` is left
            // alone, as it is the syntax of Perl for `${name}`.
            *ptr += 1;
            let mut group = 0;
            if top_bracket == 0 {
                if !self.option(PCRE2_SUBSTITUTE_UNKNOWN_UNSET) {
                    return Err(at(PCRE2_ERROR_NOSUBSTRING, *ptr));
                }
            } else {
                // The answer needs the offsets of all groups.
                if pairs_of(match_data) < top_bracket + 1 {
                    return Err(at(PCRE2_ERROR_UNAVAILABLE, *ptr));
                }
                group = top_bracket;
                while group > 0 && match_data.ovector()[2 * group as usize] == PCRE2_UNSET {
                    group -= 1;
                }
            }
            if group == 0 {
                if self.option(PCRE2_SUBSTITUTE_UNSET_EMPTY) {
                    return Ok(None);
                }
                return Err(at(PCRE2_ERROR_UNSET, *ptr));
            }
            return Ok(Some((Group::Number(group), None)));
        }

        let (mut inparens, mut inangle, mut star) = (false, false, false);
        if next == b'{' || next == b'<' {
            // `$<name>` is the syntax of JavaScript. It takes a name alone.
            inparens = next == b'{';
            inangle = !inparens;
            *ptr += 1;
            if *ptr >= repend {
                return Err(bad(*ptr));
            }
            next = replacement[*ptr];
        }
        if !inangle && next == b'*' {
            *ptr += 1;
            if *ptr >= repend {
                return Err(bad(*ptr));
            }
            next = replacement[*ptr];
            star = true;
        }

        let group = if !star && !inangle && next.is_ascii_digit() {
            let mut number = u32::from(next - b'0');
            *ptr += 1;
            while digit(*ptr) {
                number = number * 10 + u32::from(replacement[*ptr] - b'0');
                // A number above the highest group ends the scan, so the
                // number cannot overflow.
                if number > top_bracket {
                    if !self.option(PCRE2_SUBSTITUTE_UNKNOWN_UNSET) {
                        return Err(at(PCRE2_ERROR_NOSUBSTRING, *ptr));
                    }
                    *ptr += 1;
                    while digit(*ptr) {
                        *ptr += 1;
                    }
                    break;
                }
                *ptr += 1;
            }
            Group::Number(number)
        } else {
            let start = *ptr;
            let ctypes = &code.real_code().tables[CTYPES_OFFSET..];
            if !read_name_subst(&units[..repend], ptr, self.utf, ctypes) {
                return Err(bad(*ptr));
            }
            Group::Name(&units[start..*ptr])
        };

        // The extended syntax has `${name:+set text:unset text}` and
        // `${name:-default text}`.
        let mut condition = None;
        if inparens {
            if self.option(PCRE2_SUBSTITUTE_EXTENDED)
                && !star
                && *ptr + 2 < repend
                && replacement[*ptr] == b':'
            {
                *ptr += 1;
                let special = replacement[*ptr];
                if special != b'+' && special != b'-' {
                    return Err(at(PCRE2_ERROR_BADSUBSTITUTION, *ptr));
                }
                let text = &units[..repend];
                *ptr += 1;
                let start = *ptr;
                let rc = find_text_end(code, text, ptr, special == b'-');
                if rc != 0 {
                    return Err(at(rc, *ptr));
                }
                let text1 = (start, *ptr);
                let mut text2 = None;
                if special == b'+' && replacement[*ptr] == b':' {
                    *ptr += 1;
                    let start = *ptr;
                    let rc = find_text_end(code, text, ptr, true);
                    if rc != 0 {
                        return Err(at(rc, *ptr));
                    }
                    text2 = Some((start, *ptr));
                }
                condition = Some(Condition {
                    minus: special == b'-',
                    text1,
                    text2,
                });
            } else if *ptr >= repend || replacement[*ptr] != b'}' {
                return Err(at(PCRE2_ERROR_REPMISSINGBRACE, *ptr));
            }
            *ptr += 1;
        }
        if inangle {
            if *ptr >= repend || replacement[*ptr] != b'>' {
                return Err(bad(*ptr));
            }
            *ptr += 1;
        }

        // Of the names with a star only `*MARK` is known.
        if star {
            let is_mark = match group {
                Group::Name(name) => name
                    .iter()
                    .map(|unit| unit.to_u32())
                    .eq(b"MARK".map(u32::from)),
                Group::Number(_) => false,
            };
            if !is_mark {
                return Err(bad(*ptr));
            }
            if let Some(mark) = mark_name(self.code, match_data.mark_at()) {
                self.put(mark)?;
            }
            return Ok(None);
        }
        Ok(Some((group, condition)))
    }

    /// Handles a backslash in an extended replacement. The position is at
    /// the backslash and moves after the escape. Gives the group that the
    /// escape refers to, or nothing when the escape is done. The escapes
    /// of the compiler give `\Q`, `\E`, `\c`, `\o`, `\x`, `\g` and a
    /// backslash before a character that is no letter or digit.
    fn backslash(&mut self, ptr: &mut usize, repend: usize) -> Result<Reference<'a, U>, Failure> {
        let code = self.code;
        let replacement = self.rview;
        let units = self.replacement;
        let text = &units[..repend];
        let bad_escape = |ptr: usize| at(PCRE2_ERROR_BADREPESCAPE, ptr);

        // The escapes that force a case are unknown to the compiler. \l\U
        // and \u\L are the pairs of Perl for a first character in the
        // other case than the rest.
        let follows = |ptr: usize, letter: u8| {
            ptr + 2 < repend && replacement[ptr] == b'\\' && replacement[ptr + 1] == letter
        };
        let state = |to_case, single_char| CaseState {
            to_case,
            single_char,
        };
        let letter = if *ptr + 1 < repend {
            replacement[*ptr + 1]
        } else {
            0
        };
        let forcecase = match letter {
            b'L' => Some(state(PCRE2_SUBSTITUTE_CASE_LOWER, false)),
            b'U' => Some(state(PCRE2_SUBSTITUTE_CASE_UPPER, false)),
            b'l' if follows(*ptr + 2, b'U') => {
                *ptr += 2;
                Some(state(CASE_REVERSE_TITLE_FIRST, false))
            }
            b'l' => Some(state(PCRE2_SUBSTITUTE_CASE_LOWER, true)),
            b'u' if follows(*ptr + 2, b'L') => {
                *ptr += 2;
                Some(state(PCRE2_SUBSTITUTE_CASE_TITLE_FIRST, false))
            }
            b'u' => Some(state(PCRE2_SUBSTITUTE_CASE_TITLE_FIRST, true)),
            _ => None,
        };
        if let Some(forcecase) = forcecase {
            *ptr += 2;
            self.set_force_case(forcecase)?;
            return Ok(None);
        }

        *ptr += 1;
        let re = code.real_code();
        let escape = check_escape(
            text,
            ptr,
            re.overall_options,
            re.extra_options,
            u32::from(re.top_bracket),
            false,
            None,
        );
        let Ok((escape, ch)) = escape else {
            return Err(bad_escape(*ptr));
        };
        match escape {
            // \E ends a forced case.
            ESC_E => {
                self.set_force_case(NO_CASE)?;
                Ok(None)
            }
            ESC_Q => {
                self.escaped_literal = true;
                Ok(None)
            }
            // In a substitution \b is a backspace and \v a vertical tab.
            0 | ESC_b | ESC_v => {
                let ch = match escape {
                    ESC_b => 0x08,
                    ESC_v => 0x0b,
                    _ => ch,
                };
                let mut temp = [U::default(); 6];
                let length = if self.utf {
                    ord2utf(ch, &mut temp)
                } else {
                    temp[0] = U::from_u32(ch);
                    1
                };
                self.put(&temp[..length])?;
                Ok(None)
            }
            // \g<name>. The form with a number comes as a reference.
            ESC_g => {
                if *ptr >= repend || replacement[*ptr] != b'<' {
                    return Err(bad_escape(*ptr));
                }
                *ptr += 1;
                let start = *ptr;
                let ctypes = &code.real_code().tables[CTYPES_OFFSET..];
                if !read_name_subst(text, ptr, self.utf, ctypes) {
                    return Err(bad_escape(*ptr));
                }
                let name = &units[start..*ptr];
                if *ptr >= repend || replacement[*ptr] != b'>' {
                    return Err(bad_escape(*ptr));
                }
                *ptr += 1;
                Ok(Some((Group::Name(name), None)))
            }
            reference if reference < 0 => Ok(Some((Group::Number((-reference - 1) as u32), None))),
            _ => Err(bad_escape(*ptr)),
        }
    }

    /// Appends the replacement for the match in the match data. An
    /// extended replacement can have nested texts, which are processed
    /// like the replacement itself.
    fn expand<D: Results<U> + ?Sized>(&mut self, match_data: &D) -> Result<(), Failure> {
        let replacement = self.rview;
        // A `\Q` that no `\E` ends stops at the end of its replacement,
        // pcre2_substitute.c, escaped_literal.
        self.forcecase = NO_CASE;
        self.escaped_literal = false;
        if self.option(PCRE2_SUBSTITUTE_LITERAL) {
            return self.put(self.replacement);
        }

        let mut ptr = 0;
        let mut repend = replacement.len();
        let mut depth = 0;
        loop {
            // At the end of a nested text the scan goes back to where the
            // text was asked for.
            if ptr >= repend {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                (ptr, repend) = self.stack[depth];
                continue;
            }

            // After \Q everything up to \E is literal.
            if self.escaped_literal {
                if replacement[ptr] == b'\\' && ptr + 1 < repend && replacement[ptr + 1] == b'E' {
                    self.escaped_literal = false;
                    ptr += 2;
                } else {
                    ptr = self.load_literal(ptr, repend)?;
                }
                continue;
            }

            let reference = if replacement[ptr] == b'$' {
                self.dollar(match_data, &mut ptr, repend)?
            } else if self.option(PCRE2_SUBSTITUTE_EXTENDED) && replacement[ptr] == b'\\' {
                self.backslash(&mut ptr, repend)?
            } else {
                ptr = self.load_literal(ptr, repend)?;
                None
            };
            let Some((group, condition)) = reference else {
                continue;
            };
            match self.group_substitute(match_data, &group, condition.as_ref(), ptr)? {
                Next::Continue => {}
                Next::Nested(start, end) => {
                    if depth >= MAX_NESTED_TEXTS {
                        return Err(bad(ptr));
                    }
                    self.stack[depth] = (ptr, repend);
                    depth += 1;
                    (ptr, repend) = (start, end);
                }
            }
        }
        // A case callout changes the last text in a forced case.
        self.delayed_force_case()
    }

    /// Matches and replaces, once or for every match. Gives the number of
    /// substitutions and the length of the result.
    fn run<D: Frames + Results<U>, S: LiveContext<U>>(
        &mut self,
        mut start_offset: usize,
        mut options: u32,
        mut use_existing_match: bool,
        match_data: &mut D,
        contexts: Contexts<'_, U, S>,
        mut scan: GlobalSearch,
    ) -> Result<(i32, usize), Failure> {
        let code = self.code;
        let defaults = &MatchSettings::default();
        let subject = self.subject;
        let replacement_only = self.option(PCRE2_SUBSTITUTE_REPLACEMENT_ONLY);

        let checked = options & PCRE2_NO_UTF_CHECK == 0;
        if self.utf && checked {
            if let Err(error) = U::valid_utf(self.replacement) {
                return Err(error.code.into());
            }
        }
        self.planning = Planning::of(self.suboptions, !self.utf || checked);
        if start_offset > subject.len() {
            return Err(PCRE2_ERROR_BADOFFSET.into());
        }
        if !replacement_only {
            self.out.copy(&subject[..start_offset])?;
        }

        // With PCRE2_SUBSTITUTE_MATCHED the first match is the one of the
        // match data.
        let mut subs = 0;
        let mut goptions = 0;
        let mut ovecsave = (0, 0);
        // What a match takes from the pattern alone is made for the first
        // match and serves the ones after it. The match context is read
        // for each match, as in the original.
        let mut prepared = None;
        // The subject stays the same, so a check of it that a match with
        // PCRE2_MATCH_INVALID_UTF makes serves the matches after it. All
        // the matches share the budget of work of the match context.
        loop {
            let rc = if use_existing_match {
                use_existing_match = false;
                match_data.rc()
            } else {
                let (mut fresh, mut made) = (None, None);
                let mcontext = contexts.get(&mut fresh, &mut made, defaults);
                match_prepared(
                    prepared.get_or_insert_with(|| Prepared::with_native(code, self.native)),
                    subject,
                    start_offset,
                    options | goptions,
                    mcontext,
                    match_data,
                    &mut scan,
                )
            };
            // The subject needs one check only.
            if self.utf {
                options |= PCRE2_NO_UTF_CHECK;
            }
            if rc == PCRE2_ERROR_NOMATCH {
                break;
            }
            if rc < 0 {
                return Err(rc.into());
            }

            // A match that `\K` makes end before its start, or start
            // before the start offset, is not supported.
            let (start, end) = (match_data.ovector()[0], match_data.ovector()[1]);
            if end < start || start < start_offset {
                return Err(PCRE2_ERROR_BADSUBSPATTERN.into());
            }
            // A match never ends past the subject. The original checks it
            // anyway before it copies the subject up to the match.
            if end > subject.len() {
                return Err(PCRE2_ERROR_INTERNAL.into());
            }
            // Each match must end after the one before, or be an empty
            // one at the end of a match that was not empty. Otherwise the
            // loop would not end.
            let progress =
                end > ovecsave.1 || (end == start && ovecsave.1 > ovecsave.0 && end == ovecsave.1);
            if subs > 0 && !progress {
                return Err(PCRE2_ERROR_INTERNAL_DUPMATCH.into());
            }
            ovecsave = (start, end);
            if subs == i32::MAX {
                return Err(PCRE2_ERROR_TOOMANYREPLACE.into());
            }
            subs += 1;

            if !replacement_only {
                self.out.copy(span(subject, start_offset, start))?;
            }
            let output_start = self.out.offset;
            let extra_needed_start = self.out.extra_needed;
            // The second match comes after a scan without an error, which
            // a plan needs.
            if self.planning == Planning::Wanted && subs > 1 {
                self.make_plan();
            }
            if self.planning == Planning::Ready {
                self.replay(match_data)?;
            } else {
                self.expand(match_data)?;
            }
            // The replacement can be far longer than the match. It counts
            // where the buffer has no room for it too.
            let needed = self.out.extra_needed - extra_needed_start;
            let written = (self.out.offset - output_start).saturating_add(needed);
            scan.tally
                .passed(written.saturating_add(self.replacement.len()));

            let (mut fresh, mut made) = (None, None);
            let mcontext = contexts.get(&mut fresh, &mut made, defaults);
            if let Some(callout) = mcontext.substitute_callout {
                if !self.out.overflowed {
                    let block = SubstituteCalloutBlock {
                        version: 0,
                        input: subject,
                        output: self.out.buffer,
                        output_offsets: [output_start, self.out.offset],
                        ovector: match_data.ovector(),
                        oveccount: if rc == 0 {
                            pairs_of(match_data)
                        } else {
                            rc as u32
                        },
                        subscount: subs as u32,
                    };
                    // A result that is not zero cancels this substitution,
                    // and the matched text stays. A negative one makes it
                    // the last.
                    let rc = callout(&block);
                    scan.tally.look_next();
                    if rc != 0 {
                        self.out.offset = output_start;
                        if !replacement_only {
                            self.out.copy(span(subject, start, end))?;
                        }
                        if rc < 0 {
                            self.suboptions &= !PCRE2_SUBSTITUTE_GLOBAL;
                        }
                    }
                } else {
                    // The callout cannot be called for a text that is not
                    // there, so the needed length is the greater one of a
                    // substitution that is kept and one that is cancelled.
                    // A caller then finds the length with one call.
                    let new_length = (self.out.offset - output_start)
                        .saturating_add(self.out.extra_needed - extra_needed_start);
                    let old_length = end - start;
                    if old_length > new_length {
                        self.out.extra_needed = self
                            .out
                            .extra_needed
                            .checked_add(old_length - new_length)
                            .ok_or(PCRE2_ERROR_TOOLARGEREPLACE)?;
                    }
                }
            }

            if !self.option(PCRE2_SUBSTITUTE_GLOBAL) {
                start_offset = end;
                break;
            }
            match next_match(match_data, code, subject) {
                Some((next_offset, next_options)) => {
                    start_offset = next_offset;
                    goptions = next_options;
                }
                None => {
                    start_offset = end;
                    break;
                }
            }
        }

        // The rest of the subject and a zero end the result.
        if !replacement_only {
            self.out.copy(span(subject, start_offset, subject.len()))?;
        }
        self.out.copy(&[U::default()])?;
        if self.out.overflowed {
            let needed = self
                .out
                .buffer
                .len()
                .checked_add(self.out.extra_needed)
                .ok_or(PCRE2_ERROR_TOOLARGEREPLACE)?;
            return Err(Failure {
                rc: PCRE2_ERROR_NOMEMORY,
                length: Some(needed),
            });
        }
        Ok((subs, self.out.offset - 1))
    }
}

/// Checks that a match that is passed in was made with the same pattern,
/// subject, start offset and options as the substitution has. The subject
/// can be compared by its text only when the match kept a copy of it.
/// Otherwise the address and the length must be the same.
fn check_existing_match<U: CodeUnit, D: Results<U> + ?Sized>(
    code: &RealCode<'_, U>,
    subject: &[U],
    start_offset: usize,
    options: u32,
    match_data: &D,
) -> Result<(), i32> {
    // A failed match may have left the rest of the match data unset.
    let rc = match_data.rc();
    if rc < 0 && rc != PCRE2_ERROR_NOMATCH {
        return Err(rc);
    }
    if match_data.matched_by_dfa() {
        return Err(PCRE2_ERROR_DFA_UFUNC);
    }
    if code.id() != match_data.code_id() {
        return Err(PCRE2_ERROR_DIFFSUBSPATTERN);
    }
    if !match_data.is_subject(subject) {
        return Err(PCRE2_ERROR_DIFFSUBSSUBJECT);
    }
    if start_offset != match_data.start_offset() {
        return Err(PCRE2_ERROR_DIFFSUBSOFFSET);
    }
    if options & !(SUBSTITUTE_OPTIONS | PCRE2_NO_UTF_CHECK)
        != match_data.options() & !PCRE2_NO_UTF_CHECK
    {
        return Err(PCRE2_ERROR_DIFFSUBSOPTIONS);
    }
    Ok(())
}

/// Matches a compiled pattern against a subject and writes the subject
/// with the match replaced into a buffer, with a zero after it,
/// `pcre2_substitute()`. Returns the number of substitutions, or a
/// negative error code.
///
/// The length of the buffer is its room. `blength` gets the length of the
/// result without the zero. For an error of the replacement it gets the
/// offset of the error in the replacement, for a buffer that is too small
/// with `PCRE2_SUBSTITUTE_OVERFLOW_LENGTH` the length that is needed, and
/// `PCRE2_UNSET` for every other error.
///
/// The options are those of a match and the `PCRE2_SUBSTITUTE_` ones.
/// With `PCRE2_SUBSTITUTE_MATCHED` the match data has a match of the same
/// pattern and subject, which is the first one to be replaced. That match
/// data is left as it is. Any other match data is left as its last match
/// left it.
#[allow(clippy::too_many_arguments)]
pub fn substitute<U: CodeUnit, P: Compiled<U> + ?Sized>(
    code: &P,
    subject: &[U],
    start_offset: usize,
    options: u32,
    match_data: Option<&mut MatchData<U>>,
    mcontext: Option<&MatchContext<U>>,
    replacement: &[U],
    buffer: &mut [U],
    blength: &mut usize,
) -> i32 {
    let settings = mcontext.map_or_else(MatchSettings::default, MatchContext::settings);
    let contexts = Contexts::<U, MatchContext<U>>::Fixed(&settings);
    substitute_in(
        &code.real_code(),
        code.native(),
        subject,
        start_offset,
        options,
        match_data,
        contexts,
        replacement,
        buffer,
        blength,
        &Heap,
        GlobalSearch::default(),
    )
}

/// `substitute()` from the start of the subject with the settings of a
/// match context, after a match that left `scan`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn substitute_scan<U: CodeUnit, P: Compiled<U> + ?Sized>(
    code: &P,
    subject: &[U],
    options: u32,
    match_data: Option<&mut MatchData<U>>,
    settings: &MatchSettings<'_, U>,
    replacement: &[U],
    buffer: &mut [U],
    blength: &mut usize,
    scan: GlobalSearch,
) -> i32 {
    substitute_in(
        &code.real_code(),
        code.native(),
        subject,
        0,
        options,
        match_data,
        Contexts::<U, MatchContext<U>>::Fixed(settings),
        replacement,
        buffer,
        blength,
        &Heap,
        scan,
    )
}

/// `substitute()` with a match context that `context` gives at each use, as
/// the original reads the context of the caller for each match and before
/// each substitute callout. A callout may change the context meanwhile.
/// The match data is any block of results. The block that a substitution
/// works in without one, or from a match of the caller, is of the same
/// kind and comes from `blocks` with the request of the original.
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn substitute_live<
    U: CodeUnit,
    P: Compiled<U> + ?Sized,
    D: Frames + Results<U>,
    B: InternalBlocks<U, D>,
    S: LiveContext<U>,
>(
    code: &P,
    subject: &[U],
    start_offset: usize,
    options: u32,
    match_data: Option<&mut D>,
    context: &dyn Fn() -> Option<S>,
    replacement: &[U],
    buffer: &mut [U],
    blength: &mut usize,
    blocks: &B,
) -> i32 {
    let contexts = Contexts::Live(context);
    substitute_in(
        &code.real_code(),
        code.native(),
        subject,
        start_offset,
        options,
        match_data,
        contexts,
        replacement,
        buffer,
        blength,
        blocks,
        GlobalSearch::default(),
    )
}

/// A match context that `substitute_live()` reads at each use. The C
/// interface makes one on the stack from the context of the caller.
#[doc(hidden)]
pub trait LiveContext<U: CodeUnit> {
    /// The settings of the context with its functions.
    fn settings(&self) -> MatchSettings<'_, U>;
}

impl<U: CodeUnit> LiveContext<U> for MatchContext<U> {
    fn settings(&self) -> MatchSettings<'_, U> {
        MatchContext::settings(self)
    }
}

impl<U: CodeUnit, S: LiveContext<U>> LiveContext<U> for &S {
    fn settings(&self) -> MatchSettings<'_, U> {
        (**self).settings()
    }
}

/// Where a substitution takes its match settings from.
enum Contexts<'a, U: CodeUnit, S> {
    Fixed(&'a MatchSettings<'a, U>),
    Live(&'a dyn Fn() -> Option<S>),
}

impl<U: CodeUnit, S> Clone for Contexts<'_, U, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<U: CodeUnit, S> Copy for Contexts<'_, U, S> {}

impl<'a, U: CodeUnit, S: LiveContext<U>> Contexts<'a, U, S> {
    /// The settings for one use. A context that is made for it stays in
    /// `slot` and its settings in `made`. Without a context the settings
    /// are `defaults`, which the substitution makes once, as the original
    /// reads its default values in place.
    fn get<'b, 'c>(
        self,
        slot: &'b mut Option<S>,
        made: &'c mut Option<MatchSettings<'b, U>>,
        defaults: &'c MatchSettings<'b, U>,
    ) -> &'c MatchSettings<'b, U>
    where
        'a: 'b,
        'b: 'c,
    {
        match self {
            Contexts::Fixed(settings) => settings,
            // Nothing is written without a context, so that this costs
            // no more than the test of the original for one.
            Contexts::Live(make) => match make() {
                Some(context) => made.insert(slot.insert(context).settings()),
                None => defaults,
            },
        }
    }
}

/// The block of results that a substitution works in.
enum Target<'d, D, B> {
    /// The block of the caller, which gets the result of the last match.
    External(&'d mut D),
    /// A block of the substitution, `pcre2_substitute()`.
    Internal(B),
}

#[allow(clippy::too_many_arguments)]
fn substitute_in<
    U: CodeUnit,
    D: Frames + Results<U>,
    B: InternalBlocks<U, D>,
    S: LiveContext<U>,
>(
    code: &RealCode<'_, U>,
    native: Option<&NativeCode>,
    subject: &[U],
    start_offset: usize,
    options: u32,
    match_data: Option<&mut D>,
    contexts: Contexts<'_, U, S>,
    replacement: &[U],
    buffer: &mut [U],
    blength: &mut usize,
    blocks: &B,
    scan: GlobalSearch,
) -> i32 {
    *blength = PCRE2_UNSET;
    // The case callout is read once at the start, as in the original.
    let defaults = MatchSettings::default();
    let (mut first, mut made) = (None, None);
    let mcontext = contexts.get(&mut first, &mut made, &defaults);

    // A partial match cannot be replaced, and the text after one is not
    // known, so a partial match is allowed for the replacement alone.
    let partial = options & (PCRE2_PARTIAL_HARD | PCRE2_PARTIAL_SOFT) != 0;
    if partial && options & PCRE2_SUBSTITUTE_REPLACEMENT_ONLY == 0 {
        return PCRE2_ERROR_BADOPTION;
    }

    // Without a match data, and for a match that is passed in, the work is
    // done in a block of its own. The block of the caller with a match
    // stays as it is.
    let use_existing_match = options & PCRE2_SUBSTITUTE_MATCHED != 0;
    let mut options = options;
    let pairs = u32::from(code.top_bracket) + 1;
    let mut target = match match_data {
        Some(external) if !use_existing_match => Target::External(external),
        Some(external) => {
            if let Err(rc) = check_existing_match(code, subject, start_offset, options, external) {
                return rc;
            }
            match blocks.copy(external, pairs as usize) {
                Some(copy) => Target::Internal(copy),
                None => return PCRE2_ERROR_NOMEMORY,
            }
        }
        None if use_existing_match => return PCRE2_ERROR_NULL,
        None => match blocks.create(pairs) {
            Some(block) => Target::Internal(block),
            None => return PCRE2_ERROR_NOMEMORY,
        },
    };
    // An internal block needs no copy of the subject.
    if let Target::Internal(_) = target {
        options &= !PCRE2_COPY_MATCHED_SUBJECT;
    }

    let suboptions = options & SUBSTITUTE_OPTIONS;
    let mut substitution = Substitution {
        code,
        native,
        subject,
        replacement,
        rview: ByteView::new(replacement),
        suboptions,
        partial,
        utf: code.real_code().overall_options & PCRE2_UTF != 0,
        out: Output {
            buffer,
            offset: 0,
            overflowed: false,
            extra_needed: 0,
            compute_length: suboptions & PCRE2_SUBSTITUTE_OVERFLOW_LENGTH != 0,
        },
        escaped_literal: false,
        case_callout: mcontext.substitute_case_callout,
        forcecase: NO_CASE,
        casestart_offset: 0,
        casestart_extra_needed: 0,
        stack: [(0, 0); MAX_NESTED_TEXTS],
        plan: Plan::EMPTY,
        planning: Planning::Off,
    };
    let run_options = options & !SUBSTITUTE_OPTIONS;
    // Both blocks are of one kind, so one engine matches in either.
    let block: &mut D = match &mut target {
        Target::External(block) => block,
        Target::Internal(block) => block.borrow_mut(),
    };
    let result = substitution.run(
        start_offset,
        run_options,
        use_existing_match,
        block,
        contexts,
        scan,
    );
    let rc = match result {
        Ok((subs, length)) => {
            *blength = length;
            subs
        }
        Err(failure) => {
            if let Some(length) = failure.length {
                *blength = length;
            }
            failure.rc
        }
    };
    // The block of the caller stays as the last match left it.
    rc
}

/// The number of pairs in the vector of offsets of a block.
fn pairs_of<U: CodeUnit, D: Results<U> + ?Sized>(match_data: &D) -> u32 {
    (match_data.ovector().len() / 2) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;
    use crate::compile::Code;
    use crate::r#match::match_pattern;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The result of a substitution in a buffer of a size, or the error
    /// code with the length that is passed back.
    fn sized(
        pattern: &[u8],
        subject: &[u8],
        options: u32,
        replacement: &[u8],
        size: usize,
    ) -> Result<(i32, Vec<u8>), (i32, usize)> {
        let code = compile(pattern, 0, None).unwrap();
        let mut buffer = vec![0xcd; size];
        let mut length = 0;
        let rc = substitute(
            &code,
            subject,
            0,
            options,
            None,
            None,
            replacement,
            &mut buffer,
            &mut length,
        );
        if rc < 0 {
            return Err((rc, length));
        }
        assert_eq!(buffer[length], 0);
        Ok((rc, buffer[..length].to_vec()))
    }

    fn sub(
        pattern: &[u8],
        subject: &[u8],
        options: u32,
        replacement: &[u8],
    ) -> Result<(i32, Vec<u8>), (i32, usize)> {
        sized(pattern, subject, options, replacement, 64)
    }

    fn done(count: i32, text: &[u8]) -> Result<(i32, Vec<u8>), (i32, usize)> {
        Ok((count, text.to_vec()))
    }

    const EXTENDED: u32 = PCRE2_SUBSTITUTE_EXTENDED;
    const GLOBAL: u32 = PCRE2_SUBSTITUTE_GLOBAL;

    #[test]
    fn one_match_or_every_match_is_replaced() {
        assert_eq!(sub(b"a(.)", b"abacad", 0, b"<$1>"), done(1, b"<b>acad"));
        assert_eq!(
            sub(b"a(.)", b"abacad", GLOBAL, b"<$1>"),
            done(3, b"<b><c><d>")
        );
        assert_eq!(sub(b"x", b"abc", GLOBAL, b"y"), done(0, b"abc"));
        assert_eq!(
            sub(b"a", b"banana", GLOBAL | PCRE2_SUBSTITUTE_LITERAL, b"$1"),
            done(3, b"b$1n$1n$1")
        );
        assert_eq!(
            sub(
                b"a(.)",
                b"abacad",
                GLOBAL | PCRE2_SUBSTITUTE_REPLACEMENT_ONLY,
                b"<$1>"
            ),
            done(3, b"<b><c><d>")
        );
    }

    #[test]
    fn the_subject_before_the_start_offset_is_kept() {
        let code = compile(b"a", 0, None).unwrap();
        let mut buffer = [0; 8];
        let mut length = 0;
        let mut run = |offset| {
            let rc = substitute(
                &code,
                b"aaa",
                offset,
                0,
                None,
                None,
                b"b",
                &mut buffer,
                &mut length,
            );
            (rc, length, buffer)
        };
        let (rc, length, buffer) = run(1);
        assert_eq!((rc, &buffer[..length]), (1, &b"aba"[..]));
        let (rc, length, _) = run(4);
        assert_eq!((rc, length), (PCRE2_ERROR_BADOFFSET, PCRE2_UNSET));
    }

    #[test]
    fn conditions_select_a_text_by_a_group() {
        assert_eq!(
            sub(
                b"(a)(b)?",
                b"a ab",
                GLOBAL | EXTENDED,
                b"${2:+yes:no}|${2:-def}"
            ),
            done(2, b"no|def yes|b")
        );
        // Ten texts can be nested, an eleventh is refused.
        let nested = |depth: usize| {
            let mut text = b"${1:+".repeat(depth);
            text.push(b'y');
            text.extend(b"}".repeat(depth));
            sub(b"(a)|(b)", b"a", EXTENDED, &text)
        };
        assert_eq!(nested(10), done(1, b"y"));
        assert_eq!(nested(11), Err((PCRE2_ERROR_BADREPLACEMENT, 57)));
    }

    #[test]
    fn errors_of_the_replacement_have_their_offsets() {
        let failed = |pattern: &[u8], options, replacement: &[u8]| {
            sub(pattern, b"ab", options, replacement).unwrap_err()
        };
        assert_eq!(failed(b"a", 0, b"x$"), (PCRE2_ERROR_BADREPLACEMENT, 2));
        assert_eq!(failed(b"a", 0, b"$<n"), (PCRE2_ERROR_BADREPLACEMENT, 3));
        assert_eq!(
            failed(b"a", 0, b"${*MARKER}"),
            (PCRE2_ERROR_BADREPLACEMENT, 10)
        );
        assert_eq!(failed(b"(a)", 0, b"${1"), (PCRE2_ERROR_REPMISSINGBRACE, 3));
        assert_eq!(failed(b"(a)(b)", 0, b"$3"), (PCRE2_ERROR_NOSUBSTRING, 2));
        assert_eq!(failed(b"(a)(b)", 0, b"$30"), (PCRE2_ERROR_NOSUBSTRING, 2));
        assert_eq!(
            failed(b"a", EXTENDED, b"\\j"),
            (PCRE2_ERROR_BADREPESCAPE, 2)
        );
        assert_eq!(
            failed(b"a", EXTENDED, b"ab\\"),
            (PCRE2_ERROR_BADREPESCAPE, 3)
        );
        assert_eq!(
            failed(b"(a)", EXTENDED, b"${1:x}"),
            (PCRE2_ERROR_BADSUBSTITUTION, 4)
        );
        assert_eq!(
            failed(b"(a)", EXTENDED, b"${1:+a\\}"),
            (PCRE2_ERROR_REPMISSINGBRACE, 8)
        );
        assert_eq!(
            failed(b"(a)", EXTENDED, b"\\g<x"),
            (PCRE2_ERROR_BADREPESCAPE, 4)
        );
        assert_eq!(
            failed(b"(a)", EXTENDED, b"\\g<1"),
            (PCRE2_ERROR_BADREPESCAPE, 4)
        );
        assert_eq!(
            failed(b"(a)", EXTENDED, b"\\g<2>"),
            (PCRE2_ERROR_NOSUBSTRING, 5)
        );
    }

    #[test]
    fn edge_cases_give_what_the_original_gives() {
        // An unknown name is an error unless it may stand for an unset group.
        assert_eq!(
            sub(b"(?<a>x)", b"x", 0, b"${b}"),
            Err((PCRE2_ERROR_NOSUBSTRING, 4))
        );
        // \g takes a name in angle brackets only.
        assert_eq!(
            sub(b"(?<a>x)", b"x", EXTENDED, b"\\g'a'"),
            Err((PCRE2_ERROR_BADREPESCAPE, 2))
        );
        // PCRE2_NOTEMPTY_ATSTART of the caller applies to every match, and
        // so to the one after an empty match too.
        let at_start = GLOBAL | PCRE2_NOTEMPTY_ATSTART;
        assert_eq!(sub(b"a*", b"ab", at_start, b"X"), done(2, b"XbX"));
        assert_eq!(sub(b"a*", b"bab", at_start, b"X"), done(2, b"bXbX"));
        assert_eq!(sub(b"x?", b"ab", at_start, b"X"), done(2, b"aXbX"));
        // A text in a forced case that just fits leaves room for the zero.
        assert_eq!(
            sized(b"(a+)", b"aaa", EXTENDED, b"\\U$1", 4),
            done(1, b"AAA")
        );
        let overflow = EXTENDED | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH;
        for size in [2, 3] {
            assert_eq!(
                sized(b"(a+)", b"aaa", EXTENDED, b"\\U$1", size),
                Err((PCRE2_ERROR_NOMEMORY, PCRE2_UNSET))
            );
            assert_eq!(
                sized(b"(a+)", b"aaa", overflow, b"\\U$1", size),
                Err((PCRE2_ERROR_NOMEMORY, 4))
            );
        }
    }

    #[test]
    fn a_buffer_that_is_too_small_can_give_the_needed_length() {
        let small = |options| sized(b"a", b"banana", options, b"long", 4).unwrap_err();
        assert_eq!(small(0), (PCRE2_ERROR_NOMEMORY, PCRE2_UNSET));
        assert_eq!(
            small(PCRE2_SUBSTITUTE_OVERFLOW_LENGTH),
            (PCRE2_ERROR_NOMEMORY, 10)
        );
        assert_eq!(
            small(GLOBAL | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH),
            (PCRE2_ERROR_NOMEMORY, 16)
        );
        // The zero at the end needs room too.
        assert_eq!(sized(b"a", b"a", 0, b"bcd", 4), done(1, b"bcd"));
        assert!(sized(b"a", b"a", 0, b"bcd", 3).is_err());
        assert!(sized(b"a", b"a", 0, b"bcd", 0).is_err());
    }

    #[test]
    fn a_quote_without_an_end_ends_with_its_replacement() {
        assert_eq!(
            sub(b"a", b"aa", GLOBAL | EXTENDED, b"x\\Q$1"),
            done(2, b"x$1x$1")
        );
    }

    #[test]
    fn a_partial_match_is_for_the_replacement_alone() {
        let only = PCRE2_SUBSTITUTE_REPLACEMENT_ONLY | PCRE2_PARTIAL_SOFT;
        assert_eq!(
            sub(b"a", b"a", PCRE2_PARTIAL_SOFT, b"x"),
            Err((PCRE2_ERROR_BADOPTION, PCRE2_UNSET))
        );
        assert_eq!(
            sub(b"ab", b"a", only, b"x$'"),
            Err((PCRE2_ERROR_PARTIAL, PCRE2_UNSET))
        );
        assert_eq!(sub(b"a(?=b)", b"ab", only, b"[$&]"), done(1, b"[a]"));
        assert_eq!(
            sub(b"a(?=b)", b"ab", only, b"[$']"),
            Err((PCRE2_ERROR_PARTIALSUBS, 3))
        );
        assert_eq!(
            sub(b"a(?=b)", b"ab", only, b"[$_]"),
            Err((PCRE2_ERROR_PARTIALSUBS, 3))
        );
    }

    /// A substitution that starts from a match in a match data.
    fn matched(
        code: &Code,
        subject: &[u8],
        offset: usize,
        options: u32,
        match_data: Option<&mut MatchData>,
    ) -> (i32, Vec<u8>) {
        let mut buffer = [0; 32];
        let mut length = 0;
        let rc = substitute(
            code,
            subject,
            offset,
            options | PCRE2_SUBSTITUTE_MATCHED,
            match_data,
            None,
            b"<$1>",
            &mut buffer,
            &mut length,
        );
        let text = if rc < 0 { &[][..] } else { &buffer[..length] };
        (rc, text.to_vec())
    }

    #[test]
    fn a_match_that_is_passed_in_is_the_first_to_be_replaced() {
        let code = compile(b"a(.)", 0, None).unwrap();
        let subject = b"abac".to_vec();
        let mut data = MatchData::from_pattern(&code);
        assert_eq!(match_pattern(&code, &subject, 0, 0, &mut data, None), 2);

        assert_eq!(
            matched(&code, &subject, 0, GLOBAL, Some(&mut data)),
            (2, b"<b><c>".to_vec())
        );
        // The match data of the caller is left alone.
        assert_eq!((data.rc(), data.ovector()), (2, &[0, 2, 1, 2][..]));

        let failed = |code: &Code, subject: &[u8], offset, options, data: &mut MatchData| {
            matched(code, subject, offset, options, Some(data)).0
        };
        let other = code.clone();
        assert_eq!(
            failed(&other, &subject, 0, 0, &mut data),
            PCRE2_ERROR_DIFFSUBSPATTERN
        );
        let copy = subject.clone();
        assert_eq!(
            failed(&code, &copy, 0, 0, &mut data),
            PCRE2_ERROR_DIFFSUBSSUBJECT
        );
        assert_eq!(
            failed(&code, &subject[..3], 0, 0, &mut data),
            PCRE2_ERROR_DIFFSUBSSUBJECT
        );
        assert_eq!(
            failed(&code, &subject, 1, 0, &mut data),
            PCRE2_ERROR_DIFFSUBSOFFSET
        );
        assert_eq!(
            failed(&code, &subject, 0, PCRE2_NOTEMPTY, &mut data),
            PCRE2_ERROR_DIFFSUBSOPTIONS
        );
        assert_eq!(matched(&code, &subject, 0, 0, None).0, PCRE2_ERROR_NULL);

        // A match that kept a copy of the subject is good for a subject
        // with the same text.
        let options = PCRE2_COPY_MATCHED_SUBJECT;
        assert_eq!(
            match_pattern(&code, &subject, 0, options, &mut data, None),
            2
        );
        assert_eq!(
            matched(&code, &copy, 0, options, Some(&mut data)),
            (1, b"<b>ac".to_vec())
        );
        assert_eq!(
            failed(&code, b"abab", 0, options, &mut data),
            PCRE2_ERROR_DIFFSUBSSUBJECT
        );

        // A failure to match replaces nothing, another error is passed on.
        let unmatched = b"xyz".to_vec();
        assert_eq!(match_pattern(&code, &unmatched, 0, 0, &mut data, None), -1);
        assert_eq!(
            matched(&code, &unmatched, 0, 0, Some(&mut data)),
            (0, b"xyz".to_vec())
        );
        assert_eq!(
            match_pattern(&code, &subject, 9, 0, &mut data, None),
            PCRE2_ERROR_BADOFFSET
        );
        assert_eq!(
            failed(&code, &subject, 9, 0, &mut data),
            PCRE2_ERROR_BADOFFSET
        );
    }

    #[test]
    fn a_match_data_of_the_caller_keeps_what_the_last_match_left() {
        let code = compile(b"a(.)", 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let mut buffer = [0; 32];
        let mut length = 0;
        let mut run = |replacement: &[u8], options, data: &mut MatchData| {
            let rc = substitute(
                &code,
                b"abac",
                0,
                options,
                Some(data),
                None,
                replacement,
                &mut buffer,
                &mut length,
            );
            (rc, length, buffer)
        };
        let (rc, length, buffer) = run(b"$1", 0, &mut data);
        assert_eq!((rc, &buffer[..length]), (1, &b"bac"[..]));
        assert_eq!((data.rc(), data.ovector()), (2, &[0, 2, 1, 2][..]));
        let (rc, length, _) = run(b"$", 0, &mut data);
        assert_eq!((rc, length), (PCRE2_ERROR_BADREPLACEMENT, 1));
        assert_eq!((data.rc(), data.ovector()), (2, &[0, 2, 1, 2][..]));
        // A global substitution ends with a match that fails.
        let (rc, length, buffer) = run(b"$1", PCRE2_SUBSTITUTE_GLOBAL, &mut data);
        assert_eq!((rc, &buffer[..length]), (2, &b"bc"[..]));
        assert_eq!(data.rc(), PCRE2_ERROR_NOMATCH);
    }

    #[test]
    fn a_case_change_copies_invalid_text_as_it_is() {
        // `\C` takes half of "é".
        let half =
            |replacement: &[u8]| sub(br"(*UTF)\C", "é".as_bytes(), GLOBAL | EXTENDED, replacement);
        assert_eq!(half(br"\U$0"), done(2, "é".as_bytes()));
        assert_eq!(half(br"\l$0"), done(2, "é".as_bytes()));
    }

    #[test]
    fn a_replacement_in_utf_mode_must_be_valid() {
        let code = compile(b"a", PCRE2_UTF, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let mut buffer = [0; 32];
        let mut length = 0;
        let mut run = |options, data: &mut MatchData| {
            let rc = substitute(
                &code,
                b"a",
                0,
                options,
                Some(data),
                None,
                b"x\xff",
                &mut buffer,
                &mut length,
            );
            (rc, length)
        };
        // The error leaves the last match in the match data.
        assert_eq!(match_pattern(&code, b"xxa", 0, 0, &mut data, None), 1);
        assert_eq!(run(0, &mut data), (PCRE2_ERROR_UTF8_ERR21, PCRE2_UNSET));
        assert_eq!((data.rc(), data.startchar()), (1, 2));
        assert_eq!(run(PCRE2_NO_UTF_CHECK, &mut data), (1, 2));
    }

    #[test]
    fn no_replacement_makes_a_panic() {
        let code = compile(b"(?<n>a)|(b)", 0, None).unwrap();
        let utf = compile(b"(?<n>a)|(b)", PCRE2_UTF, None).unwrap();
        let alphabet = b"${}:+\\QEUlug<*1n\xc3\xa9";
        let mut context = MatchContext::new();
        context.set_substitute_case_callout(Some(ascii_case_callout()));
        let mut buffer = [0; 12];
        let mut length = 0;
        let mut text = Vec::new();
        // Every string of up to four of the characters.
        for number in 0..alphabet.len().pow(4) {
            text.clear();
            let mut rest = number;
            while rest > 0 {
                text.push(alphabet[rest % alphabet.len()]);
                rest /= alphabet.len();
            }
            let overflow = GLOBAL | EXTENDED | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH;
            let unknown = EXTENDED | PCRE2_SUBSTITUTE_UNKNOWN_UNSET | PCRE2_NO_UTF_CHECK;
            for (code, options, context) in [
                (&code, overflow, None),
                (&utf, unknown, None),
                (&utf, overflow | PCRE2_NO_UTF_CHECK, Some(&context)),
            ] {
                let rc = substitute(
                    code,
                    b"ab\xc3",
                    0,
                    options,
                    None,
                    context,
                    &text,
                    &mut buffer,
                    &mut length,
                );
                assert!(rc <= 2, "{text:?} gives {rc}");
            }
        }
    }

    /// A substitution with a match context.
    fn with_context(
        pattern: &[u8],
        subject: &[u8],
        options: u32,
        replacement: &[u8],
        size: usize,
        context: &MatchContext,
    ) -> Result<(i32, Vec<u8>), (i32, usize)> {
        let code = compile(pattern, 0, None).unwrap();
        let mut buffer = vec![0xcd; size];
        let mut length = 0;
        let rc = substitute(
            &code,
            subject,
            0,
            options,
            None,
            Some(context),
            replacement,
            &mut buffer,
            &mut length,
        );
        if rc < 0 {
            return Err((rc, length));
        }
        Ok((rc, buffer[..length].to_vec()))
    }

    #[test]
    fn letters_take_the_forced_case() {
        let forced =
            |replacement: &[u8]| sub(b"(\\w+) (\\w+)", b"hello WORLD", EXTENDED, replacement);
        assert_eq!(forced(b"\\U$1\\E $1"), done(1, b"HELLO hello"));
        assert_eq!(forced(b"\\u$1 \\l$2"), done(1, b"Hello wORLD"));
        assert_eq!(forced(b"\\u\\L$2 \\l\\U$1"), done(1, b"World hELLO"));
        assert_eq!(forced(b"\\Ua$1\\LB$2\\Ec"), done(1, b"AHELLObworldc"));
        // \l and \u are for one character, also at the end of a text.
        assert_eq!(forced(b"${1:+\\u}x \\U"), done(1, b"X "));
        // The pairs need a character after them.
        assert_eq!(forced(b"\\l\\U"), done(1, b""));
        assert_eq!(forced(b"x\\l\\Ua"), done(1, b"xa"));
    }

    /// A case callout for the letters of ASCII. An upper case `s` and a
    /// lower case `K` take two letters, so that a text can grow.
    fn ascii_case_callout() -> SubstituteCaseCallout {
        Arc::new(|text: CaseText<'_, u8>, output: &mut [u8], to_case: i32| {
            let input = match text {
                CaseText::Apart(text) => text.to_vec(),
                CaseText::InPlace(range) => output[range].to_vec(),
            };
            let mut result = Vec::new();
            let mut upper = to_case != PCRE2_SUBSTITUTE_CASE_LOWER;
            for c in input {
                if c == b'!' {
                    return usize::MAX;
                }
                if upper && c == b's' {
                    result.extend(b"SS");
                } else if upper {
                    result.push(c.to_ascii_uppercase());
                } else if c == b'K' {
                    result.extend(b"kk");
                } else {
                    result.push(c.to_ascii_lowercase());
                }
                upper = to_case == PCRE2_SUBSTITUTE_CASE_UPPER;
            }
            if result.len() <= output.len() {
                output[..result.len()].copy_from_slice(&result);
            } else {
                output.fill(0xdc);
            }
            result.len()
        })
    }

    #[test]
    fn a_case_callout_changes_the_case_in_place_of_the_built_in_change() {
        let mut context = MatchContext::new();
        context.set_substitute_case_callout(Some(ascii_case_callout()));
        let called = |options, replacement: &[u8], size| {
            let pattern = b"(\\w+) (\\w+)";
            with_context(
                pattern,
                b"hello WORLD abc NO",
                options,
                replacement,
                size,
                &context,
            )
        };
        // Without the letter that grows, the callout does what the
        // built-in change does.
        for replacement in [
            &b"\\U$1\\E $1"[..],
            b"\\u$1 \\l$2",
            b"\\u\\L$2 \\l\\U$1",
            b"\\Ua$1\\LB$2\\Ec",
            b"${1:+\\u}x \\U",
            b"x\\l\\Ua$1\\E\\l\\LA$2",
            b"\\L${2:+\\U$1:no}Z",
        ] {
            let options = GLOBAL | EXTENDED;
            assert_eq!(
                called(options, replacement, 64),
                sub(
                    b"(\\w+) (\\w+)",
                    b"hello WORLD abc NO",
                    options,
                    replacement
                ),
                "{}",
                String::from_utf8_lossy(replacement)
            );
        }

        // A text that grows, as a whole and in its first character.
        assert_eq!(called(EXTENDED, b"\\Uyes", 64), done(1, b"YESS abc NO"));
        assert_eq!(called(EXTENDED, b"\\usay", 64), done(1, b"SSay abc NO"));
        assert_eq!(called(EXTENDED, b"\\u\\Lsay", 64), done(1, b"SSay abc NO"));
        assert_eq!(called(EXTENDED, b"\\l\\USas", 64), done(1, b"sASS abc NO"));
        assert_eq!(
            called(EXTENDED, b"a\\Ub!", 64),
            Err((PCRE2_ERROR_REPLACECASE, PCRE2_UNSET))
        );

        // A buffer that is too small is an error, or gives a length that
        // is enough. Once the text is gone, its length is a guess.
        let only = EXTENDED | PCRE2_SUBSTITUTE_REPLACEMENT_ONLY;
        let overflow = only | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH;
        assert_eq!(called(only, b"\\Uyes", 5), done(1, b"YESS"));
        assert_eq!(
            called(only, b"\\Uyes", 4),
            Err((PCRE2_ERROR_NOMEMORY, PCRE2_UNSET))
        );
        assert_eq!(
            called(overflow, b"\\Uyes", 4),
            Err((PCRE2_ERROR_NOMEMORY, 5))
        );
        assert_eq!(
            called(overflow, b"\\usay", 3),
            Err((PCRE2_ERROR_NOMEMORY, 5))
        );
        assert_eq!(
            called(overflow, b"\\Uyes", 2),
            Err((PCRE2_ERROR_NOMEMORY, 14))
        );

        // A first character that grows fits when the rest just fits
        // behind it. The answers are the ones of the original.
        assert_eq!(called(only, b"\\usay", 5), done(1, b"SSay"));
        assert_eq!(
            called(only, b"\\usay", 4),
            Err((PCRE2_ERROR_NOMEMORY, PCRE2_UNSET))
        );
        // When the first character does not fit, the rest is still
        // counted in full as it grows.
        assert_eq!(called(only, b"\\l\\UKss", 64), done(1, b"kkSSSS"));
        for size in [3, 4, 5] {
            assert_eq!(
                called(overflow, b"\\l\\UKss", size),
                Err((PCRE2_ERROR_NOMEMORY, 7))
            );
        }
        assert_eq!(
            called(overflow, b"\\l\\UKab", 4),
            Err((PCRE2_ERROR_NOMEMORY, 5))
        );
    }

    #[test]
    fn a_substitute_callout_can_cancel_a_substitution_and_stop() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let mut context = MatchContext::new();
        context.set_substitute_callout(Some(Arc::new(move |block: &SubstituteCalloutBlock| {
            let [start, end] = block.output_offsets;
            log.lock().unwrap().push((
                block.subscount,
                block.oveccount,
                block.input[block.ovector[0]..block.ovector[1]].to_vec(),
                block.output[start..end].to_vec(),
            ));
            match block.subscount {
                2 => 1,
                4 => -1,
                _ => 0,
            }
        })));
        let run =
            |options, size| with_context(b"a(.)", b"abacadaeaf", options, b"<$1>", size, &context);

        assert_eq!(run(GLOBAL, 64), done(4, b"<b>ac<d>aeaf"));
        let calls = seen.lock().unwrap().clone();
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[1], (2, 2, b"ac".to_vec(), b"<c>".to_vec()));
        assert_eq!(calls[3], (4, 2, b"ae".to_vec(), b"<e>".to_vec()));

        // Without the texts between the matches a cancelled match leaves
        // nothing.
        assert_eq!(
            run(GLOBAL | PCRE2_SUBSTITUTE_REPLACEMENT_ONLY, 64),
            done(4, b"<b><d>")
        );
        // After an overflow the callout is not called, and the length is
        // enough for either result of it.
        seen.lock().unwrap().clear();
        assert_eq!(
            run(GLOBAL | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH, 4),
            Err((PCRE2_ERROR_NOMEMORY, 16))
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_needed_length_with_a_callout_counts_the_longer_matched_text() {
        // Each replacement is shorter than its match, so after an overflow
        // the length is enough for the matches that a callout could keep.
        // The lengths are the ones of the original.
        let calls = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&calls);
        let mut context = MatchContext::new();
        context.set_substitute_callout(Some(Arc::new(move |_: &SubstituteCalloutBlock| {
            count.fetch_add(1, Ordering::Relaxed);
            0
        })));
        let overflow = GLOBAL | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH;
        for options in [overflow, overflow | PCRE2_SUBSTITUTE_REPLACEMENT_ONLY] {
            for (size, length, called) in [(4, 7, 4), (2, 9, 2)] {
                calls.store(0, Ordering::Relaxed);
                assert_eq!(
                    with_context(b"a(.)", b"abacadaeaf", options, b"$1", size, &context),
                    Err((PCRE2_ERROR_NOMEMORY, length)),
                    "size {size}, options {options:x}"
                );
                assert_eq!(calls.load(Ordering::Relaxed), called);
            }
        }
    }

    #[test]
    fn a_name_in_a_wide_replacement_ends_at_a_character_past_255() {
        // Without UTF a character past 255 is no word character.
        let pattern: Vec<u16> = "(?<a>x)".encode_utf16().collect();
        let code = compile(&pattern, 0, None).unwrap();
        let mut replacement: Vec<u16> = "\\g<a".encode_utf16().collect();
        replacement.extend([0x100, u16::from(b'>')]);
        let subject: Vec<u16> = "x".encode_utf16().collect();
        let mut buffer = vec![0u16; 16];
        let mut length = 0;
        let rc = substitute(
            &code,
            &subject,
            0,
            EXTENDED,
            None,
            None,
            &replacement,
            &mut buffer,
            &mut length,
        );
        assert_eq!((rc, length), (PCRE2_ERROR_BADREPESCAPE, 4));
    }

    /// What a substitution leaves behind.
    #[derive(Debug, PartialEq)]
    struct Outcome {
        rc: i32,
        length: usize,
        buffer: Vec<u8>,
        /// The return code and the offsets in the match data.
        data: (i32, Vec<usize>),
        /// The count, the pairs and the output offsets that each call of
        /// the substitute callout got.
        calls: Vec<(u32, u32, [usize; 2])>,
    }

    /// A substitution in a buffer of a size, by the scan of the
    /// replacement alone or with a plan, and the number of replacements
    /// that the plan made. The callout cancels the second substitution
    /// and makes the fourth the last.
    fn outcome(
        code: &Code,
        subject: &[u8],
        options: u32,
        replacement: &[u8],
        size: usize,
        (callout, scan): (bool, bool),
    ) -> (Outcome, usize) {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = Arc::clone(&calls);
        let mut context = MatchContext::new();
        if callout {
            context.set_substitute_callout(Some(Arc::new(
                move |block: &SubstituteCalloutBlock| {
                    let call = (block.subscount, block.oveccount, block.output_offsets);
                    log.lock().unwrap().push(call);
                    match block.subscount {
                        2 => 1,
                        4 => -1,
                        _ => 0,
                    }
                },
            )));
        }
        let mut data = MatchData::from_pattern(code);
        let mut buffer = vec![0xcd; size];
        let mut length = 0;
        plan::SCAN_ALWAYS.set(scan);
        plan::REPLAYS.set(0);
        let rc = substitute(
            code,
            subject,
            0,
            options,
            Some(&mut data),
            Some(&context),
            replacement,
            &mut buffer,
            &mut length,
        );
        plan::SCAN_ALWAYS.set(false);
        let calls = calls.lock().unwrap().clone();
        let outcome = Outcome {
            rc,
            length,
            buffer,
            data: (data.rc(), data.ovector().to_vec()),
            calls,
        };
        (outcome, plan::REPLAYS.get())
    }

    #[test]
    fn a_plan_gives_what_the_scan_gives() {
        let plain = compile(b"(a)|(b)(c)?", 0, None).unwrap();
        let utf = compile(r"(a)|(b)(\x{e7})?".as_bytes(), PCRE2_UTF, None).unwrap();
        let cases = [
            (&plain, &b"a bc b a-bc"[..]),
            (&utf, "a b\u{e7} b a-b\u{e7}".as_bytes()),
        ];
        let replacements: [&[u8]; 22] = [
            b"",
            b"cat",
            b"$2$1",
            b"<$1>",
            b"[$&]$0",
            b"a$$b$$",
            b"${2}.${1}",
            b"$3|$2|$1",
            b"$003${02}",
            "\u{e9}$2\u{20ac}$$".as_bytes(),
            // Eight items, which is the most, and nine.
            b"$2$2$2$2$2$2$2$2",
            b"$2$2$2$2$2$2$2$2.",
            // Groups above the highest one.
            b"$4",
            b"-$2$12",
            b"${9}",
            // What the scan refuses or handles in its own way.
            b"$2$",
            b"$2${2",
            b"$2$n",
            b"$2$+$_",
            b"$2${*MARK}",
            // Not UTF.
            b"\xff$2\xc3",
            b"\xc3$2",
        ];
        let flags = [
            PCRE2_SUBSTITUTE_OVERFLOW_LENGTH,
            PCRE2_SUBSTITUTE_UNSET_EMPTY,
            PCRE2_SUBSTITUTE_UNKNOWN_UNSET,
            PCRE2_SUBSTITUTE_REPLACEMENT_ONLY,
            PCRE2_NO_UTF_CHECK,
        ];
        let mut replays = 0;
        for (code, subject) in cases {
            for replacement in replacements {
                for bits in 0..1 << flags.len() {
                    let chosen = flags.iter().enumerate();
                    let options = chosen
                        .filter(|(index, _)| bits >> index & 1 != 0)
                        .fold(GLOBAL, |options, (_, flag)| options | flag);
                    for size in 0..24 {
                        for callout in [false, true] {
                            let run = |scan| {
                                outcome(code, subject, options, replacement, size, (callout, scan))
                            };
                            let (scanned, none) = run(true);
                            let (planned, count) = run(false);
                            assert_eq!(none, 0);
                            assert_eq!(
                                planned, scanned,
                                "{replacement:?} with {options:#x} in {size}"
                            );
                            replays += count;
                        }
                    }
                }
            }
        }
        assert!(replays > 10_000, "{replays}");

        // A plan is made for the second match of a global substitution
        // whose replacement has up to eight plain items.
        let unset_empty = GLOBAL | PCRE2_SUBSTITUTE_UNSET_EMPTY;
        let count = |(code, subject): (&Code, &[u8]), options, replacement: &[u8]| {
            let (outcome, count) = outcome(code, subject, options, replacement, 64, (false, false));
            (outcome.rc, count)
        };
        assert_eq!(count(cases[0], unset_empty, b"$2$1"), (5, 4));
        assert_eq!(count(cases[0], unset_empty, b"$2$2$2$2$2$2$2$2"), (5, 4));
        assert_eq!(count(cases[0], unset_empty, b"$2$2$2$2$2$2$2$2."), (5, 0));
        assert_eq!(count(cases[0], unset_empty, b"$2$+"), (5, 0));
        assert_eq!(
            count(
                cases[0],
                unset_empty | PCRE2_SUBSTITUTE_UNKNOWN_UNSET,
                b"$4"
            ),
            (5, 0)
        );
        assert_eq!(count(cases[0], unset_empty | EXTENDED, b"$2$1"), (5, 0));
        let literal = unset_empty | PCRE2_SUBSTITUTE_LITERAL;
        assert_eq!(count(cases[0], literal, b"$2$1"), (5, 0));
        assert_eq!(
            count(cases[0], PCRE2_SUBSTITUTE_UNSET_EMPTY, b"$2$1"),
            (1, 0)
        );
        // In UTF mode the replacement must be checked.
        let text = "\u{e9}$2".as_bytes();
        assert_eq!(count(cases[1], unset_empty, text), (5, 4));
        assert_eq!(
            count(cases[1], unset_empty | PCRE2_NO_UTF_CHECK, text),
            (5, 0)
        );
        // An error of a group in a later match comes from the plan, with
        // the offset after the reference.
        let (later, replays) = outcome(&plain, b"bc b", GLOBAL, b"<$2$3>", 64, (false, false));
        assert_eq!((later.rc, later.length, replays), (PCRE2_ERROR_UNSET, 5, 1));
    }

    /// A substitution of `#` for the matches of a pattern with compile
    /// options, from a start offset and with a match context.
    fn marked(
        compile_options: u32,
        pattern: &[u8],
        subject: &[u8],
        start_offset: usize,
        options: u32,
        context: Option<&MatchContext>,
    ) -> Result<(i32, Vec<u8>), i32> {
        let code = compile(pattern, compile_options, None).unwrap();
        let mut buffer = vec![0xcd; 64];
        let mut length = 0;
        let rc = substitute(
            &code,
            subject,
            start_offset,
            options,
            None,
            context,
            b"#",
            &mut buffer,
            &mut length,
        );
        if rc < 0 {
            return Err(rc);
        }
        Ok((rc, buffer[..length].to_vec()))
    }

    #[test]
    fn every_match_of_a_substitution_starts_like_a_match_of_its_own() {
        const I: u32 = PCRE2_CASELESS;
        const M: u32 = PCRE2_MULTILINE;
        const UTF: u32 = PCRE2_UTF;
        const NOTBOL: u32 = GLOBAL | PCRE2_NOTBOL;
        const NOTEMPTY: u32 = GLOBAL | PCRE2_NOTEMPTY;
        const ANCHORED: u32 = GLOBAL | PCRE2_ANCHORED;
        // The counts and the results are those of the original. The
        // matches of one substitution find their starts in the ways that
        // the patterns allow, and an empty match changes the options of
        // the match after it.
        type Case<'a> = (u32, &'a [u8], &'a [u8], u32, i32, &'a [u8]);
        let cases: &[Case] = &[
            (0, b"a", b"banana", GLOBAL, 3, b"b#n#n#"),
            (0, b"a", b"banana", ANCHORED, 0, b"banana"),
            (I, b"a", b"bAnana", GLOBAL, 3, b"b#n#n#"),
            (I, b"\xe9", b"\xc9 \xe9 e", GLOBAL, 1, b"\xc9 # e"),
            (I | PCRE2_UCP, b"\xe9", b"\xc9 \xe9 e", GLOBAL, 2, b"# # e"),
            (0, b"[ab]x", b"ax bx cx ab", GLOBAL, 2, b"# # cx ab"),
            (0, b"[ab]x", b"ax bx cx ab", ANCHORED, 1, b"# bx cx ab"),
            (0, br"\d+", b"a1b22c333", GLOBAL, 3, b"a#b#c#"),
            (M, b"^a", b"a\nab\nba\na", GLOBAL, 3, b"#\n#b\nba\n#"),
            (M, b"^a", b"a\nab\nba\na", NOTBOL, 2, b"a\n#b\nba\n#"),
            (M, b"^", b"a\nb\r\nc\n", GLOBAL, 3, b"#a\n#b\r\n#c\n"),
            (M, b"^", b"a\nb\r\nc\n", NOTEMPTY, 0, b"a\nb\r\nc\n"),
            (M, b"$", b"a\nb\r\nc\n", GLOBAL, 4, b"a#\nb\r#\nc#\n#"),
            (
                M,
                b"(*CRLF)$",
                b"a\nb\r\nc\r\n",
                GLOBAL,
                3,
                b"a\nb#\r\nc#\r\n#",
            ),
            (
                M,
                b"(*ANYCRLF)^",
                b"a\rb\r\nc\n",
                GLOBAL,
                3,
                b"#a\r#b\r\n#c\n",
            ),
            (0, b"(*LF)(?m)^b", b"a\nb\rb\nb", GLOBAL, 2, b"a\n#\rb\n#"),
            (PCRE2_FIRSTLINE, b"a", b"aba\naa", GLOBAL, 2, b"#b#\naa"),
            (0, b"a.*z", b"az a-z b az", GLOBAL, 1, b"#"),
            (0, b"^a", b"aaa", GLOBAL, 1, b"#aa"),
            (0, b"^a", b"aaa", NOTBOL, 0, b"aaa"),
            (0, br"\Ga", b"aaab a", GLOBAL, 3, b"###b a"),
            (0, b"a*", b"baac", GLOBAL, 4, b"#b##c#"),
            (0, b"a*", b"baac", NOTEMPTY, 1, b"b#c"),
            (0, b"a*", b"baac", ANCHORED, 1, b"#baac"),
            (0, b"a*?", b"baac", GLOBAL, 7, b"#b#####c#"),
            (0, b"a*?", b"baac", NOTEMPTY, 2, b"b##c"),
            (0, br"\b", b"ab cd", GLOBAL, 4, b"#ab# #cd#"),
            (0, b"(?=a)", b"banana", GLOBAL, 3, b"b#an#an#a"),
            (0, b"", b"abc", GLOBAL, 4, b"#a#b#c#"),
            (0, b"x*", b"", GLOBAL, 1, b"#"),
            (0, b"(*NOTEMPTY)a*", b"baac", GLOBAL, 1, b"b#c"),
            (0, b"(*NOTEMPTY_ATSTART)a*", b"baac", GLOBAL, 2, b"b#c#"),
            (0, br"a\Kb|", b"abab", GLOBAL, 3, b"a#a##"),
            (0, br"a\Kb|", b"abab", NOTEMPTY, 2, b"a#a#"),
            (0, br"(?<=a)b", b"abab b", GLOBAL, 2, b"a#a# b"),
            (0, b"(?:a|b)+?c", b"abc bac c ac", GLOBAL, 3, b"# # c #"),
            (0, b"(*COMMIT)a", b"baa", GLOBAL, 2, b"b##"),
            (0, b"b(*SKIP)c|a", b"abab", GLOBAL, 2, b"#b#b"),
            (PCRE2_DOTALL, b".", b"a\nb", GLOBAL, 3, b"###"),
        ];
        for &(compile_options, pattern, subject, options, count, text) in cases {
            assert_eq!(
                marked(compile_options, pattern, subject, 0, options, None),
                Ok((count, text.to_vec())),
                "{:?}",
                (pattern, options)
            );
        }

        // The subject is checked for UTF by the first match alone.
        let accents = "\u{e9}t\u{e9} \u{c9}".as_bytes();
        let utf: &[Case] = &[
            (UTF, br"\x{e9}", accents, GLOBAL, 2, "#t# \u{c9}".as_bytes()),
            (UTF | I, br"\x{e9}", accents, GLOBAL, 3, b"#t# #"),
            (
                UTF | I,
                br"\x{e9}",
                accents,
                ANCHORED,
                1,
                "#t\u{e9} \u{c9}".as_bytes(),
            ),
            (UTF, br"\X", "e\u{301}a\u{e9}".as_bytes(), GLOBAL, 3, b"###"),
            (
                UTF,
                b"",
                "\u{e9}\u{20ac}".as_bytes(),
                GLOBAL,
                3,
                "#\u{e9}#\u{20ac}#".as_bytes(),
            ),
            (
                UTF | PCRE2_UCP | I,
                br"\x{17f}",
                "s S \u{17f}".as_bytes(),
                GLOBAL,
                3,
                b"# # #",
            ),
        ];
        for &(compile_options, pattern, subject, options, count, text) in utf {
            assert_eq!(
                marked(compile_options, pattern, subject, 0, options, None),
                Ok((count, text.to_vec())),
                "{:?}",
                (pattern, options)
            );
        }
    }

    /// A match context with one of its limits set.
    fn limited(set: fn(&mut MatchContext, u32) -> i32, limit: u32) -> MatchContext {
        let mut context = MatchContext::new();
        set(&mut context, limit);
        context
    }

    #[test]
    fn a_limit_that_a_later_match_reaches_ends_the_substitution() {
        // The errors are those of the original. The first match stays
        // within each limit, as the substitution of one match shows.
        let busy: &[u8] = b"a a bbbbbbbbbbbbbbbbbbbbbbbbbbd a";
        let first = Ok((1, b"# a bbbbbbbbbbbbbbbbbbbbbbbbbbd a".to_vec()));
        let slow: &[u8] = b"a|(?:b+)+c";
        let deep: &[u8] = b"a|(?:b)+c";
        for (pattern, context, error) in [
            (
                slow,
                limited(MatchContext::set_match_limit, 500),
                PCRE2_ERROR_MATCHLIMIT,
            ),
            (
                deep,
                limited(MatchContext::set_depth_limit, 5),
                PCRE2_ERROR_DEPTHLIMIT,
            ),
            (
                deep,
                limited(MatchContext::set_heap_limit, 1),
                PCRE2_ERROR_HEAPLIMIT,
            ),
        ] {
            assert_eq!(marked(0, pattern, busy, 0, 0, Some(&context)), first);
            assert_eq!(
                marked(0, pattern, busy, 0, GLOBAL, Some(&context)),
                Err(error)
            );
        }
        for (set, error) in [
            (
                MatchContext::set_match_limit as fn(&mut MatchContext, u32) -> i32,
                PCRE2_ERROR_MATCHLIMIT,
            ),
            (MatchContext::set_depth_limit, PCRE2_ERROR_DEPTHLIMIT),
            (MatchContext::set_heap_limit, PCRE2_ERROR_HEAPLIMIT),
        ] {
            let context = limited(set, 0);
            for options in [0, GLOBAL] {
                assert_eq!(
                    marked(0, deep, busy, 0, options, Some(&context)),
                    Err(error)
                );
            }
        }
    }

    #[test]
    fn a_heap_limit_below_one_frame_is_an_error_after_those_of_the_arguments() {
        // The errors are those of the original, which finds the one of the
        // heap limit after it has checked the options, the start offset,
        // the offset limit and the subject, `pcre2_match()`.
        let tight = limited(MatchContext::set_heap_limit, 0);
        let deep: &[u8] = b"a|(?:b)+c";
        let run = |compile_options, subject: &[u8], start_offset, options| {
            marked(
                compile_options,
                deep,
                subject,
                start_offset,
                options,
                Some(&tight),
            )
        };
        assert_eq!(run(0, b"a a", 0, GLOBAL), Err(PCRE2_ERROR_HEAPLIMIT));
        assert_eq!(run(0, b"a a", 4, GLOBAL), Err(PCRE2_ERROR_BADOFFSET));
        assert_eq!(
            run(0, b"a a", 0, GLOBAL | PCRE2_LITERAL),
            Err(PCRE2_ERROR_BADOPTION)
        );
        for subject in [&b"a \xff b"[..], b"a a \xff b"] {
            assert_eq!(
                run(PCRE2_UTF, subject, 0, GLOBAL),
                Err(PCRE2_ERROR_UTF8_ERR21)
            );
        }
        assert_eq!(
            run(PCRE2_UTF, b"a \xff b", 0, GLOBAL | PCRE2_NO_UTF_CHECK),
            Err(PCRE2_ERROR_HEAPLIMIT)
        );
        let mut both = limited(MatchContext::set_heap_limit, 0);
        both.set_offset_limit(3);
        assert_eq!(
            marked(0, deep, b"a a", 0, GLOBAL, Some(&both)),
            Err(PCRE2_ERROR_BADOFFSETLIMIT)
        );
        // A bad subject is the error before a match limit as well.
        let slow = limited(MatchContext::set_match_limit, 500);
        assert_eq!(
            marked(
                PCRE2_UTF,
                b"a|(?:b+)+c",
                b"a \xff bbbbd",
                0,
                GLOBAL,
                Some(&slow)
            ),
            Err(PCRE2_ERROR_UTF8_ERR21)
        );
        // An offset limit of the context stops the later matches.
        let mut limit = MatchContext::new();
        limit.set_offset_limit(2);
        assert_eq!(
            marked(
                PCRE2_USE_OFFSET_LIMIT,
                b"a",
                b"aaaa",
                0,
                GLOBAL,
                Some(&limit)
            ),
            Ok((3, b"###a".to_vec()))
        );
    }

    #[test]
    fn the_limits_of_the_context_are_read_for_each_match() {
        use std::cell::Cell;
        // The context is read at the start of a substitution, and then for
        // each match and after each match. A callout of the original that
        // changes a limit after the first substitution makes the second
        // match fail with the error of that limit.
        let code = compile(b"a", 0, None).unwrap();
        let loose = MatchContext::new();
        let run = |strict: &MatchContext, is_strict: &dyn Fn(u32) -> bool| {
            let reads = Cell::new(0);
            let context = || {
                reads.set(reads.get() + 1);
                Some(if is_strict(reads.get()) {
                    strict
                } else {
                    &loose
                })
            };
            let mut buffer = [0xcd; 16];
            let mut length = 0;
            let rc = substitute_live(
                &code,
                b"a a a a",
                0,
                GLOBAL,
                None::<&mut MatchData>,
                &context,
                b"#",
                &mut buffer,
                &mut length,
                &Heap,
            );
            if rc < 0 {
                return Err(rc);
            }
            Ok((rc, buffer[..length].to_vec(), reads.get()))
        };
        for (set, error) in [
            (
                MatchContext::set_match_limit as fn(&mut MatchContext, u32) -> i32,
                PCRE2_ERROR_MATCHLIMIT,
            ),
            (MatchContext::set_depth_limit, PCRE2_ERROR_DEPTHLIMIT),
            (MatchContext::set_heap_limit, PCRE2_ERROR_HEAPLIMIT),
        ] {
            let strict = limited(set, 0);
            // From the second match on, and for the third match alone.
            assert_eq!(run(&strict, &|read| read >= 4), Err(error));
            assert_eq!(run(&strict, &|read| read == 6), Err(error));
            // The reads between the matches set no limit for a match.
            assert_eq!(
                run(&strict, &|read| read % 2 == 1),
                Ok((4, b"# # # #".to_vec(), 10))
            );
        }
    }
}
