// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `XMLReader::$isEmptyElement` tells `<a/>` from `<a></a>`.
//! `cases.out` is PHP 8.5's output.

use std::path::Path;
use std::process::Command;

#[test]
fn only_a_tag_that_closes_itself_is_empty() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/xmlreader_empty_element");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join("cases.php"))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join("cases.out")).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{out:?}");
}
