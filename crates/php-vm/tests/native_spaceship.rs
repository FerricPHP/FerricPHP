// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `<=>` of ints in functions compiled whole (a `usort()` comparator, an
//! arrow function called in a loop, `$z = $x <=> $y`), called often
//! enough to compile, and then with arguments that are no ints. Expected
//! output from `/usr/bin/php8.5 -n`.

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
fn spaceship_of_ints_in_compiled_functions() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(
        br#"<?php
function run() {
    $a = [];
    for ($i = 0; $i < 300; $i++) { $a[] = ($i * 7919) % 301 - 150; }
    $a[] = PHP_INT_MAX; $a[] = PHP_INT_MIN; $a[] = 0;
    usort($a, function ($x, $y) { return $x <=> $y; });
    echo $a[0], ' ', $a[1], ' ', $a[150], ' ', $a[count($a) - 1], ' ', array_sum(array_slice($a, 10, 20)), "\n";
    usort($a, fn($x, $y) => $y <=> $x);
    echo $a[0], ' ', $a[count($a) - 1], "\n";
    $c = fn($x) => $x <=> 5;
    $s = 0;
    for ($i = 0; $i < 300; $i++) { $s += $c($i); }
    echo $s, "\n";
    $d = function ($x, $y) { $z = $x <=> $y; return $z * 2; };
    $s = 0;
    for ($i = 0; $i < 300; $i++) { $s += $d($i, 150); }
    echo $s, "\n";
    // a float after the function was compiled for ints: the interpreted call
    echo $c(5.5), ' ', $c(4.5), ' ', $c("5"), ' ', $d(1.5, 1), "\n";
    var_dump(array_map(fn($x) => $x <=> 0, [-3, 0, 3, PHP_INT_MIN, PHP_INT_MAX]));
}
run();
"#,
        "t.php",
    );
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    assert_eq!(
        output,
        r#"-9223372036854775808 -150 -1 9223372036854775807 -2630
9223372036854775807 -9223372036854775808
289
-2
1 -1 0 2
array(5) {
  [0]=>
  int(-1)
  [1]=>
  int(0)
  [2]=>
  int(1)
  [3]=>
  int(-1)
  [4]=>
  int(1)
}
"#
    );
}
