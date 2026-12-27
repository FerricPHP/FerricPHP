// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Calls that `IteratorIterator`, `RecursiveIteratorIterator` and their
//! subclasses hand on to the inner iterator are no `__call()` of the class:
//! neither reflection nor `method_exists()` shows one, and a subclass may
//! declare its own with any signature.
//! Expected: php-src master (20945cceae) with `-n` and the same options.

use std::path::Path;
use std::process::Command;

fn same_as_c(script: &str, expected: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(script)
        .current_dir(&dir)
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}

#[test]
fn forwarded_calls_are_no_method() {
    same_as_c(
        "iterator_forwarding.php",
        include_str!("iterator_forwarding.out"),
    );
}

/// The call is the inner iterator's own: `$this`, the class `static` stands
/// for, references, traces, callables; and a call site sees iterators of one
/// class around objects of others.
#[test]
fn forwarded_calls_run_on_the_inner_iterator() {
    same_as_c(
        "iterator_forwarding_calls.php",
        include_str!("iterator_forwarding_calls.out"),
    );
}
