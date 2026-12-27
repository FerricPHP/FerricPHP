//! Repeats of one character and of a character that must not match. After
//! the cases of `match()` in pcre2_match.c from `OP_EXACT` to
//! `OP_MINQUERYI` and from `OP_NOTEXACT` to `OP_NOTMINQUERYI`.
//!
//! A minimizing repeat tries the rest of the pattern before each further
//! character. A maximizing one takes as many characters as it can and
//! backs off one at a time. The last try of a maximizing repeat goes on in
//! its own frame, as in the original, so the count of frames is the same.

use super::engine::*;
use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char_to, get_char_inc, get_char_len, ord2utf};
use crate::internal::*;

/// The kinds of repeats, `REPTYPE_MIN`, `REPTYPE_MAX` and `REPTYPE_POS`.
pub(crate) const REPTYPE_MIN: u8 = 0;
pub(crate) const REPTYPE_MAX: u8 = 1;
pub(crate) const REPTYPE_POS: u8 = 2;

const UNLIMITED: u32 = u32::MAX;

/// The counts and kinds of the repeats from `OP_CRSTAR` to `OP_CRPOSRANGE`,
/// `rep_min`, `rep_max` and `rep_typ` of the original. The ranges have
/// their counts in the code.
pub(crate) const REP_MIN: [u32; 12] = [0, 0, 1, 1, 0, 0, 0, 0, 0, 1, 0, 0];
pub(crate) const REP_MAX: [u32; 12] = [
    UNLIMITED, UNLIMITED, UNLIMITED, UNLIMITED, 1, 1, 0, 0, UNLIMITED, UNLIMITED, 1, 0,
];
pub(crate) const REP_TYP: [u8; 12] = [
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_POS,
    REPTYPE_POS,
    REPTYPE_POS,
    REPTYPE_POS,
];

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// The least and the greatest count and the kind of a repeat of one
    /// character, with the code position after the opcode and its count.
    /// `first` is the first opcode of its family. All families of single
    /// character repeats have the order of `OP_STAR` to `OP_POSUPTO`.
    #[inline(always)]
    pub(super) fn single_repeat(&self, st: &Stack<'_>, op: u8, first: u8) -> (u32, u32, u8, usize) {
        // The opcodes of a family in their order: * *? + +? ? ??, then the
        // ones with a count {0,n} {0,n}? {n}, then *+ ++ ?+ {0,n}+. The
        // counts and the kind come from tables, so that the common
        // repeats take no jump and read no count.
        const MIN: [u32; 13] = [0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0];
        const MAX: [u32; 13] = [
            UNLIMITED, UNLIMITED, UNLIMITED, UNLIMITED, 1, 1, 0, 0, 0, UNLIMITED, UNLIMITED, 1, 0,
        ];
        const TYP: [u8; 13] = [
            REPTYPE_MAX,
            REPTYPE_MIN,
            REPTYPE_MAX,
            REPTYPE_MIN,
            REPTYPE_MAX,
            REPTYPE_MIN,
            REPTYPE_MAX,
            REPTYPE_MIN,
            REPTYPE_MAX,
            REPTYPE_POS,
            REPTYPE_POS,
            REPTYPE_POS,
            REPTYPE_POS,
        ];
        // 1 for a count in the code that is the greatest one, 2 for one
        // that is the least one as well.
        const COUNT: [u8; 13] = [0, 0, 0, 0, 0, 0, 1, 1, 2, 0, 0, 0, 1];
        let ecode = st.fr().ecode();
        let kind = usize::from(op.wrapping_sub(first)).min(12);
        let (mut min, mut max) = (MIN[kind], MAX[kind]);
        let mut after = ecode + 1;
        if COUNT[kind] != 0 {
            max = self.imm2(ecode + 1);
            if COUNT[kind] == 2 {
                min = max;
            }
            after += U::IMM2_SIZE;
        }
        (min, max, TYP[kind], after)
    }

    /// `RMATCH` from the current code position.
    pub(super) fn try_rest(&mut self, st: &mut Stack<'_>, rm: u8) -> Flow {
        let ecode = st.fr().ecode();
        self.rmatch(st, ecode, rm, 0)
    }

    /// The repeats of one character, `OP_STAR` to `OP_POSUPTOI`.
    pub(super) fn char_repeat(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        let caseless = op >= OP_STARI;
        let first = if caseless { OP_STARI } else { OP_STAR };
        let (min, max, reptype, ecode) = self.single_repeat(st, op, first);
        if !self.utf && reptype != REPTYPE_MIN {
            let c = crate::reader::unit(self.code, ecode);
            st.fm().set_ecode(ecode + 1);
            return self.char_run(st, c, caseless, (min as usize, max as usize), reptype);
        }
        let mut repeat = st.fm().char_repeat();
        repeat.set_min(min);
        repeat.set_max(max);

        if self.utf {
            let (fc, length) = get_char_len(self.code, ecode, true);
            let mut frame = st.fm();
            frame.set_byte1(length as u8);
            frame.set_ecode(ecode + length);
            frame.char_repeat().set_charptr(ecode);
            if length > 1 {
                return self.wide_char_repeat(st, fc, caseless, reptype);
            }
            st.fm().char_repeat().set_c(fc);
        } else {
            let c = crate::reader::unit(self.code, ecode);
            let mut frame = st.fm();
            frame.set_ecode(ecode + 1);
            frame.char_repeat().set_c(c);
        }
        if caseless {
            self.caseless_char_repeat(st, reptype)
        } else {
            self.caseful_char_repeat(st, reptype)
        }
    }

    /// A maximizing or possessive repeat of a character of one code unit
    /// without UTF, pcre2_match.c `REPEATCHAR`. The run of the character
    /// is found in one scan, and the frame gets what the loops of
    /// `char_repeat_tail()` leave in it. After a failure of the least
    /// count the position is after the character that differs for a
    /// caseful repeat and at it for a caseless one. A run that ends at the
    /// end of the subject before the greatest count is a partial match.
    /// The frame needs neither the counts nor the character, which only a
    /// minimizing repeat reads again.
    fn char_run(
        &mut self,
        st: &mut Stack<'_>,
        c: u32,
        caseless: bool,
        (min, max): (usize, usize),
        reptype: u8,
    ) -> Flow {
        let oc = if !caseless {
            c
        } else if U::unicode_case(self.utf, self.ucp) && c > 127 {
            ucd_othercase(c)
        } else {
            self.fcc(c)
        };
        let end = self.mb.end_subject;
        let start = st.fr().eptr();
        let rest = self
            .subject
            .get(..end)
            .and_then(|usable| usable.get(start..))
            .unwrap_or_default();
        let room = rest.len().min(max);
        let run = rest[..room]
            .iter()
            .position(|unit| {
                let unit = unit.to_u32();
                unit != c && unit != oc
            })
            .unwrap_or(room);
        self.passed(run);
        let mut frame = st.fm();
        if run < min {
            // The run ends before the greatest count, so a run as long as
            // the rest of the subject ends at its end.
            if run == rest.len() {
                frame.set_eptr(start + run);
                self.scheck_partial(st)?;
            } else {
                frame.set_eptr(start + run + usize::from(!caseless));
            }
            return FAIL;
        }
        frame.set_eptr(start + run);
        if min == max {
            return Ok(());
        }
        frame.char_repeat().set_start_eptr(start + min);
        if run < max && run == rest.len() {
            self.scheck_partial(st)?;
        }
        if reptype == REPTYPE_POS {
            return Ok(());
        }
        self.char_back(st, caseless)
    }

    /// Matches a character of several code units, or its other case, at the
    /// subject position and moves past it.
    fn wide_char_step(&mut self, st: &mut Stack<'_>) -> bool {
        let frame = st.fr();
        let eptr = frame.eptr();
        let (length, oclength) = (usize::from(frame.byte1()), usize::from(frame.byte2()));
        let repeat = frame.char_repeat();
        let (charptr, oc) = (repeat.charptr(), repeat.oc());
        let end = self.mb.end_subject;
        if eptr + length <= end && self.subject[eptr..eptr + length] == *self.units(charptr, length)
        {
            st.fm().add_eptr(length);
            return true;
        }
        // The other case is kept as a character and written out here.
        let mut other = [U::default(); 6];
        if oclength > 0 {
            ord2utf(oc, &mut other);
        }
        if oclength > 0
            && eptr + oclength <= end
            && self.subject[eptr..eptr + oclength] == other[..oclength]
        {
            st.fm().add_eptr(oclength);
            return true;
        }
        false
    }

    /// A repeat of a character of several code units in UTF mode. Its other
    /// case may have another length.
    fn wide_char_repeat(
        &mut self,
        st: &mut Stack<'_>,
        fc: u32,
        caseless: bool,
        reptype: u8,
    ) -> Flow {
        let othercase = ucd_othercase(fc);
        let mut buffer = [U::default(); 6];
        let oclength = if caseless && othercase != fc {
            ord2utf(othercase, &mut buffer)
        } else {
            0
        };
        let mut frame = st.fm();
        frame.set_byte2(oclength as u8);
        let mut repeat = frame.char_repeat();
        repeat.set_oc(othercase);
        let (min, max) = (repeat.min(), repeat.max());

        self.least_count(st, min, |m, st| {
            if !m.wide_char_step(st) {
                m.check_partial(st)?;
                return FAIL;
            }
            Ok(())
        })?;
        if min == max {
            return Ok(());
        }
        if reptype == REPTYPE_MIN {
            return self.try_rest(st, RM202);
        }
        let start = st.fr().eptr();
        st.fm().char_repeat().set_start_eptr(start);
        for _ in min..max {
            if !self.wide_char_step(st) {
                self.check_partial(st)?;
                break;
            }
        }
        self.passed(st.fr().eptr() - start);
        if reptype == REPTYPE_POS {
            return Ok(());
        }
        self.wide_char_back(st)
    }

    /// `RM202`, a minimizing repeat of a character of several code units.
    pub(super) fn wide_char_min_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        if !st.fm().char_repeat().count_up() {
            return FAIL;
        }
        if !self.wide_char_step(st) {
            self.check_partial(st)?;
            return FAIL;
        }
        self.try_rest(st, RM202)
    }

    /// The backing off of a maximizing repeat of a character of several
    /// code units. The last try goes on in this frame.
    fn wide_char_back(&mut self, st: &mut Stack<'_>) -> Flow {
        if st.fr().eptr() <= st.fr().char_repeat().start_eptr() {
            return Ok(());
        }
        self.try_rest(st, RM203)
    }

    /// `RM203`, after a try of a maximizing repeat of a character of several
    /// code units.
    pub(super) fn wide_char_max_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        let start = st.fr().char_repeat().start_eptr();
        let eptr = back_char_to(self.subject, st.fr().eptr() - 1, start);
        st.fm().set_eptr(eptr);
        self.wide_char_back(st)
    }

    /// Tells whether the subject has the repeated character or its other
    /// case at its position.
    fn is_repeated_char(&self, st: &Stack<'_>, caseless: bool) -> bool {
        let cc = self.subject[st.fr().eptr()].to_u32();
        let repeat = st.fr().char_repeat();
        cc == repeat.c() || (caseless && cc == repeat.oc())
    }

    /// A repeat of a character of one code unit in either case. In 8-bit
    /// UTF mode the character is below 128. In 16 and 32 bits a code unit
    /// above 127 is a character with the cases of Unicode in UTF mode too.
    fn caseless_char_repeat(&mut self, st: &mut Stack<'_>, reptype: u8) -> Flow {
        let c = st.fr().char_repeat().c();
        let oc = if U::unicode_case(self.utf, self.ucp) && c > 127 {
            ucd_othercase(c)
        } else {
            self.fcc(c)
        };
        st.fm().char_repeat().set_oc(oc);
        self.char_repeat_tail(st, true, reptype)
    }

    /// A repeat of a character of one code unit with its case.
    fn caseful_char_repeat(&mut self, st: &mut Stack<'_>, reptype: u8) -> Flow {
        self.char_repeat_tail(st, false, reptype)
    }

    /// The common part of the repeats of a character of one code unit. A
    /// caseful mismatch leaves the position after the character, as in the
    /// original.
    fn char_repeat_tail(&mut self, st: &mut Stack<'_>, caseless: bool, reptype: u8) -> Flow {
        let repeat = st.fr().char_repeat();
        let (min, max) = (repeat.min(), repeat.max());
        self.least_count(st, min, |m, st| m.char_min_step(st, caseless))?;
        if min == max {
            return Ok(());
        }
        if reptype == REPTYPE_MIN {
            return self.char_min_try(st, caseless);
        }
        let start = st.fr().eptr();
        st.fm().char_repeat().set_start_eptr(start);
        for _ in min..max {
            if st.fr().eptr() >= self.mb.end_subject {
                self.scheck_partial(st)?;
                break;
            }
            if !self.is_repeated_char(st, caseless) {
                break;
            }
            st.fm().add_eptr(1);
        }
        self.passed(st.fr().eptr() - start);
        if reptype == REPTYPE_POS {
            return Ok(());
        }
        self.char_back(st, caseless)
    }

    /// One character of the least count. Gives the outcome of a failure.
    fn char_min_step(&mut self, st: &mut Stack<'_>, caseless: bool) -> Flow {
        if st.fr().eptr() >= self.mb.end_subject {
            self.scheck_partial(st)?;
            return FAIL;
        }
        let found = self.is_repeated_char(st, caseless);
        if found || !caseless {
            st.fm().add_eptr(1);
        }
        if !found {
            return FAIL;
        }
        Ok(())
    }

    /// `RM25` and `RM27`, after a try of a minimizing repeat of a character.
    pub(super) fn char_min_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        if !st.fm().char_repeat().count_up() {
            return FAIL;
        }
        let caseless = st.fr().op() >= OP_STARI;
        self.char_min_step(st, caseless)?;
        self.char_min_try(st, caseless)
    }

    /// Tries the rest of the pattern after a minimizing repeat of a
    /// character.
    #[inline(never)]
    fn char_min_try(&mut self, st: &mut Stack<'_>, caseless: bool) -> Flow {
        self.lazy_try(
            st,
            if caseless { RM25 } else { RM27 },
            #[inline(always)]
            move |m, st| {
                if !st.fm().char_repeat().count_up() {
                    return FAIL;
                }
                m.char_min_step(st, caseless)
            },
        )
    }

    /// The backing off of a maximizing repeat of a character of one code
    /// unit.
    fn char_back(&mut self, st: &mut Stack<'_>, caseless: bool) -> Flow {
        if st.fr().eptr() <= st.fr().char_repeat().start_eptr() {
            return Ok(());
        }
        if !self.peekable(st.fr().ecode()) {
            if self.is_lookahead(st.fr().ecode()) {
                return self.char_back_loop::<true>(st, caseless);
            }
            return self.try_rest(st, if caseless { RM26 } else { RM28 });
        }
        self.char_back_loop::<false>(st, caseless)
    }

    /// The backing off before a simple opcode or, with `AHEAD`, before a
    /// lookahead. A try that fails in the simple opcodes after the repeat
    /// is counted as a frame that is not made.
    #[inline(never)]
    fn char_back_loop<const AHEAD: bool>(&mut self, st: &mut Stack<'_>, caseless: bool) -> Flow {
        let hot = self.hot_in(st);
        loop {
            if st.fr().eptr() <= st.fr().char_repeat().start_eptr() {
                return Ok(());
            }
            if let Some(start) = self.rest_start::<AHEAD>(st, &hot)? {
                return self.rmatch_at(st, start, if caseless { RM26 } else { RM28 }, 0);
            }
            // A try that fails at once backs off as its resume does.
            st.fm().sub_eptr(1);
        }
    }

    /// `RM26` and `RM28`, after a try of a maximizing repeat of a character.
    /// The position moves back before the result is looked at.
    pub(super) fn char_max_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        st.fm().sub_eptr(1);
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        let caseless = st.fr().op() >= OP_STARI;
        self.char_back(st, caseless)
    }

    /// The repeats of a character that must not match, `OP_NOTSTAR` to
    /// `OP_NOTPOSUPTOI`.
    pub(super) fn not_repeat(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        let caseless = op >= OP_NOTSTARI;
        let first = if caseless { OP_NOTSTARI } else { OP_NOTSTAR };
        let (min, max, reptype, mut ecode) = self.single_repeat(st, op, first);
        let c = get_char_inc(self.code, &mut ecode, self.utf);
        let oc = if (self.utf || self.ucp) && c > 127 {
            ucd_othercase(c)
        } else {
            self.fcc(c)
        };
        let mut frame = st.fm();
        frame.set_ecode(ecode);
        let mut repeat = frame.charnot_repeat();
        repeat.set_min(min);
        repeat.set_max(max);
        repeat.set_c(c);
        repeat.set_oc(oc);

        self.least_count(st, min, |m, st| m.not_min_step(st, caseless))?;
        if min == max {
            return Ok(());
        }
        if reptype == REPTYPE_MIN {
            return self.try_rest(st, self.not_rm(caseless, true));
        }
        let start = st.fr().eptr();
        st.fm().charnot_repeat().set_start_eptr(start);
        for _ in min..max {
            let eptr = st.fr().eptr();
            if eptr >= self.mb.end_subject {
                self.scheck_partial(st)?;
                break;
            }
            let (d, length) = get_char_len(self.subject, eptr, self.utf);
            if self.is_not_char(st, d, caseless) {
                break;
            }
            st.fm().add_eptr(length);
        }
        self.passed(st.fr().eptr() - start);
        if reptype == REPTYPE_POS {
            return Ok(());
        }
        self.not_back(st, caseless)
    }

    /// The return identifier of a NOT repeat for its kind.
    fn not_rm(&self, caseless: bool, minimize: bool) -> u8 {
        match (self.utf, caseless, minimize) {
            (true, true, true) => RM204,
            (true, true, false) => RM205,
            (true, false, true) => RM206,
            (true, false, false) => RM207,
            (false, true, true) => RM29,
            (false, true, false) => RM30,
            (false, false, true) => RM31,
            (false, false, false) => RM32,
        }
    }

    /// Tells whether a character is the one that must not match.
    fn is_not_char(&self, st: &Stack<'_>, d: u32, caseless: bool) -> bool {
        let repeat = st.fr().charnot_repeat();
        d == repeat.c() || (caseless && d == repeat.oc())
    }

    /// One character of the least count of a NOT repeat. Gives the outcome
    /// of a failure. The position after a failure is where the original
    /// leaves it.
    fn not_min_step(&mut self, st: &mut Stack<'_>, caseless: bool) -> Flow {
        let eptr = st.fr().eptr();
        if eptr >= self.mb.end_subject {
            self.scheck_partial(st)?;
            return FAIL;
        }
        let mut after = eptr;
        let d = get_char_inc(self.subject, &mut after, self.utf);
        let bad = self.is_not_char(st, d, caseless);
        if !bad || self.utf || !caseless {
            st.fm().set_eptr(after);
        }
        if bad {
            return FAIL;
        }
        Ok(())
    }

    /// `RM29`, `RM31`, `RM204` and `RM206`, after a try of a minimizing NOT
    /// repeat.
    pub(super) fn not_min_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        if !st.fm().charnot_repeat().count_up() {
            return FAIL;
        }
        let caseless = st.fr().op() >= OP_NOTSTARI;
        self.not_min_step(st, caseless)?;
        self.try_rest(st, self.not_rm(caseless, true))
    }

    /// The backing off of a maximizing NOT repeat.
    fn not_back(&mut self, st: &mut Stack<'_>, caseless: bool) -> Flow {
        if st.fr().eptr() <= st.fr().charnot_repeat().start_eptr() {
            return Ok(());
        }
        self.try_rest(st, self.not_rm(caseless, false))
    }

    /// `RM30`, `RM32`, `RM205` and `RM207`, after a try of a maximizing NOT
    /// repeat.
    pub(super) fn not_max_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        let mut eptr = st.fr().eptr() - 1;
        if self.utf {
            eptr = back_char_to(self.subject, eptr, st.fr().charnot_repeat().start_eptr());
        }
        st.fm().set_eptr(eptr);
        let caseless = st.fr().op() >= OP_NOTSTARI;
        self.not_back(st, caseless)
    }
}
