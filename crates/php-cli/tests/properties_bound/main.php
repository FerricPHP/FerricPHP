<?php
// Properties bound to references (`$o->p = &$x`), the same line with every kind of object, property and source.
set_error_handler(function ($n, $m) { echo "[$m] "; return true; });
class D { public function __construct(public string $n) {} public function __destruct() { echo "~", $this->n, " "; } }
class P { public $a = 1; protected $b = 2; private $c = 3; public $u; public mixed $m = 4; public ?int $i = 5; public int $n;
    public function bind(&$x) { $this->a = &$x; $this->b = &$x; $this->c = &$x; }
    public function own() { $this->a = &$this->a; $this->u = &$this->a; $this->u = 'own'; return [$this->a, $this->b, $this->c]; }
    public function show() { return json_encode([$this->a, $this->b, $this->c, $this->u, $this->m, $this->i]); }
}
class Q extends P { public $a = 'q'; private $c = 'qc'; }
class M { private $h = 1; public $g = 2; public function __get($n) { echo "get $n "; return null; } public function __set($n, $v) { echo "set $n "; } }
#[AllowDynamicProperties] class Dy {}
class R { public function __construct(public readonly int $r) {} public private(set) int $s = 1; public $hk { get => 1; set { echo "hook "; } } }
function bindA($o, &$x) { $o->a = &$x; }
function bindI($o, &$x) { $o->i = &$x; }
function bindM($o, &$x) { $o->m = &$x; }

foreach ([new P, new Q, new P, new Dy, new Q] as $o) {
    $x = 10; bindA($o, $x); $x = 11; echo $o->a, ' '; bindA($o, $o->a); $o->a++; echo $x, ' ';
    $y = 'y'; bindA($o, $y); $x = 0; echo $o->a, ' '; unset($y); echo $o->a, "\n";
    if ($o instanceof P) { $z = 7; $o->bind($z); $z = 8; echo $o->show(), json_encode($o->own()), $o->show(), "\n"; }
}
echo "-- typed\n";
$o = new P; $x = 6; bindI($o, $x); $x = 7; echo $o->i, ' ';
try { $x = 'seven'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$s = 'str'; try { bindI($o, $s); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
bindM($o, $s); $s = [1]; echo json_encode($o->m), ' '; unset($o->m); $s = 2; echo $s, "\n";
$u = 1; $o->n = &$u; echo $o->n, "\n";
echo "-- undefined sources and slots\n";
$o = new P; $o->a = &$undef; var_dump($undef); unset($o->a); $k = 5; $o->a = &$k; $k = 6; echo $o->a, "\n";
$m = new M; $w = 1; $m->g = &$w; $w = 2; echo $m->g, ' '; unset($m->g); try { $m->g = &$w; } catch (Error $e) { echo $e->getMessage(), ' '; } $w = 3; echo $m->g, ' ';
try { $m->h = &$w; } catch (Error $e) { echo $e->getMessage(); } echo "\n";
echo "-- readonly, private(set), hooks\n";
$r = new R(1); foreach (['r', 's', 'hk'] as $p) { $v = 2; try {
    if ($p === 'r') $r->r = &$v; elseif ($p === 's') $r->s = &$v; else $r->hk = &$v; } catch (Error $e) { echo $e->getMessage(), "\n"; } }
echo "-- old values, results, sources\n";
$o = new P; $o->a = new D('old'); $n = null; $o->a = &$n; echo "after\n";
$o->a = &$q; $o->u = new D('ref'); $t = &$o->u; $o->u = &$n; echo 'held '; unset($t); echo "\n";
echo json_encode($o->a = &$k), ' '; $arr = [1, [2, 3]]; $o->a = &$arr[1][0]; $o->a = 'in'; echo json_encode($arr), "\n";
function &fr() { static $st = 'st'; return $st; } function nr() { return 'nr'; }
$o->a = &fr(); $o->a .= '!'; echo fr(), ' '; $o->a = &nr(); echo $o->a, "\n";
class T { public static $s = 1; public $o; public $list = []; } $t = new T; $t->o = new P; $l = 1; $t->o->a = &$l; $l = 2; echo $t->o->a, ' ';
$t->list['x'] = new P; $t->list['x']->a = &T::$s; T::$s = 9; echo $t->list['x']->a, "\n";
function un($v) { $v->a = &$v; return $v; } $c = un(new P); echo get_class($c->a), "\n"; $c = null; echo gc_collect_cycles(), "\n";
try { $nul = null; $nul->a = &$k; } catch (Error $e) { echo $e->getMessage(), "\n"; }
$cl = clone $o; $cl->a = 'clone'; echo $o->a, "\n";
