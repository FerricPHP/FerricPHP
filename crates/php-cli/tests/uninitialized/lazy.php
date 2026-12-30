<?php
// Typed properties without a value of lazy ghosts and proxies, written
// through, bound and used as an object or an array.
class Any { public $x = 7; }
class Z { public ?Any $p; public ?array $a; public ?int $i; public int $n; public private(set) ?int $s; function f() { $r = &$this->s; $r = 4; return $this->s; } function g() { $v = 5; $this->s = &$v; $v = 6; return $this->s; } }
function by(&$r) { $r = null; }
$ways = ['&p' => fn($o) => by($o->p), '&i' => fn($o) => by($o->i), '&n' => fn($o) => by($o->n), '&s' => fn($o) => by($o->s), 'f' => fn($o) => $o->f(), 'g' => fn($o) => $o->g(), 'a[]' => function ($o) { $o->a[] = 1; }, 'i[]' => function ($o) { $o->i[] = 1; }, 'n[]' => function ($o) { $o->n[] = 1; }, 'p->x' => function ($o) { $o->p->x = 1; }, 'p->x[]' => function ($o) { $o->p->x[] = 1; }, 'i++' => fn($o) => $o->i++, 's[]' => function ($o) { $o->s[] = 1; }, 's->x' => function ($o) { $o->s->x = 1; }, '=&' => function ($o) { $v = null; $o->i = &$v; }];
$r = new ReflectionClass('Z');
$make = ['plain' => fn() => new Z, 'ghost' => fn() => $r->newLazyGhost(function ($o) { echo 'init '; }), 'proxy' => fn() => $r->newLazyProxy(function ($o) { echo 'init '; return new Z; }), 'skipped' => function () use ($r) { $o = $r->newLazyGhost(function ($o) { echo 'init '; }); foreach (['p', 'a', 'i'] as $p) { $r->getProperty($p)->setRawValueWithoutLazyInitialization($o, null); } return $o; }, 'throws' => fn() => $r->newLazyGhost(function ($o) { throw new Error('no'); })];
foreach ($make as $m => $new) { foreach ($ways as $w => $f) { $o = $new(); echo "$m $w: "; for ($i = 0; $i < 2; $i++) { try { echo json_encode($f($o)), ' '; } catch (Error $e) { echo $e->getMessage(), ' '; } } echo preg_replace('/\s+/', ' ', print_r($o, true)), "\n"; } }
