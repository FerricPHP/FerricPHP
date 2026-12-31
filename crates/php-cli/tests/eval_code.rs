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
    as_php_with(name, &["0", "1"]);
}

fn as_php_with(name: &str, opcache: &[&str]) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/eval_code");
    let expected = std::fs::read(dir.join(format!("{name}.out"))).expect("the expected output");
    let script = dir.join(format!("{name}.php"));
    for opcache in opcache {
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

/// The variables around an eval: what it took over is given back, whatever
/// ran inside it, and the rest is as it was.
#[test]
fn variables() {
    as_php("variables");
}

/// A member declared twice is found, however many there are.
#[test]
fn a_member_declared_twice() {
    for n in [1, 7, 8, 9, 20] {
        for (member, again, what) in [
            ("function m#() {}", "function M0() {}", "redeclare C::M0()"),
            ("public $m#;", "public $m0;", "redeclare C::$m0"),
            (
                "const m# = 1;",
                "const m0 = 2;",
                "redefine class constant C::m0",
            ),
        ] {
            let many: String = (0..n)
                .map(|i| member.replace('#', &i.to_string()))
                .collect();
            let out = php(&["-r", &format!("eval('class C {{ {many} {again} }}');")]);
            assert!(out.contains(&format!("Cannot {what}")), "{n}: {out}");
            let out = php(&["-r", &format!("eval('class C {{ {many} }}'); echo 'fine';")]);
            assert_eq!(out, "fine", "{n} {member}");
        }
    }
}

/// What is wrong with a `use` or a `const` statement stops the compile.
#[test]
fn names_that_cannot_be_used() {
    for (code, message) in [
        (
            r"use A\B; use C\B;",
            r"Cannot use C\B as B because the name is already in use",
        ),
        (
            r"use A\{B, C as B};",
            r"Cannot use A\C as B because the name is already in use",
        ),
        (
            "use A as self;",
            "Cannot use A as self because 'self' is a special class name",
        ),
        ("const null = 1;", "Cannot redeclare constant 'null'"),
        (
            r"use const X\Y; const Y = 2;",
            "Cannot declare const Y because the name is already in use",
        ),
    ] {
        let out = php(&["-r", &format!("eval(\"{code}\"); echo 'not reached';")]);
        let message = format!("\nFatal error: {message} in ");
        assert!(out.contains(&message), "{code}: {out}");
        assert!(!out.contains("not reached"), "{code}: {out}");
    }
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

/// Who holds a class's constant array: code that names it does from its compile
/// on, called or not. (With opcache the array is nobody's.)
#[test]
fn code_holds_the_arrays_it_names() {
    as_php_with("held", &["0"]);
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
