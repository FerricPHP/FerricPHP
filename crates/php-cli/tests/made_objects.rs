// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a class and a function remember for the next object or closure made
//! of them: the constructor `new` calls (`Class::new_ctor`), whether there is
//! a destructor (`Class::has_destructor`), the table of the closures a
//! function declares (`OpArray::lambdas`), where a closure's bound variables
//! go (`UserFunction::use_cv`), the class its scope names
//! (`closure::zend_closure_call_first`). The script makes them several times
//! at the same sites, of classes that answer differently, and in several
//! scopes. Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

#[test]
fn objects_and_closures_are_made_as_c_s() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/made_objects");
    let expected = include_str!("made_objects/main.out");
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
