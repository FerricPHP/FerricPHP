// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! An assignment to an element that is a reference is made once the walk to
//! it is over (`Step::RefAssign`): after the offset's warnings, and not when
//! a handler throws at one. Expected: `/usr/bin/php8.5 -n` with the same
//! options.

use std::path::Path;
use std::process::Command;

#[test]
fn a_reference_element_is_assigned_after_the_warnings() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/reference_element_assign");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg("main.php")
        .current_dir(&dir)
        .output()
        .expect("run php");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        include_str!("reference_element_assign/main.out")
    );
}
