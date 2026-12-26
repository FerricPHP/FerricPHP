// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `new static`, `new self` and `new parent` (`ZEND_NEW` with the class
//! fetched from the running function) at sites that run more than once:
//! the class each names in a static call (through the class, a subclass,
//! an object), in a method, in closures (unbound, bound to a scope, to an
//! object) and in a trait's method; a class with no constructor, with a
//! private or a protected one seen from inside and from a subclass; an
//! abstract class and an enum; no class scope and a scope without a
//! parent; classes with an internal parent.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/new_fetched_class");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

#[test]
fn new_of_a_fetched_class_names_the_class_c_names() {
    let expected = include_str!("new_fetched_class/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
