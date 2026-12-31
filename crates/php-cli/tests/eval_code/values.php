<?php
// The value of eval(), its scope, its names, what it throws.
var_dump(eval(''));
$unused = 1; eval(''); $r = eval('') === false; var_dump($r);
var_dump(eval(' '), eval('// nothing'), eval('return 5;'), eval('return;'), eval('return "";'), eval('return [];'), eval('return -1.5;'), eval('return null;'), eval('1;'));
$x = 3; eval('$y = $x + 1; $x = 9;'); var_dump($x, $y);
function f($a) { eval('$a .= "!"; $new = 1; static $s = 5; $s++; echo $s, "\n";'); return [$a, $new ?? null]; }
var_dump(f('q'), f('r'));
class T {
    private $p = 7;
    function g() { return eval('return [$this->p, __CLASS__, __FUNCTION__, __METHOD__, __LINE__, basename(__FILE__), static::class, self::class];'); }
    static function h() { return eval('return isset($this);'); }
    function set() { eval('$this->p = 8; $q = $this;'); return [$this->p, $q === $this]; }
}
var_dump((new T)->g(), T::h(), (new T)->set());
foreach (['1 +', 'return 1', 'foreach', "\n\nthrow new Exception('e');", 'return $undef;', 'class', '?>html<?php return 2;',
    'return __COMPILER_HALT_OFFSET__;', 'goto a; echo 1; a: return 3;', 'declare(strict_types=1); return strlen("5");', 'namespace N; return __NAMESPACE__;',
    'use Foo\Bar; return Bar::class;', 'return fn() => 4;', 'return 1; return 2;', 'if (0) { return 1; }', 'return PHP_INT_SIZE;', 'return M_PI;',
    'return nope();', 'return NOPE;', 'return Nope::X;', 'try { throw new Error("in"); } finally { echo "f\n"; }', 'return "a" . "b";', 'exit_not();'] as $c) {
    try {
        $r = @eval($c);
        var_dump($r instanceof Closure ? $r() : $r);
    } catch (Throwable $e) {
        echo get_class($e), '|', $e->getMessage(), '|', basename($e->getFile()), ':', $e->getLine(), '|', count($e->getTrace()), "\n";
    }
}
class S { function __toString() { return 'return "from an object";'; } }
var_dump(eval(new S), @eval(12 . ';'), eval(true . ';'));
try { @eval([]); } catch (Throwable $e) { echo get_class($e), $e->getMessage(), "\n"; }
set_error_handler(function ($n, $m, $f, $l) { echo "$n $m ", basename($f), ":$l\n"; return true; });
eval("\n echo \$nope;"); eval('$k = "5 apples" + 1;'); eval($undefined); eval(null);
restore_error_handler();
function tr() { eval("debug_print_backtrace();\n (function() { debug_print_backtrace(); })();"); }
ob_start(); tr(); echo str_replace(__DIR__, '', ob_get_clean());
const C1 = 4;
eval('const C2 = C1 * 2; function ev() { return C2; }');
var_dump(ev(), C2, eval('return ev() + C1;'));
echo eval('return eval("return eval(\'return __LINE__ . basename(__FILE__);\');");'), "\n";
// Values written out, and what only looks like them.
foreach (["return 7;", "return 'a\$b';", 'return "x";', "return NULL;", " return\n true ;", "return 007;", "return 1_0;", "return -3;", "return 'a' . 'b';", 'return "a{$i}";', "return 9223372036854775808;", "return 'it\\'s';", "return [];", "return true ? 'y' : 'n';"] as $i => $code) { var_dump(eval($code)); }
foreach (["return7;", "return '", "return 1", "return none;"] as $code) { try { var_dump(eval($code)); } catch (Throwable $t) { echo get_class($t), ': ', $t->getMessage(), ' ', $t->getLine(), "\n"; } }
// What `use` and `const` statements report.
foreach (['use Exception;', 'namespace { use Exception; }', 'use Exception; $a = 1; return 2;', 'use function strlen;', 'use const E_ALL; return E_ALL;',
    'const A1 = 1; use C;', 'namespace N; use Exception; return Exception::class;', 'use A\B, C\D as E; return [B::class, E::class, namespace\F::class];',
    'use function A\f; return (function () { return 1; })();', 'use Closure; return fn() => 1;', 'namespace N; use A\B; return str_replace(\dirname(__FILE__), "", (new \ReflectionFunction(fn(B $b, C $c): ?D => 1))->__toString());', 'namespace N; return function (C $c) {};', 'const A2 = [1, 2]; return A2;', 'use A\B; const A3 = B::class; return A3;'] as $code) {
    set_error_handler(function ($n, $m, $f, $l) { echo "$n: $m $l\n"; });
    try { $v = eval($code); echo $v instanceof Closure ? str_replace(__DIR__, '', new ReflectionFunction($v)) : json_encode($v), "\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    restore_error_handler();
}
