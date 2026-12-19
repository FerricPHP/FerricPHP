// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Lines of the warnings and errors raised by writes and expressions that
//! spread over several lines: each op carries `CG(zend_lineno)` as the
//! compiler left it (ref: `Zend/zend_compile.c`). An `OP_DATA` operand's
//! warning names the main op's line, `instanceof` and `new` the class
//! operand's, an array literal the line of its first element, a static
//! call bound at compile time each argument's own line. Expected output
//! from `/usr/bin/php8.5 -n`.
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

/// The first six lines of every case: an error handler printing each
/// warning's line, and the class and functions the cases use.
const PRELUDE: &str = "<?php\nset_error_handler(function ($no, $str, $file, $line) { echo \"E$no line $line: $str\\n\"; return true; });\nclass C { static $p = 5; public $q0 = 5; public $o; function m(...$a) { echo \"m from \", debug_backtrace()[0]['line'], \"\\n\"; return $this; } static function s(...$a) { echo \"s from \", debug_backtrace()[0]['line'], \"\\n\"; return 1; } function __construct(...$a) { echo \"ctor from \", debug_backtrace()[0]['line'], \"\\n\"; } }\nfunction f(...$a) { echo \"f from \", debug_backtrace()[0]['line'], \"\\n\"; return 1; }\nfunction g(int $a, $b = 1): int { return $a; }\n$i = 7; $n = null; $s = \"str\"; $five = 5; $arr = []; $o = new C; $k = \"k\"; $fn = 'f';\n";

fn run(body: &str) -> String {
    let src = format!("{PRELUDE}{body}");
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(src.as_bytes(), "t.php");
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    output
}

#[test]
fn compound_prop_dyn() {
    assert_eq!(
        run("try {\n$n\n->\n{$k}\n.=\n$undef1\n;\n} catch (Throwable $e) { echo get_class($e), \" line \", $e->getLine(), \": \", $e->getMessage(), \"\\n\"; }\n"),
        "ctor from 6\nE2 line 10: Undefined variable $undef1\nError line 10: Attempt to assign property \"k\" on null\n"
    );
}

#[test]
fn instanceof_expr() {
    assert_eq!(
        run("try {\n$x\n=\n$o\ninstanceof\n$undef1\n;\n} catch (Throwable $e) { echo get_class($e), \" line \", $e->getLine(), \": \", $e->getMessage(), \"\\n\"; }\n"),
        "ctor from 6\nE2 line 12: Undefined variable $undef1\nError line 12: Class name must be a valid object or a string\n"
    );
}

#[test]
fn new_expr_class() {
    assert_eq!(
        run("try {\n$x\n=\nnew\n$undef1\n(\n1\n)\n;\n} catch (Throwable $e) { echo get_class($e), \" line \", $e->getLine(), \": \", $e->getMessage(), \"\\n\"; }\n"),
        "ctor from 6\nE2 line 11: Undefined variable $undef1\nError line 11: Class name must be a valid object or a string\n"
    );
}

#[test]
fn static_prop_write() {
    assert_eq!(
        run("try {\nC\n::$p\n=\n$undef1\n;\n} catch (Throwable $e) { echo get_class($e), \" line \", $e->getLine(), \": \", $e->getMessage(), \"\\n\"; }\n"),
        "ctor from 6\nE2 line 9: Undefined variable $undef1\n"
    );
}

#[test]
fn return_typed_arr() {
    assert_eq!(
        run("try {\n$x\n=\n(function(): int {\nreturn\n[\n\"a\"\n=>\n1,\n]\n;\n})()\n;\n} catch (Throwable $e) { echo get_class($e), \" line \", $e->getLine(), \": \", $e->getMessage(), \"\\n\"; }\n"),
        "ctor from 6\nTypeError line 15: {closure:t.php:10}(): Return value must be of type int, array returned\n"
    );
}

#[test]
fn send_static_undef() {
    assert_eq!(
        run("try {\nC\n::s(\n$undef1,\n$undef2\n)\n;\n} catch (Throwable $e) { echo get_class($e), \" line \", $e->getLine(), \": \", $e->getMessage(), \"\\n\"; }\n"),
        "ctor from 6\nE2 line 10: Undefined variable $undef1\nE2 line 11: Undefined variable $undef2\ns from 9\n"
    );
}
