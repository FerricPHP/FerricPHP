// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The compiled units kept for files included again
//! (`php_vm::include::reuse`) must not use up memory php-src would have
//! freed: it frees an include's op array once it has run, so a script that
//! includes a large file many times and then allocates near its
//! `memory_limit` runs to its end there (review of #48). Expected output
//! from `php8.5 -n -d memory_limit=32M`.

use std::process::Command;

#[test]
fn many_includes_leave_room_near_the_memory_limit() {
    let dir = std::env::temp_dir().join(format!("php-include-reuse-memory-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    // A 1.1 MB message table, as MediaWiki's `MessagesEn.php` is included.
    let mut table = String::from("<?php\nreturn [\n");
    for i in 0..20_000 {
        table.push_str(&format!(
            "    'key{i}' => 'message number {i} with some text',\n"
        ));
    }
    table.push_str("];\n");
    std::fs::write(dir.join("big.php"), table).expect("write the table");
    let script = dir.join("t.php");
    std::fs::write(
        &script,
        "<?php\n\
         $f = __DIR__ . '/big.php';\n\
         for ($i = 0; $i < 30; $i++) { $m = include $f; }\n\
         unset($m);\n\
         $s = str_repeat('x', 24 << 20);\n\
         echo 'ok ', strlen($s) >> 20, \"\\n\";\n",
    )
    .expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=32M", "-d", "display_errors=1"])
        .arg(&script)
        .output()
        .expect("run the CLI");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "ok 24\n");
}
