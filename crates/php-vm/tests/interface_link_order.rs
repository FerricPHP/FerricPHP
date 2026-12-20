// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The order class linking follows (`zend_do_link_class`,
//! `Zend/zend_inheritance.c`): which interfaces a class lists in which
//! order, and in which order the signature checks and interface hooks
//! report. Expected output: PHP 8.5.

use php_vm::{Vm, VmOptions};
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

/// Runs `source` as `t.php`.
fn run(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    String::from_utf8(output).expect("UTF-8 output")
}

/// `zend_do_link_class` checks the parent's methods first, then each
/// interface's (`do_interface_implementation`), each in the order of its
/// function table, and runs an interface's hook (Serializable's
/// deprecation) after its checks: not in the order the class declares its
/// methods.
#[test]
fn deprecations_follow_the_parent_then_each_interface() {
    let out = run(r#"<?php
class Coll implements ArrayAccess, Countable, IteratorAggregate {
    function count() { return 0; }
    function getIterator() { return new EmptyIterator; }
    function offsetGet($k) { return null; }
    function offsetSet($k, $v) {}
    function offsetExists($k) { return false; }
    function offsetUnset($k) {}
}
class Kid extends ReflectionClass implements Countable {
    function count() { return 0; }
    function getName() { return ""; }
}
class S1 implements Serializable, Countable {
    function serialize() { return ""; } function unserialize($d) {} function count() { return 0; }
}
class S2 implements Countable, Serializable {
    function serialize() { return ""; } function unserialize($d) {} function count() { return 0; }
}
echo "Done\n";
"#);
    assert_eq!(
        out,
        r#"
Deprecated: Return type of Coll::offsetExists($k) should either be compatible with ArrayAccess::offsetExists(mixed $offset): bool, or the #[\ReturnTypeWillChange] attribute should be used to temporarily suppress the notice in t.php on line 7

Deprecated: Return type of Coll::offsetGet($k) should either be compatible with ArrayAccess::offsetGet(mixed $offset): mixed, or the #[\ReturnTypeWillChange] attribute should be used to temporarily suppress the notice in t.php on line 5

Deprecated: Return type of Coll::offsetSet($k, $v) should either be compatible with ArrayAccess::offsetSet(mixed $offset, mixed $value): void, or the #[\ReturnTypeWillChange] attribute should be used to temporarily suppress the notice in t.php on line 6

Deprecated: Return type of Coll::offsetUnset($k) should either be compatible with ArrayAccess::offsetUnset(mixed $offset): void, or the #[\ReturnTypeWillChange] attribute should be used to temporarily suppress the notice in t.php on line 8

Deprecated: Return type of Coll::count() should either be compatible with Countable::count(): int, or the #[\ReturnTypeWillChange] attribute should be used to temporarily suppress the notice in t.php on line 3

Deprecated: Return type of Coll::getIterator() should either be compatible with IteratorAggregate::getIterator(): Traversable, or the #[\ReturnTypeWillChange] attribute should be used to temporarily suppress the notice in t.php on line 4

Deprecated: Return type of Kid::getName() should either be compatible with ReflectionClass::getName(): string, or the #[\ReturnTypeWillChange] attribute should be used to temporarily suppress the notice in t.php on line 12

Deprecated: Return type of Kid::count() should either be compatible with Countable::count(): int, or the #[\ReturnTypeWillChange] attribute should be used to temporarily suppress the notice in t.php on line 11

Deprecated: S1 implements the Serializable interface, which is deprecated. Implement __serialize() and __unserialize() instead (or in addition, if support for old PHP versions is necessary) in t.php on line 14

Deprecated: Return type of S1::count() should either be compatible with Countable::count(): int, or the #[\ReturnTypeWillChange] attribute should be used to temporarily suppress the notice in t.php on line 15

Deprecated: Return type of S2::count() should either be compatible with Countable::count(): int, or the #[\ReturnTypeWillChange] attribute should be used to temporarily suppress the notice in t.php on line 18

Deprecated: S2 implements the Serializable interface, which is deprecated. Implement __serialize() and __unserialize() instead (or in addition, if support for old PHP versions is necessary) in t.php on line 17
Done
"#
    );
}

/// The parent's checks run before the interfaces': of two incompatible
/// methods, the one overriding the parent's is reported, whichever the
/// class declares first.
#[test]
fn the_first_failing_check_in_link_order_is_reported() {
    let out = run(r#"<?php
interface I { function b(int $x); }
class P { function a(int $x) {} }
class C extends P implements I { function b(string $x) {} function a(string $x) {} }
"#);
    assert_eq!(
        out,
        r#"
Fatal error: Declaration of C::a(string $x) must be compatible with P::a(int $x) in t.php on line 4
Stack trace:
#0 {main}
"#
    );
}

/// Serializable's deprecation, recorded while its interface is
/// implemented, is emitted ahead of the fatal error of the next one.
#[test]
fn a_hooks_deprecation_comes_before_a_later_interfaces_fatal() {
    let out = run(r#"<?php
class X implements Serializable, Throwable {
    function serialize() { return ""; } function unserialize($d) {}
}
"#);
    assert_eq!(
        out,
        r#"
Deprecated: X implements the Serializable interface, which is deprecated. Implement __serialize() and __unserialize() instead (or in addition, if support for old PHP versions is necessary) in t.php on line 2

Fatal error: Class X cannot implement interface Throwable, extend Exception or Error instead in t.php on line 2
Stack trace:
#0 {main}
"#
    );
}

/// `ce->interfaces` as `zend_do_implement_interfaces` builds it: the
/// parent's, the named ones, then those they extend in reverse; with none
/// named, the parent's in reverse. Internal classes: Stringable for an own
/// `__toString()`, the parent's in reverse, then each implemented one and
/// those it extends in reverse.
#[test]
fn interfaces_are_listed_in_ce_interfaces_order() {
    let out = run(r#"<?php
interface A {} interface B {} interface Cc {} interface D extends A, B {}
interface Q {} interface J1 {} interface J2 {} interface N1 extends J1, J2 {}
class P implements A, B, Cc {}
class K extends P {}
class G extends K {}
class K2 extends P implements D {}
abstract class R implements D {}
class R2 extends R {}
class X extends P implements N1, Q {}
enum E: string implements Cc { case X = 'x'; }
trait T { function __toString(): string { return ''; } }
class S implements A { use T; }
interface I2 extends D, Cc {}
class MyEx extends ErrorException {}
foreach (['K', 'G', 'K2', 'R', 'R2', 'X', 'E', 'S', 'I2', 'Exception', 'ErrorException', 'MyEx',
          'Generator', 'WeakMap', 'ReflectionClass', 'ReflectionObject', 'PropertyHookType'] as $c) {
    echo $c, ': ', implode(',', class_implements($c)), ' | ',
        implode(',', (new ReflectionClass($c))->getInterfaceNames()), "\n";
}
"#);
    assert_eq!(
        out,
        r#"K: Cc,B,A | Cc,B,A
G: A,B,Cc | A,B,Cc
K2: A,B,Cc,D | A,B,Cc,D
R: D,B,A | D,B,A
R2: A,B,D | A,B,D
X: A,B,Cc,N1,Q,J2,J1 | A,B,Cc,N1,Q,J2,J1
E: Cc,UnitEnum,BackedEnum | Cc,UnitEnum,BackedEnum
S: A,Stringable | A,Stringable
I2: D,Cc,B,A | D,Cc,B,A
Exception: Stringable,Throwable | Stringable,Throwable
ErrorException: Throwable,Stringable | Throwable,Stringable
MyEx: Stringable,Throwable | Stringable,Throwable
Generator: Iterator,Traversable | Iterator,Traversable
WeakMap: ArrayAccess,Countable,IteratorAggregate,Traversable | ArrayAccess,Countable,IteratorAggregate,Traversable
ReflectionClass: Stringable,Reflector | Stringable,Reflector
ReflectionObject: Reflector,Stringable | Reflector,Stringable
PropertyHookType: BackedEnum,UnitEnum | BackedEnum,UnitEnum
"#
    );
}

/// An interface's constants table holds its own, then those it extends;
/// a class takes them per interface, after its own and its parent's.
#[test]
fn interface_constants_follow_each_interfaces_table() {
    let out = run(r#"<?php
class P { const A = 1; const Z = 9; }
class C extends P { const B = 2; const Z = 8; }
interface J { const JC = 1; }
interface N extends J { const NC = 2; }
interface M { const MC = 3; }
class D extends C implements N, M { const DC = 4; }
abstract class A implements N {}
class E extends A {}
foreach (['N', 'D', 'A', 'E'] as $k) {
    $names = [];
    foreach ((new ReflectionClass($k))->getConstants() as $n => $_) {
        $names[] = $n;
    }
    echo $k, ': ', implode(',', $names), "\n";
}
"#);
    assert_eq!(
        out,
        r#"N: NC,JC
D: DC,B,Z,A,NC,JC,MC
A: NC,JC
E: NC,JC
"#
    );
}

/// A child's constructor is checked against the parent constructor's
/// prototype only: the last interface in the parent's own order that
/// declares one (`do_inheritance_check_on_method` overwrites `prototype`
/// for each). The child lists the inherited interfaces the other way
/// round, which must not change it. With `implements A, B` the stricter
/// `A` goes unchecked (php-src's interface_constructor_prototype_002, an
/// XFAIL there); with `implements B, A` it is the one checked.
#[test]
fn a_constructor_is_checked_against_the_parents_last_interface_prototype() {
    let decl = "interface A { public function __construct(int|float $param); }\n\
                interface B { public function __construct(int $param); }\n";
    let out = run(&format!(
        "<?php\n{decl}class X implements A, B {{ public function __construct(int|float $param) {{}} }}\n\
         class Y extends X {{ public function __construct(int $param) {{}} }}\necho \"Y ok\\n\";\n"
    ));
    assert_eq!(out, "Y ok\n");
    let out = run(&format!(
        "<?php\n{decl}class X implements B, A {{ public function __construct(int|float $param) {{}} }}\n\
         class Y extends X {{ public function __construct(int $param) {{}} }}\necho \"Y ok\\n\";\n"
    ));
    assert!(
        out.starts_with(
            "\nFatal error: Declaration of Y::__construct(int $param) must be compatible with A::__construct(int|float $param) in t.php on line 5\n"
        ),
        "{out}"
    );
}
