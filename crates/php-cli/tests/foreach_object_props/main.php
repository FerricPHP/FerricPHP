<?php
// foreach over an object's properties: the dynamic table of a plain
// object read as it is, and every case next to it that is not one.
function t(string $name): void { echo "--- $name\n"; }
function show(object $o): void { foreach ($o as $k => $v) { echo "  ", var_export($k, true), " => ", is_object($v) ? get_class($v) : json_encode($v), "\n"; } }
class D { function __construct(public $n) {} function __destruct() { echo "  ~D{$this->n}\n"; } }

t('plain objects');
$o = new stdClass; $o->a = 1; $o->b = 'two'; $o->c = null; $o->d = [4]; $o->e = 5.5;
show($o);
foreach ($o as $v) { echo "  ", json_encode($v), "\n"; }
show(new stdClass);
show((object) []);
show((object) ['x' => 1, 5 => 'five', '7' => 'seven', '-1' => 'm', '00' => 'zz', '' => 'empty']);
show(json_decode('{"a":1,"b":{"c":2},"3":[1,2],"":0}'));
show((object) ["\0A\0priv" => 1, "\0*\0prot" => 2, 'pub' => 3]);

t('adds and removes during the loop');
$o = new stdClass; $o->a = 1; $o->b = 2; $o->c = 3;
foreach ($o as $k => $v) { echo "  $k=$v\n"; if ($k === 'a') { $o->d = 4; unset($o->b); } }
show($o);
$o = new stdClass; $o->a = 1; $o->b = 2; $o->c = 3;
$once = true;
foreach ($o as $k => $v) { echo "  $k=$v\n"; if ($k === 'a' && $once) { $once = false; unset($o->a); $o->a = 'again'; } if ($k === 'b') { $o->c = 'changed'; } }
show($o);
$o = new stdClass; $o->a = 1; $o->b = 2;
foreach ($o as $k => $v) { echo "  $k=$v\n"; unset($o->a, $o->b); }
var_dump($o);
$o = new stdClass; $o->a = 1; $o->b = 2;
$once = true;
foreach ($o as $k => $v) { echo "  $k=$v\n"; if ($k === 'b' && $once) { $once = false; unset($o->b); $o->z = 26; $o->b = 'back'; } }
$o = new stdClass; $o->a = 1;
$n = 0;
foreach ($o as $k => $v) { echo "  $k=$v\n"; if ($n++ < 3) { $o->{"p$n"} = $n; } }
$o = new stdClass; $o->a = 1; $o->b = 2; $o->c = 3;
foreach ($o as $k => $v) { echo "  $k=$v\n"; if ($k === 'a') { unset($o->c); $o->c = 'moved'; unset($o->b); $o->b = 'moved too'; } }
$o = new stdClass; $o->a = 1; $o->b = 2;
foreach ($o as $k => $v) { echo "  $k=$v\n"; if ($k === 'a') { foreach ($o as $k2 => $v2) { unset($o->$k2); } $o->fresh = 'f'; } }

t('values');
$x = 'x'; $o = new stdClass; $o->r = &$x; $o->p = 'p';
foreach ($o as $k => $v) { $v = 'local'; }
var_dump($x, $o->p);
foreach ($o as $k => $v) { echo "  $k=$v\n"; $x = 'changed'; $o->p = 'changed too'; }
$o = new stdClass; $o->a = new D(1); $o->b = new D(2);
foreach ($o as $k => $v) { echo "  at $k\n"; unset($o->$k); echo "  unset $k\n"; }
unset($v);
echo "  after\n";
$o = new stdClass; $o->list = [1, 2]; $o->pair = [3, 4];
foreach ($o as [$a, $b]) { echo "  $a,$b\n"; }
$t = new stdClass;
foreach ($o as $t->k => $t->v) { }
var_dump($t);

t('nested loops, loops left early, the object replaced');
$o = new stdClass; $o->a = 1; $o->b = 2;
foreach ($o as $k => $v) { foreach ($o as $k2 => $v2) { echo "  $k$k2"; } }
echo "\n";
foreach ($o as $k => $v) { break; }
foreach ($o as $k => $v) { echo "  $k"; }
echo "\n";
$p = $o;
foreach ($p as $k => $v) { echo "  $k"; $p = new stdClass; $p->other = 1; }
echo "\n";
$c = clone $o;
foreach ($o as $k => $v) { $c->$k = "c$v"; $o->$k = "o$v"; }
var_dump($o, $c);

t('by reference');
$o = new stdClass; $o->a = 1; $o->b = 2;
foreach ($o as $k => &$v) { $v *= 10; if ($k === 'a') { $o->c = 3; } }
unset($v);
var_dump($o);
foreach ($o as &$v) { unset($o->b); $v = 'r'; }
unset($v);
var_dump($o);

t('classes with properties of their own');
class P { public $a = 1; protected $b = 2; private $c = 3; public $d;
    function inside(): void { foreach ($this as $k => $v) { echo "  $k=", json_encode($v), "\n"; } } }
$p = new P; $p->dyn = 'dyn';
show($p);
$p->inside();
foreach ($p as $k => $v) { echo "  $k\n"; if ($k === 'a') { unset($p->d); $p->late = 1; } }
class Q extends P { private $c = 'q'; public $e = 5; function mine(): void { foreach ($this as $k => $v) { echo "  $k=", json_encode($v), "\n"; } } }
$q = new Q; $q->c2 = 'dyn';
show($q); $q->inside(); $q->mine();
class T { public int $typed; public ?string $s = null; }
$tt = new T; show($tt); $tt->typed = 1; show($tt);
class S { public static $st = 1; }
$s = new S; $s->a = 1; $s->st2 = 2;
show($s);
foreach ($s as $k => $v) { echo "  $k\n"; if ($k === 'a') { $s->b = 2; } }
#[AllowDynamicProperties]
class Bare { function walk(): void { foreach ($this as $k => $v) { echo "  $k=$v\n"; $this->added ??= 'in'; } } }
$b = new Bare; $b->x = 1; $b->y = 2;
show($b); $b->walk();
class Magic { private $hidden = 'h';
    function __get($n) { echo "  __get($n)\n"; return 'magic'; }
    function __isset($n) { echo "  __isset($n)\n"; return true; } }
$m = new Magic; show($m);
#[AllowDynamicProperties]
class Magic2 { function __get($n) { echo "  __get($n)\n"; return 'magic'; } function __set($n, $v) { echo "  __set($n)\n"; } }
$m = new Magic2; $m->a = 1; show($m);
class Sub extends stdClass { }
$s = new Sub; $s->a = 1; $s->b = 2;
foreach ($s as $k => $v) { echo "  $k=$v\n"; if ($k === 'a') { $s->c = 3; unset($s->b); } }
enum E: string { case A = 'a'; }
show(E::A);
show(function () {});
show(new ArrayObject(['not' => 'props']));
$h = new class { public $x = 1 { get => $this->x * 2; } public $y = 2; };
show($h);

t('lazy objects');
#[AllowDynamicProperties]
class L { }
$r = new ReflectionClass(L::class);
$g = $r->newLazyGhost(function ($o) { echo "  init\n"; $o->a = 1; $o->b = 2; });
show($g);
foreach ($g as $k => $v) { echo "  $k=$v\n"; if ($k === 'a') { $r->resetAsLazyGhost($g, function ($o) { echo "  init again\n"; $o->z = 26; }); } }
show($g);
$px = $r->newLazyProxy(function () { echo "  make\n"; $o = new L; $o->real = 1; return $o; });
show($px);

t('long loops');
$o = new stdClass; for ($i = 0; $i < 3000; $i++) { $o->{"p$i"} = $i; }
$sum = 0; foreach ($o as $k => $v) { $sum += $v + strlen($k); } var_dump($sum);
$sum = 0; for ($j = 0; $j < 1500; $j++) { foreach ($b as $v) { $sum++; } } var_dump($sum);
echo "done\n";
