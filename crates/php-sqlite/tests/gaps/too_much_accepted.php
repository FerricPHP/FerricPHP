<?php // Statements SQLite refuses.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table t(a)', 'insert into t values(default)', 'select 1 union', 'create view v as select a from t where a = ?', "select * from t where a regexp 'x'");
