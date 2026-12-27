//! The opcodes of `internal_dfa_match()` that run a group as a pattern of
//! its own: assertions, conditions, calls of groups, possessive groups and
//! atomic groups. With them are callouts and the workspace for the nested
//! calls, `more_workspace()` and `do_callout_dfa()` of pcre2_dfa_match.c.

use super::frame::RWS_RSIZE;
use super::frame::{nested_offset, Flow, Frame, Pending, RecursionInfo, Res, Store};
use super::{MatchBlock, Waiting, DFA_NOMATCH};
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::internal::*;
use crate::memory::Memory;
use crate::r#match::callout::CalloutBlock;
use std::cell::Cell;

/// The integers that an offset takes in a 64-bit build of the original,
/// `OVEC_UNIT`. The heap limit counts with it.
const OVEC_UNIT: u32 = 2;
/// The size of the first block of workspace for nested calls, which the
/// original has on the stack, `RWS_BASE_SIZE`.
pub(super) const RWS_BASE_SIZE: u32 = 30720 / 4;
/// The size of the vector of offsets for a call of a group,
/// `RWS_OVEC_RSIZE`, and for the other nested calls, `RWS_OVEC_OSIZE`.
const RWS_OVEC_RSIZE: u32 = 1000 * OVEC_UNIT;
const RWS_OVEC_OSIZE: u32 = 2 * OVEC_UNIT;
/// The size of the head of a block, `RWS_ANCHOR_SIZE`. A block of the
/// memory functions has its link and its size there.
pub(super) const RWS_ANCHOR_SIZE: u32 = 4;

/// The most blocks of workspace for nested calls. Each one is twice as
/// large as the one before it, so the heap limit ends a match long before.
pub(super) const RWS_BLOCKS: usize = 40;

/// A block of workspace for nested calls, `RWS_anchor` of the original.
/// The sizes are numbers of integers. The first block is on the stack, the
/// others come from the memory functions, and their values follow the
/// head. The values of a nested call are taken from the start of the free
/// part.
#[derive(Clone, Copy, Default)]
pub(crate) struct RwsBlock {
    size: u32,
    free: u32,
}

/// The blocks of workspace for nested calls, the first one first.
pub(crate) struct RwsBlocks {
    blocks: [RwsBlock; RWS_BLOCKS],
    count: usize,
}

impl RwsBlocks {
    /// The first block alone.
    pub(super) fn new() -> Self {
        let mut blocks = [RwsBlock::default(); RWS_BLOCKS];
        blocks[0] = RwsBlock {
            size: RWS_BASE_SIZE,
            free: RWS_BASE_SIZE - RWS_ANCHOR_SIZE,
        };
        RwsBlocks { blocks, count: 1 }
    }
}

impl<U: CodeUnit> MatchBlock<'_, U> {
    /// Moves to the next block of workspace for nested calls, which is
    /// twice as large as this one unless the heap limit cuts it,
    /// `more_workspace()`.
    fn more_workspace(&mut self, rws: usize, ovecsize: u32) -> Res<usize> {
        let requested = RWS_RSIZE as u32 + ovecsize + RWS_ANCHOR_SIZE;
        let new = rws + 1;
        if new < self.rws.count {
            let next = self.rws.blocks[new];
            // A block that the heap limit has cut cannot grow.
            if next.size < requested {
                return Err(PCRE2_ERROR_HEAPLIMIT);
            }
        } else {
            let size = self.rws.blocks[rws].size;
            let most = u32::MAX / 4;
            let mut newsize = if size >= most / 2 { most } else { size * 2 };
            let mut newsize_k = (newsize / (1024 / 4)) as usize;
            let heap_limit = self.heap_limit as usize;
            if self.heap_used >= heap_limit {
                newsize = 0;
                newsize_k = 0;
            } else {
                let available = heap_limit - self.heap_used;
                if newsize_k > available {
                    newsize = (available * (1024 / 4)) as u32;
                    newsize_k = available;
                }
            }
            if newsize < requested {
                return Err(PCRE2_ERROR_HEAPLIMIT);
            }
            if new >= RWS_BLOCKS {
                return Err(PCRE2_ERROR_HEAPLIMIT);
            }
            self.heap_used += newsize_k;
            self.rws.blocks[new] = RwsBlock {
                size: newsize,
                free: 0,
            };
            self.rws.count = new + 1;
            // The block is asked for when this opcode is done and before
            // anything else happens, which keeps the order of the
            // original. The workspace of the running call may be in
            // another block of the list then.
            self.new_block = Some(newsize as usize * 4);
        }
        let block = &mut self.rws.blocks[new];
        block.free = block.size - RWS_ANCHOR_SIZE;
        Ok(new)
    }

    /// Takes a workspace and a vector of offsets of `ovecsize` integers
    /// for a nested call from the workspace for nested calls. A frame
    /// that has them keeps them.
    fn reserve(&mut self, f: &mut Frame, ovecsize: u32) -> Res<()> {
        let needed = RWS_RSIZE as u32 + ovecsize;
        if f.reserved == 0 {
            if self.rws.blocks[f.rws].free < needed {
                f.rws = self.more_workspace(f.rws, ovecsize)?;
            }
            let block = &mut self.rws.blocks[f.rws];
            f.reserved_at = (block.size - RWS_ANCHOR_SIZE - block.free) as usize;
            block.free -= needed;
            f.reserved = needed;
        }
        Ok(())
    }

    /// Sets up a nested call for a group from a position of the subject,
    /// with a vector of offsets of `ovecsize` integers.
    fn call(
        &mut self,
        f: &mut Frame,
        this_start_code: usize,
        current_subject: usize,
        ovecsize: u32,
    ) -> Res<Flow> {
        self.reserve(f, ovecsize)?;
        let store = Store::Nested {
            block: f.rws,
            at: f.reserved_at,
        };
        let mut child = Frame::new(
            this_start_code,
            current_subject,
            f.ptr,
            (ovecsize / OVEC_UNIT) as usize,
            RWS_RSIZE,
            store,
        );
        child.rlevel = f.rlevel;
        child.rws = f.rws;
        self.call = Some(child);
        Ok(Flow::Call)
    }

    /// Gives back the workspace of the nested call that has ended.
    fn release(&mut self, f: &mut Frame) {
        self.rws.blocks[f.rws].free += f.reserved;
        f.reserved = 0;
    }

    /// `OP_ASSERT`, `OP_ASSERT_NOT`, `OP_ASSERTBACK` and
    /// `OP_ASSERTBACK_NOT`. The assertion runs as a pattern at the
    /// current position.
    pub(super) fn assertion(&mut self, f: &mut Frame, op: u8, code: usize) -> Res<Flow> {
        let endasscode = self.end_of_group(code)?;
        f.pending = Pending::Assert {
            wanted: op == OP_ASSERT || op == OP_ASSERTBACK,
            matched: (endasscode + U::LINK_SIZE + 1) as i32,
            failed: None,
        };
        self.call(f, code, f.ptr, RWS_OVEC_OSIZE)
    }

    /// `OP_COND` and `OP_SCOND`. The conditions by a back reference and
    /// by a call of one group are not supported.
    pub(super) fn condition<M: Memory>(
        &mut self,
        f: &mut Frame,
        ws: &mut [i32],
        code: usize,
        waiting: &Waiting<'_, M>,
    ) -> Res<Flow> {
        let state_offset = code as i32;
        let codelink = self.link(code + 1) as i32;
        let no_branch = state_offset + codelink + U::LINK_SIZE as i32 + 1;
        let mut code = code;

        // An automatic callout is between OP_COND and a condition that is
        // an assertion.
        if matches!(
            self.op(code + U::LINK_SIZE + 1),
            OP_CALLOUT | OP_CALLOUT_STR
        ) {
            let (rrc, length) = self.do_callout(f, code, 1 + U::LINK_SIZE);
            if rrc < 0 {
                return Err(rrc);
            }
            if rrc > 0 {
                return Ok(Flow::Next);
            }
            code += length;
        }

        let condcode = self.op(code + U::LINK_SIZE + 1);
        match condcode {
            OP_CREF | OP_DNCREF | OP_DNRREF => return Err(PCRE2_ERROR_DFA_UCOND),

            // The condition DEFINE is always false, and the assertion
            // (?!) is compiled to OP_FAIL.
            OP_FALSE | OP_FAIL => f.add_active(ws, no_branch, 0)?,

            OP_TRUE => f.add_active(ws, state_offset + U::LINK_SIZE as i32 + 2, 0)?,

            // Only the test for any call of a group is supported.
            OP_RREF => {
                if self.imm2(code + U::LINK_SIZE + 2) != RREF_ANY as i32 {
                    return Err(PCRE2_ERROR_DFA_UCOND);
                }
                if !in_recursion(waiting) {
                    f.add_active(ws, no_branch, 0)?;
                } else {
                    f.add_active(
                        ws,
                        state_offset + (U::LINK_SIZE + 2 + U::IMM2_SIZE) as i32,
                        0,
                    )?;
                }
            }

            // The condition is an assertion.
            _ => {
                let asscode = code + U::LINK_SIZE + 1;
                let endasscode = self.end_of_group(asscode)?;
                f.pending = Pending::Assert {
                    wanted: condcode == OP_ASSERT || condcode == OP_ASSERTBACK,
                    matched: (endasscode + U::LINK_SIZE + 1) as i32,
                    failed: Some(no_branch),
                };
                return self.call(f, asscode, f.ptr, RWS_OVEC_OSIZE);
            }
        }
        Ok(Flow::Next)
    }

    /// `OP_RECURSE`, a call of a group or of the whole pattern. A call
    /// with a list of groups to give back is not supported.
    pub(super) fn recurse<M: Memory>(
        &mut self,
        f: &mut Frame,
        code: usize,
        waiting: &Waiting<'_, M>,
    ) -> Res<Flow> {
        let callpat = self.link(code + 1);
        let recno = if callpat == 0 {
            0
        } else {
            self.imm2(callpat + 1 + U::LINK_SIZE) as u32
        };
        if self.op(code + 1 + U::LINK_SIZE) == OP_CREF {
            return Err(PCRE2_ERROR_DFA_UITEM);
        }

        // The workspace is taken before the check for a loop, as in the
        // original, where a lack of it is the error that shows.
        self.reserve(f, RWS_OVEC_RSIZE)?;

        // The list of calls that wait can be long.
        self.count_work(waiting.len() / 32)?;

        // A call of the same group at the same place, with nothing more
        // of the subject looked at, would go on for ever.
        let again = |ri: RecursionInfo| {
            recno == ri.group_num
                && f.ptr == ri.subject_position
                && self.last_used_ptr == ri.last_used_ptr
        };
        if recursions(waiting).any(again) {
            return Err(PCRE2_ERROR_RECURSELOOP);
        }
        f.pending = Pending::Recurse {
            state_offset: code as i32,
            info: RecursionInfo {
                group_num: recno,
                subject_position: f.ptr,
                last_used_ptr: self.last_used_ptr,
            },
        };
        self.call(f, callpat, f.ptr, RWS_OVEC_RSIZE)
    }

    /// `OP_BRAPOS`, `OP_SBRAPOS`, `OP_CBRAPOS`, `OP_SCBRAPOS` and
    /// `OP_BRAPOSZERO`, a group with a possessive repeat. The group runs
    /// as a pattern as often as it matches.
    pub(super) fn possessive_group(&mut self, f: &mut Frame, op: u8, code: usize) -> Res<Flow> {
        // After OP_BRAPOSZERO comes one of the other opcodes.
        let allow_zero = op == OP_BRAPOSZERO;
        let code = code + usize::from(allow_zero);
        f.pending = Pending::BraPos {
            code,
            local_ptr: f.ptr,
            matched_count: 0,
            allow_zero,
        };
        self.call(f, code, f.ptr, RWS_OVEC_OSIZE)
    }

    /// `OP_ONCE`, an atomic group, which runs as a pattern.
    pub(super) fn atomic_group(&mut self, f: &mut Frame, code: usize) -> Res<Flow> {
        f.pending = Pending::Once { code };
        self.call(f, code, f.ptr, RWS_OVEC_OSIZE)
    }

    /// The number of characters in a part of the subject.
    fn characters(&mut self, start: usize, end: usize) -> Res<i32> {
        let part = self.subject.get(start..end).unwrap_or(&[]);
        let count = if self.utf {
            self.count_pass(part.len())?;
            part.iter().filter(|&&unit| !U::not_first_cu(unit)).count()
        } else {
            part.len()
        };
        Ok(count.min(i32::MAX as usize) as i32)
    }

    /// Goes on with the opcode that waited for a nested call, which has
    /// ended with `rc` and with its matches in `offsets`, two integers for
    /// each.
    pub(super) fn after_call(
        &mut self,
        f: &mut Frame,
        ws: &mut [i32],
        offsets: &[i32],
        rc: i32,
    ) -> Res<Flow> {
        let offset = |index| nested_offset(offsets, index);
        match std::mem::replace(&mut f.pending, Pending::None) {
            Pending::None => return Err(PCRE2_ERROR_INTERNAL),

            Pending::Assert {
                wanted,
                matched,
                failed,
            } => {
                self.release(f);
                if rc < 0 && rc != DFA_NOMATCH {
                    return Err(rc);
                }
                if (rc >= 0) == wanted {
                    f.add_active(ws, matched, 0)?;
                } else if let Some(failed) = failed {
                    f.add_active(ws, failed, 0)?;
                }
            }

            Pending::Recurse { state_offset, .. } => {
                self.release(f);
                // The call ran out of room for its matches.
                if rc == 0 {
                    return Err(PCRE2_ERROR_DFA_RECURSE);
                }
                if rc < 0 {
                    if rc != DFA_NOMATCH {
                        return Err(rc);
                    }
                    return Ok(Flow::Next);
                }
                // Each match gives a state that waits for the characters
                // of the match to pass, the shortest match first.
                let next = state_offset + U::LINK_SIZE as i32 + 1;
                for pair in (0..rc as usize).rev() {
                    let charcount = self.characters(offset(2 * pair), offset(2 * pair + 1))?;
                    if charcount > 0 {
                        f.add_new_data(ws, -next, 0, charcount - 1)?;
                    } else {
                        f.add_active(ws, next, 0)?;
                    }
                }
            }

            Pending::BraPos {
                code,
                mut local_ptr,
                mut matched_count,
                allow_zero,
            } => {
                // The group is tried again after each match that is not
                // empty. An empty one counts too, and ends the repeat.
                if rc < 0 {
                    if rc != DFA_NOMATCH {
                        return Err(rc);
                    }
                } else {
                    matched_count += 1;
                    if offset(1) != offset(0) {
                        local_ptr += offset(1).saturating_sub(offset(0));
                        local_ptr = local_ptr.min(self.end_subject);
                        f.pending = Pending::BraPos {
                            code,
                            local_ptr,
                            matched_count,
                            allow_zero,
                        };
                        return self.call(f, code, local_ptr, RWS_OVEC_OSIZE);
                    }
                }
                self.release(f);

                if matched_count > 0 || allow_zero {
                    let end_subpattern = self.end_of_group(code)?;
                    let next_state_offset = (end_subpattern + U::LINK_SIZE + 1) as i32;
                    // After an empty match the next state is at the same
                    // character, where the check for a state that is
                    // there already ends a loop over the empty string.
                    // With no other state left, the subject is skipped
                    // right here. Otherwise the next state waits for the
                    // end of the matched part.
                    if local_ptr == f.ptr {
                        f.add_active(ws, next_state_offset, 0)?;
                    } else if f.i + 1 >= f.active_count && f.new_count == 0 {
                        f.ptr = local_ptr;
                        f.clen = 0;
                        f.add_new(ws, next_state_offset, 0)?;
                    } else {
                        let charcount = self.characters(f.ptr, local_ptr)?;
                        f.add_new_data(ws, -next_state_offset, 0, charcount - 1)?;
                    }
                }
            }

            Pending::Once { code } => {
                self.release(f);
                if rc < 0 {
                    if rc != DFA_NOMATCH {
                        return Err(rc);
                    }
                    return Ok(Flow::Next);
                }
                let (start, end) = (offset(0), offset(1));
                let end_subpattern = self.end_of_group(code)?;
                let next_state_offset = (end_subpattern + U::LINK_SIZE + 1) as i32;

                // A group that repeats gets the state of its start too.
                let repeats = matches!(self.op(end_subpattern), OP_KETRMAX | OP_KETRMIN);
                let repeat_state_offset = repeats
                    .then(|| end_subpattern.saturating_sub(self.link(end_subpattern + 1)) as i32);

                if end == start {
                    // After an empty match the next state is at the same
                    // character, where the check for a state that is
                    // there already ends a loop over the empty string.
                    f.add_active(ws, next_state_offset, 0)?;
                } else if f.i + 1 >= f.active_count && f.new_count == 0 {
                    f.ptr = (f.ptr + end.saturating_sub(start)).min(self.end_subject);
                    f.clen = 0;
                    f.add_new(ws, next_state_offset, 0)?;
                    // The state of the repeat must be the only current
                    // one. It might be there already from before the
                    // skip, and would then be left out.
                    if let Some(repeat) = repeat_state_offset {
                        f.active_count = 0;
                        f.rewind = true;
                        f.add_active(ws, repeat, 0)?;
                    }
                } else {
                    let charcount = self.characters(start, end)?;
                    f.add_new_data(ws, -next_state_offset, 0, charcount - 1)?;
                    if let Some(repeat) = repeat_state_offset {
                        f.add_new_data(ws, -repeat, 0, charcount - 1)?;
                    }
                }
            }
        }
        Ok(Flow::Next)
    }

    /// Calls the callout function for a callout in the code,
    /// `do_callout_dfa()`. The callout is `extracode` code units after
    /// `code`, which is so for one in a condition. Gives the result of
    /// the function, or 0 without one, and the length of the callout.
    pub(super) fn do_callout(&mut self, f: &Frame, code: usize, extracode: usize) -> (i32, usize) {
        let at = code + extracode;
        let numbered = self.op(at) == OP_CALLOUT;
        let length = if numbered {
            U::OP_LENGTHS[usize::from(OP_CALLOUT)]
        } else {
            self.link(at + 1 + 2 * U::LINK_SIZE)
        };
        let Some(callout) = self.callout else {
            return (0, length);
        };

        let (callout_number, string_offset, string, delimiter) = if numbered {
            (u32::from(self.op(at + 1 + 2 * U::LINK_SIZE)), 0, None, 0)
        } else {
            let start = at + 1 + 4 * U::LINK_SIZE;
            let string_length = length.saturating_sub(1 + 4 * U::LINK_SIZE + 2);
            (
                0,
                self.link(at + 1 + 3 * U::LINK_SIZE),
                self.code.get(start + 1..start + 1 + string_length),
                self.op(start),
            )
        };
        // This matcher has no captures and no marks, and the offsets of the
        // whole match are unset in a callout, as in the other matcher. The
        // original unsets them in the vector of the results and puts them
        // back after the call. The callout sees only these two.
        let offsets = [Cell::new(PCRE2_UNSET), Cell::new(PCRE2_UNSET)];
        let block = CalloutBlock {
            version: 2,
            callout_number,
            capture_top: 1,
            capture_last: 0,
            offset_vector: offsets.as_slice().into(),
            mark: None,
            subject: &self.subject[..self.end_subject],
            start_match: f.current_subject,
            current_position: f.ptr,
            pattern_position: self.link(at + 1),
            next_item_length: self.link(at + 1 + U::LINK_SIZE),
            callout_string_offset: string_offset,
            callout_string: string,
            callout_string_delimiter: delimiter,
            pattern_code: self.code,
            callout_flags: 0,
        };
        let mut rc = callout_result(callout(&block));
        // The function can take any time.
        if let (0, Some(work)) = (rc, &mut self.work) {
            rc = work.look().err().unwrap_or(0);
        }
        (rc, length)
    }
}

/// The calls of groups that wait for the nested calls that run, from the
/// outermost one.
fn recursions<'w, M: Memory>(
    waiting: &'w Waiting<'_, M>,
) -> impl Iterator<Item = RecursionInfo> + 'w {
    (0..waiting.len())
        .filter_map(|at| waiting.get(at))
        .filter_map(|frame| match frame.pending {
            Pending::Recurse { info, .. } => Some(info),
            _ => None,
        })
}

/// Tells whether a call of a group is running.
fn in_recursion<M: Memory>(waiting: &Waiting<'_, M>) -> bool {
    recursions(waiting).next().is_some()
}
