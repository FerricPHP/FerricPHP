<?php // Two attached databases with a table of the same name in one query.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, "attach ':memory:' as x", 'create table t(a)', 'create table x.t(a, b)', 'insert into t values(1)', 'insert into x.t values(2, 3)', 'select * from t, x.t', 'select main.t.a, x.t.b from main.t, x.t');
