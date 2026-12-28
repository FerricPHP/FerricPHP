<?php
// Reads, isset(), empty() and ?? of a property: the object in a variable, by
// reference, $this, a temporary; the name a literal, a variable, a temporary.
set_error_handler(function ($no, $msg, $file, $line) { echo "  [$no] $msg on line $line\n"; return true; });
class P {
    public $a = 'A'; public $n = null; public $z = '0'; public int $typed; protected $pro = 'pro'; private $pri = 'pri';
    public array $list = [1, 2]; public readonly string $ro;
    public string $hook { get => "hook of " . $this->a; }
    function __construct(public string $id = 'p') { $this->ro = 'ro'; }
    function self() { return [$this->a, $this->pri, $this->n ?? 'null', isset($this->n), empty($this->z), $this->none ?? 'none', $this->{'a'}]; }
}
class M {
    private $hidden = 'h'; public $gone = 1; public static $log = [];
    function __construct() { unset($this->gone); }
    function __get($n) { if ($n === 'throw') { throw new Exception("get $n"); } if ($n === 'drop') { unset($GLOBALS['held']); $GLOBALS['g'] = 'dropped'; } return "magic $n"; }
    function __isset($n) { self::$log[] = $n; return $n !== 'no'; }
}
class D { public $x = 'x of D'; public $o; function __destruct() { echo "  destroyed\n"; } }
function show($v) { echo '  ', var_export($v, true), "\n"; }
function by_value($v) { show($v); }
function by_ref(&$v) { show($v); $v = 'changed'; }
function reads($o) {
    show($o->a); show($o->n); show($o->none); show($o->dyn ?? 'no dyn'); show(isset($o->a)); show(isset($o->n)); show(empty($o->z)); show(empty($o->a));
    if (isset($o->list)) { echo "  list\n"; } if (!isset($o->none)) { echo "  no none\n"; } if (empty($o->n)) { echo "  empty n\n"; } if (!empty($o->id)) { echo "  id\n"; }
    $n = 'a'; show($o->$n); show($o->{'i' . 'd'}); show(isset($o->$n)); show($o->{$n . 'b'} ?? 'no ab');
    foreach (['pro', 'pri', 'typed'] as $n) { try { show($o->$n); } catch (Error $e) { echo '  ', $e->getMessage(), "\n"; } }
    try { show($o->pri); } catch (Error $e) { echo '  ', $e->getMessage(), "\n"; }
    try { show($o->typed); } catch (Error $e) { echo '  ', $e->getMessage(), "\n"; }
    show($o->hook); show($o->ro); show($o->list[1]); show(isset($o->list[5])); by_value($o->a); by_value($o->list[0]);
}
function reads_ref(&$o) {
    show($o->a); show($o->n); show($o->none); show($o->dyn ?? 'no dyn'); show(isset($o->a)); show(isset($o->n)); show(empty($o->z)); show(empty($o->a));
    if (isset($o->list)) { echo "  list\n"; } if (!isset($o->none)) { echo "  no none\n"; } if (empty($o->n)) { echo "  empty n\n"; } if (!empty($o->id)) { echo "  id\n"; }
    $n = 'a'; show($o->$n); show($o->{'i' . 'd'}); show(isset($o->$n)); show($o->{$n . 'b'} ?? 'no ab');
    try { show($o->pri); } catch (Error $e) { echo '  ', $e->getMessage(), "\n"; }
    try { show($o->typed); } catch (Error $e) { echo '  ', $e->getMessage(), "\n"; }
    show($o->hook); show($o->ro); show($o->list[1]); show(isset($o->list[5])); by_value($o->a); by_value($o->list[0]);
}
$p = new P('first'); $q = new P('second'); $q->dyn = 'dynamic'; $q->a = 'AA';
foreach ([$p, $q, $p] as $i => $o) { echo "value $i\n"; reads($o); }
foreach ([$q, $p, $q] as $i => $o) { echo "reference $i\n"; reads_ref($o); }
echo "\$this\n"; show($p->self()); show($q->self());
function global_reads() { global $p; $sum = ''; for ($i = 0; $i < 3; $i++) { $sum .= $p->a . $p->id . (isset($p->n) ? 'set' : 'unset') . ($p->n ?? '-'); $p->n = $i ?: null; } show($sum); }
echo "global\n"; global_reads(); $p->n = null;
echo "classes by one line\n"; foreach ([$p, new M, $q, new M] as $k => &$r) { show($r->a); show(isset($r->a)); show(isset($r->no)); show(empty($r->id)); } unset($r); show(M::$log);
echo "no objects\n";
function none(&$c) { show($c->x); show($c->x ?? 'd'); show(isset($c->x)); show(empty($c->x)); }
foreach ([null, 5, 'str', [1], 1.5, true] as $c) { none($c); show($c->x); show(isset($c->x)); }
function undefined() { show($u->x); show($u->x ?? 'd'); show(isset($u->x)); show(empty($u->x)); show($u->$w); show(isset($u->$w)); } undefined();
echo "temporaries\n"; show((new D)->x); show(isset((new D)->x)); show(empty((new D)->x)); show((new D)->x ?? 1); show((new D)->nope); $n = 'x'; show((new D)->$n); show((new D)->{$n . ''} ?? 2);
function made() { $d = new D; $d->o = new D; return $d; } show(made()->o->x); show([new D][0]->x);
echo "__get\n"; $m = new M; $mr = &$m;
foreach (['a', 'hidden', 'gone', 'throw', 'no'] as $n) { try { show($m->$n); show(isset($m->$n)); show($m->$n ?? 'default'); } catch (Exception $e) { echo '  ', $e->getMessage(), "\n"; } }
try { show($m->throw); } catch (Exception $e) { echo '  ', $e->getMessage(), "\n"; } show($m->hidden); show($m->gone ?? 1);
function dropped() { global $g; $g = new M; show($g->drop); show($g); } dropped(); dropped();
$held = new M; $g = &$held; for ($i = 0; $i < 2; $i++) { $g = new M; show($g->drop); show($g); }
echo "arguments\n"; $a = new P; $ar = &$a; by_ref($a->a); by_value($a->a); by_ref($a->fresh); show($a->fresh); $f = 'by_ref'; $f($a->a); show($a->a); $f = 'by_value'; $f($a->a); $f($a->none); $f($a->$n);
