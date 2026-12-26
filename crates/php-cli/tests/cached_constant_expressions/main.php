<?php
namespace App;

use Lib\Types as T;

class Box { public $prop = 42; public $list = [1]; public ?Box $inner = null; }
class Dims implements \ArrayAccess {
    public function offsetExists($o): bool { return true; }
    public function offsetGet($o): mixed { return "at $o"; }
    public function offsetSet($o, $v): void { }
    public function offsetUnset($o): void { }
}
enum Suit: string { case Hearts = 'h'; const NAME = self::Hearts->name . '/' . self::Hearts->value; }

function show(string $what, callable $f): void {
    try { echo $what, ': ', json_encode($f()), "\n"; } catch (\Error $e) { echo $what, ': ', $e::class, ': ', $e->getMessage(), ' :', $e->getLine(), "\n"; }
}

// The rules of a constant expression hold in a script that comes from the cache.
class Consts {
    const FINE = [...[1, 2], ...['k' => Suit::Hearts->value]];
    const DIM = ['a' => ['b' => 3]]['a']['b'];
    const PICKED = [self::FINE['k'], Suit::NAME][1];
}
function prop($x = (new Box)->prop) { return $x; }
function nullsafe($x = (new Box)?->inner?->prop) { return $x; }
function named($x = (new Box)->{'pr' . 'op'}) { return $x; }
function dim($x = (new Dims)['k']) { return $x; }
function coalesced($x = (new Dims)['k'] ?? 1) { return $x; }
function unpacked($x = [...new \ArrayObject([1])]) { return $x; }
function nested($x = [1, [(new Box)->list]]) { return $x; }
function statics() { static $x = (new Box)->prop; return $x; }
// The same ops outside of one are ordinary reads.
function ordinary() { return [(new Box)->prop, (new Dims)['k'], [...new \ArrayObject([1])]]; }

show('constants', fn () => [Consts::FINE, Consts::DIM, Consts::PICKED]);
foreach (['prop', 'nullsafe', 'named', 'dim', 'coalesced', 'unpacked', 'nested', 'ordinary'] as $f) {
    show($f, "App\\$f");
}
show('static', fn () => statics());

// An attribute's arguments are printed as they were written.
#[\Attribute(\Attribute::TARGET_ALL)]
class Foo { public function __construct(public $a = null, public $b = null) { } }

#[Foo(new MissingClass(1, 'a'), T::C)]
class Uses {
    #[Foo(new T)] public $p;
    #[Foo(b: new \Lib\Limit(5))] const K = 1;
    #[Foo(1 + 2, 'text')] public function m(#[Foo(new T(2))] $x) { }
    #[Foo((new Box)->prop)] public function n() { }
    #[Foo(Suit::Hearts, [Suit::NAME])] public function o() { }
}
$c = new \ReflectionClass(Uses::class);
foreach ([$c, $c->getProperty('p'), $c->getReflectionConstant('K'), $c->getMethod('m'), $c->getMethod('m')->getParameters()[0], $c->getMethod('n'), $c->getMethod('o')] as $r) {
    $a = $r->getAttributes()[0];
    echo $r->getName(), ': ', str_replace("\n", ' | ', trim((string) $a)), "\n";
}
show('evaluated', fn () => $c->getMethod('n')->getAttributes()[0]->getArguments());
show('evaluated', fn () => $c->getMethod('o')->getAttributes()[0]->newInstance()->b);
