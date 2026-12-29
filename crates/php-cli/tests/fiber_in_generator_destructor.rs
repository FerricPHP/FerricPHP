// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A destructor suspends a fiber as the generator another one delegated to
//! ends; the other one goes on, and ends, outside the fiber: the fiber's
//! frames don't lead through its frame. `main.out` is PHP 8.5's output. (C
//! goes on with the outer one though it has ended, in the first case: it gets
//! through as long as nothing else holds the inner one.)

use std::path::Path;
use std::process::Command;

#[test]
fn a_generator_goes_on_while_a_destructor_has_suspended_the_fiber_it_ran_in() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fiber_in_generator_destructor");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join("main.php"))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join("main.out")).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
    assert!(out.status.success(), "{:?}", out.status);
}
