<?php
// Magic property methods called by the engine.
class G {
    private $data = ['a' => 1, 'arr' => [1, 2]];
    private $hidden = 'h';
    public $pub = 'p';
    function __get($n) { echo "get($n)\n"; if ($n === 'boom') { throw new RuntimeException('boom'); } if ($n === 'self') { return $this->self; } return $this->data[$n] ?? null; }
    function __set($n, $v) { echo "set($n)\n"; if ($n === 'again') { $this->again = $v; return; } $this->data[$n] = $v; }
    function __isset($n) { echo "isset($n)\n"; return isset($this->data[$n]); }
    function __unset($n) { echo "unset($n)\n"; unset($this->data[$n]); }
    function __destruct() { echo "destruct\n"; }
}
class GR {
    private $d = ['x' => [1]];
    function &__get($n) { if (!isset($this->d[$n])) { $this->d[$n] = null; } return $this->d[$n]; }
}
class GT {
    function __get(string $n): int { return $n === 'bad' ? 'x' : strlen($n); }
    function __set(string $n, mixed $v): void { echo "GT set $n\n"; }
}
class GS {
    function __get($n) { $GLOBALS['gs'] = null; return "released $n"; }
    function __destruct() { echo "GS gone\n"; }
}
function show(callable $f) {
    try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
for ($i = 0; $i < 3; $i++) {
    $g = new G;
    show(fn() => $g->a);
    show(fn() => $g->missing);
    show(fn() => $g->hidden);
    show(fn() => $g->pub);
    show(fn() => $g->boom);
    show(fn() => $g->self);
    show(fn() => $g->b = 5);
    show(fn() => $g->b);
    show(fn() => $g->again = 7);
    show(fn() => $g->again);
    show(fn() => isset($g->a));
    show(fn() => isset($g->zz));
    show(fn() => empty($g->a));
    show(fn() => $g->zz ?? 'dflt');
    show(function () use ($g) { unset($g->a); return isset($g->a); });
    show(function () use ($g) { $g->arr[] = 3; return $g->arr; });
    show(function () use ($g) { $g->a += 2; return $g->a; });
    show(function () use ($g) { return $g->n++; });
    $r = new GR;
    show(function () use ($r) { $r->x[] = 2; $r->y['k'] = 1; return [$r->x, $r->y]; });
    show(function () use ($r) { $p = &$r->z; $p = 9; return $r->z; });
    $t = new GT;
    show(fn() => $t->abc);
    show(fn() => $t->bad);
    show(fn() => $t->q = 1);
    $gs = new GS;
    show(fn() => $gs->prop);
    unset($g);
}
echo "done\n";
