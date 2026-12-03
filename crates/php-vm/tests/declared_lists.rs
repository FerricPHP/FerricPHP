// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `get_declared_classes()`, `get_declared_interfaces()` and
//! `get_declared_traits()`: the lists kept between calls while nothing is
//! declared.

use super::common;

use php_vm::VmOptions;
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

#[derive(Clone, Default)]
struct Sink(Rc<RefCell<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn run_std(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    let output = String::from_utf8(output).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    output
}

/// The lists are the same between two calls with nothing declared in
/// between, a copy changed by the script stays apart, and an interface,
/// a trait, an enum, a class, `class_alias()`, an anonymous class, an
/// `eval()`, an autoloaded class and a failed declaration in between show
/// in the next lists as they do in php-src (the anonymous class, whose
/// `new class` runs after the alias, listed before it: php-src put it in
/// the class table when the file was compiled). Expected output: PHP
/// 8.5's.
#[test]
fn declared_lists_follow_declarations() {
    assert_eq!(
        run_std(
            r#"<?php
// get_declared_*() reused while nothing is declared, fresh after each declaration
function tail_of(array $a, int $n) { return implode(",", array_slice($a, -$n)); }
$c0 = get_declared_classes(); $i0 = get_declared_interfaces(); $t0 = get_declared_traits();
echo get_declared_classes() === $c0 ? "same" : "differs", " ", get_declared_interfaces() === $i0 ? "same" : "differs", "\n";
$c0[] = "Mine"; echo count(get_declared_classes()) + 1 === count($c0) ? "copy kept apart" : "shared", "\n";
interface IFace {}
trait Tr {}
enum Suit: string { case H = 'h'; }
class Base implements IFace { use Tr; }
class_alias('Base', 'AliasOfBase');
$anon = new class extends Base {};
eval('class Later {} interface ILater {} trait TLater {}');
$c1 = get_declared_classes(); $i1 = get_declared_interfaces(); $t1 = get_declared_traits();
echo count($c1) - count($c0) + 1, " ", count($i1) - count($i0), " ", count($t1) - count($t0), "\n";
echo implode(",", preg_replace('/@anonymous.*/s', '@anonymous', array_slice($c1, -5))), "\n";
echo tail_of($i1, 2), " | ", tail_of($t1, 2), "\n";
echo in_array('aliasofbase', $c1) ? "alias listed" : "alias missing", "\n";
echo get_declared_classes() === $c1 ? "same" : "differs", "\n";
class_alias('IFace', 'IAlias'); echo tail_of(get_declared_interfaces(), 1), " ", tail_of(get_declared_classes(), 1) === tail_of($c1, 1) ? "classes unchanged" : "classes changed", "\n";
spl_autoload_register(function ($n) { echo "autoload $n\n"; if ($n === 'Auto') eval('class Auto {}'); });
class_exists('Auto'); echo tail_of(get_declared_classes(), 1), "\n";
try { eval('class Broken extends Missing {}'); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo tail_of(get_declared_classes(), 1), " ", in_array('Broken', get_declared_classes()) ? "broken listed" : "broken absent", "\n";
"#
        ),
        r#"same same
copy kept apart
5 1 1
Suit,Base,Base@anonymous,aliasofbase,Later
IFace,ILater | Tr,TLater
alias listed
same
ialias classes unchanged
autoload Auto
Auto
autoload Missing
Error: Class "Missing" not found
Auto broken absent
"#
    );
}

/// Anonymous classes are in the class table from the time their file is
/// compiled (`zend_compile_class_decl()`): one with no parent, interface
/// or trait is linked then, so it is listed, and `class_exists()` finds
/// it, before (or without) its `new class`; one with a parent or an
/// interface is listed, at its file's place, once its first `new class`
/// links it. In a file and in `eval()`d code. Expected output: PHP 8.5's.
#[test]
fn anonymous_classes_are_declared_when_their_file_is_compiled() {
    assert_eq!(
        run_std(
            r#"<?php
// anonymous classes are in the class table from the time their file is compiled
class Base {}
interface I {}
spl_autoload_register(function ($n) { echo "autoload ", strtok($n, "\0"), "\n"; });
function names() { return array_map(fn($n) => strtok($n, "\0"), array_slice(get_declared_classes(), array_search('Base', get_declared_classes()))); }
echo implode(",", names()), "\n";
$simple = "class@anonymous\0" . __FILE__ . ":13\$1";
$child = "Base@anonymous\0" . __FILE__ . ":14\$2";
var_dump(class_exists($simple), class_exists($simple, false), class_exists($child), class_exists($child, false));
class_alias('Base', 'AB');
if (false) { $never = new class {}; }
function simple() { return new class { public $p = 1; }; }
function child() { return new class extends Base {}; }
function iface() { return new class implements I {}; }
echo implode(",", names()), "\n";
$c = child(); echo implode(",", names()), "\n";
var_dump(class_exists($child, false), $c instanceof Base, get_class($c) === $child);
$s = simple(); var_dump(get_class($s) === $simple, $s->p);
$i = iface(); $i2 = iface(); var_dump(get_class($i) === get_class($i2));
echo implode(",", names()), "\n";
$r = new ReflectionClass($simple); var_dump($r->isAnonymous(), $r->getStartLine());
eval('class Late {} $e = new class extends Late {}; $f = new class {};');
echo implode(",", names()), "\n";
"#
        ),
        r"Base,class@anonymous,class@anonymous
bool(true)
bool(true)
bool(false)
bool(false)
Base,class@anonymous,class@anonymous,ab
Base,class@anonymous,class@anonymous,Base@anonymous,ab
bool(true)
bool(true)
bool(true)
bool(true)
int(1)
bool(true)
Base,class@anonymous,class@anonymous,Base@anonymous,I@anonymous,ab
bool(true)
int(13)
Base,class@anonymous,class@anonymous,Base@anonymous,I@anonymous,ab,Late,Late@anonymous,class@anonymous
"
    );
}
