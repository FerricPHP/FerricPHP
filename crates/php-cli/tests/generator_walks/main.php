<?php
// Generators walked by argument unpacking, array unpacking, foreach and
// iterator_to_array(), alone and through `yield from` chains: the values,
// the keys, the backtrace seen from inside, and what an error leaves.

function show(...$a) { echo json_encode($a), "\n"; }
function trace() {
    foreach (debug_backtrace(DEBUG_BACKTRACE_IGNORE_ARGS) as $f) {
        echo "  ", $f['class'] ?? '', $f['type'] ?? '', $f['function'], "\n";
    }
}

function plain($n) { for ($i = 0; $i < $n; $i++) { yield $i * 2; } }
function keyed() { yield 'a' => 1; yield 'b' => 2; }
function inner($tag) { yield "$tag-1"; yield "$tag-2"; return "$tag-ret"; }
function outer() { yield 'first'; $r = yield from inner('in'); yield $r; yield 'last'; }
function outer2() { $r = yield from outer(); yield 'o2'; return $r; }
function outer3() { yield from outer2(); }

echo "-- unpack\n";
show(...plain(4));
show(...outer());
show(...outer2());
show(...outer3());
show(0, ...plain(2), ...plain(3));
function named($a = null, $b = null) { echo "a=$a b=$b\n"; }
named(...keyed());

echo "-- array unpack, iterator_to_array, foreach\n";
echo json_encode([...plain(3), ...outer3()]), "\n";
echo json_encode(iterator_to_array(outer3(), false)), "\n";
echo json_encode(iterator_to_array(keyed())), "\n";
foreach (outer3() as $k => $v) { echo "$k=>$v "; }
echo "\n";

echo "-- the chain as a backtrace shows it\n";
function leaf() { trace(); yield 1; trace(); yield 2; }
function mid() { yield from leaf(); }
function top() { yield from mid(); }
function take(...$a) { return count($a); }
echo take(...top()), "\n";
foreach (top() as $v) { echo "v=$v\n"; }
echo count(iterator_to_array(top(), false)), "\n";
class Agg implements IteratorAggregate {
    function getIterator(): Generator { yield from top(); }
}
echo take(...new Agg), "\n";

echo "-- a walk inside a walk\n";
function nested() {
    foreach (top() as $v) { yield "n$v"; }
    yield take(...mid());
}
function over() { yield from nested(); }
show(...over());

echo "-- a deep chain\n";
function deep($n) { if ($n == 0) { yield 'bottom'; yield 'floor'; return 7; } $r = yield from deep($n - 1); return $r + 1; }
$g = deep(70);
show(...$g);
echo $g->getReturn(), "\n";
foreach (deep(3) as $v) { echo $v, ' '; }
echo "\n";

echo "-- errors\n";
function thrower() { yield 1; throw new RuntimeException('inside'); }
function wraps() { try { yield from thrower(); } catch (RuntimeException $e) { yield 'caught ' . $e->getMessage(); } yield 'after'; }
show(...wraps());
function leaks() { yield 1; yield from thrower(); }
try { show(...leaks()); } catch (RuntimeException $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
$g = plain(2);
foreach ($g as $v) {}
try { show(...$g); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
$g = plain(3);
$g->current(); $g->next();
try { show(...$g); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
function badkey() { yield 1.5 => 'x'; }
try { show(...badkey()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
function strkey() { yield 'a' => 1; yield 2; }
try { show(...strkey()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }

echo "-- one generator shared by two delegating ones\n";
function shared() { yield 's1'; yield 's2'; yield 's3'; return 'sr'; }
function d1($s) { $r = yield from $s; yield "d1:$r"; }
function d2($s) { $r = yield from $s; yield "d2:$r"; }
$s = shared();
$a = d1($s); $b = d2($s);
echo $a->current(), ' ', $b->current(), "\n";
$a->next(); echo $a->current(), ' ', $b->current(), "\n";
$b->next(); echo $a->current(), ' ', $b->current(), "\n";
try { show(...$b); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
$b->next(); $a->next();
echo json_encode($a->valid()), ' ', $a->current(), ' ', json_encode($b->valid()), ' ', $b->current(), "\n";
$s2 = shared();
$c = d1($s2); $d = d2($s2);
show(...$c);
try { show(...$d); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
var_dump($d->valid());

echo "-- sends and keys through a chain\n";
function echoer() { $x = yield 'k1' => 'v1'; echo "got $x\n"; $y = yield 'k2' => 'v2'; echo "got $y\n"; return 'done'; }
function relay() { $r = yield from echoer(); echo "relay $r\n"; yield 'tail' => 'end'; }
$g = relay();
echo $g->key(), '=', $g->current(), "\n";
echo $g->send('A'), ' ', $g->key(), "\n";
echo $g->send('B'), ' ', $g->key(), "\n";
$g->next();
var_dump($g->valid(), $g->key(), $g->current());
