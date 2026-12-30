<?php
// compare() of a heap throws in next(): the heap is corrupted then, and an
// iterator over it that fetches the element all the same is told so.
class H extends SplMinHeap { public $n = 0; function compare($a, $b): int { if (++$this->n == 14) throw new Exception('compare'); return parent::compare($a, $b); } }
class Q extends SplPriorityQueue { public $n = 0; function compare($a, $b): int { if (++$this->n == 14) throw new Exception('compare'); return parent::compare($a, $b); } }
function filled($h) { for ($i = 0; $i < 7; $i++) { $h instanceof SplHeap ? $h->insert($i * 5 % 7) : $h->insert($i, $i * 5 % 7); } return $h; }
function told($e) { $s = []; for (; $e; $e = $e->getPrevious()) { $s[] = $e::class . ': ' . $e->getMessage(); } return implode(' <- ', $s); }
$ways = [
    'foreach' => fn($h) => $h, 'IteratorIterator' => fn($h) => new IteratorIterator($h), 'LimitIterator' => fn($h) => new LimitIterator($h, 1), 'CachingIterator' => fn($h) => new CachingIterator($h, 0),
    'NoRewindIterator' => fn($h) => new NoRewindIterator($h), 'CallbackFilterIterator' => fn($h) => new CallbackFilterIterator($h, fn($v) => $v % 2 == 0), 'two' => fn($h) => new IteratorIterator(new IteratorIterator($h)),
    'AppendIterator' => function ($h) { $a = new AppendIterator; $a->append(new IteratorIterator($h)); return $a; }, 'MultipleIterator' => function ($h) { $m = new MultipleIterator; $m->attachIterator($h); return $m; },
    'generator' => function ($h) { yield from $h; }, 'InfiniteIterator' => fn($h) => new InfiniteIterator($h), 'ArrayIterator beside' => function ($h) { $a = new AppendIterator; $a->append(new ArrayIterator([1])); $a->append($h); return $a; },
];
foreach (['H', 'Q'] as $c) {
    foreach ($ways as $name => $way) {
        echo "$c, $name:";
        $h = filled(new $c);
        try { foreach ($way($h) as $v) { echo ' ', is_array($v) ? implode(',', $v) : $v; } } catch (Exception $e) { echo ' ', told($e); }
        echo ' | ', count($h), ' ', var_export($h->isCorrupted(), true), "\n";
    }
    echo "$c, next():";
    $h = filled(new $c); $i = new IteratorIterator($h); $i->rewind();
    for ($k = 0; $k < 9; $k++) { try { $i->next(); echo ' ', var_export($i->valid(), true), ' ', var_export($i->current(), true); } catch (Exception $e) { echo ' ', told($e); } }
    echo "\n";
}
