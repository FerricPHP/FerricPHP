// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! opcache's block pass merges consecutive literal `echo`s into the LATER
//! one (`zend_optimize_block()`: `MAKE_NOP(last_op)`), so output started at
//! the last echo's line; any literal but a float merges. A file newer than
//! `opcache.file_update_protection` is compiled by
//! `accelerator_orig_compile_file()`, without the optimizer: its echoes
//! keep their own lines. Expected: php-src master (cb90f9a2377).

use std::process::Command;
use std::time::{Duration, SystemTime};

const SCRIPT: &str = "<?php\necho \"a\";\necho 1;\necho true;\necho null;\necho \"z\\n\";\n\
                      echo headers_sent($f, $l) ? \"$l\\n\" : \"no\\n\";\n";

fn run(name: &str, age: Duration) -> String {
    let dir = std::env::temp_dir().join(format!("echo-merge-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("m.php");
    std::fs::write(&path, SCRIPT).expect("write the script");
    let file = std::fs::File::options()
        .write(true)
        .open(&path)
        .expect("open the script");
    file.set_modified(SystemTime::now() - age)
        .expect("set its mtime");
    drop(file);
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "opcache.enable_cli=1"])
        .arg(&path)
        .output()
        .expect("run the script");
    let _ = std::fs::remove_dir_all(&dir);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
#[ignore = "master's compiler to C's ops does not merge echoes under opcache yet (zend_optimize_block)"]
fn merged_echo_has_the_last_line() {
    assert_eq!(run("old", Duration::from_secs(60)), "a11z\n6\n");
}

#[test]
fn a_file_too_new_for_opcache_is_not_optimized() {
    assert_eq!(run("new", Duration::ZERO), "a11z\n2\n");
}
