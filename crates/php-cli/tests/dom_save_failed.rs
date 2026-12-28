// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Documents written, three times each, to files that cannot be opened, in
//! encodings that need a converter: closing the converter of a failed save
//! must leave libxml's own entry for the encoding alone, which the next save
//! looks up. Then the same documents written to a file that can be opened.
//! The expected output is PHP 8.5's, one operation a process. Where that
//! aborts (it closes the converter twice with libxml2 2.14.4 or later, php-src
//! GH-23678) it is what the same method returns for an encoding where it does
//! not: `false`, and 0 from `saveHTMLFile()` (`htmlSaveFileFormat()` returns 0
//! without a file, and `false` is only for -1).

use std::path::Path;
use std::process::Command;

#[test]
fn a_save_that_fails_leaves_the_converters_alone() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dom_save_failed");
    let dir = std::env::temp_dir().join(format!("php-dom-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder for the documents");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join("save.php"))
        .arg(&dir)
        .output()
        .expect("run the CLI");
    let _ = std::fs::remove_dir_all(&dir);
    let expected = std::fs::read_to_string(here.join("save.out")).expect("the expected output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{out:?}");
    assert!(out.status.success(), "{out:?}");
}
