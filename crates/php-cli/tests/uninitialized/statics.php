<?php
// Uninitialized typed static properties: each way to use one, by type; what
// inheritance, traits, constants, references and Reflection make of them.
set_error_handler(function ($no, $msg) { echo "[$msg] "; return true; });
class Any { public $x = 7; }
function byref(&$x) { $x = 5; }
function byval($x) { return $x; }
function fails() { throw new Error('mine'); }
const WAYS = [
    'read' => '$x = self::$P; var_dump($x)', 'isset' => 'var_dump(isset(self::$P), empty(self::$P), self::$P ?? "none")',
    'add' => 'self::$P += 1', 'add used' => 'var_dump(self::$P += 1)', 'concat' => 'self::$P .= "x"', 'div' => 'self::$P /= 0', 'undefined' => 'self::$P += $undefined',
    '++p' => '++self::$P', 'p++' => 'var_dump(self::$P++)', 'p--' => 'self::$P--', 'static' => 'static::$P += 1', 'by name' => '$n = "P"; self::$$n += 1', 'of a name' => '$c = self::class; $c::$P -= 1',
    '??=' => 'self::$P ??= 1', '??= bad' => 'self::$P ??= STDIN', 'null' => 'self::$P = null', 'null twice' => 'self::$P = null; self::$P = null; self::$P .= ""',
    '[] =' => 'self::$P[] = 1', '[1] .=' => 'self::$P[1] .= 1', '[1] ??=' => 'self::$P[1] ??= 1', '[][] =' => 'self::$P[][2] = 1', 'unset [1]' => 'unset(self::$P[1])', 'read [1]' => 'var_dump(self::$P[1] ?? 0, self::$P[1])', 'isset [1]' => 'var_dump(isset(self::$P[1]))',
    '->x =' => 'self::$P->x = 1', '->x .=' => 'self::$P->x .= 1', '->x[] =' => 'self::$P->x[] = 1', '->x++' => 'self::$P->x++', 'unset ->x' => 'unset(self::$P->x)', 'read ->x' => 'var_dump(self::$P?->x)', 'call' => 'self::$P->m()',
    '& of it' => '$r = &self::$P; var_dump($r)', '& to it' => '$v = 3; self::$P = &$v; $v = 4', '& bad' => '$v = STDIN; self::$P = &$v', '& []' => '$r = &self::$P[1]', '& ->x' => '$r = &self::$P->x',
    'argument by reference' => 'byref(self::$P)', 'argument by value' => 'byval(self::$P)', 'argument of a name' => '$f = "byref"; $f(self::$P)', 'argument [1] of a name' => '$f = "byref"; $f(self::$P[1])',
    'foreach' => 'foreach (self::$P as $v);', 'foreach &' => 'foreach (self::$P as &$v);', 'list' => '[self::$P] = [6]', 'list &' => '$a = [6]; [&self::$P] = $a', 'as a key' => 'foreach ([8] as self::$P);',
    'object' => 'self::$P = new Any; self::$P->x++; var_dump(self::$P->x)', 'throws' => 'self::$P = fails()', 'global' => '$GLOBALS["g"] = 1; self::$P = &$GLOBALS["g"]',
];
$n = 0;
foreach (['int', '?int', 'string', 'array', 'mixed', '?Any'] as $type) {
    foreach (WAYS as $way => $code) {
        $c = 'C' . ++$n;
        eval("class $c { public static $type \$P; static function f() { $code; } }");
        echo "$type, $way: ";
        // (Twice: at the second time the site knows the property.)
        foreach ([1, 2] as $_) {
            try { $c::f(); } catch (Error $e) { echo $e::class, ': ', $e->getMessage(), '; '; }
            try { echo json_encode($c::$P), ' '; } catch (Error $e) { echo 'uninitialized '; }
        }
        echo "\n";
    }
}

function tell($f) { try { var_dump($f()); } catch (Throwable $e) { echo $e::class, ': ', $e->getMessage(), "\n"; } }
echo "\ninheritance\n";
class P { public static int $own; public static ?string $again; private static mixed $hidden; protected static array $list; static function f() { return [isset(self::$hidden), isset(static::$list), isset(static::$again)]; } static function set() { static::$list[] = 1; self::$hidden = null; static::$again = 'P'; return self::f(); } }
class Q extends P { public static ?string $again; static function list() { return static::$list; } }
tell(fn() => Q::$own); tell(fn() => Q::list()); tell(fn() => Q::set()); tell(fn() => Q::f()); tell(fn() => Q::list()); tell(fn() => Q::$again); tell(fn() => P::$again);
P::$own = 1; tell(fn() => ++Q::$own); tell(fn() => P::$own);

echo "\ntraits\n";
trait T { public static int $t; public static mixed $m; static function add() { return self::$t += 2; } static function get() { return static::$m; } }
class U1 { use T; } class U2 { use T; } class U3 extends U1 { }
tell(fn() => U1::add()); U1::$t = 1; tell(fn() => U1::add()); tell(fn() => U3::add()); tell(fn() => U2::add()); tell(fn() => U2::get()); U2::$m = null; tell(fn() => U2::get()); tell(fn() => U1::get());
tell(fn() => T::$t); tell(fn() => T::$t++); tell(fn() => isset(T::$t)); tell(fn() => T::$t = 4); tell(fn() => T::$t);

echo "\nconstants to evaluate first\n";
class K { const A = PHP_INT_SIZE . 'x'; public static string $a = self::A . 'y'; public static string $b; public static ?int $c; public static $d; static function f() { return self::$b .= 'z'; } }
tell(fn() => K::f()); tell(fn() => K::$c); tell(fn() => K::$d); tell(fn() => K::$a); K::$b = 'b'; tell(fn() => K::f()); K::$c = null; tell(fn() => K::$c); tell(fn() => K::$c ??= 3);

echo "\nset visibility\n";
class V { public private(set) static int $i; public protected(set) static ?array $a; static function f() { self::$i ??= 3; self::$a[] = 1; return [self::$i, self::$a]; } }
tell(fn() => V::$i); tell(fn() => V::$i += 1); tell(fn() => V::$i = 1); tell(function () { V::$a[] = 1; }); tell(function () { unset(V::$a[1]); }); tell(function () { $r = &V::$i; }); tell(fn() => V::f()); tell(fn() => V::$i++);

echo "\nReflection\n";
class R { public static int $i; public static ?int $n; public static mixed $m; public static $u; public static int $d = 1; private static array $p; public int $o; public ?int $on = null; }
$vars = function () { var_dump(get_class_vars('R')); }; $vars(); Closure::bind($vars, null, 'R')(); $rc = new ReflectionClass('R');
$all = function () use ($rc) {
    echo json_encode($rc->getStaticProperties()), ' ', json_encode($rc->getDefaultProperties()), "\n";
    foreach (['i', 'n', 'm', 'u', 'd', 'p', 'none'] as $p) {
        echo $p, ': ';
        try { $rp = new ReflectionProperty('R', $p); echo json_encode([$rp->isInitialized(), $rp->hasDefaultValue(), $rp->hasDefaultValue() ? $rp->getDefaultValue() : null, $rp->isReadable(null, null), $rp->isWritable(null, null)]), ' ', trim($rp), ' '; echo json_encode($rp->getValue()), ' '; } catch (Throwable $e) { echo $e::class, ': ', $e->getMessage(), ' '; }
        try { echo json_encode($rc->getStaticPropertyValue($p, 'default')), ' '; echo json_encode($rc->getStaticPropertyValue($p)), "\n"; } catch (Throwable $e) { echo $e::class, ': ', $e->getMessage(), "\n"; }
    }
};
$all(); $rc->setStaticPropertyValue('n', null); (new ReflectionProperty('R', 'm'))->setValue(null, null); tell(fn() => $rc->setStaticPropertyValue('i', 'x')); $all(); $rc->setStaticPropertyValue('i', '5'); R::$n = 2; $all();
tell(fn() => R::$i); tell(fn() => R::$m); $vars();

echo "\na reference's life\n";
class L { public static ?int $i; public static int $j; public static mixed $k; }
$r = &L::$i; tell(fn() => L::$i); $r = 5; tell(fn() => L::$i); tell(function () use (&$r) { $r = 'x'; }); unset($r); tell(fn() => L::$i++); tell(fn() => L::$i);
tell(function () { $r = &L::$j; }); tell(fn() => L::$j); $r = &L::$k; tell(fn() => L::$k); $r = []; tell(fn() => L::$k); tell(fn() => L::$j .= new stdClass); tell(fn() => L::$j);
tell(function () { (function (int &$x) { $x++; })(L::$j); }); tell(function () { array_push(L::$k, 1); return L::$k; });
