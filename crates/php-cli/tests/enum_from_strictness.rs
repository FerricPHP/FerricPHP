// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! An enum's `from()` and `tryFrom()` parse their argument in their
//! caller's mode (`ZEND_ARG_USES_STRICT_TYPES()`): code of an included
//! file that declares `strict_types=1` gets a `TypeError` for `"1"` into
//! an int-backed enum even when the main script does not declare it.
//! Symfony's JsonStreamer generates such readers. Expected output from
//! `php8.5 -n`.

use std::process::Command;

const MAIN: &str = r#"<?php
enum IntE: int { case A = 1; }
enum StrE: string { case A = '1'; }
set_error_handler(function ($no, $m) { echo "[", $m, "] "; return true; });
$f = require __DIR__ . '/strict.php';
foreach (['1', 1.0, 1, true, null] as $v) {
    echo var_export($v, true), ': ', $f($v), ' | ', strict_from('IntE', $v), ' | ', strict_try('StrE', $v), ' | ';
    try { echo var_export(IntE::tryFrom($v), true); } catch (\TypeError $t) { echo $t->getMessage(); }
    echo "\n";
}
"#;

const STRICT: &str = r#"<?php declare(strict_types=1);
function strict_from(string $e, mixed $v): string { try { return var_export($e::from($v), true); } catch (\TypeError $t) { return $t->getMessage(); } }
function strict_try(string $e, mixed $v): string { try { return var_export($e::tryFrom($v), true); } catch (\TypeError $t) { return $t->getMessage(); } }
return static function (mixed $v): string {
    $p['k'] = static function ($d) { try { return var_export(\IntE::tryFrom($d), true); } catch (\TypeError $t) { return 'TypeError: ' . $t->getMessage(); } };
    return $p['k']($v);
};
"#;

const EXPECTED: &str = r#"'1': TypeError: IntE::tryFrom(): Argument #1 ($value) must be of type int, string given | IntE::from(): Argument #1 ($value) must be of type int, string given | \StrE::A | \IntE::A
1.0: TypeError: IntE::tryFrom(): Argument #1 ($value) must be of type int, float given | IntE::from(): Argument #1 ($value) must be of type int, float given | StrE::tryFrom(): Argument #1 ($value) must be of type string, float given | \IntE::A
1: \IntE::A | \IntE::A | StrE::tryFrom(): Argument #1 ($value) must be of type string, int given | \IntE::A
true: TypeError: IntE::tryFrom(): Argument #1 ($value) must be of type int, true given | IntE::from(): Argument #1 ($value) must be of type int, true given | StrE::tryFrom(): Argument #1 ($value) must be of type string, true given | \IntE::A
NULL: TypeError: IntE::tryFrom(): Argument #1 ($value) must be of type int, null given | IntE::from(): Argument #1 ($value) must be of type int, null given | StrE::tryFrom(): Argument #1 ($value) must be of type string, null given | [IntE::tryFrom(): Passing null to parameter #1 ($value) of type string|int is deprecated] NULL
"#;

#[test]
fn enum_from_parses_in_its_callers_mode() {
    let dir = std::env::temp_dir().join(format!("enum_from_strict_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("main.php"), MAIN).expect("write main");
    std::fs::write(dir.join("strict.php"), STRICT).expect("write strict");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(dir.join("main.php"))
        .output()
        .expect("run php");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "status {:?}", out.status);
    assert_eq!(String::from_utf8_lossy(&out.stdout), EXPECTED);
}
