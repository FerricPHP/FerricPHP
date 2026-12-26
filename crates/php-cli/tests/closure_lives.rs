// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A closure from its declaration to its release: it is put together in
//! its block (`Vm::zend_new_closure`), gets its op array with its scope at
//! its first call, and what it holds is released in place
//! (`closure::free_closure_data`), as a reflection object's state is
//! (`gc::free_block_state`). The script shows what a program can tell of it:
//! the order of destructors, the handles used again, weak references, the
//! collector's counts, scopes after a rebinding, static variables, the
//! memory left. Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

#[test]
fn closures_live_and_go_as_c_s() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/closure_lives");
    let expected = include_str!("closure_lives/main.out");
    for templates in ["8", "0", "always"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
            .args(["-d", "error_reporting=-1", "-d", "html_errors=0"])
            .args(["-d", "log_errors=0"])
            .arg(dir.join("main.php"))
            .env("BUZZS_JIT_TEMPLATES", templates)
            .output()
            .expect("run php");
        let shown =
            String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "");
        assert_eq!(
            shown,
            expected,
            "BUZZS_JIT_TEMPLATES={templates}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
