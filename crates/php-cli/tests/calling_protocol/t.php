<?php
function a($x, $y) { return $x . $y; }
function b(int $x, ?string $y, array|bool $z) { return [$x, $y, $z]; }
function c(int &$r, float $f) { $r++; return $f; }
class K { function m(self $o, int ...$rest) { return count($rest); } static function s(callable $c, iterable $i) { return $c($i); } }
echo a(1, 2), "\n"; var_dump(b(3, null, false), b("5", "s", [1]));
$n = 1; var_dump(c($n, 2), $n);
$k = new K; var_dump($k->m($k, 1, 2), K::s('count', [1, 2, 3]));
try { a(1); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), ' @', $e->getLine(), "\n"; }
try { b("x", null, true); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), ' @', $e->getLine(), "\n"; }
try { b(1, 2, 3.5); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
try { $k->m(new stdClass); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
$f = function (int $a, $b) { return $a + $b; }; var_dump($f(1, 2), $f("3", 4.5));
$g = Closure::bind(function (K $q, $w) { return get_class($q) . $w; }, null, K::class); var_dump($g($k, 'z'));
function gen(int $a, $b) { yield $a; yield $b; } foreach (gen(1, 'x') as $v) var_dump($v);
$s = 0; for ($i = 0; $i < 20000; $i++) { $s += strlen(a($i, 'q')) + b($i, 'x', true)[0]; } echo $s, "\n";
