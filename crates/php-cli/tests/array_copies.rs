// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a copied array looks like (`zend_array_dup`): order, holes, the next
//! free key, the internal pointer, `foreach` by reference going on in it, and
//! references only the original holds. The `.out` files are PHP 8.5's output.

use std::path::Path;
use std::process::Command;

/// What our PHP prints for `script`, against C's output in `expected`.
fn as_php(script: &str, expected: &str) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/array_copies");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join(script))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join(expected)).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
}

#[test]
fn a_copy_is_what_php_makes_of_it() {
    as_php("cases.php", "cases.out");
}

/// Where the internal pointer stands after an array was separated by an
/// `unset()` that finds nothing, and after it was squeezed for the next
/// element.
#[test]
fn the_internal_pointer_stands_where_php_leaves_it() {
    as_php("pointer.php", "pointer.out");
}

/// What is written in place and what is copied first: `+=`, `array_walk()`,
/// sorts of one element, `array_replace()` of a temporary and other writes.
#[test]
fn an_array_held_alone_is_written_in_place() {
    as_php("in_place.php", "in_place.out");
}

/// The holes of a list are gone once it is a hash.
#[test]
fn a_list_with_holes_loses_them_when_it_becomes_a_hash() {
    as_php("squeezed.php", "squeezed.out");
}

/// `array_pad()` and `yield from` an array hand an element's reference on, also
/// one only the array holds.
#[test]
fn an_elements_reference_is_handed_on_where_php_does() {
    as_php("references.php", "references.out");
}

/// `array_map()` of a list with holes is a list of the same size.
#[test]
fn a_mapped_list_with_holes_keeps_its_size() {
    as_php("map.php", "map.out");
}

/// `+=` of a property with a type makes a new array, other places keep theirs;
/// an emptied array unpacked leaves the result without a list.
#[test]
fn an_array_is_a_new_one_where_php_makes_it() {
    as_php("own.php", "own.out");
}
