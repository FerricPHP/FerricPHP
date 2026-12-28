// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `xsl:copy-of` and `xsl:copy` of nodes in namespaces, as text and as a
//! `DOMDocument` that is read when everything the nodes were copied from is
//! gone. The `.out` files are PHP 8.5's output (libxslt 1.1.45).

use std::path::Path;
use std::process::Command;

fn compare(name: &str) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/xsl_copies");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join(format!("{name}.php")))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join(format!("{name}.out"))).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{out:?}");
    assert!(out.status.success(), "{out:?}");
}

/// Nodes of a variable, a parameter, a key, a document that `document()`
/// loaded, or that a PHP function gave, are copied with the namespaces they
/// are in: those documents are freed before the result is read.
#[test]
fn copies_have_namespaces_of_their_own() {
    compare("namespaces");
}

/// Where `xsl:copy` puts a namespace node and content, and what it says of
/// an attribute that comes too late.
#[test]
fn copies_of_namespace_nodes_and_attributes() {
    compare("nodes");
}

/// `getLineNo()` of what a stylesheet makes: the line of the original for a
/// copy, the stylesheet's for a literal element.
#[test]
fn elements_of_the_result_have_line_numbers() {
    compare("lines");
}
