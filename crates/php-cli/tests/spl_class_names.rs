// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The class names SplFileInfo, IteratorIterator and ArrayObject take are
//! looked up with the autoloader, and what is said about one that doesn't
//! fit.
//! Expected: php-src master (20945cceae) with `-n` and the same options.

use std::path::Path;
use std::process::Command;

fn same_as_c(script: &str, expected: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/spl_class_names");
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
fn class_names_given_to_spl_are_autoloaded() {
    same_as_c("names.php", include_str!("spl_class_names/names.out"));
}
