// buzzs-rust-php-project - Copyright (c) 2026 Aleks <al-git001@none.at>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A cached script's functions and classes start every request fresh even
//! though the end of a request resets only what the request used: the
//! static variables of the code that ran (however it was called) and the
//! class state that was written (a constant evaluated, the property
//! defaults resolved, an enum's cases made). A function or class a request
//! left untouched is not written, so a php-fpm worker keeps its pages
//! shared with the master.
//!
//! The script cache is a minimal stand-in for opcache, as in
//! `linked_class_reuse.rs`. Expected outputs from php 8.6 (`php -n`), each
//! request run on its own.

use php_runtime::ZStr;
use php_vm::compiler::CompiledUnit;
use php_vm::include::CompileOutcome;
use php_vm::{Vm, VmOptions, VmResult};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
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

thread_local! {
    static UNITS: RefCell<HashMap<Vec<u8>, Rc<CompiledUnit>>> = RefCell::new(HashMap::new());
}

fn compile_and_keep(
    vm: &mut Vm,
    src: Rc<[u8]>,
    filename: &ZStr,
    skip_shebang: bool,
) -> VmResult<CompileOutcome> {
    // As a script cache compiles a file it keeps for later requests
    // (`ZEND_COMPILE_IGNORE_OTHER_FILES`, `ZEND_COMPILE_NO_CONSTANT_SUBSTITUTION`):
    // nothing of the request it is compiled in, like `FOO`, is substituted.
    let out = vm.with_ignore_other_files(|vm| {
        vm.compile_source_default(src, filename, false, skip_shebang)
    })?;
    if let CompileOutcome::Ok(unit) = &out {
        UNITS.with(|u| {
            u.borrow_mut()
                .insert(filename.as_bytes().to_vec(), unit.clone())
        });
    }
    Ok(out)
}

// The precompiled hook's signature, which may fail.
#[allow(clippy::unnecessary_wraps)]
fn kept_unit(vm: &mut Vm, filename: &ZStr) -> VmResult<Option<Rc<CompiledUnit>>> {
    let Some(unit) = UNITS.with(|u| u.borrow().get(filename.as_bytes()).cloned()) else {
        return Ok(None);
    };
    unit.clear_runtime_caches();
    if !vm.install_cached_unit(&unit, filename) {
        return Ok(None);
    }
    Ok(Some(unit))
}

/// A temporary directory, removed when dropped.
struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("removing {}: {e}", self.0.display());
        }
    }
}

const LIB: &str = "<?php
function plain() { static $n = 0; return ++$n; }
function via_callback($x) { static $n = 0; return $x + ++$n; }
function gen() { static $n = 0; $n++; yield $n; }
class K {
    const X = FOO;
    public $p = FOO;
    public static function sm() { static $n = 0; return ++$n; }
    public function m() { static $n = 0; return ++$n; }
}
enum E: int { case A = 1; const C = FOO; }
function make_closure() { return function () { static $n = 0; return ++$n; }; }
";

/// The request that uses everything, with `FOO` defined as `value`.
fn full(dir: &std::path::Path, value: u32) -> String {
    format!(
        "<?php
define('FOO', {value});
require_once '{d}/lib.php';
echo plain(), plain(), ' ';
echo implode(',', array_map('via_callback', [10, 20])), ' ';
foreach (gen() as $v) {{ echo $v; }}
echo ' ', K::sm(), K::sm(), ' ', (new K)->m(), (new K)->m(), ' ';
$f = make_closure(); $g = plain(...); echo $f(), $f(), ' ', $g(), ' ';
echo K::X, ' ', (new K)->p, ' ', E::C, ' ', E::A->value, ' ', E::from(1) === E::A ? 'same' : 'diff', \"\\n\";
",
        d = dir.display()
    )
}

/// A request that uses one class constant only.
fn partial(dir: &std::path::Path, value: u32) -> String {
    format!(
        "<?php\ndefine('FOO', {value});\nrequire_once '{d}/lib.php';\necho K::X, \"\\n\";\n",
        d = dir.display()
    )
}

#[test]
fn what_a_request_used_starts_the_next_request_fresh() {
    Vm::set_compile_hook(compile_and_keep);
    Vm::set_precompiled_hook(kept_unit);
    let dir =
        std::env::temp_dir().join(format!("php-vm-request-state-reset-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let t = Tree(dir.canonicalize().expect("canonical temp dir"));
    std::fs::write(t.0.join("lib.php"), LIB).expect("write");
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    let mut run = |main: String| {
        sink.0.borrow_mut().clear();
        vm.run_script(main.as_bytes(), "index.php");
        vm.request_reset();
        String::from_utf8_lossy(&sink.0.borrow()).into_owned()
    };
    assert_eq!(run(full(&t.0, 1)), "12 11,22 1 12 12 12 3 1 1 1 1 same\n");
    // Leaves every function and most of the class unused.
    assert_eq!(run(partial(&t.0, 2)), "2\n");
    assert_eq!(run(full(&t.0, 3)), "12 11,22 1 12 12 12 3 3 3 3 1 same\n");
    assert_eq!(run(full(&t.0, 4)), "12 11,22 1 12 12 12 3 4 4 4 1 same\n");
}

/// A file with a static variable of its own, a function and a property
/// hook that have one each.
const AGAIN: &str = "<?php
static $top = 0;
echo ++$top;
if (!function_exists('counted')) {
    function counted() { static $n = 0; return ++$n; }
    class Hooked { public int $h { get { static $g = 0; return ++$g; } } }
}
";

#[test]
fn a_file_included_again_keeps_its_functions_counts_for_the_request_only() {
    Vm::set_compile_hook(compile_and_keep);
    Vm::set_precompiled_hook(kept_unit);
    let dir = std::env::temp_dir().join(format!("php-vm-include-again-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let t = Tree(dir.canonicalize().expect("canonical temp dir"));
    std::fs::write(t.0.join("again.php"), AGAIN).expect("write");
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    let main = format!(
        "<?php
include '{d}/again.php';
$o = new Hooked;
echo ' ', counted(), counted(), $o->h, ' ';
include '{d}/again.php';
echo ' ', counted(), $o->h, (new Hooked)->h, ' ';
include '{d}/again.php';
echo ' ', counted(), \"\\n\";
",
        d = t.0.display()
    );
    // The file's own variable starts again at every include, the others
    // count on until the request ends (php 8.5, the request run on its own).
    for _ in 0..3 {
        sink.0.borrow_mut().clear();
        vm.run_script(main.as_bytes(), "index.php");
        vm.request_reset();
        assert_eq!(
            String::from_utf8_lossy(&sink.0.borrow()),
            "1 121 1 323 1 4\n"
        );
    }
}
