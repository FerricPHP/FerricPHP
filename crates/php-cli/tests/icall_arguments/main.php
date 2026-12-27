<?php
// Builtins called with values, references, temporaries and by name: the ways the short call entries take and leave.
namespace A;
class D { public function __construct(public string $n = 'd') {} public function __destruct() { echo "~$this->n "; } }
function id($v) { return $v; }
function say($v) { echo \json_encode($v, JSON_PARTIAL_OUTPUT_ON_ERROR), "\n"; }
function tried(callable $f) { try { say($f()); } catch (\Throwable $e) { echo $e::class, ': ', $e->getMessage(), "\n"; } }
$list = ['b' => 'x', 'a' => 'y']; $ref = &$list; $s = 'hello world'; $sr = &$s;
foreach (['count', 'strlen', 'current', 'key', 'array_key_first', 'array_key_last', 'is_array', 'is_countable', 'is_iterable', 'gettype', 'intval', 'floatval', 'boolval', 'abs', 'ord', 'chr', 'is_numeric', 'array_is_list'] as $f) {
    echo "$f\n";
    foreach ([$list, $s, 'q', 65, -1.5, null, true, new \ArrayObject([1])] as $v) {
        tried(fn() => $f($v)); tried(fn() => $f(id($v)));
    }
    tried(fn() => $f(...[$list])); tried(fn() => \call_user_func($f, $list)); tried(fn() => \call_user_func_array($f, [&$s]));
    tried(fn() => $f()); tried(fn() => $f(1, 2));
}
say([count($ref), count(value: $ref), strlen($sr), current($ref), key($ref), key(array: $ref), current([3, 4]), count([1, id(2)])]);
next($list); say([current($list), key($list), current($ref), current(id($list))]); next($list); say([current($list), key($list)]);
$held = [1]; $byref = [&$held]; say(current($byref)); $held[] = 2; say(current($byref));
echo "released\n";
say(count([new D('one'), new D('two')])); say(key([new D('three')])); $o = current([new D('four')]); echo "held\n"; $o = null; echo "\n";
say(\array_diff(['a' => 1, 'b' => 2, 3], [2])); $x = [1, 2, 3]; $y = [2]; $rx = &$x; $ry = &$y;
say(\call_user_func_array('array_diff', [&$x, &$y])); say(\array_diff($rx, $ry)); say(\array_diff($x, [1], [2], [3], [4])); say(\array_diff(...[$x, $y]));
say(\array_unique([1, '1', 2, 2.0])); say(\array_unique(array: [3, 3])); say(\str_pad('x', 5, '-', STR_PAD_BOTH)); say(\str_pad(string: 'x', length: 3)); say(\str_pad($sr, 13, pad_string: '.'));
say(\ucwords($sr)); say(\ucwords('a-b c', '-')); say(\array_fill_keys(['a', 5], id([]))); say(\array_combine($x, $x)); say(\nl2br("a\nb")); say(\addslashes("a'b")); say(\strrev($s)); say(\wordwrap($s, 5, "\n", true));
foreach (['array_diff', 'array_unique', 'str_pad', 'ucwords', 'array_combine', 'nl2br', 'strrev', 'str_repeat', 'array_product', 'trim', 'strtolower'] as $f) {
    echo "$f\n"; tried(fn() => $f()); tried(fn() => $f(null)); tried(fn() => $f([1], 'x')); tried(fn() => $f('4', 2)); tried(fn() => $f(new D($f), 1)); tried(fn() => $f([1], [1, 2])); echo "\n";
}
\set_error_handler(function ($n, $m) { throw new \Exception($m); });
tried(fn() => \strrev(null)); tried(fn() => \ucwords(null)); tried(fn() => strlen(null)); \restore_error_handler();
