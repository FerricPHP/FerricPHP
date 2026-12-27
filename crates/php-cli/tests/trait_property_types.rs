// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A trait's property of type `self` or `parent`, in a class and again in one
//! that extends it: valid, though the names mean other classes, and named as
//! the class they mean where it is not.
//! Expected: `/usr/bin/php8.5 -n -d memory_limit=1G main.php`.

use std::process::Command;

#[test]
fn a_property_type_written_alike_is_the_same_type() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/trait_property_types");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "main.php"])
        .current_dir(dir)
        .output()
        .expect("run php");
    let want = std::fs::read_to_string(format!("{dir}/expected.out")).expect("the expected output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), want);
}
