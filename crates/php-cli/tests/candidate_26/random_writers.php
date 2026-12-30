<?php
// A seeded random program over a pool of arrays that go between holding only
// scalars and holding counted values, through every way a value gets into an
// array. Prints a digest of all of them after each round, and the objects
// alive: a value freed twice, or never, shows there.
class D {
  static $live = 0; static $log = 0; public $n;
  function __construct($n) { $this->n = $n; self::$live++; }
  function __destruct() { self::$live--; self::$log = (self::$log * 31 + $this->n) % 1000003; }
}
class Props { public $a = 1; public $b = 2; public $arr = [1, 2, 3]; static $st = [1, 2, 3]; }
function scalar() { return match (mt_rand(0, 5)) { 0 => null, 1 => (bool) mt_rand(0, 1), 2 => mt_rand(0, 1) / 2, 3 => 'lit', default => mt_rand(-5, 99) }; }
function counted() {
  static $n = 0;
  return match (mt_rand(0, 4)) { 0 => str_repeat(chr(97 + mt_rand(0, 25)), mt_rand(9, 20)), 1 => [mt_rand(1, 9), 'in' . mt_rand(1, 9)],
    2 => new D(++$n), 3 => ['deep' => ['er' => str_repeat('z', mt_rand(8, 12))]], 4 => range(1, mt_rand(2, 4)) };
}
function val() { return mt_rand(0, 3) ? scalar() : counted(); }
function k() { return mt_rand(0, 2) ? mt_rand(0, 12) : 'k' . mt_rand(0, 9); }
function fresh() {
  $n = mt_rand(1, 6);
  switch (mt_rand(0, 14)) {
    case 0: return range(1, $n);
    case 1: return array_fill(mt_rand(0, 2), $n, scalar());
    case 2: return array_fill(0, $n, counted());
    case 3: return [1, 2, 3];
    case 4: return ['a' => 1, 'b' => 2.5, 'c' => null];
    case 5: return unserialize(serialize([mt_rand(1, 9), 'x' => mt_rand(1, 9), 'y' => str_repeat('u', $n)]));
    case 6: return json_decode('{"p":1,"q":[1,2],"r":"text of json"}', true);
    case 7: return json_decode('[1,2,3,' . $n . ']', true);
    case 8: return explode(',', str_repeat('ab,', $n));
    case 9: return compact('n');
    case 10: return array_combine(range(1, $n), array_map(fn($x) => val(), range(1, $n)));
    case 11: return str_split('some longer text', $n);
    case 12: return array_fill_keys(['m', 'n', 5], val());
    case 13: preg_match('/(\w+) (?<w>\w+)/', 'word another', $m); return $m;
    default: return [];
  }
}
function digest($v) {
  if ($v instanceof D) return 'D' . $v->n;
  if (is_array($v)) { $s = '['; foreach ($v as $k => $x) $s .= $k . ':' . digest($x) . ','; return $s . ']'; }
  return var_export($v, true);
}
function by_ref(array &$a, $k, $v) { $a[$k] = $v; }
function by_ref_slot(&$slot, $v) { $slot = $v; }
function variadic(...$a) { $a[] = val(); return $a; }
function gen($a) { foreach ($a as $k => $v) yield $k => $v; }

function step(array &$pool): string {
  $i = array_rand($pool); $j = array_rand($pool); $a = &$pool[$i]; $b = $pool[$j]; $k = k();
  $op = mt_rand(0, 62);
  switch ($op) {
    case 0: $a[] = val(); break;
    case 1: $a[$k] = val(); break;
    case 2: $a[$k] = $b; break;
    case 3: $a[$k][] = 1; break;
    case 4: unset($a[$k]); break;
    case 5: $pool[$j] = $a; break;
    case 6: foreach ($a as &$v) if (mt_rand(0, 2) === 0) $v = val(); unset($v); break;
    case 7: foreach ($a as $q => $v) if (mt_rand(0, 2) === 0) $a[$q] = val(); break;
    case 8: array_push($a, val(), val()); break;
    case 9: array_unshift($a, val()); break;
    case 10: array_pop($a); break;
    case 11: array_shift($a); break;
    case 12: array_splice($a, mt_rand(0, 3), mt_rand(0, 2), [val(), val()]); break;
    case 13: array_walk($a, function (&$v) { if (mt_rand(0, 2) === 0) $v = val(); }); break;
    case 14: $a = array_map(fn($v) => mt_rand(0, 1) ? $v : val(), $a); break;
    case 15: $a = array_filter($a, fn($v) => !is_int($v) || $v % 2); break;
    case 16: $a = array_merge($a, $b); break;
    case 17: $a = array_replace($a, $b); break;
    case 18: $a += $b; break;
    case 19: $a = $b + $a; break;
    case 20: $a = array_values($a); break;
    case 21: $a = array_reverse($a, (bool) mt_rand(0, 1)); break;
    case 22: $a = array_slice($a, mt_rand(0, 2), mt_rand(1, 5), (bool) mt_rand(0, 1)); break;
    case 23: $a = array_pad($a, 8, val()); break;
    case 24: usort($a, fn($x, $y) => strcmp(digest($x), digest($y))); break;
    case 25: uasort($a, fn($x, $y) => strcmp(digest($x), digest($y))); break;
    case 26: uksort($a, fn($x, $y) => strcmp((string) $x, (string) $y)); break;
    // (php-src after 8.5 makes a hash of a list ksort() is given: only what is a hash.)
    case 27: if (array_filter(array_keys($a), 'is_string')) ksort($a, SORT_STRING); break;
    case 28: shuffle($a); break;
    case 29: if (array_is_list($a)) { $a = range(3, 1); sort($a); } break;
    case 30: by_ref($a, $k, val()); break;
    case 31: by_ref_slot($a[$k], val()); break;
    case 32: $r = &$a[$k]; $r = val(); unset($r); break;
    case 33: $r = &$a[$k]; $c = $a; $r = counted(); $pool[$j] = $c; unset($r); break;
    case 34: $a[$k] ??= val(); break;
    case 35: $a[$k] = null; $a[$k] .= str_repeat('q', 10); break;
    case 36: $a = fresh(); break;
    case 37: $a = [...$a, ...array_values($b)]; break;
    case 38: $a = [1, val(), 'k1' => val(), ...$b]; break;
    case 39: [$a[$k], $a['k2']] = [val(), val()]; break;
    case 40: ['x' => $a['x'], 'y' => $a[3]] = ['x' => counted(), 'y' => 4]; break;
    case 41: $a = variadic(...array_values($b)); break;
    case 42: extract(['zz' => val()]); $a[$k] = $zz; $a['c'] = compact('zz'); break;
    case 43: $o = (object) $a; $o->added = val(); $a = (array) $o; break;
    case 44: $o = new ArrayObject($a); $o[$k] = val(); $a = $o->getArrayCopy(); break;
    case 45: $o = new Props; $o->arr[] = val(); $o->a = val(); $a = get_object_vars($o); break;
    case 46: Props::$st[$k] = val(); $a = Props::$st; Props::$st = [1, 2, 3]; break;
    case 47: static $kept = [1, 2]; $kept[$k] = val(); if (count($kept) > 9) $kept = [3]; $a = $kept; break;
    case 48: $GLOBALS['g'][$k] = val(); $a = $GLOBALS['g']; if (count($a) > 8) $GLOBALS['g'] = [1]; break;
    case 49: $a = iterator_to_array(gen($a)); break;
    case 50: $a = array_chunk($a, 3, true); break;
    case 51: $a = array_column([['id' => 1, 'v' => val()], ['id' => 2, 'v' => val()]], 'v', 'id'); break;
    case 52: $a = array_unique(array_filter($a, 'is_scalar')); break;
    case 53: $a = array_flip(array_filter($a, 'is_int')); break;
    case 54: $a = array_intersect_key($a, $b); break;
    case 55: $a = array_diff_key($a, $b); break;
    case 56: $a = array_merge_recursive(['a' => $a], ['a' => 1]); $a = $a['a']; break;
    case 57: if ($a) { end($a); $q = key($a); next($a); $c = $a; $c[] = 1; $a[$q] = key($c) === null ? 'null' : 'reset'; } break;
    case 58: $c = $a; $c[$k] = val(); $a[$k] = $c; $a = $a[$k]; break;
    case 59: $x = $a[$k][0] ?? 'none'; $a['k3'] = $x; $y = $a['k3'][$k] ?? 1; $a['k4'] = $y; break;
    case 60: if (isset($a[$k]) && is_int($a[$k])) { $a[$k]++; $a[$k] += 2; $a[$k] .= ' as text'; } break;
    case 61: array_walk_recursive($a, function (&$v, $k) { if (is_int($v)) $v = mt_rand(0, 9) ? $v + 1 : str_repeat('w', 11); }); break;
    case 62: $s = $a; array_multisort($s); $a = array_fill(0, 3, $s); break;
  }
  if (count($a) > 24 || strlen(digest($a)) > 1500) $a = fresh();
  return (string) $op;
}

function run(int $seed, int $rounds): void {
  mt_srand($seed); $pool = [[], [1, 2, 3], ['a' => 1], fresh(), fresh()];
  for ($r = 0; $r < $rounds; $r++) {
    $ops = []; for ($i = 0; $i < 12; $i++) { try { $ops[] = step($pool); } catch (Error $e) { $ops[] = '!' . strlen($e->getMessage()); unset($e); } }
    $all = ''; $keys = [];
    foreach ($pool as $a) { $all .= digest($a) . "\n"; $keys[] = json_encode(key($a)) . '/' . count($a) . '/' . ($a ? json_encode(array_rand($a)) : '-'); }
    echo "$seed.$r ", implode(',', $ops), ' ', substr(md5($all), 0, 12), ' ', implode(' ', $keys), ' live ', D::$live, ' log ', D::$log, "\n";
  }
  $pool = []; $GLOBALS['g'] = [1]; gc_collect_cycles();
}
$g = [1];
foreach ([1, 2, 3] as $seed) run($seed, 40);
foreach (range(10, 60) as $seed) { ob_start(); run($seed, 25); $out = str_replace(__DIR__, '', ob_get_clean()); echo $seed, ' ', md5($out), ' ', D::$live, "\n"; }
