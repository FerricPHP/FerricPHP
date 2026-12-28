<?php
class S { function __construct(public $s) {} function __toString(): string { $x = array_map('strrev', ['ab']); $y = str_pad('q', 3); return $this->s; } }
class F { function __construct(public $s) {} function __toString(): string { Fiber::suspend(); return $this->s; } }
function args() { return json_encode(debug_backtrace()[2]['args'] ?? null, JSON_PARTIAL_OUTPUT_ON_ERROR); }
echo "== a conversion that calls builtins\n";
echo preg_replace_callback(new S('/a/'), function ($m) { echo args(), "\n"; return 'b'; }, new S('aa')), "\n";
echo preg_replace_callback(new S('/a/'), function ($m) { $junk = [str_repeat('z', 40), new stdClass]; echo args(), "\n"; return 'b'; }, 'a'), "\n";
$mk = fn($i) => new Fiber(function () use ($i) { echo preg_replace_callback(new F("/$i/"), function ($m) { echo args(), "\n"; return 'b'; }, new F("a$i")), "\n"; });
foreach ([[0, 2, 1, 0, 1, 2], [2, 2, 1, 1, 0, 0], [0, 0, 1, 1, 2, 2]] as $order) {
    echo "== fibers end ", implode($order), "\n";
    $fs = [$mk(1), $mk(2), $mk(3)];
    foreach ($fs as $f) $f->start();
    echo str_pad(new S('m'), 4, '-'), preg_replace_callback(new S('/x/'), function ($m) { echo args(), "\n"; return 'y'; }, 'x'), "\n";
    foreach ($order as $k) $fs[$k]->resume();
}
echo "== an error handler that calls builtins\n";
set_error_handler(function ($n, $m) { echo $m, ' ', json_encode(debug_backtrace()[1]['args'] ?? null), "\n"; array_map('strrev', ['ab']); return true; });
echo str_replace(null, null, 'abc'), number_format(1.5, null), "\n";
