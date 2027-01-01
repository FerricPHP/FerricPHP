// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What can be done to the object of a DOM node, list or map
//! (`dom_objects/nodes.php`), whose properties are virtual: it stores none.
//! `nodes.out` is the output of PHP 8.5.

use std::path::Path;
use std::process::Command;

#[test]
fn objects_without_stored_properties() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dom_objects");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .arg(dir.join("nodes.php"))
        .output()
        .expect("run php");
    let expected = std::fs::read(dir.join("nodes.out")).expect("the expected output");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&expected)
    );
}
