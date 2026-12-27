<?php
// foreach over objects of classes with declared properties: which ones a
// scope sees, in which order, and what the loop meets when the body
// changes them.
function t(string $s): void { echo "--- $s\n"; }
function line(array $a): void { echo '  ', str_replace("\0", '\\0', implode(' ', $a)), "\n"; }
function walk(object $o): array { $seen = []; foreach ($o as $k => $v) { $seen[] = "$k=" . json_encode($v); } return $seen; }

t('visibility by scope');
class A {
    public $pub = 1; protected $prot = 2; private $priv = 3; public $x = 'A.x'; private $shadow = 'A.shadow';
    public static $st = 'static';
    function inA(): array { return walk_here($this, fn($o) => (function () use ($o) { $s = []; foreach ($o as $k => $v) { $s[] = "$k=" . json_encode($v); } return $s; })->call($this)); }
    function fromA(object $o): array { $seen = []; foreach ($o as $k => $v) { $seen[] = "$k=" . json_encode($v); } return $seen; }
}
function walk_here(object $o, callable $f): array { return $f($o); }
#[AllowDynamicProperties]
class B extends A {
    public $own = 10; protected $prot2 = 11; private $priv = 'B.priv'; public $shadow = 'B.shadow';
    function fromB(object $o): array { $seen = []; foreach ($o as $k => $v) { $seen[] = "$k=" . json_encode($v); } return $seen; }
    static function st(object $o): array { $seen = []; foreach ($o as $k => $v) { $seen[] = "$k=" . json_encode($v); } return $seen; }
}
class C extends B { private $priv = 'C.priv'; protected $prot = 'C.prot'; function fromC(object $o): array { $seen = []; foreach ($o as $k => $v) { $seen[] = "$k=" . json_encode($v); } return $seen; } }
class Other { function from(object $o): array { $seen = []; foreach ($o as $k => $v) { $seen[] = "$k=" . json_encode($v); } return $seen; } }
foreach ([new A, new B, new C] as $o) {
    echo ' ', get_class($o), "\n";
    line(walk($o)); line((new A)->fromA($o)); line((new B)->fromB($o)); line(B::st($o)); line((new C)->fromC($o)); line((new Other)->from($o));
    line(Closure::bind(fn() => walk2($o), null, A::class)());
    $f = function () { $s = []; foreach ($this as $k => $v) { $s[] = "$k=" . json_encode($v); } return $s; };
    line($f->call($o)); line(Closure::bind($f, $o, A::class)()); line(Closure::bind($f, $o, null)());
}
function walk2(object $o): array { return walk($o); }

t('a dynamic property named as a private one');
$b = new B; $b->priv2 = 'dyn'; $b->dynamic = 'd';
(function () { $this->shadow2 = 1; })->call($b);
line(walk($b)); line((new A)->fromA($b)); line((new B)->fromB($b)); line((new C)->fromC($b));
$seen = []; foreach ($b as $k => $v) { $seen[] = $k; if ($k === 'pub') { unset($b->priv2); $b->priv2 = 'again'; } if ($k === 'dynamic') { $b->last = 1; } } line($seen); line((new A)->fromA($b));
class P1 { private $hidden = 'P1.hidden'; function fromP1(object $o): array { return (function () use ($o) { $s = []; foreach ($o as $k => $v) { $s[] = "$k=" . json_encode($v); } return $s; })(); } }
#[AllowDynamicProperties] class P2 extends P1 { }
$p = new P2; $p->hidden = 'dynamic hidden'; $p->free = 'free';
line(walk($p)); line($p->fromP1($p)); line((new Other)->from($p));
var_dump($p);

t('uninitialized, unset and set again');
class T { public int $a; public ?string $b = null; public $c = 3; public readonly int $ro; public $d = 4; function __construct() { $this->ro = 9; } }
$o = new T; line(walk($o));
$o->a = 1; line(walk($o));
unset($o->c); line(walk($o));
$o->c = 'back'; line(walk($o));
$seen = []; foreach ($o as $k => $v) { $seen[] = "$k=" . json_encode($v); if ($k === 'a') { unset($o->b, $o->d); } if ($k === 'c') { $o->d = 'again'; $o->b = 'too late'; } } line($seen);
$seen = []; $once = true; foreach ($o as $k => $v) { $seen[] = "$k=" . json_encode($v); if ($k === 'c' && $once) { $once = false; unset($o->c); $o->c = 'same place'; } } line($seen);
$seen = []; foreach ($o as $k => $v) { $seen[] = "$k=" . json_encode($v); $o->d = "set at $k"; $o->a++; } line($seen);

t('magic methods are not asked');
class M { public $a = 1; public $b = 2; function __get($n) { echo "  __get($n)\n"; return 'magic'; } function __isset($n) { echo "  __isset($n)\n"; return true; } }
$o = new M; unset($o->a); line(walk($o)); echo '  ', $o->a, "\n";

t('declared and dynamic');
#[AllowDynamicProperties] class D { public $a = 1; protected $hid = 'h'; public $b = 2; }
$o = new D; $o->x = 10; $o->y = 11; line(walk($o));
$seen = []; foreach ($o as $k => $v) { $seen[] = "$k=$v"; if ($k === 'a') { $o->z = 12; unset($o->x); } if ($k === 'b') { $o->x = 'x again'; } } line($seen); line(array_keys((array)$o));
$o = new D; $seen = []; foreach ($o as $k => $v) { $seen[] = "$k=$v"; if ($k === 'b') { $o->late = 1; } if ($k === 'late') { $o->later = 2; unset($o->late); } } line($seen);
$o = new D; $o->x = 1; $o->y = 2; $seen = []; foreach ($o as $k => $v) { $seen[] = "$k=$v"; if ($k === 'a') { unset($o->x, $o->y); } } line($seen);
$o = new D; $o->x = 1; $o->y = 2; $seen = []; foreach ($o as $k => $v) { $seen[] = "$k=$v"; if ($k === 'a') { unset($o->x, $o->y); $o->w = 3; } } line($seen);
$o = new D; $o->x = 1; $seen = []; $once = true; foreach ($o as $k => $v) { $seen[] = "$k=$v"; if ($k === 'x' && $once) { $once = false; unset($o->x); $o->x = 'x2'; $o->y = 'y'; } } line($seen);
$o = new D; for ($i = 0; $i < 5; $i++) { $o->{"p$i"} = $i; }
$seen = []; $n = 0; foreach ($o as $k => $v) { $seen[] = $k; if ($n < 25) { unset($o->$k); $o->{"q$n"} = $n; } $n++; } line($seen); line(array_keys((array)$o));
$o = new D; $o->{'12'} = 'num'; $o->{''} = 'empty'; line(walk($o)); $seen = []; foreach ($o as $k => $v) { $seen[] = gettype($k); } line($seen);

t('values');
class V { public $r; public $arr = [1]; public $obj; public ?V $next = null; }
$x = 1; $o = new V; $o->r = &$x; $o->obj = new stdClass;
foreach ($o as $k => $v) { if ($k === 'r') { $v = 2; $x = 7; } if ($k === 'arr') { $v[] = 2; } if ($k === 'obj') { $v->seen = 1; } }
var_dump($x, $o->arr, $o->obj);
foreach ($o as $v) { } var_dump($v);
foreach ($o as $k => $o->arr) { } var_dump($o->arr);

t('nested, left early, generators');
$o = new D; $seen = [];
foreach ($o as $k => $v) { foreach ($o as $k2 => $v2) { $seen[] = "$k$k2"; if ($k2 === 'a' && $k === 'b') { break; } } } line($seen);
function firstKey(object $o) { foreach ($o as $k => $v) { return $k; } }
for ($i = 0; $i < 300; $i++) { firstKey($o); } var_dump(firstKey($o));
function props(object $o) { foreach ($o as $k => $v) { yield $k => $v; } }
$g = props($o); $seen = []; foreach ($g as $k => $v) { $seen[] = "$k=$v"; if ($k === 'a') { $o->dyn = 'd'; $o->b = 'changed'; } } line($seen);
$g = props($o); $g->current(); unset($g); line(walk($o));

t('many declared properties');
$src = 'class Wide { '; for ($i = 0; $i < 70; $i++) { $src .= ($i % 7 === 3 ? 'private' : 'public') . " \$p$i = $i; "; } $src .= 'function all() { $s = 0; $n = 0; foreach ($this as $k => $v) { $s += $v; $n++; } return [$n, $s]; } }';
eval($src);
$w = new Wide; $s = 0; $n = 0; foreach ($w as $k => $v) { $s += $v; $n++; } var_dump($n, $s, $w->all());
$src = 'class Sixty4 { '; for ($i = 0; $i < 64; $i++) { $src .= ($i % 5 === 1 ? 'protected' : 'public') . " \$p$i = $i; "; } $src .= 'function all() { $s = 0; $n = 0; foreach ($this as $k => $v) { $s += $v; $n++; if ($k === "p10") { unset($this->p63, $this->p11); } } return [$n, $s]; } }';
eval($src);
$w = new Sixty4; $s = 0; $n = 0; foreach ($w as $k => $v) { $s += $v; $n++; } var_dump($n, $s, $w->all());

t('internal classes and enums');
class MyEx extends Exception { function show() { $s = []; foreach ($this as $k => $v) { if ($k !== 'file' && $k !== 'line') { $s[] = "$k=" . json_encode($v); } } return $s; } }
line(walk(new Exception('m', 3))); line((new MyEx('mine', 4))->show());
enum Suit: string { case Hearts = 'H'; case Spades = 'S'; }
enum Plain { case One; }
line(walk(Suit::Hearts)); line(walk(Plain::One));
line(walk(new ArrayObject([1, 2]))); line(walk(new DateTimeZone('UTC'))); line(walk(function () {}));

t('lazy objects');
class LZ { public $a = 1; protected $p = 2; public $b = 3; function all() { $s = []; foreach ($this as $k => $v) { $s[] = "$k=" . json_encode($v); } return $s; } }
$r = new ReflectionClass(LZ::class);
$g = $r->newLazyGhost(function ($o) { echo "  ghost init\n"; $o->a = 'ga'; });
line(walk($g)); line($g->all());
$p = $r->newLazyProxy(function () { echo "  proxy make\n"; $o = new LZ; $o->b = 'real b'; return $o; });
line($p->all()); line(walk($p));
$g = $r->newLazyGhost(function ($o) { echo "  ghost init\n"; throw new Exception('no'); });
try { walk($g); } catch (Exception $e) { echo '  ', $e->getMessage(), "\n"; }
$r->getProperty('a')->skipLazyInitialization($g); $g2 = $r->newLazyGhost(function ($o) { echo "  ghost2 init\n"; });
$r->getProperty('a')->setRawValueWithoutLazyInitialization($g2, 'raw'); line(walk($g2));

t('destructors and the loop variable');
class Z { function __construct(public $n) {} function __destruct() { echo "  ~{$this->n}\n"; } }
class H { public $one; public $two; }
$h = new H; $h->one = new Z('one'); $h->two = new Z('two');
foreach ($h as $k => $v) { echo "  at $k\n"; $h->$k = null; unset($v); }
echo "  after\n";
function mk() { $h = new H; $h->one = new Z('tmp'); return $h; }
foreach (mk() as $k => $v) { echo "  in $k\n"; unset($v); }
echo "  end\n";

t('long');
$o = new D; for ($i = 0; $i < 1000; $i++) { $o->{"p$i"} = $i; }
$s = 0; $n = 0; for ($j = 0; $j < 20; $j++) { foreach ($o as $k => $v) { $s += $v; $n++; } } var_dump($s, $n);
$h = new H; $h->one = 1; $h->two = 2; $s = 0; for ($j = 0; $j < 3000; $j++) { foreach ($h as $v) { $s += $v; } } var_dump($s);
echo "done\n";
