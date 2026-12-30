// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Scripts over the fast paths of Candidate 27 (XSLT, `XMLReader`,
//! `xml_parse()`, DOM and `SimpleXML`), each against what PHP 8.5 prints
//! (`/usr/bin/php8.5 -n -d memory_limit=1G` with the extensions dom, xml,
//! simplexml, xmlreader and xsl loaded and the settings of [`check`]):
//! - `xslt`, `xpath`: compiled instructions, value templates, keys, sorts,
//!   parameters, callbacks, and every kind of XPath expression, with the
//!   errors;
//! - `reader`: properties, attributes, moves and the `read*()` methods;
//! - `sax`: what the handlers get and hold, and handlers that fail;
//! - `dom`, `simplexml`, `simplexml_unlinked`: direct methods and property
//!   accesses, identity, lifetime, subclasses, reference counts;
//! - `doctype_copies`, `document_copies`: a DTD copied by a reader, an import
//!   and a clone, and whole documents;
//! - `doctype_comments`, `malformed_comments`, `doctype_extents`: comments and
//!   processing instructions, in a DTD too, and where a DTD ends;
//! - `simplexml_compound`, `freed_containers`: compound assignments to children,
//!   and when the destructor of a temporary container runs;
//! - `debug_counts`: `debug_zval_dump()` of native objects;
//! - `random_dom`, `random_simplexml`: fixed random walks of tree changes
//!   with nodes kept across them.
//!
//! What a script leaves out because PHP's master or libxml2 2.15 differ from
//! 8.5 with the system's libxml2 (2.9.14) is said at its top.

use std::path::Path;
use std::process::Command;

fn check(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/candidate_27");
    let expected = std::fs::read(dir.join(format!("{name}.out"))).expect("the expected output");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .current_dir(&dir)
        .args(["-n", "-d", "memory_limit=1G", "-d", "log_errors=0"])
        .args(["-d", "display_errors=1", "-d", "error_reporting=-1"])
        .args(["-d", "html_errors=0"])
        .arg(format!("{name}.php"))
        .output()
        .expect("run the script");
    // (`%DIR_LEN%`: the length of a `baseURI`, the directory with a slash.)
    let dir = dir.to_string_lossy();
    let (got, expected) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&expected)
            .replace("%DIR%", &dir)
            .replace("%DIR_LEN%", &(dir.len() + 1).to_string()),
    );
    let at = got
        .lines()
        .zip(expected.lines())
        .position(|(g, e)| g != e)
        .unwrap_or(got.lines().count().min(expected.lines().count()));
    assert!(
        got == expected,
        "{name}, output line {}:\n got {:?}\nwant {:?}\n{}",
        at + 1,
        got.lines().nth(at),
        expected.lines().nth(at),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn xslt() {
    check("xslt");
}

#[test]
fn xpath() {
    check("xpath");
}

#[test]
fn reader() {
    check("reader");
}

#[test]
fn sax() {
    check("sax");
}

#[test]
fn dom() {
    check("dom");
}

#[test]
fn random_dom() {
    check("random_dom");
}

#[test]
fn simplexml() {
    check("simplexml");
}

#[test]
fn simplexml_unlinked() {
    check("simplexml_unlinked");
}

#[test]
fn random_simplexml() {
    check("random_simplexml");
}

#[test]
fn doctype_copies() {
    check("doctype_copies");
}

#[test]
fn document_copies() {
    check("document_copies");
}

#[test]
fn doctype_comments() {
    check("doctype_comments");
}

#[test]
fn malformed_comments() {
    check("malformed_comments");
}

#[test]
fn doctype_extents() {
    check("doctype_extents");
}

#[test]
fn simplexml_compound() {
    check("simplexml_compound");
}

#[test]
fn freed_containers() {
    check("freed_containers");
}

#[test]
fn debug_counts() {
    check("debug_counts");
}
