<?php // gc.php: cycles through iterators, collected where C's iterators have a get_gc (not those of a list, a heap, a fixed array or a directory)
class A { public $it; public $o; function __destruct() { echo "d "; } }
class RA extends RecursiveArrayIterator { public $o; } class G extends IteratorIterator { public $o; }
class UI implements Iterator { public $o; function __construct($o) { $this->o = $o; } function rewind(): void {} function valid(): bool { return true; } function current(): mixed { return $this->o; } function key(): mixed { return $this->o; } function next(): void {} }
class Agg implements IteratorAggregate { function __construct(public $o) {} function getIterator(): Iterator { return new ArrayIterator([$this->o]); } }
class DI extends RecursiveDirectoryIterator { public $o; } class FI extends SplFileInfo { public $o; } class T2 extends RecursiveTreeIterator { public $o; }
$d = sys_get_temp_dir() . '/ferric-gc-' . getmypid(); mkdir($d); touch("$d/a");
$mk = [
 'ii(array holds)' => fn($a) => new IteratorIterator(new ArrayIterator([$a])),
 'ii(ii(array holds))' => fn($a) => new IteratorIterator(new IteratorIterator(new ArrayIterator([$a]))),
 'ii(prop)' => function ($a) { $g = new G(new ArrayIterator([1, 2])); $g->o = $a; return new IteratorIterator($g); },
 'limit(cb)' => fn($a) => new LimitIterator(new CallbackFilterIterator(new ArrayIterator([1, 2]), function () use ($a) { return true; }), 0, 5),
 'caching(cb)' => fn($a) => new CachingIterator(new CallbackFilterIterator(new ArrayIterator([1, 2]), function () use ($a) { return true; })),
 'append(cb)' => function ($a) { $p = new AppendIterator; $p->append(new CallbackFilterIterator(new ArrayIterator([1, 2]), function () use ($a) { return true; })); return $p; },
 'rii(array holds)' => fn($a) => new RecursiveIteratorIterator(new RecursiveArrayIterator([1, [$a]], RecursiveArrayIterator::CHILD_ARRAYS_ONLY)),
 'rii(prop)' => function ($a) { $r = new RA([1, [2, 3]]); $r->o = $a; return new RecursiveIteratorIterator($r); },
 'rii(rcb)' => fn($a) => new RecursiveIteratorIterator(new RecursiveCallbackFilterIterator(new RecursiveArrayIterator([1, [2]]), function () use ($a) { return true; })),
 'multi(cb)' => function ($a) { $m = new MultipleIterator; $m->attachIterator(new CallbackFilterIterator(new ArrayIterator([1, 2]), function () use ($a) { return true; })); return $m; },
 'ao(holds)' => fn($a) => new ArrayObject([$a]), 'ao iterator' => fn($a) => (new ArrayObject([$a]))->getIterator(),
 'gen(ii(cb))' => fn($a) => (function () use ($a) { yield from new IteratorIterator(new CallbackFilterIterator(new ArrayIterator([1, 2]), function () use ($a) { return true; })); })(),
 'ii(gen)' => fn($a) => new IteratorIterator((function () use ($a) { yield 1; yield 2; })()),
 'ii(gen value)' => fn($a) => new IteratorIterator((function () use ($a) { while (true) yield $a => $a; })()),
 'ii(user)' => fn($a) => new IteratorIterator(new UI($a)), 'ii(agg)' => fn($a) => new IteratorIterator(new Agg($a)),
 'ii(queue)' => function ($a) { $q = new SplQueue; $q[] = $a; $q[] = 1; return new IteratorIterator($q); },
 'ii(fixed)' => fn($a) => new IteratorIterator(SplFixedArray::fromArray([$a, 1])),
 'ii(heap)' => function ($a) { $q = new SplPriorityQueue; $q->insert($a, 1); $q->insert(1, 2); return new IteratorIterator($q); },
 'ii(storage)' => function ($a) { $q = new SplObjectStorage; $q[$a] = 1; $q[new stdClass] = 2; return new IteratorIterator($q); },
 'ii(rdi)' => function ($a) use ($d) { $q = new DI($d); $q->o = $a; return new IteratorIterator($q); },
 'rii(rdi)' => function ($a) use ($d) { $q = new DI($d, 4096); $q->o = $a; return new RecursiveIteratorIterator($q); },
 'tree' => function ($a) { $t = new T2(new RecursiveArrayIterator([1, [2, 3]])); $t->o = $a; return $t; },
 'rii(agg)' => fn($a) => new RecursiveIteratorIterator(new class($a) implements IteratorAggregate { function __construct(public $o) {} function getIterator(): Iterator { return new RecursiveArrayIterator([[$this->o], $this->o], 4); } }),
 'inner iterator' => fn($a) => (new AppendIterator)->getArrayIterator()->offsetSet(0, 1) ?? new IteratorIterator(new ArrayIterator([$a])),
 'nested deep' => function ($a) { $i = new ArrayIterator([$a, $a]); for ($k = 0; $k < 5; $k++) $i = $k % 2 ? new LimitIterator($i, 0, 9) : new IteratorIterator($i); return $i; },
 'norewind' => fn($a) => new NoRewindIterator(new ArrayIterator([$a, 2])), 'infinite' => fn($a) => new InfiniteIterator(new ArrayIterator([$a, 2])),
 'regex' => fn($a) => new RegexIterator(new ArrayIterator([$a->it, 'x', [$a]]), '/x/'),
 'parent' => fn($a) => new ParentIterator(new RecursiveArrayIterator([[1, $a], 2], 4)),
 'storage of it' => function ($a) { $q = new SplObjectStorage; $q[$i = new ArrayIterator([$a])] = new IteratorIterator($i); return $q; },
];
foreach ($mk as $n => $f) foreach (['none', 'rewind', 'step', 'foreach', 'held'] as $use) {
 $a = new A; $a->it = $f($a); $keep = null; try { switch ($use) { case 'rewind': $a->it->rewind(); break; case 'step': $a->it->rewind(); $a->it->next(); $a->it->valid(); break; case 'foreach': foreach ($a->it as $x) { break; } unset($x); break;
  case 'held': $w = WeakReference::create($a); $a = null; foreach ($w->get()->it as $x) { unset($x); gc_collect_cycles(); echo $w->get() ? 'alive ' : 'GONE '; break; } unset($x); break; } } catch (Throwable $e) { echo get_class($e), ' '; unset($e); }
 echo "$n $use: "; $a = null; echo gc_collect_cycles() > 0 ? "collected\n" : "NOT\n"; }
unlink("$d/a"); rmdir($d);
// Those that stay are released with the request, in no order that matters here.
ob_start(fn() => "end\n");
