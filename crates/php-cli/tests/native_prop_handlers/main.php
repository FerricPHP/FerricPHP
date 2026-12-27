<?php
// A class with native property handlers (DateInterval) and subclasses that
// declare properties of their own: every site runs several times, so what
// a site keeps from its first run answers for the later ones.
class Span extends DateInterval {
    public $t = 'declared';
    protected $u = ['prot'];
    private $w = 1;
    public ?int $typed = null;
    public readonly string $ro;
    public $d = 'shadowed by the interval';
    function __construct(string $spec = 'P1Y2M3DT4H5M6S') { parent::__construct($spec); $this->ro = 'once'; }
    function u() { return $this->u; }
    function pushu($v) { $this->u[] = $v; return count($this->u); }
    function w() { return $this->w++; }
    function parts() { return "$this->y-$this->m-$this->d $this->h:$this->i:$this->s $this->f $this->invert"; }
    function setro($v) { $this->ro = $v; }
}
class Magic extends DateInterval {
    public $own = 'own';
    function __get($n) { return "__get($n)"; }
    function __set($n, $v) { echo "__set($n)\n"; }
    function __isset($n) { echo "__isset($n) "; return $n === 'yes'; }
}
class Late extends DateInterval {
    public $own = 'own';
    function __construct() {}
}
function line(string $what, callable $f) {
    $out = [];
    for ($k = 0; $k < 3; $k++) {
        try { $out[] = json_encode($f($k)); } catch (Throwable $e) { $out[] = get_class($e) . ': ' . $e->getMessage(); }
    }
    echo $what, ': ', implode(' | ', $out), "\n";
}
$i = new DateInterval('P1Y2M3DT4H5M6S');
$s = new Span;
line('interval parts', fn () => [$i->y, $i->m, $i->d, $i->h, $i->i, $i->s, $i->f, $i->invert, $i->days]);
line('subclass parts', fn () => [$s->y, $s->m, $s->d, $s->h, $s->i, $s->s, $s->f, $s->invert, $s->days]);
line('subclass parts, inside', fn () => $s->parts());
line('declared', fn () => [$s->t, $s->typed, $s->ro]);
line('declared, written', function ($k) use ($s) { $s->t = "t$k"; $s->typed = $k; return [$s->t, $s->typed]; });
line('typed, coerced', function ($k) use ($s) { $s->typed = "1$k"; return $s->typed; });
line('typed, refused', function ($k) use ($s) { $s->typed = "x$k"; return $s->typed; });
line('readonly, outside', function ($k) use ($s) { $s->ro = "r$k"; return $s->ro; });
line('readonly, inside', function ($k) use ($s) { $s->setro("r$k"); return $s->ro; });
line('protected, outside', fn () => $s->u);
line('private, outside', fn () => $s->w);
line('protected, inside', fn () => $s->u());
line('protected, appended', fn ($k) => $s->pushu($k));
line('private, counted', fn () => $s->w());
line('native, written', function ($k) use ($s) { $s->d = $k + 10; $s->f = $k / 4; $s->invert = $k % 2; return [$s->d, $s->f, $s->invert, $s->format('%d %f %R')]; });
line('native, compound', function ($k) use ($s) { $s->h += 2; $s->i++; return [$s->h, $s->i]; });
line('days', function ($k) use ($s) { $r = [$s->days]; try { $s->days = $k; } catch (Error $e) { $r[] = $e->getMessage(); } $r[] = $s->days; return $r; });
line('isset', fn () => [isset($s->t), isset($s->typed), isset($s->d), isset($s->y), isset($s->days), isset($s->nope), empty($s->t), empty($s->h), isset($s->u)]);
line('coalesce', fn () => [$s->t ?? 'no', $s->nope ?? 'no', $s->y ?? 'no', $s->days ?? 'no', $s?->m]);
line('compound on declared', function ($k) use ($s) { $s->t .= '.'; return $s->t; });
line('array in declared', function ($k) use ($s) { $s->list[] = $k; return $s->list; });
line('reference', function ($k) use ($s) { $r = &$s->t; $r = "by ref $k"; unset($r); return $s->t; });
line('reference to native', function ($k) use ($s) { $r = &$s->y; $r = 40 + $k; unset($r); return $s->y; });
line('unset declared', function ($k) use ($s) { $o = new Span; unset($o->t); return [isset($o->t), property_exists($o, 't')]; });
line('unset then read', function ($k) { $o = new Span; unset($o->t); return $o->t; });
line('dynamic', function ($k) use ($s) { $s->dyn = "dyn$k"; return [$s->dyn, isset($s->dyn)]; });
line('undefined', fn () => @$s->undefined);
$m = new Magic('P2D');
line('magic get', fn () => [$m->own, $m->d, $m->nope, $m->y]);
line('magic set', function ($k) use ($m) { $m->own = "o$k"; $m->d = $k; $m->nope = 1; return [$m->own, $m->d]; });
line('magic isset', fn () => [isset($m->own), isset($m->d), isset($m->nope), isset($m->yes)]);
$l = new Late;
line('not constructed', fn () => [$l->own, @$l->d, @$l->y, isset($l->d)]);
line('not constructed, written', function ($k) use ($l) { $l->own = $k; try { $l->d = $k; } catch (Error $e) { return $e->getMessage(); } return [$l->own, @$l->d]; });
// Two classes at one site, in turn.
foreach ([$i, $s, $m, $i, $s, $m, new Span('P9D'), new DateInterval('PT1S')] as $o) {
    echo get_class($o), ': ', json_encode([$o->d, $o->s, $o->t ?? null]), "\n";
}
$c = clone $s; $c->t = 'clone'; $c->y = 99;
echo json_encode([$s->t, $c->t, $s->y, $c->y]), "\n";
$u = unserialize(serialize($s));
echo get_class($u), ' ', json_encode([$u->t, $u->typed, $u->y, $u->d, $u->u()]), "\n";
var_dump($s);
