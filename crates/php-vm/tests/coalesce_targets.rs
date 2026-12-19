// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `??` and `??=` on a static property and on a variable-variable: the
//! left side is fetched quietly (`BP_VAR_IS`: `ZEND_FETCH_STATIC_PROP_IS`,
//! `ZEND_FETCH_IS`), so an undeclared or uninitialized static property or
//! an undefined variable gives the default without an `Error` or a
//! warning, and `??=` assigns through the same targets (ref:
//! `Zend/zend_compile.c`, `zend_compile_coalesce` and
//! `zend_compile_assign_coalesce`). Expected output from
//! `/usr/bin/php8.5 -n`.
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

fn run(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    output
}

#[test]
fn coalesce_fetches_static_properties_and_variable_variables_quietly() {
    assert_eq!(
        run("<?php\nclass A { public static $s; public static array $typed; public static $arr = []; }\nfunction t($label, $f) { echo $label, ': '; try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), \"\\n\"; } }\nt('A::$nope ?? 1', fn() => A::$nope ?? 1);\nt('A::$s ?? 2', fn() => A::$s ?? 2);\nt('A::$typed ?? 3', fn() => A::$typed ?? 3);\nt('$c::$$p ?? 4', function () { $c = 'A'; $p = 'nope2'; return $c::$$p ?? 4; });\nt('A::$nope[k] ?? 5', fn() => A::$nope['k'] ?? 5);\nt('A::$typed[k] ?? 6', fn() => A::$typed['k'] ?? 6);\nt('A::$arr[k] ?? 7', fn() => A::$arr['k'] ?? 7);\nt('A::$nope->p ?? 8', fn() => A::$nope->p ?? 8);\nt('$$n ?? 9', function () { $n = 'q'; return $$n ?? 9; });\nt('$$n[k] ?? 10', function () { $n = 'q'; return $$n['k'] ?? 10; });\nt('$$n->k ?? 11', function () { $n = 'q'; return $$n->k ?? 11; });\nt('${expr} ?? 12', fn() => ${'x' . 'y'} ?? 12);\nt('${expr}[a][b] ?? 13', fn() => ${'x' . 'y'}['a']['b'] ?? 13);\nt('isset(A::$nope)', fn() => isset(A::$nope));\nt('isset(A::$typed)', fn() => isset(A::$typed));\nt('empty(A::$typed)', fn() => empty(A::$typed));\nt('isset($$n)', function () { $n = 'q'; return isset($$n); });\nt('$this ?? 14 (no this)', static fn() => $this ?? 14);\nt('Undef::$x ?? 15', fn() => Undef::$x ?? 15);\n"),
        "A::$nope ?? 1: int(1)\nA::$s ?? 2: int(2)\nA::$typed ?? 3: int(3)\n$c::$$p ?? 4: int(4)\nA::$nope[k] ?? 5: int(5)\nA::$typed[k] ?? 6: int(6)\nA::$arr[k] ?? 7: int(7)\nA::$nope->p ?? 8: int(8)\n$$n ?? 9: int(9)\n$$n[k] ?? 10: int(10)\n$$n->k ?? 11: int(11)\n${expr} ?? 12: int(12)\n${expr}[a][b] ?? 13: int(13)\nisset(A::$nope): bool(false)\nisset(A::$typed): bool(false)\nempty(A::$typed): bool(true)\nisset($$n): bool(false)\n$this ?? 14 (no this): Error: Using $this when not in object context\nUndef::$x ?? 15: Error: Class \"Undef\" not found\n"
    );
}

#[test]
fn coalesce_assignment_to_variable_variables_and_static_properties() {
    assert_eq!(
        run("<?php\n$n = \"v\";\n$$n ??= 10;\n$$n ??= 20;\n${\"w\"} ??= 11;\n${\"w\" . \"x\"} ??= 12;\nclass A { public static $s; }\nA::$s ??= 13;\n$p = \"s\";\nA::$$p ??= 14;\nvar_dump($v, $w, $wx, A::$s);\n"),
        "int(10)\nint(11)\nint(12)\nint(13)\n"
    );
}
