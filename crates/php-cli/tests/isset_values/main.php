<?php
// isset() and empty() of a variable read its value where it is.
class D { public $p = 1; public function __destruct() { echo "~D "; } }
$f = fopen('php://memory', 'r'); $closed = fopen('php://memory', 'r'); fclose($closed);
$values = ['null' => null, 'false' => false, 'true' => true, 'zero' => 0, 'minus' => -1, 'float' => 0.0, 'negative zero' => -0.0, 'nan' => NAN, 'half' => 0.5,
    'empty' => '', '"0"' => '0', '"00"' => '00', '"0.0"' => '0.0', 'space' => ' ', 'long' => str_repeat('0', 40), 'array' => [], 'list' => [0], 'emptied' => (function () { $a = [1]; unset($a[0]); return $a; })(),
    'object' => new D, 'closure' => fn() => 1, 'resource' => $f, 'closed' => $closed];
function local($v) { $w = $v; $r = &$w; return [isset($v), empty($v), isset($r), empty($r), !isset($v), !empty($v), isset($v, $w), isset($none), empty($none), isset($v, $none)]; }
foreach ($values as $k => $v) {
    echo str_pad($k, 14);
    foreach (local($v) as $b) { echo $b ? 'T' : 'f', ' '; }
    if (isset($v)) { echo 'set '; }
    if (!isset($v)) { echo 'not set '; }
    if (empty($v)) { echo 'empty '; } else { echo 'filled '; }
    if (!empty($v)) { echo 'filled'; }
    echo isset($v) ? '+' : '-', empty($v) ? '-' : '+', "\n";
}
unset($v);
var_dump(isset($v), empty($v));
$o = new D; $copy = $o; $n = 0;
for ($i = 0; $i < 5; $i++) { if (isset($o) && !empty($o) && isset($copy)) { $n++; } }
echo $n, ' '; $o = null; echo 'one left '; $copy = null; echo "none left\n";
$big = range(1, 3); $same = $big;
if (isset($big) && !empty($big)) { $big[] = 4; }
echo count($big), count($same), "\n";
function param(?array $a = null, string ...$rest) { return (isset($a) ? 'a' : '-') . (empty($rest) ? '-' : 'r'); }
echo param(), param([]), param([1], 'x'), param(rest: 'y'), "\n";
unset($values);
echo "end\n";
