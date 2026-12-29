// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The array given to `new ArrayObject()`, `new ArrayIterator()` or
//! `exchangeArray()` is stored itself when nobody else holds it, and copied
//! when somebody does (`spl_array_set_array`): the memory at the peak, who
//! sees a write, and the possible roots. `cases.out` is PHP 8.5's output.

use std::path::Path;
use std::process::Command;

#[test]
fn an_array_nobody_else_holds_is_stored_itself() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/array_object_storage");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join("cases.php"))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join("cases.out")).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
}
