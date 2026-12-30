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

/// A builtin called back by a builtin (its ZPP vectors come from the pool
/// that `memory_get_usage()` empties) keeps nothing, the first time too.
#[test]
fn internal_callbacks_keep_no_memory_with_the_observer_on() {
    let code = r#"
$x = ["x"];
$m0 = memory_get_usage(); array_map("strlen", $x); $m1 = memory_get_usage();
echo $m1 - $m0, " ";
$m0 = memory_get_usage(); array_map("strlen", $x); $m1 = memory_get_usage();
echo $m1 - $m0, " ";
$m0 = memory_get_usage(); array_filter($x, "strlen"); $m1 = memory_get_usage();
echo $m1 - $m0, " ";
$y = [3, 1, 2];
$m0 = memory_get_usage(); usort($y, "strcmp"); $m1 = memory_get_usage();
echo $m1 - $m0, " ";
$z = array_map(fn($v) => memory_get_usage(), [1, 2]);
echo $z[1] - $z[0], "\n";
"#;
    // usort() separates the literal array $y holds, in php-src too (248
    // bytes there and in our debug build, 240 in an optimized one).
    let plain = run(&[], code);
    assert!(
        ["0 0 0 248 0\n", "0 0 0 240 0\n"].contains(&plain.as_str()),
        "{plain}"
    );
    assert_eq!(run(&OBSERVED, code), plain);
}
