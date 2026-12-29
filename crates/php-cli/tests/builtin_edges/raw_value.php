<?php // getRawValue() and setRawValue() past the hooks, on lazy objects too
class B { public $log = []; }
class P extends B {
    public $set = 1 { set => $value . 'h'; }
    public ?int $int = 1 { set { echo "(hook)"; $this->int = $value; } }
    public string $get { get => $this->get . 'g'; }
    public $both = 1 { get { return [$this->both]; } set { $this->both = $value; } }
    public $virtual { get => 5; set { } }
    public $plain = 1;
}
class D { public function __construct(public $o, public $n) {} public function __destruct() { echo "(destructor of $this->n, now "; echo json_encode((new ReflectionProperty('P', $this->n))->getRawValue($this->o)), ')'; } }
function t($what, $f) { echo $what, ': '; try { echo json_encode($f()); } catch (Throwable $e) { echo $e::class, ': ', $e->getMessage(); } echo "\n"; }
$c = new ReflectionClass('P');
$make = [
    'plain' => fn() => new P,
    'ghost' => fn() => $c->newLazyGhost(function ($o) { echo '(ghost)'; $o->plain = 2; }),
    'proxy' => fn() => $c->newLazyProxy(function ($o) { echo '(proxy)'; $r = new P; $r->plain = 3; return $r; }),
    'throwing' => fn() => $c->newLazyGhost(function ($o) { echo '(ghost)'; throw new Exception('no'); }),
    'set before' => function () use ($c) { $o = $c->newLazyGhost(function ($o) { echo '(ghost)'; }); foreach (['set', 'int', 'get', 'both'] as $n) $c->getProperty($n)->setRawValueWithoutLazyInitialization($o, '7'); return $o; },
    'initialized' => function () use ($c) { $o = $c->newLazyProxy(fn() => new P); $c->initializeLazyObject($o); return $o; },
];
foreach ($make as $kind => $new) {
    foreach (['set', 'int', 'get', 'both', 'virtual', 'plain', 'log'] as $n) {
        $p = $c->getProperty($n);
        t("$kind $n get", function () use ($p, $new, $c) { $o = $new(); $v = $p->getRawValue($o); return [$v, $c->isUninitializedLazyObject($o)]; });
        foreach ([5, '6', 'x', null] as $v) {
            t("$kind $n set " . json_encode($v), function () use ($p, $new, $c, $v) { $o = $new(); $p->setRawValue($o, $v); $lazy = $c->isUninitializedLazyObject($o); return [$p->getRawValue($o), $lazy, $c->getProperty('plain')->getValue($o)]; });
        }
    }
}
// What goes sees the new value, and a reference is written through.
foreach (['set', 'both', 'plain'] as $n) {
    $o = new P; $p = $c->getProperty($n); $p->setRawValue($o, new D($o, $n)); t("$n over an object", function () use ($p, $o) { $p->setRawValue($o, 'new'); return $p->getRawValue($o); });
}
$o = new P; $r = &$o->plain; $c->getProperty('plain')->setRawValue($o, 'through'); echo $r, "\n";
// A private property, and one of the same name in the child that is no longer lazy.
class Up { private $same = 'up'; private int $typed; } class Down extends Up { public $same = 'down'; public $typed = 1; }
foreach (['same', 'typed'] as $n) foreach ([true, false] as $skip) {
    $d = new ReflectionClass('Down'); $o = $d->newLazyGhost(function () { echo '(ghost)'; });
    if ($skip) $d->getProperty($n)->setRawValueWithoutLazyInitialization($o, 'set');
    t("Down::$n " . json_encode($skip), fn() => [$d->getProperty($n)->isInitialized($o), $d->isUninitializedLazyObject($o)]);
    t("Up::$n " . json_encode($skip), fn() => [(new ReflectionProperty('Up', $n))->isInitialized($o), $d->isUninitializedLazyObject($o)]);
}
