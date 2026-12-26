<?php
// foreach by reference over arrays, and arithmetic on what the loop's
// variable (a reference) holds. Expected: /usr/bin/php8.5 -n.

function show(string $label, mixed $v): void {
    echo $label, ': ', json_encode($v, JSON_PRESERVE_ZERO_FRACTION), "\n";
}
function dump(string $label, mixed $v): void {
    echo $label, ': ';
    var_dump($v);
}

echo "== plain loops\n";
$a = [1, 2, 3, 4];
$s = 0;
foreach ($a as &$v) { $s += $v; }
unset($v);
show('packed sum', $s);
$h = ['a' => 1, 'b' => 2, 'c' => 3];
$s = 0;
foreach ($h as &$v) { $s += $v; }
unset($v);
show('hash sum', $s);
$s = '';
foreach ($h as $k => &$v) { $s .= "$k=$v,"; $v *= 10; }
unset($v);
show('keys', $s);
show('hash after', $h);
foreach ($a as $k => &$v) { $v = $v * 2 + $k; }
unset($v);
show('packed after', $a);
$e = [];
foreach ($e as &$v) { echo "never\n"; }
show('empty', $e);
$one = [7];
foreach ($one as $k => &$v) { $v += $k + 1; }
unset($v);
show('one', $one);

echo "== the elements become references\n";
$a = [1, 2];
foreach ($a as &$v) {}
dump('bound to the last', $a);
unset($v);
dump('unbound', $a);
$a = [1, 2, 3];
foreach ($a as &$v) {}
foreach ($a as $v) {}
show('the classic', $a);
unset($v);

echo "== a shared array is separated\n";
$a = [1, 2, 3];
$b = $a;
foreach ($a as &$v) { $v *= 2; }
unset($v);
show('a', $a);
show('b', $b);
$a = [1, 2, 3];
$copies = [];
foreach ($a as $k => &$v) { $copies[] = $a; $v += 10; }
unset($v);
show('a', $a);
show('copies', $copies);
function lit() { return [1, 2, 3]; }
$a = lit();
foreach ($a as &$v) { $v++; }
unset($v);
show('literal', $a);
show('literal again', lit());

echo "== the array changed during the loop\n";
$a = [1, 2, 3];
foreach ($a as $k => &$v) { if ($k < 3) { $a[] = $v * 10; } }
unset($v);
show('appended', $a);
$a = [1, 2, 3, 4, 5];
$seen = [];
foreach ($a as $k => &$v) { $seen[] = $v; if ($k == 1) { unset($a[2], $a[3]); } }
unset($v);
show('unset ahead', $seen);
$a = [1, 2, 3, 4];
$seen = [];
foreach ($a as $k => &$v) { $seen[] = $v; unset($a[$k]); }
unset($v);
show('unset current', [$seen, $a]);
$a = [1, 2, 3];
$seen = [];
$once = true;
foreach ($a as $k => &$v) { $seen[] = $v; if ($once) { $once = false; $a = [10, 20, 30, 40]; } }
unset($v);
show('replaced', $seen);
$a = [1, 2, 3];
$seen = [];
foreach ($a as $k => &$v) { $seen[] = $v; if ($k == 1) { $a = 'text'; } }
unset($v);
show('no array any more', [$seen, $a]);
$a = [1, 2, 3];
$seen = [];
$once = true;
foreach ($a as $k => &$v) { $seen[] = $v; if ($once) { $once = false; $a = new ArrayObject([7, 8]); } }
unset($v);
show('an object instead', $seen);
$a = [1, 2, 3];
$seen = [];
$once = true;
foreach ($a as $k => &$v) { $seen[] = "$k:$v"; if ($once) { $once = false; $a['x'] = 9; } }
unset($v);
show('made a hash', $seen);
$a = [3, 1, 2];
$seen = [];
$once = true;
foreach ($a as $k => &$v) { $seen[] = "$k:$v"; if ($once) { $once = false; sort($a); } }
unset($v);
show('sorted', [$seen, $a]);
$a = [1, 2, 3, 4];
$seen = [];
$once = true;
foreach ($a as $k => &$v) { $seen[] = "$k:$v"; if ($once && $v == 2) { $once = false; array_shift($a); } }
unset($v);
show('shifted', [$seen, $a]);
$a = [1, 2, 3, 4];
$seen = [];
$once = true;
foreach ($a as $k => &$v) { $seen[] = "$k:$v"; if ($once && $v == 2) { $once = false; array_pop($a); array_pop($a); } }
unset($v);
show('popped', [$seen, $a]);
$a = [1, 2, 3, 4, 5];
$seen = [];
$once = true;
foreach ($a as $k => &$v) { $seen[] = "$k:$v"; if ($once && $v == 2) { $once = false; array_splice($a, 1, 2); } }
unset($v);
show('spliced', [$seen, $a]);
$a = [1, 2, 3];
$seen = [];
$once = true;
foreach ($a as $k => &$v) { $seen[] = "$k:$v"; if ($once) { $once = false; $a = array_reverse($a); } }
unset($v);
show('reversed', [$seen, $a]);
$a = [5 => 1, 6 => 2, 7 => 3];
unset($a[6]);
$seen = [];
foreach ($a as $k => &$v) { $seen[] = "$k:$v"; }
unset($v);
show('holes', $seen);

echo "== nested and repeated\n";
$a = [1, 2, 3];
$seen = [];
foreach ($a as &$x) { foreach ($a as &$y) { $seen[] = $x * $y; } }
unset($x, $y);
show('nested', $seen);
$a = [1, 2];
$seen = [];
foreach ($a as &$x) { foreach ($a as &$y) { $y++; } $seen[] = $x; }
unset($x, $y);
show('nested writes', [$seen, $a]);
$a = [1, 2, 3];
foreach ($a as &$v) { if ($v == 2) { break; } $v = 0; }
show('break', $a);
foreach ($a as &$v) { if ($v == 2) { continue; } $v = 9; }
unset($v);
show('continue', $a);
$rows = [[1, 2], [3, 4]];
foreach ($rows as &$row) { foreach ($row as &$cell) { $cell *= 2; } unset($cell); }
unset($row);
show('rows', $rows);
$a = [1, 2, 3];
foreach ($a as &$a) { echo "body ", json_encode($a), "\n"; }
show('its own variable', $a);
unset($a);

echo "== what the variable held before\n";
class D {
    public function __construct(public string $n) {}
    public function __destruct() { echo "destruct {$this->n}\n"; }
}
$v = new D('before');
$a = [1, 2];
foreach ($a as &$v) { echo "body $v\n"; }
unset($v);
$a = [new D('x'), new D('y')];
foreach ($a as &$v) { $v = null; echo "nulled\n"; }
unset($v);
class Thrower {
    public function __destruct() { throw new Exception('from the destructor'); }
}
$v = new Thrower;
$a = [1, 2, 3];
try {
    foreach ($a as &$v) { echo "body $v\n"; }
} catch (Exception $e) {
    echo 'caught: ', $e->getMessage(), ' line ', $e->getLine() - __LINE__, "\n";
}
show('bound after the throw', $v);
unset($v);
$z = 5;
$a = [1, 2, 3];
$a[1] = &$z;
foreach ($a as &$v) { $v += 100; }
unset($v);
show('an element that is a reference', [$a, $z]);

echo "== lists\n";
$a = [[1, 2], [3, 4]];
foreach ($a as [&$x, $y]) { $x += $y; }
unset($x);
show('list', $a);
$a = [['k' => 1, 'm' => 2], ['k' => 3, 'm' => 4]];
foreach ($a as ['k' => &$x, 'm' => $y]) { $x *= $y; }
unset($x);
show('keyed list', $a);

echo "== where the array lives\n";
class Holder {
    public array $items = [1, 2, 3];
    public static array $shared = [1, 2, 3];
    public int $n = 1;
    public ?float $f = 1.5;
    public function twice(): void { foreach ($this->items as &$v) { $v *= 2; } }
}
$o = new Holder;
$o->twice();
foreach ($o->items as $k => &$v) { $v += $k; }
unset($v);
show('property', $o->items);
foreach (Holder::$shared as &$v) { $v = -$v; }
unset($v);
show('static property', Holder::$shared);
$n = ['in' => [1, 2], 'out' => 5];
foreach ($n['in'] as &$v) { $v = "<$v>"; }
unset($v);
show('element', $n);
function &byref(array &$p) { foreach ($p as &$v) { $v .= '!'; } return $p; }
$w = ['a', 'b'];
byref($w);
show('parameter', $w);
function gen(array &$p) { foreach ($p as $k => &$v) { yield $k => $v; $v = $v * 2; } }
$w = [1, 2, 3];
foreach (gen($w) as $k => $x) { echo "$k=>$x "; }
echo "\n";
show('in a generator', $w);
foreach ([1, 2, 3] as &$v) { $v++; }
unset($v);
foreach (lit() as &$v) { $v++; }
unset($v);
echo "temporaries done\n";
foreach ([null, 5, 'text', 1.5, false] as $bad) {
    foreach ($bad as &$v) { echo "never\n"; }
}
$undef_target = null;
foreach ($undef_target as &$v) {}
dump('null stays', $undef_target);
foreach ($never_set as &$v) {}
dump('undefined becomes', $never_set ?? 'unset');

echo "== arithmetic on the loop's variable\n";
$a = [1, 2.5, '7', '1.5', true, -3, PHP_INT_MAX, null];
$s = 0;
foreach ($a as &$v) { $s += $v; dump('+=', $s); }
unset($v);
$s = 100;
foreach ($a as &$v) { $s -= $v; dump('-=', $s); }
unset($v);
$s = 2;
foreach ($a as &$v) { $s *= $v; dump('*=', $s); }
unset($v);
$r = [];
foreach ($a as $k => &$v) { $r[] = $v + $k; $r[] = $k - $v; $r[] = $v * $v; $r[] = $v + 0.5; $r[] = 2 * $v; }
unset($v);
dump('binary', $r);
$a = [1, 2, 3];
foreach ($a as &$v) { $x = ($v += 5); echo $x, ' '; }
unset($v);
echo "\n";
$a = [PHP_INT_MAX, PHP_INT_MIN, 1.5, 4];
foreach ($a as &$v) { $v += 1; }
unset($v);
dump('+= 1', $a);
$a = [PHP_INT_MAX, PHP_INT_MIN, 1.5, 4];
foreach ($a as &$v) { $v -= 1; }
unset($v);
dump('-= 1', $a);
$a = [PHP_INT_MAX, PHP_INT_MIN, 1.5, 4];
foreach ($a as &$v) { $v *= 3; }
unset($v);
dump('*= 3', $a);
$a = [6, 7.5, 12];
foreach ($a as &$v) { $v /= 2; }
unset($v);
dump('/= 2', $a);
$a = [6, 7, 12];
foreach ($a as &$v) { $v %= 4; $v |= 8; $v ^= 1; $v &= 13; $v <<= 1; }
unset($v);
dump('bit ops', $a);
$a = ['a', 1, 2.5];
foreach ($a as &$v) { $v .= '-'; }
unset($v);
dump('.=', $a);
$a = [1, 2, 3];
foreach ($a as &$v) { $v++; ++$v; $v--; }
unset($v);
dump('inc', $a);
$a = [1, 2, 3];
foreach ($a as &$v) { foreach ($a as &$w) { $v += $w; } }
unset($v, $w);
dump('both references', $a);
$a = [1, 2];
foreach ($a as &$v) { $v += $v; $v = $v * $v - $v; }
unset($v);
dump('itself', $a);
$a = [[1], [2, 3]];
foreach ($a as &$v) { $v += [5, 6, 7]; }
unset($v);
show('array union', $a);
$a = [[1], [2, 3]];
$u = [];
foreach ($a as &$v) { $u[] = $v + [5, 6, 7]; $u[] = [8, 9, 10] + $v; }
unset($v);
show('array union, binary', $u);
foreach (['abc', [1], new stdClass] as $bad) {
    $a = [$bad];
    foreach ($a as &$v) {
        try { $x = $v + 1; dump('+', $x); } catch (TypeError $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
        try { $x = 1 - $v; dump('-', $x); } catch (TypeError $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
        try { $x = $v * $v; dump('*', $x); } catch (TypeError $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
        try { $s = 1; $s += $v; dump('+=', $s); } catch (TypeError $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
        try { $v -= 1; dump('-=', $v); } catch (TypeError $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    }
    unset($v);
}
$a = ['5 apples', ' 5', '5 ', '0x1A', '1e3', ''];
foreach ($a as &$v) {
    try { dump('leading', $v + 1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { $s = 1; $s *= $v; dump('leading *=', $s); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
unset($v);
$a = [1, 2];
foreach ($a as &$v) {
    dump('undefined left', $nope + $v);
    dump('undefined right', $v - $nope);
    $v += $nope;
}
unset($v);
dump('after undefined', $a);

echo "== typed references\n";
$o = new Holder;
foreach ($o as $name => &$v) {
    if ($name === 'n') {
        $v += 2;
        dump('int += 2', $v);
        try { $v += 1.5; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        dump('int += 1.5', $v);
        try { $v += PHP_INT_MAX; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        try { $v *= 'x'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        dump('int kept', $v);
        dump('int read', $v + 1.5);
    } elseif ($name === 'f') {
        $v += 2;
        dump('float += 2', $v);
        $v *= 2;
        dump('float *= 2', $v);
        dump('float read', $v - 1);
    }
}
unset($v);
dump('object after', $o);
$r = &$o->n;
$r += 10;
$r -= 1;
$r *= 2;
dump('property reference', $o->n);
try { $r += 0.5; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
dump('property reference kept', $o->n);
unset($r);

echo "== other references\n";
$g = 5;
$gf = 1.5;
function globals(): array {
    global $g, $gf;
    $g += 2;
    $gf += $g;
    $x = $g * 3 - $gf;
    $y = $g + $g;
    $g -= $gf;
    return [$x, $y, $g, $gf];
}
dump('globals', globals());
function statics(): array {
    static $n = 0, $acc = 1.0;
    $n += 1;
    $acc *= $n + 1;
    return [$n, $acc, $n + $acc, $acc - $n, $n * $n];
}
statics();
statics();
dump('statics', statics());
function params(&$p, &$q): mixed { $p += $q; $q *= 2; return $p + $q - 1; }
$p = 3;
$q = 4.5;
dump('by-reference parameters', [params($p, $q), $p, $q]);
$p = PHP_INT_MAX;
$q = 1;
dump('overflow behind references', [params($p, $q), $p, $q]);
$c = 0;
$f = function () use (&$c) { $c += 2; return $c * $c; };
$f();
dump('closure binding', [$f(), $c]);

echo "== copies taken during the walk\n";
$a = [1, 2, 3];
$copies = [];
array_walk($a, function (&$v, $k) use (&$a, &$copies) { $copies[] = $a; $v += 10; });
show('array_walk', [$a, $copies]);
$a = [1, 2, 3];
$b = $a;
array_walk($a, function (&$v, $k) { $v += 10; });
show('array_walk of a shared array', [$a, $b]);
$a = [1, 2, 3];
$c = null;
array_walk($a, function (&$v, $k) use (&$a, &$c) { if ($k == 0) { $c = $a; $a[] = 4; } $v += 10; });
show('array_walk, copied and appended to', [$a, $c]);
$a = [1, 2, 3];
$c = null;
$seen = [];
foreach ($a as $k => &$v) { if ($k == 0) { $c = $a; $a[] = 4; } $v += 10; $seen[] = $k; }
unset($v);
show('copied and appended to', [$a, $c, $seen]);
$a = [1, 2, 3];
$c = null;
$seen = [];
foreach ($a as $k => &$v) { if ($k == 1) { $c = $a; $c[] = 9; } $v += 10; $seen[] = $k; }
unset($v);
show('the copy appended to', [$a, $c, $seen]);
$a = [1, 2, 3];
$c = null;
foreach ($a as $k => &$v) { if ($k == 0) { $c = $a; } $v += 10; }
unset($v);
$c[0] = 'c';
$a[1] = 'a';
show('after the loop', [$a, $c]);
$a = ['x' => 1, 'y' => 2, 'z' => 3];
$copies = [];
foreach ($a as $k => &$v) { $copies[$k] = $a; $v .= '!'; }
unset($v);
show('a hash', [$a, $copies]);
function taker(array $p): int { return count($p); }
$a = [1, 2, 3];
$n = 0;
foreach ($a as &$v) { $n += taker($a); $v *= 2; }
unset($v);
show('passed by value', [$a, $n]);
class P3 { public $x = 1; public $y = 2; public $z = 3; }
$o = new P3;
$copies = [];
foreach ($o as $k => &$v) { $copies[] = (array) $o; $v += 10; }
unset($v);
show('declared properties', [$o, $copies]);

echo "== long loops\n";
$big = range(1, 3000);
$s = 0;
foreach ($big as &$v) { $s += $v; }
unset($v);
show('sum', $s);
foreach ($big as $k => &$v) { $v = $v * 2 + $k; }
unset($v);
show('written', [$big[0], $big[1499], $big[2999], array_sum($big)]);
$s = 0;
foreach ($big as $k => &$v) { $s += $v + $k; $s -= 1; }
unset($v);
show('with key', $s);
$fl = array_map(fn($i) => $i / 4, range(1, 3000));
$s = 0;
foreach ($fl as &$v) { $s += $v; $v *= 2; }
unset($v);
show('floats', [$s, $fl[2999]]);
$hash = [];
for ($i = 0; $i < 3000; $i++) { $hash["k$i"] = $i; }
$s = 0;
foreach ($hash as $k => &$v) { $s += $v; $v = $k; }
unset($v);
show('hash', [$s, $hash['k2999']]);
$grow = [1];
foreach ($grow as &$v) { if (count($grow) < 2500) { $grow[] = $v + 1; } }
unset($v);
show('grown', [count($grow), $grow[2499]]);
$mixed = range(1, 2000);
$mixed[1500] = 'x';
$s = 0;
try {
    foreach ($mixed as $k => &$v) { $s += $v; }
} catch (TypeError $e) {
    echo $e->getMessage(), " at $k\n";
}
unset($v);
show('stopped at', $s);
echo "done\n";
