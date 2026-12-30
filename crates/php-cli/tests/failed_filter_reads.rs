// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `stream_get_contents()` of a stream whose read filter fails: what the reads
//! before the failed one returned is the result, and what the failed one had
//! so far stays in the read buffer. `main.out` is what PHP 8.5 prints
//! (`-n -d extension=iconv`).

use std::path::Path;
use std::process::Command;

#[test]
fn a_failed_read_keeps_its_data_from_the_result() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/failed_filter_reads");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(dir.join("main.php"))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(dir.join("main.out")).expect("C's output");
    let got = String::from_utf8_lossy(&out.stdout);
    for (g, e) in got.lines().zip(expected.lines()) {
        assert_eq!(g, e);
    }
    assert_eq!(got, expected);
}
