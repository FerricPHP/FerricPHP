// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The seventh direct-leaf group (`direct/extra.rs`): `htmlspecialchars`,
//! `ucfirst`, `trim`, `str_pad`, `str_split`, `levenshtein`,
//! `similar_text`, `version_compare` and friends, called three times so
//! that the later rounds run from the tape. Shapes the direct function
//! declines (warnings, `ValueError`s) must still report exactly as the
//! generic path does. Expected output (`direct_extra.out`) from
//! `/usr/bin/php8.5`.

use super::common;

use php_vm::VmOptions;
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

#[derive(Clone, Default)]
struct Sink(Rc<RefCell<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn extra_group_matches_php() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    vm.run_script(include_bytes!("direct_extra.php"), "t.php");
    drop(vm);
    let out = sink.0.borrow().clone();
    assert_eq!(out, include_bytes!("direct_extra.out"));
}

/// `explode()` with every kind of limit (none, 0, 1, below, at and above
/// the number of pieces, negative), a separator that does not occur, an
/// empty string and multi-byte separators: the direct function's list
/// built to size, the string itself when nothing splits, as php8.5 gives
/// them.
#[test]
fn explode_limits_match_php() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    vm.run_script(include_bytes!("direct_explode.php"), "t.php");
    drop(vm);
    let out = sink.0.borrow().clone();
    assert_eq!(out, include_bytes!("direct_explode.out"));
}
