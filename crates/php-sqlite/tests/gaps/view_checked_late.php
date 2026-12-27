<?php // A view whose column list doesn't fit can be created; using it is the error.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table t(a, b)', 'create view v(x) as select a, b from t', 'select * from v', 'drop view v');
