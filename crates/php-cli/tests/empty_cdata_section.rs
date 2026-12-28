// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! An empty `<![CDATA[]]>` is a node of its own wherever XML is read, and
//! `XMLReader` calls a section of blanks a CDATA section, not white space.
//! The `.out` files are PHP 8.5's output.

use std::path::Path;
use std::process::Command;

fn compare(name: &str) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/empty_cdata_section");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join(format!("{name}.php")))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join(format!("{name}.out"))).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{out:?}");
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn an_empty_section_is_a_node() {
    compare("cases");
}

/// A stylesheet loses its blank texts, also those beside a CDATA section, but
/// no section.
#[test]
fn stylesheets_keep_sections() {
    compare("stylesheets");
}
