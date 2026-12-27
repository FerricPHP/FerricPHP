// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Values as `serialize()` and `unserialize()` see them.
//! Expected: php-src master (20945cceae) with `-n` and the same options.

use std::path::Path;
use std::process::Command;

fn run(script: &str, limit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/serialize_shapes");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .args(["-d", &format!("memory_limit={limit}")])
        .args(script.split(' '))
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

fn same_as_c(script: &str, expected: &str) {
    let shown = run(script, "1G");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}

/// Which enum cases a constant expression, `constant()` and `unserialize()`
/// make.
#[test]
fn enum_cases_made_one_by_one() {
    same_as_c("enums.php", include_str!("serialize_shapes/enums.out"));
}
