<?php // The rowid of a subquery is NULL.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table t(a)', 'insert into t values(1)', 'select rowid from (select a from t)');
