//! Blocks of match data for the searches of one `Regex`.

use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

use crate::compile::Code;
use crate::match_data::MatchData;

/// The number of lists of free blocks, so that several threads search one
/// pattern without waiting for a lock. A single search keeps its list
/// locked, so this many of them run at once with blocks of the pool, and
/// more make a block for each search.
const SHARDS: usize = 16;

/// The most free blocks that one list keeps. A thread needs more than one
/// only for searches inside the loop of an iterator.
const KEPT: usize = 2;

/// Frames of the matcher above this size are freed when a block goes back,
/// so that one search that needed many frames does not keep them.
const KEPT_FRAMES: usize = 1 << 20;

/// One list of free blocks, alone in its line of the cache so that threads
/// on different lists do not slow each other down.
#[repr(align(128))]
struct Shard(Mutex<Vec<MatchData>>);

/// Blocks of match data kept between searches, so that the vector of
/// offsets and the frames of the matcher are allocated once for each thread
/// that searches at the same time.
pub(crate) struct Pool {
    code: Arc<Code>,
    shards: [Shard; SHARDS],
}

/// The first list that the current thread tries, picked by the block of
/// 2 MiB that its stack lies in. Threads have stacks of 2 MiB or more one
/// after another, so the adding of higher bits spreads them over the lists
/// for steps of 8 MiB too. A thread local would give each thread its own
/// list, but on x86_64-pc-windows-gnu it takes a lock of the C runtime, and
/// eight threads searching at once ran three times slower with it.
fn shard_index() -> usize {
    let marker = 0u8;
    let block = std::ptr::addr_of!(marker) as usize >> 21;
    (block + (block >> 2) + (block >> 4)) % SHARDS
}

impl Pool {
    pub(crate) fn new(code: Arc<Code>) -> Pool {
        Pool {
            code,
            shards: std::array::from_fn(|_| Shard(Mutex::new(Vec::new()))),
        }
    }

    /// The first list from the one of the current thread that no other
    /// thread has locked, with its number. A list that another thread has
    /// locked is passed over for the next one, and the callers make a new
    /// block when all of them are busy. Both cost less than the wait. A
    /// search that panicked in a callout leaves its list poisoned, and the
    /// list serves on, as its block is reset by the next match.
    fn free_list(&self) -> Option<(usize, MutexGuard<'_, Vec<MatchData>>)> {
        let first = shard_index();
        (0..SHARDS).find_map(|step| {
            let shard = (first + step) % SHARDS;
            match self.shards[shard].0.try_lock() {
                Ok(free) => Some((shard, free)),
                Err(TryLockError::Poisoned(poisoned)) => Some((shard, poisoned.into_inner())),
                Err(TryLockError::WouldBlock) => None,
            }
        })
    }

    /// A block for searches that keep it between calls, as an iterator
    /// does.
    pub(crate) fn get(&self) -> PoolGuard<'_> {
        let Some((shard, mut free)) = self.free_list() else {
            return PoolGuard {
                pool: self,
                shard: shard_index(),
                data: Some(MatchData::from_pattern(&*self.code)),
            };
        };
        let data = free.pop();
        PoolGuard {
            pool: self,
            shard,
            data: Some(data.unwrap_or_else(|| MatchData::from_pattern(&*self.code))),
        }
    }

    /// Calls `f` with a block for one search. The block stays in its list,
    /// which stays locked for the call, so a search locks once and moves no
    /// block. With `get()` it locked twice, and this took a third of the
    /// time of a short search. A callout that searches with the same
    /// `Regex` finds the list locked and takes the next one.
    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut MatchData) -> R) -> R {
        let mut list = self.free_list();
        let mut spare = None;
        let data = match &mut list {
            Some((_, free)) => {
                if free.is_empty() {
                    free.push(MatchData::from_pattern(&*self.code));
                }
                &mut free[0]
            }
            None => spare.insert(MatchData::from_pattern(&*self.code)),
        };
        // One call for both cases, so that it goes inline.
        let result = f(data);
        if data.heapframes_size() > KEPT_FRAMES {
            data.reset_heapframes();
        }
        result
    }
}

/// A block of match data that goes back to its pool when dropped.
pub(crate) struct PoolGuard<'p> {
    pool: &'p Pool,
    shard: usize,
    data: Option<MatchData>,
}

impl PoolGuard<'_> {
    pub(crate) fn data(&mut self) -> &mut MatchData {
        self.data
            .get_or_insert_with(|| MatchData::from_pattern(&*self.pool.code))
    }
}

impl Drop for PoolGuard<'_> {
    fn drop(&mut self) {
        let Some(mut data) = self.data.take() else {
            return;
        };
        if data.heapframes_size() > KEPT_FRAMES {
            data.reset_heapframes();
        }
        // A list is locked for the whole of a search now, maybe by a search
        // of this thread that a callout made, so the block goes to a list
        // that is free or is dropped. A wait could last as long as a search,
        // or forever.
        let free = match self.pool.shards[self.shard].0.try_lock() {
            Ok(free) => Some(free),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => self.pool.free_list().map(|(_, free)| free),
        };
        if let Some(mut free) = free.filter(|free| free.len() < KEPT) {
            free.push(data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;

    #[test]
    fn large_frames_are_freed_and_lists_stay_short() {
        let code = Arc::new(compile(b"(a|b)*c", 0, None).unwrap());
        let pool = Pool::new(Arc::clone(&code));
        {
            let mut guard = pool.get();
            let data = guard.data();
            let mut subject = b"ab".repeat(50_000);
            subject.push(b'c');
            crate::r#match::match_pattern(&*code, &subject, 0, 0, data, None);
            assert!(data.heapframes_size() > KEPT_FRAMES);
        }
        let lists = |pool: &Pool| -> Vec<usize> {
            pool.shards
                .iter()
                .map(|s| s.0.lock().unwrap().len())
                .collect()
        };
        let kept = pool.shards.iter().find_map(|s| s.0.lock().unwrap().pop());
        assert_eq!(kept.unwrap().heapframes_size(), 0);
        let guards: Vec<_> = (0..KEPT + 3).map(|_| pool.get()).collect();
        drop(guards);
        assert_eq!(lists(&pool).iter().sum::<usize>(), KEPT);
        assert_eq!(lists(&pool).iter().max(), Some(&KEPT));
    }

    #[test]
    #[cfg_attr(panic = "abort", ignore = "a panic aborts the tests")]
    fn a_search_uses_its_block_in_place_and_after_a_panic() {
        let code = Arc::new(compile(b"a", 0, None).unwrap());
        let pool = Pool::new(code);
        // The address of the vector of offsets, which stays when a block moves.
        let block = |pool: &Pool| pool.with(|data| data.ovector().as_ptr().addr());
        let first = block(&pool);
        let panicked = std::panic::catch_unwind(|| pool.with(|_| panic!("callout")));
        assert!(panicked.is_err());
        assert!(pool.shards.iter().any(|s| s.0.is_poisoned()));
        assert_eq!(block(&pool), first);
        assert_eq!(pool.get().data().ovector().as_ptr().addr(), first);
    }
}
