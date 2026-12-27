// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Properties of a class with native property handlers, `DateInterval`,
//! and of subclasses that declare their own (as Carbon's `CarbonInterval`
//! does), every site run several times:
//! - `main.php`: the interval's own names and a subclass's declared
//!   properties (public, protected, private, typed, readonly, one named as
//!   an interval's) read, written, tested, unset, appended to and bound by
//!   reference, from outside and inside; `__get`/`__set`/`__isset`; an
//!   interval that was never constructed; several classes at one site;
//!   clone, `unserialize()` (a readonly property restored) and
//!   `var_dump()`.
//! - `magic.php`: `isset()`, `empty()`, `??` and `property_exists()` on a
//!   subclass with `__get()` alone, with both and with `__isset()` alone:
//!   an initialised interval reads through `__get()` before it asks
//!   (`date_interval_has_property`), so `isset($interval->years)` is true
//!   where `__get()` returns a value, and an `__isset()` that says no is
//!   asked twice.
//! - `refs.php`: a reference to one of the interval's names is one to a
//!   temporary (`get_property_ptr_ptr` returning NULL): no property is
//!   made, the interval keeps its value, `$i->y[] = 1` cannot use a scalar
//!   as an array and `$i->y = &$x` is refused.
//! - `writes.php`: the interval's own names written (integers, strings,
//!   floats, arrays, objects, `f`, compound and increment forms, from
//!   inside a subclass, through a variable name), the assigned value the
//!   expression's, and a warning's handler that lets go of the object
//!   while its field is written.
//! Expected: `/usr/bin/php8.5 -n -d date.timezone=UTC`.

use std::path::Path;
use std::process::Command;

fn run(file: &str, jit: &str, opcache: bool) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/native_prop_handlers");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_php"));
    cmd.args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"]);
    cmd.args(["-d", "date.timezone=UTC"]);
    if opcache {
        cmd.args([
            "-d",
            "opcache.enable_cli=1",
            "-d",
            "opcache.file_update_protection=0",
        ]);
    }
    let out = cmd
        .arg(dir.join(file))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    text.replace(&format!("{}/", dir.display()), "")
}

fn same_as_php(file: &str, expected: &str) {
    for jit in ["1", "0"] {
        for opcache in [false, true] {
            assert_eq!(
                run(file, jit, opcache),
                expected,
                "{file}, BUZZS_JIT={jit}, opcache.enable_cli={opcache}"
            );
        }
    }
}

#[test]
fn an_interval_s_names_and_a_subclass_s_properties_answer_as_in_php() {
    same_as_php("main.php", include_str!("native_prop_handlers/main.out"));
}

#[test]
fn isset_on_an_interval_reads_through_get() {
    same_as_php("magic.php", include_str!("native_prop_handlers/magic.out"));
}

#[test]
fn a_reference_to_an_interval_s_name_is_to_a_temporary() {
    same_as_php("refs.php", include_str!("native_prop_handlers/refs.out"));
}

#[test]
fn a_write_of_an_interval_s_name_is_converted_and_kept() {
    same_as_php(
        "writes.php",
        include_str!("native_prop_handlers/writes.out"),
    );
}
