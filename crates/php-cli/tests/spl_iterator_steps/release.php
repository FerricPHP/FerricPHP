<?php class L { function __construct(public $n) {} function __destruct() { echo "~{$this->n} "; } }
$f = SplFixedArray::fromArray([new L(1), new L(2), new L(3)]); unset($f); echo "fixed\n";
$f = SplFixedArray::fromArray([new L(1), new L(2), new L(3)])->getIterator(); unset($f); echo "fixed it\n";
$f = SplFixedArray::fromArray([new L(1), new L(2), new L(3)]); $f->setSize(1); echo "size\n"; unset($f); echo "\n";
$f = SplFixedArray::fromArray([1, new L(1), new L(2), new L(3)]); $i = $f->getIterator(); unset($f); foreach ($i as $k => $v) if ($k == 1) break; unset($v); unset($i); echo "in loop\n";
$m = new MultipleIterator; $m->attachIterator(new ArrayIterator([new L(1), new L(2)])); $m->attachIterator(new ArrayIterator([new L(3), new L(4)])); unset($m); echo "multi\n";
$m = new MultipleIterator; $m->attachIterator(new ArrayIterator([new L(1), new L(2)])); $m->attachIterator(new ArrayIterator([new L(3), new L(4)])); foreach ($m as $v) break; unset($m); echo "multi loop "; unset($v); echo "\n";
$c = new CachingIterator(new ArrayIterator([new L(1), new L(2), new L(3)]), CachingIterator::FULL_CACHE); foreach ($c as $v) if ($v->n == 2) break; unset($v); echo "caching "; unset($c); echo "\n";
$c = new CallbackFilterIterator(new ArrayIterator([new L(1), new L(2), new L(3)]), fn() => true); foreach ($c as $v) if ($v->n == 2) break; unset($v); echo "filter "; unset($c); echo "\n";
$c = new Next2(new ArrayIterator([new L(1), new L(2), new L(3)])); class Next2 extends IteratorIterator {} foreach ($c as $v) if ($v->n == 2) break; unset($v); echo "itit "; unset($c); echo "\n";
$c = new AppendIterator; $c->append(new ArrayIterator([new L(1), new L(2)])); $c->append(new ArrayIterator([new L(3)])); foreach ($c as $v) if ($v->n == 2) break; unset($v); echo "append "; unset($c); echo "\n";
$s = new SplObjectStorage; $s[new L(1)] = new L(10); $s[new L(2)] = new L(20); unset($s); echo "storage\n";
$l = new SplDoublyLinkedList; foreach ([1, 2, 3] as $n) $l->push(new L($n)); unset($l); echo "list\n"; $h = new SplPriorityQueue; foreach ([1, 3, 2] as $n) $h->insert(new L($n), $n); unset($h); echo "pq\n"; $h = new SplObjectStorage; 
$l = new SplDoublyLinkedList; foreach ([1, 2, 3] as $n) $l->push(new L($n)); $l->rewind(); $l->next(); $c = $l->current(); unset($l); echo "list at 2 "; unset($c); echo "\n";
class Bad extends ArrayIterator { function current(): mixed { throw new Exception('in'); } function key(): string|int|null { throw new Exception('inkey'); } } $m = new MultipleIterator; $m->attachIterator(new Bad([1])); $m->rewind(); foreach (['current', 'key'] as $f) try { $m->$f(); } catch (Exception $e) { echo get_class($e), $e->getMessage(), ' ', get_class($e->getPrevious() ?? $m), ' ', $e->getPrevious()?->getMessage(), "\n"; }
function t($name, $f) { echo "$name: "; $f(); echo "\n"; }
$mk = fn() => SplFixedArray::fromArray([new L(0), new L(1), 5, new L(3)]);
t('array', function () use ($mk) { $f = $mk(); unset($f); });
t('getIterator', function () use ($mk) { $i = $mk()->getIterator(); unset($i); });
t('getIterator walked', function () use ($mk) { $i = $mk()->getIterator(); foreach ($i as $v); unset($v); unset($i); });
t('getIterator walked to 1', function () use ($mk) { $i = $mk()->getIterator(); foreach ($i as $k => $v) if ($k == 1) break; unset($v); unset($i); });
t('II of it', function () use ($mk) { $i = new IteratorIterator($mk()->getIterator()); foreach ($i as $v); unset($v); unset($i); });
t('Regex', function () use ($mk) { $i = new RegexIterator($mk()->getIterator(), '/[1-2]/', RegexIterator::MATCH, RegexIterator::USE_KEY); foreach ($i as $v); unset($v); unset($i); });
t('Caching Regex', function () use ($mk) { $i = new CachingIterator(new RegexIterator($mk()->getIterator(), '/[1-2]/', RegexIterator::MATCH, RegexIterator::USE_KEY), 0); foreach ($i as $v); unset($v); unset($i); });
t('Append Caching Regex', function () use ($mk) { $i = new AppendIterator; $i->append(new CachingIterator(new RegexIterator($mk()->getIterator(), '/[1-2]/', RegexIterator::MATCH, RegexIterator::USE_KEY), 0)); $i->append(new ArrayIterator([7])); foreach ($i as $v); unset($v); unset($i); });
t('Append Caching', function () use ($mk) { $i = new AppendIterator; $i->append(new CachingIterator($mk()->getIterator(), 0)); $i->append(new ArrayIterator([7])); foreach ($i as $v); unset($v); unset($i); });
t('nested in array', function () use ($mk) { $a = [new L('a'), $mk(), new L('b')]; unset($a); });
t('nested fixed', function () use ($mk) { $a = SplFixedArray::fromArray([new L('a'), $mk(), new L('b')]); unset($a); });
t('end of function', function () use ($mk) { $a = $mk(); $b = new L('b'); });
t('list props', function () { $a = new SplDoublyLinkedList; $a->push(new L(1)); $a->push(new L(2)); $a->x = new L('x'); unset($a); });
t('list iter', function () { $a = new SplDoublyLinkedList; $a->push(new L(1)); $a->push(new L(2)); foreach ($a as $v) break; $b = clone $a; unset($a); echo '| '; unset($v); echo '| '; unset($b); });
$S = ['int' => fn() => [new L(0), 5, new L(2)], 'arr' => fn() => [[new L(0)], new L(1)], 'arr last' => fn() => [new L(0), [new L(1)]], 'arr both' => fn() => [[new L(0)], [new L(1)]], 'ref' => function () { $a = [new L(0), new L(1)]; foreach ($a as &$r) break; return $a; }, 'nested two' => fn() => [[new L(0), [new L('0b')]], new ArrayObject([new L(1)]), new L(2)]];
foreach ($S as $n => $mk) { t("$n array", function () use ($mk) { $f = SplFixedArray::fromArray($mk()); unset($f); }); t("$n iter", function () use ($mk) { $f = SplFixedArray::fromArray($mk())->getIterator(); foreach ($f as $v); unset($v); unset($f); }); t("$n list", function () use ($mk) { $f = new SplDoublyLinkedList; foreach ($mk() as $x) $f->push($x); unset($x); unset($f); }); }
