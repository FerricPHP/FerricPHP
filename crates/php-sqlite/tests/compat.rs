// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Database files and SQL that frameworks and other programs share with C's
//! `SQLite`: `compat/NAME.php` prints `compat/NAME.out`, which php8.5 wrote.
//! The files in `compat/files.php` were made with C's `SQLite` too.

use std::path::Path;

fn check(name: &str) {
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../php-sqlite/tests/compat");
    let dir = std::env::temp_dir().join(format!("php_sqlite_compat_{name}_{}", std::process::id()));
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

macro_rules! compat {
    ($($name:ident,)*) => {
        $(
            #[test]
            fn $name() {
                check(stringify!($name));
            }
        )*
    };
}

compat! {
    auto_vacuum,
    change_counter,
    drop_all_tables,
    hot_journal,
    integrity_check_of_a_table,
    killed_while_writing,
    locks,
    missing_modules,
    pragma_values,
    quoted_unique_columns,
    reading_does_not_write,
    replaced_file,
    schema_lists,
    unreadable_files,
}
