//! The opcodes of `internal_dfa_match()` of pcre2_dfa_match.c that test
//! one character of the subject, without a repeat.

use super::frame::{Frame, Res};
use super::MatchBlock;
use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char, forward_char, get_char_len};
use crate::consts::*;
use crate::extuni::extuni;
use crate::internal::*;
use crate::r#match::property::has_prop;
use crate::ucd::{ucd_chartype, ucd_othercase, UCP_GENTYPE, UCP_L, UCP_MN, UCP_N, UCP_PC};
use crate::xclass::{is_hspace, is_vspace};

/// Tells whether a character below 256 is of the type of an opcode from
/// `OP_NOT_DIGIT` to `OP_ALLANY`, by the tables `toptable1` and
/// `toptable2` of the original.
pub(super) fn type_test(ctype: u8, op: u8) -> bool {
    let (bit, flip) = match op {
        OP_NOT_DIGIT => (CTYPE_DIGIT, CTYPE_DIGIT),
        OP_DIGIT => (CTYPE_DIGIT, 0),
        OP_NOT_WHITESPACE => (CTYPE_SPACE, CTYPE_SPACE),
        OP_WHITESPACE => (CTYPE_SPACE, 0),
        OP_NOT_WORDCHAR => (CTYPE_WORD, CTYPE_WORD),
        OP_WORDCHAR => (CTYPE_WORD, 0),
        OP_ANY | OP_ALLANY => (0, 1),
        _ => (0, 0),
    };
    (ctype & bit) ^ flip != 0
}

/// Tells whether a character has a property, for the types that the
/// original tests in this matcher. The other types give nothing.
pub(super) fn prop_ok(c: u32, ptype: u8, value: u8) -> Option<bool> {
    if ptype == PT_ANY {
        None
    } else {
        has_prop(c, ptype, value)
    }
}

impl<U: CodeUnit> MatchBlock<'_, U> {
    /// Tells whether a hard partial match stops at the first code unit of
    /// a newline of two that the end of the subject cuts.
    pub(super) fn half_newline(&self, f: &Frame) -> bool {
        self.moptions & PCRE2_PARTIAL_HARD != 0 && self.newline_cut(f)
    }

    fn ctypes(&self, c: u32) -> u8 {
        self.re.tables[CTYPES_OFFSET + c as usize]
    }

    /// The type of a character below 256, by an opcode from `OP_NOT_DIGIT`
    /// to `OP_ALLANY`.
    pub(super) fn has_type(&self, c: u32, op: u8) -> bool {
        type_test(self.ctypes(c), op)
    }

    /// The other case of a character of the pattern.
    pub(super) fn other_case(&self, d: u32) -> u32 {
        if self.utf_or_ucp && d >= 128 {
            ucd_othercase(d)
        } else if d < 256 {
            u32::from(self.re.tables[FCC_OFFSET + d as usize])
        } else {
            d
        }
    }

    /// Acts on an opcode that tests the character of the subject, and for
    /// some the one before it. Those of `OP_CHAR` to `OP_NOTI` have a
    /// character after them, which is `d` with `dlen` code units.
    pub(super) fn single(
        &mut self,
        f: &mut Frame,
        ws: &mut [i32],
        op: u8,
        code: usize,
        d: u32,
        dlen: i32,
    ) -> Res<()> {
        let state_offset = code as i32;
        let (c, clen, ptr) = (f.c, f.clen, f.ptr);
        let end_subject = self.end_subject;

        match op {
            OP_ANY => {
                if clen > 0 && self.is_newline(ptr).is_none() {
                    if self.half_newline(f) {
                        f.could_continue = true;
                        f.partial_newline = true;
                    } else {
                        f.add_new(ws, state_offset + 1, 0)?;
                    }
                }
            }

            OP_ALLANY => {
                if clen > 0 {
                    f.add_new(ws, state_offset + 1, 0)?;
                }
            }

            OP_DIGIT | OP_WHITESPACE | OP_WORDCHAR => {
                if clen > 0 && c < 256 && self.has_type(c, op) {
                    f.add_new(ws, state_offset + 1, 0)?;
                }
            }

            OP_NOT_DIGIT | OP_NOT_WHITESPACE | OP_NOT_WORDCHAR => {
                if clen > 0 && (c >= 256 || self.has_type(c, op)) {
                    f.add_new(ws, state_offset + 1, 0)?;
                }
            }

            OP_WORD_BOUNDARY
            | OP_NOT_WORD_BOUNDARY
            | OP_NOT_UCP_WORD_BOUNDARY
            | OP_UCP_WORD_BOUNDARY => {
                let ucp = op == OP_UCP_WORD_BOUNDARY || op == OP_NOT_UCP_WORD_BOUNDARY;
                let ctypes = &self.re.tables[CTYPES_OFFSET..];
                let is_word = |c: u32| {
                    if ucp {
                        let chartype = ucd_chartype(c);
                        let category = UCP_GENTYPE[usize::from(chartype)];
                        category == UCP_L
                            || category == UCP_N
                            || chartype == UCP_MN
                            || chartype == UCP_PC
                    } else {
                        c < 256 && ctypes[c as usize] & CTYPE_WORD != 0
                    }
                };
                let left_word = ptr > self.check_subject && {
                    let mut temp = ptr - 1;
                    self.start_used_ptr = self.start_used_ptr.min(temp);
                    if self.utf {
                        temp = back_char(self.subject, temp);
                    }
                    let (before, _) = get_char_len(&self.subject[..end_subject], temp, self.utf);
                    is_word(before)
                };
                let right_word = clen > 0 && {
                    if ptr >= self.last_used_ptr {
                        self.last_used_ptr =
                            forward_char(&self.subject[..end_subject], ptr + 1, self.utf);
                    }
                    is_word(c)
                };
                let negated = op == OP_NOT_WORD_BOUNDARY || op == OP_NOT_UCP_WORD_BOUNDARY;
                if (left_word == right_word) == negated {
                    f.add_active(ws, state_offset + 1, 0)?;
                }
            }

            OP_PROP | OP_NOTPROP => {
                if clen > 0 {
                    let has = prop_ok(c, self.op(code + 1), self.op(code + 2));
                    if has == Some(op == OP_PROP) {
                        f.add_new(ws, state_offset + 3, 0)?;
                    }
                }
            }

            // These opcodes have a character after them, which is in d.
            OP_CHAR => {
                if clen > 0 && c == d {
                    f.add_new(ws, state_offset + dlen + 1, 0)?;
                }
            }

            OP_CHARI => {
                if clen > 0 {
                    if self.utf_or_ucp {
                        let same = c == d || {
                            let othercase = if c < 128 {
                                u32::from(self.re.tables[FCC_OFFSET + c as usize])
                            } else {
                                ucd_othercase(c)
                            };
                            d == othercase
                        };
                        if same {
                            f.add_new(ws, state_offset + dlen + 1, 0)?;
                        }
                    } else {
                        // `TABLE_GET(c, lcc, c)`, a character from 256 on
                        // has no other case here.
                        let lcc = |c: u32| {
                            if c < 256 {
                                u32::from(self.re.tables[LCC_OFFSET + c as usize])
                            } else {
                                c
                            }
                        };
                        if lcc(c) == lcc(d) {
                            f.add_new(ws, state_offset + 2, 0)?;
                        }
                    }
                }
            }

            // An extended grapheme cluster can have several characters.
            // A state that is held back waits for them to pass.
            OP_EXTUNI => {
                if clen > 0 {
                    let subject = &self.subject[..end_subject];
                    let cluster = extuni(c, subject, ptr + clen, self.check_subject, self.utf);
                    self.count_pass(cluster.end - ptr + cluster.looked_back)?;
                    if cluster.end >= end_subject && self.moptions & PCRE2_PARTIAL_HARD != 0 {
                        f.reset_could_continue = true;
                    }
                    f.add_new_data(ws, -(state_offset + 1), 0, cluster.count as i32)?;
                }
            }

            // CR followed by LF is two characters, for which the state
            // waits for one of them to pass.
            OP_ANYNL => {
                if clen > 0 {
                    match c {
                        0x0b | 0x0c | 0x85 | 0x2028 | 0x2029
                            if u32::from(self.bsr_convention) == PCRE2_BSR_ANYCRLF => {}
                        0x0a..=0x0c | 0x85 | 0x2028 | 0x2029 => {
                            f.add_new(ws, state_offset + 1, 0)?;
                        }
                        0x0d => {
                            if ptr + 1 >= end_subject {
                                f.add_new(ws, state_offset + 1, 0)?;
                                if self.moptions & PCRE2_PARTIAL_HARD != 0 {
                                    f.reset_could_continue = true;
                                }
                            } else if self.subject[ptr + 1].to_u32() == 0x0a {
                                f.add_new_data(ws, -(state_offset + 1), 0, 1)?;
                            } else {
                                f.add_new(ws, state_offset + 1, 0)?;
                            }
                        }
                        _ => {}
                    }
                }
            }

            OP_NOT_VSPACE | OP_VSPACE => {
                if clen > 0 && is_vspace(c) == (op == OP_VSPACE) {
                    f.add_new(ws, state_offset + 1, 0)?;
                }
            }

            OP_NOT_HSPACE | OP_HSPACE => {
                if clen > 0 && is_hspace(c) == (op == OP_HSPACE) {
                    f.add_new(ws, state_offset + 1, 0)?;
                }
            }

            OP_NOT => {
                if clen > 0 && c != d {
                    f.add_new(ws, state_offset + dlen + 1, 0)?;
                }
            }

            OP_NOTI => {
                if clen > 0 && c != d && c != self.other_case(d) {
                    f.add_new(ws, state_offset + dlen + 1, 0)?;
                }
            }

            _ => return Err(PCRE2_ERROR_DFA_UITEM),
        }
        Ok(())
    }
}
