//! Calls of groups and of the whole pattern. After `recurse_update_offsets()`
//! and the case of `match()` in pcre2_match.c for `OP_RECURSE`, with the
//! ways out of a call at (*ACCEPT) and at the closing of the called group.
//!
//! A call runs the branches of its group in frames of the kind
//! `GF_RECURSE`. The frame before the first of them stays at `OP_RECURSE`
//! and keeps the captures from before the call, which the end of the call
//! puts back.

use super::engine::*;
use super::work::UNITS_PER_WORK;
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::internal::*;

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// `OP_RECURSE`. The called group is found by its offset in the code,
    /// which works for groups with the same number. The whole pattern has
    /// the number zero.
    pub(super) fn recursion(&mut self, st: &mut Stack<'_>) -> Flow {
        let frame = st.fr();
        let bracode = self.link(frame.ecode() + 1);
        let number = if bracode == 0 {
            0
        } else {
            self.imm2(bracode + 1 + U::LINK_SIZE)
        };

        // A call of the group that is already running, at the same position
        // and with no further character looked at, would never end. Some of
        // these loops are caught when the pattern is compiled. Without the
        // check the limits of the match stop them.
        if frame.current_recurse() != RECURSE_UNSET {
            let call = self.open_group(st, frame.last_group_offset(), |kind| {
                kind == GF_RECURSE | number
            })?;
            if let Some(p) = call {
                if frame.eptr() == st.frame(p).eptr()
                    && self.mb.last_used_ptr == st.frame(p).recurse_last_used()
                    && self.mb.moptions & PCRE2_DISABLE_RECURSELOOP_CHECK == 0
                {
                    return Err(Stop::Exit(PCRE2_ERROR_RECURSELOOP));
                }
            }
        }

        let last_used = self.mb.last_used_ptr;
        let mut current = st.fm();
        current.set_recurse_last_used(last_used);
        let mut state = current.op_recurse();
        state.set_start_branch(bracode);
        state.set_frame_type(GF_RECURSE | number);
        self.rmatch(
            st,
            bracode + self.op_length(bracode),
            RM11,
            GF_RECURSE | number,
        )
    }

    /// `RM11`, after a branch of a called group. A backtracking verb does
    /// not act beyond the call in which it stands, where it fails the whole
    /// call. A verb from after the end of the call is passed back.
    pub(super) fn recursion_resume(&mut self, st: &mut Stack<'_>, mut rrc: i32) -> Flow {
        let state = st.fr().op_recurse();
        let (start_branch, frame_type) = (state.start_branch(), state.frame_type());
        let next = start_branch + self.link(start_branch + 1);

        if (MATCH_COMMIT..=MATCH_THEN).contains(&rrc)
            && self.mb.verb_current_recurse == frame_type ^ GF_RECURSE
        {
            if rrc == MATCH_THEN
                && self.mb.verb_ecode_ptr < next
                && (self.op(start_branch) == OP_ALT || self.op(next) == OP_ALT)
            {
                rrc = MATCH_NOMATCH;
            } else {
                return FAIL;
            }
        }

        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        st.fm().op_recurse().set_start_branch(next);
        if self.op(next) != OP_ALT {
            return FAIL;
        }
        self.rmatch(
            st,
            next + U::OP_LENGTHS[usize::from(OP_ALT)],
            RM11,
            frame_type,
        )
    }

    /// `OP_ACCEPT` in a call ends the innermost call. The match goes on
    /// after `OP_RECURSE` in the frame of the call, with the position, the
    /// mark and the start of the match, which `\K` may have moved, from
    /// this frame. This is the one place where the frame changes without a
    /// return, so the loop of the engine jumps to the frame of the call.
    /// It is a function of its own so that the end of a match, which calls
    /// it, stays short.
    #[inline(never)]
    pub(super) fn accept_in_recursion(&mut self, st: &mut Stack<'_>) -> Flow {
        let frame = st.fr();
        let (eptr, mark, start_match) = (frame.eptr(), frame.mark(), frame.start_match());
        let p = self
            .open_group(st, frame.last_group_offset(), |kind| {
                kind & GF_IDMASK == GF_RECURSE
            })?
            .ok_or(PCRE2_ERROR_INTERNAL)?;
        let mut previous = st.frame_mut(p);
        previous.set_eptr(eptr);
        previous.set_mark(mark);
        previous.set_start_match(start_match);
        let after = previous.ecode() + 1 + U::LINK_SIZE;
        previous.set_ecode(after);
        if self.op(after) == OP_CREF {
            // The captures are put together in this frame, as at the end of
            // a call, and go to the frame of the call with the code position
            // after the list.
            st.fm().set_ecode(after);
            self.recurse_update_offsets(st, p);
            let (ecode, offset_top) = (st.fr().ecode(), st.fr().offset_top());
            st.give_offsets(p, 0..offset_top.min(self.ovec_len));
            let mut previous = st.frame_mut(p);
            previous.set_ecode(ecode);
            previous.set_offset_top(offset_top);
        }
        self.jump_to = p;
        Err(Stop::Jump)
    }

    /// The end of a call at the closing of its group, `OP_KET` of the
    /// original. `p` is the frame at `OP_RECURSE`. The match goes on after
    /// the call in the current frame with the captures from before the
    /// call. Groups that the call lists keep what the call captured.
    pub(super) fn recursion_end(&mut self, st: &mut Stack<'_>, p: usize) {
        // The match goes on in the same frame, which can end thousands of
        // calls around it one after another.
        self.passed(UNITS_PER_WORK);
        let previous = st.frame(p);
        let after = previous.ecode() + 1 + U::LINK_SIZE;
        let previous_top = previous.offset_top();
        let (capture_last, current_recurse) = (previous.capture_last(), previous.current_recurse());
        st.fm().set_ecode(after);
        if self.op(after) == OP_CREF {
            self.recurse_update_offsets(st, p);
        } else {
            let offset_top = st.fr().offset_top();
            self.take_offsets(st, p, 0, offset_top);
            st.fm().set_offset_top(previous_top);
        }
        let mut frame = st.fm();
        frame.set_capture_last(capture_last);
        frame.set_current_recurse(current_recurse);
    }

    /// Copies `count` offsets from `at` on from the vector of the frame `p`
    /// into the vector of the current frame, as far as the vectors reach.
    fn take_offsets(&mut self, st: &mut Stack<'_>, p: usize, at: usize, count: usize) {
        let end = (at + count).min(self.ovec_len);
        if at < end {
            st.take_offsets(p, at..end);
        }
    }

    /// Puts the captures from before a call back, except for the groups in
    /// the list after `OP_RECURSE`, and moves the code position after the
    /// list. `recurse_update_offsets()` of the original. The list is a row
    /// of `OP_CREF` with group numbers that go up. Offsets count from 2
    /// here as in the original, where the pair of the whole match comes
    /// first, so the vector of a frame starts at offset 2.
    fn recurse_update_offsets(&mut self, st: &mut Stack<'_>, p: usize) {
        let offset_top = st.fr().offset_top() + 2;
        let mut ecode = st.fr().ecode();
        let mut offset = 2;
        // The top of the caller goes up to the highest group in the list
        // that the call set. A group in the list may be unset while a
        // higher one is set, and the called group itself never is.
        let mut new_top = st.frame(p).offset_top();

        loop {
            let group = 2 * self.imm2(ecode + 1) as usize;
            ecode += 1 + U::IMM2_SIZE;

            // A group after the highest capture of the call is not set, and
            // neither are the groups after it in the list.
            if group >= offset_top || group < offset {
                while self.op(ecode) == OP_CREF {
                    ecode += 1 + U::IMM2_SIZE;
                }
                break;
            }
            let set = st
                .offsets()
                .get(group - 2)
                .is_some_and(|w| w.whole() != PCRE2_UNSET);
            if set && group > new_top {
                new_top = group;
            }
            self.take_offsets(st, p, offset - 2, group - offset);
            offset = group + 2;
            if self.op(ecode) != OP_CREF {
                break;
            }
        }

        self.take_offsets(st, p, offset - 2, offset_top.saturating_sub(offset));
        let mut frame = st.fm();
        frame.set_ecode(ecode);
        frame.set_offset_top(new_top);
    }
}
