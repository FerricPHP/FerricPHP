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
