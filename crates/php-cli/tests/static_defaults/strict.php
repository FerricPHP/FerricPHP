<?php
declare(strict_types=1);
const NSTR = '12'; const NUM = 7;
class A { static int $i = NSTR; } class B { static float $f = NUM; } class C { static string $s = NUM; }
foreach (['A' => 'i', 'B' => 'f', 'C' => 's'] as $c => $p) try { var_dump($c::$$p); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
