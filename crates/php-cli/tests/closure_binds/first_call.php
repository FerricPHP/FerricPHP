<?php
// The first call of a closure held in a variable, and of what else a
// variable can hold where a closure is called: each written once, so that
// every call below is a first one for its call site, and most for its
// closure too.

function show(string $label, mixed ...$v): void {
    echo $label, ': ', json_encode($v), "\n";
}
function attempt(string $label, callable $f): void {
    try { show($label, $f()); } catch (Throwable $e) { echo $label, ': ', get_class($e), ': ', $e->getMessage(), "\n"; }
}

class Inv { function __invoke($x = 'none') { return "invoked $x"; } }
class Scoped {
    private $v = 'private';
    private static $s = 'static private';
    function plain() { return function () { return $this->v; }; }
    function stat() { return static function () { return self::$s . '/' . static::class; }; }
    function arrow() { return fn($x) => $this->v . $x; }
    function gen() { return function ($n) { for ($i = 0; $i < $n; $i++) { yield $this->v . $i; } }; }
}
class Child extends Scoped { }
class Elsewhere { private $v = 'elsewhere'; }

echo "-- closures\n";
$a = function ($x) { return $x * 2; };
show('plain', $a(21));
$b = function ($x, $y = 'd', ...$r) { return [$x, $y, $r]; };
show('defaults', $b(1));
$c = function (&$x) { $x++; return $x; };
$n = 5; show('by reference', $c($n), $n);
$d = function (int $x): string { return "int $x"; };
attempt('type error', fn() => $d('abc'));
$e = function ($x, $y) { return $x + $y; };
attempt('too few', fn() => $e(1));
$f = function () { return func_get_args(); };
show('extra args', $f(1, 2, 3));
$g = function ($x, $y) { return "$x-$y"; };
show('named', $g(y: 'Y', x: 'X'));
$h = function (...$all) { return $all; };
$args = [1, 2, 'k' => 3];
show('unpacked', $h(...$args));
$i = static fn($x) => $x . '!';
show('static arrow', $i('s'));

echo "-- scopes\n";
$o = new Child;
$p = $o->plain(); show('method closure', $p());
$s = $o->stat(); show('static closure', $s());
$ar = $o->arrow(); show('arrow', $ar('+'));
$gn = $o->gen(); show('generator', iterator_to_array($gn(3)));
$bound = Closure::bind(function () { return $this->v; }, new Elsewhere, Elsewhere::class);
show('bound', $bound());
$rebound = $p->bindTo(new Scoped); show('rebound', $rebound(), $p());
$unbound = function () { return isset($this) ? 'this' : 'no this'; };
show('unbound', $unbound());
$inClass = (function () { return function () { return get_class($this) . '/' . static::class . '/' . self::class; }; })->call($o);
show('made in call', $inClass());

echo "-- not closures of user code\n";
$inv = new Inv; show('invokable', $inv(), $inv('x'));
$fake = strlen(...); show('builtin first-class', $fake('four'));
$fake2 = Closure::fromCallable('str_repeat'); show('fromCallable builtin', $fake2('ab', 2));
$fake3 = Closure::fromCallable([new Inv, '__invoke']); show('fromCallable method', $fake3('m'));
$fake4 = $inv(...); show('first-class invokable', $fake4('fc'));
$name = 'strtoupper'; show('name', $name('up'));
$pair = [new Inv, '__invoke']; show('array callable', $pair('arr'));
$st = 'Scoped::class'; attempt('bad name', fn() => $st());
$nul = null; attempt('null', fn() => $nul());
$num = 5; attempt('int', fn() => $num());
$std = new stdClass; attempt('object', fn() => $std());

echo "-- references and conversions\n";
$orig = function ($x) { return "ref $x"; };
$ref = &$orig; show('reference', $ref(1));
$conv = $a(...); show('converted', $conv(4), $conv === $a);
$twice = function ($x) { static $calls = 0; return [$x, ++$calls]; };
show('static count', $twice('a'), $twice('b'));
$copy = clone $twice; show('clone', $copy('c'), $twice('d'));
function make() { return function ($x) { return $x + 1; }; }
$m1 = make(); $m2 = make();
show('two of one declaration', $m1(1), $m2(10), $m1 === $m2);
$rec = function ($k) use (&$rec) { return $k ? $k + $rec($k - 1) : 0; };
show('recursive', $rec(10));
$thrower = function () { throw new LogicException('thrown inside'); };
attempt('throws', fn() => $thrower());
$dep = #[\Deprecated('old')] function () { return 'deprecated ran'; };
show('deprecated', $dep());
$loop = [];
for ($k = 0; $k < 3; $k++) { $fn = function () use ($k) { return $k * $k; }; $loop[] = $fn(); }
show('made and called in a loop', $loop);
echo "done\n";
