// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What applications do with ext/pdo_sqlite and ext/sqlite3 that the php-src
//! tests don't: `applications/NAME.php` prints `applications/NAME.out`, which
//! php8.5 wrote. A test that is ignored needs a change in the engine; its
//! reason names it. Run them all with `--include-ignored`.

use std::path::Path;

fn check(name: &str) {
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../php-sqlite/tests/applications");
    let dir = std::env::temp_dir().join(format!("php_sqlite_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .arg(scripts.join(format!("{name}.php")))
        .arg(&dir)
        .output()
        .expect("spawn php");
    let _ = std::fs::remove_dir_all(&dir);
    let want = std::fs::read(scripts.join(format!("{name}.out"))).expect("read expected output");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&want),
        "{name}"
    );
}

macro_rules! applications {
    ($($(#[$attr:meta])* $name:ident,)*) => {
        $(
            #[test]
            $(#[$attr])*
            fn $name() {
                check(stringify!($name));
            }
        )*
    };
}

applications! {
    bytes_kept,
    function_arities,
    copy_of_open_file,
    emptied_file,
    #[ignore = "the engine keeps the pages of the file it knew"]
    emptied_file_used_on,
    #[ignore = "the engine lets one process open a file (turso#1853)"]
    two_processes,
    #[ignore = "the engine's pragma functions take no schema"]
    schema_argument,
    #[ignore = "the engine writes the text of a CREATE statement anew"]
    schema_text,
    #[ignore = "the engine only inserts into WITHOUT ROWID tables"]
    without_rowid,
    #[ignore = "the engine has no INSTEAD OF triggers (turso#13955)"]
    instead_of_trigger,
    #[ignore = "the engine has no FTS5 (turso#12507)"]
    full_text_search,
}
