// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Lazy ghosts and the properties table (`Zend/zend_lazy_objects.c`,
//! `zend_lazy_object_init`): when the table exists before initialization,
//! the initializer's first dynamic-property write separates it from the
//! snapshot (`zend_array_dup`), freezing the declared properties' values
//! in the table the object keeps (`lazy_objects/jit_assign_obj_op_dynamic`).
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

/// Runs `source` as `t.php` and returns its output.
fn run(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    let _ = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    String::from_utf8(output).expect("UTF-8 output")
}

const CLASS: &str = r#"<?php
#[AllowDynamicProperties]
class C {
    public int $b = 1;
    public function __construct() {
        $this->a = 1;
        $this->b = 3;
    }
}
$r = new ReflectionClass(C::class);
// `json_encode()` of a property array, with the builtins of the bare VM.
function j(array $props): string {
    $out = [];
    foreach ($props as $k => $v) { $out[] = "\"$k\":$v"; }
    return '{' . implode(',', $out) . '}';
}
"#;

/// `var_dump()` of the ghost builds the table; listings after the
/// initialization show `b` as it was when `$this->a = 1` separated it,
/// reads see the slot (`var_export()` lists the object like
/// `json_encode()` does: through its properties table).
#[test]
fn table_built_before_init_keeps_frozen_declared_values() {
    let src = format!(
        "{CLASS}{}",
        r#"
$o = $r->newLazyGhost(function ($o) { $o->__construct(); });
ob_start(); var_dump($o); ob_end_clean();
$o->a += 1;
var_dump($o->b);
echo j(get_object_vars($o)), "\n";
echo j((array) $o), "\n";
echo var_export($o, true), "\n";
$c = clone $o;
$c->b = 7;
echo j(get_object_vars($c)), " ", $c->b, "\n";
"#
    );
    assert_eq!(
        run(&src),
        "int(3)\n{\"b\":1,\"a\":2}\n{\"b\":1,\"a\":2}\n\\C::__set_state(array(\n   'b' => 1,\n   'a' => 2,\n))\n{\"b\":1,\"a\":2} 7\n"
    );
}

/// Without a table before the initialization nothing is frozen.
#[test]
fn no_table_before_init_lists_live_values() {
    let src = format!(
        "{CLASS}{}",
        r#"
$o = $r->newLazyGhost(function ($o) { $o->__construct(); });
$o->a += 1;
echo j(get_object_vars($o)), "\n";
echo j((array) $o), "\n";
"#
    );
    assert_eq!(run(&src), "{\"b\":3,\"a\":2}\n{\"b\":3,\"a\":2}\n");
}

/// A failed initialization restores the snapshot table: later slot
/// changes show again.
#[test]
fn failed_init_drops_frozen_values() {
    let src = format!(
        "{CLASS}{}",
        r#"
$o = $r->newLazyGhost(function ($o) {
    $o->a = 1;
    $o->b = 3;
    throw new Exception('initializer exception');
});
ob_start(); var_dump($o); ob_end_clean();
try {
    $r->initializeLazyObject($o);
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}
(new ReflectionProperty(C::class, 'b'))->setRawValueWithoutLazyInitialization($o, 5);
echo j((array) $o), "\n";
"#
    );
    assert_eq!(run(&src), "initializer exception\n{\"b\":5}\n");
}

/// The frozen copy holds its values until the object is freed.
#[test]
fn frozen_values_are_released_with_the_object() {
    let src = r#"<?php
class D { public function __destruct() { echo "D gone\n"; } }
#[AllowDynamicProperties]
class E {
    public $d;
    public function __construct() {
        $this->x = 1;
        $this->d = null;
    }
}
$r = new ReflectionClass(E::class);
$o = $r->newLazyGhost(function ($o) {
    $o->d = new D();
    $o->__construct();
});
ob_start(); var_dump($o); ob_end_clean();
$r->initializeLazyObject($o);
echo "init\n";
unset($o);
echo "end\n";
"#;
    assert_eq!(run(src), "init\nD gone\nend\n");
}

/// `clone $this` in a method a ghost's initializer calls on the ghost is
/// a plain clone: the object is not lazy while it is initialized
/// (`zend_lazy_object_init()` clears the flags before the call). Started
/// again for the clone, the initializer never ended (a container that
/// builds a lazy service through its "wither" methods). Expected output
/// from php8.5.
#[test]
fn cloning_a_ghost_inside_its_initializer_is_a_plain_clone() {
    assert_eq!(
        run(r"<?php
class Wither { public $foo; public $bar = 'b';
  function withFoo2($foo): static { $new = clone $this; $new->foo = $foo; return $new; } }
$r = new ReflectionClass(Wither::class);
$n = 0;
$ghost = $r->newLazyGhost(function ($o) use (&$n, $r) {
    if (++$n > 3) throw new Exception('recursion');
    $c = $o->withFoo2(1);
    var_dump($c->foo, $c->bar, $r->isUninitializedLazyObject($c), $r->isUninitializedLazyObject($o));
    $o->foo = 2;
});
var_dump($ghost->foo, $n);
var_dump($ghost);
"),
        "int(1)\nstring(1) \"b\"\nbool(false)\nbool(false)\nint(2)\nint(1)\n\
         object(Wither)#3 (2) {\n  [\"foo\"]=>\n  int(2)\n  [\"bar\"]=>\n  string(1) \"b\"\n}\n"
    );
}

/// A lazy proxy's factory is released once it has run
/// (`zend_lazy_object_init_proxy()`): what it alone held is destructed
/// then, before the property read that started the initialization
/// completes, and the closure's handle number is free for the next object
/// (here the clone of the proxy). Expected output from php8.5.
#[test]
fn a_proxy_releases_its_factory_once_initialized() {
    assert_eq!(
        run(r"<?php
class Foo {}
class Wither { public $foo;
  function withFoo1(Foo $foo): static { return $this->withFoo2($foo); }
  function withFoo2(Foo $foo): static { $new = clone $this; $new->foo = $foo; return $new; } }
class Held { function __destruct() { echo 'released', PHP_EOL; } }
$r = new ReflectionClass(Wither::class);
$held = new Held;
$proxy = $r->newLazyProxy(function () use ($held) { $s = new Wither; return $s->withFoo1(new Foo); });
unset($held);
echo 'before', PHP_EOL;
var_dump($proxy->foo instanceof Foo);
echo 'after', PHP_EOL;
"),
        "before\nreleased\nbool(true)\nafter\n"
    );
}

/// The clone of an initialized proxy is a new proxy made before the clone
/// of its real instance (`zend_lazy_object_clone()`): it takes the handle
/// number the released factory gave back, the instance's clone the next
/// free one. Expected output from php8.5.
#[test]
fn a_cloned_proxy_is_made_before_the_clone_of_its_instance() {
    assert_eq!(
        run(r"<?php
class Foo {}
class Wither { public $foo;
  function withFoo1(Foo $foo): static { return $this->withFoo2($foo); }
  function withFoo2(Foo $foo): static { $new = clone $this; $new->foo = $foo; return $new; } }
$r = new ReflectionClass(Wither::class);
$proxy = $r->newLazyProxy(function () { $s = new Wither; return $s->withFoo1(new Foo); });
var_dump($proxy->foo instanceof Foo);
var_dump($proxy->withFoo1($proxy->foo));
"),
        "bool(true)\nlazy proxy object(Wither)#2 (1) {\n  [\"instance\"]=>\n  object(Wither)#4 (1) {\n    [\"foo\"]=>\n    object(Foo)#5 (0) {\n    }\n  }\n}\n"
    );
}

/// A hook that reads or writes past the parent's hooks
/// (`parent::$prop::get()`, `zend_std_read_property` of the slot) and
/// `getRawValue()` initialize a lazy object, or go to a proxy's instance;
/// but not when the property was set without it. (Expected:
/// `/usr/bin/php8.5 -n`.)
#[test]
fn hooks_of_a_lazy_object_reach_the_initialized_property() {
    let source = r#"<?php
class Box { public $any = 'first'; public $typed { get => $this->typed ?? 'none'; set => $value; } public int $n = 3 { set => $value + 1; } private $p = 'priv'; function p() { return $this->p; } }
class Got extends Box {
    public $any { get => 'child ' . parent::$any::get(); set { parent::$any::set($value . '!'); } }
    public int $n { get => parent::$n::get() * 2; set { parent::$n::set($value); } }
}
$r = new ReflectionClass('Got');
function said($f) { try { return var_export($f(), true); } catch (Error $e) { return get_class($e) . ': ' . $e->getMessage(); } }
foreach (['newLazyGhost', 'newLazyProxy'] as $m) {
    $mk = fn () => $r->$m($m === 'newLazyGhost' ? function ($o) { echo "[init]"; } : function ($o) { echo "[proxy]"; return new Got; });
    $o = $mk(); echo "$m read: ", said(fn () => $o->any), ' ', said(fn () => $o->any), "\n";
    $o = $mk(); echo "$m write: ", said(fn () => $o->any = 'w'), ' ', said(fn () => $o->any), "\n";
    $o = $mk(); echo "$m n: ", said(fn () => $o->n), ' ', said(fn () => $o->n = 5), ' ', said(fn () => $o->n), "\n";
    $o = $mk(); echo "$m n write: ", said(fn () => $o->n = 5), ' ', said(fn () => $o->n), "\n";
    $o = $mk(); echo "$m isset: ", said(fn () => isset($o->any)), ' ', said(fn () => $o->any ?? 'null'), "\n";
    $o = $mk(); echo "$m reflect: ", said(fn () => (new ReflectionProperty('Got', 'any'))->getValue($o)), ' ', said(fn () => (new ReflectionProperty('Box', 'n'))->getRawValue($o)), "\n";
    $o = $mk(); echo "$m raw value: ", said(fn () => (new ReflectionProperty('Got', 'any'))->getRawValue($o)), ' ', said(fn () => $r->isUninitializedLazyObject($o)), "\n";
    $o = $mk(); (new ReflectionProperty('Got', 'any'))->setRawValueWithoutLazyInitialization($o, 'raw'); echo "$m raw: ", said(fn () => $o->any), ' ', said(fn () => $r->isUninitializedLazyObject($o)), ' ', said(fn () => $o->n), "\n";
}
$bad = $r->newLazyGhost(function ($o) { throw new Error('no init'); }); echo said(fn () => $bad->any), ' ', said(fn () => $bad->any = 1), ' ', var_export($r->isUninitializedLazyObject($bad), true), "\n";
"#;
    let expected = r"newLazyGhost read: [init]'child ' 'child '
newLazyGhost write: [init]'w' 'child w!'
newLazyGhost n: [init]Error: Typed property Got::$n must not be accessed before initialization 5 12
newLazyGhost n write: [init]5 12
newLazyGhost isset: [init]true 'child '
newLazyGhost reflect: [init]'child ' Error: Typed property Got::$n must not be accessed before initialization
newLazyGhost raw value: [init]NULL false
newLazyGhost raw: 'child raw' true [init]Error: Typed property Got::$n must not be accessed before initialization
newLazyProxy read: [proxy]'child ' 'child '
newLazyProxy write: [proxy]'w' 'child w!'
newLazyProxy n: [proxy]Error: Typed property Got::$n must not be accessed before initialization 5 12
newLazyProxy n write: [proxy]5 12
newLazyProxy isset: [proxy]true 'child '
newLazyProxy reflect: [proxy]'child ' Error: Typed property Got::$n must not be accessed before initialization
newLazyProxy raw value: [proxy]NULL false
newLazyProxy raw: 'child raw' true [proxy]Error: Typed property Got::$n must not be accessed before initialization
Error: no init Error: no init true
";
    assert_eq!(run(source), expected);
}
