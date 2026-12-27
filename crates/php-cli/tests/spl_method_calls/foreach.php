<?php
// foreach over SPL objects: the steps their state answers alone, and
// every case next to them that has to take the general way.
function t(string $name): void { echo "--- $name\n"; }
function show(iterable $it): void { foreach ($it as $k => $v) { echo "  ", var_export($k, true), " => ", is_object($v) ? get_class($v) . (isset($v->n) ? "#{$v->n}" : "") : var_export($v, true), "\n"; } }
class D { function __construct(public $n) {} function __destruct() { echo "  ~D{$this->n}\n"; } }
function o(int $n): stdClass { $x = new stdClass; $x->n = $n; return $x; }

t('ArrayObject by value, keys, empty');
$ao = new ArrayObject([10, 'a' => 20, 5 => 30, '7' => 40, null, 1.5, true, [1, 2]]);
show($ao);
foreach ($ao as $v) { echo "  ", json_encode($v), "\n"; }
show(new ArrayObject());
show(new ArrayObject([]));
foreach (new ArrayObject([]) as $v) { echo "never\n"; }

t('ArrayObject by reference');
$ao = new ArrayObject([1, 2, 3]);
foreach ($ao as $k => &$v) { $v *= 10; }
unset($v);
var_dump($ao->getArrayCopy());
$src = [1, 2, 3];
$ao = new ArrayObject($src);
foreach ($ao as &$v) { $v++; }
unset($v);
var_dump($src, $ao->getArrayCopy());

t('ArrayObject: elements that are references');
$x = 1; $arr = [&$x, 2];
$ao = new ArrayObject($arr);
foreach ($ao as $k => $v) { $v = 'changed'; }
var_dump($x, $ao[0]);
foreach ($ao as $k => $v) { echo "  $k=$v\n"; $x = 99; }
var_dump($ao[0]);

t('ArrayObject: writes during the loop');
$ao = new ArrayObject([1, 2, 3]);
foreach ($ao as $k => $v) { echo "  $k=$v\n"; if ($k === 0) { $ao[] = 4; $ao[1] = 'two'; } if ($k === 1) { unset($ao[2]); } }
var_dump(count($ao));
$ao = new ArrayObject(['a' => 1, 'b' => 2, 'c' => 3, 'd' => 4]);
foreach ($ao as $k => $v) { echo "  $k=$v\n"; if ($k === 'a') { unset($ao['a']); } if ($k === 'b') { unset($ao['c']); } }
show($ao);
$ao = new ArrayObject([1, 2, 3]);
foreach ($ao as $k => $v) { echo "  $k=$v\n"; if ($k === 0) { $ao->exchangeArray(['x' => 'X', 'y' => 'Y']); } }
$ao = new ArrayObject([3, 1, 2]);
foreach ($ao as $k => $v) { echo "  $k=$v\n"; if ($k === 0) { $ao->asort(); } }
$ao = new ArrayObject([1, 2]);
$n = 0;
foreach ($ao as $v) { if ($n++ < 5) { $ao[] = $v + 2; } echo "  $v\n"; }

t('ArrayObject: the array shared with a variable');
$src = [1, 2, 3];
$ao = new ArrayObject($src);
foreach ($ao as $k => $v) { $src[] = $v; $ao[$k] = -$v; }
var_dump($src, $ao->getArrayCopy());
$copy = $ao->getArrayCopy();
foreach ($ao as $k => $v) { $copy[$k] = 0; }
var_dump($ao->getArrayCopy() === $copy);

t('ArrayObject: nested loops and loops left early');
$ao = new ArrayObject([1, 2, 3]);
foreach ($ao as $a) { foreach ($ao as $b) { echo "  $a$b"; } echo "\n"; }
foreach ($ao as $a) { if ($a === 2) { break; } }
foreach ($ao as $a) { echo "  again $a\n"; }
$it = $ao->getIterator();
foreach ($it as $a) { if ($a === 2) { break; } }
var_dump($it->key(), $it->current(), $it->valid());
foreach ($it as $a) { foreach ($it as $b) { echo "  $a$b"; } echo "\n"; }
var_dump($it->valid());
foreach ($it as $a) { }
var_dump($it->valid(), $it->key(), $it->current());

t('ArrayIterator');
$it = new ArrayIterator(['x' => 1, 'y' => 2, 3]);
show($it);
foreach ($it as $k => $v) { if ($k === 'x') { $it['z'] = 26; } echo "  $k=$v\n"; }
foreach ($it as $k => &$v) { $v = "<$v>"; }
unset($v);
var_dump($it->getArrayCopy());
$it->next();
foreach ($it as $k => $v) { echo "  $k\n"; break; }
var_dump($it->key());
$it->seek(2);
var_dump($it->current());
foreach ($it as $k => $v) { echo "  $k"; }
echo "\n";
$it = new ArrayIterator([1, 2, 3, 4]);
foreach ($it as $k => $v) { if ($k === 1) { $it->offsetUnset(1); } echo "  $k=$v\n"; }
foreach ($it as $k => $v) { if ($k === 0) { $it->offsetUnset(2); } echo "  $k=$v\n"; }
$it = new ArrayIterator(new ArrayObject([5, 6]));
show($it);
$it2 = new ArrayIterator($it);
show($it2);
$rit = new RecursiveArrayIterator([1, [2, 3], 4]);
foreach ($rit as $k => $v) { echo "  $k:", json_encode($v), $rit->hasChildren() ? ' children' : '', "\n"; }

t('ArrayObject over objects');
class P { public $a = 1; protected $b = 2; private $c = 3; public $d = 4; }
$p = new P;
$ao = new ArrayObject($p);
show($ao);
foreach ($ao as $k => $v) { if ($k === 'a') { $p->e = 5; unset($p->d); } echo "  $k=$v\n"; }
foreach ($ao as $k => &$v) { $v = "$k!"; }
unset($v);
var_dump($p);
$ao = new ArrayObject(['p' => 1, 'q' => 2], ArrayObject::ARRAY_AS_PROPS);
foreach ($ao as $k => $v) { $ao->r = 3; echo "  $k=$v\n"; }
class Self_ extends ArrayObject { public $u = 'U'; protected $hidden = 'H'; public $w = 'W';
    function __construct() { parent::__construct($this); } }
show(new Self_);
$s = new Self_;
foreach ($s as $k => $v) { echo "  $k=$v\n"; $s->added = 'A'; }
class Std extends ArrayObject { public $pub = 'p'; }
$s = new Std([1, 2], ArrayObject::STD_PROP_LIST);
show($s);

t('Subclasses with methods of their own');
class MyIt extends ArrayIterator {
    function current(): mixed { echo "  current()\n"; return strtoupper(parent::current()); }
    function key(): mixed { echo "  key()\n"; return 'k' . parent::key(); }
}
show(new MyIt(['a', 'b']));
foreach (new MyIt(['a', 'b']) as $v) { echo "  $v\n"; }
class MyNext extends ArrayIterator { function next(): void { echo "  next()\n"; parent::next(); parent::next(); } }
show(new MyNext([1, 2, 3, 4, 5]));
class MyValid extends ArrayIterator { function valid(): bool { return parent::valid() && $this->current() < 3; } }
show(new MyValid([1, 2, 3, 4]));
class MyRewind extends ArrayIterator { function rewind(): void { echo "  rewind()\n"; parent::rewind(); $this->next(); } }
show(new MyRewind([1, 2, 3]));
class MyAo extends ArrayObject { function getIterator(): Iterator { echo "  getIterator()\n"; return new ArrayIterator(['mine']); } }
show(new MyAo([1, 2]));
$ao = new ArrayObject(['a', 'b']);
$ao->setIteratorClass('MyIt');
show($ao);
$ao = new ArrayObject([1, 2, 3], 0, 'RecursiveArrayIterator');
show($ao);
class Plain extends ArrayObject { function offsetGet($k): mixed { echo "  never asked\n"; return 0; } }
show(new Plain(['x' => 1]));
class Thrower extends ArrayIterator { function current(): mixed { if (parent::key() === 1) { throw new Exception('at 1'); } return parent::current(); } }
try { foreach (new Thrower([1, 2, 3]) as $k => $v) { echo "  $k=$v\n"; } } catch (Exception $e) { echo "  caught ", $e->getMessage(), "\n"; }

t('Loop variables that are not plain');
$ao = new ArrayObject([[1, 2], [3, 4]]);
foreach ($ao as [$a, $b]) { echo "  $a,$b\n"; }
foreach ($ao as $k => ['0' => $a]) { echo "  $k:$a\n"; }
$obj = new stdClass; $arr = [];
foreach ($ao as $obj->k => $obj->v) { $arr[] = $obj->k; }
var_dump($obj, $arr);
$list = [];
foreach (new ArrayObject(['a' => 1, 'b' => 2]) as $list[] => $v) { }
var_dump($list);
$target = 'T'; $v = &$target;
foreach (new ArrayObject([1, 2]) as $v) { }
unset($v);
var_dump($target);
$kt = 'K'; $k = &$kt;
foreach (new ArrayObject(['kk' => 1]) as $k => $v) { }
unset($k);
var_dump($kt);
function gen() { yield from new ArrayObject([1, 2]); yield from new SplFixedArray(2); $q = new SplQueue; $q[] = 'q'; yield from $q; }
foreach (gen() as $k => $v) { echo "  $k=", var_export($v, true), "\n"; }

t('Destructors and the loop variable');
$ao = new ArrayObject([new D(1), new D(2)]);
foreach ($ao as $k => $v) { echo "  at $k\n"; if ($k === 0) { unset($ao[0]); echo "  unset 0\n"; } }
echo "  after\n";
unset($v);
echo "  loop variable unset\n";
$ao = null;
echo "  gone\n";
foreach (new ArrayObject([new D(3)]) as $v) { echo "  in\n"; }
echo "  out\n";
unset($v);

t('SplFixedArray');
$fa = SplFixedArray::fromArray([1, 'two', null, [4], 5.5]);
show($fa);
show(new SplFixedArray());
show(new SplFixedArray(2));
foreach ($fa as $k => $v) { if ($k === 0) { $fa[1] = 'TWO'; $fa->setSize(3); } echo "  $k=", json_encode($v), "\n"; }
foreach ($fa as $k => $v) { if ($k === 1) { $fa->setSize(6); $fa[5] = 'late'; } echo "  $k=", json_encode($v), "\n"; }
foreach ($fa as $a) { foreach ($fa as $b) { } }
$n = 0;
foreach ($fa as $k => $a) { foreach ($fa as $j => $b) { $n++; } }
var_dump($n);
try { foreach ($fa as &$v) { } } catch (Error $e) { echo "  ", $e->getMessage(), "\n"; }
foreach ($fa as $k => $v) { if ($k === 2) { break; } }
foreach ($fa as $k => $v) { echo "  $k"; }
echo "\n";
$fa = new SplFixedArray(3); $fa[0] = new D(10); $fa[1] = new D(11); $fa[2] = 12;
foreach ($fa as $k => $v) { echo "  at $k\n"; $fa[$k] = null; echo "  cleared $k\n"; }
unset($v);
class MyFa extends SplFixedArray { function offsetGet($i): mixed { echo "  never asked\n"; return 0; } }
$m = new MyFa(2); $m[0] = 'a'; $m[1] = 'b';
show($m);
class MyFaIt extends SplFixedArray { function getIterator(): Iterator { echo "  getIterator()\n"; return new ArrayIterator(['own']); } }
show(new MyFaIt(2));
$it = $fa->getIterator();
var_dump(get_class($it), $it->valid(), $it->key());
foreach ($it as $k => $v) { echo "  $k"; }
echo "\n";

t('SplDoublyLinkedList, SplQueue, SplStack');
$l = new SplDoublyLinkedList; foreach ([1, 'b', null, [3]] as $x) { $l->push($x); }
show($l);
$l->setIteratorMode(SplDoublyLinkedList::IT_MODE_LIFO);
show($l);
show(new SplDoublyLinkedList);
$st = new SplStack; $st->push(1); $st->push(2); $st->push(3);
show($st);
$q = new SplQueue; $q->enqueue('a'); $q->enqueue('b'); $q->enqueue('c');
show($q);
foreach ($q as $k => $v) { if ($k === 0) { $q->enqueue('d'); } echo "  $k=$v\n"; }
foreach ($q as $k => $v) { if ($k === 1) { $q->dequeue(); } echo "  $k=$v\n"; }
foreach ($q as $k => $v) { if ($k === 0) { $q->offsetUnset(1); } echo "  $k=$v\n"; }
foreach ($q as $k => $v) { if ($k === 0) { $q->pop(); $q->pop(); } echo "  $k=$v\n"; }
var_dump(count($q));
foreach ($q as $a) { foreach ($q as $b) { echo "  $a$b"; } }
echo "\n";
$q->rewind();
foreach ($q as $v) { }
var_dump($q->valid(), $q->key(), $q->current());
$q = new SplQueue; $q[] = 1; $q[] = 2; $q[] = 3;
$q->next(); $q->next();
foreach ($q as $k => $v) { echo "  $k=$v\n"; break; }
var_dump($q->key());
$q->setIteratorMode(SplDoublyLinkedList::IT_MODE_DELETE);
foreach ($q as $k => $v) { echo "  $k=$v left ", count($q), "\n"; }
var_dump(count($q));
$l = new SplDoublyLinkedList; $l->push(new D(20)); $l->push(new D(21)); $l->push(new D(22));
$l->setIteratorMode(SplDoublyLinkedList::IT_MODE_DELETE);
foreach ($l as $k => $v) { echo "  at $k: {$v->n}, left ", count($l), "\n"; }
echo "  loop done\n";
unset($v);
$l = new SplDoublyLinkedList; $l->push(new D(30)); $l->push(new D(31));
$l->setIteratorMode(SplDoublyLinkedList::IT_MODE_DELETE | SplDoublyLinkedList::IT_MODE_LIFO);
foreach ($l as $k => $v) { echo "  at $k: {$v->n}, left ", count($l), "\n"; }
unset($v);
var_dump(count($l));
$st = new SplStack; $st[] = 1; $st[] = 2;
foreach ($st as $k => $v) { if ($k === 1) { $st[] = 3; } echo "  $k=$v\n"; }
try { foreach ($st as &$v) { } } catch (Error $e) { echo "  ", $e->getMessage(), "\n"; }
class MyList extends SplDoublyLinkedList { function current(): mixed { return '[' . parent::current() . ']'; } }
$m = new MyList; $m->push(1); $m->push(2);
show($m);
class MyList2 extends SplQueue { function offsetGet($i): mixed { echo "  never asked\n"; return 0; } }
$m = new MyList2; $m->push(1);
show($m);

t('SplObjectStorage');
$s = new SplObjectStorage; $a = o(1); $b = o(2); $c = o(3);
$s[$a] = 'A'; $s[$b] = 'B'; $s[$c] = 'C';
show($s);
foreach ($s as $i => $x) { echo "  $i: #{$x->n} = {$s[$x]} key ", $s->key(), " info ", $s->getInfo(), "\n"; }
show(new SplObjectStorage);
foreach ($s as $x) { foreach ($s as $y) { echo "  {$x->n}{$y->n}"; } echo "\n"; }
foreach ($s as $i => $x) { if ($i === 1) { break; } }
var_dump($s->key(), $s->current()->n, $s->valid());
foreach ($s as $i => $x) { }
var_dump($s->key(), $s->valid());
try { $s->current(); } catch (RuntimeException $e) { echo "  ", $e->getMessage(), "\n"; }
foreach ($s as $i => $x) { echo "  $i: #{$x->n}\n"; if ($i === 0) { $s->detach($x); } }
var_dump(count($s));
foreach ($s as $i => $x) { echo "  $i: #{$x->n}\n"; if ($i === 0) { $s->attach(o(4)); $s->attach(o(5)); } }
foreach ($s as $i => $x) { echo "  $i: #{$x->n}\n"; if ($x->n === 4) { unset($s[$c]); } }
foreach ($s as $i => $x) { echo "  $i: #{$x->n}\n"; $s->removeAll($s); }
var_dump(count($s));
$s = new SplObjectStorage; $s[o(1)] = 1; $s[o(2)] = 2;
foreach ($s as $i => $x) { echo "  $i: #{$x->n}\n"; $s->setInfo("info$i"); }
foreach ($s as $x) { echo "  ", $s[$x], "\n"; }
$t = $s;
foreach ($t as $i => $x) { if ($i === 0) { $s = null; $t = null; } echo "  $i: #{$x->n}\n"; }
try { $s = new SplObjectStorage; $s[o(1)] = 1; foreach ($s as &$x) { } } catch (Error $e) { echo "  ", $e->getMessage(), "\n"; }
$s = new SplObjectStorage; $s[new D(40)] = 1; $s[new D(41)] = 2;
foreach ($s as $i => $x) { echo "  at $i\n"; $s->detach($x); echo "  detached\n"; }
unset($x);
echo "  after, ", count($s), "\n";
$s = null;
class MyStorage extends SplObjectStorage {
    function current(): object { echo "  current()\n"; return parent::current(); }
    function next(): void { echo "  next()\n"; parent::next(); }
}
$m = new MyStorage; $m[o(1)] = 1; $m[o(2)] = 2;
show($m);
class MyStorageKey extends SplObjectStorage { function key(): int { return 100 + parent::key(); } }
$m = new MyStorageKey; $m[o(1)] = 1; $m[o(2)] = 2;
show($m);
foreach ($m as $x) { echo "  #{$x->n}\n"; }
class MyStorageValid extends SplObjectStorage { function valid(): bool { return parent::valid() && parent::key() < 1; } }
$m = new MyStorageValid; $m[o(1)] = 1; $m[o(2)] = 2;
show($m);
class MyStorageRewind extends SplObjectStorage { function rewind(): void { parent::rewind(); parent::next(); } }
$m = new MyStorageRewind; $m[o(1)] = 1; $m[o(2)] = 2;
show($m);
class MyStorageHash extends SplObjectStorage { function getHash($o): string { return (string) $o->n; } }
$m = new MyStorageHash; $m[o(7)] = 1; $m[o(7)] = 2; $m[o(8)] = 3;
show($m);
class MyStorageGet extends SplObjectStorage { function offsetGet($o): mixed { echo "  never asked\n"; return 0; } }
$m = new MyStorageGet; $m[o(1)] = 1;
show($m);
$mi = new MultipleIterator(MultipleIterator::MIT_KEYS_ASSOC);
$mi->attachIterator(new ArrayIterator([1, 2]), 'a'); $mi->attachIterator(new ArrayIterator([3, 4]), 'b');
foreach ($mi as $k => $v) { echo "  ", json_encode($k), " => ", json_encode($v), "\n"; }

t('Heaps and priority queues');
$h = new SplMinHeap; foreach ([5, 1, 3] as $x) { $h->insert($x); }
foreach ($h as $k => $v) { echo "  $k=$v left ", count($h), "\n"; }
var_dump(count($h));
$h = new SplMaxHeap; foreach (['b', 'a', 'c'] as $x) { $h->insert($x); }
show($h);
$pq = new SplPriorityQueue; $pq->insert('lo', 1); $pq->insert('hi', 9); $pq->insert('mid', 5);
show($pq);
$pq = new SplPriorityQueue; $pq->setExtractFlags(SplPriorityQueue::EXTR_BOTH); $pq->insert('x', 2); $pq->insert('y', 3);
foreach ($pq as $k => $v) { echo "  $k => ", json_encode($v), "\n"; }
class RevHeap extends SplHeap { protected function compare($a, $b): int { echo "  cmp\n"; return $b <=> $a; } }
$h = new RevHeap; $h->insert(2); $h->insert(1); $h->insert(3);
show($h);
$h = new SplMinHeap; $h->insert(1); $h->insert(2); $h->insert(3);
$once = true;
foreach ($h as $v) { if ($v === 1 && $once) { $once = false; $h->insert(0); $h->insert(9); } echo "  $v\n"; }
try { foreach ($h as &$v) { } } catch (Error $e) { echo "  ", $e->getMessage(), "\n"; }

t('The same iterator walked again');
$it = new ArrayIterator([1, 2, 3]);
foreach ($it as $v) { break; }
$copy = $it->getArrayCopy();
$it[] = 4;
foreach ($it as $k => $v) { echo "  $k=$v"; }
echo "\n";
var_dump(count($copy));
$ao = new ArrayObject(['a' => 1, 'b' => 2]);
$it = $ao->getIterator();
foreach ($it as $k => $v) { echo "  $k=$v"; }
echo "\n";
$ao->exchangeArray(['c' => 3, 'd' => 4, 'e' => 5]);
foreach ($it as $k => $v) { echo "  $k=$v"; }
echo "\n";
$it->next(); $it->rewind(); $it->next();
var_dump($it->key());
foreach ($it as $k => $v) { echo "  $k=$v"; if ($k === 'c') { $ao->exchangeArray([7, 8]); } }
echo "\n";
$holder = new stdClass; $holder->p = 'P'; $holder->q = 'Q';
$ao->exchangeArray($holder);
foreach ($it as $k => $v) { echo "  $k=$v"; }
echo "\n";
foreach ($ao as $k => $v) { echo "  $k=$v"; }
echo "\n";
$ao->exchangeArray([1, 2]);
foreach ($it as $k => $v) { echo "  $k=$v"; }
echo "\n";
foreach ($ao as $k => $v) { echo "  $k=$v"; $ao->exchangeArray($holder); }
echo "\n";
$ao = new ArrayObject([1, 2, 3]);
$its = [$ao->getIterator(), $ao->getIterator()];
foreach ($its[0] as $a) { foreach ($its[1] as $b) { echo "  $a$b"; } }
echo "\n";
$its[0]->seek(2);
foreach ($its[1] as $b) { }
var_dump($its[0]->current(), $its[1]->valid());
unset($ao[2]);
var_dump($its[0]->valid());
foreach ($its[0] as $k => $v) { echo "  $k=$v"; }
echo "\n";
$ao = new ArrayObject([]);
$it = $ao->getIterator();
foreach ($it as $v) { echo "never\n"; }
$ao[] = 'late';
foreach ($it as $k => $v) { echo "  $k=$v\n"; }
$n = null;
$ao = new ArrayObject($n ?? []);
foreach ($ao as $v) { echo "never\n"; }
$empty = new ArrayIterator();
foreach ($empty as $v) { echo "never\n"; }
$empty['x'] = 1;
foreach ($empty as $k => $v) { echo "  $k=$v\n"; }
$fa = SplFixedArray::fromArray([1, 2, 3]);
$fit = $fa->getIterator();
foreach ($fit as $k => $v) { if ($k === 1) { break; } }
foreach ($fit as $k => $v) { echo "  $k=$v"; }
echo "\n";
$q = new SplQueue; $q[] = 'a'; $q[] = 'b'; $q[] = 'c';
foreach ($q as $k => $v) { if ($k === 1) { break; } }
foreach ($q as $k => $v) { echo "  $k=$v"; }
echo "\n";
try { $q->setIteratorMode(SplDoublyLinkedList::IT_MODE_LIFO); } catch (RuntimeException $e) { echo "  ", $e->getMessage(), "\n"; }
$l = new SplDoublyLinkedList; $l[] = 'a'; $l[] = 'b'; $l[] = 'c';
foreach ($l as $k => $v) { if ($k === 1) { break; } }
$l->setIteratorMode(SplDoublyLinkedList::IT_MODE_LIFO);
foreach ($l as $k => $v) { echo "  $k=$v"; }
echo "\n";
$l->setIteratorMode(SplDoublyLinkedList::IT_MODE_FIFO);
foreach ($l as $k => $v) { if ($k === 0) { $l->setIteratorMode(SplDoublyLinkedList::IT_MODE_LIFO); } echo "  $k=$v"; }
echo "\n";
$s = new SplObjectStorage; $s[o(1)] = 1; $s[o(2)] = 2; $s[o(3)] = 3;
foreach ($s as $i => $x) { if ($i === 1) { break; } }
foreach ($s as $i => $x) { echo "  $i=#{$x->n}"; }
echo "\n";
$s->rewind(); $s->next();
foreach ($s as $i => $x) { echo "  $i=#{$x->n}"; break; }
echo "\n";
var_dump($s->key());
$h = new SplMinHeap; $h->insert(2); $h->insert(1);
foreach ($h as $k => $v) { echo "  $k=$v"; break; }
foreach ($h as $k => $v) { echo "  $k=$v"; }
echo "\n";

t('Other ways to walk them');
var_dump(iterator_to_array(new ArrayObject(['a' => 1, 2])), iterator_count(SplFixedArray::fromArray([1, 2, 3])));
$s = new SplObjectStorage; $s[o(1)] = 1; $s[o(2)] = 2;
var_dump(iterator_count($s), count(iterator_to_array($s, false)), $s->valid());
$q = new SplQueue; $q[] = 1; $q[] = 2;
var_dump(iterator_to_array($q), [...$q], [...new ArrayObject([1, 2])], [...$s][1]->n);
echo implode(',', array_map(fn($x) => $x * 2, iterator_to_array(new ArrayIterator([1, 2, 3])))), "\n";
function spread(...$a) { return count($a); }
var_dump(spread(...SplFixedArray::fromArray([1, 2, 3])), spread(...$s));
[$p, $r] = new ArrayObject([1, 2]);
var_dump($p, $r);

t('Exceptions in the body, and long loops');
$ao = new ArrayObject([1, 2, 3]);
try { foreach ($ao as $v) { if ($v === 2) { throw new Exception("stop at $v"); } } } catch (Exception $e) { echo "  ", $e->getMessage(), "\n"; }
foreach ($ao as $v) { echo "  $v"; }
echo "\n";
$big = range(1, 3000);
$sum = 0; foreach (new ArrayObject($big) as $k => $v) { $sum += $v + $k; } var_dump($sum);
$sum = 0; foreach (new ArrayIterator($big) as $v) { $sum += $v; } var_dump($sum);
$sum = 0; foreach (SplFixedArray::fromArray($big) as $k => $v) { $sum += $v - $k; } var_dump($sum);
$q = new SplQueue; foreach ($big as $x) { $q[] = $x; }
$sum = 0; foreach ($q as $k => $v) { $sum += $v + $k; } var_dump($sum);
$s = new SplObjectStorage; foreach ($big as $x) { $s[o($x)] = $x; }
$sum = 0; foreach ($s as $k => $x) { $sum += $x->n + $k; } var_dump($sum);
$h = new SplMinHeap; foreach ($big as $x) { $h->insert($x); }
$sum = 0; foreach ($h as $k => $v) { $sum += $v + $k; } var_dump($sum, count($h));
echo "done\n";
