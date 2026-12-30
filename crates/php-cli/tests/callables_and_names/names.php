<?php
// Reads by a computed name and through __get().
class Base { private $own = 'base own'; protected $prot = 'base prot'; public $pub = 'pub'; public ?int $typed; public static $stat = 'static'; private $hid = 'base hid';
  function base($n) { return $this->$n; } static function of($o, $n) { return $o->$n; } }
class Kid extends Base { private $own = 'kid own'; protected $more = 'more'; public readonly int $ro; public $virt { get => 'hook ' . $this->pub; } public $back = 'b' { get => $this->back . '!'; }
  function kid($n) { return $this->$n; } function drop($n) { unset($this->$n); return $this; } }
#[AllowDynamicProperties] class Got { private $priv = 'priv'; protected $prot = 'prot'; public $set; public $calls = 0; private array $in = [];
  function __get($n) { $this->calls++; if ($n === 'loop') { return $this->loop; } if ($n === 'other') { return (new Got)->other2; } if ($n === 'make') { return $this->make = 'made'; } if ($n === 'bad') { throw new Exception("no $n"); } if ($n === 'arr') { return $this->in; } return "got $n"; }
  function read($n) { return $this->$n; } function lit() { return [$this->loop ?? 'none', $this->other, $this->make, $this->make, $this->x]; } }
class Friend extends Got { static function peek($o) { return [$o->priv, $o->prot]; } static function by($o, $n) { return $o->$n; } }
class RefGot { public $v = [1]; function &__get($n) { return $this->v; } }
class Last { static $keep; public $n; function __construct($n) { $this->n = $n; self::$keep = $this; } function __get($n) { self::$keep = null; return "last $n"; } function __destruct() { echo "gone {$this->n}\n"; } }
class Stat { public static $s = 1; function __get($n) { return "got $n"; } }
set_error_handler(function ($no, $m) { echo "  [$m]\n"; return true; });
function t($f) { try { $v = $f(); echo '  ', is_scalar($v) || $v === null ? var_export($v, true) : json_encode($v), "\n"; } catch (Throwable $e) { echo '  ', get_class($e), ': ', $e->getMessage(), "\n"; } }
$names = ['own', 'prot', 'pub', 'typed', 'stat', 'hid', 'more', 'ro', 'virt', 'back', 'dyn', '', "\0x", '7', 7, 1.5, null, true];
foreach ([1, 2] as $round) { foreach ($names as $n) { echo $round, ' ', json_encode($n), "\n"; $k = new Kid; $b = new Base;
  t(fn() => $k->base($n)); t(fn() => $k->kid($n)); t(fn() => Base::of($k, $n)); t(fn() => $b->base($n)); t(fn() => $k->$n); t(fn() => $k->$n ?? 'unset'); } }
$k = new Kid; $k->typed = 5; foreach ([1, 2] as $i) { t(fn() => $k->kid('typed')); } $r = &$k->pub; $r = 'by ref'; t(fn() => $k->kid('pub')); t(fn() => $k->drop('pub')->kid('pub')); t(fn() => $k->base('prot'));
$k = (new ReflectionClass('Kid'))->newLazyProxy(fn() => new Kid); t(fn() => $k->kid('more')); $k = (new ReflectionClass('Kid'))->newLazyGhost(function ($o) { echo "  init\n"; }); t(fn() => $k->base('prot'));
$s = (object) ['a' => 1, '7' => 'seven', "\0*\0p" => 2, '' => 'empty']; foreach (['a', '7', 7, "\0*\0p", 'p', ''] as $n) { t(fn() => $s->$n); } $s->r = 1; $x = &$s->r; $x = 9; t(fn() => $s->{'r'}); $nn = 'r'; t(fn() => $s->$nn); t(fn() => $s->$undefined);
t(fn() => (new Kid)->{'p' . 'ub'}); t(fn() => (new Last('tmp'))->{strrev('n')}); $iv = new DateInterval('P1Y2M'); foreach (['y', 'm', 'y', 'days', 'zz'] as $n) { t(fn() => $iv->$n); }
foreach ([1, 2, 3] as $i) { $g = new Got; echo "got $i\n"; t(fn() => $g->lit()); t(fn() => $g->calls); foreach (['priv', 'prot', 'set', 'loop', 'bad', 'arr', 'calls'] as $n) { t(fn() => $g->$n); t(fn() => $g->read($n)); t(fn() => Friend::by($g, $n)); } t(fn() => $g->bad); t(fn() => Friend::peek($g)); t(fn() => Friend::peek(new Friend)); t(fn() => $g->loop); }
$g = new RefGot; foreach ([1, 2] as $i) { $v = $g->any; $v[] = 2; t(fn() => $g->any); $g->any[] = 3; t(fn() => $g->v); }
foreach ([1, 2] as $i) { $o = new Last("o$i"); t(fn() => $o->x); new Last("p$i"); $o = null; echo "between\n"; echo Last::$keep->q, "\n"; }
$o = new Stat; foreach ([1, 2] as $i) { t(fn() => $o->s); t(fn() => $o->t); t(fn() => $o->{"\0a"}); t(fn() => $o->{''}); }
class Deep { public $next; public $n; function __construct($n) { $this->n = $n; $this->next = $n ? new Deep($n - 1) : null; } function __get($k) { return $this->next ? $this->next->$k . $this->n : $this->$k . 'end'; } } t(fn() => (new Deep(4))->k); t(fn() => (new Deep(3))->k);
$f = function (string $n) { return $this->$n; }; foreach (['own', 'hid', 'own'] as $n) { t(fn() => $f->call(new Kid, $n)); t(fn() => $f->call(new Base, $n)); t(fn() => $f->bindTo(new Kid, 'Base')($n)); }
$u = 3; $h = function ($a) use (&$u) { $u++; return [$this->pub, $a, $u, self::class, static::class]; }; foreach ([1, 2] as $i) { t(fn() => $h->call(new Kid, $i)); t(fn() => $h->call(new Base, $i)); }
