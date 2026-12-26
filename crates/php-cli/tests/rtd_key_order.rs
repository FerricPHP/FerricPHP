// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `CG(rtd_key_counter)` and early binding, as `zend_compile_class_decl()`
//! does them. An anonymous class takes the next number for its name
//! (`class@anonymous<NUL>file:line$N`) as its declaration starts. A named
//! class takes one for its runtime definition key as its declaration ends,
//! unless it is bound as it compiles: a top-level class without
//! interfaces or traits whose parent is declared by then. Both follow the
//! order the compiler meets them in, which is not always the source's.
//! Without opcache a class is bound in one pass in the file's order; a
//! file opcache compiles binds, before it runs, the classes whose parent
//! is declared by then, in one more pass in the file's order
//! (`zend_accel_do_delayed_early_binding`). Expected: php8.5's output, with
//! `-n` and with `opcache.enable_cli=1`.

use std::path::PathBuf;
use std::process::Command;

/// A script file in a directory of its own, removed when dropped.
struct Script {
    dir: PathBuf,
    path: PathBuf,
}

impl Script {
    fn new(name: &str, src: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rtd-key-order-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("make the directory");
        let path = dir.join(format!("{name}.php"));
        std::fs::write(&path, src).expect("write the script");
        Script { dir, path }
    }

    /// The output, with the script's directory as `DIR`.
    fn run(&self, opcache: bool) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args([
                "-n",
                "-d",
                if opcache {
                    "opcache.enable_cli=1"
                } else {
                    "opcache.enable_cli=0"
                },
                "-d",
                "opcache.file_update_protection=0",
            ])
            .arg(&self.path)
            .output()
            .expect("run the CLI");
        String::from_utf8_lossy(&out.stdout).replace(&*self.dir.to_string_lossy(), "DIR")
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.dir) {
            eprintln!("removing {}: {e}", self.dir.display());
        }
    }
}

fn both(name: &str, src: &str, expected: &str) {
    let script = Script::new(name, src);
    assert_eq!(script.run(false), expected, "without opcache");
    assert_eq!(script.run(true), expected, "with opcache");
}

/// The keys of a conditional class, of one with interfaces, and of one
/// whose parent comes later; an anonymous class before the arguments of
/// its `new`, and before the anonymous classes in its body; `eval()`'s.
#[test]
fn anonymous_classes_are_numbered_in_compile_order() {
    both(
        "a1",
        r#"<?php
function n($o) { $c = get_class($o); return substr($c, strrpos($c, '$')); }
if (1) { class X {} }
class Y implements Countable { function count(): int { return 0; } }
echo n(new class {}), "\n";
echo n(new class(new class {}) { function __construct($a) {} }), "\n";
function f() { return new class { function g() { return new class {}; } }; }
$o = f(); echo n($o), " ", n($o->g()), "\n";
class Z extends Later {}
class Later {}
echo n(new class extends Y {}), "\n";
$s = 'new class {};'; echo n(eval("return $s")), " ", n(eval("return $s")), "\n";
"#,
        "$2\n$3\n$5 $6\n$8\n$9 $a\n",
    );
}

/// `while` and `do` compile their body before the condition, `for` its
/// body and steps before the conditions, `switch` and `match` every
/// condition before the bodies, a list assignment the value before the
/// list. (Each line shows the numbers in the order they ran.)
#[test]
fn loops_switch_and_match_number_in_compile_order() {
    both(
        "order",
        r#"<?php
function n($o) { $c = get_class($o); return substr($c, strrpos($c, '$') + 1); }
$i = 0; $w = [];
while ($i++ < 1 && ($w[] = n(new class {}))) { $w[] = n(new class {}); }
echo "while ", implode(' ', $w), "\n";
$w = [];
for ($w[] = n(new class {}), $j = 0; $j < 1 && ($w[] = n(new class {})); $j++, $w[] = n(new class {})) { $w[] = n(new class {}); }
echo "for ", implode(' ', $w), "\n";
$w = [];
switch (1) { case ($w[] = n(new class {})) ? 1 : 1: $w[] = n(new class {}); break; case ($w[] = n(new class {})) ? 2 : 2: $w[] = n(new class {}); }
echo "switch ", implode(' ', $w), "\n";
$w = [];
$r = match (true) { ($w[] = n(new class {})) === null => 0, default => ($w[] = n(new class {})) };
echo "match ", implode(' ', $w), "\n";
$w = [];
do { $w[] = n(new class {}); } while (($w[] = n(new class {})) && false);
echo "do ", implode(' ', $w), "\n";
[$a, $b] = [n(new class {}), n(new class {})];
echo "list $a $b\n";
if (true) { class K {} }
echo "after ", n(new class {}), "\n";
"#,
        "while 1 0\nfor 2 5 3 4\nswitch 6 8\nmatch a b\ndo c d\nlist e f\nafter 11\n",
    );
}

/// Keys of an interface with parents, a class using a trait, an enum, a
/// class with `__toString()` (`Stringable`) and a class whose parent is
/// not declared; none for a trait's `__toString()`, a class whose parent
/// is bound, or a `set` hook whose type is the property's.
#[test]
fn named_classes_take_keys_unless_bound_early() {
    both(
        "named",
        r#"<?php
spl_autoload_register(function ($c) { eval("class $c {}"); });
function n($o) { $c = get_class($o); return substr($c, strrpos($c, '$') + 1); }
interface I {}
interface J extends I {}
trait T {}
class U { use T; }
enum E {}
class S { function __toString(): string { return ''; } }
trait TS { function __toString(): string { return ''; } }
class P {}
class Q extends P {}
class R extends Undeclared {}
class H { public int $x { set(int $v) { $this->x = $v; } } }
class HU { public Later $x { set(Later $v) { $this->x = $v; } } }
class Later {}
class D extends Later { function f(Missing $m) {} }
echo n(new class {}), "\n";
"#,
        "5\n",
    );
}

/// A `set` hook's parameter type checked against its property's type
/// (`zend_verify_property_hook_variance`) binds the class early when the
/// two name the same class, declared or not, and waits when the property
/// names an undeclared class the parameter does not, even for `object`, or
/// when the parameter names an undeclared one. The one that waits fails
/// when its statement runs.
#[test]
fn a_hooks_variance_waits_only_on_classes_it_has_to_load() {
    both(
        "hook",
        r#"<?php
var_dump(class_exists('HU', false), class_exists('HV', false), class_exists('HO', false), class_exists('HL', false));
class HU { public Later $x { set(Later $v) { $this->x = $v; } } }
class HV { public Later $x { set(Other $v) { } } }
class HO { public Later $x { set(object $v) { } } }
class HL { public Stringable $x { set(Later $v) { } } }
class Later {}
var_dump(class_exists('HV', false));
"#,
        "bool(true)\nbool(false)\nbool(false)\nbool(false)\n\nFatal error: Type of parameter $v of hook HV::$x::set must be compatible with property type in DIR/hook.php on line 4\nStack trace:\n#0 {main}\n",
    );
}

/// A class whose parent comes later in the file is not bound before the
/// file runs without opcache; opcache's delayed binding binds it.
#[test]
fn a_parent_declared_later_binds_only_under_opcache() {
    let script = Script::new(
        "later",
        r#"<?php
var_dump(class_exists('Z', false), class_exists('Later', false));
class Z extends Later {}
class Later {}
var_dump(class_exists('Z', false));
"#,
    );
    assert_eq!(
        script.run(false),
        "bool(false)\nbool(true)\nbool(true)\n",
        "without opcache"
    );
    assert_eq!(
        script.run(true),
        "bool(true)\nbool(true)\nbool(true)\n",
        "with opcache"
    );
}

/// A chain declared child first: without opcache only the root is bound
/// before the file runs, and the first statement fails on its parent;
/// opcache's one delayed pass binds the middle class, not the child.
#[test]
fn a_chain_declared_child_first_binds_in_one_pass() {
    let script = Script::new(
        "chain",
        r#"<?php
echo json_encode([class_exists('C', false), class_exists('B', false), class_exists('A', false)]), "\n";
class C extends B {}
class B extends A {}
class A {}
echo json_encode([class_exists('C', false), class_exists('B', false)]), "\n";
"#,
    );
    assert_eq!(
        script.run(false),
        "[false,false,true]\n\nFatal error: Uncaught Error: Class \"B\" not found in DIR/chain.php:3\nStack trace:\n#0 {main}\n  thrown in DIR/chain.php on line 3\n",
        "without opcache"
    );
    assert_eq!(
        script.run(true),
        "[false,true,true]\n[true,true]\n",
        "with opcache"
    );
}

/// A class whose `set` hook's variance waits on classes declared after it
/// is declared when its statement runs, so a constant of it is not
/// substituted in the declarations compiled after it: before the
/// statement runs, `K::D` and `g()` fail on the class, as in C.
#[test]
fn a_hooks_waiting_variance_keeps_the_class_constants_unsubstituted() {
    both(
        "hv",
        r#"<?php
// HV's set hook takes Later where the property is Other: neither class is
// declared yet when HV compiles, so C cannot check the variance then and
// declares HV only when its statement runs.
function show(string $what, callable $f) {
    try { echo $what, ': ', $f(), "\n"; } catch (Error $e) { echo $what, ': ', get_class($e), ': ', $e->getMessage(), "\n"; }
}
show('g() first', fn() => g());
show('K::D first', fn() => K::D);
show('defined', fn() => var_export(class_exists('HV', false), true));
class HV {
    const C = 42;
    public Other $x { set(Later $v) { $this->x = $v; } }
}
class Later {}
class Other extends Later {}
class K { const D = HV::C + 1; }
function g() { return HV::C; }
show('g() after', fn() => g());
show('K::D after', fn() => K::D);
show('defined', fn() => var_export(class_exists('HV', false), true));
"#,
        "g() first: g() first: Error: Class \"HV\" not found\n\
         K::D first: K::D first: Error: Class \"HV\" not found\n\
         defined: false\n\
         g() after: 42\n\
         K::D after: 43\n\
         defined: true\n",
    );
}
