// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The property sites of methods that subclasses inherit, run on objects of
//! many classes in turn (`Class::KEEPS_PROPS`, `scope_slot`):
//! `inherited_method_sites/main.php` reads, writes, tests, unsets, appends
//! to and binds properties of `$this` in a base class whose subclasses add
//! properties, hide a private one, declare one again (wider, with hooks),
//! have magic methods or extend an internal class; traits' methods; an
//! included file; closures bound to objects that are none of their scope's;
//! lazy objects; and values whose destructors run when they are replaced.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(env: &[(&str, &str)], opcache: bool) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/inherited_method_sites");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_php"));
    cmd.args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"]);
    if opcache {
        cmd.args(["-d", "opcache.enable_cli=1"]);
        cmd.args(["-d", "opcache.file_update_protection=0"]);
    }
    let out = cmd
        .arg(dir.join("main.php"))
        .envs(env.iter().copied())
        .current_dir(&dir)
        .output()
        .expect("run php");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    text.replace(dir.to_str().expect("UTF-8"), "%DIR%")
}

#[test]
fn an_inherited_method_finds_each_subclass_s_properties() {
    let expected = include_str!("inherited_method_sites/main.out");
    for env in [
        &[("BUZZS_JIT", "1")][..],
        &[("BUZZS_JIT", "0")],
        &[("BUZZS_JIT_TEMPLATES", "always")],
    ] {
        for opcache in [false, true] {
            let got = run(env, opcache);
            for (i, (g, e)) in got.lines().zip(expected.lines()).enumerate() {
                assert_eq!(g, e, "line {}, {env:?}, opcache {opcache}", i + 1);
            }
            assert_eq!(got, expected, "{env:?}, opcache {opcache}");
        }
    }
}
