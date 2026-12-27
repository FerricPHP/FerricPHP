<?php
declare(strict_types=0);
class K {} class L extends K {}
function d1($a = 1, ?K $k = null, float $f = 1.0, string $s = 'x', array $arr = [], ?callable $c = null, int|string $u = 5, iterable $it = [], mixed $m = null, bool $b = false) { return [$a, $k ? get_class($k) : null, $f, $s, $arr, $u, $m, $b]; }
function d2($a, $b = PHP_INT_MAX, $c = M_PI, $d = [1, [2]], $e = K::class) { return [$a, $b, $c, $d, $e]; }
function d3(int $i = 0, float ...$rest) { return [$i, $rest]; } function d4(K $k = new L, $x = 1) { return get_class($k) . $x; }
var_dump(d2(1), d2(1, 2), d2(1, 2, 3, 4, 5), d3(), d3(1), d3('2', 3, '4.5'), d4(), d4(new K), d4(new L, 2));
function wrap($f, ...$a) { try { return $f(...$a); } catch (Throwable $e) { return get_class($e) . ': ' . $e->getMessage(); } }
var_dump(wrap(fn() => d1()), wrap(fn() => d1(2, new L, 3, 'y', [1], 'strlen', 'u', new ArrayIterator([]), new K, true)), wrap(fn() => d1(1, new stdClass)), wrap(fn() => d1(1, null, 'abc')), wrap(fn() => d1(1, null, 2)), wrap(fn() => d1(1, null, '3.5', 7)),
  wrap(fn() => d1(1, null, 1.0, 's', 'notarray')), wrap(fn() => d1(1, null, 1.0, 's', [], 'nofunc')), wrap(fn() => d1(1, null, 1.0, 's', [], null, 1.5)), wrap(fn() => d1(1, null, 1.0, 's', [], null, 1, 5)), wrap(fn() => d1(b: 1, a: 'named')), wrap(fn() => d1(1, null, 1.0, 's', [], null, 1, [], 0, 'yes')));
class M { function m(int $a = 1, string ...$s) { return $a . implode(',', $s); } static function st(?M $o = null, $z = self::class) { return $z; } function __construct(public int $p = 3, protected ?array $q = null) {} }
$m = new M; var_dump($m->m(), $m->m(2), $m->m('3', 'a', 'b'), M::st(), M::st($m, 1), (new M(5))->p, wrap(fn() => new M('x')), wrap(fn() => $m->m([])));
$t = 0; for ($i = 0; $i < 30000; $i++) { $t += d1($i)[0] + d2($i, $i)[1] + d3($i)[0] + strlen($m->m($i)) + strlen(d1($i, null, $i, 'ab')[3]); } var_dump($t);
