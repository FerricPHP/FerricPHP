// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Memory footprint of compiling a PHP script with the real request allocator
//! installed (one test: the counters are process-wide).

use php_parser::ParseOptions;
use php_runtime::ZStr;
use php_vm::compiler::{compile, CompileOptions};
use std::io::Write;
use std::rc::Rc;

/// A compiled op array keeps no more than 64 spare bytes per table
/// (`pass_two` reallocates the opcodes to their count): a function of a
/// loaded code base would otherwise hold up to twice its code.
#[test]
fn compiled_tables_give_back_their_spare_capacity() {
    let _memlimit_guard = crate::lock();
    let mut src = b"<?php\n".to_vec();
    for i in 0..300 {
        writeln!(src, "$v{i} = 'literal {i}' . $v{i};").expect("writing to a Vec cannot fail");
    }
    let program = php_parser::parse(&src, &ParseOptions::default()).expect("source parses");
    let opts = CompileOptions {
        filename: ZStr::from("t.php"),
        ..CompileOptions::default()
    };
    let unit = compile(&program, Rc::from(&src[..]), opts).expect("source compiles");
    let code = &unit.main.code;
    let oa = code.zend_op_array().expect("zend op array");
    assert!(!oa.block.ops().is_empty());
    assert!(!oa.block.literals().is_empty());
    let spare = |cap: usize, len: usize, size: usize| (cap - len) * size;
    assert!(spare(oa.vars.capacity(), oa.vars.len(), 8) < 64);
}
