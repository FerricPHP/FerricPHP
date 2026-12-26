// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `catch (Alias $e)` catches what the `class_alias()` stands for.
//! Expected: `/usr/bin/php8.5 -n -d memory_limit=1G main.php`.

use std::process::Command;

#[test]
fn catch_takes_a_class_by_its_alias() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/catch_alias");
    let want = std::fs::read_to_string(format!("{dir}/expected.out")).expect("the expected output");
    for opcache in ["0", "1"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "memory_limit=1G", "-d"])
            .arg(format!("opcache.enable_cli={opcache}"))
            .arg("main.php")
            .current_dir(dir)
            .output()
            .expect("run php");
        assert_eq!(String::from_utf8_lossy(&out.stdout), want);
    }
}
