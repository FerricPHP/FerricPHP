// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ZEND_INIT_STATIC_METHOD_CALL` of a method of an internal class at a
//! site that runs more than once, which keeps the method it found
//! (`parent::__construct()`, `parent::format()`, `DateTime::createFromFormat()`):
//! a method that is not static runs on the caller's object when that is an
//! instance of the class, and is refused when it is not; a static one gets
//! the called scope `self::` and `parent::` forward; `static::` finds an
//! internal method for one class and a user's for another; no access,
//! an abstract method and an undefined one are told every time.
//! `Cls::__construct()` (`parent::__construct()`) takes the class's
//! constructor, a user's or an internal one, whoever may call it: only a
//! private one on an object of another class is refused ("Cannot call
//! private"), and any without an object of the class ("Non-static
//! method").
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/static_builtin_sites");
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
fn a_site_keeps_the_internal_method_a_class_call_found() {
    let expected = include_str!("static_builtin_sites/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
