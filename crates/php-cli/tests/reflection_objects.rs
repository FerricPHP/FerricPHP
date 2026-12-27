// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Reflection objects as the engine makes them (`getMethods()`,
//! `getTraits()`, `getParameters()`, the factories behind every getter):
//! their `$name`/`$class` properties, what `var_dump()`, comparison,
//! casts and dynamic properties see of them, one object per result and a
//! handle reused once free, weak references, subclasses with properties
//! of their own (more than a small block holds, too), subclasses made
//! without the constructor, the refusals (read-only names, `serialize()`,
//! `clone`), and cycles through a reflection object's state, which the
//! collector frees.
//! Expected: `/usr/bin/php8.5 -n -d date.timezone=UTC`.

use std::path::Path;
use std::process::Command;

fn run(jit: &str, opcache: bool) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/reflection_objects");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_php"));
    cmd.args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"]);
    cmd.args(["-d", "date.timezone=UTC"]);
    if opcache {
        cmd.args([
            "-d",
            "opcache.enable_cli=1",
            "-d",
            "opcache.file_update_protection=0",
        ]);
    }
    let out = cmd
        .arg(dir.join("main.php"))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    text.replace(&format!("{}/", dir.display()), "")
}

#[test]
fn reflection_objects_are_made_and_freed_as_in_php() {
    let expected = include_str!("reflection_objects/main.out");
    for jit in ["1", "0"] {
        for opcache in [false, true] {
            assert_eq!(
                run(jit, opcache),
                expected,
                "BUZZS_JIT={jit}, opcache.enable_cli={opcache}"
            );
        }
    }
}
