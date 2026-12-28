<?php
$mk = fn($i) => new Fiber(function () use ($i) { $d = new SQLite3(':memory:'); $d->createFunction('ff', function ($x) { Fiber::suspend($x); return "$x!"; }); echo $d->querySingle("select ff($i) || ff(9)"), "\n"; });
$fs = [$mk(1), $mk(2), $mk(3)]; foreach ($fs as $f) $f->start(); foreach ([0, 0, 2, 2, 1, 1] as $k) $fs[$k]->resume();
$fs = [$mk(1), $mk(2), $mk(3)]; foreach ($fs as $f) $f->start(); foreach ([0, 1, 2, 0, 1, 2] as $k) $fs[$k]->resume();
