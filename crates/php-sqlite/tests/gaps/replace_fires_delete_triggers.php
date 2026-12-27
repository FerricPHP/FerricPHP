<?php // With recursive_triggers on, REPLACE fires the delete triggers of the row it removes.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec('create table t(a primary key, b); create table log(x); create trigger tr after delete on t begin insert into log values(old.b); end');
ask($d, "insert into t values(1, 'one')", "replace into t values(1, 'two')", 'select * from log', 'pragma recursive_triggers = on', "replace into t values(1, 'three')", 'select * from log');
