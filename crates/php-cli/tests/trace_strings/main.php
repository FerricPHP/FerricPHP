<?php
enum Suit { case Hearts; }
class K { function m(...$a) { return new Exception('x'); } static function s($a = null) { return (new self)->m($a, 1.0, 2.5, -0.0, 1e100, NAN, true, false, null, [1], 'short', str_repeat('long', 10), "q'\\\n\x01", Suit::Hearts, new ArrayObject, STDIN, n: 5); } }
function f($x) { return (function ($v) { return K::s($v); })($x); }
$anon = new class { function go() { return f($this); } };
$e = $anon->go();
echo str_replace(__DIR__, '', $e->getTraceAsString()), "\n";
echo str_replace(__DIR__, '', (string) $e), "\n";
// A trace set by hand: missing and wrong elements, references, extra keys.
$r = new ReflectionProperty(Exception::class, 'trace');
$file = 'ref.php'; $line = 7; $cls = "A\0anon"; $fn = 'viaRef'; $args = [1, 'two']; $arg = 'refarg';
$frame = ['file' => 'x.php', 'line' => 3, 'function' => 'g', 'args' => [&$arg, 'k' => &$args]];
$traces = [
    [],
    [[]],
    [['function' => 'only']],
    [['file' => 'a.php', 'function' => 'noLine', 'args' => []]],
    [['file' => 1, 'line' => 2, 'function' => 'badFile']],
    [['file' => 'a.php', 'line' => '2', 'function' => 'badLine']],
    [['class' => 5, 'type' => [], 'function' => 1.5]],
    [['file' => 'a.php', 'line' => 1, 'class' => 'C', 'type' => '::', 'function' => 'f', 'args' => 'nope']],
    ['str', 5 => 7, 'key' => null, ['function' => 'afterBad']],
    [['file' => &$file, 'line' => &$line, 'class' => &$cls, 'type' => '->', 'function' => &$fn, 'args' => &$args]],
    [&$frame, $frame],
    [['args' => [1], 'function' => 'reordered', 'extra' => 1, 'line' => 9, 'file' => 'z.php', 7 => 'int key', 'object' => new stdClass]],
];
foreach ($traces as $i => $t) {
    $x = new Exception("t$i");
    $r->setValue($x, $t);
    echo "-- $i\n", $x->getTraceAsString(), "\n";
}
ini_set('zend.exception_string_param_max_len', '3');
echo str_replace(__DIR__, '', K::s('abcdef')->getTraceAsString()), "\n";
function thrower(string $s, int ...$n) { throw new LogicException($s); }
try { thrower('named', 1, 2); } catch (Exception $e) { echo str_replace(__DIR__, '', $e->getTraceAsString()), "\n"; }
