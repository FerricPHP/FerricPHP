// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A packed array appended to past `memory_limit`: its 1 MiB block (a large
//! block, in a chunk) grows into a huge one, which `zend_mm_realloc_slow()`
//! allocates whole, so the limit error names the new block rounded to pages
//! (2 MiB + 8 bytes: 2101248), not the growth, and is raised after that
//! append. A huge block growing again is checked for its growth
//! (`zend_mm_realloc_huge()`). Expected: `/usr/bin/php8.5 -n`.

use std::process::Command;

fn run(limit: &str) -> (Option<i32>, String) {
    let code = format!(
        "ini_set('memory_limit', '{limit}');
register_shutdown_function(function () {{ global $x; echo count($x), ' ', memory_get_usage(true), \"\\n\"; }});
$x = []; for ($i = 0; ; $i++) {{ $x[] = $i; }}"
    );
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", &code])
        .output()
        .expect("run the CLI");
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
