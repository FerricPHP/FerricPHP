// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! End-to-end checks with `GLOBAL` installed as this test binary's global
//! allocator. Everything runs in one `#[test]` because the limit is
//! process-wide state, and that test runs in a child process of its own:
//! threads of other tests free into the same counter (their thread-local
//! state is dropped at thread exit, after they released the lock), which
//! made the usage deltas below fail intermittently.

use std::hint::black_box;
use std::process::Command;
const M: usize = 1024 * 1024;
const CHILD_ENV: &str = "PHP_MEMLIMIT_GLOBAL_CHILD";

/// What other threads may free meanwhile. `GLOBAL` counts every thread
/// that is not attached: the previous test's thread, still running its
/// thread-local destructors after it released the lock, and the tests
/// that take no lock. Their frees lower `usage()`; far below the 1 MiB a
/// missing charge would show as.
const SLACK: usize = 256 << 10;

/// Gives `GLOBAL` up if the test panics while the thread holds it: a
/// thread that dies owning the heap leaves it owned by its token, so
/// every later test of the binary would run as a non-owner (no heap, no
/// `transient`) and fail for this test's sake.
struct ReleaseOnPanic;

impl Drop for ReleaseOnPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            php_memlimit::request_end();
            php_memlimit::unbind_current_thread();
        }
    }
}

#[test]
fn global_allocator_lifecycle() {
    if std::env::var_os(CHILD_ENV).is_some() {
        lifecycle();
        return;
    }
    let exe = std::env::current_exe().expect("test binary path");
    let prefix = module_path!().split_once("::").map_or("", |(_, rest)| rest);
    let name = if prefix.is_empty() {
        "global_allocator_lifecycle".to_string()
    } else {
        format!("{prefix}::global_allocator_lifecycle")
    };
    let out = Command::new(exe)
        .args([name.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD_ENV, "1")
        .output()
        .expect("spawn child");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}{stderr}");
    // The child ran the test rather than filtering it out.
    assert!(stdout.contains("1 passed"), "{stdout}{stderr}");
}

fn lifecycle() {
    let _memlimit_guard = crate::lock();
    let _release = ReleaseOnPanic;
    assert!(php_memlimit::GLOBAL.is_active());

    // Request start: usage restarts at the PHP baseline.
    php_memlimit::request_start(Some(10 * M)).expect("10M fits");
    assert_eq!(php_memlimit::limit(), Some(10 * M));
    assert_eq!(php_memlimit::hard_limit(), Some(20 * M));
    let start = php_memlimit::usage();
    assert!(
        start.abs_diff(php_memlimit::PHP_BASELINE) < 64 * 1024,
        "{start}"
    );
    assert_eq!(
        php_memlimit::memory_get_usage(true),
        php_memlimit::CHUNK_SIZE
    );

    // The request thread's small blocks come from its heap; the heap's
    // chunks are not part of the usage figures.
    assert!(php_memlimit::GLOBAL.is_bound_to_current_thread());
    let small: Vec<Box<[u8; 40]>> = (0..1000).map(|_| Box::new([7u8; 40])).collect();
    assert!(php_memlimit::GLOBAL.heap_chunks() >= 1);
    assert!(small.iter().all(|b| b.iter().all(|&x| x == 7)));
    drop(black_box(small));
    assert_eq!(
        php_memlimit::memory_get_usage(true),
        php_memlimit::CHUNK_SIZE
    );

    // Deltas are visible to memory_get_usage() (measured around the one
    // allocation, other threads' frees allowed for).
    let before = php_memlimit::usage();
    let v = black_box(vec![1u8; M]);
    let after = php_memlimit::usage();
    assert!(after + SLACK >= before + M, "{before} -> {after}");
    drop(v);
    let peak = php_memlimit::memory_get_peak_usage(false);
    assert!(peak + SLACK >= before + M, "peak {peak}, {before} before");
    php_memlimit::reset_peak();
    assert!(php_memlimit::memory_get_peak_usage(false) < start + M);

    // ini_set('memory_limit', '1M') fails against the real usage.
    let err = php_memlimit::set_limit(Some(M)).expect_err("below usage");
    assert_eq!(
        err.to_string(),
        "Failed to set memory limit to 1048576 bytes (Current memory usage is 2097152 bytes)"
    );

    // Builtins reserve before allocating.
    assert!(php_memlimit::try_reserve(300 * M).is_err());
    let over = php_memlimit::check().expect("reservation recorded");
    assert_eq!(over.limit, 10 * M);
    assert_eq!(over.tried, 300 * M);
    php_memlimit::clear();

    // Crossing the soft limit succeeds but is flagged for the VM.
    let big = black_box(vec![1u8; 12 * M]);
    let over = php_memlimit::check().expect("soft limit crossed");
    assert_eq!(over.limit, 10 * M);
    assert!(over.tried >= 2 * M, "{over:?}");
    assert!(over
        .to_string()
        .starts_with("Allowed memory size of 10485760 bytes exhausted"));
    drop(big);
    php_memlimit::clear();
    assert_eq!(php_memlimit::check(), None);

    // Fallible scope: Rust's try_reserve reports the overrun as an Err.
    let mut buf: Vec<u8> = Vec::new();
    let r = php_memlimit::fallible(|| buf.try_reserve_exact(15 * M));
    assert!(r.is_err());
    assert!(php_memlimit::check().is_some());
    php_memlimit::clear();
    assert!(php_memlimit::fallible(|| buf.try_reserve_exact(M)).is_ok());
    drop(buf);

    // Request end lifts the limit and gives the heap up (this thread was
    // bound by `request_start`).
    php_memlimit::request_end();
    assert_eq!(php_memlimit::limit(), None);
    assert!(!php_memlimit::GLOBAL.is_bound_to_current_thread());
    let big = black_box(vec![1u8; 30 * M]);
    assert_eq!(php_memlimit::check(), None);
    drop(big);

    // php-cli's way: bound explicitly before the request, the thread keeps
    // the heap through the teardown that follows `request_end`.
    assert!(php_memlimit::bind_to_current_thread());
    php_memlimit::request_start(Some(10 * M)).expect("10M fits");
    let small: Vec<Box<[u8; 24]>> = (0..100).map(|_| Box::new([1u8; 24])).collect();
    php_memlimit::request_end();
    assert!(php_memlimit::GLOBAL.is_bound_to_current_thread());
    drop(black_box(small));

    // gc_mem_caches() gives runs without a live block back (1024 blocks of
    // 3 KiB fill 256 runs of their own) to mimalloc.
    let boxes: Vec<Box<[u8; 3072]>> = (0..1024).map(|_| Box::new([2u8; 3072])).collect();
    assert!(boxes.iter().all(|b| b[3071] == 2));
    drop(black_box(boxes));
    assert!(php_memlimit::gc_mem_caches() > 0);
    assert!(php_memlimit::GLOBAL.heap_chunks() >= 1);
    php_memlimit::unbind_current_thread();
    assert!(!php_memlimit::GLOBAL.is_bound_to_current_thread());
}
