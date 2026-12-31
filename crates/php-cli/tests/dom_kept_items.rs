// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a DOM collection keeps alive, against what PHP 8.5 prints
//! (`/usr/bin/php8.5 -n -d memory_limit=1G` with ext/dom loaded):
//! - `items`, `modern`: the reference a live list has to the item it returned
//!   last (`dom_map_cache_obj`, `ext/dom/obj_map.c`): which lists have one,
//!   what ends it, and the handles, weak references, destructors, counts and
//!   cycles that tell;
//! - `roots`: the possible roots its release makes;
//! - `children`: the collections an element keeps in a property slot.

use std::path::Path;
use std::process::Command;

fn check(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dom_kept_items");
    let expected =
        std::fs::read_to_string(dir.join(format!("{name}.out"))).expect("the expected output");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .current_dir(&dir)
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .args(["-d", "error_reporting=-1", "-d", "html_errors=0"])
        .arg(format!("{name}.php"))
        .output()
        .expect("run the script");
    let got = String::from_utf8_lossy(&out.stdout);
    for (i, (got, want)) in got.lines().zip(expected.lines()).enumerate() {
        assert_eq!(got, want, "{name}, output line {}", i + 1);
    }
    assert_eq!(got, expected, "{name}");
}

#[test]
fn items() {
    check("items");
}

#[test]
fn modern() {
    check("modern");
}

#[test]
fn roots() {
    check("roots");
}

#[test]
fn children() {
    check("children");
}
