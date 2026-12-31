<?php
declare(strict_types=1);
namespace App;
function strcasecmp($a, $b) { return 'ours'; }
$i = 12; $s = 'abc';
echo strcasecmp($s, 'ABC'), \strcasecmp($s, 'ABC'), json_last_error(), \json_last_error(), strlen($s), "\n";
foreach ([0, 1] as $_) {
    try { echo \strcasecmp($i, 'x'); } catch (\TypeError $e) { echo $e->getMessage(), ' @', $e->getLine(), "\n"; }
    try { echo get_cfg_var($i); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
}
function f() { return json_last_error() + pi(); } echo round(f(), 2), "\n";
function g() { yield json_last_error(); yield \strcasecmp('a', 'A'); } echo implode(',', iterator_to_array(g())), "\n";
