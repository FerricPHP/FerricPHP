<?php
// SPL calls and array accesses the object's state answers alone (stores,
// isset/empty, push/pop, heap insert/extract with integer keys, storage
// lookups), next to every case that has to take the handler instead.

function show(callable $f): void {
    try {
        $r = $f();
        echo is_scalar($r) || $r === null ? var_export($r, true) : get_debug_type($r), "\n";
    } catch (Throwable $e) {
        echo get_class($e), ': ', $e->getMessage(), "\n";
    }
}
class D {
    function __construct(public string $n) {}
    function __destruct() { echo "destruct {$this->n}\n"; }
}
function keys(): array {
    return [0, 7, -3, '5', '05', 'k', '', ' 1', '1.5', 1.5, 2.0, true, false, null, PHP_INT_MAX];
}

echo "-- array stores\n";
foreach ([new ArrayObject(['a', 'k' => 'b', 5 => 'c']), new ArrayIterator(['a', 'k' => 'b', 5 => 'c'])] as $ao) {
    foreach (keys() as $k) {
        show(function () use ($ao, $k) { $ao[$k] = 'v' . var_export($k, true); return $ao[$k]; });
    }
    show(function () use ($ao) { $ao[[]] = 1; });
    show(function () use ($ao) { $ao[new stdClass] = 1; });
    show(function () use ($ao) { $ao[] = 'pushed'; return $ao->count(); });
    var_dump($ao->getArrayCopy());
    show(function () use ($ao) { $ao[] = 'no room'; });
    foreach (keys() as $k) {
        show(fn() => isset($ao[$k]));
        show(fn() => empty($ao[$k]));
        show(fn() => $ao->offsetExists($k));
    }
    show(fn() => isset($ao[[]]));
    show(fn() => empty($ao[new stdClass]));
    show(fn() => isset($ao['nope']));
    show(fn() => empty($ao[99]));
}

echo "-- values of isset and empty\n";
$vals = new ArrayObject([null, false, 0, 0.0, '', '0', [], 'x', 1, 0.5, [0], new stdClass, NAN, '0.0', ' ']);
for ($i = 0; $i < 16; $i++) {
    echo $i, ': ';
    var_dump(isset($vals[$i]), empty($vals[$i]), $vals->offsetExists($i));
}
$fv = SplFixedArray::fromArray([null, false, 0, 0.0, '', '0', [], 'x', 1, 0.5, [0], new stdClass, NAN]);
for ($i = -1; $i < 14; $i++) {
    echo $i, ': ';
    var_dump(isset($fv[$i]), empty($fv[$i]));
    show(fn() => $fv->offsetExists($i));
}

echo "-- references in the array\n";
$src = ['r' => 1, 's' => 2, 'n' => null];
$ref = &$src['r']; $nref = &$src['n'];
$ao = new ArrayObject($src);
$ao['r'] = 10;
var_dump($ref, $ao['r'], isset($ao['r']), isset($ao['n']), empty($ao['r']), $ao->offsetExists('n'));
$v = 'bound';
$ao['b'] = &$v; $v = 'changed';
var_dump($ao['b']);
$ao['b'] = 'through';
var_dump($v);
$w = 5; $rw = &$w;
$ao['w'] = $rw; $rw = 6;
var_dump($ao['w']);
$ao->offsetSet('w2', $rw); $rw = 7;
var_dump($ao->offsetGet('w2'));

echo "-- the array is shared, wrapped or the object itself\n";
$plain = [1, 2, 3];
$ao = new ArrayObject($plain);
$ao[0] = 'changed'; $ao[] = 'more';
var_dump($plain, count($ao));
$copy = $ao->getArrayCopy();
$ao[1] = 'after copy';
var_dump($copy[1], $ao[1]);
$inner = new ArrayObject(['i' => 1]);
$outer = new ArrayObject($inner);
$outer['o'] = 2; $outer['i'] = 3;
var_dump($inner->getArrayCopy(), isset($outer['o']), isset($inner['o']), empty($outer['zz']));
show(function () use ($outer) { $outer[] = 1; return count($outer); });
show(fn() => $outer->append(1));
class Selfish extends ArrayObject { public $p = 'prop'; }
$s = new Selfish([], ArrayObject::ARRAY_AS_PROPS);
$s['q'] = 1; $s->r = 2;
var_dump(isset($s['q']), isset($s['r']), isset($s['p']), $s['r'], count($s));

echo "-- user methods stand in the way\n";
class Logged extends ArrayObject {
    function offsetSet($k, $v): void { echo "set(", var_export($k, true), ")\n"; parent::offsetSet($k, $v); }
    function offsetExists($k): bool { echo "exists(", var_export($k, true), ")\n"; return parent::offsetExists($k); }
    function offsetGet($k): mixed { echo "get(", var_export($k, true), ")\n"; return parent::offsetGet($k); }
}
$l = new Logged(['a' => 0]);
$l['b'] = 1; $l[] = 2; $l->append(3);
var_dump(isset($l['a']), empty($l['a']), isset($l['zz']), empty($l['zz']), $l['b'], $l->offsetExists('a'));
class OnlyGet extends ArrayIterator {
    function offsetGet($k): mixed { echo "get(", var_export($k, true), ")\n"; return 'G'; }
}
$g = new OnlyGet(['a' => 0, 'n' => null]);
var_dump(isset($g['a']), empty($g['a']), isset($g['n']), empty($g['zz']), $g['a']);
$g['c'] = 1; $g->append(2);
var_dump($g->count());
class Plain extends ArrayObject {}
$p = new Plain();
$p['a'] = 1; $p[] = 2; $p->append(3); $p->offsetSet('z', 4);
var_dump(isset($p['a']), empty($p[0]), $p->offsetExists(1), $p->offsetGet('z'), $p->getArrayCopy());

echo "-- stores during a sort\n";
$ao = new ArrayObject([3, 1, 2]);
show(function () use ($ao) {
    $ao->uasort(function ($a, $b) use ($ao) { $ao[9] = 1; return $a <=> $b; });
});
show(function () use ($ao) {
    $ao->uasort(function ($a, $b) use ($ao) { $ao->offsetSet(9, 1); return $a <=> $b; });
});
show(function () use ($ao) {
    $ao->uasort(function ($a, $b) use ($ao) { $ao[] = 1; return $a <=> $b; });
});
show(function () use ($ao) {
    $ao->uasort(function ($a, $b) use ($ao) { return isset($ao[0]) ? $a <=> $b : 0; });
    return implode(',', $ao->getArrayCopy());
});

echo "-- what a store lets go\n";
$ao = new ArrayObject();
$ao['d'] = new D('first');
$ao['d'] = new D('second');
echo "replaced\n";
$ao->offsetSet('d', 1);
echo "replaced again\n";
$fa = new SplFixedArray(1);
$fa[0] = new D('fixed'); $fa[0] = null;
echo "cleared\n";
$st = new SplStack();
$st->push(new D('popped'));
$st->pop();
echo "popped\n";
$q = new SplQueue();
$q->enqueue(new D('dequeued'));
$q->dequeue();
echo "dequeued\n";
$h = new SplMinHeap();
$h->insert(1);
$pq = new SplPriorityQueue();
$pq->insert(new D('extracted'), 1);
$pq->extract();
echo "extracted\n";

echo "-- argument counts and names\n";
$ao = new ArrayObject(['a' => 1]);
show(fn() => $ao->offsetGet());
show(fn() => $ao->offsetGet('a', 2));
show(fn() => $ao->offsetGet(key: 'a'));
show(fn() => $ao->offsetSet('a'));
show(fn() => $ao->offsetSet('a', 2, 3));
show(fn() => $ao->offsetSet(value: 5, key: 'n'));
show(fn() => $ao->offsetExists());
show(fn() => $ao->offsetExists('a', 'b'));
show(fn() => $ao->append());
show(fn() => $ao->append(1, 2));
show(fn() => $ao->offsetSet(null, 'appended'));
var_dump($ao->getArrayCopy());
$it = new ArrayIterator([1, 2]);
show(fn() => $it->next(1));
show(fn() => $it->rewind(1));
$st = new SplStack();
show(fn() => $st->push());
show(fn() => $st->push(1, 2));
show(fn() => $st->pop(1));
show(fn() => $st->push(value: 'named'));
show(fn() => $st->pop());
$pq = new SplPriorityQueue();
show(fn() => $pq->insert(1));
show(fn() => $pq->insert(1, 2, 3));
show(fn() => $pq->insert(priority: 3, value: 'named'));
show(fn() => $pq->extract(1));
show(fn() => $pq->extract());
$os = new SplObjectStorage();
show(fn() => $os->offsetGet());
show(fn() => $os->offsetExists(1));
show(fn() => $os->offsetGet('x'));

echo "-- iterator steps\n";
$it = new ArrayIterator(['a' => 1, 'b' => 2, 'c' => 3]);
$it->next();
var_dump($it->key());
$it->rewind();
for (; $it->valid(); $it->next()) {
    echo $it->key(), '=', $it->current(), "\n";
    if ($it->key() === 'b') { $it['d'] = 4; }
}
$it->next(); $it->next();
var_dump($it->valid(), $it->key(), $it->current());
$it->rewind();
var_dump($it->key());
$arr = ['x' => 1, 'y' => 2];
$it = new ArrayIterator($arr);
$it->next();
var_dump($it->key());
$it2 = clone $it;
$it2->next(); $it->rewind();
var_dump($it->key(), $it2->valid());
$it = new ArrayIterator(new ArrayObject(['p' => 1, 'q' => 2]));
$it->next();
var_dump($it->key());
$it->rewind();
var_dump($it->key());
$rit = new RecursiveArrayIterator([1, [2, 3]]);
$rit->next();
var_dump($rit->hasChildren(), $rit->key());
$it = new ArrayIterator([1, 2, 3]);
foreach ($it as $k => $v) { if ($k === 0) { $it->next(); } echo $k, ' '; }
echo "\n";

echo "-- fixed array stores\n";
$fa = new SplFixedArray(3);
foreach ([0, 2, 3, -1, '1', '01', 'x', 1.9, true, null, [], new stdClass] as $k) {
    show(function () use ($fa, $k) { $fa[$k] = 'v'; return 'stored'; });
    show(fn() => $fa->offsetSet($k, 'm'));
}
show(function () use ($fa) { $fa[] = 1; });
var_dump($fa->toArray());
class LoggedFixed extends SplFixedArray {
    function offsetSet($i, $v): void { echo "set($i)\n"; parent::offsetSet($i, $v); }
    function offsetExists($i): bool { echo "exists($i)\n"; return parent::offsetExists($i); }
}
$lf = new LoggedFixed(2);
$lf[0] = 1; $lf->offsetSet(1, 2);
var_dump(isset($lf[0]), empty($lf[1]), $lf->offsetExists(0), $lf->toArray());
$x = 1; $rx = &$x;
$fa[0] = $rx; $rx = 2;
var_dump($fa[0]);

echo "-- lists\n";
foreach ([new SplDoublyLinkedList(), new SplQueue(), new SplStack()] as $list) {
    echo get_class($list), "\n";
    show(fn() => $list->pop());
    show(fn() => $list->shift());
    $list->push(1); $list->push('two'); $list->unshift(0); $list->push([3]);
    if ($list instanceof SplQueue) { $list->enqueue('queued'); show(fn() => $list->dequeue()); }
    var_dump(count($list), $list->top(), $list->bottom());
    foreach ($list as $k => $v) { echo $k, '=', is_array($v) ? 'array' : $v, ' '; }
    echo "\n";
    show(fn() => $list->pop());
    show(fn() => $list->shift());
    show(fn() => $list->pop());
    show(fn() => $list->shift());
    show(fn() => $list->pop());
    show(fn() => $list->shift());
    show(fn() => $list->isEmpty());
}
$a = 1; $ra = &$a;
$list = new SplDoublyLinkedList();
$list->push($ra); $ra = 2;
var_dump($list->pop());
class CountedStack extends SplStack {
    public $n = 0;
    function push($v): void { $this->n++; parent::push($v); }
}
$cs = new CountedStack();
$cs->push(1); $cs->push(2);
var_dump($cs->n, $cs->pop(), $cs->pop());
$list = new SplDoublyLinkedList();
$list->setIteratorMode(SplDoublyLinkedList::IT_MODE_DELETE);
$list->push(1); $list->push(2); $list->push(3);
foreach ($list as $v) { echo $v; if ($v === 1) { $list->push(4); } }
echo ' ', count($list), "\n";

echo "-- heaps\n";
$seq = [5, 3, 9, 1, 7, 3, 8, 2, 9, 0, -4, 6, 5, 5, 11, -4];
foreach ([new SplMinHeap(), new SplMaxHeap()] as $h) {
    foreach ($seq as $n) { var_dump($h->insert($n)); }
    $out = [];
    while (!$h->isEmpty()) { $out[] = $h->top() === $h->extract() ? 'same' : 'differs'; }
    echo implode(',', array_unique($out)), "\n";
    foreach ($seq as $n) { $h->insert($n); }
    $out = [];
    for ($i = 0; $i < 6; $i++) { $out[] = $h->extract(); }
    $h->insert(4); $h->insert(100); $h->insert(-100);
    while ($h->valid()) { $out[] = $h->extract(); }
    echo implode(',', $out), "\n";
    show(fn() => $h->extract());
    foreach ([3, 1.5, '2', 'abc', null, true, [1], 2] as $m) { $h->insert($m); }
    $out = [];
    while (count($h)) { $out[] = json_encode($h->extract()); }
    echo implode(',', $out), "\n";
}
foreach ([SplPriorityQueue::EXTR_DATA, SplPriorityQueue::EXTR_PRIORITY, SplPriorityQueue::EXTR_BOTH] as $flags) {
    $pq = new SplPriorityQueue();
    $pq->setExtractFlags($flags);
    foreach ($seq as $i => $n) { $pq->insert("d$i", $n); }
    $out = [];
    for ($i = 0; $i < 5; $i++) { $out[] = json_encode($pq->extract()); }
    $pq->insert('late', 5); $pq->insert('float', 5.5); $pq->insert('str', '4'); $pq->insert('arr', [1, 2]);
    while ($pq->valid()) { $out[] = json_encode($pq->extract()); }
    echo implode(' ', $out), "\n";
    show(fn() => $pq->extract());
}
$pq = new SplPriorityQueue();
for ($i = 0; $i < 40; $i++) { $pq->insert($i, $i % 3); }
$out = [];
while (!$pq->isEmpty()) { $out[] = $pq->extract(); }
echo implode(',', $out), "\n";
class Reversed extends SplPriorityQueue {
    function compare($a, $b): int { return $b <=> $a; }
}
$r = new Reversed();
foreach ($seq as $i => $n) { $r->insert($i, $n); }
$out = [];
while (!$r->isEmpty()) { $out[] = $r->extract(); }
echo implode(',', $out), "\n";
class ByLength extends SplHeap {
    protected function compare($a, $b): int { return strlen((string) $a) <=> strlen((string) $b); }
}
$bl = new ByLength();
foreach ([1, 100, 22, 4444, 7] as $n) { $bl->insert($n); }
$out = [];
while (!$bl->isEmpty()) { $out[] = $bl->extract(); }
echo implode(',', $out), "\n";
class Throwing extends SplMinHeap {
    public $throw = false;
    protected function compare($a, $b): int { if ($this->throw) { throw new Exception('no order'); } return parent::compare($a, $b); }
}
$t = new Throwing();
$t->insert(1); $t->insert(2);
$t->throw = true;
show(fn() => $t->insert(0));
$t->throw = false;
show(fn() => $t->insert(5));
show(fn() => $t->extract());
show(fn() => $t->isCorrupted());
$t->recoverFromCorruption();
show(fn() => $t->insert(5));
show(fn() => count($t));
class PlainHeap extends SplMinHeap {}
$ph = new PlainHeap();
foreach ($seq as $n) { $ph->insert($n); }
$out = [];
while (!$ph->isEmpty()) { $out[] = $ph->extract(); }
echo implode(',', $out), "\n";

echo "-- object storage\n";
$os = new SplObjectStorage();
$o1 = new stdClass; $o2 = new stdClass; $o3 = new stdClass;
$os[$o1] = 'one'; $os[$o2] = null; $os[$o3] = 0;
foreach ([$o1, $o2, $o3, new stdClass] as $o) {
    show(fn() => isset($os[$o]));
    show(fn() => empty($os[$o]));
    show(fn() => $os->offsetExists($o));
    show(fn() => $os[$o]);
    show(fn() => $os->offsetGet($o));
}
show(fn() => isset($os['str']));
show(fn() => $os['str']);
show(fn() => $os[1]);
$data = new ArrayObject([1]);
$os[$o1] = $data;
var_dump($os[$o1] === $data, empty($os[$o1]));
class Hashed extends SplObjectStorage {
    function getHash($o): string { echo "hash\n"; return get_class($o); }
}
$hs = new Hashed();
$hs[$o1] = 'std';
var_dump(isset($hs[$o2]), $hs[$o3], $hs->offsetExists(new stdClass), $hs->offsetGet(new stdClass), count($hs));
class Guarded extends SplObjectStorage {
    function offsetExists($o): bool { echo "exists\n"; return parent::offsetExists($o); }
}
$gs = new Guarded();
$gs[$o1] = 'g';
var_dump(isset($gs[$o1]), empty($gs[$o1]), $gs[$o1], $gs->offsetGet($o1));

echo "-- reads\n";
$ao = new ArrayObject(['a' => 1, 'n' => null, 'arr' => ['y' => 2], 5 => 'five']);
$alias = &$ao;
var_dump($alias['a'], $ao['arr']['y'], (new ArrayObject([7]))[0], $ao['n'] ?? 'dflt', $ao['zz'] ?? 'dflt', $ao['5'], $ao[5.0]);
[$l0, $l1] = new ArrayObject(['x', 'y']);
['a' => $la] = $ao;
var_dump($l0, $l1, $la);
show(fn() => $ao[$undefined]);
show(function () use ($ao) { $ao[$undefK] = 1; return count($ao); });
show(function () use ($ao) { $ao['u'] = $undefV; return $ao['u']; });
show(fn() => isset($ao[$undefined]));
show(fn() => $ao['zz']);
show(fn() => $ao[1.5]);
$fa = SplFixedArray::fromArray([1, null, 'x']);
var_dump($fa[0], $fa[1], $fa['2'], $fa[1] ?? 'dflt');
show(fn() => $fa[3]);
$os = new SplObjectStorage(); $ok = new stdClass; $os[$ok] = ['data'];
$osAlias = &$os;
var_dump($osAlias[$ok], $os[$ok][0], $os[$ok] ?? 'dflt', $os[new stdClass] ?? 'dflt');
$r = 0;
for ($i = 0; $i < 3; $i++) { $r += $ao['a'] + $fa[0] + strlen($ao[5]) + count($os[$ok]); }
var_dump($r);

echo "-- the same sites, many times\n";
$ao = new ArrayObject(); $fa = new SplFixedArray(8); $st = new SplStack(); $q = new SplQueue();
$h = new SplMinHeap(); $pq = new SplPriorityQueue(); $it = new ArrayIterator(range(0, 9));
$os = new SplObjectStorage(); $os[$o1] = 3;
$sum = 0;
for ($i = 0; $i < 3000; $i++) {
    $ao[$i & 15] = $i; $ao['k' . ($i & 3)] = $i; $ao->offsetSet('m', $i);
    if (isset($ao[$i & 31])) { $sum += $ao[$i & 31]; }
    if (!empty($ao['k0'])) { $sum++; }
    if ($ao->offsetExists('m')) { $sum += $ao->offsetGet('m'); }
    $fa[$i & 7] = $i; $fa->offsetSet(($i + 1) & 7, 1);
    if (isset($fa[$i & 7])) { $sum += $fa[$i & 7] + $fa->offsetGet(($i + 1) & 7); }
    $st->push($i); $st->push($i + 1); $sum += $st->pop();
    $q->enqueue($i); $q->enqueue($i); $sum += $q->dequeue();
    $h->insert($i ^ 0x55); $h->insert($i); $sum += $h->extract();
    $pq->insert($i, $i % 7); $pq->insert(-$i, $i % 5); $sum += $pq->extract();
    if (!$it->valid()) { $it->rewind(); }
    $sum += $it->current(); $it->next();
    if (isset($os[$o1])) { $sum += $os[$o1] + (int) $os->offsetExists($o2); }
}
var_dump($sum, count($ao), count($st), count($q), count($h), count($pq));
echo "done\n";
