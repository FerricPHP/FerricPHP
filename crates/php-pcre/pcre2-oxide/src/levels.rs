//! The list of a pass that the original runs as a function which calls
//! itself, with the levels in the memory where the original has them.
//!
//! The original keeps the variables of each level on the machine stack and
//! asks for no memory. `Levels` keeps its first levels in arrays on the
//! machine stack as well, which `with_levels()` sets up before the pass for
//! the depth that the pass expects, so that the requests to the memory of
//! the caller are those of the original. The stack that a level takes is
//! less than in the original. Levels beyond the arrays go to a block of the
//! memory of the caller, which the original never asks for, as it uses
//! more of the machine stack there instead.
//!
//! A pass whose depth the pattern does not tell beforehand, which follows
//! the calls and the references of the pattern, gets its arrays one by one
//! from `on_demand()` when its list is full. It takes the stack that its
//! depth needs, as the function of the original that calls itself does.

use crate::memory::{Block, Heap, HeapBlock, HeapChain, Memory};

/// There is no memory for one more level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NoMemory;

/// The largest count of arrays on the machine stack.
const MAX_ARRAYS: usize = 32;

/// The count of levels of the first block beyond the arrays. Each next
/// block is twice as large.
const FIRST_BLOCK_LEVELS: usize = 256;

/// The list of a pass, with arrays of `N` levels on the machine stack.
pub(crate) struct Levels<'a, T: Copy + Default, M: Memory, const N: usize> {
    arrays: [Option<&'a mut [Option<T>; N]>; MAX_ARRAYS],
    /// The count of arrays that were set up.
    ready: usize,
    len: usize,
    /// The levels beyond the arrays.
    far: Option<M::Block<T>>,
    memory: &'a M,
}

impl<'a, T: Copy + Default, M: Memory, const N: usize> Levels<'a, T, M, N> {
    /// The count of levels in the arrays.
    fn on_stack(&self) -> usize {
        self.ready * N
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Adds a level on top. Beyond the arrays a full block is replaced by
    /// one twice as large, and a request that fails ends the pass.
    pub(crate) fn push(&mut self, item: T) -> Result<(), NoMemory> {
        let at = self.len;
        if at < self.on_stack() {
            let array = self.arrays.get_mut(at / N).and_then(Option::as_mut);
            array.ok_or(NoMemory)?[at % N] = Some(item);
        } else {
            let index = at - self.on_stack();
            let room = self.far.as_ref().map_or(0, Block::capacity);
            if index >= room {
                let levels = room.saturating_mul(2).max(FIRST_BLOCK_LEVELS);
                let bytes = levels.checked_mul(size_of::<T>()).ok_or(NoMemory)?;
                let mut block = self.memory.block::<T>(bytes).ok_or(NoMemory)?;
                if let Some(old) = &self.far {
                    block.extend(index).copy_from_slice(&old.ready()[..index]);
                }
                // The old block goes back after the new one came, as with
                // a request that grows a block in the original.
                self.far = Some(block);
            }
            let place = self
                .far
                .as_mut()
                .and_then(|far| far.extend(index + 1).get_mut(index));
            *place.ok_or(NoMemory)? = item;
        }
        self.len += 1;
        Ok(())
    }

    /// Adds a level on top unless it needs an array that is not there yet.
    /// A pass that runs under `on_demand()` gets the array then and adds
    /// the level again.
    #[inline]
    pub(crate) fn try_push(&mut self, item: T) -> Result<(), NoMemory> {
        if self.needs_array() {
            return Err(NoMemory);
        }
        self.push(item)
    }

    /// The top level.
    pub(crate) fn last_mut(&mut self) -> Option<&mut T> {
        let at = self.len.checked_sub(1)?;
        if at < self.on_stack() {
            self.arrays.get_mut(at / N)?.as_mut()?[at % N].as_mut()
        } else {
            let index = at - self.on_stack();
            self.far.as_mut()?.ready_mut().get_mut(index)
        }
    }

    /// The level at an index, counted from the first one.
    pub(crate) fn get(&self, at: usize) -> Option<&T> {
        if at >= self.len {
            None
        } else if at < self.on_stack() {
            self.arrays.get(at / N)?.as_ref()?[at % N].as_ref()
        } else {
            self.far.as_ref()?.ready().get(at - self.on_stack())
        }
    }

    /// Takes the top level off.
    pub(crate) fn pop(&mut self) -> Option<T> {
        let item = *self.last_mut()?;
        self.len -= 1;
        Some(item)
    }

    /// A list without arrays, which gets them one by one from
    /// `add_array()`.
    pub(crate) fn empty(memory: &'a M) -> Self {
        Levels {
            arrays: [const { None }; MAX_ARRAYS],
            ready: 0,
            len: 0,
            far: None,
            memory,
        }
    }

    /// Tells whether the next level needs an array that is not there yet.
    pub(crate) fn needs_array(&self) -> bool {
        self.len >= self.on_stack() && self.ready < MAX_ARRAYS
    }

    /// Adds an array for `N` more levels on the stack. The levels in the
    /// block beyond the arrays are counted from the end of the arrays, so
    /// an array comes only before the block has any. Later the levels go
    /// on in the block, and the array is not taken.
    pub(crate) fn add_array(&mut self, array: &'a mut [Option<T>; N]) {
        if self.len > self.on_stack() {
            return;
        }
        if let Some(place) = self.arrays.get_mut(self.ready) {
            *place = Some(array);
            self.ready += 1;
        }
    }

    /// Takes every level off.
    pub(crate) fn clear(&mut self) {
        self.len = 0;
    }

    /// The top level and the ones below it, for a pass that looks at the
    /// levels that wait.
    pub(crate) fn split_top(&mut self) -> Option<(&mut T, Below<'_, T, N>)> {
        let at = self.len.checked_sub(1)?;
        let on_stack = self.on_stack();
        if at >= on_stack {
            let index = at - on_stack;
            let far = self.far.as_mut()?.ready_mut().get_mut(..=index)?;
            let (far, top) = far.split_at_mut(index);
            let below = Below {
                full: &self.arrays[..self.ready],
                part: &[],
                far,
            };
            Some((top.first_mut()?, below))
        } else {
            let (full, rest) = self.arrays.split_at_mut(at / N);
            let (part, top) = rest.first_mut()?.as_mut()?.split_at_mut(at % N);
            let below = Below {
                full,
                part,
                far: &[],
            };
            Some((top.first_mut()?.as_mut()?, below))
        }
    }
}

/// The levels below the top one, which wait for it.
pub(crate) struct Below<'a, T, const N: usize> {
    /// The arrays below the one of the top level, which are full.
    full: &'a [Option<&'a mut [Option<T>; N]>],
    /// The levels of the array of the top level below it.
    part: &'a [Option<T>],
    /// The levels in the block below the top level.
    far: &'a [T],
}

impl<T, const N: usize> Below<'_, T, N> {
    /// The levels from the first one up.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        let full = self.full.iter().flatten().flat_map(|array| array.iter());
        full.chain(self.part).flatten().chain(self.far)
    }
}

/// Memory that refuses every request, for a pass that keeps all of its
/// levels on the stack, as the original does. All arrays of its list have
/// room for more levels than the limits of such passes let them have.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NoBlocks;

impl Memory for NoBlocks {
    type Block<T: Copy + Default> = HeapBlock<T>;
    type Chain<T: Copy + Default> = HeapChain<T>;

    fn block<T: Copy + Default>(&self, _bytes: usize) -> Option<HeapBlock<T>> {
        None
    }

    fn chain<T: Copy + Default>(&self) -> HeapChain<T> {
        // An empty list, which asks for nothing.
        Heap.chain()
    }
}

/// The call of a function of a pass that waits for room on the list, for
/// a pass whose functions call one another through a list. It is outside
/// of the loop of the pass, which goes on from it after the list got an
/// array.
pub(crate) struct Handover<T> {
    called: Option<T>,
}

impl<T: Copy + Default> Handover<T> {
    /// The start of a pass, which calls its first function.
    pub(crate) fn start(first: T) -> Self {
        Handover {
            called: Some(first),
        }
    }

    /// Puts the function that is called on top of the list. Without room
    /// for it the call waits here, and the pass ends without memory.
    #[inline]
    pub(crate) fn call<M: Memory, const N: usize>(
        &mut self,
        called: T,
        list: &mut Levels<'_, T, M, N>,
    ) -> Result<(), NoMemory> {
        let pushed = list.try_push(called);
        if pushed.is_err() {
            self.called = Some(called);
        }
        pushed
    }

    /// Makes the call that waits, at the start of a run of the pass.
    pub(crate) fn resume<M: Memory, const N: usize>(
        &mut self,
        list: &mut Levels<'_, T, M, N>,
    ) -> Result<(), NoMemory> {
        match self.called.take() {
            Some(called) => self.call(called, list),
            None => Ok(()),
        }
    }
}

/// Runs a pass with a list that gets its arrays one by one. `pass` runs
/// until it is complete or a level needs an array that is not there, which
/// it reports with the result `full`. A call with one more array in its
/// frame runs `pass` again then, which goes on from where it stopped, so
/// the pass keeps its place outside of its own variables. With all arrays
/// set up `full` is the result. The model is the list of the calls that
/// wait in `dfa_match`.
///
/// The first array is set up here, so the usual pass, which needs no
/// other, runs once and without a call for its list.
pub(crate) fn on_demand<T, M, R, F, const N: usize>(memory: &M, full: &R, pass: &mut F) -> R
where
    T: Copy + Default,
    M: Memory,
    R: PartialEq,
    F: FnMut(&mut Levels<'_, T, M, N>) -> R,
{
    let mut array: [Option<T>; N] = std::array::from_fn(|_| None);
    let mut list = Levels::empty(memory);
    list.add_array(&mut array);
    let result = pass(&mut list);
    if result == *full && list.needs_array() {
        one_more(list, full, pass)
    } else {
        result
    }
}

/// Goes on with a pass whose list is full, with one more array. The list
/// moves into the call, which shortens the life of its arrays to that of
/// the call.
#[inline(never)]
fn one_more<T, M, R, F, const N: usize>(have: Levels<'_, T, M, N>, full: &R, pass: &mut F) -> R
where
    T: Copy + Default,
    M: Memory,
    R: PartialEq,
    F: FnMut(&mut Levels<'_, T, M, N>) -> R,
{
    let mut array: [Option<T>; N] = std::array::from_fn(|_| None);
    let mut list = have;
    list.add_array(&mut array);
    let result = pass(&mut list);
    if result == *full && list.needs_array() {
        one_more(list, full, pass)
    } else {
        result
    }
}

/// Runs a pass with a list whose arrays have room for `levels` levels, as
/// far as `MAX_ARRAYS` arrays go. Each array is set up by a call of its
/// own, so the machine stack that the list takes follows the depth that
/// the pass expects. A pass that expects no level gets no array.
pub(crate) fn with_levels<T, M, R, const N: usize>(
    levels: usize,
    memory: &M,
    run: impl FnOnce(&mut Levels<'_, T, M, N>) -> R,
) -> R
where
    T: Copy + Default,
    M: Memory,
{
    let arrays = levels.div_ceil(N.max(1)).min(MAX_ARRAYS);
    let mut list = Levels {
        arrays: [const { None }; MAX_ARRAYS],
        ready: 0,
        len: 0,
        far: None,
        memory,
    };
    match arrays {
        0 => run(&mut list),
        // One array, the usual case, needs no more calls.
        1 => {
            let mut array: [Option<T>; N] = std::array::from_fn(|_| None);
            list.arrays[0] = Some(&mut array);
            list.ready = 1;
            run(&mut list)
        }
        _ => more(list, arrays, run),
    }
}

/// Sets up one more array and runs the pass when there are enough. The
/// list moves into each call, which shortens the life of its arrays to
/// that of the call.
#[inline(never)]
fn more<T, M, R, F, const N: usize>(have: Levels<'_, T, M, N>, need: usize, run: F) -> R
where
    T: Copy + Default,
    M: Memory,
    F: FnOnce(&mut Levels<'_, T, M, N>) -> R,
{
    // Each place is set apart, which writes its mark only. A repeated
    // value would be copied whole into every place.
    let mut array: [Option<T>; N] = std::array::from_fn(|_| None);
    let mut list = have;
    if let Some(place) = list.arrays.get_mut(list.ready) {
        *place = Some(&mut array);
        list.ready += 1;
    }
    if list.ready >= need || list.ready >= MAX_ARRAYS {
        run(&mut list)
    } else {
        more(list, need, run)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::tests::Recorder;
    use crate::memory::Heap;

    /// Pushes `count` levels and takes them off again, from the top.
    fn round_trip<M: Memory, const N: usize>(levels: usize, count: u32, memory: &M) -> Vec<u32> {
        with_levels::<u32, M, _, N>(levels, memory, |list| {
            for item in 0..count {
                list.push(item).expect("memory");
                assert_eq!(list.last_mut().copied(), Some(item));
            }
            // Every level is there to be read, and none past the top.
            assert!((0..count).all(|item| list.get(item as usize) == Some(&item)));
            assert_eq!(list.get(count as usize), None);
            assert_eq!(list.len(), count as usize);
            assert_eq!(list.is_empty(), count == 0);
            std::iter::from_fn(|| list.pop()).collect()
        })
    }

    #[test]
    fn levels_leave_in_the_reverse_order_at_any_depth() {
        for count in [0, 1, 7, 8, 9, 31, 300, 2000] {
            let expected: Vec<u32> = (0..count).rev().collect();
            assert_eq!(round_trip::<_, 8>(count as usize, count, &Heap), expected);
            assert_eq!(round_trip::<_, 8>(1, count, &Heap), expected);
        }
    }

    #[test]
    fn levels_in_the_arrays_ask_for_no_memory() {
        let memory = Recorder::default();
        assert_eq!(round_trip::<_, 4>(10, 12, &memory).len(), 12);
        assert_eq!(memory.take(), "");
        // The arrays go up to 32 of them.
        assert_eq!(round_trip::<_, 4>(1000, 128, &memory).len(), 128);
        assert_eq!(memory.take(), "");
    }

    #[test]
    fn deeper_levels_go_to_blocks_that_double() {
        let memory = Recorder::default();
        round_trip::<_, 4>(10, 12 + 256 + 1, &memory);
        assert_eq!(memory.take(), "+1024 +2048 -1024 -2048");
        // A list that expects too little takes its arrays and then blocks.
        round_trip::<_, 4>(3, 5, &memory);
        assert_eq!(memory.take(), "+1024 -1024");
        // A list that expects nothing has blocks alone.
        round_trip::<_, 4>(0, 257, &memory);
        assert_eq!(memory.take(), "+1024 +2048 -1024 -2048");
    }

    #[test]
    fn a_failed_request_ends_the_pass() {
        let memory = Recorder {
            budget: Some(1),
            ..Recorder::default()
        };
        let result = with_levels::<u64, _, _, 2>(2, &memory, |list| {
            for item in 0..300 {
                list.push(item)?;
            }
            Ok::<_, NoMemory>(())
        });
        assert_eq!(result, Err(NoMemory));
        assert!(memory.take().starts_with("+2048 +4096! -2048"));
    }

    #[test]
    fn the_top_level_sees_the_ones_below_it() {
        for count in [1usize, 3, 4, 5, 9, 16, 17, 40] {
            let memory = Recorder::default();
            with_levels::<u32, _, _, 4>(16, &memory, |list| {
                for item in 0..count as u32 {
                    list.push(item).expect("memory");
                }
                let (top, below) = list.split_top().expect("a level");
                assert_eq!(*top, count as u32 - 1);
                *top += 100;
                let below: Vec<u32> = below.iter().copied().collect();
                assert_eq!(below, (0..count as u32 - 1).collect::<Vec<_>>());
                assert_eq!(list.pop(), Some(count as u32 + 99));
                list.clear();
                assert!(list.split_top().is_none());
            });
        }
    }

    #[test]
    fn a_list_without_blocks_ends_at_its_arrays() {
        let result = with_levels::<u32, _, _, 4>(5, &NoBlocks, |list| {
            (0..9).try_for_each(|item| list.push(item))
        });
        assert_eq!(result, Err(NoMemory));
        let all = 4 * MAX_ARRAYS;
        let result = with_levels::<u32, _, _, 4>(all, &NoBlocks, |list| {
            (0..all as u32).try_for_each(|item| list.push(item))
        });
        assert_eq!(result, Ok(()));
    }

    /// A list with four levels in an array.
    type Fours<'a, M> = Levels<'a, u32, M, 4>;

    /// Pushes the numbers below `count` on a list that gets its arrays on
    /// demand, and tells how many arrays the list had at the end.
    fn pushed_on_demand<M: Memory>(count: u32, memory: &M) -> (Result<(), NoMemory>, usize) {
        let mut next = 0;
        let mut arrays = 0;
        let result = on_demand(memory, &Err(NoMemory), &mut |list: &mut Fours<'_, M>| {
            arrays = list.ready;
            while next < count {
                list.try_push(next)?;
                next += 1;
            }
            assert!((0..count).all(|item| list.get(item as usize) == Some(&item)));
            Ok(())
        });
        (result, arrays)
    }

    #[test]
    fn a_list_on_demand_has_the_arrays_that_its_depth_needs() {
        let memory = Recorder::default();
        assert_eq!(pushed_on_demand(0, &memory), (Ok(()), 1));
        assert_eq!(pushed_on_demand(4, &memory), (Ok(()), 1));
        assert_eq!(pushed_on_demand(5, &memory), (Ok(()), 2));
        assert_eq!(pushed_on_demand(128, &memory), (Ok(()), 32));
        assert_eq!(memory.take(), "");
        // Past all arrays the levels go to the memory of the caller.
        assert_eq!(pushed_on_demand(129, &memory), (Ok(()), 32));
        assert_eq!(memory.take(), "+1024 -1024");
        // Without it the pass ends when all arrays are full.
        assert_eq!(pushed_on_demand(128, &NoBlocks), (Ok(()), 32));
        assert_eq!(pushed_on_demand(129, &NoBlocks), (Err(NoMemory), 32));
    }

    #[test]
    #[cfg_attr(target_family = "wasm", ignore = "no threads in wasm")]
    fn a_deep_pass_runs_on_a_small_stack() {
        let run = || round_trip::<_, 64>(2048, 5000, &Heap).len();
        let thread = std::thread::Builder::new()
            .stack_size(128 << 10)
            .spawn(run)
            .expect("a thread");
        assert_eq!(thread.join().ok(), Some(5000));
    }
}
