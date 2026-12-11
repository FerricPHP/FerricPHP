// Derived from php-src Zend/zend_partial.c. Similarity metric to original: 15%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Arnaud Le Blanc <arnaud.lb@gmail.com>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Partial function application (`f($a, ?, ...)`), after php-src's
//! `Zend/zend_partial.c`.
//!
//! Like php-src, the Closure is produced by generating the source of an
//! equivalent closure and compiling it:
//!
//! ```php
//! $g = f($a, ?);   // static function($b) use ($a) { return \f($a, $b); }
//! ```
//!
//! Bound (non-literal) arguments become lexical variables, placeholders
//! become parameters with the target's names, types and defaults, and a
//! `...` placeholder adds the remaining parameters (and forwards extra
//! arguments when the target is not variadic).

use php_runtime::ZStr;

use crate::vm::Vm;

thread_local! {}

/// Placeholder bookkeeping of a pending partial call.
#[derive(Clone, Debug, Default)]
pub struct PfaArgs {
    /// Argument offsets holding a placeholder.
    pub placeholders: Vec<bool>,
    /// Named placeholders in syntax order (`named_positions`).
    pub named_order: Vec<ZStr>,
    /// Named placeholders that matched no parameter (variadic targets).
    pub unknown_named: Vec<ZStr>,
}

impl PfaArgs {}

impl Vm {}
