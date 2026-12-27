//! The first pass over a pattern. After `parse_regex()` and its helpers in
//! pcre2_compile.c.
//!
//! The pass turns the pattern into a vector of 32-bit values, the parsed
//! pattern. Escapes are interpreted and comments are removed. The code
//! generator works from the parsed pattern.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::byte_view::ByteView;
use super::errors::*;
use super::escape::{
    check_escape, read_repeat_counts, ESC_b, ESC_d, ESC_g, ESC_h, ESC_k, ESC_p, ESC_s, ESC_ub,
    ESC_v, ESC_w, Repeat, ESC_C, ESC_D, ESC_H, ESC_N, ESC_P, ESC_R, ESC_S, ESC_V, ESC_W, ESC_X,
    MAX_GROUP_NUMBER,
};
use super::meta::*;
use super::parse_memory::{NameList, ParseMemory, Parsed};
use super::CompileBlock;
use crate::code_unit::CodeUnit;
use crate::code_unit::{forward_char, get_char_inc};
use crate::consts::*;
use crate::internal::{CTYPE_LCLETTER, CTYPE_SPACE, PCRE2_DUPCAPUSED, PCRE2_JCHANGED};
use crate::levels::{with_levels, Levels};
use crate::memory::{Heap, Memory};

/// The character NEL, which is white space in a pattern in extended mode.
pub(super) const CHAR_NEL: u32 = 0x85;

/// The options that can change inside a pattern and are tracked during the
/// pass. Some, like PCRE2_EXTENDED, act in the pass only. The others are
/// needed to restore them at the end of a group.
const PARSE_TRACKED_OPTIONS: u32 = PCRE2_CASELESS
    | PCRE2_DOTALL
    | PCRE2_DUPNAMES
    | PCRE2_EXTENDED
    | PCRE2_EXTENDED_MORE
    | PCRE2_MULTILINE
    | PCRE2_NO_AUTO_CAPTURE
    | PCRE2_UNGREEDY;

const PARSE_TRACKED_EXTRA_OPTIONS: u32 = PCRE2_EXTRA_CASELESS_RESTRICT
    | PCRE2_EXTRA_ASCII_BSD
    | PCRE2_EXTRA_ASCII_BSS
    | PCRE2_EXTRA_ASCII_BSW
    | PCRE2_EXTRA_ASCII_DIGIT
    | PCRE2_EXTRA_ASCII_POSIX;

/// The capture count starts again in every branch of the group.
const NSF_RESET: u16 = 0x0001;
/// The group is a condition that is an assertion.
pub(super) const NSF_CONDASSERT: u16 = 0x0002;
/// The group is an atomic script run, which needs two closing items.
pub(super) const NSF_ATOMICSR: u16 = 0x0004;

/// The number of blocks that the nest stack has room for. The original
/// keeps the stack in its workspace of 3000 links, in blocks of 16 bytes,
/// so the 32-bit library has room for twice as many.
const fn nest_stack_size<U: CodeUnit>() -> usize {
    3000 * U::LINK_SIZE * (U::WIDTH as usize / 8) / 16
}

/// The count of blocks in one array of the nest stack. Six arrays have
/// room for all the blocks that the workspace of the original has in any
/// width, and most patterns need one.
pub(super) const NEST_ARRAY: usize = 128;

/// The nest stack. The original keeps it in its workspace on the machine
/// stack. Here it takes the machine stack by the count of blocks that the
/// pattern can need, see `most_nests`, and asks the caller for no memory.
pub(super) type Nests<'n, M> = Levels<'n, NestSave, M, NEST_ARRAY>;

/// What is remembered for a group that changes options or resets the
/// capture count, `nest_save` of the original.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct NestSave {
    nest_depth: u16,
    reset_group: u16,
    max_group: u16,
    flags: u16,
    options: u32,
    xoptions: u32,
}

/// The state of the pass over a pattern.
pub(super) struct Parser<'a, 'b, 'n, U: CodeUnit = u8, M: Memory = Heap> {
    pub(super) cb: &'b mut CompileBlock<'a, U>,
    /// The pattern as code units below 256, `CompileBlock::pattern`.
    pub(super) pattern: ByteView<'a, U>,
    /// The pattern itself, from which characters are read.
    pub(super) upattern: &'a [U],
    /// The position in the pattern.
    pub(super) ptr: usize,
    pub(super) options: u32,
    pub(super) xoptions: u32,
    pub(super) utf: bool,
    pub(super) auto_callout: bool,
    pub(super) parsed: Parsed<'a>,
    /// The groups with names so far, `cb->named_groups` of the original.
    pub(super) names: NameList<'a, M>,
    /// The index of the last callout in the parsed pattern.
    pub(super) previous_callout: Option<usize>,
    /// The item before can take a quantifier.
    pub(super) okquantifier: bool,
    /// The code of the quantifier that was added last, or zero when the
    /// item before is no quantifier.
    pub(super) meta_quantifier: u32,
    /// The count of items for which a callout is not managed, because a
    /// callout of the pattern stands before them.
    pub(super) after_manual_callout: i32,
    /// Inside \Q...\E.
    pub(super) inescq: bool,
    /// The count of open groups.
    pub(super) nest_depth: u16,
    nests: &'b mut Nests<'n, M>,
    /// Inside the name of a verb.
    pub(super) inverbname: bool,
    /// The index in the parsed pattern of the length of a verb name.
    pub(super) verblengthptr: usize,
    /// The position in the pattern at which a verb name starts.
    pub(super) verbnamestart: usize,
    /// The index in the parsed pattern at which the last verb starts.
    pub(super) verbstartptr: usize,
    /// The verb that follows the mark made of its name, or zero.
    pub(super) add_after_mark: u32,
    /// The index in the parsed pattern at which the current item starts.
    this_parsed_item: Option<usize>,
    /// The index in the parsed pattern at which the item before starts.
    prev_parsed_item: Option<usize>,
    /// Above zero when the next item must be the assertion of a condition.
    /// It is 2 after `(?(` and one less after a callout.
    pub(super) expect_cond_assert: i32,
    /// The value of `expect_cond_assert` for the current item.
    pub(super) prev_expect_cond_assert: i32,
}

impl<U: CodeUnit, M: Memory> Parser<'_, '_, '_, U, M> {
    /// The character types of the code unit at a position, from the
    /// tables. A unit above 255 has none, as `MAX_255` keeps it out of the
    /// tables in the original, whatever the tables say about the 0x80 that
    /// stands for it in the byte view of the pattern.
    pub(super) fn ctype_at(&self, at: usize) -> u8 {
        match self.upattern.get(at).map(|unit| unit.to_u32()) {
            Some(c) if c < 256 => self.cb.ctypes[c as usize],
            _ => 0,
        }
    }

    /// Adds a literal character, which can be quantified. `PARSED_LITERAL`.
    pub(super) fn literal(&mut self, c: u32) {
        self.push_char(c);
        self.okquantifier = true;
    }

    /// Adds a character. Only in 32 bits a character can reach the values
    /// of the meta items, and then `META_BIGVALUE` comes first.
    pub(super) fn push_char(&mut self, c: u32) {
        if c >= META_END {
            self.parsed.push(META_BIGVALUE);
        }
        self.parsed.push(c);
    }

    /// Stores an offset into the pattern in the parsed pattern.
    pub(super) fn put_offset(&mut self, offset: usize) {
        self.parsed.push((offset as u64 >> 32) as u32);
        self.parsed.push(offset as u32);
    }

    /// Records the length of the previous item in the callout before it, and
    /// sets up an automatic callout when they are enabled. Two automatic
    /// callouts in a row are avoided. They would arise for an item that adds
    /// nothing to the parsed pattern.
    fn manage_callouts(&mut self, ptr: usize) {
        if let Some(callout) = self.previous_callout {
            self.parsed[callout + 2] = (ptr as u32).wrapping_sub(self.parsed[callout + 1]);
        }
        if !self.auto_callout {
            self.previous_callout = None;
            return;
        }
        let callout = match self.previous_callout {
            Some(callout)
                if callout + 4 == self.parsed.len() && self.parsed[callout + 3] == 255 =>
            {
                callout
            }
            _ => {
                let callout = self.parsed.len();
                self.parsed.extend([META_CALLOUT_NUMBER, 0, 0, 255]);
                callout
            }
        };
        self.parsed[callout + 1] = ptr as u32;
        self.previous_callout = Some(callout);
    }

    /// Manages the callouts for an item at a position, unless a callout of
    /// the pattern stands before the item. Returns whether it did.
    fn callouts_unless_manual(&mut self, ptr: usize) -> bool {
        let managed = self.after_manual_callout <= 0;
        if managed {
            self.manage_callouts(ptr);
        }
        self.after_manual_callout = self.after_manual_callout.saturating_sub(1);
        managed
    }

    /// Adds \d, \D, \s, \S, \w or \W. With PCRE2_UCP they stand for Unicode
    /// properties unless an option keeps the escape to ASCII.
    pub(super) fn handle_escdsw(&mut self, escape: i32) {
        let ascii_option = match escape {
            ESC_D | ESC_d => PCRE2_EXTRA_ASCII_BSD,
            ESC_S | ESC_s => PCRE2_EXTRA_ASCII_BSS,
            _ => PCRE2_EXTRA_ASCII_BSW,
        };
        if self.options & PCRE2_UCP == 0 || self.xoptions & ascii_option != 0 {
            self.parsed.push(META_ESCAPE + escape as u32);
        } else {
            self.push_ucp_escdsw(escape);
        }
    }

    /// Handles an invalid escape. It is an error, or the character after the
    /// backslash is taken as a literal when the caller asks for that.
    /// `after_backslash` is the position after the backslash.
    pub(super) fn escape_failed(&mut self, after_backslash: usize, code: i32) -> Result<(), i32> {
        if self.xoptions & PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL == 0 {
            return Err(code);
        }
        self.ptr = after_backslash;
        let c = if self.ptr >= self.pattern.len() {
            u32::from(b'\\')
        } else {
            get_char_inc(self.upattern, &mut self.ptr, self.utf)
        };
        self.literal(c);
        Ok(())
    }

    /// Handles an escape sequence in the main part of a pattern. The
    /// position is after the backslash.
    fn escape_item(&mut self) -> Result<(), i32> {
        let after_backslash = self.ptr;
        let (escape, c) = match check_escape(
            self.upattern,
            &mut self.ptr,
            self.options,
            self.xoptions,
            self.cb.bracount,
            false,
            Some(&mut self.cb.external_flags),
        ) {
            Ok(found) => found,
            Err(code) => return self.escape_failed(after_backslash, code),
        };

        // A data escape or a literal character.
        if escape == 0 {
            self.literal(c);
            return Ok(());
        }

        // A back reference. The offset is kept for the message about a
        // reference to a group that does not exist. A reference to a group
        // below 10 may be two characters long, so it has no room for the
        // offset in the parsed pattern. The offsets of the first such
        // references are kept apart.
        if escape < 0 {
            // php-pcre: 10.44 keeps the offset of the reference's last
            // character (`ptr - cb->start_pattern - 1`).
            let offset = self.ptr - 1;
            let group = (-escape - 1) as u32;
            self.parsed.push(META_BACKREF | group);
            if group < 10 {
                let first = &mut self.cb.small_ref_offset[group as usize];
                if *first == PCRE2_UNSET {
                    *first = offset;
                }
            } else {
                self.put_offset(offset);
            }
            self.okquantifier = true;
            return Ok(());
        }

        match escape {
            ESC_C => {
                if self.options & PCRE2_NEVER_BACKSLASH_C != 0 {
                    return self.escape_failed(after_backslash, ERR83);
                }
                self.okquantifier = true;
                self.parsed.push(META_ESCAPE + escape as u32);
            }

            // \u{ that is no hex escape, in the mode of
            // PCRE2_EXTRA_ALT_BSUX. It stands for the two literal
            // characters.
            ESC_ub => {
                self.parsed.push(u32::from(b'u'));
                self.literal(u32::from(b'{'));
            }

            ESC_X | ESC_H | ESC_h | ESC_N | ESC_R | ESC_V | ESC_v => {
                self.okquantifier = true;
                self.parsed.push(META_ESCAPE + escape as u32);
            }

            // Escapes that may change in UCP mode.
            ESC_d | ESC_D | ESC_s | ESC_S | ESC_w | ESC_W => {
                self.okquantifier = true;
                self.handle_escdsw(escape);
            }

            // A Unicode property.
            ESC_P | ESC_p => {
                let property = match self.get_ucp() {
                    Ok(property) => property,
                    Err(code) => return self.escape_failed(after_backslash, code),
                };
                self.push_found_property(escape, property);
                self.okquantifier = true;
            }

            // \k is a back reference by name. \g with quotes or angle
            // brackets is a subroutine call, and with braces it is a
            // reference.
            ESC_g | ESC_k => return self.reference_escape(escape, after_backslash),

            // \A, \B, \b, \G, \K, \Z and \z cannot be quantified.
            _ => self.parsed.push(META_ESCAPE + escape as u32),
        }
        Ok(())
    }

    /// Counts one more open group. The count has 16 bits and wraps as in
    /// the original, so that a pattern with 65536 open groups passes this
    /// pass as balanced and fails in a later one, with the error of the
    /// original.
    pub(super) fn enter_group(&mut self) {
        self.nest_depth = self.nest_depth.wrapping_add(1);
        self.cb.nest_max = self.cb.nest_max.max(self.nest_depth);
    }

    /// Puts a block for the current group on the nest stack. It keeps the
    /// options that the closing parenthesis restores.
    pub(super) fn save_nest(&mut self, flags: u16, groups: u16) -> Result<(), i32> {
        if self.nests.len() >= nest_stack_size::<U>() {
            return Err(ERR84);
        }
        let nest = NestSave {
            nest_depth: self.nest_depth,
            reset_group: groups,
            max_group: groups,
            flags,
            options: self.options & PARSE_TRACKED_OPTIONS,
            xoptions: self.xoptions & PARSE_TRACKED_EXTRA_OPTIONS,
        };
        // The arrays of the stack have room for every block that the
        // limit above lets through, so this asks for no memory.
        self.nests.push(nest).map_err(|_| ERR21)
    }

    /// Handles an opening parenthesis. The position is after it.
    fn open_parenthesis(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        let end = pattern.len();
        if self.ptr >= end {
            return Err(ERR14);
        }

        // Without a question mark it is a capture group, a verb or an
        // assertion with a name.
        if pattern[self.ptr] != b'?' {
            if pattern[self.ptr] != b'*' {
                // A capture group, or a plain group when automatic captures
                // are switched off.
                // The original counts the open group, lets the count wrap
                // and then checks the number of the group. So the limit of
                // the capture groups comes before a nesting that does not
                // fit into the count.
                let capture = self.options & PCRE2_NO_AUTO_CAPTURE == 0;
                if capture && self.cb.bracount >= MAX_GROUP_NUMBER {
                    return Err(ERR97);
                }
                self.enter_group();
                if capture {
                    self.cb.bracount += 1;
                    self.parsed.push(META_CAPTURE | self.cb.bracount);
                } else {
                    self.parsed.push(META_NOCAPTURE);
                }
                return Ok(());
            }

            // Nothing is done for (* at the end of the pattern or before a
            // closing parenthesis. The asterisk then gives the error for a
            // quantifier without an item.
            if end - self.ptr <= 1 || pattern[self.ptr + 1] == b')' {
                return Ok(());
            }

            // An assertion in the alphabetic form starts with a lower case
            // letter.
            if self.ctype_at(self.ptr + 1) & CTYPE_LCLETTER != 0 {
                return self.alpha_assertion();
            }
            return self.verb();
        }

        // An item that starts with (?. What follows tells its kind.
        self.ptr += 1;
        if self.ptr >= end {
            return Err(ERR14);
        }
        match pattern[self.ptr] {
            // php-pcre: 10.44 has no extended class of Perl, (?[...]); the
            // bracket is an unknown option letter there.
            b'[' => Err(ERR11),
            b'>' => self.atomic_group(),
            b'=' => self.lookahead(META_LOOKAHEAD),
            b'*' => self.lookahead(META_LOOKAHEAD_NA),
            b'!' => self.lookahead(META_LOOKAHEADNOT),
            // (?< starts a lookbehind or the name of a group.
            b'<' => match pattern.get(self.ptr + 1) {
                Some(b'=') => self.lookbehind(META_LOOKBEHIND),
                Some(b'!') => self.lookbehind(META_LOOKBEHINDNOT),
                Some(b'*') => self.lookbehind(META_LOOKBEHIND_NA),
                _ => self.define_name(b'>'),
            },
            b'\'' => self.define_name(b'\''),
            b'P' => self.python_item(),
            // Calls of the pattern and of groups as subroutines.
            b'R' => self.recurse_pattern(),
            b'+' => self.recurse_forward(),
            b'0'..=b'9' => self.recurse_by_number(),
            b'-' if pattern.get(self.ptr + 1).is_some_and(u8::is_ascii_digit) => {
                self.recurse_by_number()
            }
            b'&' => self.recurse_by_name(),
            b'C' => self.callout(),
            b'(' => self.condition(),
            // (?| or an option setting, which may start a group.
            _ => self.option_setting(),
        }
    }

    /// Handles `(?|`, which starts a group whose branches number their
    /// capture groups alike, and an option setting such as `(?i)` or
    /// `(?i-m:`, which may be empty. The position is after `(?`.
    fn option_setting(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        let end = pattern.len();

        // Both need a block on the nest stack, which keeps the options that
        // the closing parenthesis restores.
        self.enter_group();
        let reset = pattern[self.ptr] == b'|';
        let groups = if reset { self.cb.bracount as u16 } else { 0 };
        self.save_nest(if reset { NSF_RESET } else { 0 }, groups)?;

        if reset {
            self.cb.external_flags |= PCRE2_DUPCAPUSED;
            self.parsed.push(META_NOCAPTURE);
            self.ptr += 1;
            return Ok(());
        }

        // Scan for the options that are set or unset.
        let oldoptions = self.options;
        let oldxoptions = self.xoptions;
        let mut hyphenok = true;
        let mut unsetting = false;
        let (mut set, mut unset, mut xset, mut xunset) = (0, 0, 0, 0);

        // ^ at the start unsets imnsx and r, and then - is not allowed.
        if pattern[self.ptr] == b'^' {
            self.options &= !(PCRE2_CASELESS
                | PCRE2_MULTILINE
                | PCRE2_NO_AUTO_CAPTURE
                | PCRE2_DOTALL
                | PCRE2_EXTENDED
                | PCRE2_EXTENDED_MORE);
            self.xoptions &= !PCRE2_EXTRA_CASELESS_RESTRICT;
            hyphenok = false;
            self.ptr += 1;
        }

        while self.ptr < end && pattern[self.ptr] != b')' && pattern[self.ptr] != b':' {
            let letter = pattern[self.ptr];
            self.ptr += 1;
            let (option, xoption) = match letter {
                b'-' => {
                    if !hyphenok {
                        // php-pcre: 10.44 points at the hyphen.
                        self.ptr -= 1;
                        return Err(ERR94);
                    }
                    unsetting = true;
                    hyphenok = false;
                    continue;
                }

                // Some sequences of two characters start with a.
                b'a' => {
                    let ascii = match pattern.get(self.ptr) {
                        Some(b'D') => Some(PCRE2_EXTRA_ASCII_BSD),
                        Some(b'P') => Some(PCRE2_EXTRA_ASCII_POSIX | PCRE2_EXTRA_ASCII_DIGIT),
                        Some(b'S') => Some(PCRE2_EXTRA_ASCII_BSS),
                        Some(b'T') => Some(PCRE2_EXTRA_ASCII_DIGIT),
                        Some(b'W') => Some(PCRE2_EXTRA_ASCII_BSW),
                        _ => None,
                    };
                    match ascii {
                        Some(xoption) => {
                            self.ptr += 1;
                            (0, xoption)
                        }
                        None => (
                            0,
                            PCRE2_EXTRA_ASCII_BSD
                                | PCRE2_EXTRA_ASCII_BSS
                                | PCRE2_EXTRA_ASCII_BSW
                                | PCRE2_EXTRA_ASCII_DIGIT
                                | PCRE2_EXTRA_ASCII_POSIX,
                        ),
                    }
                }

                // The change of J is recorded for the compiled pattern.
                b'J' => {
                    self.cb.external_flags |= PCRE2_JCHANGED;
                    (PCRE2_DUPNAMES, 0)
                }
                b'i' => (PCRE2_CASELESS, 0),
                b'm' => (PCRE2_MULTILINE, 0),
                b'n' => (PCRE2_NO_AUTO_CAPTURE, 0),
                b'r' => (0, PCRE2_EXTRA_CASELESS_RESTRICT),
                b's' => (PCRE2_DOTALL, 0),
                b'U' => (PCRE2_UNGREEDY, 0),

                // A second x sets the longer form of the extended option.
                b'x' => {
                    if pattern.get(self.ptr) == Some(&b'x') {
                        self.ptr += 1;
                        (PCRE2_EXTENDED | PCRE2_EXTENDED_MORE, 0)
                    } else {
                        (PCRE2_EXTENDED, 0)
                    }
                }

                // php-pcre: 10.44 points at the letter.
                _ => {
                    self.ptr -= 1;
                    return Err(ERR11);
                }
            };
            if unsetting {
                unset |= option;
                xunset |= xoption;
            } else {
                set |= option;
                xset |= xoption;
            }
        }

        // Setting extended without its longer form unsets the longer form,
        // and so does unsetting extended.
        if set & (PCRE2_EXTENDED | PCRE2_EXTENDED_MORE) == PCRE2_EXTENDED
            || unset & PCRE2_EXTENDED != 0
        {
            unset |= PCRE2_EXTENDED_MORE;
        }
        self.options = (self.options | set) & !unset;
        self.xoptions = (self.xoptions | xset) & !xunset;

        // After ) the options change at this level, and this is no group.
        // The block that was just made is dropped when the level has one
        // already, and is given to the level otherwise. After : a group
        // without capture starts.
        if self.ptr >= end {
            return Err(ERR14);
        }
        let closing = pattern[self.ptr];
        self.ptr += 1;
        if closing == b')' {
            self.nest_depth = self.nest_depth.wrapping_sub(1);
            let below = self.nests.len().checked_sub(2);
            let below = below.and_then(|index| self.nests.get(index));
            if below.is_some_and(|below| below.nest_depth == self.nest_depth) {
                self.nests.pop();
            } else if let Some(top) = self.nests.last_mut() {
                top.nest_depth = self.nest_depth;
            }
        } else {
            self.parsed.push(META_NOCAPTURE);
        }

        // If nothing changed, there is nothing to record.
        if self.options != oldoptions || self.xoptions != oldxoptions {
            self.parsed
                .extend([META_OPTIONS, self.options, self.xoptions]);
        }
        Ok(())
    }

    /// Handles a vertical bar. In a `(?|` group the count of capture groups
    /// starts again for the next branch.
    fn alternation(&mut self) {
        if let Some(top) = self.nests.last_mut() {
            if top.nest_depth == self.nest_depth && top.flags & NSF_RESET != 0 {
                if self.cb.bracount > u32::from(top.max_group) {
                    top.max_group = self.cb.bracount as u16;
                }
                self.cb.bracount = u32::from(top.reset_group);
            }
        }
        self.parsed.push(META_ALT);
    }

    /// Handles a closing parenthesis. The options that are tracked during
    /// the pass go back to the ones before the group, and after a `(?|`
    /// group the count of capture groups is the greatest of its branches.
    fn close_parenthesis(&mut self) -> Result<(), i32> {
        self.okquantifier = true;
        if let Some(&mut top) = self.nests.last_mut() {
            if top.nest_depth == self.nest_depth {
                self.options = (self.options & !PARSE_TRACKED_OPTIONS) | top.options;
                self.xoptions = (self.xoptions & !PARSE_TRACKED_EXTRA_OPTIONS) | top.xoptions;
                if top.flags & NSF_RESET != 0 && u32::from(top.max_group) > self.cb.bracount {
                    self.cb.bracount = u32::from(top.max_group);
                }
                // A condition that is an assertion takes no quantifier.
                if top.flags & NSF_CONDASSERT != 0 {
                    self.okquantifier = false;
                }
                if top.flags & NSF_ATOMICSR != 0 {
                    self.parsed.push(META_KET);
                }
                self.nests.pop();
            }
        }
        // An unmatched closing parenthesis.
        if self.nest_depth == 0 {
            // php-pcre: 10.44 points at the parenthesis (FAILED_BACK).
            self.ptr -= 1;
            return Err(ERR22);
        }
        self.nest_depth -= 1;
        self.parsed.push(META_KET);
        Ok(())
    }

    /// The pass over a pattern that is a literal string.
    fn parse_literal(&mut self) -> Result<(), i32> {
        while self.ptr < self.pattern.len() {
            if self.parsed.is_full() {
                return Err(ERR63);
            }
            let thisptr = self.ptr;
            let c = get_char_inc(self.upattern, &mut self.ptr, self.utf);
            if self.auto_callout {
                self.manage_callouts(thisptr);
            }
            self.literal(c);
        }
        Ok(())
    }

    /// The pass over a pattern that may contain meta-characters. An error
    /// refers to the position at which the pass stops.
    fn parse(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        let end = pattern.len();

        // PCRE2_EXTENDED_MORE implies PCRE2_EXTENDED.
        if self.options & PCRE2_EXTENDED_MORE != 0 {
            self.options |= PCRE2_EXTENDED;
        }

        while self.ptr < end {
            if u32::from(self.nest_depth) > self.cb.parens_nest_limit {
                return Err(ERR19);
            }

            // The original writes the elements of an item without a check
            // and makes sure here that the item before left room.
            if self.parsed.is_full() {
                return Err(ERR63);
            }

            // When the last turn added something, the item before is the
            // one that turn started. Some turns add nothing, for example
            // for white space that is ignored.
            if self.this_parsed_item != Some(self.parsed.len()) {
                self.prev_parsed_item = self.this_parsed_item;
                self.this_parsed_item = Some(self.parsed.len());
            }

            // Get the next character and keep its position for callouts.
            let thisptr = self.ptr;
            let c = get_char_inc(self.upattern, &mut self.ptr, self.utf);

            // Copy quoted literals until \E. In the name of a verb they get
            // no callouts and do not change whether a quantifier may follow.
            if self.inescq {
                if c == u32::from(b'\\') && pattern.get(self.ptr) == Some(&b'E') {
                    self.inescq = false;
                    self.ptr += 1;
                } else {
                    // php-pcre: as in 10.44, a quoted literal is not allowed
                    // where the assertion of a condition must stand, and the
                    // error points at its last code unit.
                    if self.expect_cond_assert > 0 {
                        self.ptr -= 1;
                        return Err(ERR28);
                    }
                    if self.inverbname {
                        self.push_char(c);
                    } else {
                        self.callouts_unless_manual(thisptr);
                        self.literal(c);
                    }
                    self.meta_quantifier = 0;
                }
                continue;
            }

            // The name of a verb.
            if self.inverbname && self.is_verb_name_char(c) {
                self.verb_name_char(c)?;
                continue;
            }

            // What must not change the quantification state comes first.
            // That is comments, and \Q and \E, so that A\Q\E+ is taken as
            // A+, as in Perl. An isolated \E is ignored.
            if c == u32::from(b'\\') && self.ptr < end {
                let next = pattern[self.ptr];
                if next == b'Q' || next == b'E' {
                    // php-pcre: 10.44 faults the first quoted literal where
                    // the assertion of a condition must stand, not \Q.
                    self.inescq = next == b'Q';
                    self.ptr += 1;
                    continue;
                }
            }

            // Skip white space and # comments in extended mode. The white
            // space is the Pattern White Space of Unicode.
            if self.options & PCRE2_EXTENDED != 0 {
                if c < 256 && self.cb.ctypes[c as usize] & CTYPE_SPACE != 0 {
                    continue;
                }
                if c == CHAR_NEL || (c | 1) == 0x200f || (c | 1) == 0x2029 {
                    continue;
                }
                if c == u32::from(b'#') {
                    while self.ptr < end {
                        let newline = &self.cb.newline;
                        if let Some(length) = newline.at(self.upattern, self.ptr, self.utf) {
                            // A newline that is cut off by the end of an
                            // invalid UTF string ends at the end.
                            self.ptr = (self.ptr + length).min(end);
                            break;
                        }
                        self.ptr = forward_char(self.upattern, self.ptr + 1, self.utf);
                    }
                    continue;
                }
            }

            // Skip a bracketed comment.
            if c == u32::from(b'(') && pattern.has_at(self.ptr, b"?#") {
                loop {
                    self.ptr += 1;
                    if self.ptr >= end || pattern[self.ptr] == b')' {
                        break;
                    }
                }
                if self.ptr >= end {
                    return Err(ERR18);
                }
                self.ptr += 1;
                continue;
            }

            // If the next item is no quantifier, fill in the length of the
            // callout before it and make an automatic callout if required.
            let quantifier = match u8::try_from(c) {
                Ok(b'*' | b'+' | b'?') => true,
                Ok(b'{') => {
                    let mut tempptr = self.ptr;
                    matches!(
                        read_repeat_counts(pattern, &mut tempptr),
                        Repeat::Counts { .. }
                    )
                }
                _ => false,
            };
            if !quantifier && self.callouts_unless_manual(thisptr) {
                // The current item starts after its callout.
                self.this_parsed_item = Some(self.parsed.len());
            }

            // After the start of a condition that is an assertion, this
            // item must be that assertion or the callout before it.
            self.check_cond_assert(c)?;
            self.prev_expect_cond_assert = self.expect_cond_assert;
            self.expect_cond_assert = 0;

            // Remember the quantification state of the item before, then
            // set the default for this item.
            let prev_okquantifier = self.okquantifier;
            let prev_meta_quantifier = self.meta_quantifier;
            self.okquantifier = false;
            self.meta_quantifier = 0;

            // After a quantifier, ? makes it lazy and + makes it possessive.
            // The code of a quantifier is followed by the codes of its
            // possessive and its lazy form, in that order. This is done here
            // so that comments and white space in between are ignored.
            if prev_meta_quantifier != 0 && (c == u32::from(b'?') || c == u32::from(b'+')) {
                let back = if prev_meta_quantifier == META_MINMAX {
                    3
                } else {
                    1
                };
                let index = self.parsed.len() - back;
                self.parsed[index] = prev_meta_quantifier
                    + if c == u32::from(b'?') {
                        0x0002_0000
                    } else {
                        0x0001_0000
                    };
                continue;
            }

            // Process the next item in the main part of a pattern.
            let mut min_repeat = 0;
            let mut max_repeat = 0;
            match u8::try_from(c).unwrap_or(0) {
                b'\\' => self.escape_item()?,

                b'^' => self.parsed.push(META_CIRCUMFLEX),
                b'$' => self.parsed.push(META_DOLLAR),
                b'.' => {
                    self.parsed.push(META_DOT);
                    self.okquantifier = true;
                }

                b'*' => self.meta_quantifier = META_ASTERISK,
                b'+' => self.meta_quantifier = META_PLUS,
                b'?' => self.meta_quantifier = META_QUERY,

                // What looks like {n,m} and is no quantifier is a literal.
                b'{' => match read_repeat_counts(pattern, &mut self.ptr) {
                    Repeat::Error(code) => return Err(code),
                    Repeat::NotQuantifier => self.literal(c),
                    Repeat::Counts { min, max } => {
                        min_repeat = min;
                        max_repeat = max;
                        self.meta_quantifier = META_MINMAX;
                    }
                },

                b'[' => self.open_class()?,

                b'(' => self.open_parenthesis()?,
                b'|' => self.alternation(),
                b')' => self.close_parenthesis()?,

                // A character that is not special.
                _ => self.literal(c),
            }

            // A quantifier needs an item before it that can be repeated. The
            // check for a following + or ? happens at the top of the loop,
            // after any comments in between are removed.
            if self.meta_quantifier != 0 {
                if !prev_okquantifier {
                    // php-pcre: 10.44 points at the quantifier's last
                    // character (FAILED_BACK).
                    self.ptr -= 1;
                    return Err(ERR9);
                }

                // Most verbs take no quantifier. (*ACCEPT) does.
                let previous = self.prev_parsed_item.and_then(|item| self.parsed.get(item));
                if previous == Some(&META_ACCEPT) {
                    self.wrap_accept();
                }
                self.parsed.push(self.meta_quantifier);
                if self.meta_quantifier == META_MINMAX {
                    self.parsed.push(min_repeat);
                    self.parsed.push(max_repeat);
                }
            }
        }

        // The name of a verb must end before the pattern does.
        if self.inverbname {
            return Err(ERR60);
        }
        Ok(())
    }
}

/// Makes the state for a pass over the pattern of a compile block.
pub(super) fn new_parser<'a, 'b, 'n, U: CodeUnit, M: Memory>(
    ptr: usize,
    options: u32,
    xoptions: u32,
    cb: &'b mut CompileBlock<'a, U>,
    memory: ParseMemory<'a, M>,
    nests: &'b mut Nests<'n, M>,
) -> Parser<'a, 'b, 'n, U, M> {
    Parser {
        pattern: cb.pattern,
        upattern: cb.upattern,
        ptr,
        options,
        xoptions,
        utf: options & PCRE2_UTF != 0,
        auto_callout: options & PCRE2_AUTO_CALLOUT != 0,
        parsed: memory.parsed,
        names: memory.names,
        previous_callout: None,
        okquantifier: false,
        meta_quantifier: 0,
        after_manual_callout: 0,
        inescq: false,
        nest_depth: 0,
        nests,
        inverbname: false,
        verblengthptr: 0,
        verbnamestart: 0,
        verbstartptr: 0,
        add_after_mark: 0,
        this_parsed_item: None,
        prev_parsed_item: None,
        expect_cond_assert: 0,
        prev_expect_cond_assert: 0,
        cb,
    }
}

/// The count of blocks that the nest stack of a pattern can need. Each
/// block belongs to an opening parenthesis. The blocks on the stack are
/// for different counts of open groups, from none up to one more than the
/// limit on them, and the workspace of the original limits their count.
fn most_nests<U: CodeUnit>(pattern: &[U], options: u32, parens_nest_limit: u32) -> usize {
    if options & PCRE2_LITERAL != 0 {
        return 0;
    }
    let opening = U::from_u32(u32::from(b'('));
    let groups = pattern.iter().filter(|&&unit| unit == opening).count();
    let levels = (parens_nest_limit as usize).saturating_add(2);
    groups.min(levels).min(nest_stack_size::<U>())
}

/// Parses a pattern from the given position into the memory of
/// `pcre2_compile()` for it. The parsed pattern and the groups with names
/// are then in `cb`. On an error its number is returned and
/// `cb.erroroffset` is set.
pub(crate) fn parse_regex<'a, U: CodeUnit, M: Memory>(
    ptr: usize,
    options: u32,
    xoptions: u32,
    cb: &mut CompileBlock<'a, U>,
    memory: ParseMemory<'a, M>,
) -> Result<(), i32> {
    let pattern = cb.upattern.get(ptr..).unwrap_or(&[]);
    let nests = most_nests(pattern, options, cb.parens_nest_limit);
    let caller = memory.names.memory();
    with_levels(nests, caller, |nests: &mut Nests<'_, M>| {
        let mut parser = new_parser(ptr, options, xoptions, cb, memory, nests);
        let result = parser.parse_all();
        let Parser {
            cb,
            parsed,
            names,
            ptr,
            ..
        } = parser;
        if let Err(code) = result {
            cb.erroroffset = ptr;
            return Err(code);
        }
        // The pass has made sure that the last element had room.
        let Some(parsed) = parsed.into_written() else {
            cb.erroroffset = ptr;
            return Err(ERR63);
        };
        cb.parsed_pattern = parsed;
        cb.named_groups = names.into_groups();
        Ok(())
    })
}

impl<U: CodeUnit, M: Memory> Parser<'_, '_, '_, U, M> {
    /// `parse_regex()` of the original. On an error the position is the
    /// place of the error.
    fn parse_all(&mut self) -> Result<(), i32> {
        // Leading items for word and line matching, features for the
        // benefit of pcre2grep.
        if self.xoptions & PCRE2_EXTRA_MATCH_LINE != 0 {
            self.parsed.extend([META_CIRCUMFLEX, META_NOCAPTURE]);
        } else if self.xoptions & PCRE2_EXTRA_MATCH_WORD != 0 {
            self.parsed
                .extend([META_ESCAPE + ESC_b as u32, META_NOCAPTURE]);
        }

        if self.options & PCRE2_LITERAL != 0 {
            self.parse_literal()?;
        } else {
            self.parse()?;
        }

        // The callout for the final item, which a callout of the pattern
        // just before the end replaces.
        self.callouts_unless_manual(self.ptr);

        // Trailing items for word and line matching.
        if self.xoptions & PCRE2_EXTRA_MATCH_LINE != 0 {
            self.parsed.extend([META_KET, META_DOLLAR]);
        } else if self.xoptions & PCRE2_EXTRA_MATCH_WORD != 0 {
            self.parsed.extend([META_KET, META_ESCAPE + ESC_b as u32]);
        }

        // The element that ends the parsed pattern needs room as well.
        if self.parsed.is_full() {
            return Err(ERR63);
        }
        self.parsed.push(META_END);

        // All groups must be closed.
        if self.nest_depth != 0 {
            return Err(ERR14);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::escape::{ESC_z, ESC_A, ESC_B, ESC_G, ESC_K, ESC_Z, REPEAT_UNLIMITED};
    use super::super::test_support::parse_regex;
    use super::super::test_support::*;
    use super::*;
    use crate::internal::{PCRE2_DUPCAPUSED, PCRE2_HASBKPORX, PCRE2_JCHANGED};
    use crate::newline::{Newline, NLTYPE_ANY, NLTYPE_FIXED};

    #[test]
    fn literals_are_copied() {
        assert_eq!(parse(b""), Ok(vec![]));
        assert_eq!(parse(b"abc"), Ok(vec![A, B, C]));
        assert_eq!(parse(b"a b#c}]"), Ok(chars(b"a b#c}]")));
        assert_eq!(parse(b"\xe9\xff"), Ok(vec![0xe9, 0xff]));
        assert_eq!(
            parse_with("é€".as_bytes(), PCRE2_UTF, 0),
            Ok(vec![0xe9, 0x20ac])
        );
    }

    #[test]
    fn simple_metacharacters_get_their_codes() {
        assert_eq!(
            parse(b"^a$.|b"),
            Ok(vec![META_CIRCUMFLEX, A, META_DOLLAR, META_DOT, META_ALT, B])
        );
        assert_eq!(parse(b"||"), Ok(vec![META_ALT, META_ALT]));
    }

    #[test]
    fn quantifiers_follow_their_items() {
        assert_eq!(
            parse(b"a*b+c?"),
            Ok(vec![A, META_ASTERISK, B, META_PLUS, C, META_QUERY])
        );
        assert_eq!(
            parse(b"a*?b+?c??"),
            Ok(vec![
                A,
                META_ASTERISK_QUERY,
                B,
                META_PLUS_QUERY,
                C,
                META_QUERY_QUERY
            ])
        );
        assert_eq!(
            parse(b"a*+b++c?+"),
            Ok(vec![
                A,
                META_ASTERISK_PLUS,
                B,
                META_PLUS_PLUS,
                C,
                META_QUERY_PLUS
            ])
        );
        assert_eq!(parse(b".*"), Ok(vec![META_DOT, META_ASTERISK]));
        assert_eq!(parse(b"\\d+"), Ok(vec![esc(ESC_d), META_PLUS]));
    }

    #[test]
    fn counted_repeats_have_two_numbers() {
        assert_eq!(parse(b"a{2}"), Ok(vec![A, META_MINMAX, 2, 2]));
        assert_eq!(
            parse(b"a{2,}"),
            Ok(vec![A, META_MINMAX, 2, REPEAT_UNLIMITED])
        );
        assert_eq!(parse(b"a{,3}"), Ok(vec![A, META_MINMAX, 0, 3]));
        assert_eq!(parse(b"a{ 2 , 3 }b"), Ok(vec![A, META_MINMAX, 2, 3, B]));
        assert_eq!(parse(b"a{2,3}?"), Ok(vec![A, META_MINMAX_QUERY, 2, 3]));
        assert_eq!(parse(b"a{2,3}+"), Ok(vec![A, META_MINMAX_PLUS, 2, 3]));
        // What is no quantifier is text.
        assert_eq!(parse(b"a{x}"), Ok(chars(b"a{x}")));
        assert_eq!(parse(b"{2"), Ok(chars(b"{2")));
        assert_eq!(parse(b"a{,}"), Ok(chars(b"a{,}")));
        // A brace that is text can be repeated.
        assert_eq!(parse(b"{+"), Ok(vec![u32::from(b'{'), META_PLUS]));
    }

    #[test]
    fn quantifier_needs_a_repeatable_item() {
        assert_eq!(parse(b"*a"), Err((ERR9, 0)));
        assert_eq!(parse(b"a**"), Err((ERR9, 2)));
        assert_eq!(parse(b"a+*"), Err((ERR9, 2)));
        assert_eq!(parse(b"a*?+"), Err((ERR9, 3)));
        assert_eq!(parse(b"a{2}{3}"), Err((ERR9, 6)));
        assert_eq!(parse(b"{2}"), Err((ERR9, 2)));
        assert_eq!(parse(b"^*"), Err((ERR9, 1)));
        assert_eq!(parse(b"a|*"), Err((ERR9, 2)));
        assert_eq!(parse(b"\\b+"), Err((ERR9, 2)));
        assert_eq!(parse(b"\\A?"), Err((ERR9, 2)));
        assert_eq!(parse(b"a{65536}"), Err((ERR5, 7)));
        assert_eq!(parse(b"a{3,2}"), Err((ERR4, 5)));
    }

    #[test]
    fn escapes_become_literals_or_escape_codes() {
        assert_eq!(parse(b"\\n\\x41\\*"), Ok(vec![0x0a, 0x41, u32::from(b'*')]));
        assert_eq!(
            parse(b"\\d\\D\\s\\S\\w\\W"),
            Ok(vec![
                esc(ESC_d),
                esc(ESC_D),
                esc(ESC_s),
                esc(ESC_S),
                esc(ESC_w),
                esc(ESC_W)
            ])
        );
        assert_eq!(
            parse(b"\\A\\G\\K\\B\\b\\Z\\z"),
            Ok(vec![
                esc(ESC_A),
                esc(ESC_G),
                esc(ESC_K),
                esc(ESC_B),
                esc(ESC_b),
                esc(ESC_Z),
                esc(ESC_z)
            ])
        );
        assert_eq!(
            parse(b"\\N\\R\\H\\h\\V\\v\\X\\C"),
            Ok(vec![
                esc(ESC_N),
                esc(ESC_R),
                esc(ESC_H),
                esc(ESC_h),
                esc(ESC_V),
                esc(ESC_v),
                esc(ESC_X),
                esc(ESC_C)
            ])
        );
        assert_eq!(parse(b"\\N{2}"), Ok(vec![esc(ESC_N), META_MINMAX, 2, 2]));
        assert_eq!(parse(b"\\C*"), Ok(vec![esc(ESC_C), META_ASTERISK]));
    }

    #[test]
    fn escape_errors_are_reported_after_the_escape() {
        assert_eq!(parse(b"abc\\"), Err((ERR1, 4)));
        assert_eq!(parse(b"a\\j"), Err((ERR3, 2)));
        assert_eq!(parse(b"\\x{41"), Err((ERR67, 4)));
        assert_eq!(parse(b"\\c"), Err((ERR2, 2)));
        assert_eq!(parse(b"\\g"), Err((ERR57, 2)));
        assert_eq!(parse(b"\\gx"), Err((ERR57, 2)));
        assert_eq!(parse(b"\\k"), Err((ERR69, 2)));
        assert_eq!(parse(b"\\kx"), Err((ERR69, 2)));
        assert_eq!(
            parse_with(b"a\\C", PCRE2_NEVER_BACKSLASH_C, 0),
            Err((ERR83, 3))
        );
    }

    #[test]
    fn bad_escape_can_be_taken_as_a_literal() {
        let literal = PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL;
        assert_eq!(parse_with(b"a\\j", 0, literal), Ok(chars(b"aj")));
        assert_eq!(parse_with(b"abc\\", 0, literal), Ok(chars(b"abc\\")));
        assert_eq!(parse_with(b"\\x{41", 0, literal), Ok(chars(b"x{41")));
        assert_eq!(parse_with(b"\\kx", 0, literal), Ok(chars(b"kx")));
        assert_eq!(
            parse_with(b"\\C", PCRE2_NEVER_BACKSLASH_C, literal),
            Ok(chars(b"C"))
        );
        // The letter can then be repeated.
        assert_eq!(
            parse_with(b"\\j+", 0, literal),
            Ok(vec![u32::from(b'j'), META_PLUS])
        );
    }

    #[test]
    fn back_references_keep_their_offsets() {
        let mut cb = block(b"a\\1\\2\\1", LF);
        parse_regex(0, 0, 0, &mut cb).unwrap();
        assert_eq!(
            cb.parsed_pattern,
            [
                A,
                META_BACKREF | 1,
                META_BACKREF | 2,
                META_BACKREF | 1,
                META_END
            ]
        );
        // The offset of the first reference to each small group is kept.
        // php-pcre: 10.44 keeps the offset of the reference's last
        // character.
        assert_eq!(cb.small_ref_offset[1], 2);
        assert_eq!(cb.small_ref_offset[2], 4);
        assert_eq!(cb.small_ref_offset[3], PCRE2_UNSET);

        // A reference to a group from 10 on has its offset next to it.
        assert_eq!(
            parse(b"\\g{12}+"),
            Ok(vec![META_BACKREF | 12, 0, 5, META_PLUS])
        );
        assert_eq!(parse(b"\\81"), Ok(vec![META_BACKREF | 81, 0, 2]));
        // Without that many groups, more digits are an octal number.
        assert_eq!(parse(b"\\12"), Ok(vec![0x0a]));
        assert_eq!(parse(b"\\1*"), Ok(vec![META_BACKREF | 1, META_ASTERISK]));
    }

    #[test]
    fn property_escapes_are_noted_before_they_are_refused() {
        let mut cb = block(b"\\X", LF);
        parse_regex(0, 0, 0, &mut cb).unwrap();
        assert_eq!(cb.external_flags, PCRE2_HASBKPORX);
        assert_eq!(cb.parsed_pattern, [esc(ESC_X), META_END]);
    }

    #[test]
    fn quoted_text_is_literal() {
        assert_eq!(
            parse(b"\\Qa*b\\E+"),
            Ok(vec![A, u32::from(b'*'), B, META_PLUS])
        );
        assert_eq!(parse(b"\\Q\\d(\\"), Ok(chars(b"\\d(\\")));
        assert_eq!(parse(b"a\\Q\\E+"), Ok(vec![A, META_PLUS]));
        assert_eq!(parse(b"a\\E+"), Ok(vec![A, META_PLUS]));
        assert_eq!(parse(b"\\Qab\\E\\Q\\Ec"), Ok(vec![A, B, C]));
        // A quantifier with its modifier may be split by a quote.
        assert_eq!(parse(b"a+\\Q\\E?"), Ok(vec![A, META_PLUS_QUERY]));
        assert_eq!(parse(b"\\Q*\\E*"), Ok(vec![u32::from(b'*'), META_ASTERISK]));
    }

    #[test]
    fn extended_mode_skips_white_space_and_comments() {
        let extended = PCRE2_EXTENDED;
        assert_eq!(
            parse_with(b" a\tb\n\x0b\x0c\rc ", extended, 0),
            Ok(vec![A, B, C])
        );
        assert_eq!(parse_with(b"a # one\nb#two", extended, 0), Ok(vec![A, B]));
        assert_eq!(parse_with(b"a\\ b\\#", extended, 0), Ok(chars(b"a b#")));
        // White space between an item and its quantifier, and inside it.
        assert_eq!(
            parse_with(b"a + ?", extended, 0),
            Ok(vec![A, META_PLUS_QUERY])
        );
        assert_eq!(parse_with(b"a\x85b", extended, 0), Ok(vec![A, B]));
        assert_eq!(
            parse_with("a\u{200e}\u{2028}b".as_bytes(), extended | PCRE2_UTF, 0),
            Ok(vec![A, B])
        );
        // The longer form of the option implies the short one.
        assert_eq!(parse_with(b"a b", PCRE2_EXTENDED_MORE, 0), Ok(vec![A, B]));
        assert_eq!(parse(b"a b"), Ok(chars(b"a b")));
    }

    #[test]
    fn comment_in_extended_mode_ends_at_the_newline_of_the_pattern() {
        let parse_nl = |pattern: &[u8], newline| {
            let mut cb = block(pattern, newline);
            parse_regex(0, PCRE2_EXTENDED, 0, &mut cb).unwrap();
            cb.parsed_pattern.to_vec()
        };
        let crlf = Newline {
            nltype: NLTYPE_FIXED,
            nllen: 2,
            nl: *b"\r\n",
        };
        let any = Newline {
            nltype: NLTYPE_ANY,
            nllen: 0,
            nl: [0, 0],
        };
        // With CRLF a lone LF does not end the comment.
        assert_eq!(parse_nl(b"a#x\nb\r\nc", crlf), [A, C, META_END]);
        assert_eq!(parse_nl(b"a#x\nb\r\nc", LF), [A, B, C, META_END]);
        assert_eq!(parse_nl(b"a#x\x0bb", any), [A, B, META_END]);
        assert_eq!(parse_nl(b"a#x\r\nb", any), [A, B, META_END]);
    }

    #[test]
    fn bracketed_comments_are_skipped() {
        assert_eq!(parse(b"a(?#x)b"), Ok(vec![A, B]));
        assert_eq!(parse(b"a(?#)+"), Ok(vec![A, META_PLUS]));
        assert_eq!(parse(b"a+(?#x)?"), Ok(vec![A, META_PLUS_QUERY]));
        assert_eq!(parse(b"(?#(a|b]*"), Err((ERR18, 9)));
        assert_eq!(parse(b"a(?#"), Err((ERR18, 4)));
    }

    #[test]
    fn unmatched_closing_parenthesis_is_an_error() {
        assert_eq!(parse(b"a)"), Err((ERR22, 1)));
        assert_eq!(parse(b")"), Err((ERR22, 0)));
    }

    #[test]
    fn literal_pattern_has_no_special_characters() {
        assert_eq!(parse_with(b"a*(\\", PCRE2_LITERAL, 0), Ok(chars(b"a*(\\")));
        assert_eq!(parse_with(b"", PCRE2_LITERAL, 0), Ok(vec![]));
    }

    #[test]
    fn automatic_callouts_surround_every_item() {
        let callout = |offset, length| [META_CALLOUT_NUMBER, offset, length, 255];
        let mut expected = Vec::new();
        expected.extend(callout(0, 1));
        expected.push(A);
        expected.extend(callout(1, 2));
        expected.extend([B, META_PLUS]);
        expected.extend(callout(3, 0));
        assert_eq!(parse_with(b"ab+", PCRE2_AUTO_CALLOUT, 0), Ok(expected));

        // What adds nothing gets no callout of its own.
        let mut expected = Vec::new();
        expected.extend(callout(4, 1));
        expected.push(A);
        expected.extend(callout(5, 0));
        assert_eq!(parse_with(b"\\Q\\Ea", PCRE2_AUTO_CALLOUT, 0), Ok(expected));

        let mut expected = Vec::new();
        expected.extend(callout(0, 1));
        expected.push(A);
        expected.extend(callout(1, 0));
        assert_eq!(
            parse_with(b"a", PCRE2_AUTO_CALLOUT | PCRE2_LITERAL, 0),
            Ok(expected)
        );
        assert_eq!(
            parse_with(b"", PCRE2_AUTO_CALLOUT, 0),
            Ok(callout(0, 0).to_vec())
        );
    }

    #[test]
    fn line_and_word_matching_wrap_the_pattern() {
        assert_eq!(
            parse_with(b"a", 0, PCRE2_EXTRA_MATCH_LINE),
            Ok(vec![
                META_CIRCUMFLEX,
                META_NOCAPTURE,
                A,
                META_KET,
                META_DOLLAR
            ])
        );
        assert_eq!(
            parse_with(b"a", 0, PCRE2_EXTRA_MATCH_WORD),
            Ok(vec![esc(ESC_b), META_NOCAPTURE, A, META_KET, esc(ESC_b)])
        );
        // Line matching wins when both are given.
        assert_eq!(
            parse_with(b"", 0, PCRE2_EXTRA_MATCH_LINE | PCRE2_EXTRA_MATCH_WORD),
            Ok(vec![META_CIRCUMFLEX, META_NOCAPTURE, META_KET, META_DOLLAR])
        );
    }

    #[test]
    fn ascii_options_keep_class_escapes_with_ucp() {
        assert_eq!(
            parse_with(b"\\d", PCRE2_UCP, PCRE2_EXTRA_ASCII_BSD),
            Ok(vec![esc(ESC_d)])
        );
        assert_eq!(
            parse_with(
                b"\\s\\W",
                PCRE2_UCP,
                PCRE2_EXTRA_ASCII_BSS | PCRE2_EXTRA_ASCII_BSW
            ),
            Ok(vec![esc(ESC_s), esc(ESC_W)])
        );
    }

    #[test]
    fn quoted_literal_resets_the_quantifier_state() {
        assert_eq!(parse(b"a+\\Qb\\E?"), Ok(vec![A, META_PLUS, B, META_QUERY]));
    }

    #[test]
    fn comment_may_stand_between_an_item_and_its_quantifier() {
        assert_eq!(
            parse_with(b"a#c\n+", PCRE2_EXTENDED, 0),
            Ok(vec![A, META_PLUS])
        );
    }

    #[test]
    fn all_pattern_white_space_of_unicode_is_skipped() {
        let options = PCRE2_EXTENDED | PCRE2_UTF;
        for space in ["\u{200e}", "\u{200f}", "\u{2028}", "\u{2029}", "\u{85}"] {
            let pattern = format!("a{space}b");
            assert_eq!(parse_with(pattern.as_bytes(), options, 0), Ok(vec![A, B]));
        }
        assert_eq!(
            parse_with("a\u{2030}b".as_bytes(), options, 0),
            Ok(vec![A, 0x2030, B])
        );
    }

    #[test]
    fn comment_passes_over_whole_characters_in_utf_mode() {
        // The second byte of U+0145 is the byte of NEL, which must not end
        // the comment.
        let pattern = "a#\u{145}b\nc".as_bytes();
        let mut cb = block(
            pattern,
            Newline {
                nltype: NLTYPE_ANY,
                nllen: 0,
                nl: [0, 0],
            },
        );
        parse_regex(0, PCRE2_EXTENDED | PCRE2_UTF, 0, &mut cb).unwrap();
        assert_eq!(cb.parsed_pattern, [A, C, META_END]);
    }

    #[test]
    fn braced_javascript_escape_that_is_none_gives_two_literals() {
        let extra = PCRE2_EXTRA_ALT_BSUX;
        assert_eq!(parse_with(b"\\u{ 12}", 0, extra), Ok(chars(b"u{ 12}")));
        assert_eq!(
            parse_with(b"\\u{+", 0, extra),
            Ok(vec![u32::from(b'u'), u32::from(b'{'), META_PLUS])
        );
    }

    #[test]
    fn each_ascii_option_keeps_its_own_escape() {
        // Without its option an escape becomes a property, which takes
        // two elements.
        let property = |pattern: &[u8], xoptions| {
            parse_with(pattern, PCRE2_UCP, xoptions).is_ok_and(|parsed| parsed.len() == 2)
        };
        assert!(property(b"\\s", PCRE2_EXTRA_ASCII_BSW));
        assert!(property(b"\\w", PCRE2_EXTRA_ASCII_BSS));
        assert!(property(
            b"\\d",
            PCRE2_EXTRA_ASCII_BSS | PCRE2_EXTRA_ASCII_BSW
        ));
        assert!(!property(b"\\w", PCRE2_EXTRA_ASCII_BSW));
        assert!(!property(b"\\S", PCRE2_EXTRA_ASCII_BSS));
    }

    #[test]
    fn invalid_escape_as_a_literal_reads_one_character() {
        assert_eq!(
            parse_with(
                "\\jé".as_bytes(),
                PCRE2_UTF,
                PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL
            ),
            Ok(vec![u32::from(b'j'), 0xe9])
        );
    }

    #[test]
    fn automatic_callouts_cover_quoted_text_and_literal_braces() {
        let callout = |offset, length| [META_CALLOUT_NUMBER, offset, length, 255];
        let mut expected = Vec::new();
        expected.extend(callout(2, 1));
        expected.push(A);
        expected.extend(callout(3, 3));
        expected.push(B);
        expected.extend(callout(6, 0));
        assert_eq!(parse_with(b"\\Qab\\E", PCRE2_AUTO_CALLOUT, 0), Ok(expected));

        let mut expected = Vec::new();
        expected.extend(callout(0, 1));
        expected.push(A);
        expected.extend(callout(1, 1));
        expected.push(u32::from(b'{'));
        expected.extend(callout(2, 1));
        expected.push(u32::from(b'x'));
        expected.extend(callout(3, 0));
        assert_eq!(parse_with(b"a{x", PCRE2_AUTO_CALLOUT, 0), Ok(expected));
    }

    #[test]
    fn automatic_callout_is_reused_when_nothing_follows_it() {
        let mut cb = block(b"", LF);
        with_parser(PCRE2_AUTO_CALLOUT, 0, &mut cb, |parser| {
            parser.manage_callouts(3);
            parser.manage_callouts(5);
            assert_eq!(parser.parsed.written(), [META_CALLOUT_NUMBER, 5, 2, 255]);
            // An item in between asks for a new callout.
            parser.parsed.push(A);
            parser.manage_callouts(6);
            assert_eq!(
                parser.parsed.written(),
                [
                    META_CALLOUT_NUMBER,
                    5,
                    1,
                    255,
                    A,
                    META_CALLOUT_NUMBER,
                    6,
                    0,
                    255
                ]
            );
        });

        // Without automatic callouts nothing is added.
        let mut cb = block(b"", LF);
        with_parser(0, 0, &mut cb, |parser| {
            parser.manage_callouts(3);
            assert!(parser.parsed.written().is_empty());
        });
    }

    const KET: u32 = META_KET;
    const NOCAPTURE: u32 = META_NOCAPTURE;

    fn capture(number: u32) -> u32 {
        META_CAPTURE | number
    }

    /// The items that record a change of options.
    fn options_item(options: u32, xoptions: u32) -> [u32; 3] {
        [META_OPTIONS, options, xoptions]
    }

    #[test]
    fn capture_groups_are_numbered_in_order() {
        assert_eq!(parse(b"(a)"), Ok(vec![capture(1), A, KET]));
        assert_eq!(
            parse(b"(a)(b)"),
            Ok(vec![capture(1), A, KET, capture(2), B, KET])
        );
        assert_eq!(
            parse(b"((a)|b)"),
            Ok(vec![capture(1), capture(2), A, KET, META_ALT, B, KET])
        );
        assert_eq!(parse(b"()"), Ok(vec![capture(1), KET]));
        assert_eq!(parse(b"(?:a)"), Ok(vec![NOCAPTURE, A, KET]));
        assert_eq!(parse(b"(?:)"), Ok(vec![NOCAPTURE, KET]));
    }

    #[test]
    fn groups_can_be_quantified() {
        assert_eq!(parse(b"(a)*"), Ok(vec![capture(1), A, KET, META_ASTERISK]));
        assert_eq!(
            parse(b"(?:a){2,3}?"),
            Ok(vec![NOCAPTURE, A, KET, META_MINMAX_QUERY, 2, 3])
        );
        assert_eq!(parse(b"(?i)*"), Err((ERR9, 4)));
    }

    #[test]
    fn automatic_capture_can_be_switched_off() {
        assert_eq!(
            parse_with(b"(a)", PCRE2_NO_AUTO_CAPTURE, 0),
            Ok(vec![NOCAPTURE, A, KET])
        );
        let mut expected = options_item(PCRE2_NO_AUTO_CAPTURE, 0).to_vec();
        expected.extend([NOCAPTURE, A, KET]);
        assert_eq!(parse(b"(?n)(a)"), Ok(expected));

        // The option ends with the group that sets it.
        let mut expected = vec![NOCAPTURE];
        expected.extend(options_item(PCRE2_NO_AUTO_CAPTURE, 0));
        expected.extend([NOCAPTURE, A, KET, KET, capture(1), B, KET]);
        assert_eq!(parse(b"(?n:(a))(b)"), Ok(expected));
    }

    #[test]
    fn unclosed_and_unmatched_parentheses_are_errors() {
        assert_eq!(parse(b"("), Err((ERR14, 1)));
        assert_eq!(parse(b"(a"), Err((ERR14, 2)));
        assert_eq!(parse(b"((a)"), Err((ERR14, 4)));
        assert_eq!(parse(b"(?"), Err((ERR14, 2)));
        assert_eq!(parse(b"(?i"), Err((ERR14, 3)));
        assert_eq!(parse(b"(?i:a"), Err((ERR14, 5)));
        assert_eq!(parse(b"(a))"), Err((ERR22, 3)));
        assert_eq!(parse(b"(?i))"), Err((ERR22, 4)));
        // (* at the end, or before a closing parenthesis, is no verb.
        assert_eq!(parse(b"(*"), Err((ERR9, 1)));
        assert_eq!(parse(b"(*)"), Err((ERR9, 1)));
    }

    #[test]
    fn option_settings_are_recorded_when_they_change_something() {
        let caseless = options_item(PCRE2_CASELESS, 0);
        let mut expected = caseless.to_vec();
        expected.push(A);
        assert_eq!(parse(b"(?i)a"), Ok(expected.clone()));
        assert_eq!(parse(b"(?i)(?i)a"), Ok(expected.clone()));
        assert_eq!(parse(b"(?i)(?)a"), Ok(expected));
        assert_eq!(parse(b"(?)a"), Ok(vec![A]));
        assert_eq!(parse_with(b"(?i)a", PCRE2_CASELESS, 0), Ok(vec![A]));

        let mut expected = vec![NOCAPTURE];
        expected.extend(caseless);
        expected.extend([A, KET, B]);
        assert_eq!(parse(b"(?i:a)b"), Ok(expected));

        assert_eq!(
            parse(b"(?ims)"),
            Ok(options_item(PCRE2_CASELESS | PCRE2_MULTILINE | PCRE2_DOTALL, 0).to_vec())
        );
        assert_eq!(parse(b"(?U)"), Ok(options_item(PCRE2_UNGREEDY, 0).to_vec()));
        assert_eq!(
            parse(b"(?r)"),
            Ok(options_item(0, PCRE2_EXTRA_CASELESS_RESTRICT).to_vec())
        );
    }

    #[test]
    fn options_can_be_unset() {
        assert_eq!(
            parse_with(b"(?-i)", PCRE2_CASELESS | PCRE2_DOTALL, 0),
            Ok(options_item(PCRE2_DOTALL, 0).to_vec())
        );
        assert_eq!(
            parse_with(b"(?m-is)", PCRE2_CASELESS | PCRE2_DOTALL, 0),
            Ok(options_item(PCRE2_MULTILINE, 0).to_vec())
        );
        assert_eq!(parse(b"(?-i)"), Ok(vec![]));
        assert_eq!(parse(b"(?--i)"), Err((ERR94, 3)));
        assert_eq!(parse(b"(?i-m-s)"), Err((ERR94, 5)));
        assert_eq!(parse(b"(?z)"), Err((ERR11, 2)));
        assert_eq!(parse(b"(?i z)"), Err((ERR11, 3)));
    }

    #[test]
    fn circumflex_unsets_the_perl_options() {
        let all = PCRE2_CASELESS
            | PCRE2_MULTILINE
            | PCRE2_NO_AUTO_CAPTURE
            | PCRE2_DOTALL
            | PCRE2_EXTENDED
            | PCRE2_EXTENDED_MORE
            | PCRE2_UNGREEDY;
        assert_eq!(
            parse_with(b"(?^)", all, PCRE2_EXTRA_CASELESS_RESTRICT),
            Ok(options_item(PCRE2_UNGREEDY, 0).to_vec())
        );
        assert_eq!(
            parse_with(b"(?^i)", all, 0),
            Ok(options_item(PCRE2_UNGREEDY | PCRE2_CASELESS, 0).to_vec())
        );
        assert_eq!(parse(b"(?^)"), Ok(vec![]));
        assert_eq!(parse(b"(?^-i)"), Err((ERR94, 3)));
    }

    #[test]
    fn extended_option_has_a_longer_form() {
        let extended = PCRE2_EXTENDED;
        let more = PCRE2_EXTENDED | PCRE2_EXTENDED_MORE;
        assert_eq!(parse(b"(?x)"), Ok(options_item(extended, 0).to_vec()));
        assert_eq!(parse(b"(?xx)"), Ok(options_item(more, 0).to_vec()));
        // The short form unsets the longer one, and so does unsetting.
        let mut expected = options_item(more, 0).to_vec();
        expected.extend(options_item(extended, 0));
        assert_eq!(parse(b"(?xx)(?x)"), Ok(expected));
        let mut expected = options_item(more, 0).to_vec();
        expected.extend(options_item(0, 0));
        assert_eq!(parse(b"(?xx)(?-x)"), Ok(expected));

        // The option acts in the pass and ends with its group.
        let mut expected = options_item(extended, 0).to_vec();
        expected.extend([A, B]);
        assert_eq!(parse(b"(?x) a b # c"), Ok(expected));
        let mut expected = vec![NOCAPTURE];
        expected.extend(options_item(extended, 0));
        expected.extend([A, KET]);
        expected.extend(chars(b"b c"));
        assert_eq!(parse(b"(?x: a )b c"), Ok(expected));
    }

    #[test]
    fn ascii_options_come_alone_or_with_a_letter() {
        let xoptions = |pattern: &[u8]| parse(pattern).unwrap()[2];
        assert_eq!(xoptions(b"(?aD)"), PCRE2_EXTRA_ASCII_BSD);
        assert_eq!(xoptions(b"(?aS)"), PCRE2_EXTRA_ASCII_BSS);
        assert_eq!(xoptions(b"(?aW)"), PCRE2_EXTRA_ASCII_BSW);
        assert_eq!(xoptions(b"(?aT)"), PCRE2_EXTRA_ASCII_DIGIT);
        assert_eq!(
            xoptions(b"(?aP)"),
            PCRE2_EXTRA_ASCII_POSIX | PCRE2_EXTRA_ASCII_DIGIT
        );
        let all = PCRE2_EXTRA_ASCII_BSD
            | PCRE2_EXTRA_ASCII_BSS
            | PCRE2_EXTRA_ASCII_BSW
            | PCRE2_EXTRA_ASCII_DIGIT
            | PCRE2_EXTRA_ASCII_POSIX;
        assert_eq!(xoptions(b"(?a)"), all);
        assert_eq!(xoptions(b"(?ai)"), all);
        assert_eq!(
            parse_with(b"(?-aD)", 0, all),
            Ok(options_item(0, all & !PCRE2_EXTRA_ASCII_BSD).to_vec())
        );
        // The option reaches the escapes.
        assert_eq!(
            parse_with(b"(?aD)\\d", PCRE2_UCP, 0).map(|parsed| parsed[3]),
            Ok(esc(ESC_d))
        );
    }

    #[test]
    fn change_of_duplicate_names_is_recorded_in_the_flags() {
        for pattern in [&b"(?J)"[..], b"(?-J)"] {
            let mut cb = block(pattern, LF);
            parse_regex(0, 0, 0, &mut cb).unwrap();
            assert_eq!(cb.external_flags, PCRE2_JCHANGED);
        }
        assert_eq!(parse(b"(?J)"), Ok(options_item(PCRE2_DUPNAMES, 0).to_vec()));
    }

    #[test]
    fn options_go_back_at_the_end_of_their_group() {
        let caseless = options_item(PCRE2_CASELESS, 0);
        // The setting inside the capture group ends with the group, so the
        // second setting changes the options again.
        let mut expected = vec![capture(1), A];
        expected.extend(caseless);
        expected.extend([B, KET, C]);
        expected.extend(caseless);
        assert_eq!(parse(b"(a(?i)b)c(?i)"), Ok(expected));

        let mut expected = vec![NOCAPTURE];
        expected.extend(caseless);
        expected.extend([A, KET]);
        expected.extend(caseless);
        assert_eq!(parse(b"(?i:a)(?i)"), Ok(expected));

        // Two settings at one level share the block of the level.
        let mut expected = vec![capture(1)];
        expected.extend(caseless);
        expected.extend(options_item(PCRE2_CASELESS | PCRE2_DOTALL, 0));
        expected.push(KET);
        expected.extend(options_item(PCRE2_DOTALL, 0));
        assert_eq!(parse(b"((?i)(?s))(?s)"), Ok(expected));
    }

    #[test]
    fn branch_reset_group_numbers_its_branches_alike() {
        let mut cb = block(b"(?|(a)|(b))(c)", LF);
        parse_regex(0, 0, 0, &mut cb).unwrap();
        assert_eq!(
            cb.parsed_pattern,
            [
                NOCAPTURE,
                capture(1),
                A,
                KET,
                META_ALT,
                capture(1),
                B,
                KET,
                KET,
                capture(2),
                C,
                KET,
                META_END
            ]
        );
        assert_eq!(cb.external_flags, PCRE2_DUPCAPUSED);
        assert_eq!(cb.bracount, 2);

        // The count after the group is the greatest of the branches.
        let numbers = |pattern: &[u8]| -> Vec<u32> {
            parse(pattern)
                .unwrap()
                .into_iter()
                .filter(|&item| meta_code(item) == META_CAPTURE)
                .map(meta_data)
                .collect()
        };
        assert_eq!(numbers(b"(?|(a)(b)|(c))(d)"), [1, 2, 1, 3]);
        assert_eq!(numbers(b"(?|(a)|(b)(c))(d)"), [1, 1, 2, 3]);
        assert_eq!(numbers(b"(x)(?|(a)|(?|(b)|(c)(d)))(e)"), [1, 2, 2, 2, 3, 4]);
        // A bar inside a plain group does not reset the count.
        assert_eq!(numbers(b"(?|((a)|(b))|(c))"), [1, 2, 3, 1]);
    }

    #[test]
    fn nesting_of_parentheses_is_limited() {
        let limited = |pattern: &[u8], limit| {
            let mut cb = block(pattern, LF);
            cb.parens_nest_limit = limit;
            parse_regex(0, 0, 0, &mut cb).map_err(|code| (code, cb.erroroffset))
        };
        assert_eq!(limited(b"((a))", 2), Ok(()));
        assert_eq!(limited(b"(((a)))", 2), Err((ERR19, 3)));
        assert_eq!(limited(b"(a)", 0), Err((ERR19, 1)));
        // A setting that is no group does not count.
        assert_eq!(limited(b"(?i)(?s)a", 0), Ok(()));
    }

    #[test]
    fn nest_stack_has_a_fixed_size() {
        let nested = |count: usize| {
            let mut pattern = b"(?:".repeat(count);
            pattern.extend(b")".repeat(count));
            let mut cb = block(&pattern, LF);
            cb.parens_nest_limit = 1000;
            parse_regex(0, 0, 0, &mut cb).map_err(|code| (code, cb.erroroffset))
        };
        assert_eq!(nested(375), Ok(()));
        assert_eq!(nested(376), Err((ERR84, 375 * 3 + 2)));
    }

    #[test]
    fn capture_groups_are_limited_in_number() {
        let pattern = b"()".repeat(65536);
        assert_eq!(parse(&pattern), Err((ERR97, 65535 * 2 + 1)));
        assert!(parse(&pattern[..65535 * 2]).is_ok());
    }

    /// Parses a pattern and returns the options at the end of the pass.
    fn final_options(pattern: &[u8], options: u32, xoptions: u32) -> (u32, u32) {
        let mut cb = block(pattern, LF);
        with_parser(options, xoptions, &mut cb, |parser| {
            parser.parse().unwrap();
            (parser.options, parser.xoptions)
        })
    }

    /// The numbers of the capture groups of a pattern in the order of their
    /// opening parentheses.
    fn capture_numbers(pattern: &[u8]) -> Vec<u32> {
        parse(pattern)
            .unwrap()
            .into_iter()
            .filter(|&item| meta_code(item) == META_CAPTURE)
            .map(meta_data)
            .collect()
    }

    fn limited(pattern: &[u8], options: u32, limit: u32) -> Result<(), (i32, usize)> {
        let mut cb = block(pattern, LF);
        cb.parens_nest_limit = limit;
        parse_regex(0, options, 0, &mut cb).map_err(|code| (code, cb.erroroffset))
    }

    #[test]
    fn every_tracked_option_ends_with_its_group() {
        let all = PARSE_TRACKED_OPTIONS;
        let xall = PARSE_TRACKED_EXTRA_OPTIONS;
        for letters in ["i", "m", "s", "x", "xx", "n", "J", "U", "r", "a"] {
            let group = format!("(?{letters}:a)");
            assert_eq!(final_options(group.as_bytes(), 0, 0), (0, 0), "{group}");
            let inside = format!("((?{letters})a)");
            assert_eq!(final_options(inside.as_bytes(), 0, 0), (0, 0), "{inside}");
            let unset = format!("(?-{letters}:a)");
            assert_eq!(
                final_options(unset.as_bytes(), all, xall),
                (all, xall),
                "{unset}"
            );
        }
        // The options that are not tracked stay as they are.
        let options = PCRE2_ANCHORED | PCRE2_UCP;
        let xoptions = PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL;
        assert_eq!(
            final_options(b"(?i:a)", options, xoptions),
            (options, xoptions)
        );
    }

    #[test]
    fn option_setting_sets_before_it_unsets() {
        assert_eq!(final_options(b"(?i-i)", PCRE2_CASELESS, 0), (0, 0));
        assert_eq!(
            final_options(b"(?r-r)", 0, PCRE2_EXTRA_CASELESS_RESTRICT),
            (0, 0)
        );
        // The circumflex leaves the options that have no letter in Perl.
        assert_eq!(
            final_options(b"(?^)", PARSE_TRACKED_OPTIONS, PARSE_TRACKED_EXTRA_OPTIONS),
            (
                PCRE2_UNGREEDY | PCRE2_DUPNAMES,
                PARSE_TRACKED_EXTRA_OPTIONS & !PCRE2_EXTRA_CASELESS_RESTRICT
            )
        );
    }

    #[test]
    fn setting_inside_a_group_keeps_the_block_of_the_outer_level() {
        let both = PCRE2_CASELESS | PCRE2_DOTALL;
        let mut expected = options_item(PCRE2_CASELESS, 0).to_vec();
        expected.push(capture(1));
        expected.extend(options_item(both, 0));
        expected.extend([A, KET]);
        expected.extend(options_item(both, 0));
        assert_eq!(parse(b"(?i)((?s)a)(?s)"), Ok(expected));
    }

    #[test]
    fn groups_in_a_row_do_not_fill_the_nest_stack() {
        for group in [&b"(?:a)"[..], b"((?i)a)", b"(?|a)", b"(?i)"] {
            assert!(parse(&group.repeat(400)).is_ok());
        }
    }

    #[test]
    fn only_a_branch_reset_group_resets_the_count() {
        assert_eq!(capture_numbers(b"(?:(a)|(b))(c)"), [1, 2, 3]);
        assert_eq!(capture_numbers(b"(?i:(a)|(b))(c)"), [1, 2, 3]);
        // A later branch with fewer groups does not lower the count.
        assert_eq!(capture_numbers(b"(?|(a)(b)|(c)|(d))(e)"), [1, 2, 1, 1, 3]);
    }

    #[test]
    fn nesting_limit_is_checked_before_the_next_item() {
        // The check comes first in the loop, before quotes and comments.
        assert_eq!(limited(b"(((?#x)", 0, 1), Err((ERR19, 2)));
        assert_eq!(limited(b"((\\Q\\E", 0, 1), Err((ERR19, 2)));
        // At the end of the pattern the open groups are the error.
        assert_eq!(limited(b"((?:", 0, 1), Err((ERR14, 4)));
        assert_eq!(limited(b"(?|", 0, 0), Err((ERR14, 3)));
    }

    #[test]
    fn count_of_open_groups_wraps_as_in_the_original() {
        let mut pattern = b"(".repeat(65536);
        pattern.push(b'a');
        // The count has 16 bits. With 65536 open groups it is back at zero,
        // and the pattern passes as balanced. The original then fails in
        // the code generator with ERR86 at offset 0.
        assert!(limited(&pattern, PCRE2_NO_AUTO_CAPTURE, u32::MAX).is_ok());
        assert_eq!(
            limited(&pattern, PCRE2_NO_AUTO_CAPTURE, 65534),
            Err((ERR19, 65535))
        );
        assert_eq!(
            limited(&pattern[1..], PCRE2_NO_AUTO_CAPTURE, u32::MAX),
            Err((ERR14, 65536))
        );
        // A closing parenthesis after them has no group to close.
        pattern.push(b')');
        assert_eq!(
            limited(&pattern, PCRE2_NO_AUTO_CAPTURE, u32::MAX),
            Err((ERR22, 65537))
        );
        let nested = b"(?:".repeat(65536);
        assert_eq!(limited(&nested, 0, u32::MAX), Err((ERR84, 375 * 3 + 2)));
    }

    #[test]
    fn error_offset_stays_inside_the_pattern() {
        // In UTF mode a lone byte of NEL counts as a newline of two bytes,
        // which must not carry the position past the end.
        let pattern = b"(#\x85";
        let mut cb = block(
            pattern,
            Newline {
                nltype: NLTYPE_ANY,
                nllen: 0,
                nl: [0, 0],
            },
        );
        let options = PCRE2_EXTENDED | PCRE2_UTF | PCRE2_NO_UTF_CHECK;
        assert_eq!(parse_regex(0, options, 0, &mut cb), Err(ERR14));
        assert_eq!(cb.erroroffset, 3);
    }
}
