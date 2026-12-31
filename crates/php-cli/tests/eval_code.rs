// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `eval()` as a program sees it (`eval_code/NAME.php`), of code that is
//! compiled for one run, and of the same code run again. `NAME.out` is the
//! output of PHP 8.5.

use std::path::Path;
use std::process::Command;

fn php(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .args(args)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn as_php(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/eval_code");
    let expected = std::fs::read(dir.join(format!("{name}.out"))).expect("the expected output");
    let script = dir.join(format!("{name}.php"));
    for opcache in ["0", "1"] {
        let set = format!("opcache.enable_cli={opcache}");
        assert_eq!(
            php(&["-d", &set, script.to_str().expect("a path in UTF-8")]),
            String::from_utf8_lossy(&expected),
            "{name}, {set}"
        );
    }
}

/// `eval('')` is false: `compile_string()` compiles nothing, which is what an
/// eval that could not be compiled gives. Code without a `return` gives null.
#[test]
fn an_empty_string_is_false() {
    let code = "var_dump(eval(''), eval(' '), eval('?>')); function f() { return eval(''); } var_dump(f());";
    assert_eq!(php(&["-r", code]), "bool(false)\nNULL\nNULL\nbool(false)\n");
}

/// The value, the scope, the names in it, what it throws and reports.
#[test]
fn values() {
    as_php("values");
}

/// What `use` warns of, what it and `const` refuse, each time the code is
/// evaluated.
#[test]
fn use_and_const() {
    as_php("use_and_const");
    // (php-src master; PHP 8.5 does not have this one.)
    let code = r"for ($i = 0; $i < 2; $i++) { eval('use A\\_;'); eval('use A\\B as _;'); }";
    let line = "\nDeprecated: Using \"_\" as a class name is deprecated in Command line code(1) : eval()'d code on line 1\n";
    assert_eq!(php(&["-r", code]), line.repeat(4));
}

/// The same code again, while its variables, its class, the functions,
/// constants and classes it names and the settings change.
#[test]
fn again() {
    as_php("again");
}

/// `memory_get_usage()` before and after.
#[test]
fn memory() {
    as_php("memory");
}

/// Code that only declares functions and classes, whose bodies are compiled
/// when they are first called.
#[test]
fn code_that_only_declares() {
    as_php("declares");
}

/// What the compiler reports of declarations is reported, once and with their
/// line.
#[test]
fn what_is_wrong_with_a_declaration_is_reported() {
    let code = "eval(\"function dep(int \\$a = null) {}\");
        eval(\"class A { function f() { return 1; } }\\nclass B extends A { function f(int \\$n) { } }\");";
    assert_eq!(
        php(&["-r", code]),
        "\nDeprecated: dep(): Implicitly marking parameter $a as nullable is deprecated, \
         the explicit nullable type must be used instead in \
         Command line code(1) : eval()'d code on line 1\n\
         \nFatal error: Declaration of B::f(int $n) must be compatible with A::f() in \
         Command line code(2) : eval()'d code on line 2\n\
         Stack trace:\n#0 {main}\n"
    );
    let code = "eval('class A {}'); eval('class A {}');";
    assert_eq!(
        php(&["-r", code]),
        "\nFatal error: Cannot redeclare class A (previously declared in \
         Command line code(1) : eval()'d code:1) in \
         Command line code(1) : eval()'d code on line 1\n\
         Stack trace:\n#0 Command line code(1): eval()\n#1 {main}\n"
    );
}
