//! The memory functions of a caller, `pcre2_memctl` of the original.
//!
//! The original takes each block that lives longer than a call, or that is
//! larger than an array of fixed size, from the memory functions of the
//! caller, with requests of known sizes in a known order. The port does the
//! same through `Memory`. One call of `block()` or of `Chain::push()` is one
//! request of the original, and dropping a block gives it back. `Heap` is
//! the memory of Rust, which the library uses unless the caller gives
//! other functions, such as the C interface does.

use std::collections::VecDeque;

/// The memory functions of a caller.
///
/// A pattern shares its tables between its copies through an `Arc` of
/// `Block<u8>`, so a pattern can go to another thread only when that block
/// is `Send` and `Sync`, as the blocks of `Heap` are.
pub trait Memory: Clone {
    /// A block of one request.
    type Block<T: Copy + Default>: Block<T>;
    /// A list of blocks of several requests.
    type Chain<T: Copy + Default>: Chain<T>;

    /// Asks for a block of `bytes` bytes, `memctl.malloc()`. Nothing comes
    /// back when the request fails.
    fn block<T: Copy + Default>(&self, bytes: usize) -> Option<Self::Block<T>>;

    /// An empty list of blocks. The original links them through the first
    /// eight bytes of each and has their sizes after the link.
    fn chain<T: Copy + Default>(&self) -> Self::Chain<T>;

    /// `memctl.free(NULL)`, which the original calls in two places.
    fn free_null(&self) {}
}

/// A block of one request, which gives itself back when it is dropped. Its
/// values are made ready from its start, which takes no request.
pub trait Block<T> {
    /// The count of values that fit in the block.
    fn capacity(&self) -> usize;
    /// The values at the start of the block that are ready.
    fn ready(&self) -> &[T];
    /// The values that are ready, to change.
    fn ready_mut(&mut self) -> &mut [T];
    /// Makes the first `count` values ready, as far as the block goes, with
    /// default values for new ones, and gives the ready values.
    fn extend(&mut self, count: usize) -> &mut [T];
    /// Makes values ready after the ready ones, as copies of `values`, as
    /// far as the block goes.
    fn extend_from(&mut self, values: &[T]);
}

/// A list of blocks, which gives its blocks back from the first one when it
/// is dropped.
pub trait Chain<T> {
    /// Asks for a block of `bytes` bytes at the end of the list. Its values
    /// start after `LINK_BYTES` and are default ones. Tells whether the
    /// request succeeded.
    fn push(&mut self, bytes: usize) -> bool;
    /// The count of blocks.
    fn len(&self) -> usize;
    /// Whether there are no blocks.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The values of a block.
    fn get(&mut self, index: usize) -> &mut [T];
    /// The values of the last block, which is the one of the last request
    /// that succeeded.
    fn last(&mut self) -> &mut [T] {
        match self.len().checked_sub(1) {
            Some(index) => self.get(index),
            None => &mut [],
        }
    }
    /// Gives the first block back.
    fn pop_first(&mut self);
}

/// The size of the link to the next block and of the count of values at
/// the start of a block of a list.
pub const LINK_BYTES: usize = 16;

/// The memory of Rust.
#[derive(Debug, Clone, Copy, Default)]
pub struct Heap;

/// A block of `Heap`.
#[derive(Debug)]
pub struct HeapBlock<T> {
    values: Vec<T>,
    capacity: usize,
}

impl<T: Copy + Default> Block<T> for HeapBlock<T> {
    fn capacity(&self) -> usize {
        self.capacity
    }

    fn ready(&self) -> &[T] {
        &self.values
    }

    fn ready_mut(&mut self) -> &mut [T] {
        &mut self.values
    }

    fn extend(&mut self, count: usize) -> &mut [T] {
        let count = count.min(self.capacity);
        if self.values.len() < count {
            // The room was reserved with the block.
            self.values.resize(count, T::default());
        }
        &mut self.values
    }

    fn extend_from(&mut self, values: &[T]) {
        let room = self.capacity - self.values.len();
        // The room was reserved with the block.
        self.values
            .extend_from_slice(&values[..values.len().min(room)]);
    }
}

/// A list of blocks of `Heap`.
#[derive(Debug)]
pub struct HeapChain<T>(VecDeque<Vec<T>>);

impl<T: Copy + Default> Chain<T> for HeapChain<T> {
    fn push(&mut self, bytes: usize) -> bool {
        if bytes < LINK_BYTES {
            return false;
        }
        let count = (bytes - LINK_BYTES) / size_of::<T>().max(1);
        let mut block = Vec::new();
        if block.try_reserve_exact(count).is_err() || self.0.try_reserve(1).is_err() {
            return false;
        }
        block.resize(count, T::default());
        self.0.push_back(block);
        true
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn get(&mut self, index: usize) -> &mut [T] {
        self.0
            .get_mut(index)
            .map_or(&mut [], |block| block.as_mut_slice())
    }

    fn pop_first(&mut self) {
        self.0.pop_front();
    }
}

impl Memory for Heap {
    type Block<T: Copy + Default> = HeapBlock<T>;
    type Chain<T: Copy + Default> = HeapChain<T>;

    fn block<T: Copy + Default>(&self, bytes: usize) -> Option<HeapBlock<T>> {
        // As the memory of a caller, which gives no empty block.
        if bytes == 0 {
            return None;
        }
        let capacity = bytes / size_of::<T>().max(1);
        let mut values = Vec::new();
        values.try_reserve_exact(capacity).ok()?;
        Some(HeapBlock { values, capacity })
    }

    fn chain<T: Copy + Default>(&self) -> HeapChain<T> {
        HeapChain(VecDeque::new())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    /// A `Memory` that notes its requests as the corpus of the original
    /// does, `+N`, `+N!` and `-N`, and fails the requests after a budget.
    #[derive(Clone, Default)]
    pub(crate) struct Recorder {
        pub events: Rc<RefCell<Vec<String>>>,
        pub budget: Option<usize>,
        /// The count of requests, which the budget limits.
        pub made: Rc<Cell<usize>>,
    }

    impl Recorder {
        pub(crate) fn take(&self) -> String {
            std::mem::take(&mut *self.events.borrow_mut()).join(" ")
        }

        fn request(&self, bytes: usize) -> bool {
            let mut events = self.events.borrow_mut();
            let made = self.made.replace(self.made.get() + 1);
            if self.budget.is_some_and(|budget| made >= budget) {
                events.push(format!("+{bytes}!"));
                return false;
            }
            events.push(format!("+{bytes}"));
            true
        }
    }

    pub(crate) struct RecordedBlock<T> {
        block: HeapBlock<T>,
        bytes: usize,
        events: Rc<RefCell<Vec<String>>>,
    }

    impl<T: Copy + Default> Block<T> for RecordedBlock<T> {
        fn capacity(&self) -> usize {
            self.block.capacity()
        }
        fn ready(&self) -> &[T] {
            self.block.ready()
        }
        fn ready_mut(&mut self) -> &mut [T] {
            self.block.ready_mut()
        }
        fn extend(&mut self, count: usize) -> &mut [T] {
            self.block.extend(count)
        }
        fn extend_from(&mut self, values: &[T]) {
            self.block.extend_from(values);
        }
    }

    impl<T> Drop for RecordedBlock<T> {
        fn drop(&mut self) {
            self.events.borrow_mut().push(format!("-{}", self.bytes));
        }
    }

    pub(crate) struct RecordedChain<T> {
        chain: HeapChain<T>,
        sizes: VecDeque<usize>,
        memory: Recorder,
    }

    impl<T: Copy + Default> Chain<T> for RecordedChain<T> {
        fn push(&mut self, bytes: usize) -> bool {
            if !self.memory.request(bytes) || !self.chain.push(bytes) {
                return false;
            }
            self.sizes.push_back(bytes);
            true
        }
        fn len(&self) -> usize {
            self.chain.len()
        }
        fn get(&mut self, index: usize) -> &mut [T] {
            self.chain.get(index)
        }
        fn pop_first(&mut self) {
            if let Some(bytes) = self.sizes.pop_front() {
                self.memory.events.borrow_mut().push(format!("-{bytes}"));
                self.chain.pop_first();
            }
        }
    }

    impl<T> Drop for RecordedChain<T> {
        fn drop(&mut self) {
            for bytes in self.sizes.drain(..) {
                self.memory.events.borrow_mut().push(format!("-{bytes}"));
            }
        }
    }

    impl Memory for Recorder {
        type Block<T: Copy + Default> = RecordedBlock<T>;
        type Chain<T: Copy + Default> = RecordedChain<T>;

        fn block<T: Copy + Default>(&self, bytes: usize) -> Option<RecordedBlock<T>> {
            if !self.request(bytes) {
                return None;
            }
            Some(RecordedBlock {
                block: Heap.block(bytes)?,
                bytes,
                events: Rc::clone(&self.events),
            })
        }

        fn chain<T: Copy + Default>(&self) -> RecordedChain<T> {
            RecordedChain {
                chain: Heap.chain(),
                sizes: VecDeque::new(),
                memory: self.clone(),
            }
        }

        fn free_null(&self) {
            self.events.borrow_mut().push(String::from("-null"));
        }
    }

    #[test]
    fn heap_blocks_have_their_capacity_and_make_values_ready() {
        let mut block = Heap.block::<u32>(40).expect("a block");
        assert_eq!(block.capacity(), 10);
        assert!(block.ready().is_empty());
        assert_eq!(block.extend(4), [0; 4]);
        block.ready_mut()[3] = 7;
        assert_eq!(block.extend(20).len(), 10);
        assert_eq!(block.ready()[3], 7);
        assert!(Heap.block::<u8>(usize::MAX).is_none());

        let mut block = Heap.block::<u32>(16).expect("a block");
        block.extend_from(&[1, 2]);
        block.extend_from(&[3, 4, 5]);
        assert_eq!(block.ready(), [1, 2, 3, 4]);
    }

    #[test]
    fn heap_chains_keep_their_blocks_in_order() {
        let mut chain = Heap.chain::<i32>();
        assert!(chain.is_empty());
        assert!(chain.push(LINK_BYTES + 4 * 3));
        assert!(chain.push(LINK_BYTES + 4 * 5));
        assert_eq!(chain.get(1).len(), 5);
        chain.last()[4] = 3;
        assert_eq!(chain.get(1)[4], 3);
        chain.last()[4] = 0;
        chain.get(0)[2] = 9;
        chain.pop_first();
        assert_eq!(chain.len(), 1);
        assert_eq!(chain.get(0), [0; 5]);
        assert!(chain.get(4).is_empty());
        chain.pop_first();
        assert!(chain.last().is_empty());
        assert!(!chain.push(usize::MAX));
        assert!(!chain.push(LINK_BYTES - 1));
        assert!(Heap.block::<u8>(0).is_none());
    }

    #[test]
    fn the_recorder_notes_requests_returns_and_failures() {
        let memory = Recorder {
            budget: Some(2),
            ..Recorder::default()
        };
        let block = memory.block::<u8>(20);
        let mut chain = memory.chain::<u32>();
        assert!(chain.push(24));
        assert!(!chain.push(32));
        drop(block);
        memory.free_null();
        drop(chain);
        assert_eq!(memory.take(), "+20 +24 +32! -20 -null -24");
    }
}
