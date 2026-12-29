<?php
// What native code still holds when the script is over: arrays and references
// around objects in a cycle, which others hold too.
class Node
{
    public $a;
    public $list;
}

class Handler
{
    public $held;

    public function __construct($x)
    {
        $this->held = [$x, [$x->a]];
    }

    public function load($name)
    {
    }

    public function __destruct()
    {
        echo "handler gone\n";
    }
}

$x = new Node;
$x->a = new Node;
$x->a->a = $x;
$x->list = [$x->a, $x];
$r = [$x, [$x->a]];
$s = [&$r, $x];
stream_context_set_default(['a' => ['b' => [$x, $x->a], 'c' => $s]]);
libxml_set_streams_context(stream_context_create(['http' => ['x' => [$x]]]));
spl_autoload_register([new Handler($x), 'load']);
set_error_handler([new Handler($x), 'load']);
set_exception_handler([new Handler($x), 'load']);
register_shutdown_function(function (...$given) use ($r) { echo "end\n"; }, $x, [$x]);
header_register_callback(function () use ($s) { });
$f = new Fiber(function () use (&$r, $x) { $l = [$x, &$r]; Fiber::suspend([$x]); });
$f->start();
$g = (function () use (&$r, $x) { $l = [$x, &$r]; yield [$x]; })();
$g->current();
$k = new SplObjectStorage;
$k[$x] = [$x->a];
$x->list[] = $k;
$w = new WeakMap;
$w[$x] = [$x];
echo "done\n";
