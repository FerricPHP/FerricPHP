//! The opcodes that match one character, decided without the matcher. The
//! loop of the engine runs them with its positions in locals, and `RMATCH`
//! looks with them at the first opcode of a new frame. A frame whose first
//! opcode fails at once changes nothing but the counts of frames, the room
//! of the frames and the last character looked at, so it is counted
//! without being made. A try at a start position is looked at in the same
//! way before its first frame is made, and so is the first branch of a
//! lookahead.
//!
//! Every case here gives what the full code of the opcode gives. A case
//! that the full code treats in a special way, such as the end of the
//! subject with its partial match, is left to it.

use super::engine::*;
use super::repeat_char::REP_MIN;
use crate::code_unit::CodeUnit;
use crate::code_unit::{get_char_inc, get_char_len, skip_continuation};
use crate::consts::*;
use crate::internal::*;
use crate::newline::{Newline, NLTYPE_FIXED};
use crate::reader;

/// What a simple opcode does at a position.
pub(super) enum Simple {
    /// It matches. The code position and the subject position after it.
    Pass(usize, usize),
    /// It fails, which returns no match from its frame. The subject
    /// position that the frame has then.
    Fail(usize),
    /// Another opcode, or a case for the full code.
    Other,
}

/// The parts of a match that the simple opcodes read. They do not change
/// during the match.
#[derive(Clone, Copy)]
pub(super) struct Hot<'a, U: CodeUnit> {
    pub code: &'a [U],
    /// The whole subject. The match may use a shorter part of it.
    pub whole: &'a [U],
    pub tables: &'a [u8; TABLES_LENGTH],
    pub utf: bool,
    pub ucp: bool,
    /// `.` is tested here: the newline is a fixed string, and the match is
    /// not a partial one.
    pub plain_dot: bool,
    pub newline: Newline,
    /// The buffer has the room for a frame after the current one, which
    /// `frame_start()` asks for. Only `hot_in()` tells, and `hot()` says
    /// no, so that the frame is made.
    pub room: bool,
}

/// What `fails_at_once()` can do for a pattern, by the first opcode of its
/// first branch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FirstLook {
    /// Nothing. Only damaged code does not start with `OP_BRA`.
    No,
    /// Nothing, as a look would not pay. The first frame of the branch
    /// starts at its first opcode.
    Frame,
    /// The branch starts with a character.
    Chars,
    /// The branch starts with another opcode that `simple_unit()` knows.
    Unit,
    /// The branch starts with another simple opcode, or with a repeat that
    /// needs one character.
    Simple,
}

/// What `fails_at_once()` finds out about a try before its first frame is
/// made: its result, or where `run()` starts it. Every try has one, and
/// most tries of a search end with it, so it is two words, which come back
/// in registers.
#[derive(Clone, Copy)]
pub(crate) struct TryStart {
    /// The position in the code where the frame of the first branch of the
    /// pattern starts. 0 when that is not known, and the try starts in its
    /// first frame, at `OP_BRA` of the pattern. `PCRE2_UNSET` for a try
    /// that is over.
    ecode: usize,
    /// The position in the subject where the frame of the first branch
    /// starts, or `PCRE2_UNSET` for the start of the try. For a try that
    /// is over, its result.
    eptr: usize,
}

impl TryStart {
    /// The try starts in its first frame, at `OP_BRA` of the pattern.
    const FIRST_FRAME: Self = TryStart {
        ecode: 0,
        eptr: PCRE2_UNSET,
    };

    /// The frame of the first branch starts at these positions.
    #[inline(always)]
    fn branch(ecode: usize, eptr: usize) -> Self {
        TryStart { ecode, eptr }
    }

    /// Every branch of the pattern failed in the simple opcodes at its
    /// start. The try is counted, and `rc` is its result.
    #[inline(always)]
    fn failed(rc: i32) -> Self {
        TryStart {
            ecode: PCRE2_UNSET,
            eptr: rc as usize,
        }
    }

    /// The result of the try, when it is over.
    #[inline(always)]
    pub(crate) fn result(self) -> Option<i32> {
        (self.ecode == PCRE2_UNSET).then_some(self.eptr as i32)
    }

    /// The positions in the code and in the subject where the frame of the
    /// first branch starts, when they are known.
    #[inline(always)]
    pub(crate) fn first_branch(self) -> Option<(usize, usize)> {
        (self.ecode != 0).then_some((self.ecode, self.eptr))
    }
}

/// Makes a table of opcodes with the given ones set.
const fn opcode_table(known: &[u8]) -> [bool; 256] {
    let mut table = [false; 256];
    let mut i = 0;
    while i < known.len() {
        table[known[i] as usize] = true;
        i += 1;
    }
    table
}

/// The opcodes that `Hot::simple()` knows.
pub(super) static SIMPLE: [bool; 256] = opcode_table(&[
    OP_CHAR,
    OP_CHARI,
    OP_NOT,
    OP_NOTI,
    OP_ALLANY,
    OP_ANY,
    OP_NOT_DIGIT,
    OP_DIGIT,
    OP_NOT_WHITESPACE,
    OP_WHITESPACE,
    OP_NOT_WORDCHAR,
    OP_WORDCHAR,
    OP_CLASS,
    OP_NCLASS,
]);

/// The opcodes that `Hot::first()` knows, the simple ones and the repeats
/// that need one character at least.
pub(super) static PEEKABLE: [bool; 256] = opcode_table(&[
    OP_CHAR,
    OP_CHARI,
    OP_NOT,
    OP_NOTI,
    OP_ALLANY,
    OP_ANY,
    OP_NOT_DIGIT,
    OP_DIGIT,
    OP_NOT_WHITESPACE,
    OP_WHITESPACE,
    OP_NOT_WORDCHAR,
    OP_WORDCHAR,
    OP_CLASS,
    OP_NCLASS,
    OP_PLUS,
    OP_MINPLUS,
    OP_POSPLUS,
    OP_EXACT,
    OP_TYPEPLUS,
    OP_TYPEMINPLUS,
    OP_TYPEPOSPLUS,
    OP_TYPEEXACT,
]);

/// Tells whether a character whose entry in the table of character types
/// is `bits` has a type from `OP_NOT_DIGIT` to `OP_WORDCHAR`. A character
/// above 255 has the entry 0. The opcodes come in pairs, the negated one
/// first, pcre2_match.c `OP_NOT_DIGIT` to `OP_WORDCHAR`.
#[inline(always)]
pub(super) fn has_ctype(op: u8, bits: u8) -> bool {
    (bits & type_bit(op) != 0) == (op.wrapping_sub(OP_NOT_DIGIT) & 1 == 1)
}

/// The bit in the table of character types for a type from `OP_NOT_DIGIT`
/// to `OP_WORDCHAR`. It comes from a table of the six opcodes, which
/// takes no jump. Another opcode gets a bit without a meaning.
#[inline(always)]
pub(super) fn type_bit(ctype: u8) -> u8 {
    const BITS: [u8; 8] = [
        CTYPE_DIGIT,
        CTYPE_DIGIT,
        CTYPE_SPACE,
        CTYPE_SPACE,
        CTYPE_WORD,
        CTYPE_WORD,
        CTYPE_WORD,
        CTYPE_WORD,
    ];
    BITS[usize::from(ctype.wrapping_sub(OP_NOT_DIGIT) & 7)]
}

impl<'a, U: CodeUnit> Hot<'a, U> {
    #[inline(always)]
    fn lcc(&self, c: u32) -> u32 {
        if c < 256 {
            u32::from(self.tables[LCC_OFFSET + c as usize])
        } else {
            c
        }
    }

    #[inline(always)]
    fn fcc(&self, c: u32) -> u32 {
        if c < 256 {
            u32::from(self.tables[FCC_OFFSET + c as usize])
        } else {
            c
        }
    }

    /// Tells whether a character has a type of the tables, from
    /// `OP_NOT_DIGIT` to `OP_WORDCHAR`.
    #[inline(always)]
    fn has_ctype(&self, op: u8, fc: u32) -> bool {
        let bits = if fc <= 255 {
            self.tables[CTYPES_OFFSET + fc as usize]
        } else {
            0
        };
        has_ctype(op, bits)
    }

    /// Tells whether a character is in the bitmap of `OP_CLASS` or
    /// `OP_NCLASS`. A character from 256 on is in an `OP_NCLASS` alone.
    #[inline(always)]
    fn in_map(map: &[U], op: u8, fc: u32) -> bool {
        if fc > 255 {
            return op == OP_NCLASS;
        }
        U::byte_of(map, (fc / 8) as usize).is_some_and(|byte| byte & (1 << (fc & 7)) != 0)
    }

    /// Runs `OP_CHAR` with a character of one code unit. Gives nothing
    /// for a character of several code units in UTF mode.
    #[inline(always)]
    fn plain_char(&self, ecode: usize, eptr: usize, subject: &[U]) -> Option<Simple> {
        let (Some(&want), Some(&have)) = (self.code.get(ecode + 1), subject.get(eptr)) else {
            return Some(Simple::Other);
        };
        if self.utf && U::extra_units(want) != 0 {
            None
        } else if want == have {
            Some(Simple::Pass(ecode + 2, eptr + 1))
        } else {
            Some(Simple::Fail(eptr + 1))
        }
    }

    /// Runs a simple opcode on a character of one code unit: the cases of
    /// `simple()` that read no more than the code unit and the tables.
    /// Any other case is left to it. A function that looks with this one
    /// stays small.
    #[inline(always)]
    pub(super) fn simple_unit(&self, op: u8, ecode: usize, eptr: usize, subject: &[U]) -> Simple {
        match op {
            OP_CHAR => self
                .plain_char(ecode, eptr, subject)
                .unwrap_or(Simple::Other),
            OP_NOT_DIGIT..=OP_WORDCHAR => match subject.get(eptr) {
                Some(&unit) if !self.utf || U::extra_units(unit) == 0 => {
                    if self.has_ctype(op, unit.to_u32()) {
                        Simple::Pass(ecode + 1, eptr + 1)
                    } else {
                        Simple::Fail(eptr + 1)
                    }
                }
                _ => Simple::Other,
            },
            // In UTF mode the code units that follow are looked at.
            OP_ALLANY if !self.utf && eptr < subject.len() => Simple::Pass(ecode + 1, eptr + 1),
            _ => Simple::Other,
        }
    }

    /// Runs a simple opcode at a code position and a subject position.
    /// `subject` is the part of the subject that the match may use.
    #[inline(always)]
    pub(super) fn simple(&self, op: u8, ecode: usize, eptr: usize, subject: &[U]) -> Simple {
        match op {
            // As `plain_char()`, which is written out here: with a call of
            // it the loops that back off run more instructions.
            OP_CHAR => {
                let (Some(&want), Some(&have)) = (self.code.get(ecode + 1), subject.get(eptr))
                else {
                    return Simple::Other;
                };
                if self.utf {
                    let extra = U::extra_units(want);
                    if extra != 0 {
                        // A first code unit that differs fails as the loop of
                        // the original does, once the whole character fits.
                        if want != have && extra < subject.len() - eptr {
                            return Simple::Fail(eptr + 1);
                        }
                        return self.wide_char(ecode, eptr, subject);
                    }
                }
                if want == have {
                    Simple::Pass(ecode + 2, eptr + 1)
                } else {
                    Simple::Fail(eptr + 1)
                }
            }
            OP_CHARI => {
                let (Some(&want), Some(&have)) = (self.code.get(ecode + 1), subject.get(eptr))
                else {
                    return Simple::Other;
                };
                let (fc, cc) = (want.to_u32(), have.to_u32());
                // The cases of Unicode are left to the full code.
                if (self.utf || self.ucp) && fc >= 128 {
                    return Simple::Other;
                }
                if self.lcc(fc) == self.lcc(cc) {
                    Simple::Pass(ecode + 2, eptr + 1)
                } else {
                    Simple::Fail(eptr)
                }
            }
            OP_NOT | OP_NOTI => {
                if eptr >= subject.len() || self.code.get(ecode + 1).is_none() {
                    return Simple::Other;
                }
                let mut after = eptr;
                let fc = get_char_inc(self.whole, &mut after, self.utf);
                let mut next = ecode + 1;
                let ch = get_char_inc(self.code, &mut next, self.utf);
                if ch == fc {
                    return Simple::Fail(after);
                }
                if op == OP_NOTI {
                    let other = if (self.utf || self.ucp) && ch > 127 {
                        ucd_othercase(ch)
                    } else {
                        self.fcc(ch)
                    };
                    if other == fc {
                        return Simple::Fail(after);
                    }
                }
                Simple::Pass(next, after)
            }
            OP_ALLANY => {
                if eptr >= subject.len() {
                    return Simple::Other;
                }
                let mut after = eptr + 1;
                if self.utf {
                    after = skip_continuation(subject, after, subject.len());
                }
                Simple::Pass(ecode + 1, after)
            }
            OP_ANY => {
                if !self.plain_dot || eptr >= subject.len() {
                    return Simple::Other;
                }
                if self.newline.at(subject, eptr, self.utf).is_some() {
                    return Simple::Fail(eptr);
                }
                let mut after = eptr + 1;
                if self.utf {
                    after = skip_continuation(subject, after, subject.len());
                }
                Simple::Pass(ecode + 1, after)
            }
            OP_NOT_DIGIT..=OP_WORDCHAR => {
                if eptr >= subject.len() {
                    return Simple::Other;
                }
                let mut after = eptr;
                let fc = get_char_inc(self.whole, &mut after, self.utf);
                if self.has_ctype(op, fc) {
                    Simple::Pass(ecode + 1, after)
                } else {
                    Simple::Fail(after)
                }
            }
            OP_CLASS | OP_NCLASS => {
                let data = ecode + 1;
                let after_map = data + U::CLASS_MAP_SIZE;
                // A repeated class has its own code.
                if (OP_CRSTAR..=OP_CRPOSRANGE).contains(&reader::op(self.code, after_map)) {
                    return Simple::Other;
                }
                let Some(map) = self.code.get(data..after_map) else {
                    return Simple::Other;
                };
                if eptr >= subject.len() {
                    return Simple::Other;
                }
                let mut after = eptr;
                let fc = get_char_inc(self.whole, &mut after, self.utf);
                if Self::in_map(map, op, fc) {
                    Simple::Pass(after_map, after)
                } else {
                    Simple::Fail(after)
                }
            }
            _ => Simple::Other,
        }
    }

    /// `OP_CHAR` with a character of several code units in UTF mode. A
    /// failure leaves the position after the first code unit that differs.
    #[inline(never)]
    fn wide_char(&self, ecode: usize, eptr: usize, subject: &[U]) -> Simple {
        let (_, length) = get_char_len(self.code, ecode + 1, true);
        if length > subject.len() - eptr {
            return Simple::Fail(eptr);
        }
        let Some(pattern) = self.code.get(ecode + 1..ecode + 1 + length) else {
            return Simple::Other;
        };
        let text = &subject[eptr..eptr + length];
        match pattern.iter().zip(text).position(|(a, b)| a != b) {
            Some(differs) => Simple::Fail(eptr + differs + 1),
            None => Simple::Pass(ecode + 1 + length, eptr + length),
        }
    }

    /// Runs the simple opcodes from a code position and a subject position
    /// on, up to the first one that fails or is of another kind. Gives the
    /// positions reached, and the position after a failure.
    #[inline(always)]
    pub(super) fn run_simple(
        &self,
        mut ecode: usize,
        mut eptr: usize,
        subject: &[U],
    ) -> (usize, usize, Option<usize>) {
        loop {
            let op = reader::op(self.code, ecode);
            match self.simple(op, ecode, eptr, subject) {
                Simple::Pass(next, after) => {
                    ecode = next;
                    eptr = after;
                }
                Simple::Fail(after) => return (ecode, eptr, Some(after)),
                Simple::Other => return (ecode, eptr, None),
            }
        }
    }

    /// Looks at the start of a frame at a code position and a subject
    /// position. Runs the simple opcodes there and tries a repeat after
    /// them that needs one character. Gives the positions after the simple
    /// opcodes, or as an error the position that the frame has when it
    /// fails in them.
    #[inline(always)]
    pub(super) fn look(
        &self,
        ecode: usize,
        eptr: usize,
        subject: &[U],
    ) -> Result<(usize, usize), usize> {
        let (next, after, failed) = self.run_simple(ecode, eptr, subject);
        let failed = failed.or_else(|| {
            let op = reader::op(self.code, next);
            if PEEKABLE[usize::from(op)] {
                self.repeat_fails(op, next, after, subject)
            } else {
                None
            }
        });
        match failed {
            Some(position) => Err(position),
            None => Ok((next, after)),
        }
    }

    /// Looks at the first branch of the lookahead at `ecode`, `OP_ASSERT`
    /// or `OP_ASSERT_NOT`, whose frame starts at `eptr`. Gives whether the
    /// branch matches, and the position of its frame when it returns. The
    /// branch fails when `look()` says so. It matches when its simple
    /// opcodes pass up to its end, which only a negative lookahead is
    /// told. Its frame returns the match from the closing, pcre2_match.c
    /// `OP_ASSERT_NOT` in `OP_KET`, and a positive one goes on in that
    /// frame. Gives nothing when the simple opcodes do not decide it.
    ///
    /// The opcodes on a character of one code unit are run here. Any
    /// other opcode has the code that knows them all, which is a function
    /// of its own, so that the common lookahead of one character pays
    /// for little.
    #[inline(always)]
    pub(super) fn lookahead(
        &self,
        ecode: usize,
        mut eptr: usize,
        subject: &[U],
    ) -> Option<(bool, usize)> {
        let mut at = ecode + 1 + U::LINK_SIZE;
        loop {
            let op = reader::op(self.code, at);
            match self.simple_unit(op, at, eptr, subject) {
                Simple::Pass(next, after) => (at, eptr) = (next, after),
                Simple::Fail(position) => return Some((false, position)),
                Simple::Other => return self.lookahead_rest(ecode, at, eptr, subject),
            }
        }
    }

    /// `lookahead()` from the positions `at` and `eptr` in the first
    /// branch on, for any opcode.
    #[inline(never)]
    fn lookahead_rest(
        &self,
        ecode: usize,
        at: usize,
        eptr: usize,
        subject: &[U],
    ) -> Option<(bool, usize)> {
        let end = ecode + reader::link(self.code, ecode + 1);
        match self.look(at, eptr, subject) {
            Err(position) => Some((false, position)),
            Ok((next, after))
                if next == end
                    && reader::op(self.code, ecode) == OP_ASSERT_NOT
                    && matches!(reader::op(self.code, end), OP_KET | OP_ALT) =>
            {
                Some((true, after))
            }
            Ok(_) => None,
        }
    }

    /// Tells whether a repeat that needs one character at least fails on
    /// the first one, and gives the position that its frame has then.
    #[inline(never)]
    pub(super) fn repeat_fails(
        &self,
        op: u8,
        ecode: usize,
        eptr: usize,
        subject: &[U],
    ) -> Option<usize> {
        let have = *subject.get(eptr)?;
        match op {
            OP_CLASS | OP_NCLASS => {
                let data = ecode + 1;
                let after_map = data + U::CLASS_MAP_SIZE;
                let repeat = reader::op(self.code, after_map);
                let min = match repeat {
                    OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
                        reader::imm2(self.code, after_map + 1)
                    }
                    OP_CRSTAR..=OP_CRPOSQUERY => REP_MIN[usize::from(repeat - OP_CRSTAR)],
                    _ => return None,
                };
                if min == 0 {
                    return None;
                }
                let map = self.code.get(data..after_map)?;
                let mut after = eptr;
                let fc = get_char_inc(self.whole, &mut after, self.utf);
                (!Self::in_map(map, op, fc)).then_some(after)
            }
            // A character of one code unit with its case.
            OP_PLUS | OP_MINPLUS | OP_POSPLUS | OP_EXACT => {
                let at = if op == OP_EXACT {
                    if reader::imm2(self.code, ecode + 1) == 0 {
                        return None;
                    }
                    ecode + 1 + U::IMM2_SIZE
                } else {
                    ecode + 1
                };
                let want = *self.code.get(at)?;
                if self.utf && U::extra_units(want) != 0 {
                    return None;
                }
                (want != have).then_some(eptr + 1)
            }
            // A type of the tables. The position after the failure differs
            // between the types, as in the full code.
            OP_TYPEPLUS | OP_TYPEMINPLUS | OP_TYPEPOSPLUS | OP_TYPEEXACT => {
                let at = if op == OP_TYPEEXACT {
                    if reader::imm2(self.code, ecode + 1) == 0 {
                        return None;
                    }
                    ecode + 1 + U::IMM2_SIZE
                } else {
                    ecode + 1
                };
                let ctype = reader::op(self.code, at);
                let cc = have.to_u32();
                let limit = if self.utf { 128 } else { 256 };
                let in_table =
                    cc < limit && self.tables[CTYPES_OFFSET + cc as usize] & type_bit(ctype) != 0;
                match ctype {
                    OP_DIGIT | OP_WHITESPACE | OP_WORDCHAR => (!in_table).then_some(eptr),
                    OP_NOT_WHITESPACE | OP_NOT_WORDCHAR => in_table.then_some(eptr),
                    OP_NOT_DIGIT => in_table.then_some(if self.utf { eptr + 1 } else { eptr }),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// The look that a try of a pattern can have before its first frame, and
/// whether the pattern has one branch, which the first frame of a try can
/// run itself.
pub(crate) fn first_look<U: CodeUnit>(code: &[U]) -> (FirstLook, bool) {
    if reader::op(code, 0) != OP_BRA {
        return (FirstLook::No, false);
    }
    let one_branch = reader::op(code, reader::link(code, 1)) != OP_ALT;
    let op = reader::op(code, 1 + U::LINK_SIZE);
    let look = if !PEEKABLE[usize::from(op)] {
        FirstLook::Frame
    } else if op == OP_CHAR {
        FirstLook::Chars
    } else if matches!(op, OP_ALLANY | OP_NOT_DIGIT..=OP_WORDCHAR) {
        FirstLook::Unit
    } else if !SIMPLE[usize::from(op)] && one_branch {
        // The search for the start of a match leaves little for a look
        // to find in a pattern of one branch that starts with a repeat:
        // the first character is one that the repeat takes, as a rule.
        FirstLook::Frame
    } else {
        FirstLook::Simple
    };
    (look, one_branch)
}

impl<'a, U: CodeUnit, D: Frames + Results<U>> Matcher<'a, U, D> {
    /// The parts of the match that the simple opcodes read.
    #[inline(always)]
    pub(super) fn hot(&self) -> Hot<'a, U> {
        Hot {
            code: self.code,
            whole: self.subject,
            tables: self.re.tables,
            utf: self.utf,
            ucp: self.ucp,
            plain_dot: self.mb.partial == 0 && self.mb.newline.nltype == NLTYPE_FIXED,
            newline: self.mb.newline,
            room: false,
        }
    }

    /// `hot()` for a loop in the frame of `st` that makes no frame and
    /// opens no group. The room for a frame after the current one does
    /// not change in such a loop, so it is looked up once.
    #[inline(always)]
    pub(super) fn hot_in(&self, st: &Stack<'_>) -> Hot<'a, U> {
        Hot {
            room: self.room_after(st),
            ..self.hot()
        }
    }

    /// Tells whether a frame after the current one can be counted without
    /// being made. The buffer must have the room for it and the places of
    /// the groups that the current frame runs in place.
    #[inline(always)]
    fn room_after(&self, st: &Stack<'_>) -> bool {
        st.f() + self.frame_words + (st.fr().extra() as usize) < self.frames_ready
    }

    /// The part of the subject that the match may use.
    #[inline(always)]
    pub(super) fn usable(&self) -> &'a [U] {
        self.subject
            .get(..self.mb.end_subject)
            .unwrap_or(self.subject)
    }

    /// Counts a frame that fails at once without making it: the limits,
    /// the last character looked at and the flag of a backtrack for
    /// callouts, in the order of the original. `after` is the position of
    /// the frame when it returns. False when the buffer has no room for
    /// the frame, or when the match has to look at its limits. The frame is
    /// made then, which gets the room as the original does and comes to
    /// the same failure.
    #[inline(always)]
    pub(super) fn virtual_frame(&mut self, st: &Stack<'_>, after: usize) -> Result<bool, i32> {
        if !self.room_after(st) || !self.can_count() {
            return Ok(false);
        }
        self.count_virtual(st, after)?;
        Ok(true)
    }

    /// The count of `virtual_frame()`, when the frame has its room and
    /// `can_count()` is true.
    #[inline(always)]
    fn count_virtual(&mut self, st: &Stack<'_>, after: usize) -> Result<(), i32> {
        let rdepth = st.fr().rdepth() + 1;
        self.count_frame(rdepth)?;
        if after > self.mb.last_used_ptr {
            self.mb.last_used_ptr = after;
        }
        self.mb.callout_flags |= PCRE2_CALLOUT_BACKTRACK;
        Ok(())
    }

    /// Tells whether `frame_start()` knows the opcode at `ecode`.
    #[inline(always)]
    pub(super) fn peekable(&self, ecode: usize) -> bool {
        PEEKABLE[usize::from(self.op(ecode))]
    }

    /// Tells whether a lookahead starts at `ecode` whose frames can be
    /// counted without being made.
    #[inline(always)]
    pub(super) fn is_lookahead(&self, ecode: usize) -> bool {
        matches!(self.op(ecode), OP_ASSERT | OP_ASSERT_NOT)
    }

    /// Tells whether a look at the branch of a group at `ecode` can pay.
    /// The branch starts with a simple opcode. When that is a character
    /// of one code unit which is there, the opcode after it is simple
    /// too, as a look that runs one opcode and then makes the frame saves
    /// nothing.
    #[inline(always)]
    pub(super) fn branch_worth_a_look(&self, st: &Stack<'_>, ecode: usize) -> bool {
        let op = self.op(ecode);
        if !SIMPLE[usize::from(op)] {
            return false;
        }
        // A class with a repeat is no simple opcode.
        if op == OP_CLASS || op == OP_NCLASS {
            let repeat = self.op(ecode + 1 + U::CLASS_MAP_SIZE);
            return !(OP_CRSTAR..=OP_CRPOSRANGE).contains(&repeat);
        }
        if op == OP_CHAR {
            let eptr = st.fr().eptr();
            if let (Some(want), Some(have)) = (self.code.get(ecode + 1), self.subject.get(eptr)) {
                let one_unit = !self.utf || U::extra_units(*want) == 0;
                if one_unit && want == have && eptr < self.mb.end_subject {
                    return PEEKABLE[usize::from(self.op(ecode + 2))];
                }
            }
        }
        true
    }

    /// `RMATCH` to `ecode`, before the frame is made. Runs the simple
    /// opcodes at the start of the new frame, which change nothing but the
    /// positions. Gives nothing when the frame fails in them, and counts
    /// it then. Otherwise gives the positions at which the frame starts.
    /// `hot` is from `hot_in()` for the frame of `st`.
    #[inline(always)]
    pub(super) fn frame_start(
        &mut self,
        st: &Stack<'_>,
        hot: &Hot<'a, U>,
        ecode: usize,
    ) -> Result<Option<(usize, usize)>, i32> {
        let eptr = st.fr().eptr();
        let op = reader::op(hot.code, ecode);
        if !PEEKABLE[usize::from(op)] {
            return Ok(Some((ecode, PCRE2_UNSET)));
        }
        match hot.look(ecode, eptr, self.usable()) {
            Ok(start) => Ok(Some(start)),
            Err(position) if hot.room && self.can_count() => {
                self.count_virtual(st, position)?;
                Ok(None)
            }
            Err(_) => Ok(Some((ecode, PCRE2_UNSET))),
        }
    }

    /// `frame_start()` for a frame that starts with a lookahead, which
    /// takes the frame itself and one more for each branch, pcre2_match.c
    /// `OP_ASSERT` and `OP_ASSERT_NOT`. When the look at the first branch
    /// tells that the lookahead fails, both frames return no match. They
    /// are counted then in the order of the original without being made.
    /// A positive lookahead fails with its only branch, a negative one
    /// with a branch that matches. False in any other case, and the
    /// frame is made.
    #[inline(never)]
    pub(super) fn lookahead_start(
        &mut self,
        st: &Stack<'_>,
        hot: &Hot<'a, U>,
        ecode: usize,
    ) -> Result<bool, i32> {
        let made = Ok(false);
        let frame = st.fr();
        let Some((matched, last)) = hot.lookahead(ecode, frame.eptr(), self.usable()) else {
            return made;
        };
        // After a branch that fails a positive lookahead tries its next
        // branch, and a negative one goes on behind its last one.
        let more = reader::op(hot.code, ecode + reader::link(hot.code, ecode + 1)) == OP_ALT;
        if !matched && (more || reader::op(hot.code, ecode) == OP_ASSERT_NOT) {
            return made;
        }
        // The frame of the branch comes after the frame of the lookahead,
        // and both need their room.
        let after_both = st.f() + 2 * self.frame_words + frame.extra() as usize;
        let counted = self.mb.match_call_count.saturating_add(1);
        if after_both >= self.frames_ready || counted >= self.mb.count_stop {
            return made;
        }
        let rdepth = frame.rdepth() + 1;
        self.count_frame(rdepth)?;
        self.count_frame(rdepth + 1)?;
        if last > self.mb.last_used_ptr {
            self.mb.last_used_ptr = last;
        }
        self.mb.callout_flags |= PCRE2_CALLOUT_BACKTRACK;
        Ok(true)
    }

    /// Looks at a try at a start position before its first frame is made,
    /// and gives its result when every branch of the pattern fails in the
    /// simple opcodes at its start. The original makes the first frame
    /// and one more for each branch, pcre2_match.c `OP_BRA` and
    /// `GROUPLOOP`, and returns no match from each. Here they are counted
    /// in the same order without being made, as `frame_start()` counts
    /// one of them. Otherwise `run()` makes the try. When the first
    /// branch does not fail, its frame starts after the simple opcodes
    /// that were run here.
    #[inline(always)]
    pub(crate) fn fails_at_once(&mut self, start: usize) -> TryStart {
        let look = self.first_look;
        // Without a look the frame of the first branch starts at its first
        // opcode. Damaged code has no first branch, and position 0 is the
        // start in the first frame. The position is worked out without a
        // jump, so that a try with a look pays for one test here.
        if matches!(look, FirstLook::No | FirstLook::Frame) {
            let known = usize::from(look == FirstLook::Frame);
            return TryStart::branch(known * (1 + U::LINK_SIZE), PCRE2_UNSET);
        }
        // The frame of a branch needs its room, as in `virtual_frame()`.
        if self.frame_words >= self.frames_ready {
            return TryStart::FIRST_FRAME;
        }
        match look {
            FirstLook::Chars => self.units_fail_at_once::<true>(start),
            FirstLook::Unit => self.units_fail_at_once::<false>(start),
            _ => self.branch_fails_at_once(start, 1 + U::LINK_SIZE, start),
        }
    }

    /// `fails_at_once()` for a pattern that starts with opcodes on a
    /// character of one code unit, which are run here. Any other opcode
    /// has the code that knows them all, which is a function of its own,
    /// so that this one stays small. With `CHARS` it knows characters
    /// alone, the most common start of a pattern, and is smaller still.
    #[inline(never)]
    fn units_fail_at_once<const CHARS: bool>(&mut self, start: usize) -> TryStart {
        let hot = self.hot();
        let subject = self.usable();
        let (mut ecode, mut eptr) = (1 + U::LINK_SIZE, start);
        let last = loop {
            let op = reader::op(hot.code, ecode);
            let done = if !CHARS {
                hot.simple_unit(op, ecode, eptr, subject)
            } else if op == OP_CHAR {
                hot.plain_char(ecode, eptr, subject)
                    .unwrap_or(Simple::Other)
            } else {
                Simple::Other
            };
            match done {
                Simple::Pass(next, after) => (ecode, eptr) = (next, after),
                Simple::Fail(after) => break after,
                Simple::Other if !PEEKABLE[usize::from(op)] => {
                    return TryStart::branch(ecode, eptr);
                }
                Simple::Other => return self.branch_fails_at_once(start, ecode, eptr),
            }
        };
        self.first_branch_failed(start, last)
    }

    /// `fails_at_once()` with the first branch at the given positions,
    /// for any opcode.
    #[inline(never)]
    fn branch_fails_at_once(&mut self, start: usize, ecode: usize, eptr: usize) -> TryStart {
        match self.hot().look(ecode, eptr, self.usable()) {
            Ok((ecode, eptr)) => TryStart::branch(ecode, eptr),
            Err(last) => self.first_branch_failed(start, last),
        }
    }

    /// The end of `fails_at_once()` when the first branch fails with its
    /// frame at the position `last`. The branches after it have a loop of
    /// their own, so that a pattern of one branch does not pay for it.
    #[inline(always)]
    fn first_branch_failed(&mut self, start: usize, last: usize) -> TryStart {
        // A link of zero, which only damaged code has, is left to the full
        // code.
        match reader::link(self.code, 1) {
            0 => TryStart::FIRST_FRAME,
            next if reader::op(self.code, next) == OP_ALT => {
                self.branches_fail_at_once(start, next, last)
            }
            _ => self.count_failed_try(1, last),
        }
    }

    /// The rest of `fails_at_once()` for the branches from the `OP_ALT`
    /// at `ecode` on. `last` is the position of the frame of the first
    /// branch when it returns.
    #[inline(never)]
    fn branches_fail_at_once(
        &mut self,
        start: usize,
        mut ecode: usize,
        mut last: usize,
    ) -> TryStart {
        let hot = self.hot();
        let subject = self.usable();
        let mut branches = 1;
        loop {
            // A branch that does not fail here is left to the full code,
            // which comes to it through the branches before it.
            let Err(position) = hot.look(ecode + 1 + U::LINK_SIZE, start, subject) else {
                return TryStart::FIRST_FRAME;
            };
            last = last.max(position);
            branches += 1;
            // A link of zero, which only damaged code has, is left to the
            // full code.
            match reader::link(hot.code, ecode + 1) {
                0 => return TryStart::FIRST_FRAME,
                link => ecode += link,
            }
            if reader::op(hot.code, ecode) != OP_ALT {
                return self.count_failed_try(branches, last);
            }
        }
    }

    /// Counts the frames of a try that `fails_at_once()`: the first frame
    /// and one for each branch, with the limits in the order of the
    /// original. `last` is the last position that the branches looked at.
    /// When the count comes to a limit on the way, `run()` makes the try
    /// and stops where the original does.
    #[inline(always)]
    fn count_failed_try(&mut self, branches: u32, last: usize) -> TryStart {
        if branches >= self.mb.count_stop {
            return TryStart::FIRST_FRAME;
        }
        self.mb.match_call_count = branches + 1;
        if self.mb.match_limit_depth <= 1 {
            return TryStart::failed(PCRE2_ERROR_DEPTHLIMIT);
        }
        if last > self.mb.last_used_ptr {
            self.mb.last_used_ptr = last;
        }
        self.mb.callout_flags |= PCRE2_CALLOUT_BACKTRACK;
        TryStart::failed(MATCH_NOMATCH)
    }

    /// `RMATCH` to the rest of the pattern after a minimizing repeat, which
    /// resumes at `rm`. While the rest fails in the simple opcodes at its
    /// start, `next` takes one more item for the repeat as the resume
    /// does, and gives the outcome when it cannot. The loop has a copy for
    /// a rest that starts with a lookahead, so the callers mark `next` to
    /// go into both. A closure with two callers stays a call otherwise.
    #[inline(always)]
    pub(super) fn lazy_try(
        &mut self,
        st: &mut Stack<'_>,
        rm: u8,
        next: impl Fn(&mut Self, &mut Stack<'_>) -> Flow,
    ) -> Flow {
        if !self.peekable(st.fr().ecode()) {
            let ecode = st.fr().ecode();
            if self.is_lookahead(ecode) {
                return self.lazy_loop::<true>(st, rm, next);
            }
            return self.rmatch(st, ecode, rm, 0);
        }
        self.lazy_loop::<false>(st, rm, next)
    }

    #[inline(never)]
    fn lazy_loop<const AHEAD: bool>(
        &mut self,
        st: &mut Stack<'_>,
        rm: u8,
        next: impl Fn(&mut Self, &mut Stack<'_>) -> Flow,
    ) -> Flow {
        let hot = self.hot_in(st);
        loop {
            if let Some(start) = self.rest_start::<AHEAD>(st, &hot)? {
                return self.rmatch_at(st, start, rm, 0);
            }
            next(self, st)?;
        }
    }

    /// `RMATCH` from the current code position, as `frame_start()`, or
    /// as `lookahead_start()` with `AHEAD`. A loop that backs off has one
    /// copy for each, so that the one before a simple opcode stays as
    /// small as it is without the lookaheads.
    #[inline(always)]
    pub(super) fn rest_start<const AHEAD: bool>(
        &mut self,
        st: &mut Stack<'_>,
        hot: &Hot<'a, U>,
    ) -> Result<Option<(usize, usize)>, i32> {
        if AHEAD {
            let ecode = st.fr().ecode();
            let failed = self.lookahead_start(st, hot, ecode)?;
            Ok((!failed).then_some((ecode, PCRE2_UNSET)))
        } else {
            self.frame_start(st, hot, st.fr().ecode())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;

    #[test]
    fn the_start_of_a_try_tells_its_kinds_apart() {
        // The results that a look can give: no match, and the errors of
        // the limits on the frames that it counts.
        for rc in [
            MATCH_NOMATCH,
            PCRE2_ERROR_MATCHLIMIT,
            PCRE2_ERROR_DEPTHLIMIT,
        ] {
            assert_eq!(TryStart::failed(rc).result(), Some(rc));
        }
        let start = TryStart::FIRST_FRAME;
        assert_eq!((start.result(), start.first_branch()), (None, None));
        for positions in [
            (1 + <u8 as CodeUnit>::LINK_SIZE, PCRE2_UNSET),
            (7, 0),
            (9, 4),
        ] {
            let start = TryStart::branch(positions.0, positions.1);
            assert_eq!(
                (start.result(), start.first_branch()),
                (None, Some(positions))
            );
        }
    }

    #[test]
    fn the_first_look_tells_a_pattern_of_one_branch() {
        let look = |pattern: &[u8]| {
            let code = compile(pattern, 0, None).unwrap();
            first_look(code.real_code().code)
        };
        assert_eq!(look(b"abc"), (FirstLook::Chars, true));
        assert_eq!(look(b"abc|d"), (FirstLook::Chars, false));
        assert_eq!(look(br"\dx"), (FirstLook::Unit, true));
        assert_eq!(look(br"\dx|y|z"), (FirstLook::Unit, false));
        assert_eq!(look(b"[ab]c"), (FirstLook::Simple, true));
        assert_eq!(look(b"(a|b)c"), (FirstLook::Frame, true));
        assert_eq!(look(b"(a)|b"), (FirstLook::Frame, false));
        // A repeat at the start has a look only with more branches.
        assert_eq!(look(br"\w+a"), (FirstLook::Frame, true));
        assert_eq!(look(br"\w+a|b"), (FirstLook::Simple, false));
        // Code that does not start with `OP_BRA` is damaged.
        assert_eq!(first_look::<u8>(&[]), (FirstLook::No, false));
        assert_eq!(first_look(&[OP_CHAR, 0, 3, OP_END]), (FirstLook::No, false));
    }
}
