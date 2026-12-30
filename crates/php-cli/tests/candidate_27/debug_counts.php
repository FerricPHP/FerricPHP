<?php
// Reference counts of what native objects hold: the table their handler
// builds for a dump holds one too.
function z() { return str_repeat("abcdef", 4) . getmypid() * 0; } $s = z(); class X extends DOMElement { public $k; } class U { public $k; public $o; } class F extends SplFixedArray { public $k; } class G extends ArrayObject { public $k; }
$t = []; $a = new SplFixedArray(2); $a[0] = $s; $a[1] = [$s]; $t[] = $a;
$f = new F(1); $f->k = $s; $f[0] = $s; $t[] = $f;
$t[] = new ArrayObject([$s, z()]); $g = new G([1]); $g->k = $s; $g->dd = z(); $t[] = $g; $t[] = new ArrayIterator([z()]);
$o = new SplObjectStorage; $o[$a] = $s; $o[$f] = z(); $t[] = $o;
$h = new SplMaxHeap; $h->insert($s); $t[] = $h; $q = new SplQueue; $q[] = $s; $q[] = z(); $t[] = $q; $p = new SplPriorityQueue; $p->insert($s, z()); $t[] = $p;
$x = new X('q'); $x->k = $s; $t[] = $x; $u = new U; $u->k = $s; $u->o = z(); $t[] = $u;
$t[] = new DateTime('2020-01-01 UTC'); $t[] = new DateTimeZone('Europe/Paris'); $t[] = new SimpleXMLElement('<a k="1">some longer text<b/><c>and another text</c></a>'); $t[] = new DateInterval('P1D');
$t[] = WeakReference::create($a); $w = new WeakMap; $w[$a] = $s; $w[$f] = z(); $t[] = $w; $t[] = new MultipleIterator;
foreach ($t as $i => $v) { echo "== $i\n"; debug_zval_dump($v); }
