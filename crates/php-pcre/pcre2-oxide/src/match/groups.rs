//! Groups and the end of the pattern. After the cases of `match()` in
//! pcre2_match.c for `OP_CLOSE`, `OP_END`, `OP_BRA` to `OP_SBRA`, `OP_ALT`
//! and the closings from `OP_KET` to `OP_KETRPOS`.

use super::engine::*;
use super::hot::{Simple, SIMPLE};
use super::work::UNITS_PER_GROUP;
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::internal::*;
use crate::r#match::PARTIAL_STREAM;
use crate::reader;

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// The frame that has the position and the open groups from before
    /// the innermost open group. `n` is the offset of the frame that
    /// started the group, from `last_group_offset`. It is the frame that
    /// made that frame, where the way back of that frame leads. The place
    /// of a group that runs in place has these fields itself and no way
    /// back, so the answer is the place.
    pub(super) fn group_start(&self, st: &Stack<'_>, n: usize) -> Result<usize, i32> {
        if n == PCRE2_UNSET {
            return Err(PCRE2_ERROR_INTERNAL);
        }
        n.checked_sub(st.frame(n).back_frame())
            .ok_or(PCRE2_ERROR_INTERNAL)
    }

    /// Walks the open groups from the innermost one, whose frame is at
    /// `offset`, the `last_group_offset` of a frame. Gives the frame before
    /// the start of the first group whose type passes the test, or `None`
    /// when no open group passes. Calls inside calls can leave thousands of
    /// groups open, so a long walk counts as work.
    pub(super) fn open_group(
        &mut self,
        st: &Stack<'_>,
        mut offset: usize,
        test: impl Fn(u32) -> bool,
    ) -> Result<Option<usize>, i32> {
        let mut walked = 0;
        let mut found = None;
        while offset != PCRE2_UNSET {
            let p = self.group_start(st, offset)?;
            if test(st.frame(offset).group_frame_type()) {
                found = Some(p);
                break;
            }
            offset = st.frame(p).last_group_offset();
            walked += UNITS_PER_GROUP;
        }
        self.passed(walked);
        Ok(found)
    }

    /// Sets a captured string of the current frame. Only damaged code has
    /// a group that the vector of offsets has no room for.
    fn capture(&mut self, st: &mut Stack<'_>, number: u32, start: usize) -> Result<(), i32> {
        let offset = (2 * number as usize).wrapping_sub(2);
        if offset.saturating_add(1) >= self.ovec_len {
            return Err(PCRE2_ERROR_INTERNAL);
        }
        let eptr = st.fr().eptr();
        if !st.set_offset_pair(offset, start, eptr) {
            return Err(PCRE2_ERROR_INTERNAL);
        }
        let mut frame = st.fm();
        frame.set_capture_last(number);
        if offset >= frame.offset_top() {
            frame.set_offset_top(offset + 2);
        }
        Ok(())
    }

    /// `OP_CLOSE` before an (*ACCEPT) closes a capture group that is open.
    /// Its start is in the frame before the one that started the group. In
    /// a call only the groups opened since its start are closed. The called
    /// group and the groups of the caller stay open.
    pub(super) fn close(&mut self, st: &mut Stack<'_>) -> Flow {
        let frame = st.fr();
        let number = self.imm2(frame.ecode() + 1);
        let kind = std::cell::Cell::new(0);
        let p = self
            .open_group(st, frame.last_group_offset(), |frame_type| {
                kind.set(frame_type);
                frame_type == GF_CAPTURE | number || frame_type & GF_IDMASK == GF_RECURSE
            })?
            .ok_or(PCRE2_ERROR_INTERNAL)?;
        if kind.get() == GF_CAPTURE | number {
            self.capture(st, number, st.frame(p).eptr())?;
        }
        st.fm().add_ecode(U::OP_LENGTHS[usize::from(OP_CLOSE)]);
        Ok(())
    }

    /// Whether a call was entered after the innermost open assertion.
    /// A running call always has a frame among the open groups.
    fn innermost_is_call(&mut self, st: &Stack<'_>, offset: usize) -> Result<bool, i32> {
        let kind = std::cell::Cell::new(0);
        self.open_group(st, offset, |frame_type| {
            kind.set(frame_type & GF_IDMASK);
            matches!(kind.get(), GF_ASSERT | GF_CONDASSERT | GF_RECURSE)
        })?
        .ok_or(PCRE2_ERROR_INTERNAL)?;
        Ok(kind.get() == GF_RECURSE)
    }

    /// `OP_ASSERT_ACCEPT`, an (*ACCEPT) inside an assertion. Its group may
    /// be called from outside the assertion. Then the call is the innermost
    /// of the two and the (*ACCEPT) ends only the call. Out of line, as
    /// `end` runs in every match.
    #[cold]
    #[inline(never)]
    fn assert_accept(&mut self, st: &mut Stack<'_>) -> Flow {
        let frame = st.fr();
        let eptr = frame.eptr();
        if frame.current_recurse() != RECURSE_UNSET
            && self.innermost_is_call(st, frame.last_group_offset())?
        {
            return self.accept_in_recursion(st);
        }
        if eptr > self.mb.last_used_ptr {
            self.mb.last_used_ptr = eptr;
        }
        self.assert_accept_frame = Some(st.f());
        Err(Stop::Return(MATCH_ACCEPT))
    }

    /// `OP_END`, `OP_ACCEPT` and `OP_ASSERT_ACCEPT`. At the end of the
    /// pattern the match is recorded and `match()` returns at once. It
    /// runs once in a match, so the loop of the engine calls it and stays
    /// free of its code.
    #[inline(never)]
    pub(super) fn end(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        let frame = st.fr();
        let (eptr, start_match) = (frame.eptr(), frame.start_match());
        if op == OP_ASSERT_ACCEPT {
            return self.assert_accept(st);
        }
        // (*ACCEPT) in a call goes on in the frame of the call.
        if op == OP_ACCEPT && frame.current_recurse() != RECURSE_UNSET {
            return self.accept_in_recursion(st);
        }

        // An empty match may be refused, everywhere or at the start.
        let moptions = self.mb.moptions;
        if eptr == start_match
            && (moptions & PCRE2_NOTEMPTY != 0
                || (moptions & PCRE2_NOTEMPTY_ATSTART != 0 && start_match == self.mb.start_offset))
        {
            return FAIL;
        }

        // A match that must end at the end of the subject backtracks at the
        // end of the pattern. After (*ACCEPT) it fails at this position.
        if eptr < self.mb.end_subject && (moptions | self.mb.poptions) & PCRE2_ENDANCHORED != 0 {
            if op == OP_END {
                return FAIL;
            }
            return Err(Stop::Exit(MATCH_NOMATCH));
        }
        if self.mb.partial == PARTIAL_STREAM
            && (moptions | self.mb.poptions) & PCRE2_ENDANCHORED != 0
        {
            self.hit_end()?;
        }

        // `\K` in a lookaround that a recursion reaches can move the start
        // after the end or before the start offset.
        if (start_match < self.mb.start_offset || start_match > eptr) && !self.mb.allowlookaroundbsk
        {
            return Err(Stop::Exit(PCRE2_ERROR_BAD_BACKSLASH_K));
        }

        let (offset_top, mark) = (frame.offset_top(), frame.mark());
        self.mb.end_match_ptr = eptr;
        self.mb.end_offset_top = offset_top;
        self.mb.mark = mark;
        if eptr > self.mb.last_used_ptr {
            self.mb.last_used_ptr = eptr;
        }
        // The offsets of the frame go after the pair of the whole match.
        // The pairs after the highest capture are unset, as far as both
        // vectors reach.
        let top_bracket = usize::from(self.re.top_bracket);
        let ovector = self.data.offsets();
        for (to, from) in ovector.iter().skip(2).zip(st.offsets()) {
            to.set(from.whole());
        }
        let count = 2 * (top_bracket + 1).min(ovector.len() / 2);
        if let [start, end, ..] = ovector {
            start.set(start_match);
            end.set(eptr);
        }
        for slot in ovector[..count].iter().skip(offset_top + 2) {
            slot.set(PCRE2_UNSET);
        }
        Err(Stop::Exit(MATCH_MATCH))
    }

    /// `OP_BRA`, a group without capture that cannot match an empty
    /// string. Without (*THEN) in the pattern its last branch needs no
    /// backtracking point, except at the top level, where assertions and
    /// atomic groups need something to go back to.
    pub(super) fn bra(&mut self, st: &mut Stack<'_>) -> Flow {
        if self.mb.hasthen || st.fr().rdepth() == 0 {
            return self.bra_frames(st);
        }
        // A group of one branch is the common one. Its branch goes on in
        // this frame without the call that the branches before the last
        // one take, pcre2_match.c `OP_BRA`.
        let current = st.fr().ecode();
        if self.op(current + self.link(current + 1)) != OP_ALT {
            st.fm().set_ecode(current + 1 + U::LINK_SIZE);
            return Ok(());
        }
        self.bra_branches(st)
    }

    /// `OP_BRA` with a backtracking point for each branch, `GROUPLOOP` of
    /// the original with a frame type of 0. A group of one branch runs in
    /// the current frame, as a capture group of one branch does. It is a
    /// function of its own so that `bra()` stays small.
    #[inline(never)]
    fn bra_frames(&mut self, st: &mut Stack<'_>) -> Flow {
        let ecode = st.fr().ecode();
        if self.op(ecode + self.link(ecode + 1)) != OP_ALT && self.open_in_place(st, 0)? {
            st.fm().set_ecode(ecode + 1 + U::LINK_SIZE);
            return Ok(());
        }
        self.group_loop(st, 0)
    }

    /// Tries the branches of `OP_BRA` before its last one. A branch that
    /// fails in the simple opcodes at its start is counted as a frame that
    /// is not made, and the next one is tried.
    fn bra_branches(&mut self, st: &mut Stack<'_>) -> Flow {
        let current = st.fr().ecode();
        let next = current + self.link(current + 1);
        if self.op(next) != OP_ALT {
            st.fm().set_ecode(current + 1 + U::LINK_SIZE);
            return Ok(());
        }
        let branch = current + 1 + U::LINK_SIZE;
        if !self.branch_worth_a_look(st, branch) {
            st.fm().set_ecode(next);
            return self.rmatch(st, branch, RM1, 0);
        }
        self.bra_alternatives(st)
    }

    #[inline(never)]
    fn bra_alternatives(&mut self, st: &mut Stack<'_>) -> Flow {
        let hot = self.hot_in(st);
        loop {
            let current = st.fr().ecode();
            let next = current + self.branch_link(current)?;
            if self.op(next) != OP_ALT {
                st.fm().set_ecode(current + 1 + U::LINK_SIZE);
                return Ok(());
            }
            st.fm().set_ecode(next);
            if let Some(start) = self.frame_start(st, &hot, current + 1 + U::LINK_SIZE)? {
                return self.rmatch_at(st, start, RM1, 0);
            }
        }
    }

    /// `RM1`, after a branch of `OP_BRA`.
    pub(super) fn bra_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        self.bra_branches(st)
    }

    /// `GROUPLOOP` of the original. Each branch runs in a frame of its own,
    /// which starts the group with a frame type.
    pub(super) fn group_loop(&mut self, st: &mut Stack<'_>, frame_type: u32) -> Flow {
        let ecode = st.fr().ecode();
        self.group_loop_from(st, frame_type, ecode + self.op_length(ecode))
    }

    /// `group_loop()` for a caller that knows where the first branch
    /// starts.
    #[inline(always)]
    fn group_loop_from(&mut self, st: &mut Stack<'_>, frame_type: u32, branch: usize) -> Flow {
        st.fm().op_bra().set_frame_type(frame_type);
        if !SIMPLE[usize::from(self.op(branch))] {
            return self.rmatch(st, branch, RM2, frame_type);
        }
        self.group_first_branch(st, branch)
    }

    /// `OP_CBRA` and `OP_SCBRA`. A group of one branch that is not being
    /// called runs in the current frame. Any other has a frame for each
    /// branch, pcre2_match.c `OP_CBRA` and `GROUPLOOP`.
    #[inline(always)]
    pub(super) fn capture_group(&mut self, st: &mut Stack<'_>) -> Flow {
        let ecode = st.fr().ecode();
        // The link to the end of the first branch and the number of the
        // group are read with one test of their place in the code.
        let Some(operands) = self
            .code
            .get(ecode + 1..ecode + 1 + U::LINK_SIZE + U::IMM2_SIZE)
        else {
            return Err(Stop::Exit(PCRE2_ERROR_INTERNAL));
        };
        let link = reader::link(operands, 0);
        let number = reader::imm2(operands, U::LINK_SIZE);
        // The first branch starts after the operands.
        let branch = ecode + 1 + U::LINK_SIZE + U::IMM2_SIZE;
        if self.op(ecode + link) != OP_ALT
            && st.fr().current_recurse() != number
            && self.open_in_place(st, GF_CAPTURE | number)?
        {
            st.fm().set_ecode(branch);
            return Ok(());
        }
        self.group_loop_from(st, GF_CAPTURE | number, branch)
    }

    /// Opens a group of one branch in the current frame. `frame_type` is
    /// the one of a capture group, or 0 for `OP_BRA` and for the whole
    /// pattern in the first frame. The original makes a frame for the
    /// branch, and the frame that opened the group only passes on what the
    /// branch returns, pcre2_match.c `GROUPLOOP` and `RM2`. Here the
    /// current frame goes on as the frame of the branch. The words where
    /// the original has that frame stay free of frames, so that the frames
    /// after them have the offsets of the original and the buffer grows as
    /// it does there. They are the place of the group. It has the position
    /// at the start of the group, from which the frame that opened it
    /// returns in the original. For a capture group it also has what the
    /// closing of the group reads in the original from the frame of the
    /// branch and from the frame before it: the kind of the group and the
    /// open groups around it. The branch counts as a frame that is made,
    /// `NEW_FRAME` of the original. False when the buffer has no room for
    /// the place. The frame of the branch is made then, which gets the
    /// room as the original does.
    #[inline(always)]
    fn open_in_place(&mut self, st: &mut Stack<'_>, frame_type: u32) -> Result<bool, i32> {
        let frame = st.fr();
        let extra = frame.extra() as usize;
        let taken = extra + self.frame_words;
        let n = st.f() + taken;
        let Ok(new_extra) = u32::try_from(taken) else {
            return Ok(false);
        };
        if n >= self.frames_ready || !self.can_count() {
            return Ok(false);
        }
        let rdepth = frame.rdepth() + 1;
        let (eptr, outer) = (frame.eptr(), frame.last_group_offset());
        self.count_frame(rdepth)?;
        let Some(mut place) = st.place_mut(extra) else {
            return Err(PCRE2_ERROR_INTERNAL);
        };
        // The frame that opened the group returns from this position in
        // the original, so it counts as looked at when this frame returns.
        place.set_eptr(eptr);
        // The first place of a frame notes from which place on the starts
        // of the groups count when the frame returns.
        if extra == 0 {
            place.set_start_match(0);
        }
        // Only a group with a frame type is among the open groups, which
        // its closing reads.
        if frame_type != 0 {
            place.set_group_frame_type(frame_type);
            // A place has no way back, which tells it from a frame.
            place.set_back_frame(0);
            place.set_last_group_offset(outer);
        }
        let mut frame = st.fm();
        frame.set_rdepth(rdepth);
        frame.set_extra(new_extra);
        if frame_type != 0 {
            frame.set_last_group_offset(n);
        }
        Ok(true)
    }

    /// After the closing of an atomic group or of an assertion the frame
    /// returns over the frames since the start of that group, pcre2_match.c
    /// `OP_ONCE` in `OP_KET`. In the original the frames of the groups
    /// that this frame ran in place so far are among them, so their starts
    /// no longer count when the frame returns.
    #[inline(always)]
    fn drop_places(&mut self, st: &mut Stack<'_>) {
        let extra = st.fr().extra() as usize;
        if extra != 0 {
            if let Some(mut first) = st.place_mut(0) {
                first.set_start_match(extra);
            }
        }
    }

    /// Looks at the branch of a group at `branch`, as `group_branches()`
    /// does, with the opcodes on a character of one code unit alone. When
    /// they pass up to an opcode that a look does not know, the frame of
    /// the branch starts there. When one of them fails, the branch is
    /// counted as a frame that is not made. Anything else is left to the
    /// loop over the branches, which is a function of its own, so that
    /// this one stays small.
    #[inline(never)]
    fn group_first_branch(&mut self, st: &mut Stack<'_>, branch: usize) -> Flow {
        let hot = self.hot();
        let subject = self.usable();
        let (mut ecode, mut eptr) = (branch, st.fr().eptr());
        loop {
            let op = reader::op(hot.code, ecode);
            match hot.simple_unit(op, ecode, eptr, subject) {
                Simple::Pass(next, after) => (ecode, eptr) = (next, after),
                Simple::Fail(position) if self.virtual_frame(st, position)? => {
                    if !self.next_branch(st)? {
                        return FAIL;
                    }
                    return self.group_branches(st);
                }
                Simple::Other if !self.peekable(ecode) => {
                    let frame_type = st.fr().op_bra().frame_type();
                    return self.rmatch_at(st, (ecode, eptr), RM2, frame_type);
                }
                // The loop over the branches looks where that can pay.
                _ if ecode == branch && !self.branch_worth_a_look(st, branch) => {
                    let frame_type = st.fr().op_bra().frame_type();
                    return self.rmatch(st, branch, RM2, frame_type);
                }
                _ => return self.group_branches(st),
            }
        }
    }

    /// Moves the code position from a branch of a group that failed to
    /// the next one, as the resume after no match does. False when it was
    /// the last branch.
    #[inline(always)]
    fn next_branch(&mut self, st: &mut Stack<'_>) -> Result<bool, i32> {
        let ecode = st.fr().ecode();
        let next = ecode + self.branch_link(ecode)?;
        st.fm().set_ecode(next);
        Ok(self.op(next) == OP_ALT)
    }

    /// Tries the branch after the opening of a group or after `OP_ALT` at
    /// the code position, and the branches after it for as long as each
    /// fails in the simple opcodes at its start. Such a branch is counted
    /// as a frame that is not made.
    #[inline(never)]
    fn group_branches(&mut self, st: &mut Stack<'_>) -> Flow {
        let hot = self.hot_in(st);
        loop {
            let ecode = st.fr().ecode();
            let branch = ecode + self.op_length(ecode);
            if let Some(start) = self.frame_start(st, &hot, branch)? {
                return self.rmatch_at(st, start, RM2, st.fr().op_bra().frame_type());
            }
            if !self.next_branch(st)? {
                return FAIL;
            }
        }
    }

    /// `RM2`, after a branch of a group loop. (*THEN) in the branch moves
    /// to the next branch, unless it came from a group inside.
    pub(super) fn group_loop_resume(&mut self, st: &mut Stack<'_>, mut rrc: i32) -> Flow {
        let ecode = st.fr().ecode();
        let next = ecode + self.link(ecode + 1);
        if rrc == MATCH_THEN
            && self.mb.verb_ecode_ptr < next
            && (self.op(ecode) == OP_ALT || self.op(next) == OP_ALT)
        {
            rrc = MATCH_NOMATCH;
        }
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        st.fm().set_ecode(next);
        if self.op(next) != OP_ALT {
            return FAIL;
        }
        let branch = next + U::OP_LENGTHS[usize::from(OP_ALT)];
        if !self.branch_worth_a_look(st, branch) {
            return self.rmatch(st, branch, RM2, st.fr().op_bra().frame_type());
        }
        self.group_branches(st)
    }

    /// The link from the start of a branch to the next one, in a loop over
    /// the branches. A link of zero, which only damaged code has, would
    /// never end the loop.
    fn branch_link(&self, ecode: usize) -> Result<usize, i32> {
        match self.link(ecode + 1) {
            0 => Err(PCRE2_ERROR_INTERNAL),
            link => Ok(link),
        }
    }

    /// The closing of the group whose first branch starts at `ecode`.
    /// Damaged code goes to its end.
    pub(super) fn group_end(&self, ecode: usize) -> usize {
        reader::group_end(self.code, ecode).unwrap_or(self.code.len())
    }

    /// The position after the closing of the group that starts at `ecode`.
    pub(super) fn after_group(&self, ecode: usize) -> usize {
        self.group_end(ecode) + 1 + U::LINK_SIZE
    }

    /// `OP_BRAZERO` before a group that may match zero times. The group is
    /// tried first.
    pub(super) fn brazero(&mut self, st: &mut Stack<'_>) -> Flow {
        st.fm().add_ecode(1);
        let ecode = st.fr().ecode();
        self.rmatch(st, ecode, RM9, 0)
    }

    /// `RM9`. Without a match through the group, the match goes on after
    /// it.
    pub(super) fn brazero_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        let after = self.after_group(st.fr().ecode());
        st.fm().set_ecode(after);
        Ok(())
    }

    /// `OP_BRAMINZERO`, the lazy form. The rest of the pattern after the
    /// group is tried first. The loop of the engine calls it and stays
    /// free of its code.
    #[inline(never)]
    pub(super) fn braminzero(&mut self, st: &mut Stack<'_>) -> Flow {
        st.fm().add_ecode(1);
        self.rmatch(st, self.after_group(st.fr().ecode()), RM10, 0)
    }

    /// `RM10`. Without a match of the rest, the match goes through the
    /// group.
    pub(super) fn braminzero_resume(&mut self, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        Ok(())
    }

    /// `OP_SKIPZERO` skips a group that is repeated zero times.
    pub(super) fn skipzero(&mut self, st: &mut Stack<'_>) -> Flow {
        let after = self.after_group(st.fr().ecode() + 1);
        st.fm().set_ecode(after);
        Ok(())
    }

    /// The possessive groups with an unlimited repeat, from `OP_BRAPOS` to
    /// `OP_SCBRAPOS`, and `OP_BRAPOSZERO` before them. Each repetition
    /// passes its end back with `MATCH_KETRPOS`, so the repeats run one
    /// after another in this frame without backtracking into them.
    pub(super) fn brapos(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        let zero_allowed = op == OP_BRAPOSZERO;
        if zero_allowed {
            st.fm().add_ecode(1);
        }
        let ecode = st.fr().ecode();
        let frame_type = match self.op(ecode) {
            OP_CBRAPOS | OP_SCBRAPOS => GF_CAPTURE | self.imm2(ecode + 1 + U::LINK_SIZE),
            _ => GF_NOCAPTURE,
        };
        let mut frame = st.fm();
        frame.set_byte2(u8::from(zero_allowed));
        frame.set_byte1(0);
        let mut state = frame.op_brapos();
        state.set_frame_type(frame_type);
        state.set_start_group(ecode);
        self.brapos_branch(st)
    }

    /// Tries the branch of a possessive group at the code position.
    fn brapos_branch(&mut self, st: &mut Stack<'_>) -> Flow {
        let frame = st.fm();
        let (eptr, ecode) = (frame.eptr(), frame.ecode());
        let mut state = frame.op_brapos();
        state.set_start_eptr(eptr);
        let group = state.frame_type();
        self.rmatch(st, ecode + self.op_length(ecode), RM8, group)
    }

    /// `RM8`, after a branch of a possessive group. A repetition that
    /// matched starts the group again, unless it was empty.
    pub(super) fn brapos_resume(&mut self, st: &mut Stack<'_>, mut rrc: i32) -> Flow {
        if rrc == MATCH_KETRPOS {
            st.fm().set_byte1(1);
            let frame = st.fr();
            let (eptr, ecode) = (frame.eptr(), frame.ecode());
            let state = frame.op_brapos();
            let (start_eptr, start_group) = (state.start_eptr(), state.start_group());
            if eptr == start_eptr {
                // An empty repetition ends the repeat at the closing.
                let end = self.group_end(ecode);
                st.fm().set_ecode(end);
                return self.brapos_end(st);
            }
            st.fm().set_ecode(start_group);
            return self.brapos_branch(st);
        }

        let ecode = st.fr().ecode();
        let next = ecode + self.link(ecode + 1);
        if rrc == MATCH_THEN
            && self.mb.verb_ecode_ptr < next
            && (self.op(ecode) == OP_ALT || self.op(next) == OP_ALT)
        {
            rrc = MATCH_NOMATCH;
        }
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        st.fm().set_ecode(next);
        if self.op(next) != OP_ALT {
            return self.brapos_end(st);
        }
        self.brapos_branch(st)
    }

    /// The end of a possessive repeat, at its closing. It succeeds when the
    /// group matched once or may match zero times.
    fn brapos_end(&mut self, st: &mut Stack<'_>) -> Flow {
        let mut frame = st.fm();
        if frame.byte1() != 0 || frame.byte2() != 0 {
            frame.add_ecode(1 + U::LINK_SIZE);
            return Ok(());
        }
        FAIL
    }

    /// `OP_ALT` ends a branch. The match goes on at the closing of the
    /// group.
    pub(super) fn alt(&mut self, st: &mut Stack<'_>) -> Flow {
        let mut ecode = st.fr().ecode();
        self.branch_end = Some(ecode);
        // A link of zero, which only damaged code has, would never end.
        ecode = self.group_end(ecode);
        st.fm().set_ecode(ecode);
        Ok(())
    }

    /// The closings `OP_KET`, `OP_KETRMIN`, `OP_KETRMAX` and `OP_KETRPOS`.
    /// The common ones are here: `OP_BRA`, which notes no start, and a
    /// capture group that runs in place, whose place has the position and
    /// the open groups from before the group. The others go to
    /// `ket_frames()`, so that this function stays small.
    pub(super) fn ket(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        let ecode = st.fr().ecode();
        let eptr = st.fr().eptr();
        let bracode = ecode
            .checked_sub(self.link(ecode + 1))
            .ok_or(PCRE2_ERROR_INTERNAL)?;
        let bra = self.op(bracode);
        if op == OP_KETRPOS {
            return self.ket_frames(st, op, bracode);
        }
        // A repeated group that matched an empty string does not repeat,
        // which only a group that notes its start can tell.
        let mut empty = false;
        match bra {
            // The whole pattern that is called as group 0 ends its call at
            // the closing before `OP_END`.
            OP_BRA if st.fr().current_recurse() != 0 => {}
            OP_CBRA | OP_SCBRA => {
                let n = st.fr().last_group_offset();
                if n == PCRE2_UNSET {
                    return Err(Stop::Exit(PCRE2_ERROR_INTERNAL));
                }
                let group = st.frame(n);
                let number = self.imm2(bracode + 1 + U::LINK_SIZE);
                // A place has no way back. A group that is being called
                // has a frame.
                if group.back_frame() != 0 || st.fr().current_recurse() == number {
                    return self.ket_frames(st, op, bracode);
                }
                let (outer, before) = (group.last_group_offset(), group.eptr());
                st.fm().set_last_group_offset(outer);
                self.capture(st, number, before)?;
                empty = eptr == before;
            }
            _ => return self.ket_frames(st, op, bracode),
        }
        self.branch_end = None;
        if op == OP_KET || empty {
            st.fm().set_ecode(ecode + 1 + U::LINK_SIZE);
            return Ok(());
        }
        if op == OP_KETRMIN {
            return self.rmatch(st, ecode + 1 + U::LINK_SIZE, RM6, 0);
        }
        self.rmatch(st, bracode, RM7, 0)
    }

    /// The closings in full, pcre2_match.c `OP_KET` to `OP_KETRPOS`.
    /// Groups other than `OP_BRA` and `OP_COND` have a frame that started
    /// them, and the frame before it has the position at their start. A
    /// capture group that runs in place has its place for both.
    #[inline(never)]
    fn ket_frames(&mut self, st: &mut Stack<'_>, op: u8, bracode: usize) -> Flow {
        let ecode = st.fr().ecode();
        let eptr = st.fr().eptr();
        let bra = self.op(bracode);

        // The start of the branch that ends here tells a lookbehind of
        // varying length, which only the closing of a lookbehind asks for.
        let branch_end = self.branch_end.take().unwrap_or(ecode);
        let variable_lookbehind = |m: &Self| -> Result<bool, i32> {
            let mut branch_start = bracode;
            loop {
                let next = branch_start + m.link(branch_start + 1);
                if next == branch_end {
                    break;
                }
                if next <= branch_start || next > branch_end {
                    return Err(PCRE2_ERROR_INTERNAL);
                }
                branch_start = next;
            }
            Ok(m.op(branch_start + 1 + U::LINK_SIZE) == OP_VREVERSE)
        };

        // The frame before the frame that started the group. A group that
        // runs in place has none.
        let mut p = None;
        // The position in the subject at the start of the group, for a
        // group that notes its start.
        let mut before = 0;
        let has_start = bra != OP_BRA && bra != OP_COND;
        if has_start {
            let n = st.fr().last_group_offset();
            if n == PCRE2_UNSET {
                return Err(Stop::Exit(PCRE2_ERROR_INTERNAL));
            }
            // The way back of the frame that started the group leads to
            // the frame before it, which has the position and the open
            // groups from before the group. A place has them itself.
            let group = st.frame(n);
            let (kind, back) = (group.group_frame_type(), group.back_frame());
            let (outer, position) = if back == 0 {
                (group.last_group_offset(), group.eptr())
            } else {
                let start = n.checked_sub(back).ok_or(PCRE2_ERROR_INTERNAL)?;
                let previous = st.frame(start);
                p = Some(start);
                (previous.last_group_offset(), previous.eptr())
            };
            before = position;
            st.fm().set_last_group_offset(outer);

            // An assertion that is a condition returns a match at once,
            // with its captures and mark copied back. A variable
            // lookbehind must end at the current position.
            if kind == GF_CONDASSERT {
                let start = p.ok_or(PCRE2_ERROR_INTERNAL)?;
                if (bra == OP_ASSERTBACK || bra == OP_ASSERTBACK_NOT)
                    && variable_lookbehind(self)?
                    && eptr != before
                {
                    return FAIL;
                }
                let offset_top = st.fr().offset_top();
                st.give_offsets_back(start, offset_top);
                let (mark, capture_last) = (st.fr().mark(), st.fr().capture_last());
                let mut previous = st.frame_mut(start);
                previous.set_offset_top(offset_top);
                previous.set_capture_last(capture_last);
                previous.set_mark(mark);
                let back = st.f() - start;
                st.fm().set_back_frame(back);
                self.drop_places(st);
                return Err(Stop::Return(MATCH_MATCH));
            }
        }

        match bra {
            // The whole pattern is called as group 0, but it stands in
            // `OP_BRA`, which has no frame of its own. Its call ends at the
            // closing before `OP_END`.
            OP_BRA => {
                if st.fr().current_recurse() == 0 && self.op(ecode + 1 + U::LINK_SIZE) == OP_END {
                    let start = self.group_start(st, st.fr().last_group_offset())?;
                    let outer = st.frame(start).last_group_offset();
                    st.fm().set_last_group_offset(outer);
                    self.recursion_end(st, start);
                    return Ok(());
                }
            }
            OP_ASSERT_NA | OP_ASSERTBACK_NA | OP_ASSERT | OP_ASSERTBACK | OP_ONCE => {
                let start = p.ok_or(PCRE2_ERROR_INTERNAL)?;
                if (bra == OP_ASSERTBACK_NA || bra == OP_ASSERTBACK)
                    && variable_lookbehind(self)?
                    && eptr != before
                {
                    return FAIL;
                }
                // An assertion puts the position back to its start.
                if bra != OP_ONCE {
                    if eptr > self.mb.last_used_ptr {
                        self.mb.last_used_ptr = eptr;
                    }
                    st.fm().set_eptr(before);
                }
                // An atomic group drops the backtracking points inside and
                // the branches after this one.
                if bra != OP_ASSERT_NA && bra != OP_ASSERTBACK_NA {
                    let back = st.f() - start;
                    st.fm().set_back_frame(back);
                    self.drop_places(st);
                    loop {
                        let pecode = st.frame(start).ecode();
                        let y = self.branch_link(pecode)?;
                        if self.op(pecode + y) != OP_ALT {
                            break;
                        }
                        st.frame_mut(start).set_ecode(pecode + y);
                    }
                }
            }
            // A negative assertion that matches fails at its level.
            OP_ASSERT_NOT | OP_ASSERTBACK_NOT => {
                p.ok_or(PCRE2_ERROR_INTERNAL)?;
                if bra == OP_ASSERTBACK_NOT && variable_lookbehind(self)? && eptr != before {
                    return FAIL;
                }
                return Err(Stop::Return(MATCH_MATCH));
            }
            // A scan of a substring that matches goes on after it with the
            // whole subject. Backtracking into it works on the substring
            // again.
            OP_ASSERT_SCS => {
                let outside = st.frame(p.ok_or(PCRE2_ERROR_INTERNAL)?).op_assert_scs();
                let end_subject = outside.saved_end_subject();
                let true_end_subject = end_subject + outside.true_end_extra();
                let saved_eptr = outside.saved_eptr();
                let inside = self.mb.end_subject;
                let mut frame = st.fm();
                frame.set_eptr(saved_eptr);
                frame.op_assert_scs().set_saved_end_subject(inside);
                self.mb.set_end(end_subject, true_end_subject);
                return self.rmatch(st, ecode + 1 + U::LINK_SIZE, RM39, 0);
            }
            OP_SCRIPT_RUN => {
                p.ok_or(PCRE2_ERROR_INTERNAL)?;
                self.passed(eptr.saturating_sub(before));
                // After \C in UTF mode a repeat can back off to before its
                // start. The original checks nothing then.
                if !script_run(self.subject, before, eptr, self.utf) {
                    return FAIL;
                }
            }
            OP_CBRA | OP_CBRAPOS | OP_SCBRA | OP_SCBRAPOS => {
                let number = self.imm2(bracode + 1 + U::LINK_SIZE);
                // A called group does not capture. A call has a frame.
                if st.fr().current_recurse() == number {
                    let start = p.ok_or(PCRE2_ERROR_INTERNAL)?;
                    self.recursion_end(st, start);
                    return Ok(());
                }
                self.capture(st, number, before)?;
            }
            _ => {}
        }

        // A possessive repeat passes each repetition back to the level of
        // the group, with the state of this frame.
        if op == OP_KETRPOS {
            let start = p.ok_or(PCRE2_ERROR_INTERNAL)?;
            st.copy_tail_back(start);
            return Err(Stop::Return(MATCH_KETRPOS));
        }

        // A repeated group that matched an empty string does not repeat,
        // which breaks endless loops.
        let empty = has_start && eptr == before;
        if op != OP_KET && !empty {
            if op == OP_KETRMIN {
                return self.rmatch(st, ecode + 1 + U::LINK_SIZE, RM6, 0);
            }
            return self.rmatch(st, bracode, RM7, 0);
        }
        st.fm().set_ecode(ecode + 1 + U::LINK_SIZE);
        Ok(())
    }

    /// `RM6` and `RM7`, after the rest of the pattern or another repetition
    /// of a repeated group.
    pub(super) fn ket_resume(&mut self, st: &mut Stack<'_>, rm: u8, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        let ecode = st.fr().ecode();
        let next = if rm == RM6 {
            // A lazy repeat tries the group once more.
            ecode - self.link(ecode + 1)
        } else {
            ecode + 1 + U::LINK_SIZE
        };
        st.fm().set_ecode(next);
        Ok(())
    }
}
