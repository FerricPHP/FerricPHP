<?php
// next() of a heap destroys the top before the others are compared;
// extract() hands it out.
class D {
    function __construct(public int $n, public ?Closure $f = null) { }
    function __destruct() { echo "~$this->n "; if ($this->f) { ($this->f)(); } }
}
class H extends SplHeap { function compare($a, $b): int { echo "$a->n:$b->n "; return $b->n <=> $a->n; } }
class Q extends SplPriorityQueue { function compare($a, $b): int { echo "$a:$b "; return $a <=> $b; } }
function heap($f = null, $c = 'H') { $h = new $c; foreach ([5, 1, 4, 2, 3, 6] as $n) { $h->insert(new D($n, $n < 3 ? $f : null)); } echo "\n  "; return $h; }
function queue($flags) { $q = new Q; $q->setExtractFlags($flags); foreach ([5, 1, 4, 2, 3] as $n) { $q->insert(new D($n), $n); } echo "\n  "; return $q; }
echo "next: "; $h = heap(); $h->next(); echo '| '; $h->next(); echo '| ', count($h); $h = null; echo "\n";
echo "extract: "; $h = heap(); $h->extract(); echo '| '; $x = $h->extract(); echo '| ', $x->n, ' '; $x = null; echo count($h); $h = null; echo "\n";
echo "foreach: "; foreach (heap() as $k => $v) { echo "$k=>$v->n | "; if ($v->n == 4) { break; } } unset($v); echo "\n";
echo "foreach without a value: "; foreach (heap() as $_) { $_ = null; echo '| '; } echo "\n";
echo "iterator_count: "; echo iterator_count(heap()), "\n";
foreach ([1, 2, 3] as $flags) { echo "queue $flags: "; $q = queue($flags); $q->next(); echo '| '; $q->extract(); echo '| '; foreach ($q as $v) { $v = null; echo '| '; } echo "\n"; }
echo "min heap: "; $h = heap(null, 'SplMinHeap'); $h->next(); echo '| '; $h->next(); $h = null; echo "\n";
echo "the destructor throws: "; $h = heap(function () { static $n = 0; if (!$n++) { throw new Exception("gone"); } });
for ($i = 0; $i < 3; $i++) { try { $h->next(); } catch (Exception $e) { echo $e::class, ' ', $e->getMessage(), ' '; } echo '| '; }
echo count($h), ' ', var_export($h->isCorrupted(), true), ' '; $h->recoverFromCorruption(); $e = null; $h = null; echo "\n";
echo "the destructor inserts: "; $h = null; $h = heap(function () use (&$h) { try { $h->insert(new D(9)); } catch (Exception $e) { echo $e->getMessage(), ' '; } });
$h->next(); echo '| '; $h->next(); echo '| ', count($h), ' '; while ($h->valid()) { $h->next(); } echo "\n";
echo "the destructor counts: "; $h = null; $h = heap(function () use (&$h) { echo count($h), ' '; });
$h->next(); echo '| '; $h->next(); echo '| ', count($h), ' '; while ($h->valid()) { $h->next(); } echo "\n";
echo "a higher one comes while the queue is walked: "; $q = queue(1); foreach ($q as $k => $v) { $v = null; echo "$k "; if ($k == 4 && !isset($done)) { $done = $q->insert(new D(7), 7); } echo '| '; } echo "\n";
