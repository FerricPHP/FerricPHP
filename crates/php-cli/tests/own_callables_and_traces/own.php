<?php
function tr() { $o = ''; foreach (debug_backtrace() as $f) { $o .= implode(' ', array_keys($f)) . ' ' . ($f['class'] ?? '') . ($f['type'] ?? '') . $f['function'] . ':' . ($f['line'] ?? '-') . (isset($f['object']) ? '{' . get_class($f['object']) . '}' : '') . '(' . json_encode($f['args'] ?? null) . ")\n"; } return $o; }
function t(callable $f) { try { echo json_encode($f()), "\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n", preg_replace('~/\S*/~', '', $e->getTraceAsString()), "\n"; } }
trait Tr { private static function up($m) { return static::class . self::class . $m[0]; } private function bt($x, ...$y) { return tr(); }
  public $hook { get { return tr(); } } }
class A { use Tr;
  private function pr($m) { return 'A' . get_class($this) . (is_array($m) ? $m[0] : $m); }
  protected function pt($m) { return 'P' . static::class . (is_array($m) ? $m[0] : $m); }
  private static function ps($m) { return 's' . static::class . (is_array($m) ? $m[0] : $m); }
  private function cmp($a, $b) { return $b <=> $a; }
  private function thr($m) { throw new LogicException("x"); }
  private function rf(&$m) { return 'r'; }
  private function none() { return 'none'; }
  static function stat() {
    $c = 7;
    $r = preg_replace_callback('~\w~', [self::class, 'ps'], 'ab c', -1, $c); $r2 = preg_replace_callback('~\w~', 'A::ps', 'ab c', 1, $c2, PREG_UNMATCHED_AS_NULL);
    return [$r, $c, $r2, $c2, array_map([self::class, 'ps'], ['q']), is_callable([self::class, 'pr']), is_callable(['a', 'PS'])];
  }
  function inst() {
    $a = [1, 3, 2]; usort($a, [$this, 'cmp']);
    return [preg_replace_callback('~\w~', [$this, 'pr'], 'ab', -1, $c), $c, array_map([$this, 'pr'], [1, 2]), $a, call_user_func([$this, 'pt'], 'z'),
      preg_replace_callback('~\w~', [self::class, 'ps'], 'ab'), preg_replace_callback('~\w~', [A::class, 'up'], 'a'), array_filter([1, 0, 2], [$this, 'none'] ), is_callable([$this, 'own'])];
  }
  function thrown() { return preg_replace_callback('~\w~', [$this, 'thr'], 'ab', -1, $c); }
  static function sthrown() { return preg_replace_callback('~\w~', [self::class, 'pr'], 'ab', -1, $c); }
  function byref() { return preg_replace_callback('~\w~', [$this, 'rf'], 'a', -1, $c); }
  function trace() { return [array_map([$this, 'bt'], [1], ['k' => 2]), array_map(fn($x) => $this->bt($x), [5]), (function ($z) { return tr(); })->call(new B, 3), $this->hook]; }
  function tracedInc() { return include 'inc.php'; }
}
class B extends A { private function pr($m) { return 'B'; } private function own() {} protected function pt($m) { return 'BP'; }
  function sub() { return [is_callable([$this, 'pr']), is_callable([$this, 'ps']), is_callable([$this, 'pt']), is_callable([A::class, 'ps']), preg_replace_callback('~a~', [$this, 'pr'], 'a')]; }
  function subErr() { return preg_replace_callback('~a~', [$this, 'cmp'], 'a', -1, $c); } }
class M { private static function hid($x) { return 'hid'; } private function h2($x) { return 'h2'; }
  static function __callStatic($n, $a) { return "cs:$n"; } function __call($n, $a) { return "c:$n"; }
  static function in() { return array_map([self::class, 'hid'], [1]); } function in2() { return array_map([$this, 'h2'], [1]); } }
class S { static function f(#[SensitiveParameter] $a, $b, #[SensitiveParameter] ...$c) { return debug_backtrace(); } }
for ($round = 0; $round < 2; $round++) {
t(fn() => A::stat()); t(fn() => (new A)->inst()); t(fn() => (new B)->inst()); t(fn() => B::stat());
t(fn() => (new A)->thrown()); t(fn() => A::sthrown()); t(fn() => (new A)->byref());
t(fn() => (new B)->sub()); t(fn() => (new B)->subErr());
t(fn() => preg_replace_callback('~a~', [new A, 'pr'], 'a', -1, $c)); t(fn() => preg_replace_callback('~a~', ['A', 'ps'], 'a', -1, $c));
t(fn() => array_map(['M', 'hid'], [1])); t(fn() => array_map([new M, 'h2'], [1])); t(fn() => M::in()); t(fn() => (new M)->in2());
t(fn() => preg_replace_callback('~a~', ['No', 'x'], 'a', -1, $c)); t(fn() => preg_replace_callback('~a~', ['A', 'x'], 'a', -1, $c));
foreach ((new B)->trace() as $x) echo is_array($x) ? $x[0] : $x, "--\n";
echo (new A)->tracedInc(), "--\n";
}
$s = S::f(1, 2, 3, k: 4)[0]; unset($s['file']); var_dump($s); echo json_encode(array_keys($s)), "\n";
var_dump(debug_backtrace());
function num($n, $p) { try { var_dump(strtr($n, $p)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
foreach ([-120, 0, PHP_INT_MIN, 1.5, true, null, 'a1', [1]] as $n) { num($n, ['-' => 'm', '1' => 'one', 0 => 'z']); num($n, []); num($n, ['1' => 5]); }
echo (function () { try { return eval('declare(strict_types=1); return strtr(12, ["1" => "x"]);'); } catch (TypeError $e) { return $e->getMessage(); } })(), "\n";
