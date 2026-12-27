//! Classes of characters, possibly repeated. After the cases `OP_CLASS`,
//! `OP_XCLASS` and `OP_ECLASS` of `match()` in pcre2_match.c, which differ
//! only in the test of a character.
//!
//! `OP_CLASS` and `OP_NCLASS` have a bitmap for the characters below 256.
//! `OP_NCLASS` differs from `OP_CLASS` only for characters above 255, which
//! it matches. `OP_XCLASS` has characters above 255 and properties, and
//! `OP_ECLASS` has classes with set operators.

use super::engine::*;
use super::repeat_char::{REPTYPE_MAX, REPTYPE_MIN, REPTYPE_POS, REP_MAX, REP_MIN, REP_TYP};
use super::work::UNITS_PER_WORK;
use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char_to, get_char_len};
use crate::internal::*;
use crate::xclass::class_matches;

/// The code units of the subject that the test of one character in the
/// extended class of the current frame counts as. The test can go through
/// all of the class, which can have thousands of items.
fn class_units(st: &Stack<'_>) -> usize {
    1 + st.fr().class_repeat().length() / UNITS_PER_WORK
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Tells whether a character is in the class of the current frame,
    /// which has the start of the data of the class and its length. The
    /// lists of characters of an extended class end where the code starts,
    /// like the name table of the port does.
    fn in_class(&self, st: &Stack<'_>, fc: u32) -> bool {
        let op = st.fr().op();
        let class = st.fr().class_repeat();
        let start = class.data();
        let size = match op {
            OP_XCLASS | OP_ECLASS => class.length(),
            _ => U::CLASS_MAP_SIZE,
        };
        let data = self.code.get(start..start + size).unwrap_or_default();
        class_matches(op, fc, data, self.re.char_lists, self.utf)
    }

    /// `OP_CLASS` or `OP_NCLASS` without a repeat, which tests one
    /// character in the bitmap at `data` as the original does in its loop
    /// over the least count, pcre2_match.c `OP_CLASS`. The match goes on at
    /// `end`. The general test of a class costs a call per character.
    #[inline(always)]
    fn map_class_once(&mut self, st: &mut Stack<'_>, data: usize, end: usize) -> Flow {
        if st.fr().eptr() >= self.mb.end_subject {
            self.scheck_partial(st)?;
            return FAIL;
        }
        let fc = self.next_char(st);
        let found = match usize::try_from(fc) {
            Ok(c) if c < 256 => self
                .code
                .get(data..)
                .and_then(|map| U::byte_of(map, c / 8))
                .is_some_and(|byte| byte & (1 << (c & 7)) != 0),
            _ => st.fr().op() == OP_NCLASS,
        };
        if !found {
            return FAIL;
        }
        st.fm().set_ecode(end);
        Ok(())
    }

    /// The longest run of up to `count` characters of a class with a bitmap
    /// alone, `OP_CLASS` or `OP_NCLASS`, from the current position, as the
    /// loop of the original over its byte map. The bitmap at `data` is
    /// read once. `OP_NCLASS` matches every character above 255.
    fn map_class_max(&mut self, st: &mut Stack<'_>, data: usize, count: u32) -> Result<(), i32> {
        let units = self
            .code
            .get(data..data + U::CLASS_MAP_SIZE)
            .unwrap_or_default();
        let mut map = [0u8; 32];
        for (index, byte) in map.iter_mut().enumerate() {
            *byte = U::byte_of(units, index).unwrap_or(0);
        }
        let above = st.fr().op() == OP_NCLASS;
        let in_map = |c: u32| match usize::try_from(c) {
            Ok(c) if c < 256 => map[c / 8] & (1 << (c & 7)) != 0,
            _ => above,
        };

        let end = self.mb.end_subject;
        let mut eptr = st.fr().eptr();
        let mut left = count;
        if self.utf {
            while left > 0 && eptr < end {
                let (c, length) = get_char_len(self.subject, eptr, true);
                if !in_map(c) {
                    break;
                }
                eptr += length;
                left -= 1;
            }
        } else {
            let room = (end - eptr).min(usize::try_from(left).unwrap_or(usize::MAX));
            let units = &self.subject[eptr..eptr + room];
            let run = units
                .iter()
                .position(|unit| !in_map(unit.to_u32()))
                .unwrap_or(room);
            eptr += run;
            // `left` only tells whether the run stopped at the end.
            left -= u32::try_from(run).unwrap_or(left);
        }
        st.fm().set_eptr(eptr);
        if left > 0 && eptr >= end {
            self.scheck_partial(st)?;
        }
        Ok(())
    }

    /// The places where a minimizing and a maximizing repeat of the class
    /// of the current frame resume, with the numbers of the original.
    fn class_resumes(&self, st: &Stack<'_>) -> (u8, u8) {
        match st.fr().op() {
            OP_XCLASS => (RM100, RM101),
            OP_ECLASS => (RM102, RM103),
            _ if self.utf => (RM200, RM201),
            _ => (RM23, RM24),
        }
    }

    /// One character of the least count, or of a minimizing repeat. Gives
    /// the outcome of a failure.
    fn class_step(&mut self, st: &mut Stack<'_>) -> Flow {
        if st.fr().eptr() >= self.mb.end_subject {
            self.scheck_partial(st)?;
            return FAIL;
        }
        if !matches!(st.fr().op(), OP_CLASS | OP_NCLASS) {
            self.passed_in_repeat(class_units(st))?;
        }
        let fc = self.next_char(st);
        if !self.in_class(st, fc) {
            return FAIL;
        }
        Ok(())
    }

    /// `OP_CLASS`, `OP_NCLASS`, `OP_XCLASS` and `OP_ECLASS`, with the
    /// repeat that may follow.
    pub(super) fn class(&mut self, st: &mut Stack<'_>) -> Flow {
        let start = st.fr().ecode();
        let op = self.op(start);
        let (data, end) = match op {
            // The item has its length after the opcode.
            // A length that ends before the data, which only damaged code
            // has, would keep the match at this item.
            OP_XCLASS | OP_ECLASS => {
                let length = self.link(start + 1);
                if length <= U::LINK_SIZE {
                    return Err(Stop::Exit(crate::consts::PCRE2_ERROR_INTERNAL));
                }
                (start + 1 + U::LINK_SIZE, start + length)
            }
            _ => (start + 1, start + 1 + U::CLASS_MAP_SIZE),
        };
        let mut ecode = end;
        let repeat = self.op(ecode);
        if !(OP_CRSTAR..=OP_CRPOSRANGE).contains(&repeat) && matches!(op, OP_CLASS | OP_NCLASS) {
            return self.map_class_once(st, data, end);
        }
        let (min, max, reptype) = match repeat {
            OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
                let min = self.imm2(ecode + 1);
                let max = match self.imm2(ecode + 1 + U::IMM2_SIZE) {
                    0 => u32::MAX,
                    max => max,
                };
                ecode += 1 + 2 * U::IMM2_SIZE;
                (min, max, REP_TYP[usize::from(repeat - OP_CRSTAR)])
            }
            OP_CRSTAR..=OP_CRPOSQUERY => {
                ecode += 1;
                let kind = usize::from(repeat - OP_CRSTAR);
                (REP_MIN[kind], REP_MAX[kind], REP_TYP[kind])
            }
            _ => (1, 1, REPTYPE_MAX),
        };
        let mut frame = st.fm();
        frame.set_ecode(ecode);
        let mut repeat = frame.class_repeat();
        repeat.set_data(data);
        repeat.set_length(end.saturating_sub(data));
        repeat.set_min(min);
        repeat.set_max(max);

        let mapped = matches!(op, OP_CLASS | OP_NCLASS);
        if mapped {
            self.least_count(st, min, Self::class_step)?;
        } else {
            (0..min).try_for_each(|_| self.class_step(st))?;
        }
        if min == max {
            return Ok(());
        }
        let (min_resume, max_resume) = self.class_resumes(st);
        if reptype == REPTYPE_MIN {
            return self.class_min_try(st, min_resume);
        }

        let start = st.fr().eptr();
        st.fm().class_repeat().set_start_eptr(start);
        if mapped {
            self.map_class_max(st, data, max - min)?;
            self.passed(st.fr().eptr() - start);
        } else {
            for _ in min..max {
                let eptr = st.fr().eptr();
                if eptr >= self.mb.end_subject {
                    self.scheck_partial(st)?;
                    break;
                }
                self.passed_in_repeat(class_units(st))?;
                let (fc, length) = get_char_len(self.subject, eptr, self.utf);
                if !self.in_class(st, fc) {
                    break;
                }
                st.fm().add_eptr(length);
            }
        }
        if reptype == REPTYPE_POS {
            return Ok(());
        }
        // Unlike the repeats of a character, the last try takes a frame.
        self.class_back(st, max_resume)
    }

    /// The backing off of a maximizing class repeat. The try at the start
    /// position is the last one.
    fn class_back(&mut self, st: &mut Stack<'_>, rm: u8) -> Flow {
        if !self.peekable(st.fr().ecode()) {
            if self.is_lookahead(st.fr().ecode()) {
                return self.class_back_loop::<true>(st, rm);
            }
            return self.try_rest(st, rm);
        }
        self.class_back_loop::<false>(st, rm)
    }

    /// The backing off before a simple opcode or, with `AHEAD`, before a
    /// lookahead. A try that fails in the simple opcodes after the repeat
    /// is counted as a frame that is not made.
    #[inline(never)]
    fn class_back_loop<const AHEAD: bool>(&mut self, st: &mut Stack<'_>, rm: u8) -> Flow {
        let hot = self.hot_in(st);
        loop {
            if let Some(start) = self.rest_start::<AHEAD>(st, &hot)? {
                return self.rmatch_at(st, start, rm, 0);
            }
            // A try that fails at once backs off as its resume does.
            if !self.class_back_step(st) {
                return FAIL;
            }
        }
    }

    /// Moves a maximizing class repeat back by one character after a try
    /// that failed. False after the try at the start position, which was
    /// the last one.
    #[inline(always)]
    fn class_back_step(&self, st: &mut Stack<'_>) -> bool {
        let eptr = st.fr().eptr();
        let start = st.fr().class_repeat().start_eptr();
        if eptr <= start {
            return false;
        }
        let back = if self.utf {
            back_char_to(self.subject, eptr - 1, start)
        } else {
            eptr - 1
        };
        st.fm().set_eptr(back);
        true
    }

    /// `RM23`, `RM100`, `RM102` and `RM200`, after a try of a minimizing
    /// class repeat.
    pub(super) fn class_min_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        if !st.fm().class_repeat().count_up() {
            return FAIL;
        }
        self.class_step(st)?;
        self.class_min_try(st, self.class_resumes(st).0)
    }

    /// Tries the rest of the pattern after a minimizing class repeat.
    #[inline(never)]
    fn class_min_try(&mut self, st: &mut Stack<'_>, rm: u8) -> Flow {
        self.lazy_try(
            st,
            rm,
            #[inline(always)]
            |m, st| {
                if !st.fm().class_repeat().count_up() {
                    return FAIL;
                }
                m.class_step(st)
            },
        )
    }

    /// `RM24`, `RM101`, `RM103` and `RM201`, after a try of a maximizing
    /// class repeat. The try at the start position is the last one.
    pub(super) fn class_max_resume(&mut self, st: &mut Stack<'_>, rm: u8, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        if !self.class_back_step(st) {
            return FAIL;
        }
        self.class_back(st, rm)
    }
}
