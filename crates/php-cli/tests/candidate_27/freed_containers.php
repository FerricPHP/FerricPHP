<?php
// The destructor of a temporary object runs in the op that frees it.
class D extends SimpleXMLElement { function __destruct() { echo "~ "; } }
$s = new D('<a><b n="1"><c>1</c></b><b/></a>');
$s->b->n = 1; echo "A\n"; $s->b['k'] = 'v'; echo "B\n"; $s->b->c[] = 'x'; echo "C\n"; unset($s->b->c); echo "D\n"; $t = $s->b->c; echo "E\n"; unset($t); echo "F\n"; isset($s->b->c); echo "G\n"; $s->b->c->d = 'q'; echo "H\n"; $s->b[1]->z = 5; echo "I\n"; (string)$s->b; echo "J\n"; foreach ($s->b as $q) echo "."; unset($q); echo "K\n"; $s->b->z .= 'p'; echo "L\n"; $s->b[1] = 'w'; echo "M\n"; echo $s->asXML();
function f() { return new D('<r/>'); } f()->n = 1; echo "N\n"; f()['n'] = 1; echo "O\n"; f()->a->b = 1; echo "P\n"; unset(f()->n); echo "Q\n"; unset(f()['n']); echo "R\n"; echo f()->n, "S\n"; $x = &f()->n; echo "T\n"; f()->n[] = 2; echo "U\n"; f()->addChild('q')->addChild('z'); echo "V\n";
class P { public $q; public $n; function __get($x) { return new P; } function __set($a,$b) {} function __unset($a) {} function __destruct() { echo "~ "; } }
class A extends ArrayObject { function __destruct() { echo "~ "; } }
function p() { return new P; } function a() { return new A([1,2]); } function d() { return new D('<r n="1"><b/></r>'); }
p()->n = 1; echo "p1\n"; p()->zz = 1; echo "p2\n"; $p = new P; $p->mm->n = 1; echo "p3\n"; $p->mm->mm->n = 1; echo "p4\n"; unset($p->mm->n); echo "p5\n"; unset($p->mm->zz); echo "p6\n";
a()['x'] = 1; echo "a1\n"; a()->k = 2; echo "a2\n"; unset(a()['x']); echo "a3\n"; $x = a()[1]; echo "a4\n";
d()->n = 1; echo "d1\n"; d()['n'] = 2; echo "d2\n"; unset(d()->b); echo "d3\n"; unset(d()['n']); echo "d4\n"; $x = d()['n']; echo "d5\n"; unset($x); echo "d6\n"; d()->b['k'] = 1; echo "d7\n"; d()->b->k = 1; echo "d8\n"; isset(d()->b); echo "d9\n"; isset(d()['n']); echo "d10\n"; d()->b[] = 1; echo "d11\n"; d()->n .= 1; echo "d12\n"; d()['n'] .= 1; echo "d13\n"; d()->b->addChild('q'); echo "d14\n"; $z = &d()->b; echo "d15\n"; unset($z); echo "d16\n"; foreach (d()->b as $w) echo '.'; echo "d17\n"; unset($w); echo "d18\n"; (string)d()->b; echo "d19\n"; [$m] = [d()->b]; echo "d20\n"; unset($m); echo "d21\n";
function g() { static $n = 0; $n++; return new class($n) extends ArrayObject { public $p = 1; function __construct(public $i) {} function __destruct() { echo "~ "; if ($this->i % 2 == 0) throw new Exception("d$this->i"); } }; }
foreach ([fn() => g()->p = 1, fn() => g()['x'] = 1, function () { unset(g()['x']); }, fn() => g()->p++, fn() => g()->p .= 'x', fn() => g()['x'] ??= 'x', function () { unset(g()->p); }] as $i => $f) for ($k = 0; $k < 2; $k++) {
  try { $f(); echo "ok $i\n"; } catch (Exception $e) { echo get_class($e), ' ', $e->getMessage(), ' line ', $e->getLine(), "\n"; }
}
