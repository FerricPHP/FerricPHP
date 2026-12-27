// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A packed array appended to past `memory_limit`: its 1 MiB block (a large
//! block, in a chunk) grows into a huge one, which `zend_mm_realloc_slow()`
//! allocates whole, so the limit error names the new block rounded to pages
//! (2 MiB + 8 bytes: 2101248), not the growth, and is raised after that
//! append. A huge block growing again is checked for its growth
//! (`zend_mm_realloc_huge()`) and grows where it is (`mremap` without
//! `MREMAP_MAYMOVE`) when the pages after it are free; when they are not,
//! `zend_mm_realloc_slow()` allocates the new size whole, checks it whole
//! against the limits, copies and frees the old block. Expected:
//! `/usr/bin/php8.5 -n`.

use std::process::{Command, Output};

fn output(limit: &str) -> Output {
    let code = format!(
        "ini_set('memory_limit', '{limit}');
register_shutdown_function(function () {{ global $x; echo count($x), ' ', memory_get_usage(true), \"\\n\"; }});
$x = []; for ($i = 0; ; $i++) {{ $x[] = $i; }}"
    );
    Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", &code])
        .output()
        .expect("run the CLI")
}

fn run(limit: &str) -> (Option<i32>, String) {
    let out = output(limit);
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

fn fatal(limit: usize, tried: usize, line: u32) -> String {
    format!(
        "\nFatal error: Allowed memory size of {limit} bytes exhausted (tried to allocate {tried} bytes) in Command line code on line {line}\nStack trace:\n#0 {{main}}\n"
    )
}

#[test]
fn a_large_block_grown_huge_names_the_whole_new_block() {
    assert_eq!(
        run("4M"),
        (
            Some(255),
            fatal(4_194_304, 2_101_248, 3) + "65537 4198400\n"
        )
    );
}

#[test]
fn a_huge_block_grown_again_names_the_growth() {
    assert_eq!(
        run("5M"),
        (
            Some(255),
            fatal(5_242_880, 2_097_152, 3) + "131073 6295552\n"
        )
    );
}

#[test]
fn a_huge_block_moved_names_the_whole_new_block() {
    assert_eq!(
        run("8M"),
        (
            Some(255),
            fatal(8_388_608, 4_198_400, 3) + "131073 6295552\n"
        )
    );
}

/// The moved block is checked whole against the hard limit, which counts
/// the heap's chunks: `zend_mm_hard_limit_error()` prints to stderr and
/// leaves with `_exit(137)`, before the shutdown function. Whether the block
/// has to move is up to the kernel: now and then the pages after it are free,
/// it grows where it is, and the growth is over the limit (PHP 8.5: 209 of
/// 1,000 runs, this one: 14).
#[test]
fn a_huge_block_moved_past_the_hard_limit_ends_the_process() {
    for (limit, bytes, hard) in [
        ("11M", 11_534_336, 23_068_672),
        ("13M", 13_631_488, 27_262_976),
    ] {
        let out = output(limit);
        let stdout = String::from_utf8_lossy(&out.stdout);
        if out.status.code() == Some(255) {
            assert_eq!(
                stdout,
                fatal(bytes, 8_392_704, 3) + "262145 10489856\n",
                "{limit}"
            );
            continue;
        }
        assert_eq!(out.status.code(), Some(137), "{limit}");
        assert_eq!(stdout, "", "{limit}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!(
                "Hard memory limit of {hard} bytes exhausted (tried to allocate 16781312 bytes) in Command line code on line 3\n"
            ),
            "{limit}"
        );
    }
}
