// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `foreach` by reference over arrays, and arithmetic on what a reference
//! holds. The loop's common step runs inline and `+=`, `+`, `-` and `*`
//! read a number behind a reference where it is; the script has what that
//! must not change: packed arrays and hashes with and without a key, the
//! elements left references, a shared array separated, the array
//! appended to, cut, sorted, replaced or no array any more during the
//! loop, nested loops over one array, what the variable held before
//! (destructors, one that throws), elements that are references, lists,
//! arrays in properties, elements, parameters and generators, the
//! warnings for what cannot be walked, every arithmetic assignment and
//! binary operator on ints, floats, numeric and other strings, arrays
//! and objects behind the reference (overflow, the errors, undefined
//! operands), typed references, globals, statics, parameters by
//! reference, and loops long enough for the JIT.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/foreach_by_ref");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

#[test]
fn by_reference_loops_answer_as_c_does() {
    let expected = include_str!("foreach_by_ref/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
