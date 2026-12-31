<?php
// The variables of the code around an eval, during it and after: what the eval
// took over, what code inside it took over, and what it left alone.
$a = 1; $b = 'b'; $c = [1]; $d = null; $e = 5; $f = 'f';
eval('$a = $a + 1;');
var_dump($a, $b);
eval('$new = $a; unset($b);');
var_dump($new, isset($b), array_key_exists('b', $GLOBALS));
$b = 'again';
eval('echo $b, "\n"; eval(\'$c[] = 2; $e++; $z = "z";\'); echo $e, "\n";');
var_dump($c, $e, $z);
// The inner one names what the outer does not.
eval('eval(\'$f = strrev("made"); unset($d);\');');
var_dump($f, isset($d), array_key_exists('d', $GLOBALS));
$d = 'back';
function change() { global $e; $e = 'global'; $GLOBALS['f'] = 'through GLOBALS'; unset($GLOBALS['c']); eval('$GLOBALS["a"] = "in a function";'); }
eval('$x = 1; change(); $x++;');
var_dump($a, isset($c), $d, $e, $f, $x);
$c = 'c';
eval('${"a" . ""} = "by name"; ${"made"} = 1; extract(["d" => "extracted", "late" => 2]);');
var_dump($a, $d, $made, $late, $c);
$r = &$a;
eval('$r = "referenced"; $s = &$c; $s = "too";');
var_dump($a, $c, $s);
try { eval('$e = "thrown"; throw new Exception("x");'); } catch (Exception $x) { var_dump($e, $x->getMessage()); }
eval('$one = 1; $two = 2; $three = 3; $four = 4; $five = 5; $six = 6; $seven = 7; $eight = 8; $nine = $a;');
var_dump($nine, $one);
var_dump(array_diff(array_keys($GLOBALS), ['_GET', '_POST', '_COOKIE', '_FILES', '_SERVER', '_ENV', '_REQUEST', 'argv', 'argc']));

function f($p, $q = 'q')
{
    $l = 'l'; $m = 'm'; $n = 'n'; $o = 'o';
    eval('$p = $p . "!"; $fresh = 1;');
    eval('unset($q); eval(\'$l = "inner"; unset($m);\');');
    var_dump(isset($q), $l, isset($m), $n, $fresh, compact('p', 'n'));
    $m = 'new'; $q = 'new q';
    eval('foreach (["n", "o"] as $k) { $$k .= $k; } $all = array_keys(get_defined_vars());');
    var_dump($all, $n, $o, $m, $q);
    $g = eval('return function () use (&$m, $o) { $m = $m . $o; return get_defined_vars(); };');
    var_dump($g(), $m);
    $gen = (function () use ($p) { $w = 1; eval('$w = 2; $v = "v";'); yield $w; eval('$w .= $v; unset($v);'); yield $w; yield isset($v); })();
    foreach ($gen as $y) { eval('var_dump($y);'); }
    return get_defined_vars();
}
var_dump(array_keys(f('p')));
