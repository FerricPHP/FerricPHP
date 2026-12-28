<?php
// user code that runs while an include is being set up: stream wrappers, __toString, diagnostics of the compiler, fibers that wait there
$dir = $argv[1]; error_reporting(E_ALL);
file_put_contents("$dir/ok.php", '<?php return "ok";');
file_put_contents("$dir/dep.php", '<?php function dep_' . 'X($a = 1, $b) { return $a; } return "dep";');
file_put_contents("$dir/dep2.php", '<?php class Dep2 { public $x; function f(int $a = null, $b) {} } $n = "v"; return "dep2 $n";');
file_put_contents("$dir/Auto.php", '<?php class Auto { const C = "auto"; }');
file_put_contents("$dir/Lazy.php", '<?php namespace N; class Lazy extends Base implements \JsonSerializable { function jsonSerialize(): mixed { return "lazy"; } } return "lazy file";');
file_put_contents("$dir/Base.php", '<?php namespace N; class Base {} return "base";');
class W {
    public $context; private $d = ''; private $p = 0;
    function stream_open($path, $m, $o, &$op) { $v = include $GLOBALS['dir'] . '/ok.php'; echo "  open $path: $v\n"; $n = substr($path, 7); if ($n === 'no') return false; $this->d = "<?php return 'from $n';"; return true; }
    function stream_read($n) { if ($this->p === 0) { $v = eval('return "read";'); echo "  $v\n"; } $r = substr($this->d, $this->p, $n); $this->p += strlen($r); return $r; }
    function stream_eof() { return $this->p >= strlen($this->d); }
    function stream_stat() { return []; }
    function url_stat($p, $f) { return []; }
    function stream_set_option($o, $a, $b) { return false; }
    function stream_close() { $v = include $GLOBALS['dir'] . '/ok.php'; echo "  close: $v\n"; }
}
stream_wrapper_register('wrap', 'W');
class P { public $f; function __construct($f) { $this->f = $f; } function __toString() { $v = include $GLOBALS['dir'] . '/ok.php'; echo "  toString: $v\n"; return $this->f; } }
spl_autoload_register(function ($c) use ($dir) { $c = basename(strtr($c, '\\', '/')); echo "  autoload $c: "; echo json_encode(include "$dir/$c.php"), "\n"; });
set_error_handler(function ($n, $m) use ($dir) { $v = include "$dir/ok.php"; echo '  handler ', strtok($m, '('), ": $v\n"; return true; });
function inc($f) { $before = 'kept'; $r = include $f; return [$r, $before]; }
function once($f) { return include_once $f; }
echo json_encode(inc('wrap://a')), "\n", json_encode(inc('wrap://no')), "\n", json_encode(inc(new P("$dir/ok.php"))), "\n", json_encode(inc(new P('missing.php'))), "\n";
echo json_encode(inc("$dir/dep.php")), "\n", json_encode(inc("$dir/dep2.php")), "\n", json_encode(once("$dir/Lazy.php")), "\n", json_encode(new N\Lazy), "\n", json_encode(once(new P("$dir/Lazy.php"))), "\n";
echo json_encode(include 'wrap://top'), "\n", json_encode(include new P("$dir/ok.php")), "\n", json_encode((fn() => eval('function dd($a = 1, $b) {} return "eval";'))()), "\n";
// fibers that wait while their include is being set up (in __toString() and in a stream wrapper), ended in several orders
class Q { public $f; function __construct($f) { $this->f = $f; } function __toString() { $v = Fiber::getCurrent() ? Fiber::suspend('waits') : 'main'; $w = include $GLOBALS['dir'] . '/ok.php'; echo "  toString after $v: $w\n"; return $this->f; } }
class V extends W { function stream_open($path, $m, $o, &$op) { $v = Fiber::getCurrent() ? Fiber::suspend('opens') : 'main'; echo "  $v\n"; return parent::stream_open($path, $m, $o, $op); } }
stream_wrapper_register('waiting', 'V');
$mk = fn($n) => new Fiber(function () use ($n, $dir) { $r = include new Q($n === 'b' ? 'missing.php' : "$dir/ok.php"); $s = include "waiting://$n"; return [$n, $r, $s]; });
foreach ([[0, 1, 2], [2, 1, 0], [1, 0, 2]] as $order) {
    $f = [$mk('a'), $mk('b'), $mk('c')];
    foreach ($f as $x) echo $x->start(), ' ';
    echo json_encode(inc("$dir/ok.php")), json_encode(include "$dir/ok.php"), json_encode(inc('missing.php')), "\n";
    foreach ($order as $i) echo $f[$i]->resume("resume $i"), json_encode(inc("$dir/dep.php.none")), "\n";
    foreach ($order as $i) { echo $f[$i]->resume("again $i"), "\n"; echo json_encode($f[$i]->getReturn()), json_encode(inc("$dir/ok.php")), json_encode(include new Q('missing.php')), "\n"; }
}
$x = $mk('never'); echo $x->start(), "\n"; unset($x); gc_collect_cycles(); echo json_encode(inc("$dir/ok.php")), json_encode(include 'missing.php'), json_encode(inc('missing.php')), "\n";
// a handler that waits: other warnings go to PHP's own meanwhile
$f = new Fiber(function () { set_error_handler(function ($n, $m) { Fiber::suspend('handler'); return true; }); $r = include 'missing.php'; return $r; });
echo $f->start(), "\n"; error_reporting(0); var_dump(include 'missing4.php', inc('missing5.php')); $f->resume(); if (!$f->isTerminated()) $f->resume(); var_dump($f->getReturn());
