<?php // The deprecated forms of a callable: raised as the arguments are taken, whether or not the callback is called
set_error_handler(function ($n, $m) { echo "[$m]"; return true; });
class A { function m() { return 1; } static function s($x = 0) { return 1; } }
class B extends A { static function all($t) { $t(); } }
function each_function($c) {
    $calls = [
        'array_map' => fn($a) => array_map($c, $a), 'array_map 2' => fn($a) => array_map($c, $a, $a), 'array_filter' => fn($a) => array_filter($a, $c), 'array_reduce' => fn($a) => array_reduce($a, $c),
        'array_walk' => fn($a) => array_walk($a, $c), 'array_walk_recursive' => fn($a) => array_walk_recursive($a, $c), 'usort' => fn($a) => usort($a, $c), 'uasort' => fn($a) => uasort($a, $c), 'uksort' => fn($a) => uksort($a, $c),
        'array_find' => fn($a) => array_find($a, $c), 'array_find_key' => fn($a) => array_find_key($a, $c), 'array_any' => fn($a) => array_any($a, $c), 'array_all' => fn($a) => array_all($a, $c),
        'array_udiff' => fn($a) => array_udiff($a, $a, $c), 'array_diff_ukey' => fn($a) => array_diff_ukey($a, $a, $c), 'array_uintersect_uassoc' => fn($a) => array_uintersect_uassoc($a, $a, $c, $c),
        'call_user_func' => fn($a) => call_user_func($c), 'call_user_func_array' => fn($a) => call_user_func_array($c, []), 'iterator_apply' => fn($a) => iterator_apply(new ArrayIterator($a), $c), 'preg_replace_callback' => fn($a) => preg_replace_callback('/x/', $c, $a ? 'x' : 'y'),
    ];
    foreach ($calls as $name => $f) foreach ([[], [2, 1]] as $a) { echo $name, ' ', count($a), ': '; try { $f($a); echo "ok\n"; } catch (Throwable $e) { echo $e->getMessage(), "\n"; } }
}
foreach ([['B', 'parent::s'], ['B', 'A::s'], [new B, 'parent::m'], ['B', 's'], ['A', 'parent::s']] as $c) { echo '== ', json_encode($c), "\n"; each_function($c); }
echo "== within the class\n";
class C extends A { static function run() { foreach (['parent::s', 'self::s', ['parent', 's'], ['self', 'parent::s'], ['static', 's']] as $c) { echo json_encode($c), ': '; array_map($c, []); echo '|'; array_map($c, [1]); echo '|'; var_dump(is_callable($c)); } } }
C::run();
echo "== is_callable\n";
foreach ([['A', 'parent::s'], ['B', 'parent::s'], ['B', 'PARENT::nope'], ['B', 'self::s'], ['B', 'static::s'], [new B, 'self::m'], [new B, 'static::m'], ['B', 'A::s'], ['A', 'B::s'], ['B', 'None::s'], ['None', 'parent::s'], ['B', '::s'], ['B', 'parent::'], 'parent::s', 'self::s', 'static::s'] as $c) { echo json_encode($c), ' '; var_dump(is_callable($c)); var_dump(is_callable($c, true)); var_dump(is_callable($c, false, $name), $name); }
echo "== a handler that throws\n";
set_error_handler(function ($n, $m) { throw new Exception($m); });
foreach (['array_map' => fn() => array_map(['B', 'parent::s'], []), 'usort' => function () { $a = [2, 1]; usort($a, ['B', 'parent::s']); }, 'is_callable' => fn() => is_callable(['B', 'parent::s'])] as $n => $f) try { $f(); echo "$n: nothing\n"; } catch (Exception $e) { echo $n, ': ', $e->getMessage(), "\n"; }
