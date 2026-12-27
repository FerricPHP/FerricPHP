<?php
// The handler of the "Undefined variable" warning gives the variable a value.
set_error_handler(function ($no, $m) { echo "[$m] "; $GLOBALS['a'] = 5; $GLOBALS['b'] = 'x'; return true; });
var_dump($a === 5); unset($a);
var_dump(5 !== $a); unset($a);
var_dump($a === 'z'); unset($a);
var_dump($a === $a); unset($a, $b);
var_dump($a === $b); unset($a, $b);
var_dump($a === null, $a === null); unset($a);
var_dump(false !== $a); unset($a);
var_dump($a == 5); unset($a);
var_dump($a < 6); unset($a);
var_dump(is_int($a)); unset($a);
var_dump(isset($a), empty($a), $a ?? 'none');
var_dump("p$a"); unset($a);
var_dump("$a-"); unset($a, $b);
var_dump("$a-$b-$a"); unset($a, $b);
var_dump("$b$a"); unset($a, $b);
var_dump($b . $a); unset($a, $b);
var_dump($a . 'k'); unset($a);
var_dump($a + 1); unset($a);
$s = 's'; $s .= $a; var_dump($s); unset($a);
echo $a, "|\n"; unset($a);
if ($a) { echo "yes\n"; } unset($a);
set_error_handler(function ($no, $m) { $GLOBALS['a'] = new class { public function __toString() { return 'object'; } }; return true; });
var_dump("p$a"); unset($a); var_dump("$a, $a"); unset($a);
set_error_handler(function ($no, $m) { $GLOBALS['a'] = 1; throw new Exception($m); });
foreach ([fn() => 0, 1, 2] as $i => $_) { unset($a); try { match ($i) { 0 => "p$a", 1 => $a === 1, 2 => "q$a-$a" }; } catch (Exception $e) { echo $e->getMessage(), "\n"; } }
