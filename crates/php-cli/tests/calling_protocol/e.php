<?php
// Readonly properties initialized by their class's own code.
class P {
    public readonly int $id;
    public readonly ?P $next;
    public readonly string|int $u;
    public readonly mixed $m;
    public readonly array $arr;
    function __construct(public readonly float $f = 1.5, $id = 1, $next = null) {
        $this->id = $id;
        $this->next = $next;
    }
    function set($name, $v) { $this->id = $v; return $this; }
    function setU($v) { return $this->u = $v; }
    function setM($v) { $this->m = $v; }
    function setArr($v) { $this->arr = $v; }
    function twice() { $this->u = 'a'; $this->u = 'b'; }
    function unsetId() { unset($this->id); }
    function __clone() { $this->id = $this->id + 100; }
    function cloneTwice() { $c = clone $this; return $c; }
}
class PC extends P {
    function setChild($v) { $this->id = $v; }
    function __construct() {}
}
class PS extends P {
    public $log = [];
    function __construct() {}
    function __set($n, $v) { echo "__set($n)\n"; }
    function init($v) { $this->id = $v; }
    function drop() { unset($this->id); }
}
function show(callable $f) {
    try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
for ($n = 0; $n < 3; $n++) {
    $p = new P(2.5, $n, new P);
    var_dump($p->id, $p->f, $p->next->id);
    show(fn() => $p->set('id', 7));
    show(fn() => $p->setU(5));
    show(fn() => $p->setU('again'));
    show(fn() => (new P)->setU('str'));
    show(fn() => (new P)->setU(1.0));
    show(fn() => (new P)->setU(1.5));
    show(fn() => (new P)->setU([]));
    show(fn() => (new P)->setU(null));
    show(fn() => (new P)->twice());
    show(fn() => new P('x'));
    show(fn() => new P(3, '12'));
    show(fn() => new P(3, 'abc'));
    show(fn() => new P(3, 1, new stdClass));
    show(fn() => new P(3, 1.0));
    show(function () use ($p) { $p->id = 3; });
    show(function () { $q = new P; $q->setM(new stdClass); $q->setM(1); });
    show(function () { $q = new P; $q->setArr([1]); return $q->arr; });
    show(function () { $q = new P; $q->setArr('no'); });
    $c = clone $p;
    var_dump($c->id);
    show(fn() => $c->set('id', 1));
    $pc = new PC;
    show(fn() => $pc->setChild(4));
    show(fn() => $pc->id);
    show(fn() => $pc->set('id', 4));
    show(fn() => $pc->set('id', 5));
    $ps = new PS;
    show(fn() => $ps->set('id', 1));
    show(fn() => $ps->set('id', 2));
    $ps = new PS;
    show(fn() => $ps->init(1));
    $ps = new PS;
    show(function () use ($ps) { $ps->drop(); $ps->set('id', 9); return isset($ps->id); });
    $q = new P;
    show(function () use ($q) { $q->unsetId(); });
    $r = (new ReflectionClass('P'))->newInstanceWithoutConstructor();
    show(fn() => $r->set('id', 8)->id);
    show(fn() => $r->set('id', 9));
    $l = (new ReflectionClass('P'))->newLazyGhost(function ($o) { echo "init\n"; });
    show(fn() => $l->set('id', 8)->id);
}
final readonly class RC {
    public int $a;
    function __construct(int $a, public string $b = 'b') { $this->a = $a; }
    function with(int $a): static { $c = clone $this; return $c; }
    function bad() { $this->a = 2; }
}
for ($n = 0; $n < 3; $n++) {
    $o = new RC($n);
    var_dump($o);
    show(fn() => $o->bad());
    show(fn() => $o->with(3)->a);
}
