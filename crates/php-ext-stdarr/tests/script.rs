// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! End-to-end tests: PHP scripts run on a VM with the `standard` array
//! binding. Expected outputs come from PHP itself.

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use php_vm::ext::Extension;
use php_vm::{Vm, VmOptions};

/// A `Write` sink shared with the test.
#[derive(Clone, Default)]
struct Sink(Rc<RefCell<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn run(code: &str) -> String {
    let sink = Sink::default();
    let ext = php_ext_stdarr::StdArray;
    let exts: [&dyn Extension; 1] = [&ext];
    let mut vm = Vm::with_extensions(&VmOptions::default(), Box::new(sink.clone()), &exts);
    vm.run_script(code.as_bytes(), "t.php");
    drop(vm);
    let out = sink.0.borrow().clone();
    String::from_utf8_lossy(&out).into_owned()
}

/// bug72369: `array_merge()` unwraps a singleton reference and keeps the
/// interned literal (matches PHP's `debug_zval_dump` output).
#[test]
fn merged_unwrapped_reference_retains_interned_string() {
    let output = run(r"<?php
$x = 'xxx';
$d = ['test' => &$x];
unset($x);
$a = ['test' => 'yyy'];
$a = array_merge($a, $d);
debug_zval_dump($a);
");
    assert_eq!(
        output,
        "array(1) refcount(2){\n  [\"test\"]=>\n  string(3) \"xxx\" interned\n}\n"
    );
}

/// A builtin's callable argument is not held past the call: once the
/// variable is unset, what the closure captured is destructed at once.
/// (The resolution the parameter's check made stayed with the VM until
/// the next builtin call, so the destructor ran a statement late.)
/// Expected output from php8.5.
#[test]
fn a_callable_argument_is_released_with_the_call() {
    let output = run(r"<?php
class Held { function __destruct() { echo 'released', PHP_EOL; } }
function mk() { $h = new Held; return function ($x) use ($h) { return $x; }; }
$f = mk(); array_map($f, [1]); unset($f); echo 'after array_map', PHP_EOL;
$f = mk(); $a = [2, 1]; usort($a, $f); unset($f); echo 'after usort', PHP_EOL;
$f = mk(); array_filter([1], $f); unset($f); echo 'after array_filter', PHP_EOL;
");
    assert_eq!(
        output,
        "released\nafter array_map\nreleased\nafter usort\nreleased\nafter array_filter\n"
    );
}

/// `extract()` into a function's compiled variables (a few, scanned, and
/// many, indexed) writes through a variable holding a reference, and
/// `compact()` reads them back.
#[test]
fn extract_and_compact_on_compiled_variables() {
    let output = run(r"<?php
function few() {
    $a = 1; $b = 2; $o = 0; $ref = &$a;
    $n = extract(['a' => 10, 'b' => 20, 'c' => 30]);
    echo $n, ' ', $a, ' ', $b, ' ', $c, ' ', $ref, PHP_EOL;
    foreach (compact('a', 'b', 'c') as $k => $_) { echo $k; }
    echo PHP_EOL;
}
function many() {
    $v1 = $v2 = $v3 = $v4 = $v5 = $v6 = $v7 = $v8 = $v9 = 0;
    $a = 1; $r = &$a;
    for ($i = 0; $i < 3; $i++) {
        extract(['a' => $i + 5, 'v9' => $i, 'zz' => 'new']);
        $c = compact('a', 'v9', 'zz', 'r');
        echo $a, ' ', $r, ' ', $v9, ' ', $zz, ' ', count($c), PHP_EOL;
    }
}
few();
many();
");
    assert_eq!(
        output,
        "3 10 20 30 10\nabc\n5 5 0 new 4\n6 6 1 new 4\n7 7 2 new 4\n"
    );
}
