// Derived from php-src Zend/zend_portability.h. Similarity metric to original: 0%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Branch-layout hints, as php-src's `EXPECTED()` and `UNEXPECTED()`
//! (`__builtin_expect`) give them to the C compiler: the unlikely side of a
//! branch is laid out away from the hot path, so the code a hot handler
//! runs stays dense in the instruction cache. Whole functions that run
//! rarely are `#[cold]` (php-src's `ZEND_COLD`, `ZEND_VM_COLD`).
//!
//! ```
//! use php_runtime::hint::unexpected;
//! fn step(x: i64) -> i64 {
//!     if unexpected(x < 0) {
//!         return 0; // laid out of line
//!     }
//!     x + 1
//! }
//! assert_eq!(step(1), 2);
//! ```

/// `EXPECTED(cond)`: `cond` is almost always true. The other side of the
/// branch is the cold one.
#[inline(always)]
#[must_use]
#[allow(clippy::inline_always)] // a hint: nothing to call
pub fn expected(cond: bool) -> bool {
    if !cond {
        std::hint::cold_path();
    }
    cond
}

/// `UNEXPECTED(cond)`: `cond` is almost always false; the branch it
/// guards is cold.
#[inline(always)]
#[must_use]
#[allow(clippy::inline_always)] // a hint: nothing to call
pub fn unexpected(cond: bool) -> bool {
    if cond {
        std::hint::cold_path();
    }
    cond
}

#[cfg(test)]
mod tests {
    use super::{expected, unexpected};

    #[test]
    fn hints_return_the_condition() {
        assert!(expected(true));
        assert!(!expected(false));
        assert!(unexpected(true));
        assert!(!unexpected(false));
    }
}
