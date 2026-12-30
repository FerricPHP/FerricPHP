<?php
// A call of a first-class callable: the function itself, held closure and all.
set_error_handler(function ($n, $m) { echo "  [$m]\n"; return true; });
function counter() { static $n = 0; return ++$n; }
function &by_ref(array &$a) { $a[] = 1; return $a; }
function named(int $a, int $b = 2, int ...$rest) { return "$a $b " . json_encode($rest); }
function gen(int $n) { static $made = 0; $made++; try { for ($i = 0; $i < $n; $i++) { yield $made => $i; } } finally { echo "gen over\n"; } }
function id() { return spl_object_id(new stdClass); }
function cur() { return Closure::getCurrent(); }
function where() { return array_map(fn($f) => ($f['class'] ?? '') . ($f['type'] ?? '') . $f['function'], debug_backtrace()); }
#[Deprecated("no more")] function old() { return 'old'; }
#[NoDiscard] function used() { return 'used'; }
class P { public function __construct(public string $n = 'p') {} public function __destruct() { echo "gone {$this->n}\n"; }
  private function secret($x) { return "$this->n secret $x " . static::class; }
  public function open() { return $this->secret(...); }
  public static function lsb() { return static::class . ' ' . self::class; }
  public static function make() { return static::lsb(...); }
  public function me() { return $this; }
  public function drop(&$f) { $f = null; echo "dropped\n"; return $this->n; }
  public function count() { static $c = 0; return ++$c; }
  public function gen() { yield $this->n; yield static::class; }
  public function trace() { return where(); }
  public function args() { return func_get_args(); }
  public function __call($n, $a) { return "$n(" . implode(',', $a) . ')'; }
  public static function __callStatic($n, $a) { return "static $n(" . implode(',', $a) . ')'; } }
class Q extends P { public function secret($x) { return 'not this'; } }
function show($v) { echo json_encode($v), "\n"; }
$c = counter(...); $d = Closure::fromCallable('counter');
for ($i = 0; $i < 3; $i++) { show([$c(), $d(), counter(), (counter(...))()]); }
$k = clone $c; show([$k(), $c()]);
$r = by_ref(...); $a = []; $b = &$r($a); $b[] = 2; $r($a); show($a);
$n = named(...); show([$n(1), $n(b: 5, a: 4), $n(1, 2, 3, 4), $n(...[1, 2]), $n(...['a' => 7])]);
try { $n(); } catch (Error $e) { echo get_class($e), ': ', str_replace(__DIR__ . DIRECTORY_SEPARATOR, '', $e->getMessage()), "\n"; }
try { $n('x'); } catch (Error $e) { echo get_class($e), ': ', preg_replace('/, called in .*/', '', $e->getMessage()), "\n"; }
$g = gen(...); foreach ([$g(2), $g(1), gen(1)] as $it) { foreach ($it as $key => $v) { show([$key, $v]); } }
$it = (gen(...))(3); $it->current(); unset($it);
show([(id(...))(), id(), (Closure::fromCallable('id'))()]);
foreach ([cur(...), fn() => (cur(...))()] as $f) { try { var_dump($f()); } catch (Error $e) { echo $e->getMessage(), "\n"; } }
$w = where(...); show($w()); $p = new P('one'); $q = new Q('two');
show([($p->open())(1), ($q->open())(2)]); $s = $q->open(); show([$s(3), $s(4)]);
show([(P::make())(), (Q::make())(), (Q::lsb(...))()]);
$t = $p->trace(...); show($t()); $m = $p->args(...); show([$m(), $m(1, 2, 3)]);
$m1 = $p->count(...); $m2 = $q->count(...); show([$m1(), $m2(), $m1(), $p->count(), $q->count()]);
$u = $p->unknown(...); show([$u(1, 2), $u()]); $u = Q::other(...); show([$u(1), $u(1, 2)]);
foreach (($p->gen(...))() as $v) { show($v); }
$gm = (new P('held'))->gen(...); $gi = $gm(); unset($gm); foreach ($gi as $v) { show($v); } unset($gi);
$f = (new P('inside'))->drop(...); show($f($f)); var_dump($f);
show(((new P('chain'))->me(...))()->n);
$weak = WeakReference::create($h = (new P('weak'))->me(...)); $o = $h(); unset($h); var_dump($weak->get()); unset($o);
$old = old(...); show($old()); $use = used(...); $use(); show($use());
$thrower = function_exists('counter') ? (fn() => throw new Exception('t'))(...) : 0; try { $thrower(); } catch (Exception $e) { echo count($e->getTrace()), ' ', $e->getTrace()[0]['function'] === '{closure:' . __FILE__ . ':' . $e->getLine() . '}' ? 'closure' : 'other', "\n"; }
function rec(int $n) { $f = rec(...); return $n ? $n + $f($n - 1) : 0; } show(rec(5)); $z = rec(...); show([$z(3), $z(4)]);
$bound = $m1->bindTo($q); show([$bound(), $m1()]); show((new ReflectionFunction($c))->invoke());
$gc = new P('cycle'); $gc->self = $gc->me(...); ($gc->self)(); unset($gc); gc_collect_cycles(); echo "end\n";
