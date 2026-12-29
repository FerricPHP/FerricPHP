// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a copied array looks like (`zend_array_dup`): order, holes, the next
//! free key, the internal pointer, `foreach` by reference going on in it, and
//! references only the original holds. `cases.out` is PHP 8.5's output.

use std::path::Path;
use std::process::Command;

#[test]
fn a_copy_is_what_php_makes_of_it() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/array_copies");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join("cases.php"))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join("cases.out")).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
}
