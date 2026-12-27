<?php
function fl($n) { $s = 0.0; $t = 1; $c = 0; for ($x = 0.5; $x < $n; $x += 1.25) { $s += $x * 2; $t = $t * 1.0001 - $x + 3; $s -= 1; $s *= 0.999; if ($s <= $t) { $c++; } if ($x < 7) { $c += 2; } $u = 3 - $x; $w = $x + $c; } return [$s, $t, $c, $x, $u, $w]; }
var_dump(fl(5000), fl(2.5), fl(NAN), fl(-INF), fl(40000));
function nan($a, $b) { $r = ''; if ($a < $b) { $r .= 'lt '; } else { $r .= 'nlt '; } if ($a <= $b) { $r .= 'le '; } else { $r .= 'nle '; } if (!($a < $b)) { $r .= 'N1 '; } while ($a <= $b) { $r .= 'w'; break; } return $r . var_export($a + $b, true) . ' ' . var_export($a - $b, true) . ' ' . var_export($a * $b, true); }
foreach ([0, 1, -1, 0.0, -0.0, 1.5, NAN, INF, -INF, PHP_INT_MAX, PHP_INT_MIN, 9007199254740993, 1e19, 9.2233720368547758e18] as $a) foreach ([0, 2, 0.0, -0.0, 1.5, NAN, INF, -INF, PHP_INT_MAX, PHP_INT_MIN, 9007199254740993, 9.2233720368547758e18] as $b) echo nan($a, $b), "\n";
