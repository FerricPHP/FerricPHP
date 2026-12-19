// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A class with a 10 MB name, declared by `eval()`, costs a few copies of
//! the name while it compiles (`Zend/tests/bug43128.phpt` runs it under a
//! 128,000,000-byte `memory_limit`). C keeps 3 copies at its peak; this
//! compiler keeps 8, and the test fails at 9, where the class declaration
//! compile kept two more temporary copies than it needs.
//! Expected: `/usr/bin/php8.5 -n` ("under nine", then the class works).

use std::process::Command;

#[test]
fn a_long_class_name_is_not_copied_over_and_over() {
    let code = r#"
$a = str_repeat("a", 10 * 1024 * 1024);
$src = "class $a {}";
memory_reset_peak_usage();
$before = memory_get_usage();
eval($src);
$copies = (memory_get_peak_usage() - $before) / strlen($a);
echo $copies < 9 ? "under nine" : "nine or more", "\n";
var_dump(class_exists($a), $a instanceof $a, get_class(new $a) === $a);
"#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", code])
        .output()
        .expect("run the CLI");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "under nine\nbool(true)\nbool(false)\nbool(true)\n"
    );
    assert!(out.status.success(), "{:?}", out.status);
}
