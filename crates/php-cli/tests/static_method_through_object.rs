// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A static method called through an object (`$this->same()` of a
//! `static function same()`): `ZEND_INIT_METHOD_CALL` pushes its frame
//! with the object's class as the called scope and no `$this`, and
//! releases the object, allocating nothing (`memory_get_usage()` is the
//! same while the call is pending, which PHPUnit's
//! `$this->assertSame(0, memory_get_usage() - $start)` relies on). Its
//! called scope, backtrace, visibility, and a call site seeing several
//! classes. Expected output from `php8.5 -n`.

use std::io::Write;
use std::process::{Command, Stdio};

const SCRIPT: &str = r#"<?php
abstract class A {
    final public static function same($a, $b): void { echo $a === $b ? "same\n" : "differs by $b\n"; }
    public static function who(): string { return static::class . ' ' . get_called_class() . ' ' . (isset($this) ? 'this' : 'no this'); }
    public static function trace(): string { $t = debug_backtrace()[0]; return $t['class'] . $t['type'] . $t['function']; }
    public static function thrower(): void { throw new Exception('t'); }
    private static function hidden(): string { return 'hidden'; }
    public function callHidden(): string { return $this->hidden(); }
}
class T extends A {
    public function run(): void { $start = memory_get_usage(); $this->same(0, memory_get_usage() - $start); }
    public function __destruct() { echo "~", static::class, "\n"; }
}
class U extends T {}
$t = new T;
for ($i = 0; $i < 3; $i++) { $t->run(); }
foreach ([new T, new U, new T, new U] as $o) { echo $o->who(), ' | ', $o->trace(), "\n"; }
echo (new U)->who(), "\n";
echo "after\n";
try { $t->thrower(); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
echo $t->callHidden(), "\n";
try { $t->hidden(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
$m = 'who'; echo $t->$m(), "\n";
echo "end\n";
"#;

const EXPECTED: &str = r#"same
same
same
T T no this | A::trace
U U no this | A::trace
T T no this | A::trace
U U no this | A::trace
~T
~U
~T
~U
U U no this
after
#0 Standard input code(20): A::thrower()
#1 {main}
hidden
Call to private method A::hidden() from global scope
T T no this
end
~U
~T
"#;

#[test]
fn static_methods_called_through_objects() {
    check(None);
}

/// The same with a template for every op from a function's first call on:
/// the one of `ZEND_INIT_METHOD_CALL` leaves a static method the site
/// remembers to the handler.
#[test]
fn static_methods_called_through_objects_from_templates() {
    check(Some("always"));
}

fn check(templates: Option<&str>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .envs(templates.map(|t| ("BUZZS_JIT_TEMPLATES", t)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("php runs");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(SCRIPT.as_bytes())
        .expect("write");
    let out = child.wait_with_output().expect("php ends");
    assert_eq!(String::from_utf8_lossy(&out.stdout), EXPECTED);
}
