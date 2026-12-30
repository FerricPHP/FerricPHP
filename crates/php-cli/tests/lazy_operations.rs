// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Every operation on a property of a lazy object: whether it initializes the
//! object, on which object hooks and magic methods run, whose property of the
//! name is meant, and the diagnostics before and after the initialization.
//! Expected: php-src master (8.7.0-dev) with `-n`; 8.5.4 gives the deprecation
//! of a new dynamic property twice and has another text for reading a
//! property with a `set` hook only.

use std::path::Path;
use std::process::Command;

fn run(name: &str, args: &[&str]) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/lazy_operations");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(name)
        .args(args)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[track_caller]
fn same(name: &str, shown: &str, expected: &str) {
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "{name}, line {}", n + 1);
    }
    assert_eq!(shown, expected, "{name}");
}

/// Some 60 operations on ghosts and proxies of classes with and without each
/// magic method: not initialized, initialized, with some properties set, and
/// with an initializer that throws.
#[test]
fn each_operation_on_each_kind() {
    let mut shown = String::new();
    for class in ["B", "G", "S", "I", "U", "All"] {
        for kind in ["ghost", "proxy", "done proxy", "throws", "part"] {
            shown.push_str(&run("matrix.php", &[class, kind]));
        }
    }
    same("matrix", &shown, include_str!("lazy_operations/matrix.out"));
}

/// Random programs. For more of them, compare the output of
/// `random.php FROM TO` with C's.
#[test]
fn random_operations() {
    same(
        "random",
        &run("random.php", &["0", "150"]),
        include_str!("lazy_operations/random.out"),
    );
}

/// A method of the parent works on the parent's private property, not on the
/// child's public one of the same name.
#[test]
fn private_properties_of_the_parent() {
    same(
        "parent_private",
        &run("parent_private.php", &[]),
        include_str!("lazy_operations/parent_private.out"),
    );
}

#[test]
fn errors() {
    same(
        "texts",
        &run("texts.php", &[]),
        include_str!("lazy_operations/texts.out"),
    );
}
