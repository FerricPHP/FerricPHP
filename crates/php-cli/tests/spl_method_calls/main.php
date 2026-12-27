<?php
// SPL method calls: the name an argument error shows, arguments handed on
// as passed or collected, and the methods the handler treats apart.

function show(callable $f): void {
    try {
        $r = $f();
        echo is_scalar($r) || $r === null ? var_export($r, true) : get_debug_type($r), "\n";
    } catch (Throwable $e) {
        echo get_class($e), ': ', $e->getMessage(), "\n";
    }
}

echo "-- heap names\n";
$h = new SplMinHeap(); $x = new SplMaxHeap(); $pq = new SplPriorityQueue();
foreach ([$h, $x, $pq] as $o) {
    foreach (['count', 'isEmpty', 'extract', 'top', 'recoverFromCorruption', 'isCorrupted',
              'key', 'next', 'valid', 'rewind', 'current', '__debugInfo', '__serialize'] as $m) {
        show(fn() => $o->$m(1));
    }
    show(fn() => $o->insert());
    show(fn() => $o->__unserialize());
}
show(fn() => $pq->getExtractFlags(1));
show(fn() => $pq->setExtractFlags());
show(fn() => $pq->insert(1));
show(fn() => $h->compare(1));
show(fn() => $pq->compare(1));
show(fn() => $h->compare(1, 2));
show(fn() => $x->compare(1, 2));
for ($i = 0; $i < 3; $i++) { $h->insert(3 - $i); $pq->insert("v$i", $i); }
show(fn() => $h->extract());
show(fn() => $h->top());
show(fn() => $pq->extract());
show(fn() => $h->count());
show(fn() => $pq->count());

echo "-- array names\n";
$ao = new ArrayObject([1, 2, 'k' => 3]);
$it = new ArrayIterator([1, 2]);
$rit = new RecursiveArrayIterator([[1], 2]);
foreach ([$ao, $it, $rit] as $o) {
    show(fn() => $o->offsetGet());
    show(fn() => $o->offsetSet(1));
    show(fn() => $o->offsetExists());
    show(fn() => $o->offsetUnset());
    show(fn() => $o->count(1, 2));
    show(fn() => $o->getArrayCopy(1));
    show(fn() => $o->append());
    show(fn() => $o->getFlags(1));
    show(fn() => $o->setFlags());
    show(fn() => $o->uasort());
    show(fn() => $o->offsetGet(1));
    show(fn() => $o->offsetGet('nope'));
    show(fn() => $o->offsetExists(0));
    show(fn() => $o->count());
}
show(fn() => $rit->hasChildren(1));
show(fn() => $rit->getChildren(1));
show(fn() => $rit->hasChildren());
show(fn() => $it->seek());
show(fn() => $it->seek(9));
show(fn() => $ao->exchangeArray());
show(fn() => $ao->setIteratorClass());
show(fn() => $ao->getIterator(1));

echo "-- other classes\n";
$fa = new SplFixedArray(2); $l = new SplDoublyLinkedList(); $q = new SplQueue(); $st = new SplStack();
$os = new SplObjectStorage();
show(fn() => $fa->offsetGet());
show(fn() => $fa->offsetGet(5));
show(fn() => $fa->setSize());
show(fn() => $fa->getSize(1));
show(fn() => $l->push());
show(fn() => $l->pop(1));
show(fn() => $q->enqueue());
show(fn() => $q->dequeue(1));
show(fn() => $q->dequeue());
show(fn() => $st->top());
show(fn() => $os->offsetExists());
show(fn() => $os->count(1, 2, 3));
show(fn() => $os->getHash());
show(fn() => (new ArrayIterator([]))->current(1));
show(fn() => (new LimitIterator(new ArrayIterator([1, 2, 3]), 1))->getPosition(1));
show(fn() => (new CachingIterator(new ArrayIterator([1])))->hasNext(1));

echo "-- arguments as passed\n";
$a = [1, 2];
$ao->offsetSet('x', $a);
$a[] = 3;
var_dump($ao['x'], $a);
$s = 'str';
$ao->offsetSet('s', $s);
$s .= '!';
var_dump($ao->offsetGet('s'), $s);
$obj = new stdClass;
$os[$obj] = 'data';
var_dump($os->offsetGet($obj), $os->offsetExists($obj), count($os));
$l->push('a'); $l->push('b'); $l->unshift('z');
var_dump($l->offsetGet(0), $l->pop(), $l->shift(), $l->count());
$q->enqueue(1); $q->enqueue(2);
var_dump($q->dequeue(), $q->count());
$fa[0] = 'f0';
var_dump($fa->offsetGet(0), $fa->offsetExists(1), $fa->getSize());

echo "-- named and skipped arguments\n";
$n = new ArrayObject(iteratorClass: 'RecursiveArrayIterator');
var_dump($n->getFlags(), $n->getIteratorClass(), count($n));
$n = new ArrayObject(array: ['b' => 1, 'a' => 2], iteratorClass: 'ArrayIterator');
var_dump($n->getArrayCopy(), $n->getFlags());
$n = new ArrayObject(['p' => 1], flags: ArrayObject::ARRAY_AS_PROPS);
var_dump($n->p, $n->getFlags());
show(fn() => new ArrayObject(nope: 1));
$li = new LimitIterator(new ArrayIterator([1, 2, 3, 4]), limit: 2);
var_dump(iterator_to_array($li, false));
$ci = new CachingIterator(new ArrayIterator(['a', 'b']), flags: CachingIterator::FULL_CACHE);
foreach ($ci as $v) {}
var_dump($ci->getCache());
$ri = new RegexIterator(new ArrayIterator(['apple', 'bob', 'avocado']), '/^a/', flags: 0);
var_dump(iterator_to_array($ri));
$pq2 = new SplPriorityQueue();
$pq2->setExtractFlags(flags: SplPriorityQueue::EXTR_BOTH);
$pq2->insert(priority: 5, value: 'named');
var_dump($pq2->extract());
show(fn() => $ao->offsetSet(value: 1));
show(fn() => $ao->offsetSet(key: 'named', value: 7));
var_dump($ao['named']);

echo "-- methods treated apart\n";
$sorted = new ArrayObject(['b' => 2, 'a' => 3, 'c' => 1]);
$sorted->asort(); var_dump($sorted->getArrayCopy());
$sorted->ksort(); var_dump(array_keys($sorted->getArrayCopy()));
$sorted->uasort(fn($p, $q) => $q <=> $p); var_dump($sorted->getArrayCopy());
$sorted->uksort('strcmp'); var_dump(array_keys($sorted->getArrayCopy()));
show(fn() => $sorted->asort(1, 2));
show(fn() => $sorted->uasort('no_such_function'));
$fa2 = SplFixedArray::fromArray([10, 20]);
show(function () use ($fa2) { $r = &$fa2[]; return 'no error'; });
show(fn() => $fa2->offsetGet(null));
show(fn() => $fa2->offsetGet(1));
foreach ($fa2->getIterator() as $k => $v) { echo "$k=$v\n"; }
show(fn() => $fa2->getIterator(1));
class Agg implements IteratorAggregate {
    function getIterator(): Iterator { return new ArrayIterator(['x' => 1, 'y' => 2]); }
}
$ii = new IteratorIterator(new Agg);
var_dump(iterator_to_array($ii), get_class($ii->getInnerIterator()));
show(fn() => new IteratorIterator(new Agg, 'NoSuchClass'));
show(fn() => new IteratorIterator());
function keep_even($v) { return $v % 2 == 0; }
$cf = new CallbackFilterIterator(new ArrayIterator([1, 2, 3, 4]), 'keep_even');
var_dump(iterator_to_array($cf, false));
$cf = new CallbackFilterIterator(new ArrayIterator([1, 2, 3, 4]), fn($v, $k) => $k > 1);
var_dump(iterator_to_array($cf, false));
show(fn() => new CallbackFilterIterator(new ArrayIterator([1]), 'no_such_function'));
show(fn() => new CallbackFilterIterator(new ArrayIterator([1])));
$rc = new RecursiveCallbackFilterIterator(new RecursiveArrayIterator([1, [2, 3], 4]), fn($v) => is_array($v) || $v > 1);
var_dump(iterator_to_array(new RecursiveIteratorIterator($rc), false));
$ser = new ArrayObject([1, 'k' => [2]]);
$copy = new ArrayObject();
$copy->unserialize($ser->serialize());
var_dump($copy->getArrayCopy());
show(fn() => $copy->unserialize());
show(fn() => $copy->unserialize('garbage'));
$dl = new SplDoublyLinkedList(); $dl->push(1); $dl->push('two');
$dl2 = new SplDoublyLinkedList(); $dl2->unserialize($dl->serialize());
var_dump($dl2->count(), $dl2->top());
$os2 = new SplObjectStorage(); $os2->unserialize($os->serialize());
var_dump(count($os2));

echo "-- subclasses\n";
class Bag extends ArrayObject {
    public array $log = [];
    function offsetGet(mixed $key): mixed { $this->log[] = "get:$key"; return parent::offsetGet($key); }
    function offsetSet(mixed $key, mixed $value): void { $this->log[] = "set:$key"; parent::offsetSet($key, $value); }
    function count(): int { return parent::count() + 100; }
}
$bag = new Bag(['a' => 1]);
$bag['b'] = 2;
$bag->offsetSet('c', 3);
var_dump($bag['a'], $bag->offsetGet('b'), count($bag), $bag->count(), $bag->log);
show(fn() => $bag->offsetGet());
class Heap2 extends SplMinHeap {
    protected function compare(mixed $value1, mixed $value2): int { return parent::compare($value2, $value1); }
}
$h2 = new Heap2(); foreach ([2, 9, 4] as $v) { $h2->insert($v); }
var_dump($h2->extract(), $h2->top(), count($h2));
show(fn() => $h2->insert());
class Stack2 extends SplStack {
    function push(mixed $value): void { parent::push(strtoupper($value)); }
}
$s2 = new Stack2(); $s2->push('a'); $s2->push('b');
var_dump($s2->pop(), $s2->top(), $s2->count());

echo "-- the same site, different methods\n";
foreach (['count', 'getFlags', 'getArrayCopy', 'count', 'getIteratorClass'] as $m) {
    show(fn() => $ao->$m());
}
foreach ([$ao, $it, $fa, $l, $os, $h, $pq] as $o) {
    show(fn() => $o->count());
    show(fn() => $o->count(1));
}

echo "-- array access, read\n";
$arr = ['zero', 'k' => 'kv', 5 => 'five', '7' => 'seven', '01' => 'lead', 'arr' => [1, 2], 'n' => null];
$ref = 'r0';
$arr['ref'] = &$ref;
$objs = [new ArrayObject($arr), new ArrayIterator($arr), new RecursiveArrayIterator($arr)];
foreach ($objs as $o) {
    var_dump($o[0], $o['k'], $o[5], $o['5'], $o[7], $o['7'], $o['01'], $o['arr'][1], $o['n'], $o['ref']);
    $copy = $o['arr'];
    $copy[] = 3;
    var_dump(count($o['arr']), count($copy));
    $got = $o['ref'];
    $ref = 'r1';
    var_dump($got, $o['ref']);
    $ref = 'r0';
    var_dump($o['missing']);
    var_dump($o[99]);
    var_dump($o[1.0], $o[true], $o[false]);
    show(fn() => $o[[]]);
    show(fn() => $o[new stdClass]);
    var_dump(isset($o['k']), isset($o['missing']), isset($o['n']), empty($o['n']), $o['missing'] ?? 'dflt');
}
$wrapped = new ArrayObject((object) ['prop' => 'pv', 'num' => 4]);
var_dump($wrapped['prop'], $wrapped['num']);
var_dump($wrapped['none']);
$props = new ArrayObject(['a' => 1], ArrayObject::ARRAY_AS_PROPS);
var_dump($props['a'], $props->a);
class Plain extends ArrayObject {}
class Selfish extends ArrayObject {
    public $own = 'mine';
    function __construct() { parent::__construct($this); }
}
$plain = new Plain(['x' => 'px']);
$selfish = new Selfish();
var_dump($plain['x'], $selfish['own'], $bag['a'], $bag->log);
var_dump($plain['nope']);
$outer = new ArrayObject(new ArrayObject(['in' => 'inner']));
var_dump($outer['in']);
$counter = new ArrayObject(['n' => 1]);
$counter['n']++;
$counter['n'] += 10;
$counter['list'][] = 'pushed';
var_dump($counter['n'], $counter['list']);

$fx = SplFixedArray::fromArray(['f0', null, [1, 2]]);
var_dump($fx[0], $fx[1], $fx[2][1]);
show(fn() => $fx[3]);
show(fn() => $fx[-1]);
show(fn() => $fx['1']);
show(fn() => $fx['x']);
show(fn() => $fx[1.5]);
show(fn() => $fx[true]);
class Fixed2 extends SplFixedArray {
    function offsetGet($index): mixed { return 'via method ' . parent::offsetGet($index); }
}
$f2 = new Fixed2(2); $f2[0] = 'e0';
var_dump($f2[0]);
$os3 = new SplObjectStorage(); $ko = new stdClass; $os3[$ko] = 'info';
var_dump($os3[$ko]);
show(fn() => $os3[new stdClass]);
$dll = new SplDoublyLinkedList(); $dll->push('d0'); $dll->push('d1');
var_dump($dll[0], $dll[1]);
show(fn() => $dll[2]);
$sum = 0;
foreach ([$objs[0], $objs[1], $fx, $dll, $objs[2]] as $o) {
    for ($i = 0; $i < 3; $i++) { $sum += strlen((string) $o[0]); }
}
var_dump($sum);
echo "done\n";
