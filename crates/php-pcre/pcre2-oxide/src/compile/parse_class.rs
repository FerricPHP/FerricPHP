//! The pass over a character class. After the class part of `parse_regex()`
//! in pcre2_compile.c, with `check_posix_syntax()` and `check_posix_name()`.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::byte_view::ByteView;
use super::errors::*;
use super::escape::{
    check_escape, ESC_b, ESC_d, ESC_h, ESC_p, ESC_s, ESC_v, ESC_w, ESC_B, ESC_D, ESC_E, ESC_H,
    ESC_N, ESC_P, ESC_Q, ESC_R, ESC_S, ESC_V, ESC_W, ESC_X,
};
use super::meta::*;
use super::parse::Parser;
use super::parse_ucp::{PosixSubstitute, POSIX_SUBSTITUTES};
use crate::code_unit::get_char_inc;
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::internal::PT_WORD;
use crate::memory::Memory;

// The states of a class for the analysis of ranges. The two OK values are
// the last ones.

/// After `[`, or after a range such as `[a-z`. A hyphen is a literal.
const RANGE_NO: u8 = 0;
/// After `[1-`. The item added last is a range code.
const RANGE_STARTED: u8 = 1;
/// After `[\d`. `-]` is allowed, `-1]` is not.
const RANGE_FORBID_NO: u8 = 2;
/// After `[\d-`.
const RANGE_FORBID_STARTED: u8 = 3;
/// After `[\1`. A hyphen may start a range.
const RANGE_OK_ESCAPED: u8 = 4;
/// After `[1`. A hyphen may start a range.
const RANGE_OK_LITERAL: u8 = 5;

// The states of an extended class for the analysis of operators.

/// At the start of an expression.
const CLASS_OP_EMPTY: u8 = 0;
/// After an operand. An operator can follow.
const CLASS_OP_OPERAND: u8 = 1;
/// After an operator. An operand must follow.
const CLASS_OP_OPERATOR: u8 = 2;

// The kinds of class. The two for Perl are the last ones.

/// An ordinary class `[...]`.
const CLASS_MODE_NORMAL: u8 = 0;
/// An extended class `[...]` in the style of UTS#18.
const CLASS_MODE_ALT_EXT: u8 = 1;
/// An extended class of Perl, `(?[...])`.
pub(super) const CLASS_MODE_PERL_EXT: u8 = 2;
/// A class inside an extended class of Perl, `(?[ [...] ])`.
const CLASS_MODE_PERL_EXT_LEAF: u8 = 3;

/// The limit on the nesting of classes.
const ECLASS_NEST_LIMIT: usize = 15;

/// The flag in a class start item that tells an extended class.
pub(super) const CLASS_IS_ECLASS: u32 = 0x1;

/// The names of the POSIX classes. The index of a name is the number of the
/// class in the parsed pattern.
const POSIX_NAMES: [&[u8]; 14] = [
    b"alpha", b"lower", b"upper", b"alnum", b"ascii", b"blank", b"cntrl", b"digit", b"graph",
    b"print", b"punct", b"space", b"word", b"xdigit",
];

// The numbers of some POSIX classes.
const PC_DIGIT: usize = 7;
const PC_XDIGIT: usize = 13;

/// Checks for the syntax of a POSIX item, `[:name:]`, `[.name.]` or
/// `[=name=]`, at the character after the opening bracket. Returns the
/// position of the terminator before the closing bracket.
fn check_posix_syntax<U: CodeUnit>(pattern: ByteView<U>, ptr: usize) -> Option<usize> {
    let end = pattern.len();
    let terminator = pattern[ptr];
    let mut p = ptr + 1;
    while end - p >= 2 {
        if pattern[p] == b'\\' && (pattern[p + 1] == b']' || pattern[p + 1] == b'\\') {
            p += 1;
        } else if (pattern[p] == b'[' && pattern[p + 1] == terminator) || pattern[p] == b']' {
            return None;
        } else if pattern[p] == terminator && pattern[p + 1] == b']' {
            return Some(p);
        }
        p += 1;
    }
    None
}

/// Finds the number of a POSIX class by its name, which stands in the
/// pattern from `start` up to `end`.
fn check_posix_name<U: CodeUnit>(pattern: ByteView<U>, start: usize, end: usize) -> Option<usize> {
    let length = end.checked_sub(start)?;
    POSIX_NAMES
        .iter()
        .position(|&known| pattern.is(start, length, known))
}

/// The state of the pass over a class and the classes nested in it.
struct ClassState {
    /// The depth of nesting minus one. It is negative before the first
    /// class starts.
    depth_m1: i32,
    maxdepth_m1: i32,
    range_state: u8,
    op_state: u8,
    mode_state: u8,
    /// The index of the start item of the current class, while the class
    /// can still turn out to be an extended one.
    class_start: Option<usize>,
    /// The position after the hyphen that must not start a range.
    range_forbid_ptr: usize,
    /// The operator that each level of nesting uses, or zero.
    op_used: [u8; ECLASS_NEST_LIMIT],
}

impl<U: CodeUnit, M: Memory> Parser<'_, '_, '_, U, M> {
    /// Marks the class that is being read as an extended class.
    fn mark_eclass(&mut self, state: &mut ClassState) {
        if let Some(start) = state.class_start.take() {
            self.parsed[start] |= CLASS_IS_ECLASS;
        }
    }

    /// A hyphen before the end of a class, a nested class or an operator is
    /// a literal.
    fn dangling_hyphen(&mut self, state: &ClassState) {
        if state.range_state == RANGE_STARTED {
            if let Some(last) = self.parsed.last_mut() {
                *last = u32::from(b'-');
            }
        }
    }

    /// Adds a literal character to a class, which may end a range or start
    /// one.
    fn class_literal(
        &mut self,
        state: &mut ClassState,
        c: u32,
        char_is_literal: bool,
    ) -> Result<(), i32> {
        // No implicit union in an extended class of Perl.
        if state.op_state == CLASS_OP_OPERAND && state.mode_state == CLASS_MODE_PERL_EXT {
            return Err(ERR113);
        }

        if state.range_state == RANGE_STARTED {
            let count = self.parsed.len();
            let first = self.parsed[count - 2];
            if c == first {
                // A range of one character is the character.
                self.parsed.pop();
            } else if first > c {
                // php-pcre: 10.44 points at the range's last code unit
                // (FAILED_BACK).
                self.ptr -= 1;
                return Err(ERR8);
            } else {
                if !char_is_literal && self.parsed[count - 1] == META_RANGE_LITERAL {
                    self.parsed[count - 1] = META_RANGE_ESCAPED;
                }
                self.literal(c);
            }
            state.range_state = RANGE_NO;
            state.op_state = CLASS_OP_OPERAND;
        } else if state.range_state == RANGE_FORBID_STARTED {
            self.ptr = state.range_forbid_ptr;
            return Err(ERR50);
        } else {
            // The character may start a range.
            state.range_state = if char_is_literal {
                RANGE_OK_LITERAL
            } else {
                RANGE_OK_ESCAPED
            };
            state.op_state = CLASS_OP_OPERAND;
            self.literal(c);
        }
        Ok(())
    }

    /// Handles an opening square bracket in the main part of a pattern. The
    /// position is after the bracket.
    pub(super) fn open_class(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;

        // Another regex library uses the ugly syntax [[:<:]] and [[:>:]]
        // for the start and the end of a word. They are illegal otherwise,
        // so they are recognized and stand for \b(?=\w) and \b(?<=\w).
        let word_start = pattern.has_at(self.ptr, b"[:<:]]");
        if word_start || pattern.has_at(self.ptr, b"[:>:]]") {
            self.parsed.push(META_ESCAPE + ESC_b as u32);
            if word_start {
                self.parsed.push(META_LOOKAHEAD);
            } else {
                self.parsed.push(META_LOOKBEHIND);
                self.cb.has_lookbehind = true;
                // The offset is for an error that cannot occur here.
                self.put_offset(0);
            }
            if self.options & PCRE2_UCP == 0 {
                self.parsed.push(META_ESCAPE + ESC_w as u32);
            } else {
                self.push_property(ESC_p, u16::from(PT_WORD), 0);
            }
            self.parsed.push(META_KET);
            self.ptr += 6;
            self.okquantifier = true;
            return Ok(());
        }

        // POSIX items are supported inside a class. Perl gives an error for
        // them at the top level, and so does this.
        if matches!(pattern.get(self.ptr), Some(b':' | b'.' | b'='))
            && check_posix_syntax(pattern, self.ptr).is_some()
        {
            let code = if pattern[self.ptr] == b':' {
                ERR12
            } else {
                ERR13
            };
            // php-pcre: 10.44 points at the bracket.
            self.ptr -= 1;
            return Err(code);
        }

        let mode_state = if self.options & PCRE2_ALT_EXTENDED_CLASS != 0 {
            CLASS_MODE_ALT_EXT
        } else {
            CLASS_MODE_NORMAL
        };
        self.parse_class_in_regex(mode_state)
    }

    /// The pass over a class, from its opening bracket, which is before the
    /// position, to its end. Classes can be nested with
    /// PCRE2_ALT_EXTENDED_CLASS and in the form `(?[...])`.
    pub(super) fn parse_class_in_regex(&mut self, mode_state: u8) -> Result<(), i32> {
        let pattern = self.pattern;
        let end = pattern.len();
        self.okquantifier = true;

        let mut state = ClassState {
            depth_m1: -1,
            maxdepth_m1: -1,
            range_state: RANGE_NO,
            op_state: CLASS_OP_EMPTY,
            mode_state,
            class_start: None,
            range_forbid_ptr: 0,
            op_used: [0; ECLASS_NEST_LIMIT],
        };

        // The loop starts with the opening bracket as its character.
        let mut c = u32::from(b'[');
        loop {
            // What `parse_class_element` reads ahead is the next character.
            match self.parse_class_element(&mut state, c)? {
                ClassStep::Next => {
                    if self.ptr >= end {
                        return Err(
                            if state.mode_state == CLASS_MODE_ALT_EXT
                                && state.depth_m1 == 0
                                && state.maxdepth_m1 == 1
                            {
                                // A terminating ] is missing after [ [ ]...
                                ERR112
                            } else {
                                ERR6
                            },
                        );
                    }
                    c = get_char_inc(self.upattern, &mut self.ptr, self.utf);
                }
                ClassStep::Loaded(next) => c = next,
                ClassStep::End => return Ok(()),
            }
        }
    }

    /// Handles one item of a class, which starts with the character `c`.
    fn parse_class_element(
        &mut self,
        state: &mut ClassState,
        mut c: u32,
    ) -> Result<ClassStep, i32> {
        let pattern = self.pattern;
        let end = pattern.len();
        let is = |c: u32, byte: u8| c == u32::from(byte);
        let blank = |c: u32| is(c, b' ') || is(c, b'\t');

        // Inside \Q...\E everything is a literal except \E.
        if self.inescq {
            if is(c, b'\\') && pattern.get(self.ptr) == Some(&b'E') {
                self.inescq = false;
                self.ptr += 1;
                return Ok(ClassStep::Next);
            }
            // A quoted character is not allowed in an extended class of
            // Perl. An empty \Q\E is.
            if state.mode_state == CLASS_MODE_PERL_EXT {
                return Err(ERR116);
            }
            self.class_literal(state, c, true)?;
            return Ok(ClassStep::Next);
        }

        // Skip space and tab, and only these, in the longer extended mode
        // and anywhere in an extended class of Perl.
        if blank(c)
            && (self.options & PCRE2_EXTENDED_MORE != 0 || state.mode_state >= CLASS_MODE_PERL_EXT)
        {
            return Ok(ClassStep::Next);
        }

        // A POSIX class name. Perl allows a negation of the form [:^name:].
        // A bracket that does not match the syntax is a literal. The POSIX
        // collating elements [.ch.] and [=ch=] are recognized and faulted.
        let posix_end = if state.depth_m1 >= 0
            && is(c, b'[')
            && end - self.ptr >= 3
            && matches!(pattern[self.ptr], b':' | b'.' | b'=')
        {
            check_posix_syntax(pattern, self.ptr)
        } else {
            None
        };

        if let Some(terminator) = posix_end {
            // Perl takes a hyphen before or after a POSIX class as a
            // literal and warns about it. Here it is an error.
            // php-pcre: 10.44 points after the opening bracket.
            if state.range_state == RANGE_STARTED {
                return Err(ERR50);
            }
            if state.range_state == RANGE_FORBID_STARTED {
                self.ptr = state.range_forbid_ptr;
                return Err(ERR50);
            }
            // No implicit union in an extended class of Perl.
            if state.op_state == CLASS_OP_OPERAND && state.mode_state == CLASS_MODE_PERL_EXT {
                self.ptr = terminator + 2;
                return Err(ERR113);
            }
            // php-pcre: 10.44 points at the opening bracket (FAILED_BACK).
            if pattern[self.ptr] != b':' {
                self.ptr -= 1;
                return Err(ERR13);
            }

            self.ptr += 1;
            let posix_negate = pattern[self.ptr] == b'^';
            if posix_negate {
                self.ptr += 1;
            }
            // php-pcre: 10.44 points at the name of an unknown class.
            let Some(posix_class) = check_posix_name(pattern, self.ptr, terminator) else {
                return Err(ERR30);
            };
            self.ptr = terminator + 2;

            // A hyphen after the class must not start a range. php-pcre:
            // 10.44 faults one at once, unless it is the last character.
            self.hyphen_after_set(state)?;
            state.range_state = RANGE_NO;
            state.op_state = CLASS_OP_OPERAND;

            // With PCRE2_UCP some POSIX classes stand for Unicode
            // properties, unless an option keeps them to ASCII.
            if self.options & PCRE2_UCP != 0
                && self.xoptions & PCRE2_EXTRA_ASCII_POSIX == 0
                && !(self.xoptions & PCRE2_EXTRA_ASCII_DIGIT != 0
                    && (posix_class == PC_DIGIT || posix_class == PC_XDIGIT))
            {
                match POSIX_SUBSTITUTES[posix_class] {
                    PosixSubstitute::Property(ptype, pdata) => {
                        let escape = if posix_negate { ESC_P } else { ESC_p };
                        self.push_property(escape, u16::from(ptype), u16::from(pdata));
                        return Ok(ClassStep::Next);
                    }
                    PosixSubstitute::HorizontalSpace => {
                        let escape = if posix_negate { ESC_H } else { ESC_h };
                        self.parsed.push(META_ESCAPE + escape as u32);
                        return Ok(ClassStep::Next);
                    }
                    PosixSubstitute::Posix => {}
                }
            }

            self.parsed.push(if posix_negate {
                META_POSIX_NEG
            } else {
                META_POSIX
            });
            self.parsed.push(posix_class as u32);
            return Ok(ClassStep::Next);
        }

        // The start of the outermost class or of a nested class.
        if (is(c, b'[')
            && (state.depth_m1 < 0
                || state.mode_state == CLASS_MODE_ALT_EXT
                || state.mode_state == CLASS_MODE_PERL_EXT))
            || (is(c, b'(') && state.mode_state == CLASS_MODE_PERL_EXT)
        {
            let start_c = c;
            // A bracket inside an extended class of Perl starts a leaf.
            let new_mode_state = if is(start_c, b'[')
                && state.mode_state == CLASS_MODE_PERL_EXT
                && state.depth_m1 >= 0
            {
                CLASS_MODE_PERL_EXT_LEAF
            } else {
                state.mode_state
            };

            // -[ at the start of a nested class is a literal hyphen.
            self.dangling_hyphen(state);

            if state.op_state == CLASS_OP_OPERAND && state.mode_state == CLASS_MODE_PERL_EXT {
                return Err(ERR113);
            }
            if state.depth_m1 >= ECLASS_NEST_LIMIT as i32 - 1 {
                // The error points at the bracket.
                self.ptr -= 1;
                return Err(ERR107);
            }

            // The start of the class. A circumflex negates it. \Q\E, \E,
            // and space or tab in the longer extended mode, are skipped
            // before and after the circumflex, for compatibility with Perl.
            let mut negate_class = false;
            loop {
                if self.ptr >= end {
                    // php-pcre: 10.44 goes on with the last character it
                    // read, and the backslash of a skipped \E or \Q\E is
                    // then an escape at the end of the pattern.
                    if is(c, b'\\') {
                        return Err(ERR1);
                    }
                    return Err(if is(start_c, b'(') { ERR14 } else { ERR6 });
                }
                c = get_char_inc(self.upattern, &mut self.ptr, self.utf);
                if new_mode_state == CLASS_MODE_PERL_EXT {
                    break;
                } else if is(c, b'\\') {
                    if pattern.get(self.ptr) == Some(&b'E') {
                        self.ptr += 1;
                    } else if pattern.has_at(self.ptr, b"Q\\E") {
                        self.ptr += 3;
                    } else {
                        break;
                    }
                } else if blank(c)
                    && (self.options & PCRE2_EXTENDED_MORE != 0
                        || new_mode_state >= CLASS_MODE_PERL_EXT)
                {
                    continue;
                } else if !negate_class && is(c, b'^') {
                    negate_class = true;
                } else {
                    break;
                }
            }

            // Now c is the first real character of the class. An empty
            // class is allowed with its option only, and not in an extended
            // class of Perl.
            if is(c, b']')
                && self.cb.external_options & PCRE2_ALLOW_EMPTY_CLASS != 0
                && new_mode_state < CLASS_MODE_PERL_EXT
            {
                self.mark_eclass(state);
                self.parsed.push(if negate_class {
                    META_CLASS_EMPTY_NOT
                } else {
                    META_CLASS_EMPTY
                });
                // The depth stays. At the top level the class is over.
                if state.depth_m1 < 0 {
                    return Ok(ClassStep::End);
                }
                state.range_state = RANGE_NO;
                state.op_state = CLASS_OP_OPERAND;
                return Ok(ClassStep::Next);
            }

            // Enter a class that is not empty.
            self.mark_eclass(state);
            state.class_start = Some(self.parsed.len());
            self.parsed.push(if negate_class {
                META_CLASS_NOT
            } else {
                META_CLASS
            });
            state.range_state = RANGE_NO;
            state.op_state = CLASS_OP_EMPTY;
            state.mode_state = new_mode_state;
            state.depth_m1 += 1;
            state.maxdepth_m1 = state.maxdepth_m1.max(state.depth_m1);
            // No operator was seen yet at the new depth.
            state.op_used[state.depth_m1 as usize] = 0;

            // A closing bracket at the start of a class is a literal.
            if is(c, b']') && new_mode_state != CLASS_MODE_PERL_EXT {
                state.range_state = RANGE_OK_LITERAL;
                state.op_state = CLASS_OP_OPERAND;
                self.literal(c);
                return Ok(ClassStep::Next);
            }
            return Ok(ClassStep::Loaded(c));
        }

        // The end of a class.
        if is(c, b']') || (is(c, b')') && state.mode_state == CLASS_MODE_PERL_EXT) {
            // In an extended class of Perl a bracket closes a bracket and a
            // parenthesis closes a parenthesis.
            if state.mode_state == CLASS_MODE_PERL_EXT {
                if is(c, b']') && state.depth_m1 != 0 {
                    self.ptr -= 1;
                    return Err(ERR14);
                }
                if is(c, b')') && state.depth_m1 < 1 {
                    return Err(ERR22);
                }
            }
            // No operator at the end, and no empty expression in Perl.
            if state.op_state == CLASS_OP_OPERATOR {
                return Err(ERR110);
            }
            if state.mode_state == CLASS_MODE_PERL_EXT && state.op_state == CLASS_OP_EMPTY {
                return Err(ERR114);
            }

            // -] at the end of a class is a literal hyphen.
            self.dangling_hyphen(state);
            self.parsed.push(META_CLASS_END);

            state.depth_m1 -= 1;
            if state.depth_m1 < 0 {
                // The closing parenthesis of (?[...]) follows.
                if state.mode_state == CLASS_MODE_PERL_EXT {
                    if pattern.get(self.ptr) != Some(&b')') {
                        return Err(ERR115);
                    }
                    self.ptr += 1;
                }
                return Ok(ClassStep::End);
            }

            // Back in the containing class.
            state.range_state = RANGE_NO;
            state.op_state = CLASS_OP_OPERAND;
            if state.mode_state == CLASS_MODE_PERL_EXT_LEAF {
                state.mode_state = CLASS_MODE_PERL_EXT;
            }
            state.class_start = None;
            return Ok(ClassStep::Next);
        }

        // A binary set operator of Perl.
        if state.mode_state == CLASS_MODE_PERL_EXT
            && (is(c, b'+') || is(c, b'|') || is(c, b'-') || is(c, b'&') || is(c, b'^'))
        {
            if state.op_state != CLASS_OP_OPERAND {
                return Err(ERR109);
            }
            self.mark_eclass(state);
            self.parsed.push(match c as u8 {
                b'+' | b'|' => META_ECLASS_OR,
                b'-' => META_ECLASS_SUB,
                b'&' => META_ECLASS_AND,
                _ => META_ECLASS_XOR,
            });
            state.range_state = RANGE_NO;
            state.op_state = CLASS_OP_OPERATOR;
            return Ok(ClassStep::Next);
        }

        // The unary set operator of Perl, which stands at the start of an
        // expression or after an operator.
        if state.mode_state == CLASS_MODE_PERL_EXT && is(c, b'!') {
            if state.op_state == CLASS_OP_OPERAND {
                return Err(ERR113);
            }
            self.mark_eclass(state);
            self.parsed.push(META_ECLASS_NOT);
            state.range_state = RANGE_NO;
            state.op_state = CLASS_OP_OPERATOR;
            return Ok(ClassStep::Next);
        }

        // A set operator of UTS#18, which is a doubled character.
        if state.mode_state == CLASS_MODE_ALT_EXT
            && (is(c, b'|') || is(c, b'-') || is(c, b'&') || is(c, b'~'))
            && pattern.get(self.ptr).is_some_and(|&next| is(c, next))
        {
            let operator = c as u8;
            self.ptr += 1;

            // Three in a row are an error. The offset is after all of them.
            if pattern.get(self.ptr) == Some(&operator) {
                while pattern.get(self.ptr) == Some(&operator) {
                    self.ptr += 1;
                }
                return Err(ERR108);
            }
            if state.op_state != CLASS_OP_OPERAND {
                return Err(ERR109);
            }
            // Operators of different kinds are not mixed, as in [A--B&&C].
            let used = state.op_used[state.depth_m1 as usize];
            if used != 0 && used != operator {
                return Err(ERR111);
            }
            self.mark_eclass(state);

            // A hyphen before an operator is a literal.
            self.dangling_hyphen(state);
            self.parsed.push(match operator {
                b'|' => META_ECLASS_OR,
                b'-' => META_ECLASS_SUB,
                b'&' => META_ECLASS_AND,
                _ => META_ECLASS_XOR,
            });
            state.range_state = RANGE_NO;
            state.op_state = CLASS_OP_OPERATOR;
            state.op_used[state.depth_m1 as usize] = operator;
            return Ok(ClassStep::Next);
        }

        // An escape in a class.
        if is(c, b'\\') {
            let after_backslash = self.ptr;
            let (escape, c) = match check_escape(
                self.upattern,
                &mut self.ptr,
                self.options,
                self.xoptions,
                self.cb.bracount,
                true,
                Some(&mut self.cb.external_flags),
            ) {
                Ok(found) => found,
                Err(code) => {
                    if self.xoptions & PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL == 0
                        || state.mode_state >= CLASS_MODE_PERL_EXT
                    {
                        return Err(code);
                    }
                    // The character after the backslash is a literal.
                    self.ptr = after_backslash;
                    let c = if self.ptr >= end {
                        u32::from(b'\\')
                    } else {
                        get_char_inc(self.upattern, &mut self.ptr, self.utf)
                    };
                    (0, c)
                }
            };

            match escape {
                // The code point of an escaped character.
                0 => {
                    self.class_literal(state, c, false)?;
                    return Ok(ClassStep::Next);
                }
                // \b is backspace in a class.
                ESC_b => {
                    self.class_literal(state, 0x08, false)?;
                    return Ok(ClassStep::Next);
                }
                ESC_Q => {
                    self.inescq = true;
                    return Ok(ClassStep::Next);
                }
                // An orphan \E is ignored.
                ESC_E => return Ok(ClassStep::Next),

                // php-pcre: 10.44 faults \B, \R and \X before a pending
                // range, pointing at the letter.
                ESC_B | ESC_R | ESC_X => {
                    self.ptr -= 1;
                    return Err(ERR7);
                }
                _ => {}
            }

            // The escapes that reach this point stand for a set of
            // characters, which can neither start nor end a range. Perl
            // takes the hyphen as a literal and warns. Here it is an error.
            // php-pcre: 10.44 checks this before the kind of escape.
            if state.range_state == RANGE_STARTED {
                return Err(ERR50);
            }
            if state.range_state == RANGE_FORBID_STARTED {
                self.ptr = state.range_forbid_ptr;
                return Err(ERR50);
            }

            match escape {
                // Perl does not permit \N in a class either.
                ESC_N => return Err(ERR71),

                ESC_H | ESC_h | ESC_V | ESC_v => self.parsed.push(META_ESCAPE + escape as u32),

                // These may stand for Unicode properties with PCRE2_UCP.
                ESC_d | ESC_D | ESC_s | ESC_S | ESC_w | ESC_W => self.handle_escdsw(escape),

                ESC_P | ESC_p => self.class_property(escape)?,

                // All the others are errors in a class. php-pcre: \k too
                // (10.44 has no literal \k in a class), and 10.44 points at
                // the letter.
                _ => {
                    self.ptr -= 1;
                    return Err(ERR7);
                }
            }
            if state.op_state == CLASS_OP_OPERAND && state.mode_state == CLASS_MODE_PERL_EXT {
                return Err(ERR113);
            }
            // php-pcre: 10.44 faults a following hyphen at once, unless it
            // is the last character, and has no deferred state.
            self.hyphen_after_set(state)?;
            state.range_state = RANGE_NO;
            state.op_state = CLASS_OP_OPERAND;
            return Ok(ClassStep::Next);
        }

        // An extended class of Perl has no unescaped literals and no
        // special meaning of the hyphen.
        if state.mode_state == CLASS_MODE_PERL_EXT {
            return Err(ERR116);
        }

        // A hyphen that may start a range.
        if is(c, b'-') && state.range_state >= RANGE_OK_ESCAPED {
            self.parsed.push(if state.range_state == RANGE_OK_LITERAL {
                META_RANGE_LITERAL
            } else {
                META_RANGE_ESCAPED
            });
            state.range_state = RANGE_STARTED;
            return Ok(ClassStep::Next);
        }

        // A hyphen that must not start a range.
        if is(c, b'-') && state.range_state == RANGE_FORBID_NO {
            self.parsed.push(u32::from(b'-'));
            state.range_state = RANGE_FORBID_STARTED;
            state.range_forbid_ptr = self.ptr;
            return Ok(ClassStep::Next);
        }

        // A literal character.
        self.class_literal(state, c, true)?;
        Ok(ClassStep::Next)
    }

    /// php-pcre: 10.44's check after an escape or a POSIX class in a class:
    /// a hyphen that is not the last character of the pattern before `]`
    /// is an error, at the hyphen. 10.44 has only the ordinary mode of a
    /// class; the extended ones keep their rules.
    fn hyphen_after_set(&self, state: &ClassState) -> Result<(), i32> {
        let pattern = self.pattern;
        if state.mode_state == CLASS_MODE_NORMAL
            && self.ptr + 1 < pattern.len()
            && pattern[self.ptr] == b'-'
            && pattern[self.ptr + 1] != b']'
        {
            return Err(ERR50);
        }
        Ok(())
    }
}

/// How the pass over a class goes on after an item.
enum ClassStep {
    /// The next character of the pattern is read.
    Next,
    /// The next character is read already.
    Loaded(u32),
    /// The outermost class is closed.
    End,
}

#[cfg(test)]
mod tests {
    use super::super::escape::ESC_d;
    use super::super::test_support::*;
    use super::*;

    fn alt(pattern: &[u8]) -> Result<Vec<u32>, (i32, usize)> {
        parse_with(pattern, PCRE2_ALT_EXTENDED_CLASS, 0)
    }

    const Z: u32 = b'z' as u32;
    const HYPHEN: u32 = b'-' as u32;
    const CLASS: u32 = META_CLASS;
    const NOT: u32 = META_CLASS_NOT;
    const END: u32 = META_CLASS_END;
    const ECLASS: u32 = META_CLASS | CLASS_IS_ECLASS;

    #[test]
    fn class_lists_its_characters() {
        assert_eq!(parse(b"[ab]"), Ok(vec![CLASS, A, B, END]));
        assert_eq!(parse(b"[^a]"), Ok(vec![NOT, A, END]));
        assert_eq!(parse(b"[a]+"), Ok(vec![CLASS, A, END, META_PLUS]));
        assert_eq!(
            parse(b"[.*(|^$]"),
            Ok(vec![
                CLASS,
                u32::from(b'.'),
                u32::from(b'*'),
                u32::from(b'('),
                u32::from(b'|'),
                u32::from(b'^'),
                u32::from(b'$'),
                END
            ])
        );
        assert_eq!(
            parse_with("[é€]".as_bytes(), PCRE2_UTF, 0),
            Ok(vec![CLASS, 0xe9, 0x20ac, END])
        );
    }

    #[test]
    fn closing_bracket_at_the_start_is_a_literal() {
        let bracket = u32::from(b']');
        assert_eq!(parse(b"[]a]"), Ok(vec![CLASS, bracket, A, END]));
        assert_eq!(parse(b"[^]a]"), Ok(vec![NOT, bracket, A, END]));
        assert_eq!(
            parse(b"[]-a]"),
            Ok(vec![CLASS, bracket, META_RANGE_LITERAL, A, END])
        );
        assert_eq!(parse(b"[]"), Err((ERR6, 2)));
        assert_eq!(parse(b"[^]"), Err((ERR6, 3)));
    }

    #[test]
    fn empty_class_needs_its_option() {
        let empty = PCRE2_ALLOW_EMPTY_CLASS;
        assert_eq!(parse_with(b"[]", empty, 0), Ok(vec![META_CLASS_EMPTY]));
        assert_eq!(
            parse_with(b"[^]a", empty, 0),
            Ok(vec![META_CLASS_EMPTY_NOT, A])
        );
        // After an empty class a closing bracket is text.
        assert_eq!(
            parse_with(b"[]]", empty, 0),
            Ok(vec![META_CLASS_EMPTY, u32::from(b']')])
        );
    }

    #[test]
    fn unterminated_class_is_an_error() {
        assert_eq!(parse(b"["), Err((ERR6, 1)));
        assert_eq!(parse(b"[a"), Err((ERR6, 2)));
        assert_eq!(parse(b"[^"), Err((ERR6, 2)));
        assert_eq!(parse(b"[a\\]"), Err((ERR6, 4)));
        assert_eq!(parse(b"[\\Qa]"), Err((ERR6, 5)));
    }

    #[test]
    fn hyphen_between_characters_makes_a_range() {
        assert_eq!(
            parse(b"[a-z]"),
            Ok(vec![CLASS, A, META_RANGE_LITERAL, Z, END])
        );
        // An escape at either end makes the range an escaped one.
        assert_eq!(
            parse(b"[\\x61-z]"),
            Ok(vec![CLASS, A, META_RANGE_ESCAPED, Z, END])
        );
        assert_eq!(
            parse(b"[a-\\x7a]"),
            Ok(vec![CLASS, A, META_RANGE_ESCAPED, Z, END])
        );
        // A range of one character is the character.
        assert_eq!(parse(b"[a-a]"), Ok(vec![CLASS, A, END]));
        assert_eq!(parse(b"[z-a]"), Err((ERR8, 3)));
        assert_eq!(parse(b"[a-\\x60]"), Err((ERR8, 6)));
    }

    #[test]
    fn hyphen_at_an_edge_is_a_literal() {
        assert_eq!(parse(b"[a-]"), Ok(vec![CLASS, A, HYPHEN, END]));
        assert_eq!(parse(b"[-a]"), Ok(vec![CLASS, HYPHEN, A, END]));
        assert_eq!(parse(b"[-]"), Ok(vec![CLASS, HYPHEN, END]));
        // After a range a hyphen starts no new range.
        assert_eq!(
            parse(b"[a-z-b]"),
            Ok(vec![CLASS, A, META_RANGE_LITERAL, Z, HYPHEN, B, END])
        );
        assert_eq!(
            parse(b"[--a]"),
            Ok(vec![CLASS, HYPHEN, META_RANGE_LITERAL, A, END])
        );
    }

    #[test]
    fn class_escapes_stand_for_sets_or_characters() {
        assert_eq!(parse(b"[\\d]"), Ok(vec![CLASS, esc(ESC_d), END]));
        assert_eq!(
            parse(b"[\\w\\S\\h\\V]"),
            Ok(vec![
                CLASS,
                esc(ESC_w),
                esc(ESC_S),
                esc(ESC_h),
                esc(ESC_V),
                END
            ])
        );
        // \b is backspace, and \g is a letter. php-pcre: in 10.44 \k is an
        // error there.
        assert_eq!(parse(b"[\\b]"), Ok(vec![CLASS, 0x08, END]));
        assert_eq!(parse(b"[\\g]"), Ok(vec![CLASS, u32::from(b'g'), END]));
        assert_eq!(parse(b"[\\k\\g]"), Err((ERR7, 2)));
        assert_eq!(
            parse(b"[\\n\\]\\\\]"),
            Ok(vec![CLASS, 0x0a, u32::from(b']'), 0x5c, END])
        );
        assert_eq!(parse(b"[\\12]"), Ok(vec![CLASS, 0x0a, END]));
    }

    #[test]
    fn some_escapes_are_errors_in_a_class() {
        for escape in ["B", "R", "X", "A", "Z", "z", "G", "K", "C"] {
            let pattern = format!("[\\{escape}]");
            assert_eq!(parse(pattern.as_bytes()), Err((ERR7, 2)), "{pattern}");
        }
        assert_eq!(parse(b"[\\N]"), Err((ERR71, 3)));
        // php-pcre: 10.44 reads the quantifier, then refuses \N.
        assert_eq!(parse(b"[\\N{3}]"), Err((ERR71, 3)));
        assert_eq!(parse(b"[\\j]"), Err((ERR3, 2)));
        assert_eq!(
            parse_with(b"[\\j-z]", 0, PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL),
            Ok(vec![CLASS, u32::from(b'j'), META_RANGE_ESCAPED, Z, END])
        );
    }

    #[test]
    fn set_escape_cannot_be_an_end_of_a_range() {
        assert_eq!(parse(b"[\\d-]"), Ok(vec![CLASS, esc(ESC_d), HYPHEN, END]));
        assert_eq!(parse(b"[a-\\d]"), Err((ERR50, 5)));
        // The error points after the hyphen that follows the set.
        assert_eq!(parse(b"[\\d-z]"), Err((ERR50, 3)));
        assert_eq!(parse(b"[\\d-\\w]"), Err((ERR50, 3)));
        assert_eq!(parse(b"[\\d-\\x41]"), Err((ERR50, 3)));
    }

    #[test]
    fn quoted_text_in_a_class_is_literal() {
        assert_eq!(parse(b"[\\Qa-z\\E]"), Ok(vec![CLASS, A, HYPHEN, Z, END]));
        assert_eq!(parse(b"[\\Q]\\E]"), Ok(vec![CLASS, u32::from(b']'), END]));
        assert_eq!(
            parse(b"[a\\E-z]"),
            Ok(vec![CLASS, A, META_RANGE_LITERAL, Z, END])
        );
        // Quotes and \E are skipped before and after the circumflex.
        assert_eq!(parse(b"[\\Q\\E^\\Ea]"), Ok(vec![NOT, A, END]));
        assert_eq!(parse(b"[\\E]a]"), Ok(vec![CLASS, u32::from(b']'), A, END]));
    }

    #[test]
    fn posix_classes_are_named_inside_a_class() {
        assert_eq!(parse(b"[[:alpha:]]"), Ok(vec![CLASS, META_POSIX, 0, END]));
        assert_eq!(
            parse(b"[^[:^digit:]a]"),
            Ok(vec![NOT, META_POSIX_NEG, 7, A, END])
        );
        for (name, number) in POSIX_NAMES.iter().zip(0..) {
            let pattern = [b"[[:", *name, b":]]"].concat();
            assert_eq!(parse(&pattern), Ok(vec![CLASS, META_POSIX, number, END]));
        }
        assert_eq!(parse(b"[[:bogus:]]"), Err((ERR30, 3)));
        assert_eq!(parse(b"[[:^:]]"), Err((ERR30, 4)));
        assert_eq!(parse(b"[[:ALPHA:]]"), Err((ERR30, 3)));
        // Collating elements are not supported.
        assert_eq!(parse(b"[[.a.]]"), Err((ERR13, 1)));
        assert_eq!(parse(b"[[=a=]]"), Err((ERR13, 1)));
        // What does not match the syntax is text.
        assert_eq!(
            parse(b"[[:a]"),
            Ok(vec![CLASS, u32::from(b'['), u32::from(b':'), A, END])
        );
    }

    #[test]
    fn posix_class_cannot_be_an_end_of_a_range() {
        assert_eq!(
            parse(b"[[:digit:]-]"),
            Ok(vec![CLASS, META_POSIX, 7, HYPHEN, END])
        );
        assert_eq!(parse(b"[[:digit:]-z]"), Err((ERR50, 10)));
        assert_eq!(parse(b"[a-[:digit:]]"), Err((ERR50, 4)));
        assert_eq!(parse(b"[[:digit:]-[:alpha:]]"), Err((ERR50, 10)));
    }

    #[test]
    fn posix_item_outside_a_class_is_an_error() {
        assert_eq!(parse(b"[:alpha:]"), Err((ERR12, 0)));
        assert_eq!(parse(b"a[:x:]b"), Err((ERR12, 1)));
        assert_eq!(parse(b"[.a.]"), Err((ERR13, 0)));
        assert_eq!(parse(b"[=a=]"), Err((ERR13, 0)));
        // Without the end of the item it is a class.
        assert_eq!(parse(b"[:a]"), Ok(vec![CLASS, u32::from(b':'), A, END]));
    }

    #[test]
    fn word_boundary_classes_of_another_library_are_recognized() {
        assert_eq!(
            parse(b"[[:<:]]a"),
            Ok(vec![esc(ESC_b), META_LOOKAHEAD, esc(ESC_w), META_KET, A])
        );
        let mut cb = block(b"[[:>:]]+", LF);
        parse_regex(0, 0, 0, &mut cb).unwrap();
        assert_eq!(
            cb.parsed_pattern,
            [
                esc(ESC_b),
                META_LOOKBEHIND,
                0,
                0,
                esc(ESC_w),
                META_KET,
                META_PLUS,
                META_END
            ]
        );
        assert!(cb.has_lookbehind);
        // Inside a class they are errors.
        assert_eq!(parse(b"[a[:<:]]"), Err((ERR30, 4)));
    }

    #[test]
    fn longer_extended_mode_skips_blanks_in_a_class() {
        assert_eq!(
            parse_with(b"[ a\tb ]", PCRE2_EXTENDED_MORE, 0),
            Ok(vec![CLASS, A, B, END])
        );
        assert_eq!(
            parse_with(b"[ ^ a]", PCRE2_EXTENDED_MORE, 0),
            Ok(vec![NOT, A, END])
        );
        assert_eq!(
            parse_with(b"[ a]", PCRE2_EXTENDED, 0),
            Ok(vec![CLASS, u32::from(b' '), A, END])
        );
        assert_eq!(
            parse(b"(?xx)[a b]").map(|parsed| parsed[3..].to_vec()),
            Ok(vec![CLASS, A, B, END])
        );
        // A newline is no blank.
        assert_eq!(
            parse_with(b"[a\n]", PCRE2_EXTENDED_MORE, 0),
            Ok(vec![CLASS, A, 0x0a, END])
        );
    }

    #[test]
    fn ucp_keeps_some_posix_classes() {
        // blank becomes \h, and ascii stays a POSIX class.
        assert_eq!(
            parse_with(b"[[:blank:][:^blank:]]", PCRE2_UCP, 0),
            Ok(vec![CLASS, esc(ESC_h), esc(ESC_H), END])
        );
        assert_eq!(
            parse_with(b"[[:ascii:]]", PCRE2_UCP, 0),
            Ok(vec![CLASS, META_POSIX, 4, END])
        );
        // The options that keep classes to ASCII.
        assert_eq!(
            parse_with(b"[[:alpha:]]", PCRE2_UCP, PCRE2_EXTRA_ASCII_POSIX),
            Ok(vec![CLASS, META_POSIX, 0, END])
        );
        assert_eq!(
            parse_with(b"[[:digit:][:xdigit:]]", PCRE2_UCP, PCRE2_EXTRA_ASCII_DIGIT),
            Ok(vec![CLASS, META_POSIX, 7, META_POSIX, 13, END])
        );
    }

    #[test]
    fn nested_classes_need_the_extended_class_option() {
        let bracket = u32::from(b'[');
        assert_eq!(parse(b"[a[b]"), Ok(vec![CLASS, A, bracket, B, END]));
        assert_eq!(alt(b"[a[b]]"), Ok(vec![ECLASS, A, CLASS, B, END, END]));
        assert_eq!(
            alt(b"[^[^a]b]"),
            Ok(vec![NOT | CLASS_IS_ECLASS, NOT, A, END, B, END])
        );
        // A hyphen before a nested class is a literal.
        assert_eq!(
            alt(b"[a-[b]]"),
            Ok(vec![ECLASS, A, HYPHEN, CLASS, B, END, END])
        );
        assert_eq!(alt(b"[a[b]"), Err((ERR112, 5)));
        assert_eq!(alt(b"[a[b"), Err((ERR6, 4)));
    }

    #[test]
    fn doubled_characters_are_set_operators() {
        assert_eq!(alt(b"[a--b]"), Ok(vec![ECLASS, A, META_ECLASS_SUB, B, END]));
        assert_eq!(alt(b"[a&&b]"), Ok(vec![ECLASS, A, META_ECLASS_AND, B, END]));
        assert_eq!(alt(b"[a||b]"), Ok(vec![ECLASS, A, META_ECLASS_OR, B, END]));
        assert_eq!(alt(b"[a~~b]"), Ok(vec![ECLASS, A, META_ECLASS_XOR, B, END]));
        assert_eq!(
            alt(b"[a--b--z]"),
            Ok(vec![ECLASS, A, META_ECLASS_SUB, B, META_ECLASS_SUB, Z, END])
        );
        // A hyphen before an operator is a literal.
        assert_eq!(
            alt(b"[a-&&b]"),
            Ok(vec![ECLASS, A, HYPHEN, META_ECLASS_AND, B, END])
        );
        // Without the option they are text.
        assert_eq!(
            parse(b"[a&&b]"),
            Ok(vec![CLASS, A, u32::from(b'&'), u32::from(b'&'), B, END])
        );
        assert_eq!(parse(b"[a--b]"), Err((ERR8, 3)));
        // One level can mix operators of nested classes.
        assert_eq!(
            alt(b"[a--[b&&z]]"),
            Ok(vec![
                ECLASS,
                A,
                META_ECLASS_SUB,
                ECLASS,
                B,
                META_ECLASS_AND,
                Z,
                END,
                END
            ])
        );
    }

    #[test]
    fn misplaced_set_operators_are_errors() {
        assert_eq!(alt(b"[a---b]"), Err((ERR108, 5)));
        assert_eq!(alt(b"[a&&&&b]"), Err((ERR108, 6)));
        assert_eq!(alt(b"[--a]"), Err((ERR109, 3)));
        assert_eq!(alt(b"[a--&&b]"), Err((ERR109, 6)));
        assert_eq!(alt(b"[a--]"), Err((ERR110, 5)));
        assert_eq!(alt(b"[a--b&&z]"), Err((ERR111, 7)));
    }

    #[test]
    fn nesting_of_classes_is_limited() {
        let mut pattern = b"[".repeat(15);
        pattern.push(b'a');
        pattern.extend(b"]".repeat(15));
        assert!(alt(&pattern).is_ok());
        let mut pattern = b"[".repeat(16);
        pattern.push(b'a');
        assert_eq!(alt(&pattern), Err((ERR107, 15)));
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (?[...]) (newer than 10.44)"]
    fn extended_class_of_perl_combines_classes_with_operators() {
        assert_eq!(
            parse(b"(?[ [a] + [b] ])"),
            Ok(vec![
                ECLASS,
                CLASS,
                A,
                END,
                META_ECLASS_OR,
                CLASS,
                B,
                END,
                END
            ])
        );
        assert_eq!(
            parse(b"(?[[a]|[b]])+"),
            Ok(vec![
                ECLASS,
                CLASS,
                A,
                END,
                META_ECLASS_OR,
                CLASS,
                B,
                END,
                END,
                META_PLUS
            ])
        );
        let operator = |pattern: &[u8]| parse(pattern).map(|parsed| parsed[4]);
        assert_eq!(operator(b"(?[[a]-[b]])"), Ok(META_ECLASS_SUB));
        assert_eq!(operator(b"(?[[a]&[b]])"), Ok(META_ECLASS_AND));
        assert_eq!(operator(b"(?[[a]^[b]])"), Ok(META_ECLASS_XOR));
        assert_eq!(
            parse(b"(?[ ! [a] ])"),
            Ok(vec![ECLASS, META_ECLASS_NOT, CLASS, A, END, END])
        );
        assert_eq!(
            parse(b"(?[ ( [a] ) ])"),
            Ok(vec![ECLASS, ECLASS, CLASS, A, END, END, END])
        );
        assert_eq!(
            parse(b"(?[ \\d & [[:alpha:]] ])"),
            Ok(vec![
                ECLASS,
                esc(ESC_d),
                META_ECLASS_AND,
                CLASS,
                META_POSIX,
                0,
                END,
                END
            ])
        );
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (?[...]) (newer than 10.44)"]
    fn extended_class_of_perl_is_strict() {
        // No literal outside a nested class, no implicit union.
        assert_eq!(parse(b"(?[a])"), Err((ERR116, 4)));
        assert_eq!(parse(b"(?[ [a] [b] ])"), Err((ERR113, 9)));
        assert_eq!(parse(b"(?[ [a] \\d ])"), Err((ERR113, 10)));
        assert_eq!(parse(b"(?[ [a] ! [b] ])"), Err((ERR113, 9)));
        assert_eq!(parse(b"(?[ + [a] ])"), Err((ERR109, 5)));
        assert_eq!(parse(b"(?[ [a] + ])"), Err((ERR110, 11)));
        assert_eq!(parse(b"(?[ ])"), Err((ERR114, 5)));
        assert_eq!(parse(b"(?[ [a] ]"), Err((ERR115, 9)));
        assert_eq!(parse(b"(?[ [a] ]x"), Err((ERR115, 9)));
        assert_eq!(parse(b"(?[ [a] ) ])"), Err((ERR22, 9)));
        assert_eq!(parse(b"(?[ ( [a] ] )"), Err((ERR14, 10)));
        assert_eq!(parse(b"(?[ ( [a]"), Err((ERR6, 9)));
        assert_eq!(parse(b"(?[ ("), Err((ERR14, 5)));
        assert_eq!(parse(b"(?["), Err((ERR6, 3)));
        assert_eq!(parse(b"(?[ \\Qa\\E ])"), Err((ERR116, 7)));
        assert_eq!(
            parse_with(b"(?[ \\j ])", 0, PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL),
            Err((ERR3, 6))
        );
    }

    #[test]
    fn posix_syntax_is_checked_up_to_the_closing_bracket() {
        assert_eq!(check_posix_syntax(ByteView::new(b":alpha:]"), 0), Some(6));
        assert_eq!(check_posix_syntax(ByteView::new(b".a.]"), 0), Some(2));
        assert_eq!(check_posix_syntax(ByteView::new(b":a\\]b:]"), 0), Some(5));
        assert_eq!(check_posix_syntax(ByteView::new(b":a]:]"), 0), None);
        assert_eq!(check_posix_syntax(ByteView::new(b":a[:b:]"), 0), None);
        assert_eq!(check_posix_syntax(ByteView::new(b":a:"), 0), None);
        assert_eq!(check_posix_syntax(ByteView::new(b":"), 0), None);
        assert_eq!(check_posix_name(ByteView::new(b"word"), 0, 4), Some(12));
        assert_eq!(check_posix_name(ByteView::new(b"xdigit"), 0, 6), Some(13));
        assert_eq!(check_posix_name(ByteView::new(b"alph"), 0, 4), None);
        assert_eq!(check_posix_name(ByteView::new(b""), 0, 0), None);
    }

    fn alt_empty(pattern: &[u8]) -> Result<Vec<u32>, (i32, usize)> {
        parse_with(
            pattern,
            PCRE2_ALT_EXTENDED_CLASS | PCRE2_ALLOW_EMPTY_CLASS,
            0,
        )
    }

    #[test]
    fn class_can_be_quantified_whatever_it_contains() {
        assert_eq!(
            parse(b"[\\d]+"),
            Ok(vec![CLASS, esc(ESC_d), END, META_PLUS])
        );
        assert_eq!(
            parse_with(b"[]+", PCRE2_ALLOW_EMPTY_CLASS, 0),
            Ok(vec![META_CLASS_EMPTY, META_PLUS])
        );
    }

    #[test]
    fn single_rules_of_a_class() {
        // A second circumflex is a character.
        assert_eq!(parse(b"[^^]"), Ok(vec![NOT, u32::from(b'^'), END]));
        // A quoted character keeps the range a literal one.
        assert_eq!(
            parse(b"[\\Qa\\E-z]"),
            Ok(vec![CLASS, A, META_RANGE_LITERAL, Z, END])
        );
        // A bracket at the end of the pattern is no POSIX item.
        assert_eq!(parse(b"[a["), Err((ERR6, 3)));
        assert_eq!(check_posix_syntax(ByteView::new(b":a\\\\]:]"), 0), None);
    }

    #[test]
    fn nested_empty_class_is_an_operand() {
        assert_eq!(
            alt_empty(b"[a[]]"),
            Ok(vec![ECLASS, A, META_CLASS_EMPTY, END])
        );
        assert_eq!(
            alt_empty(b"[[]--a]"),
            Ok(vec![ECLASS, META_CLASS_EMPTY, META_ECLASS_SUB, A, END])
        );
        assert_eq!(
            alt_empty(b"[a[]-z]"),
            Ok(vec![ECLASS, A, META_CLASS_EMPTY, HYPHEN, Z, END])
        );
    }

    #[test]
    fn state_of_a_class_starts_again_at_every_level() {
        let bracket = u32::from(b']');
        assert_eq!(
            alt(b"[a[-b]]"),
            Ok(vec![ECLASS, A, CLASS, HYPHEN, B, END, END])
        );
        // Every level has its own operator.
        assert!(alt(b"[[a--b][a&&b]]").is_ok());
        assert_eq!(
            alt(b"[]--a]"),
            Ok(vec![ECLASS, bracket, META_ECLASS_SUB, A, END])
        );
        // After a nested class and after an operator a hyphen is a literal.
        assert_eq!(
            alt(b"[[a]-z]"),
            Ok(vec![ECLASS, CLASS, A, END, HYPHEN, Z, END])
        );
        assert_eq!(
            alt(b"[a&&-b]"),
            Ok(vec![ECLASS, A, META_ECLASS_AND, HYPHEN, B, END])
        );
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (?[...]) (newer than 10.44)"]
    fn missing_bracket_after_nested_classes() {
        // The hint about nested brackets is for one level of nesting.
        assert_eq!(alt(b"[a[b[c]]"), Err((ERR6, 8)));
        assert_eq!(parse(b"(?[ [a] "), Err((ERR6, 8)));
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (?[...]) (newer than 10.44)"]
    fn perl_operator_makes_the_class_an_extended_one() {
        assert_eq!(
            parse(b"(?[ \\d + \\w ])"),
            Ok(vec![ECLASS, esc(ESC_d), META_ECLASS_OR, esc(ESC_w), END])
        );
        assert_eq!(
            parse(b"(?[ !\\d ])"),
            Ok(vec![ECLASS, META_ECLASS_NOT, esc(ESC_d), END])
        );
        assert_eq!(parse(b"(?[ \\d ])"), Ok(vec![CLASS, esc(ESC_d), END]));
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (?[...]) (newer than 10.44)"]
    fn leaf_of_a_perl_class_is_an_ordinary_class_with_blanks_skipped() {
        assert_eq!(
            parse(b"(?[ [a b] ])"),
            Ok(vec![ECLASS, CLASS, A, B, END, END])
        );
        assert_eq!(parse(b"(?[ [ ^a] ])"), Ok(vec![ECLASS, NOT, A, END, END]));
        // Brackets and parentheses inside a leaf are characters.
        assert_eq!(
            parse(b"(?[[a[b(]])"),
            Ok(vec![
                ECLASS,
                CLASS,
                A,
                u32::from(b'['),
                B,
                u32::from(b'('),
                END,
                END
            ])
        );
        // An empty quote is allowed outside a leaf.
        assert_eq!(
            parse(b"(?[ \\Q\\E [a] ])"),
            Ok(vec![ECLASS, CLASS, A, END, END])
        );
        // The option for empty classes does not reach a class of Perl.
        assert_eq!(
            parse_with(b"(?[])", PCRE2_ALLOW_EMPTY_CLASS, 0),
            Err((ERR114, 4))
        );
        assert_eq!(
            parse_with(b"(?[ [] ])", PCRE2_ALLOW_EMPTY_CLASS, 0),
            Err((ERR22, 9))
        );
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (?[...]) (newer than 10.44)"]
    fn implicit_union_in_a_perl_class_is_an_error_for_every_operand() {
        assert_eq!(parse(b"(?[ [a] \\n ])"), Err((ERR113, 10)));
        assert_eq!(parse(b"(?[ [a] [:alpha:] ])"), Err((ERR113, 17)));
        assert_eq!(
            parse_with(b"(?[ [\\j] ])", 0, PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL),
            Err((ERR3, 7))
        );
    }
}
