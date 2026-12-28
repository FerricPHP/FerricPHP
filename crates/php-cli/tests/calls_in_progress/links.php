<?php
spl_autoload_register(function ($c) {
    if (Fiber::getCurrent()) Fiber::suspend();
    eval(match ($c[0]) { 'P' => "class $c { function f(): ?object { return null; } }", 'I' => "interface $c {}", 'R' => "class $c {}" });
});
set_error_handler(function ($n, $m) { echo '  ', strstr($m, '(', true), "\n"; return true; });
$n = 0;
$make = function ($i) { eval("class D$i extends P$i implements I$i, Countable { function f(): R$i { return new R$i; } function count() { return $i; } }"); $c = "D$i"; echo "made $c, ", count(new $c), "\n"; };
$make(++$n);
foreach (['012', '210', '102', '120', 'turns'] as $order) {
    echo "== $order\n";
    $fs = [];
    foreach ([0, 1, 2] as $k) { $fs[$k] = new Fiber($make); $fs[$k]->start(++$n); }
    if ($order === 'turns') {
        do { $any = false; foreach ($fs as $f) if ($f->isSuspended()) { $any = true; $f->resume(); } } while ($any);
    } else {
        foreach (str_split($order) as $k) while ($fs[$k]->isSuspended()) $fs[$k]->resume();
    }
}
