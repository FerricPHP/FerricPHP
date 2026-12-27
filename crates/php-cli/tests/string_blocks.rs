// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! String functions that work on many bytes a step (`addslashes()`,
//! `strcmp()`, `str_replace()`, `explode()`, `base64_*()`): every length
//! around the steps with the byte they look for at every place; and
//! `array_merge_recursive()` of lists, whose elements are not looked at.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

#[test]
fn every_length_and_place() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/string_blocks");
    let expected = include_str!("string_blocks/main.out");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join("main.php"))
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}
