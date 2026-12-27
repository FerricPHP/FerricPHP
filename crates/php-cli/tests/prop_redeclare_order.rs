// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A child property that is wrong in two ways is reported for the first
//! one `do_inherit_property()` checks: static, readonly, set visibility,
//! then the access level. Expected: `/usr/bin/php8.5`.

use std::process::Command;

fn fatal(code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-r", code])
        .output()
        .expect("run php");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let line = text.lines().find(|l| l.contains("Fatal error"));
    let line = line.unwrap_or_default();
    line.split(" in ").next().unwrap_or_default().to_owned()
}

#[test]
fn a_readonly_mismatch_is_reported_before_the_access_level() {
    for (code, expected) in [
        (
            "class A { public readonly string $name; } class B extends A { private $name; }",
            "Cannot redeclare readonly property A::$name as non-readonly B::$name",
        ),
        (
            "class A { public string $name; } class B extends A { protected readonly int $name; }",
            "Cannot redeclare non-readonly property A::$name as readonly B::$name",
        ),
        (
            "class A { public string $name; } class B extends A { protected string $name; }",
            "Access level to B::$name must be public (as",
        ),
        (
            "class A { public readonly string $name; } class B extends A { static private $name; }",
            "Cannot redeclare non static A::$name as static B::$name",
        ),
    ] {
        assert_eq!(fatal(code), format!("Fatal error: {expected}"), "{code}");
    }
}
