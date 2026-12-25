// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The handles objects get after `gc_collect_cycles()` freed cycles: the
//! collector destroys its garbage in root buffer order, an object whose
//! last holder is destroyed is freed inside that holder's `free_obj`
//! (its handle goes on the free list first), and the handle of a
//! destroyed object is free at once, whoever still points at it. Cycles
//! through a closure's bound variable, a closure and a self reference,
//! `ArrayObject`, two plain objects, arrays of objects, a reflection
//! object and a generator; one cycle and two, after earlier collections;
//! a mix with arrays, a reference and live objects in between.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

#[test]
fn handles_are_reused_in_php_s_order_after_a_collection() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gc_handle_order");
    let expected = include_str!("gc_handle_order/main.out");
    for jit in ["1", "0"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .arg("-n")
            .arg(dir.join("main.php"))
            .env("BUZZS_JIT", jit)
            .output()
            .expect("run php");
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        assert_eq!(text, expected, "BUZZS_JIT={jit}");
    }
}
