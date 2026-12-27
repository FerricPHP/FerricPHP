//! The frame of one call of `internal_dfa_match()` of pcre2_dfa_match.c,
//! with the two lists of states that the call keeps in its workspace.

use super::{DFA_NOMATCH, INTS_PER_STATEBLOCK};
use crate::consts::*;
use crate::internal::NOTACHAR;
use std::cell::Cell;

/// A result of a part of `internal_dfa_match()`. An error is a value
/// that the original returns from the middle of the function, which can
/// be an error code or the count of matches for `PCRE2_DFA_SHORTEST`.
pub(super) type Res<T> = Result<T, i32>;

/// What the scan of the states does after an opcode.
pub(super) enum Flow {
    /// Go on with the next state.
    Next,
    /// Run the nested call that the opcode left in the match block, then
    /// come back to this state with its result.
    Call,
}

/// A state, `stateblock` of the original: the offset of an opcode, a count
/// for repeats and a number of characters to skip.
#[derive(Clone, Copy)]
pub(super) struct State {
    pub offset: i32,
    pub count: i32,
    pub data: i32,
}

/// A call of a group that is running, `dfa_recursion_info` of the
/// original. A call of the same group at the same place is a loop.
#[derive(Clone, Copy)]
pub(super) struct RecursionInfo {
    pub group_num: u32,
    pub subject_position: usize,
    pub last_used_ptr: usize,
}

/// What a frame does with the result of the nested call that it waits
/// for.
#[derive(Clone, Copy, Default)]
pub(super) enum Pending {
    #[default]
    None,
    /// An assertion, alone or as the condition of a group. A result that
    /// is as wanted goes on at `matched`, another one at `failed`.
    Assert {
        wanted: bool,
        matched: i32,
        failed: Option<i32>,
    },
    /// A call of a group from the state at an offset. The original keeps
    /// the call in a list of the match block while it runs.
    Recurse {
        state_offset: i32,
        info: RecursionInfo,
    },
    /// A possessive group at a place in the code, which has matched a
    /// number of times up to a place in the subject.
    BraPos {
        code: usize,
        local_ptr: usize,
        matched_count: usize,
        allow_zero: bool,
    },
    /// An atomic group at a place in the code.
    Once { code: usize },
}

/// Where a frame has its workspace and its vector of offsets.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Store {
    /// The ones of the caller of `dfa_match()`.
    #[default]
    Caller,
    /// The ones in a block of workspace for nested calls, which has the
    /// vector of offsets from this index and the workspace after it.
    Nested { block: usize, at: usize },
}

/// The vector of offsets of a call. A nested call has it in a block of
/// workspace, where an offset takes two integers as in the original.
pub(super) enum Offsets<'a> {
    /// The vector of the block of results, which a callout of a C program
    /// may read while the match writes it.
    Caller(&'a [Cell<usize>]),
    Nested(&'a mut [i32]),
}

/// The offset at an index of a vector in a block of workspace.
pub(super) fn nested_offset(ints: &[i32], index: usize) -> usize {
    let low = ints.get(2 * index).copied().unwrap_or(0) as u32;
    let high = ints.get(2 * index + 1).copied().unwrap_or(0) as u32;
    ((u64::from(high) << 32) | u64::from(low)) as usize
}

impl Offsets<'_> {
    /// Moves the first `count` offsets up by two places.
    pub(super) fn shift(&mut self, count: usize) {
        match self {
            Offsets::Caller(offsets) => {
                for index in (0..count).rev() {
                    if let (Some(from), Some(to)) = (offsets.get(index), offsets.get(index + 2)) {
                        to.set(from.get());
                    }
                }
            }
            Offsets::Nested(ints) => ints.copy_within(0..2 * count, 4),
        }
    }

    /// The offset at an index.
    pub(super) fn get(&self, index: usize) -> usize {
        match self {
            Offsets::Caller(offsets) => offsets.get(index).map_or(PCRE2_UNSET, Cell::get),
            Offsets::Nested(ints) => nested_offset(ints, index),
        }
    }

    /// Sets the offset at an index.
    pub(super) fn set(&mut self, index: usize, value: usize) {
        match self {
            Offsets::Caller(offsets) => {
                if let Some(place) = offsets.get(index) {
                    place.set(value);
                }
            }
            Offsets::Nested(ints) => {
                let value = value as u64;
                if let Some(pair) = ints.get_mut(2 * index..2 * index + 2) {
                    pair[0] = value as u32 as i32;
                    pair[1] = (value >> 32) as u32 as i32;
                }
            }
        }
    }
}

/// The arguments and the local variables of one call of
/// `internal_dfa_match()`.
#[derive(Clone, Copy, Default)]
pub(crate) struct Frame {
    pub(super) this_start_code: usize,
    pub(super) current_subject: usize,
    pub(super) start_offset: usize,
    /// The room of the vector of offsets, rounded down to pairs.
    pub(super) offsetcount: usize,
    /// The room of each of the two lists of states.
    pub(super) wscount: usize,
    pub(super) rlevel: u32,
    /// The block of workspace for nested calls that this call uses.
    pub(super) rws: usize,
    pub(super) store: Store,
    pub(super) end_code: usize,
    /// The indexes of the two lists of states in the workspace.
    pub(super) active_states: usize,
    pub(super) new_states: usize,
    pub(super) active_count: usize,
    pub(super) new_count: usize,
    pub(super) match_count: i32,
    pub(super) ptr: usize,
    /// The current character and its length, which is 0 at the end of
    /// the subject.
    pub(super) c: u32,
    pub(super) clen: usize,
    /// The state that the scan is at.
    pub(super) i: usize,
    /// The scan starts again at the first state after this one.
    pub(super) rewind: bool,
    pub(super) could_continue: bool,
    pub(super) reset_could_continue: bool,
    pub(super) partial_newline: bool,
    /// The call has set up its first states.
    pub(super) started: bool,
    /// The scan is between two characters of the subject.
    pub(super) between: bool,
    pub(super) pending: Pending,
    /// The workspace that the nested call took, to give back, and its
    /// index in the block of workspace of this call.
    pub(super) reserved: u32,
    pub(super) reserved_at: usize,
}

impl Frame {
    /// The frame of the outermost call. A nested call sets its level and
    /// its block of workspace for nested calls after this.
    pub(super) fn new(
        this_start_code: usize,
        current_subject: usize,
        start_offset: usize,
        offsetcount: usize,
        workspace_size: usize,
        store: Store,
    ) -> Self {
        // Two integers are for bookkeeping. The rest is two lists of the
        // same size.
        let wscount = (workspace_size - 2) / (2 * INTS_PER_STATEBLOCK);
        Frame {
            this_start_code,
            current_subject,
            start_offset,
            offsetcount: offsetcount & !1,
            wscount,
            rlevel: 0,
            rws: 0,
            store,
            end_code: this_start_code,
            active_states: 2,
            new_states: 2 + wscount * INTS_PER_STATEBLOCK,
            active_count: 0,
            new_count: 0,
            match_count: DFA_NOMATCH,
            ptr: current_subject,
            c: NOTACHAR,
            clen: 0,
            i: 0,
            rewind: false,
            could_continue: false,
            reset_could_continue: false,
            partial_newline: false,
            started: false,
            between: true,
            pending: Pending::None,
            reserved: 0,
            reserved_at: 0,
        }
    }

    /// The state of the active list at an index.
    pub(super) fn active(&self, ws: &[i32], index: usize) -> State {
        let at = self.active_states + index * INTS_PER_STATEBLOCK;
        State {
            offset: ws[at],
            count: ws[at + 1],
            data: ws[at + 2],
        }
    }

    /// Adds a state for the current character, `ADD_ACTIVE`.
    pub(super) fn add_active(&mut self, ws: &mut [i32], offset: i32, count: i32) -> Res<()> {
        if self.active_count >= self.wscount {
            return Err(PCRE2_ERROR_DFA_WSSIZE);
        }
        let at = self.active_states + self.active_count * INTS_PER_STATEBLOCK;
        ws[at] = offset;
        ws[at + 1] = count;
        self.active_count += 1;
        Ok(())
    }

    /// Adds a state for the next character, `ADD_NEW`.
    pub(super) fn add_new(&mut self, ws: &mut [i32], offset: i32, count: i32) -> Res<()> {
        if self.new_count >= self.wscount {
            return Err(PCRE2_ERROR_DFA_WSSIZE);
        }
        let at = self.new_states + self.new_count * INTS_PER_STATEBLOCK;
        ws[at] = offset;
        ws[at + 1] = count;
        self.new_count += 1;
        Ok(())
    }

    /// Adds a state for the next character with a number of characters
    /// to skip, `ADD_NEW_DATA`.
    pub(super) fn add_new_data(
        &mut self,
        ws: &mut [i32],
        offset: i32,
        count: i32,
        data: i32,
    ) -> Res<()> {
        let at = self.new_states + self.new_count * INTS_PER_STATEBLOCK;
        self.add_new(ws, offset, count)?;
        ws[at + 2] = data;
        Ok(())
    }

    /// Takes back the state that was added last for the current
    /// character. A possessive repeat does it with the state that stands
    /// for no further match of its item.
    pub(super) fn drop_active(&mut self) {
        self.active_count = self.active_count.saturating_sub(1);
    }

    /// Moves the scan to the next state.
    pub(super) fn step(&mut self) {
        if self.rewind {
            self.rewind = false;
            self.i = 0;
        } else {
            self.i += 1;
        }
    }
}

/// The size of the workspace of a nested call, in integers, `RWS_RSIZE`.
pub(super) const RWS_RSIZE: usize = 1000;
