<?php
// A closure from its declaration to its release, and what goes with it.
// (Where a handle or an identity is looked at the closure binds a variable:
// master keeps a static closure that binds nothing for its declaration,
// 8.5 does not.)
$one = 1;

class D
{
    public $held;
    public function __construct(public string $n) {}
    public function __destruct() { echo "~{$this->n} "; }
    public function bare() { return function () { return $this->n; }; }
    public function binds($a, $b)
    {
        $r = new D("ref");
        return function () use ($a, $b, &$r) {
            static $s;
            $s ??= new D("static");
            return $this->n . $a->n . $b->n . $r->n . $s->n;
        };
    }
}

echo "-- what a closure holds goes with it, in order\n";
$f = (new D("this"))->bare();
echo $f(), "\n";
$f = null;
echo "|\n";
$f = (new D("this"))->binds(new D("a"), new D("b"));
$g = clone $f;
echo $f(), "\n";
$f = null;
echo "| the clone holds the variables\n";
$g = null;
echo "|\n";
$f = (new D("never called"))->binds(new D("a"), [new D("in array")][0]);
unset($f);
echo "|\n";

echo "-- handles come back last freed first\n";
$x = new stdClass;
$f = function () use ($x) {};
$y = new stdClass;
$ids = [spl_object_id($f), spl_object_id($y)];
unset($f, $y);
$p = new stdClass;
$q = fn () => $one;
var_dump([spl_object_id($p), spl_object_id($q)] === array_reverse($ids));
unset($p, $q, $x);
$f = function () use ($one) { return new stdClass; };
$id = spl_object_id($f);
$f = $f();
$n = fn () => $one + 1;
var_dump(spl_object_id($n) === $id);
unset($f, $n);

echo "-- weak references and maps\n";
$f = function () use ($one) {};
$w = WeakReference::create($f);
$m = new WeakMap;
$m[$f] = new D("in the map");
var_dump($w->get() === $f, count($m));
unset($f);
echo "|\n";
var_dump($w->get(), count($m));
$k = new D("key");
$m[$k] = function () use ($k) {};
unset($k);
var_dump(count($m));
unset($m);
echo "| ", gc_collect_cycles(), "\n";

echo "-- cycles through closures\n";
function cycle(string $n, bool $static)
{
    $d = new D($n);
    if ($static) {
        $d->held = function () use (&$d) { static $z; $z = $d; return 1; };
        ($d->held)();
    } else {
        $d->held = function () use ($d) { return $d; };
    }
}
cycle("one", false);
cycle("two", true);
echo "| ";
var_dump(gc_collect_cycles() > 0);
$d = new D("three");
$d->held = fn () => $d->n;
echo ($d->held)(), "\n";
unset($d);
echo "| ";
var_dump(gc_collect_cycles());
$d = new D("four");
$d->held = $d->bare();
$c = $d->held;
unset($d);
echo gc_collect_cycles(), "\n";
echo $c(), "\n";
unset($c);
echo "| ", gc_collect_cycles(), "\n";

echo "-- scopes\n";
class A
{
    private $p = "A's";
    private static $sp = "A's own";
    private function m() { return "A::m"; }
    public function f() { return function () { return [$this->p, self::$sp, $this->m(), self::class, static::class, get_class($this)]; }; }
    public function nested()
    {
        return function () {
            return function () { return fn () => $this->p . self::$sp . $this->m() . static::class; };
        };
    }
    public static function s() { return static fn () => [self::$sp, static::class]; }
    public function code() { return eval('return function () { return $this->p . self::class . static::class; };'); }
}
class B extends A
{
    private $p = "B's";
    private static $sp = "B's own";
    private function m() { return "B::m"; }
}
class C2
{
    private $p = "C2's";
    private static $sp = "C2's own";
    private function m() { return "C2::m"; }
}
$show = fn ($v) => print(json_encode($v) . "\n");
$f = (new B)->f();
$show($f());
$show($f->bindTo(new B, B::class)());
$show(Closure::bind($f, new C2, C2::class)());
$show($f());
$show($f->call(new C2));
$show((new B)->nested()()()());
$show((new B)->nested()->bindTo(new C2, C2::class)()()());
$show([A::s()(), B::s()(), A::s()()]);
$show(A::s()->bindTo(null, C2::class)());
$show((new B)->code()());
$anon = new class {
    private $p = "anon";
    public function f() { return fn () => $this->p . (self::class === static::class ? " same" : " other"); }
};
$show($anon->f()());
$un = function () { return isset($this) ? get_class($this) : "none"; };
$show([$un(), $un->bindTo(new C2)(), $un()]);
try {
    (function () { return $this->p; })->bindTo(new C2)();
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}

echo "-- closures kept for their declaration\n";
class K
{
    public static function make() { return static function () { return static::class; }; }
    public static function counts() { return static function () { static $n = 0; return ++$n; }; }
}
class L extends K {}
var_dump(K::make() === L::make());
$show([K::make()(), L::make()(), K::make()()]);
$a = K::counts();
$b = K::counts();
$show([$a(), $a(), $b(), $a === $b]);
$c = clone $a;
$show([$a(), $c(), $c()]);

echo "-- bound variables\n";
$arr = [1, 2];
$str = str_repeat("s", 3);
$f = function () use ($one, $arr, &$str) { $one++; $arr[] = 3; $str .= "t"; return [$one, count($arr), $str]; };
$show([$f(), $f(), $one, count($arr), $str]);
$f = fn () => [$one, $nothing ?? "unset"];
$show($f());
$f = fn ($n) => fn () => $n + $one;
$show([$f(1)(), $f(2)()]);
$f = function () use ($missing) { return $missing; };
var_dump($f());

echo "-- generators and fibers\n";
$g = (fn () => yield from [new D("yielded"), 2])->bindTo(new K, K::class)();
echo $g->current()->n, "\n";
$g->next();
echo "| ", $g->current(), "\n";
unset($g);
$fiber = new Fiber(function () {
    $f = (new D("in fiber"))->bare();
    Fiber::suspend($f());
    return $f();
});
echo $fiber->start(), "\n";
$fiber->resume();
echo $fiber->getReturn(), "\n";
unset($fiber);
echo "|\n";

echo "-- reflection objects\n";
$r = new ReflectionFunction((new D("reflected"))->bare());
echo $r->getClosureThis()->n, " ", $r->getClosureScopeClass()->name, "\n";
$ids = spl_object_id($r);
$r = null;
echo "|\n";
$r = new ReflectionObject(new D("object"));
echo $r->getName(), "\n";
$r = null;
echo "|\n";
$r = new ReflectionParameter((new class { public function f() { return function ($x) {}; } })->f(), 0);
echo $r->getName(), "\n";
$r = null;
foreach ((new ReflectionClass(A::class))->getMethods() as $m) {
    echo $m->class, "::", $m->name, " ";
}
echo "\n";
unset($m);
$r = new ReflectionFunction(function () use ($one, $arr) { static $u = 5; });
$show($r->getStaticVariables());
$r = new ReflectionFunction(function () use ($one) {});
$show($r->getStaticVariables());
$r = new ReflectionFunction(strlen(...));
$show($r->getStaticVariables());
function has_static() { static $v = 1; return ++$v; }
has_static();
$h = has_static(...);
$show([(new ReflectionFunction($h))->getStaticVariables(), $h(), (new ReflectionFunction('has_static'))->getStaticVariables()]);
unset($r, $h);

echo "-- shown\n";
$s = function (int $a, &$b = 1) use ($one, $arr) { static $t = "t"; };
print_r($s);
print_r(strlen(...));

echo "-- memory\n";
function rounds($n)
{
    for ($i = 0; $i < $n; $i++) {
        $o = new stdClass;
        $f = function ($x) use ($o, $i) { return $x + $i; };
        $f(1);
        $f = fn () => $i;
        $f();
        $f = strlen(...);
        $f("a");
    }
}
rounds(3);
$before = memory_get_usage();
rounds(1000);
var_dump(memory_get_usage() - $before);
echo "end\n";
