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

/// `preload_link()` links the anonymous classes whose `new class` the
/// preload script did not run (in a function, with a parent) as well: a
/// request lists them in the order of the file, and `new class` there gives
/// the preloaded class. Expected: `/usr/bin/php8.5 -n`.
#[test]
fn anonymous_classes_not_instantiated_while_preloading_are_declared() {
    let dir = std::env::temp_dir().join(format!("preload-anon-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let preload = dir.join("p.php");
    std::fs::write(
        &preload,
        "<?php\nclass PB {}\nfunction mk_pb() { return new class extends PB {}; }\n\
         $x = new class {};\nfunction mk_plain() { return new class {}; }\n",
    )
    .expect("write the preload script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "opcache.enable_cli=1", "-d"])
        .arg(format!("opcache.preload={}", preload.display()))
        .args([
            "-r",
            r#"$l = fn() => array_values(array_filter(get_declared_classes(), fn($n) => $n === "PB" || str_contains($n, "@anonymous")));
$a = $l(); echo json_encode($a), " "; $o = mk_pb();
echo var_export(in_array(get_class($o), $a, true), true), " ", var_export($l() === $a, true);"#,
        ])
        .output()
        .expect("run the CLI");
    let _ = std::fs::remove_dir_all(&dir);
    let file = preload.display().to_string().replace('/', "\\/");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!(
            "[\"PB\",\"PB@anonymous\\u0000{file}:3$0\",\"class@anonymous\\u0000{file}:4$1\",\
             \"class@anonymous\\u0000{file}:5$2\"] true true"
        )
    );
}
