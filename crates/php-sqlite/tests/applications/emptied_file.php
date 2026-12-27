<?php // A file emptied while it is open, by a connection that has written much to it, stays empty (Laravel's Schema::dropAllTables()).
$f = $argv[1] . '/e.db';
$d = new PDO("sqlite:$f"); for ($i = 0; $i < 10; $i++) $d->exec("create table t$i(a)"); $d = null;
$d = new PDO("sqlite:$f"); $d->beginTransaction();
for ($i = 0; $i < 3000; $i++) $d->exec('insert into t' . $i % 10 . " values('" . str_repeat('x', 100) . "')");
$d->commit(); file_put_contents($f, ''); $d = null;
clearstatcache(); echo filesize($f), "\n";
$d = new PDO("sqlite:$f"); echo $d->query('select count(*) from sqlite_master')->fetchColumn(), ' ', $d->query('pragma integrity_check')->fetchColumn(), "\n";
