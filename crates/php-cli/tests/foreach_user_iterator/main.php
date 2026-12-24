<?php
// foreach over objects of user classes that implement Iterator: which
// methods are called, in which order, and what the loop does with what
// they return or throw.

function line(string $s): void { echo $s, "\n"; }
function show($v): string {
    if (is_object($v)) return get_class($v);
    if (is_array($v)) return 'array(' . count($v) . ')';
    return var_export($v, true);
}

class It implements Iterator {
    public int $i = 0;
    public function __construct(public array $keys, public array $vals, public bool $trace = false) {}
    protected function t(string $m): void { if ($this->trace) echo "  [$m]\n"; }
    public function rewind(): void { $this->t('rewind'); $this->i = 0; }
    public function valid(): bool { $this->t('valid'); return $this->i < count($this->vals); }
    public function current(): mixed { $this->t('current'); return $this->vals[$this->i]; }
    public function key(): mixed { $this->t('key'); return $this->keys[$this->i]; }
    public function next(): void { $this->t('next'); $this->i++; }
}
function it(int $n, bool $trace = false): It {
    return new It(range(10, 10 + $n - 1), $n ? range(100, 100 + $n - 1) : [], $trace);
}

line('== 1 order of the calls');
foreach (it(2, true) as $v) line("value $v");
line('--');
foreach (it(2, true) as $k => $v) line("pair $k => $v");
line('--');
foreach (it(0, true) as $k => $v) line('never');
line('--');
foreach (it(3, true) as $k => $v) { if ($k == 11) break; line("before break $k"); }
line('--');
foreach (it(3, true) as $k => $v) { if ($k == 11) continue; line("not skipped $k"); }
line('--');
foreach (it(2, true) as $k => $_) line("key only $k");

line('== 2 keys and values of every type');
$o = new stdClass;
$keys = [1, 'a', 1.5, null, true, [1, 2], $o, -0.0, '', '12', PHP_INT_MAX];
$vals = [null, false, 0, 0.0, '', [], $o, 'str', [1, [2]], 1e100, -1];
foreach (new It($keys, $vals) as $k => $v) line(show($k) . ' => ' . show($v));
$all = [];
foreach (new It($keys, $vals) as $k => $v) $all[] = [$k, $v];
line(count($all) . ' ' . ($all[6][0] === $o ? 'same object' : 'copy'));

line('== 3 what valid() may return');
class Loose implements Iterator {
    public int $i = 0;
    public function __construct(public array $answers) {}
    public function rewind(): void { $this->i = 0; }
    #[\ReturnTypeWillChange] public function valid() { return $this->answers[$this->i]; }
    public function current(): mixed { return $this->i; }
    public function key(): mixed { return 'k' . $this->i; }
    public function next(): void { $this->i++; }
}
foreach ([0, '0', '', null, [], 0.0, false] as $n => $falsy) {
    $seen = [];
    foreach (new Loose([1, 'x', [0], 0.5, new stdClass, '00', -1, $falsy]) as $k => $v) $seen[] = "$k=$v";
    line("$n: " . implode(' ', $seen));
}
class Coerced extends Loose {
    public function valid(): bool { return $this->i < 3 ? 1 : 0; }
}
foreach (new Coerced([]) as $k => $v) echo "$k=$v ";
line('');

line('== 4 methods that throw');
class Thrower extends It {
    public array $count = [];
    public function __construct(public string $where, public int $nth) { parent::__construct([1, 2, 3], ['a', 'b', 'c']); }
    protected function t(string $m): void {
        $this->count[$m] = ($this->count[$m] ?? 0) + 1;
        if ($m === $this->where && $this->count[$m] === $this->nth) throw new RuntimeException("$m #$this->nth");
    }
}
foreach (['rewind', 'valid', 'current', 'key', 'next'] as $where) {
    foreach ([1, 2, 3] as $nth) {
        foreach ([true, false] as $withKey) {
            $it = new Thrower($where, $nth);
            $seen = [];
            try {
                if ($withKey) { foreach ($it as $k => $v) $seen[] = "$k=$v"; }
                else { foreach ($it as $v) $seen[] = $v; }
                $seen[] = 'done';
            } catch (RuntimeException $e) {
                $seen[] = 'caught ' . $e->getMessage() . ' at ' . $e->getLine();
            } finally {
                $seen[] = 'finally';
            }
            ksort($it->count);
            line("$where $nth " . ($withKey ? 'kv' : 'v') . ': ' . implode(' ', $seen) . ' | ' . json_encode($it->count) . " i=$it->i");
        }
    }
}
function tracer() {
    try {
        foreach (new Thrower('current', 2) as $k => $v) line("in tracer $k");
    } catch (Exception $e) {
        line(str_replace(__DIR__ . '/', '', $e->getTraceAsString()));
    }
}
tracer();
class Backtrace extends It {
    public function current(): mixed { if ($this->i == 1) debug_print_backtrace(); return parent::current(); }
    public function next(): void { if ($this->i == 1) line(implode(',', array_map(fn($f) => ($f['class'] ?? '') . ($f['type'] ?? '') . $f['function'] . ':' . ($f['line'] ?? '?'), debug_backtrace()))); parent::next(); }
}
function walker() { foreach (new Backtrace([1, 2, 3], [4, 5, 6]) as $k => $v) echo "$k=$v "; line(''); }
ob_start();
walker();
line(str_replace(__DIR__ . '/', '', ob_get_clean()));

line('== 5 current() by reference, defaults, variadics, statics');
class RefIt extends It {
    public function &current(): mixed { return $this->vals[$this->i]; }
}
$r = new RefIt(['x', 'y'], [1, 2]);
foreach ($r as $k => $v) { $v .= '!'; echo "$k=$v "; }
line(json_encode($r->vals));
$target = 'old';
$alias = &$target;
foreach ($r as $alias) {}
line("through the reference: $target");
class Odd extends It {
    public function current($extra = 'dflt', ...$more): mixed { return parent::current() . "/$extra/" . func_num_args() . '/' . count($more); }
    public function next(...$a): void { parent::next(); echo '(', count($a), ')'; }
    public function key(): mixed { static $n = 0; return parent::key() . '#' . ++$n; }
    public function valid(?int $limit = null, string $s = "x"): bool { return parent::valid() && $limit === null && $s === 'x'; }
}
foreach (new Odd(['a', 'b'], ['A', 'B']) as $k => $v) echo "$k=$v ";
foreach (new Odd(['c'], ['C']) as $k => $v) echo "$k=$v ";
line('');
class GenIt extends It {
    public function current(): mixed { yield $this->i => 'from generator'; }
}
foreach (new GenIt([1, 2], [1, 2]) as $k => $v) { echo show($v), ':'; foreach ($v as $gk => $gv) echo "$gk=$gv "; }
line('');

line('== 6 deprecated methods');
class Old extends It {
    #[\Deprecated("use something else")]
    public function current(): mixed { return parent::current(); }
    #[\Deprecated]
    public function next(): void { parent::next(); }
}
foreach (new Old([1, 2], ['a', 'b']) as $k => $v) line("$k=$v");
set_error_handler(function ($no, $msg, $file, $ln) { throw new ErrorException("$msg @$ln"); });
try {
    foreach (new Old([1, 2], ['a', 'b']) as $k => $v) line("$k=$v");
} catch (ErrorException $e) {
    line('caught ' . $e->getMessage());
}
restore_error_handler();

line('== 7 inherited, overridden, from a trait, over an internal class');
class Child extends It {
    public function current(): mixed { return 'child:' . parent::current(); }
}
class GrandChild extends Child {
    public function key(): mixed { return 'grand:' . parent::key(); }
}
trait Steps {
    public int $p = 0;
    public function rewind(): void { $this->p = 0; }
    public function valid(): bool { return $this->p < 3; }
    public function next(): void { $this->p++; }
}
class FromTrait implements Iterator {
    use Steps;
    public function current(): mixed { return $this->p * 2; }
    public function key(): mixed { return "t$this->p"; }
}
abstract class Half implements Iterator {
    use Steps;
    public function key(): mixed { return $this->p; }
}
class Whole extends Half {
    public function current(): mixed { return static::class . $this->p; }
}
class OverArray extends ArrayIterator {
    public function valid(): bool { echo '?'; return parent::valid(); }
    public function current(): mixed { return 'over:' . parent::current(); }
}
class OverNothing extends ArrayIterator {}
final class OverKey extends ArrayIterator {
    public function key(): string|int|null { return 'key:' . parent::key(); }
}
function pairs(iterable $x): string {
    $s = [];
    foreach ($x as $k => $v) $s[] = show($k) . '=' . show($v);
    return implode(' ', $s);
}
function values(iterable $x): string {
    $s = [];
    foreach ($x as $v) $s[] = show($v);
    return implode(' ', $s);
}
$things = fn() => [
    new It(['a', 'b'], [1, 2]), new Child(['a', 'b'], [1, 2]), new GrandChild(['a', 'b'], [1, 2]),
    new FromTrait, new Whole, new OverArray(['x' => 1, 'y' => 2]), new OverNothing(['x' => 1]),
    new OverKey(['x' => 1, 'y' => 2]), ['p' => 'q'], (function () { yield 'g' => 'h'; })(),
    new ArrayObject([7, 8]), new IteratorIterator(new Child(['a', 'b'], [1, 2])),
    new LimitIterator(new GrandChild(['a', 'b', 'c'], [1, 2, 3]), 1, 1),
];
for ($round = 0; $round < 2; $round++) {
    foreach ($things() as $n => $thing) line("$n " . pairs($thing));
    foreach ($things() as $n => $thing) line("$n " . values($thing));
}

line('== 8 the iterator changing under the loop');
$it = it(3);
foreach ($it as $k => $v) {
    foreach ($it as $k2 => $v2) echo "[$k $k2]";
    echo "|";
}
line('');
$it = it(3);
foreach ($it as $k => $v) {
    echo "$k=$v ";
    if ($k == 10) { $it->vals[] = 'added'; $it->keys[] = 'new'; }
    if ($k == 11) $it->i++;
}
line('');
$it = it(3);
foreach ($it as $k => $v) {
    echo "$k=$v ";
    $it = null;
}
line(show($it));
$it = it(4);
foreach ($it as $k => $v) {
    echo "$k=$v ";
    if ($k == 11) $it = it(1);
}
line(' then ' . pairs($it));
$a = it(2); $b = it(3);
foreach ($a as $ka => $va) foreach ($b as $kb => $vb) echo "$ka$kb ";
line('');

line('== 9 aggregates');
class Agg implements IteratorAggregate {
    public function __construct(public $inner) {}
    public function getIterator(): Iterator { echo '(getIterator)'; return $this->inner; }
}
class AggAgg implements IteratorAggregate {
    public function __construct(public $inner) {}
    public function getIterator(): Traversable { echo '(outer)'; return $this->inner; }
}
line(pairs(new Agg(it(2))));
line(values(new AggAgg(new Agg(new Child(['a'], ['A'])))));
line(pairs(new AggAgg((function () { yield 1 => 2; })())));
line(pairs(new AggAgg(new ArrayIterator(['z' => 26]))));
class BadAgg implements IteratorAggregate {
    public function __construct(public $what) {}
    #[\ReturnTypeWillChange] public function getIterator() { if ($this->what === 'throw') throw new LogicException('no iterator'); return $this->what; }
}
foreach (['throw', 5, null, [1], new stdClass] as $what) {
    try {
        foreach (new BadAgg($what) as $v) line('never');
    } catch (Throwable $e) {
        line(get_class($e) . ': ' . $e->getMessage());
    }
}

line('== 10 by reference');
try {
    foreach (it(2) as &$ref) line('never');
} catch (Throwable $e) {
    line(get_class($e) . ': ' . $e->getMessage());
}
unset($ref);
try {
    foreach (new Agg(it(2)) as $k => &$ref) line('never');
} catch (Throwable $e) {
    line(get_class($e) . ': ' . $e->getMessage());
}
unset($ref);

line('== 11 when the iterator dies');
class Mortal extends It {
    public function __construct(public string $name, int $n) { parent::__construct(range(0, $n - 1), range(0, $n - 1)); }
    public function __destruct() { echo "<$this->name dies>"; }
}
foreach (new Mortal('temp', 2) as $v) echo $v;
line(' after the loop');
foreach (new Mortal('broken', 3) as $v) { echo $v; break; }
line(' after the break');
function leaves() { foreach (new Mortal('returned', 3) as $v) { echo $v; return $v; } }
leaves();
line(' after the return');
try {
    foreach (new Mortal('thrown', 3) as $v) { echo $v; throw new Exception('out'); }
} catch (Exception $e) {
    line(' caught ' . $e->getMessage());
}
$m = new Mortal('named', 2);
foreach ($m as $v) { echo $v; $m = null; echo '(gone?)'; }
line(' after the named one');
foreach (new Agg(new Mortal('in aggregate', 1)) as $v) echo $v;
line(' after the aggregate');
function cycle() {
    $x = new Mortal('cycle', 2);
    $x->self = $x;
    foreach ($x as $v) { echo $v; unset($x); echo '[', gc_collect_cycles(), ']'; }
    echo '(loop over)';
    echo '[', gc_collect_cycles(), ']';
}
#[\AllowDynamicProperties] class Dyn {}
cycle();
line(' after the cycle');

line('== 12 methods that loop themselves');
class Deep implements Iterator {
    public int $i = 0;
    public function __construct(public int $depth, public int $width = 2) {}
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool { return $this->i < $this->width; }
    public function key(): mixed { return $this->i; }
    public function next(): void { $this->i++; }
    public function current(): mixed {
        if ($this->depth == 0) return 1;
        $sum = 0;
        foreach (new Deep($this->depth - 1, $this->width) as $v) $sum += $v;
        return $sum;
    }
}
foreach ([0, 1, 5, 12] as $depth) {
    $sum = 0;
    foreach (new Deep($depth) as $k => $v) $sum += $v;
    line("depth $depth: $sum");
}
class Chain implements Iterator {
    public int $i = 0;
    public function __construct(public int $left) {}
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool {
        if ($this->left > 0) { foreach (new Chain($this->left - 1) as $v) { return $this->i < 2 && $v > 0; } }
        return $this->i < 2;
    }
    public function key(): mixed { return $this->i; }
    public function next(): void { $this->i++; }
    public function current(): mixed { return $this->left + 1; }
}
foreach ([0, 1, 30, 150] as $n) {
    $seen = [];
    foreach (new Chain($n) as $k => $v) $seen[] = "$k=$v";
    line("chain $n: " . implode(' ', $seen));
}

line('== 13 loops in generators and fibers');
function through($it) { foreach ($it as $k => $v) { $got = yield $k => $v; if ($got) echo "(got $got)"; } return 'end'; }
$g = through(new Mortal('in generator', 3));
echo $g->key(), '=', $g->current(), ' ';
$g->send('hello');
echo $g->key(), '=', $g->current(), ' ';
unset($g);
line(' after the generator');
$g = through(it(2));
foreach ($g as $k => $v) echo "$k=$v ";
line($g->getReturn());
$shared = it(4);
$g1 = through($shared); $g2 = through($shared);
echo $g1->current(), $g2->current();
$g1->next(); echo $g1->current(), $g2->current();
$g2->next(); echo $g1->current(), $g2->current();
line('');
function delegating($it) { $r = yield from $it; return $r; }
line(pairs(delegating(it(2))) . ' ' . pairs(delegating(new GrandChild(['a'], ['A']))));
class Pausing extends It {
    public function current(): mixed { return Fiber::suspend('current ' . $this->i) . parent::current(); }
    public function valid(): bool { if ($this->i == 1) Fiber::suspend('valid'); return parent::valid(); }
}
$f = new Fiber(function () { $s = []; foreach (new Pausing(['a', 'b'], ['A', 'B']) as $k => $v) $s[] = "$k=$v"; return implode(' ', $s); });
$out = [$f->start()];
$n = 0;
while (!$f->isTerminated()) $out[] = $f->resume('r' . $n++);
line(implode(', ', array_map('show', $out)) . ' -> ' . $f->getReturn());
$f = new Fiber(function () { foreach (new Mortal('in fiber', 2) as $v) { echo $v; Fiber::suspend(); } });
$f->start();
unset($f);
line(' after the fiber');

line('== 14 other ways through the same methods');
line(json_encode([...it(2)]) . ' ' . json_encode(iterator_to_array(new Child(['a', 'b'], [1, 2]))) . ' ' . iterator_count(it(5)));
foreach (new It(['p', 'q'], [['x' => 1, 'y' => [2, 5]], ['x' => 3, 'y' => [4, 6]]]) as $kk => ['x' => $x, 'y' => [$y, $z]]) echo "$kk:$x$y$z ";
$holder = new stdClass; $list = [];
foreach (it(3) as $holder->key => $list[]) {}
line($holder->key . ' ' . json_encode($list));
[$first, $second] = [...new Child([0, 1], ['p', 'q'])];
line("$first $second");
line(implode(',', array_map(fn($v) => $v * 2, iterator_to_array(it(3), false))));

line('== 15 long loops');
function total(iterable $x): int { $t = 0; foreach ($x as $k => $v) $t += $k + $v; return $t; }
function totalValues(iterable $x): int { $t = 0; foreach ($x as $v) $t += $v; return $t; }
$big = new It(range(0, 4999), range(5000, 9999));
for ($round = 0; $round < 3; $round++) echo total($big), ' ', totalValues($big), ' ';
line('');
$mixed = [$big, new Child(range(0, 9), range(0, 9)), range(1, 50), new ArrayIterator(range(1, 20)), new OverKey([1, 2, 3])];
$t = 0;
for ($round = 0; $round < 400; $round++) {
    try { $t += totalValues($mixed[$round % 5]); } catch (TypeError $e) { $t -= 1; }
}
line("mixed: $t");
$thrower = new Thrower('current', 2500);
$thrower->keys = range(0, 4999); $thrower->vals = range(0, 4999);
try { total($thrower); } catch (RuntimeException $e) { line('caught ' . $e->getMessage() . " at i=$thrower->i"); }
line('done');
