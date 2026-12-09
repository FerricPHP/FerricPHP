// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The container a write reaches (`zend_delayed_compile_var` in write
//! mode): a variable, a static property or a call. Any other temporary
//! (`new`, `??`, an assignment, a class constant, a literal) is
//! "Cannot use temporary expression in write context", the result of
//! `clone` or of a first-class callable "Cannot use result of built-in
//! function in write context": for `=`, compound assignments, `unset()`,
//! the source of `=&` and `foreach` targets. And `clone($o)->p = $v`
//! parses as `clone (($o)->p = $v)` (`T_CLONE expr`). A constant holding
//! an object is a container for its properties (GH-10497), and so are a
//! pipe's result and `=&`'s. Expected output: php-src master (8.7.0-dev).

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

fn run(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    String::from_utf8(output).expect("UTF-8 output")
}

const PRELUDE: &str = "<?php #[AllowDynamicProperties] class A { public $p; static $s; const C = [1]; function m() {} }\n\
    function f($a = null) { return new A; } $o = new A; $y = new A; const O = new A; const OA = [new A];\n";

const TEMPORARY: &str = "Cannot use temporary expression in write context";
const BUILTIN: &str = "Cannot use result of built-in function in write context";

#[test]
fn temporaries_are_no_write_containers() {
    let cases = [
        ("(new A)->p = 1;", TEMPORARY),
        ("(new A)->p[] = 1;", TEMPORARY),
        ("(new A)->p .= 1;", TEMPORARY),
        ("(new A)->p++;", TEMPORARY),
        ("(new A)->p->q = 1;", TEMPORARY),
        ("new A()->p = 1;", TEMPORARY),
        ("($a ?? new A)->p = 1;", TEMPORARY),
        ("A::C[0] = 1;", TEMPORARY),
        ("O[0] = 1;", TEMPORARY),
        ("\"ab\"[0] = 1;", TEMPORARY),
        ("($x = new A)->p = 1;", TEMPORARY),
        ("unset((new A)->p);", TEMPORARY),
        ("$r = &(new A)->p;", TEMPORARY),
        ("foreach ([1] as (new A)->p) {}", TEMPORARY),
        ("foreach ([1] as &(new A)->p) {}", TEMPORARY),
        ("(clone $o)->p = 1;", BUILTIN),
        ("(clone($o))->p[0] = 1;", BUILTIN),
        ("(f(...))->p = 1;", BUILTIN),
        ("$o->m(...)->p = 1;", BUILTIN),
    ];
    for (code, message) in cases {
        let out = run(&format!("{PRELUDE}{code} echo \"ran\\n\";\n"));
        assert!(
            out.contains(&format!("Fatal error: {message} in t.php on line 3"))
                && !out.contains("ran"),
            "{code}: {out}"
        );
    }
}

#[test]
fn variables_static_properties_and_calls_are_write_containers() {
    let out = run(&format!(
        "{PRELUDE}f()->p = 1; f()->p[] = 1; unset(f()->p); $r = &f()->p; (new A)::$s = []; \
         A::$s[0] = 2; var_dump(A::$s); $r = &$o->p; $r = 5; var_dump($o->p);\n\
         $c = clone($o)->q = new A; var_dump($c === $o->q, $c instanceof A);\n"
    ));
    assert_eq!(
        out,
        "array(1) {\n  [0]=>\n  int(2)\n}\nint(5)\nbool(false)\nbool(true)\n"
    );
}

#[test]
fn objects_in_constants_pipes_and_reference_assignments_are_write_containers() {
    let out = run(&format!(
        "{PRELUDE}O->p = 1; OA[0]->p[] = 3; ($x = &$y)->p = 4; (new A |> f(...))->p = 5; \
         $r = &O->q; $r = 6; var_dump(O, OA[0]->p, $y->p);\n"
    ));
    assert_eq!(
        out,
        "object(A)#3 (2) {\n  [\"p\"]=>\n  int(1)\n  [\"q\"]=>\n  &int(6)\n}\narray(1) {\n  [0]=>\n  int(3)\n}\nint(4)\n"
    );
}
