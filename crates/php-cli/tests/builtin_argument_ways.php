<?php
// Each part runs more than once: later rounds take what the first resolved.
class S
{
    public $p = 1;
    function m($a, $b) { return [$a, $b, func_num_args()]; }
    static function s($a, $b = 'd') { return "$a-$b"; }
    function get($x = 3) { return $x; }
}
class D { function __construct(public $n) {} function __destruct() { echo "~{$this->n} "; } }
class It extends ArrayIterator { }
function two_arrays()
{
    $r = 5;
    $refs = [1, &$r, 3];
    $f = fn($v, $k) => "$k=$v";
    echo json_encode(array_map($f, ['a' => 1, 'b' => 2], ['a', 'b'])), "\n";
    echo json_encode(array_map(fn($a, $b) => [$a, $b], [1, 2, 3], ['x'])), "\n";
    echo json_encode(array_map(fn($a, $b) => [$a, $b], [], [7, 8])), "\n";
    echo json_encode(array_map($f, [], [])), "\n";
    echo json_encode(array_map([new S, 'm'], $refs, [4 => 1, 9 => 2])), "\n";
    echo json_encode(array_map('S::s', [1, 2], [3])), "\n";
    echo json_encode(array_map(function ($a) { return func_get_args(); }, [1, 2], $refs)), "\n";
    $h = [1, 2, 3, 4];
    unset($h[1]);
    echo json_encode(array_map(fn($a, $b) => [$a, $b], $h, $h)), "\n";
    echo json_encode(array_map(null, [1, 2], ['a'])), "\n";
    try {
        array_map(function ($a, $b) { if ($b == 2) throw new Exception("at $a"); return $a; }, [1, 2], [1, 2]);
    } catch (Exception $e) {
        echo $e->getMessage(), ' ', $e->getTrace()[1]['function'], ' ', count($e->getTrace()[1]['args']), "\n";
    }
    try { array_map(fn($a, $b, $c) => 1, [1], [2]); } catch (Error $e) { echo get_class($e), "\n"; }
    try { array_map(fn($a, $b) => 1, [1], 2); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
function weak($i, $t, $n)
{
    echo htmlspecialchars($i), '|', htmlspecialchars($t), '|', htmlspecialchars($n), '|', bin2hex($i), '|', hex2bin(4100 + $i), '|', strrev(-$i), "\n";
    var_dump(trim($i), str_pad($i, 3, 0, STR_PAD_LEFT), ucwords(PHP_INT_MIN), addslashes(0), nl2br($i), str_replace(1, 2, 121), implode(1, [2, 3]), strtolower($n), strpos('a12', $i), str_contains($i, 2), $i);
    foreach ([fn() => hex2bin([]), fn() => htmlspecialchars($i, 'x'), fn() => htmlspecialchars($i, encoding: [])] as $f) {
        try { $f(); } catch (TypeError $e) { echo $e->getMessage(), ' ', json_encode($e->getTrace()[0]['args']), "\n"; }
    }
    echo htmlspecialchars(1.5), @htmlspecialchars(null), "\n";
}
function skipped()
{
    echo json_encode(str_getcsv('a,"b""c",d', escape: '')), json_encode(str_getcsv("a;b", separator: ';', escape: '\\')), "\n";
    echo json_encode(array_slice([1, 2, 3], 1, preserve_keys: true)), number_format(1234.5, thousands_separator: ' '), htmlspecialchars('<a>&amp;', double_encode: false), "\n";
    try { str_getcsv(separator: ';'); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    echo json_encode(json_decode('{"a":1}', flags: JSON_OBJECT_AS_ARRAY)), var_export(in_array('1', [1], strict: true), true), "\n";
    echo preg_replace_callback('/x/', fn($m) => json_encode(debug_backtrace()[1]['args'][3]), 'axb', flags: 0), "\n";
    echo preg_match('/b/', 'abc', flags: PREG_OFFSET_CAPTURE), json_encode(array_keys([1, 2, 1], filter_value: 1)), "\n";
    try { array_keys([1], strict: true); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
function strings()
{
    echo rawurlencode(str_repeat('eyJpdiI6+/=', 8)), "\n", urlencode(str_repeat('a b~c', 20)), "\n", rawurlencode(str_repeat('a b~c', 20)), "\n";
    var_dump(strlen(str_repeat('ab', 70000)), md5(str_repeat('abc', 999)), str_repeat('x', 300) === implode('', array_fill(0, 300, 'x')));
    echo preg_replace('/(b)(c)?/', '[$1|\2|${1}0|\\\\$x]', 'abcabd'), preg_replace('/z/', '$1', 'abc'), preg_replace('/a/', '', 'banana'), "\n";
}
function methods()
{
    $a = new ArrayObject([3, 1, 2]);
    $a->append(new D(1));
    $a->offsetUnset(3);
    echo count($a), ' ', $a->offsetExists(1) ? 'y' : 'n', "\n";
    $a->exchangeArray([new D(2)]);
    $a->exchangeArray([]);
    echo "\n";
    try { (new ReflectionClass('S'))->getMethod('none'); } catch (ReflectionException $e) { echo $e->getMessage(), "\n"; }
    try { new ReflectionClass('None'); } catch (ReflectionException $e) { echo $e->getMessage(), "\n"; }
    echo (new ReflectionMethod('S', 'get'))->invoke(new S), (new ReflectionMethod('S', 'get'))->invoke(new S, new D(4))->n, "\n";
    echo get_class((new ReflectionClass('D'))->newInstance(5)), "\n";
    var_dump(is_a('It', '\ArrayIterator', true), is_subclass_of(new It([]), 'arrayiterator'), is_a(new It([]), 'None'));
}
function merges()
{
    $list = [1, 2];
    $holes = [1, 2, 3];
    unset($holes[0]);
    $r = 7;
    echo json_encode([array_merge([], $list), array_merge($list, []), array_merge([], $holes), array_merge($holes, []), array_merge([5 => 'a'], []), array_merge([], []), array_merge(['a' => 1], $list, ['a' => 2]), array_merge($list, ['x' => &$r]), array_merge([], ['k' => 1])]), "\n";
}
for ($round = 0; $round < 3; $round++) {
    two_arrays();
    weak(12, true, false);
    skipped();
    strings();
    methods();
    merges();
}
