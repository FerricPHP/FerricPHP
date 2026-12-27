<?php // The tables dbstat and sqlite_stmt.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec('create table t(a)');
ask($d, "select name, path, pagetype from dbstat where name = 't'", 'select count(*) > 0 from sqlite_stmt');
