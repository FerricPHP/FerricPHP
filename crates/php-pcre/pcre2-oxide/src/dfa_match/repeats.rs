//! The repeats of a character, of a character type and of a class in
//! `internal_dfa_match()` of pcre2_dfa_match.c.
//!
//! The original writes out each kind of repeat for characters, for the
//! plain types and five times more for the types that it turns into the
//! virtual opcodes `OP_PROP_EXTRA` to `OP_VSPACE_EXTRA`. They all add the
//! same states, apart from the length of the item and from the states that
//! are held back, so the port has one function for them.

use super::frame::{Frame, Res};
use super::single::prop_ok;
use super::MatchBlock;
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::extuni::extuni;
use crate::internal::*;
use crate::xclass::{class_matches, is_hspace, is_vspace};

/// What the item of a repeat makes of the character of the subject.
#[derive(Clone, Copy, PartialEq)]
enum Hit {
    No,
    /// The item matches the character.
    Yes,
    /// The item matches, and the next state is held back for a number of
    /// characters more. The items that can match several characters have
    /// it, and `\h` and `\v` have it with no characters.
    Held(i32),
    /// The character may be the first half of a newline that the end of
    /// the subject cuts, which a hard partial match waits for.
    HalfNewline,
}

/// The kind of a repeat, as the distance of its opcode from the first one
/// of its group of opcodes, which is the one for `*`.
const STAR: u8 = 0;
const MINSTAR: u8 = OP_MINSTAR - OP_STAR;
const PLUS: u8 = OP_PLUS - OP_STAR;
const MINPLUS: u8 = OP_MINPLUS - OP_STAR;
const QUERY: u8 = OP_QUERY - OP_STAR;
const MINQUERY: u8 = OP_MINQUERY - OP_STAR;
const UPTO: u8 = OP_UPTO - OP_STAR;
const MINUPTO: u8 = OP_MINUPTO - OP_STAR;
const EXACT: u8 = OP_EXACT - OP_STAR;
const POSSTAR: u8 = OP_POSSTAR - OP_STAR;
const POSPLUS: u8 = OP_POSPLUS - OP_STAR;
const POSQUERY: u8 = OP_POSQUERY - OP_STAR;
const POSUPTO: u8 = OP_POSUPTO - OP_STAR;

impl<U: CodeUnit> MatchBlock<'_, U> {
    /// Adds the states of a repeat. The item has `item` code units after
    /// the opcode and the count, which the kinds with a limit have. The
    /// state of the repeat counts the matches so far.
    ///
    /// A repeat adds a state for the code after it when it may end here,
    /// and a state for the next character when its item matches. A
    /// possessive repeat whose item matches takes the first one back.
    #[allow(clippy::too_many_arguments)]
    fn repeat(
        &self,
        f: &mut Frame,
        ws: &mut [i32],
        kind: u8,
        code: usize,
        item: i32,
        count: i32,
        hit: Hit,
    ) -> Res<()> {
        let state_offset = code as i32;
        let after = state_offset + 1 + item;
        let limited = after + U::IMM2_SIZE as i32;

        // The state for the next character, held back when the item says
        // so.
        let add_new = |f: &mut Frame, ws: &mut [i32], offset: i32, count: i32| match hit {
            Hit::Held(skip) => f.add_new_data(ws, -offset, count, skip),
            _ => f.add_new(ws, offset, count),
        };
        let matched = match hit {
            Hit::No => false,
            Hit::Yes | Hit::Held(_) => true,
            Hit::HalfNewline => {
                f.could_continue = true;
                f.partial_newline = true;
                false
            }
        };

        match kind {
            PLUS | MINPLUS | POSPLUS => {
                if count > 0 {
                    f.add_active(ws, after, 0)?;
                }
                if matched {
                    if count > 0 && kind == POSPLUS {
                        f.drop_active();
                    }
                    add_new(f, ws, state_offset, count.saturating_add(1))?;
                }
            }
            QUERY | MINQUERY | POSQUERY => {
                f.add_active(ws, after, 0)?;
                if matched {
                    if kind == POSQUERY {
                        f.drop_active();
                    }
                    add_new(f, ws, after, 0)?;
                }
            }
            STAR | MINSTAR | POSSTAR => {
                f.add_active(ws, after, 0)?;
                if matched {
                    if kind == POSSTAR {
                        f.drop_active();
                    }
                    add_new(f, ws, state_offset, 0)?;
                }
            }
            EXACT | UPTO | MINUPTO | POSUPTO => {
                if kind != EXACT {
                    f.add_active(ws, limited, 0)?;
                }
                if matched {
                    if kind == POSUPTO {
                        f.drop_active();
                    }
                    let count = count.saturating_add(1);
                    if count >= self.imm2(code + 1) {
                        add_new(f, ws, limited, 0)?;
                    } else {
                        add_new(f, ws, state_offset, count)?;
                    }
                }
            }
            _ => return Err(PCRE2_ERROR_INTERNAL),
        }
        Ok(())
    }

    /// The repeats of a character and of a character that must not match,
    /// with and without case, `OP_STAR` to `OP_NOTPOSUPTOI`. The character
    /// is `d` and has `dlen` code units.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn char_repeat(
        &self,
        f: &mut Frame,
        ws: &mut [i32],
        op: u8,
        code: usize,
        d: u32,
        dlen: i32,
        count: i32,
    ) -> Res<()> {
        let group = OP_STARI - OP_STAR;
        let kind = (op - OP_STAR) % group;
        let caseless = (op - OP_STAR) / group % 2 == 1;
        let negated = op >= OP_NOTSTAR;
        let mut hit = Hit::No;
        if f.clen > 0 {
            let otherd = if caseless {
                self.other_case(d)
            } else {
                NOTACHAR
            };
            if (f.c == d || f.c == otherd) != negated {
                hit = Hit::Yes;
            }
        }
        self.repeat(f, ws, kind, code, dlen, count, hit)
    }

    /// The repeats of a character type, `OP_TYPESTAR` to `OP_TYPEPOSUPTO`.
    /// The type is the opcode `d`. The types of the virtual opcodes of the
    /// original are properties, `\X`, `\R`, `\h` and `\v`.
    pub(super) fn type_repeat(
        &mut self,
        f: &mut Frame,
        ws: &mut [i32],
        op: u8,
        code: usize,
        d: u32,
        count: i32,
    ) -> Res<()> {
        let kind = op - OP_TYPESTAR;
        let limit = matches!(kind, EXACT | UPTO | MINUPTO | POSUPTO);
        // The place of the type in the code.
        let arg = code + 1 + if limit { U::IMM2_SIZE } else { 0 };
        let (c, ptr) = (f.c, f.ptr);
        let at_character = f.clen > 0;
        let yes = |hit: bool| if hit { Hit::Yes } else { Hit::No };
        let held = |hit: bool| if hit { Hit::Held(0) } else { Hit::No };

        let d = u8::try_from(d).unwrap_or(OP_END);
        let mut item = 1;
        let mut hit = Hit::No;
        match d {
            OP_ANYBYTE => return Err(PCRE2_ERROR_DFA_UITEM),

            // A type that the switch of the original does not know
            // counts as a property that the character has.
            OP_PROP | OP_NOTPROP => {
                item = 3;
                if at_character {
                    let has = prop_ok(c, self.op(arg + 1), self.op(arg + 2));
                    hit = yes(has.unwrap_or(true) == (d == OP_PROP));
                }
            }

            OP_EXTUNI => {
                if at_character {
                    let subject = &self.subject[..self.end_subject];
                    let cluster = extuni(c, subject, ptr + f.clen, self.check_subject, self.utf);
                    self.count_pass(cluster.end - ptr + cluster.looked_back)?;
                    if limit
                        && cluster.end >= self.end_subject
                        && self.moptions & PCRE2_PARTIAL_HARD != 0
                    {
                        f.reset_could_continue = true;
                    }
                    hit = Hit::Held(cluster.count as i32);
                }
            }

            OP_ANYNL => {
                if at_character {
                    hit = match c {
                        0x0b | 0x0c | 0x85 | 0x2028 | 0x2029 => {
                            held(u32::from(self.bsr_convention) != PCRE2_BSR_ANYCRLF)
                        }
                        0x0a => Hit::Held(0),
                        0x0d => {
                            let crlf = ptr + 1 < self.end_subject
                                && self.subject[ptr + 1].to_u32() == 0x0a;
                            Hit::Held(i32::from(crlf))
                        }
                        _ => Hit::No,
                    };
                }
            }

            OP_VSPACE | OP_NOT_VSPACE => {
                if at_character {
                    hit = held(is_vspace(c) == (d == OP_VSPACE));
                }
            }

            OP_HSPACE | OP_NOT_HSPACE => {
                if at_character {
                    hit = held(is_hspace(c) == (d == OP_HSPACE));
                }
            }

            _ => {
                if at_character {
                    hit = if d == OP_ANY && self.half_newline(f) {
                        Hit::HalfNewline
                    } else if c >= 256 {
                        yes(d != OP_DIGIT && d != OP_WHITESPACE && d != OP_WORDCHAR)
                    } else {
                        yes((d != OP_ANY || self.is_newline(ptr).is_none()) && self.has_type(c, d))
                    };
                }
            }
        }
        self.repeat(f, ws, kind, code, item, count, hit)
    }

    /// A class, with the repeat that may follow it, `OP_CLASS`,
    /// `OP_NCLASS`, `OP_XCLASS` and `OP_ECLASS`.
    pub(super) fn class(
        &self,
        f: &mut Frame,
        ws: &mut [i32],
        op: u8,
        code: usize,
        count: i32,
    ) -> Res<()> {
        let state_offset = code as i32;
        let (c, clen) = (f.c, f.clen);

        // The end of the class, where a repeat is if it has one, and
        // whether the character is in the class.
        let (data_start, ecode) = if op == OP_XCLASS || op == OP_ECLASS {
            (code + 1 + U::LINK_SIZE, code + self.link(code + 1))
        } else {
            (code + 1, code + 1 + U::CLASS_MAP_SIZE)
        };
        let data = self.code.get(data_start..ecode).unwrap_or(&[]);
        let isinclass = clen > 0 && class_matches(op, c, data, self.re.char_lists, self.utf);
        let next_state_offset = ecode as i32;

        let repeat = self.op(ecode);
        match repeat {
            OP_CRSTAR | OP_CRMINSTAR | OP_CRPOSSTAR => {
                f.add_active(ws, next_state_offset + 1, 0)?;
                if isinclass {
                    if repeat == OP_CRPOSSTAR {
                        f.drop_active();
                    }
                    f.add_new(ws, state_offset, 0)?;
                }
            }
            OP_CRPLUS | OP_CRMINPLUS | OP_CRPOSPLUS => {
                if count > 0 {
                    f.add_active(ws, next_state_offset + 1, 0)?;
                }
                if isinclass {
                    if count > 0 && repeat == OP_CRPOSPLUS {
                        f.drop_active();
                    }
                    f.add_new(ws, state_offset, count.saturating_add(1))?;
                }
            }
            OP_CRQUERY | OP_CRMINQUERY | OP_CRPOSQUERY => {
                f.add_active(ws, next_state_offset + 1, 0)?;
                if isinclass {
                    if repeat == OP_CRPOSQUERY {
                        f.drop_active();
                    }
                    f.add_new(ws, next_state_offset + 1, 0)?;
                }
            }
            OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
                let after = next_state_offset + 1 + 2 * U::IMM2_SIZE as i32;
                let min = self.imm2(ecode + 1);
                if count >= min {
                    f.add_active(ws, after, 0)?;
                }
                if isinclass {
                    // A maximum of zero is no limit.
                    let max = self.imm2(ecode + 1 + U::IMM2_SIZE);
                    if repeat == OP_CRPOSRANGE && count >= min {
                        f.drop_active();
                    }
                    let count = count.saturating_add(1);
                    if count >= max && max != 0 {
                        f.add_new(ws, after, 0)?;
                    } else {
                        f.add_new(ws, state_offset, count)?;
                    }
                }
            }
            _ => {
                if isinclass {
                    f.add_new(ws, next_state_offset, 0)?;
                }
            }
        }
        Ok(())
    }
}
