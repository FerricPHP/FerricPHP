<?php
declare(strict_types=1);
// Runs of ZEND_RECV under strict types: no coercion.
function b(int $i, float $f, string $s, bool $t) { return [$i, $f, $s, $t]; }
foreach ([1, '2', 2.0, null, true, 'x', [1]] as $v) { foreach ([0, 1, 2, 3] as $p) { $x = [1, 1.5, 's', false]; $x[$p] = $v; try { echo json_encode(b(...$x)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } } }
try { b(1, 2.0); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
