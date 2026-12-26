// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The `strict_types` mode a typed property is assigned in
//! (`property_uses_strict_types()`, `Zend/zend_object_handlers.c`): the
//! running frame's, so the code of an included file that declares
//! `strict_types=1` assigns strictly, a property hook's `$value` is
//! checked in the writer's mode, and a builtin
//! (`ReflectionProperty::setValue()`) always coerces; and the initializers
//! of typed properties, checked strictly when the class is first used,
//! its static ones too (`update_property()`, `Zend/zend_API.c`).
//! Symfony's JsonStreamer reads JSON with readers it generates in strict
//! files, and expects a `TypeError` for a mistyped value. Expected output
//! from `php8.5 -n`.

use std::process::Command;

const SCRIPT: &str = r#"<?php
class A { public bool $active = false; public int $n = 0; public static int $s = 0; }
function t($l, $f) {
    try { $f(); echo "$l: ok\n"; }
    catch (\TypeError $e) { $m = $e->getMessage(); echo "$l: ", strstr($m, ', called in', true) ?: $m, "\n"; }
}
$d = sys_get_temp_dir() . '/typed_strict_' . getmypid(); @mkdir($d);
file_put_contents("$d/strict.php", <<<'PHP'
<?php
declare(strict_types=1);
t('include', function () { $o = new A; $o->active = "no"; });
t('include-dynamic-name', function () { $o = new A; $o->{'active'} = "no"; });
t('include-static', function () { A::$s = "9"; });
return static function (string $s) {
    $p['x'] = static function ($data) { $o = new A; $o->{'n'} = $data; return $o; };
    return $p['x']($s);
};
PHP);
$f = require "$d/strict.php";
t('include-nested-closure', fn() => $f("99"));
file_put_contents("$d/strict2.php", <<<'PHP'
<?php
declare(strict_types=1);
$o = new A;
t('setValue', fn() => (new ReflectionProperty('A', 'n'))->setValue($o, "5"));
echo $o->n, "\n";
t('setValue-static', fn() => (new ReflectionProperty('A', 's'))->setValue(null, "6"));
echo A::$s, "\n";
t('setRawValue', fn() => (new ReflectionProperty('A', 'n'))->setRawValue($o, "7"));
t('setRawValueWithoutLazyInitialization', fn() => (new ReflectionProperty('A', 'n'))->setRawValueWithoutLazyInitialization($o, "8"));
echo $o->n, "\n";
class H { public int $x = 0 { set { $this->x = $value; } } }
t('hook', function () { $h = new H; $h->x = "12"; });
PHP);
require "$d/strict2.php";
t('main', function () { $o = new A; $o->n = "3"; echo $o->n, "\n"; });
class H2 { public int $x = 0 { set { $this->x = $value; } } }
t('hook-coercive', function () { $h = new H2; $h->x = "12"; echo $h->x, "\n"; });
class D { public int $x = E::C; public static int $s = E::C; }
class F { public static int $t = E::C; }
class E { const C = "5"; }
t('initializer', fn() => new D);
t('initializer-again', fn() => new D);
t('static-initializer-of-a-bad-class', fn() => D::$s);
t('static-initializer', fn() => F::$t);
t('static-initializer-again', fn() => F::$t);
unlink("$d/strict.php"); unlink("$d/strict2.php"); rmdir($d);
"#;

const EXPECTED: &str = r#"include: Cannot assign string to property A::$active of type bool
include-dynamic-name: Cannot assign string to property A::$active of type bool
include-static: Cannot assign string to property A::$s of type int
include-nested-closure: Cannot assign string to property A::$n of type int
setValue: ok
5
setValue-static: ok
6
setRawValue: ok
setRawValueWithoutLazyInitialization: ok
8
hook: H::$x::set(): Argument #1 ($value) must be of type int, string given
3
main: ok
12
hook-coercive: ok
initializer: Cannot assign string to property D::$x of type int
initializer-again: Cannot assign string to property D::$x of type int
static-initializer-of-a-bad-class: Cannot assign string to property D::$x of type int
static-initializer: Cannot assign string to property F::$t of type int
static-initializer-again: Cannot assign string to property F::$t of type int
"#;

#[test]
fn typed_properties_are_assigned_in_the_running_frames_mode() {
    let dir = std::env::temp_dir().join(format!("typed_prop_strict_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("main.php");
    std::fs::write(&file, SCRIPT).expect("write script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(&file)
        .output()
        .expect("run php");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "status {:?}", out.status);
    assert_eq!(String::from_utf8_lossy(&out.stdout), EXPECTED);
}
