<?php
// Delegating generators
function inner($n) { for ($i = 0; $i < $n; $i++) { $got = yield "k$i" => $i * 2; if ($got) echo "got $got\n"; } return "r$n"; }
function outer() { $r = yield from inner(3); echo "inner: $r\n"; yield 'x' => 'own'; $r = yield from inner(2); echo "inner: $r\n"; return 'end'; }
foreach (outer() as $k => $v) echo "$k=$v\n";
function two() { yield from outer(); }
foreach (two() as $k => $v) echo "$k=$v ";
echo "\n";
function boom() { yield 1; yield 2; throw new Exception('boom'); }
function catches() { try { yield from boom(); } catch (Exception $e) { echo 'caught ', $e->getMessage(), "\n"; yield 3; } }
foreach (catches() as $k => $v) echo "$k=>$v\n";
function passes() { yield from boom(); }
try { foreach (passes() as $v) echo $v, "\n"; } catch (Exception $e) { echo get_class($e), ':', $e->getLine(), "\n"; }
$g = outer(); foreach ($g as $k => $v) { if ($k === 'k1') break; }
echo $g->key(), ' ', $g->current(), "\n"; $g->next(); echo $g->key(), "\n";
try { $g->rewind(); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
class D { public function __construct(public $n) {} public function __destruct() { echo "~{$this->n} "; } }
function objs() { yield new D(1); yield new D(2); yield new D(3) => new D(4); }
function dobjs() { yield from objs(); }
foreach (dobjs() as $k => $v) { echo get_class($v), $v->n, ' '; }
unset($k, $v); echo "\n";
function trace() { yield 1; foreach (debug_backtrace() as $f) echo $f['function'], ' '; echo "\n"; yield 2; }
function dtrace() { yield from trace(); }
function walk() { foreach (dtrace() as $v) echo $v, "\n"; }
walk();
function again() { global $h; yield 1; try { $h->next(); } catch (Error $e) { echo $e->getMessage(), "\n"; } yield 2; }
function dagain() { yield from again(); }
$h = dagain(); foreach ($h as $v) echo $v, "\n";
echo implode(',', array_merge(...(function () { yield from [[1], [2]]; yield [3]; })())), "\n";
