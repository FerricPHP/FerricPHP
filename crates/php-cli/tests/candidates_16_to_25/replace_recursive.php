<?php
// Expected output: PHP 8.5, see ../candidates_16_to_25_fast_paths.rs.
class D { public function __construct(public $n) {} public function __destruct() { echo "~{$this->n} "; } }
const T = [[1, 2], 'a' => 3];
function show($f) { try { echo json_encode($f()), "\n"; } catch (Error $e) { $t = $e->getTrace()[0]; echo get_class($e), ': ', $e->getMessage(), ' in ', $t['function'], ' ', json_encode($t['args'] ?? null), "\n"; } }
show(fn() => array_replace_recursive([T], T));
show(fn() => array_replace_recursive([[T]], [T]));
show(fn() => array_replace_recursive(['x' => ['y' => T]], ['x' => T], ['x' => ['y' => ['a' => T]]]));
show(function () { $t = [[mt_getrandmax()], 'a' => 3]; return array_replace_recursive([[$t]], [$t]); });
show(function () { $t = [[mt_getrandmax()], 'a' => 3]; return array_replace_recursive([7, [$t]], [8, $t]); });
show(function () { $t = [[mt_getrandmax()], 'a' => 3]; return array_replace_recursive([7, [$t]], [1 => [5 => 1]], [8, $t]); });
$x = array_replace_recursive([new D(4), [new D(5)]], [1 => [new D(6)]], [0 => 1]); echo "after "; unset($x); echo "\n";
$n = [new D(5)]; $x = array_replace_recursive([new D(4), $n], [1 => [new D(6)]], [0 => 1]); echo "after "; unset($n); echo "n "; unset($x); echo "\n";
$a = [new D(4), [new D(5)]]; $x = array_replace_recursive($a, [1 => [new D(6)]], [0 => 1]); echo "after "; unset($a); echo "a "; unset($x); echo "\n";
$a = [1, [2, 3], 'k' => ['z' => 1]]; next($a); $a = array_replace_recursive($a, ['k' => ['z' => 2, 'q' => 5]], [9 => [1]]); echo json_encode($a), key($a), "\n";
function own() { $a = range(1, 5); next($a); next($a); return $a; }
$r = array_replace_recursive(own(), [7 => 1]); echo json_encode($r), key($r), "\n"; $r[] = 1; echo array_key_last($r), "\n";
$r = array_replace_recursive(own()); echo key($r), "\n";
$l = own(); $l[1] = &$q; $q = [1]; $r = array_replace_recursive($l, [1 => [2]]); echo json_encode([$r, $q]), "\n";
