// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause

//! `BUZZS_OP_PAIRS=<file>`: counts which op handler runs after which, for the
//! layout of the release build (`scripts/bolt-build.sh`).
//!
//! LLVM BOLT cannot count most handlers itself. One without a stack frame
//! ends in an indirect jump that nothing marks as a tail call, so BOLT does
//! not trust the function's control flow and leaves it out of the profile:
//! the hottest handlers of all stayed where the linker had put them. So the
//! training runs with this: every op's `handler` is one and the same
//! ([`crate::zend_execute::zend_count_pair_handler`]), which finds the op's
//! own handler as `set_handlers` does, counts the pair (handler before, this
//! one) here and goes on to it. No code is made at run time. At exit the
//! process writes `<file>.<pid>`, a line `<address before> <address> <times>`
//! (hexadecimal, hexadecimal, decimal) per pair; `scripts/bolt-op-pairs.py`
//! makes a profile of the lines.
//!
//! Without the variable an op array costs one test when its handlers are
//! set, and its ops nothing. The threads share one table: only the pairs of a
//! process with one PHP thread (the command line, `php -S`) mean anything.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::sync::{Mutex, OnceLock, PoisonError};

use rustc_hash::FxHashMap;

static FILE: OnceLock<Option<OsString>> = OnceLock::new();
static PAIRS: Mutex<Option<Pairs>> = Mutex::new(None);

#[derive(Default)]
struct Pairs {
    /// The handler that ran last; 0 before the first.
    last: usize,
    times: FxHashMap<(usize, usize), u64>,
}

/// Whether the variable names a file: the ops are counted.
#[inline]
pub(crate) fn wanted() -> bool {
    FILE.get_or_init(|| {
        let file = std::env::var_os("BUZZS_OP_PAIRS").filter(|f| !f.is_empty())?;
        // SAFETY: a function without arguments, for the exit path.
        unsafe { libc::atexit(write_file) };
        Some(file)
    })
    .is_some()
}

/// Counts `handler` after the one before it.
pub(crate) fn note(handler: usize) {
    let mut pairs = PAIRS.lock().unwrap_or_else(PoisonError::into_inner);
    let p = pairs.get_or_insert_default();
    let pair = (std::mem::replace(&mut p.last, handler), handler);
    if let Some(n) = p.times.get_mut(&pair) {
        *n += 1;
    } else {
        // (The table is the process's, not the request's.)
        php_memlimit::persistent(|| p.times.insert(pair, 1));
    }
}

extern "C" fn write_file() {
    let Some(Some(file)) = FILE.get() else { return };
    let mut s = String::new();
    if let Ok(Some(p)) = PAIRS.try_lock().as_deref() {
        let mut pairs: Vec<_> = p.times.iter().collect();
        pairs.sort_unstable();
        for ((from, to), n) in pairs {
            let _ = writeln!(s, "{from:x} {to:x} {n}");
        }
    }
    let mut file = file.clone();
    file.push(format!(".{}", std::process::id()));
    if let Err(e) = std::fs::write(&file, s) {
        eprintln!("BUZZS_OP_PAIRS: {}: {e}", file.display());
    }
}
