//! Repeats of character types, such as `\d+` and `.*`. After the cases of
//! `match()` in pcre2_match.c from `OP_TYPEEXACT` to `OP_TYPEMINQUERY`.
//!
//! The original has separate code for UTF mode. Here one loop serves both
//! modes where they differ only in the reading of a character, and the
//! places where UTF mode behaves in its own way say so. The repeats of
//! Unicode properties and of `\X` are in `repeat_prop`.

use super::engine::*;
use super::hot::{has_ctype, type_bit};
use super::repeat_char::{REPTYPE_MIN, REPTYPE_POS};
use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char_to, get_char_len};
use crate::consts::*;
use crate::internal::*;
use crate::newline::NLTYPE_FIXED;
use crate::xclass::{is_hspace, is_vspace};

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Tells whether a character has a type that the tables or the lists of
    /// spaces define, from `OP_NOT_DIGIT` to `OP_VSPACE` without `OP_ANY`
    /// to `OP_ANYNL`. Another opcode gives nothing, and the original
    /// reports an internal error for it.
    #[inline(always)]
    fn has_type(&self, ctype: u8, fc: u32) -> Option<bool> {
        Some(match ctype {
            OP_NOT_DIGIT..=OP_WORDCHAR => has_ctype(ctype, self.ctype_bits(fc)),
            OP_NOT_HSPACE => !is_hspace(fc),
            OP_HSPACE => is_hspace(fc),
            OP_NOT_VSPACE => !is_vspace(fc),
            OP_VSPACE => is_vspace(fc),
            _ => return None,
        })
    }

    /// Tells whether a character after a newline sequence of `\R` may stand
    /// in it alone. CR may have an LF after it.
    fn is_anynl(&self, fc: u32) -> bool {
        match fc {
            0x0d | 0x0a => true,
            0x0b | 0x0c | 0x85 | 0x2028 | 0x2029 => {
                u32::from(self.mb.bsr_convention) != PCRE2_BSR_ANYCRLF
            }
            _ => false,
        }
    }

    /// The position after the character at a position, for `.` and for the
    /// types that do not look at the whole character. In UTF mode it is
    /// after the code units that continue the character, `ACROSSCHAR`.
    fn after_any(&self, eptr: usize) -> usize {
        if self.utf {
            self.across_char(eptr + 1)
        } else {
            eptr + 1
        }
    }

    /// The place where a minimizing type repeat resumes, with the number
    /// of the original for the mode.
    fn type_min_resume_point(&self) -> u8 {
        if self.utf {
            RM218
        } else {
            RM33
        }
    }

    /// The repeats of a character type, `OP_TYPESTAR` to `OP_TYPEPOSUPTO`.
    pub(super) fn type_repeat(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        let (min, max, reptype, ecode) = self.single_repeat(st, op, OP_TYPESTAR);
        let ctype = self.op(ecode);
        let mut frame = st.fm();
        frame.set_ecode(ecode + 1);
        frame.type_repeat().set_ctype(u32::from(ctype));
        if (OP_NOT_DIGIT..=OP_WORDCHAR).contains(&ctype) && !self.utf && reptype != REPTYPE_MIN {
            return self.table_type_run(st, ctype, (min as usize, max as usize), reptype);
        }
        let mut repeat = st.fm().type_repeat();
        repeat.set_min(min);
        repeat.set_max(max);
        match ctype {
            OP_PROP | OP_NOTPROP => return self.prop_repeat(st, reptype),
            OP_EXTUNI => return self.extuni_repeat(st, reptype),
            _ => {}
        }

        self.type_min_count(st, ctype, min)?;
        if min == max {
            return Ok(());
        }
        if reptype == REPTYPE_MIN {
            return self.type_min_try(st);
        }
        let start = st.fr().eptr();
        st.fm().type_repeat().set_start_eptr(start);
        self.type_max_scan(st, ctype, min, max)?;
        if reptype == REPTYPE_POS {
            return Ok(());
        }
        self.type_back(st)
    }

    /// A maximizing or possessive repeat of `\d`, `\s`, `\w` or one of
    /// their negations without UTF, pcre2_match.c `OP_TYPESTAR` and
    /// `REPEATTYPE`. The run of the type is found in one scan with the
    /// table of types read once, and the frame gets what the loops of the
    /// other types leave in it. After a failure of the least count the
    /// position is at the character that fails. A run that ends at the
    /// end of the subject before the greatest count is a partial match. A
    /// code unit above 255 has none of the types. The frame needs no
    /// counts, which only a minimizing repeat reads again.
    fn table_type_run(
        &mut self,
        st: &mut Stack<'_>,
        ctype: u8,
        (min, max): (usize, usize),
        reptype: u8,
    ) -> Flow {
        let end = self.mb.end_subject;
        let start = st.fr().eptr();
        let bit = type_bit(ctype);
        let negated = matches!(ctype, OP_NOT_DIGIT | OP_NOT_WHITESPACE | OP_NOT_WORDCHAR);
        let types = &self.re.tables[CTYPES_OFFSET..CTYPES_OFFSET + 256];
        let rest = self
            .subject
            .get(..end)
            .and_then(|usable| usable.get(start..))
            .unwrap_or_default();
        let room = rest.len().min(max);
        let run = rest[..room]
            .iter()
            .position(|unit| {
                let has = usize::try_from(unit.to_u32())
                    .ok()
                    .and_then(|c| types.get(c))
                    .is_some_and(|&t| t & bit != 0);
                has == negated
            })
            .unwrap_or(room);
        self.passed(run);
        let mut frame = st.fm();
        frame.set_eptr(start + run);
        // The run ends before the greatest count, so a run as long as the
        // rest of the subject ends at its end.
        let at_end = run < max && run == rest.len();
        if run < min {
            if at_end {
                self.scheck_partial(st)?;
            }
            return FAIL;
        }
        if min == max {
            return Ok(());
        }
        frame.type_repeat().set_start_eptr(start + min);
        if at_end {
            self.scheck_partial(st)?;
        }
        if reptype == REPTYPE_POS {
            return Ok(());
        }
        self.type_back(st)
    }

    /// Matches the least count of a type repeat. Gives the outcome of a
    /// failure. The position after a failure is where the original leaves
    /// it, which differs between the types and between the modes.
    fn type_min_count(&mut self, st: &mut Stack<'_>, ctype: u8, min: u32) -> Flow {
        let end = self.mb.end_subject;
        let utf = self.utf;

        // Code units are taken all at once. `\C` in UTF mode fails without
        // a check for a partial match, as in the original.
        if ctype == OP_ANYBYTE || (ctype == OP_ALLANY && !utf) {
            let eptr = st.fr().eptr();
            if min as usize > end.saturating_sub(eptr) {
                if utf {
                    self.part_end()?;
                    return FAIL;
                }
                self.scheck_partial(st)?;
                return FAIL;
            }
            st.fm().set_eptr(eptr + min as usize);
            return Ok(());
        }

        // The least count in UTF mode looks at the first code unit for the
        // types of the tables and gives a type to the ones below 128 only.
        let limit = if utf { 128 } else { 256 };
        self.least_count(st, min, |m, st| m.type_min_step(st, ctype, limit))
    }

    /// One character of the least count of a type repeat. A type of the
    /// tables takes only code units below `limit`.
    #[inline(always)]
    fn type_min_step(&mut self, st: &mut Stack<'_>, ctype: u8, limit: u32) -> Flow {
        let end = self.mb.end_subject;
        let utf = self.utf;
        let eptr = st.fr().eptr();
        if eptr >= end {
            self.scheck_partial(st)?;
            return FAIL;
        }
        let cc = self.subject[eptr].to_u32();
        let in_table = cc < limit && self.ctypes(cc) & type_bit(ctype) != 0;
        match ctype {
            // `OP_ALLANY` comes here in UTF mode only.
            OP_ANY | OP_ALLANY => {
                if ctype == OP_ANY {
                    if self.is_newline(eptr) {
                        return FAIL;
                    }
                    if let Err(rc) = self.partial_crlf(eptr) {
                        return Err(Stop::Exit(rc));
                    }
                }
                let after = self.after_any(eptr);
                st.fm().set_eptr(after);
            }
            OP_ANYNL => {
                let fc = self.next_char(st);
                if !self.is_anynl(fc) {
                    return FAIL;
                }
                let after = st.fr().eptr();
                if fc == 0x0d && after >= end {
                    self.part_end()?;
                }
                if fc == 0x0d && after < end && self.subject[after].to_u32() == 0x0a {
                    st.fm().set_eptr(after + 1);
                }
            }
            // The spaces look at the character after moving past it.
            OP_NOT_HSPACE..=OP_VSPACE => {
                let fc = self.next_char(st);
                if self.has_type(ctype, fc) != Some(true) {
                    return FAIL;
                }
            }
            // In UTF mode `\D` reads its character before the test, so
            // a digit leaves the position after it.
            OP_NOT_DIGIT => {
                if in_table {
                    if utf {
                        st.fm().set_eptr(eptr + 1);
                    }
                    return FAIL;
                }
                self.next_char(st);
            }
            OP_NOT_WHITESPACE | OP_NOT_WORDCHAR => {
                if in_table {
                    return FAIL;
                }
                let after = self.after_any(eptr);
                st.fm().set_eptr(after);
            }
            OP_DIGIT | OP_WHITESPACE | OP_WORDCHAR => {
                if !in_table {
                    return FAIL;
                }
                st.fm().set_eptr(eptr + 1);
            }
            _ => return Err(Stop::Exit(PCRE2_ERROR_INTERNAL)),
        }
        Ok(())
    }

    /// `RM33` and `RM218`, after a try of a minimizing type repeat. In UTF
    /// mode it reads a whole character for every type but `\C`.
    pub(super) fn type_min_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        if !self.type_min_next(st)? {
            return FAIL;
        }
        self.type_min_try(st)
    }

    /// Tries the rest of the pattern after a minimizing type repeat.
    #[inline(never)]
    fn type_min_try(&mut self, st: &mut Stack<'_>) -> Flow {
        self.lazy_try(
            st,
            self.type_min_resume_point(),
            #[inline(always)]
            |m, st| {
                if m.type_min_next(st)? {
                    Ok(())
                } else {
                    FAIL
                }
            },
        )
    }

    /// Takes one more character for a minimizing type repeat after a try
    /// of the rest that failed. False when the repeat can take no more.
    #[inline(always)]
    fn type_min_next(&mut self, st: &mut Stack<'_>) -> Result<bool, i32> {
        if !st.fm().type_repeat().count_up() {
            return Ok(false);
        }
        let eptr = st.fr().eptr();
        let end = self.mb.end_subject;
        if eptr >= end {
            self.scheck_partial(st)?;
            return Ok(false);
        }
        let ctype = st.fr().type_repeat().ctype() as u8;
        if ctype == OP_ANYBYTE {
            st.fm().set_eptr(eptr + 1);
            return Ok(true);
        }
        if ctype == OP_ANY && self.is_newline(eptr) {
            return Ok(false);
        }
        let fc = self.next_char(st);
        let after = st.fr().eptr();
        let ok = match ctype {
            OP_ANY => {
                // A CR at the end may start a CRLF.
                let nl = self.mb.newline;
                if self.mb.partial != 0
                    && after >= end
                    && nl.nltype == NLTYPE_FIXED
                    && nl.nllen == 2
                    && fc == u32::from(nl.nl[0])
                {
                    self.hit_end()?;
                }
                true
            }
            OP_ALLANY => true,
            OP_ANYNL => {
                if fc == 0x0d && after >= end {
                    self.part_end()?;
                }
                if fc == 0x0d && after < end && self.subject[after].to_u32() == 0x0a {
                    st.fm().set_eptr(after + 1);
                }
                self.is_anynl(fc)
            }
            _ => self.has_type(ctype, fc).ok_or(PCRE2_ERROR_INTERNAL)?,
        };
        Ok(ok)
    }

    /// Takes as many characters of a type as a maximizing repeat may, from
    /// the least count up to the greatest.
    fn type_max_scan(
        &mut self,
        st: &mut Stack<'_>,
        ctype: u8,
        min: u32,
        max: u32,
    ) -> Result<(), i32> {
        let end = self.mb.end_subject;
        let utf = self.utf;
        let count = max - min;

        let units = match ctype {
            // Code units are taken all at once.
            OP_ANYBYTE => Some(count as usize),
            OP_ALLANY if !utf => Some(count as usize),
            // An unlimited repeat in UTF mode takes the rest of the subject
            // without a look at its characters.
            OP_ALLANY if max == u32::MAX => Some(usize::MAX),
            _ => None,
        };
        if let Some(units) = units {
            let eptr = st.fr().eptr();
            if units > end.saturating_sub(eptr) {
                st.fm().set_eptr(end);
                self.scheck_partial(st)?;
            } else {
                st.fm().set_eptr(eptr + units);
            }
            return Ok(());
        }

        // `.` without UTF and without partial matching, in a loop of its
        // own. A newline stops it, and the full test of the newline then
        // notes its length, as in the loop below.
        if ctype == OP_ANY && !utf && self.mb.partial == 0 {
            let newline = self.mb.newline;
            let subject = &self.subject[..end];
            let start = st.fr().eptr();
            let mut eptr = start;
            let stop = end.min(eptr.saturating_add(count as usize));
            while eptr < stop && newline.at(subject, eptr, false).is_none() {
                eptr += 1;
            }
            if eptr < stop {
                self.is_newline(eptr);
            }
            st.fm().set_eptr(eptr);
            self.passed(eptr - start);
            return Ok(());
        }

        // The position lives in a local, and the frame gets it before each
        // test that reads it there and at the end.
        let start = st.fr().eptr();
        let mut eptr = start;
        for _ in 0..count {
            if eptr >= end {
                st.fm().set_eptr(eptr);
                self.scheck_partial(st)?;
                break;
            }
            match ctype {
                // `OP_ALLANY` comes here in UTF mode with a limit only.
                OP_ANY | OP_ALLANY => {
                    if ctype == OP_ANY {
                        if self.is_newline(eptr) {
                            break;
                        }
                        st.fm().set_eptr(eptr);
                        self.partial_crlf(eptr)?;
                    }
                    eptr = self.after_any(eptr);
                }
                OP_ANYNL => {
                    let (fc, length) = get_char_len(self.subject, eptr, utf);
                    if fc == 0x0d {
                        // A CR at the end is taken without a check for a
                        // partial match, as in the original.
                        let cr = eptr;
                        eptr += 1;
                        if cr + 1 >= end {
                            self.part_end()?;
                            break;
                        }
                        if self.subject[cr + 1].to_u32() == 0x0a {
                            eptr += 1;
                        }
                    } else {
                        if !self.is_anynl(fc) {
                            break;
                        }
                        eptr += length;
                    }
                }
                _ => {
                    let (fc, length) = get_char_len(self.subject, eptr, utf);
                    if !self.has_type(ctype, fc).ok_or(PCRE2_ERROR_INTERNAL)? {
                        break;
                    }
                    eptr += length;
                }
            }
        }
        st.fm().set_eptr(eptr);
        self.passed(eptr - start);
        Ok(())
    }

    /// The backing off of a maximizing repeat of a type or of a property.
    /// The last try goes on in this frame. After `\C` in UTF mode the start
    /// of the run may be inside a character, and a step back can go before
    /// it, which ends the run too.
    pub(super) fn type_back(&mut self, st: &mut Stack<'_>) -> Flow {
        if st.fr().eptr() <= st.fr().type_repeat().start_eptr() {
            return Ok(());
        }
        if !self.peekable(st.fr().ecode()) {
            if self.is_lookahead(st.fr().ecode()) {
                return self.type_back_loop::<true>(st);
            }
            return self.try_rest(st, self.type_rm(st));
        }
        self.type_back_loop::<false>(st)
    }

    /// The resume of a maximizing repeat of a character type, as the
    /// original numbers it: one for properties, one for the other types
    /// with UTF and one without.
    #[inline(always)]
    fn type_rm(&self, st: &Stack<'_>) -> u8 {
        match st.fr().type_repeat().ctype() as u8 {
            OP_PROP | OP_NOTPROP => RM221,
            _ if self.utf => RM220,
            _ => RM34,
        }
    }

    /// The backing off before a simple opcode or, with `AHEAD`, before a
    /// lookahead. A try that fails in the simple opcodes after the repeat
    /// is counted as a frame that is not made.
    #[inline(never)]
    fn type_back_loop<const AHEAD: bool>(&mut self, st: &mut Stack<'_>) -> Flow {
        let hot = self.hot_in(st);
        loop {
            if st.fr().eptr() <= st.fr().type_repeat().start_eptr() {
                return Ok(());
            }
            if let Some(start) = self.rest_start::<AHEAD>(st, &hot)? {
                return self.rmatch_at(st, start, self.type_rm(st), 0);
            }
            // A try that fails at once backs off as its resume does.
            self.type_back_off(st);
        }
    }

    /// Gives one character of a maximizing repeat back. `\\R` backs off
    /// over a CRLF as a whole, and `\\C` gives back one code unit.
    #[inline(always)]
    fn type_back_off(&mut self, st: &mut Stack<'_>) {
        let mut eptr = st.fr().eptr() - 1;
        let repeat = st.fr().type_repeat();
        let (ctype, start) = (repeat.ctype() as u8, repeat.start_eptr());
        if self.utf && ctype != OP_ANYBYTE {
            eptr = back_char_to(self.subject, eptr, start);
        }
        if ctype == OP_ANYNL
            && eptr > start
            && self.subject[eptr].to_u32() == 0x0a
            && self.subject[eptr - 1].to_u32() == 0x0d
        {
            eptr -= 1;
        }
        st.fm().set_eptr(eptr);
    }

    /// `RM34`, `RM220` and `RM221`, after a try of a maximizing repeat of a
    /// type or of a property. `\R` backs off over a CRLF as a whole.
    pub(super) fn type_max_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        self.type_back_off(st);
        self.type_back(st)
    }
}
