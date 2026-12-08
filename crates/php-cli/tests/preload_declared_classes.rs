// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `get_declared_classes()` in a request after `opcache.preload`: the
//! preloaded classes, an anonymous class the preload script made, and a
//! `class_alias()` it made, listed by its lowercase key after them (the
//! order of php-src's class table). Expected: php-src master (cb90f9a2377).

use std::process::Command;

#[test]
fn preloaded_alias_and_anonymous_class_are_declared() {
    let dir = std::env::temp_dir().join(format!("preload-declared-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let preload = dir.join("p.php");
    std::fs::write(
        &preload,
        "<?php\nclass PA {}\nclass_alias('PA', 'PAlias');\n$x = new class {};\n",
    )
    .expect("write the preload script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "opcache.enable_cli=1", "-d"])
        .arg(format!("opcache.preload={}", preload.display()))
        .args([
            "-r",
            "echo json_encode(array_values(array_filter(get_declared_classes(), fn($n) => stripos($n, 'pa') === 0 || str_contains($n, 'class@')))), ' ', var_export(class_exists('PAlias'), true);",
        ])
        .output()
        .expect("run the CLI");
    let _ = std::fs::remove_dir_all(&dir);
    let anon = format!(
        "class@anonymous\\u0000{}:4$0",
        preload.display().to_string().replace('/', "\\/")
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("[\"ParseError\",\"ParentIterator\",\"PA\",\"{anon}\",\"palias\"] true")
    );
}
