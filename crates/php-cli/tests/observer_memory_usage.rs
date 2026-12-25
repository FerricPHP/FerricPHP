// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The variant upstream's CI runs with zend_test's observer on
//! (`-d zend_test.observer.enabled=1 -d zend_test.observer.show_output=0`):
//! the observer keeps nothing live for the calls it sees, so
//! `memory_get_usage()` around them moves as without it
//! (`ext/standard/tests/serialize/bug81142.phpt`,
//! `ext/openssl/tests/bug79881.phpt`). Expected: `/usr/bin/php8.5 -n`.

use std::process::Command;

fn run(ini: &[&str], code: &str) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_php"));
    cmd.args(["-n", "-d", "extension=zend_test"]);
    for d in ini {
        cmd.args(["-d", d]);
    }
    let out = cmd.args(["-r", code]).output().expect("run the CLI");
    assert!(out.status.success(), "{:?}", out.status);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

const OBSERVED: [&str; 2] = [
    "zend_test.observer.enabled=1",
    "zend_test.observer.show_output=0",
];

#[test]
fn first_calls_keep_no_memory_with_the_observer_on() {
    let code = r#"
function up($v) { return strtoupper($v); }
$mem0 = memory_get_usage();
$ctr = 0;
unserialize(serialize(["foo_$ctr" => 1]));
$mem1 = memory_get_usage();
var_dump($mem1 - $mem0);
$mem0 = memory_get_usage();
$s = up("x") . implode(",", str_split("ab"));
unset($s);
$mem1 = memory_get_usage();
var_dump($mem1 - $mem0);
"#;
    let want = "int(0)\nint(0)\n";
    assert_eq!(run(&[], code), want);
    assert_eq!(run(&OBSERVED, code), want);
}
