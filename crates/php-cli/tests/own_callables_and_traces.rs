// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `[$this, 'privateMethod']` and `[self::class, 'privateMethod']` passed to
//! a builtin from their own class, from a subclass and from outside
//! (visibility, shadowing by an ancestor's private method, `__call` and
//! `__callStatic`), and what backtraces show of such calls.
//! Expected: `/usr/bin/php8.5` with the same options.

use std::path::Path;
use std::process::Command;

#[test]
fn own_callables_and_traces_are_as_in_c() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/own_callables_and_traces");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join("own.php"))
        .current_dir(&dir)
        .output()
        .expect("run php");
    // The directory, as it is and as JSON escapes it, is left out.
    let prefix = format!("{}/", dir.display());
    let shown = String::from_utf8_lossy(&out.stdout)
        .replace(&prefix, "")
        .replace(&prefix.replace('/', "\\/"), "");
    let expected = include_str!("own_callables_and_traces/expected.out");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}
