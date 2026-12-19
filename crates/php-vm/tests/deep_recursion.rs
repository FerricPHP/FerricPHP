// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Recursion of user code deeper than 50,000 calls: php-src's calls from
//! PHP to PHP use no native stack, so only `memory_limit` ends them (the
//! VM used to throw "Maximum call stack size ... reached" at 50,000 live
//! frames; Symfony's `HtmlSanitizerCustomTest::testSanitizeDeeplyNestedHtml`
//! goes ~80,000 deep). A function, a method, a static method with late
//! static binding, a closure calling itself through a reference, and a
//! recursive walk inside `foreach`. Expected output: PHP 8.5 (default
//! 128M limit).

use php_vm::{Vm, VmOptions};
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

/// Runs `source` on a thread with a stack the size the `php` binary gives
/// the VM (`main_stack::VM_STACK`): freeing the 60,000-deep nested array
/// recurses natively, as `zend_array_destroy` does in php-src.
fn run(source: &str) -> String {
    const STACK: usize = 256 << 20;
    let source = source.to_owned();
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            let sink = Sink::default();
            let options = VmOptions::default();
            let mut vm = Vm::new(&options, Box::new(sink.clone()));
            vm.set_native_stack_size(STACK);
            vm.run_script(source.as_bytes(), "t.php");
            drop(vm);
            let output = sink.0.borrow().clone();
            String::from_utf8(output).expect("UTF-8 output")
        })
        .expect("spawn")
        .join()
        .expect("join")
}

#[test]
fn recursion_past_fifty_thousand_calls() {
    let out = run(r##"<?php
function f($n) { if ($n === 0) { return 0; } return 1 + f($n - 1); }
class K { function m($n) { return $n === 0 ? 0 : 1 + $this->m($n - 1); } static function s($n) { return $n === 0 ? 0 : 1 + static::s($n - 1); } }
$c = function ($n) use (&$c) { return $n === 0 ? 0 : 1 + $c($n - 1); };
function walk(array $node): int { $d = 0; foreach ($node as $child) { $d = max($d, 1 + walk($child)); } return $d; }
$tree = []; for ($i = 0; $i < 60000; $i++) { $tree = [$tree]; }
echo f(120000), ' ', (new K)->m(120000), ' ', K::s(120000), ' ', $c(60000), ' ', walk($tree), "\n";
"##);
    assert_eq!(out, "120000 120000 120000 60000 60000\n");
}
