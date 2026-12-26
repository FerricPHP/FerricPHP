<?php
// What a reflection object holds (the object of a ReflectionObject, a
// reflected closure, a generator, a fiber) is seen by the collector, as
// reflection_get_gc() reports it: a cycle through it is collected, and
// what it held becomes a possible root when it is freed.
#[AllowDynamicProperties]
class Node {
    public $r;
    function __construct(public string $name) {}
    function __destruct() { echo "~{$this->name}\n"; }
}
function cyc(string $n): void { $o = new Node($n); $o->r = new ReflectionObject($o); }
gc_collect_cycles();

echo "-- ReflectionObject\n";
cyc('a'); cyc('b');
var_dump(gc_collect_cycles());

echo "-- with a method's reflection and a bound closure beside it\n";
$o = new Node('c');
$o->r = new ReflectionObject($o);
$o->r2 = new ReflectionMethod($o, '__construct');
$o->cl = (new ReflectionMethod($o, '__construct'))->getClosure($o);
unset($o);
var_dump(gc_collect_cycles());

echo "-- a reflected closure that uses the object\n";
$o = new Node('d');
$o->r = new ReflectionFunction(function (int $x) use ($o) {});
unset($o);
var_dump(gc_collect_cycles());

echo "-- a parameter of such a closure\n";
$o = new Node('e');
$o->r = (new ReflectionFunction(function (int $x) use ($o) {}))->getParameters()[0];
unset($o);
var_dump(gc_collect_cycles());

echo "-- a generator that holds the object\n";
$o = new Node('g');
$gen = (function () use ($o) { yield 1; yield 2; })();
$gen->current();
$o->r = new ReflectionGenerator($gen);
unset($o, $gen);
var_dump(gc_collect_cycles());

echo "-- a fiber whose function uses the object\n";
$o = new Node('h');
$o->r = new ReflectionFiber(new Fiber(function () use ($o) {}));
unset($o);
var_dump(gc_collect_cycles());

echo "-- weak references to a collected reflection object\n";
$o = new Node('i');
$o->r = new ReflectionObject($o);
$wr = WeakReference::create($o->r);
$wm = new WeakMap; $wm[$o->r] = 'v';
var_dump(count($wm), $wr->get() === $o->r);
unset($o);
var_dump(gc_collect_cycles(), count($wm), $wr->get());

echo "-- a reflection object held from outside keeps the cycle\n";
$o = new Node('j');
$o->r = new ReflectionObject($o);
$keep = $o->r;
unset($o);
var_dump(gc_collect_cycles(), $keep->getName());
unset($keep);
var_dump(gc_collect_cycles());

echo "-- a subclass with properties of its own\n";
class MyRO extends ReflectionObject { public $back; public $more = [1, 2]; }
$o = new Node('k');
$r = new MyRO($o); $r->back = $r; $o->r = $r;
unset($o, $r);
var_dump(gc_collect_cycles());

echo "-- what a freed reflection object held is a possible root\n";
$o = new Node('l'); $o->self = $o;
gc_collect_cycles();
$before = gc_status()['roots'];
$r = new ReflectionObject($o);
unset($r);
var_dump(gc_status()['roots'] - $before);
$r = new ReflectionClass($o);
unset($r);
var_dump(gc_status()['roots'] - $before);
$cl = function () use ($o) {};
gc_collect_cycles();
$before = gc_status()['roots'];
$r = new ReflectionFunction($cl);
unset($r);
var_dump(gc_status()['roots'] - $before);
unset($o, $cl);
var_dump(gc_collect_cycles());
echo "end\n";
