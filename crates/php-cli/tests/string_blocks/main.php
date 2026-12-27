<?php
// Functions that work on sixteen or more bytes a step: every length around
// the steps, every place of the byte they look for.
$sum = [];
function note($name, $value) { global $sum; $sum[$name] = md5(($sum[$name] ?? '') . serialize($value)); }
for ($n = 0; $n < 70; $n++) {
    $plain = substr(str_repeat('abcdefghijklmnopqrstuvwxyz0123456789', 3), 0, $n);
    for ($at = 0; $at <= $n; $at++) {
        foreach (["'", '"', '\\', "\0", 'K', "\xe9", '=', ' '] as $c) {
            $s = $at < $n ? substr_replace($plain, $c, $at, 1) : $plain;
            note('addslashes', addslashes($s)); note('stripslashes', stripslashes(addslashes($s)));
            note('strcmp', [strcmp($s, $plain), strcmp($plain, $s), strcmp($s, $s . 'x'), strncmp($s, $plain, 20), $s <=> $plain]);
            note('strcasecmp', [strcasecmp($s, strtoupper($plain)), strcasecmp($plain, $s), strncasecmp($s, $plain, 33)]);
            note('replace', [str_replace($c, '', $s), str_replace($c, 'long one', $s, $k), $k, str_replace('ab', $c, $s), str_ireplace(strtolower($c), '#', $s), str_ireplace('CDE', $c, $s, $k), $k]);
            note('explode', [explode($c, $s), explode($c, $s, 1), explode($c, $s, 2), explode($c, $s, -1), explode($c, $s, 0)]);
            note('base64', [$e = base64_encode($s), base64_decode($e), base64_decode($e, true)]);
            note('base64 dirty', [base64_decode($s), base64_decode($s, true), base64_decode(substr_replace($e, $c, $at, 0)), base64_decode(substr_replace($e, $c, $at, 0), true)]);
            note('case', [ucfirst($s), lcfirst(strtoupper($s)), strtoupper($s), strtolower($s)]);
            note('search', [strpos($s, $c), strrpos($s, $c), substr_count($s, $c), stripos($s, strtoupper($c)), strstr($s, $c)]);
        }
    }
}
foreach ($sum as $name => $md5) { echo "$name $md5\n"; }
var_dump(base64_decode('YQ=='), base64_decode('YQ=', true), base64_decode('YQ', true), base64_decode('Y', true), base64_decode('YWJj=ZGVm'), base64_decode('YWJj=ZGVm', true), base64_decode("YW Jj\nZGVm", true));
$aaa = str_repeat('a', 100);
var_dump(str_replace('aa', 'b', $aaa), str_replace('aa', 'aaa', $aaa . 'x', $n), $n, str_ireplace('AA', 'Aa', $aaa) === str_repeat('Aa', 50), substr_count($aaa, 'aaa'), count(explode('aa', $aaa)), count(explode('a', $aaa, 7)));
var_dump(str_ireplace(['A', 'b'], ['b', 'C'], ['x' => 'aAbB', 'y' => 5, 'z' => ['a']], $n), $n, str_ireplace('', 'x', 'abc'), str_replace('b', 'b', 'abc'), str_ireplace("É", 'e', "é É"));
$o = new stdClass; $r = 5; $x = [1, $o, 'a' => [1]]; $l = [&$r, [1, 2], $o];
$m = array_merge_recursive($l, [3, [4]], [], $l); $r = 6; var_dump($m, $m[2] === $o);
var_dump(array_merge_recursive([1, 2], ['a' => 1]), array_merge_recursive(['a' => [1]], [5], ['a' => 2, 'b' => null], ['b' => 1]), array_merge_recursive([], []), array_merge_recursive([1]));
// mb_substr(): valid and broken UTF-8 around every start and length.
$all = '';
foreach (['', 'abc', str_repeat('aé€😀', 20), str_repeat('x', 40) . 'é' . str_repeat('y', 40), "ab\x80cd", "é\xc3", "\x80\x80abc", "a\xe2\x82bcé", str_repeat('é', 40) . "\xff" . str_repeat('z', 9), "\xed\xa0\x80abc", "a\xf4\x90\x80\x80b"] as $s) {
    for ($from = -5; $from < 90; $from += $from < 6 ? 1 : 7) {
        foreach ([null, -2, 0, 1, 2, 3, 15, 16, 31, 32, 33, 80, PHP_INT_MAX] as $take) { $all .= mb_substr($s, $from, $take) . '|' . mb_substr($s, $from, $take, 'UTF-8') . '|' . mb_substr($s, $from, $take, 'SJIS') . "\n"; }
    }
}
echo md5($all), "\n";
interface Drawn { function draw(); } abstract class Base1 { private function own() {} protected static function made() {} } class Sub1 extends Base1 implements Drawn { function draw() {} function __call($n, $a) {} }
foreach ([new Sub1, new ArrayObject, new DateTime('2024-01-01'), fn() => 1, new IteratorIterator(new ArrayIterator([])), (function () { yield 1; })(), 'Sub1', 'Drawn', 'ArrayObject', 'Closure', 'Nope'] as $c) {
    $line = is_object($c) ? $c::class : $c;
    foreach (['draw', 'DRAW', 'own', 'made', '__call', 'other', 'count', 'format', '__invoke', 'seek', 'getInnerIterator', 'next', ''] as $m) { $line .= ' ' . (int) method_exists($c, $m); }
    echo $line, "\n";
}
// array_replace_recursive(): the arguments stay as they are, whoever shares them.
$in = ['p' => ['q' => 1, 'r' => [1, 2]]]; $a = ['k' => $in, 'l' => [1, [2, 3]], 'm' => 5, 'n' => [1]]; $b = ['k' => ['p' => ['r' => [1 => 'new'], 's' => 3]], 'l' => [1 => [5 => 6]], 'm' => [1], 'n' => 7, 'o' => [[]]];
$before = serialize([$a, $b, $in]); echo json_encode(array_replace_recursive($a, $b, $b, ['k' => ['p' => []]])), "\n"; var_dump(serialize([$a, $b, $in]) === $before);
$v = [1, 'z' => [1]]; $a = ['ref' => &$v, 'x' => 1]; echo json_encode(array_replace_recursive($a, ['ref' => ['z' => [2], 'y' => 3]])), json_encode($v), "\n";
$c = ['a' => []]; $c['a']['self'] = &$c['a']; try { array_replace_recursive($c, $c); echo "no error\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
$d = ['a' => ['b' => ['c' => 1]]]; echo json_encode(array_replace_recursive($d, $d, $d)), json_encode($d), "\n";
// array_search() of a word among everything `==` compares it with.
$all = [0, null, false, '', 'abd', 5 => 'abc', 'k' => 'abc', -3 => 1.5]; var_dump(array_search('abc', $all), array_search('ABC', $all), array_search('abc', [0, true, 'abc']), array_search('INF', [1, INF, 'INF']), array_search('zz', []), in_array('abc', [0, 0.0, null]), array_search(':', [':', 1]), array_search('a', ['x' => 'b', 'y' => 'a']));
unset($all[4], $all[0]); var_dump(array_search('abc', $all)); class Shown { function __toString() { return 'abc'; } } var_dump(array_search('abc', [1, new Shown, 'abc']));
// Lists unpacked into arrays: references, holes, string keys, the next index.
$one = 1; $two = 2; $l = [&$one, 5, [6]]; $only = [7]; $q = &$only[0]; unset($q); $r = [...$l, 8, ...$only, ...[], ...$l]; $one = 'changed'; var_dump($r);
$holes = [1, 2, 3, 4]; unset($holes[1]); var_dump([...$holes, 9], [5 => 'a', ...$holes], ['a' => 1, ...$holes, ...['a' => 2, 'b' => 3]], [...[], ...[]], [...['x' => 1], ...[2]]);
try { var_dump([PHP_INT_MAX => 1, ...[2]]); } catch (Error $e) { echo $e->getMessage(), "\n"; }
$m = PHP_INT_MAX; try { var_dump([$m - 1 => 1, ...[2, 3]]); } catch (Error $e) { echo $e->getMessage(), "\n"; }
$src = [1, 2]; $copy = [...$src]; $copy[] = 3; var_dump($src === [1, 2], $copy, [...$src] === $src, [-5 => 'x', ...$src]);
// property_exists() by the name of a class, in any case, before and after it is there.
class Has { public $a; protected static $s; private $p; } class Inherits extends Has {} foreach (['Has', 'has', '\\Has', 'HAS', 'Inherits', 'Not', ''] as $c) { foreach (['a', 's', 'p', 'A', ''] as $p) { echo (int) property_exists($c, $p); } echo ' '; } echo "\n";
// PREG_SET_ORDER: groups that took no part, in the middle and at the end.
foreach (['/(a)(x)?(b)?/', '/a|()/', '/(?<n>a)(b)?/', '/z/', '/(a)|(b)|(c)/', '/\b/u'] as $re) { foreach (['ab a xab abc', '', "caé b"] as $s) { $m = 'old'; var_dump(preg_match_all($re, $s, $m, PREG_SET_ORDER)); echo json_encode($m), "\n"; } }
$m = 5; var_dump(@preg_match_all('/a/u', "a\xff", $m, PREG_SET_ORDER), $m, preg_last_error(), preg_match_all('/a(b)?/', 'aab', $m, PREG_SET_ORDER | PREG_OFFSET_CAPTURE)); echo json_encode($m), "\n"; try { preg_match_all('/a/', 'a', $m, PREG_SET_ORDER | PREG_PATTERN_ORDER); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
