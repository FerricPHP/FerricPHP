// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! SPL method calls through the one handler of `php-ext-spl`: the
//! function name an argument error shows for every heap and priority
//! queue method, for `ArrayObject`, `ArrayIterator` and
//! `RecursiveArrayIterator` (the declaring class's) and for a sample of
//! the other classes; arguments handed on as they were passed (a copy is
//! the caller's no more) and collected when named arguments skip a
//! parameter; the methods the handler treats apart (the sort methods,
//! `SplFixedArray::offsetGet()`/`getIterator()`, the constructors of
//! `IteratorIterator` and the callback filters, `unserialize()`);
//! subclasses that override a method and call the parent's; one call site
//! calling different methods.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/spl_method_calls");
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
fn spl_method_calls_answer_as_c_does() {
    let expected = include_str!("spl_method_calls/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
