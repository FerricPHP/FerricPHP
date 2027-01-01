// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Names and variables that the compiler has rules of its own for (issue
//! #235). Expected output: PHP 8.5.

use std::process::Command;

fn php(code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code])
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A property of a superglobal: the code compiles, and fails when it runs.
#[test]
fn a_property_of_a_superglobal_is_assigned_at_run_time() {
    assert_eq!(php("if (false) { $_GET->a = 1; } echo 'ran';"), "ran");
    let code = "foreach (['$_GET->a = 1;', '$_SESSION->a = 1;', '$_GET->a->b = 1;', '$_GET->a .= 1;'] as $c)
        try { eval($c); echo 'fine'; } catch (Error $e) { echo $e->getMessage(), \"\\n\"; }";
    assert_eq!(
        php(code),
        "Attempt to assign property \"a\" on array\n\
         Attempt to assign property \"a\" on null\n\
         Attempt to modify property \"a\" on array\n\
         Attempt to assign property \"a\" on array\n"
    );
    let code = "$_GET = new stdClass; $_GET->a = 1; $_GET->a += 2; echo $_GET->a;
        function f() { $_GET->b = [1]; $_GET->b[] = 2; return count($_GET->b); } echo f();";
    assert_eq!(php(code), "32");
}

/// A string literal is a function's name in a constant expression too.
#[test]
fn a_string_is_the_name_of_a_first_class_callable() {
    let code = "const A = 'strlen'(...); echo (A)('abc');
        class C { const B = 'strtoupper'(...); } echo (C::B)('x');";
    assert_eq!(php(code), "3X");
    let out = php("const A = $f(...);");
    let error = "\nFatal error: Cannot use dynamic function name in constant expression in ";
    assert!(out.starts_with(error), "{out}");
}

#[test]
fn a_number_is_no_class_name() {
    for (code, error) in [
        ("const A = (1)::class;", "Illegal class name"),
        ("const A = (1.5)::class;", "Illegal class name"),
        ("echo (1)::class;", "Illegal class name"),
        (
            "const A = ($x)::class;",
            "(expression)::class cannot be used in constant expressions",
        ),
    ] {
        let out = php(code);
        assert!(
            out.starts_with(&format!("\nFatal error: {error} in ")),
            "{code}: {out}"
        );
    }
}

/// `use` behind a braced namespace warns before the statement is refused.
#[test]
fn a_use_outside_of_a_namespace_warns_first() {
    let out = php("namespace {} use X, A\\B, C as D;");
    let at = "in Command line code on line 1\n";
    assert!(
        out.starts_with(&format!(
            "\nWarning: The use statement with non-compound name 'X' has no effect {at}\
             \nFatal error: No code may exist outside of namespace {{}} {at}"
        )),
        "{out}"
    );
}
