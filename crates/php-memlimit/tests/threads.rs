// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Per-thread accounting (`threads.rs`) with `ThreadAlloc` installed as
//! the global allocator, as the binaries install it.
use std::sync::{mpsc, Arc, Barrier};
use std::thread;

/// Slack for what the test harness and the channels allocate meanwhile.
const SLACK: usize = 256 << 10;

/// Reported usage above `base`, 0 when below.
fn above(base: usize) -> usize {
    php_memlimit::usage().saturating_sub(base)
}

#[test]
fn each_attached_thread_counts_its_own() {
    let _memlimit_guard = crate::lock();
    let barrier = Arc::new(Barrier::new(2));
    let threads: Vec<_> = [1usize << 20, 6 << 20]
        .into_iter()
        .map(|n| {
            let barrier = barrier.clone();
            thread::spawn(move || {
                let _attached = php_memlimit::attach_thread().expect("a free slot");
                php_memlimit::request_start(None).expect("no limit");
                let base = php_memlimit::usage();
                let big = vec![1u8; n];
                // Many small heap blocks too.
                let small: Vec<Box<[u8; 48]>> = (0..1000).map(|_| Box::new([2u8; 48])).collect();
                // Both threads hold their blocks now.
                barrier.wait();
                let held = above(base);
                barrier.wait();
                drop((big, small));
                let left = above(base);
                php_memlimit::request_end();
                (n, held, left)
            })
        })
        .collect();
    for t in threads {
        let (n, held, left) = t.join().expect("thread");
        assert!(held >= n + 48_000, "{n}: holds {held}");
        assert!(
            held < n + 48_000 + SLACK,
            "{n}: holds {held}, the other thread's too?"
        );
        assert!(left < SLACK, "{n}: {left} left after freeing");
    }
}

#[test]
fn blocks_freed_on_another_thread_go_back_to_their_owner() {
    let _memlimit_guard = crate::lock();
    let (to_other, from_owner) = mpsc::channel::<(Vec<u8>, Vec<Box<[u8; 64]>>)>();
    let (done, wait_done) = mpsc::channel::<()>();
    // The other thread is not attached: it uses the process allocator.
    let other = thread::spawn(move || {
        for (big, small) in from_owner {
            drop((big, small));
            done.send(()).expect("owner waits");
        }
    });
    let owner = thread::spawn(move || {
        let _attached = php_memlimit::attach_thread().expect("a free slot");
        php_memlimit::request_start(None).expect("no limit");
        let base = php_memlimit::usage();
        for _ in 0..5 {
            let big = vec![3u8; 2 << 20];
            let small: Vec<Box<[u8; 64]>> = (0..2000).map(|_| Box::new([4u8; 64])).collect();
            assert!(above(base) >= (2 << 20) + 128_000);
            to_other.send((big, small)).expect("other thread");
            wait_done.recv().expect("freed");
            // The other thread's frees came off this thread's count.
            assert!(above(base) < SLACK, "{} left", above(base));
        }
        // The heap blocks it freed went to this heap's remote lists, and
        // are reused from there.
        let again: Vec<Box<[u8; 64]>> = (0..2000).map(|_| Box::new([5u8; 64])).collect();
        assert!(above(base) < 2000 * 64 + SLACK);
        drop(again);
        php_memlimit::request_end();
    });
    owner.join().expect("owner");
    other.join().expect("other");
}

/// Blocks of whole pages go round: each thread fills some, gives them to the
/// next one, which looks at them, grows or cuts some and frees them all.
#[test]
fn large_blocks_go_from_thread_to_thread() {
    const THREADS: usize = 4;
    let _memlimit_guard = crate::lock();
    let (to, from): (Vec<_>, Vec<_>) = (0..THREADS)
        .map(|_| mpsc::channel::<Vec<(u8, Vec<u8>)>>())
        .unzip();
    let threads: Vec<_> = from
        .into_iter()
        .enumerate()
        .map(|(me, from)| {
            let to = to[(me + 1) % THREADS].clone();
            thread::spawn(move || {
                let _attached = php_memlimit::attach_thread().expect("a free slot");
                php_memlimit::request_start(None).expect("no limit");
                let base = php_memlimit::usage();
                let mut seed = me * 7919 + 1;
                let mut next = |n: usize| {
                    seed = seed.wrapping_mul(6_364_136_223_846_793_005) + 1;
                    (seed >> 33) % n
                };
                for round in 0..60u8 {
                    let blocks = (0..12).map(|_| (round, vec![round; 3073 + next(400_000)]));
                    to.send(blocks.collect()).expect("the next thread");
                    let mut got = from.recv().expect("the thread before");
                    for (fill, block) in &mut got {
                        assert!(block.iter().all(|b| b == fill));
                        let size = block.len();
                        match next(3) {
                            0 => block.resize(size + next(300_000), *fill),
                            1 => {
                                block.truncate(size / 2);
                                block.shrink_to_fit();
                            }
                            _ => {}
                        }
                        assert!(block.iter().all(|b| b == fill));
                    }
                    drop(got);
                    let own: Vec<_> = (0..4).map(|_| vec![!round; 5000 + next(60_000)]).collect();
                    assert!(own.iter().flatten().all(|&b| b == !round));
                }
                drop(to);
                assert!(from
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .is_err());
                php_memlimit::request_end();
                (base, php_memlimit::usage())
            })
        })
        .collect();
    drop(to);
    for t in threads {
        t.join().expect("thread");
    }
}

#[test]
fn a_block_grown_on_another_thread_becomes_its_own() {
    let _memlimit_guard = crate::lock();
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let (back, got_back) = mpsc::channel::<usize>();
    let owner = thread::spawn(move || {
        let _attached = php_memlimit::attach_thread().expect("a free slot");
        php_memlimit::request_start(None).expect("no limit");
        let base = php_memlimit::usage();
        let v = vec![7u8; 1 << 20];
        tx.send(v).expect("grower");
        let grown_len = got_back.recv().expect("grown");
        assert_eq!(grown_len, 3 << 20);
        // The grower's realloc freed this thread's block.
        assert!(above(base) < SLACK, "{} left", above(base));
        php_memlimit::request_end();
    });
    let grower = thread::spawn(move || {
        let _attached = php_memlimit::attach_thread().expect("a free slot");
        php_memlimit::request_start(None).expect("no limit");
        let base = php_memlimit::usage();
        let mut v = rx.recv().expect("block");
        v.resize(3 << 20, 8);
        assert!(v[..1 << 20].iter().all(|&b| b == 7), "moved bytes intact");
        assert!(above(base) >= 3 << 20, "the grown block is this thread's");
        back.send(v.len()).expect("owner");
        drop(v);
        php_memlimit::request_end();
    });
    owner.join().expect("owner");
    grower.join().expect("grower");
}

#[test]
fn a_memory_limit_holds_for_its_own_thread_only() {
    let _memlimit_guard = crate::lock();
    let barrier = Arc::new(Barrier::new(2));
    let run = |limit: usize, hold: usize, barrier: Arc<Barrier>| {
        thread::spawn(move || {
            let _attached = php_memlimit::attach_thread().expect("a free slot");
            php_memlimit::request_start(Some(limit)).expect("limit");
            let v = vec![9u8; hold];
            barrier.wait();
            let pending = php_memlimit::is_pending();
            barrier.wait();
            drop(v);
            php_memlimit::request_end();
            pending
        })
    };
    let small = run(8 << 20, 12 << 20, barrier.clone());
    let large = run(64 << 20, 24 << 20, barrier);
    assert!(
        small.join().expect("small"),
        "12 MiB is over an 8 MiB limit"
    );
    assert!(
        !large.join().expect("large"),
        "24 MiB is under 64 MiB, whatever the other thread holds"
    );
}

#[test]
fn an_ended_threads_slot_is_taken_again() {
    let _memlimit_guard = crate::lock();
    let slot_of = || {
        thread::spawn(|| php_memlimit::attach_thread().map(|a| a.slot()))
            .join()
            .expect("thread")
            .expect("a free slot")
    };
    // Slots come back when their threads end, so this never runs out.
    for _ in 0..(php_memlimit::MAX_THREADS * 2) {
        slot_of();
    }
    let attached = php_memlimit::attach_thread().expect("a free slot");
    assert!(
        php_memlimit::attach_thread().is_none(),
        "attached once only"
    );
    drop(attached);
}

/// The owner's small allocations and frees through `ThreadAlloc` (the
/// `OWNED` fast paths: `zend_mm_alloc_small` / `zend_mm_free_small`)
/// count exactly what the general paths count: each block its size
/// class, the peak its high-water mark. An attached thread's allocator
/// counts that thread alone, so the figures are exact. Nothing in the
/// measured stretches allocates but the blocks themselves.
#[test]
fn owner_fast_paths_count_exactly() {
    use std::alloc::{alloc, alloc_zeroed, dealloc, Layout};
    use std::ptr;

    const SIZES: [usize; 14] = [1, 8, 9, 24, 40, 56, 64, 65, 100, 320, 321, 1000, 2048, 3072];
    let _memlimit_guard = crate::lock();
    thread::spawn(|| {
        let _attached = php_memlimit::attach_thread().expect("a free slot");
        php_memlimit::request_start(None).expect("no limit");
        let a = php_memlimit::current();
        assert!(a.is_bound_to_current_thread());
        let layouts = SIZES.map(|s| Layout::from_size_align(s, 8).expect("layout"));
        let mut held: Vec<(*mut u8, Layout)> = Vec::with_capacity(4 * SIZES.len());

        // Two blocks of every class; each allocation adds its class.
        let base = a.stats();
        let (usage0, peak0) = (php_memlimit::usage(), php_memlimit::peak());
        let mut charged = 0;
        for layout in layouts.iter().chain(layouts.iter()) {
            // SAFETY: a non-zero size.
            let p = unsafe { alloc(*layout) };
            assert!(!p.is_null());
            held.push((p, *layout));
            charged += php_memlimit::zend_size(layout.size());
            let s = a.stats();
            assert_eq!(s.current, base.current + charged, "{layout:?}");
            assert_eq!(s.peak, base.peak.max(base.current + charged), "{layout:?}");
        }
        let top = a.stats().peak;
        // memory_get_usage() and memory_get_peak_usage() moved by the same
        // bytes.
        assert_eq!(php_memlimit::usage(), usage0 + charged);
        assert_eq!(php_memlimit::peak(), peak0.max(usage0 + charged));

        // Freed in reverse: each free gives its class back, the peak stays,
        // and none takes the general path (`Stats::frees`).
        for (p, layout) in held.drain(..).rev() {
            let before = a.stats().current;
            // SAFETY: allocated above with `layout`.
            unsafe { dealloc(p, layout) };
            let s = a.stats();
            assert_eq!(s.current, before - php_memlimit::zend_size(layout.size()));
            assert_eq!(s.peak, top);
        }
        let s = a.stats();
        assert_eq!(
            (s.current, s.peak, s.frees),
            (base.current, top, base.frees)
        );

        // Every bin's list holds blocks now: allocating again takes the fast
        // path only (`Stats::allocs` unchanged), zeroed blocks included.
        let allocs = a.stats().allocs;
        for layout in &layouts {
            // SAFETY: a non-zero size.
            let p = unsafe { alloc_zeroed(*layout) };
            assert!(!p.is_null());
            // SAFETY: the block holds `layout.size()` bytes.
            assert!(unsafe { std::slice::from_raw_parts(p, layout.size()) }
                .iter()
                .all(|&b| b == 0));
            // SAFETY: as above.
            unsafe { ptr::write_bytes(p, 0xa5, layout.size()) };
            held.push((p, *layout));
        }
        assert_eq!(a.stats().allocs, allocs, "all from the free lists");
        for (p, layout) in held.drain(..) {
            // SAFETY: allocated above with `layout`.
            unsafe { dealloc(p, layout) };
        }
        assert_eq!(a.stats().current, base.current);

        // Unbound, the thread leaves the fast paths: a free goes through
        // the general path (and a heap block to the remote lists), still
        // counted exactly.
        let layout = layouts[3];
        // (The optimizer leaves out a block nothing else sees.)
        // SAFETY: a non-zero size.
        let p = std::hint::black_box(unsafe { alloc(layout) });
        a.unbind_current_thread();
        assert!(!a.is_bound_to_current_thread());
        let s = a.stats();
        // SAFETY: allocated above with `layout`.
        unsafe { dealloc(p, layout) };
        let after = a.stats();
        assert_eq!(after.current, s.current - 24);
        assert_eq!(after.frees, s.frees + 1, "the general path");

        // Bound again, the fast paths are back.
        assert!(a.bind_to_current_thread());
        let frees = a.stats().frees;
        for _ in 0..1000 {
            // SAFETY: a non-zero size.
            let p = unsafe { alloc(layout) };
            assert!(!p.is_null());
            // SAFETY: allocated just above with `layout`.
            unsafe { dealloc(p, layout) };
        }
        assert_eq!(a.stats().frees, frees, "owner frees: the fast path");
        assert_eq!(a.stats().current, base.current);
        php_memlimit::request_end();
    })
    .join()
    .expect("thread");
}

/// A large and a small block of the thread that owns its allocator, both
/// through the program's global allocator (`ThreadAlloc`: `OWNED`'s fast
/// path serves the small one, the general path behind it the large one),
/// zeroed or not: `memory_get_usage()`, the raw count and the peak move
/// by exactly their size classes, and come back exactly when they are
/// freed (the small one by the owner fast path, the large one by the
/// general path). An attached thread's allocator counts that thread
/// alone, so nothing else can move the figures.
#[test]
fn owner_large_and_small_blocks_count_exactly() {
    use std::alloc::{alloc, alloc_zeroed, dealloc, Layout};

    let _memlimit_guard = crate::lock();
    thread::spawn(|| {
        let _attached = php_memlimit::attach_thread().expect("a free slot");
        php_memlimit::request_start(None).expect("no limit");
        let a = php_memlimit::current();
        assert!(a.is_bound_to_current_thread());
        let small = Layout::from_size_align(40, 8).expect("layout");
        let large = Layout::from_size_align(M, 8).expect("layout");
        let charge = php_memlimit::zend_size(40) + php_memlimit::zend_size(M);
        assert_eq!(charge, 40 + M);
        for zeroed in [false, true, false] {
            let usage0 = php_memlimit::usage();
            let base = a.stats();
            // SAFETY: non-zero sizes.
            let (s, l) = unsafe {
                if zeroed {
                    (alloc_zeroed(small), alloc_zeroed(large))
                } else {
                    (alloc(small), alloc(large))
                }
            };
            assert!(!s.is_null() && !l.is_null());
            if zeroed {
                // SAFETY: the blocks hold their layouts' sizes.
                let (sb, lb) = unsafe {
                    (
                        std::slice::from_raw_parts(s, small.size()),
                        std::slice::from_raw_parts(l, large.size()),
                    )
                };
                assert!(sb.iter().chain(lb).all(|&b| b == 0));
            }
            assert_eq!(php_memlimit::usage(), usage0 + charge, "zeroed {zeroed}");
            assert_eq!(a.stats().current, base.current + charge);
            assert!(php_memlimit::peak() >= usage0 + charge);
            // SAFETY: allocated just above with these layouts.
            unsafe {
                dealloc(l, large);
                dealloc(s, small);
            }
            assert_eq!(php_memlimit::usage(), usage0, "zeroed {zeroed}");
            let s = a.stats();
            assert_eq!(s.current, base.current);
            // The large block took the general path both ways.
            assert!(s.allocs > base.allocs && s.frees > base.frees);
        }
        php_memlimit::request_end();
    })
    .join()
    .expect("thread");
}

const M: usize = 1 << 20;

/// What an ending thread's thread-locals free stays off the count of a
/// thread that attached meanwhile: they are destroyed after the thread's
/// guard (where a SAPI's thread function returns), and the slot is taken
/// again only once the thread has ended. php-src ZTS frees a thread's
/// heap with the thread, and no other thread's `memory_get_usage()`
/// moves.
#[test]
fn an_ending_threads_last_frees_stay_off_other_threads_counts() {
    use std::cell::RefCell;

    /// Held by a thread-local: frees its block at thread exit, once the
    /// other thread has its baseline.
    struct Late(Option<Vec<u8>>, Arc<Barrier>);
    impl Drop for Late {
        fn drop(&mut self) {
            self.1.wait();
            drop(self.0.take());
        }
    }
    thread_local! {
        static LATE: RefCell<Option<Late>> = const { RefCell::new(None) };
    }

    let _memlimit_guard = crate::lock();
    let measured = Arc::new(Barrier::new(2));
    let (detached, wait_detached) = mpsc::channel::<usize>();
    let late = measured.clone();
    let ending = thread::spawn(move || {
        let attached = php_memlimit::attach_thread().expect("a free slot");
        let slot = attached.slot();
        // A block of the slot, freed when the thread-local is destroyed.
        LATE.with(|l| *l.borrow_mut() = Some(Late(Some(vec![1u8; 256 << 10]), late)));
        drop(attached);
        detached.send(slot).expect("the test");
    });
    let ended_slot = wait_detached.recv().expect("detached");
    let other = thread::spawn(move || {
        let attached = php_memlimit::attach_thread().expect("a free slot");
        php_memlimit::request_start(None).expect("no limit");
        let base = php_memlimit::usage();
        // The ending thread frees its block now, and ends.
        measured.wait();
        ending.join().expect("the ending thread");
        let now = php_memlimit::usage();
        php_memlimit::request_end();
        (attached.slot(), base, now)
    });
    let (slot, base, now) = other.join().expect("the other thread");
    assert_ne!(slot, ended_slot, "the slot of a thread not ended yet");
    assert!(now >= base, "{} came off the count", base - now);
    assert!(now < base + SLACK, "{} more", now - base);
    // Ended, both threads' slots are free again: a thread takes the
    // lowest free one.
    let again = thread::spawn(move || {
        let attached = php_memlimit::attach_thread().expect("a free slot");
        attached.slot()
    });
    assert!(again.join().expect("thread") <= ended_slot.min(slot));
}
