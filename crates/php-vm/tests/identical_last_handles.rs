// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `===` and `!==` of two temporaries that are the last two handles of one
//! value free it (`FREE_OP1()`, `FREE_OP2()` of `ZEND_IS_IDENTICAL`).
//! Expected from php8.5 -n.

#![allow(clippy::needless_raw_string_hashes)]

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
fn the_second_release_frees() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    vm.run_script(SCRIPT.as_bytes(), "t.php");
    drop(vm);
    assert_eq!(String::from_utf8_lossy(&sink.0.borrow()), EXPECTED);
}

const SCRIPT: &str = r#"<?php
class D { function __destruct() { echo '~D '; } }
class H {
    static $v;
    static function get() { return self::$v; }
    static function take() { $v = self::$v; self::$v = null; return $v; }
}
$make = ['object' => fn() => new D, 'array' => fn() => [new D], 'closure' => fn() => (function ($d) { return function () use ($d) {}; })(new D)];
foreach ($make as $t => $f) {
    echo $t, ': ';
    H::$v = $f(); $r = H::get() === H::take(); var_dump($r);
    H::$v = $f(); $r = H::get() !== H::take(); var_dump($r);
    H::$v = $f(); if (H::get() === H::take()) echo "same\n";
    H::$v = $f(); if (H::get() !== H::take()) echo "other\n"; else echo "same\n";
    H::$v = $f(); $o = H::$v; $r = H::get() === H::take(); echo 'held '; $o = null; var_dump($r);
}
"#;

const EXPECTED: &str = "\
object: ~D bool(true)
~D bool(false)
~D same
~D same
held ~D bool(true)
array: ~D bool(true)
~D bool(false)
~D same
~D same
held ~D bool(true)
closure: ~D bool(true)
~D bool(false)
~D same
~D same
held ~D bool(true)
";
