<?php
// Objects still alive when the request ends, held in every way there is.
#[AllowDynamicProperties]
class N { public $a; public ?N $next = null; static $all = []; const L = [1, [2]];
  function __construct(public string $name, ...$v) { $this->a = $v; self::$all[$name . 'k'] = $this; }
  function gen() { try { yield $this; yield [$this]; } finally { echo "never"; } } }
class D extends N { function __destruct() { echo "~", $this->name, $this->next->name ?? "-", ";\n"; } }
enum E: string { case A = 'a'; const X = [self::A]; }
function s($o) { static $kept = []; $kept[] = $o; static $n = 0; return ++$n; }
$x = new N('x' . 1, [new N('y' . 1)], E::A); $x->next = new D('d' . 1); $x->next->next = $x;
$x->dyn = [str_repeat('z', 20) => [$x, new ArrayObject([$x])]]; $r = &$x->a; $x->a[] = &$r;
$m = new WeakMap; $m[$x] = [new N('w' . 1), $x->next]; $q = new SplObjectStorage; $q[$x] = $m;
$f = function () use ($x, &$f, $q) { static $c; $c ??= new N('c' . 1, $x); yield $c; yield $q; };
$g = $f(); $g->current(); $h = $x->gen(); $h->current(); $x->g = $g; $x->h = [$h, $f, $x->gen(...)];
$x->it = new ArrayIterator([$x, new ArrayIterator([$h])]); $x->ex = new Exception('p', 0, new Error("q"));
function outer($o) { $in = function () use ($o) { throw new LogicException('in'); }; try { $in(); } catch (Exception $e) { $o->e = $e; } }
outer($x); $x->many = array_map(fn($i) => new N("m$i", [$i => new N("o$i")]), range(1, 200));
$fib = new Fiber(function () use ($x) { $mine = new N('f' . 1, $x); Fiber::suspend($mine); echo "never"; }); $x->fib = [$fib, $fib->start()];
register_shutdown_function(function () use (&$x) { echo "end ", get_class($x->next), ";"; });
foreach ([1, 2, 3] as $i) { echo s(new N("s$i", $x, E::X)); }
$last = new D('e' . 1);
echo $_GET["v"], " ", spl_object_id($x), " ", count(N::$all), " ", count($m), " ", spl_object_id($last), "\n";
