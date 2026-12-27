<?php // PRAGMA data_version tells that another connection has written.
require __DIR__ . '/ask.php';
$a = new PDO("sqlite:$argv[1]/a.db");
$b = new PDO("sqlite:$argv[1]/a.db");
$a->exec('create table t(a)');
$version = fn() => $a->query('pragma data_version')->fetchColumn();
$old = $version();
var_dump(is_int($old), $version() === $old);
$a->exec('insert into t values(1)');
var_dump($version() === $old);
$b->exec('insert into t values(2)');
var_dump($version() === $old);
