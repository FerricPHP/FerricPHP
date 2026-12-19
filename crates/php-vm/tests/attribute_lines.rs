// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The line of an attribute validation error: `CG(zend_lineno)` when
//! `zend_compile_attributes` runs (ref: `Zend/zend_compile.c`), which is
//! the declaration's line (a closure's: its last `use` variable's, a
//! parameter's: its type's, a property or constant statement's: its first
//! child's), not the attribute's own. Each declaration below spreads its
//! tokens over separate lines. Expected output from `/usr/bin/php8.5 -n`.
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
fn attribute_errors_name_the_declarations_line() {
    let cases: [(&str, &str, u32); 5] = [
        // function
        ("<?php\n\n#[Attribute]\n\nfunction\n\nf\n\n(\n\n$a\n\n)\n\n:\n\nint\n\n{\n\nreturn 1;\n\n}\n", "function", 5),
        // parameter
        ("<?php\nfunction f(\n\n#[Attribute]\n\nint\n\n$a\n\n=\n\n1\n\n,\n\n$b\n\n) {}\n", "parameter", 6),
        // closure
        ("<?php\n\n$f =\n\n#[Attribute]\n\nstatic\n\nfunction\n\n(\n\n$a\n\n)\n\nuse\n\n($f)\n\n{\n\n};\n", "function", 19),
        // constant
        ("<?php\n\n#[Attribute]\n\nconst\n\nA\n\n=\n\n1\n\n;\n", "constant", 7),
        // property
        ("<?php\nclass C {\n\n#[Attribute]\n\npublic\n\nint\n\n$p\n\n=\n\n1\n\n,\n\n$q\n\n;\n\n}\n", "property", 8),
    ];
    for (src, target, line) in cases {
        let sink = Sink::default();
        let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
        let status = vm.run_script(src.as_bytes(), "t.php");
        drop(vm);
        let out = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
        assert_eq!(status, 255, "{out}");
        assert_eq!(
            out,
            format!(
                "\nFatal error: Attribute \"Attribute\" cannot target {target} (allowed targets: class) in t.php on line {line}\nStack trace:\n#0 {{main}}\n"
            ),
            "{src}"
        );
    }
}
