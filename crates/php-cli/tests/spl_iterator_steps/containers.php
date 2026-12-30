<?php // containers.php FROM TO: random programs over SPL's heaps, queues and storages (compared with C)
class D { public static $log = true; function __construct(public $n) {} function __destruct() { echo "~$this->n "; } }
class CmpHeap extends SplMinHeap { public $n = 0; protected function compare($a, $b): int { if (++$this->n % 17 == 0) throw new Exception('compare'); return parent::compare($a, $b); } }
class RevQueue extends SplPriorityQueue { function compare($a, $b): int { return $b <=> $a; } }
class CountHeap extends SplMaxHeap { function count(): int { echo 'count! '; return 0; } }
class CountList extends SplQueue { function count(): int { echo 'count! '; return 0; } }
class TopHeap extends SplMinHeap { function top(): mixed { return 'mine'; } function valid(): bool { echo 'valid! '; return parent::valid(); } }
class HashStorage extends SplObjectStorage { function getHash($o): string { echo 'hash '; return get_class($o); } }
class SetStorage extends SplObjectStorage { function offsetSet($o, $i = null): void { echo 'set '; parent::offsetSet($o, [$i]); } }
class InHash extends SplObjectStorage { function getHash($o): string { global $plain; try { $this[$o] = 1; } catch (Error $e) { echo get_class($e), ' '; } $plain[$o] = 2; return spl_object_hash($o); } }
class CountStorage extends SplObjectStorage { function count(int $m = 0): int { return 7; } }
function s($v) { if ($v instanceof D) return "D$v->n"; if (is_object($v)) return get_class($v); if (is_array($v)) { $r = []; foreach ($v as $k => $x) $r[] = "$k:" . s($x); return '[' . implode(',', $r) . ']'; } return var_export($v, true); }
function pick(array $a) { return $a[mt_rand(0, count($a) - 1)]; }
function val($serial) { switch (mt_rand(0, 11)) { case 0: return new D($serial); case 1: return mt_rand(0, 9) / 2; case 2: return pick(['a', 'b', '10', '9', '']); case 3: return [mt_rand(0, 3), mt_rand(0, 3)]; case 4: return pick([null, true, false]); default: return mt_rand(-5, 20); } }
function prio($mixed) { return $mixed ? pick([mt_rand(0, 5), mt_rand(0, 5) + 0.5, 'x', [1, mt_rand(0, 9)], null]) : mt_rand(0, 9); }
[, $from, $to] = $argv;
for ($seed = (int) $from; $seed < (int) $to; $seed++) {
 echo "\n#$seed "; mt_srand($seed); $steps = mt_rand(5, 40); $mixed = mt_rand(0, 2) == 0;
 switch (mt_rand(0, 2)) {
 case 0:
  $c = pick(['SplMinHeap', 'SplMaxHeap', 'SplPriorityQueue', 'SplPriorityQueue', 'SplMinHeap', 'CmpHeap', 'RevQueue', 'CountHeap', 'TopHeap']); $h = new $c; echo $c, ' '; $pq = $h instanceof SplPriorityQueue; $f = null;
  for ($i = 0; $i < $steps; $i++) try { switch ($op = mt_rand(0, 13)) {
   case 0: case 1: case 2: case 3: case 4: $v = $mixed ? val("$seed.$i") : mt_rand(-5, 20); if (mt_rand(0, 5) == 0) { $r = &$v; } $pq ? $h->insert($v, prio($mixed)) : $h->insert($v); unset($v, $r); break;
   case 5: echo 'x', s($h->extract()), ' '; break; case 6: echo 't', s($h->top()), ' '; break;
   case 7: echo 'c', s($h->count()), count($h), s($h->isEmpty()), s($h->valid()), ' '; break;
   case 8: echo 'k', s($h->key()), s($h->current()), ' '; break; case 9: $h->next(); echo 'n '; break;
   case 10: $n = mt_rand(1, 6); foreach ($h as $k => $x) { echo 'f', s($k), '=', s($x), ' '; if (!--$n) break; } unset($x); break;
   case 11: if ($pq) $h->setExtractFlags(mt_rand(1, 3)); else $h->rewind(); break;
   case 12: if ($h->isCorrupted()) { echo 'corrupted '; if (mt_rand(0, 1)) $h->recoverFromCorruption(); } break;
   case 13: $g = clone $h; foreach (new IteratorIterator($g) as $x) { echo 'i', s($x), ' '; if (mt_rand(0, 3) == 0) break; } unset($g, $x); break; }
  } catch (Throwable $e) { echo get_class($e), '(', $e->getMessage(), ') '; unset($e, $v, $r, $x, $g); }
  echo 'end ', count($h), ' '; $h = null; break;
 case 1:
  $c = pick(['SplObjectStorage', 'SplObjectStorage', 'HashStorage', 'SetStorage', 'InHash', 'CountStorage']); $h = new $c; echo $c, ' '; $plain = new SplObjectStorage; $o = []; for ($i = 0; $i < 6; $i++) $o[$i] = $i % 2 ? new D("o$i") : new ArrayObject([$i]);
  for ($i = 0; $i < $steps; $i++) try { $k = mt_rand(0, 5); switch (mt_rand(0, 11)) {
   case 0: case 1: case 2: case 3: $v = val("$seed.$i"); if (mt_rand(0, 5) == 0) $r = &$v; $w = ($h[$o[$k]] = $v); echo 's', s($w), ' '; unset($v, $r, $w); break;
   case 4: echo 'g', s($h[$o[$k]]), ' '; break; case 5: echo 'i', s(isset($h[$o[$k]])), s(empty($h[$o[$k]])), s($h->offsetExists($o[$k])), ' '; break;
   case 6: unset($h[$o[$k]]); echo 'u '; break; case 7: echo 'c', count($h), $h->count(), ' '; break;
   case 8: foreach ($h as $n => $x) { echo $n, s($x), s($h[$x]), ' '; if ($n == 3) $h[$x] = 'in loop'; } unset($x); break;
   case 9: $h[new D("new$i")] = $i; echo 'new '; break; case 10: $h[$mixed ? 'str' : $o[$k]] = 5; echo 'str '; break; case 11: $g = clone $h; $g[$o[$k]] = 'clone'; echo count($g), s(isset($h[$o[$k]])), ' '; unset($g); break; }
  } catch (Throwable $e) { echo get_class($e), '(', $e->getMessage(), ') '; unset($e, $v, $r, $w, $x, $g); }
  echo 'end ', s(iterator_count($plain)), ' '; $h = null; echo '| '; $plain = null; $o = null; break;
 case 2:
  $c = pick(['SplQueue', 'SplStack', 'SplDoublyLinkedList', 'CountList']); $h = new $c; echo $c, ' ';
  for ($i = 0; $i < $steps; $i++) try { switch (mt_rand(0, 8)) {
   case 0: case 1: case 2: $h->push(val("$seed.$i")); break; case 3: echo 'p', s($h->pop()), ' '; break; case 4: echo 's', s($h->shift()), ' '; break;
   case 5: echo 'e', s($h->isEmpty()), s($h->count()), ' '; break; case 6: echo 't', s($h->top()), s($h->bottom()), ' '; break;
   case 7: while (!$h->isEmpty()) { echo 'w', s($h->shift()), ' '; if (mt_rand(0, 2) == 0) break; } break; case 8: foreach ($h as $k => $x) echo $k, s($x), ' '; unset($x); break; }
  } catch (Throwable $e) { echo get_class($e), '(', $e->getMessage(), ') '; unset($e, $x); }
  echo 'end '; $h = null; break; }
}
echo "\n";
