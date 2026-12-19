// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `Vm::execute_script_as_include`: `zend_execute_script(ZEND_INCLUDE)` as
//! a SAPI calls it while the request's script runs (ref: Zend/zend.c
//! `zend_execute_script`, `zend_execute`; sapi/apache2handler/sapi_apache2.c
//! `php_handler()` for a sub-request of the running request, GHSA-q3c8-9r63-7m6r).
//! The file runs as an include of the code executing now, and how it ends
//! decides whether that code continues.

use php_runtime::{Value, ZStr};
use php_vm::ext::{Args, Extension, ModuleBuilder};
use php_vm::include::ScriptEnd;
use php_vm::{Throw, Vm, VmOptions, VmResult};
use std::cell::RefCell;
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

/// `as_include($path)`: what mod_php's `virtual()` does with a PHP script.
struct Includer;

impl Extension for Includer {
    fn name(&self) -> &'static str {
        "includer"
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        m.function_static("as_include(string $path): string", as_include);
    }
}

/// Runs the file in the request and does with its end what `php_handler()`
/// and `virtual()` do: a bailout of the running file ends the caller too,
/// what the file left pending is thrown in the caller.
fn as_include(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let path = a.str(0).to_string_lossy();
    let end = match vm.execute_script_as_include(&path) {
        ScriptEnd::Returned => "returned",
        ScriptEnd::BailoutBeforeRun => "bailout before run",
        ScriptEnd::Thrown(t) => return Err(t),
        ScriptEnd::BailoutRunning => return Err(Throw::Fatal),
        ScriptEnd::Aborted => return Err(Throw::Exit),
    };
    Ok(Value::Str(ZStr::from(end)))
}

/// A scratch directory with `files`, removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str, files: &[(&str, &str)]) -> Dir {
        let dir = std::env::temp_dir().join(format!(
            "phprust-script-as-include-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch directory");
        for (file, source) in files {
            std::fs::write(dir.join(file), source).expect("scratch file");
        }
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs `main` (with `DIR` replaced by the scratch directory of `files`)
/// and returns its output.
fn run(name: &str, main: &str, files: &[(&str, &str)]) -> String {
    let dir = Dir::new(name, files);
    let source = main.replace("DIR", &dir.0.to_string_lossy());
    let sink = Sink::default();
    let includer = Includer;
    let exts: [&dyn Extension; 1] = [&includer];
    let mut vm = Vm::with_extensions(&VmOptions::default(), Box::new(sink.clone()), &exts);
    vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    String::from_utf8(output).expect("UTF-8 output")
}

#[test]
fn exit_ends_the_file_only() {
    let out = run(
        "exit",
        "<?php echo \"before\\n\"; var_dump(as_include('DIR/exit.php')); echo \"after\\n\";",
        &[(
            "exit.php",
            "<?php echo \"exit\\n\"; exit; echo \"not reached\\n\";",
        )],
    );
    assert_eq!(out, "before\nexit\nstring(8) \"returned\"\nafter\n");
}

#[test]
fn an_uncaught_exception_is_reported_and_the_caller_continues() {
    let out = run(
        "throw",
        "<?php echo \"before\\n\"; var_dump(as_include('DIR/throw.php')); echo \"after\\n\";",
        &[(
            "throw.php",
            "<?php echo \"throw\\n\"; throw new Exception('boom'); echo \"not reached\\n\";",
        )],
    );
    // zend_exception_error(EG(exception), E_ERROR): reported, E_DONT_BAIL.
    assert!(out.starts_with("before\nthrow\n"), "{out}");
    assert!(out.contains("Uncaught Exception: boom"), "{out}");
    assert!(!out.contains("not reached"), "{out}");
    assert!(
        out.ends_with("string(8) \"returned\"\nafter\n"),
        "the caller continues: {out}"
    );
}

#[test]
fn the_user_exception_handler_takes_the_files_exception() {
    let out = run(
        "handler",
        "<?php set_exception_handler(function ($e) { echo 'handled: ', $e->getMessage(), \"\\n\"; });\nvar_dump(as_include('DIR/throw.php')); echo \"after\\n\";",
        &[("throw.php", "<?php throw new Exception('boom');")],
    );
    assert_eq!(out, "handled: boom\nstring(8) \"returned\"\nafter\n");
}

#[test]
fn a_parse_error_stays_pending_in_the_caller() {
    let out = run(
        "parse",
        "<?php try { as_include('DIR/parse.php'); echo \"not reached\\n\"; } catch (ParseError $e) { echo 'caught: ', $e->getMessage(), \"\\n\"; }\necho \"after\\n\";",
        &[("parse.php", "<?php echo 'x' echo;")],
    );
    assert!(out.starts_with("caught: syntax error"), "{out}");
    assert!(out.ends_with("\nafter\n"), "{out}");
}

#[test]
fn a_compile_time_fatal_error_leaves_the_caller_running() {
    let out = run(
        "redeclare",
        "<?php\nfunction declared() {}\nclass D { function __construct(public $n) {} function __destruct() { echo \"destruct {$this->n}\\n\"; } }\n$a = new D('before');\nvar_dump(as_include('DIR/redeclare.php'));\n$b = new D('after');\nunset($b);\necho \"end\\n\";",
        &[(
            "redeclare.php",
            "<?php function declared() {} echo \"not run\\n\";",
        )],
    );
    assert!(
        out.contains("Cannot redeclare function declared()"),
        "{out}"
    );
    assert!(!out.contains("not run"), "{out}");
    assert!(
        out.contains("string(18) \"bailout before run\"\ndestruct after\nend\n"),
        "{out}"
    );
    // php_error_cb(): zend_objects_store_mark_destructed() before the
    // bailout — the objects alive then never run their destructors.
    assert!(!out.contains("destruct before"), "{out}");
}

#[test]
fn a_fatal_error_in_the_running_file_ends_the_caller_too() {
    let out = run(
        "fatal",
        "<?php register_shutdown_function(function () { echo \"shutdown\\n\"; });\necho \"before\\n\"; as_include('DIR/fatal.php'); echo \"after\\n\";",
        &[(
            "fatal.php",
            "<?php function boom() { echo \"fatal\\n\"; trigger_error('boom', E_USER_ERROR); } boom(); echo \"not reached\\n\";",
        )],
    );
    assert!(out.starts_with("before\nfatal\n"), "{out}");
    assert!(out.contains("\nFatal error: boom in "), "{out}");
    assert!(!out.contains("not reached"), "{out}");
    assert!(!out.contains("after"), "{out}");
    assert!(out.ends_with("shutdown\n"), "{out}");
}

#[test]
fn the_file_runs_on_the_symbol_table_of_the_calling_function() {
    let out = run(
        "vars",
        "<?php\nfunction render() {\n    $local = 'from render';\n    as_include('DIR/vars.php');\n    echo $local, '|', $added, \"\\n\";\n}\nrender();\nvar_dump(isset($added));\n$global = 1;\nas_include('DIR/global.php');\necho $global, '|', $more, \"\\n\";",
        &[
            (
                "vars.php",
                "<?php echo $local, \"\\n\"; $local = 'changed'; $added = 'new';",
            ),
            ("global.php", "<?php $more = $global + 1; $global = 'set';"),
        ],
    );
    assert_eq!(out, "from render\nchanged|new\nbool(false)\nset|2\n");
}

#[test]
fn the_file_runs_with_the_calling_methods_this() {
    let out = run(
        "this",
        "<?php\nclass C {\n    private $v = 'private of C';\n    function m() { as_include('DIR/this.php'); }\n    static function s() { as_include('DIR/static.php'); }\n}\nclass E extends C {}\n(new C)->m();\nE::s();",
        &[
            ("this.php", "<?php echo $this->v, \"\\n\";"),
            ("static.php", "<?php echo static::class, \"\\n\";"),
        ],
    );
    assert_eq!(out, "private of C\nE\n");
}
