// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The allocation of run-time cache slots (php-src's op-array run-time
//! cache, `init_func_run_time_cache` in `Zend/zend_execute.c`). The caches
//! themselves are C's: one array of words per op array on C's ops
//! (`zend_execute.rs`).

/// Grows the run-time cache `v` to `len` slots filled by `fill` (which
/// must not allocate), outside the counted heap: php-src carves
/// `run_time_cache` out of the compiler arena (`init_func_run_time_cache`),
/// so filling a cache slot never moves `memory_get_usage()`.
pub(crate) fn grow_slots<T>(v: &mut Vec<T>, len: usize, fill: impl FnMut() -> T) {
    if v.len() < len {
        php_memlimit::persistent(|| v.resize_with(len, fill));
    }
}
