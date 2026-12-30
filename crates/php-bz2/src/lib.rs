// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! PHP's `ext/bz2` for phprust.
//!
//! bzip2 1.0.8 itself is ported to Rust in [`bzip2`] (compressed output is
//! byte for byte libbz2's; [`BzStream`] is its `bz_stream`). `unsafe` is
//! only in the block sort's comparison there, and around `dup()` in the
//! private `ffi` module.
//!
//! * [`codec`] — `bzcompress()` / `bzdecompress()` (string or `int` error
//!   code results, see [`codec::Output`]).
//! * [`file`] — [`file::BzFile`], bzip2's `BZFILE` (`BZ2_bzread`,
//!   `BZ2_bzwrite`, `BZ2_bzerror`, …) over any `Read`/`Write`.
//! * [`wrapper`] — `bzopen()`, the `compress.bzip2://` wrapper and the
//!   PHP stream ops (`php_stream_bz2io_ops`), `bzerrno()`/`bzerrstr()`/
//!   `bzerror()`.
//! * [`filter`] — the `bzip2.compress` / `bzip2.decompress` stream filters.
//!
//! Failures are reported as [`Error`]: warnings without the `function(): `
//! prefix (the VM adds it), exceptions with PHP's full message.

pub mod bzip2;
mod conv;
mod ffi;

pub mod codec;
pub mod error;
pub mod file;
pub mod filter;
pub mod wrapper;

pub use bzip2::{BzStream, Step};
pub use codec::{bzcompress, bzdecompress, Output};
pub use error::{Error, Result};

/// `BZ_RUN`.
pub const BZ_RUN: i32 = 0;
/// `BZ_FLUSH`.
pub const BZ_FLUSH: i32 = 1;
/// `BZ_FINISH`.
pub const BZ_FINISH: i32 = 2;
/// `BZ_OK`.
pub const BZ_OK: i32 = 0;
/// `BZ_RUN_OK`.
pub const BZ_RUN_OK: i32 = 1;
/// `BZ_FLUSH_OK`.
pub const BZ_FLUSH_OK: i32 = 2;
/// `BZ_FINISH_OK`.
pub const BZ_FINISH_OK: i32 = 3;
/// `BZ_STREAM_END`.
pub const BZ_STREAM_END: i32 = 4;
/// `BZ_SEQUENCE_ERROR`.
pub const BZ_SEQUENCE_ERROR: i32 = -1;
/// `BZ_PARAM_ERROR`.
pub const BZ_PARAM_ERROR: i32 = -2;
/// `BZ_MEM_ERROR`.
pub const BZ_MEM_ERROR: i32 = -3;
/// `BZ_DATA_ERROR`.
pub const BZ_DATA_ERROR: i32 = -4;
/// `BZ_DATA_ERROR_MAGIC`.
pub const BZ_DATA_ERROR_MAGIC: i32 = -5;
/// `BZ_IO_ERROR`.
pub const BZ_IO_ERROR: i32 = -6;
/// `BZ_UNEXPECTED_EOF`.
pub const BZ_UNEXPECTED_EOF: i32 = -7;
/// `BZ_OUTBUFF_FULL`.
pub const BZ_OUTBUFF_FULL: i32 = -8;
/// `BZ_CONFIG_ERROR`.
pub const BZ_CONFIG_ERROR: i32 = -9;

/// `BZ2_bzlibVersion()` of the bzip2 release ported here (shown by `phpinfo()`).
pub const BZLIB_VERSION: &str = "1.0.8, 13-Jul-2019";

// The unit tests measure what PHP's allocator is charged, as the binaries
// count it.
#[cfg(test)]
php_memlimit::install_global_allocator!();

/// What PHP's allocator is charged (`memory_get_usage()`), for the tests.
#[cfg(test)]
pub(crate) mod charge {
    /// Runs `f` on a thread with an allocator of its own, so that the
    /// other tests' allocations do not show in its counts.
    pub(crate) fn on_own_heap<R: Send>(f: impl FnOnce() -> R + Send) -> R {
        std::thread::scope(|s| {
            s.spawn(|| {
                let _attached = php_memlimit::attach_thread().expect("a free memlimit slot");
                php_memlimit::request_start(None).expect("no limit");
                let r = f();
                php_memlimit::request_end();
                r
            })
            .join()
            .expect("the test thread")
        })
    }

    /// `memory_get_usage()`.
    pub(crate) fn usage() -> usize {
        php_memlimit::usage()
    }

    /// What one `emalloc(size)` is charged.
    pub(crate) fn of(size: usize) -> usize {
        let before = usage();
        let block = vec![0u8; size];
        let charged = usage() - before;
        drop(block);
        charged
    }

    /// Deterministic bytes that do not compress (xorshift32).
    pub(crate) fn noise(len: usize) -> Vec<u8> {
        let mut x: u32 = 0x9e37_79b9;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x.to_le_bytes()[0]
            })
            .collect()
    }
}
