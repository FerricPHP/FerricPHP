// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A new exception's `file` is a new string with the script's name
//! (`ZVAL_STRING(&tmp, zend_get_executed_filename())` in
//! `zend_default_exception_new`), not the script's own name string, which
//! every function of the script holds: `debug_zval_dump()` shows the
//! string's own count.
//!
//! Expected: `/usr/bin/php8.5` (php-src master does the same).

use std::process::Command;

const SCRIPT: &str = r#"<?php
function f() { return new Exception; }
$e = f();
var_dump($e->getFile() === __FILE__);
ob_start(); debug_zval_dump($e->getFile()); echo preg_replace('/^.*" /', '', ob_get_clean());
ob_start(); debug_zval_dump((new Error)->getFile()); echo preg_replace('/^.*" /', '', ob_get_clean());
var_dump(f()->getTrace()[0]['file'] === __FILE__);
"#;

const EXPECTED: &str = "bool(true)\nrefcount(2)\nrefcount(1)\nbool(true)\n";

#[test]
fn a_new_exception_gets_its_own_file_string() {
    let path = std::env::temp_dir().join(format!("exception-file-{}.php", std::process::id()));
    std::fs::write(&path, SCRIPT).expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(&path)
        .output()
        .expect("run the script");
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        EXPECTED,
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
