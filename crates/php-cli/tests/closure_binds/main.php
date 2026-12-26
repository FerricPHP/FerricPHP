<?php
// A closure's bound variables: bound when it is declared, read into each
// call's variables, by value and by reference, in every shape that changes
// where a variable sits among the closure's.

function show(string $label, mixed ...$v): void {
    echo $label, ': ', json_encode($v), "\n";
}

class D {
    function __construct(public string $n) { echo "new {$this->n}\n"; }
    function __destruct() { echo "gone {$this->n}\n"; }
}

echo "-- by value, called again\n";
$a = 1; $b = [2, 3]; $c = 'c';
$f = function ($x) use ($a, $b, $c) { $r = [$x, $a, $b, $c]; $a++; $b[] = 9; $c .= '!'; return $r; };
show('first', $f(10));
show('second', $f(11));
$a = 100;
show('after outer change', $f(12));

echo "-- by reference\n";
$n = 0; $list = [];
$g = function ($x) use (&$n, &$list, $a) { $n += $x; $list[] = $x + $a; return $n; };
show('calls', $g(1), $g(2), $g(3));
show('outer', $n, $list);
$n = 50;
show('after outer write', $g(1), $n);

echo "-- recursion through a reference to itself\n";
$fact = function (int $k) use (&$fact) { return $k <= 1 ? 1 : $k * $fact($k - 1); };
show('fact', $fact(1), $fact(5), $fact(10));
$fib = function (int $k) use (&$fib, $a) { return $k < 2 ? $k : $fib($k - 1) + $fib($k - 2); };
show('fib', $fib(15));

echo "-- six variables, mixed\n";
$v1 = 'one'; $v2 = 2; $v3 = [3]; $v4 = 4.5; $v5 = null; $v6 = new stdClass; $v6->p = 6;
$h = function () use ($v1, &$v2, $v3, &$v4, $v5, $v6) { $v2++; $v4 *= 2; $v6->p++; return [$v1, $v2, $v3, $v4, $v5, $v6->p]; };
show('h', $h(), $h());
show('outer', $v2, $v4, $v6->p);

echo "-- arrow functions, a variable not defined among them\n";
$p = 'p'; $r = 'r';
$af = fn($x) => [$x, $p, $q ?? 'no q', $r];
show('af', $af(1), $af(2));
$af2 = fn() => [$zz ?? 'no zz', $p, $yy ?? 'no yy', $r, $xx ?? 'no xx'];
show('af2', $af2(), $af2());
$nested = fn($x) => fn($y) => fn($z) => [$x, $y, $z, $p, $nope ?? 'none', $r];
show('nested', $nested(1)(2)(3), $nested('a')('b')('c'));
$q = 'q now';
show('af keeps what it saw', $af(3));
$af3 = fn() => [$p, $q, $r];
show('af3', $af3());

echo "-- an undefined variable in use\n";
set_error_handler(function (int $no, string $msg) use ($p) { echo "handler($p): $msg\n"; return true; });
$u = function () use ($undefined1, $p, $undefined2) { return [$undefined1, $p, $undefined2]; };
show('u', $u(), $u());
restore_error_handler();
$u2 = @function () use ($missing, $r) { return [$missing, $r]; };
show('u2', $u2());

echo "-- static variables beside bound ones\n";
$counter = function ($step) use ($a, &$n) { static $calls = 0, $sum = 10; $calls++; $sum += $step + $a; $n = $calls; return [$calls, $sum]; };
show('counter', $counter(1), $counter(2), $counter(3), $n);
$copy = clone $counter;
show('clone', $copy(1), $counter(1));
$mk = function ($tag) { return function () use ($tag) { static $k = 0; return $tag . ++$k; }; };
$m1 = $mk('x'); $m2 = $mk('y');
show('each its own', $m1(), $m1(), $m2(), $m1(), $m2());

echo "-- bound to another object and scope\n";
class Box { private $secret = 'box'; function make($extra) { return function ($x) use ($extra) { return [$this->secret, $extra, $x]; }; } }
class Box2 extends Box { }
class Other { private $secret = 'other'; }
$bx = (new Box)->make('e1');
show('plain', $bx(1));
$bo = Closure::bind($bx, new Other, Other::class);
show('bound', $bo(2), $bx(3));
$bt = $bx->bindTo(new Box2);
show('bindTo', $bt(4));
show('call', $bx->call(new Box, 5));
$st = static function ($x) use ($a, $p) { return [$x, $a, $p, isset($this)]; };
show('static', $st(1), $st(2));
$fc = Closure::fromCallable($bx);
show('fromCallable', $fc(6));
$fcc = $bx(...);
show('first-class', $fcc(7));

echo "-- generators\n";
$gen = function ($from) use ($a, &$n) { for ($i = $from; $i < $from + 3; $i++) { $n = $i; yield $i => $i * $a; } return 'done'; };
foreach ($gen(1) as $k => $v) { echo "$k=>$v n=$n\n"; }
$it = $gen(7); foreach ($it as $k => $v) { } show('return', $it->getReturn(), $n);

echo "-- objects with destructors\n";
function scope() {
    $d = new D('held');
    $f = function () use ($d) { $n = $d->n; $d = null; return $n; };
    unset($d);
    echo "calls: ", $f(), ' ', $f(), "\n";
    echo "dropping the closure\n";
    $f = null;
    echo "dropped\n";
    $d2 = new D('by ref');
    $g = function () use (&$d2) { $d2 = null; return 'set null'; };
    echo $g(), "\n";
    echo "after\n";
}
scope();

echo "-- parameters and bound variables\n";
$pm = function ($x, $y = 5, ...$rest) use ($a, $p) { return [$x, $y, $rest, $a, $p, func_get_args()]; };
show('pm', $pm(1), $pm(1, 2), $pm(1, 2, 3, 4));
$named = function (int $x = 1, int $y = 2) use ($p) { return "$p:$x:$y"; };
show('named', $named(y: 7), $named(x: 3), $named(...['y' => 9]));
show('array_map', array_map(function ($x) use ($a, $p) { return "$p$x$a"; }, [1, 2, 3]));
$mult = 3;
show('usort', (function () use ($mult) { $l = [3, 1, 2]; usort($l, fn($x, $y) => ($y - $x) * $mult); return $l; })());
show('compact', (function () use ($a, $p) { return compact('a', 'p'); })());
show('get_defined_vars', (function ($x) use ($a, $p) { return get_defined_vars(); })(0));

echo "-- reflection\n";
show('used', (new ReflectionFunction($f))->getClosureUsedVariables());
show('used af2', (new ReflectionFunction($af2))->getClosureUsedVariables());
show('static counter', (new ReflectionFunction($counter))->getStaticVariables());
show('used h', array_keys((new ReflectionFunction($h))->getClosureUsedVariables()));
show('used af', (new ReflectionFunction($af))->getClosureUsedVariables(), (new ReflectionFunction($nested(1)(2)))->getClosureUsedVariables());

echo "-- many closures and objects, their roots\n";
class Node { public $next; public $cb; }
function ring(int $count): array {
    $keep = [];
    for ($i = 0; $i < $count; $i++) {
        $o = new Node; $o->next = $o;
        $o->cb = function () use ($o, $i) { return $i; };
        if ($i % 3 == 0) { $keep[] = $o; }
        $o->cb->__invoke();
    }
    return $keep;
}
gc_collect_cycles();
$keep = ring(4000);
show('kept', count($keep), ($keep[100]->cb)(), ($keep[1333]->cb)());
$s = gc_status();
show('status', $s['runs'] > 0, $s['collected'] > 0);
show('collect', gc_collect_cycles());
$keep = null;
show('collect kept', gc_collect_cycles());
$objs = [];
for ($i = 0; $i < 3000; $i++) { $objs[] = new stdClass; }
$more = [];
foreach ($objs as $i => $o) { $more[] = $o; }
$more = null;
show('roots', gc_status()['roots']);
$objs = null;
show('roots after', gc_status()['roots'], gc_collect_cycles());
echo "done\n";
