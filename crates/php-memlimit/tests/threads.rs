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
