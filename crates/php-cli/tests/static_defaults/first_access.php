<?php
// The first static access of a class evaluates all its constants and defaults (zend_update_class_constants).
set_error_handler(function ($n, $m) { echo "[$n] $m\n"; return true; });
spl_autoload_register(function ($c) { echo "load $c\n"; if (str_starts_with($c, 'Has')) eval("class $c { const V = 5; }"); });
const STR = 'str'; const NUM = 7; const NSTR = '12'; const NUL = null; const ARR = [1];
function t($name, $f) { echo "$name: "; try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), ' @', $e->getLine(), "\n"; } }
class Lit { static float $x = 7; static ?float $y = 1; static int|float $z = 7; static float|string $w = 3; public float $p = 7; const float C = 7; }
t('literal', fn() => [Lit::$x, Lit::$y, Lit::$z, Lit::$w, (new Lit)->p, Lit::C]);
class Con { static float $x = NUM; static int $i = NSTR; }
t('string constant for int', fn() => Con::$x);
t('again', fn() => Con::$i);
class Fl { static float $x = NUM; static ?int $n = NUL; static array $a = ARR; static string $s = STR . '!'; }
t('converted', fn() => [Fl::$x, Fl::$n, Fl::$a, Fl::$s]);
class Bad { static int $x = STR; static int $ok = 3; }
t('neighbour', fn() => Bad::$ok);
t('itself', fn() => Bad::$x);
t('write', fn() => Bad::$ok = 4);
t('isset', fn() => isset(Bad::$ok));
t('new', fn() => new Bad);
class Und { public $p = UNDEF_CONST; static $s = 1; const K = 2; }
t('undefined constant in an instance default', fn() => Und::$s);
t('its constant', fn() => Und::K);
class UndC { const A = NOPE; static $s = 1; }
t('undefined constant in a constant', fn() => UndC::$s);
class InstBad { public int $p = STR; static $s = 1; }
t('instance default of a wrong type', fn() => InstBad::$s);
class Load { static $a = HasA::V; static $b = 2; public $c = HasC::V; const D = HasD::V; }
t('loads', fn() => Load::$b);
class ParentBad { static int $x = STR; }
class Child extends ParentBad { static $own = 1; }
t('parent', fn() => Child::$own);
class ParentOk { static float $f = NUM; static $shared = NUM; }
class ChildOk extends ParentOk { static float $f = NUM + 1; }
t('child', function () { ChildOk::$shared++; return [ChildOk::$f, ParentOk::$f, ParentOk::$shared]; });
trait T { static float $t = NUM; static int $u = 1; }
class UsesT { use T; }
t('trait', fn() => [UsesT::$t, UsesT::$u]);
class RefT { static float $r = NUM; }
t('by reference', function () { $r = &RefT::$r; $a = $r; $r = '3'; return [$a, RefT::$r]; });
class Late { static $s = LATER; static $o = 1; }
t('missing yet', fn() => Late::$o); define('LATER', 9);
t('there now', fn() => [Late::$o, Late::$s]);
class Rfl { static float $x = NUM; static int $bad = STR; }
t('reflection value', fn() => (new ReflectionClass('Rfl'))->getStaticPropertyValue('x'));
t('reflection props', fn() => (new ReflectionClass('Rfl'))->getStaticProperties());
t('reflection default', fn() => (new ReflectionClass('Lit'))->getDefaultProperties());
t('class vars', fn() => get_class_vars('Fl'));
t('class vars bad', fn() => get_class_vars('Bad'));
enum E: string { case A = 'a'; const X = self::A; static function f() { return self::X; } }
class En { static E $e = E::A; static ?E $n = NUL; static self|int $q = NUM; }
t('enum', fn() => [En::$e, En::$n, En::$q]);
class NoInit { static int $n; static $k = 1; }
t('uninitialized', fn() => NoInit::$n);
t('beside it', fn() => NoInit::$k);
class St { static bool $b = NUM; static string $s = NUM; static int $i = NUM; }
t('scalars', fn() => [St::$b]);
