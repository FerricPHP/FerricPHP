<?php
// The same evaluation asked for again: while it runs, after it failed, by a trait, an interface's constant, a parent's private property.
spl_autoload_register(function ($c) { echo "load $c, "; echo A::$lit, "\n"; eval("class $c { const V = 5; }"); });
class A { static $lit = 1; static $a = Dep::V; }
for ($i = 0; $i < 3; $i++) try { var_dump(A::$lit); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
trait Tr { static $x = 1; static $k = MISSING; }
set_error_handler(function ($n, $m) { echo "[$n] $m\n"; return true; });
try { var_dump(Tr::$x); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
define('MISSING', 3);
var_dump(Tr::$k);
class Dep1 { #[Deprecated] const OLD = 1; } class UsesOld { static $s = Dep1::OLD; static $bad = NOTHERE; }
for ($i = 0; $i < 2; $i++) try { var_dump(UsesOld::$s); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
interface I { const C = NOTHERE; } class Im implements I { static $s = 1; }
try { var_dump(Im::$s); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
class P1 { private static $h = NUMBER; static function h() { return self::$h; } } class C1 extends P1 { static $z = 1; }
try { var_dump(C1::$z); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
define('NUMBER', 4); var_dump(C1::$z, C1::h());
class Weak { public int $p = Dep2::S; } class Dep2 { const S = '12'; }
try { var_dump(new Weak); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
class Fd { public float $f = 7; static float $g = 7; const float H = 7; }
var_dump((new ReflectionProperty('Fd', 'g'))->getDefaultValue(), (new ReflectionProperty('Fd', 'f'))->getDefaultValue(), get_class_vars('Fd'));
echo new ReflectionProperty('Fd', 'g'), new ReflectionProperty('Fd', 'f');

// What a child declares again: a constant of the parent is not needed then, a property still is.
class B2 { const X = NOTHERE; } class C2 extends B2 { const X = 42; static $k = 1; }
class B3 { public $p = NOTHERE; } class C3 extends B3 { public $p = 1; static $k = 2; }
class B4 { static $q = NOTHERE; } class C4 extends B4 { static $q = 1; static $k = 3; }
class B5 { private const X = NOTHERE; } class C5 extends B5 { static $k = 4; }
class B6 { private $p = NOTHERE; } class C6 extends B6 { static $k = 5; } class D6 extends C6 { static $k = 6; }
class B7 { const X = NOTHERE; } class C7 extends B7 { const X = NUMBER; static $k = 7; }
foreach (['C2', 'C3', 'C4', 'C5', 'C6', 'D6', 'C7'] as $c) {
    try { var_dump($c::$k); } catch (Throwable $e) { echo $c, ' ', get_class($e), ': ', $e->getMessage(), "\n"; }
    try { var_dump(new $c); } catch (Throwable $e) { echo $c, ' ', get_class($e), ': ', $e->getMessage(), "\n"; }
}
