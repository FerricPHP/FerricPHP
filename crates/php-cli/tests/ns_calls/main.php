<?php
namespace App\Util;

echo "-- declared when the op runs, under the lower-case name\n";
var_dump(\function_exists('App\Util\helper'), function_exists('app\util\helper'));
if (!function_exists('App\Util\helper')) {
    function helper($x = 'h') { return __FUNCTION__ . ":$x"; }
}
if (!function_exists('App\Util\MixedCase')) {
    function MixedCase() { return __FUNCTION__; }
}
if (!\function_exists('App\Util\MixedCase')) {
    function mixedcase() { return 'never'; }
}
$built = 'App\\Util\\' . \ucfirst('helper');
var_dump(
    function_exists('App\Util\helper'),
    function_exists('APP\UTIL\HELPER'),
    function_exists('\App\Util\helper'),
    function_exists('\\app\\util\\mixedcase'),
    function_exists($built),
    function_exists(\strtolower($built)),
    function_exists('helper'),
    function_exists(''),
    function_exists('\\'),
    function_exists('strlen'),
    function_exists('strlen'),
    function_exists('StrLen'),
    function_exists('\strlen'),
    function_exists('App\Util\strlen')
);
echo helper(), ' ', HELPER(1), ' ', MixedCase(), ' ', mixedCASE(), ' ', \App\Util\Helper(2), "\n";

echo "-- the namespace's function, else the global one\n";
function strrev($s) { return 'ns:' . \strrev($s); }
echo strrev('abc'), ' ', \strrev('abc'), ' ', strlen('abcd'), ' ', STRLEN('ab'), ' ',
    StrToUpper('x'), ' ', namespace\strrev('de'), "\n";
require __DIR__ . '/lib.php';
echo glob_helper(1, 2), ' ', GLOB_HELPER(), ' ', \Glob_Helper(3), ' ', top_level(), ' ', Top_Level(), "\n";

echo "-- a site keeps the function it found first\n";
function at_site($v) { return ucfirst($v); }
$out = [];
for ($i = 0; $i < 3; $i++) {
    $out[] = at_site('abc');
    $out[] = ucfirst('xyz');
    if ($i === 0) {
        eval('namespace App\Util; function ucfirst($s) { return "mine:$s"; }');
    }
}
$out[] = ucfirst('new');
echo implode(' ', $out), "\n";

echo "-- undefined, then declared\n";
foreach ([1, 2, 3] as $i) {
    try {
        echo later($i), "\n";
    } catch (\Error $e) {
        echo \get_class($e), ': ', $e->getMessage(), "\n";
    }
    if ($i === 2) {
        eval('namespace App\Util; if (true) { function Later($i) { return "later:$i"; } }');
    }
}
try {
    \Nope_Global(1);
} catch (\Error $e) {
    echo $e->getMessage(), "\n";
}
try {
    Sub\nope();
} catch (\Error $e) {
    echo $e->getMessage(), "\n";
}

echo "-- by name\n";
$f = 'App\Util\MixedCase';
$g = '\app\util\HELPER';
echo $f(), ' ', $g('g'), ' ', \call_user_func('app\util\HELPER', 2), ' ',
    \call_user_func('\App\Util\helper'), ' ', \call_user_func('StrRev', 'abc'), "\n";
var_dump(is_callable('App\Util\nope'), is_callable('App\Util\mixedcase'), is_callable('helper'));

echo "-- declared inside a function\n";
function outer() {
    if (!function_exists(__NAMESPACE__ . '\Inner')) {
        function Inner() { return 'inner'; }
    }
    return inner();
}
var_dump(function_exists('App\Util\inner'));
echo outer(), ' ', outer(), ' ', INNER(), "\n";

echo "-- arguments by reference through either name\n";
function add_one(array &$a) { $a[] = \count($a) + 1; }
$a = [3, 1, 2];
sort($a);
add_one($a);
\App\Util\add_one($a);
preg_match('/b(c)/', 'abcd', $m);
echo implode(',', $a), ' ', implode(',', $m), "\n";

echo "-- what is declared\n";
echo implode("\n", \get_defined_functions()['user']), "\n";
$r = new \ReflectionFunction('app\util\mixedcase');
echo $r->getName(), ' ', $r->getShortName(), ' ', $r->getNamespaceName(), "\n";
echo (new \ReflectionFunction('GLOB_HELPER'))->getName(), "\n";
