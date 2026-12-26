// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `foreach` over an object's properties. A plain object (no declared
//! property, no handlers of an extension, not lazy) is read from its
//! dynamic table as `FE_FETCH_R` reads `zobj->properties`; the script has
//! that next to every case that is not one: properties added, removed and
//! added again during the loop, values that are references or objects
//! with destructors, nested loops, loops by reference, classes with
//! declared, static, typed and hooked properties, `__get()`, lazy ghosts
//! and proxies (also made lazy again during the loop).
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/foreach_object_props");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

fn check(script: &str, expected: &str) {
    for jit in ["1", "0"] {
        let shown = run(script, jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "{script}, BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "{script}, BUZZS_JIT={jit}");
    }
}

#[test]
fn property_loops_answer_as_c_does() {
    check("main.php", include_str!("foreach_object_props/main.out"));
}

/// The table underneath changing during the loop: growth, holes, shared
/// and replaced tables, several loops on one object, and
/// `resetAsLazy*()`, which php-src refuses while a loop walks the object.
#[test]
fn property_loops_follow_the_table_as_c_does() {
    check("walk.php", include_str!("foreach_object_props/walk.out"));
}

/// Classes with declared properties: which ones each scope sees (public,
/// protected, private, a parent's private one behind a property of the
/// same name), slots unset and set again, declared and dynamic properties
/// together, lazy ghosts and proxies, more properties than the walk's
/// mask holds.
#[test]
fn declared_property_loops_answer_as_c_does() {
    check(
        "declared.php",
        include_str!("foreach_object_props/declared.out"),
    );
}
