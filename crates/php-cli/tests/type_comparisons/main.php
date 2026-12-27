<?php
// `===` and `!==` with null, false and true ask for the type alone.
class D { public function __construct(public string $n) {} public function __destruct() { echo "~$this->n "; } }
class P { public ?int $typed; public $plain; public static $s = false; }
function id($v) { return $v; }
function &ref(array &$a) { return $a[0]; }
function show(string $what, bool ...$b) { echo str_pad($what, 14), implode(' ', array_map(fn($x) => $x ? 'T' : 'f', $b)), "\n"; }
$f = fopen('php://memory', 'r'); $closed = fopen('php://memory', 'r'); fclose($closed);
$values = ['null' => null, 'false' => false, 'true' => true, 'zero' => 0, 'one' => 1, 'float' => 0.0, 'empty' => '', 'string' => str_repeat('x', 3),
    'array' => [], 'list' => [null], 'object' => new P, 'resource' => $f, 'closed' => $closed];
foreach ($values as $k => $v) {
    $r = &$v;
    show($k, $v === null, null === $v, $v !== null, null !== $v, $v === false, false === $v, $v !== false, $v === true, true !== $v);
    show(" reference", $r === null, $r !== null, false === $r, $r !== true);
    show(" result", id($v) === null, id($v) !== null, false === id($v), id($v) !== false, true === id($v));
    show(" negated", !($v === null), !($v !== null), !(id($v) === false));
    unset($r);
    $n = 0;
    if ($v === null) { $n |= 1; }
    if ($v !== null) { $n |= 2; }
    if (false !== id($v) && true !== $v) { $n |= 4; }
    while (id($v) === true) { $n |= 8; break; }
    echo ' ', $n, ' ', id($v) === null ? 'a' : 'b', ' ', $v !== false ?: 'c', ' ', match (true) { $v === null => 'n', $v === false => 'f', default => 'd' }, "\n";
}
echo "constants\n";
const N = null;
define('F', false);
show('', null === null, null !== null, true === false, N === null, F !== false, PHP_INT_SIZE === null, [1] === null, null === false);
echo "places\n";
$o = new P; $a = ['k' => null, 'l' => [false]]; $list = [null];
show('', $o->plain === null, $a['k'] === null, $a['l'][0] !== false, P::$s === false, ref($list) === null, ($x = id(false)) === false, $x !== false);
try { var_dump($o->typed === null); } catch (Error $e) { echo $e->getMessage(), "\n"; }
var_dump(@$a['none'] === null, $a['none'] !== null);
echo "undefined\n";
function undefined() {
    var_dump($u === null); var_dump(null !== $u); var_dump($u === false, $u !== true);
    if ($u === null) { echo "null\n"; }
    if ($u !== false) { echo "not false\n"; }
}
undefined();
function changed() {
    global $w;
    var_dump($GLOBALS['w'] ?? 'unset');
    var_dump($w === null);
}
set_error_handler(function ($no, $m) { echo "[$m] "; $GLOBALS['late'] = 5; return true; });
changed();
var_dump($late === null); var_dump($late === null);
set_error_handler(function ($no, $m) { throw new Exception($m); });
function thrown() { try { $d = new D('kept'); return [id($d), $gone === null]; } catch (Exception $e) { echo $e->getMessage(), "\n"; } }
thrown(); echo "\n";
restore_error_handler(); restore_error_handler();
echo "released\n";
var_dump(id(new D('one')) === null);
if (id(new D('two')) !== null) { echo "then\n"; }
$d = new D('three');
if (id($d) !== null) { echo "held\n"; }
if (id([$d, new D('four')]) === false) { echo "no\n"; } else { echo "else\n"; }
$s = str_repeat('ab', 20); for ($i = 0; $i < 3; $i++) { if (id($s) === null || id($s . $i) === false) { echo "no\n"; } }
echo strlen($s), "\n"; $d = null; echo "\n";
echo "narrowed\n";
function narrow($x) {
    if ($x === null) { return [is_null($x), isset($x), $x === null, $x ?? 'd']; }
    if ($x !== false) { return [$x === false, isset($x), $x === true, is_bool($x)]; }
    return [$x, $x === false, !$x, is_int($x)];
}
foreach ([null, false, true, 7, 'x'] as $x) { echo json_encode(narrow($x)), "\n"; }
function loop($max) { $r = false; $i = 0; while ($r === false) { if (++$i === $max) { $r = null; } } return $r === null ? $i : -1; }
echo loop(5), "\n";
