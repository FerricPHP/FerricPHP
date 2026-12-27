<?php
// Runs of ZEND_RECV as one template.
function a(int $i, string $s, $u, mixed $m, array $r, float $f, bool $b, ?int $n, int $z) { return func_get_args(); }
function b(int $i, int $j, int $k) { return $i + $j + $k; }
function c(string $s, &$r, mixed &$m, int ...$rest) { $r = $s; $m = $rest; return $s; }
function d(float $f, iterable $it, callable $c, object $o, K|int $x = 1) { return [$f, $o::class]; }
function e($p, $q, int $t, $v) { return [$p, $q, $t, $v]; }
class K { function m(int $a, K $k, string $s) { return $a . $s; } static function s(array $a, int $b) { return count($a) + $b; } }
$vals = [1, '2', 2.0, 2.5, null, true, 'x', [1], new stdClass, new K];
function run(callable $f, array $args) { try { echo json_encode($f(...$args)), "\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
$ok = [1, 's', null, null, [], 1.5, true, null, 3];
foreach ($vals as $v) { for ($p = 0; $p < 9; $p++) { $x = $ok; $x[$p] = $v; run('a', $x); } }
for ($n = 0; $n <= 9; $n++) { run('a', array_slice($ok, 0, $n)); }
foreach ($vals as $v) { run('b', [$v, 2, 3]); run('b', [1, $v, 3]); run('b', [1, 2, $v]); run('b', [$v, $v, $v]); run('e', [$v, $v, $v, $v]); run('e', [$v, $v]); }
foreach ($vals as $v) { run([new K, 'm'], [$v, new K, 's']); run([new K, 'm'], [1, $v, 's']); run([new K, 'm'], [1, new K, $v]); run('K::s', [$v, 1]); run('K::s', [[1], $v]); }
foreach ($vals as $v) { run('d', [$v, [], 'strlen', $v]); run('d', [1.5, $v, 'strlen', new K]); run('d', [1.5, [], $v, new K, 2]); }
$r = 1; $m = &$r; var_dump(c('q', $r, $m, 1, 2), $r, $m); try { c('q', $r, $m, 1, 'z'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$ref = 5; $h = &$ref; function byval(int $i, mixed $m, string $s) { return [$i, $m, $s]; } var_dump(byval($ref, $h, 'k'));
$t = 0; for ($i = 0; $i < 20000; $i++) { $t += b($i, 1, 2) + strlen((new K)->m($i, new K, 'ab')) + K::s([$i], $i); } var_dump($t);
$cl = function (int $a, string $b, $c) { return $a . $b . $c; }; var_dump($cl(1, 'b', null), (fn(int $a, int $b) => $a * $b)(3, '4'));
function gen(int $a, string $b) { yield $a; yield $b; } foreach (gen(1, 'g') as $x) echo $x; echo "\n";
try { gen('x', 'y'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
