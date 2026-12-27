// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a step of `foreach` does with what its variables held before
//! (`ZEND_FE_FETCH_R`): counted, last handles, references, the array itself.
//! Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

#[test]
fn a_step_of_foreach_lets_go_of_the_old_values() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/foreach_steps");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg("main.php")
        .current_dir(&dir)
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout);
    let expected = include_str!("foreach_steps/main.out");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}
