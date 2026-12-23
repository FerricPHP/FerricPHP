// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A generator walked by argument unpacking (`f(...$gen)`), array
//! unpacking, `foreach` and `iterator_to_array()`, alone and through
//! `yield from` chains one, two and seventy generators deep: the values and
//! keys each walk sees, the `yield from` chain in a backtrace taken inside
//! the generator that runs (also for a walk begun inside another walk),
//! what a closed or already advanced generator, a key that is no int or
//! string and an exception thrown inside leave, one generator two others
//! delegate to, and `send()` through a chain.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/generator_walks");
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
fn a_generator_walk_sees_what_c_shows() {
    let expected = include_str!("generator_walks/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
