// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Static properties at a site that runs more than once, where the
//! property found first is kept for the request: a typed property assigned
//! (`ZEND_ASSIGN_STATIC_PROP`: coerced or refused each time, the value
//! replaced released at once, a reference it holds written through), and
//! one passed to a function not known when the call was compiled
//! (`ZEND_FETCH_STATIC_PROP_FUNC_ARG`: its value, or a reference to it for
//! a parameter taken by reference). What a first access tells is told by
//! every one: no access, not initialized, a trait's property.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/static_prop_sites");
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
fn a_site_keeps_the_static_property_and_checks_each_write() {
    let expected = include_str!("static_prop_sites/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
