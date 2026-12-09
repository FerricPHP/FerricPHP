// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The SVG probe of `getimagesize()` parses with `XML_PARSE_NOERROR`: a
//! document it cannot parse (a `<?php` file) reports nothing, now or at
//! the next libxml call, unless internal errors are on, which list it
//! (ref: ext/libxml/image_svg.c, libxml.c).

use std::io::Write;
use std::process::{Command, Stdio};

fn run(source: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(source.as_bytes())
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Expected output: PHP 8.5.
#[test]
fn svg_probe_reports_no_parse_error() {
    assert_eq!(run(SOURCE), EXPECTED);
}

const SOURCE: &str = r#"<?php
var_dump(getimagesizefromstring("<?php\necho 1;\n"));
var_dump(count(libxml_get_errors()), error_get_last());
$w = new XMLWriter(); var_dump($w->openMemory());
libxml_use_internal_errors(true);
var_dump(getimagesizefromstring("<?php\necho 1;\n"));
var_dump(count(libxml_get_errors()));
"#;

const EXPECTED: &str = "bool(false)\nint(0)\nNULL\nbool(true)\nbool(false)\nint(1)\n";
