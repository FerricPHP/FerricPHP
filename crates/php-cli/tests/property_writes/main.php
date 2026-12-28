<?php
// Assignments to a property: the object in a variable, by reference, $this,
// behind an element or another property; the value a literal, a variable, a
// temporary; the result used or not.
set_error_handler(function ($no, $msg, $file, $line) { echo "  [$no] $msg on line $line\n"; return true; });
#[AllowDynamicProperties]
class P {
    public $a = 1; public int $i = 1; public ?string $s = null; public readonly int $ro; public ?P $p = null; public array $list = []; private $pri = 1; protected $pro = 1; public int|float $num = 0;
    public string $hook = 'h' { set(string $v) { echo "  set hook $v\n"; $this->hook = strtoupper($v); } }
    function init($v) { $this->ro = $v; return $this->ro; }
    function own($v) { $this->a = $v; $this->pri = $this->a; $this->dyn = 'd'; $x = $this->i = '7'; $this->list = [$v]; return [$this->a, $this->pri, $this->dyn, $x, $this->list]; }
}
class M { private $data = []; private $hidden; function __set($n, $v) { if ($n === 'throw') { throw new Exception("set $n"); } if ($n === 'drop') { $GLOBALS['g'] = 'dropped'; } echo "  __set $n ", json_encode($v), "\n"; $this->data[$n] = $v; } function __get($n) { return $this->data[$n] ?? "none"; } }
class D { public $o; function __construct(public $n) {} function __destruct() { echo "  destroyed {$this->n}\n"; } function __toString() { return "D{$this->n}"; } }
function show($v) { echo '  ', json_encode($v), "\n"; }
function t($f) { try { $f(); } catch (Throwable $e) { echo '  ', get_class($e), ': ', $e->getMessage(), "\n"; } }
function writes($o, $v) {
    $o->a = 'lit'; show($o->a); $o->a = $v; show($o->a); $o->a = $v . '!'; show($o->a); show($o->a = 5); show($o->a = $v); show($o->a = $v . '?');
    $o->i = '12'; show($o->i); $o->i = 3.0; show($o->i); $o->num = '1.5'; show($o->num); $o->s = 12; show($o->s); show($o->i = '8');
    t(function () use ($o) { $o->i = 'abc'; }); t(function () use ($o) { $o->i = null; }); t(function () use ($o) { $o->p = new M; }); t(function () use ($o) { $o->ro = 1; }); t(function () use ($o) { $o->pri = 1; }); t(function () use ($o) { $o->pro = 1; });
    $o->p = new P; $o->p->a = 'inner'; $o->p->i = '5'; show($o->p->a); $o->p = null; $o->dyn = 1; $o->dyn = $v; show($o->dyn); $o->list = [1]; $o->list = [$v]; show($o->list); $o->hook = 'low'; show($o->hook); $o->a = $undef; show($o->a);
    $n = 'a'; $o->$n = 'by name'; show($o->a); $o->{$n . 'b'} = 'made'; show($o->ab); show($o->$n = $v);
}
function writes_ref(&$o, &$v) {
    $o->a = 'lit'; show($o->a); $o->a = $v; show($o->a); $o->a = $v . '!'; show($o->a); show($o->a = 5); show($o->a = $v); show($o->a = $v . '?');
    $o->i = '12'; show($o->i); $o->i = 3.0; show($o->i); $o->num = '1.5'; show($o->num); $o->s = 12; show($o->s); show($o->i = '8');
    t(function () use (&$o) { $o->i = 'abc'; }); t(function () use (&$o) { $o->i = null; }); t(function () use (&$o) { $o->p = new M; }); t(function () use (&$o) { $o->ro = 1; }); t(function () use (&$o) { $o->pri = 1; }); t(function () use (&$o) { $o->pro = 1; });
    $o->p = new P; $o->p->a = 'inner'; $o->p->i = '5'; show($o->p->a); $o->p = null; $o->dyn = 1; $o->dyn = $v; show($o->dyn); $o->list = [1]; $o->list = [$v]; show($o->list); $o->hook = 'low'; show($o->hook); $o->a = $undef; show($o->a);
    $n = 'a'; $o->$n = 'by name'; show($o->a); $o->{$n . 'b'} = 'made'; show($o->ab); show($o->$n = $v);
}
$p = new P; foreach ([$p, new P, $p] as $k => $o) { echo "value $k\n"; writes($o, "v$k"); }
foreach ([$p, new P, $p] as $k => $o) { echo "reference $k\n"; $v = "r$k"; writes_ref($o, $v); show($v); }
echo "\$this\n"; show($p->own('mine')); show($p->own([1])); $q = new P; show($q->init(4)); t(fn() => $q->init(5)); $qr = &$q; t(function () { global $q; $q->ro = 6; }); show($q->ro);
echo "global\n"; function counts() { global $p; for ($i = 0; $i < 3; $i++) { $p->a = $i; $p->i = $p->i + 1; $p->s = "s$i"; $last = $p->dyn = [$i]; } show([$p->a, $p->i, $p->s, $p->dyn, $last]); } $p->i = 0; counts(); counts();
function operators() { global $p; $p->a = 1; $p->a += 2; $p->a .= 'x'; $p->s = 'a'; $p->s .= 'b'; $p->s .= 5; $p->i -= 3; $p->i++; ++$p->i; show($p->i--); $p->list = []; $p->list[] = 1; $p->list['k']['l'] = 2; $p->none ??= 'filled'; $p->num /= 4; $p->dyn2 = 1; $p->dyn2 += 1; $p->dyn2 .= 'z'; show([$p->a, $p->s, $p->i, $p->list, $p->none, $p->num, $p->dyn2]); t(function () use (&$p) { $p->i .= 'x'; }); t(function () use (&$p) { $p->i += 1.5; }); show($p->i); $p->nothing .= 'n'; show($p->nothing); } operators(); operators();
echo "references in properties\n"; $w = 1; $p->a = &$w; $p->a = 2; show($w); function through() { global $p; $p->a = 'through'; $p->a .= '!'; } through(); show($w); $p->i = 5; $ri = &$p->i; t(function () { global $p; $p->i = 'no'; }); $pr = &$p; $pr->i = '6'; show($ri);
echo "classes by one line\n"; foreach ([new P, new M, new P, new M] as &$r) { $r->a = 'x'; $r->s = 3; show([$r->a, $r->s]); show($r->i = '4'); } unset($r);
echo "__set\n"; $m = new M; $mr = &$m; t(function () { global $m; $m->throw = 1; }); $m->hidden = 1; show($m->x = 'used');
function dropped() { global $g; $g = new M; $g->drop = 1; show($g); $g = new M; show($g->drop = 'r'); show($g); } dropped(); dropped(); for ($i = 0; $i < 2; $i++) { $g = new M; $g->drop = 2; show($g); }
echo "no objects\n"; function bad(&$c) { $c->x = 1; } foreach ([null, 5, 'str', [1], true] as $c) { t(function () use ($c) { bad($c); }); t(function () use ($c) { $c->x = 1; }); t(function () use ($c) { $c->x = $c; }); } t(function () { $u->x = 1; }); t(function () { $u->x = $w; }); t(function () { $a = [1]; $a[0]->x = 1; }); t(function () { $a = []; $a['k']->x = 1; });
echo "destructors\n"; $d = new D(1); $dr = &$d; function old() { global $d; $d->o = new D(2); $d->o = new D(3); $d->o = null; $d->n = 'own'; $d->o = $d; $d->o = 1; } old(); $l = [new D(4)]; $l[0]->o = new D(5); $l[0]->n = '4b'; $l[0]->o = 1; made()->o = 1; function made() { return new D(6); } $d->o = $l; $l = 0; $d->o = 0; $p->s = new D(7); show($p->s); echo "end\n";
