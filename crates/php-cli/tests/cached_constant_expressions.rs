// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A script that comes from opcache's cache is the script that was compiled:
//! its constant expressions keep their rules ("Fetching properties on
//! non-enums in constant expressions is not allowed"), its attributes the
//! text of their arguments.
//! Expected: `/usr/bin/php8.5 -n -d memory_limit=1G main.php`.

use std::path::PathBuf;
use std::process::Command;

/// `main.php`'s output, with more settings.
fn run(settings: &[String]) -> String {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/cached_constant_expressions"
    );
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .args(settings.iter().flat_map(|s| ["-d", s]))
        .arg("main.php")
        .current_dir(dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_cached_script_keeps_the_rules_of_constant_expressions() {
    let want = include_str!("cached_constant_expressions/expected.out");
    assert_eq!(run(&[]), want, "without opcache");
    let cache = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cached_constant_expressions");
    let _ = std::fs::remove_dir_all(&cache);
    std::fs::create_dir_all(&cache).expect("a directory for the cache");
    let settings = [
        "opcache.enable_cli=1".to_string(),
        "opcache.file_update_protection=0".to_string(),
        format!("opcache.file_cache={}", cache.display()),
    ];
    assert_eq!(run(&settings), want, "compiled and stored");
    assert!(
        std::fs::read_dir(&cache).is_ok_and(|mut d| d.next().is_some()),
        "stored"
    );
    assert_eq!(run(&settings), want, "from the cache");
    let _ = std::fs::remove_dir_all(&cache);
}
