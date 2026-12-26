<?php
namespace N { trait T { function t() { return 't'; } } }
namespace {
trait U { private function hid(int $n = 3): ?string { return 'hid'; } static function st() { return static::class; } }
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~{$this->n}\n"; } }
class P { function __construct(protected ?D $d = null, int|string $u = 1, self|null $s = null) {} function over(P $x, iterable $i, \Countable&\Traversable $c): static { return $this; }
    function mk() { return function ($z) { return $this; }; } function __call($n, $a) { return $n; } static function __callStatic($n, $a) { return $n; } }
class C extends P { use U, \N\T { hid as public shown; t as final tt; } function over(P $x, iterable $i, $c = null): static { return $this; } }
function show($v) { return $v === null ? 'null' : (is_object($v) ? get_class($v) . (isset($v->name) ? ":{$v->name}" : '') : json_encode($v)); }
$c = new C;
foreach ((new ReflectionClass('C'))->getMethods() as $m) {
    echo $m->class, '::', $m->name, ' ', implode(' ', Reflection::getModifierNames($m->getModifiers())), ' ', $m->getDeclaringClass()->name, ' ', $m->getShortName(), ' ', $m->getNumberOfParameters(), '/', $m->getNumberOfRequiredParameters(), ' ', show($m->getReturnType()), ' ', $m->getReturnType(), "\n";
    foreach ($m->getParameters() as $p) {
        $t = $p->getType();
        echo '  ', $p, ' ', $t === null ? 'none' : get_class($t) . " $t " . ($t->allowsNull() ? 'null' : 'not null') . ($t instanceof ReflectionNamedType ? ' ' . $t->getName() . ($t->isBuiltin() ? ' builtin' : '') : ' ' . implode(',', array_map(fn ($x) => get_class($x) . ':' . $x->getName(), $t->getTypes()))), ' ', $p->getDeclaringFunction()->name, ' ', $p->getDeclaringClass()->name, "\n";
    }
}
var_dump(array_keys((new ReflectionClass('C'))->getTraits()), (new ReflectionClass('C'))->getTraitNames(), (new ReflectionClass('P'))->getTraits());
foreach ((new ReflectionClass('C'))->getTraits() as $k => $t) { echo $k, ' ', get_class($t), ' ', $t->name, ' ', count($t->getMethods()), "\n"; }
$fns = ['bound' => $c->mk(), 'static' => static fn (int $q) => $q, 'fake' => $c->over(...), 'call' => $c->nothing(...), 'callstatic' => C::nothing2(...), 'name' => strlen(...),
    'st' => C::st(...), 'rebound' => Closure::bind(function () {}, null, 'D')];
foreach ($fns as $k => $f) {
    $r = new ReflectionFunction($f);
    echo $k, ': ', str_replace(__FILE__, 'F', $r->name), ' this=', show($r->getClosureThis()), ' scope=', show($r->getClosureScopeClass()), ' called=', show($r->getClosureCalledClass()), ' closure=', json_encode($r->isClosure()), ' params=', implode(',', array_map(fn ($p) => $p->name . ':' . $p->getType(), $r->getParameters())), ' attrs=', count($r->getAttributes()), "\n";
    if (str_starts_with($k, 'call')) { continue; }
    $i = new ReflectionMethod($f, '__invoke');
    echo '   ', $i->class, '::', $i->name, ' ', $i->getNumberOfParameters(), ' ', json_encode($i->isUserDefined()), ' ', count((new ReflectionObject($f))->getMethods()), "\n";
}
$r = new ReflectionFunction('strlen'); echo show($r->getClosureThis()), show($r->getClosureScopeClass()), show($r->getClosureCalledClass()), "\n";
// What a reflection object keeps alive, and lets go of.
(function () { $d = new D('captured'); $f = function () use ($d) {}; unset($d); $r = new ReflectionFunction($f); unset($f); echo "held\n"; $p = $r->getClosureScopeClass(); $r = null; echo "let go\n"; })();
$r = (new ReflectionFunction((new P(new D('this')))->mk())); echo show($r->getClosureThis()), "\n"; $p = $r->getParameters()[0]; unset($r); echo "param holds\n"; unset($p); echo "gone\n";
$m = (new ReflectionClass(new class { function z(int ...$v) {} }))->getMethods()[0]; $q = $m->getParameters()[0]; unset($m); echo $q->getDeclaringFunction()->name, ' ', $q->getType(), ' ', $q->isVariadic() ? 'variadic' : '', "\n";
try { (new ReflectionClass('ReflectionMethod'))->newInstanceWithoutConstructor()->getParameters(); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
try { new ReflectionFunction('no\such'); } catch (\ReflectionException $e) { echo $e->getMessage(), "\n"; }
}
