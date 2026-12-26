// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A user class extending an uncloneable internal class is uncloneable
//! too: `create_object` is inherited, and with it the object handlers
//! without `clone_obj` (`zend_objects_clone_obj` is never reached). `clone`
//! throws "Trying to clone an uncloneable object of class <the subclass>"
//! before it looks at any `__clone()`, by every way of cloning, and
//! `ReflectionClass::isCloneable()` says what C's says (a public
//! `__clone()` of the subclass makes it say `true`, as C's does).
//! `WeakMap` is cloneable.
//! Expected: `/usr/bin/php8.5` with its extensions loaded.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/uncloneable_subclasses");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

/// Subclasses of the reflection classes and of `XMLWriter`, `XMLReader`,
/// `ZipArchive`, `XSLTProcessor`, `Collator` and `DOMXPath`; cloneable
/// classes beside them; `clone` as an expression, as a function, as a
/// first-class callable and as a callback, and from inside the class.
#[test]
fn a_subclass_of_an_uncloneable_class_is_uncloneable() {
    let expected = include_str!("uncloneable_subclasses/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
