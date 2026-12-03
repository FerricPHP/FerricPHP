// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Loops the trace JIT used to refuse, run long enough to compile them:
//! nested `for` loops (the entry jump of the inner loop lands inside the
//! fused increment-and-compare row), a `foreach` variable read in
//! arithmetic (ints, floats, numeric strings, an int overflow into a
//! float), and `isset()` / `empty()` of an array element (an int key, a
//! string key, holes, `null` and `0` elements, a string as the container).
//! Expected output from `/usr/bin/php8.5 -d memory_limit=1G`.

use super::common;

use php_vm::VmOptions;
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

#[derive(Clone, Default)]
struct Sink(Rc<RefCell<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn nested_foreach_and_isset_loops() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(
        br##"<?php
function nested($n) {
    $c = 0;
    for ($a = 0; $a < $n; $a++) {
        for ($b = 0; $b < $n; $b++) {
            $c += $a ^ $b;
        }
    }
    return $c;
}
function nested3($n) {
    $c = 0;
    for ($a = 0; $a < $n; $a++) {
        for ($b = 0; $b < 7; $b++) {
            for ($d = $b; $d < 5; $d++) { $c++; }
            $c += $b;
        }
    }
    return $c;
}
function nested_down($n) {
    $c = 0;
    for ($a = $n; $a > 0; $a--) {
        for ($b = 20; $b > 0; $b--) { $c += $b; }
    }
    return $c;
}
function sum_foreach($arr) {
    $x = 1;
    foreach ($arr as $v) { $x = $x + $v; }
    return $x;
}
function sum_foreach_kv($arr) {
    $x = 0; $y = 0;
    foreach ($arr as $k => $v) { $x = $x + $v; $y = $y + $k; }
    return [$x, $y];
}
function isset_loop($arr, $n) {
    $hit = 0; $miss = 0;
    for ($i = 0; $i < $n; $i++) {
        if (isset($arr[$i])) { $hit++; } else { $miss++; }
    }
    return [$hit, $miss];
}
function isset_str($arr, $keys) {
    $hit = 0; $empty = 0;
    foreach ($keys as $k) {
        if (isset($arr[$k])) { $hit++; }
        if (empty($arr[$k])) { $empty++; }
    }
    return [$hit, $empty];
}
$n = 1100;
echo json_encode([nested($n), nested3($n), nested_down($n)]), "\n";
$ints = range(1, 3000);
echo json_encode(sum_foreach($ints)), "\n";
$floats = [];
for ($i = 0; $i < 3000; $i++) { $floats[] = $i * 0.5; }
echo json_encode(sum_foreach($floats)), "\n";
$mixed = [];
for ($i = 0; $i < 3000; $i++) { $mixed[] = $i % 3 == 0 ? 1.5 : ($i % 3 == 1 ? 2 : "3"); }
echo json_encode(sum_foreach($mixed)), "\n";
$big = array_fill(0, 3000, PHP_INT_MAX - 5000);
var_dump(sum_foreach(array_slice($big, 0, 3)));
echo json_encode(sum_foreach_kv($ints)), "\n";
$holes = [];
for ($i = 0; $i < 3000; $i++) { $holes[$i] = $i % 4 == 0 ? null : ($i % 4 == 1 ? 0 : $i); }
echo json_encode(isset_loop($holes, 3500)), "\n";
echo json_encode(isset_loop([], 3500)), "\n";
$assoc = ['a' => 1, 'b' => null, 'c' => 0, 'd' => 'x', '5' => 5];
$keys = [];
for ($i = 0; $i < 1000; $i++) { $keys[] = ['a', 'b', 'c', 'd', 'e', 5, '5', 6][$i % 8]; }
echo json_encode(isset_str($assoc, $keys)), "\n";
echo json_encode(isset_str("abc", [0, 1, 5])), "\n";
"##,
        "t.php",
    );
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    assert_eq!(
        output,
        r#"[775620824,39600,231000]
4501501
2249251
6501
float(2.767011611056431E+19)
[4501500,4498500]
[2250,1250]
[0,3500]
[625,500]
[2,1]
"#
    );
}
