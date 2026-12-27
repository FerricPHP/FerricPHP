<?php // UPDATE and DELETE with ORDER BY and LIMIT, which Debian's and Ubuntu's SQLite has.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec('create table t(id integer primary key, a); insert into t values(1, 1), (2, 2), (3, 3), (4, 4)');
ask($d, 'update t set a = 0 order by id desc limit 2', 'select * from t', 'delete from t order by id limit 1 offset 1', 'delete from t limit 1', 'select * from t');
