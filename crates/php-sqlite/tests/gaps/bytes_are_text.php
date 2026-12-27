<?php // A string that isn't UTF-8 is still text to typeof(), CHECK, STRICT and ORDER BY.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec("create table t(a text check(typeof(a) = 'text')); create table s(a text) strict; create table o(a text)");
foreach (['select typeof(?)', 'insert into t values(?)', 'insert into s values(?)'] as $q) {
    $s = $d->prepare($q);
    try { $s->execute(["caf\xe9"]); echo show($s->fetchAll(PDO::FETCH_NUM)), "\n"; } catch (PDOException $e) { echo $e->getMessage(), "\n"; }
}
$s = $d->prepare('insert into o values(?)');
foreach (['b', "a\xff", 'c', "\xe9"] as $v) $s->execute([$v]);
ask($d, 'select a from o order by a', 'select min(a), max(a) from o');
