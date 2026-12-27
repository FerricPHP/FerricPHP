<?php
trait T1 {} trait T2 {}
#[Attribute] class At { function __construct(public $x = 1) {} }
enum E: string { case A = 'a'; const K = 1; }
class X { use T1, T2; const C = 1; public int $p = 3; #[At(2)] function a(int $q, ?X $r = null): ?int {return 1;} static function b(){} }
class MyRM extends ReflectionMethod { public $extra = [1,2]; public $z; }
class Big extends ReflectionClass { public $a1,$a2,$a3,$a4,$a5,$a6,$a7,$a8,$a9,$a10,$a11,$a12,$a13,$a14,$a15,$a16; }
$rc = new ReflectionClass('X');
var_dump($rc->getMethods(), $rc->getTraits(), $rc->getProperties(), $rc->getReflectionConstants(), $rc->getConstructor());
$m = $rc->getMethod('a'); var_dump($m, $m->name, $m->class, $m->getParameters(), $m->getReturnType(), (string)$m->getReturnType(), $m->getAttributes(), $m->getAttributes()[0]->newInstance(), $m->getDeclaringClass(), $m->getParameters()[1]->getType());
var_dump(new MyRM('X', 'b'), new Big('X'), (new Big('X'))->getParentClass(), (new ReflectionObject(new X))->getMethods()[0]->getDeclaringClass());
var_dump(new ReflectionEnum('E'), (new ReflectionEnum('E'))->getCases(), (new ReflectionEnum('E'))->getBackingType(), (new ReflectionFunction('strlen'))->getParameters());
// Each of a loop's objects is one of its own; a handle is reused once free.
$ids = [];
foreach ($rc->getMethods() as $mm) { $ids[] = spl_object_id($mm); }
var_dump(count(array_unique($ids)), spl_object_id($rc->getMethod('a')) === spl_object_id($rc->getMethod('b')));
$keep = $rc->getMethods();
var_dump($keep[0] == $rc->getMethods()[0], $keep[0] === $rc->getMethods()[0], $keep[0]->name, $keep[1]->class);
$keep[0]->dyn = 5;
var_dump($keep[0], isset($keep[0]->dyn), (array) $keep[1]);
$w = WeakReference::create($t = $rc->getTraits()['T1']);
var_dump($w->get() === $t, $t->name); unset($t); var_dump($w->get());
// A subclass made without its constructor has no state; one with a
// constructor of its own gets it from the parent's.
class Lazy extends ReflectionClass { public $own = 'mine'; function __construct() {} }
$l = new Lazy;
var_dump($l);
try { var_dump($l->getName()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
$u = (new ReflectionClass('MyRM'))->newInstanceWithoutConstructor();
var_dump($u);
try { var_dump($u->getName()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
foreach ([$m, $rc, $m->getParameters()[0]] as $r) {
    try { $r->name = 'x'; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { serialize($r); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { clone $r; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
var_dump($rc->getProperty('p'), $rc->getReflectionConstant('C'), (new ReflectionEnum('E'))->getCase('A'), $rc->getProperty('p')->getType());
// The state of an object holding PHP values is the collector's to walk.
function cyc() {
    $o = new stdClass;
    $o->f = function () use ($o) { return 1; };
    $o->r = new ReflectionFunction($o->f);
    $o->p = (new ReflectionObject($o))->getProperties();
    $o->m = (new ReflectionClass('X'))->getMethods();
}
cyc(); cyc();
var_dump(gc_collect_cycles());
