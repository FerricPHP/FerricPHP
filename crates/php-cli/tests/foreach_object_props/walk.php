<?php
// foreach over a plain object's properties while the table underneath
// changes: growth, holes and compaction, shared and replaced tables,
// several loops on one object, lazy objects reset during the loop.
function t(string $s): void { echo "--- $s\n"; }
function line(array $a): void { echo '  ', implode(' ', $a), "\n"; }

t('grow while walking');
$o = new stdClass; $o->a = 0;
$seen = [];
foreach ($o as $k => $v) { $seen[] = "$k=$v"; if ($v < 40) { $o->{"n$v"} = $v + 1; } }
line($seen); echo '  ', count((array)$o), "\n";

t('remove behind and add ahead');
$o = new stdClass; for ($i = 0; $i < 6; $i++) { $o->{"p$i"} = $i; }
$seen = []; $n = 0;
foreach ($o as $k => $v) { $seen[] = "$k=$v"; unset($o->$k); if ($n < 30) { $o->{"q$n"} = 100 + $n; } $n++; }
line($seen); line(array_keys((array)$o));

t('remove ahead');
$o = new stdClass; for ($i = 0; $i < 12; $i++) { $o->{"p$i"} = $i; }
$seen = [];
foreach ($o as $k => $v) { $seen[] = $k; $next = 'p' . ($v + 1); unset($o->$next); }
line($seen); line(array_keys((array)$o));

t('remove everything, then add');
$o = new stdClass; $o->a = 1; $o->b = 2; $o->c = 3;
$seen = [];
foreach ($o as $k => $v) { $seen[] = "$k=$v"; if ($k === 'a') { unset($o->a, $o->b, $o->c); $o->x = 10; $o->y = 11; } }
line($seen); line(array_keys((array)$o));

t('remove the last one, add it again');
$o = new stdClass; $o->a = 1; $o->b = 2;
$seen = []; $once = true;
foreach ($o as $k => $v) { $seen[] = "$k=$v"; if ($k === 'b' && $once) { $once = false; unset($o->b); $o->b = 'again'; } }
line($seen);
$o = new stdClass; $o->only = 1;
$seen = []; $n = 0;
foreach ($o as $k => $v) { $seen[] = "$k=$v"; if ($n++ < 3) { unset($o->only); $o->only = $n; } }
line($seen);

t('holes and many additions');
$o = new stdClass; for ($i = 0; $i < 8; $i++) { $o->{"p$i"} = $i; }
unset($o->p1, $o->p3, $o->p5);
$seen = []; $n = 0;
foreach ($o as $k => $v) {
    $seen[] = $k;
    if ($n < 20) { $o->{"z$n"} = $n; unset($o->{'z' . ($n - 2)}); }
    $n++;
}
line($seen); line(array_keys((array)$o));

t('overwrite while walking');
$o = new stdClass; $o->a = 1; $o->b = 2; $o->c = 3;
$seen = [];
foreach ($o as $k => $v) { $seen[] = "$k=$v"; $o->c = 'changed'; $o->b .= '!'; }
line($seen);

t('table shared with an array');
$o = new stdClass; $o->a = 1; $o->b = 2; $o->c = 3;
$copy = (array)$o;
$seen = [];
foreach ($o as $k => $v) { $seen[] = "$k=$v"; if ($k === 'a') { $o->d = 4; } }
line($seen); line(array_keys($copy));
$seen = [];
foreach ($o as $k => $v) { $seen[] = "$k=$v"; if ($k === 'a') { $held = (array)$o; } if ($k === 'b') { $o->e = 5; unset($o->c); } }
line($seen); line(array_keys($held)); line(array_keys((array)$o));
$seen = [];
foreach ($o as $k => $v) { $seen[] = "$k=$v"; $each = (array)$o; $each['mine'] = 1; $vars = get_object_vars($o); }
line($seen);

t('clone and compare inside the loop');
$o = new stdClass; $o->a = 1; $o->b = 2;
$seen = [];
foreach ($o as $k => $v) { $c = clone $o; $c->extra = 1; $seen[] = "$k=$v:" . count((array)$c) . ':' . var_export($c == $o, true); }
line($seen);

t('two loops on one object');
$o = new stdClass; $o->a = 1; $o->b = 2; $o->c = 3;
$seen = [];
foreach ($o as $k => $v) { foreach ($o as $k2 => $v2) { $seen[] = "$k$k2"; if ($k === 'a' && $k2 === 'b') { unset($o->c); $o->d = 4; } } }
line($seen);
$o = new stdClass; $o->a = 1; $o->b = 2; $o->c = 3;
$seen = [];
foreach ($o as $k => $v) { foreach ($o as $k2 => $v2) { $seen[] = "$k$k2"; if ($k2 === 'b') { break; } } if ($k === 'b') { unset($o->a); } }
line($seen);

t('leaving the loop');
function first(object $o) { foreach ($o as $k => $v) { return $k; } return null; }
$o = new stdClass; $o->a = 1; $o->b = 2;
for ($i = 0; $i < 300; $i++) { first($o); }
var_dump(first($o));
function thrower(object $o) { foreach ($o as $k => $v) { throw new Exception("at $k"); } }
for ($i = 0; $i < 300; $i++) { try { thrower($o); } catch (Exception $e) { } }
echo '  ', $e->getMessage(), "\n";
$o->c = 3; unset($o->a);
$seen = []; foreach ($o as $k => $v) { $seen[] = "$k=$v"; } line($seen);
function gen(object $o) { foreach ($o as $k => $v) { yield $k => $v; } }
$g = gen($o); $seen = [];
foreach ($g as $k => $v) { $seen[] = "$k=$v"; if ($k === 'b') { $o->late = 9; } }
line($seen);
$g = gen($o); $g->current(); unset($g);
$seen = []; foreach ($o as $k => $v) { $seen[] = $k; } line($seen);

t('the variable given another object');
$o = new stdClass; $o->a = 1; $o->b = 2;
$seen = [];
foreach ($o as $k => $v) { $seen[] = "$k=$v"; $o = new stdClass; $o->other = 1; }
line($seen); line(array_keys((array)$o));
$seen = [];
foreach ((object)['x' => 1, 'y' => 2, 'z' => 3] as $k => $v) { $seen[] = "$k=$v"; }
line($seen);

t('names');
$o = (object)["\0A\0priv" => 1, "\0*\0prot" => 2, 'pub' => 3, '12' => 4, '' => 5, 7 => 6, '-3' => 7];
$seen = [];
foreach ($o as $k => $v) { $seen[] = var_export($k, true) . "=$v"; if ($v === 3) { $o->{'99'} = 8; unset($o->{'12'}); } }
line($seen);
$seen = []; foreach ($o as $v) { $seen[] = $v; } line($seen);

t('values');
$x = 1; $o = new stdClass; $o->r = &$x; $o->s = 'str'; $o->arr = [1, 2]; $o->obj = new stdClass;
foreach ($o as $k => $v) { if ($k === 'r') { $v = 2; $x = 5; } if ($k === 'arr') { $v[] = 3; } if ($k === 'obj') { $v->seen = true; } }
var_dump($x, $o->arr, $o->obj);
$seen = []; foreach ($o as $k => $v) { $seen[] = "$k:" . gettype($v); if ($k === 'r') { unset($x); $o->s = &$o->r; } } line($seen);

t('reset as lazy during the loop');
#[AllowDynamicProperties] class L {}
class LP { public $a = 1; public $b = 2; }
function reset_in_loop(object $o, bool $proxy, bool $by_ref = false): void {
    $r = new ReflectionClass($o);
    $seen = [];
    $try = function () use ($r, $o, $proxy) {
        try {
            if ($proxy) { $r->resetAsLazyProxy($o, function () use ($r) { echo "  make\n"; return $r->newInstance(); }); }
            else { $r->resetAsLazyGhost($o, function ($x) { echo "  init\n"; }); }
            echo "  reset\n";
        } catch (Error $e) { echo '  ', get_class($e), ': ', $e->getMessage(), "\n"; }
    };
    if ($by_ref) { foreach ($o as $k => &$v) { $seen[] = $k; if ($k === 'a') { $try(); } } unset($v); }
    else { foreach ($o as $k => $v) { $seen[] = $k; if ($k === 'a') { $try(); } } }
    line($seen);
    $try();
    $seen = []; foreach ($o as $k => $v) { $seen[] = "$k=" . json_encode($v); } line($seen);
}
$l = new L; $l->a = 1; $l->b = 2; $l->c = 3;
reset_in_loop($l, false);
$l = new L; $l->a = 1; $l->b = 2; $l->c = 3;
reset_in_loop($l, true);
reset_in_loop(new LP, false);
reset_in_loop(new LP, true);
reset_in_loop(new LP, false, true);
$s = new stdClass; $s->a = 1; $s->b = 2;
reset_in_loop($s, false);
$r = new ReflectionClass(LP::class);
$p = $r->newLazyProxy(function () { echo "  proxy make\n"; return new LP; });
reset_in_loop($p, false);
$p = $r->newLazyProxy(function () { echo "  proxy make\n"; return new LP; });
reset_in_loop($p, true);
$g = $r->newLazyGhost(function ($o) { echo "  ghost init\n"; $o->a = 'A'; $o->b = 'B'; });
reset_in_loop($g, false);
$l = new L; $l->a = 1; $l->b = 2;
foreach ($l as $k => $v) { foreach ($l as $k2 => $v2) { break; } try { (new ReflectionClass($l))->resetAsLazyGhost($l, function ($x) {}); echo "  reset at $k\n"; } catch (Error $e) { echo "  at $k: ", $e->getMessage(), "\n"; } }

t('destructors');
class D { function __construct(public string $n) {} function __destruct() { echo "  ~{$this->n}\n"; } }
$o = new stdClass; $o->a = new D('a'); $o->b = new D('b');
foreach ($o as $k => $v) { echo "  at $k\n"; unset($o->$k); unset($v); }
echo "  after\n";
function temp() { $o = new stdClass; $o->held = new D('held'); return $o; }
foreach (temp() as $k => $v) { echo "  in $k\n"; unset($v); }
echo "  end\n";

t('long');
$o = new stdClass; for ($i = 0; $i < 2000; $i++) { $o->{"p$i"} = $i; }
$sum = 0; $n = 0;
foreach ($o as $k => $v) { $sum += $v; $n++; if ($v % 3 === 0) { unset($o->{'p' . ($v + 1)}); } if ($v % 50 === 0 && $n < 5000) { $o->{"x$v"} = 1; } }
var_dump($sum, $n, count((array)$o));
echo "done\n";
