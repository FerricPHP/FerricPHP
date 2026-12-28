<?php
class W { public $context; function stream_open($p, $m, $o, &$x) { if (Fiber::getCurrent()) Fiber::suspend(); return false; } }
stream_wrapper_register('wr', 'W');
set_error_handler(function ($n, $m) { echo "warning\n"; return true; });
$mk = fn($name, $mode) => new Fiber(function () use ($name, $mode) {
    $c = stream_context_create(['stream' => ['error_mode' => $mode]]);
    try { fopen("wr://$name", 'r', false, $c); } catch (StreamException $e) { echo "exception\n"; }
});
foreach ([[0, 1], [1, 0]] as $order) {
    $fs = [$mk('a', StreamErrorMode::Exception), $mk('b', StreamErrorMode::Error)];
    foreach ($fs as $f) $f->start();
    echo "main: ";
    fopen('wr://main', 'r');
    foreach ($order as $k) { echo "$k: "; $fs[$k]->resume(); }
}
