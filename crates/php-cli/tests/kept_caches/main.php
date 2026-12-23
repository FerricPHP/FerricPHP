<?php
$v = (int) $_GET['v'];
spl_autoload_register(function ($c) { echo "<$c>"; include __DIR__ . '/lib.php'; });
if ($v % 2) { class_alias('One', 'Base'); } else { class_alias('Two', 'Base'); }
include __DIR__ . '/leaf.php';
function t(callable $f) { try { $r = $f(); echo json_encode($r), "\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), ' @', $e->getLine(), "\n"; } }
// The parent differs between requests: other slots, other methods, other rights.
$l = new Leaf;
t(fn() => [$l->all(), $l->who(), $l->n, $l->who()]);
t(fn() => $l->peek(new Other));
t(fn() => $l->poke(new Other));
t(fn() => $l->dyn . $l->dyn);
// The same function on objects of several classes.
function name_of($o) { return $o->name() . $o->label; }
foreach ([new P1, new P2, new P1, Suit::H, new class { public $label = 'anon'; function name() { return 'A'; } }] as $o) { t(fn() => name_of($o)); }
// One declared by eval in each request, its slots in another order each time.
$props = ['public $label = "L";', 'public $x = 1;', 'protected $y = 2;'];
for ($i = 0; $i < $v % 3; $i++) { $props[] = array_shift($props); }
eval('class Ev { ' . implode(' ', $props) . ' function name() { return "Ev' . $v . '"; } }');
t(fn() => name_of(new Ev));
t(function () { $e = new Ev; return $e->x . $e->y; });
// A template run in the scope of whoever includes it.
t(fn() => (new Owner)->render());
t(fn() => (new Guest)->render(new Owner));
// Magic, a trait's copies, hooks, builtin methods.
$m = new Mag; t(function () use ($m) { $m->q = 1; return [$m->zz, $m->call(1), isset($m->q), $m->q]; });
t(fn() => [(new T1)->bump()->bump()->n, (new T2)->bump()->n, (new T1)->hook, (new T2)->hook]);
function size($a) { return $a->count() . get_class($a->getIterator()); }
t(fn() => [size(new ArrayObject([1, 2])), size(new SplFixedArray(3)), size(new Mine([1]))]);
t(fn() => (new DateTime('2020-01-0' . (1 + $v % 9)))->modify('+1 day')->format('Y-m-d'));
// Bound closures: one body, several scopes.
$read = function () { return $this->secret; };
foreach ([Owner::class, Vault::class, null] as $s) { t(fn() => $s ? Closure::bind($read, new $s, $s)() : Closure::bind($read, new Owner, null)()); }
// Typed, readonly, unset and dynamic properties.
$ty = new Typed; t(function () use ($ty) { $ty->i = '5'; $ty->i++; return $ty->i; });
t(function () use ($ty) { $ty->i = 'no'; });
t(function () use ($ty) { return $ty->r . ($ty->r = 2); });
t(function () use ($ty) { unset($ty->i); return $ty->i; });
#[AllowDynamicProperties] class Dyn { function set($k) { $this->$k = 1; $this->late ??= $k; return $this->late; } }
$d = new Dyn; t(fn() => [$d->set("a$v"), $d->set('late'), (new Dyn)->set('late')]);
t(fn() => Stat::next() . Stat::next() . (new Stat)->own());
