// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Builtin functions that take a short way for common arguments:
//! `min()`/`max()` of three or more values compared where they are (no
//! copy; references take the general way), and the frameless loose
//! `in_array()` over arrays holding nulls, booleans, arrays and floats.
//! Loops repeat the calls so the JIT's rounds run them too.
//! Expected output: PHP 8.5.

use std::io::Write;
use std::process::{Command, Stdio};

/// Runs `source` (read from standard input) with no php.ini, every error
/// shown and none logged.
fn run(source: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args([
            "-n",
            "-d",
            "memory_limit=1G",
            "-d",
            "log_errors=0",
            "-d",
            "display_errors=1",
            "-d",
            "error_reporting=-1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(source.as_bytes())
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn min_max_match_php() {
    assert_eq!(
        run(r#####"<?php
$x = 7; $r = &$x; $s = 'abc';
var_dump(max(1, 5, 3), min(1, 5, 3), max(1.5, 2, -1), min('10', 9, '9.5'), max($r, 3, 4), min($r, 8, 9), max('abc', 'abd', 'ab'), max([1, 2], [1, 3], 5), min(null, 0, false), max(true, 2, 1));
var_dump(max([4, 9, 2]), min([4, 9, 2]), max(['a' => 1, 'b' => 3]), max(NAN, 1, 2), max(1, NAN, 2), min(INF, -INF, 0));
function refs(&$a, &$b) { return [max($a, $b, 0), min($a, $b, 100)]; } $p = 3; $q = 50; var_dump(refs($p, $q));
$arr = [3, 1]; var_dump(max(...$arr, ...[7, 2]), min(...[5, 6, 4]));
try { max([]); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { max(5); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { max(); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
var_dump(max(new stdClass, 1, 2) instanceof stdClass, max('1e3', '999', 5));
$t = 0; for ($i = 0; $i < 3000; $i++) { $t += max($i % 7, 3, $i % 5) + min($i, 2, 9); } var_dump($t);
"#####),
        r#####"int(5)
int(1)
int(2)
int(9)
int(7)
int(7)
string(3) "abd"
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(3)
}
NULL
bool(true)
int(9)
int(2)
int(3)
float(NAN)
int(2)
float(-INF)
array(2) {
  [0]=>
  int(50)
  [1]=>
  int(3)
}
int(7)
int(4)
max(): Argument #1 ($value) must contain at least one element
max(): Argument #1 ($value) must be of type array, int given
max() expects at least 1 argument, 0 given

Notice: Object of class stdClass could not be converted to int in Standard input code on line 10

Notice: Object of class stdClass could not be converted to int in Standard input code on line 10
bool(false)
string(3) "1e3"
int(17908)
"#####
    );
}

#[test]
fn loose_in_array_matches_php() {
    assert_eq!(
        run(r#####"<?php
$needles = ['', '0', '1', 'a', 'abc', '1.0', ' 1', '1 ', '1e0', 'null', 'false', 0, 1, -1, 2, PHP_INT_MAX, 9007199254740993];
$hays = [[], [null], [false], [true], [[]], [[1]], [0.0], [1.0], [-1.0], [0.5], [9007199254740992.0], [NAN], [INF], [null, false, [], 1.5], ['x', [1], null], [1, 'a', [2], true]];
foreach ($needles as $n) { $row = ''; foreach ($hays as $h) { $row .= in_array($n, $h) ? '1' : '0'; } echo var_export($n, true), ' ', $row, "\n"; }
$t = 0; for ($i = 0; $i < 3000; $i++) { foreach ($needles as $n) { $t += in_array($n, [null, [], false, 1.0]) ? 1 : 0; } } var_dump($t);
"#####),
        r#####"'' 0110000000000110
'0' 0010001000000100
'1' 0001000100000001
'a' 0001000000000001
'abc' 0001000000000001
'1.0' 0001000100000001
' 1' 0001000100000001
'1 ' 0001000100000001
'1e0' 0001000100000001
'null' 0001000000000001
'false' 0001000000000001
0 0110001000000110
1 0001000100000001
-1 0001000010000001
2 0001000000000001
9223372036854775807 0001000000000001
9007199254740993 0001000000100001
int(27000)
"#####
    );
}
