// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Which values are possible roots of a cycle, how many there are, and the
//! order of their slots, which is the order destructors run in when a cycle
//! is collected.
//! Expected: php-src master (20945cceae) with `-n` and the same options.

use std::path::Path;
use std::process::Command;

fn same_as_c(script: &str, expected: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gc_roots");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(script)
        .current_dir(&dir)
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}

/// The slots of an object's children are free before its own.
#[test]
fn an_object_leaves_after_its_properties() {
    same_as_c("leaves.php", include_str!("gc_roots/leaves.out"));
}

/// The slots roots and collected garbage leave are taken again last freed
/// first.
#[test]
fn free_slots() {
    same_as_c("slots.php", include_str!("gc_roots/slots.out"));
}

/// A released reference makes a root of its value, not of itself; printing
/// and serializing a value makes none that php-src doesn't.
#[test]
fn references_and_what_reads_them() {
    same_as_c("roots.php", include_str!("gc_roots/roots.out"));
}

/// An array is one root, whether a reference or another holder let go of it,
/// and frees its slot when it goes.
#[test]
fn arrays_behind_references() {
    same_as_c("arrays.php", include_str!("gc_roots/arrays.out"));
}

#[test]
fn enum_cases_are_none() {
    same_as_c("enums.php", include_str!("gc_roots/enums.out"));
}

/// The closure a function or the class lookup calls is one after the call,
/// and so is the object of it or of a method; a fake closure bound to no
/// object isn't.
#[test]
fn callbacks() {
    same_as_c("callbacks.php", include_str!("gc_roots/callbacks.out"));
}

/// The array an `ArrayObject` sorts is one if it has several elements,
/// whoever else holds what it was made of.
#[test]
fn sorts_of_array_objects() {
    same_as_c("sorts.php", include_str!("gc_roots/sorts.out"));
}

/// An array that lost its elements is one like any other; only `[]` itself
/// is not.
#[test]
fn arrays_without_elements() {
    same_as_c("empties.php", include_str!("gc_roots/empties.out"));
}

/// What a static variable or a reference holds is freed in the turn of the
/// garbage object that has it, not after all objects.
#[test]
fn garbage_behind_references() {
    same_as_c("frees.php", include_str!("gc_roots/frees.out"));
}

/// `+=` of an array makes no root of a reference it writes through.
#[test]
fn unions_in_place() {
    same_as_c("unions.php", include_str!("gc_roots/unions.out"));
}

/// What only reads a value, or works on it where it is, makes no root of the
/// reference that holds it; what replaces or sorts one makes the roots C does.
#[test]
fn readers_and_writers() {
    same_as_c("readers.php", include_str!("gc_roots/readers.out"));
}

/// A collection frees what it finds in the order of its roots and of what they
/// hold; the free list gives the handles to the next objects in turn. (The runs
/// of `gc_status()` count a second pass only if it has a root.)
#[test]
fn freed_in_the_order_of_the_roots() {
    same_as_c("order.php", include_str!("gc_roots/order.out"));
}
