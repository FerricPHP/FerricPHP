<?php
// what the value of an include is when the handler of its warning includes a file itself
$dir = $argv[1]; ini_set('display_errors', '0');
file_put_contents("$dir/ok.php", '<?php return "ok";');
file_put_contents("$dir/none.php", '<?php $x = 1;');
file_put_contents("$dir/warns.php", '<?php $r = include "missing2.php"; return [$r, "warns"];');
file_put_contents("$dir/cls.php", '<?php class FromHandler { public $v = 5; }');
file_put_contents("$dir/syntax.php", '<?php $x = ;');
file_put_contents("$dir/throws.php", '<?php throw new Exception("thrown");');
$how = 'include';
spl_autoload_register(function ($c) use ($dir) { if ($c === 'FromHandler') include "$dir/cls.php"; });
set_error_handler(function ($n, $m) use ($dir, &$how) {
    static $depth = 0;
    if ($depth) return true;
    $depth++;
    try {
        switch ($how) {
            case 'include': $v = include "$dir/ok.php"; break;
            case 'none': $v = include "$dir/none.php"; break;
            case 'require': $v = require "$dir/ok.php"; break;
            case 'once': $v = include_once "$dir/ok.php"; break;
            case 'eval': $v = eval('return "evaluated";'); break;
            case 'autoload': $v = (new FromHandler)->v; break;
            case 'nested': $v = include "$dir/warns.php"; break;
            case 'missing': $v = @include "$dir/missing3.php"; break;
            case 'syntax': try { $v = include "$dir/syntax.php"; } catch (ParseError $e) { $v = 'parse error'; } break;
            case 'caught': try { $v = include "$dir/throws.php"; } catch (Exception $e) { $v = $e->getMessage(); } break;
            case 'throws': throw new Exception('from the handler');
            case 'fiber': $f = new Fiber(function () use ($dir) { return include "$dir/ok.php"; }); $f->start(); $v = $f->getReturn(); break;
        }
        echo '  handler: ', json_encode($v), "\n";
    } finally { $depth--; }
    return true;
});
class K { public static $s; public $p; function m() { return include 'missing.php'; } static function g() { yield include 'missing.php'; yield 2; } }
function plain() { $r = include 'missing.php'; return $r; }
function direct() { return include 'missing.php'; }
function in_array_() { $a = 'a'; return [$a, @include 'missing.php', include_once 'missing.php', 'z']; }
function twice() { return (include 'missing.php') . '|' . json_encode(include 'missing.php'); }
function unused() { include 'missing.php'; return 'unused'; }
function arg() { return json_encode([strlen('abc'), var_export(include 'missing.php', true)]); }
function good() { global $dir; $r = include "$dir/warns.php"; return $r; }
function assign() { $o = new K; $o->p = include 'missing.php'; K::$s = include_once 'missing.php'; $x['k'][] = include 'missing.php'; return [$o->p, K::$s, $x]; }
$run = function (callable $f) { try { return json_encode($f()); } catch (Throwable $e) { return get_class($e) . ': ' . $e->getMessage(); } };
foreach (['include', 'none', 'require', 'once', 'eval', 'autoload', 'nested', 'missing', 'syntax', 'caught', 'throws', 'fiber'] as $how) {
    echo "== $how\n";
    foreach (['plain', 'direct', 'in_array_', 'twice', 'unused', 'arg', 'good', 'assign'] as $f) { $r = $run($f); echo "$f: $r\n"; }
    $r = $run([new K, 'm']); echo "method: $r\n";
    $r = $run(function () { return iterator_to_array(K::g()); }); echo "generator: $r\n";
    $r = $run(function () { $f = new Fiber(function () { return in_array_(); }); $f->start(); return $f->getReturn(); }); echo "fiber: $r\n";
    $r = $run(function () { return eval('return [1, include "missing.php"];'); }); echo "eval: $r\n";
    try { $r = include 'missing.php'; echo 'top: ', json_encode($r), "\n"; } catch (Throwable $e) { echo 'top: ', $e->getMessage(), "\n"; }
    try { $r = [1, include 'missing.php', 3]; echo 'top array: ', json_encode($r), "\n"; } catch (Throwable $e) { echo 'top array: ', $e->getMessage(), "\n"; }
}
