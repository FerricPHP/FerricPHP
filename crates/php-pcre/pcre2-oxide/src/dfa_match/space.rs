//! The memory of the nested calls of `internal_dfa_match()`. The original
//! runs them as calls of the function, each with its local variables on the
//! stack, and takes their workspaces and vectors of offsets from a list of
//! blocks. The first block of 30720 bytes is on its stack, and each next
//! one comes from the memory functions and is twice as large
//! (pcre2_dfa_match.c, `RWS_anchor`, `more_workspace()`).
//!
//! The port keeps the calls that wait in a list whose first levels are
//! arrays on the stack, and the first block of workspace on the stack as
//! well. Both are set up when the first nested call needs them, by a call
//! that has them in its frame and runs the rest of the match from there,
//! so that a match without nested calls takes no time for them.

use super::frame::{Frame, Offsets, Store, RWS_RSIZE};
use super::groups::{RWS_ANCHOR_SIZE, RWS_BASE_SIZE};
use crate::levels::Levels;
use crate::memory::{Chain, Memory};
use std::cell::Cell;

/// The count of values of the first block of workspace for nested calls,
/// after its head.
pub(super) const BASE_VALUES: usize = (RWS_BASE_SIZE - RWS_ANCHOR_SIZE) as usize;

/// The count of calls in one array of the list of calls that wait. 32
/// arrays have room for 256 of them.
pub(super) const FRAME_ARRAY: usize = 8;

/// The calls that wait for a nested call, the innermost on top.
pub(crate) type Waiting<'w, M> = Levels<'w, Frame, M, FRAME_ARRAY>;

/// The memory of the nested calls of a match.
pub(super) struct Space<'s, M: Memory> {
    pub frames: Waiting<'s, M>,
    /// The values of the first block of workspace, once a nested call
    /// needs it.
    pub base: Option<&'s mut [i32; BASE_VALUES]>,
    /// The values of the other blocks, which go back to the memory
    /// functions from the first one at the end of the match.
    pub blocks: M::Chain<i32>,
}

impl<'s, M: Memory> Space<'s, M> {
    pub(super) fn new(memory: &'s M) -> Self {
        Space {
            frames: Waiting::empty(memory),
            base: None,
            blocks: memory.chain(),
        }
    }
}

/// What the stack has to have for a nested call to start.
#[derive(Clone, Copy)]
pub(super) enum Need {
    /// One more array of the list of calls that wait.
    Frames,
    /// The first block of workspace for nested calls.
    Base,
}

/// How the calls from one position of the subject stop.
pub(super) enum Calls {
    /// The outermost call ended with this result.
    Ended(i32),
    /// A nested call waits for room on the stack.
    Need(Need),
}

/// The workspace and the vector of offsets of the caller of `dfa_match()`,
/// which the outermost call uses.
pub(super) struct Caller<'c> {
    pub ws: &'c mut [i32],
    pub ov: &'c [Cell<usize>],
}

/// The state of the match between two runs of its loop, which a call that
/// sets up room on the stack takes over.
pub(super) struct Run {
    /// The end of the first line, for `StartSubject::first_line()`.
    pub line_end: Option<usize>,
    /// The call that runs.
    pub f: Frame,
    /// The result of the nested call that has ended, with the place and
    /// the size of its vector of offsets, for the call that waits for it.
    pub result: Option<(i32, Store, usize)>,
    /// A nested call that waits for room on the stack.
    pub child: Option<Frame>,
    /// A call from a position of the subject runs.
    pub running: bool,
    pub start_match: usize,
    pub req_cu_ptr: Option<usize>,
}

/// The values of a block of workspace for nested calls.
fn block_values<'v, M: Memory>(
    base: &'v mut Option<&mut [i32; BASE_VALUES]>,
    blocks: &'v mut M::Chain<i32>,
    block: usize,
) -> &'v mut [i32] {
    match block {
        0 => base.as_deref_mut().map_or(&mut [], |base| &mut base[..]),
        _ => blocks.get(block - 1),
    }
}

/// The values of a nested call at `at` of a block, its vector of offsets of
/// `offsetcount` offsets and its workspace after it. Values past the block,
/// which only an error of the port could ask for, are left out.
fn split_area(values: &mut [i32], at: usize, offsetcount: usize) -> (&mut [i32], &mut [i32]) {
    let end = (at + 2 * offsetcount + RWS_RSIZE).min(values.len());
    let area = values.get_mut(at.min(end)..end).unwrap_or_default();
    let (offsets, ws) = area.split_at_mut((2 * offsetcount).min(area.len()));
    (ws, offsets)
}

/// The workspace and the vector of offsets of a call.
pub(super) fn area<'a, M: Memory>(
    base: &'a mut Option<&mut [i32; BASE_VALUES]>,
    blocks: &'a mut M::Chain<i32>,
    store: Store,
    offsetcount: usize,
    caller: &'a mut Caller<'_>,
) -> (&'a mut [i32], Offsets<'a>) {
    match store {
        Store::Caller => (&mut *caller.ws, Offsets::Caller(caller.ov)),
        Store::Nested { block, at } => {
            let values = block_values::<M>(base, blocks, block);
            let (ws, offsets) = split_area(values, at, offsetcount);
            (ws, Offsets::Nested(offsets))
        }
    }
}

/// Runs `run` with the workspace of a call and the vector of offsets of
/// its nested call that has ended. `own` and `child` are the places and
/// the sizes of the vectors of the two.
pub(super) fn with_child_offsets<M: Memory, R>(
    base: &mut Option<&mut [i32; BASE_VALUES]>,
    blocks: &mut M::Chain<i32>,
    own: (Store, usize),
    child: (Store, usize),
    caller: &mut Caller<'_>,
    run: impl FnOnce(&mut [i32], &[i32]) -> R,
) -> R {
    let Store::Nested {
        block: child_block,
        at: child_at,
    } = child.0
    else {
        // Only the outermost call has the vectors of the caller.
        return run(&mut [], &[]);
    };
    let child_len = 2 * child.1;
    match own.0 {
        Store::Caller => {
            let values = block_values::<M>(base, blocks, child_block);
            let end = (child_at + child_len).min(values.len());
            run(
                caller.ws,
                values.get(child_at.min(end)..end).unwrap_or_default(),
            )
        }
        Store::Nested { block, at } if block == child_block => {
            // The nested call took its values after the ones of this call.
            let values = block_values::<M>(base, blocks, block);
            let (own_values, child_values) = values.split_at_mut(child_at.min(values.len()));
            let (ws, _) = split_area(own_values, at, own.1);
            let end = child_len.min(child_values.len());
            run(ws, &child_values[..end])
        }
        Store::Nested { block, at } if block == 0 || child_block == 0 => {
            // One of the two blocks is the first one, apart from the rest.
            let base = base
                .as_deref_mut()
                .map_or(&mut [][..], |base| &mut base[..]);
            let (own_values, child_values) = if block == 0 {
                (base, &*blocks.get(child_block - 1))
            } else {
                (blocks.get(block - 1), &*base)
            };
            let (ws, _) = split_area(own_values, at, own.1);
            let end = (child_at + child_len).min(child_values.len());
            run(
                ws,
                child_values.get(child_at.min(end)..end).unwrap_or_default(),
            )
        }
        Store::Nested { block, at } => copied_child_offsets::<M, R>(
            blocks,
            (block, at, own.1),
            (child_block, child_at, child_len),
            run,
        ),
    }
}

/// `with_child_offsets()` for two calls in two blocks of the memory
/// functions, which happens deep in a match only. The offsets of the nested
/// call are copied first.
#[cold]
fn copied_child_offsets<M: Memory, R>(
    blocks: &mut M::Chain<i32>,
    (block, at, offsetcount): (usize, usize, usize),
    (child_block, child_at, child_len): (usize, usize, usize),
    run: impl FnOnce(&mut [i32], &[i32]) -> R,
) -> R {
    let mut copy = [0i32; 2 * 1000];
    let values = blocks.get(child_block - 1);
    let end = (child_at + child_len).min(values.len());
    let child_values = values.get(child_at.min(end)..end).unwrap_or_default();
    let len = child_values.len().min(copy.len());
    copy[..len].copy_from_slice(&child_values[..len]);
    let (ws, _) = split_area(blocks.get(block - 1), at, offsetcount);
    run(ws, &copy[..len])
}
