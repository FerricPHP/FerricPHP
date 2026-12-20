// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Whether an array function returns a new array or its argument, as
//! `debug_zval_dump()` shows in the refcount. C returns the argument itself
//! (`ZVAL_COPY`) only where its code says so: `array_unique()` of at most
//! one element, `array_merge()` of two arrays one of which is empty (the
//! other, when it is a list without holes or has only string keys),
//! `array_values()` of a list without holes. `array_chunk()`,
//! `array_change_key_case()`, `array_replace_recursive()` and
//! `array_unique()` build a new array even when nothing changes. Each
//! function is called directly, by name and through `call_user_func()`.
//!
//! Expected: `/usr/bin/php8.5` (php-src master returns the same).

use std::process::Command;

const SCRIPT: &str = r#"<?php
function mkl(...$v) { return $v; }
$l = mkl(1, 2, 3); $one = mkl(5); $k = ['a' => intval('1'), 'b' => intval('2')]; $e = mkl();
// The result's refcount in the dump: 2 for a new array (the parameter
// and the dump's argument), 3 when an argument's variable holds it too.
function kind($r) { ob_start(); debug_zval_dump($r); preg_match('/refcount\((\d+)\)/', ob_get_clean(), $c);
    return match ((int) $c[1]) { 2 => 'new', 3 => 'shared', default => $c[1] }; }
echo 'array_chunk($l, 5)[0]: ', kind(array_chunk($l, 5)[0]), ' ', kind(('array_chunk')($l, 5)[0]), ' ', kind(call_user_func('array_chunk', $l, 5)[0]), "\n";
echo 'array_change_key_case($l): ', kind(array_change_key_case($l)), ' ', kind(('array_change_key_case')($l)), ' ', kind(call_user_func('array_change_key_case', $l)), "\n";
echo 'array_replace_recursive($l): ', kind(array_replace_recursive($l)), ' ', kind(('array_replace_recursive')($l)), ' ', kind(call_user_func('array_replace_recursive', $l)), "\n";
echo 'array_unique($l): ', kind(array_unique($l)), ' ', kind(('array_unique')($l)), ' ', kind(call_user_func('array_unique', $l)), "\n";
echo 'array_unique($k): ', kind(array_unique($k)), ' ', kind(('array_unique')($k)), ' ', kind(call_user_func('array_unique', $k)), "\n";
echo 'array_unique($one): ', kind(array_unique($one)), ' ', kind(('array_unique')($one)), ' ', kind(call_user_func('array_unique', $one)), "\n";
echo 'array_merge($l, $e): ', kind(array_merge($l, $e)), ' ', kind(('array_merge')($l, $e)), ' ', kind(call_user_func('array_merge', $l, $e)), "\n";
echo 'array_merge($e, $k): ', kind(array_merge($e, $k)), ' ', kind(('array_merge')($e, $k)), ' ', kind(call_user_func('array_merge', $e, $k)), "\n";
echo 'array_replace($l): ', kind(array_replace($l)), ' ', kind(('array_replace')($l)), ' ', kind(call_user_func('array_replace', $l)), "\n";
echo 'array_slice($l, 0): ', kind(array_slice($l, 0)), ' ', kind(('array_slice')($l, 0)), ' ', kind(call_user_func('array_slice', $l, 0)), "\n";
echo 'array_values($l): ', kind(array_values($l)), ' ', kind(('array_values')($l)), ' ', kind(call_user_func('array_values', $l)), "\n";
"#;

const EXPECTED: &str = "\
array_chunk($l, 5)[0]: new new new
array_change_key_case($l): new new new
array_replace_recursive($l): new new new
array_unique($l): new new new
array_unique($k): new new new
array_unique($one): shared shared shared
array_merge($l, $e): shared shared shared
array_merge($e, $k): shared shared shared
array_replace($l): new new new
array_slice($l, 0): new new new
array_values($l): shared shared shared
";

#[test]
fn array_functions_share_their_argument_only_where_c_does() {
    let path = std::env::temp_dir().join(format!("array-sharing-{}.php", std::process::id()));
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
