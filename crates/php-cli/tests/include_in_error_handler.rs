// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! PHP code that runs while an `include` is being set up, and includes files
//! itself: the handler of its warning, a class loader, a stream wrapper,
//! `__toString()` of its operand, and fibers that wait in one of these. The
//! outer include keeps its value (`false` when it failed) and its frame.
//! The `.out` files are PHP 8.5's output.

use std::path::Path;
use std::process::Command;

fn compare(name: &str) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/include_in_error_handler");
    let dir = std::env::temp_dir().join(format!("php-include-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder for the included files");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join(format!("{name}.php")))
        .arg(&dir)
        .output()
        .expect("run the CLI");
    let _ = std::fs::remove_dir_all(&dir);
    let expected = std::fs::read_to_string(here.join(format!("{name}.out"))).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{out:?}");
    assert!(out.status.success(), "{out:?}");
}

/// Twelve kinds of handlers, each called by a failing include in fourteen
/// places.
#[test]
fn an_include_that_failed_is_false_whatever_its_handler_includes() {
    compare("handlers");
}

/// Stream wrappers, `__toString()`, the compiler's diagnostics, class loaders
/// and fibers, ended in several orders.
#[test]
fn includes_made_while_another_is_set_up() {
    compare("others");
}
