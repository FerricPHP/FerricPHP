// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The place an operation on `$o->name` works on where the name is not
//! simply a property of the object: a static property of its class
//! (`static_names.php`), an element of an `ArrayObject` with
//! `ARRAY_AS_PROPS` (`array_as_props.php`); and the one `function
//! &offsetGet()` returns (`offset_get_by_reference.php`).
//! And what `foreach`, `json_encode()` and their like find in an object: hooks
//! that came with a trait (`hooks_of_a_trait.php`), a property in place of an
//! abstract one (`abstract_hooks.php`), and the object an `ArrayObject` wraps
//! (`wrapped_objects.php`).
//! `property_places/NAME.out` is the output of PHP master, of the last three
//! that of PHP 8.5.

use std::path::Path;
use std::process::Command;

fn as_php(name: &str, expected: &str) {
    for (opcache, jit) in [("0", "0"), ("1", "1")] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .env("BUZZS_JIT", jit)
            .args(["-n", "-d", "memory_limit=1G", "-d"])
            .arg(format!("opcache.enable_cli={opcache}"))
            .args(["-d", "opcache.file_update_protection=0"])
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/property_places")
                    .join(name),
            )
            .output()
            .expect("run the script");
        let stdout = String::from_utf8_lossy(&out.stdout);
        for (n, (ours, theirs)) in stdout.lines().zip(expected.lines()).enumerate() {
            assert_eq!(ours, theirs, "{name}, line {}, opcache {opcache}", n + 1);
        }
        assert_eq!(stdout, expected, "{name}, opcache {opcache}");
    }
}

#[test]
fn a_name_of_a_static_property() {
    as_php(
        "static_names.php",
        include_str!("property_places/static_names.out"),
    );
}

#[test]
fn an_element_of_an_array_object() {
    as_php(
        "array_as_props.php",
        include_str!("property_places/array_as_props.out"),
    );
}

#[test]
fn an_offset_get_that_returns_a_reference() {
    as_php(
        "offset_get_by_reference.php",
        include_str!("property_places/offset_get_by_reference.out"),
    );
}

#[test]
fn hooks_that_came_with_a_trait() {
    as_php(
        "hooks_of_a_trait.php",
        include_str!("property_places/hooks_of_a_trait.out"),
    );
}

#[test]
fn a_property_in_place_of_an_abstract_one() {
    as_php(
        "abstract_hooks.php",
        include_str!("property_places/abstract_hooks.out"),
    );
}

#[test]
fn a_property_of_a_wrapped_object() {
    as_php(
        "wrapped_objects.php",
        include_str!("property_places/wrapped_objects.out"),
    );
}
