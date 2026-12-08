// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Object numbers after objects with destructors are released together
//! with objects without one: php-src runs a destructor inside the release,
//! so that object's handle reaches the free list before the handles
//! released after it; ours runs at the next safe point and the later
//! handles wait behind it. Expected output: php-src master (cb90f9a2377).

use std::io::Write;
use std::process::{Command, Stdio};

/// Runs `source` (from standard input) with no php.ini.
fn run(source: &str) -> String {
    run_with(&[], source)
}

/// [`run`] with more command-line options.
fn run_with(options: &[&str], source: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .args(options)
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

/// An array of a destructed and a plain object, and a function's locals.
#[test]
fn arrays_and_locals() {
    assert_eq!(
        run(r#"<?php
class B { function __destruct() { echo "dB\n"; } } class A {}
$arr = [new B, new A]; unset($arr);
$x = new stdClass; $y = new stdClass; var_dump(spl_object_id($x), spl_object_id($y));
$arr = [new A, new B, new A]; $arr = null;
$p = new stdClass; $q = new stdClass; $r = new stdClass; var_dump(spl_object_id($p), spl_object_id($q), spl_object_id($r));
function f() { $l = new B; $m = new A; } f();
$s = new stdClass; $t = new stdClass; var_dump(spl_object_id($s), spl_object_id($t));
"#),
        r#"dB
int(2)
int(1)
dB
int(5)
int(4)
int(3)
dB
int(7)
int(6)
"#
    );
}

/// Several destructors, objects made inside them, nested containers, a
/// destructor that keeps its object, a generator's locals.
#[test]
fn nested_and_resurrected() {
    assert_eq!(
        run(r#"<?php
class B { public $n; function __construct($n = 0) { $this->n = $n; } function __destruct() { echo "dB{$this->n} new:", spl_object_id(new stdClass), "\n"; } }
class A { public $c; }
class R { static $keep = []; function __destruct() { echo "dR\n"; self::$keep[] = $this; } }
function ids(...$o) { return implode(',', array_map('spl_object_id', $o)); }
$arr = [new B(1), new A, new B(2), new A]; unset($arr);
echo "1: ", ids(new stdClass, $k1 = new stdClass, $k2 = new stdClass, $k3 = new stdClass), "\n";
$a = new A; $a->c = [new B(3), new A]; unset($a);
echo "2: ", ids($m1 = new stdClass, $m2 = new stdClass, $m3 = new stdClass), "\n";
$arr = [new R, new A, new A]; unset($arr);
echo "3: ", ids($n1 = new stdClass, $n2 = new stdClass, $n3 = new stdClass), "\n";
function g() { $b = new B(4); yield 1; $x = new A; yield 2; }
foreach (g() as $v) { if ($v == 2) break; }
echo "4: ", ids($o1 = new stdClass, $o2 = new stdClass), "\n";
$x = [new A, new B(5)]; $y = new A; unset($x, $y);
echo "5: ", ids($p1 = new stdClass, $p2 = new stdClass, $p3 = new stdClass), "\n";
"#),
        r#"dB1 new:5
dB2 new:2
1: 4,3,2,1
dB3 new:7
2: 4,6,5
dR
3: 9,8,10
dB4 new:15
4: 12,11
dB5 new:14
5: 15,13,14
"#
    );
}
