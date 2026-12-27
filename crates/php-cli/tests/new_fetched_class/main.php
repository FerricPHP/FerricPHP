<?php
// `new static`, `new self` and `new parent` at sites that run more than
// once: the class each names in a static call, on an object, in a closure
// and in a trait's method; constructors that are missing, private or
// protected; classes that cannot be instantiated; no class scope.

const SEED = 'seed';
class Base {
    public $tag = 'base'; public $args = [];
    public function __construct(...$a) { $this->args = $a; }
    static function make(...$a) { return new static(...$a); }
    static function makeSelf() { return new self(1); }
    function again() { return new static('again'); }
    function viaClosure() { return (function () { return new static('closure'); })(); }
    static function staticClosure() { return (static function () { return [new static('sc'), new self('ss')]; })(); }
}
class Child extends Base {
    public $tag = 'child'; public $seeded = SEED . '!';
    static function makeParent() { return new parent('p'); }
    function parentFromObject() { return new parent('po'); }
}
class GrandChild extends Child { public $tag = 'grand'; }
function show($o) { echo get_class($o), ' ', $o->tag, ' ', json_encode($o->args), ' ', $o->seeded ?? '-', "\n"; }
for ($i = 0; $i < 3; $i++) {
    show(Base::make($i)); show(Child::make($i, 'x')); show(GrandChild::make());
    show(Child::makeSelf()); show(GrandChild::makeParent());
    show((new GrandChild)->again()); show((new Child)->parentFromObject());
    show((new GrandChild)->viaClosure()); show((new GrandChild)->make('on object'));
    foreach (GrandChild::staticClosure() as $o) { show($o); }
}

echo "-- no constructor\n";
class NoCtor { public $v = [1]; static function make() { return new static; } static function makeArgs() { return new static(1, 2); } }
class NoCtorChild extends NoCtor { public $w = 'w'; }
for ($i = 0; $i < 2; $i++) { echo json_encode([NoCtor::make(), NoCtorChild::make(), NoCtorChild::makeArgs()]), "\n"; }

echo "-- private and protected constructors\n";
class Single {
    private static $inst; public $n = 0;
    private function __construct() { $this->n = 1; echo "made ", static::class, "\n"; }
    static function get() { return self::$inst ??= new static; }
    static function fresh() { return new self; }
}
class SingleChild extends Single {
    static function mine() { return new static; }
    static function viaParent() { return new parent; }
}
for ($i = 0; $i < 2; $i++) {
    echo get_class(Single::get()), Single::fresh()->n, "\n";
    foreach (['mine', 'viaParent', 'fresh', 'get'] as $m) {
        try { echo get_class(SingleChild::$m()), "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
    }
}
class Prot { protected function __construct(public $x = 5) {} static function make() { return new static; } }
class ProtChild extends Prot { static function other() { return new Prot(7); } static function up() { return new parent(8); } }
for ($i = 0; $i < 2; $i++) { echo Prot::make()->x, ProtChild::make()->x, ProtChild::other()->x, ProtChild::up()->x, "\n"; }

echo "-- classes that cannot be instantiated\n";
abstract class Abs { static function make() { return new static; } static function makeSelf() { return new self; } }
class Concrete extends Abs { public $ok = true; }
enum E { case A; static function make() { return new static; } }
for ($i = 0; $i < 2; $i++) {
    foreach ([['Concrete', 'make'], ['Abs', 'make'], ['Concrete', 'makeSelf'], ['E', 'make']] as [$c, $m]) {
        try { echo json_encode($c::$m()), "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
    }
}

echo "-- closures and scope\n";
$fs = [
    'self' => function () { return new self('cs'); },
    'static' => function () { return new static('ct'); },
    'parent' => function () { return new parent('cp'); },
];
for ($i = 0; $i < 2; $i++) {
    foreach ($fs as $kw => $f) {
        try { show($f()); } catch (Error $e) { echo $kw, ': ', $e->getMessage(), "\n"; }
        foreach ([[null, Base::class], [null, Child::class], [new GrandChild, Child::class], [new GrandChild, Base::class]] as [$this_, $scope]) {
            try { show(Closure::bind($f, $this_, $scope)()); } catch (Error $e) { echo $kw, ': ', $e->getMessage(), "\n"; }
        }
    }
}

echo "-- a trait's methods\n";
trait Makes { static function make() { return new static; } function me() { return new self; } }
class UsesT { use Makes; public $u = 'u'; }
class UsesTChild extends UsesT { public $c = 'c'; }
for ($i = 0; $i < 2; $i++) { echo json_encode([UsesT::make(), UsesTChild::make(), (new UsesTChild)->me()]), "\n"; }

echo "-- internal parents\n";
class MyAO extends ArrayObject { static function make() { return new static([1, 2]); } }
class MyDT extends DateTime { static function make() { return new static('2020-02-03 04:05:06', new DateTimeZone('UTC')); } }
class MyEx extends Exception { static function make() { return new static('msg', 3); } function next() { return new self('n'); } }
for ($i = 0; $i < 2; $i++) {
    echo count(MyAO::make()), ' ', MyDT::make()->format('c'), ' ', MyEx::make()->getMessage(), MyEx::make()->getCode(), MyEx::make()->next()->getMessage(), "\n";
}
