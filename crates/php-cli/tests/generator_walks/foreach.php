<?php
// foreach over generators: the plain step (a yield, then the next yield or
// the return) and everything next to it.
function t(string $s): void { echo "--- $s\n"; }
function line(array $a): void { echo '  ', implode(' ', $a), "\n"; }
function pairs(iterable $g): array { $s = []; foreach ($g as $k => $v) { $s[] = json_encode($k) . '=>' . json_encode($v); } return $s; }

t('keys');
function keys() { yield 1; yield 2; yield 'a' => 3; yield 4; yield 10 => 5; yield 6; yield -5 => 7; yield 8; yield '20' => 9; yield 10; yield 1.5 => 11; yield null => 12; yield [1] => 13; yield; yield true => 14; yield 15; }
line(pairs(keys()));
$s = []; foreach (keys() as $v) { $s[] = json_encode($v); } line($s);
function objkey() { $o = new stdClass; $o->id = 1; yield $o => 'obj'; yield $o => 'again'; }
foreach (objkey() as $k => $v) { echo '  ', get_class($k), ":$v\n"; }

t('values');
function vals() { $a = [1, 2]; yield $a; $a[] = 3; yield $a; $o = new stdClass; yield $o; $o->x = 1; yield $o; $x = 'str'; yield $x; $x .= '!'; yield $x; yield $undefined ?? 'dflt'; }
line(pairs(vals()));
function undef() { yield $nope; yield $k1 => $v1; yield 'end'; }
line(pairs(undef()));

t('return, empty, early exit');
function ret() { yield 1; yield 2; return 'r'; }
$g = ret(); line(pairs($g)); var_dump($g->getReturn(), $g->valid());
function none() { return 5; yield; }
$g = none(); line(pairs($g)); var_dump($g->getReturn());
function fin() { try { yield 1; yield 2; yield 3; } finally { echo "  finally\n"; } }
foreach (fin() as $v) { echo "  v=$v\n"; if ($v === 2) { break; } }
echo "  after break\n";
$g = fin(); foreach ($g as $v) { if ($v === 1) { break; } } echo "  held\n"; unset($g); echo "  released\n";
function early() { foreach (fin() as $v) { return $v; } }
var_dump(early());

t('yield in finally of a force-closed generator');
function closed() { try { yield 1; yield 2; } finally { echo "  in finally\n"; yield 99; echo "  not reached\n"; } }
function closedKV() { $k = 'key'; $v = 'val'; try { yield 1; } finally { yield $k => $v; } }
function closedTmp() { try { yield 1; } finally { yield strtoupper('k') => str_repeat('v', 3); } }
function closedUndef() { try { yield 1; } finally { yield $undef; } }
function closedUse() { try { yield 1; } finally { $x = yield 7; echo "  got\n"; } }
function closedRef() { $a = 1; try { yield 1; } finally { yield $a; } }
function &closedByRef() { $a = 1; try { yield $a; } finally { yield $a; } }
function &closedByRefExpr() { $a = 1; try { yield $a; } finally { yield strlen('abc'); } }
foreach (['closed', 'closedKV', 'closedTmp', 'closedUndef', 'closedUse', 'closedRef', 'closedByRef', 'closedByRefExpr'] as $f) {
    try { foreach ($f() as $v) { break; } echo "  $f: left\n"; } catch (Throwable $e) { echo "  $f: ", get_class($e), ': ', $e->getMessage(), "\n"; }
    $g = $f(); $g->current();
    try { unset($g); echo "  $f: unset\n"; } catch (Throwable $e) { echo "  $f: ", get_class($e), ': ', $e->getMessage(), "\n"; }
}
// Not force-closed: the finally's yield is a step like any other.
function openFin() { try { yield 1; } finally { yield 2; yield 3; } }
line(pairs(openFin()));

t('calls in preparation at a yield');
function join3($a, $b, $c) { return "$a-$b-$c"; }
function prep() { $r = join3('x', yield 1, yield 2); yield $r; $s = join3(yield 3, strtoupper(yield 4), [yield 5][0]); yield $s; $o = new ArrayObject([yield 6, yield 7]); yield count($o); }
line(pairs(prep()));
$g = prep(); $s = []; foreach ($g as $k => $v) { $s[] = "$k=>$v"; if ($v === 2) { break; } } line($s); unset($g); echo "  dropped with calls frozen\n";
function nested() { yield max(1, min(yield 1, yield 2) ?? 0, yield 3); }
line(pairs(nested()));
class St { static function mk(...$a) { return implode('|', array_map('json_encode', $a)); } function m($a, $b) { return [$a, $b]; } }
function methods() { yield St::mk(yield 'a', yield 'b'); yield (new St)->m(yield 'c', yield 'd'); $f = fn($x, $y) => [$x, $y]; yield $f(yield 'e', yield 'f'); yield new ArrayIterator([yield 'g']) instanceof Iterator; }
line(pairs(methods()));

t('yield from inside a loop');
function inner() { yield 1; yield 2; return 'inner done'; }
function outer() { yield 0; $r = yield from inner(); yield $r; yield from [10, 20]; yield from new ArrayIterator(['k' => 30]); yield 'last'; }
line(pairs(outer()));
function deep($n) { if ($n > 0) { yield $n; yield from deep($n - 1); yield -$n; } }
line(pairs(deep(3)));
function shared() { yield 1; yield 2; yield 3; }
function d1($g) { yield 'a'; yield from $g; yield 'b'; }
$g = shared(); $x = d1($g); $y = d1($g);
$s = []; foreach ($x as $v) { $s[] = $v; if ($v === 1) { foreach ($y as $w) { $s[] = "y$w"; if ($w === 2) { break; } } } } line($s);

t('exceptions');
function thrower() { yield 1; throw new RuntimeException('boom'); yield 2; }
try { foreach (thrower() as $v) { echo "  v=$v\n"; } } catch (RuntimeException $e) { echo '  caught ', $e->getMessage(), "\n"; }
$g = thrower(); try { foreach ($g as $v) { } } catch (RuntimeException $e) { } var_dump($g->valid()); try { pairs($g); } catch (Exception $e) { echo '  ', $e->getMessage(), "\n"; }
function catcher() { try { yield 1; yield 2; } catch (Exception $e) { yield 'caught ' . $e->getMessage(); } yield 'end'; }
$g = catcher(); $s = []; foreach ($g as $v) { $s[] = $v; if ($v === 1) { $s[] = $g->throw(new Exception('in')); } } line($s);
function loopThrow() { foreach ([1, 2, 3] as $v) { yield $v; } }
try { foreach (loopThrow() as $v) { if ($v === 2) { throw new LogicException('from body'); } } } catch (LogicException $e) { echo '  ', $e->getMessage(), "\n"; }
function running() { global $rg; yield 1; foreach ($rg as $v) { yield $v; } }
$rg = running(); try { foreach ($rg as $v) { echo "  r=$v\n"; } } catch (Throwable $e) { echo '  ', get_class($e), ': ', $e->getMessage(), "\n"; }

t('send, current and next inside the loop');
function echoing() { $x = yield 1; echo "  got ", json_encode($x), "\n"; $y = yield 2; echo "  got ", json_encode($y), "\n"; yield 3; }
$g = echoing(); $s = []; foreach ($g as $v) { $s[] = $v; if ($v === 1) { $s[] = 'sent:' . $g->send('S'); } } line($s);
$g = keys(); $s = []; foreach ($g as $k => $v) { $s[] = $v; if ($v % 3 === 0) { $g->next(); $s[] = 'skip'; } } line($s);
$g = ret(); foreach ($g as $v) { } try { foreach ($g as $v) { } } catch (Exception $e) { echo '  ', $e->getMessage(), "\n"; }
$g = ret(); $g->current(); $g->next(); try { foreach ($g as $v) { echo "  v=$v\n"; } } catch (Exception $e) { echo '  ', $e->getMessage(), "\n"; }
$g = ret(); $s = []; foreach ($g as $v) { $s[] = $v; foreach ($g as $w) { $s[] = "in$w"; } } line($s);

t('by reference');
function &refs() { $a = 1; $b = [1]; yield $a; echo "  a=$a\n"; yield $b; echo '  b=', json_encode($b), "\n"; }
foreach (refs() as &$v) { if (is_array($v)) { $v[] = 2; } else { $v = 'changed'; } } unset($v);
foreach (refs() as $v) { $v = 'copy'; } echo "  by value over a by-ref generator\n";
function plain() { yield 1; }
try { foreach (plain() as &$v) { } } catch (Throwable $e) { echo '  ', get_class($e), ': ', $e->getMessage(), "\n"; }

t('loop variables');
$o = new stdClass; foreach (ret() as $o->k => $o->v) { } var_dump($o);
$a = []; foreach (keys() as $a[] => $a[]) { } echo '  ', count($a), "\n";
foreach (vals() as [$p, $q]) { echo '  ', json_encode([$p, $q]), "\n"; break; }
function typed(): Generator { yield 'k' => new ArrayObject([1]); }
foreach (typed() as $k => $v) { } var_dump($k, count($v));

t('destructors');
class Dz { function __construct(public $n) {} function __destruct() { echo "  ~{$this->n}\n"; } }
function dz() { yield new Dz(1); echo "  between\n"; yield new Dz(2); echo "  end of gen\n"; }
foreach (dz() as $v) { echo "  have {$v->n}\n"; }
echo "  after loop\n"; unset($v); echo "  unset\n";
function holds() { $h = new Dz('held'); yield 1; yield 2; }
foreach (holds() as $v) { break; } echo "  after break\n";

t('generators in classes and closures');
class Coll implements IteratorAggregate { function __construct(private array $a) {} function getIterator(): Generator { foreach ($this->a as $k => $v) { yield $k => $v; } } function each() { yield from $this->a; } static function st() { yield static::class; } }
line(pairs(new Coll(['a' => 1, 'b' => 2]))); line(pairs((new Coll([3, 4]))->each())); line(pairs(Coll::st()));
$f = static function () { yield 1; yield isset($this) ? 'this' : 'no this'; }; line(pairs($f()));
$mul = fn($n) => (function () use ($n) { for ($i = 1; $i <= 3; $i++) { yield $i * $n; } })(); line(pairs($mul(5)));

t('long');
function count_to($n) { for ($i = 0; $i < $n; $i++) { yield $i => $i * 2; } return $n; }
$sum = 0; $g = count_to(5000); foreach ($g as $k => $v) { $sum += $k + $v; } var_dump($sum, $g->getReturn());
$sum = 0; for ($j = 0; $j < 800; $j++) { foreach (ret() as $v) { $sum += $v; } } var_dump($sum);
function chain_to($n) { yield from count_to($n); yield 'x' => 1; }
$sum = 0; foreach (chain_to(3000) as $k => $v) { $sum += $v; } var_dump($sum);
echo "done\n";
