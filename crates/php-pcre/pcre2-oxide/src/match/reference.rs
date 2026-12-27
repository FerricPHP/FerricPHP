//! Back references, possibly repeated. After `match_ref()` and the cases
//! `OP_DNREF` to `OP_REFI` of `match()` in pcre2_match.c.

use super::engine::*;
use super::repeat_char::{REPTYPE_MIN, REPTYPE_POS, REP_MAX, REP_MIN, REP_TYP};
use crate::code_unit::get_char_inc;
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::internal::*;

/// The flags of a caseless reference, `REFI_FLAG_CASELESS_RESTRICT` and
/// `REFI_FLAG_TURKISH_CASING`.
const REFI_FLAG_CASELESS_RESTRICT: u8 = 0x1;
const REFI_FLAG_TURKISH_CASING: u8 = 0x2;

/// What a back reference finds at the subject position.
enum Reference {
    /// The reference matches this many code units.
    Match(usize),
    NoMatch,
    /// The subject ends inside the reference.
    Partial,
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Tells whether two characters are the same without case in UTF or
    /// UCP mode, with the sets of characters that have more than two cases.
    fn same_without_case(c: u32, d: u32, caseopts: u8) -> bool {
        let restrict = caseopts & REFI_FLAG_CASELESS_RESTRICT != 0;
        if !restrict && caseopts & REFI_FLAG_TURKISH_CASING != 0 && ucd_any_i(d) {
            return ucd_fold_i_turkish(c) == ucd_fold_i_turkish(d);
        }
        if c == d || c == ucd_othercase(d) {
            return true;
        }
        let set = &UCD_CASELESS_SETS[usize::from(ucd_caseset(d))..];
        // A restricted match ignores the sets that start with ASCII.
        if restrict && set[0] < 128 {
            return false;
        }
        for &member in set {
            if c < member {
                return false;
            }
            if c == member {
                return true;
            }
        }
        false
    }

    /// Matches the string of a capture group at the subject position,
    /// `match_ref()`. `offset` is the index of the group in the vector of
    /// offsets. An unset group matches nothing, or an empty string with
    /// `PCRE2_MATCH_UNSET_BACKREF`. Gives the code units that it compared
    /// as well. A failure after a few of them may give 0.
    fn match_ref(
        &self,
        st: &Stack<'_>,
        offset: usize,
        caseless: bool,
        caseopts: u8,
    ) -> (Reference, usize) {
        let ovector = st.offsets();
        if offset >= st.fr().offset_top() || ovector[offset].whole() == PCRE2_UNSET {
            let found = if self.mb.poptions & PCRE2_MATCH_UNSET_BACKREF != 0 {
                Reference::Match(0)
            } else {
                Reference::NoMatch
            };
            return (found, 0);
        }
        let start = st.fr().eptr();
        let mut eptr = start;
        let mut p = ovector[offset].whole();
        let end_ref = ovector[offset + 1].whole();
        let end = self.mb.end_subject;
        // In a scan of a substring `end` is the end of the substring. The
        // group can lie after it, up to the end of the subject.
        let group_end = self.subject.len();
        // After \C in UTF mode a group can end before it starts. A caseless
        // reference to it in UTF or UCP mode compares nothing, and any other
        // never matches.
        let inverted = end_ref < p;

        let failure = 'compare: {
            if caseless {
                if self.utf || self.mb.poptions & PCRE2_UCP != 0 {
                    // A character and its other case may have different
                    // lengths in UTF-8, so the length counts along the
                    // reference.
                    while p < end_ref {
                        if eptr >= end {
                            break 'compare Some(Reference::Partial);
                        }
                        let c = get_char_inc(self.subject, &mut eptr, self.utf);
                        let d = get_char_inc(self.subject, &mut p, self.utf);
                        if !Self::same_without_case(c, d, caseopts) {
                            break 'compare Some(Reference::NoMatch);
                        }
                    }
                } else {
                    while inverted || p < end_ref {
                        if eptr >= end {
                            break 'compare Some(Reference::Partial);
                        }
                        if p >= group_end {
                            break 'compare Some(Reference::NoMatch);
                        }
                        let (c, d) = (self.subject[p].to_u32(), self.subject[eptr].to_u32());
                        if self.lcc(c) != self.lcc(d) {
                            break 'compare Some(Reference::NoMatch);
                        }
                        p += 1;
                        eptr += 1;
                    }
                }
            } else if self.mb.partial != 0 {
                while inverted || p < end_ref {
                    if eptr >= end {
                        break 'compare Some(Reference::Partial);
                    }
                    if p >= group_end || self.subject[p] != self.subject[eptr] {
                        break 'compare Some(Reference::NoMatch);
                    }
                    p += 1;
                    eptr += 1;
                }
            } else {
                // The position can be past the end as in `OP_CHAR`.
                if inverted || end.wrapping_sub(eptr) < end_ref - p {
                    break 'compare Some(Reference::NoMatch);
                }
                let length = end_ref - p;
                let group = &self.subject[p..end_ref];
                let Some(text) = self.subject.get(eptr..eptr + length) else {
                    break 'compare Some(Reference::NoMatch);
                };
                if group != text {
                    if self.counts_pass(length) {
                        eptr += group.iter().zip(text).take_while(|(a, b)| a == b).count();
                    }
                    break 'compare Some(Reference::NoMatch);
                }
                eptr += length;
            }
            None
        };
        let compared = eptr - start;
        (failure.unwrap_or(Reference::Match(compared)), compared)
    }

    /// `match_ref()` for the reference of the current frame, which has its
    /// group, caseless flag and case options.
    fn frame_ref(&mut self, st: &Stack<'_>) -> Result<Reference, i32> {
        let frame = st.fr();
        let (caseless, caseopts) = (frame.byte1() != 0, frame.byte2());
        let offset = frame.ref_repeat().offset();
        let (found, compared) = self.match_ref(st, offset, caseless, caseopts);
        self.passed_in_repeat(compared)?;
        Ok(found)
    }

    /// One more match of the reference of the current frame. Gives the
    /// outcome of a failure, after the check for a partial match.
    fn ref_step(&mut self, st: &mut Stack<'_>) -> Flow {
        match self.frame_ref(st)? {
            Reference::Match(length) => {
                st.fm().add_eptr(length);
                Ok(())
            }
            found => {
                if matches!(found, Reference::Partial) {
                    let end = self.mb.end_subject;
                    st.fm().set_eptr(end);
                }
                self.check_partial(st)?;
                FAIL
            }
        }
    }

    /// `OP_REF`, `OP_REFI`, `OP_DNREF` and `OP_DNREFI`, with the repeat that
    /// may follow. A reference by a duplicated name uses the first of its
    /// groups that is set, or the last one.
    pub(super) fn reference(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        let mut ecode = st.fr().ecode();
        let caseless = op == OP_REFI || op == OP_DNREFI;
        let offset;
        let caseopts;
        if op == OP_DNREF || op == OP_DNREFI {
            caseopts = if caseless {
                self.op(ecode + 1 + 2 * U::IMM2_SIZE)
            } else {
                0
            };
            let first = self.imm2(ecode + 1) as usize;
            let count = self.imm2(ecode + 1 + U::IMM2_SIZE) as usize;
            ecode += 1 + 2 * U::IMM2_SIZE + usize::from(caseless);
            let mut found = 0;
            for number in NameTable::of(*self.re).numbers(first, count) {
                found = (2 * number as usize).wrapping_sub(2);
                if found < st.fr().offset_top() && st.offset(found) != PCRE2_UNSET {
                    break;
                }
            }
            offset = found;
        } else {
            caseopts = if caseless {
                self.op(ecode + 1 + U::IMM2_SIZE)
            } else {
                0
            };
            offset = (2 * self.imm2(ecode + 1) as usize).wrapping_sub(2);
            ecode += 1 + U::IMM2_SIZE + usize::from(caseless);
        }
        let mut frame = st.fm();
        frame.set_byte1(u8::from(caseless));
        frame.set_byte2(caseopts);
        frame.ref_repeat().set_offset(offset);

        let repeat = self.op(ecode);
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
            _ => {
                // A single reference.
                st.fm().set_ecode(ecode);
                self.ref_step(st)?;
                return Ok(());
            }
        };
        let mut frame = st.fm();
        frame.set_ecode(ecode);
        let mut repeat = frame.ref_repeat();
        repeat.set_min(min);
        repeat.set_max(max);

        // An empty group matches however many times. So does an unset one
        // that may be repeated zero times or that matches as empty.
        let ovector = st.offsets();
        if offset < st.fr().offset_top() && ovector[offset].whole() != PCRE2_UNSET {
            if ovector[offset].whole() == ovector[offset + 1].whole() {
                return Ok(());
            }
        } else if min == 0 || self.mb.poptions & PCRE2_MATCH_UNSET_BACKREF != 0 {
            return Ok(());
        }

        // Each step counts its own pass.
        (0..min).try_for_each(|_| self.ref_step(st))?;
        if min == max {
            return Ok(());
        }
        if reptype == REPTYPE_MIN {
            return self.try_rest(st, RM20);
        }

        // A maximizing repeat takes as many as it can. When a caseless
        // match had other lengths than the group, it counts again for each
        // try. The group is set here, or the least count failed above. The
        // length wraps for a group that ends before it starts, as in the
        // original.
        let ovector = st.offsets();
        let length = ovector[offset + 1]
            .whole()
            .wrapping_sub(ovector[offset].whole());
        let start = st.fr().eptr();
        let mut repeat = st.fm().ref_repeat();
        repeat.set_start(start);
        repeat.set_length(length);
        let mut samelengths = true;
        let mut count = min;
        while count < max {
            match self.frame_ref(st)? {
                Reference::Match(slength) => {
                    if slength != length {
                        samelengths = false;
                    }
                    if slength == 0 {
                        // Only a group that ends before it starts matches
                        // as empty here. It does so every time, so the
                        // original counts on to the greatest count.
                        count = max;
                        break;
                    }
                    st.fm().add_eptr(slength);
                }
                found => {
                    // The position stays for a soft partial match.
                    if matches!(found, Reference::Partial)
                        && self.mb.partial != 0
                        && self.mb.end_subject > self.mb.start_used_ptr
                    {
                        self.hit_end()?;
                    }
                    break;
                }
            }
            count += 1;
        }
        if reptype == REPTYPE_POS {
            return Ok(());
        }
        if samelengths {
            return self.try_rest(st, RM21);
        }
        st.fm().ref_repeat().set_max(count);
        self.try_rest(st, RM22)
    }

    /// `RM20`, after a try of a minimizing repeat of a reference.
    pub(super) fn ref_min_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        if !st.fm().ref_repeat().count_up() {
            return FAIL;
        }
        self.ref_step(st)?;
        self.try_rest(st, RM20)
    }

    /// `RM21`, after a try of a maximizing repeat whose matches all had the
    /// length of the group. The position goes back by one match.
    pub(super) fn ref_max_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        let repeat = st.fr().ref_repeat();
        let (start, length) = (repeat.start(), repeat.length());
        let eptr = st.fr().eptr();
        // A group that ends before it starts, with a wrapped length, matches
        // nothing or as empty, so the position is at the start then.
        if eptr == start {
            return FAIL;
        }
        st.fm().set_eptr(eptr.saturating_sub(length));
        self.try_rest(st, RM21)
    }

    /// `RM22`, after a try of a maximizing repeat whose matches had other
    /// lengths. The repeat is matched again with one match less.
    pub(super) fn ref_lengths_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        let repeat = st.fr().ref_repeat();
        let (start, min, max) = (repeat.start(), repeat.min(), repeat.max());
        if st.fr().eptr() == start {
            return FAIL;
        }
        let mut frame = st.fm();
        frame.set_eptr(start);
        frame.ref_repeat().set_max(max - 1);
        for _ in min..max - 1 {
            if let Reference::Match(slength) = self.frame_ref(st)? {
                st.fm().add_eptr(slength);
            }
        }
        self.try_rest(st, RM22)
    }
}
