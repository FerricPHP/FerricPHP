<?php // One function name registered for several numbers of arguments: each is a function of its own.
function run($f) { try { echo json_encode($f()), "\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
$p = PDO::connect('sqlite::memory:');
$p->createFunction('f', fn($a, $b) => 'two', 2);
$p->createFunction('f', fn($a, $b, $c) => 'three', 3);
run(fn() => $p->query('select f(1, 2), F(1, 2, 3)')->fetch(PDO::FETCH_NUM));
run(fn() => $p->query('select f(1)')->fetchColumn());
$p->createFunction('f', fn(...$a) => 'any ' . count($a));
run(fn() => $p->query('select f(), f(1), f(1, 2), f(1, 2, 3), f(1, 2, 3, 4)')->fetch(PDO::FETCH_NUM));
$p->createFunction('f', fn($a, $b) => 'two again', 2);
run(fn() => $p->query('select f(1, 2), f(1, 2, 3)')->fetch(PDO::FETCH_NUM));
$p->createFunction('regexp', fn($a, $b) => (int) preg_match("/$a/", $b), 2);
$p->createFunction('regexp', fn($a, $b, $c) => 7, 3);
run(fn() => $p->query("select 'abc' regexp 'b', 'abc' regexp 'x', regexp(1, 2, 3)")->fetch(PDO::FETCH_NUM));
$p->createAggregate('g', fn($c, $n, $a) => $c + $a, fn($c, $n) => "one $c", 1);
$p->createAggregate('g', fn($c, $n, $a, $b) => $c + $a * $b, fn($c, $n) => "two $c", 2);
run(fn() => $p->query('select g(x), g(x, 10) from (select 1 x union all select 2)')->fetch(PDO::FETCH_NUM));
$q = new SQLite3(':memory:'); $q->enableExceptions(true);
foreach ([2, 3] as $n) $q->createFunction('f', fn(...$a) => "$n: " . count($a), $n);
run(fn() => $q->querySingle("select f('a', 'b') || ' ' || f('a', 'b', 'c')"));
