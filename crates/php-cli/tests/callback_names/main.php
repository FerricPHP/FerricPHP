<?php
namespace App { function Twice($x) { return $x . $x; } }
namespace {
function plain($x) { return "p$x"; }
function MixedCase($x) { return "M$x"; }
function cmp($a, $b) { return $a <=> $b; }
class K { static function up($x) { return strtoupper($x); } function me($x) { return "me$x"; } static function __callStatic($n, $a) { return "$n!" . $a[0]; } }
$names = ['plain', 'PLAIN', 'Plain', '\plain', '\PLAIN', '\\\\plain', 'mixedcase', 'MixedCase', 'MIXEDCASE', '\MixedCase', 'App\twice', 'app\Twice', '\App\Twice',
    'strtoupper', 'StrToUpper', '\strtoupper', 'K::up', 'k::UP', '\K::up', 'K::magic', 'K::me', 'late', 'LATE', 'nope', '', '\\', ':', '::', 'plain ', 'a:b'];
function each_way(array $names) {
    foreach ($names as $n) {
        $r = [json_encode($n), is_callable($n) ? 'yes' : 'no', is_callable($n, true) ? 'yes' : 'no', function_exists($n) ? 'yes' : 'no'];
        $ways = [
            fn () => call_user_func($n, 'a'), fn () => call_user_func_array($n, ['a']), fn () => implode(',', array_map($n, ['a', 'b'])),
            fn () => $n('a'), fn () => preg_replace_callback('/a/', $n, 'a-a'), fn () => implode(',', array_filter(['a', ''], $n)),
        ];
        foreach ($ways as $w) {
            try { $r[] = $w(); } catch (\Throwable $e) { $r[] = get_class($e) . ': ' . $e->getMessage(); }
        }
        echo implode(' | ', $r), "\n";
    }
}
set_error_handler(function ($no, $msg) { echo "[$msg]\n"; return true; });
each_way($names);
echo "-- declared since\n";
eval('function Late($x) { return "late$x"; }');
each_way(['late', 'LATE', '\Late', 'plain']);
$l = [3, 1, 2]; usort($l, 'cmp'); echo implode($l), "\n"; $l = [3, 1, 2]; usort($l, 'CMP'); echo implode($l), "\n"; $l = [3, 1, 2]; usort($l, '\Cmp'); echo implode($l), "\n";
$built = 'pl' . strrev('nia'); echo call_user_func($built, 1), call_user_func(strtoupper($built), 2), "\n";
array_walk($l, 'MIXEDCASE'); echo array_reduce([1, 2], 'max', 0), "\n";
}
