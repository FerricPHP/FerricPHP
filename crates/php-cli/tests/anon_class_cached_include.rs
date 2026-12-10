// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! A file with a `new class` included twice from the script cache: the
//! cached copy carries the class's generated name, so the second include
//! declares the same name again. `ZEND_DECLARE_ANON_CLASS`
//! (Zend/zend_vm_def.h) finds the key in the class table and uses the class
//! already there; both objects are of one class
//! (Zend/tests/bug72594.phpt under a file cache). Expected output from
//! `/usr/bin/php8.5 -d opcache.enable_cli=1 -d opcache.file_cache_only=1`.

use std::path::PathBuf;
use std::process::Command;

#[test]
fn a_cached_file_included_twice_shares_its_anonymous_class() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("anon_class_cached_include");
    let cache = dir.join("cache");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&cache).expect("create cache dir");
    let path = dir.join("main.php");
    std::fs::write(&path, SCRIPT).expect("write script");
    // The first run fills the cache, the second one reads all of it.
    for _ in 0..2 {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .arg("-n")
            .args(["-d", "opcache.enable=1", "-d", "opcache.enable_cli=1"])
            .args(["-d", "opcache.file_cache_only=1"])
            .args(["-d", "opcache.validate_timestamps=0"])
            // A file written this second is otherwise not cached at all.
            .args(["-d", "opcache.file_update_protection=0"])
            .arg("-d")
            .arg(format!("opcache.file_cache={}", cache.display()))
            .arg(&path)
            .output()
            .expect("spawn php");
        assert_eq!(String::from_utf8_lossy(&out.stdout), EXPECTED);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const SCRIPT: &str = r"<?php
if (isset($runtime)) {
    return new class {
        public $bar;
        public function bing($foo = null) { if ($foo) $foo->bing(); return 'ok'; }
    };
}
$runtime = 1;
$a = require __FILE__;
$b = require __FILE__;
var_dump(get_class($a) === get_class($b), $a instanceof $b, $b->bing($a));
var_dump(get_class_methods($a), get_object_vars($a));
";

const EXPECTED: &str = r#"bool(true)
bool(true)
string(2) "ok"
array(1) {
  [0]=>
  string(4) "bing"
}
array(1) {
  ["bar"]=>
  NULL
}
"#;
