//! The run of a pattern, or of a group of it, from one position of the
//! subject, `internal_dfa_match()` of pcre2_dfa_match.c.
//!
//! The function of the original calls itself for assertions, atomic
//! groups, possessive groups and calls of groups. The port keeps the calls
//! that wait in a list of frames, whose memory `space` describes.
//!
//! The states live in the workspace as in the original: two integers of
//! bookkeeping, then two lists of states of three integers each. That
//! keeps the size checks and the restart after a partial match the same.

use super::frame::{Flow, Frame, Offsets, Res, Store};
use super::space::{area, with_child_offsets, Caller, Calls, Need, Run, Space, Waiting};
use super::{MatchBlock, DFA_NOMATCH, INTS_PER_STATEBLOCK};
use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char, get_char_len};
use crate::consts::*;
use crate::internal::*;
use crate::memory::{Chain, Memory};
use crate::newline::NLTYPE_FIXED;
use crate::reader;

/// The offset of the character that an opcode has after it, to compare
/// with the one of the subject, or 0. `coptable` of the original.
fn coptable<U: CodeUnit>(op: u8) -> usize {
    match op {
        OP_CHAR..=OP_NOTI => 1,
        OP_STAR..=OP_TYPEPOSUPTO => {
            let kind = (op - OP_STAR) % (OP_STARI - OP_STAR);
            if matches!(kind + OP_STAR, OP_UPTO | OP_MINUPTO | OP_EXACT | OP_POSUPTO) {
                1 + U::IMM2_SIZE
            } else {
                1
            }
        }
        _ => 0,
    }
}

/// Tells whether an opcode looks at a character of the subject, so that
/// the end of the subject may have cut a match short. `poptable` of the
/// original.
fn poptable(op: u8) -> bool {
    matches!(
        op,
        OP_NOT_WORD_BOUNDARY..=OP_EXTUNI
            | OP_CHAR..=OP_ECLASS
            | OP_NOT_UCP_WORD_BOUNDARY
            | OP_UCP_WORD_BOUNDARY
    )
}

impl<U: CodeUnit> MatchBlock<'_, U> {
    /// A code unit of the pattern. A place after its end, which only a
    /// damaged workspace of a restart can lead to, reads as `OP_END`.
    pub(super) fn op(&self, pos: usize) -> u8 {
        reader::op(self.code, pos)
    }

    /// A link in the code, `GET`.
    pub(super) fn link(&self, pos: usize) -> usize {
        reader::link(self.code, pos)
    }

    /// A number of `IMM2_SIZE` code units in the code, `GET2`.
    pub(super) fn imm2(&self, pos: usize) -> i32 {
        reader::imm2(self.code, pos) as i32
    }

    /// The place that the link of a bracket or of an alternative leads
    /// to. A link of zero, which valid code never has, is an error, so
    /// that no loop over the branches can hang.
    pub(super) fn next_branch(&self, pos: usize) -> Res<usize> {
        match self.link(pos + 1) {
            0 => Err(PCRE2_ERROR_INTERNAL),
            link => Ok(pos + link),
        }
    }

    /// The place of the closing bracket of a group, after its last branch.
    pub(super) fn end_of_group(&self, pos: usize) -> Res<usize> {
        reader::group_end(self.code, pos).ok_or(PCRE2_ERROR_INTERNAL)
    }

    /// The length of a newline at a position, `IS_NEWLINE`.
    pub(super) fn is_newline(&self, ptr: usize) -> Option<usize> {
        let text = &self.subject[..self.end_subject];
        self.newline.at(text, ptr, self.utf)
    }

    /// Tells whether the subject ends with the first code unit of a
    /// newline of two, at the current character.
    pub(super) fn newline_cut(&self, f: &Frame) -> bool {
        f.ptr + 1 >= self.end_subject
            && self.newline.nltype == NLTYPE_FIXED
            && self.newline.nllen == 2
            && f.c == u32::from(self.newline.nl[0])
    }

    /// Runs the calls of `internal_dfa_match()` that `run` has, the
    /// outermost one from a position of the subject and the nested ones in
    /// the loop of this function, until the outermost one ends. A nested
    /// call that needs an array of the list of calls that wait, or the
    /// first block of workspace for nested calls, stops the loop, and the
    /// caller goes on with it when it has them.
    pub(super) fn run_calls<M: Memory>(
        &mut self,
        run: &mut Run,
        caller: &mut Caller<'_>,
        space: &mut Space<'_, M>,
    ) -> Calls {
        loop {
            // A nested call that waits for room starts.
            if let Some(child) = run.child {
                if space.frames.needs_array() {
                    return Calls::Need(Need::Frames);
                }
                if matches!(child.store, Store::Nested { block: 0, .. }) && space.base.is_none() {
                    return Calls::Need(Need::Base);
                }
                run.child = None;
                let parent = std::mem::replace(&mut run.f, child);
                if space.frames.push(parent).is_err() {
                    // Without memory for the list the nested call fails
                    // at once.
                    let child = std::mem::replace(&mut run.f, parent);
                    run.result = Some((PCRE2_ERROR_NOMEMORY, child.store, child.offsetcount));
                }
                continue;
            }

            let f = &mut run.f;
            let (store, offsetcount) = (f.store, f.offsetcount);
            let flow = match run.result.take() {
                None => {
                    let (ws, mut ov) = area::<M>(
                        &mut space.base,
                        &mut space.blocks,
                        store,
                        offsetcount,
                        caller,
                    );
                    self.scan(f, ws, &mut ov, &space.frames)
                }
                Some((rc, child, child_count)) => {
                    let own = (store, offsetcount);
                    let flow = with_child_offsets::<M, _>(
                        &mut space.base,
                        &mut space.blocks,
                        own,
                        (child, child_count),
                        caller,
                        |ws, offsets| self.after_call(f, ws, offsets, rc),
                    );
                    match flow {
                        Ok(Flow::Next) => {
                            f.step();
                            continue;
                        }
                        other => other.map(|_| None),
                    }
                }
            };

            // A block that a nested call asked for comes before anything
            // else that the call does.
            let flow = match self.new_block.take() {
                Some(bytes) if !space.blocks.push(bytes) => {
                    self.call = None;
                    Err(PCRE2_ERROR_NOMEMORY)
                }
                _ => flow,
            };

            match flow {
                // A nested call starts when it has room.
                Ok(None) => match self.call.take() {
                    Some(child) => run.child = Some(child),
                    None => return Calls::Ended(PCRE2_ERROR_INTERNAL),
                },
                // This call ends. Its result goes to the call that waits
                // for it, or it is the result of the outermost one.
                Ok(Some(rc)) | Err(rc) => {
                    let Some(parent) = space.frames.pop() else {
                        return Calls::Ended(rc);
                    };
                    let ended = std::mem::replace(&mut run.f, parent);
                    run.result = Some((rc, ended.store, ended.offsetcount));
                }
            }
        }
    }

    /// Runs a call up to its end, which gives its result, or up to a
    /// nested call, which gives nothing. It goes on where it stopped.
    fn scan<M: Memory>(
        &mut self,
        f: &mut Frame,
        ws: &mut [i32],
        ov: &mut Offsets,
        waiting: &Waiting<'_, M>,
    ) -> Res<Option<i32>> {
        if !f.started {
            self.enter(f, ws)?;
            f.started = true;
        }
        loop {
            if f.between {
                self.next_character(f, ws);
                f.between = false;
            }
            while f.i < f.active_count {
                // A state is compared with the ones before it.
                self.count_work(1 + f.i / 32)?;
                if let Flow::Call = self.state(f, ws, ov, waiting)? {
                    return Ok(None);
                }
                f.step();
            }

            // The states of this character are done. Without states for
            // the next one, all the matches are found. A partial match
            // needs a state that could go on but for the end of the
            // subject.
            if f.new_count == 0 {
                let hard = self.moptions & PCRE2_PARTIAL_HARD != 0;
                let soft = self.moptions & PCRE2_PARTIAL_SOFT != 0;
                if f.could_continue
                    && (hard || (soft && f.match_count < 0))
                    && (f.partial_newline
                        || (f.ptr >= self.end_subject
                            && (f.ptr > self.start_used_ptr || self.allowemptypartial)))
                {
                    f.match_count = PCRE2_ERROR_PARTIAL;
                }
                break;
            }
            f.ptr += f.clen;
            f.between = true;
        }

        // With PCRE2_ENDANCHORED the longest match must end at the end of
        // the subject. The scan may have gone past the end of the match.
        if f.match_count >= 0 && self.end_anchored(f) && ov.get(1) != self.end_subject {
            f.match_count = DFA_NOMATCH;
        }
        Ok(Some(f.match_count))
    }

    /// Tells whether PCRE2_ENDANCHORED applies to a call. It is an option
    /// of the whole pattern and leaves the nested calls alone.
    fn end_anchored(&self, f: &Frame) -> bool {
        f.rlevel == 1 && (self.moptions | self.poptions) & PCRE2_ENDANCHORED != 0
    }

    /// Tells whether the options allow the match of a call that ends here,
    /// at the closing bracket of its group. They apply to the whole pattern
    /// only. The shortest match is the only one, so it must be at the end
    /// of the subject for PCRE2_ENDANCHORED. Without PCRE2_DFA_SHORTEST the
    /// longest match is tested when they are all there.
    fn match_is_allowed(&self, f: &Frame) -> bool {
        if f.rlevel != 1 {
            return true;
        }
        let notempty = self.moptions & PCRE2_NOTEMPTY != 0
            || (self.moptions & PCRE2_NOTEMPTY_ATSTART != 0
                && f.current_subject <= self.start_offset);
        let shortest = self.moptions & PCRE2_DFA_SHORTEST != 0;
        !(notempty && f.ptr <= f.current_subject
            || shortest && self.end_anchored(f) && f.ptr < self.end_subject)
    }

    /// The start of a call: the limits and the first states, one for each
    /// branch of the group.
    fn enter(&mut self, f: &mut Frame, ws: &mut [i32]) -> Res<()> {
        let count = self.match_call_count;
        self.match_call_count = count.wrapping_add(1);
        if count >= self.match_limit {
            return Err(PCRE2_ERROR_MATCHLIMIT);
        }
        if f.rlevel > self.match_limit_depth {
            return Err(PCRE2_ERROR_DEPTHLIMIT);
        }
        f.rlevel += 1;

        let start = f.this_start_code;
        let op = self.op(start);
        if op == OP_ASSERTBACK || op == OP_ASSERTBACK_NOT {
            // A lookbehind moves back by the length of its longest branch,
            // or as far as it can, and each branch waits for the
            // characters that it does not need to pass. In UTF mode it
            // stays in the part of the subject that is valid.
            let mut max_back = 0;
            let mut end_code = start;
            loop {
                max_back = max_back.max(self.imm2(end_code + 2 + U::LINK_SIZE) as usize);
                end_code = self.next_branch(end_code)?;
                if self.op(end_code) != OP_ALT {
                    break;
                }
            }

            let gone_back;
            if self.utf {
                let mut count = 0;
                while count < max_back && f.current_subject > self.check_subject {
                    f.current_subject -= 1;
                    f.current_subject = back_char(self.subject, f.current_subject);
                    count += 1;
                }
                gone_back = count;
                self.count_pass(gone_back)?;
            } else {
                gone_back = f.current_subject.min(max_back);
                f.current_subject -= gone_back;
            }
            self.start_used_ptr = self.start_used_ptr.min(f.current_subject);

            // A branch starts with OP_REVERSE, unless its length is zero.
            let mut end_code = start;
            loop {
                let reverse = self.op(end_code + 1 + U::LINK_SIZE) == OP_REVERSE;
                let (revlen, back) = if reverse {
                    (
                        1 + U::IMM2_SIZE,
                        self.imm2(end_code + 2 + U::LINK_SIZE) as usize,
                    )
                } else {
                    (0, 0)
                };
                if back <= gone_back {
                    let bstate = (end_code + 1 + U::LINK_SIZE + revlen) as i32;
                    f.add_new_data(ws, -bstate, 0, (gone_back - back) as i32)?;
                }
                end_code = self.next_branch(end_code)?;
                if self.op(end_code) != OP_ALT {
                    break;
                }
            }
            f.end_code = end_code;
        } else if f.rlevel == 1 && self.moptions & PCRE2_DFA_RESTART != 0 {
            // A restart goes on from the states that the last match left
            // as the active ones. They become the new ones.
            f.end_code = self.end_of_group(start)?;
            // The count may be greater than the room of a list, up to
            // the end of the workspace, which `dfa_match()` has checked.
            let count = usize::try_from(ws[1]).unwrap_or(0);
            f.new_count = count;
            if ws[0] == 0 {
                let from = f.active_states;
                ws.copy_within(from..from + count * INTS_PER_STATEBLOCK, f.new_states);
            }
        } else {
            let capture = matches!(op, OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS);
            let mut length = 1 + U::LINK_SIZE + if capture { U::IMM2_SIZE } else { 0 };
            let mut end_code = start;
            loop {
                f.add_new(ws, (end_code + length) as i32, 0)?;
                end_code = self.next_branch(end_code)?;
                length = 1 + U::LINK_SIZE;
                if self.op(end_code) != OP_ALT {
                    break;
                }
            }
            f.end_code = end_code;
        }

        // The bit that tells which list is the current one.
        ws[0] = 0;
        f.ptr = f.current_subject;
        Ok(())
    }

    /// Makes the new states the active ones for the next character of the
    /// subject and loads the character.
    fn next_character(&mut self, f: &mut Frame, ws: &mut [i32]) {
        f.partial_newline = false;
        f.could_continue = f.reset_could_continue;
        f.reset_could_continue = false;
        self.last_used_ptr = self.last_used_ptr.max(f.ptr);

        std::mem::swap(&mut f.active_states, &mut f.new_states);
        f.active_count = f.new_count;
        f.new_count = 0;
        f.i = 0;

        // The restart reads these two.
        ws[0] ^= 1;
        ws[1] = f.active_count as i32;

        if f.ptr < self.end_subject {
            (f.c, f.clen) = get_char_len(&self.subject[..self.end_subject], f.ptr, self.utf);
        } else {
            f.clen = 0;
            f.c = NOTACHAR;
        }
    }

    /// Acts on the state that the scan is at. It can add states for the
    /// current character, as at a parenthesis, or for the next one.
    fn state<M: Memory>(
        &mut self,
        f: &mut Frame,
        ws: &mut [i32],
        ov: &mut Offsets,
        waiting: &Waiting<'_, M>,
    ) -> Res<Flow> {
        let current = f.active(ws, f.i);
        let mut state_offset = current.offset;

        // A negative offset holds the state back until the characters in
        // its data have passed.
        if state_offset < 0 {
            if current.data > 0 {
                // At the end of the subject no character passes, and the
                // state just waits out its count. A valid state has at
                // most one character to wait for there, which `$` sets
                // for a newline that the end cuts. A greater count is
                // from a damaged workspace of a restart and is cut down,
                // so that the wait ends.
                let mut wait = current.data - 1;
                if f.clen == 0 {
                    wait = wait.min(1);
                }
                f.add_new_data(ws, state_offset, current.count, wait)?;
                if f.could_continue {
                    f.reset_could_continue = true;
                }
                return Ok(Flow::Next);
            }
            state_offset = state_offset.checked_neg().unwrap_or(i32::MAX);
            ws[f.active_states + f.i * INTS_PER_STATEBLOCK] = state_offset;
        }

        // A state that is there already with the same count is skipped.
        // This also ends loops over an empty string.
        for j in 0..f.i {
            let other = f.active(ws, j);
            if other.offset == state_offset && other.count == current.count {
                return Ok(Flow::Next);
            }
        }

        // Only the workspace of a restart that the caller has damaged
        // can have a state outside of the code.
        let code = state_offset as usize;
        if code >= self.code.len() {
            return Err(PCRE2_ERROR_DFA_BADRESTART);
        }
        let op = self.op(code);
        let (clen, ptr) = (f.clen, f.ptr);
        let end_subject = self.end_subject;

        if clen == 0 && poptable(op) {
            f.could_continue = true;
        }

        // The character or the type after the opcode, when it has one.
        let cop = coptable::<U>(op);
        let (d, dlen) = if cop == 0 {
            (NOTACHAR, 0)
        } else if self.utf && code + cop < self.code.len() {
            let (d, dlen) = get_char_len(self.code, code + cop, true);
            (d, dlen as i32)
        } else {
            (reader::unit(self.code, code + cop), 1)
        };

        match op {
            // A closing bracket. Inside the pattern the next opcode goes
            // on, and a repeat adds the start of the group. At the end of
            // the pattern there is a match, unless the options forbid
            // it. The matches so far move up, so that the
            // longest one is first.
            OP_KET | OP_KETRMIN | OP_KETRMAX | OP_KETRPOS => {
                if code != f.end_code {
                    f.add_active(ws, state_offset + 1 + U::LINK_SIZE as i32, 0)?;
                    if op != OP_KET {
                        f.add_active(ws, state_offset - self.link(code + 1) as i32, 0)?;
                    }
                } else if self.match_is_allowed(f) {
                    if f.match_count < 0 {
                        f.match_count = i32::from(f.offsetcount >= 2);
                    } else if f.match_count > 0 {
                        f.match_count += 1;
                        if f.match_count as usize * 2 > f.offsetcount {
                            f.match_count = 0;
                        }
                    }
                    let filled = if f.match_count == 0 {
                        f.offsetcount
                    } else {
                        f.match_count as usize * 2
                    };
                    if filled > 2 {
                        ov.shift(filled - 2);
                    }
                    if f.offsetcount >= 2 {
                        ov.set(0, f.current_subject);
                        ov.set(1, ptr);
                    }
                    if f.rlevel == 1 && self.moptions & PCRE2_DFA_SHORTEST != 0 {
                        return Err(f.match_count);
                    }
                }
            }

            // These opcodes add to the states of the current character
            // without a look at it.
            OP_ALT => {
                let end = self.end_of_group(code)?;
                f.add_active(ws, end as i32, 0)?;
            }

            OP_BRA | OP_SBRA | OP_CBRA | OP_SCBRA => {
                let capture = op == OP_CBRA || op == OP_SCBRA;
                let mut length = 1 + U::LINK_SIZE + if capture { U::IMM2_SIZE } else { 0 };
                let mut branch = code;
                loop {
                    f.add_active(ws, (branch + length) as i32, 0)?;
                    branch = self.next_branch(branch)?;
                    length = 1 + U::LINK_SIZE;
                    if self.op(branch) != OP_ALT {
                        break;
                    }
                }
            }

            OP_BRAZERO | OP_BRAMINZERO | OP_SKIPZERO => {
                if op != OP_SKIPZERO {
                    f.add_active(ws, state_offset + 1, 0)?;
                }
                let end = self.end_of_group(code + 1)?;
                f.add_active(ws, (end + 1 + U::LINK_SIZE) as i32, 0)?;
            }

            OP_CIRC => {
                if ptr == 0 && self.moptions & PCRE2_NOTBOL == 0 {
                    f.add_active(ws, state_offset + 1, 0)?;
                }
            }

            OP_CIRCM => {
                if (ptr == 0 && self.moptions & PCRE2_NOTBOL == 0)
                    || ((ptr != end_subject || self.poptions & PCRE2_ALT_CIRCUMFLEX != 0)
                        && self
                            .newline
                            .before(self.subject, ptr, self.check_subject, self.utf)
                            .is_some())
                {
                    f.add_active(ws, state_offset + 1, 0)?;
                }
            }

            OP_EOD => {
                if ptr >= end_subject {
                    if self.moptions & PCRE2_PARTIAL_HARD != 0 {
                        return Err(PCRE2_ERROR_PARTIAL);
                    }
                    f.add_active(ws, state_offset + 1, 0)?;
                }
            }

            OP_SOD => {
                if ptr == 0 {
                    f.add_active(ws, state_offset + 1, 0)?;
                }
            }

            OP_SOM => {
                if ptr == f.start_offset {
                    f.add_active(ws, state_offset + 1, 0)?;
                }
            }

            OP_EODN => {
                let last_newline = || {
                    self.is_newline(ptr)
                        .is_some_and(|nllen| ptr + nllen == end_subject)
                };
                if clen == 0 || last_newline() {
                    if self.moptions & PCRE2_PARTIAL_HARD != 0 {
                        return Err(PCRE2_ERROR_PARTIAL);
                    }
                    f.add_active(ws, state_offset + 1, 0)?;
                }
            }

            OP_DOLL | OP_DOLLM => {
                let newline = self.is_newline(ptr);
                if self.moptions & PCRE2_NOTEOL == 0 {
                    let at_newline = self.poptions & PCRE2_DOLLAR_ENDONLY == 0
                        && newline
                            .is_some_and(|nllen| op == OP_DOLLM || ptr + nllen == end_subject);
                    if clen == 0 && self.moptions & PCRE2_PARTIAL_HARD != 0 {
                        f.could_continue = true;
                    } else if clen == 0 || at_newline {
                        f.add_active(ws, state_offset + 1, 0)?;
                    } else if self.moptions & (PCRE2_PARTIAL_HARD | PCRE2_PARTIAL_SOFT) != 0
                        && self.newline_cut(f)
                    {
                        if self.moptions & PCRE2_PARTIAL_HARD != 0 {
                            f.reset_could_continue = true;
                            f.add_new_data(ws, -(state_offset + 1), 0, 1)?;
                        } else {
                            f.could_continue = true;
                            f.partial_newline = true;
                        }
                    }
                } else if op == OP_DOLLM && newline.is_some() {
                    f.add_active(ws, state_offset + 1, 0)?;
                }
            }

            // The opcodes that test one character of the subject.
            OP_NOT_WORD_BOUNDARY..=OP_EXTUNI
            | OP_CHAR..=OP_NOTI
            | OP_NOT_UCP_WORD_BOUNDARY
            | OP_UCP_WORD_BOUNDARY => self.single(f, ws, op, code, d, dlen)?,

            OP_STAR..=OP_NOTPOSUPTOI => {
                self.char_repeat(f, ws, op, code, d, dlen, current.count)?;
            }

            OP_TYPESTAR..=OP_TYPEPOSUPTO => {
                self.type_repeat(f, ws, op, code, d, current.count)?;
            }

            OP_CLASS | OP_NCLASS | OP_XCLASS | OP_ECLASS => {
                self.class(f, ws, op, code, current.count)?;
            }

            // The groups that need a nested call. (?!) is compiled to
            // OP_FAIL. The other backtracking verbs are not supported.
            OP_FAIL => {}

            OP_ASSERT | OP_ASSERT_NOT | OP_ASSERTBACK | OP_ASSERTBACK_NOT => {
                return self.assertion(f, op, code);
            }

            OP_COND | OP_SCOND => return self.condition(f, ws, code, waiting),

            OP_RECURSE => return self.recurse(f, code, waiting),

            OP_BRAPOS | OP_SBRAPOS | OP_CBRAPOS | OP_SCBRAPOS | OP_BRAPOSZERO => {
                return self.possessive_group(f, op, code);
            }

            OP_ONCE => return self.atomic_group(f, code),

            OP_CALLOUT | OP_CALLOUT_STR => {
                let (rrc, length) = self.do_callout(f, code, 0);
                if rrc < 0 {
                    return Err(rrc);
                }
                if rrc == 0 {
                    f.add_active(ws, state_offset + length as i32, 0)?;
                }
            }

            _ => return Err(PCRE2_ERROR_DFA_UITEM),
        }
        Ok(Flow::Next)
    }
}
