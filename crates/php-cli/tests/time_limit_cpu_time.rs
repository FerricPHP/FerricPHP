// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `max_execution_time` counts CPU time, not wall time, as `/usr/bin/php8.5`
//! does on Linux (`setitimer(ITIMER_PROF)` in Zend/zend_execute_API.c):
//! time spent in `sleep()`/`usleep()` or waiting on I/O does not count, and
//! a busy loop still hits the limit. (zts_threads.rs checks that a ZTS request
//! thread is charged only its own CPU time.)

use std::process::Command;

fn php(code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-r", code])
        .output()
        .expect("spawn php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// C prints `done`: the 2.5 s asleep are not CPU time.
#[test]
fn sleeping_does_not_count_toward_the_limit() {
    let out = php("set_time_limit(1); sleep(2); usleep(500000); echo 'done';");
    assert_eq!(out, "done");
}

/// C: `Fatal error: Maximum execution time of 1 second exceeded`.
#[test]
fn a_busy_loop_still_hits_the_limit() {
    let out = php("set_time_limit(1); $x = 0; while (true) { $x++; }");
    assert!(
        out.contains("Fatal error: Maximum execution time of 1 second exceeded"),
        "{out}"
    );
}
