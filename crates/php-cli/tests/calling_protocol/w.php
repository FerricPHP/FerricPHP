<?php
class B { public $v = 1; function a($x = 0) { return $this->b($x) + $this->c(); } function b($x) { return $x + $this->v; } private function c() { return 10; } function __call($n, $a) { return "call:$n"; }
  static function s() { return 's'; } function chain() { return $this; } function many($a, $b, $c, $d = 4, ...$r) { return $a + $b + $c + $d + count($r); } function selfm() { return $this->missing(1); } function st() { return $this->s(); }
  function cnt() { $o = new ArrayObject([1, 2]); return $o->count() + count($o->getArrayCopy()); } function ex() { return $this->thrower(); } function thrower() { throw new LogicException('L'); } }
class C2 extends B { function b($x) { return $x * 100; } private function c() { return 20; } function viaParent() { return parent::a(1); } }
abstract class Ab { abstract function f(); function run() { return $this->f(); } } class I1 extends Ab { function f() { return 1; } } class I2 extends Ab { function f() { return 2; } }
$b = new B; $c = new C2; $n = null; $s = 'str';
var_dump($b->a(), $b->a(5), $c->a(5), $c->viaParent(), $b->nope(), $b->selfm(), $b->st(), $b->chain()->chain()->a(), $b->many(1, 2, 3), $b->many(1, 2, 3, 4, 5, 6), $b->cnt());
try { $n->a(); } catch (Error $e) { echo $e->getMessage(), "\n"; } try { $s->a(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { $b->ex(); } catch (Exception $e) { echo get_class($e), ' ', $e->getTrace()[0]['function'], ' ', $e->getTrace()[1]['function'], "\n"; }
try { $b->b(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
$objs = [new I1, new I2, new I1]; $t = 0; foreach ($objs as $o) { $t += $o->run(); } var_dump($t);
$poly = [$b, $c, $b, $c]; $t = 0; for ($i = 0; $i < 40000; $i++) { $p = $poly[$i & 3]; $t += $p->a($i) + $p->b(1) + $objs[$i % 3]->run(); } var_dump($t);
function deep2($o, $n) { return $n ? deep2($o, $n - 1) + $o->b(1) : 0; } var_dump(deep2($b, 5000), deep2($c, 20000));
$x = new B; $w = WeakReference::create($x); $r = $x->chain(); unset($x); var_dump($w->get() === $r); unset($r); var_dump($w->get());
class Dd { function __destruct() { echo "dd\n"; } function m() { return 1; } function r() { return $this; } } function mk() { return new Dd; } $q = mk()->m(); echo "after\n"; $d = new Dd; $d->m(); $d->r()->r()->m(); $d = null; echo "end\n";
echo memory_get_usage() < 6000000 ? "mem ok\n" : "mem high\n";
