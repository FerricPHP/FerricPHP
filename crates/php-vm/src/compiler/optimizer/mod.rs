// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Zend/Optimizer configuration, bitmasks, and `opcache.opt_debug_level` dumps.

pub mod dump;

// -----------------------------------------------------------------------------
// Bitmask constants from Zend/Optimizer/zend_optimizer.h
// -----------------------------------------------------------------------------

/// Pass 1: Simple local optimizations (constant folding, constant branch folding).
pub const PASS_1: u32 = 1 << 0;
/// Pass 2: Constant conversion and strength reduction.
pub const PASS_2: u32 = 1 << 1;
/// Pass 3: Jump optimization.
pub const PASS_3: u32 = 1 << 2;
/// Pass 4: Function call optimization.
pub const PASS_4: u32 = 1 << 3;
/// Pass 5: CFG based basic block optimization.
pub const PASS_5: u32 = 1 << 4;
/// Pass 6: DFA based optimization.
pub const PASS_6: u32 = 1 << 5;
/// Pass 7: Call graph optimization.
pub const PASS_7: u32 = 1 << 6;
/// Pass 8: SCCP (Sparse Conditional Constant Propagation).
pub const PASS_8: u32 = 1 << 7;
/// Pass 9: Temporary variable compaction.
pub const PASS_9: u32 = 1 << 8;
/// Pass 10: NOP removal.
pub const PASS_10: u32 = 1 << 9;
/// Pass 11: Literal table compaction.
pub const PASS_11: u32 = 1 << 10;
/// Pass 12: Adjust used stack.
pub const PASS_12: u32 = 1 << 11;
/// Pass 13: Remove unused variables.
pub const PASS_13: u32 = 1 << 12;
/// Pass 14: Dead Code Elimination (DCE).
pub const PASS_14: u32 = 1 << 13;
/// Pass 15: Collect constants (unsafe, disabled by default).
pub const PASS_15: u32 = 1 << 14;
/// Pass 16: Inline functions.
pub const PASS_16: u32 = 1 << 15;

/// Default `opcache.optimization_level` (matches php-src's `DEFAULT_OPTIMIZATION_LEVEL` `0x7FFEBFFF`).
pub const DEFAULT_OPTIMIZATION_LEVEL: u32 = 0x7FFE_BFFF;

thread_local! {
    /// Lowercase names removed by `disable_functions`: they are no longer
    /// in the function table, so `zend_optimizer_eval_special_func_call`
    /// and friends (which look the function up first) never evaluate a
    /// call to one at compile time (GH-17733).
    static DISABLED_FUNCTIONS: std::cell::RefCell<std::collections::HashSet<Vec<u8>>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// Records the functions `disable_functions` removed (lowercase names),
/// replacing any earlier list.
pub fn set_disabled_functions(names: impl IntoIterator<Item = Vec<u8>>) {
    DISABLED_FUNCTIONS.with(|d| {
        let mut d = d.borrow_mut();
        d.clear();
        d.extend(names);
    });
}

/// Whether the internal function `lcname` was removed by `disable_functions`.
pub(crate) fn is_disabled_function(lcname: &[u8]) -> bool {
    DISABLED_FUNCTIONS.with(|d| {
        let d = d.borrow();
        !d.is_empty() && d.contains(lcname)
    })
}
