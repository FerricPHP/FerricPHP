// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a stream leaves in the process once nothing refers to it, against
//! what PHP 8.5 prints: no descriptor and no memory, also where a reader has
//! it (`XMLReader::fromStream()`, `getimagesize()` of an SVG), which closes it
//! as it is freed (`xmlFreeTextReader`).

use std::path::Path;
use std::process::Command;

/// What `page.php` prints and what PHP 8.5 does.
fn check(page: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/streams_left_open");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .current_dir(&dir)
        .args(["-n", "-d", "memory_limit=1G"])
        .arg(format!("{page}.php"))
        .output()
        .expect("php runs");
    let expected = std::fs::read_to_string(dir.join(format!("{page}.out")));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        expected.expect("the expected output")
    );
}

#[test]
fn nothing_is_left() {
    check("page");
}

/// When the stream of a reader is closed: with the reader's last reference,
/// among the destructors of the request's end too.
#[test]
fn a_reader_closes_its_stream_in_order() {
    check("order");
}
