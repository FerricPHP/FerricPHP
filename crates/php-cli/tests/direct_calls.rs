// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Calls of builtins with literals and variables only, which are made in one
//! step where nothing can tell (`direct_calls/NAME.php`): their results, and
//! what those that report, throw or convert show. `NAME.out` is the output of
//! PHP 8.5.

use std::path::Path;
use std::process::Command;

fn as_php(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/direct_calls");
    let expected = std::fs::read(dir.join(format!("{name}.out"))).expect("the expected output");
    for opcache in ["0", "1"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args([
                "-n",
                "-d",
                "memory_limit=1G",
                "-d",
                "date.timezone=UTC",
                "-d",
            ])
            .arg(format!("opcache.enable_cli={opcache}"))
            .arg(dir.join(format!("{name}.php")))
            .output()
            .expect("run the script");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&expected),
            "{name}, opcache.enable_cli={opcache}"
        );
    }
}

/// Every kind of argument, and the state the functions give.
#[test]
fn calls() {
    as_php("calls");
}

/// `strict_types`, a namespace's own function, a generator.
#[test]
fn strict() {
    as_php("strict");
}
