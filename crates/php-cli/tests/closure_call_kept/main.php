<?php
class A { private $x = 3; public $n = 'a'; function __destruct() { echo "~A({$this->n})\n"; } static function who() { return static::class; } }
class B extends A { private $x = 4; }
class C { private $x = 5; public $n = 'c'; }
$k = 10;
$f = function ($y = 1) use ($k) { return $this->x + $y + $k; };
$a = new A; $b = new B; $c = new C;
// same class twice, another class, back
var_dump($f->call($a), $f->call($a, 2), $f->call($c, 3), $f->call($b), $f->call($a));
// recursion on the same closure
$g = function ($d) use (&$g, $c) { return $d == 0 ? $this->n : $this->n . $g->call($d % 2 ? $c : $this, $d - 1); };
var_dump($g->call($a, 4));
// exception inside, trace
$h = function () { throw new Exception("boom " . $this->n); };
try { $h->call($a); } catch (Exception $e) { echo $e->getMessage(), "\n", $e->getTraceAsString(), "\n"; }
var_dump((function () { return 7; })->call($a));
// backtrace
$bt = function () { return array_map(fn($f) => ($f['class'] ?? '') . ($f['type'] ?? '') . $f['function'] . '@' . ($f['line'] ?? '-'), debug_backtrace()); };
function viaf($bt, $o) { return $bt->call($o); }
print_r(viaf($bt, $a)); print_r(viaf($bt, $a));
// static:: self:: class
$s = function () { return [static::class, self::class, get_class($this), get_called_class(), static::who()]; };
print_r($s->call($a)); print_r($s->call($b)); print_r($s->call($b));
// by-value copy of use var, modified inside
$arr = [1, 2];
$m = function () use ($arr) { $arr[] = $this->n; return $arr; };
print_r($m->call($a)); print_r($m->call($a)); print_r($arr);
// by-ref use var
$cnt = 0;
$r = function () use (&$cnt) { $cnt++; return $this->n; };
$r->call($a); $r->call($a); $r->call($c); var_dump($cnt);
// too few args, type errors
$t = function (int $i, $j) { return $i + $j; };
try { $t->call($a); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { $t->call($a, "x", 1); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump($t->call($a, "5", 1), $t->call($a, 1, 2, 3, 4));
// extra args
$x = function () { return func_get_args(); };
print_r($x->call($a, 1, 2)); print_r($x->call($a));
// destructor timing: object only held by the call
$d = function () { echo "in ", $this->n, "\n"; return 1; };
function mk($n) { $o = new A; $o->n = $n; return $o; }
$d->call(mk('t1')); echo "after t1\n"; $d->call(mk('t2')); echo "after t2\n";
// unset the closure var inside the call
$u = function () { global $u; $u = null; return $this->n; };
var_dump($u->call($a));
// closure returning a nested closure bound to this
$n = function () { return function () { return $this->n; }; };
$n1 = $n->call($a); $n2 = $n->call($c); var_dump($n1(), $n2());
// internal class scope: warning
$w = function () { return 1; };
var_dump($w->call(new stdClass), $w->call(new ArrayObject([])));
$st = static function () { return 1; };
var_dump($st->call($a));
// reference return
$rr = function &() { static $v = 5; return $v; };
var_dump($rr->call($a));
// spl_object_id stability
$ids = function () { return spl_object_id($this); };
$o1 = new stdClass; $o2 = new stdClass;
var_dump($ids->call($a) === spl_object_id($a), spl_object_id(new stdClass) === spl_object_id(new stdClass));
gc_collect_cycles(); var_dump(gc_status()['roots'] >= 0);
// cycle through a called closure collected
class Cy { public $f; public $me; function __destruct() { echo "~Cy\n"; } }
function cyc() { $o = new Cy; $o->f = function () { return 1; }; $o->me = $o; $o->f->call($o); $q = $o; $o->f = function () use ($q) { return 2; }; $o->f->call($o); $o->f->call(new C); }
cyc(); echo "collect: ", gc_collect_cycles() > 0 ? "yes" : "no", "\n";
// named args
$na = function ($p, $q = 2) { return "$p-$q-" . $this->n; };
var_dump($na->call($a, q: 5, p: 1), $na->call($a, 1));
// the copy after an exception, a clone, a rebinding
try { $h->call($a); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
try { $h->call($c); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
$f2 = clone $f; $f3 = $f->bindTo($c, C::class);
var_dump($f->call($a), $f2->call($b), $f3(), $f3->call($a), $f2->call($a), $f->call($c));
// alternating classes, many calls: nothing grows
$os = [$a, $c, $b];
$sum = 0; $m0 = 0;
for ($i = 0; $i < 3000; $i++) { $sum += $f->call($os[$i % 3]); if ($i == 100) { $m0 = memory_get_usage(); } }
var_dump($sum, memory_get_usage() === $m0);
// a fiber suspended inside a call; the closure called again meanwhile
$fb = function ($tag) { $x = Fiber::suspend($tag . $this->n); return $tag . $this->n . $x; };
$fi1 = new Fiber(fn() => $fb->call($a, 'p'));
$fi2 = new Fiber(fn() => $fb->call($c, 'q'));
var_dump($fi1->start(), $fi2->start());
$fi2->resume('2'); $fi1->resume('1');
var_dump($fi1->getReturn(), $fi2->getReturn());
$fi3 = new Fiber(fn() => $fb->call($a, 'r')); var_dump($fi3->start()); unset($fi3);
$fi4 = new Fiber(fn() => $fb->call($a, 's')); var_dump($fi4->start()); $fi4->resume('4'); var_dump($fi4->getReturn());
// a generator and static variables: the general way
$gen = function ($n) { for ($i = 0; $i < $n; $i++) { yield $this->n . $i; } };
foreach ($gen->call($a, 2) as $v) { echo $v, " "; }
foreach ($gen->call($c, 2) as $v) { echo $v, " "; }
echo "\n";
$sv = function () { static $n = 0; return ++$n . $this->n; };
var_dump($sv->call($a), $sv->call($c), $sv->call($a), $sv->call($b));
// the object by reference; the object released inside the call
$ref = &$c; var_dump($f->call($ref));
$o = mk('gone');
$rel = function () { global $o; $o = null; echo "released\n"; return $this->n; };
var_dump($rel->call($o)); echo "after gone\n";
// a variadic and a by-reference parameter: the general way
$var = function (...$xs) { return count($xs) . $this->n; };
var_dump($var->call($a, 1, 2), $var->call($a));
$byref = function (&$z) { $z = $this->n; };
$z = 0; $byref->call($a, $z); var_dump($z);
// private methods and properties of the object's class, static calls
class D { private $p = 'dp'; private function pm($x) { return "pm$x"; } private static function ps() { return 'ps'; } }
$acc = function ($x) { return [$this->p, $this->pm($x), self::ps(), static::ps(), isset($this->p), property_exists($this, 'p')]; };
$dd = new D;
print_r($acc->call($dd, 1)); print_r($acc->call($dd, 2));
try { $acc->call($a, 3); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
print_r($acc->call($dd, 4));
// the closure released while its call runs
$once = function () use (&$once) { $once = null; return $this->n; };
var_dump($once->call($a));
function scoped($o) { $l = function () { return $this->n; }; return $l->call($o) . $l->call($o); }
var_dump(scoped($a), scoped($c));
// one declaration, a new closure for each call, with its own variable
function priv(object $o, string $field, $extra) { return (function (string $f) use ($extra) { return $this->$f . $extra; })->call($o, $field); }
var_dump(priv($a, 'n', 1), priv($c, 'n', 2), priv($a, 'n', 3), priv($dd, 'p', 4), priv($a, 'n', 5));
function privref(object $o, &$out) { (function () use (&$out) { $out[] = $this->n; })->call($o); }
$out = []; privref($a, $out); privref($c, $out); privref($a, $out); print_r($out);
// one declaration bound here and there, and as a fake closure
class E { public $n = 'e'; function m() { return $this->n; } function get() { return function () { return $this->n . static::class . self::class; }; } }
class F2 extends E { public $n = 'f'; }
$e = new E; $g1 = $e->get(); $g2 = $e->get(); $g3 = Closure::bind($g1, $c, C::class);
var_dump($g1->call($a), $g2->call($a), $g3->call($a), $g1(), $g3(), $g2->call(new F2), $g1->call($e), $g3->call($c));
$fm = Closure::fromCallable([$e, 'm']); $fm2 = $e->m(...);
var_dump($fm->call($e), $fm2->call(new E), $fm->call(new F2), $fm->call($a), $fm->call($e));
// more declarations than are kept, in turn
$fs = [];
for ($i = 0; $i < 11; $i++) { $fs[] = eval('return function ($x) { return $this->n . ' . $i . ' . $x; };'); }
$acc = '';
for ($round = 0; $round < 3; $round++) { foreach ($fs as $i => $fn) { $acc .= $fn->call($round % 2 ? $c : $a, $round) . ' '; } }
echo $acc, "\n";
// a call of the same declaration inside its own call
function nest(object $o, int $d) { return (function () use ($d) { return $this->n . ($d > 0 ? nest($this, $d - 1) : ''); })->call($o); }
var_dump(nest($a, 3), nest($c, 2));
echo "end\n";
