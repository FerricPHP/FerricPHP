// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Internal class constants have the types php-src's stubs declare
//! (`public const int CREATE`), so reflection shows them and a class
//! redeclaring one must keep a compatible type
//! (`do_inherit_constant_check`). Expected:
//! `/usr/bin/php8.5 -n -d memory_limit=1G` with the extensions loaded
//! (`typed_internal_constants.out`: every internal class constant of
//! php8.5 with all of Ubuntu's extensions; `{V}` is the libzip version).

use std::process::Command;

fn php(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .args(args)
        .output()
        .expect("spawn php");
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

/// Runs `code` from a file named `name`; `{FILE}` stands for its path.
fn run_file(name: &str, code: &str) -> String {
    let dir = std::env::temp_dir().join(format!("typed-consts-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make a folder");
    let file = dir.join(name);
    std::fs::write(&file, code).expect("write");
    let path = file.to_str().expect("UTF-8 path").to_owned();
    let out = php(&[&path]);
    let _ = std::fs::remove_dir_all(&dir);
    out.replace(&path, "{FILE}")
}

const READERS: &str = r#"<?php
foreach ([
    ['ReflectionMethod', 'IS_PUBLIC'], ['Attribute', 'TARGET_CLASS'], ['DateTimeInterface', 'ATOM'],
    ['DateTime', 'ATOM'], ['ZipArchive', 'CREATE'], ['ZipArchive', 'LIBZIP_VERSION'],
    ['IntlChar', 'NO_NUMERIC_VALUE'], ['Locale', 'DEFAULT_LOCALE'], ['PDO', 'PARAM_INT'],
    ['PDO', 'ERR_NONE'], ['PDO', 'SQLITE_DETERMINISTIC'], ['Pdo\Sqlite', 'DETERMINISTIC'],
] as [$c, $n]) {
    $k = new ReflectionClassConstant($c, $n);
    echo "$c::$n ", var_export($k->hasType(), true), ' ', var_export((string) $k->getType(), true), ' ',
        $k->getType() === null ? 'null' : get_class($k->getType()), ' ', var_export($k->getType()?->allowsNull(), true), "\n";
    echo '  ', trim((string) $k), "\n";
}
"#;

const READERS_EXPECTED: &str = r#"ReflectionMethod::IS_PUBLIC true 'int' ReflectionNamedType false
  Constant [ public int IS_PUBLIC ] { 1 }
Attribute::TARGET_CLASS true 'int' ReflectionNamedType false
  Constant [ public int TARGET_CLASS ] { 1 }
DateTimeInterface::ATOM true 'string' ReflectionNamedType false
  Constant [ public string ATOM ] { Y-m-d\TH:i:sP }
DateTime::ATOM true 'string' ReflectionNamedType false
  Constant [ public string ATOM ] { Y-m-d\TH:i:sP }
ZipArchive::CREATE true 'int' ReflectionNamedType false
  Constant [ public int CREATE ] { 1 }
ZipArchive::LIBZIP_VERSION true 'string' ReflectionNamedType false
  Constant [ public string LIBZIP_VERSION ] { {V} }
IntlChar::NO_NUMERIC_VALUE true 'float' ReflectionNamedType false
  Constant [ public float NO_NUMERIC_VALUE ] { -123456789 }
Locale::DEFAULT_LOCALE true 'null' ReflectionNamedType true
  Constant [ public null DEFAULT_LOCALE ] {  }
PDO::PARAM_INT true 'int' ReflectionNamedType false
  Constant [ public int PARAM_INT ] { 1 }
PDO::ERR_NONE true 'string' ReflectionNamedType false
  Constant [ public string ERR_NONE ] { 00000 }
PDO::SQLITE_DETERMINISTIC false '' null NULL
  Constant [ public int SQLITE_DETERMINISTIC ] { 2048 }
Pdo\Sqlite::DETERMINISTIC true 'int' ReflectionNamedType false
  Constant [ public int DETERMINISTIC ] { 2048 }
"#;

#[test]
fn reflection_shows_the_stub_types() {
    let v = php(&["-r", "echo ZipArchive::LIBZIP_VERSION;"]);
    assert_eq!(
        run_file("readers.php", READERS),
        READERS_EXPECTED.replace("{V}", &v)
    );
}

#[test]
fn a_redeclaration_keeps_a_compatible_type() {
    let typed = "<?php\nclass Typed extends ReflectionMethod { const int IS_PUBLIC = 5; }\necho Typed::IS_PUBLIC, \"\\n\";\n";
    assert_eq!(run_file("typed.php", typed), "5\n");
    let untyped = "<?php\nclass Typed extends ReflectionMethod { const int IS_PUBLIC = 5; }\n\
                   echo Typed::IS_PUBLIC, \"\\n\";\n\
                   class Untyped extends ReflectionMethod { const IS_PUBLIC = 5; }\n\
                   echo Untyped::IS_PUBLIC, \"\\n\";\n";
    assert_eq!(
        run_file("untyped.php", untyped),
        "\nFatal error: Type of Untyped::IS_PUBLIC must be compatible with ReflectionMethod::IS_PUBLIC of type int in {FILE} on line 4\nStack trace:\n#0 {main}\n"
    );
    let iface = "<?php\ninterface I extends DateTimeInterface { const ATOM = 1; }\necho \"unreached\\n\";\n";
    assert_eq!(
        run_file("iface.php", iface),
        "\nFatal error: Type of I::ATOM must be compatible with DateTimeInterface::ATOM of type string in {FILE} on line 2\nStack trace:\n#0 {main}\n"
    );
}

const DUMP: &str = r#"<?php
$out = [];
foreach (array_merge(get_declared_classes(), get_declared_interfaces()) as $c) {
    $r = new ReflectionClass($c);
    if (!$r->isInternal()) continue;
    foreach ($r->getReflectionConstants() as $k) {
        if ($k->getDeclaringClass()->name !== $r->name || $k->isEnumCase()) continue;
        $out[] = $r->name . '::' . $k->name . ' ' . ($k->hasType() ? (string) $k->getType() : '-');
    }
}
sort($out);
echo implode("\n", $out), "\n";
"#;

/// Every internal class constant php8.5 has, of a class we have too,
/// has php8.5's type (`-` for none).
#[test]
fn every_internal_class_constant_has_c_s_type() {
    let ours = run_file("dump.php", DUMP);
    let ours: std::collections::HashMap<&str, &str> =
        ours.lines().filter_map(|l| l.split_once(' ')).collect();
    let mut wrong = Vec::new();
    let mut compared = 0;
    for line in include_str!("typed_internal_constants.out").lines() {
        let Some((name, ty)) = line.split_once(' ') else {
            continue;
        };
        if let Some(&mine) = ours.get(name) {
            compared += 1;
            if mine != ty {
                wrong.push(format!("{name}: ours {mine}, C {ty}"));
            }
        }
    }
    assert!(compared > 1000, "only {compared} constants compared");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
